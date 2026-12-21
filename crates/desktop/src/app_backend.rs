use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    future::Future,
    pin::Pin,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use tokio::runtime::Handle;

use crate::application::{
    chat_sync_service::{
        StartupChatSync, sync_projected_chat_ids, sync_reconnected_chats, sync_startup_chats,
    },
    meeting_call::{MeetingCall, MeetingCallCommand},
    message_engine::MessageEngine,
    realtime_chat_sync::{apply_realtime_event_inline_with_message_id, is_chat_message_event},
};
use crate::auth::{AuthError, AuthService};
use crate::{
    calendar_timezone::{
        account_wall_time, device_time_zone, normalize_windows_time_zone, parse_account_time,
    },
    domain::calendar::CalendarRange,
    domain::chat_section::SectionChange,
    domain::message::Conversation,
    errors::AppError,
    infrastructure::local::database::Database,
    startup_data::{StartupData, conversations_json, messages_json},
};

pub(crate) static TOKIO_HANDLE: OnceLock<Handle> = OnceLock::new();
static CHAT_AVATAR_ROSTER_REQUESTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(8);
static CHAT_AVATAR_DETAIL_REQUESTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(3);
static CALENDAR_TIME_ZONES: OnceLock<
    tokio::sync::Mutex<HashMap<String, (chrono_tz::Tz, std::time::Instant)>>,
> = OnceLock::new();
const STARTUP_CATALOG_DEADLINE: std::time::Duration = std::time::Duration::from_secs(45);
const STARTUP_CATALOG_MAX_RETRIES: usize = 4;
const STARTUP_CATALOG_PAGE_LIMIT: usize = 3;
const STARTUP_REALTIME_HANDOFF_BUDGET: std::time::Duration = std::time::Duration::from_secs(3);
const SIGN_OUT_DEADLINE: std::time::Duration = std::time::Duration::from_secs(30);
const REALTIME_CONNECT_DEADLINE: std::time::Duration = std::time::Duration::from_secs(12);
const VISIBLE_CHAT_SYNC_DEADLINE: std::time::Duration = std::time::Duration::from_secs(75);

#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
async fn account_calendar_time_zone(data: &StartupData, database: &Database) -> chrono_tz::Tz {
    let account_id = database
        .current_user_id()
        .await
        .ok()
        .flatten()
        .unwrap_or_default();
    if account_id.is_empty() {
        return device_time_zone();
    }
    let cache = CALENDAR_TIME_ZONES.get_or_init(|| tokio::sync::Mutex::new(HashMap::new()));
    if let Some((zone, fetched_at)) = cache.lock().await.get(&account_id).copied()
        && fetched_at.elapsed() < std::time::Duration::from_secs(5 * 60)
    {
        return zone;
    }
    let zone = data
        .calendar_time_zone()
        .await
        .ok()
        .and_then(|name| normalize_windows_time_zone(&name))
        .unwrap_or_else(device_time_zone);
    cache
        .lock()
        .await
        .insert(account_id, (zone, std::time::Instant::now()));
    zone
}

fn calendar_events_ui_json(range: &CalendarRange, zone: chrono_tz::Tz) -> String {
    let mut value = serde_json::to_value(&range.events).unwrap_or_else(|_| serde_json::json!([]));
    if let Some(events) = value.as_array_mut() {
        for event in events {
            let all_day = event.get("allDay").and_then(serde_json::Value::as_bool) == Some(true);
            for (source, target) in [("startsAt", "accountStartsAt"), ("endsAt", "accountEndsAt")] {
                let instant = event.get(source).and_then(serde_json::Value::as_str);
                // Preserve Outlook all-day civil dates. Translating UTC
                // midnight to a mailbox zone can shift these to the prior day.
                let wall = instant.and_then(|value| {
                    if all_day {
                        chrono::DateTime::parse_from_rfc3339(value)
                            .ok()
                            .map(|date| format!("{}T00:00:00", date.format("%Y-%m-%d")))
                    } else {
                        account_wall_time(value, zone)
                    }
                });
                if let (Some(wall), Some(object)) = (wall, event.as_object_mut()) {
                    object.insert(target.to_owned(), serde_json::Value::String(wall));
                }
            }
        }
    }
    serde_json::to_string(&value).unwrap_or_else(|_| "[]".into())
}

fn calendar_search_ui_json(
    rows: &[crate::domain::search::GlobalSearchCalendarResult],
    zone: chrono_tz::Tz,
) -> String {
    let mut value = serde_json::to_value(rows).unwrap_or_else(|_| serde_json::json!([]));
    if let Some(events) = value.as_array_mut() {
        for event in events {
            let all_day = event.get("allDay").and_then(serde_json::Value::as_bool) == Some(true);
            for (source, target) in [("startsAt", "accountStartsAt"), ("endsAt", "accountEndsAt")] {
                let instant = event.get(source).and_then(serde_json::Value::as_str);
                let wall = instant.and_then(|value| {
                    if all_day {
                        chrono::DateTime::parse_from_rfc3339(value)
                            .ok()
                            .map(|date| format!("{}T00:00:00", date.format("%Y-%m-%d")))
                    } else {
                        account_wall_time(value, zone)
                    }
                });
                if let (Some(wall), Some(object)) = (wall, event.as_object_mut()) {
                    object.insert(target.to_owned(), serde_json::Value::String(wall));
                }
            }
        }
    }
    serde_json::to_string(&value).unwrap_or_else(|_| "[]".into())
}

#[cfg(test)]
async fn with_startup_deadline<F, T>(
    future: F,
    deadline: std::time::Duration,
) -> Result<T, AppError>
where
    F: Future<Output = Result<T, AppError>>,
{
    tokio::time::timeout(deadline, future).await.map_err(|_| {
        AppError::new(
            "startup_sync_timeout",
            "A sincronização inicial excedeu 45 segundos. O catálogo local será aberto.",
        )
    })?
}

async fn retry_startup_catalog_request<T, F, Fut>(
    mut request: F,
    deadline: tokio::time::Instant,
) -> Result<T, AppError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, AppError>>,
{
    let mut retries = 0usize;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Err(AppError::new(
                "startup_sync_timeout",
                "A sincronização inicial do catálogo excedeu 45 segundos.",
            ));
        }
        let result = tokio::time::timeout(remaining, request()).await;
        let error = match result {
            Ok(Ok(value)) => return Ok(value),
            Ok(Err(error)) => error,
            Err(_) => AppError::new(
                "timeout",
                "A solicitação do catálogo de conversas excedeu o limite de tempo.",
            ),
        };
        let retryable = matches!(
            error.code.as_str(),
            "connection_lost"
                | "graph_throttled"
                | "teams_rate_limited"
                | "teams_chat_request"
                | "timeout"
                | "startup_sync_timeout"
        );
        if !retryable || retries >= STARTUP_CATALOG_MAX_RETRIES {
            return Err(error);
        }

        retries += 1;
        tracing::warn!(
            target: "superior_teams::chat_catalog",
            event = "startup_request_retry",
            retry = retries,
            code = %error.code,
            detail = %error.message,
            "[chat-catalog] startup request retry={} code={}",
            retries,
            error.code,
        );
        eprintln!(
            "[chat-catalog] startup request retry={} code={}",
            retries, error.code
        );
        let backoff = std::time::Duration::from_millis(250 * (1 << (retries - 1)));
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Err(error);
        }
        tokio::time::sleep(backoff.min(remaining)).await;
    }
}

pub(crate) fn shared_empty_str() -> Arc<str> {
    static VALUE: OnceLock<Arc<str>> = OnceLock::new();
    Arc::clone(VALUE.get_or_init(|| Arc::from("")))
}

pub(crate) fn shared_empty_array_json() -> Arc<str> {
    static VALUE: OnceLock<Arc<str>> = OnceLock::new();
    Arc::clone(VALUE.get_or_init(|| Arc::from("[]")))
}

pub(crate) fn shared_empty_object_json() -> Arc<str> {
    static VALUE: OnceLock<Arc<str>> = OnceLock::new();
    Arc::clone(VALUE.get_or_init(|| Arc::from("{}")))
}

pub(crate) fn arc_str_from_string(value: String) -> Arc<str> {
    match value.as_str() {
        "" => shared_empty_str(),
        "[]" => shared_empty_array_json(),
        "{}" => shared_empty_object_json(),
        _ => Arc::from(value),
    }
}

fn set_shared_str_field(target: &mut Arc<str>, value: String) {
    if target.as_ref() != value.as_str() {
        *target = arc_str_from_string(value);
    }
}

fn set_string_field(target: &mut String, value: String) {
    if target.as_str() != value.as_str() {
        *target = value;
    }
}

pub fn set_tokio_handle(handle: Handle) -> Result<(), &'static str> {
    TOKIO_HANDLE
        .set(handle)
        .map_err(|_| "Tokio runtime handle was already initialized")
}

pub(crate) fn runtime_handle() -> &'static Handle {
    TOKIO_HANDLE
        .get()
        .expect("Tokio runtime initialized before GPUI")
}

pub struct AppBackendRust {
    pub(crate) auth: AuthService,
    pub(crate) auth_state: i32,
    pub(crate) auth_error_code: i32,
    pub(crate) auth_url: Arc<str>,
    pub(crate) auth_user_code: Arc<str>,
    pub(crate) auth_verification_uri: Arc<str>,
    pub(crate) reauth_required: bool,
    pub(crate) reauth_in_progress: bool,
    pub(crate) reauth_watcher_started: bool,
    pub(crate) teams_connectivity_banner_visible: bool,
    pub(crate) teams_reconnect_in_progress: bool,
    pub(crate) busy: bool,
    pub(crate) startup_ready: bool,
    pub(crate) chat_catalog_initial_sync_complete: bool,
    pub(crate) initialized: bool,
    pub(crate) conversations_json: Arc<str>,
    pub(crate) team_catalog_json: Arc<str>,
    pub(crate) organizations_json: Arc<str>,
    pub(crate) team_catalog_busy: bool,
    pub(crate) team_catalog_issue: Arc<str>,
    pub(crate) channel_post_threads_json: Arc<str>,
    pub(crate) channel_request_id: Arc<str>,
    pub(crate) channel_busy: bool,
    pub(crate) channel_issue: Arc<str>,
    pub(crate) channel_action_result_json: Arc<str>,
    pub(crate) channel_files_json: Arc<str>,
    pub(crate) channel_files_request_id: Arc<str>,
    pub(crate) channel_files_busy: bool,
    pub(crate) channel_files_issue: Arc<str>,
    pub(crate) channel_tabs_json: Arc<str>,
    pub(crate) channel_tabs_request_id: Arc<str>,
    pub(crate) channel_tabs_team_id: Arc<str>,
    pub(crate) channel_tabs_channel_id: Arc<str>,
    pub(crate) channel_tabs_busy: bool,
    pub(crate) channel_tabs_issue: Arc<str>,
    pub(crate) hidden_chat_ids: Arc<HashSet<String>>,
    pub(crate) chat_sections_json: Arc<str>,
    pub(crate) chat_sections_saving: bool,
    pub(crate) chat_sections_issue: Arc<str>,
    pub(crate) chat_custom_avatar_updates: Vec<String>,
    pub(crate) chat_avatar_roster_updates: Vec<String>,
    pub(crate) detached_chat_message_updates: Vec<(String, String)>,
    pub(crate) chat_sync_updates_json: Arc<str>,
    pub(crate) chat_profile_updates: Vec<String>,
    pub(crate) message_reaction_updates: Vec<String>,
    pub(crate) message_send_updates: Vec<String>,
    pub(crate) chat_feature_updates: Vec<String>,
    pub(crate) current_user_photo: Arc<str>,
    pub(crate) startup_avatar_images: Arc<Vec<(String, Arc<gpui::RenderImage>)>>,
    pub(crate) chat_presence_updates: Vec<String>,
    pub(crate) typing_snapshot: Arc<crate::application::typing_manager::TypingStateSnapshot>,
    pub(crate) typing_revision: u64,
    pub(crate) chat_unread_count: usize,
    pub(crate) activity_unread_count: usize,
    pub(crate) activity_feed_revision: u64,
    pub(crate) rail_badges_revision: u64,
    pub(crate) account_presence_json: String,
    pub(crate) account_action_issue: Arc<str>,
    pub(crate) account_action_busy: bool,
    pub(crate) account_action_revision: i32,
    pub(crate) chat_user_profile_json: Arc<str>,
    pub(crate) chat_user_profile_issue: Arc<str>,
    pub(crate) profile_hover_details_json: Arc<str>,
    pub(crate) selected_chat_id: String,
    pub(crate) next_conversations_json: Arc<str>,
    pub(crate) messages_json: Arc<str>,
    pub(crate) message_media_json: String,
    pub(crate) message_send_result_json: Arc<str>,
    pub(crate) older_messages_json: Arc<str>,
    pub(crate) newer_messages_json: Arc<str>,
    pub(crate) chat_members_json: Arc<str>,
    pub(crate) chat_unread_states_json: Arc<str>,
    pub(crate) chat_unread_issue: String,
    pub(crate) profile_json: Arc<str>,
    pub(crate) calendar_events_json: Arc<str>,
    pub(crate) call_history_json: Arc<str>,
    pub(crate) call_history_issue: Arc<str>,
    pub(crate) call_history_busy: bool,
    pub(crate) calendar_today_key: Arc<str>,
    pub(crate) calendar_now: Arc<str>,
    pub(crate) calendar_attendees_json: Arc<str>,
    pub(crate) calendar_availability_json: Arc<str>,
    pub(crate) calendar_search_json: Arc<str>,
    pub(crate) calendar_categories_json: Arc<str>,
    pub(crate) calendar_working_hours_json: Arc<str>,
    pub(crate) calendar_activity_json: Arc<str>,
    pub(crate) calendar_issue: String,
    pub(crate) calendar_busy: bool,
    pub(crate) calendar_action_revision: i32,
    pub(crate) meeting_result_json: Arc<str>,
    pub(crate) meeting_request_id: String,
    pub(crate) meeting_issue: Arc<str>,
    pub(crate) meeting_busy: bool,
    pub(crate) meeting_call_state: Arc<str>,
    pub(crate) meeting_call_issue: Arc<str>,
    pub(crate) meeting_call_request_id: String,
    pub(crate) meeting_call_roster_json: Arc<str>,
    pub(crate) meeting_prejoin_roster_json: Arc<str>,
    pub(crate) meeting_call_reactions_json: Arc<str>,
    pub(crate) meeting_call_network_json: Arc<str>,
    pub(crate) meeting_call_media_status_json: Arc<str>,
    pub(crate) meeting_call_busy: bool,
    pub(crate) meeting_call_screen_share_active: bool,
    pub(crate) meeting_call_microphone_enabled: bool,
    pub(crate) meeting_call_camera_enabled: bool,
    pub(crate) meeting_call_camera_requested: bool,
    pub(crate) meeting_call_video_frame: Option<Arc<gpui::RenderImage>>,
    pub(crate) meeting_call_participant_video_frames: HashMap<String, Arc<gpui::RenderImage>>,
    pub(crate) meeting_camera_preview_state: Arc<str>,
    pub(crate) meeting_camera_preview_issue: Arc<str>,
    pub(crate) meeting_camera_preview_image: Option<Arc<gpui::RenderImage>>,
    pub(crate) startup_error: Arc<str>,
    pub(crate) message_sending: bool,
    pub(crate) message_issue: String,
    pub(crate) message_send_success_revision: i32,
    pub(crate) sync_ready: bool,
    pub(crate) has_more_chats: bool,
    pub(crate) loading_more_chats: bool,
    pub(crate) has_more_older_messages: bool,
    pub(crate) loading_older_messages: bool,
    pub(crate) has_more_newer_messages: bool,
    pub(crate) loading_newer_messages: bool,
    pub(crate) message_page_revisions: (u64, u64),
    pub(crate) database: Arc<tokio::sync::Mutex<Option<Database>>>,
    pub(crate) message_engine: Arc<tokio::sync::Mutex<Option<MessageEngine<StartupData>>>>,
    message_query_slot: Arc<tokio::sync::Semaphore>,
    pub(crate) chat_sections_write: Arc<tokio::sync::Mutex<()>>,
    pub(crate) current_user_id: Arc<tokio::sync::Mutex<Option<String>>>,
    pub(crate) selection_generation: Arc<AtomicU64>,
    pub(crate) pending_chat_selection_save: Option<tokio::task::JoinHandle<()>>,
    message_page_generation: Arc<AtomicU64>,
    older_page_cancel: Option<tokio::sync::oneshot::Sender<()>>,
    pub(crate) selected_chat_id_state: Arc<std::sync::RwLock<String>>,
    pub(crate) visible_chat_sync_in_flight: Arc<AtomicBool>,
    pub(crate) visible_chat_sync_abort: Arc<std::sync::Mutex<Option<tokio::task::AbortHandle>>>,
    pub(crate) background_chat_sync_abort: Arc<std::sync::Mutex<Option<tokio::task::AbortHandle>>>,
    pub(crate) message_upload_cancellations:
        Arc<std::sync::Mutex<HashMap<String, tokio::sync::watch::Sender<bool>>>>,
    pub(crate) realtime_stop: Arc<std::sync::Mutex<Option<tokio::sync::watch::Sender<bool>>>>,
    pub(crate) realtime_hub: Arc<
        std::sync::Mutex<Option<crate::infrastructure::remote::teams_realtime::RealtimeHubHandle>>,
    >,
    pub(crate) authz_cache: crate::infrastructure::remote::teams::AuthzRegionCache,
    pub(crate) presence_manager:
        Arc<std::sync::Mutex<crate::application::presence_manager::PresenceManager>>,
    pub(crate) incoming_call_json: Arc<str>,
    pub(crate) notification_updates:
        std::collections::VecDeque<crate::application::notifications::ChatNotificationUpdate>,
    pub(crate) other_device_call_json: Arc<str>,
    pub(crate) other_device_call_tracker:
        Arc<tokio::sync::Mutex<crate::application::other_device_call::OtherDeviceCallTracker>>,
    pub(crate) live_meetings_json: Arc<str>,
    pub(crate) calendar_reminder_json: Arc<str>,
    pub(crate) calendar_invalidation_revision: u64,
    pub(crate) calendar_reminder_notify: Arc<tokio::sync::Notify>,
    pub(crate) activity_feed_snapshot:
        Arc<tokio::sync::Mutex<crate::application::activity_badge::ActivityFeedSnapshot>>,
    pub(crate) active_incoming_ring:
        Arc<tokio::sync::Mutex<crate::application::incoming_calls::IncomingCallRegistry>>,
    pub(crate) startup_generation: Arc<AtomicU64>,
    pub(crate) startup_ui_readiness: Arc<crate::application::bootstrap::StartupUiReadinessBarrier>,
    pub(crate) members_generation: Arc<AtomicU64>,
    pub(crate) chat_user_profile_generation: Arc<AtomicU64>,
    pub(crate) profile_hover_details_generation: Arc<AtomicU64>,
    pub(crate) calendar_generation: Arc<AtomicU64>,
    pub(crate) call_history_generation: Arc<AtomicU64>,
    pub(crate) calendar_sync_coordinator: CalendarSyncCoordinator,
    pub(crate) meeting_generation: Arc<AtomicU64>,
    pub(crate) meeting_call_generation: Arc<AtomicU64>,
    pub(crate) meeting_prejoin_roster_generation: Arc<AtomicU64>,
    pub(crate) meeting_call_camera_access_generation: Arc<AtomicU64>,
    pub(crate) meeting_call_microphone_access_generation: Arc<AtomicU64>,
    pub(crate) meeting_camera_preview_generation: Arc<AtomicU64>,
    pub(crate) media_effects: Arc<native_media_effects::NativeMediaEffects>,
    pub(crate) meeting_call_commands:
        Arc<std::sync::Mutex<Option<tokio::sync::mpsc::UnboundedSender<MeetingCallCommand>>>>,
    pub(crate) calendar_attendees_generation: Arc<AtomicU64>,
    pub(crate) calendar_search_generation: Arc<AtomicU64>,
    pub(crate) message_media_urls: Arc<tokio::sync::Mutex<BTreeMap<String, String>>>,
    pub(crate) message_media_pending: Arc<tokio::sync::Mutex<HashSet<String>>>,
    pub(crate) teams_media_token_cache: crate::startup_data::TeamsMediaTokenCache,
}

impl Default for AppBackendRust {
    fn default() -> Self {
        Self {
            auth: AuthService::new(),
            auth_state: AUTH_CHECKING,
            auth_error_code: 0,
            auth_url: shared_empty_str(),
            auth_user_code: shared_empty_str(),
            auth_verification_uri: shared_empty_str(),
            reauth_required: false,
            reauth_in_progress: false,
            reauth_watcher_started: false,
            teams_connectivity_banner_visible: false,
            teams_reconnect_in_progress: false,
            busy: false,
            startup_ready: false,
            chat_catalog_initial_sync_complete: false,
            initialized: false,
            conversations_json: shared_empty_array_json(),
            team_catalog_json: shared_empty_array_json(),
            organizations_json: shared_empty_array_json(),
            team_catalog_busy: false,
            team_catalog_issue: shared_empty_str(),
            channel_post_threads_json: shared_empty_array_json(),
            channel_request_id: shared_empty_str(),
            channel_busy: false,
            channel_issue: shared_empty_str(),
            channel_action_result_json: shared_empty_str(),
            channel_files_json: Arc::from("null"),
            channel_files_request_id: shared_empty_str(),
            channel_files_busy: false,
            channel_files_issue: shared_empty_str(),
            channel_tabs_json: shared_empty_array_json(),
            channel_tabs_request_id: shared_empty_str(),
            channel_tabs_team_id: shared_empty_str(),
            channel_tabs_channel_id: shared_empty_str(),
            channel_tabs_busy: false,
            channel_tabs_issue: shared_empty_str(),
            hidden_chat_ids: Arc::default(),
            chat_sections_json: shared_empty_array_json(),
            chat_sections_saving: false,
            chat_sections_issue: shared_empty_str(),
            chat_custom_avatar_updates: Vec::new(),
            chat_avatar_roster_updates: Vec::new(),
            detached_chat_message_updates: Vec::new(),
            chat_sync_updates_json: shared_empty_array_json(),
            chat_profile_updates: Vec::new(),
            message_reaction_updates: Vec::new(),
            message_send_updates: Vec::new(),
            chat_feature_updates: Vec::new(),
            current_user_photo: shared_empty_str(),
            startup_avatar_images: Arc::new(Vec::new()),
            chat_presence_updates: Vec::new(),
            typing_snapshot: Arc::new(std::collections::HashMap::new()),
            typing_revision: 0,
            chat_unread_count: 0,
            activity_unread_count: 0,
            activity_feed_revision: 0,
            rail_badges_revision: 0,
            account_presence_json: String::from("{}"),
            account_action_issue: shared_empty_str(),
            account_action_busy: false,
            account_action_revision: 0,
            chat_user_profile_json: shared_empty_object_json(),
            chat_user_profile_issue: shared_empty_str(),
            profile_hover_details_json: shared_empty_object_json(),
            selected_chat_id: String::from(""),
            next_conversations_json: shared_empty_array_json(),
            messages_json: shared_empty_array_json(),
            message_media_json: String::from("{}"),
            older_messages_json: shared_empty_array_json(),
            newer_messages_json: shared_empty_array_json(),
            chat_members_json: shared_empty_array_json(),
            chat_unread_states_json: shared_empty_array_json(),
            chat_unread_issue: String::from(""),
            profile_json: shared_empty_object_json(),
            calendar_events_json: shared_empty_array_json(),
            call_history_json: shared_empty_array_json(),
            call_history_issue: shared_empty_str(),
            call_history_busy: false,
            calendar_today_key: shared_empty_str(),
            calendar_now: shared_empty_str(),
            calendar_attendees_json: shared_empty_array_json(),
            calendar_availability_json: shared_empty_object_json(),
            calendar_search_json: shared_empty_array_json(),
            calendar_categories_json: shared_empty_array_json(),
            calendar_working_hours_json: shared_empty_object_json(),
            calendar_activity_json: shared_empty_object_json(),
            calendar_issue: String::from(""),
            calendar_busy: false,
            calendar_action_revision: 0,
            meeting_result_json: shared_empty_str(),
            meeting_request_id: String::from(""),
            meeting_issue: shared_empty_str(),
            meeting_busy: false,
            meeting_call_state: Arc::from("idle"),
            meeting_call_issue: shared_empty_str(),
            meeting_call_request_id: String::from(""),
            meeting_call_roster_json: Arc::from("{\"participants\":{}}"),
            meeting_prejoin_roster_json: shared_empty_str(),
            meeting_call_reactions_json: Arc::from("[]"),
            meeting_call_network_json: Arc::from(
                "{\"connectionState\":\"unknown\",\"rttMs\":null,\"packetLoss\":null,\"bitrateKbps\":null}",
            ),
            meeting_call_media_status_json: Arc::from(
                "{\"recording\":false,\"transcribing\":false,\"recordingAudioOnly\":false,\"recordingPending\":false,\"recordingError\":null,\"consentRequired\":false,\"captionsEnabled\":false,\"captionsStarting\":false,\"captionsError\":null,\"captions\":[]}",
            ),
            meeting_call_busy: false,
            meeting_call_screen_share_active: false,
            meeting_call_microphone_enabled: false,
            meeting_call_camera_enabled: false,
            meeting_call_camera_requested: false,
            meeting_call_video_frame: None,
            meeting_call_participant_video_frames: HashMap::new(),
            meeting_camera_preview_state: Arc::from("off"),
            meeting_camera_preview_issue: shared_empty_str(),
            meeting_camera_preview_image: None,
            startup_error: shared_empty_str(),
            message_sending: false,
            message_issue: String::from(""),
            message_send_result_json: shared_empty_str(),
            message_send_success_revision: 0,
            sync_ready: false,
            has_more_chats: false,
            loading_more_chats: false,
            has_more_older_messages: false,
            loading_older_messages: false,
            has_more_newer_messages: false,
            loading_newer_messages: false,
            message_page_revisions: (0, 0),
            database: Arc::new(tokio::sync::Mutex::new(None)),
            message_engine: Arc::new(tokio::sync::Mutex::new(None)),
            message_query_slot: Arc::new(tokio::sync::Semaphore::new(1)),
            chat_sections_write: Arc::default(),
            current_user_id: Arc::new(tokio::sync::Mutex::new(None)),
            selection_generation: Arc::new(AtomicU64::new(0)),
            pending_chat_selection_save: None,
            message_page_generation: Arc::new(AtomicU64::new(0)),
            older_page_cancel: None,
            selected_chat_id_state: Arc::new(std::sync::RwLock::new(String::new())),
            visible_chat_sync_in_flight: Arc::new(AtomicBool::new(false)),
            visible_chat_sync_abort: Arc::new(std::sync::Mutex::new(None)),
            background_chat_sync_abort: Arc::new(std::sync::Mutex::new(None)),
            message_upload_cancellations: Arc::new(std::sync::Mutex::new(HashMap::new())),
            realtime_stop: Arc::new(std::sync::Mutex::new(None)),
            realtime_hub: Arc::new(std::sync::Mutex::new(None)),
            authz_cache: crate::infrastructure::remote::teams::AuthzRegionCache::new(),
            presence_manager: Arc::new(std::sync::Mutex::new(
                crate::application::presence_manager::PresenceManager::new(),
            )),
            incoming_call_json: shared_empty_str(),
            notification_updates: Default::default(),
            other_device_call_json: shared_empty_str(),
            other_device_call_tracker: Arc::new(tokio::sync::Mutex::new(
                crate::application::other_device_call::OtherDeviceCallTracker::new(),
            )),
            live_meetings_json: shared_empty_array_json(),
            calendar_reminder_json: shared_empty_str(),
            calendar_invalidation_revision: 0,
            calendar_reminder_notify: Arc::new(tokio::sync::Notify::new()),
            activity_feed_snapshot: Arc::new(tokio::sync::Mutex::new(
                crate::application::activity_badge::ActivityFeedSnapshot::default(),
            )),
            active_incoming_ring: Arc::new(tokio::sync::Mutex::new(Default::default())),
            startup_generation: Arc::new(AtomicU64::new(0)),
            startup_ui_readiness: Arc::new(
                crate::application::bootstrap::StartupUiReadinessBarrier::default(),
            ),
            members_generation: Arc::new(AtomicU64::new(0)),
            chat_user_profile_generation: Arc::new(AtomicU64::new(0)),
            profile_hover_details_generation: Arc::new(AtomicU64::new(0)),
            calendar_generation: Arc::new(AtomicU64::new(0)),
            call_history_generation: Arc::new(AtomicU64::new(0)),
            calendar_sync_coordinator: CalendarSyncCoordinator::default(),
            meeting_generation: Arc::new(AtomicU64::new(0)),
            meeting_call_generation: Arc::new(AtomicU64::new(0)),
            meeting_prejoin_roster_generation: Arc::new(AtomicU64::new(0)),
            meeting_call_camera_access_generation: Arc::new(AtomicU64::new(0)),
            meeting_call_microphone_access_generation: Arc::new(AtomicU64::new(0)),
            meeting_camera_preview_generation: Arc::new(AtomicU64::new(0)),
            media_effects: Arc::new({
                let fx = native_media_effects::NativeMediaEffects::new()
                    .expect("native-media-effects initialization");
                let _ = fx
                    .video()
                    .set_mask_policy(native_media_effects::MaskPolicy {
                        max_mask_age_ms: 0,
                        temporal_smoothing: if cfg!(target_os = "linux") { 0.0 } else { 0.25 },
                        fail_closed: false,
                    });
                fx
            }),
            meeting_call_commands: Arc::new(std::sync::Mutex::new(None)),
            calendar_attendees_generation: Arc::new(AtomicU64::new(0)),
            calendar_search_generation: Arc::new(AtomicU64::new(0)),
            message_media_urls: Arc::new(tokio::sync::Mutex::new(BTreeMap::new())),
            message_media_pending: Arc::new(tokio::sync::Mutex::new(HashSet::new())),
            teams_media_token_cache: crate::startup_data::TeamsMediaTokenCache::default(),
        }
    }
}

pub mod backend_model {
    use std::{
        pin::Pin,
        sync::{Arc, atomic::Ordering},
    };
    use tokio::sync::mpsc::UnboundedSender;

    use super::{AppBackendRust, set_shared_str_field, set_string_field};

    pub type BackendMutation = Box<dyn FnOnce(&mut AppBackend) + Send + 'static>;

    #[derive(Clone)]
    pub struct UiDispatcher {
        sender: UnboundedSender<BackendMutation>,
    }

    impl UiDispatcher {
        pub fn new(sender: UnboundedSender<BackendMutation>) -> Self {
            Self { sender }
        }

        pub fn queue<F>(&self, update: F) -> Result<(), ()>
        where
            F: FnOnce(Pin<&mut AppBackend>) + Send + 'static,
        {
            self.sender
                .send(Box::new(move |backend| update(Pin::new(backend))))
                .map_err(|_| ())
        }
    }

    pub struct AppBackend {
        rust: AppBackendRust,
        ui_dispatcher: UiDispatcher,
    }

    impl AppBackend {
        pub fn new(ui_dispatcher: UiDispatcher) -> Self {
            Self {
                rust: AppBackendRust::default(),
                ui_dispatcher,
            }
        }

        pub fn rust(&self) -> &AppBackendRust {
            &self.rust
        }

        pub fn rust_mut(self: Pin<&mut Self>) -> &mut AppBackendRust {
            &mut self.get_mut().rust
        }

        pub fn ui_dispatcher(&self) -> UiDispatcher {
            self.ui_dispatcher.clone()
        }

        pub fn auth_state(&self) -> &i32 {
            &self.rust.auth_state
        }

        pub fn set_auth_state(self: Pin<&mut Self>, value: i32) {
            let rust = &mut self.get_mut().rust;
            rust.auth_state = value;
            if value != super::AUTHENTICATED {
                rust.hidden_chat_ids = Arc::default();
                rust.chat_profile_updates.clear();
                rust.chat_feature_updates.clear();
                rust.chat_custom_avatar_updates.clear();
                rust.chat_avatar_roster_updates.clear();
                set_shared_str_field(&mut rust.call_history_json, String::from("[]"));
                set_shared_str_field(&mut rust.call_history_issue, String::new());
                rust.call_history_busy = false;
                rust.call_history_generation.fetch_add(1, Ordering::AcqRel);
            }
        }

        pub fn auth_error_code(&self) -> &i32 {
            &self.rust.auth_error_code
        }

        pub fn set_auth_error_code(self: Pin<&mut Self>, value: i32) {
            self.get_mut().rust.auth_error_code = value;
        }

        pub fn auth_url(&self) -> &str {
            &self.rust.auth_url
        }

        pub fn set_auth_url(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.auth_url, value);
        }

        pub fn auth_user_code(&self) -> &str {
            &self.rust.auth_user_code
        }

        pub fn set_auth_user_code(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.auth_user_code, value);
        }

        pub fn auth_verification_uri(&self) -> &str {
            &self.rust.auth_verification_uri
        }

        pub fn set_auth_verification_uri(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.auth_verification_uri, value);
        }

        pub fn reauth_required(&self) -> &bool {
            &self.rust.reauth_required
        }

        pub fn set_reauth_required(self: Pin<&mut Self>, value: bool) {
            self.get_mut().rust.reauth_required = value;
        }

        pub fn reauth_in_progress(&self) -> &bool {
            &self.rust.reauth_in_progress
        }

        pub fn set_reauth_in_progress(self: Pin<&mut Self>, value: bool) {
            self.get_mut().rust.reauth_in_progress = value;
        }

        pub fn teams_connectivity_banner_visible(&self) -> &bool {
            &self.rust.teams_connectivity_banner_visible
        }

        pub fn set_teams_connectivity_banner_visible(self: Pin<&mut Self>, value: bool) {
            self.get_mut().rust.teams_connectivity_banner_visible = value;
        }

        pub fn teams_reconnect_in_progress(&self) -> &bool {
            &self.rust.teams_reconnect_in_progress
        }

        pub fn set_teams_reconnect_in_progress(self: Pin<&mut Self>, value: bool) {
            self.get_mut().rust.teams_reconnect_in_progress = value;
        }

        pub fn busy(&self) -> &bool {
            &self.rust.busy
        }

        pub fn set_busy(self: Pin<&mut Self>, value: bool) {
            self.get_mut().rust.busy = value;
        }

        pub fn startup_ready(&self) -> &bool {
            &self.rust.startup_ready
        }

        pub fn set_startup_ready(self: Pin<&mut Self>, value: bool) {
            let rust = &mut self.get_mut().rust;
            rust.startup_ready = value;
            if !value {
                rust.chat_catalog_initial_sync_complete = false;
            }
        }

        pub fn set_chat_catalog_initial_sync_complete(self: Pin<&mut Self>, value: bool) {
            self.get_mut().rust.chat_catalog_initial_sync_complete = value;
        }

        pub fn conversations_json(&self) -> &str {
            &self.rust.conversations_json
        }

        pub fn set_conversations_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.conversations_json, value);
        }

        pub fn team_catalog_json(&self) -> &str {
            &self.rust.team_catalog_json
        }

        pub fn set_team_catalog_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.team_catalog_json, value);
        }

        pub fn team_catalog_busy(&self) -> &bool {
            &self.rust.team_catalog_busy
        }

        pub fn set_team_catalog_busy(self: Pin<&mut Self>, value: bool) {
            self.get_mut().rust.team_catalog_busy = value;
        }

        pub fn team_catalog_issue(&self) -> &str {
            &self.rust.team_catalog_issue
        }

        pub fn set_team_catalog_issue(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.team_catalog_issue, value);
        }

        pub fn set_organizations_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.organizations_json, value);
        }

        pub fn channel_post_threads_json(&self) -> &str {
            &self.rust.channel_post_threads_json
        }

        pub fn set_channel_post_threads_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.channel_post_threads_json, value);
        }

        pub fn channel_request_id(&self) -> &str {
            &self.rust.channel_request_id
        }

        pub fn set_channel_request_id(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.channel_request_id, value);
        }

        pub fn channel_busy(&self) -> &bool {
            &self.rust.channel_busy
        }

        pub fn set_channel_busy(self: Pin<&mut Self>, value: bool) {
            self.get_mut().rust.channel_busy = value;
        }

        pub fn channel_issue(&self) -> &str {
            &self.rust.channel_issue
        }

        pub fn set_channel_issue(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.channel_issue, value);
        }

        pub fn channel_action_result_json(&self) -> &str {
            &self.rust.channel_action_result_json
        }

        pub fn set_channel_action_result_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.channel_action_result_json, value);
        }

        pub fn channel_files_json(&self) -> &str {
            &self.rust.channel_files_json
        }

        pub fn set_channel_files_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.channel_files_json, value);
        }

        pub fn channel_files_request_id(&self) -> &str {
            &self.rust.channel_files_request_id
        }

        pub fn set_channel_files_request_id(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.channel_files_request_id, value);
        }

        pub fn channel_files_busy(&self) -> bool {
            self.rust.channel_files_busy
        }

        pub fn set_channel_files_busy(self: Pin<&mut Self>, value: bool) {
            self.get_mut().rust.channel_files_busy = value;
        }

        pub fn channel_files_issue(&self) -> &str {
            &self.rust.channel_files_issue
        }

        pub fn set_channel_files_issue(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.channel_files_issue, value);
        }

        pub fn channel_tabs_json(&self) -> &str {
            &self.rust.channel_tabs_json
        }

        pub fn set_channel_tabs_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.channel_tabs_json, value);
        }

        pub fn channel_tabs_request_id(&self) -> &str {
            &self.rust.channel_tabs_request_id
        }

        pub fn set_channel_tabs_request_id(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.channel_tabs_request_id, value);
        }

        pub fn set_channel_tabs_team_id(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.channel_tabs_team_id, value);
        }

        pub fn set_channel_tabs_channel_id(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.channel_tabs_channel_id, value);
        }

        pub fn channel_tabs_busy(&self) -> &bool {
            &self.rust.channel_tabs_busy
        }

        pub fn set_channel_tabs_busy(self: Pin<&mut Self>, value: bool) {
            self.get_mut().rust.channel_tabs_busy = value;
        }

        pub fn channel_tabs_issue(&self) -> &str {
            &self.rust.channel_tabs_issue
        }

        pub fn set_channel_tabs_issue(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.channel_tabs_issue, value);
        }

        pub fn set_hidden_chat_ids(self: Pin<&mut Self>, ids: super::HashSet<String>) {
            let rust = &mut self.get_mut().rust;
            if *rust.hidden_chat_ids != ids {
                rust.hidden_chat_ids = Arc::new(ids);
            }
        }

        pub fn chat_sections_json(&self) -> &str {
            &self.rust.chat_sections_json
        }

        pub fn set_chat_sections_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.chat_sections_json, value);
        }

        pub fn chat_sections_saving(&self) -> &bool {
            &self.rust.chat_sections_saving
        }

        pub fn set_chat_sections_saving(self: Pin<&mut Self>, value: bool) {
            self.get_mut().rust.chat_sections_saving = value;
        }

        pub fn chat_sections_issue(&self) -> &str {
            &self.rust.chat_sections_issue
        }

        pub fn set_chat_sections_issue(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.chat_sections_issue, value);
        }

        pub fn queue_chat_custom_avatar_updates(self: Pin<&mut Self>, value: String) {
            self.get_mut().rust.chat_custom_avatar_updates.push(value);
        }

        pub fn queue_chat_feature_update(self: Pin<&mut Self>, value: String) {
            self.get_mut().rust.chat_feature_updates.push(value);
        }

        pub fn queue_chat_avatar_roster_updates(self: Pin<&mut Self>, value: String) {
            self.get_mut().rust.chat_avatar_roster_updates.push(value);
        }

        pub fn queue_detached_chat_message(
            self: Pin<&mut Self>,
            chat_id: String,
            messages_json: String,
        ) {
            self.get_mut()
                .rust
                .detached_chat_message_updates
                .push((chat_id, messages_json));
        }

        pub fn chat_sync_updates_json(&self) -> &str {
            &self.rust.chat_sync_updates_json
        }

        pub fn set_chat_sync_updates_json(self: Pin<&mut Self>, value: String) {
            let pending = &mut self.get_mut().rust.chat_sync_updates_json;
            // Backend mutations are batched before the root consumes the
            // sidebar updates. Keep every delta from a burst of push events.
            let value = match (pending.strip_suffix(']'), value.strip_prefix('[')) {
                (Some(existing), Some(incoming)) if existing != "[" && incoming != "]" => {
                    let mut batch = String::with_capacity(existing.len() + 1 + incoming.len());
                    batch.push_str(existing);
                    batch.push(',');
                    batch.push_str(incoming);
                    batch
                }
                _ => value,
            };
            set_shared_str_field(pending, value);
        }

        pub fn queue_chat_profile_updates(self: Pin<&mut Self>, value: String) {
            self.get_mut().rust.chat_profile_updates.push(value);
        }

        pub fn queue_message_reaction_updates(self: Pin<&mut Self>, value: String) {
            self.get_mut().rust.message_reaction_updates.push(value);
        }

        pub fn current_user_photo(&self) -> &str {
            &self.rust.current_user_photo
        }

        pub fn set_current_user_photo(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.current_user_photo, value);
        }

        pub fn set_startup_avatar_images(
            self: Pin<&mut Self>,
            value: Vec<(String, Arc<gpui::RenderImage>)>,
        ) {
            self.get_mut().rust.startup_avatar_images = Arc::new(value);
        }

        pub fn queue_chat_presence_updates(self: Pin<&mut Self>, value: String) {
            self.get_mut().rust.chat_presence_updates.push(value);
        }

        pub fn clear_chat_presence_updates(self: Pin<&mut Self>) {
            self.get_mut().rust.chat_presence_updates.clear();
        }

        pub fn set_typing_snapshot(
            self: Pin<&mut Self>,
            snapshot: Arc<crate::application::typing_manager::TypingStateSnapshot>,
        ) {
            let rust = &mut self.get_mut().rust;
            rust.typing_snapshot = snapshot;
            rust.typing_revision = rust.typing_revision.wrapping_add(1);
        }

        pub fn clear_typing_snapshot(self: Pin<&mut Self>) {
            let rust = &mut self.get_mut().rust;
            if !rust.typing_snapshot.is_empty() {
                rust.typing_snapshot = Arc::new(std::collections::HashMap::new());
                rust.typing_revision = rust.typing_revision.wrapping_add(1);
            }
        }

        pub fn set_chat_unread_count(self: Pin<&mut Self>, count: usize) {
            let rust = &mut self.get_mut().rust;
            if rust.chat_unread_count != count {
                rust.chat_unread_count = count;
                rust.rail_badges_revision = rust.rail_badges_revision.wrapping_add(1);
            }
        }

        pub fn set_activity_unread_count(self: Pin<&mut Self>, count: usize) {
            let rust = &mut self.get_mut().rust;
            rust.activity_feed_revision = rust.activity_feed_revision.wrapping_add(1);
            if rust.activity_unread_count != count {
                rust.activity_unread_count = count;
                rust.rail_badges_revision = rust.rail_badges_revision.wrapping_add(1);
            }
        }

        pub fn set_rail_unread_counts(
            self: Pin<&mut Self>,
            chat_unread: usize,
            activity_unread: usize,
        ) {
            let rust = &mut self.get_mut().rust;
            rust.activity_feed_revision = rust.activity_feed_revision.wrapping_add(1);
            if rust.chat_unread_count != chat_unread
                || rust.activity_unread_count != activity_unread
            {
                rust.chat_unread_count = chat_unread;
                rust.activity_unread_count = activity_unread;
                rust.rail_badges_revision = rust.rail_badges_revision.wrapping_add(1);
            }
        }

        pub fn account_presence_json(&self) -> &String {
            &self.rust.account_presence_json
        }

        pub fn set_account_presence_json(self: Pin<&mut Self>, value: String) {
            set_string_field(&mut self.get_mut().rust.account_presence_json, value);
        }

        pub fn account_action_issue(&self) -> &str {
            &self.rust.account_action_issue
        }

        pub fn set_account_action_issue(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.account_action_issue, value);
        }

        pub fn account_action_busy(&self) -> &bool {
            &self.rust.account_action_busy
        }

        pub fn set_account_action_busy(self: Pin<&mut Self>, value: bool) {
            self.get_mut().rust.account_action_busy = value;
        }

        pub fn account_action_revision(&self) -> i32 {
            self.rust.account_action_revision
        }

        pub fn set_account_action_revision(self: Pin<&mut Self>, value: i32) {
            self.get_mut().rust.account_action_revision = value;
        }

        pub fn chat_user_profile_json(&self) -> &str {
            &self.rust.chat_user_profile_json
        }

        pub fn set_chat_user_profile_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.chat_user_profile_json, value);
        }

        pub fn set_profile_hover_details_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.profile_hover_details_json, value);
        }

        pub fn chat_user_profile_issue(&self) -> &str {
            &self.rust.chat_user_profile_issue
        }

        pub fn set_chat_user_profile_issue(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.chat_user_profile_issue, value);
        }

        pub fn selected_chat_id(&self) -> &String {
            &self.rust.selected_chat_id
        }

        pub fn set_selected_chat_id(self: Pin<&mut Self>, value: String) {
            let backend = &mut self.get_mut().rust;
            if backend.selected_chat_id != value {
                // The UI associates this payload with the current selection.
                set_shared_str_field(&mut backend.messages_json, "[]".to_owned());
            }
            backend
                .selected_chat_id_state
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone_from(&value);
            set_string_field(&mut backend.selected_chat_id, value);
        }

        pub fn next_conversations_json(&self) -> &str {
            &self.rust.next_conversations_json
        }

        pub fn set_next_conversations_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.next_conversations_json, value);
        }

        pub fn messages_json(&self) -> &str {
            &self.rust.messages_json
        }

        pub fn set_messages_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.messages_json, value);
        }

        pub fn message_media_json(&self) -> &String {
            &self.rust.message_media_json
        }

        pub fn set_message_media_json(self: Pin<&mut Self>, value: String) {
            set_string_field(&mut self.get_mut().rust.message_media_json, value);
        }

        pub fn older_messages_json(&self) -> &str {
            &self.rust.older_messages_json
        }

        pub fn set_older_messages_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.older_messages_json, value);
        }

        pub fn newer_messages_json(&self) -> &str {
            &self.rust.newer_messages_json
        }

        pub fn set_newer_messages_json(self: Pin<&mut Self>, value: String) {
            let pending = &mut self.get_mut().rust.newer_messages_json;
            let value = match (pending.strip_suffix(']'), value.strip_prefix('[')) {
                (Some(existing), Some(incoming)) if existing != "[" && incoming != "]" => {
                    let mut batch = String::with_capacity(existing.len() + 1 + incoming.len());
                    batch.push_str(existing);
                    batch.push(',');
                    batch.push_str(incoming);
                    batch
                }
                _ => value,
            };
            set_shared_str_field(pending, value);
        }

        pub fn chat_members_json(&self) -> &str {
            &self.rust.chat_members_json
        }

        pub fn set_chat_members_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.chat_members_json, value);
        }

        pub fn chat_unread_states_json(&self) -> &str {
            &self.rust.chat_unread_states_json
        }

        pub fn set_chat_unread_states_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.chat_unread_states_json, value);
        }

        pub fn chat_unread_issue(&self) -> &String {
            &self.rust.chat_unread_issue
        }

        pub fn set_chat_unread_issue(self: Pin<&mut Self>, value: String) {
            set_string_field(&mut self.get_mut().rust.chat_unread_issue, value);
        }

        pub fn profile_json(&self) -> &str {
            &self.rust.profile_json
        }

        pub fn set_profile_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.profile_json, value);
        }

        pub fn calendar_events_json(&self) -> &str {
            &self.rust.calendar_events_json
        }

        pub fn set_calendar_events_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.calendar_events_json, value);
        }

        pub fn set_call_history_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.call_history_json, value);
        }

        pub fn set_call_history_issue(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.call_history_issue, value);
        }

        pub fn set_call_history_busy(self: Pin<&mut Self>, value: bool) {
            self.get_mut().rust.call_history_busy = value;
        }

        pub fn calendar_today_key(&self) -> &str {
            &self.rust.calendar_today_key
        }

        pub fn set_calendar_today_key(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.calendar_today_key, value);
        }

        pub fn calendar_now(&self) -> &str {
            &self.rust.calendar_now
        }

        pub fn set_calendar_now(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.calendar_now, value);
        }

        pub fn calendar_attendees_json(&self) -> &str {
            &self.rust.calendar_attendees_json
        }

        pub fn set_calendar_attendees_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.calendar_attendees_json, value);
        }

        pub fn calendar_availability_json(&self) -> &str {
            &self.rust.calendar_availability_json
        }

        pub fn set_calendar_availability_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.calendar_availability_json, value);
        }

        pub fn calendar_search_json(&self) -> &str {
            &self.rust.calendar_search_json
        }

        pub fn set_calendar_search_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.calendar_search_json, value);
        }

        pub fn calendar_categories_json(&self) -> &str {
            &self.rust.calendar_categories_json
        }

        pub fn set_calendar_categories_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.calendar_categories_json, value);
        }

        pub fn calendar_working_hours_json(&self) -> &str {
            &self.rust.calendar_working_hours_json
        }

        pub fn set_calendar_working_hours_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.calendar_working_hours_json, value);
        }

        pub fn calendar_activity_json(&self) -> &str {
            &self.rust.calendar_activity_json
        }

        pub fn set_calendar_activity_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.calendar_activity_json, value);
        }

        pub fn calendar_issue(&self) -> &String {
            &self.rust.calendar_issue
        }

        pub fn set_calendar_issue(self: Pin<&mut Self>, value: String) {
            set_string_field(&mut self.get_mut().rust.calendar_issue, value);
        }

        pub fn calendar_busy(&self) -> &bool {
            &self.rust.calendar_busy
        }

        pub fn set_calendar_busy(self: Pin<&mut Self>, value: bool) {
            self.get_mut().rust.calendar_busy = value;
        }

        pub fn calendar_action_revision(&self) -> &i32 {
            &self.rust.calendar_action_revision
        }

        pub fn set_calendar_action_revision(self: Pin<&mut Self>, value: i32) {
            self.get_mut().rust.calendar_action_revision = value;
        }

        pub fn meeting_result_json(&self) -> &str {
            &self.rust.meeting_result_json
        }

        pub fn set_meeting_result_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.meeting_result_json, value);
        }

        pub fn meeting_request_id(&self) -> &String {
            &self.rust.meeting_request_id
        }

        pub fn set_meeting_request_id(self: Pin<&mut Self>, value: String) {
            self.get_mut().rust.meeting_request_id = value;
        }

        pub fn meeting_issue(&self) -> &str {
            &self.rust.meeting_issue
        }

        pub fn set_meeting_issue(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.meeting_issue, value);
        }

        pub fn meeting_busy(&self) -> &bool {
            &self.rust.meeting_busy
        }

        pub fn set_meeting_busy(self: Pin<&mut Self>, value: bool) {
            self.get_mut().rust.meeting_busy = value;
        }

        pub fn meeting_call_state(&self) -> &str {
            &self.rust.meeting_call_state
        }

        pub fn set_meeting_call_state(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.meeting_call_state, value);
        }

        pub fn meeting_call_issue(&self) -> &str {
            &self.rust.meeting_call_issue
        }

        pub fn set_meeting_call_issue(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.meeting_call_issue, value);
        }

        pub fn meeting_call_request_id(&self) -> &String {
            &self.rust.meeting_call_request_id
        }

        pub fn set_meeting_call_request_id(self: Pin<&mut Self>, value: String) {
            self.get_mut().rust.meeting_call_request_id = value;
        }

        pub fn meeting_call_roster_json(&self) -> &str {
            &self.rust.meeting_call_roster_json
        }

        pub fn set_meeting_call_roster_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.meeting_call_roster_json, value);
        }

        pub fn meeting_prejoin_roster_json(&self) -> &str {
            &self.rust.meeting_prejoin_roster_json
        }

        pub fn set_meeting_prejoin_roster_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.meeting_prejoin_roster_json, value);
        }

        pub fn meeting_call_reactions_json(&self) -> &str {
            &self.rust.meeting_call_reactions_json
        }

        pub fn set_meeting_call_reactions_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.meeting_call_reactions_json, value);
        }

        pub fn meeting_call_network_json(&self) -> &str {
            &self.rust.meeting_call_network_json
        }

        pub fn set_meeting_call_network_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.meeting_call_network_json, value);
        }

        pub fn meeting_call_media_status_json(&self) -> &str {
            &self.rust.meeting_call_media_status_json
        }

        pub fn set_meeting_call_media_status_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(
                &mut self.get_mut().rust.meeting_call_media_status_json,
                value,
            );
        }

        pub fn meeting_call_busy(&self) -> &bool {
            &self.rust.meeting_call_busy
        }

        pub fn set_meeting_call_busy(self: Pin<&mut Self>, value: bool) {
            self.get_mut().rust.meeting_call_busy = value;
        }

        pub fn meeting_call_screen_share_active(&self) -> &bool {
            &self.rust.meeting_call_screen_share_active
        }

        pub fn set_meeting_call_screen_share_active(self: Pin<&mut Self>, value: bool) {
            self.get_mut().rust.meeting_call_screen_share_active = value;
        }

        pub fn meeting_call_microphone_enabled(&self) -> &bool {
            &self.rust.meeting_call_microphone_enabled
        }

        pub fn set_meeting_call_microphone_enabled(self: Pin<&mut Self>, value: bool) {
            self.get_mut().rust.meeting_call_microphone_enabled = value;
        }

        pub fn meeting_call_camera_enabled(&self) -> &bool {
            &self.rust.meeting_call_camera_enabled
        }

        pub fn set_meeting_call_camera_state(self: Pin<&mut Self>, enabled: bool, requested: bool) {
            let rust = &mut self.get_mut().rust;
            rust.meeting_call_camera_enabled = enabled;
            rust.meeting_call_camera_requested = requested;
        }

        pub fn meeting_call_video_frame(&self) -> Option<Arc<gpui::RenderImage>> {
            self.rust.meeting_call_video_frame.clone()
        }

        pub fn set_meeting_call_video_frame(
            self: Pin<&mut Self>,
            value: Option<Arc<gpui::RenderImage>>,
        ) {
            self.get_mut().rust.meeting_call_video_frame = value;
        }

        pub fn set_meeting_call_participant_video_frames(
            self: Pin<&mut Self>,
            value: std::collections::HashMap<String, Arc<gpui::RenderImage>>,
        ) {
            self.get_mut().rust.meeting_call_participant_video_frames = value;
        }

        pub fn meeting_camera_preview_state(&self) -> &str {
            &self.rust.meeting_camera_preview_state
        }

        pub fn set_meeting_camera_preview_state(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.meeting_camera_preview_state, value);
        }

        pub fn meeting_camera_preview_issue(&self) -> &str {
            &self.rust.meeting_camera_preview_issue
        }

        pub fn set_meeting_camera_preview_issue(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.meeting_camera_preview_issue, value);
        }

        pub fn meeting_camera_preview_image(&self) -> Option<Arc<gpui::RenderImage>> {
            self.rust.meeting_camera_preview_image.clone()
        }

        pub fn set_meeting_camera_preview_image(
            self: Pin<&mut Self>,
            value: Option<Arc<gpui::RenderImage>>,
        ) {
            self.get_mut().rust.meeting_camera_preview_image = value;
        }

        pub fn incoming_call_json(&self) -> &str {
            &self.rust.incoming_call_json
        }

        pub fn set_incoming_call_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.incoming_call_json, value);
        }

        pub fn other_device_call_json(&self) -> &str {
            &self.rust.other_device_call_json
        }

        pub fn set_other_device_call_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.other_device_call_json, value);
        }

        pub fn live_meetings_json(&self) -> &str {
            &self.rust.live_meetings_json
        }

        pub fn set_live_meetings_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.live_meetings_json, value);
        }

        pub fn calendar_reminder_json(&self) -> &str {
            &self.rust.calendar_reminder_json
        }

        pub fn set_calendar_reminder_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.calendar_reminder_json, value);
        }

        pub fn calendar_invalidation_revision(&self) -> u64 {
            self.rust.calendar_invalidation_revision
        }

        pub fn bump_calendar_invalidation_revision(self: Pin<&mut Self>) {
            let rust = &mut self.get_mut().rust;
            rust.calendar_invalidation_revision =
                rust.calendar_invalidation_revision.wrapping_add(1);
        }

        pub fn startup_error(&self) -> &str {
            &self.rust.startup_error
        }

        pub fn set_startup_error(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.startup_error, value);
        }

        pub fn message_sending(&self) -> &bool {
            &self.rust.message_sending
        }

        pub fn set_message_sending(self: Pin<&mut Self>, value: bool) {
            self.get_mut().rust.message_sending = value;
        }

        pub fn message_issue(&self) -> &String {
            &self.rust.message_issue
        }

        pub fn set_message_issue(self: Pin<&mut Self>, value: String) {
            set_string_field(&mut self.get_mut().rust.message_issue, value);
        }

        pub fn message_send_result_json(&self) -> &str {
            &self.rust.message_send_result_json
        }

        pub fn set_message_send_result_json(self: Pin<&mut Self>, value: String) {
            let backend = &mut self.get_mut().rust;
            // Results are events: multiple sends can finish in one UI batch.
            // An empty value only resets the legacy snapshot, never the queue.
            if !value.is_empty() {
                backend.message_send_updates.push(value.clone());
            }
            set_shared_str_field(&mut backend.message_send_result_json, value);
        }

        pub fn message_send_success_revision(&self) -> &i32 {
            &self.rust.message_send_success_revision
        }

        pub fn set_message_send_success_revision(self: Pin<&mut Self>, value: i32) {
            self.get_mut().rust.message_send_success_revision = value;
        }

        pub fn sync_ready(&self) -> &bool {
            &self.rust.sync_ready
        }

        pub fn set_sync_ready(self: Pin<&mut Self>, value: bool) {
            self.get_mut().rust.sync_ready = value;
        }

        pub fn has_more_chats(&self) -> &bool {
            &self.rust.has_more_chats
        }

        pub fn set_has_more_chats(self: Pin<&mut Self>, value: bool) {
            self.get_mut().rust.has_more_chats = value;
        }

        pub fn loading_more_chats(&self) -> &bool {
            &self.rust.loading_more_chats
        }

        pub fn set_loading_more_chats(self: Pin<&mut Self>, value: bool) {
            self.get_mut().rust.loading_more_chats = value;
        }

        pub fn has_more_older_messages(&self) -> &bool {
            &self.rust.has_more_older_messages
        }

        pub fn set_has_more_older_messages(self: Pin<&mut Self>, value: bool) {
            self.get_mut().rust.has_more_older_messages = value;
        }

        pub fn loading_older_messages(&self) -> &bool {
            &self.rust.loading_older_messages
        }

        pub fn set_loading_older_messages(self: Pin<&mut Self>, value: bool) {
            let state = &mut self.get_mut().rust;
            if state.loading_older_messages && !value {
                state.message_page_revisions.0 = state.message_page_revisions.0.wrapping_add(1);
            }
            state.loading_older_messages = value;
        }

        pub fn has_more_newer_messages(&self) -> &bool {
            &self.rust.has_more_newer_messages
        }

        pub fn set_has_more_newer_messages(self: Pin<&mut Self>, value: bool) {
            self.get_mut().rust.has_more_newer_messages = value;
        }

        pub fn loading_newer_messages(&self) -> &bool {
            &self.rust.loading_newer_messages
        }

        pub fn set_loading_newer_messages(self: Pin<&mut Self>, value: bool) {
            let state = &mut self.get_mut().rust;
            if state.loading_newer_messages && !value {
                state.message_page_revisions.1 = state.message_page_revisions.1.wrapping_add(1);
            }
            state.loading_newer_messages = value;
        }
    }
}

const AUTH_CHECKING: i32 = 0;
const AUTH_ANONYMOUS: i32 = 1;
const AUTHENTICATED: i32 = 2;
const AUTH_ERROR: i32 = 3;

#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
async fn prepare_local_startup(
    auth: &AuthService,
    bound_account_id: Option<String>,
    startup_data: &StartupData,
    database_slot: &Arc<tokio::sync::Mutex<Option<Database>>>,
    engine_slot: &Arc<tokio::sync::Mutex<Option<MessageEngine<StartupData>>>>,
    user_id_slot: &Arc<tokio::sync::Mutex<Option<String>>>,
    startup_generation: u64,
) -> Result<PreparedLocalStartup, AuthError> {
    let prepare_started = std::time::Instant::now();
    let prepare_operation = crate::startup_trace::next_operation("prepare-local-startup");
    crate::startup_trace::event(
        "local_startup_prepare_started",
        startup_generation,
        &prepare_operation,
        &format!("account_binding_present={}", bound_account_id.is_some()),
    );
    let bootstrap = startup_data
        .bootstrap_local(startup_generation, bound_account_id.as_deref())
        .await
        .map_err(startup_auth_error)?;
    if bound_account_id.is_none() {
        auth.bind_account_id(&bootstrap.profile.id).await?;
    }
    *database_slot.lock().await = Some(bootstrap.database.clone());
    *user_id_slot.lock().await = Some(bootstrap.profile.id.clone());
    // bootstrap_local verifies the bound account against this per-account
    // database before reading its snapshot, so the engine's duplicate account
    // synchronization would only add another database round trip here.
    let engine = MessageEngine::new(bootstrap.database.clone(), startup_data.clone());
    engine.seed_local_chat_offset(bootstrap.local_catalog_count, false);
    *engine_slot.lock().await = Some(engine);
    crate::startup_trace::event(
        "local_engine_ready",
        startup_generation,
        &prepare_operation,
        "account_identity_verified=true",
    );
    let avatar_sources_started = std::time::Instant::now();
    let startup_avatar_sources = startup_avatar_sources(&bootstrap);
    crate::startup_trace::event(
        "startup_avatar_sources_ready",
        startup_generation,
        &prepare_operation,
        &format!(
            "count={} duration_us={}",
            startup_avatar_sources.len(),
            avatar_sources_started.elapsed().as_micros()
        ),
    );
    let conversation_rows = conversations_json(&bootstrap.conversations);
    let section_rows =
        serde_json::to_string(&bootstrap.chat_sections).unwrap_or_else(|_| "[]".into());
    let message_rows = messages_json(&bootstrap.initial_messages);
    crate::startup_trace::sample(
        "local_startup_prepare_completed",
        startup_generation,
        &prepare_operation,
        &format!("duration_us={}", prepare_started.elapsed().as_micros()),
    );
    Ok(PreparedLocalStartup {
        bootstrap,
        startup_avatar_sources,
        conversation_rows,
        section_rows,
        message_rows,
    })
}

pub(crate) struct PreparedLocalStartup {
    pub(crate) bootstrap: crate::startup_data::StartupBootstrap,
    pub(crate) startup_avatar_sources: Vec<String>,
    conversation_rows: String,
    section_rows: String,
    message_rows: String,
}

#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
pub(crate) async fn predecode_startup_avatar_images(
    sources: Vec<String>,
    startup_generation: u64,
) -> Vec<(String, Arc<gpui::RenderImage>)> {
    let requested = sources.len();
    let started = std::time::Instant::now();
    let decoded = tokio::task::spawn_blocking(move || {
        sources
            .into_iter()
            .filter_map(|source| {
                let image = decode_startup_avatar(&source)?;
                Some((source, image))
            })
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();
    let bytes = decoded
        .iter()
        .filter_map(|(_, image)| image.as_bytes(0).map(<[u8]>::len))
        .sum::<usize>();
    crate::startup_trace::event(
        "startup_avatar_pixels_ready",
        startup_generation,
        "local-bootstrap",
        &format!(
            "requested={requested} decoded={} pixel_bytes={bytes} duration_us={}",
            decoded.len(),
            started.elapsed().as_micros()
        ),
    );
    decoded
}

fn startup_avatar_sources(bootstrap: &crate::startup_data::StartupBootstrap) -> Vec<String> {
    const MAX_STARTUP_AVATARS: usize = 128;
    const MAX_STARTUP_CHATS: usize = 64;
    const MAX_STARTUP_SOURCE_BYTES: usize = 8 * 1024 * 1024;

    let profiles =
        serde_json::from_str::<serde_json::Value>(&bootstrap.profiles_json).unwrap_or_default();
    let custom_avatars = serde_json::from_str::<serde_json::Value>(&bootstrap.custom_avatars_json)
        .unwrap_or_default();
    let conversations = bootstrap
        .conversations
        .iter()
        .map(|chat| (chat.id.as_str(), chat))
        .collect::<HashMap<_, _>>();
    let mut visible_chats = Vec::with_capacity(MAX_STARTUP_CHATS);
    let mut seen_chats = HashSet::new();
    let mut add_chat = |chat_id: &str| {
        if visible_chats.len() < MAX_STARTUP_CHATS
            && seen_chats.insert(chat_id.to_owned())
            && let Some(chat) = conversations.get(chat_id)
        {
            visible_chats.push(*chat);
        }
    };

    if let Some(selected_chat_id) = bootstrap.selected_chat_id.as_deref() {
        add_chat(selected_chat_id);
    }
    // Section order matches the list projection, so favorites and custom
    // sections get avatar priority over rows that are only in the fallback list.
    let mut section_ids_examined = 0usize;
    for section in &bootstrap.chat_sections {
        for chat_id in &section.chat_ids {
            add_chat(chat_id);
            section_ids_examined += 1;
            if section_ids_examined >= 256 {
                break;
            }
        }
        if section_ids_examined >= 256 {
            break;
        }
    }
    for chat in bootstrap.conversations.iter().take(32) {
        add_chat(&chat.id);
    }
    drop(add_chat);

    let mut sources = Vec::with_capacity(MAX_STARTUP_AVATARS);
    let mut seen_sources = HashSet::new();
    let mut source_bytes = 0usize;
    let mut add_source = |source: Option<&str>| {
        let Some(source) = source.map(str::trim).filter(|source| !source.is_empty()) else {
            return;
        };
        if sources.len() < MAX_STARTUP_AVATARS
            && source_bytes.saturating_add(source.len()) <= MAX_STARTUP_SOURCE_BYTES
            && seen_sources.insert(source.to_owned())
        {
            source_bytes += source.len();
            sources.push(source.to_owned());
        }
    };
    // The signed-in avatar is needed in the account rail even if it is not
    // part of the first visible conversation rows.
    let current_user_key =
        crate::infrastructure::remote::teams::profile_photo_key(&bootstrap.profile.id);
    if let Some(photo) = profiles
        .get(&current_user_key)
        .and_then(|profile| profile.get("photo"))
        .and_then(serde_json::Value::as_str)
    {
        add_source(Some(photo));
    }
    for chat in visible_chats {
        if chat.has_custom_avatar
            && let Some(photo) = custom_avatars
                .get(&chat.id)
                .and_then(serde_json::Value::as_str)
        {
            add_source(Some(photo));
        }
        for member in chat.avatar_members.iter().take(4) {
            let key = crate::infrastructure::remote::teams::profile_photo_key(&member.user_id);
            let photo = profiles
                .get(&key)
                .and_then(|profile| profile.get("photo"))
                .and_then(serde_json::Value::as_str);
            add_source(photo);
        }
    }
    sources
}

fn decode_startup_avatar(source: &str) -> Option<Arc<gpui::RenderImage>> {
    const MAX_ENCODED_BYTES: usize = 1024 * 1024;
    const MAX_DECODED_BYTES: u64 = 2 * 1024 * 1024;
    const MAX_DIMENSION: u32 = 512;
    const OUTPUT_DIMENSION: u32 = 64;

    let bytes = if let Some(data) = source.strip_prefix("data:") {
        let (header, payload) = data.split_once(',')?;
        if !header
            .split(';')
            .any(|part| part.trim().eq_ignore_ascii_case("base64"))
            || payload.len() > MAX_ENCODED_BYTES
        {
            return None;
        }
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD
            .decode(payload.trim())
            .ok()?
    } else {
        crate::infrastructure::local::avatar_cache::read_cached_avatar_file_url(source)?
    };
    if bytes.is_empty() || bytes.len() as u64 > MAX_DECODED_BYTES {
        return None;
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(MAX_DECODED_BYTES);
    reader.limits(limits);
    let decoded = reader.decode().ok()?;
    let mut pixels = decoded
        .resize_to_fill(
            OUTPUT_DIMENSION,
            OUTPUT_DIMENSION,
            image::imageops::FilterType::Triangle,
        )
        .to_rgba8();
    // GPUI's RenderImage stores pixels in BGRA order. The standard image
    // loader performs this conversion before creating a RenderImage; keep the
    // startup avatar fast path visually identical by swapping red and blue.
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Some(Arc::new(gpui::RenderImage::new([image::Frame::new(
        pixels,
    )])))
}

fn startup_auth_error(error: AppError) -> AuthError {
    AuthError {
        code: if error.code == "auth_required" {
            "auth_required"
        } else {
            "startup_data"
        },
        message: error.message,
    }
}

fn start_presence_refresh(
    auth: AuthService,
    engine: MessageEngine<StartupData>,
    ui_dispatcher: backend_model::UiDispatcher,
    startup_generation: Arc<AtomicU64>,
    expected_generation: u64,
    mut presence_ids: Vec<String>,
    current_presence_user_id: Option<String>,
    operation: String,
) -> tokio::task::JoinHandle<()> {
    use crate::infrastructure::remote::teams_presence;

    if let Some(user_id) = current_presence_user_id.as_deref() {
        let key = teams_presence::normalize_id(user_id);
        presence_ids.retain(|id| id != &key);
    }
    tokio::spawn(async move {
        if startup_generation.load(Ordering::Acquire) != expected_generation {
            return;
        }
        if let Some(user_id) = current_presence_user_id.as_deref()
            && let Ok(Some(cached)) = engine.cached_profile_card(user_id.to_owned()).await
            && serde_json::from_str::<serde_json::Value>(&cached)
                .ok()
                .and_then(|value| {
                    value
                        .get("id")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned)
                })
                .is_some_and(|cached_id| {
                    teams_presence::normalize_id(&cached_id)
                        == teams_presence::normalize_id(user_id)
                })
        {
            let generation = startup_generation.clone();
            let _ = ui_dispatcher.queue(move |mut object| {
                if generation.load(Ordering::Acquire) == expected_generation {
                    object.as_mut().set_account_presence_json(cached);
                }
            });
        }
        crate::startup_trace::event(
            "remote_sync_started",
            expected_generation,
            &operation,
            &format!(
                "entity=presence requested={}",
                presence_ids.len() + usize::from(current_presence_user_id.is_some()),
            ),
        );
        let publish = |snapshots, source| {
            publish_presence_snapshots(
                &engine,
                &ui_dispatcher,
                &startup_generation,
                expected_generation,
                &operation,
                snapshots,
                source,
            )
        };
        let peers = async {
            for ids in presence_ids.chunks(teams_presence::MAX_LOOKUP_IDS) {
                if startup_generation.load(Ordering::Acquire) != expected_generation {
                    break;
                }
                match teams_presence::lookup(&auth, ids).await {
                    Ok(snapshots) => publish(snapshots, "contacts").await,
                    Err(error) => {
                        eprintln!("[teams-presence] lookup failed: {error}");
                        break;
                    }
                }
            }
        };
        let account = async {
            if let Some(user_id) = current_presence_user_id.as_deref() {
                match teams_presence::current_user_presence(&auth, user_id).await {
                    Ok(snapshot) => {
                        publish(vec![snapshot.clone()], "account").await;
                        let mut details = teams_presence::profile_card_presence(&auth, user_id)
                            .await
                            .unwrap_or_else(|_| serde_json::json!({}));
                        if let Some(fields) = details.as_object_mut() {
                            fields.insert("id".to_owned(), serde_json::json!(user_id));
                            fields.insert(
                                "availability".to_owned(),
                                serde_json::json!(snapshot.availability),
                            );
                            fields.insert(
                                "activity".to_owned(),
                                serde_json::json!(snapshot.activity),
                            );
                            fields.insert(
                                "outOfOffice".to_owned(),
                                serde_json::json!(snapshot.out_of_office),
                            );
                        }
                        let serialized = details.to_string();
                        if let Err(error) = engine
                            .save_profile_card(user_id.to_owned(), serialized.clone())
                            .await
                        {
                            eprintln!(
                                "[teams-presence] account state cache write failed: {}",
                                error.code
                            );
                        }
                        let generation = startup_generation.clone();
                        let _ = ui_dispatcher.queue(move |mut object| {
                            if generation.load(Ordering::Acquire) == expected_generation {
                                object.as_mut().set_account_presence_json(serialized);
                            }
                        });
                    }
                    Err(error) => eprintln!("[teams-presence] account status failed: {error}"),
                }
            }
        };
        tokio::join!(peers, account);
    })
}

#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
async fn publish_presence_snapshots(
    engine: &MessageEngine<StartupData>,
    ui_dispatcher: &backend_model::UiDispatcher,
    startup_generation: &Arc<AtomicU64>,
    expected_generation: u64,
    operation: &str,
    snapshots: Vec<crate::infrastructure::local::database::CachedPresence>,
    source: &str,
) {
    if snapshots.is_empty() || startup_generation.load(Ordering::Acquire) != expected_generation {
        return;
    }
    let known = snapshots
        .iter()
        .filter(|row| {
            crate::infrastructure::remote::teams_presence::is_known_availability(&row.availability)
        })
        .count();
    crate::startup_trace::event(
        "remote_sync_completed",
        expected_generation,
        operation,
        &format!(
            "entity=presence source={source} received={} known={known}",
            snapshots.len()
        ),
    );
    let payload = crate::startup_data::presence_updates_json(&snapshots);
    let generation = startup_generation.clone();
    let _ = ui_dispatcher.queue(move |mut object| {
        if generation.load(Ordering::Acquire) == expected_generation {
            object.as_mut().queue_chat_presence_updates(payload);
        }
    });
    if let Err(error) = engine.save_presence(snapshots).await {
        eprintln!("[teams-presence] cache write failed: {}", error.code);
    }
}

/// Re-lê do banco as fotos já persistidas e republica perfis + foto do
struct StartupPlan {
    // Only stale cache entries need a one-shot HTTP refresh.
    initial_presence_ids: Vec<String>,
    // Realtime must watch every identity rendered in the first chat page,
    // even when its cached presence is still fresh.
    presence_watch_ids: Vec<String>,
    user_id: String,
    ui_snapshot_applied: Option<Arc<crate::application::bootstrap::StartupUiReadinessBarrier>>,
}

#[derive(Clone)]
pub(crate) struct RealtimeRuntimeContext {
    pub(crate) authz_cache: crate::infrastructure::remote::teams::AuthzRegionCache,
    pub(crate) realtime_hub: Arc<
        std::sync::Mutex<Option<crate::infrastructure::remote::teams_realtime::RealtimeHubHandle>>,
    >,
    pub(crate) presence_manager:
        Arc<std::sync::Mutex<crate::application::presence_manager::PresenceManager>>,
    pub(crate) active_incoming_ring:
        Arc<tokio::sync::Mutex<crate::application::incoming_calls::IncomingCallRegistry>>,
    pub(crate) startup_data: StartupData,
    pub(crate) database: Option<Database>,
    pub(crate) reminder_notify: Arc<tokio::sync::Notify>,
    pub(crate) calendar_sync_coordinator: CalendarSyncCoordinator,
    pub(crate) activity_feed_snapshot:
        Arc<tokio::sync::Mutex<crate::application::activity_badge::ActivityFeedSnapshot>>,
    pub(crate) other_device_call_tracker:
        Arc<tokio::sync::Mutex<crate::application::other_device_call::OtherDeviceCallTracker>>,
    pub(crate) live_meeting_monitor:
        Arc<tokio::sync::Mutex<crate::application::live_meeting_monitor::LiveMeetingMonitor>>,
}

/// Coordinates calendar cursor syncs at the application boundary. The gate
/// spans cursor read, remote delta fetch and local apply; the revision lets
/// independent range requests detect a delta/reset that won the race.
#[derive(Clone, Default)]
pub(crate) struct CalendarSyncCoordinator {
    gate: Arc<tokio::sync::Mutex<()>>,
    revision: Arc<AtomicU64>,
}

impl CalendarSyncCoordinator {
    pub(crate) async fn lock(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.gate.lock().await
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    pub(crate) fn record_delta_or_reset(&self) {
        self.revision.fetch_add(1, Ordering::AcqRel);
    }
}

async fn cached_catalog_avatars(
    engine: &MessageEngine<StartupData>,
    chats: &[Conversation],
) -> (String, String) {
    let mut ids = crate::startup_data::chat_avatar_ids_all(chats);
    ids.extend(
        chats
            .iter()
            .filter(|chat| chat.has_custom_avatar)
            .map(|chat| format!("chat-avatar:{}", chat.id.to_ascii_lowercase())),
    );
    let photos = engine.cached_profile_photos(ids).await.unwrap_or_default();
    (
        crate::startup_data::chat_profiles_json(chats, &photos),
        crate::startup_data::chat_custom_avatars_json(chats, &photos),
    )
}

#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
async fn refresh_catalog_in_background(
    auth: AuthService,
    engine: MessageEngine<StartupData>,
    startup_data: StartupData,
    calendar_database: Option<Database>,
    ui_dispatcher: backend_model::UiDispatcher,
    startup_generation: Arc<AtomicU64>,
    expected_generation: u64,
    calendar_generation: Arc<AtomicU64>,
    selected_chat_id_state: Arc<std::sync::RwLock<String>>,
    selection_generation: Arc<AtomicU64>,
    background_sync_abort: Arc<std::sync::Mutex<Option<tokio::task::AbortHandle>>>,
    realtime_stop: Arc<std::sync::Mutex<Option<tokio::sync::watch::Sender<bool>>>>,
    realtime_ctx: RealtimeRuntimeContext,
    startup_plan: StartupPlan,
) {
    let StartupPlan {
        initial_presence_ids,
        presence_watch_ids,
        user_id: startup_user_id,
        ui_snapshot_applied,
    } = startup_plan;
    let startup_operation = crate::startup_trace::next_operation("catalog-startup");
    if startup_generation.load(Ordering::Acquire) != expected_generation {
        return;
    }
    // Start detecting active calls on other devices immediately at startup; it
    // does not depend on the initial UI projection barrier.
    {
        let us_auth = auth.clone();
        let us_http = crate::infrastructure::remote::shared_http_client();
        let us_engine = engine.clone();
        let us_user_id = startup_user_id.clone();
        let us_tracker = realtime_ctx.other_device_call_tracker.clone();
        let us_dispatcher = ui_dispatcher.clone();
        let us_generation = startup_generation.clone();
        tokio::spawn(async move {
            reconcile_other_device_calls(
                us_auth,
                us_http,
                us_engine,
                Some(us_user_id),
                us_tracker,
                us_dispatcher,
                us_generation,
                expected_generation,
            )
            .await;
        });
    }
    if let Some(barrier) = ui_snapshot_applied {
        let waiting_started = std::time::Instant::now();
        barrier.wait_for(expected_generation).await;
        if startup_generation.load(Ordering::Acquire) != expected_generation {
            return;
        }
        crate::startup_trace::event(
            "startup_projection_barrier_released",
            expected_generation,
            &startup_operation,
            &format!("wait_us={}", waiting_started.elapsed().as_micros()),
        );
    }
    // Register realtime before starting catalog reconciliation. A subsequent
    // local read catches events that arrive during registration, and the
    // durable inbox preserves frames received before an interruption.
    let realtime_auth = auth.clone();
    let realtime_engine = engine.clone();
    let realtime_dispatcher = ui_dispatcher.clone();
    let realtime_generation = startup_generation.clone();
    let realtime_selected = selected_chat_id_state.clone();
    let realtime_selection = selection_generation.clone();
    let realtime_presence = presence_watch_ids;
    let realtime_context = realtime_ctx.clone();
    let realtime_connection = tokio::spawn(async move {
        if realtime_generation.load(Ordering::Acquire) != expected_generation {
            return false;
        }
        start_realtime_listener(
            realtime_auth,
            realtime_engine,
            realtime_dispatcher,
            realtime_generation,
            expected_generation,
            realtime_selected,
            realtime_selection,
            realtime_presence,
            realtime_stop,
            realtime_context,
        )
        .await
    });
    let handoff_started = std::time::Instant::now();
    let handoff_result =
        tokio::time::timeout(STARTUP_REALTIME_HANDOFF_BUDGET, realtime_connection).await;
    let realtime_ready = matches!(&handoff_result, Ok(Ok(true)));
    if !realtime_ready {
        eprintln!("[teams-realtime] startup reconciliation continues without confirmed transport");
    }
    if startup_generation.load(Ordering::Acquire) != expected_generation {
        return;
    }
    crate::startup_trace::event(
        "startup_realtime_handoff",
        expected_generation,
        &startup_operation,
        &format!(
            "transport_ready={realtime_ready} wait_timed_out={} continuity_verified=false wait_us={}",
            handoff_result.is_err(),
            handoff_started.elapsed().as_micros()
        ),
    );
    // The main window is already backed by a complete local snapshot. These
    // network refreshes begin only after the first local projection is
    // installed. They never control the first-window readiness barrier.
    let activity_auth = auth.clone();
    let activity_authz = realtime_ctx.authz_cache.clone();
    let activity_data = startup_data.clone();
    let activity_db = calendar_database.clone();
    let activity_state = realtime_ctx.activity_feed_snapshot.clone();
    let activity_dispatcher = ui_dispatcher.clone();
    let activity_generation = startup_generation.clone();
    drop(tokio::spawn(async move {
        sync_activity_feed_and_publish(
            &activity_auth,
            &activity_authz,
            &activity_data,
            activity_db.as_ref(),
            &activity_state,
            &activity_dispatcher,
            &activity_generation,
            expected_generation,
        )
        .await;
    }));
    let identity_data = startup_data.clone();
    let identity_database = calendar_database.clone();
    let identity_dispatcher = ui_dispatcher.clone();
    let identity_generation = startup_generation.clone();
    let expected_user_id = startup_user_id.clone();
    drop(tokio::spawn(async move {
        if identity_generation.load(Ordering::Acquire) != expected_generation {
            return;
        }
        match identity_data.fetch_current_user_profile().await {
            Ok(profile) if crate::domain::message::same_user(&profile.id, &expected_user_id) => {
                if let Some(database) = identity_database
                    && let Err(error) = database.save_current_user_profile(profile.clone()).await
                {
                    eprintln!(
                        "[startup-identity] profile cache write failed: {}",
                        error.code
                    );
                }
                let payload = serde_json::to_string(&profile).unwrap_or_else(|_| "{}".into());
                let generation = identity_generation.clone();
                let _ = identity_dispatcher.queue(move |mut backend| {
                    if generation.load(Ordering::Acquire) == expected_generation {
                        backend.as_mut().set_profile_json(payload);
                    }
                });
                crate::startup_trace::event(
                    "remote_sync_completed",
                    expected_generation,
                    "identity-refresh",
                    "entity=current_user_profile identity_matches_binding=true",
                );
            }
            Ok(_) => crate::startup_trace::event(
                "remote_sync_rejected",
                expected_generation,
                "identity-refresh",
                "entity=current_user_profile reason=account_binding_mismatch",
            ),
            Err(error) => crate::startup_trace::event(
                "remote_sync_failed",
                expected_generation,
                "identity-refresh",
                &format!("entity=current_user_profile code={}", error.code),
            ),
        }
    }));
    let initial_presence_set = initial_presence_ids.iter().cloned().collect::<HashSet<_>>();
    let account_presence_in_initial_batch = initial_presence_set
        .contains(&crate::infrastructure::remote::teams_presence::normalize_id(&startup_user_id));
    if !initial_presence_ids.is_empty() {
        drop(start_presence_refresh(
            auth.clone(),
            engine.clone(),
            ui_dispatcher.clone(),
            startup_generation.clone(),
            expected_generation,
            initial_presence_ids,
            account_presence_in_initial_batch.then_some(startup_user_id.clone()),
            crate::startup_trace::next_operation("presence-startup"),
        ));
    }
    // Warm the current calendar grid after session restore. The task publishes
    // the local snapshot immediately, then revalidates it against Graph.
    if let Some(database) = calendar_database {
        let data = startup_data.clone();
        let calendar_auth = auth.clone();
        let calendar_authz_cache = realtime_ctx.authz_cache.clone();
        let live_meeting_monitor = realtime_ctx.live_meeting_monitor.clone();
        let qt = ui_dispatcher.clone();
        let generation = startup_generation.clone();
        let calendar_generation = calendar_generation.clone();
        let calendar_sync_coordinator = realtime_ctx.calendar_sync_coordinator.clone();
        let reminder_notify = realtime_ctx.reminder_notify.clone();
        drop(tokio::spawn(async move {
            preload_startup_calendar(
                &calendar_auth,
                &data,
                &database,
                &qt,
                &generation,
                expected_generation,
                &calendar_generation,
                &calendar_sync_coordinator,
                &reminder_notify,
                &calendar_authz_cache,
                &live_meeting_monitor,
            )
            .await;
        }));
    }

    let cached_sections = engine.cached_chat_sections().await.ok().flatten();
    if crate::startup_trace::enabled() {
        let sections_json = cached_sections
            .as_ref()
            .and_then(|sections| serde_json::to_string(sections).ok())
            .unwrap_or_else(|| "[]".into());
        let (section_count, favorite_members, conversation_members, custom_members) =
            crate::startup_trace::section_counts(&sections_json);
        crate::startup_trace::event(
            "local_sections_loaded",
            expected_generation,
            &startup_operation,
            &format!(
                "section_count={section_count} favorite_members={favorite_members} conversation_members={conversation_members} custom_members={custom_members}"
            ),
        );
    }
    if let Some(sections) = cached_sections.as_ref() {
        let payload = serde_json::to_string(sections).unwrap_or_else(|_| "[]".into());
        let generation = startup_generation.clone();
        let _ = ui_dispatcher.queue(move |mut object| {
            if generation.load(Ordering::Acquire) == expected_generation {
                object
                    .as_mut()
                    .set_chat_sections_json(String::from(payload));
            }
        });
    }
    // Refresh remote folder membership alongside the remaining catalog pages.
    let remote_section_data = startup_data.clone();
    let remote_sections_task =
        tokio::spawn(async move { remote_section_data.chat_sections().await });

    // Reuse account and conversation metadata for the remaining background
    // presence work and for the avatar requests.
    let current_user_profile = engine.cached_current_user_profile().await.ok().flatten();
    let photo_account_id = engine.local_account_id().await.ok().flatten();
    let current_user_id = current_user_profile
        .as_ref()
        .map(|profile| profile.id.clone())
        .or_else(|| photo_account_id.clone());
    let current_user_photo_id = current_user_id.as_deref().map(|id| {
        id.trim()
            .strip_prefix("8:orgid:")
            .unwrap_or(id.trim())
            .to_ascii_lowercase()
    });
    let local_cached_conversations = engine
        .list_cached_chats()
        .await
        .map(|page| page.items)
        .unwrap_or_default();
    // A foto do usuário logado tem uma requisição isolada. Ela começa antes
    // da paginação do catálogo e nunca aguarda as fotos dos participantes.
    if let Some(user_id) = current_user_id.clone() {
        let photo_engine = engine.clone();
        let photo_data = startup_data.clone();
        let photo_account = photo_account_id.clone();
        let photo_dispatcher = ui_dispatcher.clone();
        let photo_generation = startup_generation.clone();
        tokio::spawn(async move {
            let operation = crate::startup_trace::next_operation("current-user-avatar");
            let started = std::time::Instant::now();
            if photo_generation.load(Ordering::Acquire) != expected_generation {
                return;
            }
            let photo_key = crate::infrastructure::remote::teams::profile_photo_key(&user_id);
            if let Some(Some(photo)) = photo_engine
                .cached_profile_photos(vec![photo_key.clone()])
                .await
                .ok()
                .and_then(|photos| photos.get(&photo_key).cloned())
            {
                let _ = photo_dispatcher.queue(move |mut object| {
                    if photo_generation.load(Ordering::Acquire) == expected_generation {
                        object.as_mut().set_current_user_photo(photo);
                    }
                });
                return;
            }
            crate::startup_trace::event(
                "avatar.http",
                expected_generation,
                &operation,
                "source=current_user_photo result=request_started",
            );
            let fetched = photo_data
                .current_user_avatar_photo_for_account(&user_id)
                .await;
            if photo_generation.load(Ordering::Acquire) != expected_generation {
                return;
            }
            match fetched {
                Ok(Some(photo)) => {
                    let cache = [(photo_key, Some(photo.clone()))]
                        .into_iter()
                        .collect::<HashMap<_, _>>();
                    let persisted = if let Some(account_id) = photo_account {
                        photo_engine
                            .save_account_profile_photos(account_id, cache)
                            .await
                    } else {
                        photo_engine.save_profile_photos(cache).await
                    };
                    if let Err(error) = persisted {
                        eprintln!(
                            "[chat-avatar] current user photo cache failed: {}",
                            error.code
                        );
                    }
                    crate::startup_trace::event(
                        "avatar.http",
                        expected_generation,
                        &operation,
                        &format!(
                            "source=current_user_photo result=resolved elapsed_us={}",
                            started.elapsed().as_micros()
                        ),
                    );
                    let photo_update_id = user_id
                        .trim()
                        .strip_prefix("8:orgid:")
                        .unwrap_or(user_id.trim())
                        .to_ascii_lowercase();
                    let profile_update_json = crate::startup_data::chat_profile_photo_updates_json(
                        &[(photo_update_id, Some(photo.clone()))]
                            .into_iter()
                            .collect(),
                    );
                    let refresh_generation = photo_generation.clone();
                    let _ = photo_dispatcher.queue(move |mut object| {
                        if refresh_generation.load(Ordering::Acquire) == expected_generation {
                            object.as_mut().set_current_user_photo(photo);
                            if profile_update_json != "{}" {
                                object
                                    .as_mut()
                                    .queue_chat_profile_updates(profile_update_json);
                            }
                        }
                    });
                }
                Ok(None) => crate::startup_trace::event(
                    "avatar.http",
                    expected_generation,
                    &operation,
                    &format!(
                        "source=current_user_photo result=absent elapsed_us={}",
                        started.elapsed().as_micros()
                    ),
                ),
                Err(error) => eprintln!(
                    "[chat-avatar] current user photo failed code={} elapsed_ms={}",
                    error.code,
                    started.elapsed().as_millis()
                ),
            }
        });
    }
    let local_presence_ids = crate::startup_data::chat_presence_ids_with_current_user(
        &local_cached_conversations,
        current_user_id.as_deref(),
    );
    let startup_local_presence_ids = local_presence_ids.iter().cloned().collect::<HashSet<_>>();
    let remaining_ids = local_presence_ids
        .into_iter()
        .filter(|id| !initial_presence_set.contains(id))
        .collect::<Vec<_>>();
    if !remaining_ids.is_empty() {
        drop(start_presence_refresh(
            auth.clone(),
            engine.clone(),
            ui_dispatcher.clone(),
            startup_generation.clone(),
            expected_generation,
            remaining_ids,
            current_user_id
                .clone()
                .filter(|_| !account_presence_in_initial_batch),
            crate::startup_trace::next_operation("presence-local-cache"),
        ));
    }
    let catalog_deadline = tokio::time::Instant::now() + STARTUP_CATALOG_DEADLINE;
    crate::startup_trace::event(
        "remote_sync_started",
        expected_generation,
        &startup_operation,
        "entity=chat_catalog",
    );
    let mut pages_loaded = 0;
    let mut catalog_has_more = true;
    let mut catalog_issue = None;
    let mut remote_conversations: Vec<Conversation> = Vec::new();
    let mut catalog_row_identity = HashMap::<String, (String, String)>::new();
    while catalog_has_more && pages_loaded < STARTUP_CATALOG_PAGE_LIMIT {
        if startup_generation.load(Ordering::Acquire) != expected_generation {
            return;
        }
        let result = if pages_loaded == 0 {
            retry_startup_catalog_request(|| engine.refresh_chats(), catalog_deadline).await
        } else {
            retry_startup_catalog_request(|| engine.load_more_chats(), catalog_deadline).await
        };
        match result {
            Ok(page) => {
                pages_loaded += 1;
                let has_more = page.has_more;
                let page_count = page.items.len();
                catalog_has_more = has_more;
                if crate::startup_trace::enabled() {
                    let mut direct_rows = 0usize;
                    let mut direct_missing_peer = 0usize;
                    let mut direct_title_peer_mismatch = 0usize;
                    let mut direct_contains_account = 0usize;
                    let mut duplicate_rows = 0usize;
                    let mut duplicate_identity_conflicts = 0usize;
                    for chat in &page.items {
                        if chat.chat_type == "oneOnOne" {
                            direct_rows += 1;
                            let member_peer = chat.avatar_members.first();
                            let peer_name = chat
                                .avatar_members
                                .first()
                                .and_then(|member| member.display_name.as_deref())
                                .map(str::trim)
                                .filter(|name| !name.is_empty());
                            if peer_name.is_none() {
                                direct_missing_peer += 1;
                            } else if peer_name
                                .is_some_and(|name| !chat.title.trim().eq_ignore_ascii_case(name))
                            {
                                direct_title_peer_mismatch += 1;
                            }
                            if chat.avatar_members.iter().any(|member| {
                                crate::domain::message::same_user(&member.user_id, &startup_user_id)
                            }) {
                                direct_contains_account += 1;
                            }
                            let id_peer = chat
                                .id
                                .strip_prefix("19:")
                                .and_then(|value| value.strip_suffix("@unq.gbl.spaces"))
                                .and_then(|pair| pair.split_once('_'))
                                .and_then(|(left, right)| {
                                    if crate::domain::message::same_user(left, &startup_user_id) {
                                        Some(right)
                                    } else if crate::domain::message::same_user(
                                        right,
                                        &startup_user_id,
                                    ) {
                                        Some(left)
                                    } else {
                                        None
                                    }
                                });
                            let id_peer_match = match (id_peer, member_peer) {
                                (Some(id_peer), Some(member_peer)) => {
                                    if crate::domain::message::same_user(
                                        id_peer,
                                        &member_peer.user_id,
                                    ) {
                                        "true"
                                    } else {
                                        "false"
                                    }
                                }
                                _ => "unknown",
                            };
                            crate::startup_trace::event(
                                "chat_catalog_direct_identity",
                                expected_generation,
                                &startup_operation,
                                &format!(
                                    "chat_hash={} title_hash={} peer_hash={} id_peer_match={} title_peer_match={}",
                                    crate::startup_trace::short_hash(&chat.id),
                                    crate::startup_trace::short_hash(&chat.title),
                                    member_peer.map_or_else(
                                        || "none".to_owned(),
                                        |member| {
                                            crate::startup_trace::short_hash(&member.user_id)
                                        }
                                    ),
                                    id_peer_match,
                                    peer_name.is_some_and(|name| {
                                        chat.title.trim().eq_ignore_ascii_case(name)
                                    })
                                ),
                            );
                        }
                        let title_hash = crate::startup_trace::short_hash(&chat.title);
                        let preview_hash = crate::startup_trace::short_hash(&chat.preview);
                        if let Some((previous_title, previous_preview)) =
                            catalog_row_identity.get(&chat.id)
                        {
                            duplicate_rows += 1;
                            if previous_title != &title_hash || previous_preview != &preview_hash {
                                duplicate_identity_conflicts += 1;
                            }
                        } else {
                            catalog_row_identity
                                .insert(chat.id.clone(), (title_hash, preview_hash));
                        }
                    }
                    crate::startup_trace::event(
                        "chat_catalog_page_integrity",
                        expected_generation,
                        &startup_operation,
                        &format!(
                            "page={pages_loaded} rows={page_count} direct_rows={direct_rows} direct_missing_peer={direct_missing_peer} direct_title_peer_mismatch={direct_title_peer_mismatch} direct_contains_account={direct_contains_account} duplicate_rows={duplicate_rows} duplicate_identity_conflicts={duplicate_identity_conflicts} unique_rows={}",
                            catalog_row_identity.len()
                        ),
                    );
                }
                let rows = conversations_json(&page.items);
                // The remote endpoint returns a partial page. Keep the local
                // base intact and merge each bounded page into the projection.
                let (hidden_ids, (profiles, custom), unread_count) = tokio::join!(
                    engine.hidden_chat_ids(),
                    cached_catalog_avatars(&engine, &page.items),
                    engine.unread_non_muted_chat_count(),
                );
                let unread_count = unread_count.ok();
                remote_conversations.extend(page.items);
                let generation = startup_generation.clone();
                let _ = ui_dispatcher.queue(move |mut backend| {
                    if generation.load(Ordering::Acquire) != expected_generation {
                        return;
                    }
                    if let Ok(ids) = hidden_ids {
                        backend.as_mut().set_hidden_chat_ids(ids);
                    }
                    if let Some(count) = unread_count {
                        backend.as_mut().set_chat_unread_count(count);
                    }
                    backend.as_mut().set_next_conversations_json(rows);
                    backend.as_mut().queue_chat_profile_updates(profiles);
                    backend.as_mut().queue_chat_custom_avatar_updates(custom);
                    backend.as_mut().set_has_more_chats(has_more);
                });
                crate::startup_trace::event(
                    "remote_sync_completed",
                    expected_generation,
                    &startup_operation,
                    &format!(
                        "entity=chat_catalog page={pages_loaded} count={page_count} has_more={has_more}",
                    ),
                );
            }
            Err(error) => {
                tracing::warn!(
                    target: "superior_teams::chat_catalog",
                    event = "startup_refresh_stopped",
                    code = %error.code,
                    detail = %error.message,
                    "[chat-catalog] startup refresh stopped code={} detail={}",
                    error.code,
                    error.message,
                );
                eprintln!(
                    "[chat-catalog] startup refresh stopped code={} detail={}",
                    error.code, error.message
                );
                let issue = error.ui_issue_json();
                catalog_issue = Some(issue.clone());
                catalog_has_more = false;
                let generation = startup_generation.clone();
                let _ = ui_dispatcher.queue(move |mut backend| {
                    if generation.load(Ordering::Acquire) == expected_generation {
                        backend.as_mut().set_startup_error(issue);
                    }
                });
                break;
            }
        }
    }
    let has_more = catalog_has_more || engine.has_more_cached_chats().await;
    let mut conversations = if pages_loaded > 0 {
        remote_conversations
    } else if !local_cached_conversations.is_empty() {
        local_cached_conversations
    } else {
        engine.list_all_cached_chats().await.unwrap_or_default()
    };
    let selected_chat_id = selected_chat_id_state
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let mut extra_selected_conversations: Vec<Conversation> = Vec::new();
    if !selected_chat_id.is_empty()
        && !conversations.iter().any(|chat| chat.id == selected_chat_id)
        && let Ok(Some(selected)) = engine.cached_chat(selected_chat_id.clone()).await
        && !engine
            .chat_is_hidden(selected.id.clone())
            .await
            .unwrap_or(true)
    {
        extra_selected_conversations.push(selected.clone());
        conversations.push(selected);
    }
    let avatar_ids = crate::startup_data::chat_avatar_ids_with_current_user(
        &conversations,
        current_user_id.as_deref(),
    );
    let presence_ids = crate::startup_data::chat_presence_ids_with_current_user(
        &conversations,
        current_user_id.as_deref(),
    );
    let additional_presence_ids = presence_ids
        .iter()
        .filter(|id| {
            !startup_local_presence_ids.contains(*id) && !initial_presence_set.contains(*id)
        })
        .cloned()
        .collect::<Vec<_>>();
    if !additional_presence_ids.is_empty() {
        drop(start_presence_refresh(
            auth.clone(),
            engine.clone(),
            ui_dispatcher.clone(),
            startup_generation.clone(),
            expected_generation,
            additional_presence_ids,
            None,
            crate::startup_trace::next_operation("presence-catalog-delta"),
        ));
    }
    let mut lookup_avatar_ids = avatar_ids.clone();
    if let Some(current_user_photo_id) = current_user_photo_id
        .as_ref()
        .filter(|id| uuid::Uuid::parse_str(id).is_ok())
        && !lookup_avatar_ids.contains(current_user_photo_id)
    {
        lookup_avatar_ids.push(current_user_photo_id.clone());
    }
    let cached_photos = engine
        .cached_profile_photos(lookup_avatar_ids.clone())
        .await
        .unwrap_or_default();
    let chats_with_members = conversations
        .iter()
        .filter(|chat| !chat.avatar_members.is_empty())
        .count();
    let chats_with_custom_avatar = conversations
        .iter()
        .filter(|chat| chat.has_custom_avatar)
        .count();
    crate::startup_trace::event(
        "avatar_cache_lookup",
        expected_generation,
        &startup_operation,
        &format!(
            "avatar_ids={} remote_batch={} cached_rows={} chats={} chats_with_members={} chats_custom={}",
            lookup_avatar_ids.len(),
            avatar_ids.len(),
            cached_photos.len(),
            conversations.len(),
            chats_with_members,
            chats_with_custom_avatar
        ),
    );
    let cached_presence = engine
        .cached_presence(presence_ids.clone())
        .await
        .unwrap_or_default();
    let cached_presence_updates = crate::startup_data::presence_updates_json(&cached_presence);
    let cached_known_presence_count = cached_presence
        .iter()
        .filter(|snapshot| {
            !matches!(
                snapshot.availability.trim().to_ascii_lowercase().as_str(),
                "" | "unknown" | "presenceunknown"
            )
        })
        .count();
    let cached_current_user_photo = current_user_photo_id
        .as_deref()
        .and_then(|id| cached_photos.get(id))
        .and_then(Option::as_deref)
        .unwrap_or_default()
        .to_owned();
    let missing_photo_ids = avatar_ids
        .iter()
        // A missing current-user photo is retried every startup. This mirrors
        // the Tauri profile-photo loader, which does not treat a null `/me`
        // response as a durable cache hit and then tries `/users/{id}/photo`.
        .filter(|id| {
            !cached_photos.contains_key(*id)
                || (current_user_photo_id.as_deref() == Some(id.as_str())
                    && cached_photos.get(*id).and_then(Option::as_ref).is_none())
        })
        .cloned()
        .collect::<Vec<_>>();
    let account_photo_hydration_complete = match photo_account_id.as_ref() {
        Some(account_id) => engine
            .account_profile_photo_hydration_complete(account_id.clone())
            .await
            .unwrap_or(false),
        None => true,
    };
    // The first account hydration seeds the local photo cache from Graph.
    // Later launches request only participant IDs not already cached here.
    let photo_ids_to_hydrate = if account_photo_hydration_complete {
        missing_photo_ids
    } else {
        avatar_ids.clone()
    };
    let (offline_conversations_json, offline_profiles_json, offline_custom_avatars_json) =
        if pages_loaded == 0 {
            let custom_keys = conversations
                .iter()
                .filter(|chat| chat.has_custom_avatar && chat.avatar_photo_ref.is_some())
                .map(|chat| format!("chat-avatar:{}", chat.id.to_ascii_lowercase()))
                .collect::<Vec<_>>();
            let custom_photos = if custom_keys.is_empty() {
                HashMap::new()
            } else {
                engine
                    .cached_profile_photos(custom_keys)
                    .await
                    .unwrap_or_default()
            };
            (
                Some(conversations_json(&conversations)),
                Some(crate::startup_data::chat_profiles_json_with_current_user(
                    &conversations,
                    &cached_photos,
                    current_user_profile.as_ref(),
                )),
                Some(crate::startup_data::chat_custom_avatars_json(
                    &conversations,
                    &custom_photos,
                )),
            )
        } else if !extra_selected_conversations.is_empty() {
            let (profiles, custom) =
                cached_catalog_avatars(&engine, &extra_selected_conversations).await;
            (
                Some(conversations_json(&extra_selected_conversations)),
                Some(profiles),
                Some(custom),
            )
        } else {
            (None, None, None)
        };
    crate::startup_trace::event(
        "normalization_completed",
        expected_generation,
        &startup_operation,
        &format!(
            "normalized_conversation_count={} profile_count={} presence_count={} cached_known_presence_count={} presence_requested_count={}",
            conversations.len(),
            cached_photos.len(),
            cached_presence.len(),
            cached_known_presence_count,
            presence_ids.len()
        ),
    );
    eprintln!(
        "[chat-catalog] startup publication rows={} has_more={}",
        conversations.len(),
        has_more
    );
    crate::startup_trace::event(
        "state_hydration_started",
        expected_generation,
        &startup_operation,
        &format!("conversation_count={}", conversations.len()),
    );
    let custom_avatar_ids = conversations
        .iter()
        .filter(|chat| chat.has_custom_avatar && chat.avatar_photo_ref.is_some())
        .map(|chat| chat.id.clone())
        .collect::<Vec<_>>();
    let custom_avatar_cache_keys = custom_avatar_ids
        .iter()
        .map(|id| format!("chat-avatar:{}", id.to_ascii_lowercase()))
        .collect::<Vec<_>>();
    let cached_custom_avatars = if custom_avatar_cache_keys.is_empty() {
        HashMap::new()
    } else {
        engine
            .cached_profile_photos(custom_avatar_cache_keys)
            .await
            .unwrap_or_default()
    };
    let current_photo_user_id = current_user_profile
        .as_ref()
        .map(|profile| profile.id.clone())
        .filter(|id| {
            uuid::Uuid::parse_str(id.trim().strip_prefix("8:orgid:").unwrap_or(id)).is_ok()
        });
    let engine_for_photo_refresh = engine.clone();
    let ui_dispatcher_for_photo_refresh = ui_dispatcher.clone();
    let startup_generation_for_photo_task = startup_generation.clone();
    let section_thread = ui_dispatcher.clone();
    let section_generation = startup_generation.clone();
    let section_engine = engine.clone();
    let section_startup_data = startup_data.clone();
    let section_known_ids = conversations
        .iter()
        .map(|chat| chat.id.clone())
        .collect::<HashSet<_>>();
    let section_presence_auth = auth.clone();
    let mut section_covered_presence_ids = startup_local_presence_ids;
    section_covered_presence_ids.extend(presence_ids.iter().cloned());
    section_covered_presence_ids.extend(initial_presence_set);
    drop(tokio::spawn(async move {
        let sections = match remote_sections_task.await {
            Ok(Ok(sections)) => sections,
            Ok(Err(error)) => {
                eprintln!("[chat-sections] refresh failed code={}", error.code);
                return;
            }
            Err(error) => {
                eprintln!("[chat-sections] refresh task failed: {error}");
                return;
            }
        };
        let section_counts =
            sections
                .iter()
                .fold((0usize, 0usize, 0usize), |mut counts, section| {
                    match section.kind {
                        crate::domain::chat_section::SectionKind::Favorites => counts.0 += 1,
                        crate::domain::chat_section::SectionKind::Conversations => counts.1 += 1,
                        crate::domain::chat_section::SectionKind::Custom => counts.2 += 1,
                        crate::domain::chat_section::SectionKind::MutedChats
                        | crate::domain::chat_section::SectionKind::MeetingChats => {}
                    }
                    counts
                });
        crate::startup_trace::event(
            "section_hydration_completed",
            expected_generation,
            &crate::startup_trace::next_operation("sections"),
            &format!(
                "section_count={} favorite_sections={} conversation_sections={} custom_sections={}",
                sections.len(),
                section_counts.0,
                section_counts.1,
                section_counts.2
            ),
        );
        eprintln!(
            "[chat-sections] favorites={} conversations={} custom={}",
            section_counts.0, section_counts.1, section_counts.2
        );
        if section_generation.load(Ordering::Acquire) != expected_generation {
            return;
        }
        let sections_json = serde_json::to_string(&sections).unwrap_or_else(|_| "[]".into());
        let section_total = sections.len();
        let section_memberships = sections
            .iter()
            .map(|section| section.chat_ids.len())
            .sum::<usize>();
        let sections_generation = section_generation.clone();
        let sections_thread = section_thread.clone();
        let _ = sections_thread.queue(move |mut object| {
            if sections_generation.load(Ordering::Acquire) == expected_generation {
                object
                    .as_mut()
                    .set_chat_sections_json(String::from(sections_json));
                object.as_mut().set_chat_sections_issue(String::from(""));
            }
        });
        crate::startup_trace::event(
            "section_snapshot_queued",
            expected_generation,
            &crate::startup_trace::next_operation("sections-ui"),
            &format!("section_count={section_total} membership_count={section_memberships}"),
        );
        if let Err(error) = section_engine.save_chat_sections(sections.clone()).await {
            // The remote snapshot is already queued for the UI. A local write
            // failure must not erase favorites/custom sections or prevent the
            // chats referenced by those sections from being hydrated.
            eprintln!(
                "[chat-sections] cache persistence failed code={}",
                error.code
            );
            crate::startup_trace::event(
                "section_cache_persist_failed",
                expected_generation,
                &crate::startup_trace::next_operation("sections-cache"),
                &format!("code={}", error.code),
            );
        }
        let assigned = sections
            .iter()
            .filter(|section| {
                section.kind != crate::domain::chat_section::SectionKind::Conversations
            })
            .flat_map(|section| section.chat_ids.iter().cloned())
            .collect::<Vec<_>>();
        let known = section_known_ids.clone();
        let missing = assigned
            .into_iter()
            .filter(|id| !known.contains(id))
            .collect::<Vec<_>>();
        let assigned_missing_count = missing.len();
        let favorites_has_self_chat = sections.iter().any(|section| {
            section.kind == crate::domain::chat_section::SectionKind::Favorites
                && section.chat_ids.iter().any(|id| id == "48:notes")
        });
        let custom_chat_count = sections
            .iter()
            .filter(|section| section.kind == crate::domain::chat_section::SectionKind::Custom)
            .map(|section| section.chat_ids.len())
            .sum::<usize>();
        eprintln!(
            "[chat-sections] assigned_missing={} custom_memberships={} favorites_self_chat={}",
            missing.len(),
            custom_chat_count,
            favorites_has_self_chat
        );
        let mut extra_chats: Vec<Conversation> = Vec::new();
        for batch in missing.chunks(6) {
            if section_generation.load(Ordering::Acquire) != expected_generation {
                return;
            }
            let result = match section_engine
                .load_section_chats(batch.to_vec(), true)
                .await
            {
                Ok(result) => result,
                Err(error) => {
                    eprintln!("[chat-sections] batch hydration failed code={}", error.code);
                    continue;
                }
            };
            if !result.unresolved_chat_ids.is_empty() {
                eprintln!(
                    "[chat-sections] unresolved conversations={}",
                    result.unresolved_chat_ids.len()
                );
            }
            for chat in result.items {
                if !section_known_ids.contains(&chat.id)
                    && !extra_chats.iter().any(|existing| existing.id == chat.id)
                {
                    extra_chats.push(chat);
                }
            }
        }
        let base_conversation_count = section_known_ids.len();
        if extra_chats.is_empty() {
            crate::startup_trace::event(
                "section_conversation_count",
                expected_generation,
                &crate::startup_trace::next_operation("section-projection"),
                &format!(
                    "base_count={} assigned_missing={} final_count={}",
                    base_conversation_count, assigned_missing_count, base_conversation_count
                ),
            );
            return;
        }
        let new_presence_ids = crate::startup_data::chat_presence_ids(&extra_chats)
            .into_iter()
            .filter(|id| !section_covered_presence_ids.contains(id))
            .collect::<Vec<_>>();
        let cached_section_presence = section_engine
            .cached_presence(new_presence_ids.clone())
            .await
            .unwrap_or_default();
        if !new_presence_ids.is_empty() {
            drop(start_presence_refresh(
                section_presence_auth,
                section_engine.clone(),
                section_thread.clone(),
                section_generation.clone(),
                expected_generation,
                new_presence_ids,
                None,
                crate::startup_trace::next_operation("presence-section-delta"),
            ));
        }
        let avatar_ids = crate::startup_data::chat_avatar_ids(&extra_chats);
        let cached_photos = section_engine
            .cached_profile_photos(avatar_ids.clone())
            .await
            .unwrap_or_default();
        let missing = avatar_ids
            .iter()
            .filter(|id| !cached_photos.contains_key(*id))
            .cloned()
            .collect::<Vec<_>>();
        let profiles_json = crate::startup_data::chat_profiles_json(&extra_chats, &cached_photos);
        let custom_keys = extra_chats
            .iter()
            .filter(|chat| chat.has_custom_avatar)
            .map(|chat| format!("chat-avatar:{}", chat.id.to_ascii_lowercase()))
            .collect::<Vec<_>>();
        let custom_cache = section_engine
            .cached_profile_photos(custom_keys.clone())
            .await
            .unwrap_or_default();
        let missing_custom = extra_chats
            .iter()
            .filter(|chat| {
                chat.has_custom_avatar
                    && custom_cache
                        .get(&format!("chat-avatar:{}", chat.id.to_ascii_lowercase()))
                        .and_then(Option::as_ref)
                        .is_none()
            })
            .cloned()
            .collect::<Vec<_>>();
        let custom_json =
            crate::startup_data::chat_custom_avatars_json(&extra_chats, &custom_cache);
        let rows_json = crate::startup_data::conversations_json(&extra_chats);
        let hidden_chat_ids = section_engine.hidden_chat_ids().await.ok();
        let presence_json = crate::startup_data::presence_updates_json(&cached_section_presence);
        crate::startup_trace::event(
            "section_conversation_count",
            expected_generation,
            &crate::startup_trace::next_operation("section-projection"),
            &format!(
                "base_count={} assigned_missing={} final_count={}",
                base_conversation_count,
                assigned_missing_count,
                base_conversation_count + extra_chats.len()
            ),
        );
        crate::startup_trace::row_update(
            "state_updated",
            expected_generation,
            &crate::startup_trace::next_operation("section-publish"),
            "remote_sections_hydration",
            &String::new(),
            &rows_json,
        );
        let publish_generation = section_generation.clone();
        let _ = section_thread.queue(move |mut object| {
            if publish_generation.load(Ordering::Acquire) == expected_generation {
                if let Some(ids) = hidden_chat_ids {
                    object.as_mut().set_hidden_chat_ids(ids);
                }
                object.as_mut().set_next_conversations_json(rows_json);
                object.as_mut().queue_chat_presence_updates(presence_json);
                object
                    .as_mut()
                    .queue_chat_profile_updates(String::from(profiles_json));
                object
                    .as_mut()
                    .queue_chat_custom_avatar_updates(String::from(custom_json));
            }
        });

        // Conversation rows must not wait for potentially dozens of photo
        // requests. Publish cached avatars above, then refresh the photos in
        // the background and update only the avatar properties.
        if !missing.is_empty() || !missing_custom.is_empty() {
            let photo_engine = section_engine.clone();
            let photo_startup_data = section_startup_data.clone();
            let photo_thread = section_thread.clone();
            let photo_generation = section_generation.clone();
            tokio::spawn(async move {
                if !missing.is_empty() {
                    if let Ok(fetched) = photo_startup_data.chat_avatar_photos(missing).await {
                        let _ = photo_engine.save_profile_photos(fetched).await;
                    }
                }
                if !missing_custom.is_empty() {
                    if let Ok(fetched) = photo_startup_data
                        .chat_custom_avatar_photos(&missing_custom)
                        .await
                    {
                        let fetched_cache = fetched
                            .into_iter()
                            .map(|(id, photo)| {
                                (format!("chat-avatar:{}", id.to_ascii_lowercase()), photo)
                            })
                            .collect::<std::collections::HashMap<_, _>>();
                        let _ = photo_engine.save_profile_photos(fetched_cache).await;
                    }
                }
                if photo_generation.load(Ordering::Acquire) != expected_generation {
                    return;
                }
                let photos = photo_engine
                    .cached_profile_photos(avatar_ids)
                    .await
                    .unwrap_or_default();
                let profiles_json = crate::startup_data::chat_profiles_json(&extra_chats, &photos);
                let custom_keys = extra_chats
                    .iter()
                    .filter(|chat| chat.has_custom_avatar)
                    .map(|chat| format!("chat-avatar:{}", chat.id.to_ascii_lowercase()))
                    .collect::<Vec<_>>();
                let custom_photos = photo_engine
                    .cached_profile_photos(custom_keys)
                    .await
                    .unwrap_or_default();
                let custom_json =
                    crate::startup_data::chat_custom_avatars_json(&extra_chats, &custom_photos);
                let update_generation = photo_generation.clone();
                let _ = photo_thread.queue(move |mut object| {
                    if update_generation.load(Ordering::Acquire) == expected_generation {
                        object
                            .as_mut()
                            .queue_chat_profile_updates(String::from(profiles_json));
                        object
                            .as_mut()
                            .queue_chat_custom_avatar_updates(String::from(custom_json));
                    }
                });
            });
        }
    }));
    let startup_generation_for_catalog = startup_generation.clone();
    let startup_operation_for_catalog = startup_operation.clone();
    let _ = ui_dispatcher.queue(move |mut object| {
        if startup_generation_for_catalog.load(Ordering::Acquire) != expected_generation {
            return;
        }
        if let Some(rows) = offline_conversations_json {
            object.as_mut().set_next_conversations_json(rows);
        }
        object
            .as_mut()
            .queue_chat_presence_updates(cached_presence_updates);
        if let Some(profiles) = offline_profiles_json {
            object.as_mut().queue_chat_profile_updates(profiles);
        }
        if !cached_current_user_photo.is_empty() {
            object
                .as_mut()
                .set_current_user_photo(String::from(cached_current_user_photo));
        }
        if let Some(custom) = offline_custom_avatars_json {
            object.as_mut().queue_chat_custom_avatar_updates(custom);
        }
        object.as_mut().set_has_more_chats(has_more);
        object
            .as_mut()
            .set_startup_error(catalog_issue.unwrap_or_default());
        crate::startup_trace::event(
            "state_hydration_completed",
            expected_generation,
            &startup_operation_for_catalog,
            &format!(
                "conversation_count={}",
                crate::startup_trace::row_count(object.conversations_json())
            ),
        );
    });

    if let Some(previous) = background_sync_abort
        .lock()
        .expect("background chat sync abort lock")
        .take()
    {
        previous.abort();
    }
    let background_task = start_chat_warmup_and_projection(
        engine.clone(),
        ui_dispatcher.clone(),
        startup_generation.clone(),
        expected_generation,
        selected_chat_id_state.clone(),
        selection_generation.clone(),
    );
    *background_sync_abort
        .lock()
        .expect("background chat sync abort lock") = Some(background_task.abort_handle());

    // Grupos chegam do catálogo sem `members`. O Tauri resolve o roster na
    // primeira vez que a linha aparece e persiste; aqui o preenchimento roda
    // em background, com concorrência limitada, para que as execuções
    // seguintes leiam tudo do banco. Não publica na UI: a linha visível usa o
    // caminho lazy existente, que passa a acertar o banco.
    {
        let fill_ids = conversations
            .iter()
            .filter(|chat| chat.avatar_members.is_empty())
            .map(|chat| chat.id.clone())
            .collect::<Vec<_>>();
        if !fill_ids.is_empty() {
            let fill_engine = engine.clone();
            let fill_generation = startup_generation.clone();
            let fill_expected = expected_generation;
            tokio::spawn(async move {
                use futures_util::StreamExt;
                futures_util::stream::iter(fill_ids)
                    .for_each_concurrent(6, |chat_id| {
                        let engine = fill_engine.clone();
                        let generation = fill_generation.clone();
                        async move {
                            if generation.load(Ordering::Acquire) != fill_expected {
                                return;
                            }
                            let _ = engine.chat_avatar_members(chat_id).await;
                            tokio::time::sleep(std::time::Duration::from_millis(40)).await;
                        }
                    })
                    .await;
            });
        }
    }

    let missing_custom_conversations = conversations
        .iter()
        .filter(|chat| {
            chat.has_custom_avatar
                && chat.avatar_photo_ref.is_some()
                && cached_custom_avatars
                    .get(&format!("chat-avatar:{}", chat.id.to_ascii_lowercase()))
                    .and_then(Option::as_ref)
                    .is_none()
        })
        .cloned()
        .collect::<Vec<_>>();
    if !missing_custom_conversations.is_empty() {
        let data = startup_data.clone();
        let engine = engine.clone();
        let qt = ui_dispatcher.clone();
        let generation = startup_generation.clone();
        let conversations = missing_custom_conversations;
        let custom_account_id = photo_account_id.clone();
        tokio::spawn(async move {
            let photos = match custom_account_id.as_deref() {
                Some(acct) => {
                    data.chat_custom_avatar_photos_to_disk(acct, &conversations)
                        .await
                }
                None => data.chat_custom_avatar_photos(&conversations).await,
            };
            let Ok(photos) = photos else { return };
            if generation.load(Ordering::Acquire) != expected_generation {
                return;
            }
            let cached = photos
                .iter()
                .map(|(id, photo)| {
                    (
                        format!("chat-avatar:{}", id.to_ascii_lowercase()),
                        photo.clone(),
                    )
                })
                .collect::<std::collections::HashMap<_, _>>();
            if engine.save_profile_photos(cached.clone()).await.is_err() {
                return;
            }
            let payload = crate::startup_data::chat_custom_avatars_json(&conversations, &cached);
            let _ = qt.queue(move |mut object| {
                if generation.load(Ordering::Acquire) == expected_generation {
                    object
                        .as_mut()
                        .queue_chat_custom_avatar_updates(String::from(payload));
                }
            });
        });
    }

    // A hidratação de avatares começa pelas primeiras linhas do catálogo.
    // Cada grupo publica o que resolveu sem atrasar a abertura da janela.
    let mut hydrate_set: std::collections::HashSet<String> =
        photo_ids_to_hydrate.into_iter().collect();
    if let Some(current_user_photo_id) = current_user_photo_id.as_deref() {
        // Own-photo requests run independently above; participant waves must
        // never hold the current-user avatar behind a slower peer request.
        hydrate_set.remove(current_user_photo_id);
    }
    let all_avatar_ids = crate::startup_data::chat_avatar_ids_all(&conversations);
    // App identities have a separate profile service. Resolve the first
    // visible app identities in their own task so slow human Graph photos can
    // never delay a bot icon update.
    let application_wave = all_avatar_ids
        .iter()
        .filter(|id| id.starts_with("28:") && hydrate_set.contains(*id))
        .take(8)
        .cloned()
        .collect::<Vec<_>>();
    let priority_wave: Vec<String> = all_avatar_ids
        .iter()
        .filter(|id| !id.starts_with("28:") && hydrate_set.contains(*id))
        .take(16)
        .cloned()
        .collect();
    let mut background_ids: Vec<String> = hydrate_set
        .into_iter()
        .filter(|id| !priority_wave.contains(id) && !application_wave.contains(id))
        .collect();
    background_ids.sort_unstable();
    crate::startup_trace::event(
        "avatar_hydration_waves",
        expected_generation,
        &startup_operation,
        &format!(
            "priority_human={} priority_application={} background={}",
            priority_wave.len(),
            application_wave.len(),
            background_ids.len()
        ),
    );
    if !application_wave.is_empty() {
        let application_data = startup_data.clone();
        let application_engine = engine.clone();
        let application_dispatcher = ui_dispatcher.clone();
        let application_generation = startup_generation.clone();
        let application_account = photo_account_id.clone();
        let application_operation = startup_operation.clone();
        tokio::spawn(async move {
            let started = std::time::Instant::now();
            let hydration = async {
                match application_account.as_deref() {
                    Some(account_id) => {
                        application_data
                            .chat_avatar_photos_to_disk(account_id, application_wave)
                            .await
                    }
                    None => {
                        application_data
                            .chat_avatar_photos_for_account(application_wave, None)
                            .await
                    }
                }
            };
            match tokio::time::timeout(std::time::Duration::from_secs(45), hydration).await {
                Ok(Ok(fetched)) if !fetched.is_empty() => {
                    let photo_count = fetched.values().filter(|photo| photo.is_some()).count();
                    crate::startup_trace::event(
                        "avatar.application_hydration_done",
                        expected_generation,
                        &application_operation,
                        &format!(
                            "resolved={} with_photos={} elapsed_us={}",
                            fetched.len(),
                            photo_count,
                            started.elapsed().as_micros()
                        ),
                    );
                    if application_generation.load(Ordering::Acquire) == expected_generation {
                        if let Some(account_id) = application_account.clone() {
                            if let Err(error) = application_engine
                                .save_account_profile_photos(account_id, fetched.clone())
                                .await
                            {
                                crate::startup_trace::event(
                                    "avatar.application_hydration_persist_failed",
                                    expected_generation,
                                    &application_operation,
                                    &format!("code={}", error.code),
                                );
                            }
                        } else if let Err(error) = application_engine
                            .save_profile_photos(fetched.clone())
                            .await
                        {
                            crate::startup_trace::event(
                                "avatar.application_hydration_persist_failed",
                                expected_generation,
                                &application_operation,
                                &format!("code={}", error.code),
                            );
                        }
                        let updates_json =
                            crate::startup_data::chat_profile_photo_updates_json(&fetched);
                        if updates_json != "{}" {
                            let generation = application_generation.clone();
                            let _ = application_dispatcher.queue(move |mut object| {
                                if generation.load(Ordering::Acquire) == expected_generation {
                                    object.as_mut().queue_chat_profile_updates(updates_json);
                                }
                            });
                        }
                    }
                }
                Ok(Ok(_)) => crate::startup_trace::event(
                    "avatar.application_hydration_empty",
                    expected_generation,
                    &application_operation,
                    &format!("elapsed_us={}", started.elapsed().as_micros()),
                ),
                Ok(Err(error)) => crate::startup_trace::event(
                    "avatar.application_hydration_failed",
                    expected_generation,
                    &application_operation,
                    &format!(
                        "code={} elapsed_us={}",
                        error.code,
                        started.elapsed().as_micros()
                    ),
                ),
                Err(_) => crate::startup_trace::event(
                    "avatar.application_hydration_timeout",
                    expected_generation,
                    &application_operation,
                    &format!(
                        "timeout_ms=45000 elapsed_us={}",
                        started.elapsed().as_micros()
                    ),
                ),
            }
        });
    }
    if !priority_wave.is_empty() {
        let photo_startup_data = startup_data.clone();
        let photo_engine = engine_for_photo_refresh.clone();
        let photo_dispatcher = ui_dispatcher_for_photo_refresh.clone();
        let photo_generation = startup_generation_for_photo_task.clone();
        let photo_account = photo_account_id.clone();
        let photo_user_id = current_photo_user_id.clone();
        let photo_operation = startup_operation.clone();
        let photo_ids = priority_wave;
        tokio::spawn(async move {
            let hydration_started = std::time::Instant::now();
            let photo_hydration = async {
                match photo_account.as_deref() {
                    Some(acct) => {
                        photo_startup_data
                            .chat_avatar_photos_to_disk(acct, photo_ids)
                            .await
                    }
                    None => {
                        photo_startup_data
                            .chat_avatar_photos_for_account(photo_ids, None)
                            .await
                    }
                }
            };
            match tokio::time::timeout(std::time::Duration::from_secs(8), photo_hydration).await {
                Ok(Ok(fetched)) if !fetched.is_empty() => {
                    let photo_count = fetched.values().filter(|photo| photo.is_some()).count();
                    crate::startup_trace::event(
                        "avatar.priority_hydration_done",
                        expected_generation,
                        &photo_operation,
                        &format!(
                            "resolved={} with_photos={} elapsed_us={}",
                            fetched.len(),
                            photo_count,
                            hydration_started.elapsed().as_micros()
                        ),
                    );
                    if photo_generation.load(Ordering::Acquire) == expected_generation {
                        let updates_json =
                            crate::startup_data::chat_profile_photo_updates_json(&fetched);
                        let current_user_photo_update = photo_user_id
                            .as_deref()
                            .and_then(|id| {
                                let bare = id
                                    .trim()
                                    .strip_prefix("8:orgid:")
                                    .unwrap_or(id.trim())
                                    .to_ascii_lowercase();
                                fetched.get(&bare).and_then(Option::as_deref)
                            })
                            .map(str::to_owned);
                        if let Some(account_id) = photo_account.clone() {
                            match photo_engine
                                .save_account_profile_photos(account_id.clone(), fetched)
                                .await
                            {
                                Ok(()) if !account_photo_hydration_complete => {
                                    if let Err(error) = photo_engine
                                        .mark_account_profile_photo_hydration_complete(account_id)
                                        .await
                                    {
                                        crate::startup_trace::event(
                                            "avatar.priority_hydration_marker_failed",
                                            expected_generation,
                                            &photo_operation,
                                            &format!("code={}", error.code),
                                        );
                                    }
                                }
                                Ok(()) => {}
                                Err(error) => crate::startup_trace::event(
                                    "avatar.priority_hydration_persist_failed",
                                    expected_generation,
                                    &photo_operation,
                                    &format!("code={}", error.code),
                                ),
                            }
                        }
                        if updates_json != "{}" || current_user_photo_update.is_some() {
                            let update_gen = photo_generation.clone();
                            let _ = photo_dispatcher.queue(move |mut object| {
                                if update_gen.load(Ordering::Acquire) == expected_generation {
                                    if updates_json != "{}" {
                                        object.as_mut().queue_chat_profile_updates(updates_json);
                                    }
                                    if let Some(photo) = current_user_photo_update {
                                        object.as_mut().set_current_user_photo(photo);
                                    }
                                }
                            });
                        }
                    }
                }
                Ok(Ok(_)) => crate::startup_trace::event(
                    "avatar.priority_hydration_empty",
                    expected_generation,
                    &photo_operation,
                    &format!("elapsed_us={}", hydration_started.elapsed().as_micros()),
                ),
                Ok(Err(error)) => crate::startup_trace::event(
                    "avatar.priority_hydration_failed",
                    expected_generation,
                    &photo_operation,
                    &format!(
                        "code={} elapsed_us={}",
                        error.code,
                        hydration_started.elapsed().as_micros()
                    ),
                ),
                Err(_) => crate::startup_trace::event(
                    "avatar.priority_hydration_timeout",
                    expected_generation,
                    &photo_operation,
                    &format!(
                        "timeout_ms=8000 elapsed_us={}",
                        hydration_started.elapsed().as_micros()
                    ),
                ),
            }
        });
    }
    if !background_ids.is_empty() {
        let background_engine = engine.clone();
        let background_startup_data = startup_data.clone();
        let background_dispatcher = ui_dispatcher.clone();
        let background_generation = startup_generation.clone();
        let background_photo_account = photo_account_id.clone();
        tokio::spawn(async move {
            for chunk in background_ids.chunks(16) {
                if background_generation.load(Ordering::Acquire) != expected_generation {
                    return;
                }
                let fetched = match background_photo_account.as_deref() {
                    Some(acct) => {
                        tokio::time::timeout(
                            std::time::Duration::from_secs(10),
                            background_startup_data
                                .chat_avatar_photos_to_disk(acct, chunk.to_vec()),
                        )
                        .await
                    }
                    None => {
                        tokio::time::timeout(
                            std::time::Duration::from_secs(10),
                            background_startup_data
                                .chat_avatar_photos_for_account(chunk.to_vec(), None),
                        )
                        .await
                    }
                };
                match fetched {
                    Ok(Ok(fetched)) if !fetched.is_empty() => {
                        if let Some(account_id) = background_photo_account.clone() {
                            let _ = background_engine
                                .save_account_profile_photos(account_id, fetched.clone())
                                .await;
                        } else {
                            let _ = background_engine.save_profile_photos(fetched.clone()).await;
                        }
                        let updates_json =
                            crate::startup_data::chat_profile_photo_updates_json(&fetched);
                        if updates_json != "{}" {
                            let generation = background_generation.clone();
                            let _ = background_dispatcher.queue(move |mut object| {
                                if generation.load(Ordering::Acquire) == expected_generation {
                                    object.as_mut().queue_chat_profile_updates(updates_json);
                                }
                            });
                        }
                    }
                    Ok(Ok(_)) => {}
                    Ok(Err(error)) => {
                        eprintln!("[chat-avatar] background photo wave failed: {}", error.code);
                    }
                    Err(_) => {
                        eprintln!("[chat-avatar] background photo wave timed out");
                    }
                }
            }
        });
    }
}

async fn preload_startup_calendar(
    auth: &AuthService,
    startup_data: &StartupData,
    database: &Database,
    ui_dispatcher: &backend_model::UiDispatcher,
    startup_generation: &Arc<AtomicU64>,
    expected_generation: u64,
    calendar_generation: &Arc<AtomicU64>,
    calendar_sync_coordinator: &CalendarSyncCoordinator,
    reminder_notify: &Arc<tokio::sync::Notify>,
    authz_cache: &crate::infrastructure::remote::teams::AuthzRegionCache,
    live_meeting_monitor: &Arc<
        tokio::sync::Mutex<crate::application::live_meeting_monitor::LiveMeetingMonitor>,
    >,
) {
    use chrono::Datelike;

    let expected_calendar_generation = calendar_generation.load(Ordering::Acquire);
    let zone = account_calendar_time_zone(startup_data, database).await;
    let now = chrono::Utc::now().with_timezone(&zone);
    let first_of_month = now.date_naive().with_day(1).unwrap_or(now.date_naive());
    let next_month = first_of_month
        .checked_add_months(chrono::Months::new(1))
        .unwrap_or(first_of_month);
    let month_days = (next_month - first_of_month).num_days().max(28);
    let sunday_offset = i64::from(first_of_month.weekday().num_days_from_sunday());
    let monday_offset = (sunday_offset + 6) % 7;
    let sunday_start = first_of_month - chrono::Duration::days(sunday_offset);
    let monday_start = first_of_month - chrono::Duration::days(monday_offset);
    let sunday_days = ((sunday_offset + month_days + 6) / 7) * 7;
    let monday_days = ((monday_offset + month_days + 6) / 7) * 7;
    // Cache the exact union of Sunday- and Monday-first month grids. Its
    // maximum is 43 days, matching the calendar service's range limit.
    let start_date = sunday_start.min(monday_start);
    let end_date = (sunday_start + chrono::Duration::days(sunday_days))
        .max(monday_start + chrono::Duration::days(monday_days));
    let Some(starts_at) =
        parse_account_time(&format!("{start_date}T00:00:00"), zone).map(|value| value.to_rfc3339())
    else {
        return;
    };
    let Some(ends_at) =
        parse_account_time(&format!("{end_date}T00:00:00"), zone).map(|value| value.to_rfc3339())
    else {
        return;
    };

    let today_key = now.format("%Y-%m-%d").to_string();
    let now_wall = now.format("%Y-%m-%dT%H:%M:%S").to_string();
    let today_generation = startup_generation.clone();
    let today_calendar_generation = calendar_generation.clone();
    let _ = ui_dispatcher.queue(move |mut object| {
        if today_generation.load(Ordering::Acquire) == expected_generation
            && today_calendar_generation.load(Ordering::Acquire) == expected_calendar_generation
        {
            object
                .as_mut()
                .set_calendar_today_key(String::from(today_key));
            object.as_mut().set_calendar_now(String::from(now_wall));
        }
    });

    // Keep the initial cache decision, any recovery reset, and cursor sync on
    // the same application-level sequence as realtime invalidations.
    let mut calendar_sync_guard = Some(calendar_sync_coordinator.lock().await);
    if startup_generation.load(Ordering::Acquire) != expected_generation {
        return;
    }
    let expected_calendar_data_revision = calendar_sync_coordinator.revision();
    let cached = database
        .cached_calendar_range(starts_at.clone(), ends_at.clone())
        .await
        .ok()
        .flatten();
    let mut needs_title_recovery = false;
    let mut cached_snapshot_json = None;
    if let Some(snapshot) = cached {
        crate::startup_trace::event(
            "calendar_cache_snapshot",
            expected_generation,
            &crate::startup_trace::next_operation("calendar-cache"),
            &format!(
                "event_count={} fresh={}",
                snapshot.range.events.len(),
                snapshot.fresh
            ),
        );
        let json = calendar_events_ui_json(&snapshot.range, zone);
        let cached_event_count = snapshot.range.events.len();
        let fresh = snapshot.fresh;
        needs_title_recovery = snapshot.range.events.iter().any(|event| {
            crate::domain::calendar::calendar_event_title_needs_fallback(&event.title)
                && (event.is_recurring || event.series_master_id.is_some())
                && !matches!(
                    event.sensitivity.to_ascii_lowercase().as_str(),
                    "private" | "confidential"
                )
        });
        cached_snapshot_json = Some(json.clone());
        let live_calendar = snapshot.range.clone();
        let live_auth = auth.clone();
        let live_authz_cache = authz_cache.clone();
        let live_monitor = live_meeting_monitor.clone();
        let live_dispatcher = ui_dispatcher.clone();
        let live_generation = startup_generation.clone();
        tokio::spawn(async move {
            publish_live_meeting_snapshot_from_calendar(
                &live_auth,
                &live_authz_cache,
                &live_calendar,
                &live_monitor,
                &live_dispatcher,
                &live_generation,
                expected_generation,
            )
            .await;
        });
        let cache_generation = startup_generation.clone();
        let cache_calendar_generation = calendar_generation.clone();
        let cache_calendar_sync = calendar_sync_coordinator.clone();
        let _ = ui_dispatcher.queue(move |mut object| {
            if cache_generation.load(Ordering::Acquire) == expected_generation
                && cache_calendar_generation.load(Ordering::Acquire) == expected_calendar_generation
                && cache_calendar_sync.revision() == expected_calendar_data_revision
            {
                object.as_mut().set_calendar_events_json(String::from(json));
            }
        });
        crate::startup_trace::event(
            "calendar_ui_snapshot_queued",
            expected_generation,
            &crate::startup_trace::next_operation("calendar-ui"),
            &format!("source=cache event_count={cached_event_count}"),
        );
        // An empty cache can be a valid calendar, but revalidate it once during
        // startup so a stale empty snapshot cannot hide existing appointments.
        // Likewise, re-seed a cache with recurring events whose subjects were
        // missing during the first sync; the delta store has no earlier title
        // to restore until that full seed is repeated.
        if fresh && !snapshot.range.events.is_empty() && !needs_title_recovery {
            return;
        }
    } else {
        crate::startup_trace::event(
            "calendar_cache_snapshot",
            expected_generation,
            &crate::startup_trace::next_operation("calendar-cache"),
            "cache_hit=false event_count=0",
        );
    }

    // A delta cursor is a continuation token: keep the application gate from
    // the cursor read through the remote fetch and local apply. A title
    // recovery reset is part of this same sequence.
    if needs_title_recovery {
        match database.reset_calendar_delta_store().await {
            Ok(()) => {
                calendar_sync_coordinator.record_delta_or_reset();
                if let Some(json) = cached_snapshot_json.clone() {
                    let cache_generation = startup_generation.clone();
                    let cache_calendar_generation = calendar_generation.clone();
                    let cache_calendar_sync = calendar_sync_coordinator.clone();
                    let expected_revision = calendar_sync_coordinator.revision();
                    let _ = ui_dispatcher.queue(move |mut object| {
                        if cache_generation.load(Ordering::Acquire) == expected_generation
                            && cache_calendar_generation.load(Ordering::Acquire)
                                == expected_calendar_generation
                            && cache_calendar_sync.revision() == expected_revision
                        {
                            object.as_mut().set_calendar_events_json(String::from(json));
                        }
                    });
                }
            }
            Err(error) => {
                eprintln!("[calendar-delta] startup reset failed code={}", error.code);
                return;
            }
        }
    }

    // Seed / sync via Graph `/me/calendarView/delta` so `delta_link` is
    // persisted immediately at startup (falling back to `calendar_range` only
    // if the delta endpoint fails).
    let same_instant = |a: &str, b: &str| {
        chrono::DateTime::parse_from_rfc3339(a)
            .ok()
            .zip(chrono::DateTime::parse_from_rfc3339(b).ok())
            .is_some_and(|(da, db)| da.timestamp_millis() == db.timestamp_millis())
    };
    let saved_delta_link = database
        .calendar_delta_state()
        .await
        .ok()
        .flatten()
        .filter(|(s, e, _)| same_instant(s, &starts_at) && same_instant(e, &ends_at))
        .map(|(_, _, link)| link);
    let delta_attempt = tokio::time::timeout(
        std::time::Duration::from_secs(90),
        startup_data.sync_calendar_delta(&starts_at, &ends_at, saved_delta_link.as_deref()),
    )
    .await;
    let mut should_publish_range = true;
    let (range, source) = match delta_attempt {
        Ok(Ok(batch)) => {
            let replace_existing = batch.reset_required
                || saved_delta_link
                    .as_deref()
                    .is_none_or(|link| link.trim().is_empty());
            match database
                .apply_calendar_delta(
                    starts_at.clone(),
                    ends_at.clone(),
                    batch.upserts,
                    batch.removed_ids,
                    batch.delta_link,
                    replace_existing,
                )
                .await
            {
                Ok(range) => {
                    calendar_sync_coordinator.record_delta_or_reset();
                    reminder_notify.notify_one();
                    (range, "delta")
                }
                Err(error) => {
                    tracing::warn!(
                        target: "superior_teams::calendar",
                        event = "calendar_delta_startup_merge_failed",
                        code = %error.code,
                        detail = %error.message,
                        "[calendar-delta] startup merge failed code={} detail={}",
                        error.code,
                        error.message,
                    );
                    eprintln!(
                        "[calendar-delta] startup merge failed code={} detail={}",
                        error.code, error.message
                    );
                    return;
                }
            }
        }
        _ => {
            drop(calendar_sync_guard.take());
            let observed_revision = calendar_sync_coordinator.revision();
            let refreshed = tokio::time::timeout(
                std::time::Duration::from_secs(135),
                startup_data.calendar_range(&starts_at, &ends_at),
            )
            .await;
            let range = match refreshed {
                Ok(Ok(range)) => range,
                Ok(Err(error)) => {
                    eprintln!(
                        "[calendar-cache] startup range request failed code={} message={} starts_at={} ends_at={}",
                        error.code, error.message, starts_at, ends_at
                    );
                    return;
                }
                Err(_) => {
                    eprintln!("[calendar-cache] startup range request timed out");
                    return;
                }
            };
            let _range_write_guard = calendar_sync_coordinator.lock().await;
            if startup_generation.load(Ordering::Acquire) == expected_generation
                && calendar_generation.load(Ordering::Acquire) == expected_calendar_generation
                && calendar_sync_coordinator.revision() == observed_revision
            {
                if let Err(error) = database
                    .save_calendar_range(starts_at, ends_at, range.clone())
                    .await
                {
                    eprintln!(
                        "[calendar-cache] startup persist failed code={}",
                        error.code
                    );
                }
            } else {
                eprintln!("[calendar-cache] startup range skipped after newer calendar state");
                should_publish_range = false;
            }
            (range, "range")
        }
    };
    if startup_generation.load(Ordering::Acquire) != expected_generation {
        return;
    }
    if !should_publish_range {
        return;
    }
    let event_count = range.events.len();
    crate::startup_trace::event(
        "calendar_startup_sync_completed",
        expected_generation,
        &crate::startup_trace::next_operation("calendar-sync"),
        &format!("source={source} event_count={event_count}"),
    );
    let json = calendar_events_ui_json(&range, zone);
    let publish_generation = startup_generation.clone();
    let publish_calendar_generation = calendar_generation.clone();
    let publish_calendar_sync = calendar_sync_coordinator.clone();
    let expected_calendar_revision = calendar_sync_coordinator.revision();
    let _ = ui_dispatcher.queue(move |mut object| {
        if publish_generation.load(Ordering::Acquire) == expected_generation
            && publish_calendar_generation.load(Ordering::Acquire) == expected_calendar_generation
            && publish_calendar_sync.revision() == expected_calendar_revision
        {
            object.as_mut().set_calendar_events_json(String::from(json));
            object.as_mut().set_calendar_issue(String::from(""));
        }
    });
    crate::startup_trace::event(
        "calendar_ui_snapshot_queued",
        expected_generation,
        &crate::startup_trace::next_operation("calendar-ui"),
        &format!("source={source} event_count={event_count}"),
    );
    drop(calendar_sync_guard.take());
    publish_live_meeting_snapshot_from_calendar(
        auth,
        authz_cache,
        &range,
        live_meeting_monitor,
        ui_dispatcher,
        startup_generation,
        expected_generation,
    )
    .await;
}

/// Zero-polling local calendar reminder scheduler powered by
/// `tokio::time::sleep_until` + `Notify` wakeup whenever the delta store changes.
fn spawn_calendar_reminder_worker(
    database: Database,
    ui_dispatcher: backend_model::UiDispatcher,
    startup_generation: Arc<AtomicU64>,
    expected_generation: u64,
    reminder_notify: Arc<tokio::sync::Notify>,
    mut stop_rx: tokio::sync::watch::Receiver<bool>,
) {
    tokio::spawn(async move {
        let mut cursor_ms = chrono::Utc::now().timestamp_millis();
        loop {
            if *stop_rx.borrow()
                || startup_generation.load(Ordering::Acquire) != expected_generation
            {
                break;
            }
            let now_ms = chrono::Utc::now().timestamp_millis().max(cursor_ms);
            let next = database
                .next_upcoming_reminder_ms(now_ms)
                .await
                .ok()
                .flatten();
            match next {
                Some((event, trigger_ms)) => {
                    let wait_ms = trigger_ms.saturating_sub(now_ms).max(0) as u64;
                    let deadline =
                        tokio::time::Instant::now() + std::time::Duration::from_millis(wait_ms);
                    tokio::select! {
                        _ = tokio::time::sleep_until(deadline) => {
                            cursor_ms = trigger_ms.saturating_add(1);
                            let reminder_payload = serde_json::json!({
                                "eventId": event.id,
                                "title": event.title,
                                "startsAt": event.starts_at,
                                "organizerName": event.organizer_name,
                                "joinUrl": event.join_url,
                                "chatTarget": event.thread_id,
                                "triggerAtMs": trigger_ms,
                            })
                            .to_string();
                            let generation = startup_generation.clone();
                            let _ = ui_dispatcher.queue(move |mut object| {
                                if generation.load(Ordering::Acquire) == expected_generation {
                                    object.as_mut().set_calendar_reminder_json(reminder_payload);
                                }
                            });
                        }
                        _ = reminder_notify.notified() => {}
                        changed = stop_rx.changed() => {
                            if changed.is_err() || *stop_rx.borrow() { break; }
                        }
                    }
                }
                None => {
                    tokio::select! {
                        _ = reminder_notify.notified() => {}
                        changed = stop_rx.changed() => {
                            if changed.is_err() || *stop_rx.borrow() { break; }
                        }
                    }
                }
            }
        }
    });
}

#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
async fn run_calendar_delta_sync(
    auth: &AuthService,
    authz_cache: &crate::infrastructure::remote::teams::AuthzRegionCache,
    live_meeting_monitor: &Arc<
        tokio::sync::Mutex<crate::application::live_meeting_monitor::LiveMeetingMonitor>,
    >,
    startup_data: &StartupData,
    database: &Database,
    ui_dispatcher: &backend_model::UiDispatcher,
    startup_generation: &Arc<AtomicU64>,
    expected_generation: u64,
    calendar_sync_coordinator: &CalendarSyncCoordinator,
    reminder_notify: &Arc<tokio::sync::Notify>,
) {
    use chrono::Datelike;

    let zone = account_calendar_time_zone(startup_data, database).await;
    let _calendar_sync_guard = calendar_sync_coordinator.lock().await;
    if startup_generation.load(Ordering::Acquire) != expected_generation {
        return;
    }
    let saved_state = database.calendar_delta_state().await.ok().flatten();
    let (window_start, window_end, saved_delta_link) = match saved_state {
        Some((start, end, link)) => (start, end, Some(link)),
        None => {
            let now = chrono::Utc::now().with_timezone(&zone);
            let first_of_month = now.date_naive().with_day(1).unwrap_or(now.date_naive());
            let start_date = first_of_month - chrono::Duration::days(7);
            let end_date = first_of_month + chrono::Duration::days(45);
            let Some(starts_at) = parse_account_time(&format!("{start_date}T00:00:00"), zone)
                .map(|value| value.to_rfc3339())
            else {
                return;
            };
            let Some(ends_at) = parse_account_time(&format!("{end_date}T00:00:00"), zone)
                .map(|value| value.to_rfc3339())
            else {
                return;
            };
            (starts_at, ends_at, None)
        }
    };

    let batch = match startup_data
        .sync_calendar_delta(&window_start, &window_end, saved_delta_link.as_deref())
        .await
    {
        Ok(batch) => batch,
        Err(error) => {
            eprintln!(
                "[calendar-delta] incremental sync failed code={}",
                error.code
            );
            return;
        }
    };

    let replace_existing =
        batch.reset_required || saved_delta_link.is_none_or(|link| link.trim().is_empty());
    match database
        .apply_calendar_delta(
            window_start,
            window_end,
            batch.upserts,
            batch.removed_ids,
            batch.delta_link,
            replace_existing,
        )
        .await
    {
        Ok(range) => {
            calendar_sync_coordinator.record_delta_or_reset();
            reminder_notify.notify_one();
            if startup_generation.load(Ordering::Acquire) != expected_generation {
                return;
            }
            let json = calendar_events_ui_json(&range, zone);
            let generation = startup_generation.clone();
            let calendar_sync = calendar_sync_coordinator.clone();
            let expected_calendar_revision = calendar_sync_coordinator.revision();
            let _ = ui_dispatcher.queue(move |mut object| {
                if generation.load(Ordering::Acquire) == expected_generation
                    && calendar_sync.revision() == expected_calendar_revision
                {
                    object.as_mut().set_calendar_events_json(String::from(json));
                    object.as_mut().bump_calendar_invalidation_revision();
                }
            });
            drop(_calendar_sync_guard);
            publish_live_meeting_snapshot_from_calendar(
                auth,
                authz_cache,
                &range,
                live_meeting_monitor,
                ui_dispatcher,
                startup_generation,
                expected_generation,
            )
            .await;
        }
        Err(error) => {
            eprintln!("[calendar-delta] local merge failed code={}", error.code);
        }
    }
}

async fn publish_live_meeting_snapshot_from_calendar(
    auth: &AuthService,
    authz_cache: &crate::infrastructure::remote::teams::AuthzRegionCache,
    calendar: &CalendarRange,
    monitor: &Arc<tokio::sync::Mutex<crate::application::live_meeting_monitor::LiveMeetingMonitor>>,
    ui_dispatcher: &backend_model::UiDispatcher,
    startup_generation: &Arc<AtomicU64>,
    expected_generation: u64,
) {
    if startup_generation.load(Ordering::Acquire) != expected_generation {
        return;
    }
    let mt_region = authz_cache
        .get(auth)
        .await
        .ok()
        .map(|snapshot| snapshot.mt_region)
        .filter(|region| !region.is_empty())
        .unwrap_or_else(|| "amer".to_owned());
    let http = crate::infrastructure::remote::shared_http_client();
    let snapshot = crate::application::live_meeting_monitor::reconcile_calendar_snapshot(
        auth,
        &http,
        &mt_region,
        calendar,
        monitor,
        chrono::Utc::now().timestamp_millis(),
    )
    .await;
    tracing::info!(
        target: "superior_teams::live_meeting",
        event = "calendar_live_meetings_reconciled",
        calendar_events = calendar.events.len(),
        lookups_attempted = snapshot.lookups_attempted,
        lookups_failed = snapshot.lookups_failed,
        active_meetings = snapshot.meetings.len(),
        complete = snapshot.complete,
    );
    if snapshot.lookups_failed > 0 {
        eprintln!(
            "[live-meeting] calendar reconciliation incomplete attempted={} failed={}",
            snapshot.lookups_attempted, snapshot.lookups_failed
        );
    }
    // A concurrent Trouter lookup owns the next publication; publishing this
    // partial snapshot could hide its meeting before its response is applied.
    if !snapshot.complete || startup_generation.load(Ordering::Acquire) != expected_generation {
        return;
    }
    let payload = serde_json::to_string(&snapshot.meetings).unwrap_or_else(|_| "[]".into());
    let generation = startup_generation.clone();
    let _ = ui_dispatcher.queue(move |mut object| {
        if generation.load(Ordering::Acquire) == expected_generation {
            object.as_mut().set_live_meetings_json(payload);
        }
    });
}

#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
async fn start_realtime_listener(
    auth: AuthService,
    engine: MessageEngine<StartupData>,
    ui_dispatcher: backend_model::UiDispatcher,
    startup_generation: Arc<AtomicU64>,
    expected_generation: u64,
    selected_chat_id_state: Arc<std::sync::RwLock<String>>,
    selection_generation: Arc<AtomicU64>,
    presence_user_ids: Vec<String>,
    stop_slot: Arc<std::sync::Mutex<Option<tokio::sync::watch::Sender<bool>>>>,
    realtime_ctx: RealtimeRuntimeContext,
) -> bool {
    if let Some(previous) = stop_slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take()
    {
        let _ = previous.send(true);
    }
    let (stop, stop_rx) = tokio::sync::watch::channel(false);
    let transport_stop = stop_rx.clone();
    if let Some(database) = realtime_ctx.database.clone() {
        spawn_calendar_reminder_worker(
            database,
            ui_dispatcher.clone(),
            startup_generation.clone(),
            expected_generation,
            realtime_ctx.reminder_notify.clone(),
            stop_rx.clone(),
        );
    }
    let event_publisher = if let Some(database) = realtime_ctx.database.clone() {
        let inbox_account = database.current_user_id().await.ok().flatten();
        let inbox_generation = startup_generation.clone();
        let inbox_writer: crate::infrastructure::remote::teams_realtime::RealtimeInboxWriter =
            Arc::new(move |event| {
                let database = database.clone();
                let generation = inbox_generation.clone();
                let account = inbox_account.clone();
                Box::pin(async move {
                    if generation.load(Ordering::Acquire) != expected_generation {
                        return Err("sessão realtime encerrada".into());
                    }
                    if let crate::infrastructure::remote::teams_realtime::RealtimeEvent::Message {
                        conversation_id,
                        message_id,
                        kind,
                        received_at,
                        inline_resource,
                        ..
                    } = event
                        && conversation_id
                            != crate::application::activity_badge::ACTIVITY_FEED_CONVERSATION_ID
                        && is_chat_message_event(&kind)
                    {
                        database
                            .persist_realtime_message_invalidation(
                                account,
                                conversation_id,
                                message_id,
                                kind,
                                received_at,
                                inline_resource,
                            )
                            .await
                            .map_err(|error| format!("{}: {}", error.code, error.message))?;
                    }
                    Ok(())
                })
            });
        crate::infrastructure::remote::teams_realtime::RealtimeEventPublisher::channel_with_inbox_writer(
            inbox_writer,
        )
    } else {
        crate::infrastructure::remote::teams_realtime::RealtimeEventPublisher::channel()
    };
    let (event_tx, mut event_rx, event_overflowed, overflow_notify) = event_publisher;
    let (hub_handle, cmd_rx) = crate::infrastructure::remote::teams_realtime::command_channel();
    let (realtime_ready_tx, realtime_ready_rx) = tokio::sync::oneshot::channel();
    *stop_slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(stop);
    *realtime_ctx
        .realtime_hub
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(hub_handle.clone());

    let seeded_presence_ids = {
        let mut mgr = realtime_ctx
            .presence_manager
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        mgr.watch_users(presence_user_ids);
        mgr.snapshot()
    };

    let transport_auth = auth.clone();
    let transport_authz = realtime_ctx.authz_cache.clone();
    tokio::spawn(async move {
        crate::infrastructure::remote::teams_realtime::run(
            transport_auth,
            transport_authz,
            event_tx,
            transport_stop,
            cmd_rx,
            seeded_presence_ids,
        )
        .await;
    });

    tokio::spawn(async move {
        let mut stop_rx = stop_rx;
        let mut realtime_ready_tx = Some(realtime_ready_tx);
        let mut last_calendar_delta_trigger: Option<std::time::Instant> = None;
        let mut last_connectivity_banner_visible: Option<bool> = None;
        let reconnect_chat_sync_running = Arc::new(AtomicBool::new(false));
        let reconnect_chat_sync_requested = Arc::new(AtomicBool::new(false));
        let http = crate::infrastructure::remote::shared_http_client();
        let live_meeting_monitor = realtime_ctx.live_meeting_monitor.clone();
        let typing_manager = Arc::new(std::sync::Mutex::new(
            crate::application::typing_manager::TypingManager::new(),
        ));
        let own_user_id_for_userstore = engine.current_display_user_id().await.ok();
        let mut seen_realtime_notifications =
            std::collections::VecDeque::<String>::with_capacity(256);
        let mut seen_realtime_notification_set =
            std::collections::HashSet::<String>::with_capacity(256);
        let chat_meta_cache = Arc::new(std::sync::RwLock::new(std::collections::HashMap::<
            String,
            (String, bool),
        >::new()));
        {
            let seed_engine = engine.clone();
            let seed_cache = Arc::clone(&chat_meta_cache);
            tokio::spawn(async move {
                if let Ok(chats) = seed_engine.list_all_cached_chats().await
                    && let Ok(mut guard) = seed_cache.write()
                {
                    for chat in chats {
                        guard.insert(chat.id, (chat.title, chat.muted));
                    }
                }
            });
        }
        if let Some(own_user_id) = own_user_id_for_userstore.as_deref() {
            let mut mgr = typing_manager
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            mgr.set_current_user_id(Some(own_user_id));
        }
        let typing_expiry_notify = Arc::new(tokio::sync::Notify::new());
        {
            let expiry_mgr = typing_manager.clone();
            let expiry_notify = typing_expiry_notify.clone();
            let expiry_dispatcher = ui_dispatcher.clone();
            let expiry_generation = startup_generation.clone();
            let mut expiry_stop = stop_rx.clone();
            tokio::spawn(async move {
                loop {
                    if *expiry_stop.borrow()
                        || expiry_generation.load(Ordering::Acquire) != expected_generation
                    {
                        break;
                    }
                    let next_deadline = {
                        let mgr = expiry_mgr
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        mgr.next_expiration()
                    };
                    match next_deadline {
                        None => {
                            tokio::select! {
                                changed = expiry_stop.changed() => {
                                    if changed.is_err() || *expiry_stop.borrow() {
                                        break;
                                    }
                                }
                                _ = expiry_notify.notified() => {}
                            }
                        }
                        Some(deadline) => {
                            tokio::select! {
                                changed = expiry_stop.changed() => {
                                    if changed.is_err() || *expiry_stop.borrow() {
                                        break;
                                    }
                                }
                                _ = expiry_notify.notified() => {}
                                _ = tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)) => {
                                    let snapshot = {
                                        let mut mgr = expiry_mgr
                                            .lock()
                                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                                        mgr.expire_due(std::time::Instant::now())
                                            .then(|| Arc::new(mgr.snapshot()))
                                    };
                                    if let Some(snapshot) = snapshot {
                                        publish_typing_snapshot(
                                            &expiry_dispatcher,
                                            &expiry_generation,
                                            expected_generation,
                                            snapshot,
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            });
        }
        {
            let replay_engine = engine.clone();
            let replay_selected = selected_chat_id_state.clone();
            let replay_sel_gen = selection_generation.clone();
            let replay_gen = startup_generation.clone();
            let replay_dispatcher = ui_dispatcher.clone();
            tokio::spawn(async move {
                replay_received_chat_events(
                    &replay_engine,
                    &replay_selected,
                    &replay_sel_gen,
                    &replay_gen,
                    expected_generation,
                    &replay_dispatcher,
                )
                .await;
            });
        }
        loop {
            tokio::select! {
                changed = stop_rx.changed() => {
                    if changed.is_err() || *stop_rx.borrow() { break; }
                }
                _ = overflow_notify.notified() => {
                    if event_overflowed.swap(false, Ordering::AcqRel) {
                        let replay_engine = engine.clone();
                        let replay_selected = selected_chat_id_state.clone();
                        let replay_sel_gen = selection_generation.clone();
                        let replay_gen = startup_generation.clone();
                        let replay_dispatcher = ui_dispatcher.clone();
                        tokio::spawn(async move {
                            replay_received_chat_events(
                                &replay_engine,
                                &replay_selected,
                                &replay_sel_gen,
                                &replay_gen,
                                expected_generation,
                                &replay_dispatcher,
                            )
                            .await;
                        });
                        spawn_reconnect_chat_reconciliation(
                            engine.clone(),
                            selected_chat_id_state.clone(),
                            selection_generation.clone(),
                            startup_generation.clone(),
                            expected_generation,
                            ui_dispatcher.clone(),
                            reconnect_chat_sync_running.clone(),
                            reconnect_chat_sync_requested.clone(),
                        );
                        if let Some(database) = realtime_ctx.database.clone() {
                            let data = realtime_ctx.startup_data.clone();
                            let sync_auth = auth.clone();
                            let sync_authz_cache = realtime_ctx.authz_cache.clone();
                            let live_monitor = realtime_ctx.live_meeting_monitor.clone();
                            let dispatcher = ui_dispatcher.clone();
                            let generation = startup_generation.clone();
                            let calendar_sync_coordinator =
                                realtime_ctx.calendar_sync_coordinator.clone();
                            let reminder_notify = realtime_ctx.reminder_notify.clone();
                            tokio::spawn(async move {
                                run_calendar_delta_sync(
                                    &sync_auth,
                                    &sync_authz_cache,
                                    &live_monitor,
                                    &data,
                                    &database,
                                    &dispatcher,
                                    &generation,
                                    expected_generation,
                                    &calendar_sync_coordinator,
                                    &reminder_notify,
                                )
                                .await;
                            });
                        }
                    }
                }
                event = event_rx.recv() => {
                    let Some(event) = event else { break; };
                    if startup_generation.load(Ordering::Acquire) != expected_generation { break; }
                    match event {
                        crate::infrastructure::remote::teams_realtime::RealtimeEvent::Status {
                            state,
                            detail,
                            reconnected,
                            downtime_ms,
                        } => {
                            eprintln!(
                                "[teams-realtime] state={state} detail={detail} reconnected={reconnected} downtime_ms={downtime_ms}"
                            );
                            let connectivity_banner_visible = match state.as_str() {
                                "connected" | "stopped" => Some(false),
                                // Transport details vary between VPN, proxy, TLS,
                                // and service failures. The realtime state itself
                                // is sufficient to show the recovery banner.
                                "disconnected" | "degraded" => Some(!auth.reauth_required()),
                                _ => None,
                            };
                            let update_banner = connectivity_banner_visible
                                .filter(|visible| last_connectivity_banner_visible != Some(*visible));
                            if let Some(visible) = update_banner {
                                last_connectivity_banner_visible = Some(visible);
                            }
                            let reconnect_attempt_finished = matches!(
                                state.as_str(),
                                "connected" | "disconnected" | "degraded" | "stopped"
                            );
                            if update_banner.is_some() || reconnect_attempt_finished {
                                let dispatcher = ui_dispatcher.clone();
                                let generation = startup_generation.clone();
                                let _ = dispatcher.queue(move |mut backend| {
                                    if generation.load(Ordering::Acquire) != expected_generation {
                                        return;
                                    }
                                    if let Some(visible) = update_banner
                                        && backend.rust().teams_connectivity_banner_visible
                                            != visible
                                    {
                                        backend
                                            .as_mut()
                                            .set_teams_connectivity_banner_visible(visible);
                                    }
                                    if reconnect_attempt_finished
                                        && *backend.teams_reconnect_in_progress()
                                    {
                                        backend
                                            .as_mut()
                                            .set_teams_reconnect_in_progress(false);
                                    }
                                });
                            }
                            if state == "disconnected" {
                                let cleared = {
                                    let mut mgr = typing_manager
                                        .lock()
                                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                                    mgr.clear_all()
                                };
                                if cleared {
                                    typing_expiry_notify.notify_one();
                                    publish_typing_snapshot(
                                        &ui_dispatcher,
                                        &startup_generation,
                                        expected_generation,
                                        Arc::new(std::collections::HashMap::new()),
                                    );
                                }
                            }
                            if state == "connected"
                                && let Some(ready) = realtime_ready_tx.take()
                            {
                                crate::startup_trace::sample(
                                    "realtime_transport_ready",
                                    expected_generation,
                                    "realtime",
                                    "continuity_verified=false",
                                );
                                let _ = ready.send(());
                            }
                            if state == "connected" {
                                let us_auth = auth.clone();
                                let us_http = http.clone();
                                let us_engine = engine.clone();
                                let us_user_id = own_user_id_for_userstore.clone();
                                let us_tracker = realtime_ctx.other_device_call_tracker.clone();
                                let us_dispatcher = ui_dispatcher.clone();
                                let us_generation = startup_generation.clone();
                                tokio::spawn(async move {
                                    reconcile_other_device_calls(
                                        us_auth,
                                        us_http,
                                        us_engine,
                                        us_user_id,
                                        us_tracker,
                                        us_dispatcher,
                                        us_generation,
                                        expected_generation,
                                    )
                                    .await;
                                });
                            }
                            if reconnected {
                                let replay_engine = engine.clone();
                                let replay_selected = selected_chat_id_state.clone();
                                let replay_sel_gen = selection_generation.clone();
                                let replay_gen = startup_generation.clone();
                                let replay_dispatcher = ui_dispatcher.clone();
                                tokio::spawn(async move {
                                    replay_received_chat_events(
                                        &replay_engine,
                                        &replay_selected,
                                        &replay_sel_gen,
                                        &replay_gen,
                                        expected_generation,
                                        &replay_dispatcher,
                                    )
                                    .await;
                                });
                                spawn_reconnect_chat_reconciliation(
                                    engine.clone(),
                                    selected_chat_id_state.clone(),
                                    selection_generation.clone(),
                                    startup_generation.clone(),
                                    expected_generation,
                                    ui_dispatcher.clone(),
                                    reconnect_chat_sync_running.clone(),
                                    reconnect_chat_sync_requested.clone(),
                                );
                                let activity_auth = auth.clone();
                                let activity_authz = realtime_ctx.authz_cache.clone();
                                let activity_data = realtime_ctx.startup_data.clone();
                                let activity_db = realtime_ctx.database.clone();
                                let activity_state = realtime_ctx.activity_feed_snapshot.clone();
                                let activity_dispatcher = ui_dispatcher.clone();
                                let activity_generation = startup_generation.clone();
                                tokio::spawn(async move {
                                    sync_activity_feed_and_publish(
                                        &activity_auth,
                                        &activity_authz,
                                        &activity_data,
                                        activity_db.as_ref(),
                                        &activity_state,
                                        &activity_dispatcher,
                                        &activity_generation,
                                        expected_generation,
                                    )
                                    .await;
                                });
                                if let Some(database) = realtime_ctx.database.clone() {
                                    let data = realtime_ctx.startup_data.clone();
                                    let sync_auth = auth.clone();
                                    let sync_authz_cache = realtime_ctx.authz_cache.clone();
                                    let live_monitor = realtime_ctx.live_meeting_monitor.clone();
                                    let dispatcher = ui_dispatcher.clone();
                                    let generation = startup_generation.clone();
                                    let calendar_sync_coordinator =
                                        realtime_ctx.calendar_sync_coordinator.clone();
                                    let reminder_notify = realtime_ctx.reminder_notify.clone();
                                    tokio::spawn(async move {
                                        run_calendar_delta_sync(
                                            &sync_auth,
                                            &sync_authz_cache,
                                            &live_monitor,
                                            &data,
                                            &database,
                                            &dispatcher,
                                            &generation,
                                            expected_generation,
                                            &calendar_sync_coordinator,
                                            &reminder_notify,
                                        )
                                        .await;
                                    });
                                }
                            }
                        }
                        crate::infrastructure::remote::teams_realtime::RealtimeEvent::EndpointConnected {
                            endpoint_id,
                            ..
                        } => {
                            let endpoint_auth = auth.clone();
                            tokio::spawn(async move {
                                if let Err(error) =
                                    crate::infrastructure::remote::teams_presence::register_endpoint(
                                        &endpoint_auth,
                                        &endpoint_id,
                                        "Transport",
                                    )
                                    .await
                                {
                                    eprintln!("[teams-presence] endpoint registration failed: {error}");
                                }
                            });
                        }
                        crate::infrastructure::remote::teams_realtime::RealtimeEvent::Message {
                            conversation_id,
                            message_id,
                            kind,
                            received_at,
                            inline_resource,
                            ..
                        } => {
                            if conversation_id
                                == crate::application::activity_badge::ACTIVITY_FEED_CONVERSATION_ID
                            {
                                let (outcome, should_save_snapshot) = {
                                    let mut snapshot =
                                        realtime_ctx.activity_feed_snapshot.lock().await;
                                    let outcome = snapshot.apply_realtime_event(
                                        &kind,
                                        message_id.as_deref(),
                                        inline_resource.as_ref(),
                                    );
                                    let should_save = matches!(
                                        outcome,
                                        crate::application::activity_badge::ActivityRealtimeUpdate::Updated { .. }
                                    );
                                    (outcome, should_save)
                                };
                                match outcome {
                                    crate::application::activity_badge::ActivityRealtimeUpdate::Updated {
                                        bell_count,
                                    } => {
                                        let generation = startup_generation.clone();
                                        let _ = ui_dispatcher.queue(move |mut object| {
                                            if generation.load(Ordering::Acquire)
                                                == expected_generation
                                            {
                                                object
                                                    .as_mut()
                                                    .set_activity_unread_count(bell_count);
                                            }
                                        });
                                        if let (Some(database), true) =
                                            (realtime_ctx.database.clone(), should_save_snapshot)
                                        {
                                            let activity_snapshot =
                                                realtime_ctx.activity_feed_snapshot.clone();
                                            tokio::spawn(async move {
                                                let snapshot = activity_snapshot.lock().await;
                                                let _ = database.save_activity_feed_snapshot(
                                                    snapshot.clone(),
                                                ).await;
                                            });
                                        }
                                    }
                                    crate::application::activity_badge::ActivityRealtimeUpdate::NeedsRemoteRefresh => {
                                        let activity_auth = auth.clone();
                                        let activity_authz = realtime_ctx.authz_cache.clone();
                                        let activity_data = realtime_ctx.startup_data.clone();
                                        let activity_db = realtime_ctx.database.clone();
                                        let activity_state =
                                            realtime_ctx.activity_feed_snapshot.clone();
                                        let activity_dispatcher = ui_dispatcher.clone();
                                        let activity_generation = startup_generation.clone();
                                        tokio::spawn(async move {
                                            sync_activity_feed_and_publish(
                                                &activity_auth,
                                                &activity_authz,
                                                &activity_data,
                                                activity_db.as_ref(),
                                                &activity_state,
                                                &activity_dispatcher,
                                                &activity_generation,
                                                expected_generation,
                                            )
                                            .await;
                                        });
                                    }
                                }
                                continue;
                            }
                            if kind == "new_message"
                                && let Some(resource) = inline_resource.as_ref()
                                && let Some(sender_id) = resource
                                    .get("from")
                                    .or_else(|| resource.get("fromUserId"))
                                    .and_then(serde_json::Value::as_str)
                                    .and_then(crate::infrastructure::remote::teams_realtime::typing_sender)
                            {
                                let event_ts = crate::infrastructure::remote::teams_realtime::resource_event_timestamp_ms(resource);
                                let (outcome, snapshot) = {
                                    let mut mgr = typing_manager
                                        .lock()
                                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                                    let outcome = mgr.on_message_received(
                                        &conversation_id,
                                        &sender_id,
                                        event_ts,
                                        std::time::Instant::now(),
                                    );
                                    let snapshot = outcome
                                        .state_changed
                                        .then(|| Arc::new(mgr.snapshot()));
                                    (outcome, snapshot)
                                };
                                if outcome.schedule_changed {
                                    typing_expiry_notify.notify_one();
                                }
                                if let Some(snapshot) = snapshot {
                                    publish_typing_snapshot(
                                        &ui_dispatcher,
                                        &startup_generation,
                                        expected_generation,
                                        snapshot,
                                    );
                                }
                            }
                            if !is_chat_message_event(&kind) {
                                if let Some(database) = realtime_ctx.database.clone() {
                                    tokio::spawn(async move {
                                        if let Err(error) = database
                                            .complete_realtime_message_invalidation(
                                                conversation_id,
                                                message_id,
                                                kind,
                                                received_at,
                                            )
                                            .await
                                        {
                                            eprintln!(
                                                "[teams-realtime] inbox completion failed code={}",
                                                error.code
                                            );
                                        }
                                    });
                                }
                                continue;
                            }
                            let is_meeting_signal = kind == "call_event"
                                || (crate::domain::message::is_meeting_chat_id(&conversation_id)
                                    && matches!(
                                        kind.as_str(),
                                        "meeting_member_joined" | "thread_update"
                                    ));
                            if is_meeting_signal {
                                let should_fetch = {
                                    live_meeting_monitor
                                        .lock()
                                        .await
                                        .begin_lookup(&conversation_id)
                                };
                                if !should_fetch {
                                    // Coalesce burst call/member events for the same meeting thread.
                                } else {
                                    let live_auth = auth.clone();
                                    let live_http = http.clone();
                                    let live_authz = realtime_ctx.authz_cache.clone();
                                    let live_monitor = live_meeting_monitor.clone();
                                    let live_thread_id = conversation_id.clone();
                                    let live_dispatcher = ui_dispatcher.clone();
                                    let live_generation = startup_generation.clone();
                                    tokio::spawn(async move {
                                        let mt_region = live_authz
                                            .get(&live_auth)
                                            .await
                                            .ok()
                                            .map(|snap| snap.mt_region)
                                            .filter(|r| !r.is_empty())
                                            .unwrap_or_else(|| "amer".to_owned());
                                        let fetched = crate::application::live_meeting_monitor::fetch_live_meeting_state(
                                            &live_auth,
                                            &live_http,
                                            &mt_region,
                                            &live_thread_id,
                                        )
                                        .await;
                                        let now_ms = chrono::Utc::now().timestamp_millis();
                                        let active_list = {
                                            let mut monitor = live_monitor.lock().await;
                                            match fetched {
                                                Ok(state) => {
                                                    monitor.complete_lookup(
                                                        &live_thread_id,
                                                        state,
                                                        now_ms,
                                                    );
                                                    Some(monitor.active_meetings(now_ms))
                                                }
                                                Err(error) => {
                                                    monitor.cancel_lookup(&live_thread_id);
                                                    eprintln!("[live-meeting] realtime lookup failed: {error}");
                                                    None
                                                }
                                            }
                                        };
                                        if let Some(active_list) = active_list {
                                            let payload = serde_json::to_string(&active_list)
                                                .unwrap_or_else(|_| "[]".into());
                                            let _ = live_dispatcher.queue(move |mut object| {
                                                if live_generation.load(Ordering::Acquire)
                                                    == expected_generation
                                                {
                                                    object.as_mut().set_live_meetings_json(payload);
                                                }
                                            });
                                        }
                                    });
                                }
                            }
                            let selected_chat_at_event = selected_chat_id_state
                                .read()
                                .map(|value| value.clone())
                                .unwrap_or_default();
                            eprintln!(
                                "[teams-realtime] received kind={kind} chat={conversation_id} selected_chat={selected_chat_at_event} selected={}",
                                selected_chat_at_event == conversation_id,
                            );
                            let selection_at_event = selection_generation.load(Ordering::Acquire);
                            let fast_parsed = inline_resource.as_ref().and_then(|resource| {
                                let uid = own_user_id_for_userstore.as_deref().unwrap_or("");
                                crate::application::realtime_chat_sync::try_decode_inline_realtime_message(
                                    &conversation_id,
                                    uid,
                                    &kind,
                                    resource,
                                )
                            });
                            let mut fast_notification_handled = false;
                            if let Some(parsed) = fast_parsed.as_ref() {
                                let selected = selected_chat_at_event == conversation_id;
                                let is_incoming = !parsed.is_mine
                                    && !matches!(
                                        parsed.delivery_state.as_str(),
                                        "deleted" | "system"
                                    );
                                let fast_preview = parsed.sidebar_preview_for_conversation(
                                    conversation_id.ends_with("@thread.v2")
                                        || conversation_id.ends_with("@thread.tacv2"),
                                );
                                let mut row_patch = serde_json::json!({
                                    "chatId": conversation_id,
                                    "preview": fast_preview,
                                    "time": parsed.created_at,
                                });
                                if kind == "new_message" && !selected && is_incoming {
                                    row_patch["unread"] = serde_json::Value::String("1".into());
                                    row_patch["unreadKnown"] = serde_json::Value::Bool(true);
                                }
                                let row_patch_json =
                                    serde_json::Value::Array(vec![row_patch]).to_string();
                                let fast_messages_json =
                                    messages_json(std::slice::from_ref(parsed));

                                let (cached_title, cached_muted) = chat_meta_cache
                                    .read()
                                    .ok()
                                    .and_then(|guard| guard.get(&conversation_id).cloned())
                                    .unwrap_or_else(|| (String::new(), false));
                                let fast_notice = if kind == "new_message"
                                    && is_incoming
                                    && !cached_muted
                                {
                                    // The fast path owns this notification even when the
                                    // in-memory dedupe set says it was already handled.
                                    // Otherwise the slower reconciliation path can emit a
                                    // second notification for a duplicate realtime event.
                                    fast_notification_handled = true;
                                    let dedup_key =
                                        format!("desktop:{}:{}", conversation_id, parsed.id);
                                    if seen_realtime_notification_set.insert(dedup_key.clone()) {
                                        if seen_realtime_notifications.len() >= 256
                                            && let Some(evicted) =
                                                seen_realtime_notifications.pop_front()
                                        {
                                            seen_realtime_notification_set.remove(&evicted);
                                        }
                                        seen_realtime_notifications.push_back(dedup_key);
                                        let mentioned = own_user_id_for_userstore
                                            .as_deref()
                                            .is_some_and(|user_id| {
                                                crate::infrastructure::remote::teams::message_mentions_person(
                                                    &parsed.content.mentions,
                                                    user_id,
                                                )
                                            });
                                        Some(crate::application::notifications::IncomingMessage {
                                            generation: expected_generation,
                                            chat_id: conversation_id.clone(),
                                            message_id: parsed.id.clone(),
                                            title: if cached_title.is_empty() {
                                                parsed.sender_name.clone()
                                            } else {
                                                cached_title
                                            },
                                            sender_name: parsed.sender_name.clone(),
                                            sender_id: parsed.sender_id.clone(),
                                            preview: fast_preview,
                                            mentioned,
                                            muted: cached_muted,
                                        })
                                    } else {
                                        None
                                    }
                                } else {
                                    None
                                };

                                let generation = startup_generation.clone();
                                let selected_gen = selection_generation.clone();
                                let selected_chat_state = selected_chat_id_state.clone();
                                let event_chat_id = conversation_id.clone();
                                let selected_chat_at_event = selected_chat_at_event.clone();
                                let expected_selection = selection_at_event;
                                let _ = ui_dispatcher.queue(move |mut object| {
                                    if generation.load(Ordering::Acquire) != expected_generation {
                                        return;
                                    }
                                    use crate::application::notifications::ChatNotificationUpdate;
                                    if let Some(notice) = fast_notice {
                                        let queue =
                                            &mut object.as_mut().rust_mut().notification_updates;
                                        if queue.len() >= 64 {
                                            queue.pop_front();
                                        }
                                        queue.push_back(ChatNotificationUpdate::Incoming(notice));
                                    }
                                    object
                                        .as_mut()
                                        .set_chat_sync_updates_json(row_patch_json);
                                    let current_selected_chat_id = selected_chat_state
                                        .read()
                                        .map(|value| value.clone())
                                        .unwrap_or_default();
                                    if selected
                                        && realtime_event_still_targets_selected_chat(
                                            &event_chat_id,
                                            &selected_chat_at_event,
                                            &current_selected_chat_id,
                                            expected_selection,
                                            selected_gen.load(Ordering::Acquire),
                                        )
                                    {
                                        object
                                            .as_mut()
                                            .set_newer_messages_json(fast_messages_json.clone());
                                    }
                                    object.as_mut().queue_detached_chat_message(
                                        event_chat_id,
                                        fast_messages_json,
                                    );
                                });
                            }

                            let task_engine = engine.clone();
                            let task_database = realtime_ctx.database.clone();
                            let task_dispatcher = ui_dispatcher.clone();
                            let task_generation = startup_generation.clone();
                            let task_selected_state = selected_chat_id_state.clone();
                            let task_selection_gen = selection_generation.clone();
                            let task_own_user_id = own_user_id_for_userstore.clone();
                            let task_chat_meta_cache = Arc::clone(&chat_meta_cache);
                            let was_fast_published = fast_parsed.is_some();
                            tokio::spawn(async move {
                                if task_generation.load(Ordering::Acquire) != expected_generation {
                                    return;
                                }
                                // Serialize persistence per chat_id so burst messages commit
                                // in arrival order without blocking other conversations.
                                let _chat_gate = task_engine.chat_sync_gate(&conversation_id).await;
                                let result = apply_realtime_event_inline_with_message_id(
                                    &task_engine,
                                    conversation_id.clone(),
                                    &kind,
                                    message_id.as_deref(),
                                    inline_resource.as_ref(),
                                )
                                .await;
                                match result {
                                    Ok(mut sync_result) => {
                                        if let Some(chat) = sync_result.conversation.as_ref()
                                            && let Ok(mut guard) = task_chat_meta_cache.write()
                                        {
                                            guard.insert(
                                                chat.id.clone(),
                                                (chat.title.clone(), chat.muted),
                                            );
                                        }
                                        if kind == "pins_changed"
                                            && let Ok(ids) = task_engine
                                                .cached_pinned_chat_message_ids(
                                                    conversation_id.clone(),
                                                )
                                                .await
                                        {
                                            let update = serde_json::json!({"kind":"pins", "chatId":conversation_id, "ids":ids}).to_string();
                                            let generation = task_generation.clone();
                                            let _ = task_dispatcher.queue(move |mut object| {
                                                if generation.load(Ordering::Acquire)
                                                    == expected_generation
                                                {
                                                    object.as_mut().queue_chat_feature_update(update);
                                                }
                                            });
                                        }

                                        if let Some(database) = task_database.as_ref()
                                            && let Err(error) = database
                                                .complete_realtime_message_invalidation(
                                                    conversation_id.clone(),
                                                    message_id.clone(),
                                                    kind.clone(),
                                                    received_at,
                                                )
                                                .await
                                        {
                                            eprintln!(
                                                "[teams-realtime] inbox completion failed code={}",
                                                error.code
                                            );
                                        }
                                        let selected = selected_chat_at_event == conversation_id;
                                        let confirmed_incoming =
                                            sync_result.messages.as_ref().is_some_and(|page| {
                                                is_confirmed_incoming_message(
                                                    &page.items,
                                                    message_id.as_deref(),
                                                )
                                            });
                                        let currently_selected = task_selected_state
                                            .read()
                                            .map(|value| value.as_str() == conversation_id)
                                            .unwrap_or(false);
                                        if kind == "new_message"
                                            && !currently_selected
                                            && confirmed_incoming
                                            && task_engine
                                                .mark_chat_unread_local(conversation_id.clone())
                                                .await
                                                .is_ok()
                                            && let Some(chat) = sync_result.conversation.as_mut()
                                        {
                                            chat.is_unread = Some(true);
                                        }
                                        let hidden_chat = match sync_result.conversation.as_ref() {
                                            Some(chat) => match task_engine
                                                .chat_is_hidden(chat.id.clone())
                                                .await
                                            {
                                                Ok(hidden) => Some(hidden),
                                                Err(error) => {
                                                    eprintln!(
                                                        "[teams-realtime] hidden-chat lookup failed code={}",
                                                        error.code
                                                    );
                                                    None
                                                }
                                            },
                                            None => None,
                                        };
                                        let update_json = match (
                                            sync_result.conversation.as_ref(),
                                            hidden_chat,
                                        ) {
                                            (Some(chat), Some(false)) => Some(
                                                conversations_json(std::slice::from_ref(chat)),
                                            ),
                                            _ => None,
                                        };
                                        let notice = if !fast_notification_handled
                                            && kind == "new_message"
                                            && hidden_chat != Some(true)
                                        {
                                            match (
                                                sync_result.conversation.as_ref(),
                                                sync_result.messages.as_ref(),
                                                message_id.as_deref(),
                                            ) {
                                                (Some(chat), Some(page), Some(id))
                                                    if confirmed_incoming =>
                                                {
                                                    page.items
                                                        .iter()
                                                        .find(|message| message.id == id)
                                                        .map(|message| {
                                                            let mentioned = task_own_user_id
                                                                .as_deref()
                                                                .is_some_and(|user_id| {
                                                                    crate::infrastructure::remote::teams::message_mentions_person(
                                                                        &message.content.mentions,
                                                                        user_id,
                                                                    )
                                                                });
                                                            crate::application::notifications::IncomingMessage {
                                                                generation: expected_generation,
                                                                chat_id: chat.id.clone(),
                                                                message_id: message.id.clone(),
                                                                title: if chat.title.is_empty() {
                                                                    message.sender_name.clone()
                                                                } else {
                                                                    chat.title.clone()
                                                                },
                                                                sender_name: message.sender_name.clone(),
                                                                sender_id: message.sender_id.clone(),
                                                                preview: message.sidebar_preview_for_conversation(chat.chat_type != "oneOnOne"),
                                                                mentioned,
                                                                muted: chat.muted,
                                                            }
                                                        })
                                                }
                                                _ => None,
                                            }
                                        } else {
                                            None
                                        };
                                        let notice = match notice {
                                            Some(notice) => match task_engine
                                                .claim_notification_event(format!(
                                                    "desktop:{}:{}",
                                                    notice.chat_id, notice.message_id
                                                ))
                                                .await
                                            {
                                                Ok(true) => Some(notice),
                                                Ok(false) => None,
                                                Err(error) => {
                                                    eprintln!(
                                                        "[teams-realtime] notification dedupe lookup failed code={}",
                                                        error.code
                                                    );
                                                    Some(notice)
                                                }
                                            },
                                            None => None,
                                        };
                                        let notification_read = kind == "read_receipt"
                                            && sync_result
                                                .conversation
                                                .as_ref()
                                                .is_some_and(|chat| chat.is_unread == Some(false));
                                        let hidden_chat_ids = if kind == "thread_update" {
                                            task_engine.hidden_chat_ids().await.ok()
                                        } else {
                                            None
                                        };
                                        let chat_unread_count =
                                            task_engine.unread_non_muted_chat_count().await.ok();
                                        // Avoid re-replacing the whole timeline when the fast path
                                        // already appended this inline message to the UI.
                                        let messages = if was_fast_published
                                            && sync_result.applied_inline
                                            && kind != "message_update"
                                        {
                                            None
                                        } else {
                                            sync_result
                                                .updated_message
                                                .as_ref()
                                                .map(|message| {
                                                    (
                                                        messages_json(std::slice::from_ref(
                                                            message,
                                                        )),
                                                        None,
                                                    )
                                                })
                                                .or_else(|| {
                                                    sync_result.messages.as_ref().map(|page| {
                                                        (
                                                            messages_json(&page.items),
                                                            Some(page.has_more_older),
                                                        )
                                                    })
                                                })
                                        };
                                        let generation = task_generation.clone();
                                        let selected_gen = task_selection_gen.clone();
                                        let selected_chat_state = task_selected_state.clone();
                                        let event_chat_id = conversation_id.clone();
                                        let selected_chat_at_event = selected_chat_at_event.clone();
                                        let expected_selection = selection_at_event;
                                        let _ = task_dispatcher.queue(move |mut object| {
                                            if generation.load(Ordering::Acquire)
                                                != expected_generation
                                            {
                                                return;
                                            }
                                            use crate::application::notifications::ChatNotificationUpdate;
                                            if let Some(update) = notice
                                                .map(ChatNotificationUpdate::Incoming)
                                                .or_else(|| {
                                                    notification_read.then(|| {
                                                        ChatNotificationUpdate::Read(
                                                            event_chat_id.clone(),
                                                        )
                                                    })
                                                })
                                            {
                                                let queue = &mut object
                                                    .as_mut()
                                                    .rust_mut()
                                                    .notification_updates;
                                                if queue.len() >= 64 {
                                                    queue.pop_front();
                                                }
                                                queue.push_back(update);
                                            }
                                            if let Some(ids) = hidden_chat_ids {
                                                object.as_mut().set_hidden_chat_ids(ids);
                                            }
                                            if let Some(count) = chat_unread_count {
                                                object.as_mut().set_chat_unread_count(count);
                                            }
                                            if let Some(json) = update_json {
                                                object
                                                    .as_mut()
                                                    .set_chat_sync_updates_json(String::from(json));
                                            }
                                            let current_selected_chat_id = selected_chat_state
                                                .read()
                                                .map(|value| value.clone())
                                                .unwrap_or_default();
                                            if selected
                                                && realtime_event_still_targets_selected_chat(
                                                    &event_chat_id,
                                                    &selected_chat_at_event,
                                                    &current_selected_chat_id,
                                                    expected_selection,
                                                    selected_gen.load(Ordering::Acquire),
                                                )
                                                && let Some((json, has_more)) = messages
                                            {
                                                object
                                                    .as_mut()
                                                    .set_messages_json(String::from(json));
                                                if let Some(has_more) = has_more {
                                                    object
                                                        .as_mut()
                                                        .set_has_more_older_messages(has_more);
                                                }
                                            }
                                        });
                                    }
                                    Err(error) => {
                                        eprintln!(
                                            "[teams-realtime] conversation sync failed code={}",
                                            error.code
                                        );
                                        if let Some(database) = task_database.as_ref() {
                                            let account = task_own_user_id.clone();
                                            let _ = database
                                                .persist_realtime_message_invalidation(
                                                    account,
                                                    conversation_id.clone(),
                                                    message_id.clone(),
                                                    kind.clone(),
                                                    received_at,
                                                    inline_resource,
                                                )
                                                .await;
                                            let _ = database
                                                .defer_realtime_message_invalidation(
                                                    conversation_id,
                                                    message_id,
                                                    kind,
                                                    received_at,
                                                )
                                                .await;
                                        }
                                    }
                                }
                            });
                        }
                        crate::infrastructure::remote::teams_realtime::RealtimeEvent::IncomingCallPush {
                            body,
                            surl,
                            received_at,
                            ..
                        } => {
                            let Some(notif) =
                                crate::infrastructure::remote::teams::incoming_call::decode_incoming_call_push(
                                    &body,
                                    received_at,
                                )
                            else {
                                continue;
                            };
                            backend_incoming::receive(
                                notif, surl, hub_handle.clone(), auth.clone(),
                                realtime_ctx.active_incoming_ring.clone(), ui_dispatcher.clone(),
                                startup_generation.clone(), expected_generation,
                            ).await;
                        }
                        crate::infrastructure::remote::teams_realtime::RealtimeEvent::OtherDeviceCallPush {
                            evt,
                            body,
                            ..
                        } => {
                            let mut guard = realtime_ctx.other_device_call_tracker.lock().await;
                            let changed = guard.apply_push(evt, &body);
                            let next = guard.current_banner_call();
                            drop(guard);
                            if changed
                                || (evt == crate::application::other_device_call::EVT_OTHER_DEVICE_CALL_START
                                    && next.is_some())
                            {
                                publish_other_device_banner_snapshot(
                                    next,
                                    &ui_dispatcher,
                                    &startup_generation,
                                    expected_generation,
                                );
                            }
                        }
                        crate::infrastructure::remote::teams_realtime::RealtimeEvent::CalendarInvalidated {
                            source,
                            ..
                        } => {
                            let now = std::time::Instant::now();
                            let within_debounce = last_calendar_delta_trigger
                                .is_some_and(|last| now.duration_since(last) < std::time::Duration::from_secs(2));
                            if within_debounce {
                                continue;
                            }
                            last_calendar_delta_trigger = Some(now);
                            eprintln!("[calendar-delta] triggered by push source={source}");
                            if let Some(database) = realtime_ctx.database.clone() {
                                let data = realtime_ctx.startup_data.clone();
                                let sync_auth = auth.clone();
                                let sync_authz_cache = realtime_ctx.authz_cache.clone();
                                let live_monitor = realtime_ctx.live_meeting_monitor.clone();
                                let dispatcher = ui_dispatcher.clone();
                                let generation = startup_generation.clone();
                                let calendar_sync_coordinator =
                                    realtime_ctx.calendar_sync_coordinator.clone();
                                let reminder_notify = realtime_ctx.reminder_notify.clone();
                                tokio::spawn(async move {
                                    run_calendar_delta_sync(
                                        &sync_auth,
                                        &sync_authz_cache,
                                        &live_monitor,
                                        &data,
                                        &database,
                                        &dispatcher,
                                        &generation,
                                        expected_generation,
                                        &calendar_sync_coordinator,
                                        &reminder_notify,
                                    )
                                    .await;
                                });
                            }
                        }
                        crate::infrastructure::remote::teams_realtime::RealtimeEvent::MessageLoss => {
                            let replay_engine = engine.clone();
                            let replay_selected = selected_chat_id_state.clone();
                            let replay_sel_gen = selection_generation.clone();
                            let replay_gen = startup_generation.clone();
                            let replay_dispatcher = ui_dispatcher.clone();
                            tokio::spawn(async move {
                                replay_received_chat_events(
                                    &replay_engine,
                                    &replay_selected,
                                    &replay_sel_gen,
                                    &replay_gen,
                                    expected_generation,
                                    &replay_dispatcher,
                                )
                                .await;
                            });
                            spawn_reconnect_chat_reconciliation(
                                engine.clone(),
                                selected_chat_id_state.clone(),
                                selection_generation.clone(),
                                startup_generation.clone(),
                                expected_generation,
                                ui_dispatcher.clone(),
                                reconnect_chat_sync_running.clone(),
                                reconnect_chat_sync_requested.clone(),
                            );
                            let activity_auth = auth.clone();
                            let activity_authz = realtime_ctx.authz_cache.clone();
                            let activity_data = realtime_ctx.startup_data.clone();
                            let activity_db = realtime_ctx.database.clone();
                            let activity_state = realtime_ctx.activity_feed_snapshot.clone();
                            let activity_dispatcher = ui_dispatcher.clone();
                            let activity_generation = startup_generation.clone();
                            tokio::spawn(async move {
                                sync_activity_feed_and_publish(
                                    &activity_auth,
                                    &activity_authz,
                                    &activity_data,
                                    activity_db.as_ref(),
                                    &activity_state,
                                    &activity_dispatcher,
                                    &activity_generation,
                                    expected_generation,
                                )
                                .await;
                            });
                        }
                        crate::infrastructure::remote::teams_realtime::RealtimeEvent::Presence {
                            user_id,
                            availability,
                            activity,
                            out_of_office,
                        } => {
                            let snapshot = crate::infrastructure::local::database::CachedPresence {
                                user_id,
                                availability,
                                activity,
                                out_of_office,
                                observed_at: std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .unwrap_or_default()
                                    .as_millis()
                                    .min(u64::MAX as u128) as u64,
                                last_seen_at: None,
                            };
                            let snapshot_user_id =
                                crate::infrastructure::remote::teams_presence::normalize_id(
                                    &snapshot.user_id,
                                );
                            let own_availability = snapshot.availability.clone();
                            let own_activity = snapshot.activity.clone();
                            let own_oof = snapshot.out_of_office;
                            let payload = crate::startup_data::presence_updates_json(
                                std::slice::from_ref(&snapshot),
                            );
                            let generation = startup_generation.clone();
                            let _ = ui_dispatcher.queue(move |mut object| {
                                if generation.load(Ordering::Acquire) == expected_generation {
                                    object
                                        .as_mut()
                                        .queue_chat_presence_updates(payload);
                                    let profile: serde_json::Value = serde_json::from_str(
                                        object.profile_json(),
                                    )
                                    .unwrap_or(serde_json::Value::Null);
                                    let own_user_id = profile
                                        .get("id")
                                        .or_else(|| profile.get("userId"))
                                        .and_then(serde_json::Value::as_str)
                                        .unwrap_or_default();
                                    let is_current_user = !own_user_id.is_empty()
                                        && crate::infrastructure::remote::teams_presence::normalize_id(
                                            own_user_id,
                                        ) == snapshot_user_id;
                                    if is_current_user {
                                        let mut current: serde_json::Value = serde_json::from_str(
                                            object.account_presence_json(),
                                        )
                                        .unwrap_or_else(|_| serde_json::json!({}));
                                        if let Some(map) = current.as_object_mut() {
                                            map.insert(
                                                "availability".into(),
                                                serde_json::Value::String(own_availability),
                                            );
                                            if let Some(act) = own_activity {
                                                map.insert(
                                                    "activity".into(),
                                                    serde_json::Value::String(act),
                                                );
                                            }
                                            map.insert(
                                                "outOfOffice".into(),
                                                serde_json::Value::Bool(own_oof),
                                            );
                                        }
                                        object
                                            .as_mut()
                                            .set_account_presence_json(current.to_string());
                                    }
                                }
                            });
                            // The UI consumes the WebSocket event directly. Persist it separately
                            // so a slow local store can never hold back live presence updates.
                            let persist_engine = engine.clone();
                            tokio::spawn(async move {
                                if let Err(error) = persist_engine
                                    .save_realtime_presence(vec![snapshot])
                                    .await
                                {
                                    eprintln!(
                                        "[teams-presence] cache update failed: {}",
                                        error.code
                                    );
                                }
                            });
                        }
                        crate::infrastructure::remote::teams_realtime::RealtimeEvent::Typing {
                            conversation_id,
                            user_id,
                            display_name,
                            active,
                            event_timestamp_ms,
                        } => {
                            let needs_own_id = {
                                let mgr = typing_manager
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                                mgr.current_user_id().is_none()
                            };
                            if needs_own_id
                                && let Ok(own_user_id) = engine.current_display_user_id().await
                            {
                                let mut mgr = typing_manager
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                                mgr.set_current_user_id(Some(&own_user_id));
                            }
                            let (outcome, snapshot) = {
                                let mut mgr = typing_manager
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                                let outcome = mgr.on_typing(
                                    crate::application::typing_manager::TypingEvent {
                                        conversation_id,
                                        participant_id: user_id,
                                        display_name,
                                        active,
                                        event_timestamp_ms,
                                    },
                                    std::time::Instant::now(),
                                );
                                let snapshot = outcome
                                    .state_changed
                                    .then(|| Arc::new(mgr.snapshot()));
                                (outcome, snapshot)
                            };
                            if outcome.schedule_changed {
                                typing_expiry_notify.notify_one();
                            }
                            if let Some(snapshot) = snapshot {
                                publish_typing_snapshot(
                                    &ui_dispatcher,
                                    &startup_generation,
                                    expected_generation,
                                    snapshot,
                                );
                            }
                        }
                    }
                }
            }
        }
        let cleared_on_exit = {
            let mut mgr = typing_manager
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            mgr.clear_all()
        };
        if cleared_on_exit {
            typing_expiry_notify.notify_one();
            publish_typing_snapshot(
                &ui_dispatcher,
                &startup_generation,
                expected_generation,
                Arc::new(std::collections::HashMap::new()),
            );
        }
        realtime_ctx
            .realtime_hub
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
    });

    tokio::time::timeout(REALTIME_CONNECT_DEADLINE, realtime_ready_rx)
        .await
        .map(|result| result.is_ok())
        .unwrap_or(false)
}

fn publish_typing_snapshot(
    ui_dispatcher: &backend_model::UiDispatcher,
    startup_generation: &Arc<AtomicU64>,
    expected_generation: u64,
    snapshot: Arc<crate::application::typing_manager::TypingStateSnapshot>,
) {
    let generation = startup_generation.clone();
    let _ = ui_dispatcher.queue(move |mut object| {
        if generation.load(Ordering::Acquire) == expected_generation {
            object.as_mut().set_typing_snapshot(snapshot);
        }
    });
}

#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
async fn sync_activity_feed_and_publish(
    auth: &AuthService,
    authz_cache: &crate::infrastructure::remote::teams::AuthzRegionCache,
    startup_data: &StartupData,
    database: Option<&Database>,
    activity_feed_snapshot: &Arc<
        tokio::sync::Mutex<crate::application::activity_badge::ActivityFeedSnapshot>,
    >,
    ui_dispatcher: &backend_model::UiDispatcher,
    startup_generation: &Arc<AtomicU64>,
    expected_generation: u64,
) {
    if startup_generation.load(Ordering::Acquire) != expected_generation {
        return;
    }
    let chat_service_url = authz_cache
        .get(auth)
        .await
        .ok()
        .and_then(|snapshot| snapshot.chat_service_url);
    let mut snapshot = match startup_data
        .sync_activity_feed(chat_service_url.as_deref())
        .await
    {
        Ok(snapshot) => snapshot,
        Err(error) => {
            eprintln!("[activity-feed] sync failed code={}", error.code);
            return;
        }
    };
    if startup_generation.load(Ordering::Acquire) != expected_generation {
        return;
    }
    let bell_count = {
        let mut current = activity_feed_snapshot.lock().await;
        snapshot.preserve_local_seen_from(&current);
        *current = snapshot.clone();
        let bell_count = snapshot.bell_count();
        if let Some(database) = database {
            let _ = database.save_activity_feed_snapshot(snapshot.clone()).await;
        }
        bell_count
    };
    let generation = startup_generation.clone();
    let _ = ui_dispatcher.queue(move |mut object| {
        if generation.load(Ordering::Acquire) == expected_generation {
            object.as_mut().set_activity_unread_count(bell_count);
        }
    });
}

fn is_confirmed_incoming_message(
    messages: &[crate::domain::message::Message],
    message_id: Option<&str>,
) -> bool {
    let Some(message_id) = message_id else {
        return false;
    };
    messages
        .iter()
        .find(|message| message.id == message_id)
        .is_some_and(|message| {
            !message.is_mine && !matches!(message.delivery_state.as_str(), "deleted" | "system")
        })
}

fn realtime_event_still_targets_selected_chat(
    event_chat_id: &str,
    selected_chat_at_event: &str,
    current_selected_chat_id: &str,
    selection_generation_at_event: u64,
    current_selection_generation: u64,
) -> bool {
    event_chat_id == selected_chat_at_event
        && event_chat_id == current_selected_chat_id
        && selection_generation_at_event == current_selection_generation
}

fn publish_reauth_required(
    ui_dispatcher: &backend_model::UiDispatcher,
    startup_generation: &Arc<AtomicU64>,
    expected_generation: u64,
) {
    let generation = Arc::clone(startup_generation);
    let _ = ui_dispatcher.queue(move |mut object| {
        if generation.load(Ordering::Acquire) == expected_generation
            && object.rust().auth.reauth_required()
        {
            object.as_mut().set_reauth_required(true);
        }
    });
}

#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
async fn replay_received_chat_events(
    engine: &MessageEngine<StartupData>,
    selected_chat_id_state: &Arc<std::sync::RwLock<String>>,
    selection_generation: &Arc<AtomicU64>,
    startup_generation: &Arc<AtomicU64>,
    expected_generation: u64,
    ui_dispatcher: &backend_model::UiDispatcher,
) {
    let selected = selected_chat_id_state
        .read()
        .map(|value| value.clone())
        .unwrap_or_default();
    let reconciled = match engine
        .replay_pending_realtime_message_invalidations(
            (!selected.is_empty()).then_some(selected),
            &|| startup_generation.load(Ordering::Acquire) == expected_generation,
        )
        .await
    {
        Ok(reconciled) => reconciled,
        Err(error) => {
            eprintln!(
                "[teams-realtime] durable inbox replay failed code={}",
                error.code
            );
            return;
        }
    };
    let mut conversations = Vec::new();
    for chat_id in &reconciled {
        if !engine.chat_is_hidden(chat_id.clone()).await.unwrap_or(true)
            && let Ok(Some(chat)) = engine.cached_chat(chat_id.clone()).await
        {
            conversations.push(chat);
        }
    }
    publish_chat_deltas(
        conversations,
        None,
        startup_generation,
        expected_generation,
        ui_dispatcher,
    );
    publish_local_read_model(
        engine,
        ui_dispatcher,
        startup_generation,
        expected_generation,
        selected_chat_id_state,
        selection_generation,
        sync_projection_changes(reconciled.iter().cloned(), !reconciled.is_empty()),
    )
    .await;
}

#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
async fn warm_recent_chats(
    engine: &MessageEngine<StartupData>,
    selected_chat_id_state: &Arc<std::sync::RwLock<String>>,
    selection_generation: &Arc<AtomicU64>,
    startup_generation: &Arc<AtomicU64>,
    expected_generation: u64,
    ui_dispatcher: &backend_model::UiDispatcher,
    reconnect: bool,
) {
    if startup_generation.load(Ordering::Acquire) != expected_generation {
        return;
    }
    let selected = selected_chat_id_state
        .read()
        .map(|value| value.clone())
        .unwrap_or_default();
    let priority = (!selected.is_empty()).then_some(selected.as_str());
    let keep_going = || startup_generation.load(Ordering::Acquire) == expected_generation;
    let outcome = if reconnect {
        sync_reconnected_chats(engine, priority, &keep_going).await
    } else {
        sync_startup_chats(engine, priority, &keep_going).await
    };
    if !keep_going() {
        return;
    }
    publish_chat_sync_outcome(
        engine,
        ui_dispatcher,
        startup_generation,
        expected_generation,
        selected_chat_id_state,
        selection_generation,
        if reconnect {
            "reconnect reconciliation"
        } else {
            "startup warmup"
        },
        outcome,
    )
    .await;
}

async fn publish_chat_sync_outcome(
    engine: &MessageEngine<StartupData>,
    ui_dispatcher: &backend_model::UiDispatcher,
    startup_generation: &Arc<AtomicU64>,
    expected_generation: u64,
    selected_chat_id_state: &Arc<std::sync::RwLock<String>>,
    selection_generation: &Arc<AtomicU64>,
    phase: &str,
    outcome: StartupChatSync,
) {
    if startup_generation.load(Ordering::Acquire) != expected_generation {
        return;
    }
    if outcome.requires_reauthentication {
        publish_reauth_required(ui_dispatcher, startup_generation, expected_generation);
        return;
    }
    if let Some(error) = outcome.issue.as_ref() {
        eprintln!("[chat-sync] {phase} failed code={}", error.code);
    }
    if crate::startup_trace::enabled() {
        crate::startup_trace::event(
            "visible_chat_warmup_completed",
            expected_generation,
            phase,
            &format!(
                "queued={} completed={} changed={} catalog_page_synced={}",
                outcome.queued_chat_count,
                outcome.completed_chat_count,
                outcome.changed_chat_ids.len(),
                outcome.catalog_page_synced,
            ),
        );
    }
    let mut conversations = Vec::new();
    if outcome.catalog_page_synced
        && let Ok(page) = engine.list_cached_chats().await
    {
        conversations.extend(page.items);
    }
    let mut seen: HashSet<_> = conversations.iter().map(|chat| chat.id.clone()).collect();
    for chat_id in &outcome.changed_chat_ids {
        if seen.insert(chat_id.clone())
            && !engine.chat_is_hidden(chat_id.clone()).await.unwrap_or(true)
            && let Ok(Some(chat)) = engine.cached_chat(chat_id.clone()).await
        {
            conversations.push(chat);
        }
    }
    let projection_unread_changed = outcome.catalog_page_synced
        || outcome.hidden_chat_ids.is_some()
        || !outcome.changed_chat_ids.is_empty();
    publish_chat_deltas(
        conversations,
        outcome.hidden_chat_ids,
        startup_generation,
        expected_generation,
        ui_dispatcher,
    );
    publish_local_read_model(
        engine,
        ui_dispatcher,
        startup_generation,
        expected_generation,
        selected_chat_id_state,
        selection_generation,
        sync_projection_changes(
            outcome.changed_chat_ids.iter().cloned(),
            projection_unread_changed,
        ),
    )
    .await;
}

fn sync_projection_changes(
    chat_ids: impl IntoIterator<Item = String>,
    unread_changed: bool,
) -> LocalProjectionUpdates {
    let mut changes = LocalProjectionUpdates {
        unread_changed,
        ..LocalProjectionUpdates::default()
    };
    changes.chat_ids.extend(chat_ids);
    changes
}

#[derive(Default)]
struct LocalProjectionUpdates {
    chat_ids: BTreeSet<String>,
    unread_changed: bool,
    refresh_selected_chat: bool,
}

impl LocalProjectionUpdates {
    fn is_empty(&self) -> bool {
        self.chat_ids.is_empty() && !self.unread_changed && !self.refresh_selected_chat
    }
}

fn spawn_reconnect_chat_reconciliation(
    engine: MessageEngine<StartupData>,
    selected_chat_id_state: Arc<std::sync::RwLock<String>>,
    selection_generation: Arc<AtomicU64>,
    startup_generation: Arc<AtomicU64>,
    expected_generation: u64,
    ui_dispatcher: backend_model::UiDispatcher,
    running: Arc<AtomicBool>,
    requested: Arc<AtomicBool>,
) {
    if startup_generation.load(Ordering::Acquire) != expected_generation {
        return;
    }
    if running
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        requested.store(true, Ordering::Release);
        return;
    }
    tokio::spawn(async move {
        loop {
            requested.store(false, Ordering::Release);
            warm_recent_chats(
                &engine,
                &selected_chat_id_state,
                &selection_generation,
                &startup_generation,
                expected_generation,
                &ui_dispatcher,
                true,
            )
            .await;
            if requested.swap(false, Ordering::AcqRel) {
                continue;
            }
            running.store(false, Ordering::Release);
            if requested.swap(false, Ordering::AcqRel)
                && running
                    .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
            {
                continue;
            }
            break;
        }
    });
}

fn publish_chat_deltas(
    conversations: Vec<Conversation>,
    hidden_chat_ids: Option<HashSet<String>>,
    startup_generation: &Arc<AtomicU64>,
    expected_generation: u64,
    ui_dispatcher: &backend_model::UiDispatcher,
) {
    if conversations.is_empty() && hidden_chat_ids.is_none() {
        return;
    }
    let rows = (!conversations.is_empty()).then(|| conversations_json(&conversations));
    let generation = startup_generation.clone();
    let _ = ui_dispatcher.queue(move |mut object| {
        if generation.load(Ordering::Acquire) == expected_generation {
            if let Some(ids) = hidden_chat_ids {
                object.as_mut().set_hidden_chat_ids(ids);
            }
            if let Some(rows) = rows {
                object.as_mut().set_chat_sync_updates_json(rows);
            }
        }
    });
}

#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
async fn publish_local_read_model(
    engine: &MessageEngine<StartupData>,
    ui_dispatcher: &backend_model::UiDispatcher,
    startup_generation: &Arc<AtomicU64>,
    expected_generation: u64,
    selected_chat_id_state: &Arc<std::sync::RwLock<String>>,
    selection_generation: &Arc<AtomicU64>,
    changes: LocalProjectionUpdates,
) {
    if changes.is_empty() {
        return;
    }
    let unread_count = changes
        .unread_changed
        .then(|| async { engine.unread_non_muted_chat_count().await.ok() });
    let unread_count = match unread_count {
        Some(read) => read.await,
        None => None,
    };

    let mut changed_conversations = Vec::new();
    for chat_id in &changes.chat_ids {
        if let Ok(Some(conversation)) = engine.cached_chat(chat_id.clone()).await {
            changed_conversations.push(conversation);
        }
    }
    let catalog_updates = if changed_conversations.is_empty() {
        None
    } else {
        Some(conversations_json(&changed_conversations))
    };
    let selected_chat_id = selected_chat_id_state
        .read()
        .map(|selected| selected.clone())
        .unwrap_or_default();
    let expected_selection = selection_generation.load(Ordering::Acquire);
    let should_refresh_selected =
        changes.refresh_selected_chat || changes.chat_ids.contains(&selected_chat_id);
    let selected_page = if selected_chat_id.is_empty() || !should_refresh_selected {
        None
    } else {
        engine
            .local_latest_messages_for_projection(selected_chat_id.clone())
            .await
            .ok()
    };
    let selected_rows = selected_page
        .as_ref()
        .map(|page| (messages_json(&page.items), page.has_more_older));
    let selected_generation = selection_generation.clone();
    let selected_state = selected_chat_id_state.clone();
    let generation = startup_generation.clone();
    let _ = ui_dispatcher.queue(move |mut object| {
        if generation.load(Ordering::Acquire) != expected_generation {
            return;
        }
        if let Some(count) = unread_count {
            object.as_mut().set_chat_unread_count(count);
        }
        if let Some(updates) = catalog_updates {
            object.as_mut().set_chat_sync_updates_json(updates);
        }
        let still_selected = selected_state
            .read()
            .is_ok_and(|selected| *selected == selected_chat_id);
        if still_selected
            && selected_generation.load(Ordering::Acquire) == expected_selection
            && let Some((rows, has_more_older)) = selected_rows
        {
            object.as_mut().set_messages_json(rows);
            object.as_mut().set_has_more_older_messages(has_more_older);
        }
    });
}

fn start_chat_warmup_and_projection(
    engine: MessageEngine<StartupData>,
    ui_dispatcher: backend_model::UiDispatcher,
    startup_generation: Arc<AtomicU64>,
    expected_generation: u64,
    selected_chat_id_state: Arc<std::sync::RwLock<String>>,
    selection_generation: Arc<AtomicU64>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        // Cache eviction is best-effort maintenance. Run bounded RocksDB write
        // transactions in the background and yield between batches so startup,
        // realtime writes, and local history pagination can use the writer.
        let maintenance_engine = engine.clone();
        tokio::spawn(async move {
            // The cache has an existing size budget, so age cleanup is not
            // urgent at process start. Let first paint and account warmup use
            // the single RocksDB writer before doing this best-effort work.
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
            loop {
                let batch_started = std::time::Instant::now();
                match maintenance_engine.maintain_message_cache().await {
                    Ok(0) => break,
                    Ok(evicted_pages) => {
                        if crate::startup_trace::enabled() {
                            crate::startup_trace::event(
                                "message_cache_maintenance_batch",
                                expected_generation,
                                "cache-maintenance",
                                &format!(
                                    "evicted_pages={evicted_pages} transaction_limit=8 elapsed_us={}",
                                    batch_started.elapsed().as_micros(),
                                ),
                            );
                        }
                        tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                    }
                    Err(error) => {
                        eprintln!(
                            "[message-cache] background maintenance failed code={}",
                            error.code
                        );
                        break;
                    }
                }
            }
        });
        match engine.resume_safe_outgoing_messages().await {
            Ok(reconciled) if !reconciled.is_empty() => {
                let mut changed_chat_ids = Vec::new();
                for (chat_id, _) in reconciled {
                    if !changed_chat_ids.contains(&chat_id) {
                        changed_chat_ids.push(chat_id);
                    }
                }
                let mut changed_conversations = Vec::new();
                for chat_id in &changed_chat_ids {
                    if let Ok(Some(conversation)) = engine.cached_chat(chat_id.clone()).await {
                        changed_conversations.push(conversation);
                    }
                }
                let catalog_updates = (!changed_conversations.is_empty())
                    .then(|| conversations_json(&changed_conversations));
                let selected_chat_id = selected_chat_id_state
                    .read()
                    .map(|selected| selected.clone())
                    .unwrap_or_default();
                let expected_selection = selection_generation.load(Ordering::Acquire);
                let selected_page = if changed_chat_ids.contains(&selected_chat_id) {
                    engine.latest_messages(selected_chat_id.clone()).await.ok()
                } else {
                    None
                };
                let selected_rows = selected_page
                    .as_ref()
                    .map(|page| messages_json(&page.items));
                let selected_has_more = selected_page.as_ref().map(|page| page.has_more_older);
                let generation = startup_generation.clone();
                let selected_generation = selection_generation.clone();
                let selected_state = selected_chat_id_state.clone();
                let _ = ui_dispatcher.queue(move |mut object| {
                    if generation.load(Ordering::Acquire) != expected_generation {
                        return;
                    }
                    if let Some(rows) = catalog_updates {
                        object.as_mut().set_chat_sync_updates_json(rows);
                    }
                    let current_selected = selected_state
                        .read()
                        .map(|selected| selected.clone())
                        .unwrap_or_default();
                    if current_selected == selected_chat_id
                        && selected_generation.load(Ordering::Acquire) == expected_selection
                        && let (Some(rows), Some(has_more)) = (selected_rows, selected_has_more)
                    {
                        object.as_mut().set_messages_json(rows);
                        object.as_mut().set_has_more_older_messages(has_more);
                    }
                });
            }
            Ok(_) => {}
            Err(error) => eprintln!(
                "[message-outbox] safe startup recovery failed code={}",
                error.code
            ),
        }
        let mut projection_tasks = tokio::task::JoinSet::new();
        let projection_engine = engine.clone();
        let projection_dispatcher = ui_dispatcher.clone();
        let projection_generation = startup_generation.clone();
        let projection_selected_chat = selected_chat_id_state.clone();
        let projection_selection_generation = selection_generation.clone();
        projection_tasks.spawn(async move {
            let mut local_changes = projection_engine.subscribe_local_changes();
            loop {
                if projection_generation.load(Ordering::Acquire) != expected_generation
                    || local_changes.changed().await.is_err()
                {
                    break;
                }
                // Coalesce adjacent committed writes before refreshing the
                // small GPUI read model, as in the LMDB implementation.
                let debounce = tokio::time::Instant::now() + std::time::Duration::from_millis(100);
                loop {
                    tokio::select! {
                        changed = local_changes.changed() => {
                            if changed.is_err() {
                                return;
                            }
                        }
                        _ = tokio::time::sleep_until(debounce) => break,
                    }
                }
                if projection_generation.load(Ordering::Acquire) != expected_generation {
                    break;
                }
                publish_local_read_model(
                    &projection_engine,
                    &projection_dispatcher,
                    &projection_generation,
                    expected_generation,
                    &projection_selected_chat,
                    &projection_selection_generation,
                    LocalProjectionUpdates {
                        unread_changed: true,
                        refresh_selected_chat: true,
                        ..LocalProjectionUpdates::default()
                    },
                )
                .await;
            }
        });
        if startup_generation.load(Ordering::Acquire) != expected_generation {
            return;
        }
        warm_recent_chats(
            &engine,
            &selected_chat_id_state,
            &selection_generation,
            &startup_generation,
            expected_generation,
            &ui_dispatcher,
            false,
        )
        .await;
        let completion_generation = startup_generation.clone();
        let _ = ui_dispatcher.queue(move |mut object| {
            if completion_generation.load(Ordering::Acquire) == expected_generation {
                // Keep the startup empty state hidden until both the local
                // catalog publication and its first background reconciliation
                // have had a chance to reach the UI.
                object.as_mut().set_chat_catalog_initial_sync_complete(true);
            }
        });

        // The projection task sleeps until committed local writes notify it.
        let _ = projection_tasks.join_next().await;
    })
}

impl backend_model::AppBackend {
    pub(crate) fn invalidate_message_pages(mut self: Pin<&mut Self>) {
        self.rust()
            .message_page_generation
            .fetch_add(1, Ordering::AcqRel);
        self.as_mut().rust_mut().older_page_cancel = None;
        self.as_mut().set_older_messages_json("[]".into());
        self.as_mut().set_newer_messages_json("[]".into());
        self.as_mut().set_loading_older_messages(false);
        self.as_mut().set_loading_newer_messages(false);
        self.as_mut().set_has_more_older_messages(false);
        self.as_mut().set_has_more_newer_messages(false);
    }

    pub(crate) fn spawn_message_query<T, F, Fut>(
        &self,
        query: F,
    ) -> Option<tokio::task::JoinHandle<Result<T, AppError>>>
    where
        T: Send + 'static,
        F: FnOnce(MessageEngine<StartupData>) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<T, AppError>> + Send + 'static,
    {
        let runtime = TOKIO_HANDLE.get()?;
        let engine_slot = self.rust().message_engine.clone();
        let message_query_slot = self.rust().message_query_slot.clone();
        Some(runtime.spawn(async move {
            let slot = message_query_slot
                .acquire_owned()
                .await
                .map_err(|_| AppError::new("local_store", "A consulta local foi interrompida."))?;
            let engine = engine_slot.lock().await.clone().ok_or_else(|| {
                AppError::new(
                    "auth_required",
                    "A conta não está disponível para pesquisa.",
                )
            })?;
            // The caller can cancel admission or discard the result. The
            // running query holds the slot until the blocking store is done.
            tokio::spawn(async move {
                let _slot = slot;
                query(engine).await
            })
            .await
            .map_err(|_| AppError::new("local_store", "A consulta local foi interrompida."))?
        }))
    }

    pub fn start_chat_call_url(
        &self,
        chat_id: String,
        with_video: bool,
    ) -> impl Future<Output = Result<String, AppError>> + Send + 'static {
        let engine_slot = self.rust().message_engine.clone();
        async move {
            let engine = engine_slot.lock().await.clone().ok_or_else(|| {
                AppError::new(
                    "auth_required",
                    "A conta não está disponível para chamadas.",
                )
            })?;
            engine.start_chat_call_with_mode(chat_id, with_video).await
        }
    }

    pub fn create_echo_test_bot_thread(
        &self,
    ) -> impl Future<Output = Result<String, AppError>> + Send + 'static {
        let engine_slot = self.rust().message_engine.clone();
        async move {
            let engine = engine_slot.lock().await.clone().ok_or_else(|| {
                AppError::new(
                    "auth_required",
                    "A conta não está disponível para chamadas.",
                )
            })?;
            engine.create_echo_test_bot_thread().await
        }
    }

    pub fn create_client_message_id(self: Pin<&mut Self>) -> String {
        String::from(format!("local:{}", uuid::Uuid::new_v4()))
    }

    pub fn initialize(self: Pin<&mut Self>) {
        backend_auth::initialize(self);
    }

    pub fn retry_startup(self: Pin<&mut Self>) {
        backend_auth::retry_startup(self);
    }

    pub fn sign_in(self: Pin<&mut Self>) {
        backend_auth::sign_in(self);
    }

    pub fn restart_sign_in(self: Pin<&mut Self>) {
        backend_auth::restart_sign_in(self);
    }

    pub fn reauthenticate(self: Pin<&mut Self>) {
        backend_auth::reauthenticate(self);
    }

    pub fn reconnect_teams(self: Pin<&mut Self>) {
        backend_auth::reconnect_teams(self);
    }

    pub fn submit_sign_in_callback(self: Pin<&mut Self>, callback: String) {
        backend_auth::submit_sign_in_callback(self, callback);
    }

    pub fn fail_sign_in_browser(self: Pin<&mut Self>) {
        backend_auth::fail_sign_in_browser(self);
    }

    pub fn complete_sign_in(self: Pin<&mut Self>) {
        backend_auth::complete_sign_in(self);
    }

    pub fn cancel_sign_in(self: Pin<&mut Self>) {
        backend_auth::cancel_sign_in(self);
    }

    pub fn sign_out(self: Pin<&mut Self>) {
        backend_auth::sign_out(self);
    }

    pub fn set_account_presence(
        self: Pin<&mut Self>,
        availability: String,
        duration: String,
    ) -> bool {
        backend_account::set_presence(self, availability, duration)
    }

    pub fn set_account_status_message(
        self: Pin<&mut Self>,
        message: String,
        duration: String,
        show_when_messaged: bool,
    ) {
        backend_account::set_status_message(self, message, duration, show_when_messaged);
    }

    pub fn set_account_work_location(
        self: Pin<&mut Self>,
        location: String,
        ends_at: Option<String>,
    ) {
        backend_account::set_work_location(self, location, ends_at);
    }

    pub fn load_chat_pins(self: Pin<&mut Self>, chat_id: String) {
        backend_chats::load_chat_pins(self, chat_id);
    }

    pub fn select_chat(self: Pin<&mut Self>, chat_id: String) {
        backend_chats::select_chat(self, chat_id, true);
    }

    pub(crate) fn hide_chat(self: Pin<&mut Self>, chat_id: String) {
        backend_chats::hide_chat(self, chat_id);
    }

    pub fn start_chat_conversation(
        self: Pin<&mut Self>,
        recipients_json: String,
        topic: Option<String>,
        select_created_chat: bool,
    ) {
        backend_chats::start_chat_conversation(self, recipients_json, topic, select_created_chat);
    }

    pub fn mark_chat_unread_for_list(self: Pin<&mut Self>, chat_id: String) {
        backend_chats::mark_chat_unread_for_list(self, chat_id);
    }

    pub fn mark_chat_read_from_list(self: Pin<&mut Self>, chat_id: String) {
        backend_chats::mark_chat_read_from_list(self, chat_id);
    }

    pub fn restore_chat_from_hidden(self: Pin<&mut Self>, chat_id: String) {
        backend_chats::restore_chat_from_hidden(self, chat_id);
    }

    pub fn leave_group_from_list(self: Pin<&mut Self>, chat_id: String) {
        backend_chats::leave_group_from_list(self, chat_id);
    }

    pub(crate) fn restore_chat_selection(self: Pin<&mut Self>, chat_id: String) {
        backend_chats::select_chat(self, chat_id, false);
    }

    pub fn sync_visible_chat(self: Pin<&mut Self>, chat_id: String) {
        backend_chats::sync_visible_chat(self, chat_id);
    }

    pub fn sync_projected_chatlist_rows(self: Pin<&mut Self>, chat_ids: Vec<String>) {
        backend_chats::sync_projected_chatlist_rows(self, chat_ids);
    }

    pub fn load_message_image(
        self: Pin<&mut Self>,
        chat_id: String,
        message_id: String,
        source_kind: String,
        source_value: String,
    ) {
        backend_chats::load_message_image(self, chat_id, message_id, source_kind, source_value);
    }

    pub fn retry_message_image(
        self: Pin<&mut Self>,
        chat_id: String,
        message_id: String,
        source_kind: String,
        source_value: String,
    ) {
        backend_chats::retry_message_image(self, chat_id, message_id, source_kind, source_value);
    }

    pub fn load_older_messages(
        self: Pin<&mut Self>,
        chat_id: String,
        before_created_at: String,
        before_id: String,
    ) {
        backend_chats::load_older_messages(self, chat_id, before_created_at, before_id);
    }

    pub fn load_newer_messages(
        self: Pin<&mut Self>,
        chat_id: String,
        after_created_at: String,
        after_id: String,
    ) {
        backend_chats::load_newer_messages(self, chat_id, after_created_at, after_id);
    }

    pub fn load_more_chats(self: Pin<&mut Self>) {
        backend_chats::load_more_chats(self);
    }

    pub fn load_team_catalog(self: Pin<&mut Self>) {
        backend_teams::load_team_catalog(self);
    }

    pub fn load_channel_post_threads(
        self: Pin<&mut Self>,
        team_id: String,
        channel_id: String,
        channel_name: String,
        request_id: String,
    ) {
        backend_teams::load_channel_post_threads(
            self,
            team_id,
            channel_id,
            channel_name,
            request_id,
        );
    }

    pub fn load_channel_files(
        self: Pin<&mut Self>,
        team_id: String,
        channel_id: String,
        folder_id: Option<String>,
        request_id: String,
    ) {
        backend_teams::load_channel_files(self, team_id, channel_id, folder_id, request_id);
    }

    pub fn load_channel_tabs(
        self: Pin<&mut Self>,
        team_id: String,
        channel_id: String,
        request_id: String,
    ) {
        backend_teams::load_channel_tabs(self, team_id, channel_id, request_id);
    }

    pub fn mutate_channel_files(
        self: Pin<&mut Self>,
        action: String,
        payload_json: String,
        request_id: String,
    ) {
        backend_teams::mutate_channel_files(self, action, payload_json, request_id);
    }

    pub fn create_channel_entry(
        self: Pin<&mut Self>,
        team_id: String,
        channel_id: String,
        channel_name: String,
        subject: String,
        body: String,
        request_id: String,
    ) {
        backend_teams::create_channel_entry(
            self,
            team_id,
            channel_id,
            channel_name,
            subject,
            body,
            request_id,
        );
    }

    pub fn append_channel_response(
        self: Pin<&mut Self>,
        team_id: String,
        channel_id: String,
        channel_name: String,
        parent_message_id: String,
        body: String,
        request_id: String,
    ) {
        backend_teams::append_channel_response(
            self,
            team_id,
            channel_id,
            channel_name,
            parent_message_id,
            body,
            request_id,
        );
    }

    pub fn set_chat_muted(self: Pin<&mut Self>, chat_id: String, muted: bool) {
        backend_chats::set_chat_muted(self, chat_id, muted);
    }

    pub fn set_chat_history_offline(self: Pin<&mut Self>, chat_id: String, keep_offline: bool) {
        backend_chats::set_chat_history_offline(self, chat_id, keep_offline);
    }

    pub fn change_chat_sections(self: Pin<&mut Self>, change_json: String) {
        backend_chats::change_chat_sections(self, change_json);
    }

    pub fn load_chat_members(self: Pin<&mut Self>, chat_id: String) {
        backend_chats::load_chat_members(self, chat_id);
    }

    pub fn load_chat_user_profile(self: Pin<&mut Self>, user_id: String) {
        backend_chats::load_chat_user_profile(self, user_id);
    }

    pub fn load_profile_hover_details(self: Pin<&mut Self>, user_id: String) {
        backend_chats::load_profile_hover_details(self, user_id);
    }

    pub fn load_chat_avatar_members(self: Pin<&mut Self>, chat_id: String) {
        backend_chats::load_chat_avatar_members(self, chat_id);
    }

    pub fn load_message_sender_profiles(
        self: Pin<&mut Self>,
        chat_id: String,
        members: Vec<(String, String)>,
    ) {
        backend_chats::load_message_sender_profiles(self, chat_id, members);
    }

    pub fn load_chat_unread_states(self: Pin<&mut Self>, chat_ids_json: String) {
        backend_chats::load_chat_unread_states(self, chat_ids_json);
    }

    pub fn translate_chat_message(
        self: Pin<&mut Self>,
        chat_id: String,
        message_id: String,
        target_language: String,
    ) {
        backend_chats::translate_chat_message(self, chat_id, message_id, target_language);
    }

    pub fn ask_chat_assistant(
        self: Pin<&mut Self>,
        chat_id: String,
        prompt: String,
        locale: String,
    ) {
        backend_chats::ask_chat_assistant(self, chat_id, prompt, locale);
    }

    pub fn send_message(
        self: Pin<&mut Self>,
        chat_id: String,
        body: String,
        mentions_json: String,
        important: bool,
        client_message_id: String,
    ) {
        backend_messages::send_message(
            self,
            chat_id,
            body,
            mentions_json,
            important,
            client_message_id,
        );
    }

    pub fn send_rich_message(
        self: Pin<&mut Self>,
        chat_id: String,
        blocks_json: String,
        important: bool,
        client_message_id: String,
    ) {
        backend_messages::send_rich_message(
            self,
            chat_id,
            blocks_json,
            important,
            client_message_id,
        );
    }

    pub fn send_rich_message_with_progress(
        self: Pin<&mut Self>,
        chat_id: String,
        blocks_json: String,
        important: bool,
        client_message_id: String,
        upload_progress: crate::application::message_remote::MessageUploadProgress,
    ) {
        let mut this = self;
        let cancellation_store = this.rust().message_upload_cancellations.clone();
        let (cancel_sender, cancel_receiver) = tokio::sync::watch::channel(false);
        if let Ok(mut cancellations) = cancellation_store.lock() {
            cancellations.insert(client_message_id.clone(), cancel_sender);
        }
        backend_messages::send_rich_message_with_progress(
            this,
            chat_id,
            blocks_json,
            important,
            client_message_id,
            Some(upload_progress),
            Some(cancel_receiver),
            Some(cancellation_store),
        );
    }

    pub fn cancel_message_upload(self: Pin<&mut Self>, client_message_id: String) {
        let cancellation = self
            .rust()
            .message_upload_cancellations
            .lock()
            .ok()
            .and_then(|mut cancellations| cancellations.remove(&client_message_id));
        if let Some(cancellation) = cancellation {
            let _ = cancellation.send(true);
        }
    }

    pub fn change_message(
        self: Pin<&mut Self>,
        chat_id: String,
        message_id: String,
        body: Option<String>,
    ) {
        backend_messages::change_message(self, chat_id, message_id, body);
    }

    pub fn change_message_reaction(
        self: Pin<&mut Self>,
        chat_id: String,
        message_id: String,
        reaction_type: String,
        remove: bool,
        revision: u64,
    ) {
        backend_messages::change_message_reaction(
            self,
            chat_id,
            message_id,
            reaction_type,
            remove,
            revision,
        );
    }

    pub fn send_image_message(
        self: Pin<&mut Self>,
        chat_id: String,
        body: String,
        image_file_url: String,
        important: bool,
        client_message_id: String,
        quote: Option<crate::domain::message_content::OutgoingBlock>,
    ) {
        backend_messages::send_image_message(
            self,
            chat_id,
            body,
            image_file_url,
            important,
            client_message_id,
            quote,
        );
    }

    pub fn send_file_message(
        self: Pin<&mut Self>,
        chat_id: String,
        body: String,
        file_url: String,
        important: bool,
        client_message_id: String,
    ) {
        backend_messages::send_file_message(
            self,
            chat_id,
            body,
            file_url,
            important,
            client_message_id,
        );
    }

    pub fn load_calendar_range(
        self: Pin<&mut Self>,
        starts_at: String,
        ends_at: String,
        force_refresh: bool,
    ) {
        backend_calendar::load_calendar_range(self, starts_at, ends_at, force_refresh);
    }

    pub fn load_call_history(self: Pin<&mut Self>) {
        backend_call_history::load_call_history(self);
    }

    pub fn mutate_calendar(
        self: Pin<&mut Self>,
        action: String,
        event_id: String,
        payload_json: String,
    ) {
        backend_calendar::mutate_calendar(self, action, event_id, payload_json);
    }

    pub fn save_calendar_file(self: Pin<&mut Self>, file_url: String, contents: String) {
        backend_calendar::save_calendar_file(self, file_url, contents);
    }

    pub fn load_calendar_attendees(self: Pin<&mut Self>, event_id: String) {
        backend_calendar::load_calendar_attendees(self, event_id);
    }

    pub fn load_meeting_prejoin_roster(self: Pin<&mut Self>, event_id: String, join_url: String) {
        backend_calendar::load_meeting_prejoin_roster(self, event_id, join_url);
    }

    pub fn load_calendar_availability(
        self: Pin<&mut Self>,
        addresses_json: String,
        starts_at: String,
        ends_at: String,
    ) {
        backend_calendar::load_calendar_availability(self, addresses_json, starts_at, ends_at);
    }

    pub fn search_calendar_cache(self: Pin<&mut Self>, query: String) {
        backend_calendar::search_calendar_cache(self, query);
    }

    pub fn load_calendar_categories(self: Pin<&mut Self>) {
        backend_calendar::load_calendar_categories(self);
    }

    pub fn load_calendar_working_hours(self: Pin<&mut Self>) {
        backend_calendar::load_calendar_working_hours(self);
    }

    pub fn load_calendar_activity(
        self: Pin<&mut Self>,
        action: String,
        join_url: String,
        record_id: String,
    ) {
        backend_calendar::load_calendar_activity(self, action, join_url, record_id);
    }

    pub fn prepare_instant_meeting_authorization(self: Pin<&mut Self>) {
        backend_calendar::prepare_instant_meeting_authorization(self);
    }

    pub fn create_instant_meeting(self: Pin<&mut Self>, title: String, request_id: String) {
        backend_calendar::create_instant_meeting(self, title, request_id);
    }

    pub fn cancel_meeting_request(self: Pin<&mut Self>) {
        backend_calendar::cancel_meeting_request(self);
    }

    pub fn join_meeting(
        self: Pin<&mut Self>,
        join_url: String,
        meeting_data_json: String,
        audio_mode: String,
        camera_enabled: bool,
        camera_device_id: Option<String>,
        microphone_enabled: bool,
        microphone_device_id: Option<String>,
        speaker_device_id: Option<String>,
        transfer_other_devices: bool,
        request_id: String,
    ) {
        backend_calendar::join_meeting(
            self,
            join_url,
            meeting_data_json,
            audio_mode,
            camera_enabled,
            camera_device_id,
            microphone_enabled,
            microphone_device_id,
            speaker_device_id,
            transfer_other_devices,
            request_id,
        );
    }

    pub fn leave_meeting(self: Pin<&mut Self>) {
        backend_calendar::leave_meeting(self);
    }

    pub fn end_meeting_for_all(self: Pin<&mut Self>) {
        backend_calendar::end_meeting_for_all(self);
    }

    pub fn set_meeting_microphone_enabled(self: Pin<&mut Self>, enabled: bool) {
        backend_calendar::set_meeting_microphone_enabled(self, enabled);
    }

    pub fn set_meeting_camera_enabled(self: Pin<&mut Self>, enabled: bool) {
        backend_calendar::set_meeting_camera_enabled(self, enabled);
    }

    pub fn start_meeting_screen_share(
        self: Pin<&mut Self>,
        source: crate::domain::media::ScreenShareSelection,
    ) {
        backend_calendar::start_meeting_screen_share(self, source);
    }

    pub fn stop_meeting_screen_share(self: Pin<&mut Self>) {
        backend_calendar::stop_meeting_screen_share(self);
    }

    pub fn start_meeting_camera_preview(self: Pin<&mut Self>, camera_id: Option<String>) {
        backend_calendar::start_meeting_camera_preview(self, camera_id);
    }

    pub fn stop_meeting_camera_preview(self: Pin<&mut Self>) {
        backend_calendar::stop_meeting_camera_preview(self);
    }

    pub fn set_meeting_video_background(self: Pin<&mut Self>, choice: String) {
        backend_calendar::set_meeting_video_background(self, choice);
    }

    pub fn set_meeting_custom_background_path(self: Pin<&mut Self>, path: std::path::PathBuf) {
        backend_calendar::set_meeting_custom_background_path(self, path);
    }

    pub fn set_meeting_camera_adjustment(self: Pin<&mut Self>, name: String, enabled: bool) {
        backend_calendar::set_meeting_camera_adjustment(self, name, enabled);
    }

    pub fn set_meeting_soft_focus_strength(self: Pin<&mut Self>, strength: u8) {
        backend_calendar::set_meeting_soft_focus_strength(self, strength);
    }

    pub fn reset_meeting_video_effects(self: Pin<&mut Self>) {
        backend_calendar::reset_meeting_video_effects(self);
    }

    /// Reports live user activity (`active` / `inactive`) over the
    /// persistent Trouter WebSocket (`user.activity`). Zero polling.
    pub fn set_user_activity(self: Pin<&mut Self>, active: bool) {
        if let Ok(guard) = self.rust().realtime_hub.lock()
            && let Some(hub) = guard.as_ref()
        {
            hub.set_user_activity(active);
        }
    }

    /// Probes the Trouter socket on window activation if no frame arrived
    /// recently, recovering half-open sockets in <=4s without waiting for
    /// the 100s silence limit.
    pub fn check_realtime_liveness(self: Pin<&mut Self>) {
        if let Ok(guard) = self.rust().realtime_hub.lock()
            && let Some(hub) = guard.as_ref()
        {
            hub.check_liveness();
        }
    }

    /// Dynamically subscribes newly visible user IDs to UPS push presence
    /// (`subscriptionsToAdd` / `subscriptionsToRemove`) without reconnecting Trouter.
    pub fn watch_presence_users(self: Pin<&mut Self>, user_ids: Vec<String>) {
        let (added, removed) = self
            .rust()
            .presence_manager
            .lock()
            .map(|mut mgr| mgr.watch_users_bounded(user_ids))
            .unwrap_or_default();
        if (!added.is_empty() || !removed.is_empty())
            && let Ok(guard) = self.rust().realtime_hub.lock()
            && let Some(hub) = guard.as_ref()
        {
            hub.update_presence_subscriptions(added, removed);
        }
    }

    /// Accepts the active ringing incoming call via FlightProxy (`POST {links.acceptance}`)
    /// for both 1:1 direct calls (even without `thread_id`) and group/meeting invitations.
    pub fn decline_incoming_call_id(self: Pin<&mut Self>, call_id: String) {
        backend_incoming::decline(self, call_id);
    }

    pub fn clear_incoming_call_toast(mut self: Pin<&mut Self>) {
        self.as_mut().set_incoming_call_json(String::new());
    }

    /// Dismisses a live meeting started banner from the UI list.
    pub fn dismiss_live_meeting_banner(mut self: Pin<&mut Self>, thread_id: String) {
        let current = self.rust().live_meetings_json.clone();
        if let Ok(mut items) = serde_json::from_str::<
            Vec<crate::application::live_meeting_monitor::LiveMeetingInfo>,
        >(&current)
        {
            items.retain(|m| m.thread_id != thread_id);
            let next = serde_json::to_string(&items).unwrap_or_else(|_| "[]".into());
            self.as_mut().set_live_meetings_json(next);
        }
    }

    /// Dismisses the active-call-on-another-device banner for `call_id` until
    /// that call ends on the remote endpoint.
    pub fn dismiss_other_device_call(mut self: Pin<&mut Self>, call_id: String) {
        self.as_mut().set_other_device_call_json(String::new());
        let tracker = self.rust().other_device_call_tracker.clone();
        let dispatcher = self.ui_dispatcher();
        let startup_gen = self.rust().startup_generation.clone();
        let expected = startup_gen.load(Ordering::Acquire);
        if let Some(runtime) = TOKIO_HANDLE.get().cloned() {
            runtime.spawn(async move {
                let mut guard = tracker.lock().await;
                if guard.dismiss(&call_id) {
                    let next = guard.current_banner_call();
                    drop(guard);
                    publish_other_device_banner_snapshot(next, &dispatcher, &startup_gen, expected);
                }
            });
        }
    }
}

pub(crate) async fn reconcile_other_device_calls(
    auth: crate::auth::AuthService,
    http: reqwest::Client,
    engine: MessageEngine<StartupData>,
    user_id_hint: Option<String>,
    tracker: Arc<tokio::sync::Mutex<crate::application::other_device_call::OtherDeviceCallTracker>>,
    dispatcher: backend_model::UiDispatcher,
    startup_generation: Arc<AtomicU64>,
    expected_generation: u64,
) {
    if startup_generation.load(Ordering::Acquire) != expected_generation {
        return;
    }
    let resolved_user_id = match user_id_hint.filter(|id| !id.trim().is_empty()) {
        Some(id) => Some(id),
        None => engine
            .current_display_user_id()
            .await
            .ok()
            .filter(|id| !id.trim().is_empty()),
    };
    let resolved_user_id = match resolved_user_id {
        Some(id) => Some(id),
        None => auth
            .cached_account_id()
            .await
            .ok()
            .flatten()
            .filter(|id| !id.trim().is_empty()),
    };
    let Some(user_id) = resolved_user_id else {
        return;
    };
    match crate::application::other_device_call::fetch_active_calls_from_userstore(
        &auth, &http, &user_id,
    )
    .await
    {
        Ok(items) => {
            if startup_generation.load(Ordering::Acquire) != expected_generation {
                return;
            }
            let mut guard = tracker.lock().await;
            guard.replace_from_call_store(&items);
            let next = guard.current_banner_call();
            let banner_visible = next.is_some();
            drop(guard);
            tracing::info!(
                target: "superior_teams::other_device_call",
                event = "userstore_reconciled",
                items = items.len(),
                banner_visible,
                "[other-device-call] userstore reconciled items={} banner_visible={}",
                items.len(),
                banner_visible,
            );
            publish_other_device_banner_snapshot(
                next,
                &dispatcher,
                &startup_generation,
                expected_generation,
            );
        }
        Err(err) => {
            tracing::warn!(
                target: "superior_teams::other_device_call",
                event = "userstore_query_failed",
                detail = %err,
                "[other-device-call] userstore query warning: {err}",
            );
            eprintln!("[other-device-call] userstore query warning: {err}");
        }
    }
}

pub(crate) fn publish_other_device_banner_snapshot(
    call: Option<crate::application::other_device_call::OtherDeviceCall>,
    dispatcher: &backend_model::UiDispatcher,
    startup_generation: &Arc<AtomicU64>,
    expected_generation: u64,
) {
    let generation = startup_generation.clone();
    let _ = dispatcher.queue(move |mut object| {
        if generation.load(Ordering::Acquire) != expected_generation {
            return;
        }
        let json = match call {
            Some(mut call) => {
                enrich_other_device_call_from_backend(
                    &mut call,
                    &object.rust().conversations_json,
                    &object.rust().calendar_events_json,
                );
                serde_json::to_string(&call).unwrap_or_default()
            }
            None => String::new(),
        };
        object.as_mut().set_other_device_call_json(json);
    });
}

fn enrich_other_device_call_from_backend(
    call: &mut crate::application::other_device_call::OtherDeviceCall,
    conversations_json: &str,
    calendar_events_json: &str,
) {
    if !call.conversation_id.is_empty()
        && let Ok(events) = serde_json::from_str::<Vec<serde_json::Value>>(calendar_events_json)
    {
        for ev in &events {
            let join_url = ev
                .get("joinUrl")
                .or_else(|| ev.get("join_url"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let ev_thread = ev
                .get("threadId")
                .or_else(|| ev.get("thread_id"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let url_matches = !join_url.is_empty()
                && (join_url.contains(&call.conversation_id)
                    || call.call_url.as_deref().is_some_and(|u| u == join_url));
            if ev_thread == call.conversation_id || url_matches {
                if call.title.is_empty()
                    && let Some(title) = ev
                        .get("title")
                        .or_else(|| ev.get("subject"))
                        .and_then(serde_json::Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                {
                    call.title = title.to_owned();
                }
                if !join_url.is_empty() && call.call_url.is_none() {
                    call.call_url = Some(join_url.to_owned());
                }
                call.is_meeting = true;
                break;
            }
        }
    }
    if !call.conversation_id.is_empty()
        && let Ok(chats) = serde_json::from_str::<Vec<serde_json::Value>>(conversations_json)
    {
        for chat in &chats {
            let id = chat
                .get("chat_id")
                .or_else(|| chat.get("chatId"))
                .or_else(|| chat.get("id"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if id == call.conversation_id {
                let is_meeting_chat = chat
                    .get("meeting")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false)
                    || chat
                        .get("chat_type")
                        .or_else(|| chat.get("chatType"))
                        .and_then(serde_json::Value::as_str)
                        .is_some_and(|t| t.eq_ignore_ascii_case("meeting"));
                if is_meeting_chat {
                    call.is_meeting = true;
                }
                if call.title.is_empty()
                    && let Some(title) = chat
                        .get("title")
                        .or_else(|| chat.get("topic"))
                        .and_then(serde_json::Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                {
                    call.title = title.to_owned();
                }
                break;
            }
        }
    }
}

#[path = "app_backend_parts/backend_account.rs"]
mod backend_account;
#[path = "app_backend_parts/backend_auth.rs"]
mod backend_auth;
#[path = "app_backend_parts/backend_calendar.rs"]
mod backend_calendar;
#[path = "app_backend_parts/backend_call_history.rs"]
mod backend_call_history;
#[path = "app_backend_parts/backend_chats.rs"]
mod backend_chats;
#[path = "app_backend_parts/backend_incoming.rs"]
mod backend_incoming;
#[path = "app_backend_parts/backend_messages.rs"]
mod backend_messages;
#[path = "app_backend_parts/backend_teams.rs"]
mod backend_teams;

fn replace_conversation_json(
    existing: &str,
    updated: &crate::domain::message::Conversation,
) -> Option<String> {
    let mut rows = serde_json::from_str::<Vec<serde_json::Value>>(existing).ok()?;
    let replacement = serde_json::from_str::<Vec<serde_json::Value>>(&conversations_json(
        std::slice::from_ref(updated),
    ))
    .ok()?
    .into_iter()
    .next()?;
    let row = rows.iter_mut().find(|row| {
        row.get("chatId").and_then(serde_json::Value::as_str) == Some(updated.id.as_str())
    })?;
    *row = replacement;
    serde_json::to_string(&rows).ok()
}

fn chat_members_json(
    members: &[crate::domain::message::ChatMember],
    current_user_id: &str,
) -> String {
    let items = members
        .iter()
        .map(|member| {
            let display_name = member
                .display_name
                .as_deref()
                .or(member.email.as_deref())
                .unwrap_or("⟪i18n:chat-members.participant⟫");
            let initials = if display_name.starts_with("⟪i18n:") {
                String::new()
            } else {
                display_name
                    .split_whitespace()
                    .take(2)
                    .filter_map(|word| word.chars().next())
                    .collect::<String>()
                    .to_uppercase()
            };
            let role = if member
                .user_id
                .as_deref()
                .is_some_and(|id| crate::domain::message::same_user(id, current_user_id))
            {
                "⟪i18n:chat-preview.you⟫"
            } else if member
                .roles
                .iter()
                .any(|role| role.eq_ignore_ascii_case("owner"))
            {
                "⟪i18n:chat-members.owner⟫"
            } else {
                "⟪i18n:chat-members.participant⟫"
            };
            serde_json::json!({
                "userId": member.user_id,
                "displayName": display_name,
                "role": role,
                "initials": if initials.is_empty() { "?" } else { initials.as_str() },
                "tint": "#7772b4"
            })
        })
        .collect::<Vec<_>>();
    serde_json::to_string(&items).unwrap_or_else(|_| "[]".into())
}

fn auth_error_code(error: &AuthError) -> i32 {
    match error.code {
        "auth_cancelled" => 4,
        "auth_required" => 5,
        "auth_credential_store" => 6,
        "auth_browser_unavailable" => 7,
        _ => 2,
    }
}

fn startup_failure_auth_state(error: &AuthError) -> i32 {
    if error.code == "auth_required" {
        AUTH_ANONYMOUS
    } else {
        AUTH_ERROR
    }
}

fn startup_failure_error_code(error: &AuthError) -> i32 {
    if error.code == "startup_data" {
        8
    } else {
        auth_error_code(error)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AUTH_ANONYMOUS, AUTH_ERROR, chat_members_json, is_chat_message_event,
        is_confirmed_incoming_message, realtime_event_still_targets_selected_chat,
        replace_conversation_json, startup_auth_error, startup_failure_auth_state,
        startup_failure_error_code, with_startup_deadline,
    };
    use crate::domain::message::{ChatMember, Conversation, Message};
    use crate::domain::message_content::MessageContent;
    use crate::errors::AppError;
    use serde_json::Value;

    fn message(id: &str, is_mine: bool, delivery_state: &str) -> Message {
        Message {
            id: id.into(),
            chat_id: "chat-1".into(),
            sender_id: None,
            sender_name: "Pessoa".into(),
            body: "mensagem".into(),
            created_at: "2026-12-07T00:00:00Z".into(),
            is_mine,
            delivery_state: delivery_state.into(),
            read_receipt_state: None,
            is_important: false,
            is_urgent: false,
            reactions: Vec::new(),
            content: MessageContent::default(),
            modified_at: None,
        }
    }

    #[test]
    fn unread_marker_requires_a_reconciled_incoming_non_deleted_message() {
        let messages = [
            message("incoming", false, "sent"),
            message("own", true, "sent"),
            message("deleted", false, "deleted"),
        ];
        assert!(is_confirmed_incoming_message(&messages, Some("incoming")));
        assert!(!is_confirmed_incoming_message(&messages, Some("own")));
        assert!(!is_confirmed_incoming_message(&messages, Some("deleted")));
        assert!(!is_confirmed_incoming_message(
            &messages,
            Some("not-reconciled")
        ));
        assert!(!is_confirmed_incoming_message(&messages, None));
    }

    #[test]
    fn realtime_chat_sync_matches_events_consumed_by_the_tauri_ui() {
        for kind in [
            "new_message",
            "message_update",
            "thread_update",
            "pins_changed",
            "meeting_member_joined",
            "read_receipt",
            "call_event",
        ] {
            assert!(is_chat_message_event(kind), "{kind}");
        }
        for kind in ["typing", "thread_activity", "other"] {
            assert!(!is_chat_message_event(kind), "{kind}");
        }
    }

    #[test]
    fn realtime_results_are_discarded_after_the_selected_chat_changes() {
        assert!(realtime_event_still_targets_selected_chat(
            "chat-a", "chat-a", "chat-a", 7, 7
        ));
        assert!(!realtime_event_still_targets_selected_chat(
            "chat-a", "chat-a", "chat-b", 7, 8
        ));
        assert!(!realtime_event_still_targets_selected_chat(
            "chat-a", "chat-a", "chat-a", 7, 8
        ));
        assert!(!realtime_event_still_targets_selected_chat(
            "chat-a", "chat-b", "chat-b", 8, 8
        ));
    }

    #[test]
    fn startup_bootstrap_preserves_auth_expiration_for_relogin() {
        let auth_error = startup_auth_error(AppError::new(
            "auth_required",
            "A sessão Microsoft expirou.",
        ));
        assert_eq!(auth_error.code, "auth_required");
        assert_eq!(auth_error.message, "A sessão Microsoft expirou.");

        let data_error = startup_auth_error(AppError::new("graph_forbidden", "Acesso negado."));
        assert_eq!(data_error.code, "startup_data");
        assert_eq!(data_error.message, "Acesso negado.");
        assert_eq!(startup_failure_auth_state(&auth_error), AUTH_ANONYMOUS);
        assert_eq!(startup_failure_error_code(&auth_error), 5);
        assert_eq!(startup_failure_auth_state(&data_error), AUTH_ERROR);
        assert_eq!(startup_failure_error_code(&data_error), 8);
    }

    #[test]
    fn chat_member_bridge_uses_real_identity_and_owner_role() {
        let members = [
            ChatMember {
                id: Some("membership-owner".into()),
                user_id: Some("account-self".into()),
                display_name: Some("Pessoa Atual".into()),
                email: Some("atual@example.test".into()),
                roles: vec!["owner".into()],
            },
            ChatMember {
                id: Some("membership-peer".into()),
                user_id: Some("account-peer".into()),
                display_name: Some("Pessoa Convidada".into()),
                email: Some("convidada@example.test".into()),
                roles: vec!["guest".into()],
            },
            ChatMember {
                id: Some("membership-owner".into()),
                user_id: Some("account-owner".into()),
                display_name: Some("Pessoa Responsável".into()),
                email: None,
                roles: vec!["owner".into()],
            },
        ];
        let result: Value =
            serde_json::from_str(&chat_members_json(&members, "account-self")).unwrap();
        assert_eq!(result[0]["displayName"], "Pessoa Atual");
        assert_eq!(result[0]["role"], "⟪i18n:chat-preview.you⟫");
        assert_eq!(result[0]["initials"], "PA");
        assert_eq!(result[1]["displayName"], "Pessoa Convidada");
        assert_eq!(result[1]["role"], "⟪i18n:chat-members.participant⟫");
        assert_eq!(result[2]["role"], "⟪i18n:chat-members.owner⟫");
    }

    #[test]
    fn visible_chat_refresh_replaces_only_the_matching_conversation_row() {
        let existing = r#"[
            {"chatId":"chat-1","title":"One","preview":"old"},
            {"chatId":"chat-2","title":"Two","preview":"keep"}
        ]"#;
        let updated = Conversation {
            id: "chat-1".into(),
            title: "One".into(),
            preview: "new message".into(),
            last_message_at: Some("2026-12-07T12:00:00Z".into()),
            last_read_at: None,
            effective_activity_at: None,
            catalog_order: Some(0),
            is_active_meeting: None,
            chat_type: "oneOnOne".into(),
            is_unread: Some(true),
            is_mentioned: false,
            muted: true,
            muted_known: false,
            avatar_members: vec![],
            has_custom_avatar: false,
            avatar_photo_metadata_known: false,
            avatar_photo_ref: None,
            provider_hidden: None,
            activity_moves_chat: None,
            suppress_latest_activity_preview: false,
        };

        let result: Value = serde_json::from_str(
            &replace_conversation_json(existing, &updated).expect("matching row updates"),
        )
        .expect("updated JSON remains valid");
        assert_eq!(result.as_array().unwrap().len(), 2);
        assert_eq!(result[0]["preview"], "new message");
        assert_eq!(result[0]["unread"], "1");
        assert_eq!(result[0]["muted"], true);
        assert_eq!(result[1]["chatId"], "chat-2");
        assert_eq!(result[1]["preview"], "keep");
    }

    #[tokio::test]
    async fn startup_catalog_deadline_returns_a_recoverable_timeout() {
        let error = with_startup_deadline(
            async {
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                Ok(())
            },
            std::time::Duration::from_millis(1),
        )
        .await
        .unwrap_err();
        assert_eq!(error.code, "startup_sync_timeout");
        assert!(error.message.contains("catálogo local"));
    }
}
