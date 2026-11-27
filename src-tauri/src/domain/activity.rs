use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MentionKind {
    Personal,
    Channel,
    Team,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Mention {
    pub activity_id: String,
    pub message_id: String,
    pub kind: MentionKind,
    pub thread_id: String,
    pub source_message_id: Option<String>,
    pub sender_name: String,
    pub preview: String,
    pub thread_topic: Option<String>,
    pub timestamp_ms: i64,
    pub is_read: bool,
}
