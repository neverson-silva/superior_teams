use serde::Serialize;

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalSearchBootstrap {
    pub people: Vec<GlobalSearchPerson>,
    pub recent_searches: Vec<String>,
    pub recent_conversations: Vec<GlobalSearchConversationResult>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalSearchPerson {
    pub id: String,
    pub display_name: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalSearchMessageResult {
    pub message_id: String,
    pub chat_id: String,
    pub chat_title: String,
    pub chat_type: String,
    pub summary: String,
    pub sender_name: String,
    pub created_at: String,
    pub is_mine: bool,
    pub has_files: bool,
    pub has_images: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalSearchConversationResult {
    pub id: String,
    pub title: String,
    pub chat_type: String,
    pub preview: String,
    pub last_message_at: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalSearchCalendarResult {
    pub id: String,
    pub title: String,
    pub starts_at: String,
    pub ends_at: String,
    pub all_day: bool,
    pub location: Option<String>,
}
