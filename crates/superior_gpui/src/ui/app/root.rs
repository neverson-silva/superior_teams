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
    PathPromptOptions, Render, SharedString, TitlebarOptions, Window, WindowAppearance,
    WindowBackgroundAppearance, WindowBounds, WindowDecorations, WindowHandle, WindowOptions, div,
    point, prelude::*, px, rgb, size,
};
use serde_json::Value;
use tokio::sync::mpsc;

use crate::app_backend::backend_model::{AppBackend, BackendMutation, UiDispatcher};

use crate::ui::{
    auth::{AuthenticationIntent, AuthenticationWindow, LoginBrowserWindow},
    calendar::{
        ActivityDialogAction, ActivityMode, CalendarActivityDialog, CalendarEvent,
        CalendarEventContextMenu, CalendarEventDetails, CalendarEventDialog, CalendarEventResponse,
        CalendarForwardDialog, CalendarForwardIntent, CalendarIntent, CalendarMenuAction,
        CalendarPage, CalendarViewKind, MeetingAttendance, MeetingRecord, MeetingTranscript,
        QuickMeetingAction, QuickMeetingDialog, ScheduleMeetingAction, ScheduleMeetingDialog,
        ScheduleMeetingDraft,
    },
    chat::{
        ChatAction, ChatAttachment, ChatAttachmentKind, ChatAvatarData, ChatAvatarMember,
        ChatConversationWindow, ChatConversationWindowIntent, ChatMemberViewModel, ChatMessage,
        ChatSectionViewModel, ChatView, ConversationViewModel, MessageAttachmentPreviewDialog,
        MessageAttachmentPreviewDialogIntent, UserProfileDialog, UserProfileDialogIntent,
    },
    i18n::{Locale, tr},
    meeting::{
        AudioMode, CameraPreviewState, MediaDevice, MeetingLiveAction, MeetingParticipant,
        MeetingPrejoinAction, MeetingView, MeetingViewAction,
    },
    navigation::{
        AccountMenuIntent, AccountMenuPage, AccountMenuView, AppRailView, AppTopBarView,
        NavigationIntent, NavigationTarget, TopBarIntent,
    },
    search::{
        ChannelSearchResult, ConversationSearchResult, DirectoryPersonDialog,
        DirectoryPersonDialogIntent, EventSearchResult, FileSearchResult, GlobalSearchPageView,
        MessageSearchResult, PersonSearchResult, SearchCategory, SearchFlyoutIntent,
        SearchFlyoutView, SearchIntent, SearchResults, TeamSearchResult,
    },
    settings::{SettingsIntent, SettingsPageView},
    shared::AboutDialog,
    startup::{StartupIntent, StartupSplashView},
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

mod backend_sync;
mod calendar_handlers;
mod chat;
mod dispatch;
mod meeting;
mod preferences;
mod projection_calendar;
mod projection_chat;
mod projection_common;
mod projection_meeting;
mod projection_search;
mod render;
mod search;
mod settings;
mod windows;

use preferences::*;
use projection_calendar::*;
use projection_chat::*;
use projection_common::*;
use projection_meeting::*;
use projection_search::*;
use windows::WindowOpenKey;

gpui::actions!(superior_teams, [FocusGlobalSearch, FocusConversationSearch]);

const AUTH_CHECKING: i32 = 0;
const AUTH_ANONYMOUS: i32 = 1;
const AUTHENTICATED: i32 = 2;
const AUTH_ERROR: i32 = 3;

#[derive(Clone)]
enum AppIntent {
    Navigation(NavigationIntent),
    TopBar(TopBarIntent),
    AccountMenu(AccountMenuIntent),
    Chat(ChatAction),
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
    Meeting(MeetingViewAction),
    Authentication(AuthenticationIntent),
    Search(SearchIntent),
    SearchFlyout(SearchFlyoutIntent),
    DirectoryPerson(DirectoryPersonDialogIntent),
    Settings(SettingsIntent),
    Startup(StartupIntent),
    EventDialog(CalendarEventResponse),
    CalendarMenu(CalendarMenuAction),
    ActivityDialog(ActivityDialogAction),
    ScheduleDialog(ScheduleMeetingAction),
    QuickMeeting(QuickMeetingAction),
    CalendarForward(CalendarForwardIntent),
    MessageAttachmentPreviewDialog(MessageAttachmentPreviewDialogIntent),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WindowScreen {
    Splash,
    Authentication,
    Main,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PendingMeetingAction {
    Prejoin,
    JoinAfterCreate {
        camera_enabled: bool,
        microphone_enabled: bool,
        audio_mode: AudioMode,
    },
    ShareLink,
}

#[derive(Clone)]
struct PendingCalendarDelete {
    event_id: String,
    title: String,
}

/// Application root. All network and persistence operations remain in the Rust
/// backend; UI components emit typed intents into this shell.
pub struct AppRoot {
    backend: AppBackend,
    intent_sender: mpsc::UnboundedSender<AppIntent>,
    locale: Locale,
    locale_preference: String,
    theme_variant: ThemeVariant,
    theme: Theme,
    theme_transition_generation: u64,
    system_appearance: WindowAppearance,
    appearance_subscription: Option<gpui::Subscription>,
    window_bounds_subscription: Option<gpui::Subscription>,
    window_display_subscription: Option<gpui::Subscription>,
    main_window_display_id: Option<gpui::DisplayId>,
    chat_activation_subscription: Option<gpui::Subscription>,
    conversation_search_subscription: Option<gpui::Subscription>,
    main_window_active: bool,
    main_window_presented: bool,
    last_auth_state: i32,
    reauth_required: bool,
    reauth_in_progress: bool,
    teams_connectivity_banner_visible: bool,
    last_incoming_call_json: Arc<str>,
    active_incoming_call: Option<crate::ui::meeting::IncomingCallToastData>,
    last_live_meetings_json: Arc<str>,
    active_live_meetings: Vec<crate::application::live_meeting_monitor::LiveMeetingInfo>,
    last_other_device_call_json: Arc<str>,
    active_other_device_call: Option<crate::application::other_device_call::OtherDeviceCall>,
    last_calendar_reminder_json: Arc<str>,
    last_calendar_invalidation_revision: u64,
    last_typing_revision: u64,
    last_rail_unread_counts: (usize, usize),
    focus_handle: FocusHandle,
    show_chat_previews: bool,
    page: NavigationTarget,
    screen: WindowScreen,
    splash_finished: bool,
    splash_closing: bool,
    splash_exit_generation: u64,
    search_results_visible: bool,
    account_profile_open: bool,
    account_work_location: Option<String>,
    account_action_page: Option<crate::ui::navigation::AccountMenuPage>,
    service_info_message: Option<String>,
    pending_calendar_delete: Option<PendingCalendarDelete>,
    pending_calendar_search_event_id: String,
    pending_calendar_context_date: Option<NaiveDate>,
    meeting_audio_test_generation: Arc<AtomicU64>,
    meeting_camera_enabled: bool,
    meeting_microphone_enabled: bool,
    service_notice: Option<String>,
    last_auth_url: Arc<str>,
    last_calendar_events: Arc<str>,
    last_calendar_attendees: Arc<str>,
    last_calendar_activity: Arc<str>,
    last_calendar_availability: Arc<str>,
    last_calendar_categories_json: Arc<str>,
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
    last_projected_counts: (usize, usize),
    last_chrome_synced: Option<(Theme, Locale, NavigationTarget)>,
    last_search_query: String,
    message_search_tasks: search::MessageSearchTasks,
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
    last_chat_profile_json: Arc<str>,
    last_chat_profile_issue: Arc<str>,
    last_profile_hover_details_json: Arc<str>,
    pending_members_chat_id: String,
    last_splash_state: Option<(bool, bool, usize, bool)>,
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
        bool,
        bool,
        bool,
        bool,
        Arc<str>,
        String,
        bool,
    )>,
    last_prejoin_camera_key: Option<(Arc<str>, Arc<str>)>,
    last_auth_ui_key: Option<(i32, bool, Arc<str>, Arc<str>)>,
    last_calendar_sync_key: Option<(NaiveDate, Arc<str>, Arc<str>, bool)>,
    last_top_bar_key: Option<(Theme, Locale, String, String, String, i32, String)>,
    last_account_menu_presence: String,
    last_chat_meta_key: Option<(
        (i32, String, bool, bool, bool, bool, bool),
        (bool, Arc<str>, bool, Arc<str>, bool, bool),
    )>,
    prejoin_devices_generation: u64,
    pending_meeting_action: Option<PendingMeetingAction>,
    pending_meeting_join: Option<String>,
    meeting_join_url: String,
    meeting_data_json: String,
    rail: Entity<AppRailView>,
    top_bar: Entity<AppTopBarView>,
    account_menu: Entity<AccountMenuView>,
    chat: Entity<ChatView>,
    profile_dialog: Entity<UserProfileDialog>,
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
    splash: Entity<StartupSplashView>,
    search: Entity<GlobalSearchPageView>,
    search_flyout: Entity<SearchFlyoutView>,
    directory_person_dialog: Entity<DirectoryPersonDialog>,
    settings: Entity<SettingsPageView>,
    resize_handles: Entity<WindowResizeHandlesView>,
    window_open_requests: HashMap<WindowOpenKey, Rc<()>>,
    main_window: Option<WindowHandle<AppRoot>>,
    startup_window: Option<WindowHandle<StartupSplashView>>,
    startup_window_hidden: bool,
    startup_window_bounds: Option<Bounds<gpui::Pixels>>,
    authentication_window_bounds: Option<Bounds<gpui::Pixels>>,
    meeting_prejoin_window: Option<WindowHandle<MeetingView>>,
    live_meeting_window: Option<WindowHandle<MeetingView>>,
    authentication_window: Option<WindowHandle<AuthenticationWindow>>,
    login_browser_window: Option<WindowHandle<LoginBrowserWindow>>,
    detached_chat_windows: HashMap<String, DetachedChatWindow>,
    detached_chat_session: Option<(u64, i32)>,
    chat_profile_cache: ChatProfileCache,
    chat_catalog: ChatCatalog,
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
    reauth_required: bool,
    reauth_in_progress: bool,
    teams_connectivity_banner_visible: bool,
    busy: bool,
    startup_ready: bool,
    startup_stage: i32,
    startup_error: Arc<str>,
    conversations_json: Arc<str>,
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
    message_sending: bool,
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
    calendar_attendees_json: Arc<str>,
    calendar_activity_json: Arc<str>,
    calendar_availability_json: Arc<str>,
    calendar_today_key: Arc<str>,
    calendar_now: Arc<str>,
    calendar_issue: Arc<str>,
    calendar_busy: bool,
    calendar_categories_json: Arc<str>,
    calendar_search_json: Arc<str>,
    calendar_revision: i32,
    meeting_call_state: Arc<str>,
    meeting_call_request_id: String,
    meeting_call_issue: Arc<str>,
    meeting_call_roster_json: Arc<str>,
    meeting_call_network_json: Arc<str>,
    meeting_call_busy: bool,
    meeting_screen_share_active: bool,
    meeting_microphone_enabled: bool,
    meeting_camera_enabled: bool,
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
    rail_badges_revision: u64,
}

fn meeting_preview_pixels(width: u32, height: u32) -> Option<usize> {
    superiorteams_media_engine::video_preview_pixels(width, height)
}

pub(crate) fn meeting_video_to_render_image(
    frame: Arc<crate::application::meeting_call::MeetingVideoFrame>,
) -> Option<Arc<gpui::RenderImage>> {
    match Arc::try_unwrap(frame) {
        Ok(owned) => native_video_preview_to_render_image(owned.preview),
        Err(shared) => native_video_preview_ref_to_render_image(&shared.preview),
    }
}

fn i420_video_preview_to_render_image(
    frame: &superiorteams_media_engine::VideoPreviewFrame,
) -> Option<Arc<gpui::RenderImage>> {
    if frame.format != superiorteams_media_engine::VideoPreviewPixelFormat::I420 {
        return None;
    }
    let expected_len = frame.expected_byte_len()?;
    if frame.pixels.len() != expected_len {
        return None;
    }
    let bgra = crate::infrastructure::local::media_devices::i420_to_bgra_fast(frame)?;
    let buffer = image::RgbaImage::from_raw(frame.width, frame.height, bgra)?;
    video_preview_to_render_image(buffer)
}

/// Encapsula um quadro de preview da câmera cujos bytes já estão em BGRA,
/// o layout que o GPUI envia para a GPU em `RenderImage`.
pub(crate) fn video_preview_to_render_image(
    frame: image::RgbaImage,
) -> Option<Arc<gpui::RenderImage>> {
    let pixels = meeting_preview_pixels(frame.width(), frame.height())?;
    if frame.as_raw().len() != pixels.checked_mul(4)? {
        return None;
    }
    Some(Arc::new(gpui::RenderImage::new(vec![image::Frame::new(
        frame,
    )])))
}

fn native_video_preview_ref_to_render_image(
    frame: &superiorteams_media_engine::VideoPreviewFrame,
) -> Option<Arc<gpui::RenderImage>> {
    let expected_len = frame.expected_byte_len()?;
    if frame.pixels.len() != expected_len {
        return None;
    }
    match frame.format {
        superiorteams_media_engine::VideoPreviewPixelFormat::Bgra8 => {
            let image =
                image::RgbaImage::from_raw(frame.width, frame.height, frame.pixels.clone())?;
            video_preview_to_render_image(image)
        }
        superiorteams_media_engine::VideoPreviewPixelFormat::I420 => {
            i420_video_preview_to_render_image(frame)
        }
    }
}

pub(crate) fn native_video_preview_to_render_image(
    frame: superiorteams_media_engine::VideoPreviewFrame,
) -> Option<Arc<gpui::RenderImage>> {
    let expected_len = frame.expected_byte_len()?;
    if frame.pixels.len() != expected_len {
        return None;
    }
    match frame.format {
        superiorteams_media_engine::VideoPreviewPixelFormat::Bgra8 => {
            let image = image::RgbaImage::from_raw(frame.width, frame.height, frame.pixels)?;
            video_preview_to_render_image(image)
        }
        superiorteams_media_engine::VideoPreviewPixelFormat::I420 => {
            i420_video_preview_to_render_image(&frame)
        }
    }
}

#[derive(Default, serde::Deserialize, serde::Serialize)]
struct AppPreferences {
    locale: Option<String>,
    theme: Option<String>,
    show_chat_previews: Option<bool>,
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
}

impl AppRoot {
    pub(super) fn application_modal_role(&self) -> Option<WindowRole> {
        if self.authentication_window.is_some()
            || self.is_opening_window(WindowRole::Authentication)
        {
            Some(WindowRole::Authentication)
        } else if self.login_browser_window.is_some()
            || self.is_opening_window(WindowRole::LoginBrowser)
        {
            Some(WindowRole::LoginBrowser)
        } else if WindowRole::MeetingPrejoin.relationship().modality
            == WindowModality::ApplicationModal
            && (self.meeting_prejoin_window.is_some()
                || self.is_opening_window(WindowRole::MeetingPrejoin))
        {
            Some(WindowRole::MeetingPrejoin)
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
            AppIntent::Meeting(MeetingViewAction::Prejoin(_)) => {
                ApplicationIntentKind::MeetingPrejoin
            }
            _ => ApplicationIntentKind::Other,
        };
        modal_role.allows_application_intent(intent_kind)
    }

    pub fn new(
        backend: AppBackend,
        intent_sender: mpsc::UnboundedSender<AppIntent>,
        cx: &mut Context<Self>,
    ) -> Self {
        let preferences = load_preferences();
        let reaction_recent_emojis = preferences.reaction_recent_emojis.clone();
        let locale_preference = preferences.locale.unwrap_or_else(|| "Sistema".into());
        let locale = locale_from_code(&locale_preference);
        let theme_variant = theme_from_choice(preferences.theme.as_deref().unwrap_or("dark"));
        let theme = Theme::from_variant(theme_variant);
        let show_chat_previews = preferences.show_chat_previews.unwrap_or(true);
        let meeting_camera_enabled = preferences.meeting_camera_enabled.unwrap_or(false);
        let meeting_microphone_enabled = preferences.meeting_microphone_enabled.unwrap_or(false);
        let chat_list_width = preferences.chat_list_width.unwrap_or(353.0);
        let initial_calendar_view =
            calendar_view_from_choice(preferences.calendar_view.as_deref().unwrap_or("Semana"));

        let rail_sender = intent_sender.clone();
        let rail = cx.new(|_| {
            AppRailView::new(theme, locale, NavigationTarget::Chat).with_intent_handler(
                move |intent| {
                    let _ = rail_sender.send(AppIntent::Navigation(intent));
                },
            )
        });
        let top_sender = intent_sender.clone();
        let top_bar = cx.new(|cx| {
            let mut view = AppTopBarView::new(cx, theme, locale);
            view.set_chrome_fallback(WindowChromePolicy::current().uses_client_side_fallback, cx);
            view.with_intent_handler(move |intent| {
                let _ = top_sender.send(AppIntent::TopBar(intent));
            })
        });
        let account_sender = intent_sender.clone();
        let account_menu = cx.new(|cx| {
            AccountMenuView::new(cx, theme, locale).with_intent_handler(move |intent| {
                let _ = account_sender.send(AppIntent::AccountMenu(intent));
            })
        });
        let chat_sender = intent_sender.clone();
        let chat = cx.new(|cx| {
            let mut view = ChatView::with_action_handler(theme, locale, move |action| {
                let _ = chat_sender.send(AppIntent::Chat(action));
            });
            view.set_recent_reactions(reaction_recent_emojis);
            view.set_chat_list_width(chat_list_width, cx);
            view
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
        let team_files_view =
            cx.new(|_| TeamChannelFiles::new(theme, locale, "Devs Sem Líderes", "Geral"));
        let team_tabs_view =
            cx.new(|_| TeamChannelTabs::new(theme, locale, "Devs Sem Líderes", "Geral"));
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
        let meeting = cx.new(|cx| {
            MeetingView::with_action_handler(theme, locale, cx, move |action| {
                let _ = meeting_sender.send(AppIntent::Meeting(action));
            })
        });
        meeting.update(cx, |view, cx| {
            view.set_prejoin_preferences(
                cx,
                meeting_camera_enabled,
                meeting_microphone_enabled,
                AudioMode::Computer,
                "none",
            );
        });
        let auth_sender = intent_sender.clone();
        let auth = cx.new(|_| {
            AuthenticationWindow::new(theme, locale).with_intent_handler(move |intent| {
                let _ = auth_sender.send(AppIntent::Authentication(intent));
            })
        });
        let splash_sender = intent_sender.clone();
        let splash = cx.new(|_| {
            StartupSplashView::new(theme, locale).with_intent_handler(move |intent| {
                let _ = splash_sender.send(AppIntent::Startup(intent));
            })
        });
        let search_sender = intent_sender.clone();
        let search = cx.new(|cx| {
            GlobalSearchPageView::new(cx, theme, locale).with_intent_handler(move |intent| {
                let _ = search_sender.send(AppIntent::Search(intent));
            })
        });
        let flyout_sender = intent_sender.clone();
        let search_flyout = cx.new(|_| {
            SearchFlyoutView::new(theme, locale).with_intent_handler(move |intent| {
                let _ = flyout_sender.send(AppIntent::SearchFlyout(intent));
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
            SettingsPageView::new(theme, locale).with_intent_handler(move |intent| {
                let _ = settings_sender.send(AppIntent::Settings(intent));
            })
        });
        let resize_handles = cx.new(|_| {
            WindowResizeHandlesView::new(WindowChromePolicy::current().needs_resize_handles)
        });

        let today = Local::now().date_naive();
        Self {
            backend,
            intent_sender,
            locale,
            locale_preference,
            theme_variant,
            theme,
            theme_transition_generation: 0,
            system_appearance: WindowAppearance::Dark,
            appearance_subscription: None,
            window_bounds_subscription: None,
            window_display_subscription: None,
            main_window_display_id: None,
            chat_activation_subscription: None,
            conversation_search_subscription: None,
            main_window_active: false,
            main_window_presented: false,
            last_auth_state: AUTH_CHECKING,
            reauth_required: false,
            reauth_in_progress: false,
            teams_connectivity_banner_visible: false,
            last_incoming_call_json: crate::app_backend::shared_empty_str(),
            active_incoming_call: None,
            last_live_meetings_json: crate::app_backend::shared_empty_array_json(),
            active_live_meetings: Vec::new(),
            last_other_device_call_json: crate::app_backend::shared_empty_str(),
            active_other_device_call: None,
            last_calendar_reminder_json: crate::app_backend::shared_empty_str(),
            last_calendar_invalidation_revision: 0,
            last_typing_revision: 0,
            last_rail_unread_counts: (0, 0),
            focus_handle: cx.focus_handle(),
            show_chat_previews,
            page: NavigationTarget::Chat,
            screen: WindowScreen::Splash,
            splash_finished: false,
            splash_closing: false,
            splash_exit_generation: 0,
            search_results_visible: false,
            account_profile_open: false,
            account_work_location: None,
            account_action_page: None,
            service_info_message: None,
            pending_calendar_delete: None,
            pending_calendar_search_event_id: String::new(),
            pending_calendar_context_date: None,
            meeting_audio_test_generation: Arc::new(AtomicU64::new(0)),
            meeting_camera_enabled,
            meeting_microphone_enabled,
            service_notice: None,
            last_auth_url: crate::app_backend::shared_empty_str(),
            last_calendar_events: crate::app_backend::shared_empty_str(),
            last_calendar_attendees: crate::app_backend::shared_empty_str(),
            last_calendar_activity: crate::app_backend::shared_empty_str(),
            last_calendar_availability: crate::app_backend::shared_empty_str(),
            last_calendar_categories_json: crate::app_backend::shared_empty_str(),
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
            last_projected_counts: (0, 0),
            last_chrome_synced: None,
            last_search_query: String::new(),
            message_search_tasks: search::MessageSearchTasks::default(),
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
            last_chat_profile_json: crate::app_backend::shared_empty_str(),
            last_chat_profile_issue: crate::app_backend::shared_empty_str(),
            last_profile_hover_details_json: crate::app_backend::shared_empty_str(),
            pending_members_chat_id: String::new(),
            last_splash_state: None,
            last_meeting_result_json: crate::app_backend::shared_empty_str(),
            last_meeting_issue: crate::app_backend::shared_empty_str(),
            last_meeting_video_frame_id: None,
            last_meeting_participant_video_frame_ids: HashMap::new(),
            last_meeting_camera_preview_image_id: None,
            last_meeting_live_key: None,
            last_prejoin_camera_key: None,
            last_auth_ui_key: None,
            last_calendar_sync_key: None,
            last_top_bar_key: None,
            last_account_menu_presence: String::new(),
            last_chat_meta_key: None,
            prejoin_devices_generation: 0,
            pending_meeting_action: None,
            pending_meeting_join: None,
            meeting_join_url: String::new(),
            meeting_data_json: String::new(),
            rail,
            top_bar,
            account_menu,
            chat,
            profile_dialog,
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
            splash,
            search,
            search_flyout,
            directory_person_dialog,
            settings,
            resize_handles,
            main_window: None,
            window_open_requests: HashMap::new(),
            startup_window: None,
            startup_window_hidden: false,
            startup_window_bounds: None,
            authentication_window_bounds: None,
            meeting_prejoin_window: None,
            live_meeting_window: None,
            authentication_window: None,
            login_browser_window: None,
            detached_chat_windows: HashMap::new(),
            detached_chat_session: None,
            chat_profile_cache: ChatProfileCache::default(),
            chat_catalog: ChatCatalog::default(),
        }
    }

    pub fn start(
        &mut self,
        backend_updates: mpsc::UnboundedReceiver<BackendMutation>,
        intents: mpsc::UnboundedReceiver<AppIntent>,
        cx: &mut Context<Self>,
    ) {
        self.open_startup_splash_window(cx);
        Pin::new(&mut self.backend).initialize();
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
                            for update in pending {
                                update(&mut root.backend);
                            }
                            root.sync_backend(cx);
                            cx.notify();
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
        self.sync_backend(cx);
    }
}

pub fn open_app_window(cx: &mut gpui::App) {
    let (backend_sender, backend_updates) = mpsc::unbounded_channel::<BackendMutation>();
    let (intent_sender, intents) = mpsc::unbounded_channel::<AppIntent>();
    let dispatcher = UiDispatcher::new(backend_sender);
    cx.bind_keys([
        KeyBinding::new("ctrl-e", FocusGlobalSearch, None),
        KeyBinding::new("cmd-e", FocusGlobalSearch, None),
        KeyBinding::new("ctrl-f", FocusConversationSearch, None),
        KeyBinding::new("cmd-f", FocusConversationSearch, None),
    ]);
    let root = cx.new(|cx| AppRoot::new(AppBackend::new(dispatcher), intent_sender, cx));
    cx.set_global(AppRootGlobal {
        _root: root.clone(),
    });
    root.update(cx, move |root, cx| {
        cx.on_app_quit(|root, _| {
            let pending = Pin::new(&mut root.backend)
                .rust_mut()
                .pending_chat_selection_save
                .take();
            async move {
                if let Some(pending) = pending {
                    let _ = pending.await;
                }
            }
        })
        .detach();
        root.start(backend_updates, intents, cx);
    });
}
