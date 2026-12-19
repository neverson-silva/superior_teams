//! Presentation-safe incoming call state. Signaling URLs and SDP never cross
//! this boundary into a notification view.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum IncomingCallKind {
    #[default]
    Direct,
    GroupInvitation,
    MeetingInvitation,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum IncomingCallPhase {
    #[default]
    Ringing,
    Accepting,
    Declining,
    Cancelled,
    AnsweredElsewhere,
    Declined,
    Expired,
    Failed,
}

impl IncomingCallPhase {
    pub fn is_terminal(self) -> bool {
        !matches!(self, Self::Ringing | Self::Accepting | Self::Declining)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct IncomingCallSnapshot {
    pub call_id: String,
    pub generation: u64,
    pub caller_name: String,
    pub caller_id: String,
    pub subject: String,
    pub kind: IncomingCallKind,
    pub has_video_offer: bool,
    pub thread_id: Option<String>,
    pub phase: IncomingCallPhase,
    pub received_at_ms: u64,
    pub error_code: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IncomingCallAction {
    AcceptAudio,
    AcceptVideo,
    Decline,
    Dismiss,
}
