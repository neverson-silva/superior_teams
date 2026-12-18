//! Teams call-session orchestration for the native GPUI application.
//!
//! This module owns live-call signaling and coordinates `webrtc` with the
//! platform media ports exposed by `native-media-engine`.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    future::Future,
    net::SocketAddr,
    path::PathBuf,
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
use native_media_effects::{
    AudioControlPort, AudioEffectsHandle, BackgroundMode, BlurIntensity, VideoControlPort,
    VideoEffectsConfig,
};
use serde::Deserialize;
use serde_json::{Value, json};
use superiorteams_media_engine::core::codec::{
    EncodedVideoPacket, EncodedVideoPacketMetadata, EncodedVideoStreamConfig,
    HardwareAccelerationPolicy, VideoCodec, VideoCodecProfile, VideoEncoderConfig,
};
use superiorteams_media_engine::{
    MAX_VIDEO_PREVIEW_PIXELS, NativeMediaEngine, RealtimeVideoDecoder, RealtimeVideoEncoder,
    VideoBackgroundImage, VideoCaptureRequest, VideoCaptureSession, VideoPreviewFrame,
    VideoPreviewPixelFormat, VideoProcessingSettings, VideoSourceId, VoiceCapture, VoicePacket,
    VoicePlayback, VoiceProcessingSettings, video_preview_pixels,
};
use tokio::{
    net::{UdpSocket, lookup_host},
    sync::{Notify, mpsc, oneshot, watch},
    time::{Instant, sleep, sleep_until, timeout},
};

use crate::{
    auth::AuthService,
    domain::media::{
        ScreenShareSelection, ScreenShareSourceInfo, ScreenShareSourceKind, VideoPreviewFormat,
        VideoPreviewFrameData,
    },
    domain::meeting::{LiveMeetingReaction, MeetingReactionKind},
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
// RFC 6464 levels are inverse: 0 is loudest and 127 is silence. Keep this
// fallback conservative; the V bit remains the preferred voice signal.
const REMOTE_SPEAKING_LEVEL_THRESHOLD: u8 = 55;
const MUTED_SPEECH_WARNING_RELEASE: Duration = Duration::from_millis(1_800);
const LOCAL_SPEAKING_RMS_THRESHOLD: f32 = 0.025;
const MEETING_AEC_DEFAULT_STREAM_DELAY_MS: u16 = 50;

struct ScreenDecoderWorker {
    sender: SyncSender<ScreenAccessUnit>,
    thread: thread::JoinHandle<()>,
}

struct ScreenAccessUnit {
    annex_b: Bytes,
    rtp_timestamp: u32,
}

enum VoiceIoCommand {
    EnsureMicrophoneCapture(tokio::sync::oneshot::Sender<Result<(), String>>),
    PlayOpus(Vec<u8>),
    Stop,
}

enum VoiceIoEvent {
    Captured(VoicePacket),
    CaptureIssue(String),
    PlaybackIssue(String),
}

struct OutboundAudioSample {
    revision: u64,
    data: Bytes,
    timestamp: Instant,
    duration: Duration,
}

#[derive(Clone)]
struct OutboundCameraSample {
    generation: u64,
    data: Bytes,
    timestamp: StdInstant,
    duration: Duration,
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
    stage: &'static str,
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

#[derive(Default)]
struct MutedSpeechDetector {
    consecutive_voice_packets: u8,
    last_voice_packet: Option<Instant>,
    warning_active: bool,
}

impl MutedSpeechDetector {
    fn observe(&mut self, voice: bool, now: Instant) -> Option<bool> {
        if voice {
            self.consecutive_voice_packets = self.consecutive_voice_packets.saturating_add(1);
            self.last_voice_packet = Some(now);
            if !self.warning_active && self.consecutive_voice_packets >= SPEAKING_ATTACK_PACKETS {
                self.warning_active = true;
                return Some(true);
            }
        } else {
            self.consecutive_voice_packets = 0;
        }
        None
    }

    fn expire(&mut self, now: Instant) -> bool {
        if self.warning_active
            && self.last_voice_packet.is_some_and(|last| {
                now.saturating_duration_since(last) >= MUTED_SPEECH_WARNING_RELEASE
            })
        {
            self.clear();
            return true;
        }
        false
    }

    fn clear(&mut self) -> bool {
        self.consecutive_voice_packets = 0;
        self.last_voice_packet = None;
        std::mem::replace(&mut self.warning_active, false)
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
                let effects_config = local_video_effects_config(kind, media_effects.as_ref());
                let mut effects_identity = effects_config
                    .as_ref()
                    .map(local_video_effects_identity);
                let mut encoder_effects_enabled =
                    local_video_effects_enabled(effects_config.as_ref());
                let setup = open_local_video_pipeline(
                    kind,
                    generation,
                    source,
                    encoder_effects_enabled,
                );
                let (mut capture, first_frame, mut encoder) = match setup {
                    Ok(pipeline) => pipeline,
                    Err(error) => {
                        let _ = ready_tx.send(Err(error));
                        return;
                    }
                };
                let mut encoder_format = local_video_format_signature(&first_frame);
                let mut encoder_parameter_sets = Bytes::new();
                let mut effects_route = LocalVideoEffectsRoute::Bypass;
                match configure_local_video_effects(
                    encoder.as_mut(),
                    effects_config.as_ref(),
                    media_effects.as_ref(),
                    effects_route,
                ) {
                    Ok(route) => effects_route = route,
                    Err(detail) => {
                        effects_route = LocalVideoEffectsRoute::Bypass;
                        trace_video_effect_configuration_failure(kind, generation, &detail);
                    }
                }
                let video_io = NativeMediaEngine::for_host().realtime_video_io();
                if ready_tx.send(Ok(())).is_err() {
                    let _ = capture.stop();
                    let _ = encoder.finish();
                    return;
                }

                let mut frame = Some(first_frame);
                let mut last_camera_preview_at = None;
                let mut captured_frames = 0_u64;
                let mut encoded_frames = 0_u64;
                let mut queued_packets = 0_u64;
                let mut encode_time = Duration::ZERO;
                let mut max_encode_time = Duration::ZERO;
                let mut queue_wait = Duration::ZERO;
                let mut last_video_report_at = StdInstant::now();
                let mut first_keyframe_reported = false;
                while !worker_stop.load(Ordering::Acquire) {
                    let mut captured_preview = None;
                    let mut preview_timestamp_ms = 0;
                    let next = if let Some(next) = frame.take() {
                        next
                    } else {
                        match capture.try_next_frame() {
                            Ok(Some(next)) => next,
                            Ok(None) => {
                                thread::sleep(Duration::from_millis(2));
                                continue;
                            }
                            Err(error) => {
                                let _ = failures.send(LocalVideoFailure {
                                    kind,
                                    generation,
                                    stage: "capture_read",
                                    detail: error.to_string(),
                                });
                                break;
                            }
                        }
                    };

                    captured_frames = captured_frames.saturating_add(1);
                    let next_format = local_video_format_signature(&next);
                    let next_effects_config =
                        local_video_effects_config(kind, media_effects.as_ref());
                    let next_effects_identity = next_effects_config
                        .as_ref()
                        .map(local_video_effects_identity);
                    let next_effects_enabled =
                        local_video_effects_enabled(next_effects_config.as_ref());
                    let effects_configuration_changed =
                        next_effects_identity != effects_identity;
                    if next_format != encoder_format
                        || next_effects_enabled != encoder_effects_enabled
                    {
                        let old_format = encoder_format;
                        let old_effects_enabled = encoder_effects_enabled;
                        // AVFoundation can renegotiate a camera's output size
                        // after capture starts. Recreate the encoder around
                        // the new native format instead of turning video off.
                        // Keep unprocessed macOS video in native NV12; switch
                        // to BGRA only while a video effect needs that input.
                        let _ = encoder.finish();
                        let mut replacement =
                            match open_local_video_encoder(
                                kind,
                                generation,
                                &next,
                                next_effects_enabled,
                            ) {
                                Ok(encoder) => encoder,
                                Err(error) => {
                                    let _ = failures.send(LocalVideoFailure {
                                        kind,
                                        generation,
                                        stage: "encoder_reconfigure",
                                        detail: error,
                                    });
                                    break;
                                }
                            };
                        encoder_parameter_sets = Bytes::new();
                        effects_route = LocalVideoEffectsRoute::Bypass;
                        match configure_local_video_effects(
                            replacement.as_mut(),
                            next_effects_config.as_ref(),
                            media_effects.as_ref(),
                            effects_route,
                        ) {
                            Ok(route) => effects_route = route,
                            Err(detail) => {
                                effects_route = LocalVideoEffectsRoute::Bypass;
                                trace_video_effect_configuration_failure(kind, generation, &detail);
                            }
                        }
                        encoder = replacement;
                        encoder_format = next_format;
                        crate::startup_trace::meeting_event(
                            "meeting_media_stage",
                            generation,
                            "meeting-call",
                            &format!(
                                "kind={} stage=encoder_reconfigure old={}x{}:{:?} new={}x{}:{:?} effects_enabled={}->{}",
                                if kind == LocalVideoKind::Camera {
                                    "camera"
                                } else {
                                    "screen"
                                },
                                old_format.0,
                                old_format.1,
                                old_format.2,
                                next_format.0,
                                next_format.1,
                                next_format.2,
                                old_effects_enabled,
                                next_effects_enabled,
                            ),
                        );
                    } else if effects_configuration_changed {
                        match configure_local_video_effects(
                            encoder.as_mut(),
                            next_effects_config.as_ref(),
                            media_effects.as_ref(),
                            effects_route,
                        ) {
                            Ok(route) => effects_route = route,
                            Err(detail) => {
                                effects_route = LocalVideoEffectsRoute::Bypass;
                                trace_video_effect_configuration_failure(kind, generation, &detail);
                            }
                        }
                    }
                    encoder_effects_enabled = next_effects_enabled;
                    effects_identity = next_effects_identity;

                    if kind == LocalVideoKind::Camera
                        && should_publish_participant_preview(
                            &mut last_camera_preview_at,
                            StdInstant::now(),
                        )
                    {
                        captured_preview = video_io.copy_for_preview(&next).ok();
                        preview_timestamp_ms = next.metadata().timestamp_ns / 1_000_000;
                    }
                    let encode_started = StdInstant::now();
                    let encode_result = encoder.encode(&next);
                    let frame_encode_time = encode_started.elapsed();
                    encode_time = encode_time.saturating_add(frame_encode_time);
                    max_encode_time = max_encode_time.max(frame_encode_time);
                    if let Err(error) = encode_result {
                        let _ = failures.send(LocalVideoFailure {
                            kind,
                            generation,
                            stage: "encoder_encode",
                            detail: error.to_string(),
                        });
                        break;
                    }
                    encoded_frames = encoded_frames.saturating_add(1);

                    while let Some(packet) = encoder.try_next_packet() {
                        let mut payload = bytes::BytesMut::with_capacity(packet.payload_len());
                        for segment in packet.segments() {
                            payload.extend_from_slice(segment);
                        }
                        let Some(stream_config) = encoder.stream_config() else {
                            let _ = failures.send(LocalVideoFailure {
                                kind,
                                generation,
                                stage: "encoder_stream_config",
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
                                    stage: "packet_format",
                                    detail,
                                });
                                worker_stop.store(true, Ordering::Release);
                                break;
                            }
                        };
                        if encoder_parameter_sets.is_empty() {
                            encoder_parameter_sets = h264_stream_config_parameter_sets(&stream_config);
                        }
                        let keyframe = packet.metadata.keyframe.unwrap_or_else(|| {
                            annex_b_contains_nal_type(&payload, 5)
                        });
                        let payload = if keyframe && !encoder_parameter_sets.is_empty() {
                            Bytes::from(with_h264_parameter_sets(
                                &payload,
                                &encoder_parameter_sets,
                            ))
                        } else {
                            payload
                        };
                        if keyframe && !first_keyframe_reported {
                            first_keyframe_reported = true;
                            crate::startup_trace::meeting_event(
                                "meeting_video_encoder_output",
                                generation,
                                "meeting-call",
                                &format!(
                                    "kind={} width={} height={} bytes={} keyframe={} idr={} sps={} pps={} parameter_sets={}",
                                    if kind == LocalVideoKind::Camera {
                                        "camera"
                                    } else {
                                        "screen"
                                    },
                                    next.metadata().format.width,
                                    next.metadata().format.height,
                                    payload.len(),
                                    keyframe,
                                    annex_b_contains_nal_type(&payload, 5),
                                    annex_b_contains_nal_type(&payload, 7),
                                    annex_b_contains_nal_type(&payload, 8),
                                    !encoder_parameter_sets.is_empty(),
                                ),
                            );
                        }
                        let duration = Duration::from_nanos(packet.metadata.duration_ns.max(1));
                        let preview = captured_preview.take();
                        let mut event = LocalVideoEvent::Packet {
                            kind,
                            generation,
                            data: payload,
                            duration,
                            preview,
                            timestamp_ms: preview_timestamp_ms,
                        };
                        loop {
                            match events.try_send(event) {
                                Ok(()) => {
                                    queued_packets = queued_packets.saturating_add(1);
                                    break;
                                }
                                Err(mpsc::error::TrySendError::Full(returned)) => {
                                    event = returned;
                                    if worker_stop.load(Ordering::Acquire) {
                                        break;
                                    }
                                    let wait_started = StdInstant::now();
                                    thread::sleep(Duration::from_millis(1));
                                    queue_wait = queue_wait.saturating_add(wait_started.elapsed());
                                }
                                Err(mpsc::error::TrySendError::Closed(_)) => {
                                    worker_stop.store(true, Ordering::Release);
                                    break;
                                }
                            }
                        }
                        if last_video_report_at.elapsed() >= Duration::from_secs(5) {
                            crate::startup_trace::meeting_event(
                                "meeting_media_flow",
                                generation,
                                "meeting-call",
                                &format!(
                                    "kind={} stage=capture_to_queue captured_frames={} encoded_frames={} queued_access_units={} capture_fps={:.1} encode_avg_ms={:.2} encode_max_ms={:.2} queue_wait_ms={}",
                                    if kind == LocalVideoKind::Camera { "camera" } else { "screen" },
                                    captured_frames,
                                    encoded_frames,
                                    queued_packets,
                                    captured_frames as f64 / last_video_report_at.elapsed().as_secs_f64().max(0.001),
                                    encode_time.as_secs_f64() * 1000.0 / encoded_frames.max(1) as f64,
                                    max_encode_time.as_secs_f64() * 1000.0,
                                    queue_wait.as_millis(),
                                ),
                            );
                            captured_frames = 0;
                            encoded_frames = 0;
                            queued_packets = 0;
                            encode_time = Duration::ZERO;
                            max_encode_time = Duration::ZERO;
                            queue_wait = Duration::ZERO;
                            last_video_report_at = StdInstant::now();
                        }
                        if worker_stop.load(Ordering::Acquire) {
                            break;
                        }
                    }
                    if worker_stop.load(Ordering::Acquire) {
                        break;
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

fn meeting_media_error_class(detail: &str) -> &'static str {
    let detail = detail.to_ascii_lowercase();
    if detail.contains("permission")
        || detail.contains("authorization")
        || detail.contains("denied")
        || detail.contains("restricted")
    {
        "permission"
    } else if detail.contains("unavailable for this meeting") {
        "audio_mode_none"
    } else if detail.contains("timeout")
        || detail.contains("timed out")
        || detail.contains("in time")
    {
        "timeout"
    } else if detail.contains("device")
        || detail.contains("source")
        || detail.contains("no default")
    {
        "device_unavailable"
    } else if detail.contains("encoder") || detail.contains("h.264") {
        "encoder"
    } else if detail.contains("format") || detail.contains("sample rate") {
        "format"
    } else {
        "capture_backend"
    }
}

fn meeting_media_trace_detail(detail: &str) -> String {
    detail
        .chars()
        .take(180)
        .map(|character| {
            if character.is_whitespace() || character.is_control() {
                '_'
            } else {
                character
            }
        })
        .collect()
}

fn local_video_format_signature(
    frame: &superiorteams_media_engine::core::frame::VideoFrame,
) -> (
    u32,
    u32,
    superiorteams_media_engine::core::frame::PixelFormat,
) {
    let format = &frame.metadata().format;
    (format.width, format.height, format.pixel_format)
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum VideoBackgroundIdentity {
    None,
    Blur(BlurIntensity),
    SolidColor(u8, u8, u8),
    Image(PathBuf),
    ImageRgba {
        width: u32,
        height: u32,
        allocation: usize,
    },
    Remove,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct LocalVideoEffectsIdentity {
    background: VideoBackgroundIdentity,
    brightness: u32,
    contrast: u32,
    saturation: u32,
    gamma: u32,
    soft_focus: u32,
    auto_framing: bool,
    mirror: bool,
    mask_age_ms: u64,
    mask_smoothing: u32,
    mask_fail_closed: bool,
}

fn local_video_effects_config(
    kind: LocalVideoKind,
    effects: Option<&Arc<native_media_effects::NativeMediaEffects>>,
) -> Option<VideoEffectsConfig> {
    (kind == LocalVideoKind::Camera)
        .then(|| effects.map(|effects| effects.video().config()))
        .flatten()
}

fn local_video_effects_identity(config: &VideoEffectsConfig) -> LocalVideoEffectsIdentity {
    let background = match &config.background {
        BackgroundMode::None => VideoBackgroundIdentity::None,
        BackgroundMode::Blur(intensity) => VideoBackgroundIdentity::Blur(*intensity),
        BackgroundMode::SolidColor { r, g, b } => VideoBackgroundIdentity::SolidColor(*r, *g, *b),
        BackgroundMode::Image { path } => VideoBackgroundIdentity::Image(path.clone()),
        BackgroundMode::ImageRgba {
            width,
            height,
            rgba,
        } => VideoBackgroundIdentity::ImageRgba {
            width: *width,
            height: *height,
            allocation: rgba.as_ptr() as usize,
        },
        BackgroundMode::Remove => VideoBackgroundIdentity::Remove,
    };
    LocalVideoEffectsIdentity {
        background,
        brightness: config.color.brightness.to_bits(),
        contrast: config.color.contrast.to_bits(),
        saturation: config.color.saturation.to_bits(),
        gamma: config.color.gamma.to_bits(),
        soft_focus: config.soft_focus.to_bits(),
        auto_framing: config.auto_framing,
        mirror: config.mirror,
        mask_age_ms: config.mask_policy.max_mask_age_ms,
        mask_smoothing: config.mask_policy.temporal_smoothing.to_bits(),
        mask_fail_closed: config.mask_policy.fail_closed,
    }
}

fn local_video_effects_enabled(config: Option<&VideoEffectsConfig>) -> bool {
    config.is_some_and(|config| !config.is_bypass())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LocalVideoEffectsRoute {
    Bypass,
    Native,
    External,
}

fn trace_video_effect_configuration_failure(kind: LocalVideoKind, generation: u64, detail: &str) {
    crate::startup_trace::meeting_event(
        "meeting_media_stage",
        generation,
        "meeting-call",
        &format!(
            "kind={} stage=effects_configure outcome=error error_class={} detail_hash={}",
            if kind == LocalVideoKind::Camera {
                "camera"
            } else {
                "screen"
            },
            meeting_media_error_class(detail),
            crate::startup_trace::short_hash(detail)
        ),
    );
}

fn configure_local_video_effects(
    encoder: &mut dyn RealtimeVideoEncoder,
    config: Option<&VideoEffectsConfig>,
    effects: Option<&Arc<native_media_effects::NativeMediaEffects>>,
    current_route: LocalVideoEffectsRoute,
) -> Result<LocalVideoEffectsRoute, String> {
    let mut current_route = current_route;
    let active_config = config.filter(|config| !config.is_bypass());
    #[cfg(target_os = "macos")]
    {
        if let Some(config) = active_config
            && let Some((settings, background)) = macos_native_effect_settings(config)
        {
            if current_route == LocalVideoEffectsRoute::External {
                let _ = encoder.set_video_processor(None);
                current_route = LocalVideoEffectsRoute::Bypass;
            }
            if encoder.set_processing(settings).is_ok()
                && encoder.set_background_image(background).is_ok()
            {
                return Ok(LocalVideoEffectsRoute::Native);
            }
        }

        if current_route == LocalVideoEffectsRoute::Native {
            let _ = encoder.set_background_image(None);
            let _ = encoder.set_processing(VideoProcessingSettings::default());
            current_route = LocalVideoEffectsRoute::Bypass;
        }
    }

    if active_config.is_some() {
        let Some(effects) = effects else {
            return Err(String::from("video effects engine is unavailable"));
        };
        if current_route != LocalVideoEffectsRoute::External {
            let processor = effects
                .create_video_pipeline()
                .map_err(|error| error.to_string())?;
            encoder
                .set_video_processor(Some(Box::new(processor)))
                .map_err(|error| error.to_string())?;
        }
        Ok(LocalVideoEffectsRoute::External)
    } else {
        if current_route == LocalVideoEffectsRoute::External {
            let _ = encoder.set_video_processor(None);
        }
        Ok(LocalVideoEffectsRoute::Bypass)
    }
}

#[cfg(target_os = "macos")]
fn macos_native_effect_settings(
    config: &VideoEffectsConfig,
) -> Option<(VideoProcessingSettings, Option<Arc<VideoBackgroundImage>>)> {
    if !config.color.is_neutral()
        || config.mirror
        || config.mask_policy != native_media_effects::MaskPolicy::default()
    {
        return None;
    }

    let mut background_blur = false;
    let mut background_image = None;
    match &config.background {
        BackgroundMode::None | BackgroundMode::Blur(BlurIntensity::Off) => {}
        BackgroundMode::Blur(_) => background_blur = true,
        BackgroundMode::SolidColor { r, g, b } => {
            background_blur = true;
            let rgba: Arc<[u8]> = Arc::from([*r, *g, *b, 255]);
            background_image = VideoBackgroundImage::new(1, 1, rgba).ok().map(Arc::new);
        }
        BackgroundMode::ImageRgba {
            width,
            height,
            rgba,
        } => {
            background_blur = true;
            background_image = VideoBackgroundImage::new(*width, *height, rgba.clone())
                .ok()
                .map(Arc::new);
        }
        BackgroundMode::Image { .. } | BackgroundMode::Remove => return None,
    }

    if matches!(
        &config.background,
        BackgroundMode::SolidColor { .. } | BackgroundMode::ImageRgba { .. }
    ) && background_image.is_none()
    {
        return None;
    }

    Some((
        VideoProcessingSettings {
            brightness: 1.0,
            soft_focus_strength: config.soft_focus,
            auto_framing: config.auto_framing,
            background_blur,
        },
        background_image,
    ))
}

fn open_local_video_encoder(
    kind: LocalVideoKind,
    generation: u64,
    first_frame: &superiorteams_media_engine::core::frame::VideoFrame,
    video_effects_enabled: bool,
) -> Result<Box<dyn RealtimeVideoEncoder>, String> {
    let video = NativeMediaEngine::for_host().realtime_video_io();
    let format = &first_frame.metadata().format;
    let width = format.width;
    let height = format.height;
    let mut config = match VideoEncoderConfig::new(
        VideoCodec::H264,
        VideoCodecProfile::H264Baseline,
        width,
        height,
        30,
        1,
        if width >= 1920 || height >= 1080 {
            3_000_000
        } else {
            2_000_000
        },
        60,
        HardwareAccelerationPolicy::PreferHardware,
    ) {
        Ok(config) => config,
        Err(error) => return Err(error.to_string()),
    };
    #[cfg(target_os = "macos")]
    if kind == LocalVideoKind::Camera && video_effects_enabled {
        // The active meeting effects processor produces BGRA frames. Keep the
        // normal no-effects path in the camera's native format, then renegotiate
        // the encoder when the user turns an effect on or off.
        config.input_pixel_format =
            Some(superiorteams_media_engine::core::frame::PixelFormat::Bgra8);
    }
    crate::startup_trace::meeting_event(
        "meeting_media_stage",
        generation,
        "meeting-call",
        &format!(
            "kind={} stage=encoder_config width={} height={} source_pixel_format={:?} encoder_input_pixel_format={:?}",
            if kind == LocalVideoKind::Camera {
                "camera"
            } else {
                "screen"
            },
            width,
            height,
            format.pixel_format,
            config.input_pixel_format,
        ),
    );
    let encoder = match video.open_encoder(config, first_frame, 3, 4 * 1024 * 1024) {
        Ok(encoder) => encoder,
        Err(error) => return Err(error.to_string()),
    };
    Ok(encoder)
}

fn open_local_video_pipeline(
    kind: LocalVideoKind,
    generation: u64,
    source: VideoSourceId,
    video_effects_enabled: bool,
) -> Result<
    (
        Box<dyn VideoCaptureSession>,
        superiorteams_media_engine::core::frame::VideoFrame,
        Box<dyn RealtimeVideoEncoder>,
    ),
    String,
> {
    let video = NativeMediaEngine::for_host().realtime_video_io();
    let mut capture: Box<dyn VideoCaptureSession> = match (kind, &source) {
        // Camera frames come from the shared capture host: when the pre-join
        // preview (or a join lease) already runs the camera, the meeting
        // attaches to that session instead of opening a second one.
        (LocalVideoKind::Camera, VideoSourceId::DefaultCamera) => Box::new(
            crate::infrastructure::local::camera_capture_hub::acquire(None)?,
        ),
        (LocalVideoKind::Camera, VideoSourceId::Camera(id)) => Box::new(
            crate::infrastructure::local::camera_capture_hub::acquire(Some(id))?,
        ),
        _ => video
            .start_capture(VideoCaptureRequest {
                source,
                frames_per_second: 30,
                queue_capacity: 2,
            })
            .map_err(|error| error.to_string())?,
    };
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
    let encoder =
        match open_local_video_encoder(kind, generation, &first_frame, video_effects_enabled) {
            Ok(encoder) => encoder,
            Err(error) => {
                let _ = capture.stop();
                return Err(error);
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

#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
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

async fn start_local_camera_worker(
    generation: u64,
    camera_device_id: Option<&str>,
    events: mpsc::Sender<LocalVideoEvent>,
    failures: mpsc::UnboundedSender<LocalVideoFailure>,
    media_effects: Option<Arc<native_media_effects::NativeMediaEffects>>,
) -> Result<LocalVideoWorker, String> {
    let source = camera_device_id
        .filter(|id| !id.is_empty())
        .map(|id| VideoSourceId::Camera(id.to_owned()))
        .unwrap_or(VideoSourceId::DefaultCamera);
    start_local_video_worker(
        LocalVideoKind::Camera,
        generation,
        source,
        events,
        failures,
        media_effects,
    )
    .await
}

pub fn discover_screen_share_sources() -> Result<Vec<ScreenShareSourceInfo>, String> {
    let sources = NativeMediaEngine::for_host()
        .realtime_video_io()
        .discover_screen_sources()
        .map_err(|error| error.to_string())?;
    Ok(sources
        .into_iter()
        .filter_map(|source| {
            let kind = match source.kind {
                superiorteams_media_engine::VideoSourceKind::Display => {
                    ScreenShareSourceKind::Display
                }
                superiorteams_media_engine::VideoSourceKind::Window => {
                    ScreenShareSourceKind::Window
                }
                superiorteams_media_engine::VideoSourceKind::Camera => return None,
            };
            source.available.then_some(ScreenShareSourceInfo {
                id: source.id,
                name: source.name,
                kind,
                width: source.width,
                height: source.height,
                available: source.available,
            })
        })
        .collect())
}

pub(crate) fn resolve_screen_share_source(
    selection: ScreenShareSelection,
) -> Option<VideoSourceId> {
    let source_id = selection.id.parse::<u32>().ok()?;
    Some(match selection.kind {
        ScreenShareSourceKind::Display => VideoSourceId::Display(source_id),
        ScreenShareSourceKind::Window => VideoSourceId::Window(source_id),
    })
}

struct VoiceIoWorker {
    commands: std::sync::mpsc::SyncSender<VoiceIoCommand>,
    events: mpsc::Receiver<VoiceIoEvent>,
    thread: Option<thread::JoinHandle<()>>,
}

/// Temporarily enables shared acoustic echo cancellation while this call has
/// a real speaker render-reference path. Other audio-effect preferences are
/// preserved, and only the AEC setting is restored when the worker exits.
struct MeetingAecLease {
    audio: AudioEffectsHandle,
    previous: native_media_effects::EchoCancellationConfig,
    configured: native_media_effects::EchoCancellationConfig,
    restore_on_drop: bool,
}

fn meeting_audio_effect_status(status: &native_media_effects::EffectStatus) -> &'static str {
    match status {
        native_media_effects::EffectStatus::Disabled => "disabled",
        native_media_effects::EffectStatus::Initializing => "initializing",
        native_media_effects::EffectStatus::Active { .. } => "active",
        native_media_effects::EffectStatus::Degraded { .. } => "degraded",
        native_media_effects::EffectStatus::Fallback { .. } => "fallback",
        native_media_effects::EffectStatus::Unavailable { .. } => "unavailable",
    }
}

impl MeetingAecLease {
    fn enable(audio: AudioEffectsHandle) -> Result<Self, String> {
        let mut config = audio.config();
        let previous = config.echo_cancellation;
        if previous.enabled {
            return Ok(Self {
                audio,
                previous,
                configured: previous,
                restore_on_drop: false,
            });
        }

        config.echo_cancellation.enabled = true;
        if config.echo_cancellation.stream_delay_ms == 0 {
            config.echo_cancellation.stream_delay_ms = MEETING_AEC_DEFAULT_STREAM_DELAY_MS;
        }
        let configured = config.echo_cancellation;
        audio
            .apply_config(config)
            .map_err(|error| error.to_string())?;

        Ok(Self {
            audio,
            previous,
            configured,
            restore_on_drop: true,
        })
    }
}

impl Drop for MeetingAecLease {
    fn drop(&mut self) {
        if !self.restore_on_drop {
            return;
        }

        // Preserve concurrent changes to noise suppression, gain, and other
        // effects. If AEC itself was changed while the call was active, leave
        // the user's new AEC setting intact as well.
        let mut current = self.audio.config();
        if current.echo_cancellation != self.configured {
            return;
        }
        current.echo_cancellation = self.previous;
        let _ = self.audio.apply_config(current);
    }
}

impl VoiceIoWorker {
    fn start(
        microphone_id: Option<String>,
        speaker_id: Option<String>,
        media_effects: Option<Arc<native_media_effects::NativeMediaEffects>>,
        playback_enabled: bool,
    ) -> Self {
        let (command_tx, command_rx) = std::sync::mpsc::sync_channel(16);
        let (event_tx, event_rx) = mpsc::channel(8);
        let worker = thread::Builder::new()
            .name("superior-media-voice".into())
            .spawn(move || {
                let engine = NativeMediaEngine::for_host();
                // A Bluetooth headset may replace its A2DP endpoints when the
                // HFP/HSP microphone profile becomes active. Prepare the pair
                // before either stream opens, then keep the route lease alive
                // until playback and capture have both been dropped.
                let route_lease = match engine
                    .audio()
                    .prepare_voice_call_route(microphone_id.as_deref(), speaker_id.as_deref())
                {
                    Ok(route) => route,
                    Err(error) => {
                        let _ = event_tx
                            .try_send(VoiceIoEvent::PlaybackIssue(error.to_string()));
                        None
                    }
                };
                let microphone_id = route_lease
                    .as_ref()
                    .and_then(|route| route.input_id())
                    .map(str::to_owned)
                    .or(microphone_id);
                let speaker_id = route_lease
                    .as_ref()
                    .and_then(|route| route.output_id())
                    .map(str::to_owned)
                    .or(speaker_id);
                let mut microphone: Option<Box<dyn VoiceCapture>> = None;
                let trace_generation = crate::startup_trace::generation();
                let mut playback: Option<Box<dyn VoicePlayback>> = if playback_enabled {
                    match engine.audio().open_voice_playback(speaker_id.as_deref()) {
                        Ok(playback) => Some(playback),
                        Err(error) => {
                            let _ = event_tx
                                .try_send(VoiceIoEvent::PlaybackIssue(error.to_string()));
                            None
                        }
                    }
                } else {
                    None
                };
                let render_reference_available = if let (Some(effects), Some(playback)) =
                    (media_effects.as_ref(), playback.as_mut())
                {
                    match playback
                        .set_render_reference_sink(Some(effects.audio_render_reference_sink()))
                    {
                        Ok(()) => true,
                        Err(_error) => {
                            crate::startup_trace::meeting_event(
                                "meeting_audio_aec",
                                trace_generation,
                                "meeting-audio",
                                "stage=render_reference outcome=error",
                            );
                            false
                        }
                    }
                } else {
                    false
                };
                let aec_setup = if render_reference_available {
                    media_effects
                        .as_ref()
                        .map(|effects| MeetingAecLease::enable(effects.audio()))
                } else {
                    None
                };
                let (_aec_lease, aec_enabled) = match aec_setup {
                    Some(Ok(lease)) => (Some(lease), true),
                    Some(Err(_error)) => {
                        crate::startup_trace::meeting_event(
                            "meeting_audio_aec",
                            trace_generation,
                            "meeting-audio",
                            "stage=configure outcome=error",
                        );
                        (None, false)
                    }
                    None => (None, false),
                };
                let audio_effects = media_effects.as_ref().map(|effects| effects.audio());
                let initial_audio_metrics = audio_effects.as_ref().map(AudioControlPort::metrics);
                let configured_delay_ms = audio_effects
                    .as_ref()
                    .map(AudioControlPort::config)
                    .map(|config| config.echo_cancellation.stream_delay_ms)
                    .unwrap_or(0);
                crate::startup_trace::meeting_event(
                    "meeting_audio_aec",
                    trace_generation,
                    "meeting-audio",
                    &format!(
                        "stage=worker_setup playback_enabled={} render_reference_available={} aec_enabled={} stream_delay_ms={}",
                        playback_enabled,
                        render_reference_available,
                        aec_enabled,
                        configured_delay_ms
                    ),
                );
                let mut last_audio_metrics_report = Instant::now();

                if media_effects.is_none() {
                    crate::startup_trace::meeting_event(
                        "meeting_audio_aec",
                        trace_generation,
                        "meeting-audio",
                        "stage=processor outcome=unavailable reason=effects_engine_missing",
                    );
                }

                loop {
                    match command_rx.recv_timeout(Duration::from_millis(5)) {
                        Ok(VoiceIoCommand::Stop) => break,
                        Ok(VoiceIoCommand::EnsureMicrophoneCapture(reply)) => {
                            let result = if microphone.is_some() {
                                Ok(())
                            } else {
                                engine
                                    .audio()
                                    .open_voice_capture(
                                        microphone_id.as_deref(),
                                        VoiceProcessingSettings::default(),
                                    )
                                    .map(|mut capture| {
                                        if let Some(effects) = media_effects.as_ref() {
                                            match effects.create_audio_pipeline() {
                                                Ok(processor) => {
                                                    match capture.set_audio_processor(Some(
                                                        Box::new(processor),
                                                    )) {
                                                        Ok(()) => {
                                                            let effect_status = meeting_audio_effect_status(
                                                                &effects.audio().status(),
                                                            );
                                                            crate::startup_trace::meeting_event(
                                                                "meeting_audio_aec",
                                                                trace_generation,
                                                                "meeting-audio",
                                                                &format!(
                                                                    "stage=processor outcome=attached aec_enabled={} render_reference_available={} effect_status={}",
                                                                    effects.audio().config().echo_cancellation.enabled,
                                                                    render_reference_available,
                                                                    effect_status
                                                                ),
                                                            );
                                                        }
                                                        Err(_error) => {
                                                            crate::startup_trace::meeting_event(
                                                                "meeting_audio_aec",
                                                                trace_generation,
                                                                "meeting-audio",
                                                                "stage=processor outcome=error",
                                                            );
                                                        }
                                                    }
                                                }
                                                Err(_error) => {
                                                    crate::startup_trace::meeting_event(
                                                        "meeting_audio_aec",
                                                        trace_generation,
                                                        "meeting-audio",
                                                        "stage=processor_create outcome=error",
                                                    );
                                                }
                                            }
                                        }
                                        microphone = Some(capture);
                                    })
                                    .map_err(|error| error.to_string())
                            };
                            let _ = reply.send(result);
                        }
                        Ok(VoiceIoCommand::PlayOpus(packet)) => {
                            if let Some(playback) = playback.as_mut()
                                && let Err(error) = playback.play_opus(&packet)
                            {
                                let _ = event_tx
                                    .try_send(VoiceIoEvent::PlaybackIssue(error.to_string()));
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
                                let _ = event_tx
                                    .try_send(VoiceIoEvent::CaptureIssue(error.to_string()));
                            }
                        }
                    }

                    if crate::startup_trace::meeting_enabled()
                        && aec_enabled
                        && last_audio_metrics_report.elapsed() >= Duration::from_secs(5)
                    {
                        if let Some(audio_effects) = audio_effects.as_ref() {
                            let metrics = audio_effects.metrics();
                            let baseline = initial_audio_metrics.unwrap_or_default();
                            let erle_db = metrics
                                .echo_return_loss_enhancement_db
                                .map(|value| format!("{value:.1}"))
                                .unwrap_or_else(|| "unknown".to_owned());
                            let effect_status = meeting_audio_effect_status(&audio_effects.status());
                            crate::startup_trace::meeting_event(
                                "meeting_audio_aec_metrics",
                                trace_generation,
                                "meeting-audio",
                                &format!(
                                    "capture_blocks={} render_reference_blocks={} erle_db={} effect_status={}",
                                    metrics.blocks_processed.saturating_sub(baseline.blocks_processed),
                                    metrics
                                        .render_blocks_received
                                        .saturating_sub(baseline.render_blocks_received),
                                    erle_db,
                                    effect_status
                                ),
                            );
                        }
                        last_audio_metrics_report = Instant::now();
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
    SendReaction(MeetingReactionKind, Option<u8>),
    StartScreenShare(VideoSourceId),
    StopScreenShare,
}

const LIVE_REACTION_TTL: Duration = Duration::from_secs(5);
const MAX_LIVE_REACTIONS: usize = 24;
const MAX_SEEN_REACTION_IDS: usize = 64;

struct TimedMeetingReaction {
    value: LiveMeetingReaction,
    expires_at: StdInstant,
}

#[derive(Default)]
struct MeetingReactionFeed {
    next_sequence: u64,
    active: VecDeque<TimedMeetingReaction>,
    seen_ids: VecDeque<String>,
}

impl MeetingReactionFeed {
    #[cfg(test)]
    fn reserve_id(&mut self, id: &str) {
        self.remember_id(id);
    }

    #[cfg(test)]
    fn forget_id(&mut self, id: &str) {
        self.seen_ids.retain(|seen| seen != id);
    }

    fn remember_id(&mut self, id: &str) {
        if id.is_empty() || id.len() > 128 || id.chars().any(char::is_control) {
            return;
        }
        if self.seen_ids.iter().any(|seen| seen == id) {
            return;
        }
        if self.seen_ids.len() >= MAX_SEEN_REACTION_IDS {
            self.seen_ids.pop_front();
        }
        self.seen_ids.push_back(id.to_owned());
    }

    fn push(
        &mut self,
        reaction_id: Option<String>,
        participant_id: String,
        kind: MeetingReactionKind,
        skin_tone: Option<u8>,
        count: u32,
        now: StdInstant,
    ) -> bool {
        if let Some(id) = reaction_id.as_deref() {
            if self.seen_ids.iter().any(|seen| seen == id) {
                return false;
            }
            self.remember_id(id);
        }
        self.next_sequence = self.next_sequence.wrapping_add(1).max(1);
        if self.active.len() >= MAX_LIVE_REACTIONS {
            self.active.pop_front();
        }
        self.active.push_back(TimedMeetingReaction {
            value: LiveMeetingReaction {
                sequence: self.next_sequence,
                reaction_id,
                participant_id,
                kind,
                skin_tone: skin_tone.filter(|tone| (1..=5).contains(tone)),
                count: count.clamp(1, 100),
            },
            expires_at: now + LIVE_REACTION_TTL,
        });
        true
    }

    fn prune(&mut self, now: StdInstant) -> bool {
        let before = self.active.len();
        self.active.retain(|entry| entry.expires_at > now);
        self.active.len() != before
    }

    fn snapshot(&self) -> Vec<LiveMeetingReaction> {
        self.active
            .iter()
            .map(|entry| entry.value.clone())
            .collect()
    }
}

struct ReactionSendResult {
    result: Result<(), AppError>,
}

enum MeetingMediaControlResult {
    MicrophoneCapture {
        revision: u64,
        initial: bool,
        enabled: bool,
        result: Result<(), String>,
    },
    MicrophoneState {
        revision: u64,
        enabled: bool,
        sequence: u32,
        result: Result<Value, AppError>,
    },
    MicrophoneWriteFailed {
        revision: u64,
        detail: String,
    },
    CameraWriteFailed {
        generation: u64,
        detail: String,
    },
    CameraCapture {
        revision: u64,
        generation: u64,
        result: Result<LocalVideoWorker, String>,
    },
    CameraDirection {
        revision: u64,
        generation: u64,
        enabled: bool,
        request_id: u32,
        mid: String,
        result: Result<Value, AppError>,
    },
}

fn spawn_microphone_capture(
    revision: u64,
    initial: bool,
    enabled: bool,
    commands: std::sync::mpsc::SyncSender<VoiceIoCommand>,
    results: mpsc::UnboundedSender<MeetingMediaControlResult>,
) {
    tokio::spawn(async move {
        let (reply, ready) = tokio::sync::oneshot::channel();
        let send_result = tokio::task::spawn_blocking(move || {
            commands
                .send(VoiceIoCommand::EnsureMicrophoneCapture(reply))
                .map_err(|error| error.to_string())
        })
        .await
        .map_err(|error| error.to_string())
        .and_then(|result| result);
        let result = match send_result {
            Ok(()) => ready
                .await
                .map_err(|error| error.to_string())
                .and_then(|result| result),
            Err(error) => Err(error),
        };
        let _ = results.send(MeetingMediaControlResult::MicrophoneCapture {
            revision,
            initial,
            enabled,
            result,
        });
    });
}

fn spawn_camera_capture(
    revision: u64,
    generation: u64,
    camera_device_id: Option<String>,
    events: mpsc::Sender<LocalVideoEvent>,
    failures: mpsc::UnboundedSender<LocalVideoFailure>,
    media_effects: Option<Arc<native_media_effects::NativeMediaEffects>>,
    results: mpsc::UnboundedSender<MeetingMediaControlResult>,
) {
    tokio::spawn(async move {
        let result = start_local_camera_worker(
            generation,
            camera_device_id.as_deref(),
            events,
            failures,
            media_effects,
        )
        .await;
        let send_result = results.send(MeetingMediaControlResult::CameraCapture {
            revision,
            generation,
            result,
        });
        if let Err(error) = send_result
            && let MeetingMediaControlResult::CameraCapture {
                result: Ok(worker), ..
            } = error.0
        {
            spawn_camera_worker_stop(worker);
        }
    });
}

fn spawn_microphone_state_request(
    revision: u64,
    enabled: bool,
    sequence: u32,
    auth: AuthService,
    url: String,
    body: Value,
    results: mpsc::UnboundedSender<MeetingMediaControlResult>,
) {
    tokio::spawn(async move {
        let result = timeout(
            END_CALL_TIMEOUT,
            TeamsSignalingClient::new(auth).post_json(&url, body),
        )
        .await
        .map_err(|_| {
            AppError::new(
                "meeting_mute",
                "Teams não respondeu à alteração do microfone.",
            )
        })
        .and_then(|result| result);
        let _ = results.send(MeetingMediaControlResult::MicrophoneState {
            revision,
            enabled,
            sequence,
            result,
        });
    });
}

fn spawn_camera_direction_request(
    revision: u64,
    generation: u64,
    enabled: bool,
    request_id: u32,
    mid: String,
    auth: AuthService,
    url: String,
    body: Value,
    results: mpsc::UnboundedSender<MeetingMediaControlResult>,
) {
    tokio::spawn(async move {
        let result = timeout(
            END_CALL_TIMEOUT,
            TeamsSignalingClient::new(auth).post_json(&url, body),
        )
        .await
        .map_err(|_| {
            AppError::new(
                "meeting_camera_negotiation",
                "O servidor de mídia não respondeu à alteração da câmera.",
            )
        })
        .and_then(|result| result);
        let _ = results.send(MeetingMediaControlResult::CameraDirection {
            revision,
            generation,
            enabled,
            request_id,
            mid,
            result,
        });
    });
}

fn spawn_camera_worker_stop(worker: LocalVideoWorker) {
    tokio::spawn(async move {
        worker.stop().await;
    });
}

fn spawn_camera_send_capabilities(auth: AuthService, url: String, mid: String, request_id: u32) {
    tokio::spawn(async move {
        let result = timeout(
            END_CALL_TIMEOUT,
            TeamsSignalingClient::new(auth)
                .post_json(&url, video_send_capabilities_request(&mid, request_id)),
        )
        .await;
        let outcome = match result {
            Ok(Ok(_)) => "accepted",
            Ok(Err(_)) => "error",
            Err(_) => "timeout",
        };
        crate::startup_trace::meeting_event(
            "meeting_media_stage",
            crate::startup_trace::generation(),
            "meeting-call",
            &format!("kind=camera stage=send_capabilities outcome={outcome}"),
        );
    });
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
    pub preview: VideoPreviewFrameData,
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
                preview: video_preview_frame_data(preview),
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
            preview: video_preview_frame_data(preview),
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

pub(crate) fn video_preview_frame_data(preview: VideoPreviewFrame) -> VideoPreviewFrameData {
    VideoPreviewFrameData {
        format: match preview.format {
            VideoPreviewPixelFormat::Bgra8 => VideoPreviewFormat::Bgra8,
            VideoPreviewPixelFormat::I420 => VideoPreviewFormat::I420,
        },
        width: preview.width,
        height: preview.height,
        chroma_width: preview.chroma_width,
        chroma_height: preview.chroma_height,
        pixels: preview.pixels,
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

/// Reads a meeting's current roster for the prejoin window without creating a
/// media call or admitting this device. The roster subscription is closed as
/// soon as the snapshot has been read.
pub async fn load_prejoin_roster_with_hub(
    auth: AuthService,
    authz_cache: crate::infrastructure::remote::teams::AuthzRegionCache,
    realtime_hub: Option<crate::infrastructure::remote::teams_realtime::RealtimeHubHandle>,
    generation: u64,
    operation: &str,
    join_url: &str,
) -> Result<(Vec<String>, u32), AppError> {
    let target = resolve_target(None, join_url)?;
    let call_id = uuid::Uuid::new_v4().to_string();
    let route_prefix = format!("callAgent/{call_id}/");
    let mut realtime = trace_meeting_phase(
        generation,
        operation,
        "prejoin_realtime_connect",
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
        "prejoin_identity_lookup",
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
    let client = TeamsSignalingClient::with_trace(auth.clone(), generation, operation.to_owned());

    let response = if target.thread_id.is_some() {
        trace_meeting_phase(
            generation,
            operation,
            "prejoin_subscribe_conversation",
            client.post_json(
                EP_CONV,
                meeting_protocol::subscribe_body(&participant, &callbacks, &target),
            ),
        )
        .await
    } else if let Some(meeting_data) = target.meeting_data.as_ref() {
        trace_meeting_phase(
            generation,
            operation,
            "prejoin_resolve_meeting",
            client.post_json(
                EP_CONV,
                meeting_protocol::resolve_body(&participant, &callbacks, meeting_data),
            ),
        )
        .await
    } else {
        Err(AppError::new(
            "meeting_target",
            "O link não identifica um convite de reunião Teams válido.",
        ))
    };

    let result = async {
        let response = response?;
        let conversation =
            meeting_protocol::conversation_from(&response).map_err(protocol_error)?;
        let mut roster = conversation
            .roster
            .clone()
            .unwrap_or_else(|| json!({"participants": {}}));
        let mut roster_has_update = conversation.roster.is_some();
        let mut participant_tombstones = HashMap::new();
        let roster_is_full = meeting_protocol::parse_roster_update(&roster)
            .is_some_and(|roster| roster.kind == "full");
        if !roster_is_full {
            // A Delta names only the people changed by that update. Accumulate
            // it over the response/base roster, and prefer an authoritative
            // Full snapshot if Teams sends one during this existing short
            // prejoin window.
            let _ = timeout(Duration::from_secs(1), async {
                loop {
                    let callback = realtime.callbacks.recv().await?;
                    if callback_kind(&callback.path) != Some(("conversation", "rosterUpdate")) {
                        continue;
                    }
                    let is_full = meeting_protocol::parse_roster_update(&callback.body)
                        .is_some_and(|roster| roster.kind == "full");
                    if let Some(summary) = merge_roster_value(
                        &mut roster,
                        &callback.body,
                        &participant.mri,
                        &mut participant_tombstones,
                    ) {
                        roster_has_update |= summary.outcome != "stale_sequence";
                        if is_full && summary.outcome != "stale_sequence" {
                            return Some(());
                        }
                    }
                }
            })
            .await;
        }
        if let Ok(leave_url) = conversation.link("leave") {
            let leave_body = json!({
                "participants": {"from": participant.wire()},
                "conversationTransactionEnd": {
                    "reason": "noError",
                    "code": 0,
                    "phrase": "ConversationEndNoModalityConnected",
                },
                "callTransactionEnd": {
                    "code": 0,
                    "subCode": 0,
                    "phrase": "CallEndReasonLocalUserInitiated",
                    "resultCategories": ["Success"],
                },
            });
            let _ = timeout(END_CALL_TIMEOUT, client.post_json(leave_url, leave_body)).await;
        }
        if !roster_has_update {
            return Err(AppError::new(
                "meeting_roster_unavailable",
                "O Teams não retornou a lista de participantes da reunião.",
            ));
        }
        prejoin_roster_snapshot(&roster, &identity.id, &participant.mri)
    }
    .await;

    realtime.close().await;
    result
}

fn prejoin_roster_snapshot(
    roster: &Value,
    user_id: &str,
    participant_mri: &str,
) -> Result<(Vec<String>, u32), AppError> {
    let parsed = meeting_protocol::parse_roster_update(roster).ok_or_else(|| {
        AppError::new(
            "meeting_roster_unavailable",
            "O Teams não retornou a lista de participantes da reunião.",
        )
    })?;
    let user_id = user_id.trim().to_ascii_lowercase();
    let participant_mri = participant_mri.trim().to_ascii_lowercase();
    let mut count = 0u32;
    let mut names = Vec::new();
    for (participant_id, row) in parsed.participants {
        if meeting_protocol::participant_has_left(row)
            || meeting_protocol::participant_admission_state(row) == Some(true)
        {
            continue;
        }
        let details = row
            .get("details")
            .or_else(|| row.get("user"))
            .unwrap_or(row);
        let identities = [
            Some(participant_id.as_str()),
            row.get("id").and_then(Value::as_str),
            details.get("id").and_then(Value::as_str),
            details.get("userId").and_then(Value::as_str),
        ];
        if identities.into_iter().flatten().any(|candidate| {
            let candidate = candidate.trim().to_ascii_lowercase();
            candidate == user_id || candidate == participant_mri
        }) {
            continue;
        }
        count = count.saturating_add(1);
        if let Some(name) = ["displayName", "name"]
            .into_iter()
            .find_map(|key| details.get(key).and_then(Value::as_str))
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            names.push(name.to_owned());
        }
    }
    names.sort_by_key(|name| name.to_lowercase());
    Ok((names, count))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MeetingLeaveOutcome {
    Confirmed,
    RemoteEnded,
    Unconfirmed,
}

pub struct MeetingCall {
    auth: AuthService,
    realtime: MeetingRealtime,
    participant: MeetingParticipant,
    callbacks: CallbackLinks,
    conversation: Conversation,
    target: MeetingTarget,
    roster: Value,
    participant_tombstones: HashMap<String, Option<u64>>,
    reaction_feed: MeetingReactionFeed,
    reactions_disabled: bool,
    video_receive_plan: Vec<(String, u32)>,
    audio_level_extension_id: Option<u8>,
    apply_channel_parameters: Option<String>,
    update_media_descriptions: Option<String>,
    main_video_mid: Option<String>,
    media_description_request_id: u32,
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
        Self::join_traced(
            auth,
            crate::infrastructure::remote::teams::AuthzRegionCache::new(),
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
    pub async fn join_traced(
        auth: AuthService,
        authz_cache: crate::infrastructure::remote::teams::AuthzRegionCache,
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
        // Keep the live call's SDP and admission callbacks independent of the
        // shared hub's chat persistence, registration and reconnect cycles.
        let realtime = trace_meeting_phase(
            generation,
            operation,
            "realtime_connect",
            MeetingRealtime::open_dedicated(auth.clone(), authz_cache),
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
        let mut participant_tombstones = HashMap::new();
        // The preliminary conversation subscription uses endpoint sequence 2.
        // Advance the joined call's initial state so its mute value cannot be
        // ignored as a duplicate by the signaling service.
        let mut endpoint_state_sequence = 2_u32;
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
                // Keep one receive-only MID per gallery slot. Teams routes
                // each roster source into a slot with applyChannelParameters.
                ..Default::default()
            };
            let offer = to_teams_offer(&browser_offer, &plan, &mut || {
                (uuid::Uuid::new_v4().as_u128() >> 96) as u32
            })
            .map_err(|error| AppError::new("meeting_offer", error.to_string()))?;
            crate::startup_trace::meeting_event(
                "meeting_rtc_sdp",
                generation,
                operation,
                &format!(
                    "phase=teams_offer media_shape={}",
                    meeting_sdp::media_shape_summary(&offer.sdp),
                ),
            );
            let media_leg = uuid::Uuid::new_v4().to_string();
            if target.thread_id.is_some()
                && direct_controller.is_none()
                && target.direct_callee.is_none()
            {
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
                endpoint_state_sequence = endpoint_state_sequence.wrapping_add(1).max(1);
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
            // The SDP reserves camera and gallery lines, but the mixer starts
            // video only after UpdateMediaDescriptions accepts the direction.
            let mut modalities = vec!["Audio".to_owned()];
            if camera_enabled {
                modalities.push("Video".to_owned());
            }
            // Join muted and open the RTP gate only after local capture has
            // produced its first sample. This keeps the server roster, local
            // hardware, and first transmitted packet in the same order.
            let join_muted = true;
            crate::startup_trace::meeting_event(
                "meeting_microphone_state",
                generation,
                operation,
                &format!(
                    "outcome=join_requested sequence={endpoint_state_sequence} requested_enabled={}",
                    !join_muted,
                ),
            );
            let join_body = meeting_protocol::join_body(
                &participant,
                &callbacks,
                &target,
                &offer.sdp,
                &media_leg,
                &modalities,
                endpoint_state_sequence,
                join_muted,
            );
            let join_response = trace_meeting_phase(
                generation,
                operation,
                "teams_join_request",
                client.post_json(endpoint, join_body),
            )
            .await?;
            let conversation = match meeting_protocol::conversation_from(&join_response) {
                Ok(joined) => {
                    let mut conversation = subscribed.clone().unwrap_or_else(|| joined.clone());
                    conversation.controller = joined.controller;
                    conversation.links.extend(joined.links);
                    conversation.chat_thread = joined.chat_thread.or(conversation.chat_thread);
                    if let Some(joined_roster) = joined.roster.as_ref() {
                        if let Some(roster) = conversation.roster.as_mut() {
                            // The join response can be a delta. Reduce it over
                            // the conversation subscription snapshot instead
                            // of dropping participants that were already
                            // present before this endpoint joined.
                            let _ = merge_roster_value(
                                roster,
                                joined_roster,
                                &participant.mri,
                                &mut participant_tombstones,
                            );
                        } else {
                            conversation.roster =
                                Some(meeting_protocol::canonicalize_roster(joined_roster));
                        }
                    }
                    conversation
                }
                Err(_) if subscribed.is_some() && join_response.is_null() => {
                    subscribed.clone().expect("subscribed conversation")
                }
                Err(error) => return Err(protocol_error(error)),
            };
            if target.direct_callee.is_some() {
                let url = meeting_protocol::echo_test_bot_add_url(&conversation.controller)
                    .map_err(protocol_error)?;
                let body = meeting_protocol::echo_test_bot_invitation_body(
                    &participant,
                    &callbacks,
                    target.thread_id.as_deref().ok_or_else(|| {
                        AppError::new("meeting_target", "A conversa do bot não foi encontrada.")
                    })?,
                );
                trace_meeting_phase(
                    generation,
                    operation,
                    "echo_test_bot_invitation",
                    client.post_json(&url, body),
                )
                .await?;
            }
            let apply_channel_parameters = meeting_protocol::media_control_link(&join_response)
                .or_else(|| {
                    conversation
                        .links
                        .iter()
                        .find(|(name, _)| {
                            name.eq_ignore_ascii_case("applyChannelParameters")
                                || name.eq_ignore_ascii_case("controlVideoStreaming")
                        })
                        .map(|(_, url)| url.clone())
                });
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
                apply_channel_parameters,
                meeting_protocol::update_media_descriptions_link(&join_response),
                meeting_protocol::reactions_disabled(&join_response),
            ))
        }
        .await;
        let (
            audio_track,
            camera_track,
            screen_track,
            browser_offer,
            offer,
            conversation,
            target,
            apply_channel_parameters,
            update_media_descriptions,
            join_reactions_disabled,
        ) = match setup {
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
            .as_ref()
            .map(meeting_protocol::canonicalize_roster)
            .unwrap_or_else(|| json!({"participants": {}}));
        let reactions_disabled = join_reactions_disabled
            .or_else(|| meeting_protocol::reactions_disabled(&roster))
            .or_else(|| {
                target
                    .meeting_data
                    .as_ref()
                    .and_then(meeting_protocol::reactions_disabled)
            })
            .unwrap_or(false);
        let main_video_mid = offer
            .lines
            .iter()
            .find(|line| line.role == meeting_sdp::LineRole::MainVideo)
            .and_then(|line| line.browser_mids.first())
            .cloned();

        Ok(Self {
            auth,
            realtime,
            participant,
            callbacks,
            conversation,
            target,
            roster,
            participant_tombstones,
            reaction_feed: MeetingReactionFeed::default(),
            reactions_disabled,
            video_receive_plan: Vec::new(),
            audio_level_extension_id: None,
            apply_channel_parameters,
            update_media_descriptions,
            main_video_mid,
            media_description_request_id: 1,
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
            endpoint_state_sequence,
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

    fn send_reaction_request(
        &self,
        kind: MeetingReactionKind,
        skin_tone: Option<u8>,
    ) -> Result<(String, String, Value), AppError> {
        if self.reactions_disabled
            || meeting_protocol::reactions_disabled(&self.roster) == Some(true)
            || self
                .target
                .meeting_data
                .as_ref()
                .is_some_and(|data| meeting_protocol::reactions_disabled(data) == Some(true))
        {
            return Err(AppError::new(
                "meeting_reactions_disabled",
                "As reações estão desativadas nesta reunião.",
            ));
        }
        let url = self
            .conversation
            .link("sendMessage")
            .map_err(protocol_error)?
            .to_owned();
        let reaction_id = uuid::Uuid::new_v4().simple().to_string();
        let body = meeting_protocol::send_reaction_body(
            &self.participant,
            kind,
            skin_tone,
            &reaction_id,
            &self.callbacks,
        );
        Ok((reaction_id, url, body))
    }

    fn publish_reactions(&self, updates: &MeetingCallUpdateSender) {
        let _ = updates.send(MeetingCallUpdate {
            kind: "reactions".into(),
            data: serde_json::to_value(self.reaction_feed.snapshot()).unwrap_or_else(|_| json!([])),
        });
    }

    fn resolve_reaction_participant(
        &self,
        incoming: &meeting_protocol::IncomingMeetingReaction,
    ) -> Option<String> {
        let participants = self
            .roster
            .get("participants")
            .or_else(|| self.roster.pointer("/roster/participants"))?
            .as_object()?;
        let mut candidates = vec![incoming.participant_id.as_str()];
        if let Some(endpoint_id) = incoming.endpoint_participant_id.as_deref() {
            candidates.push(endpoint_id);
        }
        let is_local_sender = candidates.iter().any(|candidate| {
            candidate.eq_ignore_ascii_case(&self.participant.mri)
                || candidate.eq_ignore_ascii_case(&self.participant.endpoint_id)
                || candidate.eq_ignore_ascii_case(&self.participant.participant_id)
        });
        // Some meeting rosters key the local row by MRI while NGC reaction
        // callbacks identify its endpoint participant. Include that alias
        // only after the callback has independently matched this local user.
        if is_local_sender {
            candidates.push(self.participant.participant_id.as_str());
        }
        participants.iter().find_map(|(roster_id, row)| {
            let details = row
                .get("details")
                .or_else(|| row.get("user"))
                .unwrap_or(row);
            let direct_match = candidates.iter().any(|candidate| {
                !candidate.is_empty()
                    && (roster_id.eq_ignore_ascii_case(candidate)
                        || ["id", "userId", "participantId", "endpointId"]
                            .iter()
                            .filter_map(|key| details.get(*key).and_then(Value::as_str))
                            .chain(
                                ["id", "userId", "participantId", "endpointId"]
                                    .iter()
                                    .filter_map(|key| row.get(*key).and_then(Value::as_str)),
                            )
                            .any(|value| value.eq_ignore_ascii_case(candidate)))
            });
            let endpoint_match = candidates.iter().any(|candidate| {
                if candidate.is_empty() {
                    return false;
                }
                match row.get("endpoints") {
                    Some(Value::Object(endpoints)) => endpoints.iter().any(|(key, endpoint)| {
                        key.eq_ignore_ascii_case(candidate)
                            || ["id", "endpointId", "participantId"]
                                .iter()
                                .filter_map(|field| endpoint.get(*field).and_then(Value::as_str))
                                .any(|value| value.eq_ignore_ascii_case(candidate))
                    }),
                    Some(Value::Array(endpoints)) => endpoints.iter().any(|endpoint| {
                        ["id", "endpointId", "participantId"]
                            .iter()
                            .filter_map(|field| endpoint.get(*field).and_then(Value::as_str))
                            .any(|value| value.eq_ignore_ascii_case(candidate))
                    }),
                    _ => false,
                }
            });
            (direct_match || endpoint_match).then(|| roster_id.clone())
        })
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
            let _ = self.close(false).await;
            return Ok(());
        }
        let _ = updates.send(MeetingCallUpdate {
            kind: "state".into(),
            data: json!({"value":"connecting"}),
        });
        let initial_microphone_enabled = self.microphone_enabled;
        // Keep the visible/local state muted while startup capture is pending.
        self.microphone_enabled = false;
        self.set_local_participant_muted(true, &updates);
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
        let (reaction_results_tx, mut reaction_results_rx) = mpsc::channel::<ReactionSendResult>(8);
        let (media_control_tx, mut media_control_rx) =
            mpsc::unbounded_channel::<MeetingMediaControlResult>();
        // Keep packet writes off the call-control event pump. A short bounded
        // queue absorbs routine scheduling jitter, while the atomic gate
        // drops queued audio immediately after mute or a newer toggle.
        let (audio_write_tx, mut audio_write_rx) = mpsc::channel::<OutboundAudioSample>(8);
        let microphone_rtp_gate = Arc::new(AtomicBool::new(false));
        let microphone_rtp_revision = Arc::new(AtomicU64::new(0));
        let sent_audio_packet_count = Arc::new(AtomicU64::new(0));
        let audio_track = self.audio_track.clone();
        let writer_gate = microphone_rtp_gate.clone();
        let writer_revision = microphone_rtp_revision.clone();
        let writer_sent_count = sent_audio_packet_count.clone();
        let writer_results = media_control_tx.clone();
        let audio_writer = tokio::spawn(async move {
            while let Some(sample) = audio_write_rx.recv().await {
                if !writer_gate.load(Ordering::Acquire)
                    || writer_revision.load(Ordering::Acquire) != sample.revision
                {
                    continue;
                }
                match audio_track
                    .write_sample(sample.data, sample.timestamp.into(), sample.duration)
                    .await
                {
                    Ok(()) => {
                        writer_sent_count.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(error) => {
                        if writer_revision.load(Ordering::Acquire) == sample.revision {
                            writer_gate.store(false, Ordering::Release);
                            let _ = writer_results.send(
                                MeetingMediaControlResult::MicrophoneWriteFailed {
                                    revision: sample.revision,
                                    detail: error.to_string(),
                                },
                            );
                        }
                    }
                }
            }
        });
        // Camera frames are coalesced while the RTP writer is busy. A watch
        // channel keeps only the newest encoded frame, so backpressure cannot
        // stall mute/camera controls or build latency in the call pump.
        let (camera_write_tx, mut camera_write_rx) = watch::channel(None::<OutboundCameraSample>);
        let camera_rtp_gate = Arc::new(AtomicBool::new(false));
        let camera_rtp_generation = Arc::new(AtomicU64::new(0));
        let sent_camera_packet_count = Arc::new(AtomicU64::new(0));
        let camera_track = self.camera_track.clone();
        let camera_writer_gate = camera_rtp_gate.clone();
        let camera_writer_generation = camera_rtp_generation.clone();
        let camera_writer_sent_count = sent_camera_packet_count.clone();
        let camera_writer_results = media_control_tx.clone();
        let camera_writer = tokio::spawn(async move {
            while camera_write_rx.changed().await.is_ok() {
                let sample = camera_write_rx.borrow_and_update().clone();
                let Some(sample) = sample else { continue };
                if !camera_writer_gate.load(Ordering::Acquire)
                    || camera_writer_generation.load(Ordering::Acquire) != sample.generation
                {
                    continue;
                }
                match camera_track
                    .write_sample(sample.data, sample.timestamp, sample.duration)
                    .await
                {
                    Ok(()) => {
                        camera_writer_sent_count.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(error) => {
                        if camera_writer_generation.load(Ordering::Acquire) == sample.generation {
                            camera_writer_gate.store(false, Ordering::Release);
                            let _ = camera_writer_results.send(
                                MeetingMediaControlResult::CameraWriteFailed {
                                    generation: sample.generation,
                                    detail: error.to_string(),
                                },
                            );
                        }
                    }
                }
            }
        });
        let mut camera_worker: Option<LocalVideoWorker> = None;
        let mut screen_worker: Option<LocalVideoWorker> = None;
        let mut local_camera_generation = 0_u64;
        let mut local_screen_generation = 0_u64;
        let mut local_camera_enabled = false;
        let mut local_camera_rtp_enabled = false;
        let mut local_screen_active = false;
        let mut microphone_revision = 0_u64;
        let mut microphone_capture_has_data = false;
        let mut microphone_unmute_pending_revision: Option<u64> = None;
        let mut camera_revision = 0_u64;
        let mut camera_capture_pending: Option<(u64, u64)> = None;
        let mut voice_worker = self.computer_audio.then(|| {
            VoiceIoWorker::start(
                self.microphone_device_id.clone(),
                self.speaker_device_id.clone(),
                media_effects.clone(),
                true,
            )
        });
        // Keep the RTP gate closed until the worker has opened capture and
        // delivered its first local sample. Startup no longer waits here.
        if self.computer_audio {
            crate::startup_trace::meeting_event(
                "meeting_media_stage",
                crate::startup_trace::generation(),
                "meeting-call",
                &format!(
                    "kind=microphone stage=local_capture outcome=starting initial_enabled={initial_microphone_enabled}",
                ),
            );
            let worker = voice_worker.as_ref().expect("computer audio worker");
            spawn_microphone_capture(
                0,
                true,
                initial_microphone_enabled,
                worker.commands.clone(),
                media_control_tx.clone(),
            );
        }
        // The selected camera state is a request. Do not publish frames until
        // the mixer accepts the matching UpdateMediaDescriptions direction.
        if self.camera_enabled {
            crate::startup_trace::meeting_event(
                "meeting_media_stage",
                crate::startup_trace::generation(),
                "meeting-call",
                "kind=camera stage=publish_wait outcome=pending",
            );
        }
        self.set_local_camera_enabled(false, &updates);
        self.set_local_participant_muted(!self.microphone_enabled, &updates);
        let _ = updates.send(MeetingCallUpdate {
            kind: "mediaState".into(),
            data: json!({
                "microphoneEnabled": self.microphone_enabled,
                "cameraEnabled": local_camera_enabled,
            }),
        });
        let local_participant_id = self.participant.mri.clone();
        let mut rtc_connected = false;
        let mut muted_speech_detector = MutedSpeechDetector::default();
        let loop_result = async {
            let mut screen_source_ids: HashSet<u32>;
            let mut video_source_participants = video_sources_from_roster(&self.roster);
            let mut audio_source_participants = audio_sources_from_roster(&self.roster);
            let mut video_slots = RemoteVideoSlots::default();
            let (video_control_tx, mut video_control_rx) = mpsc::unbounded_channel();
            let mut video_control_inflight: Option<VideoControlRequest> = None;
            let mut video_control_sequence = 0u32;
            let mut traced_video_mapping_states = HashSet::new();
            crate::startup_trace::meeting_event(
                "meeting_video_roster_sources",
                crate::startup_trace::generation(),
                "meeting-video",
                &format!("source_count={}", video_source_participants.len()),
            );
            let mut speaking_activity = SpeakingActivityTracker::default();
            let mut captured_audio_packets = 0_u64;
            let mut last_media_flow_report_at = StdInstant::now();
            let mut remote_audio_source_hits = 0_u64;
            let mut remote_audio_source_misses = 0_u64;
            let mut remote_audio_level_packets = 0_u64;
            let mut remote_audio_voice_bit_hits = 0_u64;
            let mut remote_audio_level_fallback_hits = 0_u64;
            let mut last_remote_audio_report_at = StdInstant::now();
            let mut speaking_expiry = tokio::time::interval(Duration::from_millis(100));
            speaking_expiry.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut video_expiry = tokio::time::interval(Duration::from_millis(500));
            video_expiry.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut network_quality_poll =
                tokio::time::interval(NETWORK_QUALITY_POLL_INTERVAL);
            network_quality_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut last_transport_trace_at = StdInstant::now();
            let stats_handle = self.peer.as_ref().expect("live RTC peer").stats_handle();
            let (stats_request_tx, mut stats_request_rx) = mpsc::channel::<bool>(1);
            let (stats_result_tx, mut stats_result_rx) = mpsc::channel::<(
                bool,
                Result<
                    crate::infrastructure::remote::meeting_rtc::StreamQualitySnapshot,
                    crate::infrastructure::remote::meeting_rtc::RtcStatsQueryError,
                >,
            )>(1);
            tokio::spawn(async move {
                while let Some(trace_transport) = stats_request_rx.recv().await {
                    let result = stats_handle
                        .stream_quality_snapshot(trace_transport)
                        .await;
                    if stats_result_tx
                        .send((trace_transport, result))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
            });
            let mut stats_query_pending = false;
            let mut stats_worker_available = true;
            loop {
            video_slots.sync(&self.video_receive_plan);
            let preferred_video_sources = video_slots.preferred_sources();
            let remote_video_sources = remote_video_gallery_sources(
                &video_source_participants,
                &local_participant_id,
                &preferred_video_sources,
            );
            video_slots.reconcile(
                &remote_video_sources
                    .iter()
                    .map(|(source_id, _)| *source_id)
                    .collect::<Vec<_>>(),
            );
            if video_control_inflight.is_none()
                && let Some(url) = self.apply_channel_parameters.clone()
                && let Some(request) = video_slots.next_pending()
            {
                video_control_sequence = video_control_sequence.wrapping_add(1).max(1);
                let body = video_source_request_body(
                    &request.mid,
                    request.stream_id,
                    request.source_id,
                    video_control_sequence,
                );
                video_control_inflight = Some(request.clone());
                let client = TeamsSignalingClient::new(self.auth.clone());
                let result_tx = video_control_tx.clone();
                tokio::spawn(async move {
                    let succeeded = client.post_json(&url, body).await.is_ok();
                    let _ = result_tx.send((request, succeeded));
                });
            }
            let call_leg_due = self.keep_alive_deadline.unwrap_or_else(Instant::now);
            let join_due = self.join_deadline.unwrap_or_else(Instant::now);
            tokio::select! {
                biased;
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
                        microphone_revision = microphone_revision.wrapping_add(1).max(1);
                        let revision = microphone_revision;
                        microphone_rtp_revision.store(revision, Ordering::Release);
                        microphone_unmute_pending_revision = None;
                        if !enabled {
                            microphone_rtp_gate.store(false, Ordering::Release);
                            self.microphone_enabled = false;
                            if muted_speech_detector.clear() {
                                self.set_local_muted_speaking(false, &updates);
                            }
                            self.set_local_participant_muted(true, &updates);
                            if speaking_activity.clear(&local_participant_id) {
                                self.set_participant_speaking(
                                    &local_participant_id,
                                    false,
                                    &updates,
                                );
                            }
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "mediaState".into(),
                                data: json!({
                                    "microphoneEnabled": false,
                                    "cameraEnabled": local_camera_enabled,
                                }),
                            });
                        }
                        if enabled && voice_worker.is_none() {
                            crate::startup_trace::meeting_event(
                                "meeting_media_stage",
                                crate::startup_trace::generation(),
                                "meeting-call",
                                "kind=microphone stage=voice_worker outcome=starting playback_enabled=false join_audio_mode=none",
                            );
                            voice_worker = Some(VoiceIoWorker::start(
                                self.microphone_device_id.clone(),
                                self.speaker_device_id.clone(),
                                media_effects.clone(),
                                false,
                            ));
                        }
                        crate::startup_trace::meeting_event(
                            "meeting_media_command_received",
                            crate::startup_trace::generation(),
                            "meeting-call",
                            &format!(
                                "kind=microphone enabled={} audio_mode={} worker_available={}",
                                enabled,
                                if self.computer_audio { "computer" } else { "none" },
                                voice_worker.is_some()
                            ),
                        );
                        if enabled {
                            let Some(worker) = voice_worker.as_ref() else {
                                let _ = updates.send(MeetingCallUpdate {
                                    kind: "issue".into(),
                                    data: json!({"code":"meeting_microphone","detail":"computer audio is unavailable for this meeting"}),
                                });
                                continue;
                            };
                            spawn_microphone_capture(
                                revision,
                                false,
                                true,
                                worker.commands.clone(),
                                media_control_tx.clone(),
                            );
                        } else {
                            match self.microphone_state_request(false) {
                                Ok((url, body, sequence)) => spawn_microphone_state_request(
                                    revision,
                                    false,
                                    sequence,
                                    self.auth.clone(),
                                    url,
                                    body,
                                    media_control_tx.clone(),
                                ),
                                Err(error) => {
                                    let _ = updates.send(MeetingCallUpdate {
                                        kind: "issue".into(),
                                        data: json!({"code":error.code,"detail":error.message}),
                                    });
                                }
                            }
                        }
                    }
                    Some(MeetingCallCommand::SetCamera(enabled)) => {
                        // A duplicate enable while the native device is still
                        // opening should adopt the in-flight request instead
                        // of invalidating its revision and stranding it.
                        if enabled && camera_capture_pending.is_some() {
                            continue;
                        }
                        crate::startup_trace::meeting_event(
                            "meeting_media_command_received",
                            crate::startup_trace::generation(),
                            "meeting-call",
                            &format!(
                                "kind=camera enabled={} local_camera_before={}",
                                enabled, local_camera_enabled
                            ),
                        );
                        let was_requested = self.camera_enabled;
                        camera_revision = camera_revision.wrapping_add(1).max(1);
                        let revision = camera_revision;
                        if enabled {
                            camera_rtp_gate.store(false, Ordering::Release);
                            self.camera_enabled = true;
                            local_camera_rtp_enabled = false;
                            if rtc_connected && !local_camera_enabled {
                                if let Some((_, generation)) = camera_capture_pending {
                                    camera_capture_pending = Some((revision, generation));
                                } else {
                                    local_camera_generation = local_camera_generation.wrapping_add(1);
                                    let generation = local_camera_generation;
                                    camera_capture_pending = Some((revision, generation));
                                    spawn_camera_capture(
                                        revision,
                                        generation,
                                        self.camera_device_id.clone(),
                                        video_events_tx.clone(),
                                        video_failures_tx.clone(),
                                        media_effects.clone(),
                                        media_control_tx.clone(),
                                    );
                                }
                            } else if local_camera_enabled {
                                match self.camera_direction_request(true) {
                                    Ok((url, body, mid, request_id)) => spawn_camera_direction_request(
                                        revision,
                                        local_camera_generation,
                                        true,
                                        request_id,
                                        mid,
                                        self.auth.clone(),
                                        url,
                                        body,
                                        media_control_tx.clone(),
                                    ),
                                    Err(error) => {
                                        let _ = media_control_tx.send(MeetingMediaControlResult::CameraDirection {
                                            revision,
                                            generation: local_camera_generation,
                                            enabled: true,
                                            request_id: 0,
                                            mid: String::new(),
                                            result: Err(error),
                                        });
                                    }
                                }
                            }
                        } else {
                            camera_rtp_gate.store(false, Ordering::Release);
                            self.camera_enabled = false;
                            local_camera_rtp_enabled = false;
                            let had_capture_pending = camera_capture_pending.is_some();
                            camera_capture_pending = None;
                            local_camera_generation = local_camera_generation.wrapping_add(1);
                            camera_rtp_generation.store(local_camera_generation, Ordering::Release);
                            if local_camera_enabled {
                                if let Some(worker) = camera_worker.take() {
                                    spawn_camera_worker_stop(worker);
                                }
                                local_camera_enabled = false;
                            }
                            if rtc_connected && (was_requested || had_capture_pending) {
                                match self.camera_direction_request(false) {
                                    Ok((url, body, mid, request_id)) => spawn_camera_direction_request(
                                        revision,
                                        local_camera_generation,
                                        false,
                                        request_id,
                                        mid,
                                        self.auth.clone(),
                                        url,
                                        body,
                                        media_control_tx.clone(),
                                    ),
                                    Err(error) => {
                                        let _ = media_control_tx.send(MeetingMediaControlResult::CameraDirection {
                                            revision,
                                            generation: local_camera_generation,
                                            enabled: false,
                                            request_id: 0,
                                            mid: String::new(),
                                            result: Err(error),
                                        });
                                    }
                                }
                            }
                        }
                        self.set_local_camera_enabled(local_camera_enabled, &updates);
                        if !local_camera_enabled {
                            updates.remove_participant_video_frame(&local_participant_id);
                        }
                        let _ = updates.send(MeetingCallUpdate {
                            kind: "mediaState".into(),
                            data: json!({
                                "microphoneEnabled": self.microphone_enabled,
                                "cameraEnabled": local_camera_enabled,
                            }),
                        });
                    }
                    Some(MeetingCallCommand::SendReaction(kind, skin_tone)) => {
                        match self.send_reaction_request(kind, skin_tone) {
                            Ok((id, url, body)) => {
                                let sender = meeting_protocol::IncomingMeetingReaction {
                                    reaction_id: Some(id.clone()),
                                    participant_id: self.participant.mri.clone(),
                                    endpoint_participant_id: Some(
                                        self.participant.endpoint_id.clone(),
                                    ),
                                    kind,
                                    skin_tone: None,
                                    count: 1,
                                };
                                let participant_id = self
                                    .resolve_reaction_participant(&sender)
                                    .unwrap_or_else(|| self.participant.mri.clone());
                                if self.reaction_feed.push(
                                    Some(id),
                                    participant_id,
                                    kind,
                                    None,
                                    1,
                                    StdInstant::now(),
                                ) {
                                    // Match the call UI's optimistic feedback: animate
                                    // immediately, while the signaling request proceeds.
                                    self.publish_reactions(&updates);
                                }
                                let client = TeamsSignalingClient::new(self.auth.clone());
                                let results = reaction_results_tx.clone();
                                tokio::spawn(async move {
                                    let result = client.post_json(&url, body).await.map(|_| ());
                                    let _ = results.send(ReactionSendResult { result }).await;
                                });
                            }
                            Err(error) => {
                                let _ = updates.send(MeetingCallUpdate {
                                    kind: "issue".into(),
                                    data: json!({"code": error.code}),
                                });
                            }
                        }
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
                media_result = media_control_rx.recv() => {
                    if let Some(media_result) = media_result {
                        match media_result {
                            MeetingMediaControlResult::MicrophoneCapture {
                                revision,
                                initial,
                                enabled,
                                result,
                            } => {
                                if revision != microphone_revision || (initial && revision != 0) {
                                    continue;
                                }
                                match result {
                                    Ok(()) => {
                                        crate::startup_trace::meeting_event(
                                            "meeting_media_stage",
                                            crate::startup_trace::generation(),
                                            "meeting-call",
                                            &format!(
                                                "kind=microphone stage=local_capture outcome=ready initial={initial} enabled={enabled}",
                                            ),
                                        );
                                        if enabled {
                                            if microphone_capture_has_data {
                                                self.activate_local_microphone(
                                                    revision,
                                                    local_camera_enabled,
                                                    &microphone_rtp_gate,
                                                    &microphone_rtp_revision,
                                                    &updates,
                                                    &mut muted_speech_detector,
                                                    &media_control_tx,
                                                );
                                            } else {
                                                // Opening the device is not enough:
                                                // wait for the first local sample
                                                // before opening the RTP gate.
                                                microphone_unmute_pending_revision = Some(revision);
                                            }
                                        }
                                    }
                                    Err(detail) => {
                                        crate::startup_trace::meeting_event(
                                            "meeting_media_stage",
                                            crate::startup_trace::generation(),
                                            "meeting-call",
                                            &format!(
                                                "kind=microphone stage=local_capture outcome=error initial={initial} enabled={enabled} error_class={} detail_hash={}",
                                                meeting_media_error_class(&detail),
                                                crate::startup_trace::short_hash(&detail)
                                            ),
                                        );
                                        microphone_rtp_gate.store(false, Ordering::Release);
                                        self.microphone_enabled = false;
                                        microphone_unmute_pending_revision = None;
                                        if muted_speech_detector.clear() {
                                            self.set_local_muted_speaking(false, &updates);
                                        }
                                        self.set_local_participant_muted(true, &updates);
                                        if speaking_activity.clear(&local_participant_id) {
                                            self.set_participant_speaking(
                                                &local_participant_id,
                                                false,
                                                &updates,
                                            );
                                        }
                                        let _ = updates.send(MeetingCallUpdate {
                                            kind: "mediaState".into(),
                                            data: json!({
                                                "microphoneEnabled": false,
                                                "cameraEnabled": local_camera_enabled,
                                            }),
                                        });
                                        match self.microphone_state_request(false) {
                                            Ok((url, body, sequence)) => spawn_microphone_state_request(
                                                revision,
                                                false,
                                                sequence,
                                                self.auth.clone(),
                                                url,
                                                body,
                                                media_control_tx.clone(),
                                            ),
                                            Err(error) => {
                                                let _ = updates.send(MeetingCallUpdate {
                                                    kind: "issue".into(),
                                                    data: json!({"code":error.code,"detail":error.message}),
                                                });
                                            }
                                        }
                                        let _ = updates.send(MeetingCallUpdate {
                                            kind: "issue".into(),
                                            data: json!({"code":"meeting_microphone","detail":detail}),
                                        });
                                    }
                                }
                            }
                            MeetingMediaControlResult::MicrophoneState { revision, enabled, sequence, result } => {
                                if revision != microphone_revision {
                                    continue;
                                }
                                match result {
                                    Ok(response) => {
                                        let response_muted = meeting_protocol::participant_microphone_muted(&response)
                                            .map(|muted| if muted { "muted" } else { "unmuted" })
                                            .unwrap_or("unknown");
                                        crate::startup_trace::meeting_event(
                                            "meeting_microphone_state",
                                            crate::startup_trace::generation(),
                                            "meeting-call",
                                            &format!(
                                                "outcome=accepted sequence={sequence} requested_enabled={enabled} response_state={response_muted}",
                                            ),
                                        );
                                        crate::startup_trace::meeting_event(
                                            "meeting_media_stage",
                                            crate::startup_trace::generation(),
                                            "meeting-call",
                                            &format!("kind=microphone stage=teams_endpoint_state outcome=ok enabled={enabled}"),
                                        );
                                    }
                                    Err(error) => {
                                        crate::startup_trace::meeting_event(
                                            "meeting_media_stage",
                                            crate::startup_trace::generation(),
                                            "meeting-call",
                                            &format!(
                                                "kind=microphone stage=teams_endpoint_state outcome=error error_code={} detail_hash={}",
                                                error.code,
                                                crate::startup_trace::short_hash(&error.message)
                                            ),
                                        );
                                        if enabled {
                                            microphone_rtp_gate.store(false, Ordering::Release);
                                            self.microphone_enabled = false;
                                            self.set_local_participant_muted(true, &updates);
                                            if speaking_activity.clear(&local_participant_id) {
                                                self.set_participant_speaking(
                                                    &local_participant_id,
                                                    false,
                                                    &updates,
                                                );
                                            }
                                            let _ = updates.send(MeetingCallUpdate {
                                                kind: "mediaState".into(),
                                                data: json!({
                                                    "microphoneEnabled": false,
                                                    "cameraEnabled": local_camera_enabled,
                                                }),
                                            });
                                            // The timeout may have happened after Teams
                                            // applied the unmute. Reconcile with a newer,
                                            // explicit mute while keeping the local gate closed.
                                            if let Ok((url, body, sequence)) =
                                                self.microphone_state_request(false)
                                            {
                                                spawn_microphone_state_request(
                                                    revision,
                                                    false,
                                                    sequence,
                                                    self.auth.clone(),
                                                    url,
                                                    body,
                                                    media_control_tx.clone(),
                                                );
                                            }
                                        }
                                        let _ = updates.send(MeetingCallUpdate {
                                            kind: "issue".into(),
                                            data: json!({"code":error.code,"detail":error.message}),
                                        });
                                    }
                                }
                            }
                            MeetingMediaControlResult::MicrophoneWriteFailed { revision, detail } => {
                                if revision != microphone_revision || !self.microphone_enabled {
                                    continue;
                                }
                                microphone_rtp_gate.store(false, Ordering::Release);
                                self.microphone_enabled = false;
                                microphone_unmute_pending_revision = None;
                                if speaking_activity.clear(&local_participant_id) {
                                    self.set_participant_speaking(
                                        &local_participant_id,
                                        false,
                                        &updates,
                                    );
                                }
                                self.set_local_participant_muted(true, &updates);
                                let _ = updates.send(MeetingCallUpdate {
                                    kind: "mediaState".into(),
                                    data: json!({
                                        "microphoneEnabled": false,
                                        "cameraEnabled": local_camera_enabled,
                                    }),
                                });
                                if let Ok((url, body, sequence)) = self.microphone_state_request(false) {
                                    spawn_microphone_state_request(
                                        revision,
                                        false,
                                        sequence,
                                        self.auth.clone(),
                                        url,
                                        body,
                                        media_control_tx.clone(),
                                    );
                                }
                                let _ = updates.send(MeetingCallUpdate {
                                    kind: "issue".into(),
                                    data: json!({"code":"meeting_transport","detail":detail}),
                                });
                            }
                            MeetingMediaControlResult::CameraWriteFailed { generation, detail } => {
                                if generation != local_camera_generation
                                    || !local_camera_enabled
                                    || !self.camera_enabled
                                {
                                    continue;
                                }
                                camera_rtp_gate.store(false, Ordering::Release);
                                local_camera_rtp_enabled = false;
                                self.camera_enabled = false;
                                camera_capture_pending = None;
                                camera_revision = camera_revision.wrapping_add(1).max(1);
                                local_camera_generation = local_camera_generation.wrapping_add(1);
                                camera_rtp_generation.store(local_camera_generation, Ordering::Release);
                                if let Some(worker) = camera_worker.take() {
                                    spawn_camera_worker_stop(worker);
                                }
                                local_camera_enabled = false;
                                self.set_local_camera_enabled(false, &updates);
                                updates.remove_participant_video_frame(&local_participant_id);
                                let _ = updates.send(MeetingCallUpdate {
                                    kind: "mediaState".into(),
                                    data: json!({
                                        "microphoneEnabled": self.microphone_enabled,
                                        "cameraEnabled": false,
                                    }),
                                });
                                if rtc_connected
                                    && let Ok((url, body, mid, request_id)) =
                                        self.camera_direction_request(false)
                                {
                                    spawn_camera_direction_request(
                                        camera_revision,
                                        local_camera_generation,
                                        false,
                                        request_id,
                                        mid,
                                        self.auth.clone(),
                                        url,
                                        body,
                                        media_control_tx.clone(),
                                    );
                                }
                                crate::startup_trace::meeting_event(
                                    "meeting_media_failure",
                                    generation,
                                    "meeting-call",
                                    &format!(
                                        "kind=camera stage=video_track_write error_class={} detail_hash={}",
                                        meeting_media_error_class(&detail),
                                        crate::startup_trace::short_hash(&detail)
                                    ),
                                );
                                let _ = updates.send(MeetingCallUpdate {
                                    kind: "issue".into(),
                                    data: json!({"code":"meeting_transport","detail":detail}),
                                });
                            }
                            MeetingMediaControlResult::CameraCapture { revision, generation, result } => {
                                let is_current = revision == camera_revision
                                    && camera_capture_pending == Some((revision, generation))
                                    && generation == local_camera_generation
                                    && self.camera_enabled;
                                if !is_current {
                                    if let Ok(worker) = result {
                                        spawn_camera_worker_stop(worker);
                                    }
                                    continue;
                                }
                                camera_capture_pending = None;
                                match result {
                                    Ok(worker) => {
                                        crate::startup_trace::meeting_event(
                                            "meeting_media_stage",
                                            generation,
                                            "meeting-call",
                                            "kind=camera stage=local_capture outcome=ready publish=waiting_for_negotiation",
                                        );
                                        camera_worker = Some(worker);
                                        local_camera_enabled = true;
                                        local_camera_rtp_enabled = false;
                                        camera_rtp_generation.store(generation, Ordering::Release);
                                        camera_rtp_gate.store(false, Ordering::Release);
                                        self.set_local_camera_enabled(true, &updates);
                                        let _ = updates.send(MeetingCallUpdate {
                                            kind: "mediaState".into(),
                                            data: json!({
                                                "microphoneEnabled": self.microphone_enabled,
                                                "cameraEnabled": true,
                                            }),
                                        });
                                        match self.camera_direction_request(true) {
                                            Ok((url, body, mid, request_id)) => spawn_camera_direction_request(
                                                revision,
                                                generation,
                                                true,
                                                request_id,
                                                mid,
                                                self.auth.clone(),
                                                url,
                                                body,
                                                media_control_tx.clone(),
                                            ),
                                            Err(error) => {
                                                let _ = media_control_tx.send(MeetingMediaControlResult::CameraDirection {
                                                    revision,
                                                    generation,
                                                    enabled: true,
                                                    request_id: 0,
                                                    mid: String::new(),
                                                    result: Err(error),
                                                });
                                            }
                                        }
                                    }
                                    Err(detail) => {
                                        crate::startup_trace::meeting_event(
                                            "meeting_media_stage",
                                            generation,
                                            "meeting-call",
                                            &format!(
                                                "kind=camera stage=local_capture outcome=error error_class={} detail_hash={}",
                                                meeting_media_error_class(&detail),
                                                crate::startup_trace::short_hash(&detail)
                                            ),
                                        );
                                        self.camera_enabled = false;
                                        local_camera_enabled = false;
                                        local_camera_rtp_enabled = false;
                                        camera_rtp_gate.store(false, Ordering::Release);
                                        local_camera_generation = local_camera_generation.wrapping_add(1);
                                        camera_rtp_generation.store(local_camera_generation, Ordering::Release);
                                        self.set_local_camera_enabled(false, &updates);
                                        updates.remove_participant_video_frame(&local_participant_id);
                                        let _ = updates.send(MeetingCallUpdate {
                                            kind: "mediaState".into(),
                                            data: json!({
                                                "microphoneEnabled": self.microphone_enabled,
                                                "cameraEnabled": false,
                                            }),
                                        });
                                        let _ = updates.send(MeetingCallUpdate {
                                            kind: "issue".into(),
                                            data: json!({"code":"meeting_camera","detail":detail}),
                                        });
                                    }
                                }
                            }
                            MeetingMediaControlResult::CameraDirection {
                                revision,
                                generation,
                                enabled,
                                request_id,
                                mid,
                                result,
                            } => {
                                if revision != camera_revision
                                    || generation != local_camera_generation
                                    || (enabled && (!self.camera_enabled || !local_camera_enabled))
                                {
                                    continue;
                                }
                                match result {
                                    Ok(response) => {
                                        self.update_call_leg(&response);
                                        crate::startup_trace::meeting_event(
                                            "meeting_media_stage",
                                            generation,
                                            "meeting-call",
                                            &format!(
                                                "kind=camera stage=update_media_descriptions outcome=accepted enabled={enabled} request_id={request_id}",
                                            ),
                                        );
                                        if enabled {
                                            local_camera_rtp_enabled = true;
                                            camera_rtp_generation.store(generation, Ordering::Release);
                                            camera_rtp_gate.store(true, Ordering::Release);
                                            if let Some(url) = self.apply_channel_parameters.clone() {
                                                spawn_camera_send_capabilities(
                                                    self.auth.clone(),
                                                    url,
                                                    mid,
                                                    request_id,
                                                );
                                            }
                                        } else {
                                            local_camera_rtp_enabled = false;
                                            camera_rtp_gate.store(false, Ordering::Release);
                                        }
                                    }
                                    Err(error) => {
                                        crate::startup_trace::meeting_event(
                                            "meeting_media_stage",
                                            generation,
                                            "meeting-call",
                                            &format!(
                                                "kind=camera stage=update_media_descriptions outcome=error enabled={enabled} error_code={} detail_hash={}",
                                                error.code,
                                                crate::startup_trace::short_hash(&error.message)
                                            ),
                                        );
                                        if enabled {
                                            self.camera_enabled = false;
                                            local_camera_rtp_enabled = false;
                                            camera_rtp_gate.store(false, Ordering::Release);
                                            camera_capture_pending = None;
                                            local_camera_generation = local_camera_generation.wrapping_add(1);
                                            camera_rtp_generation.store(local_camera_generation, Ordering::Release);
                                            if let Some(worker) = camera_worker.take() {
                                                spawn_camera_worker_stop(worker);
                                            }
                                            local_camera_enabled = false;
                                            self.set_local_camera_enabled(false, &updates);
                                            updates.remove_participant_video_frame(&local_participant_id);
                                            let _ = updates.send(MeetingCallUpdate {
                                                kind: "mediaState".into(),
                                                data: json!({
                                                    "microphoneEnabled": self.microphone_enabled,
                                                    "cameraEnabled": false,
                                                }),
                                            });
                                            camera_revision = camera_revision.wrapping_add(1).max(1);
                                            if rtc_connected
                                                && let Ok((url, body, mid, request_id)) =
                                                    self.camera_direction_request(false)
                                            {
                                                spawn_camera_direction_request(
                                                    camera_revision,
                                                    local_camera_generation,
                                                    false,
                                                    request_id,
                                                    mid,
                                                    self.auth.clone(),
                                                    url,
                                                    body,
                                                    media_control_tx.clone(),
                                                );
                                            }
                                        }
                                        let _ = updates.send(MeetingCallUpdate {
                                            kind: "issue".into(),
                                            data: json!({"code":error.code,"detail":error.message}),
                                        });
                                    }
                                }
                            }
                        }
                    }
                },
                voice_event = async {
                    match voice_worker.as_mut() {
                        Some(worker) => worker.events.recv().await,
                        None => std::future::pending().await,
                    }
                } => {
                    match voice_event {
                        Some(VoiceIoEvent::Captured(packet)) => {
                            captured_audio_packets = captured_audio_packets.saturating_add(1);
                            microphone_capture_has_data = true;
                            if microphone_unmute_pending_revision == Some(microphone_revision) {
                                microphone_unmute_pending_revision = None;
                                self.activate_local_microphone(
                                    microphone_revision,
                                    local_camera_enabled,
                                    &microphone_rtp_gate,
                                    &microphone_rtp_revision,
                                    &updates,
                                    &mut muted_speech_detector,
                                    &media_control_tx,
                                );
                            }
                            let now = Instant::now();
                            let voice_detected = if self.microphone_enabled {
                                local_voice_activity_detected(
                                    self.microphone_enabled,
                                    packet.voice_detected,
                                    packet.microphone_rms,
                                )
                            } else {
                                captured_voice_activity_detected(
                                    packet.voice_detected,
                                    packet.microphone_rms,
                                )
                            };
                            if self.microphone_enabled {
                                muted_speech_detector.clear();
                                if let Some(is_speaking) = speaking_activity.observe(
                                    &local_participant_id,
                                    voice_detected,
                                    now,
                                ) {
                                    self.set_participant_speaking(
                                        &local_participant_id,
                                        is_speaking,
                                        &updates,
                                    );
                                }
                            } else {
                                let transition = muted_speech_detector.observe(voice_detected, now);
                                if transition == Some(true) || muted_speech_detector.warning_active {
                                    self.set_local_muted_speaking(true, &updates);
                                }
                            }
                            if self.microphone_enabled {
                                let sample = OutboundAudioSample {
                                    revision: microphone_revision,
                                    data: Bytes::from(packet.payload),
                                    timestamp: now,
                                    duration: Duration::from_millis(20),
                                };
                                if let Err(error) = audio_write_tx.try_send(sample) {
                                    if matches!(
                                        error,
                                        tokio::sync::mpsc::error::TrySendError::Closed(_)
                                    ) {
                                        microphone_rtp_gate.store(false, Ordering::Release);
                                        self.microphone_enabled = false;
                                        self.set_local_participant_muted(true, &updates);
                                        let _ = updates.send(MeetingCallUpdate {
                                            kind: "mediaState".into(),
                                            data: json!({
                                                "microphoneEnabled": false,
                                                "cameraEnabled": local_camera_enabled,
                                            }),
                                        });
                                        let _ = updates.send(MeetingCallUpdate {
                                            kind: "issue".into(),
                                            data: json!({"code":"meeting_transport","detail":"audio sender closed"}),
                                        });
                                    }
                                    // Full queues drop the newest sample instead
                                    // of making the call-control pump miss a mute.
                                }
                            }
                            if last_media_flow_report_at.elapsed() >= Duration::from_secs(5) {
                                let sent_audio_packets =
                                    sent_audio_packet_count.swap(0, Ordering::Relaxed);
                                let sent_camera_packets =
                                    sent_camera_packet_count.swap(0, Ordering::Relaxed);
                                crate::startup_trace::meeting_event(
                                    "meeting_media_flow",
                                    crate::startup_trace::generation(),
                                    "meeting-call",
                                    &format!(
                                        "kind=outbound stage=track_write audio_captured={} audio_sent={} microphone_enabled={} camera_sent={} camera_enabled={}",
                                        captured_audio_packets,
                                        sent_audio_packets,
                                        self.microphone_enabled,
                                        sent_camera_packets,
                                        local_camera_enabled,
                                    ),
                                );
                                captured_audio_packets = 0;
                                last_media_flow_report_at = StdInstant::now();
                            }
                        }
                        Some(VoiceIoEvent::CaptureIssue(error)) => {
                            microphone_capture_has_data = false;
                            microphone_unmute_pending_revision = None;
                            microphone_rtp_gate.store(false, Ordering::Release);
                            let was_enabled = self.microphone_enabled;
                            self.microphone_enabled = false;
                            if muted_speech_detector.clear() {
                                self.set_local_muted_speaking(false, &updates);
                            }
                            if speaking_activity.clear(&local_participant_id) {
                                self.set_participant_speaking(
                                    &local_participant_id,
                                    false,
                                    &updates,
                                );
                            }
                            self.set_local_participant_muted(true, &updates);
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "mediaState".into(),
                                data: json!({
                                    "microphoneEnabled": false,
                                    "cameraEnabled": local_camera_enabled,
                                }),
                            });
                            if was_enabled
                                && let Ok((url, body, sequence)) = self.microphone_state_request(false)
                            {
                                spawn_microphone_state_request(
                                    microphone_revision,
                                    false,
                                    sequence,
                                    self.auth.clone(),
                                    url,
                                    body,
                                    media_control_tx.clone(),
                                );
                            }
                            crate::startup_trace::meeting_event(
                                "meeting_media_failure",
                                crate::startup_trace::generation(),
                                "meeting-call",
                                &format!(
                                    "kind=microphone stage=capture_runtime error_class={} detail_hash={}",
                                    meeting_media_error_class(&error),
                                    crate::startup_trace::short_hash(&error)
                                ),
                            );
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "issue".into(),
                                data: json!({"code":"meeting_request","detail":error}),
                            });
                        }
                        Some(VoiceIoEvent::PlaybackIssue(error)) => {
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
                            if kind == LocalVideoKind::Camera {
                                if let Some(preview) = preview {
                                    updates.publish_participant_video_frame(
                                        &local_participant_id,
                                        preview,
                                        timestamp_ms,
                                    );
                                }
                                // Local preview can start as soon as capture is
                                // ready, but no camera RTP is written until the
                                // matching Teams media-description update wins.
                                if !local_camera_rtp_enabled {
                                    continue;
                                }
                                camera_write_tx.send_replace(Some(OutboundCameraSample {
                                    generation,
                                    data,
                                    timestamp: StdInstant::now(),
                                    duration,
                                }));
                                continue;
                            }
                            match self.screen_track
                                .write_sample(data, StdInstant::now(), duration)
                                .await
                            {
                                Ok(()) => {}
                                Err(error) => {
                                    let detail = error.to_string();
                                    crate::startup_trace::meeting_event(
                                        "meeting_media_failure",
                                        generation,
                                        "meeting-call",
                                        &format!(
                                            "kind={} stage=video_track_write error_class={} detail_hash={}",
                                            if kind == LocalVideoKind::Camera { "camera" } else { "screen" },
                                            meeting_media_error_class(&detail),
                                            crate::startup_trace::short_hash(&detail)
                                        ),
                                    );
                                    if kind == LocalVideoKind::Camera
                                        && generation == local_camera_generation
                                    {
                                        self.camera_enabled = false;
                                        local_camera_rtp_enabled = false;
                                        camera_capture_pending = None;
                                        camera_revision = camera_revision.wrapping_add(1).max(1);
                                        local_camera_generation =
                                            local_camera_generation.wrapping_add(1);
                                        if let Some(worker) = camera_worker.take() {
                                            spawn_camera_worker_stop(worker);
                                        }
                                        local_camera_enabled = false;
                                        self.set_local_camera_enabled(false, &updates);
                                        updates.remove_participant_video_frame(&local_participant_id);
                                        let _ = updates.send(MeetingCallUpdate {
                                            kind: "mediaState".into(),
                                            data: json!({
                                                "microphoneEnabled": self.microphone_enabled,
                                                "cameraEnabled": false,
                                            }),
                                        });
                                        if rtc_connected {
                                            match self.camera_direction_request(false) {
                                                Ok((url, body, mid, request_id)) => {
                                                    spawn_camera_direction_request(
                                                        camera_revision,
                                                        local_camera_generation,
                                                        false,
                                                        request_id,
                                                        mid,
                                                        self.auth.clone(),
                                                        url,
                                                        body,
                                                        media_control_tx.clone(),
                                                    );
                                                }
                                                Err(direction_error) => {
                                                    let _ = updates.send(MeetingCallUpdate {
                                                        kind: "issue".into(),
                                                        data: json!({"code":direction_error.code,"detail":direction_error.message}),
                                                    });
                                                }
                                            }
                                        }
                                    }
                                    let _ = updates.send(MeetingCallUpdate {
                                        kind: "issue".into(),
                                        data: json!({"code":"meeting_transport","detail":detail}),
                                    });
                                }
                            }
                        }
                        None => {}
                    }
                },
                video_failure = video_failures.recv() => {
                    if let Some(LocalVideoFailure { kind, generation, stage, detail }) = video_failure {
                        let generation_is_current = match kind {
                            LocalVideoKind::Camera => generation == local_camera_generation,
                            LocalVideoKind::Screen => generation == local_screen_generation,
                        };
                        if !generation_is_current {
                            continue;
                        }
                        crate::startup_trace::meeting_event(
                            "meeting_media_failure",
                            generation,
                            "meeting-call",
                            &format!(
                                "kind={} stage={} error_class={} detail={} detail_hash={}",
                                if kind == LocalVideoKind::Camera { "camera" } else { "screen" },
                                stage,
                                meeting_media_error_class(&detail),
                                meeting_media_trace_detail(&detail),
                                crate::startup_trace::short_hash(&detail)
                            ),
                        );
                        match kind {
                            LocalVideoKind::Camera => {
                                let was_published = local_camera_rtp_enabled;
                                camera_rtp_gate.store(false, Ordering::Release);
                                camera_revision = camera_revision.wrapping_add(1).max(1);
                                camera_capture_pending = None;
                                local_camera_generation = local_camera_generation.wrapping_add(1);
                                camera_rtp_generation.store(local_camera_generation, Ordering::Release);
                                local_camera_rtp_enabled = false;
                                if let Some(worker) = camera_worker.take() {
                                    spawn_camera_worker_stop(worker);
                                }
                                local_camera_enabled = false;
                                self.camera_enabled = false;
                                self.set_local_camera_enabled(false, &updates);
                                updates.remove_participant_video_frame(&local_participant_id);
                                let _ = updates.send(MeetingCallUpdate {
                                    kind: "mediaState".into(),
                                    data: json!({"microphoneEnabled":self.microphone_enabled,"cameraEnabled":false}),
                                });
                                if was_published
                                    && rtc_connected
                                    && let Ok((url, body, mid, request_id)) =
                                        self.camera_direction_request(false)
                                {
                                    spawn_camera_direction_request(
                                        camera_revision,
                                        local_camera_generation,
                                        false,
                                        request_id,
                                        mid,
                                        self.auth.clone(),
                                        url,
                                        body,
                                        media_control_tx.clone(),
                                    );
                                }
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
                                rtc_connected = true;
                            }
                            if matches!(state, ConnectionState::Connected | ConnectionState::Failed)
                                && stats_worker_available
                                && !stats_query_pending
                                && stats_request_tx.try_send(true).is_ok()
                            {
                                stats_query_pending = true;
                                last_transport_trace_at = StdInstant::now();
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
                            if state == ConnectionState::Connected
                                && self.camera_enabled
                                && !local_camera_enabled
                                && camera_capture_pending.is_none()
                            {
                                camera_revision = camera_revision.wrapping_add(1).max(1);
                                local_camera_generation = local_camera_generation.wrapping_add(1);
                                let revision = camera_revision;
                                let generation = local_camera_generation;
                                camera_capture_pending = Some((revision, generation));
                                spawn_camera_capture(
                                    revision,
                                    generation,
                                    self.camera_device_id.clone(),
                                    video_events_tx.clone(),
                                    video_failures_tx.clone(),
                                    media_effects.clone(),
                                    media_control_tx.clone(),
                                );
                            }
                            if state == ConnectionState::Failed {
                                return Err(AppError::new("meeting_transport", "A conexão de mídia WebRTC falhou."));
                            }
                            if terminal { break; }
                        }
                        crate::infrastructure::remote::meeting_rtc::Event::VideoAccessUnit {
                            track_id,
                            mid,
                            screen_share,
                            source_id: rtp_ssrc,
                            timestamp,
                            annex_b,
                        } => {
                            let is_screen = screen_share || screen_tracks.contains(&track_id);
                            if !is_screen {
                                let Some(source_id) = mid
                                    .as_deref()
                                    .and_then(|mid| video_slots.source_for_mid(mid))
                                else {
                                    continue;
                                };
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
                                            "source_hash={} rtp_hash={} mid={} mapped={} participant_hash={}",
                                            crate::startup_trace::short_hash(
                                                &source_id.to_string()
                                            ),
                                            crate::startup_trace::short_hash(
                                                &rtp_ssrc.to_string()
                                            ),
                                            mid.as_deref().unwrap_or("unknown"),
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
                            screen_track_sources.insert(track_id.clone(), rtp_ssrc);
                            if !screen_decoders.contains_key(&rtp_ssrc)
                                && screen_decoders.len() >= MAX_SCREEN_DECODERS
                            {
                                continue;
                            }
                            let worker = match screen_decoders.entry(rtp_ssrc) {
                                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                                std::collections::hash_map::Entry::Vacant(entry) => {
                                    let (sender, receiver) = sync_channel(SCREEN_DECODER_QUEUE_DEPTH);
                                    let parameter_sets = self.remote_h264_parameter_sets.clone();
                                    let worker_updates = updates.clone();
                                    let worker = match thread::Builder::new()
                                        .name(format!("teams-screen-decode-{rtp_ssrc}"))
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
                                    screen_decoders.remove(&rtp_ssrc);
                                }
                            }
                        }
                        crate::infrastructure::remote::meeting_rtc::Event::TrackOpened { track_id, codec, screen_share, mid } => {
                            if screen_share {
                                screen_tracks.insert(track_id.clone());
                            }
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "track".into(),
                                data: json!({"trackId":track_id,"codec":format!("{codec:?}"),"screenShareHint":screen_share,"mid":mid}),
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
                        crate::infrastructure::remote::meeting_rtc::Event::Media { track_id: _, packet } => {
                            let level = packet.audio_level;
                            if level.is_some() {
                                remote_audio_level_packets = remote_audio_level_packets.saturating_add(1);
                            }
                            if let Some(source) = audio_source_participants.get(&packet.source_id) {
                                remote_audio_source_hits = remote_audio_source_hits.saturating_add(1);
                                if level.is_some_and(|level| level.voice) {
                                    remote_audio_voice_bit_hits = remote_audio_voice_bit_hits.saturating_add(1);
                                }
                                let (voice_activity, used_level_fallback) = remote_voice_activity_from_level(
                                    source.microphone_muted,
                                    level,
                                );
                                if used_level_fallback {
                                    remote_audio_level_fallback_hits = remote_audio_level_fallback_hits.saturating_add(1);
                                }
                                if let Some(is_speaking) = speaking_activity.observe(
                                    &source.participant_id,
                                    voice_activity,
                                    Instant::now(),
                                ) {
                                    self.set_participant_speaking(
                                        &source.participant_id,
                                        is_speaking,
                                        &updates,
                                    );
                                }
                            } else {
                                remote_audio_source_misses = remote_audio_source_misses.saturating_add(1);
                            }
                            if let Some(worker) = voice_worker.as_ref() {
                                worker.play_opus(packet.payload.to_vec());
                            }
                        }
                        _ => {}
                    }
                },
                result = video_control_rx.recv() => {
                    let Some((request, succeeded)) = result else {
                        return Err(AppError::new(
                            "meeting_video_control",
                            "O canal de controle de vídeo foi encerrado.",
                        ));
                    };
                    if video_control_inflight.as_ref() == Some(&request) {
                        video_slots.finish(&request, succeeded);
                        video_control_inflight = None;
                    }
                }
                result = reaction_results_rx.recv() => {
                    if let Some(result) = result {
                        match result.result {
                            Ok(()) => {}
                            Err(error) => {
                                let _ = updates.send(MeetingCallUpdate {
                                    kind: "issue".into(),
                                    data: json!({"code": error.code}),
                                });
                            }
                        }
                    }
                }
                _ = speaking_expiry.tick() => {
                    let now = Instant::now();
                    for participant_id in speaking_activity.expire(now) {
                        self.set_participant_speaking(&participant_id, false, &updates);
                    }
                    if muted_speech_detector.expire(now) {
                        self.set_local_muted_speaking(false, &updates);
                    }
                    if last_remote_audio_report_at.elapsed() >= Duration::from_secs(5) {
                        crate::startup_trace::meeting_event(
                            "meeting_remote_audio_activity",
                            crate::startup_trace::generation(),
                            "meeting-call",
                            &format!(
                                "audio_level_extmap_id={:?} source_roster_hits={} source_roster_misses={} audio_level_packets={} voice_bit_hits={} level_fallback_hits={}",
                                self.audio_level_extension_id,
                                remote_audio_source_hits,
                                remote_audio_source_misses,
                                remote_audio_level_packets,
                                remote_audio_voice_bit_hits,
                                remote_audio_level_fallback_hits,
                            ),
                        );
                        remote_audio_source_hits = 0;
                        remote_audio_source_misses = 0;
                        remote_audio_level_packets = 0;
                        remote_audio_voice_bit_hits = 0;
                        remote_audio_level_fallback_hits = 0;
                        last_remote_audio_report_at = StdInstant::now();
                    }
                }
                _ = video_expiry.tick() => {
                    updates.expire_participant_video_frames(StdInstant::now());
                    if self.reaction_feed.prune(StdInstant::now()) {
                        self.publish_reactions(&updates);
                    }
                }
                stats_result = stats_result_rx.recv(), if stats_worker_available => {
                    if let Some((trace_transport, result)) = stats_result {
                        stats_query_pending = false;
                        if trace_transport {
                            last_transport_trace_at = StdInstant::now();
                        }
                        if let Ok(qualities) = result {
                            let mut participant_levels: HashMap<String, u8> = HashMap::new();
                            for quality in qualities.inbound {
                                let participant_id = if quality.kind.eq_ignore_ascii_case("video") {
                                    video_slots
                                        .source_for_mid(&quality.mid)
                                        .and_then(|source_id| video_source_participants.get(&source_id))
                                } else if quality.kind.eq_ignore_ascii_case("audio") {
                                    audio_source_participants
                                        .get(&quality.source_id)
                                        .map(|source| &source.participant_id)
                                } else {
                                    None
                                };
                                let Some(participant_id) = participant_id else {
                                    continue;
                                };
                                let Some(level) = network_quality_level(
                                    quality.jitter_ms,
                                    quality.packet_loss_percent,
                                ) else {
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
                    } else {
                        stats_worker_available = false;
                        stats_query_pending = false;
                    }
                }
                _ = network_quality_poll.tick() => {
                    let trace_transport = crate::startup_trace::meeting_enabled()
                        && last_transport_trace_at.elapsed() >= Duration::from_secs(5);
                    let request_started = stats_worker_available
                        && !stats_query_pending
                        && stats_request_tx.try_send(trace_transport).is_ok()
                    ;
                    if request_started {
                        stats_query_pending = true;
                    }
                    if trace_transport && request_started {
                        last_transport_trace_at = StdInstant::now();
                    }
                }
                callback = self.realtime.callbacks.recv() => {
                    let Some(callback) = callback else {
                        return Err(AppError::new("meeting_signaling_closed", "O canal de sinalização da chamada foi encerrado."));
                    };
                    let in_lobby = callback.body.pointer("/callAcceptance/callState").and_then(Value::as_str) == Some("inLobby");
                    self.handle_callback(callback, &updates, &media_control_tx).await?;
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
                        .filter(|source| source.microphone_muted != Some(true))
                        .map(|source| source.participant_id.clone())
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

        microphone_rtp_gate.store(false, Ordering::Release);
        microphone_rtp_revision.fetch_add(1, Ordering::AcqRel);
        audio_writer.abort();
        camera_rtp_gate.store(false, Ordering::Release);
        camera_rtp_generation.fetch_add(1, Ordering::AcqRel);
        camera_writer.abort();

        // Refuse late async completions once the event pump ends. A camera
        // worker produced after this point is stopped by its sender task;
        // also dispose of any capture result already queued for the pump.
        media_control_rx.close();
        while let Ok(result) = media_control_rx.try_recv() {
            if let MeetingMediaControlResult::CameraCapture {
                result: Ok(worker), ..
            } = result
            {
                spawn_camera_worker_stop(worker);
            }
        }

        let (outcome, error_code) = match &loop_result {
            Ok(()) => ("ok", "none"),
            Err(error) => ("error", error.code.as_str()),
        };
        crate::startup_trace::meeting_event(
            "meeting_call_loop_end",
            crate::startup_trace::generation(),
            "meeting-call",
            &format!(
                "outcome={outcome} error_code={error_code} remote_end={} camera_enabled={} microphone_enabled={}",
                self.ended, self.camera_enabled, self.microphone_enabled,
            ),
        );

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
        if local_camera_enabled {
            match self.set_camera_direction(false).await {
                Ok(()) => crate::startup_trace::meeting_event(
                    "meeting_media_stage",
                    crate::startup_trace::generation(),
                    "meeting-call",
                    "kind=camera stage=retire_publish outcome=accepted",
                ),
                Err(error) => crate::startup_trace::meeting_event(
                    "meeting_media_stage",
                    crate::startup_trace::generation(),
                    "meeting-call",
                    &format!(
                        "kind=camera stage=retire_publish outcome=error error_code={}",
                        error.code,
                    ),
                ),
            }
            self.camera_enabled = false;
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
        let leave_outcome = match self.close(true).await {
            Ok(outcome) => outcome,
            Err(call) => {
                // The bounded remote leave attempts failed. Keep the
                // signaling worker and meeting window available so the user
                // can retry and a late remote-end callback can reconcile it.
                let _ = updates.send(MeetingCallUpdate {
                    kind: "issue".into(),
                    data: json!({"code":"meeting_signaling"}),
                });
                let _ = updates.send(MeetingCallUpdate {
                    kind: "state".into(),
                    data: json!({"value":"failed"}),
                });
                call.wait_for_leave_confirmation(&mut commands, &updates)
                    .await
            }
        };
        let state = if leave_outcome == MeetingLeaveOutcome::RemoteEnded
            || (leave_outcome == MeetingLeaveOutcome::Confirmed && loop_result.is_ok())
        {
            "ended"
        } else {
            "failed"
        };
        if leave_outcome == MeetingLeaveOutcome::Unconfirmed {
            // The command sender was dropped while leave remained
            // unconfirmed; the app is shutting down, so release local state.
            crate::startup_trace::meeting_event(
                "meeting_leave_request",
                crate::startup_trace::generation(),
                "meeting-call",
                "outcome=unconfirmed_after_retries",
            );
        }
        let _ = updates.send(MeetingCallUpdate {
            kind: "state".into(),
            data: json!({"value":state}),
        });
        loop_result
    }

    async fn close(self, keep_available_on_failure: bool) -> Result<MeetingLeaveOutcome, Self> {
        let mut this = self;
        let client = TeamsSignalingClient::new(this.auth.clone());
        let remote_ended = this.ended;
        let mut leave_accepted = remote_ended;
        if !remote_ended {
            let body = json!({
                "participants":{"from":this.participant.wire()},
                "conversationTransactionEnd":{"reason":"noError","code":0,"phrase":"ConversationEndNoModalityConnected"},
                "callTransactionEnd":{"code":0,"subCode":0,"phrase":"CallEndReasonLocalUserInitiated","resultCategories":["Success"]},
            });
            if let Ok(url) = this.conversation.link("leave") {
                let url = url.to_owned();
                for attempt in 1..=2 {
                    let result =
                        timeout(END_CALL_TIMEOUT, client.post_json(&url, body.clone())).await;
                    match result {
                        Ok(Ok(_)) => {
                            leave_accepted = true;
                            crate::startup_trace::meeting_event(
                                "meeting_leave_request",
                                crate::startup_trace::generation(),
                                "meeting-call",
                                &format!("outcome=accepted attempt={attempt}"),
                            );
                            break;
                        }
                        Ok(Err(error)) => {
                            crate::startup_trace::meeting_event(
                                "meeting_leave_request",
                                crate::startup_trace::generation(),
                                "meeting-call",
                                &format!(
                                    "outcome=error attempt={attempt} error_code={} detail_hash={}",
                                    error.code,
                                    crate::startup_trace::short_hash(&error.message)
                                ),
                            );
                        }
                        Err(_) => {
                            crate::startup_trace::meeting_event(
                                "meeting_leave_request",
                                crate::startup_trace::generation(),
                                "meeting-call",
                                &format!("outcome=timeout attempt={attempt}"),
                            );
                        }
                    }
                    if attempt < 2 {
                        sleep(Duration::from_millis(300)).await;
                    }
                }
            } else {
                crate::startup_trace::meeting_event(
                    "meeting_leave_request",
                    crate::startup_trace::generation(),
                    "meeting-call",
                    "outcome=missing_leave_link",
                );
            }
        }
        if let Some(call_leg) = this.call_leg.clone() {
            let body = json!({
                "callEnd": {
                    "code": 0,
                    "subCode": 0,
                    "phrase": "CallEndReasonLocalUserInitiated",
                    "resultCategories": ["Success"],
                }
            });
            match timeout(END_CALL_TIMEOUT, client.delete_json(&call_leg, body)).await {
                Ok(Ok(_)) => {
                    this.call_leg = None;
                    crate::startup_trace::meeting_event(
                        "meeting_leave_request",
                        crate::startup_trace::generation(),
                        "meeting-call",
                        "outcome=call_leg_deleted",
                    );
                }
                Ok(Err(error)) => crate::startup_trace::meeting_event(
                    "meeting_leave_request",
                    crate::startup_trace::generation(),
                    "meeting-call",
                    &format!(
                        "outcome=call_leg_delete_error error_code={} detail_hash={}",
                        error.code,
                        crate::startup_trace::short_hash(&error.message),
                    ),
                ),
                Err(_) => crate::startup_trace::meeting_event(
                    "meeting_leave_request",
                    crate::startup_trace::generation(),
                    "meeting-call",
                    "outcome=call_leg_delete_timeout",
                ),
            }
        }

        let outcome = if remote_ended {
            MeetingLeaveOutcome::RemoteEnded
        } else if leave_accepted {
            MeetingLeaveOutcome::Confirmed
        } else {
            MeetingLeaveOutcome::Unconfirmed
        };
        if outcome == MeetingLeaveOutcome::Unconfirmed && keep_available_on_failure {
            this.close_peer().await;
            Err(this)
        } else {
            this.close_peer().await;
            this.realtime.close().await;
            Ok(outcome)
        }
    }

    async fn close_peer(&mut self) {
        if let Some(peer) = self.peer.take() {
            let _ = timeout(END_CALL_TIMEOUT, peer.close()).await;
        }
    }

    async fn wait_for_leave_confirmation(
        mut self,
        commands: &mut mpsc::UnboundedReceiver<MeetingCallCommand>,
        updates: &MeetingCallUpdateSender,
    ) -> MeetingLeaveOutcome {
        #[derive(Clone, Copy)]
        enum RetryEvent {
            Leave,
            RemoteEnd,
            CommandChannelClosed,
            CallbackChannelClosed,
            Ignore,
        }

        let mut callbacks_open = true;
        loop {
            let event = tokio::select! {
                command = commands.recv() => match command {
                    Some(MeetingCallCommand::Leave) => RetryEvent::Leave,
                    Some(_) => RetryEvent::Ignore,
                    None => RetryEvent::CommandChannelClosed,
                },
                callback = self.realtime.callbacks.recv(), if callbacks_open => match callback {
                    Some(callback) => {
                        let is_remote_end = callback_kind(&callback.path).is_some_and(|(scope, event)| {
                            (scope == "call" && event == "end")
                                || (scope == "conversation" && event == "conversationEnd")
                        });
                        if is_remote_end {
                            RetryEvent::RemoteEnd
                        } else {
                            RetryEvent::Ignore
                        }
                    }
                    None => RetryEvent::CallbackChannelClosed,
                },
            };

            match event {
                RetryEvent::Leave => {
                    let _ = updates.send(MeetingCallUpdate {
                        kind: "state".into(),
                        data: json!({"value":"leaving"}),
                    });
                    match self.close(true).await {
                        Ok(outcome) => return outcome,
                        Err(call) => self = call,
                    }
                    let _ = updates.send(MeetingCallUpdate {
                        kind: "issue".into(),
                        data: json!({"code":"meeting_signaling"}),
                    });
                    let _ = updates.send(MeetingCallUpdate {
                        kind: "state".into(),
                        data: json!({"value":"failed"}),
                    });
                }
                RetryEvent::RemoteEnd => {
                    self.ended = true;
                    return match self.close(true).await {
                        Ok(outcome) => outcome,
                        Err(_) => MeetingLeaveOutcome::Unconfirmed,
                    };
                }
                RetryEvent::CommandChannelClosed => {
                    return match self.close(false).await {
                        Ok(outcome) => outcome,
                        Err(_) => MeetingLeaveOutcome::Unconfirmed,
                    };
                }
                RetryEvent::CallbackChannelClosed => callbacks_open = false,
                RetryEvent::Ignore => {}
            }
        }
    }

    async fn handle_callback(
        &mut self,
        callback: MeetingCallback,
        updates: &MeetingCallUpdateSender,
        media_control_tx: &mpsc::UnboundedSender<MeetingMediaControlResult>,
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
                self.update_call_leg(acceptance);
                if !sdp.is_empty() {
                    self.apply_answer(sdp).await?;
                    let _ = updates.send(MeetingCallUpdate {
                        kind: "state".into(),
                        data: json!({"value":"connecting"}),
                    });
                }
                if let Some(acknowledgement) =
                    meeting_protocol::acceptance_acknowledgement_link(acceptance)
                {
                    let acknowledgement_body =
                        meeting_protocol::call_acceptance_acknowledgement_body(&self.callbacks);
                    let response = timeout(
                        END_CALL_TIMEOUT,
                        TeamsSignalingClient::new(self.auth.clone())
                            .post_json(&acknowledgement, acknowledgement_body),
                    )
                    .await
                    .map_err(|_| {
                        AppError::new(
                            "meeting_acceptance_ack",
                            "Teams não confirmou a resposta de mídia da reunião.",
                        )
                    })??;
                    self.update_call_leg(&response);
                    crate::startup_trace::meeting_event(
                        "meeting_call_acceptance_ack",
                        crate::startup_trace::generation(),
                        "meeting-call",
                        &format!(
                            "outcome=accepted update_media_link={} apply_channel_link={}",
                            self.update_media_descriptions.is_some(),
                            self.apply_channel_parameters.is_some(),
                        ),
                    );
                } else {
                    crate::startup_trace::meeting_event(
                        "meeting_call_acceptance_ack",
                        crate::startup_trace::generation(),
                        "meeting-call",
                        "outcome=missing_acknowledgement_link",
                    );
                }
                if self.conversation.links.contains_key("updateEndpointState") {
                    let enabled = self.microphone_enabled;
                    match self.microphone_state_request(enabled) {
                        Ok((url, body, sequence)) => spawn_microphone_state_request(
                            0,
                            enabled,
                            sequence,
                            self.auth.clone(),
                            url,
                            body,
                            media_control_tx.clone(),
                        ),
                        Err(error) => crate::startup_trace::meeting_event(
                            "meeting_microphone_state",
                            crate::startup_trace::generation(),
                            "meeting-call",
                            &format!(
                                "outcome=initial_sync_error error_code={} detail_hash={}",
                                error.code,
                                crate::startup_trace::short_hash(&error.message),
                            ),
                        ),
                    }
                }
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
                self.update_media_links(&callback.body);
                let callback_name = callback_kind(&callback.path)
                    .map(|(_, event)| event)
                    .unwrap_or("unknown");
                self.merge_roster(&callback.body, callback_name);
                if let Some(disabled) = meeting_protocol::reactions_disabled(&callback.body) {
                    self.reactions_disabled = disabled;
                }
                let _ = updates.send(MeetingCallUpdate {
                    kind: "roster".into(),
                    data: self.roster.clone(),
                });
            }
            ("conversation", "receiveMessage") => {
                let mut changed = false;
                for incoming in meeting_protocol::parse_incoming_reactions(&callback.body) {
                    let Some(participant_id) = self.resolve_reaction_participant(&incoming) else {
                        continue;
                    };
                    changed |= self.reaction_feed.push(
                        incoming.reaction_id,
                        participant_id,
                        incoming.kind,
                        incoming.skin_tone,
                        incoming.count,
                        StdInstant::now(),
                    );
                }
                if changed {
                    self.publish_reactions(updates);
                }
            }
            ("conversation", "sendMessageStatus") => {}
            ("call", "controlVideoStreaming") => {
                crate::startup_trace::meeting_event(
                    "meeting_video_control",
                    crate::startup_trace::generation(),
                    "meeting-call",
                    "outcome=received",
                );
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

    fn set_local_muted_speaking(&mut self, speaking: bool, updates: &MeetingCallUpdateSender) {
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
        if row
            .pointer("/audioActivity/speakingWhileMuted")
            .and_then(Value::as_bool)
            == Some(speaking)
        {
            return;
        }
        row["audioActivity"]["speakingWhileMuted"] = json!(speaking);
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

    fn merge_roster(&mut self, update: &Value, callback: &str) {
        let before = meeting_protocol::parse_roster_update(&self.roster)
            .map_or(0, |roster| roster.participants.len());
        let Some(summary) = merge_roster_value(
            &mut self.roster,
            update,
            &self.participant.mri,
            &mut self.participant_tombstones,
        ) else {
            trace_roster_merge(
                callback,
                "unsupported",
                "unknown",
                None,
                0,
                before,
                before,
                "ignored",
            );
            return;
        };
        trace_roster_merge(
            callback,
            summary.shape,
            summary.kind,
            summary.sequence,
            summary.incoming_count,
            before,
            summary.after,
            summary.outcome,
        );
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
        let microphone_may_be_open = if is_local {
            self.microphone_enabled
        } else {
            roster_participant_muted(&self.roster, participant_id) != Some(true)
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
        if speaking && !microphone_may_be_open {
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

    fn activate_local_microphone(
        &mut self,
        revision: u64,
        local_camera_enabled: bool,
        microphone_rtp_gate: &AtomicBool,
        microphone_rtp_revision: &AtomicU64,
        updates: &MeetingCallUpdateSender,
        muted_speech_detector: &mut MutedSpeechDetector,
        media_control_tx: &mpsc::UnboundedSender<MeetingMediaControlResult>,
    ) {
        microphone_rtp_revision.store(revision, Ordering::Release);
        microphone_rtp_gate.store(true, Ordering::Release);
        self.microphone_enabled = true;
        if muted_speech_detector.clear() {
            self.set_local_muted_speaking(false, updates);
        }
        self.set_local_participant_muted(false, updates);
        let _ = updates.send(MeetingCallUpdate {
            kind: "mediaState".into(),
            data: json!({
                "microphoneEnabled": true,
                "cameraEnabled": local_camera_enabled,
            }),
        });
        match self.microphone_state_request(true) {
            Ok((url, body, sequence)) => spawn_microphone_state_request(
                revision,
                true,
                sequence,
                self.auth.clone(),
                url,
                body,
                media_control_tx.clone(),
            ),
            Err(error) => {
                microphone_rtp_gate.store(false, Ordering::Release);
                self.microphone_enabled = false;
                self.set_local_participant_muted(true, updates);
                let _ = updates.send(MeetingCallUpdate {
                    kind: "mediaState".into(),
                    data: json!({
                        "microphoneEnabled": false,
                        "cameraEnabled": local_camera_enabled,
                    }),
                });
                let _ = updates.send(MeetingCallUpdate {
                    kind: "issue".into(),
                    data: json!({"code":error.code,"detail":error.message}),
                });
            }
        }
    }

    async fn set_microphone(&mut self, enabled: bool) -> Result<(), AppError> {
        let (url, body, sequence) = self.microphone_state_request(enabled)?;
        let response = TeamsSignalingClient::new(self.auth.clone())
            .post_json(&url, body)
            .await?;
        let response_muted = meeting_protocol::participant_microphone_muted(&response)
            .map(|muted| if muted { "muted" } else { "unmuted" })
            .unwrap_or("unknown");
        crate::startup_trace::meeting_event(
            "meeting_microphone_state",
            crate::startup_trace::generation(),
            "meeting-call",
            &format!(
                "outcome=accepted sequence={sequence} requested_enabled={enabled} response_state={response_muted}",
            ),
        );
        self.microphone_enabled = enabled;
        Ok(())
    }

    fn microphone_state_request(
        &mut self,
        enabled: bool,
    ) -> Result<(String, Value, u32), AppError> {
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
        let sequence = self.endpoint_state_sequence;
        let body = json!({
            "from": self.participant.wire(),
            "endpointState": {
                "endpointStateSequenceNumber": sequence,
                "state": {"isMuted": !enabled},
            },
        });
        Ok((url, body, sequence))
    }

    async fn apply_answer(&mut self, sdp: &str) -> Result<(), AppError> {
        crate::startup_trace::meeting_event(
            "meeting_rtc_sdp",
            crate::startup_trace::generation(),
            "meeting-call",
            &format!(
                "phase=teams_answer media_shape={}",
                meeting_sdp::media_shape_summary(sdp),
            ),
        );
        self.remote_h264_parameter_sets = h264_parameter_sets(sdp);
        let audio_level_extension_id = meeting_sdp::audio_level_extension_id(sdp);
        self.audio_level_extension_id = audio_level_extension_id;
        let Some(offer) = self.offer.as_ref() else {
            return Ok(());
        };
        let video_receive_plan = meeting_sdp::remote_video_slots_from_answer(sdp, offer)
            .map_err(|error| AppError::new("meeting_video_plan", error.to_string()))?;
        let answer = to_browser_answer(sdp, offer, &self.browser_offer)
            .map_err(|error| AppError::new("meeting_answer", error.to_string()))?;
        for (role, codec, track) in [
            (meeting_sdp::LineRole::MainAudio, "opus", &self.audio_track),
            (meeting_sdp::LineRole::MainVideo, "h264", &self.camera_track),
            (
                meeting_sdp::LineRole::ScreenShare,
                "h264",
                &self.screen_track,
            ),
        ] {
            if let Some(mid) = offer
                .lines
                .iter()
                .find(|line| line.role == role)
                .and_then(|line| line.browser_mids.first())
                && let Some(payload) = meeting_sdp::send_payload_type(&answer, mid, codec)
            {
                track.set_payload_type(payload);
                crate::startup_trace::meeting_event(
                    "meeting_rtp_payload",
                    crate::startup_trace::generation(),
                    "meeting-call",
                    &format!("mid={mid} codec={codec} payload={payload}"),
                );
            }
        }
        let peer = self.peer.as_mut().expect("live RTC peer");
        peer.set_audio_level_extension_id(audio_level_extension_id);
        peer.set_remote_answer(answer)
            .await
            .map_err(|error| AppError::new("meeting_answer", error.to_string()))?;
        self.video_receive_plan = video_receive_plan;
        self.offer = None;
        Ok(())
    }

    async fn set_camera_direction(&mut self, enabled: bool) -> Result<(), AppError> {
        let (url, body, mid, request_id) = self.camera_direction_request(enabled)?;
        let response = timeout(
            END_CALL_TIMEOUT,
            TeamsSignalingClient::new(self.auth.clone()).post_json(&url, body),
        )
        .await
        .map_err(|_| {
            AppError::new(
                "meeting_camera_negotiation",
                "O servidor de mídia não respondeu à alteração da câmera.",
            )
        })??;
        self.update_call_leg(&response);
        crate::startup_trace::meeting_event(
            "meeting_media_stage",
            crate::startup_trace::generation(),
            "meeting-call",
            &format!(
                "kind=camera stage=update_media_descriptions outcome=accepted enabled={enabled} request_id={request_id}",
            ),
        );

        if enabled && let Some(url) = self.apply_channel_parameters.clone() {
            spawn_camera_send_capabilities(self.auth.clone(), url, mid, request_id);
        }
        Ok(())
    }

    fn camera_direction_request(
        &mut self,
        enabled: bool,
    ) -> Result<(String, Value, String, u32), AppError> {
        let url = self.update_media_descriptions.clone().ok_or_else(|| {
            AppError::new(
                "meeting_camera_negotiation",
                "Teams não forneceu o controle de vídeo desta reunião.",
            )
        })?;
        let mid = self.main_video_mid.clone().ok_or_else(|| {
            AppError::new(
                "meeting_camera_negotiation",
                "A oferta de mídia não contém uma faixa de câmera.",
            )
        })?;
        self.media_description_request_id =
            self.media_description_request_id.wrapping_add(1).max(2);
        let mut description = json!({
            "mid": mid,
            "direction": if enabled { "sendrecv" } else { "recvonly" },
        });
        if enabled {
            description["label"] = json!("main-video");
        }
        let request_id = self.media_description_request_id;
        let body = json!({
            "UpdateMediaDescriptions": {
                "mediaDescriptions": {
                    "descriptions": [description],
                    "requestId": request_id,
                }
            }
        });
        Ok((url, body, mid, request_id))
    }

    fn update_media_links(&mut self, body: &Value) {
        self.conversation
            .links
            .extend(meeting_protocol::signaling_links_from(body));
        if let Some(url) = meeting_protocol::media_control_link(body) {
            self.apply_channel_parameters = Some(url);
        }
        if let Some(url) = meeting_protocol::update_media_descriptions_link(body) {
            self.update_media_descriptions = Some(url);
        }
    }

    fn update_call_leg(&mut self, body: &Value) {
        self.update_media_links(body);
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
}

struct RosterMergeSummary {
    shape: &'static str,
    kind: &'static str,
    sequence: Option<u64>,
    incoming_count: usize,
    after: usize,
    outcome: &'static str,
}

/// Apply a Teams roster snapshot or delta to an existing snapshot. Join
/// responses and subscription callbacks share this reducer so a Delta never
/// discards participants supplied by an earlier Full roster.
fn merge_roster_value(
    roster: &mut Value,
    update: &Value,
    local_participant_id: &str,
    tombstones: &mut HashMap<String, Option<u64>>,
) -> Option<RosterMergeSummary> {
    let parsed = meeting_protocol::parse_roster_update(update)?;
    let shape = parsed.shape;
    let kind = parsed.kind;
    let sequence = parsed.sequence_number.and_then(roster_sequence_number);
    let participant_counts = parsed.participant_counts.cloned();
    let incoming_count = parsed.participants.len();
    let participants = parsed.participants;

    let current_snapshot = meeting_protocol::parse_roster_update(roster);
    let current_sequence = current_snapshot
        .as_ref()
        .and_then(|roster| roster.sequence_number)
        .and_then(roster_sequence_number);
    let current_count = current_snapshot
        .as_ref()
        .map_or(0, |roster| roster.participants.len());
    if sequence
        .zip(current_sequence)
        .is_some_and(|(incoming, current)| incoming < current)
    {
        return Some(RosterMergeSummary {
            shape,
            kind,
            sequence,
            incoming_count,
            after: current_count,
            outcome: "stale_sequence",
        });
    }

    *roster = meeting_protocol::canonicalize_roster(roster);
    if !roster.get("participants").is_some_and(Value::is_object) {
        roster["participants"] = json!({});
    }

    let mut full_snapshot_ids = HashSet::new();
    if let Some(current) = roster["participants"].as_object_mut() {
        for (participant_id, participant) in participants {
            // Keep the original map key when Teams changes only the case of
            // an MRI, so deltas cannot create duplicate identities.
            let current_key = current
                .keys()
                .find(|id| id.eq_ignore_ascii_case(&participant_id))
                .cloned();
            let key = current_key
                .clone()
                .unwrap_or_else(|| participant_id.clone());
            let previous = current.get(&key).cloned();
            let incoming_version = participant["version"].as_u64();
            let current_version = previous
                .as_ref()
                .and_then(|value| value["version"].as_u64());
            let tombstone_key = participant_id.to_ascii_lowercase();
            // Ignore a stale terminal delta when a newer active row is already
            // present. Otherwise remove the participant and keep the newest
            // known row version so older deltas cannot restore it.
            if meeting_protocol::participant_has_left(participant) {
                if kind != "full"
                    && incoming_version
                        .zip(current_version)
                        .is_some_and(|(incoming, current)| incoming < current)
                {
                    continue;
                }
                current.remove(&key);
                let removed_version = match (incoming_version, current_version) {
                    (Some(incoming), Some(current)) => Some(incoming.max(current)),
                    (Some(incoming), None) => Some(incoming),
                    (None, Some(current)) => Some(current),
                    (None, None) => None,
                };
                record_roster_tombstone(tombstones, &tombstone_key, removed_version);
                continue;
            }
            if kind == "full" {
                // A full snapshot is authoritative for current membership and
                // may legitimately reintroduce a participant after reconnect.
                tombstones.remove(&tombstone_key);
            } else if let Some(tombstone_version) = tombstones.get(&tombstone_key) {
                let is_stale = match (*tombstone_version, incoming_version) {
                    (Some(removed_version), Some(incoming_version)) => {
                        incoming_version <= removed_version
                    }
                    // Without comparable row versions, wait for a full
                    // snapshot instead of reviving a participant from a delta.
                    (None, _) | (Some(_), None) => true,
                };
                if is_stale {
                    continue;
                }
                tombstones.remove(&tombstone_key);
            }
            let version_is_stale = current_key.is_some()
                && incoming_version
                    .zip(current_version)
                    .is_some_and(|(incoming, current)| incoming < current);
            if version_is_stale {
                if kind == "full" {
                    full_snapshot_ids.insert(key.to_ascii_lowercase());
                }
                continue;
            }

            if kind == "full" {
                full_snapshot_ids.insert(key.to_ascii_lowercase());
            }
            let previous = previous.unwrap_or_else(|| json!({}));
            let preserve_muted_speech = key.eq_ignore_ascii_case(local_participant_id)
                && previous
                    .pointer("/audioActivity/speakingWhileMuted")
                    .and_then(Value::as_bool)
                    == Some(true);
            let mut merged = merge_participant_roster_row(previous, participant.clone());
            if preserve_muted_speech {
                merged["audioActivity"]["speakingWhileMuted"] = json!(true);
            }
            current.insert(key, merged);
        }

        if kind == "full" {
            let departed = current
                .iter()
                .filter(|(id, _)| !full_snapshot_ids.contains(&id.to_ascii_lowercase()))
                .map(|(id, participant)| {
                    (
                        id.to_ascii_lowercase(),
                        participant.get("version").and_then(Value::as_u64),
                    )
                })
                .collect::<Vec<_>>();
            for (id, version) in departed {
                record_roster_tombstone(tombstones, &id, version);
            }
            current.retain(|id, _| full_snapshot_ids.contains(&id.to_ascii_lowercase()));
        }
    }
    if let Some(counts) = participant_counts {
        roster["participantCounts"] = counts;
    }
    if let Some(sequence) = sequence {
        roster["sequenceNumber"] = json!(sequence);
    }

    Some(RosterMergeSummary {
        shape,
        kind,
        sequence,
        incoming_count,
        after: roster["participants"]
            .as_object()
            .map_or(0, |participants| participants.len()),
        outcome: "applied",
    })
}

fn record_roster_tombstone(
    tombstones: &mut HashMap<String, Option<u64>>,
    participant_id: &str,
    version: Option<u64>,
) {
    tombstones
        .entry(participant_id.to_ascii_lowercase())
        .and_modify(|existing| {
            *existing = match (*existing, version) {
                (Some(previous), Some(incoming)) => Some(previous.max(incoming)),
                (Some(previous), None) | (None, Some(previous)) => Some(previous),
                (None, None) => None,
            };
        })
        .or_insert(version);
}

fn roster_sequence_number(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_str().and_then(|value| value.parse().ok()))
}

fn trace_roster_merge(
    callback: &str,
    shape: &str,
    kind: &str,
    sequence: Option<u64>,
    incoming_count: usize,
    before: usize,
    after: usize,
    outcome: &str,
) {
    let sequence = sequence.map_or_else(|| String::from("none"), |value| value.to_string());
    crate::startup_trace::meeting_event(
        "meeting_roster_update",
        crate::startup_trace::generation(),
        "meeting-call",
        &format!(
            "callback={callback} outcome={outcome} kind={kind} shape={shape} sequence={sequence} entries={incoming_count} participants_before={before} participants_after={after}"
        ),
    );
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

fn h264_stream_config_parameter_sets(config: &EncodedVideoStreamConfig) -> Bytes {
    let capacity = config
        .parameter_sets()
        .filter(|nal| {
            nal.first()
                .is_some_and(|header| matches!(header & 0x1f, 7 | 8))
        })
        .map(|nal| nal.len() + 4)
        .sum();
    let mut parameter_sets = bytes::BytesMut::with_capacity(capacity);
    for nal in config.parameter_sets().filter(|nal| {
        nal.first()
            .is_some_and(|header| matches!(header & 0x1f, 7 | 8))
    }) {
        parameter_sets.extend_from_slice(&[0, 0, 0, 1]);
        parameter_sets.extend_from_slice(nal);
    }
    parameter_sets.freeze()
}

fn annex_b_contains_nal_type(access_unit: &[u8], expected: u8) -> bool {
    let mut cursor = 0;
    while cursor + 3 < access_unit.len() {
        let prefix_len = if access_unit[cursor..].starts_with(&[0, 0, 0, 1]) {
            4
        } else if access_unit[cursor..].starts_with(&[0, 0, 1]) {
            3
        } else {
            cursor += 1;
            continue;
        };
        let header_index = cursor + prefix_len;
        if let Some(header) = access_unit.get(header_index)
            && header & 0x1f == expected
        {
            return true;
        }
        cursor = header_index.saturating_add(1);
    }
    false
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
                    // A meeting camera can deliver an initial access unit
                    // before its SPS/PPS. The decoder retries on the next
                    // frame; surfacing this as a meeting request failure
                    // creates a false red toast during normal startup.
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
#[derive(Default)]
struct RemoteVideoSlots {
    slots: Vec<RemoteVideoSlot>,
    revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RemoteVideoSlot {
    mid: String,
    stream_id: u32,
    desired_source: Option<u32>,
    applied_source: Option<u32>,
    failed_source: Option<Option<u32>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct VideoControlRequest {
    revision: u64,
    slot_index: usize,
    mid: String,
    stream_id: u32,
    source_id: Option<u32>,
}

impl RemoteVideoSlots {
    fn sync(&mut self, negotiated: &[(String, u32)]) {
        let unchanged = self.slots.len() == negotiated.len()
            && self
                .slots
                .iter()
                .zip(negotiated)
                .all(|(slot, (mid, stream_id))| slot.mid == *mid && slot.stream_id == *stream_id);
        if unchanged {
            return;
        }
        self.revision = self.revision.wrapping_add(1);
        self.slots = negotiated
            .iter()
            .map(|(mid, stream_id)| RemoteVideoSlot {
                mid: mid.clone(),
                stream_id: *stream_id,
                desired_source: None,
                applied_source: None,
                failed_source: None,
            })
            .collect();
    }

    fn reconcile(&mut self, active_sources: &[u32]) {
        for slot in &mut self.slots {
            if slot
                .desired_source
                .is_some_and(|source| !active_sources.contains(&source))
            {
                slot.desired_source = None;
                slot.failed_source = None;
            }
        }
        for source in active_sources {
            if self
                .slots
                .iter()
                .any(|slot| slot.desired_source == Some(*source))
            {
                continue;
            }
            if let Some(slot) = self
                .slots
                .iter_mut()
                .find(|slot| slot.desired_source.is_none())
            {
                slot.desired_source = Some(*source);
                slot.failed_source = None;
            }
        }
    }

    fn next_pending(&self) -> Option<VideoControlRequest> {
        self.slots
            .iter()
            .enumerate()
            .find(|(_, slot)| {
                slot.applied_source != slot.desired_source
                    && slot.failed_source.as_ref() != Some(&slot.desired_source)
            })
            .map(|(index, slot)| VideoControlRequest {
                revision: self.revision,
                slot_index: index,
                mid: slot.mid.clone(),
                stream_id: slot.stream_id,
                source_id: slot.desired_source,
            })
    }

    fn finish(&mut self, request: &VideoControlRequest, succeeded: bool) {
        if request.revision != self.revision {
            return;
        }
        let Some(slot) = self.slots.get_mut(request.slot_index) else {
            return;
        };
        if slot.mid != request.mid || slot.stream_id != request.stream_id {
            return;
        }
        if succeeded {
            slot.applied_source = request.source_id;
            slot.failed_source = None;
        } else {
            slot.failed_source = Some(request.source_id);
        }
    }

    fn source_for_mid(&self, mid: &str) -> Option<u32> {
        self.slots
            .iter()
            .find(|slot| slot.mid == mid)
            .and_then(|slot| slot.applied_source)
    }

    fn preferred_sources(&self) -> HashSet<u32> {
        self.slots
            .iter()
            .flat_map(|slot| [slot.applied_source, slot.desired_source])
            .flatten()
            .collect()
    }
}

fn video_source_request_body(
    mid: &str,
    stream_id: u32,
    source_id: Option<u32>,
    sequence: u32,
) -> Value {
    let control = json!({
        "controlVideoStreaming": {
            "sequenceNumber": sequence,
            "controlInfo": {
                "sourceId": source_id.map_or(-1, i64::from),
                "streamMsid": stream_id,
                "fmtParams": [{
                    "max-fs": 3600,
                    "max-mbps": 108000,
                    "max-fps": 3000,
                    "profile-level-id": "64001f",
                }],
            },
        },
    });
    json!({
        "applyChannelParameters": {
            "multiChannelParameter": {
                "mids": [mid],
                "mediaParameter": control.to_string(),
            },
        },
    })
}

fn video_send_capabilities_request(mid: &str, sequence: u32) -> Value {
    let capabilities = json!({
        "maxVideoSendCapabilities": {
            "caps": {
                "max-width": 1280,
                "max-height": 720,
                "max-fps": 30,
                "max-streams": 3,
                "max-layers": 2,
                "sequence-number": sequence,
            }
        }
    });
    json!({
        "applyChannelParameters": {
            "multiChannelParameter": {
                "mids": [mid],
                "mediaParameter": capabilities.to_string(),
            }
        }
    })
}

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
        for endpoint in meeting_protocol::participant_media_endpoints(participant) {
            for stream in meeting_protocol::endpoint_media_streams(endpoint) {
                if stream
                    .get("type")
                    .and_then(Value::as_str)
                    .is_none_or(|kind| !kind.eq_ignore_ascii_case("applicationsharing-video"))
                    || !meeting_protocol::media_stream_is_sending(stream)
                {
                    continue;
                }
                if let Some(source) = media_source_id(stream.get("sourceId")) {
                    sources.insert(source);
                }
            }
        }
    }
    sources
}

/// Maps each signaled audio source ID to its roster participant and that
/// endpoint's mute state. Inbound packet attribution happens before playback
/// mixing and requires the packet SSRC to identify this same audio source.
#[derive(Clone, Debug, PartialEq, Eq)]
struct AudioRosterSource {
    participant_id: String,
    microphone_muted: Option<bool>,
}

fn audio_sources_from_roster(roster: &Value) -> HashMap<u32, AudioRosterSource> {
    let participants = roster
        .get("participants")
        .or_else(|| roster.pointer("/roster/participants"))
        .and_then(Value::as_object);
    let mut sources = HashMap::new();
    let Some(participants) = participants else {
        return sources;
    };
    for (participant_id, participant) in participants {
        for endpoint in meeting_protocol::participant_media_endpoints(participant) {
            for stream in meeting_protocol::endpoint_media_streams(endpoint) {
                let audio_kind = stream
                    .get("type")
                    .and_then(Value::as_str)
                    .is_some_and(|kind| {
                        kind.eq_ignore_ascii_case("audio")
                            || kind.eq_ignore_ascii_case("audio-teleconferencing")
                    });
                if !audio_kind || !meeting_protocol::media_stream_is_sending(stream) {
                    continue;
                }
                if let Some(source_id) = media_source_id(stream.get("sourceId")) {
                    sources.insert(
                        source_id,
                        AudioRosterSource {
                            participant_id: participant_id.clone(),
                            microphone_muted: meeting_protocol::participant_audio_source_muted(
                                participant,
                                endpoint,
                                stream,
                            ),
                        },
                    );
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
        for endpoint in meeting_protocol::participant_media_endpoints(participant) {
            for stream in meeting_protocol::endpoint_media_streams(endpoint) {
                if stream
                    .get("type")
                    .and_then(Value::as_str)
                    .is_none_or(|kind| !kind.eq_ignore_ascii_case("video"))
                    || !meeting_protocol::media_stream_is_sending(stream)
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

fn remote_video_gallery_sources(
    sources: &HashMap<u32, String>,
    local_participant_id: &str,
    preferred_sources: &HashSet<u32>,
) -> Vec<(u32, String)> {
    let mut sources = sources
        .iter()
        .filter(|(_, participant_id)| !participant_id.eq_ignore_ascii_case(local_participant_id))
        .map(|(source_id, participant_id)| (*source_id, participant_id.clone()))
        .collect::<Vec<_>>();
    sources.sort_by(
        |(left_id, left_participant), (right_id, right_participant)| {
            left_participant.cmp(right_participant).then_with(|| {
                preferred_sources
                    .contains(right_id)
                    .cmp(&preferred_sources.contains(left_id))
                    .then_with(|| left_id.cmp(right_id))
            })
        },
    );
    let mut seen_participants = HashSet::new();
    sources.retain(|(_, participant_id)| seen_participants.insert(participant_id.clone()));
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
    muted != Some(true) && voice_detected == Some(true)
}

fn remote_voice_activity_from_level(
    muted: Option<bool>,
    audio_level: Option<crate::infrastructure::remote::meeting_rtc::RemoteAudioLevel>,
) -> (bool, bool) {
    let Some(audio_level) = audio_level else {
        return (false, false);
    };
    if remote_voice_activity_allowed(muted, Some(audio_level.voice)) {
        return (true, false);
    }
    if muted == Some(false) && audio_level.level <= REMOTE_SPEAKING_LEVEL_THRESHOLD {
        return (true, true);
    }
    (false, false)
}

fn local_voice_activity_detected(
    microphone_enabled: bool,
    voice_detected: Option<bool>,
    microphone_rms: Option<f32>,
) -> bool {
    microphone_enabled && captured_voice_activity_detected(voice_detected, microphone_rms)
}

fn captured_voice_activity_detected(
    voice_detected: Option<bool>,
    microphone_rms: Option<f32>,
) -> bool {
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
            direct_callee: None,
        }
    } else {
        return Err(AppError::new(
            "meeting_target",
            "O link não identifica um convite de reunião Teams válido.",
        ));
    };
    if let Some(data) = meeting_data
        && let Some(callee) = data.get("_directCallee").and_then(Value::as_str)
    {
        if callee != meeting_protocol::ECHO_TEST_BOT_MRI || target.thread_id.is_none() {
            return Err(AppError::new(
                "meeting_target",
                "O destino de chamada direta não é permitido.",
            ));
        }
        target.direct_callee = Some(callee.to_owned());
    }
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

    fn trace_call_leg_delete_failure(
        &self,
        attempt: u8,
        status: Option<u16>,
        started: StdInstant,
        outcome: &str,
    ) {
        let generation = self
            .trace
            .as_ref()
            .map_or_else(crate::startup_trace::generation, |(generation, _)| {
                *generation
            });
        crate::startup_trace::meeting_event(
            "meeting_signaling_http",
            generation,
            "meeting-call",
            &format!(
                "endpoint=meeting_call_leg attempt={attempt} status={} elapsed_us={} outcome={outcome}",
                status.map_or_else(|| "none".to_owned(), |status| status.to_string()),
                started.elapsed().as_micros()
            ),
        );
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

    async fn delete_json(&self, url: &str, body: Value) -> Result<Value, AppError> {
        let routed = routed_url(url)?;
        let request = self.request_sequence.fetch_add(1, Ordering::Relaxed);
        let mut token = self
            .auth
            .access_token(IC3_RESOURCE, IC3_SCOPE)
            .await
            .map_err(|error| AppError::new("meeting_signaling_auth", error.message))?;
        let mut auth_retry_used = false;
        let mut transient_retry_used = false;
        let mut attempt = 0_u8;
        loop {
            let started = StdInstant::now();
            let response = self
                .http
                .delete(&routed)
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
                .await;
            let response = match response {
                Ok(response) => response,
                Err(error) => {
                    let error_class = if error.is_timeout() {
                        "transport_timeout"
                    } else if error.is_connect() {
                        "transport_connect"
                    } else {
                        "transport_error"
                    };
                    self.trace_call_leg_delete_failure(
                        attempt,
                        None,
                        started,
                        if transient_retry_used {
                            error_class
                        } else {
                            match error_class {
                                "transport_timeout" => "transport_timeout_retry",
                                "transport_connect" => "transport_connect_retry",
                                _ => "transport_retry",
                            }
                        },
                    );
                    if !transient_retry_used {
                        transient_retry_used = true;
                        attempt = attempt.saturating_add(1);
                        continue;
                    }
                    return Err(AppError::new("meeting_signaling", error.to_string()));
                }
            };
            let status = response.status();
            if status.as_u16() == 401 && !auth_retry_used {
                self.trace_http_request(
                    request,
                    "meeting_call_leg",
                    attempt,
                    Some(status.as_u16()),
                    started,
                    "refresh_token",
                );
                token = self
                    .auth
                    .refresh_access_token(IC3_RESOURCE, IC3_SCOPE)
                    .await
                    .map_err(|error| AppError::new("meeting_signaling_auth", error.message))?;
                auth_retry_used = true;
                attempt = attempt.saturating_add(1);
                continue;
            }
            if status.is_server_error() && !transient_retry_used {
                self.trace_call_leg_delete_failure(
                    attempt,
                    Some(status.as_u16()),
                    started,
                    "server_error_retry",
                );
                transient_retry_used = true;
                attempt = attempt.saturating_add(1);
                continue;
            }
            let text = match response.text().await {
                Ok(text) => text,
                Err(error) => {
                    self.trace_call_leg_delete_failure(
                        attempt,
                        Some(status.as_u16()),
                        started,
                        "response_body_error",
                    );
                    return Err(AppError::new("meeting_signaling", error.to_string()));
                }
            };
            if !status.is_success() {
                self.trace_call_leg_delete_failure(
                    attempt,
                    Some(status.as_u16()),
                    started,
                    if status.is_server_error() {
                        "server_error"
                    } else {
                        "http_error"
                    },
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
                    "meeting_call_leg",
                    attempt,
                    Some(status.as_u16()),
                    started,
                    "ok_empty_body",
                );
                return Ok(Value::Null);
            }
            return serde_json::from_str(&text).map_err(|error| {
                self.trace_call_leg_delete_failure(
                    attempt,
                    Some(status.as_u16()),
                    started,
                    "invalid_json",
                );
                AppError::new(
                    "meeting_signaling_response",
                    format!("Resposta Teams inválida: {error}"),
                )
            });
        }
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
    fn only_the_official_echo_bot_can_use_a_direct_thread_call() {
        let thread = "19:thread-guid@thread.v2";
        let join_url = meeting_protocol::echo_test_bot_join_url(thread).unwrap();
        let valid = json!({"_directCallee": meeting_protocol::ECHO_TEST_BOT_MRI});
        let target = resolve_target(Some(&valid), &join_url).unwrap();
        assert_eq!(target.thread_id.as_deref(), Some(thread));
        assert_eq!(
            target.direct_callee.as_deref(),
            Some(meeting_protocol::ECHO_TEST_BOT_MRI)
        );

        let arbitrary = json!({"_directCallee": "8:orgid:any-user"});
        assert!(resolve_target(Some(&arbitrary), &join_url).is_err());
        assert!(resolve_target(Some(&valid), "https://teams.microsoft.com/").is_err());
    }

    #[test]
    fn remote_video_slots_route_roster_sources_through_negotiated_mids() {
        let mut slots = RemoteVideoSlots::default();
        slots.sync(&[("2".into(), 42), ("3".into(), 43)]);
        slots.reconcile(&[501, 502]);

        assert_eq!(slots.source_for_mid("2"), None);
        assert_eq!(slots.source_for_mid("3"), None);
        let first_request = slots.next_pending().expect("first video request");
        assert_eq!(first_request.mid, "2");
        assert_eq!(first_request.stream_id, 42);
        assert_eq!(first_request.source_id, Some(501));
        slots.finish(&first_request, true);
        let second_request = slots.next_pending().expect("second video request");
        assert_eq!(second_request.mid, "3");
        assert_eq!(second_request.source_id, Some(502));
        slots.finish(&second_request, true);
        assert_eq!(slots.source_for_mid("2"), Some(501));
        assert_eq!(slots.source_for_mid("3"), Some(502));

        slots.reconcile(&[502, 503]);
        assert_eq!(slots.source_for_mid("2"), Some(501));
        assert_eq!(slots.source_for_mid("3"), Some(502));
        let third_request = slots.next_pending().expect("replacement video request");
        assert_eq!(third_request.mid, "2");
        assert_eq!(third_request.source_id, Some(503));
        slots.finish(&third_request, true);
        assert_eq!(slots.source_for_mid("2"), Some(503));
    }

    #[test]
    fn stale_video_control_result_cannot_mutate_a_renegotiated_slot() {
        let mut slots = RemoteVideoSlots::default();
        slots.sync(&[("2".into(), 42)]);
        slots.reconcile(&[501]);
        let stale_request = slots.next_pending().expect("initial video request");

        slots.sync(&[("4".into(), 44)]);
        slots.reconcile(&[502]);
        slots.finish(&stale_request, true);

        assert_eq!(slots.source_for_mid("4"), None);
        let current_request = slots.next_pending().expect("current video request");
        assert_eq!(current_request.mid, "4");
        assert_eq!(current_request.stream_id, 44);
        assert_eq!(current_request.source_id, Some(502));
        slots.finish(&current_request, true);
        assert_eq!(slots.source_for_mid("4"), Some(502));
    }

    #[test]
    fn video_source_request_uses_source_id_and_negotiated_stream_msid() {
        let request = video_source_request_body("2", 42, Some(501), 7);
        assert_eq!(
            request["applyChannelParameters"]["multiChannelParameter"]["mids"],
            json!(["2"])
        );
        let media_parameter =
            request["applyChannelParameters"]["multiChannelParameter"]["mediaParameter"]
                .as_str()
                .expect("serialized media parameter");
        let control: Value = serde_json::from_str(media_parameter).unwrap();
        assert_eq!(control["controlVideoStreaming"]["sequenceNumber"], 7);
        assert_eq!(
            control["controlVideoStreaming"]["controlInfo"]["sourceId"],
            501
        );
        assert_eq!(
            control["controlVideoStreaming"]["controlInfo"]["streamMsid"],
            42
        );
    }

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
    fn speaking_requires_no_explicit_mute_and_positive_voice_activity() {
        assert!(!remote_voice_activity_allowed(Some(true), Some(true)));
        assert!(remote_voice_activity_allowed(None, Some(true)));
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
                .map(|source| source.participant_id.as_str()),
            Some("participant-a")
        );
        assert_eq!(
            audio_sources_from_roster(&roster)
                .get(&201)
                .map(|source| source.participant_id.as_str()),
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
    fn audio_source_mute_and_video_sources_follow_each_roster_endpoint() {
        let roster = json!({"participants": {
            "multi-device": {"endpoints": [
                {"endpointState": {"state": {"isMuted": true}}, "call": {"mediaStreams": [
                    {"type": "audio", "direction": "sendonly", "sourceId": "301"},
                    {"type": "video", "direction": "sendonly", "sourceId": "401"}
                ]}},
                {"endpointState": {"state": {"isMuted": false}}, "call": {"mediaStreams": [
                    {"type": "audio", "direction": "sendrecv", "sourceId": 302},
                    {"type": "video", "direction": "sendrecv", "sourceId": 402}
                ]}}
            ]},
            "root-streams": {"isMuted": false, "mediaStreams": [
                {"type": "audio", "direction": "sendonly", "sourceId": 501},
                {"type": "video", "direction": "sendonly", "sourceId": 601}
            ]}
        }});

        let audio_sources = audio_sources_from_roster(&roster);
        assert_eq!(audio_sources[&301].microphone_muted, Some(true));
        assert_eq!(audio_sources[&302].microphone_muted, Some(false));
        assert_eq!(audio_sources[&501].microphone_muted, Some(false));
        assert_eq!(audio_sources[&301].participant_id, "multi-device");
        assert_eq!(audio_sources[&302].participant_id, "multi-device");

        let video_sources = video_sources_from_roster(&roster);
        assert_eq!(
            video_sources.get(&401).map(String::as_str),
            Some("multi-device")
        );
        assert_eq!(
            video_sources.get(&402).map(String::as_str),
            Some("multi-device")
        );
        assert_eq!(
            video_sources.get(&601).map(String::as_str),
            Some("root-streams")
        );

        let speakers = audio_sources
            .values()
            .filter(|source| source.microphone_muted == Some(false))
            .map(|source| source.participant_id.as_str())
            .collect::<HashSet<_>>();
        assert_eq!(speakers, HashSet::from(["multi-device", "root-streams"]));
    }

    #[test]
    fn gallery_uses_one_stable_video_source_per_participant_identity() {
        let sources = HashMap::from([
            (502, "participant-a".to_owned()),
            (501, "participant-a".to_owned()),
            (601, "participant-b".to_owned()),
            (701, "local-participant".to_owned()),
        ]);

        assert_eq!(
            remote_video_gallery_sources(&sources, "local-participant", &HashSet::new(),),
            vec![
                (501, "participant-a".to_owned()),
                (601, "participant-b".to_owned()),
            ]
        );
        assert_eq!(
            remote_video_gallery_sources(&sources, "local-participant", &HashSet::from([502]),),
            vec![
                (502, "participant-a".to_owned()),
                (601, "participant-b".to_owned()),
            ]
        );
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

    #[test]
    fn reaction_feed_deduplicates_echo_and_keeps_local_reaction_after_ack() {
        let now = StdInstant::now();
        let mut feed = MeetingReactionFeed::default();
        feed.reserve_id("reaction-1");
        assert!(!feed.push(
            Some("reaction-1".into()),
            "local-id".into(),
            MeetingReactionKind::Like,
            None,
            1,
            now,
        ));
        feed.forget_id("reaction-1");
        assert!(feed.push(
            Some("reaction-1".into()),
            "local-id".into(),
            MeetingReactionKind::Like,
            None,
            1,
            now,
        ));
        assert_eq!(feed.snapshot().len(), 1);
        assert!(!feed.push(
            Some("reaction-1".into()),
            "local-id".into(),
            MeetingReactionKind::Like,
            None,
            1,
            now,
        ));
    }

    #[test]
    fn reaction_feed_bounds_active_items_and_expires_them() {
        let now = StdInstant::now();
        let mut feed = MeetingReactionFeed::default();
        for index in 0..(MAX_LIVE_REACTIONS + 3) {
            assert!(feed.push(
                Some(format!("reaction-{index}")),
                "remote-id".into(),
                MeetingReactionKind::Heart,
                None,
                1,
                now,
            ));
        }
        assert_eq!(feed.snapshot().len(), MAX_LIVE_REACTIONS);
        assert!(feed.prune(now + LIVE_REACTION_TTL));
        assert!(feed.snapshot().is_empty());
    }
}
