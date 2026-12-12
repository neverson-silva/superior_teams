use std::{
    collections::{BTreeMap, HashMap, HashSet},
    future::Future,
    pin::Pin,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use tokio::runtime::Handle;

use crate::application::{
    chat_sync_service::{CATALOG_CONTINUE_DELAY, sync_sweep},
    meeting_call::{MeetingCall, MeetingCallCommand},
    message_engine::MessageEngine,
    realtime_chat_sync::apply_realtime_event_inline,
};
use crate::auth::{AuthError, AuthService};
use crate::{
    calendar_timezone::{
        account_wall_time, device_time_zone, normalize_windows_time_zone, parse_account_time,
    },
    domain::calendar::CalendarRange,
    domain::chat_section::SectionChange,
    domain::message::Conversation,
    domain::user::CurrentUserProfile,
    errors::AppError,
    infrastructure::local::database::Database,
    startup_data::{StartupData, conversations_json, messages_json},
};

static TOKIO_HANDLE: OnceLock<Handle> = OnceLock::new();
static CHAT_AVATAR_ROSTER_REQUESTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(8);
static CHAT_AVATAR_DETAIL_REQUESTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(3);
static CALENDAR_TIME_ZONES: OnceLock<
    tokio::sync::Mutex<HashMap<String, (chrono_tz::Tz, std::time::Instant)>>,
> = OnceLock::new();
const STARTUP_CATALOG_DEADLINE: std::time::Duration = std::time::Duration::from_secs(45);
const STARTUP_CATALOG_MAX_RETRIES: usize = 4;
const STARTUP_FIRST_FRAME_BUDGET: std::time::Duration = std::time::Duration::from_secs(5);
const SIGN_OUT_DEADLINE: std::time::Duration = std::time::Duration::from_secs(30);
const REALTIME_CONNECT_DEADLINE: std::time::Duration = std::time::Duration::from_secs(12);
const VISIBLE_CHAT_SYNC_DEADLINE: std::time::Duration = std::time::Duration::from_secs(75);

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

pub struct AppBackendRust {
    pub(crate) auth: AuthService,
    pub(crate) auth_state: i32,
    pub(crate) auth_error_code: i32,
    pub(crate) auth_url: Arc<str>,
    pub(crate) reauth_required: bool,
    pub(crate) reauth_in_progress: bool,
    pub(crate) reauth_watcher_started: bool,
    pub(crate) teams_connectivity_banner_visible: bool,
    pub(crate) busy: bool,
    pub(crate) startup_ready: bool,
    pub(crate) startup_stage: i32,
    pub(crate) initialized: bool,
    pub(crate) conversations_json: Arc<str>,
    pub(crate) hidden_chat_ids: Arc<HashSet<String>>,
    pub(crate) chat_sections_json: Arc<str>,
    pub(crate) chat_sections_saving: bool,
    pub(crate) chat_sections_issue: Arc<str>,
    pub(crate) chat_custom_avatar_updates: Vec<String>,
    pub(crate) chat_avatar_roster_updates: Vec<String>,
    pub(crate) chat_sync_updates_json: Arc<str>,
    pub(crate) chat_profile_updates: Vec<String>,
    pub(crate) message_reaction_updates: Vec<String>,
    pub(crate) current_user_photo: Arc<str>,
    pub(crate) chat_presence_updates: Vec<String>,
    pub(crate) typing_snapshot: Arc<crate::application::typing_manager::TypingStateSnapshot>,
    pub(crate) typing_revision: u64,
    pub(crate) chat_unread_count: usize,
    pub(crate) activity_unread_count: usize,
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
    pub(crate) calendar_today_key: Arc<str>,
    pub(crate) calendar_now: Arc<str>,
    pub(crate) calendar_attendees_json: Arc<str>,
    pub(crate) calendar_availability_json: Arc<str>,
    pub(crate) calendar_search_json: Arc<str>,
    pub(crate) calendar_categories_json: Arc<str>,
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
    pub(crate) meeting_call_network_json: Arc<str>,
    pub(crate) meeting_call_busy: bool,
    pub(crate) meeting_call_screen_share_active: bool,
    pub(crate) meeting_call_microphone_enabled: bool,
    pub(crate) meeting_call_camera_enabled: bool,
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
    pub(crate) database: Arc<tokio::sync::Mutex<Option<Database>>>,
    pub(crate) message_engine: Arc<tokio::sync::Mutex<Option<MessageEngine<StartupData>>>>,
    message_query_slot: Arc<tokio::sync::Semaphore>,
    pub(crate) chat_sections_write: Arc<tokio::sync::Mutex<()>>,
    pub(crate) current_user_id: Arc<tokio::sync::Mutex<Option<String>>>,
    pub(crate) selection_generation: Arc<AtomicU64>,
    pub(crate) pending_chat_selection_save: Option<tokio::task::JoinHandle<()>>,
    message_page_generation: Arc<AtomicU64>,
    pub(crate) selected_chat_id_state: Arc<std::sync::RwLock<String>>,
    pub(crate) visible_chat_sync_in_flight: Arc<AtomicBool>,
    pub(crate) visible_chat_sync_abort: Arc<std::sync::Mutex<Option<tokio::task::AbortHandle>>>,
    pub(crate) background_chat_sync_abort: Arc<std::sync::Mutex<Option<tokio::task::AbortHandle>>>,
    pub(crate) realtime_stop: Arc<std::sync::Mutex<Option<tokio::sync::watch::Sender<bool>>>>,
    pub(crate) realtime_hub: Arc<
        std::sync::Mutex<Option<crate::infrastructure::remote::teams_realtime::RealtimeHubHandle>>,
    >,
    pub(crate) authz_cache: crate::infrastructure::remote::teams::AuthzRegionCache,
    pub(crate) presence_manager:
        Arc<std::sync::Mutex<crate::application::presence_manager::PresenceManager>>,
    pub(crate) incoming_call_json: Arc<str>,
    pub(crate) other_device_call_json: Arc<str>,
    pub(crate) other_device_call_tracker:
        Arc<tokio::sync::Mutex<crate::application::other_device_call::OtherDeviceCallTracker>>,
    pub(crate) live_meetings_json: Arc<str>,
    pub(crate) calendar_reminder_json: Arc<str>,
    pub(crate) calendar_invalidation_revision: u64,
    pub(crate) calendar_reminder_notify: Arc<tokio::sync::Notify>,
    pub(crate) activity_feed_snapshot:
        Arc<tokio::sync::Mutex<crate::application::activity_badge::ActivityFeedSnapshot>>,
    pub(crate) active_incoming_ring: Arc<
        tokio::sync::Mutex<
            Option<(
                crate::infrastructure::remote::teams::IncomingCallNotification,
                Option<crate::infrastructure::remote::teams::AttachedCallLinks>,
            )>,
        >,
    >,
    pub(crate) startup_generation: Arc<AtomicU64>,
    pub(crate) members_generation: Arc<AtomicU64>,
    pub(crate) chat_user_profile_generation: Arc<AtomicU64>,
    pub(crate) profile_hover_details_generation: Arc<AtomicU64>,
    pub(crate) calendar_generation: Arc<AtomicU64>,
    pub(crate) meeting_generation: Arc<AtomicU64>,
    pub(crate) meeting_call_generation: Arc<AtomicU64>,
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
            reauth_required: false,
            reauth_in_progress: false,
            reauth_watcher_started: false,
            teams_connectivity_banner_visible: false,
            busy: false,
            startup_ready: false,
            startup_stage: 0,
            initialized: false,
            conversations_json: shared_empty_array_json(),
            hidden_chat_ids: Arc::default(),
            chat_sections_json: shared_empty_array_json(),
            chat_sections_saving: false,
            chat_sections_issue: shared_empty_str(),
            chat_custom_avatar_updates: Vec::new(),
            chat_avatar_roster_updates: Vec::new(),
            chat_sync_updates_json: shared_empty_array_json(),
            chat_profile_updates: Vec::new(),
            message_reaction_updates: Vec::new(),
            current_user_photo: shared_empty_str(),
            chat_presence_updates: Vec::new(),
            typing_snapshot: Arc::new(std::collections::HashMap::new()),
            typing_revision: 0,
            chat_unread_count: 0,
            activity_unread_count: 0,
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
            calendar_today_key: shared_empty_str(),
            calendar_now: shared_empty_str(),
            calendar_attendees_json: shared_empty_array_json(),
            calendar_availability_json: shared_empty_object_json(),
            calendar_search_json: shared_empty_array_json(),
            calendar_categories_json: shared_empty_array_json(),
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
            meeting_call_network_json: Arc::from(
                "{\"connectionState\":\"unknown\",\"rttMs\":null,\"packetLoss\":null,\"bitrateKbps\":null}",
            ),
            meeting_call_busy: false,
            meeting_call_screen_share_active: false,
            meeting_call_microphone_enabled: false,
            meeting_call_camera_enabled: false,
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
            database: Arc::new(tokio::sync::Mutex::new(None)),
            message_engine: Arc::new(tokio::sync::Mutex::new(None)),
            message_query_slot: Arc::new(tokio::sync::Semaphore::new(1)),
            chat_sections_write: Arc::default(),
            current_user_id: Arc::new(tokio::sync::Mutex::new(None)),
            selection_generation: Arc::new(AtomicU64::new(0)),
            pending_chat_selection_save: None,
            message_page_generation: Arc::new(AtomicU64::new(0)),
            selected_chat_id_state: Arc::new(std::sync::RwLock::new(String::new())),
            visible_chat_sync_in_flight: Arc::new(AtomicBool::new(false)),
            visible_chat_sync_abort: Arc::new(std::sync::Mutex::new(None)),
            background_chat_sync_abort: Arc::new(std::sync::Mutex::new(None)),
            realtime_stop: Arc::new(std::sync::Mutex::new(None)),
            realtime_hub: Arc::new(std::sync::Mutex::new(None)),
            authz_cache: crate::infrastructure::remote::teams::AuthzRegionCache::new(),
            presence_manager: Arc::new(std::sync::Mutex::new(
                crate::application::presence_manager::PresenceManager::new(),
            )),
            incoming_call_json: shared_empty_str(),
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
            active_incoming_ring: Arc::new(tokio::sync::Mutex::new(None)),
            startup_generation: Arc::new(AtomicU64::new(0)),
            members_generation: Arc::new(AtomicU64::new(0)),
            chat_user_profile_generation: Arc::new(AtomicU64::new(0)),
            profile_hover_details_generation: Arc::new(AtomicU64::new(0)),
            calendar_generation: Arc::new(AtomicU64::new(0)),
            meeting_generation: Arc::new(AtomicU64::new(0)),
            meeting_call_generation: Arc::new(AtomicU64::new(0)),
            meeting_camera_preview_generation: Arc::new(AtomicU64::new(0)),
            media_effects: Arc::new({
                let fx = native_media_effects::NativeMediaEffects::new()
                    .expect("native-media-effects initialization");
                let _ = fx
                    .video()
                    .set_mask_policy(native_media_effects::MaskPolicy {
                        max_mask_age_ms: 0,
                        temporal_smoothing: 0.25,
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
    use std::{pin::Pin, sync::Arc};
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
                rust.chat_custom_avatar_updates.clear();
                rust.chat_avatar_roster_updates.clear();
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
            self.get_mut().rust.startup_ready = value;
        }

        pub fn startup_stage(&self) -> &i32 {
            &self.rust.startup_stage
        }

        pub fn set_startup_stage(self: Pin<&mut Self>, value: i32) {
            self.get_mut().rust.startup_stage = value;
        }

        pub fn conversations_json(&self) -> &str {
            &self.rust.conversations_json
        }

        pub fn set_conversations_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.conversations_json, value);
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

        pub fn queue_chat_avatar_roster_updates(self: Pin<&mut Self>, value: String) {
            self.get_mut().rust.chat_avatar_roster_updates.push(value);
        }

        pub fn chat_sync_updates_json(&self) -> &str {
            &self.rust.chat_sync_updates_json
        }

        pub fn set_chat_sync_updates_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.chat_sync_updates_json, value);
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
            set_shared_str_field(&mut self.get_mut().rust.newer_messages_json, value);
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

        pub fn meeting_call_network_json(&self) -> &str {
            &self.rust.meeting_call_network_json
        }

        pub fn set_meeting_call_network_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.meeting_call_network_json, value);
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

        pub fn set_meeting_call_camera_enabled(self: Pin<&mut Self>, value: bool) {
            self.get_mut().rust.meeting_call_camera_enabled = value;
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
            set_shared_str_field(&mut self.get_mut().rust.message_send_result_json, value);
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
            self.get_mut().rust.loading_older_messages = value;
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
            self.get_mut().rust.loading_newer_messages = value;
        }
    }
}

const AUTH_CHECKING: i32 = 0;
const AUTH_ANONYMOUS: i32 = 1;
const AUTHENTICATED: i32 = 2;
const AUTH_ERROR: i32 = 3;

async fn prepare_local_startup(
    startup_data: &StartupData,
    database_slot: &Arc<tokio::sync::Mutex<Option<Database>>>,
    engine_slot: &Arc<tokio::sync::Mutex<Option<MessageEngine<StartupData>>>>,
    user_id_slot: &Arc<tokio::sync::Mutex<Option<String>>>,
    startup_generation: u64,
) -> Result<crate::startup_data::StartupBootstrap, AuthError> {
    let bootstrap = startup_data
        .bootstrap_local(startup_generation)
        .await
        .map_err(startup_auth_error)?;
    *database_slot.lock().await = Some(bootstrap.database.clone());
    *user_id_slot.lock().await = Some(bootstrap.profile.id.clone());
    let engine = MessageEngine::new(bootstrap.database.clone(), startup_data.clone());
    engine
        .synchronize_account(bootstrap.profile.id.clone())
        .await
        .map_err(startup_auth_error)?;
    *engine_slot.lock().await = Some(engine);
    Ok(bootstrap)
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
                    Ok(snapshot) => publish(vec![snapshot], "account").await,
                    Err(error) => eprintln!("[teams-presence] account status failed: {error}"),
                }
            }
        };
        tokio::join!(peers, account);
    })
}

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
    initial_presence_ids: Vec<String>,
    user_id: String,
    selected_chat_id: String,
}

#[derive(Clone)]
pub(crate) struct RealtimeRuntimeContext {
    pub(crate) authz_cache: crate::infrastructure::remote::teams::AuthzRegionCache,
    pub(crate) realtime_hub: Arc<
        std::sync::Mutex<Option<crate::infrastructure::remote::teams_realtime::RealtimeHubHandle>>,
    >,
    pub(crate) presence_manager:
        Arc<std::sync::Mutex<crate::application::presence_manager::PresenceManager>>,
    pub(crate) active_incoming_ring: Arc<
        tokio::sync::Mutex<
            Option<(
                crate::infrastructure::remote::teams::IncomingCallNotification,
                Option<crate::infrastructure::remote::teams::AttachedCallLinks>,
            )>,
        >,
    >,
    pub(crate) startup_data: StartupData,
    pub(crate) database: Option<Database>,
    pub(crate) reminder_notify: Arc<tokio::sync::Notify>,
    pub(crate) activity_feed_snapshot:
        Arc<tokio::sync::Mutex<crate::application::activity_badge::ActivityFeedSnapshot>>,
    pub(crate) other_device_call_tracker:
        Arc<tokio::sync::Mutex<crate::application::other_device_call::OtherDeviceCallTracker>>,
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

async fn publish_startup_first_frame(
    engine: &MessageEngine<StartupData>,
    startup_data: &StartupData,
    authz_cache: &crate::infrastructure::remote::teams::AuthzRegionCache,
    auth: &AuthService,
    database: Option<&Database>,
    activity_feed_snapshot: &Arc<
        tokio::sync::Mutex<crate::application::activity_badge::ActivityFeedSnapshot>,
    >,
    dispatcher: &backend_model::UiDispatcher,
    generation: &Arc<AtomicU64>,
    expected_generation: u64,
    saved_chat_id: &str,
    operation: &str,
) -> (Option<bool>, Option<String>, bool) {
    let started = tokio::time::Instant::now();
    let deadline = started + STARTUP_FIRST_FRAME_BUDGET;
    let catalog = async {
        let mut page = tokio::time::timeout_at(deadline, engine.refresh_startup_chats())
            .await
            .ok()?
            .ok()?;
        if !saved_chat_id.is_empty()
            && saved_chat_id != "48:notes"
            && !page.items.iter().any(|chat| chat.id == saved_chat_id)
            && let Ok(Ok(Some(chat))) = tokio::time::timeout_at(
                deadline,
                engine.verify_startup_chat(saved_chat_id.to_owned()),
            )
            .await
        {
            page.items.push(chat);
        }
        Some(page)
    };
    let recent_messages = async {
        if saved_chat_id.is_empty() {
            return None;
        }
        // The first frame needs the newest page only. The visible-chat worker
        // reconciles older pages once the conversation is on screen.
        tokio::time::timeout_at(
            deadline,
            engine.sync_chat_while(saved_chat_id.to_owned(), || false),
        )
        .await
        .ok()
        .and_then(Result::ok)
    };
    let activity_feed = async {
        let chat_service_url = tokio::time::timeout_at(deadline, authz_cache.get(auth))
            .await
            .ok()
            .and_then(Result::ok)
            .and_then(|snapshot| snapshot.chat_service_url);
        tokio::time::timeout_at(
            deadline,
            startup_data.sync_activity_feed(chat_service_url.as_deref()),
        )
        .await
        .ok()
        .and_then(Result::ok)
    };
    let (catalog, recent_messages, activity_snapshot) =
        tokio::join!(catalog, recent_messages, activity_feed);
    if generation.load(Ordering::Acquire) != expected_generation {
        return (None, None, false);
    }

    let activity_bell_count = if let Some(snapshot) = activity_snapshot {
        let bell_count = snapshot.bell_count();
        *activity_feed_snapshot.lock().await = snapshot.clone();
        if let Some(db) = database {
            let _ = db.save_activity_feed_snapshot(snapshot).await;
        }
        Some(bell_count)
    } else {
        None
    };

    let local_budget = std::time::Duration::from_millis(75);
    let (hidden_ids, avatars, chat_unread_count) = tokio::join!(
        tokio::time::timeout(local_budget, engine.hidden_chat_ids()),
        async {
            let page = catalog.as_ref()?;
            tokio::time::timeout(local_budget, cached_catalog_avatars(engine, &page.items))
                .await
                .ok()
        },
        tokio::time::timeout(local_budget, engine.unread_non_muted_chat_count()),
    );
    let chat_unread_count = chat_unread_count.ok().and_then(Result::ok);
    let hidden_ids = hidden_ids.ok().and_then(Result::ok);
    let saved_is_hidden = hidden_ids
        .as_ref()
        .is_some_and(|ids| ids.contains(saved_chat_id));
    let mut selected_chat_id = saved_chat_id.to_owned();
    let mut deferred_selection = None;
    let remote_has_more = catalog.as_ref().map(|page| page.has_more);
    let page_snapshot = catalog.map(|page| {
        if saved_is_hidden
            || (saved_chat_id != "48:notes"
                && !page.items.iter().any(|chat| chat.id == saved_chat_id))
        {
            selected_chat_id = page
                .items
                .first()
                .map(|chat| chat.id.clone())
                .unwrap_or_default();
            if !saved_chat_id.is_empty() && !saved_is_hidden && page.has_more {
                deferred_selection = Some(saved_chat_id.to_owned());
            }
        }
        (conversations_json(&page.items), page.has_more)
    });
    if saved_is_hidden && page_snapshot.is_none() {
        selected_chat_id.clear();
    }
    let selection_changed = selected_chat_id != saved_chat_id;
    let synced = recent_messages.is_some() && !selection_changed;
    let message_snapshot = if selection_changed && !selected_chat_id.is_empty() {
        tokio::time::timeout_at(deadline, engine.latest_messages(selected_chat_id.clone()))
            .await
            .ok()
            .and_then(Result::ok)
    } else if selection_changed {
        None
    } else {
        recent_messages
    }
    .map(|page| (messages_json(&page.items), page.has_more_older));

    let generation = generation.clone();
    let operation = operation.to_owned();
    let _ = dispatcher.queue(move |mut backend| {
        if generation.load(Ordering::Acquire) != expected_generation {
            return;
        }
        if let Some(ids) = hidden_ids {
            backend.as_mut().set_hidden_chat_ids(ids);
        }
        let remote_catalog = page_snapshot.is_some();
        if let Some((rows, has_more)) = page_snapshot {
            backend.as_mut().set_conversations_json(rows);
            backend.as_mut().set_has_more_chats(has_more);
        }
        if let Some((profiles, custom)) = avatars {
            backend.as_mut().queue_chat_profile_updates(profiles);
            backend.as_mut().queue_chat_custom_avatar_updates(custom);
        }
        if selection_changed {
            backend.as_mut().invalidate_message_pages();
            backend.as_mut().set_selected_chat_id(selected_chat_id.clone());
        }
        if let Some((messages, has_more_older)) = message_snapshot {
            backend.as_mut().set_messages_json(messages);
            backend.as_mut().set_has_more_older_messages(has_more_older);
        } else if selection_changed {
            backend.as_mut().set_messages_json("[]".into());
        }
        if let Some(count) = chat_unread_count {
            backend.as_mut().set_chat_unread_count(count);
        }
        if let Some(bell_count) = activity_bell_count {
            backend.as_mut().set_activity_unread_count(bell_count);
        }
        backend.as_mut().set_startup_stage(3);
        backend.as_mut().set_startup_ready(true);
        crate::startup_trace::event(
            "startup_ready",
            expected_generation,
            &operation,
            &format!(
                "remote_catalog={remote_catalog} recent_messages_synced={synced} first_frame_gate_ms={}",
                started.elapsed().as_millis(),
            ),
        );
        if !synced && !selected_chat_id.is_empty() {
            backend.as_mut().sync_visible_chat(selected_chat_id);
        }
    });
    (
        remote_has_more,
        deferred_selection,
        activity_bell_count.is_some(),
    )
}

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
        user_id: startup_user_id,
        selected_chat_id,
    } = startup_plan;
    let startup_operation = crate::startup_trace::next_operation("catalog-startup");
    let startup_selection_generation = selection_generation.load(Ordering::Acquire);
    let (first_page_has_more, mut deferred_selection, activity_synced_in_first_frame) =
        publish_startup_first_frame(
            &engine,
            &startup_data,
            &realtime_ctx.authz_cache,
            &auth,
            calendar_database.as_ref(),
            &realtime_ctx.activity_feed_snapshot,
            &ui_dispatcher,
            &startup_generation,
            expected_generation,
            &selected_chat_id,
            &startup_operation,
        )
        .await;
    if startup_generation.load(Ordering::Acquire) != expected_generation {
        return;
    }
    if !activity_synced_in_first_frame {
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
    }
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
            account_presence_in_initial_batch.then_some(startup_user_id),
            crate::startup_trace::next_operation("presence-startup"),
        ));
    }
    // Warm the current calendar grid while the splash is still covering the
    // first account frame. The task publishes the local snapshot immediately,
    // then revalidates it against Graph and persists the refreshed range.
    if let Some(database) = calendar_database {
        let data = startup_data.clone();
        let qt = ui_dispatcher.clone();
        let generation = startup_generation.clone();
        let calendar_generation = calendar_generation.clone();
        let reminder_notify = realtime_ctx.reminder_notify.clone();
        drop(tokio::spawn(async move {
            preload_startup_calendar(
                &data,
                &database,
                &qt,
                &generation,
                expected_generation,
                &calendar_generation,
                &reminder_notify,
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
    let realtime_auth = auth.clone();
    let realtime_engine = engine.clone();
    let realtime_dispatcher = ui_dispatcher.clone();
    let realtime_generation = startup_generation.clone();
    let realtime_selected = selected_chat_id_state.clone();
    let realtime_selection = selection_generation.clone();
    let realtime_presence = startup_local_presence_ids.iter().cloned().collect();
    drop(tokio::spawn(async move {
        if realtime_generation.load(Ordering::Acquire) != expected_generation {
            return;
        }
        if !start_realtime_listener(
            realtime_auth,
            realtime_engine,
            realtime_dispatcher,
            realtime_generation,
            expected_generation,
            realtime_selected,
            realtime_selection,
            realtime_presence,
            realtime_stop,
            realtime_ctx,
        )
        .await
        {
            eprintln!("[teams-realtime] startup connection continues in background");
        }
    }));

    let catalog_deadline = tokio::time::Instant::now() + STARTUP_CATALOG_DEADLINE;
    crate::startup_trace::event(
        "remote_sync_started",
        expected_generation,
        &startup_operation,
        "entity=chat_catalog",
    );
    let mut pages_loaded = 0;
    let mut has_more = true;
    let mut catalog_issue = None;
    let mut remote_conversations: Vec<Conversation> = Vec::new();
    while has_more {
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
                has_more = page.has_more;
                let page_count = page.items.len();
                let rows = conversations_json(&page.items);
                let (hidden_ids, (profiles, custom), unread_count) = tokio::join!(
                    engine.hidden_chat_ids(),
                    cached_catalog_avatars(&engine, &page.items),
                    engine.unread_non_muted_chat_count(),
                );
                let unread_count = unread_count.ok();
                let restore = if deferred_selection
                    .as_ref()
                    .is_some_and(|saved| page.items.iter().any(|chat| &chat.id == saved))
                {
                    deferred_selection.take()
                } else {
                    None
                };
                remote_conversations.extend(page.items);
                let generation = startup_generation.clone();
                let selection = selection_generation.clone();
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
                    if pages_loaded == 1 {
                        backend.as_mut().set_conversations_json(rows);
                    } else {
                        backend.as_mut().set_next_conversations_json(rows);
                    }
                    backend.as_mut().queue_chat_profile_updates(profiles);
                    backend.as_mut().queue_chat_custom_avatar_updates(custom);
                    backend.as_mut().set_has_more_chats(has_more);
                    if let Some(saved) = restore
                        && selection.load(Ordering::Acquire) == startup_selection_generation
                    {
                        backend.as_mut().restore_chat_selection(saved);
                    }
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
                eprintln!("[chat-catalog] startup refresh stopped code={}", error.code);
                catalog_issue = Some(error.ui_issue_json());
                has_more = pages_loaded > 0 || first_page_has_more == Some(true);
                break;
            }
        }
    }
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
    // The first splash hydration seeds Qt's account-scoped cache from Graph.
    // Later launches request only participant IDs that Qt has not cached.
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
        if section_engine
            .save_chat_sections(sections.clone())
            .await
            .is_err()
        {
            return;
        }
        let sections_json = serde_json::to_string(&sections).unwrap_or_else(|_| "[]".into());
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
            if pages_loaded == 0 {
                object.as_mut().set_conversations_json(rows);
            } else {
                object.as_mut().set_next_conversations_json(rows);
            }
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
        object.as_mut().set_startup_stage(3);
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
    let background_task = start_background_chat_sync(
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
    startup_data: &StartupData,
    database: &Database,
    ui_dispatcher: &backend_model::UiDispatcher,
    startup_generation: &Arc<AtomicU64>,
    expected_generation: u64,
    calendar_generation: &Arc<AtomicU64>,
    reminder_notify: &Arc<tokio::sync::Notify>,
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

    let cached = database
        .cached_calendar_range(starts_at.clone(), ends_at.clone())
        .await
        .ok()
        .flatten();
    if let Some(snapshot) = cached {
        let json = calendar_events_ui_json(&snapshot.range, zone);
        let fresh = snapshot.fresh;
        let cache_generation = startup_generation.clone();
        let cache_calendar_generation = calendar_generation.clone();
        let _ = ui_dispatcher.queue(move |mut object| {
            if cache_generation.load(Ordering::Acquire) == expected_generation
                && cache_calendar_generation.load(Ordering::Acquire) == expected_calendar_generation
            {
                object.as_mut().set_calendar_events_json(String::from(json));
            }
        });
        // An empty cache can be a valid calendar, but revalidate it once during
        // startup so a stale empty snapshot cannot hide existing appointments.
        if fresh && !snapshot.range.events.is_empty() {
            return;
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
    let range = match delta_attempt {
        Ok(Ok(batch)) => match database
            .apply_calendar_delta(
                starts_at.clone(),
                ends_at.clone(),
                batch.upserts,
                batch.removed_ids,
                batch.delta_link,
            )
            .await
        {
            Ok(range) => {
                reminder_notify.notify_one();
                range
            }
            Err(error) => {
                eprintln!("[calendar-delta] startup merge failed code={}", error.code);
                return;
            }
        },
        _ => {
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
            if let Err(error) = database
                .save_calendar_range(starts_at, ends_at, range.clone())
                .await
            {
                eprintln!(
                    "[calendar-cache] startup persist failed code={}",
                    error.code
                );
            }
            range
        }
    };
    if startup_generation.load(Ordering::Acquire) != expected_generation {
        return;
    }
    let json = calendar_events_ui_json(&range, zone);
    let publish_generation = startup_generation.clone();
    let publish_calendar_generation = calendar_generation.clone();
    let _ = ui_dispatcher.queue(move |mut object| {
        if publish_generation.load(Ordering::Acquire) == expected_generation
            && publish_calendar_generation.load(Ordering::Acquire) == expected_calendar_generation
        {
            object.as_mut().set_calendar_events_json(String::from(json));
            object.as_mut().set_calendar_issue(String::from(""));
        }
    });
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
                                "joinUrl": event.join_url,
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

async fn run_calendar_delta_sync(
    startup_data: &StartupData,
    database: &Database,
    ui_dispatcher: &backend_model::UiDispatcher,
    startup_generation: &Arc<AtomicU64>,
    expected_generation: u64,
    reminder_notify: &Arc<tokio::sync::Notify>,
) {
    use chrono::Datelike;

    let zone = account_calendar_time_zone(startup_data, database).await;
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

    match database
        .apply_calendar_delta(
            window_start,
            window_end,
            batch.upserts,
            batch.removed_ids,
            batch.delta_link,
        )
        .await
    {
        Ok(range) => {
            reminder_notify.notify_one();
            if startup_generation.load(Ordering::Acquire) != expected_generation {
                return;
            }
            let json = calendar_events_ui_json(&range, zone);
            let generation = startup_generation.clone();
            let _ = ui_dispatcher.queue(move |mut object| {
                if generation.load(Ordering::Acquire) == expected_generation {
                    object.as_mut().set_calendar_events_json(String::from(json));
                    object.as_mut().bump_calendar_invalidation_revision();
                }
            });
        }
        Err(error) => {
            eprintln!("[calendar-delta] local merge failed code={}", error.code);
        }
    }
}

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
    let (event_tx, mut event_rx, event_overflowed, overflow_notify) =
        crate::infrastructure::remote::teams_realtime::RealtimeEventPublisher::channel();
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
        let mut last_synced_chat_id = None;
        let mut last_calendar_delta_trigger: Option<std::time::Instant> = None;
        let mut last_connectivity_banner_visible: Option<bool> = None;
        let http = crate::infrastructure::remote::shared_http_client();
        let live_meeting_monitor = Arc::new(tokio::sync::Mutex::new(
            crate::application::live_meeting_monitor::LiveMeetingMonitor::new(),
        ));
        let live_meeting_in_flight = Arc::new(tokio::sync::Mutex::new(
            std::collections::HashSet::<String>::new(),
        ));
        let ring_state = Arc::new(tokio::sync::Mutex::new(
            crate::infrastructure::remote::teams::incoming_call::RingStateMachine::new(),
        ));
        let typing_manager = Arc::new(std::sync::Mutex::new(
            crate::application::typing_manager::TypingManager::new(),
        ));
        let own_user_id_for_userstore = engine.current_display_user_id().await.ok();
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
        loop {
            tokio::select! {
                changed = stop_rx.changed() => {
                    if changed.is_err() || *stop_rx.borrow() { break; }
                }
                _ = overflow_notify.notified(), if event_overflowed.load(Ordering::Acquire) => {
                    if event_overflowed.swap(false, Ordering::AcqRel) {
                        recover_after_realtime_loss(
                            &engine,
                            &mut last_synced_chat_id,
                            &selected_chat_id_state,
                            &selection_generation,
                            &startup_generation,
                            expected_generation,
                            &ui_dispatcher,
                        ).await;
                        if let Some(database) = realtime_ctx.database.clone() {
                            let data = realtime_ctx.startup_data.clone();
                            let dispatcher = ui_dispatcher.clone();
                            let generation = startup_generation.clone();
                            let reminder_notify = realtime_ctx.reminder_notify.clone();
                            tokio::spawn(async move {
                                run_calendar_delta_sync(
                                    &data,
                                    &database,
                                    &dispatcher,
                                    &generation,
                                    expected_generation,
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
                                "disconnected" | "degraded" => Some(
                                    crate::infrastructure::remote::teams_realtime::is_connectivity_failure_detail(
                                        &detail,
                                    ),
                                ),
                                _ => None,
                            };
                            if let Some(visible) = connectivity_banner_visible
                                && last_connectivity_banner_visible != Some(visible)
                            {
                                last_connectivity_banner_visible = Some(visible);
                                let dispatcher = ui_dispatcher.clone();
                                let generation = startup_generation.clone();
                                let _ = dispatcher.queue(move |mut backend| {
                                    if generation.load(Ordering::Acquire) != expected_generation
                                        || backend.rust().teams_connectivity_banner_visible == visible
                                    {
                                        return;
                                    }
                                    backend
                                        .as_mut()
                                        .set_teams_connectivity_banner_visible(visible);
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
                                let _ = ready.send(());
                            }
                            if state == "connected"
                                && let Some(user_id) = own_user_id_for_userstore.clone()
                            {
                                let us_auth = auth.clone();
                                let us_http = http.clone();
                                let us_tracker = realtime_ctx.other_device_call_tracker.clone();
                                let us_dispatcher = ui_dispatcher.clone();
                                let us_generation = startup_generation.clone();
                                tokio::spawn(async move {
                                    match crate::application::other_device_call::fetch_active_calls_from_userstore(
                                        &us_auth,
                                        &us_http,
                                        &user_id,
                                    )
                                    .await
                                    {
                                        Ok(items) => {
                                            let mut guard = us_tracker.lock().await;
                                            let changed = guard.replace_from_call_store(&items);
                                            let next = guard.current_banner_call();
                                            drop(guard);
                                            if changed || next.is_some() {
                                                publish_other_device_banner_snapshot(
                                                    next,
                                                    &us_dispatcher,
                                                    &us_generation,
                                                    expected_generation,
                                                );
                                            }
                                        }
                                        Err(err) => {
                                            eprintln!("[other-device-call] userstore query warning: {err}");
                                        }
                                    }
                                });
                            }
                            if reconnected {
                                recover_after_realtime_loss(
                                    &engine,
                                    &mut last_synced_chat_id,
                                    &selected_chat_id_state,
                                    &selection_generation,
                                    &startup_generation,
                                    expected_generation,
                                    &ui_dispatcher,
                                )
                                .await;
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
                                    let dispatcher = ui_dispatcher.clone();
                                    let generation = startup_generation.clone();
                                    let reminder_notify = realtime_ctx.reminder_notify.clone();
                                    tokio::spawn(async move {
                                        run_calendar_delta_sync(
                                            &data,
                                            &database,
                                            &dispatcher,
                                            &generation,
                                            expected_generation,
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
                            inline_resource,
                            ..
                        } => {
                            if conversation_id
                                == crate::application::activity_badge::ACTIVITY_FEED_CONVERSATION_ID
                            {
                                let (outcome, snapshot_to_save) = {
                                    let mut snapshot =
                                        realtime_ctx.activity_feed_snapshot.lock().await;
                                    let outcome = snapshot.apply_realtime_event(
                                        &kind,
                                        message_id.as_deref(),
                                        inline_resource.as_ref(),
                                    );
                                    let to_save = matches!(
                                        outcome,
                                        crate::application::activity_badge::ActivityRealtimeUpdate::Updated { .. }
                                    )
                                    .then(|| snapshot.clone());
                                    (outcome, to_save)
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
                                        if let (Some(database), Some(snapshot)) =
                                            (realtime_ctx.database.clone(), snapshot_to_save)
                                        {
                                            tokio::spawn(async move {
                                                let _ = database
                                                    .save_activity_feed_snapshot(snapshot)
                                                    .await;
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
                            if !realtime_message_requires_chat_sync(&kind) {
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
                                    let mut in_flight = live_meeting_in_flight.lock().await;
                                    in_flight.insert(conversation_id.clone())
                                };
                                if !should_fetch {
                                    // Coalesce burst call/member events for the same meeting thread.
                                } else {
                                    let live_auth = auth.clone();
                                    let live_http = http.clone();
                                    let live_authz = realtime_ctx.authz_cache.clone();
                                    let live_monitor = live_meeting_monitor.clone();
                                    let live_in_flight = live_meeting_in_flight.clone();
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
                                        live_in_flight.lock().await.remove(&live_thread_id);
                                        if let Ok(state) = fetched {
                                            let now_ms = chrono::Utc::now().timestamp_millis();
                                            let active_list = {
                                                let mut monitor = live_monitor.lock().await;
                                                let _ = monitor.update(&live_thread_id, state, now_ms);
                                                monitor.active_meetings(now_ms)
                                            };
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
                            let result = apply_realtime_event_inline(
                                &engine,
                                conversation_id.clone(),
                                &kind,
                                inline_resource.as_ref(),
                            )
                            .await;
                            match result {
                                Ok(mut sync_result) => {
                                    let selected = selected_chat_at_event == conversation_id;
                                    let confirmed_incoming = sync_result.messages.as_ref().is_some_and(|page| {
                                        is_confirmed_incoming_message(&page.items, message_id.as_deref())
                                    });
                                    let currently_selected = selected_chat_id_state
                                        .read()
                                        .map(|value| value.as_str() == conversation_id)
                                        .unwrap_or(false);
                                    if kind == "new_message" && !currently_selected && confirmed_incoming
                                        && engine.mark_chat_unread_local(conversation_id.clone()).await.is_ok()
                                        && let Some(chat) = sync_result.conversation.as_mut()
                                    {
                                        chat.is_unread = Some(true);
                                    }
                                    let provider_hidden = sync_result
                                        .conversation
                                        .as_ref()
                                        .and_then(|chat| chat.provider_hidden);
                                    let update_json = match sync_result.conversation.as_ref() {
                                        Some(chat)
                                            if !engine.chat_is_hidden(chat.id.clone()).await.unwrap_or(true) =>
                                        {
                                            Some(conversations_json(std::slice::from_ref(chat)))
                                        }
                                        _ => None,
                                    };
                                    let hidden_chat_ids = if kind == "thread_update" {
                                        engine.hidden_chat_ids().await.ok()
                                    } else {
                                        None
                                    };
                                    let chat_unread_count =
                                        engine.unread_non_muted_chat_count().await.ok();
                                    let event_message_in_page = sync_result.messages.as_ref().is_some_and(|page| {
                                        page.items.iter().any(|message| {
                                            message_id.as_deref().is_some_and(|id| message.id == id)
                                        })
                                    });
                                    eprintln!(
                                        "[teams-realtime] reconciled kind={kind} chat={conversation_id} inline={} provider_hidden={provider_hidden:?} event_in_page={event_message_in_page} page_messages={}",
                                        sync_result.applied_inline,
                                        sync_result.messages.as_ref().map(|page| page.items.len()).unwrap_or(0),
                                    );
                                    let messages = sync_result.messages.as_ref().map(|page| (messages_json(&page.items), page.has_more_older));
                                    let generation = startup_generation.clone();
                                    let selected_gen = selection_generation.clone();
                                    let selected_chat_state = selected_chat_id_state.clone();
                                    let event_chat_id = conversation_id.clone();
                                    let selected_chat_at_event = selected_chat_at_event.clone();
                                    let expected_selection = selection_at_event;
                                    let published_message_count = messages
                                        .as_ref()
                                        .map(|(items, _)| items.len())
                                        .unwrap_or(0);
                                    let _ = ui_dispatcher.queue(move |mut object| {
                                        if generation.load(Ordering::Acquire) != expected_generation { return; }
                                        if let Some(ids) = hidden_chat_ids {
                                            object.as_mut().set_hidden_chat_ids(ids);
                                        }
                                        if let Some(count) = chat_unread_count {
                                            object.as_mut().set_chat_unread_count(count);
                                        }
                                        if let Some(json) = update_json {
                                            object.as_mut().set_chat_sync_updates_json(String::from(json));
                                        }
                                        let current_selected_chat_id = selected_chat_state
                                            .read()
                                            .map(|value| value.clone())
                                            .unwrap_or_default();
                                        if selected && realtime_event_still_targets_selected_chat(
                                            &event_chat_id,
                                            &selected_chat_at_event,
                                            &current_selected_chat_id,
                                            expected_selection,
                                            selected_gen.load(Ordering::Acquire),
                                        )
                                            && let Some((json, has_more)) = messages
                                        {
                                            object.as_mut().set_messages_json(String::from(json));
                                            object.as_mut().set_has_more_older_messages(has_more);
                                            eprintln!(
                                                "[teams-realtime] published chat={event_chat_id} messages={published_message_count} selection_generation={expected_selection}"
                                            );
                                        }
                                    });
                                }
                                Err(error) => eprintln!("[teams-realtime] conversation sync failed code={}", error.code),
                            }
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
                            let started = {
                                let mut sm = ring_state.lock().await;
                                sm.ingest_push(notif, std::time::Instant::now())
                            };
                            let Some(
                                crate::infrastructure::remote::teams::incoming_call::ActiveRingEvent::Ringing(
                                    notif,
                                ),
                            ) = started
                            else {
                                continue;
                            };
                            let toast_json = serde_json::json!({
                                "callId": notif.call_id,
                                "callerName": notif.caller_name,
                                "subject": notif.subject,
                                "isGroupOrMeeting": notif.is_group_or_meeting,
                                "hasVideoOffer": notif.has_video_offer(),
                                "threadId": notif.thread_id,
                            })
                            .to_string();
                            *realtime_ctx.active_incoming_ring.lock().await =
                                Some((notif.clone(), None));
                            let toast_gen = startup_generation.clone();
                            let _ = ui_dispatcher.queue(move |mut object| {
                                if toast_gen.load(Ordering::Acquire) == expected_generation {
                                    object.as_mut().set_incoming_call_json(toast_json);
                                }
                            });

                            let route_prefix = format!("callAgent/{}/", notif.call_id);
                            let (cb_tx, mut cb_rx) = tokio::sync::mpsc::channel(16);
                            hub_handle.register_call_route(route_prefix.clone(), cb_tx);

                            let ring_auth = auth.clone();
                            let ring_http = http.clone();
                            let ring_notif = notif.clone();
                            let ring_slot = realtime_ctx.active_incoming_ring.clone();
                            tokio::spawn(async move {
                                match crate::infrastructure::remote::teams::incoming_call::attach_and_ring(
                                    &ring_auth,
                                    &ring_http,
                                    &surl,
                                    &ring_notif,
                                )
                                .await
                                {
                                    Ok(links) => {
                                        let mut guard = ring_slot.lock().await;
                                        if let Some((current, current_links)) = guard.as_mut()
                                            && current.call_id == ring_notif.call_id
                                        {
                                            *current_links = Some(links);
                                        }
                                    }
                                    Err(error) => {
                                        eprintln!("[incoming-call] attach_and_ring failed: {error}");
                                    }
                                }
                            });

                            let cb_ring_state = ring_state.clone();
                            let cb_ring_slot = realtime_ctx.active_incoming_ring.clone();
                            let cb_hub = hub_handle.clone();
                            let cb_call_id = notif.call_id.clone();
                            let cb_route_prefix = route_prefix.clone();
                            let cb_dispatcher = ui_dispatcher.clone();
                            let cb_generation = startup_generation.clone();
                            tokio::spawn(async move {
                                let timeout_sleep = tokio::time::sleep(
                                    crate::infrastructure::remote::teams::incoming_call::RING_TIMEOUT,
                                );
                                tokio::pin!(timeout_sleep);
                                loop {
                                    tokio::select! {
                                        _ = &mut timeout_sleep => {
                                            let ended = {
                                                let mut sm = cb_ring_state.lock().await;
                                                sm.expire_if_timed_out(std::time::Instant::now())
                                            };
                                            if ended.is_some() {
                                                let mut slot = cb_ring_slot.lock().await;
                                                if slot.as_ref().is_some_and(|(n, _)| n.call_id == cb_call_id) {
                                                    *slot = None;
                                                }
                                                let generation = cb_generation.clone();
                                                let _ = cb_dispatcher.queue(move |mut object| {
                                                    if generation.load(Ordering::Acquire) == expected_generation {
                                                        object.as_mut().set_incoming_call_json(String::new());
                                                    }
                                                });
                                            }
                                            break;
                                        }
                                        maybe_cb = cb_rx.recv() => {
                                            let Some(cb) = maybe_cb else { break; };
                                            if let Some(reply) = cb.reply {
                                                let _ = reply.send(Default::default());
                                            }
                                            if cb.path.contains("/call/end") {
                                                let reason = crate::infrastructure::remote::teams::incoming_call::parse_call_end_reason(&cb.body);
                                                let _ = cb_ring_state.lock().await.on_call_end(&cb_call_id, reason);
                                                let mut slot = cb_ring_slot.lock().await;
                                                if slot.as_ref().is_some_and(|(n, _)| n.call_id == cb_call_id) {
                                                    *slot = None;
                                                }
                                                let generation = cb_generation.clone();
                                                let _ = cb_dispatcher.queue(move |mut object| {
                                                    if generation.load(Ordering::Acquire) == expected_generation {
                                                        object.as_mut().set_incoming_call_json(String::new());
                                                    }
                                                });
                                                break;
                                            }
                                        }
                                    }
                                }
                                cb_hub.unregister_call_route(cb_route_prefix);
                            });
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
                                let dispatcher = ui_dispatcher.clone();
                                let generation = startup_generation.clone();
                                let reminder_notify = realtime_ctx.reminder_notify.clone();
                                tokio::spawn(async move {
                                    run_calendar_delta_sync(
                                        &data,
                                        &database,
                                        &dispatcher,
                                        &generation,
                                        expected_generation,
                                        &reminder_notify,
                                    )
                                    .await;
                                });
                            }
                        }
                        crate::infrastructure::remote::teams_realtime::RealtimeEvent::MessageLoss => {
                            recover_after_realtime_loss(
                                &engine,
                                &mut last_synced_chat_id,
                                &selected_chat_id_state,
                                &selection_generation,
                                &startup_generation,
                                expected_generation,
                                &ui_dispatcher,
                            ).await;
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
                            if let Err(error) = engine.save_presence(vec![snapshot.clone()]).await {
                                eprintln!("[teams-presence] cache update failed: {}", error.code);
                            }
                            let own_user_id = engine
                                .current_display_user_id()
                                .await
                                .unwrap_or_default();
                            let is_current_user = !own_user_id.is_empty()
                                && crate::infrastructure::remote::teams_presence::normalize_id(
                                    &snapshot.user_id,
                                ) == crate::infrastructure::remote::teams_presence::normalize_id(
                                    &own_user_id,
                                );
                            let own_availability = snapshot.availability.clone();
                            let own_activity = snapshot.activity.clone();
                            let own_oof = snapshot.out_of_office;
                            let payload = crate::startup_data::presence_updates_json(&[snapshot]);
                            let generation = startup_generation.clone();
                            let _ = ui_dispatcher.queue(move |mut object| {
                                if generation.load(Ordering::Acquire) == expected_generation {
                                    object
                                        .as_mut()
                                        .queue_chat_presence_updates(payload);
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
    let snapshot = match startup_data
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
    let bell_count = snapshot.bell_count();
    *activity_feed_snapshot.lock().await = snapshot.clone();
    if let Some(database) = database {
        let _ = database.save_activity_feed_snapshot(snapshot).await;
    }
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

fn realtime_message_requires_chat_sync(kind: &str) -> bool {
    matches!(
        kind,
        "new_message"
            | "message_update"
            | "thread_update"
            | "pins_changed"
            | "meeting_member_joined"
            | "read_receipt"
            | "call_event"
    )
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

async fn recover_after_realtime_loss(
    engine: &MessageEngine<StartupData>,
    last_synced_chat_id: &mut Option<String>,
    selected_chat_id_state: &Arc<std::sync::RwLock<String>>,
    selection_generation: &Arc<AtomicU64>,
    startup_generation: &Arc<AtomicU64>,
    expected_generation: u64,
    ui_dispatcher: &backend_model::UiDispatcher,
) {
    let recovery_operation = crate::startup_trace::next_operation("realtime-loss-recovery");
    crate::startup_trace::event(
        "realtime_loss_recovery_started",
        expected_generation,
        &recovery_operation,
        "",
    );
    let selected = selected_chat_id_state
        .read()
        .map(|value| value.clone())
        .unwrap_or_default();
    let selection_at_event = selection_generation.load(Ordering::Acquire);
    let outcome = sync_sweep(
        engine,
        last_synced_chat_id,
        (!selected.is_empty()).then_some(selected.as_str()),
    )
    .await;
    // Realtime recovery has only a partial reconciliation result. Publish it
    // as row deltas; replacing the catalog with list_cached_chats() would
    // truncate a previously hydrated list to its first database page.
    let mut reconciled_rows = Vec::new();
    let mut known_chat_ids = HashSet::new();
    if outcome.catalog_page_synced
        && let Ok(page) = engine.list_cached_chats().await
    {
        for chat in page.items {
            if known_chat_ids.insert(chat.id.clone()) {
                reconciled_rows.push(chat);
            }
        }
    }
    for chat_id in &outcome.changed_chat_ids {
        if !known_chat_ids.insert(chat_id.clone())
            || engine.chat_is_hidden(chat_id.clone()).await.unwrap_or(true)
        {
            continue;
        }
        if let Ok(Some(chat)) = engine.cached_chat(chat_id.clone()).await {
            reconciled_rows.push(chat);
        }
    }
    crate::startup_trace::event(
        "realtime_loss_recovery_prepared",
        expected_generation,
        &recovery_operation,
        &format!(
            "catalog_page_synced={} changed_chat_count={} row_delta_count={}",
            outcome.catalog_page_synced,
            outcome.changed_chat_ids.len(),
            reconciled_rows.len()
        ),
    );
    let hidden_chat_ids = outcome.hidden_chat_ids;
    let chat_unread_count = engine.unread_non_muted_chat_count().await.ok();
    if !reconciled_rows.is_empty() || hidden_chat_ids.is_some() || chat_unread_count.is_some() {
        let rows = (!reconciled_rows.is_empty()).then(|| conversations_json(&reconciled_rows));
        let generation = startup_generation.clone();
        let operation = recovery_operation.clone();
        let _ = ui_dispatcher.queue(move |mut object| {
            if generation.load(Ordering::Acquire) == expected_generation {
                if let Some(ids) = hidden_chat_ids {
                    object.as_mut().set_hidden_chat_ids(ids);
                }
                if let Some(count) = chat_unread_count {
                    object.as_mut().set_chat_unread_count(count);
                }
                if let Some(rows) = rows {
                    crate::startup_trace::row_update(
                        "chat_list_delta_published",
                        expected_generation,
                        &operation,
                        "realtime_loss_recovery",
                        object.chat_sync_updates_json(),
                        &rows,
                    );
                    object.as_mut().set_chat_sync_updates_json(rows);
                }
            }
        });
    }
    if !selected.is_empty()
        && let Ok(page) = engine.sync_chat(selected.clone()).await
    {
        let rows = messages_json(&page.items);
        let has_more = page.has_more_older;
        let selection = selection_generation.clone();
        let selected_chat_state = selected_chat_id_state.clone();
        let expected_selection = selection_at_event;
        let event_chat_id = selected.clone();
        let generation = startup_generation.clone();
        let _ = ui_dispatcher.queue(move |mut object| {
            let current_selected_chat_id = selected_chat_state
                .read()
                .map(|value| value.clone())
                .unwrap_or_default();
            if generation.load(Ordering::Acquire) == expected_generation
                && realtime_event_still_targets_selected_chat(
                    &event_chat_id,
                    &event_chat_id,
                    &current_selected_chat_id,
                    expected_selection,
                    selection.load(Ordering::Acquire),
                )
            {
                object.as_mut().set_messages_json(String::from(rows));
                object.as_mut().set_has_more_older_messages(has_more);
            }
        });
    }
    crate::startup_trace::event(
        "realtime_loss_recovery_completed",
        expected_generation,
        &recovery_operation,
        "",
    );
    if let Some(error) = outcome.issue {
        eprintln!("[teams-realtime] loss recovery failed code={}", error.code);
    }
}

/// One-shot startup catalog drain. Completes any remaining initial catalog
/// pages once after startup and exits permanently — ongoing updates arrive
/// exclusively via Trouter push (zero polling).
fn start_background_chat_sync(
    engine: MessageEngine<StartupData>,
    ui_dispatcher: backend_model::UiDispatcher,
    startup_generation: Arc<AtomicU64>,
    expected_generation: u64,
    selected_chat_id_state: Arc<std::sync::RwLock<String>>,
    selection_generation: Arc<AtomicU64>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut last_synced_chat_id = None;
        for _ in 0..20 {
            if startup_generation.load(Ordering::Acquire) != expected_generation {
                break;
            }
            let priority_chat_id = selected_chat_id_state
                .read()
                .map(|selected| selected.clone())
                .unwrap_or_default();
            let outcome = sync_sweep(
                &engine,
                &mut last_synced_chat_id,
                (!priority_chat_id.is_empty()).then_some(priority_chat_id.as_str()),
            )
            .await;
            if startup_generation.load(Ordering::Acquire) != expected_generation
                || outcome.requires_reauthentication
            {
                break;
            }
            if let Some(issue) = outcome.issue.as_ref() {
                eprintln!("[chat-sync] startup drain reported {}", issue.code);
            }

            let mut changed_conversations = Vec::new();
            if outcome.catalog_page_synced
                && let Ok(page) = engine.list_cached_chats().await
            {
                changed_conversations.extend(page.items);
            }
            for chat_id in &outcome.changed_chat_ids {
                if let Ok(Some(conversation)) = engine.cached_chat(chat_id.clone()).await
                    && !changed_conversations
                        .iter()
                        .any(|existing| existing.id == conversation.id)
                {
                    changed_conversations.push(conversation);
                }
            }

            let hidden_chat_ids = outcome.hidden_chat_ids;
            let chat_unread_count =
                if !changed_conversations.is_empty() || hidden_chat_ids.is_some() {
                    engine.unread_non_muted_chat_count().await.ok()
                } else {
                    None
                };
            if !changed_conversations.is_empty() || hidden_chat_ids.is_some() {
                let rows = (!changed_conversations.is_empty())
                    .then(|| conversations_json(&changed_conversations));
                let generation_for_updates = startup_generation.clone();
                let _ = ui_dispatcher.queue(move |mut object| {
                    if generation_for_updates.load(Ordering::Acquire) == expected_generation {
                        if let Some(ids) = hidden_chat_ids {
                            object.as_mut().set_hidden_chat_ids(ids);
                        }
                        if let Some(count) = chat_unread_count {
                            object.as_mut().set_chat_unread_count(count);
                        }
                        if let Some(rows) = rows {
                            object.as_mut().set_chat_sync_updates_json(rows);
                        }
                    }
                });
            }

            let current_selected = selected_chat_id_state
                .read()
                .map(|selected| selected.clone())
                .unwrap_or_default();
            if !current_selected.is_empty()
                && outcome
                    .changed_chat_ids
                    .iter()
                    .any(|chat_id| chat_id == &current_selected)
            {
                let selected_generation = selection_generation.load(Ordering::Acquire);
                if let Ok(page) = engine.latest_messages(current_selected.clone()).await {
                    let rows = messages_json(&page.items);
                    let has_more_older = page.has_more_older;
                    let selected_state = selected_chat_id_state.clone();
                    let selection_generation_for_update = selection_generation.clone();
                    let startup_generation_for_update = startup_generation.clone();
                    let _ = ui_dispatcher.queue(move |mut object| {
                        let still_selected = selected_state
                            .read()
                            .is_ok_and(|selected| *selected == current_selected);
                        if still_selected
                            && selection_generation_for_update.load(Ordering::Acquire)
                                == selected_generation
                            && startup_generation_for_update.load(Ordering::Acquire)
                                == expected_generation
                        {
                            object.as_mut().set_messages_json(String::from(rows));
                            object.as_mut().set_has_more_older_messages(has_more_older);
                        }
                    });
                }
            }

            if !outcome.catalog_has_more {
                break;
            }
            tokio::time::sleep(CATALOG_CONTINUE_DELAY).await;
        }
    })
}

impl backend_model::AppBackend {
    pub(crate) fn invalidate_message_pages(mut self: Pin<&mut Self>) {
        self.rust()
            .message_page_generation
            .fetch_add(1, Ordering::AcqRel);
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

    pub fn create_client_message_id(self: Pin<&mut Self>) -> String {
        String::from(format!("local:{}", uuid::Uuid::new_v4()))
    }

    pub fn initialize(mut self: Pin<&mut Self>) {
        backend_auth::initialize(self);
    }

    pub fn retry_startup(mut self: Pin<&mut Self>) {
        backend_auth::retry_startup(self);
    }

    pub fn sign_in(mut self: Pin<&mut Self>) {
        backend_auth::sign_in(self);
    }

    pub fn reauthenticate(mut self: Pin<&mut Self>) {
        backend_auth::reauthenticate(self);
    }

    pub fn complete_sign_in(mut self: Pin<&mut Self>, callback: String) {
        backend_auth::complete_sign_in(self, callback);
    }

    pub fn cancel_sign_in(mut self: Pin<&mut Self>) {
        backend_auth::cancel_sign_in(self);
    }

    pub fn sign_out(mut self: Pin<&mut Self>) {
        backend_auth::sign_out(self);
    }

    pub fn set_account_presence(
        self: Pin<&mut Self>,
        availability: String,
        duration: String,
    ) -> bool {
        backend_account::set_presence(self, availability, duration)
    }

    pub fn set_account_status_message(mut self: Pin<&mut Self>, message: String, duration: String) {
        backend_account::set_status_message(self, message, duration);
    }

    pub fn set_account_work_location(
        mut self: Pin<&mut Self>,
        location: String,
        ends_at: Option<String>,
    ) {
        backend_account::set_work_location(self, location, ends_at);
    }

    pub fn select_chat(mut self: Pin<&mut Self>, chat_id: String) {
        backend_chats::select_chat(self, chat_id, true);
    }

    pub(crate) fn hide_chat(self: Pin<&mut Self>, chat_id: String) {
        backend_chats::hide_chat(self, chat_id);
    }

    pub(crate) fn restore_chat_selection(self: Pin<&mut Self>, chat_id: String) {
        backend_chats::select_chat(self, chat_id, false);
    }

    pub fn sync_visible_chat(self: Pin<&mut Self>, chat_id: String) {
        backend_chats::sync_visible_chat(self, chat_id);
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
        mut self: Pin<&mut Self>,
        chat_id: String,
        before_created_at: String,
        before_id: String,
    ) {
        backend_chats::load_older_messages(self, chat_id, before_created_at, before_id);
    }

    pub fn load_newer_messages(
        mut self: Pin<&mut Self>,
        chat_id: String,
        after_created_at: String,
        after_id: String,
    ) {
        backend_chats::load_newer_messages(self, chat_id, after_created_at, after_id);
    }

    pub fn load_more_chats(mut self: Pin<&mut Self>) {
        backend_chats::load_more_chats(self);
    }

    pub fn set_chat_muted(mut self: Pin<&mut Self>, chat_id: String, muted: bool) {
        backend_chats::set_chat_muted(self, chat_id, muted);
    }

    pub fn change_chat_sections(mut self: Pin<&mut Self>, change_json: String) {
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

    pub fn load_chat_unread_states(mut self: Pin<&mut Self>, chat_ids_json: String) {
        backend_chats::load_chat_unread_states(self, chat_ids_json);
    }

    pub fn send_message(
        mut self: Pin<&mut Self>,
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

    pub fn change_message_reaction(
        mut self: Pin<&mut Self>,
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
        mut self: Pin<&mut Self>,
        chat_id: String,
        body: String,
        image_file_url: String,
        important: bool,
        client_message_id: String,
    ) {
        backend_messages::send_image_message(
            self,
            chat_id,
            body,
            image_file_url,
            important,
            client_message_id,
        );
    }

    pub fn send_file_message(
        mut self: Pin<&mut Self>,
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
        mut self: Pin<&mut Self>,
        starts_at: String,
        ends_at: String,
        force_refresh: bool,
    ) {
        backend_calendar::load_calendar_range(self, starts_at, ends_at, force_refresh);
    }

    pub fn mutate_calendar(
        mut self: Pin<&mut Self>,
        action: String,
        event_id: String,
        payload_json: String,
    ) {
        backend_calendar::mutate_calendar(self, action, event_id, payload_json);
    }

    pub fn save_calendar_file(mut self: Pin<&mut Self>, file_url: String, contents: String) {
        backend_calendar::save_calendar_file(self, file_url, contents);
    }

    pub fn load_calendar_attendees(mut self: Pin<&mut Self>, event_id: String) {
        backend_calendar::load_calendar_attendees(self, event_id);
    }

    pub fn load_calendar_availability(
        mut self: Pin<&mut Self>,
        addresses_json: String,
        starts_at: String,
        ends_at: String,
    ) {
        backend_calendar::load_calendar_availability(self, addresses_json, starts_at, ends_at);
    }

    pub fn search_calendar_cache(mut self: Pin<&mut Self>, query: String) {
        backend_calendar::search_calendar_cache(self, query);
    }

    pub fn load_calendar_categories(mut self: Pin<&mut Self>) {
        backend_calendar::load_calendar_categories(self);
    }

    pub fn load_calendar_activity(
        mut self: Pin<&mut Self>,
        action: String,
        join_url: String,
        record_id: String,
    ) {
        backend_calendar::load_calendar_activity(self, action, join_url, record_id);
    }

    pub fn create_instant_meeting(mut self: Pin<&mut Self>, title: String, request_id: String) {
        backend_calendar::create_instant_meeting(self, title, request_id);
    }

    pub fn join_meeting(
        mut self: Pin<&mut Self>,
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

    pub fn leave_meeting(mut self: Pin<&mut Self>) {
        backend_calendar::leave_meeting(self);
    }

    pub fn set_meeting_microphone_enabled(self: Pin<&mut Self>, enabled: bool) {
        backend_calendar::set_meeting_microphone_enabled(self, enabled);
    }

    pub fn set_meeting_camera_enabled(self: Pin<&mut Self>, enabled: bool) {
        backend_calendar::set_meeting_camera_enabled(self, enabled);
    }

    pub fn start_meeting_screen_share(
        self: Pin<&mut Self>,
        source: superiorteams_media_engine::VideoSourceId,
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

    /// Reports live window focus/activity (`active` / `inactive`) over the
    /// persistent Trouter WebSocket (`user.activity`). Zero polling.
    pub fn set_user_activity(self: Pin<&mut Self>, active: bool) {
        if let Ok(guard) = self.rust().realtime_hub.lock()
            && let Some(hub) = guard.as_ref()
        {
            hub.set_user_activity(active);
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
    pub fn accept_incoming_call(mut self: Pin<&mut Self>, with_video: bool) {
        self.as_mut().set_incoming_call_json(String::new());
        let auth = self.rust().auth.clone();
        let active_ring = self.rust().active_incoming_ring.clone();
        let hub_slot = self.rust().realtime_hub.clone();
        let ui_dispatcher = self.ui_dispatcher();
        if let Some(runtime) = TOKIO_HANDLE.get().cloned() {
            runtime.spawn(async move {
                let taken = active_ring.lock().await.take();
                let Some((notif, existing_links)) = taken else {
                    return;
                };
                let http = crate::infrastructure::remote::shared_http_client();
                let links = match existing_links {
                    Some(links) => Some(links),
                    None => {
                        let surl = {
                            let hub = hub_slot
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .clone();
                            match hub {
                                Some(hub) => hub.active_endpoint().await.map(|(_, surl)| surl),
                                None => None,
                            }
                        };
                        match surl {
                            Some(surl) => {
                                crate::infrastructure::remote::teams::incoming_call::attach_and_ring(
                                    &auth, &http, &surl, &notif,
                                )
                                .await
                                .ok()
                            }
                            None => None,
                        }
                    }
                };
                if let Some(links) = links {
                    let modalities: &[&str] = if with_video {
                        &["Audio", "Video"]
                    } else {
                        &["Audio"]
                    };
                    match crate::infrastructure::remote::teams::incoming_call::accept_call(
                        &auth, &http, &links, modalities, None,
                    )
                    .await
                    {
                        Ok(_) => {
                            let _ = ui_dispatcher.queue(move |mut object| {
                                object.as_mut().set_meeting_call_state("connecting".into());
                                object.as_mut().set_meeting_call_camera_enabled(with_video);
                                object.as_mut().set_meeting_call_microphone_enabled(true);
                            });
                        }
                        Err(error) => {
                            eprintln!("[incoming-call] POST acceptance failed: {error}");
                        }
                    }
                }
            });
        }
    }

    /// Declines the active ringing incoming call (SIP 603) and dismisses toast.
    pub fn decline_incoming_call(mut self: Pin<&mut Self>) {
        self.as_mut().set_incoming_call_json(String::new());
        let auth = self.rust().auth.clone();
        let active_ring = self.rust().active_incoming_ring.clone();
        let hub_slot = self.rust().realtime_hub.clone();
        if let Some(runtime) = TOKIO_HANDLE.get().cloned() {
            runtime.spawn(async move {
                let taken = active_ring.lock().await.take();
                if let Some((notif, links)) = taken {
                    if let Ok(guard) = hub_slot.lock()
                        && let Some(hub) = guard.as_ref()
                    {
                        hub.unregister_call_route(format!("callAgent/{}/", notif.call_id));
                    }
                    if let Some(links) = links
                        && let Ok(token) = auth
                            .access_token("https://ic3.teams.office.com", "Teams.AccessAsUser.All")
                            .await
                    {
                        let http = crate::infrastructure::remote::shared_http_client();
                        let _ = crate::infrastructure::remote::teams::incoming_call::decline_call_with_token(
                            &http, &token, &links,
                        )
                        .await;
                    }
                }
            });
        }
    }

    /// Clears the active incoming-call toast after the user accepts it.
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
#[path = "app_backend_parts/backend_chats.rs"]
mod backend_chats;
#[path = "app_backend_parts/backend_messages.rs"]
mod backend_messages;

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
        "auth_callback_expired" => 3,
        "auth_callback_denied"
        | "auth_callback_invalid"
        | "auth_callback_state_mismatch"
        | "auth_callback_code_missing"
        | "auth_exchange_rejected" => 4,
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
        AUTH_ANONYMOUS, AUTH_ERROR, chat_members_json, is_confirmed_incoming_message,
        realtime_event_still_targets_selected_chat, realtime_message_requires_chat_sync,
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
            assert!(realtime_message_requires_chat_sync(kind), "{kind}");
        }
        for kind in ["typing", "thread_activity", "other"] {
            assert!(!realtime_message_requires_chat_sync(kind), "{kind}");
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
            effective_activity_at: None,
            catalog_order: Some(0),
            is_active_meeting: None,
            chat_type: "oneOnOne".into(),
            is_unread: Some(true),
            muted: true,
            avatar_members: vec![],
            has_custom_avatar: false,
            avatar_photo_metadata_known: false,
            avatar_photo_ref: None,
            provider_hidden: None,
            activity_moves_chat: None,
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
