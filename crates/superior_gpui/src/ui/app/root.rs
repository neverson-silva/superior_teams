//! GPUI application shell. This replaces `AppWindow.qml` and `Main.qml` and
//! connects the migrated views to the existing Rust application services.

use std::{
    collections::HashMap,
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
        AudioMode, CameraPreviewState, MediaDevice, MeetingLive, MeetingLiveAction,
        MeetingParticipant, MeetingPrejoin, MeetingPrejoinAction, MeetingView, MeetingViewAction,
    },
    navigation::{AppRailView, AppTopBarView, NavigationIntent, NavigationTarget, TopBarIntent},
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
    Chat(ChatAction),
    UserProfileDialog(UserProfileDialogIntent),
    DetachedChat {
        chat_id: String,
        intent: ChatConversationWindowIntent,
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
    chat_activation_subscription: Option<gpui::Subscription>,
    conversation_search_subscription: Option<gpui::Subscription>,
    chat_sync_timer_started: bool,
    main_window_active: bool,
    main_window_presented: bool,
    last_auth_state: i32,
    calendar_refresh_started_at: Option<std::time::Instant>,
    focus_handle: FocusHandle,
    show_chat_previews: bool,
    page: NavigationTarget,
    screen: WindowScreen,
    splash_finished: bool,
    splash_closing: bool,
    splash_exit_generation: u64,
    search_results_visible: bool,
    account_profile_open: bool,
    service_info_message: Option<String>,
    pending_calendar_delete: Option<PendingCalendarDelete>,
    pending_calendar_search_event_id: String,
    pending_calendar_context_date: Option<NaiveDate>,
    meeting_audio_test_generation: Arc<AtomicU64>,
    meeting_camera_enabled: bool,
    meeting_microphone_enabled: bool,
    service_notice: Option<String>,
    last_auth_url: String,
    last_calendar_events: String,
    last_calendar_attendees: String,
    last_calendar_activity: String,
    last_calendar_availability: String,
    last_calendar_issue: String,
    last_calendar_revision: i32,
    last_calendar_view: CalendarViewKind,
    last_calendar_date: NaiveDate,
    last_profile_json: String,
    last_chat_profiles_json: String,
    last_chat_auth_state: i32,
    last_chat_presence_updates_json: String,
    last_conversations_json: String,
    last_chat_sync_updates_json: String,
    last_next_conversations_json: String,
    last_chat_unread_states_json: String,
    last_messages_json: String,
    last_message_media_json: String,
    last_messages_selected_chat_id: String,
    last_older_messages_json: String,
    last_newer_messages_json: String,
    last_message_issue: String,
    last_message_issue_locale: Option<Locale>,
    last_message_send_result_json: String,
    last_chat_sections_issue: String,
    active_chat_profile_id: String,
    last_chat_profile_json: String,
    last_chat_profile_issue: String,
    pending_members_chat_id: String,
    last_splash_state: Option<(bool, bool, usize, bool)>,
    last_meeting_result_json: String,
    last_meeting_issue: String,
    last_meeting_video_frame_id: Option<usize>,
    last_meeting_camera_preview_image_id: Option<usize>,
    pending_meeting_action: Option<PendingMeetingAction>,
    meeting_join_url: String,
    meeting_data_json: String,
    rail: Entity<AppRailView>,
    top_bar: Entity<AppTopBarView>,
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
    meeting_prejoin_window: Option<WindowHandle<MeetingPrejoin>>,
    live_meeting_window: Option<WindowHandle<MeetingLive>>,
    authentication_window: Option<WindowHandle<AuthenticationWindow>>,
    login_browser_window: Option<WindowHandle<LoginBrowserWindow>>,
    detached_chat_windows: HashMap<String, WindowHandle<ChatConversationWindow>>,
    detached_chat_messages: HashMap<String, Vec<ChatMessage>>,
    chat_profile_cache: HashMap<String, Value>,
    chat_catalog_extra: HashMap<String, Value>,
    chat_sync_row_updates: HashMap<String, Value>,
    chat_unread_updates: HashMap<String, Value>,
}

struct AppRootGlobal {
    _root: Entity<AppRoot>,
}

impl gpui::Global for AppRootGlobal {}

struct BackendSnapshot {
    auth_state: i32,
    auth_error_code: i32,
    auth_url: String,
    busy: bool,
    startup_ready: bool,
    startup_stage: i32,
    startup_error: String,
    conversations_json: String,
    next_conversations_json: String,
    chat_sync_updates_json: String,
    chat_presence_updates_json: String,
    chat_unread_states_json: String,
    sections_json: String,
    messages_json: String,
    message_media_json: String,
    older_messages_json: String,
    newer_messages_json: String,
    message_issue: String,
    message_send_result_json: String,
    selected_chat_id: String,
    has_more_chats: bool,
    loading_more_chats: bool,
    has_more_older_messages: bool,
    loading_older_messages: bool,
    has_more_newer_messages: bool,
    loading_newer_messages: bool,
    message_sending: bool,
    profile_json: String,
    chat_profiles_json: String,
    chat_custom_avatars_json: String,
    chat_avatar_members_json: String,
    chat_user_profile_json: String,
    chat_user_profile_issue: String,
    chat_members_json: String,
    chat_sections_saving: bool,
    chat_sections_issue: String,
    calendar_events_json: String,
    calendar_attendees_json: String,
    calendar_activity_json: String,
    calendar_availability_json: String,
    calendar_today_key: String,
    calendar_now: String,
    calendar_issue: String,
    calendar_busy: bool,
    calendar_categories_json: String,
    calendar_search_json: String,
    calendar_revision: i32,
    meeting_call_state: String,
    meeting_call_issue: String,
    meeting_call_roster_json: String,
    meeting_call_network_json: String,
    meeting_call_busy: bool,
    meeting_screen_share_active: bool,
    meeting_microphone_enabled: bool,
    meeting_video_frame: Option<Arc<gpui::RenderImage>>,
    meeting_camera_preview_state: String,
    meeting_camera_preview_issue: String,
    meeting_camera_preview_image: Option<Arc<gpui::RenderImage>>,
    current_user_photo: String,
    meeting_result_json: String,
    meeting_issue: String,
    meeting_busy: bool,
}

pub(crate) fn i420_to_render_image(
    frame: Arc<crate::application::meeting_call::MeetingVideoFrame>,
) -> Option<Arc<gpui::RenderImage>> {
    let width = usize::try_from(frame.width).ok()?;
    let height = usize::try_from(frame.height).ok()?;
    if width == 0 || height == 0 {
        return None;
    }
    let y_len = width.checked_mul(height)?;
    let chroma_width = width.div_ceil(2);
    let chroma_height = height.div_ceil(2);
    let chroma_len = chroma_width.checked_mul(chroma_height)?;
    let expected_len = y_len.checked_add(chroma_len.checked_mul(2)?)?;
    if frame.planes.len() < expected_len {
        return None;
    }
    let output_len = y_len.checked_mul(4)?;
    let mut bgra = vec![0; output_len];
    let (y_plane, chroma) = frame.planes.split_at(y_len);
    let (u_plane, v_plane) = chroma.split_at(chroma_len);
    for row in 0..height {
        for column in 0..width {
            let y = (i32::from(y_plane[row * width + column]) - 16).max(0);
            let chroma_index = (row / 2) * chroma_width + column / 2;
            let u = i32::from(u_plane[chroma_index]) - 128;
            let v = i32::from(v_plane[chroma_index]) - 128;
            let red = ((298 * y + 409 * v + 128) >> 8).clamp(0, 255) as u8;
            let green = ((298 * y - 100 * u - 208 * v + 128) >> 8).clamp(0, 255) as u8;
            let blue = ((298 * y + 516 * u + 128) >> 8).clamp(0, 255) as u8;
            let pixel = (row * width + column) * 4;
            bgra[pixel..pixel + 4].copy_from_slice(&[blue, green, red, 255]);
        }
    }
    let buffer = image::RgbaImage::from_raw(frame.width, frame.height, bgra)?;
    Some(Arc::new(gpui::RenderImage::new(vec![image::Frame::new(
        buffer,
    )])))
}

pub(crate) fn video_preview_to_render_image(
    frame: image::RgbaImage,
) -> Option<Arc<gpui::RenderImage>> {
    Some(Arc::new(gpui::RenderImage::new(vec![image::Frame::new(
        frame,
    )])))
}

#[derive(Default, serde::Deserialize, serde::Serialize)]
struct AppPreferences {
    locale: Option<String>,
    theme: Option<String>,
    show_chat_previews: Option<bool>,
    chat_list_width: Option<f32>,
    calendar_view: Option<String>,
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
        } else if self.meeting_prejoin_window.is_some()
            || self.is_opening_window(WindowRole::MeetingPrejoin)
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
        let chat_sender = intent_sender.clone();
        let chat = cx.new(|cx| {
            let mut view = ChatView::with_action_handler(theme, locale, move |action| {
                let _ = chat_sender.send(AppIntent::Chat(action));
            });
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
            chat_activation_subscription: None,
            conversation_search_subscription: None,
            chat_sync_timer_started: false,
            main_window_active: false,
            main_window_presented: false,
            last_auth_state: AUTH_CHECKING,
            calendar_refresh_started_at: None,
            focus_handle: cx.focus_handle(),
            show_chat_previews,
            page: NavigationTarget::Chat,
            screen: WindowScreen::Splash,
            splash_finished: false,
            splash_closing: false,
            splash_exit_generation: 0,
            search_results_visible: false,
            account_profile_open: false,
            service_info_message: None,
            pending_calendar_delete: None,
            pending_calendar_search_event_id: String::new(),
            pending_calendar_context_date: None,
            meeting_audio_test_generation: Arc::new(AtomicU64::new(0)),
            meeting_camera_enabled,
            meeting_microphone_enabled,
            service_notice: None,
            last_auth_url: String::new(),
            last_calendar_events: String::new(),
            last_calendar_attendees: String::new(),
            last_calendar_activity: String::new(),
            last_calendar_availability: String::new(),
            last_calendar_issue: String::new(),
            last_calendar_revision: -1,
            last_calendar_view: initial_calendar_view,
            last_calendar_date: today,
            last_profile_json: String::new(),
            last_chat_profiles_json: String::new(),
            last_chat_auth_state: -1,
            last_chat_presence_updates_json: String::new(),
            last_conversations_json: String::new(),
            last_chat_sync_updates_json: String::new(),
            last_next_conversations_json: String::new(),
            last_chat_unread_states_json: String::new(),
            last_messages_json: String::new(),
            last_message_media_json: String::new(),
            last_messages_selected_chat_id: String::new(),
            last_older_messages_json: String::new(),
            last_newer_messages_json: String::new(),
            last_message_issue: String::new(),
            last_message_issue_locale: None,
            last_message_send_result_json: String::new(),
            last_chat_sections_issue: String::new(),
            active_chat_profile_id: String::new(),
            last_chat_profile_json: String::new(),
            last_chat_profile_issue: String::new(),
            pending_members_chat_id: String::new(),
            last_splash_state: None,
            last_meeting_result_json: String::new(),
            last_meeting_issue: String::new(),
            last_meeting_video_frame_id: None,
            last_meeting_camera_preview_image_id: None,
            pending_meeting_action: None,
            meeting_join_url: String::new(),
            meeting_data_json: String::new(),
            rail,
            top_bar,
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
            detached_chat_messages: HashMap::new(),
            chat_profile_cache: HashMap::new(),
            chat_catalog_extra: HashMap::new(),
            chat_sync_row_updates: HashMap::new(),
            chat_unread_updates: HashMap::new(),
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
        cx.spawn(
            async move |root: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                let devices = cx
                    .background_executor()
                    .spawn(async move {
                        let cameras =
                            crate::infrastructure::local::media_devices::discover_cameras()
                                .unwrap_or_default()
                                .into_iter()
                                .map(|device| MediaDevice {
                                    id: device.id,
                                    description: device.name,
                                })
                                .collect::<Vec<_>>();
                        let (mut microphone_devices, mut speaker_devices) =
                            crate::infrastructure::local::media_devices::discover_audio_devices()
                                .unwrap_or_default();
                        microphone_devices.sort_by_key(|device| !device.is_default);
                        speaker_devices.sort_by_key(|device| !device.is_default);
                        let microphones = microphone_devices
                            .into_iter()
                            .map(|device| MediaDevice {
                                id: device.id,
                                description: device.name,
                            })
                            .collect::<Vec<_>>();
                        let speakers = speaker_devices
                            .into_iter()
                            .map(|device| MediaDevice {
                                id: device.id,
                                description: device.name,
                            })
                            .collect::<Vec<_>>();
                        (cameras, microphones, speakers)
                    })
                    .await;
                let _ = root.update(&mut *cx, |root, cx| {
                    let (cameras, microphones, speakers) = devices;
                    root.meeting.update(cx, |view, cx| {
                        view.set_prejoin_devices(cx, cameras, microphones, speakers);
                    });
                });
            },
        )
        .detach();
        let backend_root = cx.weak_entity();
        cx.spawn(
            async move |root: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                let mut updates = backend_updates;
                while let Some(update) = updates.recv().await {
                    if root
                        .update(&mut *cx, move |root, cx| {
                            update(&mut root.backend);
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
        self.start_visible_chat_sync_timer(cx);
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
    let _ = root.update(cx, move |root, cx| root.start(backend_updates, intents, cx));
}
