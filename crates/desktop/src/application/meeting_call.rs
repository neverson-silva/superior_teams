//! Teams call-session orchestration for the native desktop application.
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
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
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
    VoicePlayback, video_preview_pixels,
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
    domain::meeting::{
        LiveMeetingReaction, MeetingMediaStatus, MeetingReactionKind, MeetingRecordingCommand,
        RecordingKind, RecordingStopScope,
    },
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
// Bound the compressed queue to the app handoff deadline at the observed 30 FPS
// receive rate: ceil(150 ms * 30 FPS) = 5 access units. This absorbs short
// delivery bursts while the worker catches up; stale units still expire below.
// Profiling observed compressed access-unit bursts of 8 at a single receive
// instant. Absorb one measured burst without dropping H.264 reference frames;
// REMOTE_VIDEO_APP_DEADLINE below still rejects stale work before decode.
const REMOTE_VIDEO_DECODER_QUEUE_DEPTH: usize = 8;
const MAX_SCREEN_DECODERS: usize = 4;
const MAX_CAMERA_DECODERS: usize = 8;
#[cfg(target_os = "linux")]
const REMOTE_VIDEO_FRAME_TIMEOUT: Duration = Duration::from_secs(4);
#[cfg(not(target_os = "linux"))]
const REMOTE_VIDEO_FRAME_TIMEOUT: Duration = Duration::from_secs(2);
// The RTC jitter buffer already contributes 150 ms. Give the local event and
// decoder handoffs one frame-burst window, then recover from IDR instead of
// rendering reference-dependent video outside the interactive deadline.
#[cfg(target_os = "linux")]
const REMOTE_VIDEO_APP_DEADLINE: Duration = Duration::from_millis(600);
#[cfg(not(target_os = "linux"))]
const REMOTE_VIDEO_APP_DEADLINE: Duration = Duration::from_millis(150);
// On Linux, software H.264 encode (especially with video effects enabled) can
// exceed 150 ms per frame; keep the tighter deadline on other platforms.
#[cfg(target_os = "linux")]
const OUTBOUND_CAMERA_DEADLINE: Duration = Duration::from_millis(1_500);
#[cfg(not(target_os = "linux"))]
const OUTBOUND_CAMERA_DEADLINE: Duration = Duration::from_millis(150);
const PARTICIPANT_PREVIEW_INTERVAL: Duration = Duration::from_millis(66);
const NETWORK_QUALITY_POLL_INTERVAL: Duration = Duration::from_secs(2);
const SPEAKING_ATTACK_PACKETS: u8 = 4;
const SPEAKING_RELEASE: Duration = Duration::from_millis(450);
// RFC 6464 levels are inverse: 0 is loudest and 127 is silence. Keep this
// fallback conservative; the V bit remains the preferred voice signal.
const REMOTE_SPEAKING_LEVEL_THRESHOLD: u8 = 60;
const MUTED_SPEECH_WARNING_RELEASE: Duration = Duration::from_millis(1_800);
const LOCAL_SPEAKING_RMS_THRESHOLD: f32 = 0.025;
const MEETING_AEC_DEFAULT_STREAM_DELAY_MS: u16 = 50;

struct ScreenDecoderWorker {
    sender: SyncSender<ScreenAccessUnit>,
    thread: thread::JoinHandle<()>,
    queued: Arc<AtomicUsize>,
}

struct ScreenAccessUnit {
    annex_b: Bytes,
    rtp_timestamp: u32,
    received_at: StdInstant,
    #[cfg(feature = "dev-profiling")]
    peer_event_queue_wait: Duration,
    #[cfg(feature = "dev-profiling")]
    peer_event_queue_depth: usize,
    frame_sequence: u64,
    damage_generation: u64,
    recovery: Arc<AtomicBool>,
    recovery_notify: Arc<tokio::sync::Notify>,
    source_id: u32,
    queued_at: StdInstant,
    queued: Arc<AtomicUsize>,
}

struct RemoteVideoIngressWindow {
    started_at: StdInstant,
    access_units: u64,
    bytes: u64,
    queue_drops: u64,
    queue_high_water: usize,
    near_instant_access_units: u64,
    current_access_unit_burst: u64,
    max_access_unit_burst: u64,
    last_received_at: Option<StdInstant>,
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
    keyframe: bool,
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
    force_keyframe: Arc<AtomicBool>,
    max_bitrate_bps: Arc<AtomicU64>,
    max_fs: Arc<AtomicU32>,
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
        captured_at: StdInstant,
        keyframe: bool,
    },
}

#[cfg(feature = "dev-profiling")]
#[derive(Default)]
pub(crate) struct VideoLatencySamples {
    samples_us: Vec<u64>,
}

#[cfg(feature = "dev-profiling")]
impl VideoLatencySamples {
    const MAX_SAMPLES: usize = 512;

    pub(crate) fn record(&mut self, elapsed: Duration) {
        if self.samples_us.len() < Self::MAX_SAMPLES {
            self.samples_us
                .push(elapsed.as_micros().min(u128::from(u64::MAX)) as u64);
        }
    }

    pub(crate) fn summary(&mut self) -> String {
        if self.samples_us.is_empty() {
            return String::from("n=0");
        }
        self.samples_us.sort_unstable();
        let percentile = |percent: usize| {
            let index = (self.samples_us.len() - 1) * percent / 100;
            self.samples_us[index]
        };
        let summary = format!(
            "n={} p50_us={} p95_us={} p99_us={} max_us={}",
            self.samples_us.len(),
            percentile(50),
            percentile(95),
            percentile(99),
            self.samples_us[self.samples_us.len() - 1],
        );
        self.samples_us.clear();
        summary
    }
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

#[derive(Debug)]
pub enum MeetingCallCommand {
    Leave,
    EndForAll(oneshot::Sender<Result<(), AppError>>),
    AdmitParticipant(String, oneshot::Sender<Result<(), AppError>>),
    AdmitAll(oneshot::Sender<Result<(), AppError>>),
    DenyParticipant(String, oneshot::Sender<Result<(), AppError>>),
    RemoveParticipant(String, oneshot::Sender<Result<(), AppError>>),
    MuteParticipant(String, oneshot::Sender<Result<(), AppError>>),
    MuteAll(oneshot::Sender<Result<(), AppError>>),
    LowerAllHands(oneshot::Sender<Result<(), AppError>>),
    LowerParticipantHand(String, oneshot::Sender<Result<(), AppError>>),
    SpotlightParticipant {
        participant_id: String,
        enabled: bool,
        reply: oneshot::Sender<Result<(), AppError>>,
    },
    SetParticipantRole {
        participant_id: String,
        role: crate::domain::meeting::MeetingParticipantRole,
        reply: oneshot::Sender<Result<(), AppError>>,
    },
    SetMeetingLock(bool, oneshot::Sender<Result<(), AppError>>),
    SetParticipantRestriction {
        participant_id: String,
        media: crate::domain::meeting::MeetingParticipantMedia,
        restricted: bool,
        reply: oneshot::Sender<Result<(), AppError>>,
    },
    GetMeetingOptions(oneshot::Sender<Result<crate::domain::meeting::MeetingOptions, AppError>>),
    SaveMeetingOptions {
        options: crate::domain::meeting::MeetingOptions,
        reply: oneshot::Sender<Result<crate::domain::meeting::MeetingOptions, AppError>>,
    },
    SetCaptions(bool),
    SetCaptionLanguage(String),
    SetRecording(MeetingRecordingCommand),
    ConsentToRecording(oneshot::Sender<Result<(), AppError>>),
    InviteParticipants(
        Vec<crate::domain::user::DirectoryPerson>,
        oneshot::Sender<Result<(), AppError>>,
    ),
    SetMicrophone(bool),
    SetCamera(bool),
    SetVideoFocus(Option<String>),
    SendReaction(MeetingReactionKind, Option<u8>),
    SetHand(bool, Option<u8>),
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

struct ReactionSendResult {
    result: Result<(), AppError>,
}

struct HandActionResult {
    generation: u64,
    raised: bool,
    result: Result<Value, AppError>,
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

#[derive(Debug, Clone)]
pub struct MeetingCallUpdate {
    pub kind: String,
    pub data: Value,
}

/// Latest native-engine preview frame. Its pixels stay outside the UI element
/// tree until a presentation worker wraps them in a desktop image.
#[derive(Debug, Clone)]
pub struct MeetingVideoFrame {
    pub preview: VideoPreviewFrameData,
    pub timestamp_ms: u64,
    pub(crate) received_at: StdInstant,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MeetingLeaveOutcome {
    Confirmed,
    RemoteEnded,
    Unconfirmed,
}

enum RecorderTaskResult {
    AddBot(Result<u16, AppError>),
    BotJoinTimeout,
    CaptionCommand {
        enabled: bool,
        result: Result<u16, AppError>,
    },
    RecordingCommand {
        command: MeetingRecordingCommand,
        result: Result<u16, AppError>,
    },
    CaptionLanguage(Result<u16, AppError>),
    Consent {
        result: Result<u16, AppError>,
        reply: oneshot::Sender<Result<(), AppError>>,
    },
}

pub struct MeetingCall {
    auth: AuthService,
    authz_cache: crate::infrastructure::remote::teams::AuthzRegionCache,
    realtime: MeetingRealtime,
    participant: MeetingParticipant,
    callbacks: CallbackLinks,
    conversation: Conversation,
    target: MeetingTarget,
    roster: Value,
    media_status: MeetingMediaStatus,
    captions_wanted: bool,
    captions_command_sent: bool,
    captions_command_pending: bool,
    captions_stop_requested: bool,
    captions_language: String,
    recording_command: Option<MeetingRecordingCommand>,
    recording_command_pending: bool,
    recording_command_sent: bool,
    recorder_bot_add_pending: bool,
    recorder_bot_add_requested: bool,
    caption_sequence: u64,
    started_at: StdInstant,
    participant_tombstones: HashMap<String, Option<u64>>,
    reaction_feed: MeetingReactionFeed,
    published_state_sequence: u32,
    own_hand_state_id: Option<String>,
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
    camera_keyframe_requested: Arc<AtomicBool>,
    camera_max_bitrate_bps: Arc<AtomicU64>,
    camera_max_fs: Arc<AtomicU32>,
    endpoint_state_sequence: u32,
    ended: bool,
    end_for_all_requested: bool,
}

fn participant_display_name(roster: &Value, participant_id: &str) -> Option<String> {
    let participants = roster
        .get("participants")
        .or_else(|| roster.pointer("/roster/participants"))?
        .as_object()?;
    participants.iter().find_map(|(id, row)| {
        let details = row
            .get("details")
            .or_else(|| row.get("user"))
            .unwrap_or(row);
        let matches = [
            id.as_str(),
            row.get("id").and_then(Value::as_str).unwrap_or_default(),
            row.get("userId")
                .and_then(Value::as_str)
                .unwrap_or_default(),
            details
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default(),
            details
                .get("userId")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        ]
        .into_iter()
        .any(|candidate| candidate.eq_ignore_ascii_case(participant_id));
        matches
            .then(|| {
                details
                    .get("displayName")
                    .or_else(|| details.get("name"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned)
            })
            .flatten()
    })
}

fn normalized_call_identity(value: &str) -> String {
    value
        .trim()
        .strip_prefix("8:orgid:")
        .or_else(|| value.trim().strip_prefix("orgid:"))
        .unwrap_or(value.trim())
        .to_ascii_lowercase()
}

#[path = "meeting_call/local_video.rs"]
mod local_video;
pub use local_video::discover_screen_share_sources;
pub(crate) use local_video::resolve_screen_share_source;
use local_video::*;
#[path = "meeting_call/audio_io.rs"]
mod audio_io;
#[path = "meeting_call/media_tasks.rs"]
mod media_tasks;
#[path = "meeting_call/reaction_feed.rs"]
mod reaction_feed;
use media_tasks::*;
#[path = "meeting_call/updates.rs"]
mod updates;
pub use updates::meeting_call_update_channel;
pub(crate) use updates::video_preview_frame_data;
#[path = "meeting_call/prejoin.rs"]
mod prejoin;
pub use prejoin::load_prejoin_roster_with_hub;
#[path = "meeting_call/call/mod.rs"]
mod call;
#[path = "meeting_call/roster.rs"]
mod roster;
use roster::*;
#[path = "meeting_call/remote_video.rs"]
mod remote_video;
use remote_video::*;
#[path = "meeting_call/network_quality.rs"]
mod network_quality;
use network_quality::*;
#[path = "meeting_call/signaling.rs"]
mod signaling;
use signaling::*;
pub(crate) use signaling::{GraphIdentity, identity_from_profile_json, load_identity};
#[cfg(test)]
#[path = "meeting_call/participant_experience_tests.rs"]
mod participant_experience_tests;
