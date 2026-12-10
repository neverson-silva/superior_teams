use std::{
    collections::{BTreeMap, HashMap, HashSet},
    future::Future,
    pin::Pin,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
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
    errors::AppError,
    infrastructure::local::database::Database,
    startup_data::{StartupData, conversations_json, messages_json},
};

static TOKIO_HANDLE: OnceLock<Handle> = OnceLock::new();
static CHAT_AVATAR_ROSTER_REQUESTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(3);
static CALENDAR_TIME_ZONES: OnceLock<
    tokio::sync::Mutex<HashMap<String, (chrono_tz::Tz, std::time::Instant)>>,
> = OnceLock::new();
const STARTUP_CATALOG_DEADLINE: std::time::Duration = std::time::Duration::from_secs(45);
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

pub fn set_tokio_handle(handle: Handle) -> Result<(), &'static str> {
    TOKIO_HANDLE
        .set(handle)
        .map_err(|_| "Tokio runtime handle was already initialized")
}

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(i32, auth_state, cxx_name = "authState")]
        #[qproperty(i32, auth_error_code, cxx_name = "authErrorCode")]
        #[qproperty(QString, auth_url, cxx_name = "authUrl")]
        #[qproperty(bool, busy)]
        #[qproperty(bool, startup_ready, cxx_name = "startupReady")]
        #[qproperty(i32, startup_stage, cxx_name = "startupStage")]
        #[qproperty(QString, conversations_json, cxx_name = "conversationsJson")]
        #[qproperty(QString, chat_sections_json, cxx_name = "chatSectionsJson")]
        #[qproperty(bool, chat_sections_saving, cxx_name = "chatSectionsSaving")]
        #[qproperty(QString, chat_sections_issue, cxx_name = "chatSectionsIssue")]
        #[qproperty(QString, chat_custom_avatars_json, cxx_name = "chatCustomAvatarsJson")]
        #[qproperty(QString, chat_avatar_members_json, cxx_name = "chatAvatarMembersJson")]
        #[qproperty(QString, chat_sync_updates_json, cxx_name = "chatSyncUpdatesJson")]
        #[qproperty(QString, chat_profiles_json, cxx_name = "chatProfilesJson")]
        #[qproperty(QString, current_user_photo, cxx_name = "currentUserPhoto")]
        #[qproperty(
            QString,
            chat_presence_updates_json,
            cxx_name = "chatPresenceUpdatesJson"
        )]
        #[qproperty(QString, chat_user_profile_json, cxx_name = "chatUserProfileJson")]
        #[qproperty(QString, chat_user_profile_issue, cxx_name = "chatUserProfileIssue")]
        #[qproperty(QString, selected_chat_id, cxx_name = "selectedChatId")]
        #[qproperty(QString, next_conversations_json, cxx_name = "nextConversationsJson")]
        #[qproperty(QString, messages_json, cxx_name = "messagesJson")]
        #[qproperty(QString, message_media_json, cxx_name = "messageMediaJson")]
        #[qproperty(QString, older_messages_json, cxx_name = "olderMessagesJson")]
        #[qproperty(QString, newer_messages_json, cxx_name = "newerMessagesJson")]
        #[qproperty(QString, chat_members_json, cxx_name = "chatMembersJson")]
        #[qproperty(QString, chat_unread_states_json, cxx_name = "chatUnreadStatesJson")]
        #[qproperty(QString, chat_unread_issue, cxx_name = "chatUnreadIssue")]
        #[qproperty(QString, profile_json, cxx_name = "profileJson")]
        #[qproperty(QString, calendar_events_json, cxx_name = "calendarEventsJson")]
        #[qproperty(QString, calendar_today_key, cxx_name = "calendarTodayKey")]
        #[qproperty(QString, calendar_now, cxx_name = "calendarNow")]
        #[qproperty(QString, calendar_attendees_json, cxx_name = "calendarAttendeesJson")]
        #[qproperty(
            QString,
            calendar_availability_json,
            cxx_name = "calendarAvailabilityJson"
        )]
        #[qproperty(QString, calendar_search_json, cxx_name = "calendarSearchJson")]
        #[qproperty(QString, calendar_categories_json, cxx_name = "calendarCategoriesJson")]
        #[qproperty(QString, calendar_activity_json, cxx_name = "calendarActivityJson")]
        #[qproperty(QString, calendar_issue, cxx_name = "calendarIssue")]
        #[qproperty(bool, calendar_busy, cxx_name = "calendarBusy")]
        #[qproperty(i32, calendar_action_revision, cxx_name = "calendarActionRevision")]
        #[qproperty(QString, meeting_result_json, cxx_name = "meetingResultJson")]
        #[qproperty(QString, meeting_request_id, cxx_name = "meetingRequestId")]
        #[qproperty(QString, meeting_issue, cxx_name = "meetingIssue")]
        #[qproperty(bool, meeting_busy, cxx_name = "meetingBusy")]
        #[qproperty(QString, meeting_call_state, cxx_name = "meetingCallState")]
        #[qproperty(QString, meeting_call_issue, cxx_name = "meetingCallIssue")]
        #[qproperty(QString, meeting_call_request_id, cxx_name = "meetingCallRequestId")]
        #[qproperty(QString, meeting_call_roster_json, cxx_name = "meetingCallRosterJson")]
        #[qproperty(
            QString,
            meeting_call_network_json,
            cxx_name = "meetingCallNetworkJson"
        )]
        #[qproperty(bool, meeting_call_busy, cxx_name = "meetingCallBusy")]
        #[qproperty(
            bool,
            meeting_call_screen_share_active,
            cxx_name = "meetingCallScreenShareActive"
        )]
        #[qproperty(
            bool,
            meeting_call_microphone_enabled,
            cxx_name = "meetingCallMicrophoneEnabled"
        )]
        #[qproperty(QString, startup_error, cxx_name = "startupError")]
        #[qproperty(bool, message_sending, cxx_name = "messageSending")]
        #[qproperty(QString, message_issue, cxx_name = "messageIssue")]
        #[qproperty(QString, message_send_result_json, cxx_name = "messageSendResultJson")]
        #[qproperty(
            i32,
            message_send_success_revision,
            cxx_name = "messageSendSuccessRevision"
        )]
        #[qproperty(bool, sync_ready, cxx_name = "syncReady")]
        #[qproperty(bool, has_more_chats, cxx_name = "hasMoreChats")]
        #[qproperty(bool, loading_more_chats, cxx_name = "loadingMoreChats")]
        #[qproperty(bool, has_more_older_messages, cxx_name = "hasMoreOlderMessages")]
        #[qproperty(bool, loading_older_messages, cxx_name = "loadingOlderMessages")]
        #[qproperty(bool, has_more_newer_messages, cxx_name = "hasMoreNewerMessages")]
        #[qproperty(bool, loading_newer_messages, cxx_name = "loadingNewerMessages")]
        type AppBackend = super::AppBackendRust;

        #[qinvokable]
        fn initialize(self: Pin<&mut AppBackend>);

        #[qinvokable]
        fn retry_startup(self: Pin<&mut AppBackend>);

        #[qinvokable]
        fn sign_in(self: Pin<&mut AppBackend>);

        #[qinvokable]
        fn complete_sign_in(self: Pin<&mut AppBackend>, callback: QString);

        #[qinvokable]
        fn cancel_sign_in(self: Pin<&mut AppBackend>);

        #[qinvokable]
        fn sign_out(self: Pin<&mut AppBackend>);

        #[qinvokable]
        fn select_chat(self: Pin<&mut AppBackend>, chat_id: QString);

        #[qinvokable]
        fn sync_visible_chat(self: Pin<&mut AppBackend>, chat_id: QString);

        #[qinvokable]
        fn load_message_image(
            self: Pin<&mut AppBackend>,
            chat_id: QString,
            message_id: QString,
            source_kind: QString,
            source_value: QString,
        );

        #[qinvokable]
        fn load_older_messages(
            self: Pin<&mut AppBackend>,
            chat_id: QString,
            before_created_at: QString,
            before_id: QString,
        );

        #[qinvokable]
        fn load_newer_messages(
            self: Pin<&mut AppBackend>,
            chat_id: QString,
            after_created_at: QString,
            after_id: QString,
        );

        #[qinvokable]
        fn load_more_chats(self: Pin<&mut AppBackend>);

        #[qinvokable]
        fn change_chat_sections(self: Pin<&mut AppBackend>, change_json: QString);

        #[qinvokable]
        fn load_chat_members(self: Pin<&mut AppBackend>, chat_id: QString);

        #[qinvokable]
        fn load_chat_user_profile(self: Pin<&mut AppBackend>, user_id: QString);

        #[qinvokable]
        fn load_chat_avatar_members(self: Pin<&mut AppBackend>, chat_id: QString);

        #[qinvokable]
        fn load_chat_unread_states(self: Pin<&mut AppBackend>, chat_ids_json: QString);

        #[qinvokable]
        fn send_message(
            self: Pin<&mut AppBackend>,
            chat_id: QString,
            body: QString,
            mentions_json: QString,
            important: bool,
            client_message_id: QString,
        );

        #[qinvokable]
        fn create_client_message_id(self: Pin<&mut AppBackend>) -> QString;

        #[qinvokable]
        fn send_image_message(
            self: Pin<&mut AppBackend>,
            chat_id: QString,
            body: QString,
            image_file_url: QString,
            important: bool,
            client_message_id: QString,
        );

        #[qinvokable]
        fn send_file_message(
            self: Pin<&mut AppBackend>,
            chat_id: QString,
            body: QString,
            file_url: QString,
            important: bool,
            client_message_id: QString,
        );

        #[qinvokable]
        fn load_calendar_range(
            self: Pin<&mut AppBackend>,
            starts_at: QString,
            ends_at: QString,
            force_refresh: bool,
        );

        #[qinvokable]
        fn mutate_calendar(
            self: Pin<&mut AppBackend>,
            action: QString,
            event_id: QString,
            payload_json: QString,
        );
        #[qinvokable]
        fn save_calendar_file(self: Pin<&mut AppBackend>, file_url: QString, contents: QString);

        #[qinvokable]
        fn load_calendar_attendees(self: Pin<&mut AppBackend>, event_id: QString);
        #[qinvokable]
        fn load_calendar_availability(
            self: Pin<&mut AppBackend>,
            addresses_json: QString,
            starts_at: QString,
            ends_at: QString,
        );
        #[qinvokable]
        fn search_calendar_cache(self: Pin<&mut AppBackend>, query: QString);

        #[qinvokable]
        fn load_calendar_categories(self: Pin<&mut AppBackend>);

        #[qinvokable]
        fn load_calendar_activity(
            self: Pin<&mut AppBackend>,
            action: QString,
            join_url: QString,
            record_id: QString,
        );

        #[qinvokable]
        fn create_instant_meeting(self: Pin<&mut AppBackend>, title: QString, request_id: QString);

        #[qinvokable]
        fn join_meeting(
            self: Pin<&mut AppBackend>,
            join_url: QString,
            meeting_data_json: QString,
            audio_mode: QString,
            camera_enabled: bool,
            microphone_enabled: bool,
            request_id: QString,
        );

        #[qinvokable]
        fn leave_meeting(self: Pin<&mut AppBackend>);

        #[qinvokable]
        fn set_meeting_microphone_enabled(self: Pin<&mut AppBackend>, enabled: bool);
    }

    impl cxx_qt::Threading for AppBackend {}
}

pub struct AppBackendRust {
    auth: AuthService,
    auth_state: i32,
    auth_error_code: i32,
    auth_url: QString,
    busy: bool,
    startup_ready: bool,
    startup_stage: i32,
    initialized: bool,
    conversations_json: QString,
    chat_sections_json: QString,
    chat_sections_saving: bool,
    chat_sections_issue: QString,
    chat_custom_avatars_json: QString,
    chat_avatar_members_json: QString,
    chat_sync_updates_json: QString,
    chat_profiles_json: QString,
    current_user_photo: QString,
    chat_presence_updates_json: QString,
    chat_user_profile_json: QString,
    chat_user_profile_issue: QString,
    selected_chat_id: QString,
    next_conversations_json: QString,
    messages_json: QString,
    message_media_json: QString,
    message_send_result_json: QString,
    older_messages_json: QString,
    newer_messages_json: QString,
    chat_members_json: QString,
    chat_unread_states_json: QString,
    chat_unread_issue: QString,
    profile_json: QString,
    calendar_events_json: QString,
    calendar_today_key: QString,
    calendar_now: QString,
    calendar_attendees_json: QString,
    calendar_availability_json: QString,
    calendar_search_json: QString,
    calendar_categories_json: QString,
    calendar_activity_json: QString,
    calendar_issue: QString,
    calendar_busy: bool,
    calendar_action_revision: i32,
    meeting_result_json: QString,
    meeting_request_id: QString,
    meeting_issue: QString,
    meeting_busy: bool,
    meeting_call_state: QString,
    meeting_call_issue: QString,
    meeting_call_request_id: QString,
    meeting_call_roster_json: QString,
    meeting_call_network_json: QString,
    meeting_call_busy: bool,
    meeting_call_screen_share_active: bool,
    meeting_call_microphone_enabled: bool,
    startup_error: QString,
    message_sending: bool,
    message_issue: QString,
    message_send_success_revision: i32,
    sync_ready: bool,
    has_more_chats: bool,
    loading_more_chats: bool,
    has_more_older_messages: bool,
    loading_older_messages: bool,
    has_more_newer_messages: bool,
    loading_newer_messages: bool,
    database: Arc<tokio::sync::Mutex<Option<Database>>>,
    message_engine: Arc<tokio::sync::Mutex<Option<MessageEngine<StartupData>>>>,
    chat_sections_write: Arc<tokio::sync::Mutex<()>>,
    current_user_id: Arc<tokio::sync::Mutex<Option<String>>>,
    selection_generation: Arc<AtomicU64>,
    selected_chat_id_state: Arc<std::sync::RwLock<String>>,
    visible_chat_sync_in_flight: Arc<AtomicBool>,
    visible_chat_sync_abort: Arc<std::sync::Mutex<Option<tokio::task::AbortHandle>>>,
    background_chat_sync_abort: Arc<std::sync::Mutex<Option<tokio::task::AbortHandle>>>,
    realtime_stop: Arc<std::sync::Mutex<Option<tokio::sync::watch::Sender<bool>>>>,
    startup_generation: Arc<AtomicU64>,
    members_generation: Arc<AtomicU64>,
    chat_user_profile_generation: Arc<AtomicU64>,
    calendar_generation: Arc<AtomicU64>,
    meeting_generation: Arc<AtomicU64>,
    meeting_call_generation: Arc<AtomicU64>,
    meeting_call_commands:
        Arc<std::sync::Mutex<Option<tokio::sync::mpsc::UnboundedSender<MeetingCallCommand>>>>,
    calendar_attendees_generation: Arc<AtomicU64>,
    calendar_search_generation: Arc<AtomicU64>,
    message_media_urls: Arc<tokio::sync::Mutex<BTreeMap<String, String>>>,
    message_media_pending: Arc<tokio::sync::Mutex<HashSet<String>>>,
    teams_media_token_cache: crate::startup_data::TeamsMediaTokenCache,
}

impl Default for AppBackendRust {
    fn default() -> Self {
        Self {
            auth: AuthService::new(),
            auth_state: AUTH_CHECKING,
            auth_error_code: 0,
            auth_url: QString::from(""),
            busy: false,
            startup_ready: false,
            startup_stage: 0,
            initialized: false,
            conversations_json: QString::from("[]"),
            chat_sections_json: QString::from("[]"),
            chat_sections_saving: false,
            chat_sections_issue: QString::from(""),
            chat_custom_avatars_json: QString::from("{}"),
            chat_avatar_members_json: QString::from("{}"),
            chat_sync_updates_json: QString::from("[]"),
            chat_profiles_json: QString::from("{}"),
            current_user_photo: QString::from(""),
            chat_presence_updates_json: QString::from("{}"),
            chat_user_profile_json: QString::from("{}"),
            chat_user_profile_issue: QString::from(""),
            selected_chat_id: QString::from(""),
            next_conversations_json: QString::from("[]"),
            messages_json: QString::from("[]"),
            message_media_json: QString::from("{}"),
            older_messages_json: QString::from("[]"),
            newer_messages_json: QString::from("[]"),
            chat_members_json: QString::from("[]"),
            chat_unread_states_json: QString::from("[]"),
            chat_unread_issue: QString::from(""),
            profile_json: QString::from("{}"),
            calendar_events_json: QString::from("[]"),
            calendar_today_key: QString::from(""),
            calendar_now: QString::from(""),
            calendar_attendees_json: QString::from("[]"),
            calendar_availability_json: QString::from("{}"),
            calendar_search_json: QString::from("[]"),
            calendar_categories_json: QString::from("[]"),
            calendar_activity_json: QString::from("{}"),
            calendar_issue: QString::from(""),
            calendar_busy: false,
            calendar_action_revision: 0,
            meeting_result_json: QString::from(""),
            meeting_request_id: QString::from(""),
            meeting_issue: QString::from(""),
            meeting_busy: false,
            meeting_call_state: QString::from("idle"),
            meeting_call_issue: QString::from(""),
            meeting_call_request_id: QString::from(""),
            meeting_call_roster_json: QString::from("{\"participants\":{}}"),
            meeting_call_network_json: QString::from(
                "{\"connectionState\":\"unknown\",\"rttMs\":null,\"packetLoss\":null,\"bitrateKbps\":null}",
            ),
            meeting_call_busy: false,
            meeting_call_screen_share_active: false,
            meeting_call_microphone_enabled: false,
            startup_error: QString::from(""),
            message_sending: false,
            message_issue: QString::from(""),
            message_send_result_json: QString::from(""),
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
            chat_sections_write: Arc::default(),
            current_user_id: Arc::new(tokio::sync::Mutex::new(None)),
            selection_generation: Arc::new(AtomicU64::new(0)),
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
            meeting_call_commands: Arc::new(std::sync::Mutex::new(None)),
            calendar_attendees_generation: Arc::new(AtomicU64::new(0)),
            calendar_search_generation: Arc::new(AtomicU64::new(0)),
            message_media_urls: Arc::new(tokio::sync::Mutex::new(BTreeMap::new())),
            message_media_pending: Arc::new(tokio::sync::Mutex::new(HashSet::new())),
            teams_media_token_cache: crate::startup_data::TeamsMediaTokenCache::default(),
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
) -> Result<crate::startup_data::StartupBootstrap, AuthError> {
    let bootstrap = startup_data
        .bootstrap_local()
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

async fn refresh_catalog_in_background(
    auth: AuthService,
    engine: MessageEngine<StartupData>,
    startup_data: StartupData,
    calendar_database: Option<Database>,
    qt_thread: qobject::AppBackendCxxQtThread,
    startup_generation: Arc<AtomicU64>,
    expected_generation: u64,
    calendar_generation: Arc<AtomicU64>,
    selected_chat_id_state: Arc<std::sync::RwLock<String>>,
    selection_generation: Arc<AtomicU64>,
    background_sync_abort: Arc<std::sync::Mutex<Option<tokio::task::AbortHandle>>>,
    realtime_stop: Arc<std::sync::Mutex<Option<tokio::sync::watch::Sender<bool>>>>,
) {
    // Warm the current calendar grid while the splash is still covering the
    // first account frame. The task publishes the local snapshot immediately,
    // then revalidates it against Graph and persists the refreshed range.
    let calendar_preload = calendar_database.map(|database| {
        let data = startup_data.clone();
        let qt = qt_thread.clone();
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
    if let Some(sections) = cached_sections.as_ref() {
        let payload = serde_json::to_string(sections).unwrap_or_else(|_| "[]".into());
        let generation = startup_generation.clone();
        let _ = qt_thread.queue(move |mut object| {
            if generation.load(Ordering::Acquire) == expected_generation {
                object
                    .as_mut()
                    .set_chat_sections_json(QString::from(payload));
            }
        });
    }
    let selected_chat_id = engine.last_selected_chat_id().await.ok().flatten();
    eprintln!(
        "[chat-selection] restored_last_selected={}",
        selected_chat_id.as_deref().unwrap_or_default(),
    );
    *selected_chat_id_state
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) =
        selected_chat_id.clone().unwrap_or_default();
    let (mut conversations, has_more, warning) =
        match with_startup_deadline(engine.refresh_chats(), STARTUP_CATALOG_DEADLINE).await {
            Ok(page) => (page.items, page.has_more, None),
            Err(error) => {
                let cached = engine.list_cached_chats().await.ok();
                let (items, more) = cached
                    .map(|page| (page.items, page.has_more))
                    .unwrap_or_default();
                (items, more, Some(error.ui_issue_json()))
            }
        };
    if let Some(selected_id) = selected_chat_id.as_deref()
        && !conversations.iter().any(|chat| chat.id == selected_id)
        && let Ok(Some(selected)) = engine.cached_chat(selected_id.to_owned()).await
        && !engine
            .chat_is_hidden(selected.id.clone())
            .await
            .unwrap_or(true)
        && (!crate::startup_data::is_meeting_conversation(&selected)
            || selected.is_active_meeting == Some(true))
    {
        conversations.push(selected);
    }
    let current_user_profile = engine.cached_current_user_profile().await.ok().flatten();
    let photo_account_id = engine.local_account_id().await.ok().flatten();
    let current_user_id = current_user_profile
        .as_ref()
        .map(|profile| profile.id.as_str())
        .or(photo_account_id.as_deref());
    let current_user_photo_id = current_user_id.map(|id| {
        id.trim()
            .strip_prefix("8:orgid:")
            .unwrap_or(id.trim())
            .to_ascii_lowercase()
    });
    let avatar_ids =
        crate::startup_data::chat_avatar_ids_with_current_user(&conversations, current_user_id);
    let cached_photos = engine
        .cached_profile_photos(avatar_ids.clone())
        .await
        .unwrap_or_default();
    let cached_presence = engine
        .cached_presence(avatar_ids.clone())
        .await
        .unwrap_or_default();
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
    let presence_json = crate::startup_data::presence_updates_json(&cached_presence);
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
    let current_photo_account_id = photo_account_id.clone();
    let engine_for_photo_refresh = engine.clone();
    let current_photo_engine = engine.clone();
    let current_photo_startup_data = startup_data.clone();
    let current_photo_thread = qt_thread.clone();
    let current_photo_generation = startup_generation.clone();
    let qt_thread_for_photo_refresh = qt_thread.clone();
    let startup_generation_for_photo_refresh = startup_generation.clone();
    let startup_generation_for_photo_task = startup_generation.clone();
    let section_thread = qt_thread.clone();
    let section_generation = startup_generation.clone();
    let section_engine = engine.clone();
    let section_startup_data = startup_data.clone();
    let section_base_conversations = conversations.clone();
    tokio::spawn(async move {
        let sections = match section_startup_data.chat_sections().await {
            Ok(sections) => sections,
            Err(error) => {
                eprintln!("[chat-sections] refresh failed code={}", error.code);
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
                    .set_chat_sections_json(QString::from(sections_json));
                object.as_mut().set_chat_sections_issue(QString::from(""));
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
        let publish_generation = section_generation.clone();
        let _ = section_thread.queue(move |mut object| {
            if publish_generation.load(Ordering::Acquire) == expected_generation {
                object
                    .as_mut()
                    .set_conversations_json(QString::from(rows_json));
                object
                    .as_mut()
                    .set_chat_profiles_json(QString::from(profiles_json));
                object
                    .as_mut()
                    .set_chat_custom_avatars_json(QString::from(custom_json));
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
                            .set_chat_profiles_json(QString::from(profiles_json));
                        object
                            .as_mut()
                            .set_chat_custom_avatars_json(QString::from(custom_json));
                    }
                });
            });
        }
    });
    let startup_generation_for_catalog = startup_generation.clone();
    let _ = qt_thread.queue(move |mut object| {
        if startup_generation_for_catalog.load(Ordering::Acquire) != expected_generation {
            return;
        }
        object
            .as_mut()
            .set_conversations_json(QString::from(conversations_json));
        object
            .as_mut()
            .set_chat_profiles_json(QString::from(profiles_json));
        object
            .as_mut()
            .set_current_user_photo(QString::from(cached_current_user_photo));
        object
            .as_mut()
            .set_chat_custom_avatars_json(QString::from(custom_avatars_json));
        object
            .as_mut()
            .set_chat_presence_updates_json(QString::from(presence_json));
        object.as_mut().set_has_more_chats(has_more);
        object
            .as_mut()
            .set_startup_error(QString::from(warning.unwrap_or_default()));
        object.as_mut().set_startup_stage(3);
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
        qt_thread.clone(),
        startup_generation.clone(),
        expected_generation,
        selected_chat_id_state.clone(),
        selection_generation.clone(),
    );
    *background_sync_abort
        .lock()
        .expect("background chat sync abort lock") = Some(background_task.abort_handle());

    let presence_auth = auth.clone();
    let realtime_connected = start_realtime_listener(
        auth,
        engine.clone(),
        qt_thread.clone(),
        startup_generation.clone(),
        expected_generation,
        selected_chat_id_state.clone(),
        selection_generation.clone(),
        avatar_ids.clone(),
        realtime_stop,
    )
    .await;
    if !realtime_connected {
        // Keep the cached chat UI available during an outage. The independent
        // listener keeps retrying in the background and will publish events
        // once the transport recovers.
        eprintln!("[teams-realtime] startup deadline elapsed; continuing with local chat cache");
    }

    if !avatar_ids.is_empty() {
        let presence_engine = engine.clone();
        let presence_qt = qt_thread.clone();
        let presence_generation = startup_generation.clone();
        let presence_ids = avatar_ids.clone();
        let current_presence_user_id = current_user_id.map(str::to_owned);
        tokio::spawn(async move {
            let mut snapshots = match crate::infrastructure::remote::teams_presence::lookup(
                &presence_auth,
                &presence_ids,
            )
            .await
            {
                Ok(snapshots) => snapshots,
                Err(error) => {
                    eprintln!("[teams-presence] snapshot failed: {error}");
                    Vec::new()
                }
            };
            if let Some(user_id) = current_presence_user_id.as_deref() {
                match crate::infrastructure::remote::teams_presence::current_user_presence(
                    &presence_auth,
                    user_id,
                )
                .await
                {
                    Ok(snapshot) => {
                        eprintln!(
                            "[teams-presence] current account snapshot known={}",
                            !matches!(
                                snapshot.availability.trim().to_ascii_lowercase().as_str(),
                                "" | "unknown" | "presenceunknown"
                            )
                        );
                        let normalized_id = user_id
                            .trim()
                            .strip_prefix("8:orgid:")
                            .unwrap_or(user_id.trim())
                            .to_ascii_lowercase();
                        snapshots.retain(|existing| {
                            !existing.user_id.eq_ignore_ascii_case(&normalized_id)
                        });
                        snapshots.push(snapshot);
                    }
                    Err(error) => {
                        eprintln!("[teams-presence] current account status failed: {error}")
                    }
                }
            }
            if snapshots.is_empty()
                || presence_generation.load(Ordering::Acquire) != expected_generation
            {
                return;
            }
            if let Err(error) = presence_engine.save_presence(snapshots.clone()).await {
                eprintln!("[teams-presence] cache write failed: {}", error.code);
                return;
            }
            let payload = crate::startup_data::presence_updates_json(&snapshots);
            let generation = presence_generation.clone();
            let _ = presence_qt.queue(move |mut object| {
                if generation.load(Ordering::Acquire) == expected_generation {
                    object
                        .as_mut()
                        .set_chat_presence_updates_json(QString::from(payload));
                }
            });
        });
    }

    if custom_avatar_ids.iter().any(|id| {
        !cached_custom_avatars.contains_key(&format!("chat-avatar:{}", id.to_ascii_lowercase()))
    }) {
        let data = startup_data.clone();
        let engine = engine.clone();
        let qt = qt_thread.clone();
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
                        .set_chat_custom_avatars_json(QString::from(payload));
                }
            });
        });
    }

    // Resolve and persist the first page's profile photos as part of startup
    // hydration. This keeps the account's own Qt database authoritative; the
    // splash must not depend on data copied from another app's database.
    if !photo_ids_to_hydrate.is_empty() {
        let photo_hydration = startup_data
            .chat_avatar_photos_for_account(photo_ids_to_hydrate, photo_account_id.clone());
        match tokio::time::timeout(std::time::Duration::from_secs(8), photo_hydration).await {
            Ok(Ok(fetched)) if !fetched.is_empty() => {
                let photo_count = fetched.values().filter(|photo| photo.is_some()).count();
                eprintln!(
                    "[chat-avatar] startup hydration resolved={} with_photos={photo_count}",
                    fetched.len()
                );
                if startup_generation_for_photo_task.load(Ordering::Acquire) == expected_generation
                {
                    if let Some(account_id) = photo_account_id {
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
        if startup_generation_for_photo_task.load(Ordering::Acquire) == expected_generation {
            let ids = crate::startup_data::chat_avatar_ids_with_current_user(
                &conversations_for_photo_refresh,
                current_user_profile_for_photo_refresh
                    .as_ref()
                    .map(|profile| profile.id.as_str()),
            );
            let photos = engine_for_photo_refresh
                .cached_profile_photos(ids)
                .await
                .unwrap_or_default();
            let profiles_json = crate::startup_data::chat_profiles_json_with_current_user(
                &conversations_for_photo_refresh,
                &photos,
                current_user_profile_for_photo_refresh.as_ref(),
            );
            let normalized_current_user_id = current_photo_user_id.as_deref().map(|id| {
                id.trim()
                    .strip_prefix("8:orgid:")
                    .unwrap_or(id)
                    .to_ascii_lowercase()
            });
            let current_photo_missing = normalized_current_user_id
                .as_ref()
                .and_then(|id| photos.get(id))
                .and_then(Option::as_ref)
                .is_none();
            let current_user_photo = normalized_current_user_id
                .as_ref()
                .and_then(|id| photos.get(id))
                .and_then(Option::as_deref)
                .unwrap_or_default()
                .to_owned();
            let _ = qt_thread_for_photo_refresh.queue(move |mut object| {
                if startup_generation_for_photo_refresh.load(Ordering::Acquire)
                    == expected_generation
                {
                    object
                        .as_mut()
                        .set_chat_profiles_json(QString::from(profiles_json));
                    object
                        .as_mut()
                        .set_current_user_photo(QString::from(current_user_photo));
                }
            });

            if current_photo_missing
                && let (Some(user_id), Some(account_id)) =
                    (current_photo_user_id, current_photo_account_id)
            {
                tokio::spawn(async move {
                    for delay_seconds in [2u64, 5, 15] {
                        tokio::time::sleep(std::time::Duration::from_secs(delay_seconds)).await;
                        if current_photo_generation.load(Ordering::Acquire) != expected_generation {
                            return;
                        }
                        let result = current_photo_startup_data
                            .chat_avatar_photos_for_account(
                                vec![user_id.clone()],
                                Some(user_id.clone()),
                            )
                            .await;
                        let Ok(fetched) = result else { continue };
                        if !fetched.values().any(Option::is_some) {
                            eprintln!("[chat-avatar] current user photo retry returned no image");
                            continue;
                        }
                        eprintln!("[chat-avatar] current user photo retry resolved an image");
                        if let Err(error) = current_photo_engine
                            .save_account_profile_photos(account_id.clone(), fetched)
                            .await
                        {
                            eprintln!(
                                "[chat-avatar] could not persist current user photo: {}",
                                error.message
                            );
                            return;
                        }
                        let ids = crate::startup_data::chat_avatar_ids_with_current_user(
                            &conversations_for_photo_refresh,
                            Some(&user_id),
                        );
                        let photos = current_photo_engine
                            .cached_profile_photos(ids)
                            .await
                            .unwrap_or_default();
                        let profiles_json =
                            crate::startup_data::chat_profiles_json_with_current_user(
                                &conversations_for_photo_refresh,
                                &photos,
                                current_user_profile_for_photo_refresh.as_ref(),
                            );
                        let current_user_photo = photos
                            .get(&user_id)
                            .and_then(Option::as_deref)
                            .unwrap_or_default()
                            .to_owned();
                        let generation = current_photo_generation.clone();
                        let _ = current_photo_thread.queue(move |mut object| {
                            if generation.load(Ordering::Acquire) == expected_generation {
                                object
                                    .as_mut()
                                    .set_chat_profiles_json(QString::from(profiles_json));
                                object
                                    .as_mut()
                                    .set_current_user_photo(QString::from(current_user_photo));
                            }
                        });
                        return;
                    }
                });
            }
        }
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

    // The first chat list frame is revealed after initial chat, avatar, and
    // calendar cache hydration have had a chance to publish their snapshots.
    let startup_generation_for_ready = startup_generation.clone();
    let _ = qt_thread.queue(move |mut object| {
        if startup_generation_for_ready.load(Ordering::Acquire) == expected_generation {
            object.as_mut().set_startup_ready(true);
        }
    });
}

async fn preload_startup_calendar(
    startup_data: &StartupData,
    database: &Database,
    qt_thread: &qobject::AppBackendCxxQtThread,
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
    let _ = qt_thread.queue(move |mut object| {
        if today_generation.load(Ordering::Acquire) == expected_generation
            && today_calendar_generation.load(Ordering::Acquire) == expected_calendar_generation
        {
            object
                .as_mut()
                .set_calendar_today_key(QString::from(today_key));
            object.as_mut().set_calendar_now(QString::from(now_wall));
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
        let _ = qt_thread.queue(move |mut object| {
            if cache_generation.load(Ordering::Acquire) == expected_generation
                && cache_calendar_generation.load(Ordering::Acquire) == expected_calendar_generation
            {
                object
                    .as_mut()
                    .set_calendar_events_json(QString::from(json));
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
    let _ = qt_thread.queue(move |mut object| {
        if publish_generation.load(Ordering::Acquire) == expected_generation
            && publish_calendar_generation.load(Ordering::Acquire) == expected_calendar_generation
        {
            object
                .as_mut()
                .set_calendar_events_json(QString::from(json));
            object.as_mut().set_calendar_issue(QString::from(""));
        }
    });
}

async fn start_realtime_listener(
    auth: AuthService,
    engine: MessageEngine<StartupData>,
    qt_thread: qobject::AppBackendCxxQtThread,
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
                            &qt_thread,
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
                                Ok(sync_result) => {
                                    let selected = selected_chat_at_event == conversation_id;
                                    let confirmed_incoming = sync_result.messages.as_ref().is_some_and(|page| {
                                        is_confirmed_incoming_message(&page.items, message_id.as_deref())
                                    });
                                    let currently_selected = selected_chat_id_state
                                        .read()
                                        .map(|value| value.as_str() == conversation_id)
                                        .unwrap_or(false);
                                    if kind == "new_message" && !currently_selected && confirmed_incoming {
                                        let _ = engine.mark_chat_unread_local(conversation_id.clone()).await;
                                    }
                                    let update_json = match sync_result.conversation.as_ref() {
                                        Some(chat)
                                            if !engine.chat_is_hidden(chat.id.clone()).await.unwrap_or(true)
                                                && (!crate::startup_data::is_meeting_conversation(chat) || chat.is_active_meeting == Some(true)) =>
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
                                    let _ = qt_thread.queue(move |mut object| {
                                        if generation.load(Ordering::Acquire) != expected_generation { return; }
                                        if let Some(json) = update_json {
                                            object.as_mut().set_chat_sync_updates_json(QString::from(json));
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
                                            object.as_mut().set_messages_json(QString::from(json));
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
                                &qt_thread,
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
                            let _ = qt_thread.queue(move |mut object| {
                                if generation.load(Ordering::Acquire) == expected_generation {
                                    object
                                        .as_mut()
                                        .set_chat_presence_updates_json(QString::from(payload));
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
                                &qt_thread,
                                &startup_generation,
                                expected_generation,
                                conversation_id.clone(),
                                names,
                            );
                            if active {
                                let typing_state = typing_state.clone();
                                let typing_thread = qt_thread.clone();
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
    qt_thread: &qobject::AppBackendCxxQtThread,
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
    let _ = qt_thread.queue(move |mut object| {
        if generation.load(Ordering::Acquire) == expected_generation {
            object
                .as_mut()
                .set_chat_sync_updates_json(QString::from(rows));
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
        .is_some_and(|message| !message.is_mine && message.delivery_state != "deleted")
}

fn realtime_message_requires_chat_sync(kind: &str) -> bool {
    matches!(
        kind,
        "new_message" | "message_update" | "thread_update" | "pins_changed"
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
    qt_thread: &qobject::AppBackendCxxQtThread,
) {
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
    if let Ok(page) = engine.list_cached_chats().await {
        let rows = conversations_json(&page.items);
        let generation = startup_generation.clone();
        let _ = qt_thread.queue(move |mut object| {
            if generation.load(Ordering::Acquire) == expected_generation {
                object.as_mut().set_conversations_json(QString::from(rows));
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
        let _ = qt_thread.queue(move |mut object| {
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
                object.as_mut().set_messages_json(QString::from(rows));
                object.as_mut().set_has_more_older_messages(has_more);
            }
        });
    }
    if let Some(error) = outcome.issue {
        eprintln!("[teams-realtime] loss recovery failed code={}", error.code);
    }
}

/// Mirrors the Tauri app-wide recovery worker. Trouter remains the preferred
/// event source once its transport is available; this bounded sweep reconciles
/// cached chats after startup and reconnects without tying lifecycle to QML.
fn start_background_chat_sync(
    engine: MessageEngine<StartupData>,
    qt_thread: qobject::AppBackendCxxQtThread,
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
                let _ = qt_thread.queue(move |mut object| {
                    if generation_for_updates.load(Ordering::Acquire) == expected_generation {
                        object
                            .as_mut()
                            .set_chat_sync_updates_json(QString::from(rows));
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
                    let _ = qt_thread.queue(move |mut object| {
                        let still_selected = selected_state
                            .read()
                            .is_ok_and(|selected| *selected == current_selected);
                        if still_selected
                            && selection_generation_for_update.load(Ordering::Acquire)
                                == selected_generation
                            && startup_generation_for_update.load(Ordering::Acquire)
                                == expected_generation
                        {
                            object.as_mut().set_messages_json(QString::from(rows));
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

impl qobject::AppBackend {
    pub fn create_client_message_id(self: Pin<&mut Self>) -> QString {
        QString::from(format!("local:{}", uuid::Uuid::new_v4()))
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

    pub fn complete_sign_in(mut self: Pin<&mut Self>, callback: QString) {
        backend_auth::complete_sign_in(self, callback);
    }

    pub fn cancel_sign_in(mut self: Pin<&mut Self>) {
        backend_auth::cancel_sign_in(self);
    }

    pub fn sign_out(mut self: Pin<&mut Self>) {
        backend_auth::sign_out(self);
    }

    pub fn select_chat(mut self: Pin<&mut Self>, chat_id: QString) {
        backend_chats::select_chat(self, chat_id);
    }

    pub fn sync_visible_chat(self: Pin<&mut Self>, chat_id: QString) {
        backend_chats::sync_visible_chat(self, chat_id);
    }

    pub fn load_message_image(
        self: Pin<&mut Self>,
        chat_id: QString,
        message_id: QString,
        source_kind: QString,
        source_value: QString,
    ) {
        backend_chats::load_message_image(self, chat_id, message_id, source_kind, source_value);
    }

    pub fn load_older_messages(
        mut self: Pin<&mut Self>,
        chat_id: QString,
        before_created_at: QString,
        before_id: QString,
    ) {
        backend_chats::load_older_messages(self, chat_id, before_created_at, before_id);
    }

    pub fn load_newer_messages(
        mut self: Pin<&mut Self>,
        chat_id: QString,
        after_created_at: QString,
        after_id: QString,
    ) {
        backend_chats::load_newer_messages(self, chat_id, after_created_at, after_id);
    }

    pub fn load_more_chats(mut self: Pin<&mut Self>) {
        backend_chats::load_more_chats(self);
    }

    pub fn change_chat_sections(mut self: Pin<&mut Self>, change_json: QString) {
        backend_chats::change_chat_sections(self, change_json);
    }

    pub fn load_chat_members(self: Pin<&mut Self>, chat_id: QString) {
        backend_chats::load_chat_members(self, chat_id);
    }

    pub fn load_chat_user_profile(self: Pin<&mut Self>, user_id: QString) {
        backend_chats::load_chat_user_profile(self, user_id);
    }

    pub fn load_chat_avatar_members(self: Pin<&mut Self>, chat_id: QString) {
        backend_chats::load_chat_avatar_members(self, chat_id);
    }

    pub fn load_chat_unread_states(mut self: Pin<&mut Self>, chat_ids_json: QString) {
        backend_chats::load_chat_unread_states(self, chat_ids_json);
    }

    pub fn send_message(
        mut self: Pin<&mut Self>,
        chat_id: QString,
        body: QString,
        mentions_json: QString,
        important: bool,
        client_message_id: QString,
    ) {
        backend_messages::send_message(self, chat_id, body, mentions_json, important, client_message_id);
    }

    pub fn send_image_message(
        mut self: Pin<&mut Self>,
        chat_id: QString,
        body: QString,
        image_file_url: QString,
        important: bool,
        client_message_id: QString,
    ) {
        backend_messages::send_image_message(self, chat_id, body, image_file_url, important, client_message_id);
    }

    pub fn send_file_message(
        mut self: Pin<&mut Self>,
        chat_id: QString,
        body: QString,
        file_url: QString,
        important: bool,
        client_message_id: QString,
    ) {
        backend_messages::send_file_message(self, chat_id, body, file_url, important, client_message_id);
    }

    pub fn load_calendar_range(
        mut self: Pin<&mut Self>,
        starts_at: QString,
        ends_at: QString,
        force_refresh: bool,
    ) {
        backend_calendar::load_calendar_range(self, starts_at, ends_at, force_refresh);
    }

    pub fn mutate_calendar(
        mut self: Pin<&mut Self>,
        action: QString,
        event_id: QString,
        payload_json: QString,
    ) {
        backend_calendar::mutate_calendar(self, action, event_id, payload_json);
    }

    pub fn save_calendar_file(mut self: Pin<&mut Self>, file_url: QString, contents: QString) {
        backend_calendar::save_calendar_file(self, file_url, contents);
    }

    pub fn load_calendar_attendees(mut self: Pin<&mut Self>, event_id: QString) {
        backend_calendar::load_calendar_attendees(self, event_id);
    }

    pub fn load_calendar_availability(
        mut self: Pin<&mut Self>,
        addresses_json: QString,
        starts_at: QString,
        ends_at: QString,
    ) {
        backend_calendar::load_calendar_availability(self, addresses_json, starts_at, ends_at);
    }

    pub fn search_calendar_cache(mut self: Pin<&mut Self>, query: QString) {
        backend_calendar::search_calendar_cache(self, query);
    }

    pub fn load_calendar_categories(mut self: Pin<&mut Self>) {
        backend_calendar::load_calendar_categories(self);
    }

    pub fn load_calendar_activity(
        mut self: Pin<&mut Self>,
        action: QString,
        join_url: QString,
        record_id: QString,
    ) {
        backend_calendar::load_calendar_activity(self, action, join_url, record_id);
    }

    pub fn create_instant_meeting(mut self: Pin<&mut Self>, title: QString, request_id: QString) {
        backend_calendar::create_instant_meeting(self, title, request_id);
    }

    pub fn join_meeting(
        mut self: Pin<&mut Self>,
        join_url: QString,
        meeting_data_json: QString,
        audio_mode: QString,
        camera_enabled: bool,
        microphone_enabled: bool,
        request_id: QString,
    ) {
        backend_calendar::join_meeting(
            self,
            join_url,
            meeting_data_json,
            audio_mode,
            camera_enabled,
            microphone_enabled,
            request_id,
        );
    }

    pub fn leave_meeting(mut self: Pin<&mut Self>) {
        backend_calendar::leave_meeting(self);
    }

    pub fn set_meeting_microphone_enabled(self: Pin<&mut Self>, enabled: bool) {
        backend_calendar::set_meeting_microphone_enabled(self, enabled);
    }
}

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
            avatar_members: vec![],
            has_custom_avatar: false,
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
