//! Startup catalog and visible-chat hydration using the Microsoft Graph
//! fallback endpoints referenced by the Tauri `GraphClient`.

use std::{
    collections::{HashMap, HashSet},
    io::Read,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use chrono::{DateTime, SecondsFormat, Utc};
use models::*;
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use crate::{
    application::message_remote::{
        MessageRemote, RemoteChatPage, RemoteFuture, RemoteMessagePage, RemoteUser,
    },
    auth::{AuthError, AuthService},
    domain::{
        calendar::{CalendarEvent, CalendarRange},
        chat_section::{ChatSection, SectionChange, SectionKind},
        meeting::InstantMeeting,
        message::{
            ChatMember, ChatMessageSearchPage, ChatMessageSearchResult, ChatUnreadState,
            Conversation, ConversationParticipant, Message, MessageReaction, ReactionPerson,
            same_user,
        },
        message_content::{
            ImageSource, MAX_MESSAGE_IMAGE_BYTES, MessageBlock, MessageContent, OutgoingBlock,
            OutgoingMention,
        },
        teams::{ChannelMessage, ChannelPostThread, ChannelReply, TeamChannelGroup},
        user::CurrentUserProfile,
    },
    errors::AppError,
    infrastructure::local::database::Database,
    infrastructure::remote::message_content::{
        format_message_preview_body, graph_hosted_image_reference, is_custom_emoji_image_url,
        is_teams_asyncgw_card_image_url, is_teams_asyncgw_urlp_image_url, is_teams_cdn_image_url,
        parse_message_content, parse_message_text, plain_text_with_inline_emoji,
    },
};

const GRAPH_ROOT: &str = "https://graph.microsoft.com/v1.0";
const TEAMS_MT_ROOT: &str = "https://teams.cloud.microsoft/api/mt/emea/v2.1";
const TEAMS_SPACES_RESOURCE: &str = "https://api.spaces.skype.com";
const TEAMS_SPACES_SCOPE: &str = "user_impersonation";
const CHAT_SERVICE_ROOT: &str =
    "https://teams.cloud.microsoft/api/chatsvc/emea/v1/users/ME/conversations";
const CHAT_SERVICE_ORIGIN: &str = "https://teams.cloud.microsoft";
const CHAT_SERVICE_RESOURCE: &str = "https://ic3.teams.office.com";
const CHAT_SERVICE_SCOPE: &str = "Teams.AccessAsUser.All";
const CHAT_SERVICE_PROFILE_URL: &str = "https://teams.cloud.microsoft/api/mt/emea/beta/users/fetchShortProfile?isMailAddress=false&enableGuest=true&includeIBBarredUsers=true&skypeTeamsInfo=true&includeBots=true";
const CHAT_SECTIONS_RESOURCE: &str = "https://chatsvcagg.teams.microsoft.com";
const CHAT_SECTIONS_SCOPE: &str = "user_impersonation";
const CHAT_SECTIONS_URL: &str = "https://teams.cloud.microsoft/api/csa/emea/api/v1/teams/users/me/conversationFolders?supportsAdditionalSystemGeneratedFolders=true&supportsSliceItems=true";
const CHAT_LIST_CURSOR_PREFIX: &str = "chatsvc-chat:next:";
const CHAT_MESSAGE_CURSOR_PREFIX: &str = "chatsvc-message:next:";
const CHAT_PAGE_SIZE: usize = 50;
const CHAT_SERVICE_MAX_THROTTLE_RETRIES: usize = 3;
const CHAT_SERVICE_DEFAULT_RETRY: std::time::Duration = std::time::Duration::from_secs(2);
const CHAT_SERVICE_MAX_RETRY: std::time::Duration = std::time::Duration::from_secs(30);
const PROFILE_PHOTO_SCOPE: &str = "User.ReadBasic.All";
const PROFILE_PHOTO_LIMIT: usize = 1_400_000;
const MAX_UNREAD_CHAT_PAGES: usize = 10;
const MEET_NOW_PATH: &str = "beta/me/calendarEvents/privateMeeting/schedulingService/create";
const MEET_NOW_CLIENT_VERSION: &str = "1415/26091712213";
const MEET_NOW_DEFAULT_MIDDLE_TIER: &str = "https://teams.cloud.microsoft/api/mt/emea";
const TEAMS_MEDIA_AUTHZ_URL: &str = "https://teams.microsoft.com/api/authsvc/v1.0/authz";
const TEAMS_MEDIA_AUTHZ_SCOPE: &str = "authorization.readwrite";
const MESSAGE_IMAGE_MAX_BYTES: usize = 8 * 1024 * 1024;
const CHAT_FILE_CHUNK_BYTES: usize = 327_680 * 4;
const MAX_CHAT_FILE_BYTES: u64 = 250 * 1024 * 1024;
const CHAT_FILES_FOLDER: &str = "Microsoft Teams Chat Files";
static CHAT_AVATAR_DOWNLOADS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
static CHAT_PROFILE_PHOTO_REQUESTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(6);
static MESSAGE_IMAGE_DOWNLOADS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(3);

#[derive(Clone, Default)]
pub struct TeamsMediaTokenCache {
    token: Arc<tokio::sync::Mutex<Option<CachedTeamsMediaToken>>>,
}

impl TeamsMediaTokenCache {
    pub async fn clear(&self) {
        *self.token.lock().await = None;
    }
}

#[derive(Clone)]
struct CachedTeamsMediaToken {
    value: String,
    expires_at: Instant,
}

#[derive(Clone)]
pub struct StartupData {
    auth: AuthService,
    http: reqwest::Client,
    media_http: reqwest::Client,
    media_token_cache: TeamsMediaTokenCache,
    authz_cache: AuthzRegionCache,
}

pub struct StartupBootstrap {
    pub database: Database,
    pub profile: CurrentUserProfile,
    pub conversations: Vec<Conversation>,
    pub local_catalog_count: usize,
    pub hidden_chat_ids: HashSet<String>,
    pub chat_sections: Vec<ChatSection>,
    pub local_snapshot_ready: bool,
    pub selected_chat_id: Option<String>,
    pub initial_messages: Vec<Message>,
    pub initial_messages_has_more_older: bool,
    /// Perfis já hidratados com as fotos persistidas no banco. O primeiro
    /// frame da lista usa este mapa (como o cache JS do Tauri), em vez de
    /// esperar o refresh remoto do catálogo.
    pub profiles_json: String,
    pub custom_avatars_json: String,
    pub presence_updates_json: String,
    pub initial_presence_refresh_ids: Vec<String>,
    pub current_user_photo: String,
    pub chat_unread_count: usize,
    pub activity_feed_snapshot: crate::application::activity_badge::ActivityFeedSnapshot,
}

use self::calendar_mapping::*;
use catalog_mapping::*;
use file_upload::*;

pub use authz_cache::{AuthzRegionCache, AuthzSnapshot};
pub use avatars::{
    chat_avatar_ids, chat_avatar_ids_all, chat_avatar_ids_with_current_user,
    chat_custom_avatars_json, chat_presence_ids, chat_presence_ids_with_current_user,
    chat_profile_photo_updates_json, chat_profiles_for_members_json, chat_profiles_json,
    chat_profiles_json_with_current_user, conversations_json, is_meeting_conversation,
    presence_updates_json, profile_photo_key,
};
pub use calendar_delta::{CalendarDeltaBatch, CalendarPushSource, TrouterCalendarPushSource};
pub use incoming_call::{
    ActiveRingEvent, AttachedCallLinks, EVT_GROUP_VIDEO_CALL, EVT_TEAMS_CALL,
    IncomingCallNotification, RingEndReason,
};
pub(crate) use messages::outgoing_image_content_type;
use messages::plain_text;
pub use serialization::messages_json;

#[cfg(test)]
#[path = "../../../../tests/unit/startup_data.rs"]
mod tests;

pub mod activity_feed;
pub mod authz_cache;
mod avatars;
mod calendar;
pub mod calendar_delta;
mod calendar_mapping;
mod catalog;
mod catalog_mapping;
pub(crate) use catalog_mapping::message_mentions_person;
mod call_history;
mod cards;
mod channel_files;
mod channel_notifications;
mod chat_features;
mod chat_mapping;
mod chat_remote;
mod chat_sections;
mod chat_service;
mod chat_service_messages;
mod chat_settings;
mod file_upload;
mod graph_catalog;
pub mod incoming_call;
mod meeting;
mod meeting_options;
mod message_media;
mod messages;
mod models;
pub(crate) mod organization_custom_emojis;
mod organizations;
mod serialization;
mod substrate_search;
pub(crate) mod transport;

pub(crate) use super::meeting_recorder::{
    add_bot_body, caption_command_body, captions_data_id, captions_enabled_metadata, consent_body,
    parse_caption_entries, recorder_bot, recorder_resource, recorder_scope, recording_command_body,
    update_recording_status,
};
pub(crate) use meeting_options::MeetingOptionsService;

/// Maps an inline ChatSvc/Trouter `resource` JSON object directly into a domain
/// [`Message`] without performing an additional HTTP fetch.
pub fn parse_inline_trouter_message(
    chat_id: &str,
    current_user_id: &str,
    resource: &Value,
) -> Option<Message> {
    catalog_mapping::map_chat_service_message(chat_id, current_user_id, resource)
}
