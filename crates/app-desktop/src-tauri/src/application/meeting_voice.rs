//! Owns the call's voice worker and passes only Opus packets across it.

use std::{
    io,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use bytes::Bytes;
use superiorteams_media_engine::{
    MediaEngine, VoiceCapture, VoicePlayback, VoiceProcessingSettings,
};
use tokio::sync::{mpsc as async_mpsc, watch};
use uuid::Uuid;

use crate::meeting_rtc::{Codec, Event, MediaPacket, OutboundTrack, RtcPeer};

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct VoiceSettings {
    pub enabled: bool,
    pub unmuted: bool,
    pub share_sound_enabled: bool,
    pub input_id: Option<String>,
    pub output_id: Option<String>,
    pub processing: VoiceProcessingSettings,
}

#[derive(Clone)]
struct VoiceSelection {
    devices: VoiceSettings,
    capture_generation: u64,
}

pub enum VoiceUpdate {
    Packet {
        source: VoiceSource,
        media: MediaPacket,
        rms: f32,
        generation: u64,
    },
    Microphone {
        enabled: bool,
    },
    Failure {
        code: &'static str,
        detail: String,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VoiceSource {
    Microphone,
    SystemAudio,
}

const CHANNEL_DEPTH: usize = 8;
const TICK: Duration = Duration::from_millis(5);
const MIC_PERMISSION_TIMEOUT: Duration = Duration::from_secs(30);

pub struct MeetingVoice {
    outbound: OutboundTrack,
    settings: watch::Sender<VoiceSelection>,
    outgoing: async_mpsc::Receiver<VoiceUpdate>,
    incoming: mpsc::SyncSender<Bytes>,
    remote_track: Option<String>,
    receive_sequence: Option<u16>,
}

impl MeetingVoice {
    pub fn attach(peer: &mut RtcPeer, settings: VoiceSettings) -> io::Result<Self> {
        let outbound = peer.add_track("local-audio", "microphone", Codec::Opus)?;
        let (settings, options) = watch::channel(VoiceSelection {
            devices: settings,
            capture_generation: 0,
        });
        let (upstream, outgoing) = async_mpsc::channel(CHANNEL_DEPTH);
        let (incoming, downstream) = mpsc::sync_channel(CHANNEL_DEPTH);
        thread::Builder::new()
            .name("meeting-voice".into())
            .spawn(move || voice_worker(options, upstream, downstream))?;
        Ok(Self {
            outbound,
            settings,
            outgoing,
            incoming,
            remote_track: None,
            receive_sequence: None,
        })
    }

    pub fn settings(&self) -> VoiceSettings {
        self.settings.borrow().devices.clone()
    }

    pub fn update_settings(&self, edit: impl FnOnce(&mut VoiceSettings)) {
        self.settings.send_modify(|current| {
            let old = current.devices.clone();
            edit(&mut current.devices);
            if microphone_changed(&old, &current.devices) {
                current.capture_generation = current.capture_generation.wrapping_add(1);
            }
        });
    }

    pub async fn recv(&mut self) -> Option<VoiceUpdate> {
        self.outgoing.recv().await
    }

    pub async fn transmit(
        &self,
        peer: &mut RtcPeer,
        media: MediaPacket,
        generation: u64,
        source: VoiceSource,
    ) -> io::Result<()> {
        let can_send = {
            let current = self.settings.borrow();
            match source {
                VoiceSource::Microphone => {
                    current.devices.enabled
                        && current.devices.unmuted
                        && current.capture_generation == generation
                }
                VoiceSource::SystemAudio => current.devices.share_sound_enabled,
            }
        };
        if can_send {
            peer.send_media(self.outbound, media).await?;
        }
        Ok(())
    }

    pub fn receive(&mut self, event: &Event) {
        match event {
            Event::TrackOpened {
                track_id,
                codec: Codec::Opus,
            } if self.remote_track.is_none() => {
                self.remote_track = Some(track_id.clone());
            }
            Event::TrackClosed(track_id) if self.remote_track.as_ref() == Some(track_id) => {
                self.remote_track = None;
                self.receive_sequence = None;
            }
            Event::Media { track_id, packet } if self.remote_track.as_ref() == Some(track_id) => {
                if self.receive_sequence.is_some_and(|last| {
                    let offset = packet.sequence.wrapping_sub(last);
                    offset == 0 || offset >= (1 << 15)
                }) {
                    return;
                }
                self.receive_sequence = Some(packet.sequence);
                if self.settings.borrow().devices.enabled {
                    let _ = self.incoming.try_send(packet.payload.clone());
                }
            }
            _ => {}
        }
    }
}

struct PendingPermission {
    decision: mpsc::Receiver<bool>,
    deadline: Instant,
}

fn voice_worker(
    mut settings: watch::Receiver<VoiceSelection>,
    upstream: async_mpsc::Sender<VoiceUpdate>,
    downstream: mpsc::Receiver<Bytes>,
) {
    let engine = MediaEngine::for_host();
    let mut applied = None::<VoiceSelection>;
    let mut microphone = None::<Box<dyn VoiceCapture>>;
    let mut system_audio = None::<Box<dyn VoiceCapture>>;
    let mut speaker = None::<Box<dyn VoicePlayback>>;
    let mut permission = None::<PendingPermission>;
    let seed = Uuid::new_v4().as_u128();
    let mut sequence = (seed >> 112) as u16;
    let timestamp_offset = (seed >> 80) as u32;
    let mut first_packet = true;
    let mut reported_playback_failure = false;

    while let Ok(changed) = settings.has_changed() {
        if changed || applied.is_none() {
            let wanted = settings.borrow_and_update().clone();
            let speaker_changed = applied.as_ref().is_none_or(|current| {
                current.devices.enabled != wanted.devices.enabled
                    || current.devices.output_id != wanted.devices.output_id
            });
            let microphone_changed = applied
                .as_ref()
                .is_none_or(|current| current.capture_generation != wanted.capture_generation);
            let processing_changed = applied
                .as_ref()
                .is_some_and(|current| current.devices.processing != wanted.devices.processing);
            let share_sound_changed = applied.as_ref().is_none_or(|current| {
                current.devices.share_sound_enabled != wanted.devices.share_sound_enabled
            });
            if speaker_changed {
                speaker = None;
                reported_playback_failure = false;
                if wanted.devices.enabled {
                    match engine
                        .audio()
                        .open_voice_playback(wanted.devices.output_id.as_deref())
                    {
                        Ok(opened) => speaker = Some(opened),
                        Err(error) => failure(&upstream, "meeting_playback", error),
                    }
                }
            }
            if microphone_changed
                || microphone.is_none()
                    && permission.is_none()
                    && wanted.devices.enabled
                    && wanted.devices.unmuted
            {
                microphone = None;
                system_audio = None;
                permission = None;
                first_packet = true;
                if wanted.devices.enabled && wanted.devices.unmuted {
                    match engine.audio().request_voice_capture_access() {
                        Ok(decision) => {
                            permission = Some(PendingPermission {
                                decision,
                                deadline: Instant::now() + MIC_PERMISSION_TIMEOUT,
                            })
                        }
                        Err(error) => failure(&upstream, "meeting_microphone", error),
                    }
                }
                let _ = upstream.try_send(VoiceUpdate::Microphone { enabled: false });
            }
            if share_sound_changed {
                if let Some(input) = microphone.as_mut() {
                    if let Err(error) =
                        input.set_system_audio_mix(wanted.devices.share_sound_enabled)
                    {
                        failure(&upstream, "meeting_system_audio", error);
                    }
                    system_audio = None;
                } else if wanted.devices.share_sound_enabled {
                    match engine.audio().open_system_voice_capture() {
                        Ok(opened) => system_audio = Some(opened),
                        Err(error) => failure(&upstream, "meeting_system_audio", error),
                    }
                } else {
                    system_audio = None;
                }
            } else if microphone.is_none()
                && system_audio.is_none()
                && wanted.devices.share_sound_enabled
            {
                match engine.audio().open_system_voice_capture() {
                    Ok(opened) => system_audio = Some(opened),
                    Err(error) => failure(&upstream, "meeting_system_audio", error),
                }
            }
            if processing_changed && !microphone_changed {
                if let Some(input) = microphone.as_mut()
                    && let Err(error) = input.set_processing(wanted.devices.processing)
                {
                    failure(&upstream, "meeting_mic_processing", error);
                }
            }
            applied = Some(wanted);
        }

        if let Some(pending) = permission.as_ref() {
            match pending.decision.try_recv() {
                Ok(true) => {
                    permission = None;
                    let input = applied
                        .as_ref()
                        .and_then(|options| options.devices.input_id.as_deref());
                    let processing = applied
                        .as_ref()
                        .expect("voice options exist while permission is pending")
                        .devices
                        .processing;
                    match engine.audio().open_voice_capture(input, processing) {
                        Ok(mut opened) => {
                            let share_sound = applied
                                .as_ref()
                                .is_some_and(|s| s.devices.share_sound_enabled);
                            if share_sound && let Err(error) = opened.set_system_audio_mix(true) {
                                failure(&upstream, "meeting_system_audio", error);
                            }
                            system_audio = None;
                            microphone = Some(opened);
                            let _ = upstream.try_send(VoiceUpdate::Microphone { enabled: true });
                        }
                        Err(error) => failure(&upstream, "meeting_microphone", error),
                    }
                }
                Err(mpsc::TryRecvError::Empty) if Instant::now() < pending.deadline => {}
                _ => {
                    permission = None;
                    failure(
                        &upstream,
                        "meeting_microphone_permission",
                        "microphone access denied or timed out",
                    );
                }
            }
        }

        for _ in 0..CHANNEL_DEPTH {
            let Ok(packet) = downstream.try_recv() else {
                break;
            };
            if let Some(output) = speaker.as_mut()
                && let Err(error) = output.play_opus(&packet)
                && !reported_playback_failure
            {
                reported_playback_failure = true;
                failure(&upstream, "meeting_playback", error);
            }
        }

        if let Some(input) = microphone.as_mut() {
            match input.next_opus() {
                Ok(Some(packet)) => {
                    if let Ok(permit) = upstream.try_reserve() {
                        let media = MediaPacket {
                            sequence,
                            timestamp: packet.timestamp.wrapping_add(timestamp_offset),
                            marker: first_packet,
                            payload: Bytes::from(packet.payload),
                        };
                        first_packet = false;
                        sequence = sequence.wrapping_add(1);
                        permit.send(VoiceUpdate::Packet {
                            source: VoiceSource::Microphone,
                            media,
                            rms: packet.rms,
                            generation: applied
                                .as_ref()
                                .expect("active microphone settings")
                                .capture_generation,
                        });
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    microphone = None;
                    let _ = upstream.try_send(VoiceUpdate::Microphone { enabled: false });
                    failure(&upstream, "meeting_microphone", error);
                }
            }
        }
        if let Some(input) = system_audio.as_mut() {
            match input.next_opus() {
                Ok(Some(packet)) => {
                    if let Ok(permit) = upstream.try_reserve() {
                        let media = MediaPacket {
                            sequence,
                            timestamp: packet.timestamp.wrapping_add(timestamp_offset),
                            marker: first_packet,
                            payload: Bytes::from(packet.payload),
                        };
                        first_packet = false;
                        sequence = sequence.wrapping_add(1);
                        permit.send(VoiceUpdate::Packet {
                            source: VoiceSource::SystemAudio,
                            media,
                            rms: packet.rms,
                            generation: 0,
                        });
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    system_audio = None;
                    failure(&upstream, "meeting_system_audio", error);
                }
            }
        }
        thread::sleep(TICK);
    }
}

fn microphone_changed(previous: &VoiceSettings, next: &VoiceSettings) -> bool {
    previous.enabled != next.enabled
        || previous.unmuted != next.unmuted
        || previous.input_id != next.input_id
}

fn failure(
    updates: &async_mpsc::Sender<VoiceUpdate>,
    code: &'static str,
    error: impl std::fmt::Display,
) {
    let _ = updates.try_send(VoiceUpdate::Failure {
        code,
        detail: error.to_string(),
    });
}
