//! Meeting call lifecycle and interaction orchestration.
use super::*;

enum CallLoopAction {
    Handled,
    ContinueLoop,
    LeaveLoop,
}

struct CallMediaContext<'a> {
    camera_capture_pending: &'a mut Option<(u64, u64)>,
    camera_revision: &'a mut u64,
    camera_rtp_gate: &'a Arc<AtomicBool>,
    camera_rtp_generation: &'a Arc<AtomicU64>,
    camera_send_waiting_for_idr: &'a mut bool,
    camera_worker: &'a mut Option<LocalVideoWorker>,
    last_camera_keyframe_request_at: &'a mut Option<StdInstant>,
    local_camera_enabled: &'a mut bool,
    local_camera_generation: &'a mut u64,
    local_camera_rtp_enabled: &'a mut bool,
    local_participant_id: &'a String,
    media_control_tx: &'a mpsc::UnboundedSender<MeetingMediaControlResult>,
    microphone_capture_has_data: bool,
    microphone_revision: u64,
    microphone_rtp_gate: &'a Arc<AtomicBool>,
    microphone_rtp_revision: &'a Arc<AtomicU64>,
    microphone_unmute_pending_revision: &'a mut Option<u64>,
    muted_speech_detector: &'a mut MutedSpeechDetector,
    rtc_connected: bool,
    speaking_activity: &'a mut SpeakingActivityTracker,
}

struct CallCommandContext<'a> {
    camera_capture_pending: &'a mut Option<(u64, u64)>,
    camera_revision: &'a mut u64,
    camera_rtp_gate: &'a Arc<AtomicBool>,
    camera_rtp_generation: &'a Arc<AtomicU64>,
    camera_worker: &'a mut Option<LocalVideoWorker>,
    focused_video_participant: &'a mut Option<String>,
    hand_request_generation: &'a mut u64,
    hand_request_pending: &'a mut bool,
    hand_results_tx: &'a mpsc::Sender<HandActionResult>,
    local_camera_enabled: &'a mut bool,
    local_camera_generation: &'a mut u64,
    local_camera_rtp_enabled: &'a mut bool,
    local_participant_id: &'a String,
    local_screen_active: &'a mut bool,
    local_screen_generation: &'a mut u64,
    media_control_tx: &'a mpsc::UnboundedSender<MeetingMediaControlResult>,
    microphone_revision: &'a mut u64,
    microphone_rtp_gate: &'a Arc<AtomicBool>,
    microphone_rtp_revision: &'a Arc<AtomicU64>,
    microphone_unmute_pending_revision: &'a mut Option<u64>,
    muted_speech_detector: &'a mut MutedSpeechDetector,
    reaction_results_tx: &'a mpsc::Sender<ReactionSendResult>,
    recorder_results_tx: &'a mpsc::UnboundedSender<RecorderTaskResult>,
    rtc_connected: bool,
    screen_decoders: &'a HashMap<u32, ScreenDecoderWorker>,
    screen_worker: &'a mut Option<LocalVideoWorker>,
    speaking_activity: &'a mut SpeakingActivityTracker,
    video_events_tx: &'a mpsc::Sender<LocalVideoEvent>,
    video_failures_tx: &'a mpsc::UnboundedSender<LocalVideoFailure>,
    voice_worker: &'a mut Option<VoiceIoWorker>,
}

mod callbacks;
mod command_dispatch;
mod join;
mod lifecycle;
mod media_results;
mod media_state;
mod participants;
mod reactions;
mod recording;
mod roster;
mod runtime;
