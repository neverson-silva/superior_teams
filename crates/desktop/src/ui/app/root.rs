//! GPUI application shell. This replaces `AppWindow.qml` and `Main.qml` and
//! connects the migrated views to the existing Rust application services.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    pin::Pin,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use chrono::{Datelike, Duration, Local, NaiveDate, NaiveTime, TimeZone, Utc};
use gpui::{
    Animation, AnimationExt, Bounds, Context, Entity, FocusHandle, IntoElement, KeyBinding,
    PathPromptOptions, Render, SharedString, Window, WindowAppearance, WindowBounds, WindowHandle,
    WindowOptions, div, point, prelude::*, px, rgb, size,
};
use serde_json::Value;
use tokio::sync::mpsc;

use crate::app_backend::backend_model::{AppBackend, BackendMutation, UiDispatcher};

use crate::ui::{
    activity::{ActivityFeedIntent, ActivityFeedView},
    auth::{AuthenticationIntent, AuthenticationWindow},
    calendar::{
        ActivityDialogAction, ActivityMode, CalendarActivityDialog, CalendarEvent,
        CalendarEventContextMenu, CalendarEventDetails, CalendarEventDialog, CalendarEventResponse,
        CalendarForwardDialog, CalendarForwardIntent, CalendarIntent, CalendarMenuAction,
        CalendarPage, CalendarViewKind, MeetingAttendance, MeetingRecord, MeetingTranscript,
        QuickMeetingAction, QuickMeetingDialog, ScheduleAttendeeSuggestion, ScheduleMeetingAction,
        ScheduleMeetingDialog, ScheduleMeetingDraft,
    },
    chat::{
        ChatAction, ChatAttachment, ChatAttachmentKind, ChatAvatarData, ChatAvatarMember,
        ChatConversationWindow, ChatConversationWindowIntent, ChatMemberViewModel, ChatMessage,
        ChatSectionViewModel, ChatView, ConversationViewModel, MessageAttachmentPreviewDialog,
        MessageAttachmentPreviewDialogIntent, UserProfileDialog, UserProfileDialogIntent,
    },
    i18n::{Locale, tr, tr_args},
    meeting::{
        AudioMode, CameraPreviewState, MediaDevice, MeetingLiveAction, MeetingParticipant,
        MeetingPrejoinAction, MeetingView, MeetingViewAction,
    },
    navigation::{
        AccountMenuIntent, AccountMenuPage, AccountMenuView, AppRailView, AppTopBarView,
        NavigationIntent, NavigationTarget, TopBarIntent,
    },
    search::{
        ChannelSearchResult, CommanderIntent, CommanderSuggestionResult, ConversationSearchResult,
        DirectoryPersonDialog, DirectoryPersonDialogIntent, EventSearchResult, GlobalCommanderView,
        GlobalSearchPageView, MessageSearchResult, PersonSearchResult, SearchCategory,
        SearchIntent, SearchResults, TeamSearchResult,
    },
    settings::{SettingsIntent, SettingsPageView},
    shared::{AboutDialog, ModalManager},
    teams::{
        TeamAction, TeamChannelFiles, TeamChannelTabs, TeamMemberIntent, TeamMembersDialog,
        TeamSettingsDialog, TeamSettingsIntent, TeamTagIntent, TeamTagPersonViewModel,
        TeamTagsDialog, TeamsView,
    },
    theme::{Theme, ThemeVariant},
    windowing::{
        ApplicationIntentKind, WindowChromePolicy, WindowModality, WindowResizeHandlesView,
        WindowRole, application_modal_input_shield,
    },
};

mod accounts;
mod backend_sync;
mod calendar_handlers;
mod chat;
mod chat_list_settings;
mod dispatch;
mod incoming_calls;
mod meeting;
mod meeting_feedback;
mod meeting_notification_toast;
mod modal;
mod notification_tests;
mod notifications;
mod preferences;
mod projection_calendar;
mod projection_chat;
mod projection_common;
mod projection_meeting;
mod render;
mod search;
mod settings;
mod windows;

struct AbortTokioTaskOnDrop(tokio::task::AbortHandle);

impl Drop for AbortTokioTaskOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub(super) async fn await_tokio_task<T>(
    task: tokio::task::JoinHandle<T>,
) -> Result<T, tokio::task::JoinError> {
    let _abort_on_drop = AbortTokioTaskOnDrop(task.abort_handle());
    task.await
}

#[cfg(debug_assertions)]
pub(crate) fn run_meeting_feedback_preview() {
    meeting_feedback::run_preview();
}

use crate::ui::native_tray::{NativeTray, TrayAction};
use meeting_feedback::MeetingFeedbackView;
use meeting_notification_toast::{MeetingToastData, MeetingToastView};
use preferences::*;
use projection_calendar::*;
use projection_chat::*;
use projection_common::*;
use projection_meeting::*;
use search::GlobalGraphSearchTarget;
use windows::WindowOpenKey;

gpui::actions!(
    superior_teams,
    [
        FocusGlobalSearch,
        FocusConversationSearch,
        StartNewChat,
        CloseMeetingFeedbackWindow
    ]
);

const AUTH_CHECKING: i32 = 0;
const AUTH_ANONYMOUS: i32 = 1;
const AUTHENTICATED: i32 = 2;
const AUTH_ERROR: i32 = 3;

#[derive(Clone)]
enum AppIntent {
    InstanceActivated,
    Navigation(NavigationIntent),
    TopBar(TopBarIntent),
    Tray(TrayAction),
    AccountMenu(AccountMenuIntent),
    Chat(ChatAction),
    ActivityFeed(ActivityFeedIntent),
    UserProfileDialog(UserProfileDialogIntent),
    DetachedChat {
        chat_id: String,
        intent: DetachedChatWindowEvent,
    },
    Team(TeamAction),
    SharedChatListWidthChanged(f32),
    TeamMember(TeamMemberIntent),
    TeamSettings(TeamSettingsIntent),
    TeamTag(TeamTagIntent),
    Calendar(CalendarIntent),
    MeetingToastAction {
        notification_id: String,
        action: MeetingToastAction,
    },
    IncomingCall {
        call_id: String,
        generation: u64,
        action: crate::domain::incoming_call::IncomingCallAction,
    },
    IncomingCallTestAction {
        id: String,
    },
    MeetingFeedback(MeetingFeedbackAction),
    Meeting(MeetingViewAction),
    Authentication(AuthenticationIntent),
    Search(SearchIntent),
    Commander(CommanderIntent),
    DirectoryPerson(DirectoryPersonDialogIntent),
    Settings(SettingsIntent),
    EventDialog(CalendarEventResponse),
    CalendarMenu(CalendarMenuAction),
    ActivityDialog(ActivityDialogAction),
    ScheduleDialog(ScheduleMeetingAction),
    QuickMeeting(QuickMeetingAction),
    CalendarForward(CalendarForwardIntent),
    MessageAttachmentPreviewDialog(MessageAttachmentPreviewDialogIntent),
}

#[derive(Clone, Copy)]
enum MeetingToastAction {
    Join,
    Message,
    Dismiss,
}

#[derive(Clone, Copy)]
enum MeetingFeedbackAction {
    Dismiss,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WindowScreen {
    Authentication,
    Main,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PendingMeetingAction {
    Prejoin,
    JoinAfterCreate {
        attempt: crate::application::meeting_join::JoinAttemptId,
    },
    ShareLink,
}

#[derive(Clone)]
struct PendingCalendarDelete {
    event_id: String,
    title: String,
    cancel_comment: Option<String>,
}

/// Application root. All network and persistence operations remain in the Rust
/// backend; UI components emit typed intents into this shell.
pub struct AppRoot {
    backend: AppBackend,
    intent_sender: mpsc::UnboundedSender<AppIntent>,
    _instance_ipc: Option<crate::infrastructure::local::instance_ipc::InstanceIpcGuard>,
    native_tray: Option<NativeTray>,
    account_profiles: Vec<crate::domain::account::AccountProfileRecord>,
    last_window_title: String,
    last_synced_account_registry_key: String,
    accounts_settings_feedback: String,
    accounts_settings_feedback_is_error: bool,
    general_settings: crate::domain::general_settings::GeneralSettings,
    appearance_settings: crate::domain::appearance_settings::AppearanceSettings,
    device_settings: crate::domain::device_settings::DeviceSettings,
    account_emoji_skin_tones: HashMap<String, crate::domain::appearance_settings::EmojiSkinTone>,
    locale: Locale,
    locale_preference: String,
    theme: Theme,
    theme_transition_generation: u64,
    system_appearance: WindowAppearance,
    appearance_subscription: Option<gpui::Subscription>,
    window_bounds_subscription: Option<gpui::Subscription>,
    window_display_subscription: Option<gpui::Subscription>,
    main_window_display_id: Option<gpui::DisplayId>,
    chat_activation_subscription: Option<gpui::Subscription>,
    window_visibility_subscription: Option<gpui::Subscription>,
    conversation_search_subscription: Option<gpui::Subscription>,
    composer_media_search_tasks: HashMap<crate::domain::rich_media::RichMediaKind, gpui::Task<()>>,
    main_window_active: bool,
    main_window_presented: bool,
    start_hidden: bool,
    initial_main_window_bounds: Option<WindowBounds>,
    #[cfg(target_os = "linux")]
    native_chrome_blur: bool,
    last_auth_state: i32,
    reauth_required: bool,
    reauth_in_progress: bool,
    teams_connectivity_banner_visible: bool,
    teams_reconnect_in_progress: bool,
    last_incoming_call_json: Arc<str>,
    notifications: notifications::AppNotifications,
    notification_tests: notification_tests::NotificationTests,
    active_incoming_call: Option<crate::domain::incoming_call::IncomingCallSnapshot>,
    incoming_notification: Option<
        WindowHandle<crate::ui::meeting::incoming_call_notification::IncomingCallNotificationView>,
    >,
    incoming_notification_id: Option<String>,
    dismissed_incoming_id: Option<String>,
    incoming_native_fallback_id: Option<String>,
    incoming_ringtone:
        Option<crate::infrastructure::local::incoming_call_ringtone::IncomingRingtone>,
    last_live_meetings_json: Arc<str>,
    active_live_meetings: Vec<crate::application::live_meeting_monitor::LiveMeetingInfo>,
    seen_live_meeting_notice_threads: HashSet<String>,
    last_other_device_call_json: Arc<str>,
    active_other_device_call: Option<crate::application::other_device_call::OtherDeviceCall>,
    last_calendar_reminder_json: Arc<str>,
    active_meeting_toast: Option<MeetingToastData>,
    last_calendar_invalidation_revision: u64,
    last_typing_revision: u64,
    last_activity_feed_revision: u64,
    last_rail_unread_counts: (usize, usize),
    focus_handle: FocusHandle,
    show_chat_previews: bool,
    show_muted_chats: bool,
    show_meeting_chats: bool,
    chat_list_settings_revision: Arc<AtomicU64>,
    chat_list_settings_write: Arc<tokio::sync::Mutex<()>>,
    #[cfg(target_os = "linux")]
    use_native_titlebar: bool,
    page: NavigationTarget,
    screen: WindowScreen,
    search_results_visible: bool,
    account_profile_open: bool,
    account_work_location: Option<String>,
    account_action_page: Option<crate::ui::navigation::AccountMenuPage>,
    service_info_message: Option<String>,
    pending_calendar_delete: Option<PendingCalendarDelete>,
    pending_calendar_search_event_id: String,
    pending_calendar_context_date: Option<NaiveDate>,
    meeting_audio_test_generation: Arc<AtomicU64>,
    settings_devices_generation: u64,
    settings_test_call_active: bool,
    settings_test_call_bot_connected: bool,
    settings_test_call_microphone: String,
    settings_test_call_speaker: String,
    call_report_started_at: Option<chrono::DateTime<Utc>>,
    call_report_started_clock: Option<std::time::Instant>,
    call_report_timeline: Vec<crate::application::call_report::CallReportEvent>,
    call_report_network_samples: Vec<crate::application::call_report::CallReportNetworkSample>,
    call_report_last_state: Option<String>,
    call_report_last_network: Option<String>,
    call_report_offer_created: bool,
    call_report_answer_received: bool,
    call_report_audio_negotiated: bool,
    call_report_video_negotiated: bool,
    call_report_camera_used: bool,
    call_report_screen_sharing_used: bool,
    call_report_microphone_capture_observed: bool,
    call_report_remote_audio_received: bool,
    meeting_camera_enabled: bool,
    meeting_microphone_enabled: bool,
    meeting_call_was_connected: bool,
    meeting_end_sound_played: bool,
    meeting_leave_window_closed_optimistically: bool,
    service_notice: Option<String>,
    last_auth_url: Arc<str>,
    last_calendar_events: Arc<str>,
    last_call_history_json: Arc<str>,
    last_call_history_issue: Arc<str>,
    last_call_history_busy: bool,
    last_calls_agenda_json: Arc<str>,
    last_calendar_attendees: Arc<str>,
    last_meeting_prejoin_roster: Arc<str>,
    last_calendar_activity: Arc<str>,
    last_calendar_availability: Arc<str>,
    last_calendar_categories_json: Arc<str>,
    last_calendar_working_hours_json: Arc<str>,
    calendar_working_hours_loaded: bool,
    last_calendar_issue: Arc<str>,
    last_calendar_revision: i32,
    last_calendar_view: CalendarViewKind,
    last_calendar_date: NaiveDate,
    last_profile_json: Arc<str>,
    last_account_presence_json: Arc<str>,
    last_account_action_issue: Arc<str>,
    last_account_action_busy: bool,
    last_account_action_revision: i32,
    last_chat_auth_state: i32,
    last_conversations_json: Arc<str>,
    last_hidden_chat_ids: Arc<HashSet<String>>,
    last_sections_json: Arc<str>,
    last_team_catalog_json: Arc<str>,
    last_organizations_json: Arc<str>,
    team_catalog_session: Option<(u64, i32)>,
    team_catalog_projection_session: Option<(u64, i32)>,
    last_team_catalog_status: Option<(bool, Arc<str>)>,
    last_channel_post_threads_json: Arc<str>,
    last_channel_issue: Arc<str>,
    last_channel_busy: bool,
    last_channel_action_result_json: Arc<str>,
    last_channel_files_json: Arc<str>,
    last_channel_files_request_id: Arc<str>,
    last_channel_files_issue: Arc<str>,
    last_channel_files_busy: bool,
    last_channel_tabs_json: Arc<str>,
    last_channel_tabs_request_id: Arc<str>,
    last_channel_tabs_issue: Arc<str>,
    last_channel_tabs_busy: bool,
    last_projected_counts: (usize, usize),
    last_chrome_synced: Option<(Theme, Locale, NavigationTarget)>,
    last_search_query: String,
    message_search_tasks: search::MessageSearchTasks,
    commander_suggestions_cache: Option<search::CommanderSuggestionsCache>,
    last_calendar_search_json: Arc<str>,
    projected_sections: Vec<ChatSectionViewModel>,
    last_chat_sync_updates_json: Arc<str>,
    last_next_conversations_json: Arc<str>,
    last_chat_unread_states_json: Arc<str>,
    last_messages_json: Arc<str>,
    last_message_media_json: Arc<str>,
    last_messages_selected_chat_id: String,
    last_older_messages_json: Arc<str>,
    last_newer_messages_json: Arc<str>,
    last_message_issue: Arc<str>,
    last_message_issue_locale: Option<Locale>,
    last_message_send_result_json: Arc<str>,
    last_chat_sections_issue: Arc<str>,
    active_chat_profile_id: String,
    authenticated_account_id: String,
    last_chat_profile_json: Arc<str>,
    last_chat_profile_issue: Arc<str>,
    last_profile_hover_details_json: Arc<str>,
    pending_members_chat_id: String,
    last_meeting_result_json: Arc<str>,
    last_meeting_issue: Arc<str>,
    last_meeting_video_frame_id: Option<usize>,
    last_meeting_participant_video_frame_ids: HashMap<String, usize>,
    last_meeting_camera_preview_image_id: Option<usize>,
    last_meeting_live_key: Option<(
        Arc<str>,
        Arc<str>,
        Arc<str>,
        Arc<str>,
        Arc<str>,
        bool,
        (bool, bool),
        bool,
        bool,
        Arc<str>,
        String,
        bool,
    )>,
    last_meeting_reactions_json: Arc<str>,
    last_prejoin_camera_key: Option<(Arc<str>, Arc<str>)>,
    last_auth_ui_key: Option<(i32, bool, Arc<str>, Arc<str>, Arc<str>, Arc<str>, bool)>,
    auth_completion_feedback: Option<gpui::Task<()>>,
    last_calendar_sync_key: Option<(NaiveDate, Arc<str>, Arc<str>, bool)>,
    last_top_bar_key: Option<(Theme, Locale, String, String, String, i32, String)>,
    last_account_menu_presence: String,
    last_chat_meta_key: Option<(
        (i32, String, bool, bool, bool, bool, bool),
        (bool, Arc<str>, bool, Arc<str>, bool, bool),
    )>,
    last_message_page_revisions: (u64, u64),
    prejoin_devices_generation: u64,
    pending_meeting_action: Option<PendingMeetingAction>,
    pending_meeting_join: Option<String>,
    meeting_join_controller: crate::application::meeting_join::JoinController,
    meeting_camera_lease: Option<crate::infrastructure::local::camera_capture_hub::CameraLease>,
    meeting_join_url: String,
    meeting_data_json: String,
    rail: Entity<AppRailView>,
    top_bar: Entity<AppTopBarView>,
    account_menu: Entity<AccountMenuView>,
    chat: Entity<ChatView>,
    activity_feed: Entity<ActivityFeedView>,
    profile_dialog: Entity<UserProfileDialog>,
    modal_manager: ModalManager,
    about_dialog: Entity<AboutDialog>,
    message_attachment_preview_dialog: Entity<MessageAttachmentPreviewDialog>,
    teams: Entity<TeamsView>,
    team_members_dialog: Entity<TeamMembersDialog>,
    team_settings_dialog: Entity<TeamSettingsDialog>,
    team_tags_dialog: Entity<TeamTagsDialog>,
    calendar: Entity<CalendarPage>,
    calendar_event_dialog: Entity<CalendarEventDialog>,
    calendar_context_menu: Entity<CalendarEventContextMenu>,
    calendar_activity_dialog: Entity<CalendarActivityDialog>,
    calendar_forward_dialog: Entity<CalendarForwardDialog>,
    schedule_dialog: Entity<ScheduleMeetingDialog>,
    quick_meeting_dialog: Entity<QuickMeetingDialog>,
    meeting: Entity<MeetingView>,
    auth: Entity<AuthenticationWindow>,
    search: Entity<GlobalSearchPageView>,
    commander: Entity<GlobalCommanderView>,
    directory_person_dialog: Entity<DirectoryPersonDialog>,
    settings: Entity<SettingsPageView>,
    resize_handles: Entity<WindowResizeHandlesView>,
    #[cfg(target_os = "linux")]
    linux_window_frame: crate::ui::windowing::LinuxWindowFrame,
    window_open_requests: HashMap<WindowOpenKey, Rc<()>>,
    #[cfg(any(
        target_os = "windows",
        target_os = "linux",
        all(target_os = "macos", feature = "dev-profiling")
    ))]
    desktop_notification_windows:
        HashMap<String, gpui::WindowHandle<crate::ui::notifications::DesktopNotificationView>>,
    main_window: Option<WindowHandle<AppRoot>>,
    authentication_window_bounds: Option<Bounds<gpui::Pixels>>,
    meeting_prejoin_window: Option<WindowHandle<MeetingView>>,
    live_meeting_window: Option<WindowHandle<MeetingView>>,
    meeting_toast_window: Option<WindowHandle<MeetingToastView>>,
    meeting_feedback_window: Option<WindowHandle<MeetingFeedbackView>>,
    authentication_window: Option<WindowHandle<AuthenticationWindow>>,
    detached_chat_windows: HashMap<String, DetachedChatWindow>,
    detached_chat_session: Option<(u64, i32)>,
    pending_detached_chat_person: Option<(String, u64)>,
    chat_profile_cache: ChatProfileCache,
    chat_catalog: ChatCatalog,
    last_startup_avatar_images: Option<Arc<Vec<(String, Arc<gpui::RenderImage>)>>>,
    first_complete_chat_list_generation: Option<u64>,
}

struct DetachedChatWindow {
    handle: WindowHandle<ChatConversationWindow>,
    _on_close: gpui::Subscription,
}

#[derive(Clone)]
struct DetachedChatWindowEvent {
    window_id: gpui::WindowId,
    intent: ChatConversationWindowIntent,
}

struct AppRootGlobal {
    _root: Entity<AppRoot>,
}

impl gpui::Global for AppRootGlobal {}

struct BackendSnapshot {
    startup_generation: u64,
    auth_state: i32,
    auth_error_code: i32,
    auth_url: Arc<str>,
    auth_user_code: Arc<str>,
    auth_verification_uri: Arc<str>,
    reauth_required: bool,
    reauth_in_progress: bool,
    teams_connectivity_banner_visible: bool,
    teams_reconnect_in_progress: bool,
    busy: bool,
    startup_ready: bool,
    chat_catalog_initial_sync_complete: bool,
    startup_error: Arc<str>,
    startup_avatar_images: Arc<Vec<(String, Arc<gpui::RenderImage>)>>,
    conversations_json: Arc<str>,
    team_catalog_json: Arc<str>,
    organizations_json: Arc<str>,
    team_catalog_busy: bool,
    team_catalog_issue: Arc<str>,
    channel_post_threads_json: Arc<str>,
    channel_busy: bool,
    channel_issue: Arc<str>,
    channel_action_result_json: Arc<str>,
    channel_files_json: Arc<str>,
    channel_files_request_id: Arc<str>,
    channel_files_busy: bool,
    channel_files_issue: Arc<str>,
    channel_tabs_json: Arc<str>,
    channel_tabs_request_id: Arc<str>,
    channel_tabs_team_id: Arc<str>,
    channel_tabs_channel_id: Arc<str>,
    channel_tabs_busy: bool,
    channel_tabs_issue: Arc<str>,
    hidden_chat_ids: Arc<HashSet<String>>,
    next_conversations_json: Arc<str>,
    chat_sync_updates_json: Arc<str>,
    chat_unread_states_json: Arc<str>,
    sections_json: Arc<str>,
    messages_json: Arc<str>,
    message_media_json: Arc<str>,
    older_messages_json: Arc<str>,
    newer_messages_json: Arc<str>,
    message_issue: Arc<str>,
    message_send_result_json: Arc<str>,
    selected_chat_id: String,
    has_more_chats: bool,
    loading_more_chats: bool,
    has_more_older_messages: bool,
    loading_older_messages: bool,
    has_more_newer_messages: bool,
    loading_newer_messages: bool,
    message_page_revisions: (u64, u64),
    profile_json: Arc<str>,
    account_presence_json: Arc<str>,
    account_action_issue: Arc<str>,
    account_action_busy: bool,
    account_action_revision: i32,
    chat_user_profile_json: Arc<str>,
    chat_user_profile_issue: Arc<str>,
    profile_hover_details_json: Arc<str>,
    chat_members_json: Arc<str>,
    chat_sections_saving: bool,
    chat_sections_issue: Arc<str>,
    calendar_events_json: Arc<str>,
    call_history_json: Arc<str>,
    call_history_issue: Arc<str>,
    call_history_busy: bool,
    calendar_attendees_json: Arc<str>,
    meeting_prejoin_roster_json: Arc<str>,
    calendar_activity_json: Arc<str>,
    calendar_availability_json: Arc<str>,
    calendar_today_key: Arc<str>,
    calendar_now: Arc<str>,
    calendar_issue: Arc<str>,
    calendar_busy: bool,
    calendar_categories_json: Arc<str>,
    calendar_working_hours_json: Arc<str>,
    calendar_search_json: Arc<str>,
    calendar_revision: i32,
    meeting_call_state: Arc<str>,
    meeting_call_request_id: String,
    meeting_call_issue: Arc<str>,
    meeting_call_roster_json: Arc<str>,
    meeting_call_reactions_json: Arc<str>,
    meeting_call_network_json: Arc<str>,
    meeting_call_media_status_json: Arc<str>,
    meeting_call_busy: bool,
    meeting_screen_share_active: bool,
    meeting_microphone_enabled: bool,
    meeting_camera_enabled: bool,
    meeting_camera_requested: bool,
    meeting_video_frame: Option<Arc<gpui::RenderImage>>,
    meeting_participant_video_frames: HashMap<String, Arc<gpui::RenderImage>>,
    meeting_camera_preview_state: Arc<str>,
    meeting_camera_preview_issue: Arc<str>,
    meeting_camera_preview_image: Option<Arc<gpui::RenderImage>>,
    meeting_result_json: Arc<str>,
    meeting_issue: Arc<str>,
    meeting_request_id: String,
    meeting_generation: u64,
    meeting_busy: bool,
    incoming_call_json: Arc<str>,
    live_meetings_json: Arc<str>,
    other_device_call_json: Arc<str>,
    calendar_reminder_json: Arc<str>,
    calendar_invalidation_revision: u64,
    typing_snapshot: Arc<crate::application::typing_manager::TypingStateSnapshot>,
    typing_revision: u64,
    chat_unread_count: usize,
    activity_unread_count: usize,
    activity_feed_revision: u64,
}

fn meeting_preview_pixels(width: u32, height: u32) -> Option<usize> {
    usize::try_from(width)
        .ok()?
        .checked_mul(usize::try_from(height).ok()?)
}

pub(crate) fn meeting_video_to_render_image(
    frame: Arc<crate::application::meeting_call::MeetingVideoFrame>,
) -> Option<Arc<gpui::RenderImage>> {
    match Arc::try_unwrap(frame) {
        Ok(owned) => media_video_preview_to_render_image(owned.preview),
        Err(shared) => media_video_preview_ref_to_render_image(&shared.preview),
    }
}

fn media_video_preview_ref_to_render_image(
    frame: &crate::domain::media::VideoPreviewFrameData,
) -> Option<Arc<gpui::RenderImage>> {
    let bgra =
        crate::infrastructure::local::media_devices::video_preview_frame_data_to_bgra(frame)?;
    #[cfg(feature = "dev-profiling")]
    crate::dev_profiling::video_snapshot_bgra(
        "before-upload",
        "meeting",
        frame.width,
        frame.height,
        &bgra,
    );
    let buffer = image::RgbaImage::from_raw(frame.width, frame.height, bgra)?;
    video_preview_to_render_image(buffer)
}

/// Wraps preview pixels in the image type used by GPUI's renderer.
pub(crate) fn video_preview_to_render_image(
    frame: image::RgbaImage,
) -> Option<Arc<gpui::RenderImage>> {
    let pixels = meeting_preview_pixels(frame.width(), frame.height())?;
    if pixels == 0 || frame.as_raw().len() != pixels.checked_mul(4)? {
        return None;
    }
    Some(Arc::new(gpui::RenderImage::new(vec![image::Frame::new(
        frame,
    )])))
}

pub(crate) fn media_video_preview_to_render_image(
    frame: crate::domain::media::VideoPreviewFrameData,
) -> Option<Arc<gpui::RenderImage>> {
    media_video_preview_ref_to_render_image(&frame)
}

#[derive(Clone, Default, serde::Deserialize, serde::Serialize)]
pub(super) struct AppPreferences {
    locale: Option<String>,
    theme: Option<String>,
    show_chat_previews: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    general_settings: Option<crate::domain::general_settings::GeneralSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    appearance_settings: Option<crate::domain::appearance_settings::AppearanceSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    device_settings: Option<crate::domain::device_settings::DeviceSettings>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    account_emoji_skin_tones: HashMap<String, crate::domain::appearance_settings::EmojiSkinTone>,
    #[serde(default)]
    notifications: crate::application::notifications::NotificationPreferences,
    show_muted_chats: Option<bool>,
    show_meeting_chats: Option<bool>,
    #[serde(default)]
    hidden_team_ids: Vec<String>,
    #[cfg(target_os = "linux")]
    use_native_titlebar: Option<bool>,
    chat_list_width: Option<f32>,
    calendar_view: Option<String>,
    #[serde(default)]
    reaction_recent_emojis: Vec<String>,
    meeting_camera_enabled: Option<bool>,
    meeting_microphone_enabled: Option<bool>,
    window_geometry_saved: Option<bool>,
    window_x: Option<i32>,
    window_y: Option<i32>,
    window_width: Option<i32>,
    window_height: Option<i32>,
    window_maximized: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    macos_screen_permission_requested: Option<bool>,
}

impl AppRoot {
    pub(super) fn application_modal_role(&self) -> Option<WindowRole> {
        if self.authentication_window.is_some()
            || self.is_opening_window(WindowRole::Authentication)
        {
            Some(WindowRole::Authentication)
        } else if WindowRole::MeetingFeedback.relationship().modality
            == WindowModality::ApplicationModal
            && (self.meeting_feedback_window.is_some()
                || self.is_opening_window(WindowRole::MeetingFeedback))
        {
            Some(WindowRole::MeetingFeedback)
        } else {
            None
        }
    }

    fn allows_application_intent(&self, intent: &AppIntent) -> bool {
        let Some(modal_role) = self.application_modal_role() else {
            return true;
        };
        let intent_kind = match intent {
            AppIntent::Authentication(_) => ApplicationIntentKind::Authentication,
            AppIntent::MeetingFeedback(_) => ApplicationIntentKind::MeetingFeedback,
            _ => ApplicationIntentKind::Other,
        };
        modal_role.allows_application_intent(intent_kind)
    }

    fn new(
        backend: AppBackend,
        intent_sender: mpsc::UnboundedSender<AppIntent>,
        preferences: AppPreferences,
        initial_main_window_bounds: WindowBounds,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut general_settings = preferences.general_settings.clone().unwrap_or_else(|| {
            let mut settings = crate::domain::general_settings::GeneralSettings::default();
            if let Some(locale) = preferences.locale.as_deref() {
                settings.application_language =
                    crate::domain::general_settings::ApplicationLanguage::from_code(locale);
            }
            settings
        });
        general_settings = general_settings.migrate();
        let locale_preference = general_settings.application_language.code().to_owned();
        let locale = locale_from_code(&locale_preference);
        let ipc_sender = intent_sender.clone();
        let _instance_ipc = match crate::infrastructure::local::instance_ipc::bind_instance_listener(
            crate::infrastructure::local::instance_profile(),
            crate::infrastructure::local::instance_tenant(),
            move || {
                let _ = ipc_sender.send(AppIntent::InstanceActivated);
            },
        ) {
            Ok(crate::infrastructure::local::instance_ipc::InstanceBindOutcome::Bound(guard)) => {
                Some(guard)
            }
            Ok(crate::infrastructure::local::instance_ipc::InstanceBindOutcome::AlreadyRunning) => {
                None
            }
            Err(error) => {
                eprintln!("[accounts] could not bind single-instance IPC listener: {error}");
                None
            }
        };
        let initial_account_profiles =
            crate::infrastructure::local::account_registry::local_account_manager().list_profiles(
                crate::infrastructure::local::instance_profile(),
                crate::infrastructure::local::instance_account_kind(),
            );
        let native_tray = if general_settings.show_menu_bar_extension {
            let tray_sender = intent_sender.clone();
            NativeTray::install(locale, move |action| {
                let _ = tray_sender.send(AppIntent::Tray(action));
            })
            .map_err(|error| {
                eprintln!("[tray] {error}");
                error
            })
            .ok()
        } else {
            None
        };
        if general_settings.show_menu_bar_extension && native_tray.is_none() {
            general_settings.show_menu_bar_extension = false;
            general_settings.start_in_background = false;
            let _ = save_general_settings(&general_settings, locale);
        }
        let appearance_settings = preferences
            .appearance_settings
            .clone()
            .unwrap_or_else(|| {
                let mut settings =
                    crate::domain::appearance_settings::AppearanceSettings::default();
                settings.theme =
                    crate::domain::appearance_settings::ThemePreference::from_legacy_code(
                        preferences.theme.as_deref(),
                    );
                settings
            })
            .migrate();
        let device_settings = preferences
            .device_settings
            .clone()
            .unwrap_or_default()
            .migrate_legacy_mirror_default();
        if let Err(error) = settings::apply_device_media_effects(&backend, &device_settings) {
            eprintln!("[settings] could not apply saved media effects: {error}");
        }
        let account_emoji_skin_tones = preferences.account_emoji_skin_tones.clone();
        let initial_theme_variant = match appearance_settings.theme {
            crate::domain::appearance_settings::ThemePreference::System => ThemeVariant::System,
            crate::domain::appearance_settings::ThemePreference::Light => ThemeVariant::Light,
            crate::domain::appearance_settings::ThemePreference::Dark => ThemeVariant::Dark,
            crate::domain::appearance_settings::ThemePreference::Classic => ThemeVariant::Classic,
            crate::domain::appearance_settings::ThemePreference::HighContrast => {
                ThemeVariant::HighContrast
            }
        };
        let theme = Theme::from_variant(initial_theme_variant);
        let show_chat_previews = preferences.show_chat_previews.unwrap_or(true);
        let show_muted_chats = preferences.show_muted_chats.unwrap_or(true);
        let show_meeting_chats = preferences.show_meeting_chats.unwrap_or(true);
        let hidden_team_ids = preferences
            .hidden_team_ids
            .iter()
            .cloned()
            .collect::<HashSet<_>>();
        #[cfg(target_os = "linux")]
        let use_native_titlebar = preferences.use_native_titlebar.unwrap_or(false);
        let meeting_camera_enabled = preferences.meeting_camera_enabled.unwrap_or(false);
        let meeting_microphone_enabled = preferences.meeting_microphone_enabled.unwrap_or(false);
        let start_hidden = std::env::args_os().any(|argument| argument == "--background");
        let chat_list_width = preferences.chat_list_width.unwrap_or(353.0);
        let initial_calendar_view =
            calendar_view_from_choice(preferences.calendar_view.as_deref().unwrap_or("Semana"));

        let rail_sender = intent_sender.clone();
        let rail = cx.new(|_| {
            AppRailView::new(theme, locale, NavigationTarget::Chat)
                .with_appearance_preferences(
                    appearance_settings.app_rail_show_labels,
                    appearance_settings.app_rail_auto_collapse,
                )
                .with_intent_handler(move |intent| {
                    let _ = rail_sender.send(AppIntent::Navigation(intent));
                })
        });
        let commander_trigger_focus = cx.focus_handle().tab_stop(true);
        let top_sender = intent_sender.clone();
        let top_bar = cx.new(|cx| {
            AppTopBarView::new(cx, theme, locale, commander_trigger_focus.clone())
                .with_intent_handler(move |intent| {
                    let _ = top_sender.send(AppIntent::TopBar(intent));
                })
        });
        let account_sender = intent_sender.clone();
        let account_menu = cx.new(|cx| {
            AccountMenuView::new(cx, theme, locale).with_intent_handler(move |intent| {
                let _ = account_sender.send(AppIntent::AccountMenu(intent));
            })
        });
        account_menu.update(cx, |view, cx| {
            view.set_chat_list_section_visibility(show_muted_chats, show_meeting_chats, cx);
        });
        let chat_sender = intent_sender.clone();
        let chat_hidden_team_ids = hidden_team_ids.clone();
        let chat = cx.new(|cx| {
            let mut view = ChatView::with_action_handler(theme, locale, move |action| {
                let _ = chat_sender.send(AppIntent::Chat(action));
            })
            .with_emoji_skin_tone(appearance_settings.emoji_skin_tone);
            // Recents are loaded from the account-bound local database after
            // authentication; the older global preference list can leak across accounts.
            view.set_recent_reactions(Vec::new(), cx);
            view.set_chat_list_width(chat_list_width, cx);
            view.set_chat_list_section_visibility(show_muted_chats, show_meeting_chats, cx);
            view.set_hidden_team_ids(chat_hidden_team_ids, cx);
            view
        });
        let activity_sender = intent_sender.clone();
        let activity_feed = cx.new(|_| {
            ActivityFeedView::with_action_handler(theme, locale, move |intent| {
                let _ = activity_sender.send(AppIntent::ActivityFeed(intent));
            })
        });
        let profile_sender = intent_sender.clone();
        let profile_dialog = cx.new(|_| {
            let mut dialog = UserProfileDialog::new(theme, locale);
            dialog.set_intent_handler(move |intent| {
                let _ = profile_sender.send(AppIntent::UserProfileDialog(intent));
            });
            dialog
        });
        let about_dialog = cx.new(|_| AboutDialog::new(theme, locale));
        let preview_sender = intent_sender.clone();
        let message_attachment_preview_dialog = cx.new(|_| {
            let mut dialog = MessageAttachmentPreviewDialog::new(theme, locale);
            dialog.set_intent_handler(move |intent| {
                let _ = preview_sender.send(AppIntent::MessageAttachmentPreviewDialog(intent));
            });
            dialog
        });
        let team_sender = intent_sender.clone();
        let team_files_sender = intent_sender.clone();
        let team_files_view = cx.new(|_| {
            let mut view = TeamChannelFiles::new(theme, locale, "Devs Sem Líderes", "Geral");
            view.set_action_handler(move |action| {
                let _ = team_files_sender.send(AppIntent::Team(action));
            });
            view
        });
        let team_tabs_sender = intent_sender.clone();
        let team_tabs_view = cx.new(|_| {
            let mut view = TeamChannelTabs::new(theme, locale, "", "");
            view.set_action_handler(move |action| {
                let _ = team_tabs_sender.send(AppIntent::Team(action));
            });
            view
        });
        let team_width_sender = intent_sender.clone();
        let teams = cx.new(|cx| {
            let mut view = TeamsView::with_action_handler(theme, locale, move |action| {
                let _ = team_sender.send(AppIntent::Team(action));
            })
            .with_channel_views(team_files_view, team_tabs_view);
            view.set_sidebar_width(chat_list_width, cx);
            view.set_sidebar_width_handler(move |width| {
                let _ = team_width_sender.send(AppIntent::SharedChatListWidthChanged(width));
            });
            view
        });
        let team_members_sender = intent_sender.clone();
        let team_members_dialog = cx.new(|_| {
            let mut dialog = TeamMembersDialog::new(theme, locale, "Devs Sem Líderes");
            dialog.set_action_handler(move |intent| {
                let _ = team_members_sender.send(AppIntent::TeamMember(intent));
            });
            dialog
        });
        let team_settings_sender = intent_sender.clone();
        let team_settings_dialog = cx.new(|_| {
            let mut dialog = TeamSettingsDialog::new(theme, locale, "Devs Sem Líderes");
            dialog.set_action_handler(move |intent| {
                let _ = team_settings_sender.send(AppIntent::TeamSettings(intent));
            });
            dialog
        });
        let team_tags_sender = intent_sender.clone();
        let team_tags_dialog = cx.new(|_| {
            let mut dialog = TeamTagsDialog::new(theme, locale, "Devs Sem Líderes");
            dialog.set_action_handler(move |intent| {
                let _ = team_tags_sender.send(AppIntent::TeamTag(intent));
            });
            dialog
        });
        let calendar_sender = intent_sender.clone();
        let calendar = cx.new(|_| {
            let mut page = CalendarPage::with_action_handler(theme, locale, move |intent| {
                let _ = calendar_sender.send(AppIntent::Calendar(intent));
            });
            page.view = initial_calendar_view;
            page
        });
        let event_dialog_sender = intent_sender.clone();
        let calendar_event_dialog = cx.new(|cx| {
            CalendarEventDialog::with_action_handler(theme, locale, cx, move |action| {
                let _ = event_dialog_sender.send(AppIntent::EventDialog(action));
            })
        });
        let menu_sender = intent_sender.clone();
        let calendar_context_menu = cx.new(|_| {
            CalendarEventContextMenu::with_action_handler(theme, locale, move |action| {
                let _ = menu_sender.send(AppIntent::CalendarMenu(action));
            })
        });
        let activity_sender = intent_sender.clone();
        let calendar_activity_dialog = cx.new(|_| {
            CalendarActivityDialog::with_action_handler(theme, locale, move |action| {
                let _ = activity_sender.send(AppIntent::ActivityDialog(action));
            })
        });
        let forward_sender = intent_sender.clone();
        let calendar_forward_dialog = cx.new(|cx| {
            CalendarForwardDialog::with_action_handler(theme, locale, cx, move |action| {
                let _ = forward_sender.send(AppIntent::CalendarForward(action));
            })
        });
        let schedule_sender = intent_sender.clone();
        let schedule_dialog = cx.new(|cx| {
            ScheduleMeetingDialog::with_action_handler(theme, locale, cx, move |action| {
                let _ = schedule_sender.send(AppIntent::ScheduleDialog(action));
            })
        });
        let quick_sender = intent_sender.clone();
        let quick_meeting_dialog = cx.new(|cx| {
            QuickMeetingDialog::with_action_handler(theme, locale, cx, move |action| {
                let _ = quick_sender.send(AppIntent::QuickMeeting(action));
            })
        });
        let meeting_sender = intent_sender.clone();
        let initial_meeting_theme = settings::resolve_window_theme(
            appearance_settings.theme,
            WindowAppearance::Dark,
            appearance_settings.always_dark_meetings,
            crate::domain::appearance_settings::WindowThemeOverride::Meeting,
        );
        let meeting = cx.new(|cx| {
            let mut view = MeetingView::with_action_handler(
                initial_meeting_theme,
                locale,
                cx,
                move |action| {
                    let _ = meeting_sender.send(AppIntent::Meeting(action));
                },
            );
            view.set_theme_locale(initial_meeting_theme, locale, cx);
            view.set_emoji_skin_tone(appearance_settings.emoji_skin_tone, cx);
            view
        });
        let caption_language = device_settings.live_captions_language.clone();
        let caption_size = device_settings.live_captions_size.clone();
        let caption_position = device_settings.live_captions_position.clone();
        meeting.update(cx, |view, cx| {
            view.set_prejoin_preferences(
                cx,
                meeting_camera_enabled,
                meeting_microphone_enabled,
                AudioMode::Computer,
                "none",
            );
            view.set_live_caption_preferences(
                cx,
                &caption_language,
                &caption_size,
                &caption_position,
            );
        });
        let auth_sender = intent_sender.clone();
        let auth = cx.new(|cx| {
            AuthenticationWindow::new(theme, locale, cx).with_intent_handler(move |intent| {
                let _ = auth_sender.send(AppIntent::Authentication(intent));
            })
        });
        let search_sender = intent_sender.clone();
        let search = cx.new(|cx| {
            GlobalSearchPageView::new(cx, theme, locale).with_intent_handler(move |intent| {
                let _ = search_sender.send(AppIntent::Search(intent));
            })
        });
        let commander_sender = intent_sender.clone();
        let commander = cx.new(|cx| {
            GlobalCommanderView::new(cx, theme, locale, commander_trigger_focus.clone())
                .with_intent_handler(move |intent| {
                    let _ = commander_sender.send(AppIntent::Commander(intent));
                })
        });
        let directory_person_sender = intent_sender.clone();
        let directory_person_dialog = cx.new(|_| {
            DirectoryPersonDialog::with_intent_handler(theme, locale, move |intent| {
                let _ = directory_person_sender.send(AppIntent::DirectoryPerson(intent));
            })
        });
        let settings_sender = intent_sender.clone();
        let settings = cx.new(|_| {
            let mut view = SettingsPageView::new(
                theme,
                locale,
                general_settings.clone(),
                appearance_settings.clone(),
            )
            .with_intent_handler(move |intent| {
                let _ = settings_sender.send(AppIntent::Settings(intent));
            })
            .with_device_settings(device_settings.clone());
            view.notifications = preferences.notifications;
            #[cfg(target_os = "linux")]
            let view = view.with_native_titlebar(use_native_titlebar);
            view
        });
        let resize_handles = cx.new(|_| {
            WindowResizeHandlesView::new(WindowChromePolicy::current().needs_resize_handles)
        });

        let today = Local::now().date_naive();
        Self {
            backend,
            intent_sender,
            _instance_ipc,
            native_tray,
            account_profiles: initial_account_profiles,
            last_window_title: "Superior Teams".to_owned(),
            last_synced_account_registry_key: String::new(),
            accounts_settings_feedback: String::new(),
            accounts_settings_feedback_is_error: false,
            general_settings,
            appearance_settings,
            device_settings,
            account_emoji_skin_tones,
            locale,
            locale_preference,
            theme,
            theme_transition_generation: 0,
            system_appearance: WindowAppearance::Dark,
            appearance_subscription: None,
            window_bounds_subscription: None,
            window_display_subscription: None,
            main_window_display_id: None,
            chat_activation_subscription: None,
            window_visibility_subscription: None,
            conversation_search_subscription: None,
            composer_media_search_tasks: HashMap::new(),
            main_window_active: false,
            main_window_presented: false,
            start_hidden,
            initial_main_window_bounds: Some(initial_main_window_bounds),
            #[cfg(target_os = "linux")]
            native_chrome_blur: false,
            last_auth_state: AUTH_CHECKING,
            reauth_required: false,
            reauth_in_progress: false,
            teams_connectivity_banner_visible: false,
            teams_reconnect_in_progress: false,
            last_incoming_call_json: crate::app_backend::shared_empty_str(),
            notifications: notifications::AppNotifications::new(preferences.notifications, cx),
            active_incoming_call: None,
            notification_tests: notification_tests::NotificationTests::default(),
            incoming_notification: None,
            incoming_notification_id: None,
            dismissed_incoming_id: None,
            incoming_native_fallback_id: None,
            incoming_ringtone: None,
            last_live_meetings_json: crate::app_backend::shared_empty_array_json(),
            active_live_meetings: Vec::new(),
            seen_live_meeting_notice_threads: HashSet::new(),
            last_other_device_call_json: crate::app_backend::shared_empty_str(),
            active_other_device_call: None,
            last_calendar_reminder_json: crate::app_backend::shared_empty_str(),
            active_meeting_toast: None,
            last_calendar_invalidation_revision: 0,
            last_typing_revision: 0,
            last_activity_feed_revision: 0,
            last_rail_unread_counts: (0, 0),
            focus_handle: cx.focus_handle(),
            show_chat_previews,
            show_muted_chats,
            show_meeting_chats,
            chat_list_settings_revision: Arc::new(AtomicU64::new(0)),
            chat_list_settings_write: Arc::new(tokio::sync::Mutex::new(())),
            #[cfg(target_os = "linux")]
            use_native_titlebar,
            page: NavigationTarget::Chat,
            screen: WindowScreen::Authentication,
            search_results_visible: false,
            account_profile_open: false,
            account_work_location: None,
            account_action_page: None,
            service_info_message: None,
            pending_calendar_delete: None,
            pending_calendar_search_event_id: String::new(),
            pending_calendar_context_date: None,
            meeting_audio_test_generation: Arc::new(AtomicU64::new(0)),
            settings_devices_generation: 0,
            settings_test_call_active: false,
            settings_test_call_bot_connected: false,
            settings_test_call_microphone: String::new(),
            settings_test_call_speaker: String::new(),
            call_report_started_at: None,
            call_report_started_clock: None,
            call_report_timeline: Vec::new(),
            call_report_network_samples: Vec::new(),
            call_report_last_state: None,
            call_report_last_network: None,
            call_report_offer_created: false,
            call_report_answer_received: false,
            call_report_audio_negotiated: false,
            call_report_video_negotiated: false,
            call_report_camera_used: false,
            call_report_screen_sharing_used: false,
            call_report_microphone_capture_observed: false,
            call_report_remote_audio_received: false,
            meeting_camera_enabled,
            meeting_microphone_enabled,
            meeting_call_was_connected: false,
            meeting_end_sound_played: false,
            meeting_leave_window_closed_optimistically: false,
            service_notice: None,
            last_auth_url: crate::app_backend::shared_empty_str(),
            last_calendar_events: crate::app_backend::shared_empty_str(),
            last_call_history_json: crate::app_backend::shared_empty_array_json(),
            last_call_history_issue: crate::app_backend::shared_empty_str(),
            last_call_history_busy: false,
            last_calls_agenda_json: crate::app_backend::shared_empty_str(),
            last_calendar_attendees: crate::app_backend::shared_empty_str(),
            last_meeting_prejoin_roster: crate::app_backend::shared_empty_str(),
            last_calendar_activity: crate::app_backend::shared_empty_str(),
            last_calendar_availability: crate::app_backend::shared_empty_str(),
            last_calendar_categories_json: crate::app_backend::shared_empty_str(),
            last_calendar_working_hours_json: crate::app_backend::shared_empty_object_json(),
            calendar_working_hours_loaded: false,
            last_calendar_issue: crate::app_backend::shared_empty_str(),
            last_calendar_revision: -1,
            last_calendar_view: initial_calendar_view,
            last_calendar_date: today,
            last_profile_json: crate::app_backend::shared_empty_str(),
            last_account_presence_json: crate::app_backend::shared_empty_str(),
            last_account_action_issue: crate::app_backend::shared_empty_str(),
            last_account_action_busy: false,
            last_account_action_revision: 0,
            last_chat_auth_state: -1,
            last_conversations_json: crate::app_backend::shared_empty_str(),
            last_hidden_chat_ids: Arc::default(),
            last_sections_json: crate::app_backend::shared_empty_str(),
            last_team_catalog_json: crate::app_backend::shared_empty_str(),
            last_organizations_json: crate::app_backend::shared_empty_str(),
            team_catalog_session: None,
            team_catalog_projection_session: None,
            last_team_catalog_status: None,
            last_channel_post_threads_json: crate::app_backend::shared_empty_str(),
            last_channel_issue: crate::app_backend::shared_empty_str(),
            last_channel_busy: false,
            last_channel_action_result_json: crate::app_backend::shared_empty_str(),
            last_channel_files_json: Arc::from("null"),
            last_channel_files_request_id: crate::app_backend::shared_empty_str(),
            last_channel_files_issue: crate::app_backend::shared_empty_str(),
            last_channel_files_busy: false,
            last_channel_tabs_json: crate::app_backend::shared_empty_str(),
            last_channel_tabs_request_id: crate::app_backend::shared_empty_str(),
            last_channel_tabs_issue: crate::app_backend::shared_empty_str(),
            last_channel_tabs_busy: false,
            last_projected_counts: (0, 0),
            last_chrome_synced: None,
            last_search_query: String::new(),
            message_search_tasks: search::MessageSearchTasks::default(),
            commander_suggestions_cache: None,
            last_calendar_search_json: crate::app_backend::shared_empty_str(),
            projected_sections: Vec::new(),
            last_chat_sync_updates_json: crate::app_backend::shared_empty_str(),
            last_next_conversations_json: crate::app_backend::shared_empty_str(),
            last_chat_unread_states_json: crate::app_backend::shared_empty_str(),
            last_messages_json: crate::app_backend::shared_empty_str(),
            last_message_media_json: crate::app_backend::shared_empty_str(),
            last_messages_selected_chat_id: String::new(),
            last_older_messages_json: crate::app_backend::shared_empty_str(),
            last_newer_messages_json: crate::app_backend::shared_empty_str(),
            last_message_issue: crate::app_backend::shared_empty_str(),
            last_message_issue_locale: None,
            last_message_send_result_json: crate::app_backend::shared_empty_str(),
            last_chat_sections_issue: crate::app_backend::shared_empty_str(),
            active_chat_profile_id: String::new(),
            authenticated_account_id: String::new(),
            last_chat_profile_json: crate::app_backend::shared_empty_str(),
            last_chat_profile_issue: crate::app_backend::shared_empty_str(),
            last_profile_hover_details_json: crate::app_backend::shared_empty_str(),
            pending_members_chat_id: String::new(),
            last_meeting_result_json: crate::app_backend::shared_empty_str(),
            last_meeting_issue: crate::app_backend::shared_empty_str(),
            last_meeting_video_frame_id: None,
            last_meeting_participant_video_frame_ids: HashMap::new(),
            last_meeting_camera_preview_image_id: None,
            last_meeting_live_key: None,
            last_meeting_reactions_json: crate::app_backend::shared_empty_array_json(),
            last_prejoin_camera_key: None,
            last_auth_ui_key: None,
            auth_completion_feedback: None,
            last_calendar_sync_key: None,
            last_top_bar_key: None,
            last_account_menu_presence: String::new(),
            last_chat_meta_key: None,
            last_message_page_revisions: (0, 0),
            prejoin_devices_generation: 0,
            pending_meeting_action: None,
            pending_meeting_join: None,
            meeting_join_controller: crate::application::meeting_join::JoinController::default(),
            meeting_camera_lease: None,
            meeting_join_url: String::new(),
            meeting_data_json: String::new(),
            rail,
            top_bar,
            account_menu,
            chat,
            activity_feed,
            profile_dialog,
            modal_manager: ModalManager::default(),
            about_dialog,
            message_attachment_preview_dialog,
            teams,
            team_members_dialog,
            team_settings_dialog,
            team_tags_dialog,
            calendar,
            calendar_event_dialog,
            calendar_context_menu,
            calendar_activity_dialog,
            calendar_forward_dialog,
            schedule_dialog,
            quick_meeting_dialog,
            meeting,
            auth,
            search,
            commander,
            directory_person_dialog,
            settings,
            resize_handles,
            #[cfg(target_os = "linux")]
            linux_window_frame: crate::ui::windowing::LinuxWindowFrame::default(),
            main_window: None,
            window_open_requests: HashMap::new(),
            #[cfg(any(
                target_os = "windows",
                target_os = "linux",
                all(target_os = "macos", feature = "dev-profiling")
            ))]
            desktop_notification_windows: HashMap::new(),
            authentication_window_bounds: None,
            meeting_prejoin_window: None,
            live_meeting_window: None,
            meeting_toast_window: None,
            meeting_feedback_window: None,
            authentication_window: None,
            detached_chat_windows: HashMap::new(),
            detached_chat_session: None,
            pending_detached_chat_person: None,
            chat_profile_cache: ChatProfileCache::default(),
            chat_catalog: ChatCatalog::default(),
            last_startup_avatar_images: None,
            first_complete_chat_list_generation: None,
        }
    }

    fn start(
        &mut self,
        backend_updates: mpsc::UnboundedReceiver<BackendMutation>,
        intents: mpsc::UnboundedReceiver<AppIntent>,
        cx: &mut Context<Self>,
    ) {
        Pin::new(&mut self.backend).initialize();
        #[cfg(target_os = "windows")]
        {
            let mut appearance_changes =
                crate::infrastructure::platform::windows_appearance::watch_system_appearance();
            let weak_root = cx.weak_entity();
            cx.spawn(async move |_, cx: &mut gpui::AsyncApp| {
                while let Some(appearance) = appearance_changes.recv().await {
                    let window_appearance = match appearance {
                        crate::domain::appearance_settings::SystemAppearance::Light => {
                            WindowAppearance::Light
                        }
                        crate::domain::appearance_settings::SystemAppearance::Dark
                        | crate::domain::appearance_settings::SystemAppearance::Unavailable => {
                            WindowAppearance::Dark
                        }
                    };
                    let _ = weak_root.update(cx, |root, cx| {
                        root.apply_system_appearance(window_appearance, cx);
                    });
                }
            })
            .detach();
        }
        // Mount the application shell before session restoration and local
        // hydration finish. At this point the backend contains no account
        // data, and `busy` makes ChatView render its loading skeleton.
        self.screen = WindowScreen::Main;
        if !self.start_hidden {
            self.open_main_window(cx);
        }
        self.sync_backend(cx);
        self.refresh_prejoin_devices(cx);
        let backend_root = cx.weak_entity();
        cx.spawn(
            async move |root: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                let mut updates = backend_updates;
                while let Some(update) = updates.recv().await {
                    // Coalesce rajadas (presença/digitação/mídia): o GPUI
                    // renderiza no máximo um frame por passagem, então aplicar
                    // todas as mutações pendentes antes de um único sync evita
                    // N projeções completas para o mesmo frame. A ordem é
                    // preservada e o sync enxerga sempre o estado mais novo.
                    let mut pending = vec![update];
                    while pending.len() < 64 {
                        match updates.try_recv() {
                            Ok(update) => pending.push(update),
                            Err(_) => break,
                        }
                    }
                    if root
                        .update(&mut *cx, move |root, cx| {
                            crate::startup_trace::event(
                                "backend_mutation_batch",
                                crate::startup_trace::generation(),
                                "gpui",
                                &format!("count={}", pending.len()),
                            );
                            for update in pending {
                                update(&mut root.backend);
                            }
                            if root.sync_backend_and_report_root_dirty(cx) {
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            },
        )
        .detach();
        cx.spawn(
            async move |_: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                let mut intents = intents;
                while let Some(intent) = intents.recv().await {
                    let _ = backend_root.update(&mut *cx, |root, cx| {
                        let previous_modal = root.application_modal_role();
                        if root.allows_application_intent(&intent) {
                            root.handle_intent(intent, cx);
                        }
                        if previous_modal != root.application_modal_role() {
                            cx.notify();
                        }
                    });
                }
            },
        )
        .detach();
    }
}

pub fn open_app_window(cx: &mut gpui::App) {
    open_app_window_with_preferences(cx, load_preferences());
}

pub(super) fn load_startup_preferences() -> AppPreferences {
    load_preferences()
}

pub(super) fn theme_for_startup_preferences(
    preferences: &AppPreferences,
    appearance: WindowAppearance,
) -> Theme {
    let settings = startup_appearance_settings(preferences);
    let variant = match settings.theme {
        crate::domain::appearance_settings::ThemePreference::System => ThemeVariant::System,
        crate::domain::appearance_settings::ThemePreference::Light => ThemeVariant::Light,
        crate::domain::appearance_settings::ThemePreference::Dark => ThemeVariant::Dark,
        crate::domain::appearance_settings::ThemePreference::Classic => ThemeVariant::Classic,
        crate::domain::appearance_settings::ThemePreference::HighContrast => {
            ThemeVariant::HighContrast
        }
    };
    Theme::from_variant_for_appearance(variant, appearance)
}

fn startup_appearance_settings(
    preferences: &AppPreferences,
) -> crate::domain::appearance_settings::AppearanceSettings {
    preferences
        .appearance_settings
        .clone()
        .unwrap_or_else(|| {
            let mut settings = crate::domain::appearance_settings::AppearanceSettings::default();
            settings.theme = crate::domain::appearance_settings::ThemePreference::from_legacy_code(
                preferences.theme.as_deref(),
            );
            settings
        })
        .migrate()
}

#[cfg(target_os = "macos")]
pub(super) fn native_appearance_for_startup_preferences(
    preferences: &AppPreferences,
) -> Option<WindowAppearance> {
    settings::native_application_appearance(startup_appearance_settings(preferences).theme)
}

pub(super) fn open_app_window_with_preferences(cx: &mut gpui::App, preferences: AppPreferences) {
    let (backend_sender, backend_updates) = mpsc::unbounded_channel::<BackendMutation>();
    let (intent_sender, intents) = mpsc::unbounded_channel::<AppIntent>();
    let dispatcher = UiDispatcher::new(backend_sender);
    cx.bind_keys([
        KeyBinding::new("ctrl-e", FocusGlobalSearch, None),
        KeyBinding::new("cmd-e", FocusGlobalSearch, None),
        KeyBinding::new("ctrl-f", FocusConversationSearch, None),
        KeyBinding::new("cmd-f", FocusConversationSearch, None),
        KeyBinding::new("ctrl-n", StartNewChat, None),
        KeyBinding::new("cmd-n", StartNewChat, None),
        KeyBinding::new("cmd-w", CloseMeetingFeedbackWindow, None),
        KeyBinding::new("ctrl-w", CloseMeetingFeedbackWindow, None),
    ]);
    let initial_main_window_bounds = main_window_bounds(&preferences, cx);
    let root = cx.new(|cx| {
        AppRoot::new(
            AppBackend::new(dispatcher),
            intent_sender,
            preferences,
            initial_main_window_bounds,
            cx,
        )
    });
    #[cfg(target_os = "linux")]
    {
        // Login can replace the last window asynchronously during startup.
        cx.set_quit_mode(gpui::QuitMode::Explicit);
        let weak = root.downgrade();
        cx.on_window_closed(move |cx, _| {
            if cx.windows().is_empty()
                && weak
                    .upgrade()
                    .is_none_or(|root| root.read(cx).window_open_requests.is_empty())
            {
                cx.quit();
            }
        })
        .detach();
    }
    cx.set_global(AppRootGlobal {
        _root: root.clone(),
    });
    root.update(cx, move |root, cx| {
        cx.on_app_quit(|root, cx| {
            root.shutdown_desktop_notifications(cx);
            let backend = Pin::new(&mut root.backend).rust_mut();
            backend.startup_generation.fetch_add(1, Ordering::AcqRel);
            backend.calendar_generation.fetch_add(1, Ordering::AcqRel);
            if let Some(abort) = backend
                .visible_chat_sync_abort
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
            {
                abort.abort();
            }
            if let Some(abort) = backend
                .background_chat_sync_abort
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
            {
                abort.abort();
            }
            if let Some(stop) = backend
                .realtime_stop
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
            {
                let _ = stop.send(true);
            }
            let pending = backend.pending_chat_selection_save.take();
            let database_slot = Arc::clone(&backend.database);
            let engine_slot = Arc::clone(&backend.message_engine);
            let runtime = crate::app_backend::runtime_handle().clone();
            let blocking_runtime = runtime.clone();
            let shutdown = runtime.spawn(async move {
                if let Some(pending) = pending {
                    let _ = pending.await;
                }
                let engine = engine_slot.lock().await.take();
                let database = database_slot.lock().await.take();
                if let Err(error) = blocking_runtime
                    .spawn_blocking(move || drop((engine, database)))
                    .await
                {
                    eprintln!("[local-store] shutdown task failed: {error}");
                }
            });
            async move {
                // GPUI gives quit handlers a short deadline. Dropping this
                // JoinHandle detaches the Tokio task, so the last RocksDB
                // handles are still released on the blocking pool instead of
                // joining the writer on GPUI's UI thread.
                let _ = shutdown.await;
            }
        })
        .detach();
        root.start(backend_updates, intents, cx);
        #[cfg(target_os = "macos")]
        {
            let root = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = root.update(cx, |root, cx| root.request_startup_permissions(cx));
            });
        }
    });
}
