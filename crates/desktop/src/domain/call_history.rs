use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CallDirection {
    Incoming,
    Outgoing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CallOutcome {
    Accepted,
    Missed,
    Declined,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CallHistoryEntry {
    pub id: String,
    pub started_at: String,
    pub duration_seconds: Option<i64>,
    pub direction: CallDirection,
    pub outcome: CallOutcome,
    pub is_meeting: bool,
    pub peer_id: Option<String>,
    pub peer_name: Option<String>,
    pub thread_id: Option<String>,
}
