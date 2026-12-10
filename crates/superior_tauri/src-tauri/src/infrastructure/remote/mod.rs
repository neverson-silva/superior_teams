pub mod activity_feed;
pub mod call_log;
pub mod chat_sections;
pub mod graph;
pub mod meeting_signaling;
pub mod teams_realtime;

pub const CHAT_SERVICE_ROOT: &str =
    "https://teams.cloud.microsoft/api/chatsvc/emea/v1/users/ME/conversations";
pub const CHAT_SERVICE_SCOPE: &str = "Teams.AccessAsUser.All";
pub const CHAT_SERVICE_RESOURCE: &str = "https://ic3.teams.office.com";
