use super::message::MessageReaction;
use serde::{Deserialize, Serialize};

pub fn channel_history_key(team_id: &str, channel_id: &str) -> String {
    format!("channel:{team_id}:{channel_id}")
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Team {
    pub id: String,
    pub display_name: String,
    pub description: Option<String>,
    pub is_archived: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamsCatalog {
    pub items: Vec<Team>,
    pub truncated: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamSettings {
    pub allow_create_update_channels: bool,
    pub allow_create_private_channels: bool,
    pub allow_delete_channels: bool,
    pub allow_user_edit_messages: bool,
    pub allow_user_delete_messages: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamMember {
    pub membership_id: String,
    pub user_id: Option<String>,
    pub display_name: String,
    pub email: Option<String>,
    pub roles: Vec<String>,
    pub is_indirect: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamMemberPage {
    pub items: Vec<TeamMember>,
    pub next_cursor: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamTag {
    pub id: String,
    pub display_name: String,
    pub description: Option<String>,
    pub member_count: Option<usize>,
    pub tag_type: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamTagMember {
    pub id: String,
    pub user_id: String,
    pub display_name: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamTagCollection {
    pub items: Vec<TeamTag>,
    pub truncated: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamTagMemberPage {
    pub items: Vec<TeamTagMember>,
    pub next_cursor: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedChannelTeam {
    pub id: String,
    pub display_name: Option<String>,
    pub tenant_id: Option<String>,
    pub is_host_team: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedChannelTeamPage {
    pub items: Vec<SharedChannelTeam>,
    pub next_cursor: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedChannelAllowedMember {
    pub membership_id: String,
    pub user_id: Option<String>,
    pub display_name: Option<String>,
    pub email: Option<String>,
    pub tenant_id: Option<String>,
    pub roles: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedChannelAllowedMemberPage {
    pub items: Vec<SharedChannelAllowedMember>,
    pub next_cursor: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelMention {
    pub start: usize,
    pub length: usize,
    #[serde(default)]
    pub kind: ChannelMentionKind,
    pub user_id: String,
    pub display_name: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChannelMentionKind {
    #[default]
    User,
    Team,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamChannel {
    pub id: String,
    pub team_id: String,
    pub display_name: String,
    pub description: Option<String>,
    pub membership_type: String,
    pub is_archived: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamChannelPage {
    pub items: Vec<TeamChannel>,
    pub next_cursor: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamChannelGroup {
    pub team: Team,
    pub channels: Vec<TeamChannel>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Organization {
    pub id: String,
    pub name: String,
    pub guest: bool,
    pub user_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamChannelTab {
    pub id: String,
    pub display_name: String,
    pub app_name: Option<String>,
    pub web_url: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelFile {
    pub id: String,
    pub name: String,
    pub web_url: Option<String>,
    pub size: u64,
    pub last_modified_at: Option<String>,
    pub is_folder: bool,
    pub child_count: Option<u64>,
    pub mime_type: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelNotifications {
    pub level: String,
    pub include_replies: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelFilesPage {
    pub drive_id: String,
    pub folder_id: String,
    pub folder_name: String,
    pub items: Vec<ChannelFile>,
    pub next_cursor: Option<String>,
    #[serde(default)]
    pub notification_settings: Option<ChannelNotifications>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelMessageAttachment {
    pub id: String,
    pub name: String,
    pub web_url: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelMessage {
    pub id: String,
    pub team_id: String,
    pub channel_id: String,
    #[serde(default)]
    pub subject: Option<String>,
    pub sender_id: Option<String>,
    pub sender_name: String,
    pub body: String,
    pub created_at: String,
    pub is_mine: bool,
    pub delivery_state: String,
    #[serde(default)]
    pub is_important: bool,
    #[serde(default)]
    pub is_urgent: bool,
    #[serde(default)]
    pub reactions: Vec<MessageReaction>,
    #[serde(default)]
    pub attachments: Vec<ChannelMessageAttachment>,
    #[serde(default)]
    pub content: crate::domain::message_content::MessageContent,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelMessagePage {
    pub items: Vec<ChannelMessage>,
    pub has_more_older: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelReply {
    pub id: String,
    pub team_id: String,
    pub channel_id: String,
    pub parent_message_id: String,
    pub sender_id: Option<String>,
    pub sender_name: String,
    pub body: String,
    pub created_at: String,
    pub is_mine: bool,
    pub delivery_state: String,
    #[serde(default)]
    pub is_important: bool,
    #[serde(default)]
    pub is_urgent: bool,
    #[serde(default)]
    pub reactions: Vec<MessageReaction>,
    #[serde(default)]
    pub content: crate::domain::message_content::MessageContent,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelReplyPage {
    pub items: Vec<ChannelReply>,
    pub has_more_older: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelPostThread {
    pub post: ChannelMessage,
    #[serde(default)]
    pub reply_count: usize,
    pub replies: Vec<ChannelReply>,
}
