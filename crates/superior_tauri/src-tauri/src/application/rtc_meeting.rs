//! Call session orchestration. Teams signaling, RTC transport and native
//! media each own their resources and communicate through their public APIs.

use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc::{self as std_mpsc, Receiver, SyncSender, TrySendError},
    },
    thread,
    time::Duration,
};

use base64::Engine as _;
use serde_json::Value;
use session::Session;
use superiorteams_media_engine::{
    MediaEngine, RealtimeVideoDecoder, RealtimeVideoEncoder, VideoBackgroundImage,
    VideoCaptureRequest, VideoPreviewFrame, VideoProcessingSettings, VideoSourceId,
    VideoSourceKind,
    core::codec::{
        EncodedVideoPacket, EncodedVideoPacketMetadata, EncodedVideoStreamConfig,
        HardwareAccelerationPolicy, VideoCodec, VideoCodecProfile, VideoEncoderConfig,
    },
};
use superiorteams_teams_signaling::{
    sdp::OfferPlan,
    signaling::{Conversation, LeaveReason, MeetingTarget, Signaling},
    trouter_events::CallEvent,
};
use tokio::{
    sync::mpsc,
    task::JoinHandle,
    time::{Instant, timeout},
};

use crate::{
    application::meeting_voice::{MeetingVoice, VoiceSettings, VoiceSource, VoiceUpdate},
    errors::AppError,
    infrastructure::remote::meeting_signaling::{MeetingSignaling, TeamsRtcOffer},
    meeting_rtc::{ConnectionState, Event, H264Track, RtcPeer},
};

const KEEP_ALIVE_TIMEOUT: Duration = Duration::from_secs(8);
const STOP_TIMEOUT: Duration = Duration::from_secs(4);
const JOIN_TIMEOUT: Duration = Duration::from_secs(60);

pub enum MeetingEvent {
    Transport(Event),
    Signaling(CallEvent),
    Microphone(bool),
    Level(f32),
    Preview {
        source: VideoSourceKind,
        frame: VideoPreviewFrame,
    },
    RemotePreview {
        source_id: u32,
        frame: VideoPreviewFrame,
    },
    RemoteTrackClosed {
        source_id: u32,
    },
    MediaFailure {
        code: &'static str,
        detail: String,
    },
}

pub struct RtcMeeting {
    pub signaling: MeetingSignaling,
    pub conversation: Conversation,
    pub target: MeetingTarget,
    peer: RtcPeer,
    voice: MeetingVoice,
    camera_track: H264Track,
    share_track: H264Track,
    video_events: mpsc::Receiver<VideoWorkerEvent>,
    video_sender: mpsc::Sender<VideoWorkerEvent>,
    camera_stream: Option<NativeVideoStream>,
    screen_stream: Option<NativeVideoStream>,
    camera_auto_framing: Arc<AtomicBool>,
    camera_brightness: Arc<AtomicBool>,
    camera_soft_focus: Arc<AtomicU32>,
    camera_background_blur: Arc<AtomicBool>,
    camera_background_image: Arc<std::sync::Mutex<Option<Arc<VideoBackgroundImage>>>>,
    camera_enabled: bool,
    camera_id: Option<String>,
    remote_video_config: Option<Arc<EncodedVideoStreamConfig>>,
    remote_video: HashMap<u32, RemoteVideoStream>,
    remote_tracks: HashMap<String, u32>,
    voice_enabled: bool,
    offer: Option<TeamsRtcOffer>,
    broker: Option<SignalingTask>,
    keep_alive: Option<(String, SignalingTask)>,
    join_deadline: Option<Instant>,
    connected: bool,
}

#[derive(Clone, Debug)]
pub struct VideoSettings {
    pub camera_enabled: bool,
    /// Device key exposed by the UI; an empty or invalid key selects the first
    /// available engine camera.
    pub camera_id: Option<String>,
    pub auto_framing: bool,
    pub adjust_brightness: bool,
    pub soft_focus_strength: Option<u8>,
    pub background_blur: bool,
    pub background_image: Option<Arc<VideoBackgroundImage>>,
}

enum VideoWorkerEvent {
    Preview {
        source: VideoSourceKind,
        frame: VideoPreviewFrame,
    },
    RemotePreview {
        source_id: u32,
        frame: VideoPreviewFrame,
    },
    RemoteFailure {
        source_id: u32,
        detail: String,
    },
    Encoded {
        source: VideoSourceKind,
        config: Arc<EncodedVideoStreamConfig>,
        packet: EncodedVideoPacket,
    },
    Failure {
        source: VideoSourceKind,
        detail: String,
    },
    EffectFallback {
        detail: String,
    },
}

struct RemoteVideoPacket {
    timestamp: u32,
    annex_b: bytes::Bytes,
}

struct RemoteVideoStream {
    input: Option<SyncSender<RemoteVideoPacket>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl RemoteVideoStream {
    fn start(
        source_id: u32,
        initial_config: Option<Arc<EncodedVideoStreamConfig>>,
        events: mpsc::Sender<VideoWorkerEvent>,
    ) -> std::io::Result<Self> {
        let (input, packets) = std_mpsc::sync_channel(4);
        let worker = thread::Builder::new()
            .name(format!("meeting-native-video-decoder-{source_id}"))
            .spawn(move || run_remote_video_decoder(source_id, initial_config, packets, events))?;
        Ok(Self {
            input: Some(input),
            worker: Some(worker),
        })
    }

    fn try_send(&self, packet: RemoteVideoPacket) -> Result<(), TrySendError<RemoteVideoPacket>> {
        self.input
            .as_ref()
            .expect("remote decoder input exists until stop")
            .try_send(packet)
    }

    fn stop(mut self) {
        self.input.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for RemoteVideoStream {
    fn drop(&mut self) {
        self.input.take();
    }
}

struct NativeVideoStream {
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

impl NativeVideoStream {
    fn start(
        source: VideoSourceId,
        source_kind: VideoSourceKind,
        frames_per_second: u32,
        capture_frames: Option<Receiver<superiorteams_media_engine::core::frame::VideoFrame>>,
        auto_framing: Arc<AtomicBool>,
        brightness: Arc<AtomicBool>,
        soft_focus: Arc<AtomicU32>,
        background_blur: Arc<AtomicBool>,
        background_image: Arc<std::sync::Mutex<Option<Arc<VideoBackgroundImage>>>>,
        events: mpsc::Sender<VideoWorkerEvent>,
    ) -> std::io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = stop.clone();
        let worker = thread::Builder::new()
            .name(
                match source_kind {
                    VideoSourceKind::Camera => "meeting-native-camera-encoder",
                    VideoSourceKind::Display | VideoSourceKind::Window => {
                        "meeting-native-screen-encoder"
                    }
                }
                .into(),
            )
            .spawn(move || {
                run_video_worker(
                    source,
                    source_kind,
                    frames_per_second,
                    capture_frames,
                    auto_framing,
                    brightness,
                    soft_focus,
                    background_blur,
                    background_image,
                    worker_stop,
                    events,
                )
            })?;
        Ok(Self {
            stop,
            worker: Some(worker),
        })
    }

    fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for NativeVideoStream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

impl RtcMeeting {
    pub async fn join(
        session: Session,
        join_url: &str,
        meeting_data: Option<&Value>,
        voice_settings: VoiceSettings,
        video_settings: VideoSettings,
        camera_frames: Option<Receiver<superiorteams_media_engine::core::frame::VideoFrame>>,
    ) -> Result<Self, AppError> {
        let (video_sender, video_events) = mpsc::channel(8);
        let camera_auto_framing = Arc::new(AtomicBool::new(video_settings.auto_framing));
        let camera_brightness = Arc::new(AtomicBool::new(video_settings.adjust_brightness));
        let camera_soft_focus = Arc::new(AtomicU32::new(u32::from(
            video_settings
                .soft_focus_strength
                .unwrap_or_default()
                .min(100),
        )));
        let camera_background_blur = Arc::new(AtomicBool::new(video_settings.background_blur));
        let camera_background_image = Arc::new(std::sync::Mutex::new(
            video_settings.background_image.clone(),
        ));
        let camera_source = if video_settings.camera_enabled {
            Some(resolve_camera_source(video_settings.camera_id.as_deref())?)
        } else {
            None
        };
        let mut camera_stream = camera_source
            .map(|source| {
                NativeVideoStream::start(
                    source,
                    VideoSourceKind::Camera,
                    30,
                    camera_frames,
                    camera_auto_framing.clone(),
                    camera_brightness.clone(),
                    camera_soft_focus.clone(),
                    camera_background_blur.clone(),
                    camera_background_image.clone(),
                    video_sender.clone(),
                )
                .map_err(|error| app_error("meeting_camera_worker", error))
            })
            .transpose()?;

        // Begin AVFoundation capture while authentication/signaling opens,
        // target resolution runs, and the RTC peer is prepared. This moves
        // device startup ahead of offer creation, reducing work left on the
        // path to the first outbound camera frame.
        let signaling = match MeetingSignaling::open(session, false).await {
            Ok(signaling) => signaling,
            Err(error) => {
                if let Some(mut stream) = camera_stream.take() {
                    let _ = tokio::task::spawn_blocking(move || stream.stop()).await;
                }
                return Err(app_error("meeting_engine", error));
            }
        };
        let setup = tokio::try_join!(
            async {
                signaling
                    .resolve_target(meeting_data, join_url)
                    .await
                    .map_err(|error| app_error("meeting_resolve", error))
            },
            signaling.open_rtc_peer(),
        );
        let (target, mut peer) = match setup {
            Ok(setup) => setup,
            Err(error) => {
                if let Some(mut stream) = camera_stream.take() {
                    let _ = tokio::task::spawn_blocking(move || stream.stop()).await;
                }
                return Err(error);
            }
        };
        let voice_enabled = voice_settings.enabled;
        let voice = MeetingVoice::attach(
            &mut peer,
            VoiceSettings {
                enabled: false,
                ..voice_settings
            },
        )
        .map_err(|error| app_error("meeting_voice", error))?;
        let camera_track = H264Track::attach(&mut peer, "main-video", "camera")
            .map_err(|error| app_error("meeting_camera_track", error))?;
        for _ in 2..=10 {
            peer.add_video_receiver()
                .map_err(|error| app_error("meeting_video_receiver", error))?;
        }
        let share_track = H264Track::attach(&mut peer, "applicationsharing-video", "screen")
            .map_err(|error| app_error("meeting_share_track", error))?;
        // Keep the screen video MID at 11 as required by Teams' offer plan;
        // append the optional system-audio track after all negotiated video MIDs.
        let gallery_mids = (2..=10).map(|mid| mid.to_string()).collect::<Vec<_>>();
        let plan = OfferPlan {
            screen_share_mids: vec!["11".to_owned()],
            fold_groups: vec![gallery_mids.clone()],
            gallery_mids,
        };
        peer.create_channel("main-channel")
            .map_err(|error| app_error("meeting_channel", error))?;
        let offer = TeamsRtcOffer::create(&mut peer, &plan)?;
        let media_leg = uuid::Uuid::new_v4().to_string();
        // The microphone may start disabled, but screen sharing can later
        // explicitly enable system audio on the same negotiated audio line.
        let modalities = vec!["Audio".to_owned(), "Video".to_owned()];
        let conversation = match signaling
            .join_with_offer(target.clone(), &offer, &media_leg, &modalities)
            .await
        {
            Ok(conversation) => conversation,
            Err(error) => {
                if let Some(mut stream) = camera_stream.take() {
                    let _ = tokio::task::spawn_blocking(move || stream.stop()).await;
                }
                return Err(app_error("meeting_join", error));
            }
        };

        let broker = conversation.link("subscribe").ok().map(|url| {
            SignalingTask(tokio::spawn(poll_broker(
                signaling.api.clone(),
                url.to_owned(),
            )))
        });
        Ok(Self {
            signaling,
            conversation,
            target,
            peer,
            voice,
            camera_track,
            share_track,
            video_events,
            video_sender,
            camera_stream,
            screen_stream: None,
            camera_auto_framing,
            camera_brightness,
            camera_soft_focus,
            camera_background_blur,
            camera_background_image,
            camera_enabled: video_settings.camera_enabled,
            camera_id: video_settings.camera_id,
            remote_video_config: None,
            remote_video: HashMap::new(),
            remote_tracks: HashMap::new(),
            voice_enabled,
            offer: Some(offer),
            broker,
            keep_alive: None,
            join_deadline: Some(Instant::now() + JOIN_TIMEOUT),
            connected: false,
        })
    }

    pub async fn next_event(&mut self) -> Result<MeetingEvent, AppError> {
        loop {
            tokio::select! {
                event = self.peer.next_event() => {
                    let event = event.map_err(|error| app_error("meeting_transport", error))?;
                    match &event {
                        Event::VideoAccessUnit { track_id, source_id, timestamp, annex_b } => {
                            self.remote_tracks.insert(track_id.clone(), *source_id);
                            if !self.remote_video.contains_key(source_id) {
                                let stream = RemoteVideoStream::start(
                                    *source_id,
                                    self.remote_video_config.clone(),
                                    self.video_sender.clone(),
                                ).map_err(|error| app_error("meeting_video_decoder", error))?;
                                self.remote_video.insert(*source_id, stream);
                            }
                            if let Some(stream) = self.remote_video.get(source_id) {
                                let _ = stream.try_send(RemoteVideoPacket {
                                    timestamp: *timestamp,
                                    annex_b: annex_b.clone(),
                                });
                            }
                            continue;
                        }
                        Event::TrackClosed(track_id) => {
                            if let Some(source_id) = self.remote_tracks.remove(track_id) {
                                if let Some(stream) = self.remote_video.remove(&source_id) {
                                    let _ = tokio::task::spawn_blocking(move || stream.stop()).await;
                                }
                                return Ok(MeetingEvent::RemoteTrackClosed { source_id });
                            }
                        }
                        _ => {}
                    }
                    if let Event::Connection(state) = &event {
                        self.connected = *state == ConnectionState::Connected;
                        if self.connected {
                            self.join_deadline = None;
                        }
                        self.voice.update_settings(|settings| settings.enabled = self.connected && self.voice_enabled);
                    }
                    self.voice.receive(&event);
                    return Ok(MeetingEvent::Transport(event));
                }
                signal = self.signaling.events.recv() => {
                    let signal = signal.ok_or_else(|| app_error("meeting_signaling", "Teams callback stream ended"))?;
                    match &signal {
                        CallEvent::Acceptance(answer) => {
                            if answer.in_lobby() {
                                self.join_deadline = None;
                            }
                            self.apply_answer(&answer.sdp)?;
                            self.update_call_leg(answer.links.get("callLeg"), answer.keep_alive_seconds);
                        }
                        CallEvent::MediaAnswer(answer) => {
                            self.apply_answer(&answer.sdp)?;
                            self.update_call_leg(answer.links.get("callLeg"), None);
                        }
                        _ => {}
                    }
                    return Ok(MeetingEvent::Signaling(signal));
                }
                voice = self.voice.recv() => {
                    match voice {
                        Some(VoiceUpdate::Packet { source, media, rms, generation }) if self.connected => {
                            self.voice.transmit(&mut self.peer, media, generation, source).await
                                .map_err(|error| app_error("meeting_audio_transport", error))?;
                            if source == VoiceSource::Microphone { return Ok(MeetingEvent::Level(rms)); }
                            continue;
                        }
                        Some(VoiceUpdate::Packet { .. }) => continue,
                        Some(VoiceUpdate::Microphone { enabled }) => {
                            return Ok(MeetingEvent::Microphone(enabled));
                        }
                        Some(VoiceUpdate::Failure { code, detail }) => {
                            return Ok(MeetingEvent::MediaFailure { code, detail });
                        }
                        None => return Err(app_error("meeting_voice", "native voice worker ended")),
                    }
                }
                video = self.video_events.recv() => {
                    match video {
                        Some(VideoWorkerEvent::Preview { source, frame }) => {
                            return Ok(MeetingEvent::Preview { source, frame });
                        }
                        Some(VideoWorkerEvent::RemotePreview { source_id, frame }) => {
                            return Ok(MeetingEvent::RemotePreview { source_id, frame });
                        }
                        Some(VideoWorkerEvent::RemoteFailure { source_id, detail }) => {
                            return Ok(MeetingEvent::MediaFailure {
                                code: "meeting_remote_video",
                                detail: format!("remote source {source_id}: {detail}"),
                            });
                        }
                        Some(VideoWorkerEvent::Encoded { source, config, packet }) => {
                            match source {
                                VideoSourceKind::Camera => {
                                    self.camera_track
                                        .send_access_unit(&mut self.peer, &config, &packet)
                                        .await
                                }
                                VideoSourceKind::Display | VideoSourceKind::Window => {
                                    self.share_track
                                        .send_access_unit(&mut self.peer, &config, &packet)
                                        .await
                                }
                            }
                            .map_err(|error| app_error("meeting_video_transport", error))?;
                            continue;
                        }
                        Some(VideoWorkerEvent::Failure { source, detail }) => {
                            return Ok(MeetingEvent::MediaFailure {
                                code: match source {
                                    VideoSourceKind::Camera => "meeting_camera",
                                    VideoSourceKind::Display | VideoSourceKind::Window => "meeting_screen",
                                },
                                detail,
                            });
                        }
                        Some(VideoWorkerEvent::EffectFallback { detail }) => {
                            return Ok(MeetingEvent::MediaFailure {
                                code: "meeting_background_effect",
                                detail,
                            });
                        }
                        None => continue,
                    }
                }
                _ = wait_until(self.join_deadline) => {
                    return Err(app_error("meeting_connect", "Teams did not establish a media connection"));
                }
            }
        }
    }

    pub fn update_voice(&mut self, edit: impl FnOnce(&mut VoiceSettings)) {
        let mut settings = self.voice.settings();
        settings.enabled = self.voice_enabled;
        edit(&mut settings);
        self.voice_enabled = settings.enabled;
        settings.enabled &= self.connected;
        self.voice.update_settings(|value| *value = settings);
    }

    pub fn voice_settings(&self) -> VoiceSettings {
        self.voice.settings()
    }

    pub fn set_microphone(&mut self, enabled: bool) {
        self.update_voice(|settings| settings.unmuted = enabled);
    }

    pub fn select_audio_device(&mut self, kind: &str, id: &str) -> Result<(), AppError> {
        let id = (id != "system-default").then(|| id.to_owned());
        match kind {
            "input" => self.update_voice(|settings| settings.input_id = id),
            "output" => self.update_voice(|settings| settings.output_id = id),
            _ => {
                return Err(app_error(
                    "meeting_device_kind",
                    "Invalid audio device kind.",
                ));
            }
        }
        Ok(())
    }

    pub async fn set_camera(
        &mut self,
        enabled: bool,
        camera_id: Option<&str>,
    ) -> Result<(), AppError> {
        self.camera_enabled = enabled;
        self.camera_id = camera_id.map(str::to_owned);
        if let Some(mut stream) = self.camera_stream.take() {
            let _ = tokio::task::spawn_blocking(move || stream.stop()).await;
        }
        if enabled {
            let source = resolve_camera_source(camera_id)?;
            self.camera_stream = Some(
                NativeVideoStream::start(
                    source,
                    VideoSourceKind::Camera,
                    30,
                    None,
                    self.camera_auto_framing.clone(),
                    self.camera_brightness.clone(),
                    self.camera_soft_focus.clone(),
                    self.camera_background_blur.clone(),
                    self.camera_background_image.clone(),
                    self.video_sender.clone(),
                )
                .map_err(|error| app_error("meeting_camera_worker", error))?,
            );
        }
        Ok(())
    }

    pub async fn start_screen_share(
        &mut self,
        source: VideoSourceId,
        share_sound: bool,
    ) -> Result<(), AppError> {
        if !matches!(source, VideoSourceId::Display(_) | VideoSourceId::Window(_)) {
            return Err(app_error(
                "meeting_screen_source",
                "The selected source is not a display or window.",
            ));
        }
        if let Some(mut stream) = self.screen_stream.take() {
            let _ = tokio::task::spawn_blocking(move || stream.stop()).await;
        }
        let kind = match source {
            VideoSourceId::Display(_) => VideoSourceKind::Display,
            VideoSourceId::Window(_) => VideoSourceKind::Window,
            VideoSourceId::Camera(_) => unreachable!(),
            VideoSourceId::DefaultCamera => unreachable!(),
        };
        self.screen_stream = Some(
            NativeVideoStream::start(
                source,
                kind,
                15,
                None,
                Arc::new(AtomicBool::new(false)),
                Arc::new(AtomicBool::new(false)),
                Arc::new(AtomicU32::new(0)),
                Arc::new(AtomicBool::new(false)),
                Arc::new(std::sync::Mutex::new(None)),
                self.video_sender.clone(),
            )
            .map_err(|error| app_error("meeting_screen_worker", error))?,
        );
        self.update_voice(|settings| settings.share_sound_enabled = share_sound);
        Ok(())
    }

    pub async fn stop_screen_share(&mut self) {
        if let Some(mut stream) = self.screen_stream.take() {
            let _ = tokio::task::spawn_blocking(move || stream.stop()).await;
        }
        self.update_voice(|settings| settings.share_sound_enabled = false);
    }

    pub fn set_camera_processing(
        &self,
        auto_framing: bool,
        brightness: bool,
        soft_focus_strength: Option<u8>,
    ) {
        self.camera_auto_framing
            .store(auto_framing, Ordering::Release);
        self.camera_brightness.store(brightness, Ordering::Release);
        self.camera_soft_focus.store(
            u32::from(soft_focus_strength.unwrap_or_default().min(100)),
            Ordering::Release,
        );
    }

    pub fn set_background_blur(&self, enabled: bool) {
        self.camera_background_blur
            .store(enabled, Ordering::Release);
    }

    pub fn set_background_image(&self, image: Option<Arc<VideoBackgroundImage>>) {
        if let Ok(mut current) = self.camera_background_image.lock() {
            *current = image.clone();
        }
    }

    pub async fn close(self) {
        let Self {
            signaling,
            conversation,
            peer,
            broker,
            keep_alive,
            voice,
            camera_stream,
            screen_stream,
            remote_video,
            ..
        } = self;
        drop(voice);
        drop(broker);
        drop(keep_alive);
        let video_stop = tokio::task::spawn_blocking(move || {
            if let Some(mut stream) = camera_stream {
                stream.stop();
            }
            if let Some(mut stream) = screen_stream {
                stream.stop();
            }
            for (_, stream) in remote_video {
                stream.stop();
            }
        });
        let _ = tokio::join!(
            timeout(STOP_TIMEOUT, peer.close()),
            timeout(
                STOP_TIMEOUT,
                signaling
                    .api
                    .leave(&conversation, &signaling.participant, LeaveReason::Hangup)
            ),
            video_stop,
        );
        signaling.close().await;
    }

    fn apply_answer(&mut self, sdp: &str) -> Result<(), AppError> {
        self.remote_video_config = parse_remote_video_config(sdp).map(Arc::new);
        if !sdp.is_empty()
            && let Some(offer) = self.offer.take()
        {
            offer.apply_answer(&mut self.peer, sdp)?;
        }
        Ok(())
    }

    fn update_call_leg(&mut self, link: Option<&String>, keep_alive_seconds: Option<u64>) {
        if let Some(link) = link
            && (keep_alive_seconds.is_some()
                || self
                    .keep_alive
                    .as_ref()
                    .is_none_or(|(current, _)| current != link))
        {
            let seconds = keep_alive_seconds.unwrap_or(2700).clamp(60, 24 * 3600);
            let period = Duration::from_millis(seconds * 900);
            let signaling = self.signaling.api.clone();
            let url = link.clone();
            let work = SignalingTask(tokio::spawn(async move {
                loop {
                    tokio::time::sleep(period).await;
                    let _ = timeout(KEEP_ALIVE_TIMEOUT, signaling.keep_call_alive(&url)).await;
                }
            }));
            self.keep_alive = Some((link.clone(), work));
        }
    }
}

fn parse_remote_video_config(sdp: &str) -> Option<EncodedVideoStreamConfig> {
    let description = superiorteams_teams_signaling::sdp::parse(sdp).ok()?;
    for media in description
        .media
        .iter()
        .filter(|media| media.kind == "video")
    {
        let parameter_sets = media.values("fmtp").find_map(|value| {
            let (_, parameters) = value.split_once(' ')?;
            parameters
                .split(';')
                .find_map(|parameter| parameter.trim().strip_prefix("sprop-parameter-sets="))
                .map(|sets| {
                    sets.split(',')
                        .filter_map(|set| {
                            base64::engine::general_purpose::STANDARD.decode(set).ok()
                        })
                        .collect::<Vec<_>>()
                })
                .filter(|sets| {
                    sets.iter()
                        .any(|set| set.first().is_some_and(|byte| byte & 0x1f == 7))
                        && sets
                            .iter()
                            .any(|set| set.first().is_some_and(|byte| byte & 0x1f == 8))
                })
        });
        let Some(parameter_sets) = parameter_sets else {
            continue;
        };
        let dimensions = media.values("framesize").find_map(|value| {
            let (_, dimensions) = value.split_once(' ')?;
            let (width, height) = dimensions.split_once('-')?;
            Some((width.parse::<u32>().ok()?, height.parse::<u32>().ok()?))
        });
        let (width, height) = dimensions.unwrap_or((1280, 720));
        if let Ok(config) =
            EncodedVideoStreamConfig::new(VideoCodec::H264, width, height, 4, parameter_sets)
        {
            return Some(config);
        }
    }
    None
}

fn run_remote_video_decoder(
    source_id: u32,
    initial_config: Option<Arc<EncodedVideoStreamConfig>>,
    packets: std_mpsc::Receiver<RemoteVideoPacket>,
    events: mpsc::Sender<VideoWorkerEvent>,
) {
    let video = MediaEngine::for_host().realtime_video_io();
    let mut config = initial_config;
    let mut decoder: Option<Box<dyn RealtimeVideoDecoder>> = None;
    let mut sequence = 0_u64;
    let mut last_rtp_timestamp = None::<u32>;
    let mut unwrapped_rtp_ticks = 0_u64;
    while let Ok(access_unit) = packets.recv() {
        let nals = match h264_nals(&access_unit.annex_b) {
            Some(nals) => nals,
            None => continue,
        };
        if config.is_none() {
            let parameter_sets = nals
                .iter()
                .filter(|nal| nal.first().is_some_and(|byte| matches!(byte & 0x1f, 7 | 8)))
                .map(|nal| nal.to_vec())
                .collect::<Vec<_>>();
            if parameter_sets.iter().any(|nal| nal[0] & 0x1f == 7)
                && parameter_sets.iter().any(|nal| nal[0] & 0x1f == 8)
            {
                config =
                    EncodedVideoStreamConfig::new(VideoCodec::H264, 1280, 720, 4, parameter_sets)
                        .ok()
                        .map(Arc::new);
            }
        }
        let Some(stream_config) = config.as_ref() else {
            continue;
        };
        if decoder.is_none() {
            match video.open_decoder(
                stream_config.clone(),
                HardwareAccelerationPolicy::PreferHardware,
                3,
            ) {
                Ok(opened) => decoder = Some(opened),
                Err(error) => {
                    let _ = events.try_send(VideoWorkerEvent::RemoteFailure {
                        source_id,
                        detail: error.to_string(),
                    });
                    break;
                }
            }
        }
        let mut avcc = Vec::with_capacity(access_unit.annex_b.len());
        let mut keyframe = false;
        for nal in nals {
            if nal.first().is_some_and(|byte| byte & 0x1f == 5) {
                keyframe = true;
            }
            let Ok(length) = u32::try_from(nal.len()) else {
                avcc.clear();
                break;
            };
            avcc.extend_from_slice(&length.to_be_bytes());
            avcc.extend_from_slice(nal);
        }
        if avcc.is_empty() {
            continue;
        }
        sequence = sequence.wrapping_add(1);
        // RTP video timestamps use a 90 kHz clock and wrap at u32. Convert
        // deltas, rather than the raw timestamp, so decoder PTS stays
        // monotonic across wrap and duration follows the source frame cadence.
        // A discontinuity outside the realtime range uses the nominal 30 FPS
        // duration while re-anchoring the next delta at the received packet.
        let duration_ticks = match last_rtp_timestamp {
            Some(previous) => {
                let delta = access_unit.timestamp.wrapping_sub(previous);
                if (1..=90_000).contains(&delta) {
                    delta
                } else {
                    3_000
                }
            }
            None => 3_000,
        };
        if last_rtp_timestamp.is_some() {
            unwrapped_rtp_ticks = unwrapped_rtp_ticks.saturating_add(u64::from(duration_ticks));
        }
        last_rtp_timestamp = Some(access_unit.timestamp);
        let timestamp_ns = (u128::from(unwrapped_rtp_ticks) * 1_000_000_000 / 90_000)
            .min(u128::from(u64::MAX)) as u64;
        let duration_ns = u64::from(duration_ticks) * 1_000_000_000 / 90_000;
        let Ok(packet) = EncodedVideoPacket::new(
            EncodedVideoPacketMetadata {
                sequence,
                timestamp_ns,
                duration_ns,
                keyframe: Some(keyframe),
            },
            avcc,
        ) else {
            continue;
        };
        let Some(decoder) = decoder.as_mut() else {
            continue;
        };
        if let Err(error) = decoder.decode(&packet) {
            let _ = events.try_send(VideoWorkerEvent::RemoteFailure {
                source_id,
                detail: error.to_string(),
            });
            break;
        }
        while let Some(frame) = decoder.try_next_frame() {
            if let Ok(frame) = video.copy_for_preview(&frame)
                && events
                    .try_send(VideoWorkerEvent::RemotePreview { source_id, frame })
                    .is_err()
            {
                // The remote frame is stale when the UI event queue is full.
            }
        }
    }
    if let Some(mut decoder) = decoder {
        let _ = decoder.finish();
    }
}

fn h264_nals(annex_b: &[u8]) -> Option<Vec<&[u8]>> {
    let mut starts = Vec::new();
    let mut index = 0;
    while index + 3 <= annex_b.len() {
        if annex_b[index..].starts_with(&[0, 0, 0, 1]) {
            starts.push((index, 4));
            index += 4;
        } else if annex_b[index..].starts_with(&[0, 0, 1]) {
            starts.push((index, 3));
            index += 3;
        } else {
            index += 1;
        }
    }
    if starts.is_empty() {
        return None;
    }
    let mut nals = Vec::with_capacity(starts.len());
    for (position, (start, prefix)) in starts.iter().enumerate() {
        let begin = start + prefix;
        let end = starts
            .get(position + 1)
            .map_or(annex_b.len(), |next| next.0);
        if begin < end {
            nals.push(&annex_b[begin..end]);
        }
    }
    (!nals.is_empty()).then_some(nals)
}

fn resolve_camera_source(camera_id: Option<&str>) -> Result<VideoSourceId, AppError> {
    let Some(id) = camera_id.filter(|id| !id.trim().is_empty()) else {
        return Ok(VideoSourceId::DefaultCamera);
    };

    // Stable native IDs can be opened directly. Only legacy numeric indices
    // need an inventory lookup, keeping the normal camera start off discovery.
    let Ok(index) = id.parse::<usize>() else {
        return Ok(VideoSourceId::Camera(id.to_owned()));
    };
    let cameras = MediaEngine::for_host()
        .realtime_video_io()
        .discover_cameras()
        .map_err(|error| app_error("meeting_camera_devices", error))?;
    let camera = cameras
        .get(index)
        .filter(|camera| camera.available)
        .ok_or_else(|| {
            app_error(
                "meeting_camera_unavailable",
                "The selected camera is unavailable.",
            )
        })?;
    Ok(VideoSourceId::Camera(camera.id.clone()))
}

fn open_meeting_video_encoder<P: superiorteams_media_engine::VideoIoPort>(
    video: &superiorteams_media_engine::VideoIoService<P>,
    first_frame: &superiorteams_media_engine::core::frame::VideoFrame,
    frames_per_second: u32,
    require_bgra: bool,
) -> Result<Box<dyn RealtimeVideoEncoder>, String> {
    let format = &first_frame.metadata().format;
    let bitrate = format
        .width
        .saturating_mul(format.height)
        .saturating_mul(2)
        .clamp(256_000, 12_000_000);
    let mut config = VideoEncoderConfig::new(
        VideoCodec::H264,
        VideoCodecProfile::H264Baseline,
        format.width,
        format.height,
        frames_per_second,
        1,
        bitrate,
        frames_per_second.saturating_mul(2).max(1),
        HardwareAccelerationPolicy::PreferHardware,
    )
    .map_err(|error| error.to_string())?;
    if require_bgra {
        config = config
            .with_input_pixel_format(superiorteams_media_engine::core::frame::PixelFormat::Bgra8);
    }
    video
        .open_encoder(config, first_frame, 4, 4 * 1024 * 1024)
        .map_err(|error| error.to_string())
}

fn run_video_worker(
    source: VideoSourceId,
    source_kind: VideoSourceKind,
    frames_per_second: u32,
    capture_frames: Option<Receiver<superiorteams_media_engine::core::frame::VideoFrame>>,
    auto_framing: Arc<AtomicBool>,
    brightness: Arc<AtomicBool>,
    soft_focus: Arc<AtomicU32>,
    background_blur: Arc<AtomicBool>,
    background_image: Arc<std::sync::Mutex<Option<Arc<VideoBackgroundImage>>>>,
    stop: Arc<AtomicBool>,
    events: mpsc::Sender<VideoWorkerEvent>,
) {
    let video = MediaEngine::for_host().realtime_video_io();
    let mut capture = if capture_frames.is_none() {
        match video.start_capture(VideoCaptureRequest {
            source,
            frames_per_second,
            queue_capacity: 3,
        }) {
            Ok(capture) => Some(capture),
            Err(error) => {
                let _ = events.blocking_send(VideoWorkerEvent::Failure {
                    source: source_kind,
                    detail: error.to_string(),
                });
                return;
            }
        }
    } else {
        None
    };

    // Keep pixel conversion and allocation for the local WebView preview off
    // the capture/encoder thread. This single-slot queue bounds retained
    // native surfaces and drops a preview job rather than adding media delay.
    let (preview_sender, preview_receiver) = std_mpsc::sync_channel::<(
        VideoSourceKind,
        superiorteams_media_engine::core::frame::VideoFrame,
    )>(1);
    let preview_events = events.clone();
    let preview_worker = thread::Builder::new()
        .name("meeting-local-video-preview".into())
        .spawn(move || {
            let preview_video = MediaEngine::for_host().realtime_video_io();
            while let Ok((source, frame)) = preview_receiver.recv() {
                if let Ok(preview) = preview_video.copy_for_preview(&frame) {
                    let _ = preview_events.try_send(VideoWorkerEvent::Preview {
                        source,
                        frame: preview,
                    });
                }
            }
        })
        .ok();
    let mut preview_sender = Some(preview_sender);

    let mut encoder: Option<Box<dyn RealtimeVideoEncoder>> = None;
    let mut applied_processing = VideoProcessingSettings::default();
    let mut applied_background_image: Option<Arc<VideoBackgroundImage>> = None;
    let mut encoder_source_format = None;
    let mut encoder_requires_processing: Option<bool> = None;
    let mut last_local_preview_at: Option<std::time::Instant> = None;
    let mut failed_processing_key: Option<(
        VideoProcessingSettings,
        Option<Arc<VideoBackgroundImage>>,
        (
            u32,
            u32,
            superiorteams_media_engine::core::frame::PixelFormat,
        ),
    )> = None;
    while !stop.load(Ordering::Acquire) {
        let next_frame = if let Some(frames) = capture_frames.as_ref() {
            match frames.try_recv() {
                Ok(frame) => Ok(Some(frame)),
                Err(std_mpsc::TryRecvError::Empty) => Ok(None),
                Err(std_mpsc::TryRecvError::Disconnected) => break,
            }
        } else {
            capture
                .as_mut()
                .expect("native capture exists without a handed-off frame source")
                .try_next_frame()
        };
        match next_frame {
            Ok(Some(frame)) => {
                let format = &frame.metadata().format;
                let current_source_format = (format.width, format.height, format.pixel_format);
                let is_camera = source_kind == VideoSourceKind::Camera;
                let requested_processing = VideoProcessingSettings {
                    brightness: if is_camera && brightness.load(Ordering::Acquire) {
                        1.12
                    } else {
                        1.0
                    },
                    soft_focus_strength: if is_camera {
                        soft_focus.load(Ordering::Acquire).min(100) as f32 / 100.0
                    } else {
                        0.0
                    },
                    auto_framing: is_camera && auto_framing.load(Ordering::Acquire),
                    background_blur: is_camera && background_blur.load(Ordering::Acquire),
                };
                let requested_background_image =
                    background_image.lock().ok().and_then(|image| image.clone());
                let processing_key = (
                    requested_processing,
                    requested_background_image.clone(),
                    current_source_format,
                );
                if failed_processing_key
                    .as_ref()
                    .is_some_and(|failed| failed != &processing_key)
                {
                    failed_processing_key = None;
                }
                let mut processing_required = is_camera
                    && requested_processing != VideoProcessingSettings::default()
                    && failed_processing_key.as_ref() != Some(&processing_key);
                if encoder_source_format != Some(current_source_format)
                    || encoder_requires_processing != Some(processing_required)
                {
                    if let Some(mut active) = encoder.take() {
                        let _ = active.finish();
                    }
                    let opened = open_meeting_video_encoder(
                        &video,
                        &frame,
                        frames_per_second,
                        processing_required,
                    );
                    let opened = match opened {
                        Err(processing_error) if processing_required => {
                            processing_required = false;
                            failed_processing_key = Some(processing_key.clone());
                            let _ = events.try_send(VideoWorkerEvent::EffectFallback {
                                detail: format!(
                                    "Não foi possível iniciar os efeitos da câmera; o vídeo continua sem eles: {processing_error}"
                                ),
                            });
                            open_meeting_video_encoder(&video, &frame, frames_per_second, false)
                        }
                        other => other,
                    };
                    match opened {
                        Ok(opened) => {
                            encoder = Some(opened);
                            encoder_source_format = Some(current_source_format);
                            encoder_requires_processing = Some(processing_required);
                            applied_processing = VideoProcessingSettings::default();
                            applied_background_image = None;
                        }
                        Err(detail) => {
                            let _ = events.blocking_send(VideoWorkerEvent::Failure {
                                source: source_kind,
                                detail,
                            });
                            break;
                        }
                    }
                }

                let Some(active) = encoder.as_mut() else {
                    continue;
                };
                let effective_processing = if processing_required {
                    requested_processing
                } else {
                    VideoProcessingSettings::default()
                };
                if effective_processing != applied_processing {
                    if let Err(error) = active.set_processing(effective_processing) {
                        let detail = error.to_string();
                        let _ = active.finish();
                        match open_meeting_video_encoder(&video, &frame, frames_per_second, false) {
                            Ok(fallback) => {
                                encoder = Some(fallback);
                                encoder_source_format = Some(current_source_format);
                                encoder_requires_processing = Some(false);
                                applied_processing = VideoProcessingSettings::default();
                                applied_background_image = requested_background_image.clone();
                                failed_processing_key = Some(processing_key);
                                let _ = events.try_send(VideoWorkerEvent::EffectFallback {
                                    detail: format!(
                                        "Não foi possível iniciar os efeitos da câmera; o vídeo continua sem eles: {detail}"
                                    ),
                                });
                                continue;
                            }
                            Err(fallback_error) => {
                                let _ = events.blocking_send(VideoWorkerEvent::Failure {
                                    source: source_kind,
                                    detail: fallback_error,
                                });
                                break;
                            }
                        }
                    }
                    applied_processing = effective_processing;
                }
                if processing_required && requested_background_image != applied_background_image {
                    if let Err(error) =
                        active.set_background_image(requested_background_image.clone())
                    {
                        let detail = error.to_string();
                        let _ = active.finish();
                        match open_meeting_video_encoder(&video, &frame, frames_per_second, false) {
                            Ok(fallback) => {
                                encoder = Some(fallback);
                                encoder_source_format = Some(current_source_format);
                                encoder_requires_processing = Some(false);
                                applied_processing = VideoProcessingSettings::default();
                                applied_background_image = requested_background_image.clone();
                                failed_processing_key = Some(processing_key);
                                let _ = events.try_send(VideoWorkerEvent::EffectFallback {
                                    detail: format!(
                                        "Não foi possível aplicar o fundo com imagem; o vídeo continua sem ele: {detail}"
                                    ),
                                });
                                continue;
                            }
                            Err(fallback_error) => {
                                let _ = events.blocking_send(VideoWorkerEvent::Failure {
                                    source: source_kind,
                                    detail: fallback_error,
                                });
                                break;
                            }
                        }
                    }
                    applied_background_image = requested_background_image;
                } else if !processing_required {
                    applied_background_image = requested_background_image;
                }
                if let Err(error) = active.encode(&frame) {
                    let _ = events.blocking_send(VideoWorkerEvent::Failure {
                        source: source_kind,
                        detail: error.to_string(),
                    });
                    break;
                }
                // The WebView only needs a responsive local tile. Avoid doing
                // a CPU preview conversion and pixel allocation for every
                // camera frame; keep capture and the outbound encoder at the
                // negotiated FPS and refresh this separate UI copy at 15 FPS.
                let preview_due = source_kind != VideoSourceKind::Camera
                    || last_local_preview_at
                        .map_or(true, |last| last.elapsed() >= Duration::from_millis(66));
                if preview_due {
                    // Reuse the same adapter-processed surface submitted to
                    // the encoder so effects remain identical in the tile.
                    let preview_surface = active
                        .latest_processed_frame()
                        .unwrap_or_else(|| frame.clone());
                    if let Some(sender) = preview_sender.as_ref() {
                        match sender.try_send((source_kind, preview_surface)) {
                            Ok(()) | Err(TrySendError::Full(_)) => {}
                            Err(TrySendError::Disconnected((source, frame))) => {
                                preview_sender = None;
                                if let Ok(preview) = video.copy_for_preview(&frame) {
                                    let _ = events.try_send(VideoWorkerEvent::Preview {
                                        source,
                                        frame: preview,
                                    });
                                }
                            }
                        }
                    } else if let Ok(preview) = video.copy_for_preview(&preview_surface) {
                        let _ = events.try_send(VideoWorkerEvent::Preview {
                            source: source_kind,
                            frame: preview,
                        });
                    }
                    last_local_preview_at = Some(std::time::Instant::now());
                }
                if let Some(detail) = active.take_processing_notice() {
                    let _ = events.try_send(VideoWorkerEvent::EffectFallback { detail });
                }
                while let Some(packet) = active.try_next_packet() {
                    if let Some(config) = active.stream_config()
                        && events
                            .try_send(VideoWorkerEvent::Encoded {
                                source: source_kind,
                                config,
                                packet,
                            })
                            .is_err()
                    {
                        // The encoder and source queue are bounded. When the
                        // transport is behind, discard this encoded frame and
                        // let capture advance to the freshest pixels.
                    }
                }
            }
            Ok(None) => thread::sleep(Duration::from_millis(2)),
            Err(error) => {
                let _ = events.blocking_send(VideoWorkerEvent::Failure {
                    source: source_kind,
                    detail: error.to_string(),
                });
                break;
            }
        }
    }

    if let Some(mut encoder) = encoder {
        let _ = encoder.finish();
    }
    if let Some(mut capture) = capture.take() {
        let _ = capture.stop();
    }
    drop(preview_sender);
    if let Some(worker) = preview_worker {
        let _ = worker.join();
    }
}

struct SignalingTask(JoinHandle<()>);

impl Drop for SignalingTask {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn poll_broker(signaling: Arc<Signaling>, mut url: String) {
    loop {
        match signaling.poll_broker(&url).await {
            Ok(Some(next)) => url = next,
            Ok(None) => tokio::time::sleep(Duration::from_secs(1)).await,
            Err(_) => tokio::time::sleep(Duration::from_secs(2)).await,
        }
    }
}

async fn wait_until(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

fn app_error(code: &'static str, error: impl std::fmt::Display) -> AppError {
    AppError::new(code, error.to_string())
}
