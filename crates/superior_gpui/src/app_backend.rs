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
    chat_sync_service::{
        CATALOG_CONTINUE_DELAY, CATALOG_REFRESH_INTERVAL, CHAT_SYNC_CONTINUE_DELAY, SCAN_INTERVAL,
        sync_sweep,
    },
    meeting_call::{MeetingCall, MeetingCallCommand},
    message_engine::MessageEngine,
    realtime_chat_sync::sync_realtime_chat,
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
const STARTUP_PRESENCE_DEADLINE: std::time::Duration = std::time::Duration::from_secs(5);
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
    pub(crate) busy: bool,
    pub(crate) startup_ready: bool,
    pub(crate) startup_stage: i32,
    pub(crate) initialized: bool,
    pub(crate) conversations_json: Arc<str>,
    pub(crate) chat_sections_json: Arc<str>,
    pub(crate) chat_sections_saving: bool,
    pub(crate) chat_sections_issue: Arc<str>,
    pub(crate) chat_custom_avatars_json: String,
    pub(crate) chat_avatar_members_json: String,
    pub(crate) chat_sync_updates_json: Arc<str>,
    pub(crate) chat_profiles_json: String,
    pub(crate) current_user_photo: Arc<str>,
    pub(crate) chat_presence_updates: Vec<String>,
    pub(crate) account_presence_json: String,
    pub(crate) account_action_issue: Arc<str>,
    pub(crate) account_action_busy: bool,
    pub(crate) account_action_revision: i32,
    pub(crate) chat_user_profile_json: Arc<str>,
    pub(crate) chat_user_profile_issue: Arc<str>,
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
    pub(crate) startup_generation: Arc<AtomicU64>,
    pub(crate) members_generation: Arc<AtomicU64>,
    pub(crate) chat_user_profile_generation: Arc<AtomicU64>,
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
            busy: false,
            startup_ready: false,
            startup_stage: 0,
            initialized: false,
            conversations_json: shared_empty_array_json(),
            chat_sections_json: shared_empty_array_json(),
            chat_sections_saving: false,
            chat_sections_issue: shared_empty_str(),
            chat_custom_avatars_json: String::from("{}"),
            chat_avatar_members_json: String::from("{}"),
            chat_sync_updates_json: shared_empty_array_json(),
            chat_profiles_json: String::from("{}"),
            current_user_photo: shared_empty_str(),
            chat_presence_updates: Vec::new(),
            account_presence_json: String::from("{}"),
            account_action_issue: shared_empty_str(),
            account_action_busy: false,
            account_action_revision: 0,
            chat_user_profile_json: shared_empty_object_json(),
            chat_user_profile_issue: shared_empty_str(),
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
            startup_generation: Arc::new(AtomicU64::new(0)),
            members_generation: Arc::new(AtomicU64::new(0)),
            chat_user_profile_generation: Arc::new(AtomicU64::new(0)),
            calendar_generation: Arc::new(AtomicU64::new(0)),
            meeting_generation: Arc::new(AtomicU64::new(0)),
            meeting_call_generation: Arc::new(AtomicU64::new(0)),
            meeting_camera_preview_generation: Arc::new(AtomicU64::new(0)),
            media_effects: Arc::new(
                native_media_effects::NativeMediaEffects::new()
                    .expect("native-media-effects initialization"),
            ),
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
            self.get_mut().rust.auth_state = value;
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

        pub fn chat_custom_avatars_json(&self) -> &String {
            &self.rust.chat_custom_avatars_json
        }

        pub fn set_chat_custom_avatars_json(self: Pin<&mut Self>, value: String) {
            self.get_mut().rust.chat_custom_avatars_json = value;
        }

        pub fn chat_avatar_members_json(&self) -> &String {
            &self.rust.chat_avatar_members_json
        }

        pub fn set_chat_avatar_members_json(self: Pin<&mut Self>, value: String) {
            self.get_mut().rust.chat_avatar_members_json = value;
        }

        pub fn chat_sync_updates_json(&self) -> &str {
            &self.rust.chat_sync_updates_json
        }

        pub fn set_chat_sync_updates_json(self: Pin<&mut Self>, value: String) {
            set_shared_str_field(&mut self.get_mut().rust.chat_sync_updates_json, value);
        }

        pub fn chat_profiles_json(&self) -> &String {
            &self.rust.chat_profiles_json
        }

        pub fn set_chat_profiles_json(self: Pin<&mut Self>, value: String) {
            self.get_mut().rust.chat_profiles_json = value;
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

async fn wait_for_initial_presence(
    task: tokio::task::JoinHandle<()>,
    deadline: tokio::time::Instant,
    generation: u64,
    operation: &str,
) {
    let outcome = match tokio::time::timeout_at(deadline, task).await {
        Ok(Ok(())) => "finished",
        Ok(Err(_)) => "failed",
        Err(_) => "deadline",
    };
    crate::startup_trace::event(
        "initial_presence_ready",
        generation,
        operation,
        &format!("outcome={outcome}"),
    );
}

/// Re-lê do banco as fotos já persistidas e republica perfis + foto do
/// usuário atual. Cada onda de hidratação chama isto para que as linhas
/// ganhem as imagens progressivamente, como o flush em lotes do Tauri.
#[allow(clippy::too_many_arguments)]
async fn republish_avatar_photos_from_cache(
    engine: MessageEngine<StartupData>,
    conversations: Vec<Conversation>,
    current_user_profile: Option<CurrentUserProfile>,
    current_photo_user_id: Option<String>,
    ui_dispatcher: backend_model::UiDispatcher,
    startup_generation: Arc<AtomicU64>,
    expected_generation: u64,
) {
    let ids = crate::startup_data::chat_avatar_ids_with_current_user(
        &conversations,
        current_user_profile
            .as_ref()
            .map(|profile| profile.id.as_str()),
    );
    let photos = engine.cached_profile_photos(ids).await.unwrap_or_default();
    let profiles_json = crate::startup_data::chat_profiles_json_with_current_user(
        &conversations,
        &photos,
        current_user_profile.as_ref(),
    );
    let normalized_current_user_id = current_photo_user_id.as_deref().map(|id| {
        id.trim()
            .strip_prefix("8:orgid:")
            .unwrap_or(id)
            .to_ascii_lowercase()
    });
    let current_user_photo = normalized_current_user_id
        .as_ref()
        .and_then(|id| photos.get(id))
        .and_then(Option::as_deref)
        .unwrap_or_default()
        .to_owned();
    let _ = ui_dispatcher.queue(move |mut object| {
        if startup_generation.load(Ordering::Acquire) == expected_generation {
            object
                .as_mut()
                .set_chat_profiles_json(String::from(profiles_json));
            object
                .as_mut()
                .set_current_user_photo(String::from(current_user_photo));
        }
    });
}

struct StartupPresencePlan {
    local_snapshot_ready: bool,
    initial_presence_ids: Vec<String>,
    user_id: String,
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
    presence_plan: StartupPresencePlan,
) {
    let StartupPresencePlan {
        local_snapshot_ready,
        initial_presence_ids,
        user_id: startup_user_id,
    } = presence_plan;
    let startup_operation = crate::startup_trace::next_operation("catalog-startup");
    let initial_presence_set = initial_presence_ids.iter().cloned().collect::<HashSet<_>>();
    let account_presence_in_initial_batch = initial_presence_set
        .contains(&crate::infrastructure::remote::teams_presence::normalize_id(&startup_user_id));
    let initial_presence_gate = if initial_presence_ids.is_empty() {
        None
    } else {
        let deadline = tokio::time::Instant::now() + STARTUP_PRESENCE_DEADLINE;
        let task = start_presence_refresh(
            auth.clone(),
            engine.clone(),
            ui_dispatcher.clone(),
            startup_generation.clone(),
            expected_generation,
            initial_presence_ids,
            account_presence_in_initial_batch.then_some(startup_user_id),
            crate::startup_trace::next_operation("presence-first-frame"),
        );
        let generation = startup_generation.clone();
        let dispatcher = ui_dispatcher.clone();
        let operation = startup_operation.clone();
        Some(tokio::spawn(async move {
            wait_for_initial_presence(task, deadline, expected_generation, &operation).await;
            if local_snapshot_ready {
                let _ = dispatcher.queue(move |mut object| {
                    if generation.load(Ordering::Acquire) == expected_generation {
                        object.as_mut().set_startup_ready(true);
                        crate::startup_trace::event(
                            "startup_ready",
                            expected_generation,
                            &operation,
                            "source=local_cache_with_presence_barrier",
                        );
                    }
                });
            }
        }))
    };
    // Warm the current calendar grid while the splash is still covering the
    // first account frame. The task publishes the local snapshot immediately,
    // then revalidates it against Graph and persists the refreshed range.
    let calendar_preload = calendar_database.map(|database| {
        let data = startup_data.clone();
        let qt = ui_dispatcher.clone();
        let generation = startup_generation.clone();
        let calendar_generation = calendar_generation.clone();
        tokio::spawn(async move {
            preload_startup_calendar(
                &data,
                &database,
                &qt,
                &generation,
                expected_generation,
                &calendar_generation,
            )
            .await;
        })
    });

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
    // Fetch the remote folder snapshot while the first catalog request is in
    // flight. The cache snapshot has already been published and remains the
    // offline fallback; the remote result will be joined with the catalog
    // before startup is declared ready.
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
    let local_cached_conversations = engine.list_all_cached_chats().await.unwrap_or_default();
    // A foto do usuário logado tem uma requisição isolada. Ela começa antes
    // da paginação do catálogo e nunca aguarda as fotos dos participantes.
    if let Some(user_id) = current_user_id.clone() {
        let photo_engine = engine.clone();
        let photo_data = startup_data.clone();
        let photo_account = photo_account_id.clone();
        let photo_profile = current_user_profile.clone();
        let photo_conversations = local_cached_conversations.clone();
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
                    let refresh_generation = photo_generation.clone();
                    let _ = photo_dispatcher.queue(move |mut object| {
                        if refresh_generation.load(Ordering::Acquire) == expected_generation {
                            object.as_mut().set_current_user_photo(photo);
                        }
                    });
                    republish_avatar_photos_from_cache(
                        photo_engine,
                        photo_conversations,
                        photo_profile,
                        Some(user_id),
                        photo_dispatcher,
                        photo_generation,
                        expected_generation,
                    )
                    .await;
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
    let catalog_refresh_deadline = tokio::time::Instant::now() + STARTUP_CATALOG_DEADLINE;
    crate::startup_trace::event(
        "remote_sync_started",
        expected_generation,
        &startup_operation,
        "entity=chat_catalog page=first",
    );
    let (mut conversations, mut has_more, warning) = match retry_startup_catalog_request(
        || engine.refresh_chats(),
        catalog_refresh_deadline,
    )
    .await
    {
        Ok(page) => {
            let first_page_count = page.items.len();
            let page_has_more = page.has_more;
            // Expose this bounded page as soon as it is persisted. The local
            // snapshot stays in place and the UI's append projection merges
            // rows by chat ID, so the later catalog pages never replace the
            // cache or any live row updates.
            let page_rows = conversations_json(&page.items);
            let page_generation = startup_generation.clone();
            let page_dispatcher = ui_dispatcher.clone();
            let _ = page_dispatcher.queue(move |mut object| {
                if page_generation.load(Ordering::Acquire) == expected_generation {
                    object
                        .as_mut()
                        .set_next_conversations_json(String::from(page_rows));
                }
            });
            crate::startup_trace::event(
                "chat_list_delta_published",
                expected_generation,
                &crate::startup_trace::next_operation("catalog-page-ui"),
                &format!("source=startup_catalog_page page=1 delta_count={first_page_count}"),
            );
            // `refresh_chats` upserts the remote page into SQLite. The
            // local cache can contain older but still valid chats outside
            // that page, so use the persisted catalog projection as the
            // base snapshot and apply remote pages over it.
            let cached = engine
                .list_all_cached_chats()
                .await
                .unwrap_or_else(|_| page.items);
            crate::startup_trace::event(
                "remote_sync_completed",
                expected_generation,
                &startup_operation,
                &format!(
                    "entity=chat_catalog page=first count={} has_more={} hydrated_cache_count={}",
                    first_page_count,
                    page_has_more,
                    cached.len()
                ),
            );
            eprintln!(
                "[chat-catalog] startup first page rows={} cache_rows={} has_more={}",
                first_page_count,
                cached.len(),
                page_has_more
            );
            (cached, page_has_more, None)
        }
        Err(error) => {
            let cached = engine.list_all_cached_chats().await.unwrap_or_default();
            crate::startup_trace::event(
                "remote_sync_completed",
                expected_generation,
                &startup_operation,
                &format!(
                    "entity=chat_catalog page=first result=error cached_count={}",
                    cached.len()
                ),
            );
            eprintln!(
                "[chat-catalog] startup refresh failed code={} cached_rows={}",
                error.code,
                cached.len()
            );
            (cached, false, Some(error.ui_issue_json()))
        }
    };
    // The local snapshot is already available. Keep reconciling the remote
    // catalog page by page and append each bounded result, so a slow first
    // sync does not leave the sidebar stuck on only the rows from old cache.
    if has_more {
        let mut conversation_indices = conversations
            .iter()
            .enumerate()
            .map(|(index, chat)| (chat.id.clone(), index))
            .collect::<HashMap<_, _>>();
        let mut pages_loaded = 1usize;
        let catalog_deadline = tokio::time::Instant::now() + STARTUP_CATALOG_DEADLINE;
        let catalog_result = async {
            loop {
                let page_operation = crate::startup_trace::next_operation("catalog-page");
                let page =
                    retry_startup_catalog_request(|| engine.load_more_chats(), catalog_deadline)
                        .await?;
                pages_loaded += 1;
                crate::startup_trace::event(
                    "remote_sync_completed",
                    expected_generation,
                    &page_operation,
                    &format!(
                        "entity=chat_catalog page={} count={} has_more={}",
                        pages_loaded,
                        page.items.len(),
                        page.has_more
                    ),
                );
                let page_count = page.items.len();
                let page_rows = conversations_json(&page.items);
                let page_generation = startup_generation.clone();
                let page_dispatcher = ui_dispatcher.clone();
                let _ = page_dispatcher.queue(move |mut object| {
                    if page_generation.load(Ordering::Acquire) == expected_generation {
                        object
                            .as_mut()
                            .set_next_conversations_json(String::from(page_rows));
                    }
                });
                crate::startup_trace::event(
                    "chat_list_delta_published",
                    expected_generation,
                    &crate::startup_trace::next_operation("catalog-page-ui"),
                    &format!(
                        "source=startup_catalog_page page={pages_loaded} delta_count={page_count}"
                    ),
                );
                for chat in page.items {
                    if let Some(&index) = conversation_indices.get(&chat.id) {
                        conversations[index] = chat;
                    } else {
                        conversation_indices.insert(chat.id.clone(), conversations.len());
                        conversations.push(chat);
                    }
                }
                if !page.has_more {
                    break Ok::<(), AppError>(());
                }
            }
        }
        .await;
        match catalog_result {
            Ok(()) => {
                has_more = false;
                eprintln!(
                    "[chat-catalog] startup preload complete pages={pages_loaded} rows={}",
                    conversations.len()
                );
            }
            Err(error) => {
                eprintln!(
                    "[chat-catalog] startup preload stopped code={} rows={} has_more=true",
                    error.code,
                    conversations.len()
                );
            }
        }
    }
    let selected_chat_id = selected_chat_id_state
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    if !selected_chat_id.is_empty()
        && !conversations.iter().any(|chat| chat.id == selected_chat_id)
        && let Ok(Some(selected)) = engine.cached_chat(selected_chat_id).await
        && !engine.chat_is_hidden(selected.id.clone()).await.unwrap_or(true)
    {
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
    // Lookup new catalog rows as soon as their identities are known.
    let catalog_presence_gate = if additional_presence_ids.is_empty() {
        None
    } else {
        let deadline = tokio::time::Instant::now() + STARTUP_PRESENCE_DEADLINE;
        let task = start_presence_refresh(
            auth.clone(),
            engine.clone(),
            ui_dispatcher.clone(),
            startup_generation.clone(),
            expected_generation,
            additional_presence_ids,
            None,
            crate::startup_trace::next_operation("presence-catalog-delta"),
        );
        if local_snapshot_ready {
            None
        } else {
            Some((task, deadline))
        }
    };
    // O Tauri resolve qualquer avatar visível direto do banco; o teto de 64
    // vale apenas para a hidratação remota. Ler todas as fotos já persistidas
    // faz a primeira renderização da lista trazer as imagens em vez de
    // iniciais, sem nenhuma dependência de rede.
    let mut all_avatar_ids = crate::startup_data::chat_avatar_ids_all(&conversations);
    if let Some(current_user_photo_id) = current_user_photo_id
        .as_ref()
        .filter(|id| uuid::Uuid::parse_str(id).is_ok())
        && !all_avatar_ids.contains(current_user_photo_id)
    {
        all_avatar_ids.push(current_user_photo_id.clone());
    }
    let cached_photos = engine
        .cached_profile_photos(all_avatar_ids.clone())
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
            all_avatar_ids.len(),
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
    let profiles_json = crate::startup_data::chat_profiles_json_with_current_user(
        &conversations,
        &cached_photos,
        current_user_profile.as_ref(),
    );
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
    let conversations_json = conversations_json(&conversations);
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
    let cached_custom_avatars = engine
        .cached_profile_photos(custom_avatar_cache_keys.clone())
        .await
        .unwrap_or_default();
    let custom_avatars_json =
        crate::startup_data::chat_custom_avatars_json(&conversations, &cached_custom_avatars);
    let conversations_for_photo_refresh = conversations.clone();
    let current_user_profile_for_photo_refresh = current_user_profile.clone();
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
    let section_base_conversations = conversations.clone();
    let section_presence_auth = auth.clone();
    let mut section_covered_presence_ids = startup_local_presence_ids;
    section_covered_presence_ids.extend(presence_ids.iter().cloned());
    section_covered_presence_ids.extend(initial_presence_set);
    let section_hydration_task = tokio::spawn(async move {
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
        let known = section_base_conversations
            .iter()
            .map(|chat| chat.id.clone())
            .collect::<HashSet<_>>();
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
        let base_conversation_count = section_base_conversations.len();
        let mut all = section_base_conversations;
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
                if !all.iter().any(|existing| existing.id == chat.id) {
                    all.push(chat);
                }
            }
        }
        let new_presence_ids =
            crate::startup_data::chat_presence_ids(&all[base_conversation_count..])
                .into_iter()
                .filter(|id| !section_covered_presence_ids.contains(id))
                .collect::<Vec<_>>();
        let cached_section_presence = section_engine
            .cached_presence(new_presence_ids.clone())
            .await
            .unwrap_or_default();
        let section_presence_gate = if new_presence_ids.is_empty() {
            None
        } else {
            let deadline = tokio::time::Instant::now() + STARTUP_PRESENCE_DEADLINE;
            let task = start_presence_refresh(
                section_presence_auth,
                section_engine.clone(),
                section_thread.clone(),
                section_generation.clone(),
                expected_generation,
                new_presence_ids,
                None,
                crate::startup_trace::next_operation("presence-section-delta"),
            );
            if local_snapshot_ready {
                None
            } else {
                Some((task, deadline))
            }
        };
        let avatar_ids = crate::startup_data::chat_avatar_ids(&all);
        let cached_photos = section_engine
            .cached_profile_photos(avatar_ids.clone())
            .await
            .unwrap_or_default();
        let missing = avatar_ids
            .iter()
            .filter(|id| !cached_photos.contains_key(*id))
            .cloned()
            .collect::<Vec<_>>();
        let profiles_json = crate::startup_data::chat_profiles_json(&all, &cached_photos);
        let custom_keys = all
            .iter()
            .filter(|chat| chat.has_custom_avatar)
            .map(|chat| format!("chat-avatar:{}", chat.id.to_ascii_lowercase()))
            .collect::<Vec<_>>();
        let custom_cache = section_engine
            .cached_profile_photos(custom_keys.clone())
            .await
            .unwrap_or_default();
        let missing_custom = all
            .iter()
            .filter(|chat| {
                chat.has_custom_avatar
                    && !custom_cache
                        .contains_key(&format!("chat-avatar:{}", chat.id.to_ascii_lowercase()))
            })
            .cloned()
            .collect::<Vec<_>>();
        let custom_json = crate::startup_data::chat_custom_avatars_json(&all, &custom_cache);
        let rows_json = crate::startup_data::conversations_json(&all);
        let presence_json = crate::startup_data::presence_updates_json(&cached_section_presence);
        crate::startup_trace::event(
            "section_conversation_count",
            expected_generation,
            &crate::startup_trace::next_operation("section-projection"),
            &format!(
                "base_count={} assigned_missing={} final_count={}",
                base_conversation_count,
                assigned_missing_count,
                all.len()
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
                object
                    .as_mut()
                    .set_conversations_json(String::from(rows_json));
                object.as_mut().queue_chat_presence_updates(presence_json);
                object
                    .as_mut()
                    .set_chat_profiles_json(String::from(profiles_json));
                object
                    .as_mut()
                    .set_chat_custom_avatars_json(String::from(custom_json));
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
                let profiles_json = crate::startup_data::chat_profiles_json(&all, &photos);
                let custom_keys = all
                    .iter()
                    .filter(|chat| chat.has_custom_avatar)
                    .map(|chat| format!("chat-avatar:{}", chat.id.to_ascii_lowercase()))
                    .collect::<Vec<_>>();
                let custom_photos = photo_engine
                    .cached_profile_photos(custom_keys)
                    .await
                    .unwrap_or_default();
                let custom_json =
                    crate::startup_data::chat_custom_avatars_json(&all, &custom_photos);
                let update_generation = photo_generation.clone();
                let _ = photo_thread.queue(move |mut object| {
                    if update_generation.load(Ordering::Acquire) == expected_generation {
                        object
                            .as_mut()
                            .set_chat_profiles_json(String::from(profiles_json));
                        object
                            .as_mut()
                            .set_chat_custom_avatars_json(String::from(custom_json));
                    }
                });
            });
        }
        if let Some((task, deadline)) = section_presence_gate {
            wait_for_initial_presence(task, deadline, expected_generation, "section-presence")
                .await;
        }
    });
    let startup_generation_for_catalog = startup_generation.clone();
    let startup_operation_for_catalog = startup_operation.clone();
    let _ = ui_dispatcher.queue(move |mut object| {
        if startup_generation_for_catalog.load(Ordering::Acquire) != expected_generation {
            return;
        }
        object
            .as_mut()
            .set_conversations_json(String::from(conversations_json));
        object.as_mut().queue_chat_presence_updates(cached_presence_updates);
        object
            .as_mut()
            .set_chat_profiles_json(String::from(profiles_json));
        object
            .as_mut()
            .set_current_user_photo(String::from(cached_current_user_photo));
        object
            .as_mut()
            .set_chat_custom_avatars_json(String::from(custom_avatars_json));
        object.as_mut().set_has_more_chats(has_more);
        object
            .as_mut()
            .set_startup_error(String::from(warning.unwrap_or_default()));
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

    let realtime_connected = start_realtime_listener(
        auth,
        engine.clone(),
        ui_dispatcher.clone(),
        startup_generation.clone(),
        expected_generation,
        selected_chat_id_state.clone(),
        selection_generation.clone(),
        presence_ids.clone(),
        realtime_stop,
    )
    .await;
    if !realtime_connected {
        // Keep the cached chat UI available during an outage. The independent
        // listener keeps retrying in the background and will publish events
        // once the transport recovers.
        eprintln!("[teams-realtime] startup deadline elapsed; continuing with local chat cache");
    }

    if custom_avatar_ids.iter().any(|id| {
        !cached_custom_avatars.contains_key(&format!("chat-avatar:{}", id.to_ascii_lowercase()))
    }) {
        let data = startup_data.clone();
        let engine = engine.clone();
        let qt = ui_dispatcher.clone();
        let generation = startup_generation.clone();
        let conversations = conversations.clone();
        tokio::spawn(async move {
            let photos = data.chat_custom_avatar_photos(&conversations).await;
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
                        .set_chat_custom_avatars_json(String::from(payload));
                }
            });
        });
    }

    // Hidratação em ondas: a primeira (usuário atual + 15 primeiras do
    // catálogo) limita o splash como antes; as demais rodam em background
    // sem travar o startup, publicando progressivamente. Parciais nunca são
    // descartadas: cada onda salva o que resolveu, como o flush do Tauri.
    // A ordem do catálogo prioriza as linhas visíveis na primeira dobra.
    let mut hydrate_set: std::collections::HashSet<String> =
        photo_ids_to_hydrate.into_iter().collect();
    if let Some(current_user_photo_id) = current_user_photo_id.as_deref() {
        // Own-photo requests run independently above; participant waves must
        // never hold the current-user avatar behind a slower peer request.
        hydrate_set.remove(current_user_photo_id);
    }
    let mut priority_wave: Vec<String> = Vec::new();
    for id in crate::startup_data::chat_avatar_ids_all(&conversations) {
        if priority_wave.len() >= 16 {
            break;
        }
        if hydrate_set.contains(&id) && !priority_wave.contains(&id) {
            priority_wave.push(id);
        }
    }
    let mut background_ids: Vec<String> = hydrate_set
        .into_iter()
        .filter(|id| !priority_wave.contains(id))
        .collect();
    background_ids.sort_unstable();
    crate::startup_trace::event(
        "avatar_hydration_waves",
        expected_generation,
        &startup_operation,
        &format!(
            "priority={} background={}",
            priority_wave.len(),
            background_ids.len()
        ),
    );
    if !priority_wave.is_empty() {
        let photo_hydration = startup_data.chat_avatar_photos_for_account(priority_wave, None);
        match tokio::time::timeout(std::time::Duration::from_secs(8), photo_hydration).await {
            Ok(Ok(fetched)) if !fetched.is_empty() => {
                let photo_count = fetched.values().filter(|photo| photo.is_some()).count();
                eprintln!(
                    "[chat-avatar] startup hydration resolved={} with_photos={photo_count}",
                    fetched.len()
                );
                if startup_generation_for_photo_task.load(Ordering::Acquire) == expected_generation
                {
                    if let Some(account_id) = photo_account_id.clone() {
                        match engine_for_photo_refresh
                            .save_account_profile_photos(account_id.clone(), fetched)
                            .await
                        {
                            Ok(()) if !account_photo_hydration_complete => {
                                if let Err(error) = engine_for_photo_refresh
                                    .mark_account_profile_photo_hydration_complete(account_id)
                                    .await
                                {
                                    eprintln!(
                                        "[chat-avatar] could not mark startup hydration: {}",
                                        error.message
                                    );
                                }
                            }
                            Ok(()) => {}
                            Err(error) => eprintln!(
                                "[chat-avatar] could not persist startup photos: {}",
                                error.message
                            ),
                        }
                    } else {
                        eprintln!("[chat-avatar] account identity unavailable for photo cache");
                    }
                }
            }
            Ok(Ok(_)) => {}
            Ok(Err(error)) => {
                eprintln!(
                    "[chat-avatar] startup photo hydration failed: {}",
                    error.message
                );
            }
            Err(_) => eprintln!("[chat-avatar] startup photo hydration timed out"),
        }
        republish_avatar_photos_from_cache(
            engine_for_photo_refresh.clone(),
            conversations_for_photo_refresh.clone(),
            current_user_profile_for_photo_refresh.clone(),
            current_photo_user_id.clone(),
            ui_dispatcher_for_photo_refresh.clone(),
            startup_generation_for_photo_task.clone(),
            expected_generation,
        )
        .await;
    }
    if !background_ids.is_empty() {
        let background_engine = engine.clone();
        let background_startup_data = startup_data.clone();
        let background_conversations = conversations.clone();
        let background_profile = current_user_profile.clone();
        let background_dispatcher = ui_dispatcher.clone();
        let background_generation = startup_generation.clone();
        let background_photo_account = photo_account_id.clone();
        tokio::spawn(async move {
            for chunk in background_ids.chunks(16) {
                if background_generation.load(Ordering::Acquire) != expected_generation {
                    return;
                }
                let fetch =
                    background_startup_data.chat_avatar_photos_for_account(chunk.to_vec(), None);
                match tokio::time::timeout(std::time::Duration::from_secs(10), fetch).await {
                    Ok(Ok(fetched)) if !fetched.is_empty() => {
                        if let Some(account_id) = background_photo_account.clone() {
                            let _ = background_engine
                                .save_account_profile_photos(account_id, fetched)
                                .await;
                        }
                        republish_avatar_photos_from_cache(
                            background_engine.clone(),
                            background_conversations.clone(),
                            background_profile.clone(),
                            None,
                            background_dispatcher.clone(),
                            background_generation.clone(),
                            expected_generation,
                        )
                        .await;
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

    // Give the calendar prefetch a short startup window. Existing cached data
    // is published before the network request; first-run Graph hydration gets
    // up to 12 seconds to finish before the rest of the app is revealed.
    if let Some(task) = calendar_preload {
        if tokio::time::timeout(std::time::Duration::from_secs(12), task)
            .await
            .is_err()
        {
            eprintln!("[calendar-cache] startup hydration continues in background");
        }
    }

    // The remote section snapshot can contain member chats absent from the
    // first catalog page. Join its bounded metadata/detail hydration before
    // exposing the first main-window frame so the sidebar never starts with a
    // partial Favorites or custom-section model. Local cached rows were
    // already included in the cache-first bootstrap above.
    match section_hydration_task.await {
        Ok(()) => crate::startup_trace::event(
            "section_hydration_ready",
            expected_generation,
            &startup_operation,
            "completed=true",
        ),
        Err(error) => {
            eprintln!("[chat-sections] hydration task failed: {error}");
            crate::startup_trace::event(
                "section_hydration_ready",
                expected_generation,
                &startup_operation,
                "completed=false",
            );
        }
    }

    if let Some(task) = initial_presence_gate {
        let _ = task.await;
    }
    if let Some((task, deadline)) = catalog_presence_gate {
        wait_for_initial_presence(task, deadline, expected_generation, &startup_operation).await;
    }

    let startup_generation_for_ready = startup_generation.clone();
    let _ = ui_dispatcher.queue(move |mut object| {
        if startup_generation_for_ready.load(Ordering::Acquire) == expected_generation {
            let was_ready = *object.startup_ready();
            object.as_mut().set_startup_ready(true);
            crate::startup_trace::event(
                if was_ready {
                    "startup_reconciliation_ready"
                } else {
                    "startup_ready"
                },
                expected_generation,
                "startup-contract",
                "",
            );
        }
    });
}

async fn preload_startup_calendar(
    startup_data: &StartupData,
    database: &Database,
    ui_dispatcher: &backend_model::UiDispatcher,
    startup_generation: &Arc<AtomicU64>,
    expected_generation: u64,
    calendar_generation: &Arc<AtomicU64>,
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
    let (event_tx, mut event_rx, event_overflowed) =
        crate::infrastructure::remote::teams_realtime::RealtimeEventPublisher::channel();
    let (realtime_ready_tx, realtime_ready_rx) = tokio::sync::oneshot::channel();
    *stop_slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(stop);

    let transport_auth = auth.clone();
    let transport_presence_ids = presence_user_ids.clone();
    tokio::spawn(async move {
        crate::infrastructure::remote::teams_realtime::run(
            transport_auth,
            event_tx,
            transport_stop,
            transport_presence_ids,
        )
        .await;
    });

    tokio::spawn(async move {
        let mut stop_rx = stop_rx;
        let mut realtime_ready_tx = Some(realtime_ready_tx);
        let mut last_synced_chat_id = None;
        let mut overflow_recovery = tokio::time::interval(std::time::Duration::from_millis(250));
        overflow_recovery.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        overflow_recovery.tick().await;
        let typing_state = Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::<
            String,
            std::collections::HashMap<String, (String, u64)>,
        >::new()));
        let typing_sequence = Arc::new(AtomicU64::new(0));
        loop {
            tokio::select! {
                changed = stop_rx.changed() => {
                    if changed.is_err() || *stop_rx.borrow() { break; }
                }
                _ = overflow_recovery.tick(), if event_overflowed.load(Ordering::Acquire) => {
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
                    }
                }
                event = event_rx.recv() => {
                    let Some(event) = event else { break; };
                    if startup_generation.load(Ordering::Acquire) != expected_generation { break; }
                    match event {
                        crate::infrastructure::remote::teams_realtime::RealtimeEvent::Status { state, detail } => {
                            eprintln!("[teams-realtime] state={state} detail={detail}");
                            if state == "connected"
                                && let Some(ready) = realtime_ready_tx.take()
                            {
                                let _ = ready.send(());
                            }
                        }
                        crate::infrastructure::remote::teams_realtime::RealtimeEvent::Message { conversation_id, message_id, kind, .. } => {
                            if !realtime_message_requires_chat_sync(&kind) { continue; }
                            let selected_chat_at_event = selected_chat_id_state
                                .read()
                                .map(|value| value.clone())
                                .unwrap_or_default();
                            eprintln!(
                                "[teams-realtime] received kind={kind} chat={conversation_id} selected_chat={selected_chat_at_event} selected={}",
                                selected_chat_at_event == conversation_id,
                            );
                            let selection_at_event = selection_generation.load(Ordering::Acquire);
                            let result = sync_realtime_chat(&engine, conversation_id.clone(), &kind).await;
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
                                    let update_json = match sync_result.conversation.as_ref() {
                                        Some(chat)
                                            if !engine.chat_is_hidden(chat.id.clone()).await.unwrap_or(true) =>
                                        {
                                            Some(conversations_json(std::slice::from_ref(chat)))
                                        }
                                        _ => None,
                                    };
                                    let event_message_in_page = sync_result.messages.as_ref().is_some_and(|page| {
                                        page.items.iter().any(|message| {
                                            message_id.as_deref().is_some_and(|id| message.id == id)
                                        })
                                    });
                                    eprintln!(
                                        "[teams-realtime] reconciled kind={kind} chat={conversation_id} event_in_page={event_message_in_page} page_messages={}",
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
                                        } else {
                                            eprintln!(
                                                "[teams-realtime] skipped_qml_messages chat={event_chat_id} selected_at_event={selected_chat_at_event} selected_now={current_selected_chat_id} selection_generation={expected_selection} current_generation={}",
                                                selected_gen.load(Ordering::Acquire),
                                            );
                                        }
                                    });
                                    if let Some(message_id) = message_id.as_deref() {
                                        eprintln!("[teams-realtime] synced kind={kind} chat={conversation_id} message={message_id}");
                                    }
                                }
                                Err(error) => eprintln!("[teams-realtime] conversation sync failed code={}", error.code),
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
                            };
                            if let Err(error) = engine.save_presence(vec![snapshot.clone()]).await {
                                eprintln!("[teams-presence] cache update failed: {}", error.code);
                            }
                            let payload = crate::startup_data::presence_updates_json(&[snapshot]);
                            let generation = startup_generation.clone();
                            let _ = ui_dispatcher.queue(move |mut object| {
                                if generation.load(Ordering::Acquire) == expected_generation {
                                    object
                                        .as_mut()
                                        .queue_chat_presence_updates(payload);
                                }
                            });
                        }
                        crate::infrastructure::remote::teams_realtime::RealtimeEvent::Typing {
                            conversation_id,
                            user_id,
                            display_name,
                            active,
                        } => {
                            let sequence = typing_sequence.fetch_add(1, Ordering::AcqRel) + 1;
                            let names = {
                                let mut state = typing_state.lock().await;
                                let users = state.entry(conversation_id.clone()).or_default();
                                if active {
                                    users.insert(
                                        user_id.clone(),
                                        (
                                            if display_name.trim().is_empty() {
                                                "⟪i18n:chat-screen.unknownPerson⟫".into()
                                            } else {
                                                display_name
                                            },
                                            sequence,
                                        ),
                                    );
                                } else {
                                    users.remove(&user_id);
                                }
                                let names = users
                                    .values()
                                    .map(|(name, _)| name.clone())
                                    .collect::<Vec<_>>()
                                    .join(", ");
                                if users.is_empty() {
                                    state.remove(&conversation_id);
                                }
                                names
                            };
                            queue_typing_update(
                                &ui_dispatcher,
                                &startup_generation,
                                expected_generation,
                                conversation_id.clone(),
                                names,
                            );
                            if active {
                                let typing_state = typing_state.clone();
                                let typing_thread = ui_dispatcher.clone();
                                let typing_generation = startup_generation.clone();
                                tokio::spawn(async move {
                                    tokio::time::sleep(std::time::Duration::from_secs(8)).await;
                                    let names = {
                                        let mut state = typing_state.lock().await;
                                        let Some(users) = state.get_mut(&conversation_id) else {
                                            return;
                                        };
                                        if users
                                            .get(&user_id)
                                            .is_none_or(|(_, current)| *current != sequence)
                                        {
                                            return;
                                        }
                                        users.remove(&user_id);
                                        let names = users
                                            .values()
                                            .map(|(name, _)| name.clone())
                                            .collect::<Vec<_>>()
                                            .join(", ");
                                        if users.is_empty() {
                                            state.remove(&conversation_id);
                                        }
                                        names
                                    };
                                    queue_typing_update(
                                        &typing_thread,
                                        &typing_generation,
                                        expected_generation,
                                        conversation_id,
                                        names,
                                    );
                                });
                            }
                        }
                    }
                }
            }
        }
    });

    tokio::time::timeout(REALTIME_CONNECT_DEADLINE, realtime_ready_rx)
        .await
        .map(|result| result.is_ok())
        .unwrap_or(false)
}

fn queue_typing_update(
    ui_dispatcher: &backend_model::UiDispatcher,
    startup_generation: &Arc<AtomicU64>,
    expected_generation: u64,
    conversation_id: String,
    typing_names: String,
) {
    let rows = serde_json::json!([{
        "chatId": conversation_id,
        "typingNames": typing_names,
    }])
    .to_string();
    let generation = startup_generation.clone();
    let _ = ui_dispatcher.queue(move |mut object| {
        if generation.load(Ordering::Acquire) == expected_generation {
            object
                .as_mut()
                .set_chat_sync_updates_json(String::from(rows));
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
        "new_message" | "message_update" | "thread_update" | "pins_changed" | "meeting_member_joined"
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
    if !reconciled_rows.is_empty() {
        let rows = conversations_json(&reconciled_rows);
        let generation = startup_generation.clone();
        let operation = recovery_operation.clone();
        let _ = ui_dispatcher.queue(move |mut object| {
            if generation.load(Ordering::Acquire) == expected_generation {
                crate::startup_trace::row_update(
                    "chat_list_delta_published",
                    expected_generation,
                    &operation,
                    "realtime_loss_recovery",
                    object.chat_sync_updates_json(),
                    &rows,
                );
                object
                    .as_mut()
                    .set_chat_sync_updates_json(String::from(rows));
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

/// Mirrors the Tauri app-wide recovery worker. Trouter remains the preferred
/// event source once its transport is available; this bounded sweep reconciles
/// cached chats after startup and reconnects without tying lifecycle to QML.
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
        let mut next_catalog_refresh = tokio::time::Instant::now() + CATALOG_REFRESH_INTERVAL;

        loop {
            if startup_generation.load(Ordering::Acquire) != expected_generation {
                break;
            }
            if tokio::time::Instant::now() >= next_catalog_refresh {
                engine.restart_background_chat_catalog().await;
                next_catalog_refresh = tokio::time::Instant::now() + CATALOG_REFRESH_INTERVAL;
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
                eprintln!("[chat-sync] background sweep reported {}", issue.code);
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

            if !changed_conversations.is_empty() {
                let rows = conversations_json(&changed_conversations);
                let generation_for_updates = startup_generation.clone();
                let _ = ui_dispatcher.queue(move |mut object| {
                    if generation_for_updates.load(Ordering::Acquire) == expected_generation {
                        object
                            .as_mut()
                            .set_chat_sync_updates_json(String::from(rows));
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

            let delay = if outcome.catalog_has_more {
                CATALOG_CONTINUE_DELAY
            } else if outcome.cached_chats_remain {
                CHAT_SYNC_CONTINUE_DELAY
            } else {
                SCAN_INTERVAL
            };
            tokio::time::sleep(delay).await;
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
        ] {
            assert!(realtime_message_requires_chat_sync(kind), "{kind}");
        }
        for kind in ["typing", "thread_activity", "read_receipt", "other"] {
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
