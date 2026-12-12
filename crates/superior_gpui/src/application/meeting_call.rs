//! Teams call-session orchestration for the native GPUI application.
//!
//! This module owns live-call signaling and coordinates `webrtc` with the
//! platform media ports exposed by `native-media-engine`.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    future::Future,
    net::SocketAddr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{SyncSender, TrySendError, sync_channel},
    },
    thread,
    time::{Duration, Instant as StdInstant},
};

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use bytes::Bytes;
use serde::Deserialize;
use serde_json::{Value, json};
use superiorteams_media_engine::core::codec::{
    EncodedVideoPacket, EncodedVideoPacketMetadata, EncodedVideoStreamConfig,
    HardwareAccelerationPolicy, VideoCodec, VideoCodecProfile, VideoEncoderConfig,
};
use superiorteams_media_engine::{
    MAX_VIDEO_PREVIEW_PIXELS, NativeMediaEngine, RealtimeVideoDecoder, VideoCaptureRequest,
    VideoCaptureSession, VideoPreviewFrame, VideoSourceId, VideoSourceInfo, VoiceCapture,
    VoicePacket, VoicePlayback, VoiceProcessingSettings, video_preview_pixels,
};
use tokio::{
    net::{UdpSocket, lookup_host},
    sync::{Notify, mpsc, oneshot, watch},
    time::{Instant, sleep_until, timeout},
};

use crate::{
    auth::AuthService,
    errors::AppError,
    infrastructure::remote::{
        meeting_protocol::{self, CallbackLinks, Conversation, MeetingParticipant, MeetingTarget},
        meeting_realtime::{MeetingCallback, MeetingRealtime},
        meeting_rtc::{Codec, ConnectionState, OutboundTrack, RtcPeer, TurnGrant},
        meeting_sdp::{self, OfferPlan, SignaledOffer, to_browser_answer, to_teams_offer},
    },
};

const GRAPH_PROFILE: &str = "https://graph.microsoft.com/v1.0/me?$select=id,displayName";
const GRAPH_RESOURCE: &str = "https://graph.microsoft.com";
const GRAPH_SCOPE: &str = "User.Read";
const IC3_RESOURCE: &str = "https://ic3.teams.office.com";
const IC3_SCOPE: &str = "Teams.AccessAsUser.All";
const EP_CONV: &str = "https://api-emea.flightproxy.teams.microsoft.com/api/v2/epconv";
const FLIGHTPROXY_EP: &str = "https://api.flightproxy.teams.microsoft.com/api/v2/ep";
const DEFAULT_RELAY_HOST: &str = "gateway-eu.az.relay.teams.cloud.microsoft";
const JOIN_TIMEOUT: Duration = Duration::from_secs(60);
const KEEP_ALIVE_TIMEOUT: Duration = Duration::from_secs(8);
const END_CALL_TIMEOUT: Duration = Duration::from_secs(5);
const SCREEN_DECODER_QUEUE_DEPTH: usize = 1;
const MAX_SCREEN_DECODERS: usize = 4;
const MAX_CAMERA_DECODERS: usize = 8;
const REMOTE_VIDEO_FRAME_TIMEOUT: Duration = Duration::from_secs(2);
const PARTICIPANT_PREVIEW_INTERVAL: Duration = Duration::from_millis(66);
const NETWORK_QUALITY_POLL_INTERVAL: Duration = Duration::from_secs(2);
const SPEAKING_ATTACK_PACKETS: u8 = 4;
const SPEAKING_RELEASE: Duration = Duration::from_millis(450);
const LOCAL_SPEAKING_RMS_THRESHOLD: f32 = 0.025;

struct ScreenDecoderWorker {
    sender: SyncSender<ScreenAccessUnit>,
    thread: thread::JoinHandle<()>,
}

struct ScreenAccessUnit {
    annex_b: Bytes,
    rtp_timestamp: u32,
}

enum VoiceIoCommand {
    SetMicrophone(bool, tokio::sync::oneshot::Sender<Result<(), String>>),
    PlayOpus(Vec<u8>),
    Stop,
}

enum VoiceIoEvent {
    Captured(VoicePacket),
    Issue(String),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LocalVideoKind {
    Camera,
    Screen,
}

enum VideoFrameTarget {
    ScreenShare,
    Participant(String),
}

struct LocalVideoWorker {
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

enum LocalVideoEvent {
    Packet {
        kind: LocalVideoKind,
        generation: u64,
        data: Bytes,
        duration: Duration,
        preview: Option<VideoPreviewFrame>,
        timestamp_ms: u64,
    },
}

struct LocalVideoFailure {
    kind: LocalVideoKind,
    generation: u64,
    detail: String,
}

#[derive(Default)]
struct SpeakingActivityTracker {
    participants: HashMap<String, SpeakingActivity>,
}

#[derive(Default)]
struct SpeakingActivity {
    consecutive_voice_packets: u8,
    last_voice_packet: Option<Instant>,
    speaking: bool,
}

impl SpeakingActivityTracker {
    fn observe(&mut self, participant_id: &str, voice: bool, now: Instant) -> Option<bool> {
        let activity = self
            .participants
            .entry(participant_id.to_owned())
            .or_default();
        if voice {
            activity.consecutive_voice_packets =
                activity.consecutive_voice_packets.saturating_add(1);
            activity.last_voice_packet = Some(now);
            if !activity.speaking && activity.consecutive_voice_packets >= SPEAKING_ATTACK_PACKETS {
                activity.speaking = true;
                return Some(true);
            }
        } else {
            activity.consecutive_voice_packets = 0;
        }
        None
    }

    fn expire(&mut self, now: Instant) -> Vec<String> {
        let mut expired = Vec::new();
        for (participant_id, activity) in &mut self.participants {
            if activity.speaking
                && activity
                    .last_voice_packet
                    .is_some_and(|last| now.saturating_duration_since(last) >= SPEAKING_RELEASE)
            {
                activity.speaking = false;
                activity.consecutive_voice_packets = 0;
                expired.push(participant_id.clone());
            }
        }
        expired
    }

    fn clear(&mut self, participant_id: &str) -> bool {
        let Some(activity) = self.participants.get_mut(participant_id) else {
            return false;
        };
        activity.consecutive_voice_packets = 0;
        activity.last_voice_packet = None;
        std::mem::replace(&mut activity.speaking, false)
    }

    fn clear_unavailable(&mut self, available: &HashSet<String>) -> Vec<String> {
        let mut stopped_speakers = Vec::new();
        self.participants.retain(|participant_id, activity| {
            if available.contains(participant_id) {
                true
            } else {
                activity.consecutive_voice_packets = 0;
                activity.last_voice_packet = None;
                if std::mem::replace(&mut activity.speaking, false) {
                    stopped_speakers.push(participant_id.clone());
                }
                false
            }
        });
        stopped_speakers
    }
}

impl LocalVideoWorker {
    fn start(
        kind: LocalVideoKind,
        generation: u64,
        source: VideoSourceId,
        events: mpsc::Sender<LocalVideoEvent>,
        failures: mpsc::UnboundedSender<LocalVideoFailure>,
        media_effects: Option<Arc<native_media_effects::NativeMediaEffects>>,
    ) -> Result<Self, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = stop.clone();
        let (ready_tx, ready_rx) = sync_channel(1);
        let worker = thread::Builder::new()
            .name(match kind {
                LocalVideoKind::Camera => "superior-media-camera".into(),
                LocalVideoKind::Screen => "superior-media-screen".into(),
            })
            .spawn(move || {
                let setup = open_local_video_pipeline(source);
                let (mut capture, first_frame, mut encoder) = match setup {
                    Ok(pipeline) => pipeline,
                    Err(error) => {
                        let _ = ready_tx.send(Err(error));
                        return;
                    }
                };
                if kind == LocalVideoKind::Camera
                    && let Some(effects) = media_effects.as_ref()
                    && let Ok(processor) = effects.create_video_pipeline()
                {
                    let _ = encoder.set_video_processor(Some(Box::new(processor)));
                }
                let video_io = NativeMediaEngine::for_host().realtime_video_io();
                if ready_tx.send(Ok(())).is_err() {
                    let _ = capture.stop();
                    let _ = encoder.finish();
                    return;
                }

                let mut frame = Some(first_frame);
                let mut last_camera_preview_at = None;
                while !worker_stop.load(Ordering::Acquire) {
                    let mut captured_preview = None;
                    let mut preview_timestamp_ms = 0;
                    if let Some(next) = frame.take() {
                        if kind == LocalVideoKind::Camera {
                            if should_publish_participant_preview(
                                &mut last_camera_preview_at,
                                StdInstant::now(),
                            ) {
                                captured_preview = video_io.copy_for_preview(&next).ok();
                                preview_timestamp_ms = next.metadata().timestamp_ns / 1_000_000;
                            }
                        }
                        if let Err(error) = encoder.encode(&next) {
                            let _ = failures.send(LocalVideoFailure {
                                kind,
                                generation,
                                detail: error.to_string(),
                            });
                            break;
                        }
                    } else {
                        match capture.try_next_frame() {
                            Ok(Some(next)) => {
                                if kind == LocalVideoKind::Camera {
                                    if should_publish_participant_preview(
                                        &mut last_camera_preview_at,
                                        StdInstant::now(),
                                    ) {
                                        captured_preview = video_io.copy_for_preview(&next).ok();
                                        preview_timestamp_ms =
                                            next.metadata().timestamp_ns / 1_000_000;
                                    }
                                }
                                if let Err(error) = encoder.encode(&next) {
                                    let _ = failures.send(LocalVideoFailure {
                                        kind,
                                        generation,
                                        detail: error.to_string(),
                                    });
                                    break;
                                }
                            }
                            Ok(None) => thread::sleep(Duration::from_millis(2)),
                            Err(error) => {
                                let _ = failures.send(LocalVideoFailure {
                                    kind,
                                    generation,
                                    detail: error.to_string(),
                                });
                                break;
                            }
                        }
                    }

                    while let Some(packet) = encoder.try_next_packet() {
                        let mut payload = bytes::BytesMut::with_capacity(packet.payload_len());
                        for segment in packet.segments() {
                            payload.extend_from_slice(segment);
                        }
                        let Some(stream_config) = encoder.stream_config() else {
                            let _ = failures.send(LocalVideoFailure {
                                kind,
                                generation,
                                detail: String::from(
                                    "video encoder did not publish its H.264 stream configuration",
                                ),
                            });
                            worker_stop.store(true, Ordering::Release);
                            break;
                        };
                        let payload = match length_prefixed_h264_to_annex_b(
                            &payload,
                            stream_config.nal_unit_length_bytes(),
                        ) {
                            Ok(payload) => payload,
                            Err(detail) => {
                                let _ = failures.send(LocalVideoFailure {
                                    kind,
                                    generation,
                                    detail,
                                });
                                worker_stop.store(true, Ordering::Release);
                                break;
                            }
                        };
                        let duration = Duration::from_nanos(packet.metadata.duration_ns.max(1));
                        let preview = captured_preview.take();
                        match events.try_send(LocalVideoEvent::Packet {
                            kind,
                            generation,
                            data: payload,
                            duration,
                            preview,
                            timestamp_ms: preview_timestamp_ms,
                        }) {
                            Ok(()) | Err(mpsc::error::TrySendError::Full(_)) => {}
                            Err(mpsc::error::TrySendError::Closed(_)) => {
                                worker_stop.store(true, Ordering::Release);
                                break;
                            }
                        }
                    }
                }

                let _ = encoder.finish();
                let _ = capture.stop();
            })
            .map_err(|error| error.to_string())?;

        match ready_rx.recv_timeout(Duration::from_secs(8)) {
            Ok(Ok(())) => Ok(Self {
                stop,
                thread: Some(worker),
            }),
            Ok(Err(error)) => {
                let _ = worker.join();
                Err(error)
            }
            Err(error) => {
                stop.store(true, Ordering::Release);
                let _ = worker.join();
                Err(format!("video capture startup did not complete: {error}"))
            }
        }
    }

    async fn stop(mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.thread.take() {
            let _ = tokio::task::spawn_blocking(move || worker.join()).await;
        }
    }
}

fn open_local_video_pipeline(
    source: VideoSourceId,
) -> Result<
    (
        Box<dyn VideoCaptureSession>,
        superiorteams_media_engine::core::frame::VideoFrame,
        Box<dyn superiorteams_media_engine::RealtimeVideoEncoder>,
    ),
    String,
> {
    let video = NativeMediaEngine::for_host().realtime_video_io();
    let mut capture = video
        .start_capture(VideoCaptureRequest {
            source,
            frames_per_second: 30,
            queue_capacity: 2,
        })
        .map_err(|error| error.to_string())?;
    let startup_deadline = StdInstant::now() + Duration::from_secs(5);
    let first_frame = loop {
        if let Some(frame) = capture
            .try_next_frame()
            .map_err(|error| error.to_string())?
        {
            break frame;
        }
        if StdInstant::now() >= startup_deadline {
            let _ = capture.stop();
            return Err(String::from("video source did not provide a frame in time"));
        }
        thread::sleep(Duration::from_millis(2));
    };
    let format = &first_frame.metadata().format;
    let width = format.width;
    let height = format.height;
    let config = match VideoEncoderConfig::new(
        VideoCodec::H264,
        VideoCodecProfile::H264Baseline,
        width,
        height,
        30,
        1,
        if width >= 1920 || height >= 1080 {
            2_500_000
        } else {
            1_200_000
        },
        60,
        HardwareAccelerationPolicy::PreferHardware,
    ) {
        Ok(config) => config,
        Err(error) => {
            let _ = capture.stop();
            return Err(error.to_string());
        }
    };
    let encoder = match video.open_encoder(config, &first_frame, 3, 4 * 1024 * 1024) {
        Ok(encoder) => encoder,
        Err(error) => {
            let _ = capture.stop();
            return Err(error.to_string());
        }
    };
    Ok((capture, first_frame, encoder))
}

fn length_prefixed_h264_to_annex_b(data: &[u8], length_bytes: u8) -> Result<Bytes, String> {
    let prefix_len = usize::from(length_bytes);
    if !(1..=4).contains(&prefix_len) {
        return Err(String::from(
            "encoder returned an invalid H.264 NAL length size",
        ));
    }
    let mut annex_b = bytes::BytesMut::with_capacity(data.len() + 32);
    let mut cursor = 0;
    while cursor < data.len() {
        if data.len() - cursor < prefix_len {
            return Err(String::from("truncated H.264 NAL length prefix"));
        }
        let mut nalu_len = 0_usize;
        for byte in &data[cursor..cursor + prefix_len] {
            nalu_len = nalu_len
                .checked_mul(256)
                .and_then(|length| length.checked_add(usize::from(*byte)))
                .ok_or_else(|| String::from("H.264 NAL length overflow"))?;
        }
        cursor += prefix_len;
        let end = cursor
            .checked_add(nalu_len)
            .filter(|end| *end <= data.len())
            .ok_or_else(|| String::from("truncated H.264 NAL unit"))?;
        if nalu_len == 0 {
            return Err(String::from("encoder returned an empty H.264 NAL unit"));
        }
        annex_b.extend_from_slice(&[0, 0, 0, 1]);
        annex_b.extend_from_slice(&data[cursor..end]);
        cursor = end;
    }
    if annex_b.is_empty() {
        return Err(String::from("encoder returned an empty H.264 access unit"));
    }
    Ok(annex_b.freeze())
}

async fn start_local_video_worker(
    kind: LocalVideoKind,
    generation: u64,
    source: VideoSourceId,
    events: mpsc::Sender<LocalVideoEvent>,
    failures: mpsc::UnboundedSender<LocalVideoFailure>,
    media_effects: Option<Arc<native_media_effects::NativeMediaEffects>>,
) -> Result<LocalVideoWorker, String> {
    tokio::task::spawn_blocking(move || {
        LocalVideoWorker::start(kind, generation, source, events, failures, media_effects)
    })
    .await
    .map_err(|error| error.to_string())?
}

pub fn discover_screen_share_sources() -> Result<Vec<VideoSourceInfo>, String> {
    let sources = NativeMediaEngine::for_host()
        .realtime_video_io()
        .discover_screen_sources()
        .map_err(|error| error.to_string())?;
    Ok(sources
        .into_iter()
        .filter(|source| {
            source.available && source.kind != superiorteams_media_engine::VideoSourceKind::Camera
        })
        .collect())
}

struct VoiceIoWorker {
    commands: std::sync::mpsc::SyncSender<VoiceIoCommand>,
    events: mpsc::Receiver<VoiceIoEvent>,
    thread: Option<thread::JoinHandle<()>>,
}

impl VoiceIoWorker {
    fn start(
        microphone_id: Option<String>,
        speaker_id: Option<String>,
        media_effects: Option<Arc<native_media_effects::NativeMediaEffects>>,
    ) -> Self {
        let (command_tx, command_rx) = std::sync::mpsc::sync_channel(16);
        let (event_tx, event_rx) = mpsc::channel(8);
        let worker = thread::Builder::new()
            .name("superior-media-voice".into())
            .spawn(move || {
                let engine = NativeMediaEngine::for_host();
                let mut microphone: Option<Box<dyn VoiceCapture>> = None;
                let mut playback: Option<Box<dyn VoicePlayback>> =
                    match engine.audio().open_voice_playback(speaker_id.as_deref()) {
                        Ok(playback) => Some(playback),
                        Err(error) => {
                            let _ = event_tx.try_send(VoiceIoEvent::Issue(error.to_string()));
                            None
                        }
                    };
                if let (Some(effects), Some(playback)) = (media_effects.as_ref(), playback.as_mut())
                {
                    let _ = playback
                        .set_render_reference_sink(Some(effects.audio_render_reference_sink()));
                }

                loop {
                    match command_rx.recv_timeout(Duration::from_millis(5)) {
                        Ok(VoiceIoCommand::Stop) => break,
                        Ok(VoiceIoCommand::SetMicrophone(enabled, reply)) => {
                            let result = if enabled {
                                if microphone.is_some() {
                                    Ok(())
                                } else {
                                    engine
                                        .audio()
                                        .open_voice_capture(
                                            microphone_id.as_deref(),
                                            VoiceProcessingSettings::default(),
                                        )
                                        .map(|mut capture| {
                                            if let Some(effects) = media_effects.as_ref()
                                                && let Ok(processor) =
                                                    effects.create_audio_pipeline()
                                            {
                                                let _ = capture
                                                    .set_audio_processor(Some(Box::new(processor)));
                                            }
                                            microphone = Some(capture);
                                        })
                                        .map_err(|error| error.to_string())
                                }
                            } else {
                                microphone.take();
                                Ok(())
                            };
                            if let Err(error) = &result {
                                let _ = event_tx.try_send(VoiceIoEvent::Issue(error.clone()));
                            }
                            let _ = reply.send(result);
                        }
                        Ok(VoiceIoCommand::PlayOpus(packet)) => {
                            if let Some(playback) = playback.as_mut()
                                && let Err(error) = playback.play_opus(&packet)
                            {
                                let _ = event_tx.try_send(VoiceIoEvent::Issue(error.to_string()));
                            }
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    }

                    if let Some(capture) = microphone.as_mut() {
                        match capture.next_opus() {
                            Ok(Some(packet)) => {
                                let _ = event_tx.try_send(VoiceIoEvent::Captured(packet));
                            }
                            Ok(None) => {}
                            Err(error) => {
                                microphone.take();
                                let _ = event_tx.try_send(VoiceIoEvent::Issue(error.to_string()));
                            }
                        }
                    }
                }
                microphone.take();
                playback.take();
            });
        Self {
            commands: command_tx,
            events: event_rx,
            thread: worker.ok(),
        }
    }

    async fn set_microphone(&self, enabled: bool) -> Result<(), String> {
        let (reply, result) = tokio::sync::oneshot::channel();
        self.commands
            .send(VoiceIoCommand::SetMicrophone(enabled, reply))
            .map_err(|error| error.to_string())?;
        result.await.map_err(|error| error.to_string())?
    }

    fn play_opus(&self, packet: Vec<u8>) {
        let _ = self.commands.try_send(VoiceIoCommand::PlayOpus(packet));
    }

    async fn stop(mut self) {
        let _ = self.commands.send(VoiceIoCommand::Stop);
        if let Some(worker) = self.thread.take() {
            let _ = tokio::task::spawn_blocking(move || worker.join()).await;
        }
    }
}

impl Drop for VoiceIoWorker {
    fn drop(&mut self) {
        let _ = self.commands.try_send(VoiceIoCommand::Stop);
    }
}

#[derive(Debug)]
pub enum MeetingCallCommand {
    Leave,
    AdmitParticipant(String, oneshot::Sender<Result<(), AppError>>),
    DenyParticipant(String, oneshot::Sender<Result<(), AppError>>),
    InviteParticipants(
        Vec<crate::domain::user::DirectoryPerson>,
        oneshot::Sender<Result<(), AppError>>,
    ),
    SetMicrophone(bool),
    SetCamera(bool),
    StartScreenShare(VideoSourceId),
    StopScreenShare,
}

#[derive(Debug, Clone)]
pub struct MeetingCallUpdate {
    pub kind: String,
    pub data: Value,
}

/// Latest native-engine preview frame. Its pixels stay outside the UI element
/// tree until a presentation worker wraps them in a GPUI image.
#[derive(Debug, Clone)]
pub struct MeetingVideoFrame {
    pub preview: VideoPreviewFrame,
    pub timestamp_ms: u64,
    received_at: StdInstant,
}

/// Bounded live update transport. Once the queue fills, only the newest
/// snapshot for each update kind is retained, which is correct for state,
/// roster, network, and media snapshots and places a hard bound on bursts.
#[derive(Clone)]
pub struct MeetingCallUpdateSender {
    sender: mpsc::Sender<MeetingCallUpdate>,
    overflow: Arc<Mutex<HashMap<String, MeetingCallUpdate>>>,
    overflow_ready: Arc<Notify>,
    video_frames: watch::Sender<Option<Arc<MeetingVideoFrame>>>,
    participant_video_frames: watch::Sender<HashMap<String, Arc<MeetingVideoFrame>>>,
}

pub struct MeetingCallUpdateReceiver {
    receiver: mpsc::Receiver<MeetingCallUpdate>,
    overflow: Arc<Mutex<HashMap<String, MeetingCallUpdate>>>,
    overflow_ready: Arc<Notify>,
    ready: VecDeque<MeetingCallUpdate>,
    video_frames: watch::Receiver<Option<Arc<MeetingVideoFrame>>>,
    participant_video_frames: watch::Receiver<HashMap<String, Arc<MeetingVideoFrame>>>,
}

pub fn meeting_call_update_channel(
    capacity: usize,
) -> (MeetingCallUpdateSender, MeetingCallUpdateReceiver) {
    let (sender, receiver) = mpsc::channel(capacity.max(1));
    let overflow = Arc::new(Mutex::new(HashMap::new()));
    let overflow_ready = Arc::new(Notify::new());
    let (video_sender, video_receiver) = watch::channel(None);
    let (participant_video_sender, participant_video_receiver) = watch::channel(HashMap::new());
    (
        MeetingCallUpdateSender {
            sender,
            overflow: overflow.clone(),
            overflow_ready: overflow_ready.clone(),
            video_frames: video_sender,
            participant_video_frames: participant_video_sender,
        },
        MeetingCallUpdateReceiver {
            receiver,
            overflow,
            overflow_ready,
            ready: VecDeque::new(),
            video_frames: video_receiver,
            participant_video_frames: participant_video_receiver,
        },
    )
}

impl MeetingCallUpdateSender {
    pub fn send(&self, update: MeetingCallUpdate) -> Result<(), MeetingCallUpdate> {
        match self.sender.try_send(update) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(update)) => {
                if let Ok(mut overflow) = self.overflow.lock() {
                    overflow.insert(update.kind.clone(), update);
                    self.overflow_ready.notify_one();
                    Ok(())
                } else {
                    Err(update)
                }
            }
            Err(mpsc::error::TrySendError::Closed(update)) => Err(update),
        }
    }

    fn publish_video_frame(&self, preview: VideoPreviewFrame, timestamp_ms: u64) {
        self.video_frames
            .send_replace(Some(Arc::new(MeetingVideoFrame {
                preview,
                timestamp_ms,
                received_at: StdInstant::now(),
            })));
    }

    fn publish_participant_video_frame(
        &self,
        participant_id: &str,
        preview: VideoPreviewFrame,
        timestamp_ms: u64,
    ) {
        let frame = Arc::new(MeetingVideoFrame {
            preview,
            timestamp_ms,
            received_at: StdInstant::now(),
        });
        self.participant_video_frames.send_modify(|frames| {
            frames.insert(participant_id.to_owned(), frame);
        });
    }

    fn remove_participant_video_frame(&self, participant_id: &str) {
        self.participant_video_frames
            .send_if_modified(|frames| frames.remove(participant_id).is_some());
    }

    fn clear_participant_video_frames(&self) {
        self.participant_video_frames.send_replace(HashMap::new());
    }

    fn expire_participant_video_frames(&self, now: StdInstant) {
        self.participant_video_frames.send_if_modified(|frames| {
            let previous_len = frames.len();
            frames.retain(|_, frame| {
                now.duration_since(frame.received_at) < REMOTE_VIDEO_FRAME_TIMEOUT
            });
            frames.len() != previous_len
        });
    }
}

impl MeetingCallUpdateReceiver {
    pub fn latest_video_frame(&self) -> Option<Arc<MeetingVideoFrame>> {
        self.video_frames.borrow().clone()
    }

    pub fn subscribe_video_frames(&self) -> watch::Receiver<Option<Arc<MeetingVideoFrame>>> {
        self.video_frames.clone()
    }

    pub fn subscribe_participant_video_frames(
        &self,
    ) -> watch::Receiver<HashMap<String, Arc<MeetingVideoFrame>>> {
        self.participant_video_frames.clone()
    }

    pub async fn video_frame_changed(&mut self) -> Option<Arc<MeetingVideoFrame>> {
        loop {
            if self.video_frames.changed().await.is_err() {
                return None;
            }
            if let Some(frame) = self.latest_video_frame() {
                return Some(frame);
            }
        }
    }

    pub async fn recv(&mut self) -> Option<MeetingCallUpdate> {
        loop {
            if let Some(update) = self.ready.pop_front() {
                return Some(update);
            }

            let mut latest_by_kind = HashMap::new();
            while let Ok(update) = self.receiver.try_recv() {
                latest_by_kind.insert(update.kind.clone(), update);
            }
            if let Ok(mut overflow) = self.overflow.lock() {
                for (kind, update) in overflow.drain() {
                    latest_by_kind.insert(kind, update);
                }
            }
            self.ready.extend(latest_by_kind.into_values());
            if let Some(update) = self.ready.pop_front() {
                return Some(update);
            }

            tokio::select! {
                update = self.receiver.recv() => match update {
                    Some(update) => self.ready.push_back(update),
                    None => return None,
                },
                _ = self.overflow_ready.notified() => {}
            }
        }
    }
}

pub struct MeetingCall {
    auth: AuthService,
    realtime: MeetingRealtime,
    participant: MeetingParticipant,
    callbacks: CallbackLinks,
    conversation: Conversation,
    target: MeetingTarget,
    roster: Value,
    peer: Option<RtcPeer>,
    offer: Option<SignaledOffer>,
    browser_offer: String,
    remote_h264_parameter_sets: Vec<u8>,
    call_leg: Option<String>,
    keep_alive_deadline: Option<Instant>,
    keep_alive_period: Duration,
    join_deadline: Option<Instant>,
    microphone_enabled: bool,
    camera_enabled: bool,
    computer_audio: bool,
    camera_device_id: Option<String>,
    microphone_device_id: Option<String>,
    speaker_device_id: Option<String>,
    audio_track: OutboundTrack,
    camera_track: OutboundTrack,
    screen_track: OutboundTrack,
    endpoint_state_sequence: u32,
    ended: bool,
}

impl MeetingCall {
    #[allow(clippy::too_many_arguments)]
    pub async fn join(
        auth: AuthService,
        join_url: &str,
        meeting_data: Option<Value>,
        audio_mode: &str,
        camera_enabled: bool,
        camera_device_id: Option<String>,
        microphone_enabled: bool,
        microphone_device_id: Option<String>,
        speaker_device_id: Option<String>,
    ) -> Result<Self, AppError> {
        let operation = crate::startup_trace::next_operation("meeting-join");
        Self::join_with_hub(
            auth,
            crate::infrastructure::remote::teams::AuthzRegionCache::new(),
            None,
            crate::startup_trace::generation(),
            &operation,
            join_url,
            meeting_data,
            audio_mode,
            camera_enabled,
            camera_device_id,
            microphone_enabled,
            microphone_device_id,
            speaker_device_id,
            false,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn join_with_hub(
        auth: AuthService,
        authz_cache: crate::infrastructure::remote::teams::AuthzRegionCache,
        realtime_hub: Option<crate::infrastructure::remote::teams_realtime::RealtimeHubHandle>,
        generation: u64,
        operation: &str,
        join_url: &str,
        meeting_data: Option<Value>,
        audio_mode: &str,
        camera_enabled: bool,
        camera_device_id: Option<String>,
        microphone_enabled: bool,
        microphone_device_id: Option<String>,
        speaker_device_id: Option<String>,
        transfer_other_devices: bool,
    ) -> Result<Self, AppError> {
        if audio_mode != "computer" && audio_mode != "none" {
            return Err(AppError::new(
                "meeting_audio_mode_unavailable",
                "O modo de áudio selecionado não está disponível.",
            ));
        }
        if join_url.trim().is_empty() {
            return Err(AppError::new(
                "meeting_url",
                "O link da reunião não está disponível.",
            ));
        }

        let direct_controller = meeting_data
            .as_ref()
            .and_then(|d| d.get("_conversationController"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let mut target = trace_meeting_phase(generation, operation, "resolve_target", async {
            resolve_target(meeting_data.as_ref(), join_url)
        })
        .await?;

        let call_id = uuid::Uuid::new_v4().to_string();
        let route_prefix = format!("callAgent/{call_id}/");
        let realtime = trace_meeting_phase(
            generation,
            operation,
            "realtime_connect",
            MeetingRealtime::open_multiplexed_or_dedicated(
                auth.clone(),
                authz_cache,
                realtime_hub,
                route_prefix,
            ),
        )
        .await?;
        let graph_client = reqwest::Client::builder()
            .timeout(Duration::from_secs(25))
            .build()
            .map_err(|error| AppError::new("meeting_http", error.to_string()))?;
        let identity = trace_meeting_phase(
            generation,
            operation,
            "identity_lookup",
            load_identity(&auth, &graph_client),
        )
        .await?;
        let participant = MeetingParticipant {
            mri: format!("8:orgid:{}", identity.id),
            display_name: identity.display_name,
            endpoint_id: realtime.endpoint_id.clone(),
            participant_id: uuid::Uuid::new_v4().to_string(),
            language_id: "en-gb".into(),
        };
        let callbacks = CallbackLinks::new(&realtime.surl, &call_id);
        let client =
            TeamsSignalingClient::with_trace(auth.clone(), generation, operation.to_owned());

        let mut peer = open_rtc_peer(&auth, generation, operation).await?;
        let mut subscribed: Option<Conversation> = None;
        // Prepare media before creating remote state. Both join modes keep the
        // same participant, callbacks and signaling chain until teardown.
        let setup = async {
            let audio_track =
                trace_meeting_phase(generation, operation, "audio_track_setup", async {
                    peer.add_track("main-audio", "audio", Codec::Opus)
                        .await
                        .map_err(|error| AppError::new("meeting_audio_track", error.to_string()))
                })
                .await?;
            let camera_track =
                trace_meeting_phase(generation, operation, "camera_track_setup", async {
                    peer.add_track("main-video", "camera", Codec::H264)
                        .await
                        .map_err(|error| AppError::new("meeting_camera_track", error.to_string()))
                })
                .await?;
            trace_meeting_phase(generation, operation, "video_receiver_setup", async {
                for _ in 2..=10 {
                    peer.add_video_receiver().await.map_err(|error| {
                        AppError::new("meeting_video_receiver", error.to_string())
                    })?;
                }
                Ok(())
            })
            .await?;
            let screen_track =
                trace_meeting_phase(generation, operation, "screen_track_setup", async {
                    peer.add_track("applicationsharing-video", "screen", Codec::H264)
                        .await
                        .map_err(|error| AppError::new("meeting_share_track", error.to_string()))
                })
                .await?;
            trace_meeting_phase(generation, operation, "data_channel_setup", async {
                peer.create_channel("main-channel")
                    .await
                    .map_err(|error| AppError::new("meeting_data_channel", error.to_string()))
            })
            .await?;

            let browser_offer =
                trace_meeting_phase(generation, operation, "offer_creation", async {
                    peer.create_offer()
                        .await
                        .map_err(|error| AppError::new("meeting_offer", error.to_string()))
                })
                .await?;
            let plan = OfferPlan {
                screen_share_mids: vec!["11".into()],
                gallery_mids: (2..=10).map(|mid| mid.to_string()).collect(),
                fold_groups: vec![(2..=10).map(|mid| mid.to_string()).collect()],
            };
            let offer = to_teams_offer(&browser_offer, &plan, &mut || {
                (uuid::Uuid::new_v4().as_u128() >> 96) as u32
            })
            .map_err(|error| AppError::new("meeting_offer", error.to_string()))?;
            let media_leg = uuid::Uuid::new_v4().to_string();
            if target.thread_id.is_some() && direct_controller.is_none() {
                let response = trace_meeting_phase(
                    generation,
                    operation,
                    "subscribe_conversation",
                    client.post_json(
                        EP_CONV,
                        meeting_protocol::subscribe_body(&participant, &callbacks, &target),
                    ),
                )
                .await?;
                subscribed =
                    Some(meeting_protocol::conversation_from(&response).map_err(protocol_error)?);
                meeting_protocol::apply_resolution(&mut target, &response)
                    .map_err(protocol_error)?;
            }
            // teams-linux-rs sends a public /meet/ invitation with the media offer
            // directly to epconv. Thread invitations join their resolved controller,
            // while companion/transfer calls with an existing controller post directly to it.
            let endpoint = direct_controller
                .as_deref()
                .or_else(|| {
                    subscribed
                        .as_ref()
                        .map(|conversation| conversation.controller.as_str())
                })
                .unwrap_or(EP_CONV);
            // Keep the existing video modality alongside the reserved camera,
            // gallery and sharing media lines, even while local capture is off.
            let modalities = vec!["Audio".to_owned(), "Video".to_owned()];
            let join_response = trace_meeting_phase(
                generation,
                operation,
                "teams_join_request",
                client.post_json(
                    endpoint,
                    meeting_protocol::join_body(
                        &participant,
                        &callbacks,
                        &target,
                        &offer.sdp,
                        &media_leg,
                        &modalities,
                        !(microphone_enabled && audio_mode == "computer"),
                    ),
                ),
            )
            .await?;
            let conversation = match meeting_protocol::conversation_from(&join_response) {
                Ok(joined) => {
                    let mut conversation = subscribed.clone().unwrap_or_else(|| joined.clone());
                    conversation.controller = joined.controller;
                    conversation.links.extend(joined.links);
                    conversation.chat_thread = joined.chat_thread.or(conversation.chat_thread);
                    conversation.roster = joined.roster.or(conversation.roster);
                    conversation
                }
                Err(_) if subscribed.is_some() && join_response.is_null() => {
                    subscribed.clone().expect("subscribed conversation")
                }
                Err(error) => return Err(protocol_error(error)),
            };
            if transfer_other_devices
                && let Ok(remove_url) = conversation.link("removeParticipant")
            {
                let remove_url = remove_url.to_owned();
                let remove_body =
                    meeting_protocol::remove_other_endpoints_body(&participant, &callbacks);
                let _ = trace_meeting_phase(
                    generation,
                    operation,
                    "transfer_remove_other_endpoints",
                    async {
                        if let Err(err) = client.post_json(&remove_url, remove_body).await {
                            eprintln!(
                                "[meeting-transfer] removeParticipant (other endpoints) warning: {err}"
                            );
                        }
                        Ok(())
                    },
                )
                .await;
            }
            Ok::<_, AppError>((
                audio_track,
                camera_track,
                screen_track,
                browser_offer,
                offer,
                conversation,
                target,
            ))
        }
        .await;
        let (audio_track, camera_track, screen_track, browser_offer, offer, conversation, target) =
            match setup {
                Ok(prepared) => prepared,
                Err(error) => {
                    let _ = peer.close().await;
                    if let Some(conversation) = subscribed
                        && let Ok(url) = conversation.link("leave")
                    {
                        let leave = json!({
                            "participants": {"from": participant.wire()},
                            "conversationTransactionEnd": {"reason":"noError","code":0,"phrase":"ConversationEndNoModalityConnected"},
                            "callTransactionEnd": {"code":487,"subCode":0,"phrase":"CallEndReasonLocalUserInitiated"},
                        });
                        let _ = timeout(END_CALL_TIMEOUT, client.post_json(url, leave)).await;
                    }
                    return Err(error);
                }
            };

        // Media capture and playback use the native media engine. The video
        // tracks are reserved for the camera and screen-share capture ports.
        let computer_audio = audio_mode == "computer";
        let microphone_enabled = microphone_enabled && computer_audio;
        let roster = conversation
            .roster
            .clone()
            .unwrap_or_else(|| json!({"participants": {}}));

        Ok(Self {
            auth,
            realtime,
            participant,
            callbacks,
            conversation,
            target,
            roster,
            peer: Some(peer),
            offer: Some(offer),
            browser_offer,
            remote_h264_parameter_sets: Vec::new(),
            call_leg: None,
            keep_alive_deadline: None,
            keep_alive_period: Duration::from_secs(2700),
            join_deadline: Some(Instant::now() + JOIN_TIMEOUT),
            microphone_enabled,
            camera_enabled,
            computer_audio,
            camera_device_id,
            microphone_device_id,
            speaker_device_id,
            audio_track,
            camera_track,
            screen_track,
            endpoint_state_sequence: 2,
            ended: false,
        })
    }

    pub fn initial_roster(&self) -> Option<Value> {
        Some(self.roster.clone())
    }

    fn invite_participant_request(
        &self,
        people: Vec<crate::domain::user::DirectoryPerson>,
    ) -> Result<(String, Value), AppError> {
        if people.is_empty() || people.len() > 20 {
            return Err(AppError::new(
                "meeting_invite_people",
                "Selecione de 1 a 20 pessoas para convidar.",
            ));
        }

        let mut invitees = Vec::with_capacity(people.len());
        for person in people {
            let id = uuid::Uuid::parse_str(person.id.trim()).map_err(|_| {
                AppError::new(
                    "meeting_invite_person",
                    "A pessoa selecionada não tem um ID válido.",
                )
            })?;
            let display_name = person.display_name.as_deref().unwrap_or_default().trim();
            if display_name.is_empty() || display_name.chars().count() > 200 {
                return Err(AppError::new(
                    "meeting_invite_person",
                    "A pessoa selecionada não tem um nome válido.",
                ));
            }
            let mut invitee = json!({
                "id": format!("8:orgid:{id}"),
                "displayName": display_name,
                "participantId": uuid::Uuid::new_v4().to_string(),
            });
            invitee["invitationPreferences"] = json!({
                "requestedMeetingRoles": ["presenter"]
            });
            invitees.push(invitee);
        }

        let url = self
            .conversation
            .link("addParticipant")
            .map_err(protocol_error)?
            .to_owned();
        // The Tauri meeting flow invites people through addParticipant with
        // no groupChat payload. A meeting's conversation thread is not a chat
        // group invitation target.
        let group_chat = Value::Null;
        let meeting_info = match (&self.target.organizer_id, &self.target.tenant_id) {
            (Some(organizer), Some(tenant)) => {
                json!({"invitationData": {"meetingInfo": {
                    "organizerId": organizer,
                    "tenantId": tenant
                }}})
            }
            _ => json!({}),
        };
        let body = json!({
            "disableUnmute": false,
            "participants": {"from": self.participant.wire(), "to": invitees},
            "participantInvitationData": meeting_info,
            "replacementDetails": null,
            "groupContext": null,
            "groupChat": group_chat,
            "links": {
                "addParticipantSuccess": self.callbacks.conversation("addParticipantSuccess"),
                "addParticipantFailure": self.callbacks.conversation("addParticipantFailure"),
            },
        });
        Ok((url, body))
    }

    fn admit_participant_request(&self, participant_id: &str) -> Result<(String, Value), AppError> {
        let participant_id = participant_id.trim();
        if participant_id.is_empty()
            || participant_id.len() > 512
            || participant_id.chars().any(char::is_control)
            || participant_id.eq_ignore_ascii_case(&self.participant.mri)
        {
            return Err(AppError::new(
                "meeting_admission_target",
                "O participante selecionado não pode ser admitido.",
            ));
        }
        let roster_participant = self
            .roster
            .get("participants")
            .or_else(|| self.roster.pointer("/roster/participants"))
            .and_then(Value::as_object)
            .and_then(|participants| participants.get(participant_id))
            .ok_or_else(|| {
                AppError::new(
                    "meeting_admission_target",
                    "O participante não está mais aguardando no lobby.",
                )
            })?;
        if meeting_protocol::participant_admission_state(roster_participant) != Some(true) {
            return Err(AppError::new(
                "meeting_admission_target",
                "O participante não está mais aguardando no lobby.",
            ));
        }

        let url = if let Some(link) = self.conversation.links.get("admit") {
            link.clone()
        } else {
            let mut controller = url::Url::parse(&self.conversation.controller).map_err(|_| {
                AppError::new(
                    "meeting_signaling_url",
                    "O controlador da reunião não forneceu um endpoint de admissão válido.",
                )
            })?;
            let path = controller.path().trim_end_matches('/');
            if path.is_empty() {
                return Err(AppError::new(
                    "meeting_signaling_url",
                    "O controlador da reunião não forneceu um endpoint de admissão válido.",
                ));
            }
            controller.set_path(&format!("{path}/admit"));
            controller.to_string()
        };
        let body = json!({
            "participants": {
                "from": self.participant.wire(),
                "to": [{"id": participant_id}],
            },
            "links": {
                "admitFailure": self.callbacks.conversation("admitParticipantFailure"),
                "admitSuccess": self.callbacks.conversation("admitParticipantSuccess"),
            },
            "debugContent": {"causeId": uuid::Uuid::new_v4().to_string()},
        });
        Ok((url, body))
    }

    fn deny_lobby_participant_request(
        &self,
        participant_id: &str,
    ) -> Result<(String, Value), AppError> {
        let participant_id = participant_id.trim();
        if participant_id.is_empty()
            || participant_id.len() > 512
            || participant_id.chars().any(char::is_control)
            || participant_id.eq_ignore_ascii_case(&self.participant.mri)
        {
            return Err(AppError::new(
                "meeting_denial_target",
                "O participante selecionado não pode ser removido do lobby.",
            ));
        }
        let roster_participant = self
            .roster
            .get("participants")
            .or_else(|| self.roster.pointer("/roster/participants"))
            .and_then(Value::as_object)
            .and_then(|participants| participants.get(participant_id))
            .ok_or_else(|| {
                AppError::new(
                    "meeting_denial_target",
                    "O participante não está mais aguardando no lobby.",
                )
            })?;
        if meeting_protocol::participant_admission_state(roster_participant) != Some(true) {
            return Err(AppError::new(
                "meeting_denial_target",
                "O participante não está mais aguardando no lobby.",
            ));
        }

        let details = roster_participant
            .get("details")
            .or_else(|| roster_participant.get("user"))
            .unwrap_or(roster_participant);
        let display_name = details
            .get("displayName")
            .or_else(|| details.get("name"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        let url = self
            .conversation
            .link("removeParticipant")
            .map_err(protocol_error)?
            .to_owned();
        let body = meeting_protocol::deny_lobby_participant_body(
            &self.participant,
            participant_id,
            display_name,
            &self.callbacks,
        );
        Ok((url, body))
    }

    /// Owns the live event pump until Teams ends the call or the user leaves.
    pub async fn run(
        mut self,
        mut commands: mpsc::UnboundedReceiver<MeetingCallCommand>,
        updates: MeetingCallUpdateSender,
        media_effects: Option<Arc<native_media_effects::NativeMediaEffects>>,
    ) -> Result<(), AppError> {
        // A prejoin cancellation drops the command sender while signaling is
        // still being prepared. Release the remote leg before starting capture.
        if commands.is_closed() {
            self.close().await;
            return Ok(());
        }
        let _ = updates.send(MeetingCallUpdate {
            kind: "state".into(),
            data: json!({"value":"connecting"}),
        });
        if let Some(roster) = self.initial_roster() {
            let _ = updates.send(MeetingCallUpdate {
                kind: "roster".into(),
                data: roster,
            });
        }
        let mut screen_decoders: HashMap<u32, ScreenDecoderWorker> = HashMap::new();
        let mut screen_track_sources: HashMap<String, u32> = HashMap::new();
        let mut screen_tracks: HashSet<String> = HashSet::new();
        let mut camera_decoders: HashMap<u32, ScreenDecoderWorker> = HashMap::new();
        let mut camera_track_sources: HashMap<String, u32> = HashMap::new();
        updates.clear_participant_video_frames();
        let (video_events_tx, mut video_events) = mpsc::channel(4);
        let (video_failures_tx, mut video_failures) = mpsc::unbounded_channel();
        let mut camera_worker: Option<LocalVideoWorker> = None;
        let mut screen_worker: Option<LocalVideoWorker> = None;
        let mut local_camera_generation = 0_u64;
        let mut local_screen_generation = 0_u64;
        let mut local_camera_enabled = false;
        let mut local_screen_active = false;
        let mut voice_worker = self.computer_audio.then(|| {
            VoiceIoWorker::start(
                self.microphone_device_id.clone(),
                self.speaker_device_id.clone(),
                media_effects.clone(),
            )
        });
        if self.microphone_enabled {
            let result = voice_worker
                .as_ref()
                .expect("computer audio worker")
                .set_microphone(true)
                .await;
            if let Err(error) = result {
                self.microphone_enabled = false;
                let _ = self.set_microphone(false).await;
                let _ = updates.send(MeetingCallUpdate {
                    kind: "issue".into(),
                    data: json!({"code":"meeting_request","detail":error}),
                });
            }
        }
        if self.camera_enabled {
            local_camera_generation = local_camera_generation.wrapping_add(1);
            let source = self
                .camera_device_id
                .as_deref()
                .filter(|id| !id.is_empty())
                .map(|id| VideoSourceId::Camera(id.to_owned()))
                .unwrap_or(VideoSourceId::DefaultCamera);
            match start_local_video_worker(
                LocalVideoKind::Camera,
                local_camera_generation,
                source,
                video_events_tx.clone(),
                video_failures_tx.clone(),
                media_effects.clone(),
            )
            .await
            {
                Ok(worker) => {
                    camera_worker = Some(worker);
                    local_camera_enabled = true;
                }
                Err(detail) => {
                    let _ = updates.send(MeetingCallUpdate {
                        kind: "issue".into(),
                        data: json!({"code":"meeting_camera","detail":detail}),
                    });
                }
            }
        }
        self.camera_enabled = local_camera_enabled;
        self.set_local_camera_enabled(local_camera_enabled, &updates);
        self.set_local_participant_muted(!self.microphone_enabled, &updates);
        let _ = updates.send(MeetingCallUpdate {
            kind: "mediaState".into(),
            data: json!({
                "microphoneEnabled": self.microphone_enabled,
                "cameraEnabled": local_camera_enabled,
            }),
        });
        let local_participant_id = self.participant.mri.clone();
        let loop_result = async {
            let mut screen_source_ids = screen_sources_from_roster(&self.roster);
            let mut video_source_participants = video_sources_from_roster(&self.roster);
            let mut audio_source_participants = audio_sources_from_roster(&self.roster);
            let mut traced_video_mapping_states = HashSet::new();
            crate::startup_trace::meeting_event(
                "meeting_video_roster_sources",
                crate::startup_trace::generation(),
                "meeting-video",
                &format!("source_count={}", video_source_participants.len()),
            );
            let mut speaking_activity = SpeakingActivityTracker::default();
            let mut speaking_expiry = tokio::time::interval(Duration::from_millis(100));
            speaking_expiry.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut video_expiry = tokio::time::interval(Duration::from_millis(500));
            video_expiry.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut network_quality_poll =
                tokio::time::interval(NETWORK_QUALITY_POLL_INTERVAL);
            network_quality_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
            let call_leg_due = self.keep_alive_deadline.unwrap_or_else(Instant::now);
            let join_due = self.join_deadline.unwrap_or_else(Instant::now);
            tokio::select! {
                command = commands.recv() => match command {
                    Some(MeetingCallCommand::Leave) | None => break,
                    Some(MeetingCallCommand::AdmitParticipant(participant_id, reply)) => {
                        match self.admit_participant_request(&participant_id) {
                            Ok((url, body)) => {
                                let client = TeamsSignalingClient::new(self.auth.clone());
                                tokio::spawn(async move {
                                    let result = client.post_json(&url, body).await.map(|_| ());
                                    let _ = reply.send(result);
                                });
                            }
                            Err(error) => {
                                let _ = reply.send(Err(error));
                            }
                        }
                    }
                    Some(MeetingCallCommand::DenyParticipant(participant_id, reply)) => {
                        match self.deny_lobby_participant_request(&participant_id) {
                            Ok((url, body)) => {
                                let client = TeamsSignalingClient::new(self.auth.clone());
                                tokio::spawn(async move {
                                    let result = client.post_json(&url, body).await.map(|_| ());
                                    let _ = reply.send(result);
                                });
                            }
                            Err(error) => {
                                let _ = reply.send(Err(error));
                            }
                        }
                    }
                    Some(MeetingCallCommand::InviteParticipants(people, reply)) => {
                        match self.invite_participant_request(people) {
                            Ok((url, body)) => {
                                let client = TeamsSignalingClient::new(self.auth.clone());
                                tokio::spawn(async move {
                                    let result = client.post_json(&url, body).await.map(|_| ());
                                    let _ = reply.send(result);
                                });
                            }
                            Err(error) => {
                                let _ = reply.send(Err(error));
                            }
                        }
                    }
                    Some(MeetingCallCommand::SetMicrophone(enabled)) => {
                        let previous_enabled = self.microphone_enabled;
                        let media_result = match voice_worker.as_ref() {
                            Some(worker) => worker.set_microphone(enabled).await,
                            None if enabled => Err(String::from("computer audio is unavailable for this meeting")),
                            None => Ok(()),
                        };
                        let result = match media_result {
                            Ok(()) => self.set_microphone(enabled).await,
                            Err(error) => Err(AppError::new("meeting_microphone", error)),
                        };
                        if let Err(error) = result {
                            if previous_enabled != enabled
                                && let Some(worker) = voice_worker.as_ref()
                                && let Err(rollback_error) = worker.set_microphone(previous_enabled).await
                            {
                                let _ = updates.send(MeetingCallUpdate {
                                    kind: "issue".into(),
                                    data: json!({"code":"meeting_microphone","detail":rollback_error}),
                                });
                            }
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "issue".into(),
                                data: json!({"code":error.code,"detail":error.message}),
                            });
                        } else {
                            if !enabled && speaking_activity.clear(&local_participant_id) {
                                self.set_participant_speaking(
                                    &local_participant_id,
                                    false,
                                    &updates,
                                );
                            }
                            self.set_local_participant_muted(!enabled, &updates);
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "mediaState".into(),
                                data: json!({"microphoneEnabled":self.microphone_enabled}),
                            });
                        }
                    }
                    Some(MeetingCallCommand::SetCamera(enabled)) => {
                        if enabled {
                            updates.remove_participant_video_frame(&local_participant_id);
                        }
                        let result = if enabled && !local_camera_enabled {
                            local_camera_generation = local_camera_generation.wrapping_add(1);
                            let source = self
                                .camera_device_id
                                .as_deref()
                                .filter(|id| !id.is_empty())
                                .map(|id| VideoSourceId::Camera(id.to_owned()))
                                .unwrap_or(VideoSourceId::DefaultCamera);
                            match start_local_video_worker(
                                LocalVideoKind::Camera,
                                local_camera_generation,
                                source,
                                video_events_tx.clone(),
                                video_failures_tx.clone(),
                                media_effects.clone(),
                            )
                            .await
                            {
                                Ok(worker) => {
                                    camera_worker = Some(worker);
                                    local_camera_enabled = true;
                                    Ok(())
                                }
                                Err(error) => Err(error),
                            }
                        } else if !enabled && local_camera_enabled {
                            local_camera_generation = local_camera_generation.wrapping_add(1);
                            if let Some(worker) = camera_worker.take() {
                                worker.stop().await;
                            }
                            local_camera_enabled = false;
                            Ok(())
                        } else {
                            Ok(())
                        };
                        self.camera_enabled = local_camera_enabled;
                        self.set_local_camera_enabled(local_camera_enabled, &updates);
                        if !local_camera_enabled {
                            updates.remove_participant_video_frame(&local_participant_id);
                        }
                        if let Err(detail) = result {
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "issue".into(),
                                data: json!({"code":"meeting_camera","detail":detail}),
                            });
                        }
                        let _ = updates.send(MeetingCallUpdate {
                            kind: "mediaState".into(),
                            data: json!({
                                "microphoneEnabled": self.microphone_enabled,
                                "cameraEnabled": local_camera_enabled,
                            }),
                        });
                    }
                    Some(MeetingCallCommand::StopScreenShare) => {
                        local_screen_generation = local_screen_generation.wrapping_add(1);
                        if let Some(worker) = screen_worker.take() {
                            worker.stop().await;
                        }
                        local_screen_active = false;
                        let _ = updates.send(MeetingCallUpdate {
                            kind: "screenShare".into(),
                            data: json!({"active": !screen_decoders.is_empty()}),
                        });
                    }
                    Some(MeetingCallCommand::StartScreenShare(source)) => {
                        local_screen_generation = local_screen_generation.wrapping_add(1);
                        if let Some(worker) = screen_worker.take() {
                            worker.stop().await;
                        }
                        local_screen_active = false;
                        let result = start_local_video_worker(
                            LocalVideoKind::Screen,
                            local_screen_generation,
                            source,
                            video_events_tx.clone(),
                            video_failures_tx.clone(),
                            None,
                        )
                        .await
                        .map(|worker| {
                            screen_worker = Some(worker);
                            local_screen_active = true;
                        });
                        if let Err(detail) = result {
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "issue".into(),
                                data: json!({"code":"meeting_screen_share","detail":detail}),
                            });
                        }
                        let _ = updates.send(MeetingCallUpdate {
                            kind: "screenShare".into(),
                            data: json!({"active": local_screen_active || !screen_decoders.is_empty()}),
                        });
                    }
                },
                voice_event = async {
                    match voice_worker.as_mut() {
                        Some(worker) => worker.events.recv().await,
                        None => std::future::pending().await,
                    }
                } => {
                    match voice_event {
                        Some(VoiceIoEvent::Captured(packet)) if self.microphone_enabled => {
                            let speaking = local_voice_activity_detected(
                                self.microphone_enabled,
                                packet.voice_detected,
                                packet.microphone_rms,
                            );
                            if let Some(is_speaking) = speaking_activity.observe(
                                &local_participant_id,
                                speaking,
                                Instant::now(),
                            ) {
                                self.set_participant_speaking(
                                    &local_participant_id,
                                    is_speaking,
                                    &updates,
                                );
                            }
                            if let Err(error) = self.audio_track.write_sample(
                                Bytes::from(packet.payload),
                                Instant::now().into(),
                                Duration::from_millis(20),
                            ).await {
                                let _ = updates.send(MeetingCallUpdate {
                                    kind: "issue".into(),
                                    data: json!({"code":"meeting_transport","detail":error.to_string()}),
                                });
                            }
                        }
                        Some(VoiceIoEvent::Issue(error)) => {
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "issue".into(),
                                data: json!({"code":"meeting_request","detail":error}),
                            });
                        }
                        _ => {}
                    }
                },
                video_event = video_events.recv() => {
                    match video_event {
                        Some(LocalVideoEvent::Packet { kind, generation, data, duration, preview, timestamp_ms }) => {
                            let generation_is_current = match kind {
                                LocalVideoKind::Camera => {
                                    generation == local_camera_generation && local_camera_enabled
                                }
                                LocalVideoKind::Screen => {
                                    generation == local_screen_generation && local_screen_active
                                }
                            };
                            if !generation_is_current {
                                continue;
                            }
                            let track = match kind {
                                LocalVideoKind::Camera => &self.camera_track,
                                LocalVideoKind::Screen => &self.screen_track,
                            };
                            if let Err(error) = track
                                .write_sample(data, StdInstant::now(), duration)
                                .await
                            {
                                let _ = updates.send(MeetingCallUpdate {
                                    kind: "issue".into(),
                                    data: json!({"code":"meeting_transport","detail":error.to_string()}),
                                });
                            } else if kind == LocalVideoKind::Camera
                                && local_camera_enabled
                                && let Some(preview) = preview
                            {
                                updates.publish_participant_video_frame(
                                    &local_participant_id,
                                    preview,
                                    timestamp_ms,
                                );
                            }
                        }
                        None => {}
                    }
                },
                video_failure = video_failures.recv() => {
                    if let Some(LocalVideoFailure { kind, generation, detail }) = video_failure {
                        let generation_is_current = match kind {
                            LocalVideoKind::Camera => generation == local_camera_generation,
                            LocalVideoKind::Screen => generation == local_screen_generation,
                        };
                        if !generation_is_current {
                            continue;
                        }
                        match kind {
                            LocalVideoKind::Camera => {
                                local_camera_generation = local_camera_generation.wrapping_add(1);
                                if let Some(worker) = camera_worker.take() {
                                    worker.stop().await;
                                }
                                local_camera_enabled = false;
                                self.camera_enabled = false;
                                self.set_local_camera_enabled(false, &updates);
                                updates.remove_participant_video_frame(&local_participant_id);
                                let _ = updates.send(MeetingCallUpdate {
                                    kind: "mediaState".into(),
                                    data: json!({"microphoneEnabled":self.microphone_enabled,"cameraEnabled":false}),
                                });
                            }
                            LocalVideoKind::Screen => {
                                local_screen_generation = local_screen_generation.wrapping_add(1);
                                if let Some(worker) = screen_worker.take() {
                                    worker.stop().await;
                                }
                                local_screen_active = false;
                                let _ = updates.send(MeetingCallUpdate {
                                    kind: "screenShare".into(),
                                    data: json!({"active":!screen_decoders.is_empty()}),
                                });
                            }
                        }
                        let _ = updates.send(MeetingCallUpdate {
                            kind: "issue".into(),
                            data: json!({
                                "code": if kind == LocalVideoKind::Camera { "meeting_camera" } else { "meeting_screen_share" },
                                "detail": detail
                            }),
                        });
                    }
                },
                transport = async { self.peer.as_mut().expect("live RTC peer").next_event().await } => {
                    let transport = transport.map_err(|error| AppError::new("meeting_transport", error.to_string()))?;
                    match transport {
                        crate::infrastructure::remote::meeting_rtc::Event::Connection(state) => {
                            let (value, terminal) = match state {
                                ConnectionState::Connecting => ("connecting", false),
                                ConnectionState::Connected => ("connected", false),
                                ConnectionState::Disconnected => ("reconnecting", false),
                                ConnectionState::Failed => ("failed", true),
                                ConnectionState::Closed => ("ended", true),
                            };
                            if state == ConnectionState::Connected {
                                self.join_deadline = None;
                            }
                            if matches!(state, ConnectionState::Connected | ConnectionState::Failed) {
                                self.peer.as_ref().expect("live RTC peer").trace_transport().await;
                            }
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "state".into(),
                                data: json!({"value":value}),
                            });
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "network".into(),
                                // No quality metric is substituted until the
                                // Teams route exposes verified RTT/loss values.
                                data: json!({"connectionState":value,"rttMs":null,"packetLoss":null,"bitrateKbps":null}),
                            });
                            if state == ConnectionState::Failed {
                                return Err(AppError::new("meeting_transport", "A conexão de mídia WebRTC falhou."));
                            }
                            if terminal { break; }
                        }
                        crate::infrastructure::remote::meeting_rtc::Event::VideoAccessUnit { track_id, source_id, timestamp, annex_b }
                        | crate::infrastructure::remote::meeting_rtc::Event::ScreenShareAccessUnit { track_id, source_id, timestamp, annex_b } => {
                            // The roster's published mediaStreams sourceId is
                            // the authoritative Teams signal for screen share.
                            // The SDP track label is only a useful fallback.
                            let is_screen = screen_source_ids.contains(&source_id)
                                || screen_tracks.contains(&track_id);
                            if !is_screen {
                                let mapped_participant = video_source_participants
                                    .get(&source_id)
                                    .map(|participant_id| {
                                        crate::startup_trace::short_hash(participant_id)
                                    });
                                if traced_video_mapping_states.insert((
                                    source_id,
                                    mapped_participant.clone(),
                                )) {
                                    crate::startup_trace::meeting_event(
                                        "meeting_video_source_mapping",
                                        crate::startup_trace::generation(),
                                        "meeting-video",
                                        &format!(
                                            "source_hash={} mapped={} participant_hash={}",
                                            crate::startup_trace::short_hash(
                                                &source_id.to_string()
                                            ),
                                            mapped_participant.is_some(),
                                            mapped_participant.as_deref().unwrap_or("none")
                                        ),
                                    );
                                }
                                let Some(participant_id) =
                                    video_source_participants.get(&source_id).cloned()
                                else {
                                    continue;
                                };
                                camera_track_sources.insert(track_id, source_id);
                                if !camera_decoders.contains_key(&source_id)
                                    && camera_decoders.len() >= MAX_CAMERA_DECODERS
                                {
                                    continue;
                                }
                                if let std::collections::hash_map::Entry::Vacant(entry) =
                                    camera_decoders.entry(source_id)
                                {
                                    let (sender, receiver) =
                                        sync_channel(SCREEN_DECODER_QUEUE_DEPTH);
                                    let parameter_sets = self.remote_h264_parameter_sets.clone();
                                    let worker_updates = updates.clone();
                                    let worker_participant_id = participant_id.clone();
                                    let worker = match thread::Builder::new()
                                        .name(format!("teams-camera-decode-{source_id}"))
                                        .spawn(move || {
                                            screen_decoder_worker(
                                                receiver,
                                                parameter_sets,
                                                worker_updates,
                                                VideoFrameTarget::Participant(worker_participant_id),
                                            )
                                        })
                                    {
                                        Ok(thread) => ScreenDecoderWorker { sender, thread },
                                        Err(_) => continue,
                                    };
                                    entry.insert(worker);
                                }
                                let Some(worker) = camera_decoders.get(&source_id) else {
                                    continue;
                                };
                                match worker.sender.try_send(ScreenAccessUnit {
                                    annex_b,
                                    rtp_timestamp: timestamp,
                                }) {
                                    Ok(()) | Err(TrySendError::Full(_)) => {}
                                    Err(TrySendError::Disconnected(_)) => {
                                        camera_decoders.remove(&source_id);
                                    }
                                }
                                continue;
                            }
                            screen_track_sources.insert(track_id.clone(), source_id);
                            if !screen_decoders.contains_key(&source_id)
                                && screen_decoders.len() >= MAX_SCREEN_DECODERS
                            {
                                continue;
                            }
                            let worker = match screen_decoders.entry(source_id) {
                                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                                std::collections::hash_map::Entry::Vacant(entry) => {
                                    let (sender, receiver) = sync_channel(SCREEN_DECODER_QUEUE_DEPTH);
                                    let parameter_sets = self.remote_h264_parameter_sets.clone();
                                    let worker_updates = updates.clone();
                                    let worker = match thread::Builder::new()
                                        .name(format!("teams-screen-decode-{source_id}"))
                                        .spawn(move || screen_decoder_worker(receiver, parameter_sets, worker_updates, VideoFrameTarget::ScreenShare))
                                    {
                                        Ok(thread) => ScreenDecoderWorker { sender, thread },
                                        Err(_error) => {
                                            let _ = updates.send(MeetingCallUpdate { kind: "issue".into(), data: json!({"code":"meeting_request"}) });
                                            continue;
                                        }
                                    };
                                    entry.insert(worker)
                                }
                            };
                            match worker.sender.try_send(ScreenAccessUnit { annex_b, rtp_timestamp: timestamp }) {
                                Ok(()) | Err(TrySendError::Full(_)) => {}
                                Err(TrySendError::Disconnected(_)) => {
                                    screen_decoders.remove(&source_id);
                                }
                            }
                        }
                        crate::infrastructure::remote::meeting_rtc::Event::TrackOpened { track_id, codec, screen_share } => {
                            if screen_share {
                                screen_tracks.insert(track_id.clone());
                            }
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "track".into(),
                                data: json!({"trackId":track_id,"codec":format!("{codec:?}"),"screenShareHint":screen_share}),
                            });
                        }
                        crate::infrastructure::remote::meeting_rtc::Event::TrackClosed(track_id) => {
                            screen_tracks.remove(&track_id);
                            if let Some(source_id) = camera_track_sources.remove(&track_id)
                                && !camera_track_sources.values().any(|active| *active == source_id)
                            {
                                if let Some(worker) = camera_decoders.remove(&source_id) {
                                    let ScreenDecoderWorker { sender, thread } = worker;
                                    drop(sender);
                                    let _ = tokio::task::spawn_blocking(move || thread.join()).await;
                                }
                                if let Some(participant_id) =
                                    video_source_participants.get(&source_id)
                                    && !camera_track_sources.values().any(|active_source| {
                                        video_source_participants.get(active_source)
                                            == Some(participant_id)
                                    })
                                {
                                    updates.remove_participant_video_frame(participant_id);
                                }
                            }
                            if let Some(source_id) = screen_track_sources.remove(&track_id) {
                                if !screen_track_sources.values().any(|active| *active == source_id) {
                                    if let Some(worker) = screen_decoders.remove(&source_id) {
                                        let ScreenDecoderWorker { sender, thread } = worker;
                                        drop(sender);
                                        let _ = tokio::task::spawn_blocking(move || thread.join()).await;
                                    }
                                }
                                if screen_decoders.is_empty() {
                                    let _ = updates.send(MeetingCallUpdate {
                                        kind: "screenShare".into(),
                                        data: json!({"active":local_screen_active}),
                                    });
                                }
                            }
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "trackClosed".into(),
                                data: json!({"trackId":track_id}),
                            });
                        }
                        crate::infrastructure::remote::meeting_rtc::Event::Media { track_id, packet } => {
                            if let Some(participant_id) = audio_source_participants.get(&packet.source_id) {
                                let voice_activity = remote_voice_activity_allowed(
                                    roster_participant_muted(&self.roster, participant_id),
                                    packet.audio_level.map(|level| level.voice),
                                );
                                if let Some(is_speaking) = speaking_activity.observe(
                                    participant_id,
                                    voice_activity,
                                    Instant::now(),
                                ) {
                                    self.set_participant_speaking(participant_id, is_speaking, &updates);
                                }
                            }
                            if let Some(worker) = voice_worker.as_ref() {
                                worker.play_opus(packet.payload.to_vec());
                            }
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "remoteAudioPacket".into(),
                                data: json!({"trackId":track_id,"byteCount":packet.payload.len(),"timestamp":packet.timestamp}),
                            });
                        }
                        _ => {}
                    }
                },
                _ = speaking_expiry.tick() => {
                    let now = Instant::now();
                    for participant_id in speaking_activity.expire(now) {
                        self.set_participant_speaking(&participant_id, false, &updates);
                    }
                }
                _ = video_expiry.tick() => {
                    updates.expire_participant_video_frames(StdInstant::now());
                }
                _ = network_quality_poll.tick() => {
                    let qualities = self.peer.as_ref()
                        .expect("live RTC peer")
                        .stream_quality_snapshot()
                        .await;
                    let mut source_participants = audio_source_participants.clone();
                    source_participants.extend(video_source_participants.iter().map(|(source, id)| (*source, id.clone())));
                    let mut participant_levels: HashMap<String, u8> = HashMap::new();
                    for quality in qualities.inbound {
                        let Some(participant_id) = source_participants.get(&quality.source_id) else {
                            continue;
                        };
                        let Some(level) = network_quality_level(quality.jitter_ms, quality.packet_loss_percent) else {
                            continue;
                        };
                        participant_levels
                            .entry(participant_id.clone())
                            .and_modify(|existing| *existing = (*existing).min(level))
                            .or_insert(level);
                    }
                    participant_levels.remove(&local_participant_id);
                    if let Some(level) = aggregate_network_quality(qualities.outbound.iter().map(
                        |quality| (quality.jitter_ms, quality.packet_loss_percent),
                    )) {
                        participant_levels.insert(local_participant_id.clone(), level);
                    }
                    let participant_ids = self.roster
                        .get("participants")
                        .and_then(Value::as_object)
                        .map(|participants| participants.keys().cloned().collect::<Vec<_>>())
                        .unwrap_or_default();
                    for participant_id in participant_ids {
                        self.set_participant_connection_quality(
                            &participant_id,
                            participant_levels.get(&participant_id).copied(),
                            &updates,
                        );
                    }
                }
                callback = self.realtime.callbacks.recv() => {
                    let Some(callback) = callback else {
                        return Err(AppError::new("meeting_signaling_closed", "O canal de sinalização da chamada foi encerrado."));
                    };
                    let in_lobby = callback.body.pointer("/callAcceptance/callState").and_then(Value::as_str) == Some("inLobby");
                    self.handle_callback(callback, &updates).await?;
                    screen_source_ids = screen_sources_from_roster(&self.roster);
                    let next_video_source_participants = video_sources_from_roster(&self.roster);
                    let video_source_mapping_changed =
                        video_source_participants != next_video_source_participants;
                    let previous_video_source_participants = std::mem::replace(
                        &mut video_source_participants,
                        next_video_source_participants,
                    );
                    if video_source_mapping_changed {
                        crate::startup_trace::meeting_event(
                            "meeting_video_roster_sources",
                            crate::startup_trace::generation(),
                            "meeting-video",
                            &format!("source_count={}", video_source_participants.len()),
                        );
                    }
                    audio_source_participants = audio_sources_from_roster(&self.roster);
                    let mut available_speakers = audio_source_participants
                        .values()
                        .filter(|participant_id| {
                            roster_participant_muted(&self.roster, participant_id) == Some(false)
                        })
                        .cloned()
                        .collect::<HashSet<_>>();
                    if self.microphone_enabled {
                        available_speakers.insert(local_participant_id.clone());
                    }
                    for participant_id in speaking_activity.clear_unavailable(&available_speakers) {
                        self.set_participant_speaking(&participant_id, false, &updates);
                    }
                    let stale_camera_sources = camera_decoders
                        .keys()
                        .filter(|source_id| !video_source_participants.contains_key(source_id))
                        .copied()
                        .collect::<Vec<_>>();
                    for source_id in stale_camera_sources {
                        if let Some(participant_id) = previous_video_source_participants
                            .get(&source_id)
                            .filter(|participant_id| {
                                !video_source_participants
                                    .values()
                                    .any(|current| current == *participant_id)
                            })
                        {
                            updates.remove_participant_video_frame(participant_id);
                        }
                        camera_track_sources.retain(|_, active_source| *active_source != source_id);
                        if let Some(worker) = camera_decoders.remove(&source_id) {
                            let ScreenDecoderWorker { sender, thread } = worker;
                            drop(sender);
                            let _ = tokio::task::spawn_blocking(move || thread.join()).await;
                        }
                    }
                    let stale_sources = screen_decoders
                        .keys()
                        // Teams can publish the SDP track before its roster
                        // mediaStreams entry arrives (and some roster updates
                        // omit that entry altogether). Once the SDP has
                        // identified an open applicationsharing-video track,
                        // keep its decoder alive until TrackClosed; otherwise
                        // an unrelated roster refresh tears down a valid share.
                        .filter(|source_id| {
                            !screen_source_ids.contains(source_id)
                                && !screen_track_sources
                                    .values()
                                    .any(|active_source| active_source == *source_id)
                        })
                        .copied()
                        .collect::<Vec<_>>();
                    for source_id in stale_sources {
                        if let Some(worker) = screen_decoders.remove(&source_id) {
                            let ScreenDecoderWorker { sender, thread } = worker;
                            drop(sender);
                            let _ = tokio::task::spawn_blocking(move || thread.join()).await;
                        }
                        screen_track_sources.retain(|_, active_source| *active_source != source_id);
                    }
                    if screen_decoders.is_empty() {
                        let _ = updates.send(MeetingCallUpdate { kind: "screenShare".into(), data: json!({"active":local_screen_active}) });
                    }
                    if in_lobby {
                        self.join_deadline = None;
                    }
                    if self.ended { break; }
                },
                _ = sleep_until(call_leg_due), if self.keep_alive_deadline.is_some() => {
                    if let Some(url) = self.call_leg.as_deref() {
                        let _ = timeout(KEEP_ALIVE_TIMEOUT, TeamsSignalingClient::new(self.auth.clone())
                            .post_json(url, json!({"callParticipantUpdate":{}}))).await;
                    }
                    self.keep_alive_deadline = Some(Instant::now() + self.keep_alive_period);
                },
                _ = sleep_until(join_due), if self.join_deadline.is_some() => {
                    return Err(AppError::new("meeting_join_timeout", "Teams não confirmou a conexão da chamada em 60 segundos."));
                }
            }
            }
            Ok::<(), AppError>(())
        }.await;

        // Dropping each sender lets the decoder drain its bounded queue and
        // exit; join the workers before tearing down the RTC session.
        for (_, worker) in screen_decoders.drain() {
            let ScreenDecoderWorker { sender, thread } = worker;
            drop(sender);
            let _ = tokio::task::spawn_blocking(move || thread.join()).await;
        }
        for (_, worker) in camera_decoders.drain() {
            let ScreenDecoderWorker { sender, thread } = worker;
            drop(sender);
            let _ = tokio::task::spawn_blocking(move || thread.join()).await;
        }
        updates.clear_participant_video_frames();
        if let Some(worker) = camera_worker.take() {
            worker.stop().await;
        }
        if let Some(worker) = screen_worker.take() {
            worker.stop().await;
        }
        if let Some(worker) = voice_worker.take() {
            worker.stop().await;
        }

        let _ = updates.send(MeetingCallUpdate {
            kind: "state".into(),
            data: json!({"value":"leaving"}),
        });
        if let Err(error) = &loop_result {
            let _ = updates.send(MeetingCallUpdate {
                kind: "issue".into(),
                data: json!({"code":error.code}),
            });
        }
        self.close().await;
        let state = if loop_result.is_ok() {
            "ended"
        } else {
            "failed"
        };
        let _ = updates.send(MeetingCallUpdate {
            kind: "state".into(),
            data: json!({"value":state}),
        });
        loop_result
    }

    async fn handle_callback(
        &mut self,
        callback: MeetingCallback,
        updates: &MeetingCallUpdateSender,
    ) -> Result<(), AppError> {
        let Some((scope, event)) = callback_kind(&callback.path) else {
            return Ok(());
        };
        match (scope, event) {
            ("call", "acceptance") => {
                let acceptance = &callback.body["callAcceptance"];
                let sdp = acceptance["mediaContent"]["blob"]
                    .as_str()
                    .unwrap_or_default();
                if !sdp.is_empty() {
                    self.apply_answer(sdp).await?;
                    let _ = updates.send(MeetingCallUpdate {
                        kind: "state".into(),
                        data: json!({"value":"connecting"}),
                    });
                }
                self.update_call_leg(acceptance);
                let _ = updates.send(MeetingCallUpdate {
                    kind: "acceptance".into(),
                    data: json!({"inLobby":acceptance["callState"].as_str() == Some("inLobby")}),
                });
            }
            ("call", "mediaAnswer") => {
                let answer = &callback.body["mediaAnswer"];
                let sdp = answer["mediaContent"]["blob"].as_str().unwrap_or_default();
                if !sdp.is_empty() {
                    self.apply_answer(sdp).await?;
                }
                self.update_call_leg(answer);
            }
            ("call", "rejection") => {
                let code = callback
                    .body
                    .pointer("/callEnd/code")
                    .and_then(Value::as_i64)
                    .unwrap_or_default();
                let phrase = callback
                    .body
                    .pointer("/callEnd/phrase")
                    .and_then(Value::as_str)
                    .unwrap_or("Teams recusou a chamada.");
                return Err(AppError::new(
                    "meeting_rejected",
                    format!("{phrase} (código {code})."),
                ));
            }
            ("call", "end") | ("conversation", "conversationEnd") => {
                self.ended = true;
                let _ = updates.send(MeetingCallUpdate {
                    kind: "state".into(),
                    data: json!({"value":"ended"}),
                });
            }
            ("conversation", "rosterUpdate")
            | ("conversation", "conversationUpdate")
            | ("conversation", "localParticipantUpdate") => {
                self.merge_roster(&callback.body);
                let _ = updates.send(MeetingCallUpdate {
                    kind: "roster".into(),
                    data: self.roster.clone(),
                });
            }
            _ => {}
        }
        Ok(())
    }

    fn set_local_participant_muted(&mut self, muted: bool, updates: &MeetingCallUpdateSender) {
        if !self
            .roster
            .get("participants")
            .is_some_and(Value::is_object)
        {
            if let Some(nested) = self.roster.pointer("/roster/participants").cloned() {
                self.roster["participants"] = nested;
            }
        }
        if !self
            .roster
            .get("participants")
            .is_some_and(Value::is_object)
        {
            self.roster["participants"] = json!({});
        }
        let Some(participants) = self.roster["participants"].as_object_mut() else {
            return;
        };
        let key = participants
            .keys()
            .find(|id| id.eq_ignore_ascii_case(&self.participant.mri))
            .cloned()
            .unwrap_or_else(|| self.participant.mri.clone());
        let row = participants.entry(key).or_insert_with(|| {
            json!({
                "details": {
                    "id": self.participant.mri,
                    "displayName": self.participant.display_name,
                }
            })
        });
        if row.get("isMuted").and_then(Value::as_bool) == Some(muted) {
            return;
        }
        row["isMuted"] = json!(muted);
        if muted {
            row["audioActivity"]["speaking"] = json!(false);
        }
        let _ = updates.send(MeetingCallUpdate {
            kind: "roster".into(),
            data: self.roster.clone(),
        });
    }

    fn set_local_camera_enabled(&mut self, enabled: bool, updates: &MeetingCallUpdateSender) {
        if !self
            .roster
            .get("participants")
            .is_some_and(Value::is_object)
        {
            if let Some(nested) = self.roster.pointer("/roster/participants").cloned() {
                self.roster["participants"] = nested;
            }
        }
        if !self
            .roster
            .get("participants")
            .is_some_and(Value::is_object)
        {
            self.roster["participants"] = json!({});
        }
        let Some(participants) = self.roster["participants"].as_object_mut() else {
            return;
        };
        let key = participants
            .keys()
            .find(|id| id.eq_ignore_ascii_case(&self.participant.mri))
            .cloned()
            .unwrap_or_else(|| self.participant.mri.clone());
        let row = participants.entry(key).or_insert_with(|| {
            json!({
                "details": {
                    "id": self.participant.mri,
                    "displayName": self.participant.display_name,
                }
            })
        });
        if row.get("cameraEnabled").and_then(Value::as_bool) == Some(enabled) {
            return;
        }
        row["cameraEnabled"] = json!(enabled);
        let _ = updates.send(MeetingCallUpdate {
            kind: "roster".into(),
            data: self.roster.clone(),
        });
    }

    fn set_participant_connection_quality(
        &mut self,
        participant_id: &str,
        level: Option<u8>,
        updates: &MeetingCallUpdateSender,
    ) {
        let Some(participants) = self
            .roster
            .get_mut("participants")
            .and_then(Value::as_object_mut)
        else {
            return;
        };
        let Some(row) = participants
            .iter_mut()
            .find(|(id, _)| id.eq_ignore_ascii_case(participant_id))
            .map(|(_, row)| row)
        else {
            return;
        };
        let next = level.map_or(Value::Null, |level| json!(level.clamp(1, 4)));
        if row.get("connectionQuality") == Some(&next) {
            return;
        }
        row["connectionQuality"] = next;
        let _ = updates.send(MeetingCallUpdate {
            kind: "roster".into(),
            data: self.roster.clone(),
        });
    }

    fn merge_roster(&mut self, update: &Value) {
        let roster_update = update
            .get("roster")
            .filter(|roster| roster.is_object())
            .unwrap_or(update);
        let Some(incoming) = roster_update
            .get("participants")
            .or_else(|| roster_update.pointer("/roster/participants"))
            .and_then(Value::as_object)
        else {
            return;
        };
        if !self
            .roster
            .get("participants")
            .is_some_and(Value::is_object)
        {
            if let Some(nested) = self.roster.pointer("/roster/participants").cloned() {
                self.roster["participants"] = nested;
            }
        }
        if !self
            .roster
            .get("participants")
            .is_some_and(Value::is_object)
        {
            self.roster["participants"] = json!({});
        }
        if let Some(current) = self.roster["participants"].as_object_mut() {
            for (mri, participant) in incoming {
                let version = participant["version"].as_u64().unwrap_or_default();
                let current_version = current
                    .get(mri)
                    .and_then(|value| value["version"].as_u64())
                    .unwrap_or_default();
                if current.contains_key(mri) && version < current_version {
                    continue;
                }
                if meeting_protocol::participant_has_left(participant) {
                    current.remove(mri);
                } else {
                    let previous = current.get(mri).cloned().unwrap_or_else(|| json!({}));
                    let merged = merge_participant_roster_row(previous, participant.clone());
                    current.insert(mri.clone(), merged);
                }
            }
        }
        if let Some(counts) = roster_update
            .get("participantCounts")
            .or_else(|| update.get("participantCounts"))
        {
            self.roster["participantCounts"] = counts.clone();
        }
        if let Some(sequence) = roster_update
            .get("sequenceNumber")
            .or_else(|| update.get("sequenceNumber"))
        {
            self.roster["sequenceNumber"] = sequence.clone();
        }
    }

    fn set_participant_speaking(
        &mut self,
        participant_id: &str,
        speaking: bool,
        updates: &MeetingCallUpdateSender,
    ) {
        if !self
            .roster
            .get("participants")
            .is_some_and(Value::is_object)
        {
            if let Some(nested) = self.roster.pointer("/roster/participants").cloned() {
                self.roster["participants"] = nested;
            }
        }
        if !self
            .roster
            .get("participants")
            .is_some_and(Value::is_object)
        {
            self.roster["participants"] = json!({});
        }
        let is_local = participant_id.eq_ignore_ascii_case(&self.participant.mri);
        let microphone_open = if is_local {
            self.microphone_enabled
        } else {
            roster_participant_muted(&self.roster, participant_id) == Some(false)
        };
        let Some(participants) = self.roster["participants"].as_object_mut() else {
            return;
        };
        let Some(key) = participants
            .keys()
            .find(|id| id.eq_ignore_ascii_case(participant_id))
            .cloned()
            .or_else(|| is_local.then(|| participant_id.to_owned()))
        else {
            return;
        };
        let row = participants.entry(key).or_insert_with(|| {
            json!({
                "details": {
                    "id": self.participant.mri,
                    "displayName": self.participant.display_name,
                },
                "isMuted": !self.microphone_enabled,
            })
        });
        if speaking && !microphone_open {
            return;
        }
        if row
            .pointer("/audioActivity/speaking")
            .and_then(Value::as_bool)
            == Some(speaking)
        {
            return;
        }
        row["audioActivity"]["speaking"] = json!(speaking);
        let _ = updates.send(MeetingCallUpdate {
            kind: "roster".into(),
            data: self.roster.clone(),
        });
    }

    async fn set_microphone(&mut self, enabled: bool) -> Result<(), AppError> {
        let url = self
            .conversation
            .links
            .get("updateEndpointState")
            .ok_or_else(|| {
                AppError::new(
                    "meeting_mute",
                    "Teams não forneceu o endpoint de estado do participante.",
                )
            })?
            .clone();
        self.endpoint_state_sequence = self.endpoint_state_sequence.wrapping_add(1).max(1);
        let body = json!({
            "from": self.participant.wire(),
            "endpointState": {
                "endpointStateSequenceNumber": self.endpoint_state_sequence,
                "endpointProperties": {"additionalEndpointProperties":{"infoShownInReportMode":"FullInformation"}},
                "state": {"isMuted": !enabled},
            },
        });
        TeamsSignalingClient::new(self.auth.clone())
            .post_json(&url, body)
            .await?;
        self.microphone_enabled = enabled;
        Ok(())
    }

    async fn apply_answer(&mut self, sdp: &str) -> Result<(), AppError> {
        self.remote_h264_parameter_sets = h264_parameter_sets(sdp);
        let Some(offer) = self.offer.as_ref() else {
            return Ok(());
        };
        let answer = to_browser_answer(sdp, offer, &self.browser_offer)
            .map_err(|error| AppError::new("meeting_answer", error.to_string()))?;
        let peer = self.peer.as_mut().expect("live RTC peer");
        peer.set_audio_level_extension_id(meeting_sdp::audio_level_extension_id(sdp));
        peer.set_remote_answer(answer)
            .await
            .map_err(|error| AppError::new("meeting_answer", error.to_string()))?;
        self.offer = None;
        Ok(())
    }

    fn update_call_leg(&mut self, body: &Value) {
        let links = body.get("links").and_then(Value::as_object);
        let call_leg = links.and_then(|links| {
            links
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case("callLeg"))
                .and_then(|(_, value)| value.as_str())
                .map(str::to_owned)
        });
        if let Some(call_leg) = call_leg {
            self.call_leg = Some(call_leg);
        }
        let seconds = body
            .get("callKeepAliveInterval")
            .and_then(Value::as_u64)
            .unwrap_or(2700)
            .clamp(60, 24 * 3600);
        self.keep_alive_period = Duration::from_secs(seconds).mul_f64(0.9);
        self.keep_alive_deadline = self
            .call_leg
            .as_ref()
            .map(|_| Instant::now() + self.keep_alive_period);
    }

    async fn close(mut self) {
        if !self.ended {
            let body = json!({
                "participants":{"from":self.participant.wire()},
                "conversationTransactionEnd":{"reason":"noError","code":0,"phrase":"ConversationEndNoModalityConnected"},
                "callTransactionEnd":{"code":0,"subCode":0,"phrase":"CallEndReasonLocalUserInitiated","resultCategories":["Success"]},
            });
            if let Ok(url) = self.conversation.link("leave") {
                let _ = timeout(
                    END_CALL_TIMEOUT,
                    TeamsSignalingClient::new(self.auth.clone()).post_json(url, body),
                )
                .await;
            }
        }
        if let Some(peer) = self.peer.take() {
            let _ = timeout(END_CALL_TIMEOUT, peer.close()).await;
        }
        self.realtime.close().await;
    }
}

fn merge_participant_roster_row(mut current: Value, incoming: Value) -> Value {
    let Some(incoming_object) = incoming.as_object() else {
        return incoming;
    };
    if !current.is_object() {
        current = json!({});
    }
    let incoming_admission = meeting_protocol::participant_admission_state(&incoming);
    let current_object = current.as_object_mut().expect("object normalized above");
    for (key, value) in incoming_object {
        if key == "endpoints" {
            let Some(next) = value.as_object() else {
                current_object.insert(key.clone(), value.clone());
                continue;
            };
            if !current_object.get(key).is_some_and(Value::is_object) {
                current_object.insert(key.clone(), json!({}));
            }
            let existing = current_object
                .get_mut(key)
                .and_then(Value::as_object_mut)
                .expect("endpoint map initialized above");
            for (endpoint_id, endpoint) in next {
                let mut merged_endpoint = existing
                    .get(endpoint_id)
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                merge_json_objects(&mut merged_endpoint, endpoint.clone());
                if let Some(endpoint_object) = merged_endpoint.as_object_mut() {
                    if endpoint.get("call").is_some_and(Value::is_object) {
                        endpoint_object.remove("lobby");
                    } else if endpoint.get("lobby").is_some_and(Value::is_object) {
                        endpoint_object.remove("call");
                    }
                }
                existing.insert(endpoint_id.clone(), merged_endpoint);
            }
        } else if key == "details" && value.is_object() {
            let existing = current_object
                .entry(key.clone())
                .or_insert_with(|| json!({}));
            merge_json_objects(existing, value.clone());
        } else {
            current_object.insert(key.clone(), value.clone());
        }
    }
    if let Some(in_lobby) = incoming_admission {
        if !in_lobby
            && let Some(endpoints) = current_object
                .get_mut("endpoints")
                .and_then(Value::as_object_mut)
        {
            for endpoint in endpoints.values_mut() {
                if let Some(endpoint) = endpoint.as_object_mut() {
                    endpoint.remove("lobby");
                }
            }
        }
        current["inLobby"] = json!(in_lobby);
    }
    current
}

fn merge_json_objects(current: &mut Value, incoming: Value) {
    if !current.is_object() || !incoming.is_object() {
        *current = incoming;
        return;
    }
    let current = current.as_object_mut().expect("object checked above");
    let incoming = incoming.as_object().expect("object checked above");
    for (key, value) in incoming {
        if let Some(existing) = current.get_mut(key) {
            if existing.is_object() && value.is_object() {
                merge_json_objects(existing, value.clone());
            } else {
                *existing = value.clone();
            }
        } else {
            current.insert(key.clone(), value.clone());
        }
    }
}

fn h264_parameter_sets(sdp: &str) -> Vec<u8> {
    let Ok(description) = crate::infrastructure::remote::meeting_sdp::parse(sdp) else {
        return Vec::new();
    };
    let mut result = Vec::new();
    for media in description
        .media
        .iter()
        .filter(|media| media.kind == "video")
    {
        let Some(encoded_sets) = media.values("fmtp").find_map(|value| {
            let (_, parameters) = value.split_once(' ')?;
            parameters
                .split(';')
                .find_map(|parameter| parameter.trim().strip_prefix("sprop-parameter-sets="))
        }) else {
            continue;
        };
        for encoded in encoded_sets.split(',') {
            if let Ok(nal) = BASE64.decode(encoded.trim()) {
                if nal.first().is_some_and(|byte| matches!(byte & 0x1f, 7 | 8)) {
                    result.extend_from_slice(&[0, 0, 0, 1]);
                    result.extend_from_slice(&nal);
                }
            }
        }
        if !result.is_empty() {
            break;
        }
    }
    result
}

fn with_h264_parameter_sets(access_unit: &[u8], parameter_sets: &[u8]) -> Vec<u8> {
    let access_units = annex_b_units(access_unit);
    let config_units = annex_b_units(parameter_sets);
    let mut missing = Vec::new();
    for nal_type in [7, 8] {
        if !access_units
            .iter()
            .any(|nal| nal.first().is_some_and(|header| header & 0x1f == nal_type))
        {
            missing.extend(
                config_units
                    .iter()
                    .filter(|nal| nal.first().is_some_and(|header| header & 0x1f == nal_type)),
            );
        }
    }
    if missing.is_empty() {
        return access_unit.to_vec();
    }
    let mut combined = Vec::with_capacity(access_unit.len() + parameter_sets.len());
    for nal in missing {
        combined.extend_from_slice(&[0, 0, 0, 1]);
        combined.extend_from_slice(nal);
    }
    combined.extend_from_slice(access_unit);
    combined
}

fn screen_decoder_worker(
    packets: std::sync::mpsc::Receiver<ScreenAccessUnit>,
    parameter_sets: Vec<u8>,
    updates: MeetingCallUpdateSender,
    target: VideoFrameTarget,
) {
    const MAX_ACCESS_UNIT_BYTES: usize = 8 * 1024 * 1024;
    let video_io = NativeMediaEngine::for_host().realtime_video_io();
    let mut latest_parameter_sets = parameter_sets_from_annex_b(&parameter_sets);
    let mut configured_parameter_sets = Vec::new();
    let mut decoder: Option<Box<dyn RealtimeVideoDecoder>> = None;
    let mut last_rtp_timestamp = None;
    let mut extended_rtp_timestamp = 0_u64;
    let mut last_packet_timestamp_ns: Option<u64> = None;
    let mut sequence = 0_u64;
    let mut announced = false;
    let mut last_participant_preview_at = None;
    let mut traced_decoder_config_failure = false;
    let mut traced_decoder_decode_failure = false;
    let mut traced_first_participant_frame = false;

    while let Ok(access_unit) = packets.recv() {
        if let Some(previous) = last_rtp_timestamp {
            let forward = access_unit.rtp_timestamp.wrapping_sub(previous);
            if forward < (1_u32 << 31) {
                extended_rtp_timestamp = extended_rtp_timestamp.saturating_add(u64::from(forward));
            }
        } else {
            extended_rtp_timestamp = u64::from(access_unit.rtp_timestamp);
        }
        last_rtp_timestamp = Some(access_unit.rtp_timestamp);
        let incoming_timestamp_ns = extended_rtp_timestamp.saturating_mul(1_000_000_000) / 90_000;
        let timestamp_ns = last_packet_timestamp_ns.map_or(incoming_timestamp_ns, |previous| {
            incoming_timestamp_ns.max(previous.saturating_add(1))
        });
        last_packet_timestamp_ns = Some(timestamp_ns);

        let parameter_sets_annex_b = parameter_sets_as_annex_b(&latest_parameter_sets);
        let decode_input = with_h264_parameter_sets(&access_unit.annex_b, &parameter_sets_annex_b);
        for nal in parameter_sets_from_annex_b(&decode_input) {
            let Some(nal_type) = nal.first().map(|header| header & 0x1f) else {
                continue;
            };
            if let Some(existing) = latest_parameter_sets.iter_mut().find(|existing| {
                existing
                    .first()
                    .is_some_and(|header| header & 0x1f == nal_type)
            }) {
                *existing = nal;
            } else {
                latest_parameter_sets.push(nal);
            }
        }

        if decoder.is_none() || configured_parameter_sets != latest_parameter_sets {
            let stream_config = EncodedVideoStreamConfig::from_h264_parameter_sets(
                4,
                latest_parameter_sets.clone(),
            );
            decoder = match stream_config
                .map_err(|error| error.to_string())
                .and_then(|config| {
                    if video_preview_pixels(config.width(), config.height()).is_none() {
                        return Err(format!(
                            "meeting video stream {}x{} exceeds the {MAX_VIDEO_PREVIEW_PIXELS} pixel preview limit",
                            config.width(),
                            config.height()
                        ));
                    }
                    Ok(Arc::new(config))
                })
                .and_then(|config| {
                    video_io
                        .open_decoder(config, HardwareAccelerationPolicy::PreferHardware, 1)
                        .map_err(|error| error.to_string())
                }) {
                Ok(decoder) => {
                    configured_parameter_sets = latest_parameter_sets.clone();
                    Some(decoder)
                }
                Err(_) => {
                    if !traced_decoder_config_failure {
                        traced_decoder_config_failure = true;
                        let target = match &target {
                            VideoFrameTarget::ScreenShare => "screen-share".to_owned(),
                            VideoFrameTarget::Participant(participant_id) => format!(
                                "participant:{}",
                                crate::startup_trace::short_hash(participant_id)
                            ),
                        };
                        crate::startup_trace::meeting_event(
                            "meeting_video_decoder_config_failed",
                            crate::startup_trace::generation(),
                            "video-decoder",
                            &format!("target={target} has_parameter_sets={}", !latest_parameter_sets.is_empty()),
                        );
                    }
                    if let Some(mut active_decoder) = decoder.take() {
                        let _ = active_decoder.finish();
                    }
                    configured_parameter_sets.clear();
                    let _ = updates.send(MeetingCallUpdate {
                        kind: "issue".into(),
                        data: json!({"code":"meeting_request"}),
                    });
                    continue;
                }
            };
        }

        let length_prefixed = match annex_b_to_length_prefixed(&decode_input, MAX_ACCESS_UNIT_BYTES)
        {
            Ok(packet) => packet,
            Err(_) => continue,
        };
        sequence = sequence.saturating_add(1);
        let keyframe = annex_b_units(&decode_input)
            .iter()
            .any(|nal| nal.first().is_some_and(|header| header & 0x1f == 5));
        let packet = match EncodedVideoPacket::new(
            EncodedVideoPacketMetadata {
                sequence,
                timestamp_ns,
                duration_ns: 1_000_000_000 / 30,
                keyframe: Some(keyframe),
            },
            length_prefixed,
        ) {
            Ok(packet) => packet,
            Err(_) => continue,
        };
        let Some(active_decoder) = decoder.as_mut() else {
            continue;
        };
        if active_decoder.decode(&packet).is_err() {
            if !traced_decoder_decode_failure {
                traced_decoder_decode_failure = true;
                let target = match &target {
                    VideoFrameTarget::ScreenShare => "screen-share".to_owned(),
                    VideoFrameTarget::Participant(participant_id) => format!(
                        "participant:{}",
                        crate::startup_trace::short_hash(participant_id)
                    ),
                };
                crate::startup_trace::meeting_event(
                    "meeting_video_decoder_decode_failed",
                    crate::startup_trace::generation(),
                    "video-decoder",
                    &format!("target={target}"),
                );
            }
            let _ = updates.send(MeetingCallUpdate {
                kind: "issue".into(),
                data: json!({"code":"meeting_request"}),
            });
            let _ = active_decoder.finish();
            decoder = None;
            configured_parameter_sets.clear();
            continue;
        }
        while let Some(frame) = active_decoder.try_next_frame() {
            if matches!(&target, VideoFrameTarget::Participant(_))
                && !should_publish_participant_preview(
                    &mut last_participant_preview_at,
                    StdInstant::now(),
                )
            {
                continue;
            }
            let timestamp_ms = frame.metadata().timestamp_ns / 1_000_000;
            match video_io.copy_for_preview(&frame) {
                Ok(preview) => match &target {
                    VideoFrameTarget::ScreenShare => {
                        updates.publish_video_frame(preview, timestamp_ms);
                        if !announced {
                            announced = true;
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "screenShare".into(),
                                data: json!({"active":true}),
                            });
                        }
                    }
                    VideoFrameTarget::Participant(participant_id) => {
                        if !traced_first_participant_frame {
                            traced_first_participant_frame = true;
                            crate::startup_trace::meeting_event(
                                "meeting_video_frame_published",
                                crate::startup_trace::generation(),
                                "video-decoder",
                                &format!(
                                    "participant_hash={} timestamp_ms={timestamp_ms}",
                                    crate::startup_trace::short_hash(participant_id)
                                ),
                            );
                        }
                        updates.publish_participant_video_frame(
                            participant_id,
                            preview,
                            timestamp_ms,
                        );
                    }
                },
                Err(_) => {
                    let _ = updates.send(MeetingCallUpdate {
                        kind: "issue".into(),
                        data: json!({"code":"meeting_request"}),
                    });
                }
            }
        }
    }
    if let Some(mut decoder) = decoder {
        let _ = decoder.finish();
    }
}

fn annex_b_to_length_prefixed(bytes: &[u8], maximum: usize) -> Result<Vec<u8>, String> {
    let units = annex_b_units(bytes);
    if units.is_empty() {
        return Err("H.264 access unit contained no NAL units".into());
    }
    let total_size = units
        .iter()
        .try_fold(0_usize, |total, nal| {
            total.checked_add(4)?.checked_add(nal.len())
        })
        .ok_or_else(|| "H.264 packet size overflowed".to_owned())?;
    if total_size > maximum {
        return Err("H.264 access unit exceeds the configured size limit".into());
    }
    let mut output = Vec::with_capacity(total_size);
    for nal in units {
        let length = u32::try_from(nal.len())
            .map_err(|_| "H.264 NAL unit exceeds the native packet limit".to_owned())?;
        output.extend_from_slice(&length.to_be_bytes());
        output.extend_from_slice(nal);
    }
    Ok(output)
}

fn annex_b_units(bytes: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut index = 0;
    while index + 3 <= bytes.len() {
        let prefix = if bytes[index..].starts_with(&[0, 0, 0, 1]) {
            Some(4)
        } else if bytes[index..].starts_with(&[0, 0, 1]) {
            Some(3)
        } else {
            None
        };
        if let Some(prefix) = prefix {
            starts.push((index, index + prefix));
            index += prefix;
        } else {
            index += 1;
        }
    }
    let mut units = Vec::with_capacity(starts.len());
    for (ordinal, (_, start)) in starts.iter().copied().enumerate() {
        let mut end = starts
            .get(ordinal + 1)
            .map_or(bytes.len(), |(next_start, _)| *next_start);
        while end > start && bytes[end - 1] == 0 {
            end -= 1;
        }
        if end > start {
            units.push(&bytes[start..end]);
        }
    }
    units
}

fn parameter_sets_as_annex_b(parameter_sets: &[Vec<u8>]) -> Vec<u8> {
    let mut result = Vec::new();
    for nal in parameter_sets {
        result.extend_from_slice(&[0, 0, 0, 1]);
        result.extend_from_slice(nal);
    }
    result
}

fn parameter_sets_from_annex_b(bytes: &[u8]) -> Vec<Vec<u8>> {
    annex_b_units(bytes)
        .into_iter()
        .filter(|nal| {
            nal.first()
                .is_some_and(|header| matches!(header & 0x1f, 7 | 8))
        })
        .map(<[u8]>::to_vec)
        .collect()
}

/// Mirrors the Tauri roster contract: Teams publishes the SSRC under each
/// participant endpoint's call.mediaStreams with type
/// `applicationsharing-video` and a sending direction.
fn screen_sources_from_roster(roster: &Value) -> HashSet<u32> {
    let participants = roster
        .get("participants")
        .or_else(|| roster.pointer("/roster/participants"))
        .and_then(Value::as_object);
    let mut sources = HashSet::new();
    let Some(participants) = participants else {
        return sources;
    };
    for participant in participants.values() {
        let Some(endpoints) = participant.get("endpoints").and_then(Value::as_object) else {
            continue;
        };
        for endpoint in endpoints.values() {
            let Some(streams) = endpoint
                .pointer("/call/mediaStreams")
                .and_then(Value::as_array)
            else {
                continue;
            };
            for stream in streams {
                if stream["type"].as_str() != Some("applicationsharing-video")
                    || !matches!(stream["direction"].as_str(), Some("sendonly" | "sendrecv"))
                {
                    continue;
                }
                if let Some(source) = stream["sourceId"]
                    .as_u64()
                    .or_else(|| stream["sourceId"].as_str()?.parse().ok())
                    .and_then(|source| u32::try_from(source).ok())
                {
                    sources.insert(source);
                }
            }
        }
    }
    sources
}

/// Maps the signaled audio SSRC to a stable roster participant identity. This
/// mapping is required because decoded audio arrives before it is mixed into
/// the local playback stream.
fn audio_sources_from_roster(roster: &Value) -> HashMap<u32, String> {
    let participants = roster
        .get("participants")
        .or_else(|| roster.pointer("/roster/participants"))
        .and_then(Value::as_object);
    let mut sources = HashMap::new();
    let Some(participants) = participants else {
        return sources;
    };
    for (participant_id, participant) in participants {
        let Some(endpoints) = participant.get("endpoints").and_then(Value::as_object) else {
            continue;
        };
        for endpoint in endpoints.values() {
            let Some(streams) = endpoint
                .pointer("/call/mediaStreams")
                .and_then(Value::as_array)
            else {
                continue;
            };
            for stream in streams {
                if stream.get("type").and_then(Value::as_str) != Some("audio")
                    || !matches!(
                        stream.get("direction").and_then(Value::as_str),
                        Some("sendonly" | "sendrecv")
                    )
                {
                    continue;
                }
                if let Some(source_id) = media_source_id(stream.get("sourceId")) {
                    sources.insert(source_id, participant_id.clone());
                }
            }
        }
    }
    sources
}

fn video_sources_from_roster(roster: &Value) -> HashMap<u32, String> {
    let participants = roster
        .get("participants")
        .or_else(|| roster.pointer("/roster/participants"))
        .and_then(Value::as_object);
    let mut sources = HashMap::new();
    let Some(participants) = participants else {
        return sources;
    };
    for (participant_id, participant) in participants {
        let Some(endpoints) = participant.get("endpoints").and_then(Value::as_object) else {
            continue;
        };
        for endpoint in endpoints.values() {
            let Some(streams) = endpoint
                .pointer("/call/mediaStreams")
                .and_then(Value::as_array)
            else {
                continue;
            };
            for stream in streams {
                if stream.get("type").and_then(Value::as_str) != Some("video")
                    || !matches!(
                        stream.get("direction").and_then(Value::as_str),
                        Some("sendonly" | "sendrecv")
                    )
                {
                    continue;
                }
                if let Some(source_id) = media_source_id(stream.get("sourceId")) {
                    sources.insert(source_id, participant_id.clone());
                }
            }
        }
    }
    sources
}

fn media_source_id(value: Option<&Value>) -> Option<u32> {
    value?
        .as_u64()
        .or_else(|| value?.as_str()?.parse().ok())
        .and_then(|source| u32::try_from(source).ok())
}

fn roster_participant_muted(roster: &Value, participant_id: &str) -> Option<bool> {
    let participants = roster
        .get("participants")
        .or_else(|| roster.pointer("/roster/participants"))
        .and_then(Value::as_object)?;
    let row = participants
        .iter()
        .find(|(id, _)| id.eq_ignore_ascii_case(participant_id))
        .map(|(_, row)| row)?;
    meeting_protocol::participant_microphone_muted(row)
}

/// Produces a coarse display tier from measured inbound RTP loss and jitter.
/// The thresholds are application heuristics, not Microsoft's proprietary
/// connection-quality score.
fn network_quality_level(jitter_ms: Option<f32>, packet_loss_percent: Option<f32>) -> Option<u8> {
    let jitter = jitter_ms.filter(|value| value.is_finite() && *value >= 0.0);
    let loss = packet_loss_percent.filter(|value| value.is_finite() && *value >= 0.0);
    if jitter.is_none() && loss.is_none() {
        return None;
    }
    let jitter = jitter.unwrap_or(0.0);
    let loss = loss.unwrap_or(0.0);
    Some(if loss >= 8.0 || jitter >= 100.0 {
        1
    } else if loss >= 3.0 || jitter >= 50.0 {
        2
    } else if loss >= 1.0 || jitter >= 30.0 {
        3
    } else {
        4
    })
}

fn aggregate_network_quality(
    metrics: impl IntoIterator<Item = (Option<f32>, Option<f32>)>,
) -> Option<u8> {
    metrics
        .into_iter()
        .filter_map(|(jitter, loss)| network_quality_level(jitter, loss))
        .min()
}

fn remote_voice_activity_allowed(muted: Option<bool>, voice_detected: Option<bool>) -> bool {
    muted == Some(false) && voice_detected == Some(true)
}

fn local_voice_activity_detected(
    microphone_enabled: bool,
    voice_detected: Option<bool>,
    microphone_rms: Option<f32>,
) -> bool {
    if !microphone_enabled {
        return false;
    }
    voice_detected.unwrap_or_else(|| {
        microphone_rms.is_some_and(|rms| rms.is_finite() && rms >= LOCAL_SPEAKING_RMS_THRESHOLD)
    })
}

fn should_publish_participant_preview(last: &mut Option<StdInstant>, now: StdInstant) -> bool {
    if last.is_none_or(|previous| {
        now.saturating_duration_since(previous) >= PARTICIPANT_PREVIEW_INTERVAL
    }) {
        *last = Some(now);
        true
    } else {
        false
    }
}

fn resolve_target(meeting_data: Option<&Value>, join_url: &str) -> Result<MeetingTarget, AppError> {
    let mut target = if let Some(parsed) = meeting_protocol::target_from_join_url(join_url) {
        parsed
    } else if let Some(data) = meeting_data
        && data
            .get("_conversationController")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty())
    {
        let thread_id = data
            .get("_threadId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let message_id = data
            .get("_messageId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| thread_id.as_ref().map(|_| "0".to_owned()));
        let tenant_id = data
            .get("_tenantId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let organizer_id = data
            .get("_organizerId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        MeetingTarget {
            thread_id,
            message_id,
            tenant_id,
            organizer_id,
            reply_chain_message_id: None,
            meeting_data: None,
        }
    } else {
        return Err(AppError::new(
            "meeting_target",
            "O link não identifica um convite de reunião Teams válido.",
        ));
    };
    if let Some(data) = meeting_data
        && let Some(invitation) = target.meeting_data.as_mut()
    {
        for key in ["meetingCode", "passcode"] {
            if let Some(value) = data.get(key).filter(|value| !value.is_null()) {
                let text = value
                    .as_str()
                    .filter(|text| text.len() <= 128 && !text.chars().any(char::is_control))
                    .ok_or_else(|| {
                        AppError::new(
                            "meeting_target",
                            "Os dados de ingresso da reunião são inválidos.",
                        )
                    })?;
                invitation[key] = json!(text);
            }
        }
    }
    Ok(target)
}

async fn load_identity(
    auth: &AuthService,
    client: &reqwest::Client,
) -> Result<GraphIdentity, AppError> {
    let token = auth
        .access_token(GRAPH_RESOURCE, GRAPH_SCOPE)
        .await
        .map_err(|error| AppError::new("meeting_identity", error.message))?;
    let response = client
        .get(GRAPH_PROFILE)
        .bearer_auth(token)
        .send()
        .await
        .map_err(|error| AppError::new("meeting_identity", format!("Microsoft Graph: {error}")))?;
    if !response.status().is_success() {
        return Err(AppError::new(
            "meeting_identity",
            format!(
                "Microsoft Graph respondeu HTTP {} ao buscar a identidade da chamada.",
                response.status().as_u16()
            ),
        ));
    }
    let identity: GraphIdentity = response.json().await.map_err(|error| {
        AppError::new(
            "meeting_identity",
            format!("Resposta de identidade inválida: {error}"),
        )
    })?;
    if identity.id.trim().is_empty() || identity.display_name.trim().is_empty() {
        return Err(AppError::new(
            "meeting_identity",
            "O perfil Microsoft não retornou o identificador e o nome necessários à chamada.",
        ));
    }
    Ok(identity)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphIdentity {
    id: String,
    display_name: String,
}

async fn open_rtc_peer(
    auth: &AuthService,
    generation: u64,
    operation: &str,
) -> Result<RtcPeer, AppError> {
    let mut relay = trace_meeting_phase(
        generation,
        operation,
        "turn_credentials",
        fetch_relay_grant(auth),
    )
    .await?;
    relay.server = trace_meeting_phase(generation, operation, "turn_discovery", async {
        timeout(
            Duration::from_secs(8),
            crate::infrastructure::remote::meeting_rtc::resolve_relay_server(
                relay.server,
                generation,
                operation,
            ),
        )
        .await
        .map_err(|_| {
            AppError::new(
                "meeting_relay_timeout",
                "A descoberta do relay Teams excedeu 8 segundos.",
            )
        })?
        .map_err(|error| AppError::new("meeting_relay", error.to_string()))
    })
    .await?;
    trace_meeting_phase(generation, operation, "rtc_peer_setup", async {
        let route = UdpSocket::bind("0.0.0.0:0")
            .await
            .map_err(|error| AppError::new("meeting_relay", error.to_string()))?;
        route
            .connect(relay.server)
            .await
            .map_err(|error| AppError::new("meeting_relay", error.to_string()))?;
        let mut local = route
            .local_addr()
            .map_err(|error| AppError::new("meeting_relay", error.to_string()))?;
        local.set_port(0);
        drop(route);
        timeout(
            Duration::from_secs(15),
            RtcPeer::bind_relay(local, relay, generation, operation),
        )
        .await
        .map_err(|_| {
            AppError::new(
                "meeting_relay_timeout",
                "A alocação TURN do Teams excedeu 15 segundos.",
            )
        })?
        .map_err(|error| AppError::new("meeting_relay", error.to_string()))
    })
    .await
}

#[derive(Deserialize)]
struct RelayGrantResponse {
    tokens: Vec<RelayCredential>,
}

#[derive(Deserialize)]
struct RelayCredential {
    realm: String,
    username: String,
    password: String,
}

async fn fetch_relay_grant(auth: &AuthService) -> Result<TurnGrant, AppError> {
    let token = auth
        .access_token(IC3_RESOURCE, IC3_SCOPE)
        .await
        .map_err(|error| AppError::new("meeting_relay_auth", error.message))?;
    let response = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|error| AppError::new("meeting_relay", error.to_string()))?
        .get("https://teams.microsoft.com/trap/tokens")
        .bearer_auth(token)
        .header("api-version", "2")
        .header("X-MS-Migration", "True")
        .header("Accept", "application/json, text/javascript")
        .send()
        .await
        .map_err(|error| AppError::new("meeting_relay", format!("Teams TURN: {error}")))?;
    if !response.status().is_success() {
        return Err(AppError::new(
            "meeting_relay",
            format!("Teams TURN respondeu HTTP {}.", response.status().as_u16()),
        ));
    }
    let response: RelayGrantResponse = response.json().await.map_err(|error| {
        AppError::new("meeting_relay", format!("Resposta TURN inválida: {error}"))
    })?;
    let mut media_tokens = response
        .tokens
        .into_iter()
        .filter(|token| token.realm.trim_matches('"') == "rtcmedia");
    let credentials = media_tokens.next().ok_or_else(|| {
        AppError::new(
            "meeting_relay",
            "Teams TURN não retornou credenciais de mídia.",
        )
    })?;
    if media_tokens.next().is_some()
        || [&credentials.username, &credentials.password]
            .iter()
            .any(|text| {
                text.is_empty()
                    || text.len() > 2048
                    || !text.bytes().all(|byte| byte.is_ascii_graphic())
            })
    {
        return Err(AppError::new(
            "meeting_relay",
            "Teams TURN retornou credenciais de mídia inválidas.",
        ));
    }
    let server = lookup_host((DEFAULT_RELAY_HOST, 3478))
        .await
        .map_err(|error| AppError::new("meeting_relay", error.to_string()))?
        .find(SocketAddr::is_ipv4)
        .ok_or_else(|| AppError::new("meeting_relay", "O relay Teams não tem endereço IPv4."))?;
    Ok(TurnGrant {
        server,
        username: credentials.username,
        password: credentials.password,
    })
}

fn protocol_error(error: meeting_protocol::MeetingProtocolError) -> AppError {
    AppError::new("meeting_protocol", error.to_string())
}

async fn trace_meeting_phase<T, F>(
    generation: u64,
    operation: &str,
    phase: &str,
    future: F,
) -> Result<T, AppError>
where
    F: Future<Output = Result<T, AppError>>,
{
    let started = StdInstant::now();
    let result = future.await;
    let elapsed_us = started.elapsed().as_micros();
    match &result {
        Ok(_) => crate::startup_trace::meeting_event(
            "meeting_phase",
            generation,
            operation,
            &format!("phase={phase} elapsed_us={elapsed_us} outcome=ok"),
        ),
        Err(error) => crate::startup_trace::meeting_event(
            "meeting_phase",
            generation,
            operation,
            &format!(
                "phase={phase} elapsed_us={elapsed_us} outcome=error error_code={}",
                error.code
            ),
        ),
    }
    result
}

fn callback_kind(path: &str) -> Option<(&str, &str)> {
    let rest = path.strip_prefix("callAgent/")?;
    let parts = rest.trim_end_matches('/').split('/').collect::<Vec<_>>();
    (parts.len() == 4).then(|| (parts[2], parts[3]))
}

struct TeamsSignalingClient {
    auth: AuthService,
    http: reqwest::Client,
    chain_id: String,
    trace: Option<(u64, String)>,
    request_sequence: AtomicU64,
}

impl TeamsSignalingClient {
    fn new(auth: AuthService) -> Self {
        Self {
            auth,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(25))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new()),
            chain_id: uuid::Uuid::new_v4().to_string(),
            trace: None,
            request_sequence: AtomicU64::new(1),
        }
    }

    fn with_trace(auth: AuthService, generation: u64, operation: String) -> Self {
        let mut client = Self::new(auth);
        client.trace = Some((generation, operation));
        client
    }

    fn trace_phase(&self, phase: &str, started: StdInstant, outcome: &str, error_code: &str) {
        if let Some((generation, operation)) = &self.trace {
            crate::startup_trace::meeting_event(
                "meeting_phase",
                *generation,
                operation,
                &format!(
                    "phase={phase} elapsed_us={} outcome={outcome} error_code={error_code}",
                    started.elapsed().as_micros()
                ),
            );
        }
    }

    fn trace_http_request(
        &self,
        request: u64,
        endpoint: &str,
        attempt: u8,
        status: Option<u16>,
        started: StdInstant,
        outcome: &str,
    ) {
        if let Some((generation, operation)) = &self.trace {
            crate::startup_trace::meeting_event(
                "meeting_signaling_http",
                *generation,
                operation,
                &format!(
                    "request={request} endpoint={endpoint} attempt={attempt} status={} elapsed_us={} outcome={outcome}",
                    status.map_or_else(|| "none".to_owned(), |status| status.to_string()),
                    started.elapsed().as_micros()
                ),
            );
        }
    }

    async fn post_json(&self, url: &str, body: Value) -> Result<Value, AppError> {
        let routed = routed_url(url)?;
        let request = self.request_sequence.fetch_add(1, Ordering::Relaxed);
        let endpoint = if url == EP_CONV {
            "epconv"
        } else {
            "meeting_controller"
        };
        let token_started = StdInstant::now();
        let mut token = match self.auth.access_token(IC3_RESOURCE, IC3_SCOPE).await {
            Ok(token) => {
                self.trace_phase("signaling_access_token", token_started, "ok", "none");
                token
            }
            Err(error) => {
                self.trace_phase(
                    "signaling_access_token",
                    token_started,
                    "error",
                    "meeting_signaling_auth",
                );
                return Err(AppError::new("meeting_signaling_auth", error.message));
            }
        };
        for attempt in 0..2 {
            let started = StdInstant::now();
            let response = match self
                .http
                .post(&routed)
                .bearer_auth(&token)
                .header("X-Microsoft-Skype-Chain-ID", &self.chain_id)
                .header("X-Microsoft-Skype-Message-ID", uuid::Uuid::new_v4().to_string())
                .header("X-Microsoft-Skype-Client", "SkypeSpaces/1415/26091712213/os=windows; osVer=NT 10.0; deviceType=computer; browser=chrome; browserVer=155.0.0.0/TsCallingVersion=2026.36.01.5/Ovb=97a9cc3f0dd74681da27f28dfcebcf05da30ef6e")
                .header("MS-Teams-Region", "de")
                .header("MS-Teams-Partition", "de01")
                .header("MS-Teams-Ring", "general")
                .header("X-MS-Migration", "True")
                .header("content-type", "application/json")
                .json(&body)
                .send()
                .await
            {
                Ok(response) => response,
                Err(error) => {
                    self.trace_http_request(
                        request,
                        endpoint,
                        attempt as u8,
                        None,
                        started,
                        "transport_error",
                    );
                    return Err(AppError::new("meeting_signaling", error.to_string()));
                }
            };
            let status = response.status();
            if status.as_u16() == 401 && attempt == 0 {
                self.trace_http_request(
                    request,
                    endpoint,
                    attempt as u8,
                    Some(status.as_u16()),
                    started,
                    "refresh_token",
                );
                let refresh_started = StdInstant::now();
                token = match self
                    .auth
                    .refresh_access_token(IC3_RESOURCE, IC3_SCOPE)
                    .await
                {
                    Ok(token) => {
                        self.trace_phase("signaling_refresh_token", refresh_started, "ok", "none");
                        token
                    }
                    Err(error) => {
                        self.trace_phase(
                            "signaling_refresh_token",
                            refresh_started,
                            "error",
                            "meeting_signaling_auth",
                        );
                        return Err(AppError::new("meeting_signaling_auth", error.message));
                    }
                };
                continue;
            }
            let text = match response.text().await {
                Ok(text) => text,
                Err(error) => {
                    self.trace_http_request(
                        request,
                        endpoint,
                        attempt as u8,
                        Some(status.as_u16()),
                        started,
                        "body_error",
                    );
                    return Err(AppError::new("meeting_signaling", error.to_string()));
                }
            };
            if !status.is_success() {
                self.trace_http_request(
                    request,
                    endpoint,
                    attempt as u8,
                    Some(status.as_u16()),
                    started,
                    "http_error",
                );
                let excerpt = text.chars().take(240).collect::<String>();
                return Err(AppError::new(
                    "meeting_signaling",
                    format!("Teams respondeu HTTP {}: {}", status.as_u16(), excerpt),
                ));
            }
            if text.trim().is_empty() {
                self.trace_http_request(
                    request,
                    endpoint,
                    attempt as u8,
                    Some(status.as_u16()),
                    started,
                    "ok_empty_body",
                );
                return Ok(Value::Null);
            }
            return match serde_json::from_str(&text) {
                Ok(value) => {
                    self.trace_http_request(
                        request,
                        endpoint,
                        attempt as u8,
                        Some(status.as_u16()),
                        started,
                        "ok",
                    );
                    Ok(value)
                }
                Err(error) => {
                    self.trace_http_request(
                        request,
                        endpoint,
                        attempt as u8,
                        Some(status.as_u16()),
                        started,
                        "invalid_json",
                    );
                    Err(AppError::new(
                        "meeting_signaling_response",
                        format!("Resposta Teams inválida: {error}"),
                    ))
                }
            };
        }
        Err(AppError::new(
            "meeting_signaling_auth",
            "Teams recusou a autorização da sinalização.",
        ))
    }
}

fn routed_url(url: &str) -> Result<String, AppError> {
    let parsed = url::Url::parse(url).map_err(|_| {
        AppError::new(
            "meeting_signaling_url",
            "O endpoint de sinalização Teams é inválido.",
        )
    })?;
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(AppError::new(
            "meeting_signaling_url",
            "O endpoint de sinalização Teams não é HTTPS válido.",
        ));
    }
    let host = parsed.host_str().ok_or_else(|| {
        AppError::new(
            "meeting_signaling_url",
            "O endpoint de sinalização não tem host.",
        )
    })?;
    if host == "teams.microsoft.com" || host.ends_with(".teams.microsoft.com") {
        return Ok(parsed.to_string());
    }
    if host.len() > ".skype.com".len()
        && host.ends_with(".skype.com")
        && host.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'.' || byte == b'-'
        })
        && !host.contains("..")
    {
        let query = parsed
            .query()
            .map_or_else(String::new, |query| format!("?{query}"));
        return Ok(format!("{FLIGHTPROXY_EP}/{host}{}{query}", parsed.path()));
    }
    Err(AppError::new(
        "meeting_signaling_url",
        format!("Endpoint Teams recusado por segurança: {host}"),
    ))
}

#[cfg(test)]
mod participant_experience_tests {
    use super::*;

    #[test]
    fn speaking_tracker_requires_attack_and_tracks_participants_independently() {
        let start = Instant::now();
        let mut tracker = SpeakingActivityTracker::default();

        for index in 0..SPEAKING_ATTACK_PACKETS {
            let transition = tracker.observe(
                "participant-a",
                true,
                start + Duration::from_millis(u64::from(index) * 20),
            );
            assert_eq!(
                transition,
                (index + 1 == SPEAKING_ATTACK_PACKETS).then_some(true)
            );
        }

        for index in 0..SPEAKING_ATTACK_PACKETS {
            let transition = tracker.observe(
                "participant-b",
                true,
                start + Duration::from_millis(100 + u64::from(index) * 20),
            );
            assert_eq!(
                transition,
                (index + 1 == SPEAKING_ATTACK_PACKETS).then_some(true)
            );
        }

        assert!(tracker.participants["participant-a"].speaking);
        assert!(tracker.participants["participant-b"].speaking);
    }

    #[test]
    fn speaking_tracker_holds_through_short_silence_then_expires() {
        let start = Instant::now();
        let mut tracker = SpeakingActivityTracker::default();
        for index in 0..SPEAKING_ATTACK_PACKETS {
            tracker.observe(
                "participant-a",
                true,
                start + Duration::from_millis(u64::from(index) * 10),
            );
        }

        tracker.observe("participant-a", false, start + Duration::from_millis(100));
        tracker.observe("participant-a", false, start + Duration::from_millis(200));
        assert!(
            tracker
                .expire(start + Duration::from_millis(479))
                .is_empty()
        );
        assert_eq!(
            tracker.expire(start + Duration::from_millis(480)),
            vec![String::from("participant-a")]
        );
    }

    #[test]
    fn speaking_tracker_discards_departed_participant_state() {
        let start = Instant::now();
        let mut tracker = SpeakingActivityTracker::default();
        for index in 0..SPEAKING_ATTACK_PACKETS {
            tracker.observe(
                "participant-a",
                true,
                start + Duration::from_millis(u64::from(index) * 20),
            );
        }
        tracker.observe("participant-b", false, start);

        let available = HashSet::from([String::from("participant-b")]);
        assert_eq!(
            tracker.clear_unavailable(&available),
            vec![String::from("participant-a")]
        );
        assert!(!tracker.participants.contains_key("participant-a"));
        assert!(tracker.participants.contains_key("participant-b"));
    }

    #[test]
    fn muted_and_unknown_roster_states_are_not_treated_as_open() {
        let roster = json!({"participants": {
            "participant-a": {"isMuted": true},
            "participant-b": {"muted": false},
            "participant-c": {}
        }});
        assert_eq!(
            roster_participant_muted(&roster, "PARTICIPANT-A"),
            Some(true)
        );
        assert_eq!(
            roster_participant_muted(&roster, "participant-b"),
            Some(false)
        );
        assert_eq!(roster_participant_muted(&roster, "participant-c"), None);
        assert_eq!(roster_participant_muted(&roster, "missing"), None);
    }

    #[test]
    fn speaking_requires_an_open_microphone_and_positive_voice_activity() {
        assert!(!remote_voice_activity_allowed(Some(true), Some(true)));
        assert!(!remote_voice_activity_allowed(None, Some(true)));
        assert!(!remote_voice_activity_allowed(Some(false), None));
        assert!(!remote_voice_activity_allowed(Some(false), Some(false)));
        assert!(remote_voice_activity_allowed(Some(false), Some(true)));

        assert!(!local_voice_activity_detected(false, Some(true), Some(0.5)));
        assert!(!local_voice_activity_detected(true, None, None));
        assert!(!local_voice_activity_detected(true, None, Some(f32::NAN)));
        assert!(!local_voice_activity_detected(
            true,
            None,
            Some(LOCAL_SPEAKING_RMS_THRESHOLD / 2.0)
        ));
        assert!(local_voice_activity_detected(
            true,
            None,
            Some(LOCAL_SPEAKING_RMS_THRESHOLD)
        ));
        assert!(local_voice_activity_detected(true, Some(true), Some(0.001)));
        assert!(!local_voice_activity_detected(true, Some(false), Some(0.5)));
    }

    #[test]
    fn audio_and_video_sources_map_only_outbound_streams_to_roster_identity() {
        let roster = json!({"participants": {
            "participant-a": {"endpoints": {"endpoint-a": {"call": {"mediaStreams": [
                {"type": "audio", "direction": "sendonly", "sourceId": "101"},
                {"type": "video", "direction": "sendrecv", "sourceId": 102},
                {"type": "audio", "direction": "recvonly", "sourceId": 103},
                {"type": "video", "direction": "inactive", "sourceId": 104}
            ]}}}},
            "participant-b": {"endpoints": {"endpoint-b": {"call": {"mediaStreams": [
                {"type": "audio", "direction": "sendonly", "sourceId": 201},
                {"type": "video", "direction": "sendonly", "sourceId": 202}
            ]}}}}
        }});

        assert_eq!(
            audio_sources_from_roster(&roster)
                .get(&101)
                .map(String::as_str),
            Some("participant-a")
        );
        assert_eq!(
            audio_sources_from_roster(&roster)
                .get(&201)
                .map(String::as_str),
            Some("participant-b")
        );
        assert!(!audio_sources_from_roster(&roster).contains_key(&103));
        assert!(!audio_sources_from_roster(&roster).contains_key(&102));
        assert_eq!(
            video_sources_from_roster(&roster)
                .get(&102)
                .map(String::as_str),
            Some("participant-a")
        );
        assert_eq!(
            video_sources_from_roster(&roster)
                .get(&202)
                .map(String::as_str),
            Some("participant-b")
        );
        assert!(!video_sources_from_roster(&roster).contains_key(&104));
    }

    #[test]
    fn network_quality_is_absent_without_statistics_and_bounded_to_four_levels() {
        assert_eq!(network_quality_level(None, None), None);
        assert_eq!(network_quality_level(Some(10.0), Some(0.2)), Some(4));
        assert_eq!(network_quality_level(Some(35.0), Some(0.2)), Some(3));
        assert_eq!(network_quality_level(Some(20.0), Some(4.0)), Some(2));
        assert_eq!(network_quality_level(Some(100.0), Some(0.0)), Some(1));
        assert_eq!(
            network_quality_level(Some(f32::NAN), Some(f32::INFINITY)),
            None
        );
    }

    #[test]
    fn local_network_quality_uses_worst_reported_outbound_stream_and_stays_unknown_without_reports()
    {
        assert_eq!(aggregate_network_quality([]), None);
        assert_eq!(
            aggregate_network_quality([(Some(10.0), Some(0.0)), (Some(55.0), Some(0.0))]),
            Some(2)
        );
        assert_eq!(
            aggregate_network_quality([(None, None), (Some(20.0), Some(4.0))]),
            Some(2)
        );
    }

    #[test]
    fn participant_preview_throttle_caps_updates_without_delaying_first_frame() {
        let start = StdInstant::now();
        let mut last = None;
        assert!(should_publish_participant_preview(&mut last, start));
        assert!(!should_publish_participant_preview(
            &mut last,
            start + Duration::from_millis(65)
        ));
        assert!(should_publish_participant_preview(
            &mut last,
            start + PARTICIPANT_PREVIEW_INTERVAL
        ));
    }
}
