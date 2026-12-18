use serde::Serialize;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GraphSearchPage<T> {
    pub items: Vec<T>,
    pub next_offset: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GraphPersonSearchResult {
    pub id: String,
    pub display_name: String,
    pub user_principal_name: String,
    pub email: String,
    pub job_title: String,
    pub department: String,
    pub company_name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GraphFileSearchResult {
    pub id: String,
    pub file_name: String,
    pub web_url: String,
    pub mime_type: String,
    pub owner: String,
    pub modified_at: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommanderSuggestions {
    pub people: Vec<CommanderPersonSuggestion>,
    pub suggestions: Vec<CommanderSuggestion>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommanderPersonSuggestion {
    pub reference_id: String,
    pub user_id: String,
    pub address: String,
    pub display_name: String,
    pub subtitle: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CommanderSuggestionKind {
    #[default]
    Chat,
    File,
    Message,
    Channel,
    Team,
    Event,
    Text,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommanderSuggestion {
    pub kind: CommanderSuggestionKind,
    pub reference_id: String,
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub trailing: String,
    pub url: String,
    pub chat_id: String,
    pub message_id: String,
}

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
