use crate::domain::media::{ScreenShareSourceInfo, ScreenShareSourceKind};
use crate::domain::meeting::{LiveMeetingReaction, MeetingReactionKind};
use crate::domain::user::DirectoryPerson;
use crate::ui::{
    assets::fluent_icon,
    chat::{PresenceBadgeVariant, avatar_image_source, avatar_presence_badge},
    i18n::{Locale, localize_backend_text, tr, tr_args},
    teams::TeamTextField,
    theme::{Theme, ThemeVariant, meeting_layout},
    windowing::{
        MEETING_TITLEBAR_CONTENT_GAP_PHYSICAL, MEETING_TITLEBAR_CONTENT_LEFT_INSET_MACOS_POINTS,
        MEETING_TITLEBAR_HEIGHT_POINTS, MEETING_TITLEBAR_MORE_BUTTON_SIZE_PHYSICAL,
        MEETING_TITLEBAR_MORE_ICON_SIZE_PHYSICAL, MEETING_TITLEBAR_PROFILE_SIZE_PHYSICAL,
        client_window_controls, uses_client_titlebar,
    },
};
use gpui::{
    Animation, AnimationExt, ClipboardItem, Context, Entity, FontWeight, HighlightStyle,
    ImageSource, InteractiveElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ObjectFit, Pixels, Point, Render, RenderImage, StyledText, Window, div, img, linear_color_stop,
    linear_gradient, prelude::*, px, rgb,
};
use std::time::Duration;
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MeetingPanel {
    None,
    People,
    Chat,
    Audio,
    Camera,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum MeetingPopup {
    #[default]
    None,
    Audio,
    Video,
    Reactions,
    Controls,
    More,
    TitlebarMore,
    Leave,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MeetingMoreSubmenu {
    Display,
    JoinInfo,
    Settings,
    Accessibility,
    GallerySize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum MeetingDisplayMode {
    #[default]
    Gallery,
    Speaker,
    FocusContent,
}

#[derive(Clone, Copy)]
enum MeetingDisplayOption {
    GalleryAtTop,
    IncomingVideo,
    VideosFirst,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ParticipantMicrophoneState {
    Unknown,
    Muted,
    Open,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ParticipantCameraState {
    #[default]
    Unknown,
    Disabled,
    Enabled,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ParticipantVideoPresentationState {
    #[default]
    Unavailable,
    WaitingForFirstFrame,
    Receiving,
    Interrupted,
}

/// Identity trust is only shown when the roster explicitly supplies it.
/// Missing trust metadata remains `Unknown`; it is never inferred from a name,
/// avatar, or whether the participant is external.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ParticipantIdentityTrust {
    #[default]
    Unknown,
    Unverified,
    Familiar,
    Unfamiliar,
    Guest,
    EmailVerified,
}

#[derive(Clone, PartialEq, Eq)]
pub struct MeetingParticipant {
    pub id: String,
    /// Stable identity from the roster when it differs from the participant/session id.
    pub user_id: Option<String>,
    pub name: String,
    pub initials: String,
    pub color: u32,
    pub avatar_text_color: u32,
    /// True only when the live roster explicitly identifies this participant as organizer.
    pub is_organizer: bool,
    pub microphone: ParticipantMicrophoneState,
    pub speaking: bool,
    pub speaking_while_muted: bool,
    pub camera: ParticipantCameraState,
    pub video: ParticipantVideoPresentationState,
    pub connection_quality: Option<u8>,
    pub avatar_source: Option<String>,
    pub in_lobby: bool,
    /// Only set when the live roster explicitly identifies a guest/external participant.
    pub is_external: bool,
    pub identity_trust: ParticipantIdentityTrust,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ParticipantTilePresentation {
    Gallery,
    RemoteStage,
    SelfView,
}

fn participant_panel_title(locale: Locale) -> gpui::SharedString {
    tr(locale, "meeting.participantsTitle", "Participants")
}

#[derive(Clone, Default, PartialEq)]
pub struct MeetingNetworkStats {
    pub connection_quality: String,
    pub round_trip_ms: Option<u32>,
    pub packet_loss_percent: Option<f32>,
    pub jitter_ms: Option<f32>,
    pub send_bitrate_kbps: Option<u32>,
    pub receive_bitrate_kbps: Option<u32>,
}

#[derive(Clone, PartialEq, Eq)]
pub enum MeetingLiveAction {
    ToggleMicrophone(bool),
    ToggleCamera(bool),
    ShareScreen,
    StopScreenShare,
    SelectScreenShareSource {
        id: String,
        kind: ScreenShareSourceKind,
    },
    OpenPanel(MeetingPanel),
    ClosePanel,
    SearchInvitePeople(String),
    InviteParticipants(Vec<DirectoryPerson>),
    AdmitParticipant(String),
    DenyParticipant(String),
    Leave,
    SelectReaction(MeetingReactionKind),
    ToggleFocusView(bool),
    StartRecording(bool),
    RaiseHand,
    ChatMessage(String),
    SelectAudioDevice {
        kind: String,
        id: String,
    },
    SelectNoiseSuppression(String),
    SetMusicMode(bool),
    SetBackground(String),
    LoadCustomBackground,
    SetCameraAdjustment {
        name: String,
        enabled: bool,
    },
    SetSoftFocusStrength(u8),
}

pub struct MeetingLive {
    pub theme: Theme,
    pub locale: Locale,
    emoji_skin_tone: crate::domain::appearance_settings::EmojiSkinTone,
    pub call_state: String,
    pub call_issue: String,
    pub participants: Vec<MeetingParticipant>,
    pub network_stats: Option<MeetingNetworkStats>,
    elapsed_clock: Option<Entity<MeetingElapsedClock>>,
    waiting_prompt: Option<Entity<MeetingWaitingPrompt>>,
    pub microphone_on: bool,
    pub camera_on: bool,
    pub screen_share_active: bool,
    /// Latest decoded remote screen frame converted to a GPUI RenderImage by the presentation adapter.
    pub remote_screen_image: Option<Arc<RenderImage>>,
    participant_video_frames: HashMap<String, Arc<RenderImage>>,
    display_mode: MeetingDisplayMode,
    gallery_at_top: bool,
    incoming_video_disabled: bool,
    show_videos_first: bool,
    pub hand_raised: bool,
    pub recording: bool,
    pub active_panel: MeetingPanel,
    pub selected_audio_output: String,
    pub selected_audio_input: String,
    pub noise_suppression: String,
    pub music_mode: bool,
    pub camera_device: String,
    pub background_choice: String,
    pub meeting_title: String,
    pub auto_framing: bool,
    pub adjust_brightness: bool,
    pub soft_focus: bool,
    active_popup: MeetingPopup,
    more_submenu: Option<MeetingMoreSubmenu>,
    gallery_size: usize,
    video_avatars_tab: bool,
    screen_source_picker_open: bool,
    screen_source_picker_loading: bool,
    screen_source_picker_issue: String,
    screen_sources: Vec<ScreenShareSourceInfo>,
    live_reactions: Vec<PresentedMeetingReaction>,
    pub chat_message: String,
    authenticated_user_id: String,
    authenticated_user_name: String,
    authenticated_user_photo: String,
    authenticated_user_image: Option<ImageSource>,
    meeting_join_url: String,
    invite_open: bool,
    invite_people_view: bool,
    invite_search_input: Option<Entity<TeamTextField>>,
    invite_search_query: String,
    invite_search_results: Vec<DirectoryPerson>,
    invite_selected_people: Vec<DirectoryPerson>,
    directory_actions_open_for: Option<String>,
    invite_searching: bool,
    invite_did_search: bool,
    invite_search_failed: bool,
    invite_search_needs_focus: bool,
    invite_submission: InviteSubmissionState,
    invite_feedback: InviteFeedbackState,
    admission_pending: HashSet<String>,
    admission_confirming: HashSet<String>,
    admission_error: Option<String>,
    denial_pending: HashSet<String>,
    denial_confirming: HashSet<String>,
    denial_error: Option<String>,
    dismissed_lobby_notifications: HashSet<String>,
    lobby_notifications_silenced: bool,
    participants_section_expanded: bool,
    participants_options_open: bool,
    lobby_information_participant: Option<String>,
    pub visible: bool,
    pub last_action: Option<MeetingLiveAction>,
    action_handler: Option<Rc<dyn Fn(MeetingLiveAction)>>,
    effects_panel: Option<Entity<super::MeetingEffectsPanel>>,
    live_entry_generation: u64,
    mac_titlebar_double_click_action: String,
    titlebar_drag_press_position: Option<Point<Pixels>>,
    titlebar_drag_started: bool,
}

#[derive(Clone)]
struct PresentedMeetingReaction {
    value: LiveMeetingReaction,
}

const WAITING_AVATAR_SIZE_PHYSICAL: f32 = 244.;
const WAITING_MESSAGE_GAP_PHYSICAL: f32 = 90.;
const WAITING_MESSAGE_FONT_PHYSICAL: f32 = 31.;
const WAITING_INVITE_PROMPT_DELAY: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, PartialEq, Eq)]
enum InviteSubmissionState {
    Idle,
    Pending,
    Success,
    Failed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InviteFeedbackState {
    None,
    Copied,
    CopyFailed,
    EmailFailed,
}

struct MeetingElapsedClock {
    elapsed_seconds: u64,
    timer_generation: u64,
    timer_running: bool,
}

impl Default for MeetingElapsedClock {
    fn default() -> Self {
        Self {
            elapsed_seconds: 0,
            timer_generation: 0,
            timer_running: false,
        }
    }
}

impl MeetingElapsedClock {
    fn set_seconds(&mut self, seconds: u64, cx: &mut Context<Self>) {
        if self.elapsed_seconds == seconds {
            return;
        }
        self.elapsed_seconds = seconds;
        cx.notify();
    }

    fn set_running(&mut self, running: bool, cx: &mut Context<Self>) {
        if self.timer_running == running {
            return;
        }
        self.timer_running = running;
        self.timer_generation = self.timer_generation.wrapping_add(1);
        if !running {
            return;
        }

        let generation = self.timer_generation;
        cx.spawn(
            async move |clock: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let should_continue = clock
                    .update(cx, |clock, cx| {
                        if clock.timer_generation != generation || !clock.timer_running {
                            false
                        } else {
                            clock.elapsed_seconds = clock.elapsed_seconds.saturating_add(1);
                            cx.notify();
                            true
                        }
                    })
                    .unwrap_or(false);
                if !should_continue {
                    break;
                }
            },
        )
        .detach();
    }

    fn reset(&mut self, cx: &mut Context<Self>) {
        self.set_running(false, cx);
        self.elapsed_seconds = 0;
        cx.notify();
    }

    fn elapsed_label(&self) -> String {
        let seconds = self.elapsed_seconds % 60;
        let minutes = (self.elapsed_seconds / 60) % 60;
        let hours = self.elapsed_seconds / 3600;
        if hours > 0 {
            format!("{hours}:{minutes:02}:{seconds:02}")
        } else {
            format!("{:02}:{seconds:02}", self.elapsed_seconds / 60)
        }
    }
}

impl Render for MeetingElapsedClock {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let _profile =
            crate::dev_profiling::profile_scope("ui.meeting.meeting_live.MeetingElapsedClock");
        div().child(self.elapsed_label())
    }
}

struct MeetingWaitingPrompt {
    locale: Locale,
    waiting: bool,
    invite_prompt_visible: bool,
    timer_generation: u64,
}

impl Default for MeetingWaitingPrompt {
    fn default() -> Self {
        Self {
            locale: Locale::System,
            waiting: false,
            invite_prompt_visible: false,
            timer_generation: 0,
        }
    }
}

impl MeetingWaitingPrompt {
    fn set_waiting(&mut self, waiting: bool, locale: Locale, cx: &mut Context<Self>) {
        let locale_changed = self.locale != locale;
        self.locale = locale;
        if self.waiting == waiting {
            if locale_changed {
                cx.notify();
            }
            return;
        }

        self.waiting = waiting;
        self.invite_prompt_visible = false;
        self.timer_generation = self.timer_generation.wrapping_add(1);
        if waiting {
            let generation = self.timer_generation;
            cx.spawn(
                async move |prompt: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                    cx.background_executor()
                        .timer(WAITING_INVITE_PROMPT_DELAY)
                        .await;
                    let _ = prompt.update(cx, |prompt, cx| {
                        if prompt.waiting && prompt.timer_generation == generation {
                            prompt.invite_prompt_visible = true;
                            cx.notify();
                        }
                    });
                },
            )
            .detach();
        }
        cx.notify();
    }
}

impl Render for MeetingWaitingPrompt {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let _profile =
            crate::dev_profiling::profile_scope("ui.meeting.meeting_live.MeetingWaitingPrompt");
        if self.invite_prompt_visible {
            div().child(tr(
                self.locale,
                "meeting.invitePeopleDescription",
                "Invite people to join you",
            ))
        } else {
            div().child(tr(
                self.locale,
                "meeting.waitingForParticipants",
                "Waiting for participants to join…",
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        MeetingElapsedClock, MeetingLive, MeetingMoreSubmenu, MeetingPanel, MeetingParticipant,
        MeetingPopup, ParticipantCameraState, ParticipantIdentityTrust, ParticipantMicrophoneState,
        ParticipantVideoPresentationState, directory_name_highlight,
        participant_video_presentation_state,
    };

    fn lobby_participant(id: &str, in_lobby: bool) -> MeetingParticipant {
        MeetingParticipant {
            id: id.to_owned(),
            user_id: None,
            name: id.to_owned(),
            initials: id.chars().take(2).collect(),
            color: 0x555555,
            avatar_text_color: 0xffffff,
            is_organizer: false,
            microphone: ParticipantMicrophoneState::Unknown,
            speaking: false,
            speaking_while_muted: false,
            camera: ParticipantCameraState::Unknown,
            video: ParticipantVideoPresentationState::Unavailable,
            connection_quality: None,
            avatar_source: None,
            in_lobby,
            is_external: false,
            identity_trust: ParticipantIdentityTrust::Unknown,
        }
    }

    #[test]
    fn lobby_requests_do_not_open_the_people_panel() {
        let mut live = MeetingLive::default();
        live.active_panel = MeetingPanel::Chat;

        live.set_participants(vec![lobby_participant("waiting-user", true)]);

        assert!(live.active_panel == MeetingPanel::Chat);
        assert_eq!(live.lobby_waiting_count(), 1);
    }

    #[test]
    fn admitted_count_excludes_lobby_requests() {
        let mut live = MeetingLive::default();
        live.set_participants(vec![
            lobby_participant("local", false),
            lobby_participant("remote", false),
            lobby_participant("waiting", true),
        ]);

        assert_eq!(live.admitted_participant_count(), 2);
        assert_eq!(live.lobby_waiting_count(), 1);
    }

    #[test]
    fn directory_search_hides_people_already_in_the_meeting() {
        let mut live = MeetingLive::default();
        let user_id = "11111111-1111-4111-8111-111111111111";
        let mut current = lobby_participant(&format!("8:orgid:{user_id}"), false);
        current.user_id = Some(user_id.to_owned());
        live.set_participants(vec![current]);

        let directory_person = |id: &str| crate::domain::user::DirectoryPerson {
            id: id.to_owned(),
            display_name: Some("Directory user".to_owned()),
            mail: None,
            user_principal_name: None,
            image_url: None,
            presence: None,
        };
        assert!(live.directory_person_is_in_meeting(&directory_person(user_id)));
        assert!(!live.directory_person_is_in_meeting(&directory_person(
            "22222222-2222-4222-8222-222222222222"
        )));
    }

    #[test]
    fn directory_name_highlight_is_case_insensitive_and_preserves_unicode_boundaries() {
        assert_eq!(
            directory_name_highlight("Marcio Granado", "marc"),
            Some(0..4)
        );
        assert_eq!(directory_name_highlight("Érica", "ÉR"), Some(0..3));
        assert_eq!(directory_name_highlight("Neverson", "marc"), None);
    }

    #[test]
    fn two_person_stage_requires_exactly_one_identified_local_participant() {
        let mut live = MeetingLive::default();
        live.authenticated_user_id = String::from("account-1");
        let mut local = lobby_participant("session-1", false);
        local.user_id = Some(String::from("8:orgid:account-1"));
        let remote = lobby_participant("session-2", false);

        let participants = [remote.clone(), local.clone()];
        let pair = live.two_participant_stage_pair(&participants);
        assert_eq!(
            pair.map(|(local, remote)| (local.id.as_str(), remote.id.as_str())),
            Some(("session-1", "session-2"))
        );

        assert!(
            live.two_participant_stage_pair(&[
                local.clone(),
                remote.clone(),
                lobby_participant("third", false)
            ])
            .is_none()
        );
        assert!(
            live.two_participant_stage_pair(&[remote, lobby_participant("unknown-local", false)])
                .is_none()
        );
    }

    #[test]
    fn opening_a_popup_replaces_other_transient_meeting_menus() {
        let mut live = MeetingLive::default();
        live.active_popup = MeetingPopup::Video;
        live.more_submenu = Some(MeetingMoreSubmenu::Settings);
        live.screen_source_picker_open = true;
        live.participants_options_open = true;

        live.show_popup(MeetingPopup::Audio);

        assert!(live.active_popup == MeetingPopup::Audio);
        assert!(live.more_submenu.is_none());
        assert!(!live.screen_source_picker_open);
        assert!(!live.participants_options_open);
    }

    #[test]
    fn outside_click_dismisses_meeting_menus() {
        let mut live = MeetingLive::default();
        live.active_popup = MeetingPopup::Video;
        live.more_submenu = Some(MeetingMoreSubmenu::Display);

        assert!(live.dismiss_overlay_menus());
        assert!(live.active_popup == MeetingPopup::None);
        assert!(live.more_submenu.is_none());
        assert!(!live.dismiss_overlay_menus());
    }

    #[test]
    fn dismissing_or_silencing_lobby_notifications_does_not_change_pending_count() {
        let mut live = MeetingLive::default();
        live.participants = vec![
            lobby_participant("waiting-a", true),
            lobby_participant("waiting-b", true),
        ];
        live.dismissed_lobby_notifications
            .insert("waiting-a".to_owned());

        assert_eq!(live.lobby_waiting_count(), 2);
        assert_eq!(
            live.lobby_notification_participant()
                .map(|person| person.id),
            Some("waiting-b".to_owned())
        );

        live.lobby_notifications_silenced = true;
        assert!(live.lobby_notification_participant().is_none());
        assert_eq!(live.lobby_waiting_count(), 2);
    }

    #[test]
    fn elapsed_clock_formats_minutes_before_one_hour() {
        let mut clock = MeetingElapsedClock::default();
        clock.elapsed_seconds = 59 * 60 + 59;

        assert_eq!(clock.elapsed_label(), "59:59");
    }

    #[test]
    fn elapsed_clock_switches_to_hours_without_losing_time() {
        let mut clock = MeetingElapsedClock::default();
        clock.elapsed_seconds = 60 * 60 + 61;

        assert_eq!(clock.elapsed_label(), "1:01:01");
    }

    #[test]
    fn elapsed_clock_keeps_hours_unbounded() {
        let mut clock = MeetingElapsedClock::default();
        clock.elapsed_seconds = 100 * 60 * 60;

        assert_eq!(clock.elapsed_label(), "100:00:00");
    }

    #[test]
    fn video_presentation_distinguishes_waiting_receiving_interrupted_and_disabled() {
        use ParticipantCameraState::{Disabled, Enabled, Unknown};
        use ParticipantVideoPresentationState::{
            Interrupted, Receiving, Unavailable, WaitingForFirstFrame,
        };

        assert_eq!(
            participant_video_presentation_state(Enabled, false, None),
            WaitingForFirstFrame
        );
        assert_eq!(
            participant_video_presentation_state(Enabled, true, None),
            Receiving
        );
        assert_eq!(
            participant_video_presentation_state(Enabled, false, Some(Receiving)),
            Interrupted
        );
        assert_eq!(
            participant_video_presentation_state(Enabled, false, Some(Interrupted)),
            Interrupted
        );
        assert_eq!(
            participant_video_presentation_state(Enabled, false, Some(Unavailable)),
            WaitingForFirstFrame
        );
        assert_eq!(
            participant_video_presentation_state(Disabled, true, Some(Receiving)),
            Unavailable
        );
        assert_eq!(
            participant_video_presentation_state(Unknown, true, None),
            Receiving
        );
        assert_eq!(
            participant_video_presentation_state(Unknown, false, None),
            Unavailable
        );
    }
}

impl Default for MeetingLive {
    fn default() -> Self {
        Self {
            theme: Theme::dark(),
            locale: Locale::PtBr,
            emoji_skin_tone: crate::domain::appearance_settings::EmojiSkinTone::Default,
            call_state: "connecting".into(),
            call_issue: String::new(),
            participants: Vec::new(),
            network_stats: None,
            elapsed_clock: None,
            waiting_prompt: None,
            microphone_on: false,
            camera_on: false,
            screen_share_active: false,
            remote_screen_image: None,
            participant_video_frames: HashMap::new(),
            display_mode: MeetingDisplayMode::Gallery,
            gallery_at_top: true,
            incoming_video_disabled: false,
            show_videos_first: false,
            hand_raised: false,
            recording: false,
            active_panel: MeetingPanel::None,
            selected_audio_output: tr(Locale::PtBr, "meeting.systemDefault", "Padrão do sistema")
                .to_string(),
            selected_audio_input: tr(Locale::PtBr, "meeting.systemDefault", "Padrão do sistema")
                .to_string(),
            noise_suppression: tr(Locale::PtBr, "meeting.noiseAuto", "Automática").to_string(),
            music_mode: false,
            camera_device: tr(Locale::PtBr, "meeting.systemDefault", "Padrão do sistema")
                .to_string(),
            background_choice: "none".into(),
            meeting_title: tr(Locale::PtBr, "meeting.titleFallback", "Reunião").to_string(),
            auto_framing: false,
            adjust_brightness: false,
            soft_focus: false,
            active_popup: MeetingPopup::None,
            more_submenu: None,
            gallery_size: 16,
            video_avatars_tab: false,
            screen_source_picker_open: false,
            screen_source_picker_loading: false,
            screen_source_picker_issue: String::new(),
            screen_sources: Vec::new(),
            live_reactions: Vec::new(),
            chat_message: String::new(),
            authenticated_user_id: String::new(),
            authenticated_user_name: String::new(),
            authenticated_user_photo: String::new(),
            authenticated_user_image: None,
            meeting_join_url: String::new(),
            invite_open: false,
            invite_people_view: false,
            invite_search_input: None,
            invite_search_query: String::new(),
            invite_search_results: Vec::new(),
            invite_selected_people: Vec::new(),
            directory_actions_open_for: None,
            invite_searching: false,
            invite_did_search: false,
            invite_search_failed: false,
            invite_search_needs_focus: false,
            invite_submission: InviteSubmissionState::Idle,
            invite_feedback: InviteFeedbackState::None,
            admission_pending: HashSet::new(),
            admission_confirming: HashSet::new(),
            admission_error: None,
            denial_pending: HashSet::new(),
            denial_confirming: HashSet::new(),
            denial_error: None,
            dismissed_lobby_notifications: HashSet::new(),
            lobby_notifications_silenced: false,
            participants_section_expanded: true,
            participants_options_open: false,
            lobby_information_participant: None,
            visible: true,
            last_action: None,
            action_handler: None,
            effects_panel: None,
            live_entry_generation: 0,
            mac_titlebar_double_click_action: "maximize".to_owned(),
            titlebar_drag_press_position: None,
            titlebar_drag_started: false,
        }
    }
}

impl MeetingLive {
    pub fn new(theme: Theme, locale: Locale) -> Self {
        let mut view = Self {
            theme,
            locale,
            ..Self::default()
        };
        view.set_locale(locale);
        view
    }

    pub(crate) fn set_locale(&mut self, locale: Locale) {
        let previous = self.locale;
        let update_if_default = |value: &mut String, key: &str, fallback: &str| {
            if *value == tr(previous, key, fallback).as_ref() {
                *value = tr(locale, key, fallback).to_string();
            }
        };
        update_if_default(
            &mut self.selected_audio_output,
            "meeting.systemDefault",
            "Padrão do sistema",
        );
        update_if_default(
            &mut self.selected_audio_input,
            "meeting.systemDefault",
            "Padrão do sistema",
        );
        update_if_default(
            &mut self.camera_device,
            "meeting.systemDefault",
            "Padrão do sistema",
        );
        update_if_default(
            &mut self.noise_suppression,
            "meeting.noiseAuto",
            "Automática",
        );
        update_if_default(&mut self.meeting_title, "meeting.titleFallback", "Reunião");
        self.locale = locale;
    }

    pub fn set_emoji_skin_tone(
        &mut self,
        tone: crate::domain::appearance_settings::EmojiSkinTone,
        cx: &mut Context<Self>,
    ) {
        if self.emoji_skin_tone != tone {
            self.emoji_skin_tone = tone;
            cx.notify();
        }
    }
    pub fn with_action_handler(
        theme: Theme,
        locale: Locale,
        handler: impl Fn(MeetingLiveAction) + 'static,
    ) -> Self {
        let mut view = Self::new(theme, locale);
        view.action_handler = Some(Rc::new(handler));
        view
    }
    pub fn set_action_handler(&mut self, handler: impl Fn(MeetingLiveAction) + 'static) {
        self.action_handler = Some(Rc::new(handler));
    }
    pub fn set_mac_titlebar_double_click_action(&mut self, action: String, cx: &mut Context<Self>) {
        if self.mac_titlebar_double_click_action == action {
            return;
        }
        self.mac_titlebar_double_click_action = action;
        cx.notify();
    }
    pub fn set_effects_panel(&mut self, panel: Entity<super::MeetingEffectsPanel>) {
        self.effects_panel = Some(panel);
    }
    pub fn set_participants(&mut self, participants: Vec<MeetingParticipant>) {
        let previous_video_states = self
            .participants
            .iter()
            .map(|participant| (participant.id.clone(), participant.video))
            .collect::<HashMap<_, _>>();
        let live_participant_cameras = participants
            .iter()
            .map(|participant| (participant.id.clone(), participant.camera))
            .collect::<HashMap<_, _>>();
        self.participant_video_frames.retain(|participant_id, _| {
            live_participant_cameras
                .get(participant_id)
                .is_some_and(|camera| *camera != ParticipantCameraState::Disabled)
        });
        let mut participants = participants;
        for participant in &mut participants {
            let has_frame = self.participant_video_frames.contains_key(&participant.id);
            participant.video = participant_video_presentation_state(
                participant.camera,
                has_frame,
                previous_video_states.get(&participant.id).copied(),
            );
        }
        self.participants = participants;
        self.admission_pending.retain(|id| {
            self.participants
                .iter()
                .any(|participant| participant.id == *id && participant.in_lobby)
        });
        self.admission_confirming
            .retain(|id| self.admission_pending.contains(id));
        self.denial_pending.retain(|id| {
            self.participants
                .iter()
                .any(|participant| participant.id == *id && participant.in_lobby)
        });
        self.denial_confirming
            .retain(|id| self.denial_pending.contains(id));
        self.dismissed_lobby_notifications.retain(|id| {
            self.participants
                .iter()
                .any(|participant| participant.id == *id && participant.in_lobby)
        });
        if self
            .lobby_information_participant
            .as_ref()
            .is_some_and(|id| {
                !self
                    .participants
                    .iter()
                    .any(|participant| participant.id == *id && participant.in_lobby)
            })
        {
            self.lobby_information_participant = None;
        }
    }

    pub fn set_live_reactions(&mut self, reactions: Vec<LiveMeetingReaction>) {
        let mut previous = std::mem::take(&mut self.live_reactions)
            .into_iter()
            .map(|reaction| (reaction.value.sequence, reaction))
            .collect::<HashMap<_, _>>();
        self.live_reactions = reactions
            .into_iter()
            .take(24)
            .filter(|reaction| {
                !reaction.participant_id.is_empty() && reaction.participant_id.len() <= 512
            })
            .map(|value| {
                previous
                    .remove(&value.sequence)
                    .unwrap_or(PresentedMeetingReaction { value })
            })
            .collect();
    }
    pub fn set_admission_submission_result(
        &mut self,
        participant_id: &str,
        success: bool,
        cx: &mut Context<Self>,
    ) {
        if success {
            self.admission_confirming.insert(participant_id.to_owned());
            self.admission_error = None;
        } else {
            self.admission_pending.remove(participant_id);
            self.admission_confirming.remove(participant_id);
            self.admission_error = Some(
                tr(
                    self.locale,
                    "meeting.admissionFailed",
                    "Não foi possível solicitar a entrada. Tente novamente.",
                )
                .to_string(),
            );
        }
        cx.notify();
    }
    pub fn expire_admission_submission(&mut self, participant_id: &str, cx: &mut Context<Self>) {
        self.admission_pending.remove(participant_id);
        self.admission_confirming.remove(participant_id);
        cx.notify();
    }
    pub fn set_denial_submission_result(
        &mut self,
        participant_id: &str,
        success: bool,
        cx: &mut Context<Self>,
    ) {
        if success
            && self.participants.iter().any(|participant| {
                participant.id == participant_id
                    && participant.in_lobby
                    && !self.is_current_user(participant)
            })
        {
            self.denial_confirming.insert(participant_id.to_owned());
            self.denial_error = None;
        } else if success {
            self.denial_pending.remove(participant_id);
            self.denial_confirming.remove(participant_id);
            self.denial_error = None;
        } else {
            self.denial_pending.remove(participant_id);
            self.denial_confirming.remove(participant_id);
            self.denial_error = Some(
                tr(
                    self.locale,
                    "meeting.lobbyActionFailed",
                    "Não foi possível concluir esta ação. Tente novamente.",
                )
                .to_string(),
            );
        }
        cx.notify();
    }
    pub fn expire_denial_submission(&mut self, participant_id: &str, cx: &mut Context<Self>) {
        self.denial_pending.remove(participant_id);
        self.denial_confirming.remove(participant_id);
        cx.notify();
    }
    fn request_admission(&mut self, participant_id: String, cx: &mut Context<Self>) {
        if self.call_state != "connected"
            || self.admission_pending.contains(&participant_id)
            || self.denial_pending.contains(&participant_id)
            || !self.participants.iter().any(|participant| {
                participant.id == participant_id
                    && participant.in_lobby
                    && !self.is_current_user(participant)
            })
        {
            return;
        }
        self.admission_error = None;
        self.denial_error = None;
        self.admission_pending.insert(participant_id.clone());
        self.dispatch(MeetingLiveAction::AdmitParticipant(participant_id), cx);
    }

    fn request_denial(&mut self, participant_id: String, cx: &mut Context<Self>) {
        if self.call_state != "connected"
            || self.denial_pending.contains(&participant_id)
            || self.admission_pending.contains(&participant_id)
            || !self.participants.iter().any(|participant| {
                participant.id == participant_id
                    && participant.in_lobby
                    && !self.is_current_user(participant)
            })
        {
            return;
        }
        self.admission_error = None;
        self.denial_error = None;
        self.denial_pending.insert(participant_id.clone());
        self.dispatch(MeetingLiveAction::DenyParticipant(participant_id), cx);
    }

    fn lobby_waiting_count(&self) -> usize {
        self.participants
            .iter()
            .filter(|participant| participant.in_lobby && !self.is_current_user(participant))
            .count()
    }

    fn admitted_participant_count(&self) -> usize {
        self.participants
            .iter()
            .filter(|participant| !participant.in_lobby)
            .count()
    }

    fn directory_person_is_in_meeting(&self, person: &DirectoryPerson) -> bool {
        let directory_id = normalized_meeting_identity(&person.id);
        !directory_id.is_empty()
            && self.participants.iter().any(|participant| {
                [
                    participant.id.as_str(),
                    participant.user_id.as_deref().unwrap_or_default(),
                ]
                .into_iter()
                .any(|identity| {
                    !identity.is_empty() && normalized_meeting_identity(identity) == directory_id
                })
            })
    }

    fn lobby_notification_participant(&self) -> Option<MeetingParticipant> {
        if self.lobby_notifications_silenced {
            return None;
        }
        self.participants
            .iter()
            .find(|participant| {
                participant.in_lobby
                    && !self.is_current_user(participant)
                    && !self.dismissed_lobby_notifications.contains(&participant.id)
            })
            .cloned()
    }

    fn dismiss_lobby_notification(&mut self, participant_id: &str, cx: &mut Context<Self>) {
        if self.participants.iter().any(|participant| {
            participant.id == participant_id
                && participant.in_lobby
                && !self.is_current_user(participant)
        }) {
            self.dismissed_lobby_notifications
                .insert(participant_id.to_owned());
        }
        self.lobby_information_participant = None;
        cx.notify();
    }

    fn toggle_lobby_notifications_silenced(&mut self, cx: &mut Context<Self>) {
        self.lobby_notifications_silenced = !self.lobby_notifications_silenced;
        self.lobby_information_participant = None;
        cx.notify();
    }

    fn toggle_lobby_information(&mut self, participant_id: &str, cx: &mut Context<Self>) {
        if self.lobby_information_participant.as_deref() == Some(participant_id) {
            self.lobby_information_participant = None;
        } else {
            self.lobby_information_participant = Some(participant_id.to_owned());
        }
        cx.notify();
    }
    pub fn set_authenticated_user(
        &mut self,
        id: String,
        name: String,
        photo: &str,
        cx: &mut Context<Self>,
    ) {
        let profile_changed = self.authenticated_user_id != id
            || self.authenticated_user_name != name
            || self.authenticated_user_photo != photo;
        if !profile_changed {
            return;
        }
        if self.authenticated_user_photo != photo {
            self.authenticated_user_image = avatar_image_source(photo);
            self.authenticated_user_photo = photo.to_owned();
        }
        self.authenticated_user_id = id;
        self.authenticated_user_name = name;
        cx.notify();
    }

    pub fn set_meeting_join_url(&mut self, join_url: impl Into<String>) {
        self.meeting_join_url = join_url.into();
    }

    pub fn set_device_labels(&mut self, camera: String, microphone: String, speaker: String) {
        self.camera_device = camera;
        self.selected_audio_input = microphone;
        self.selected_audio_output = speaker;
    }

    pub fn open_invite_dialog(&mut self, cx: &mut Context<Self>) {
        self.invite_open = true;
        self.invite_people_view = false;
        self.invite_search_query.clear();
        self.invite_search_results.clear();
        self.invite_selected_people.clear();
        self.directory_actions_open_for = None;
        self.invite_searching = false;
        self.invite_did_search = false;
        self.invite_search_failed = false;
        self.invite_feedback = InviteFeedbackState::None;
        self.invite_submission = InviteSubmissionState::Idle;
        if let Some(input) = &self.invite_search_input {
            input.update(cx, |input, cx| input.set_text("", cx));
        }
        cx.notify();
    }

    fn close_invite_dialog(&mut self, cx: &mut Context<Self>) {
        self.invite_open = false;
        self.invite_people_view = false;
        self.invite_search_query.clear();
        self.invite_search_results.clear();
        self.invite_selected_people.clear();
        self.directory_actions_open_for = None;
        self.invite_searching = false;
        self.invite_did_search = false;
        self.invite_search_failed = false;
        self.invite_search_needs_focus = false;
        self.invite_submission = InviteSubmissionState::Idle;
        self.invite_feedback = InviteFeedbackState::None;
        if let Some(input) = &self.invite_search_input {
            input.update(cx, |input, cx| input.set_text("", cx));
        }
        cx.notify();
    }

    pub fn set_invite_search_result(
        &mut self,
        query: &str,
        result: Result<Vec<DirectoryPerson>, String>,
        cx: &mut Context<Self>,
    ) {
        if !((self.invite_open && self.invite_people_view)
            || self.active_panel == MeetingPanel::People)
            || self.invite_search_query.trim() != query.trim()
        {
            return;
        }
        self.invite_searching = false;
        self.invite_did_search = true;
        match result {
            Ok(people) => {
                self.invite_search_results = people;
                self.invite_search_failed = false;
            }
            Err(_) => {
                self.invite_search_results.clear();
                self.invite_search_failed = true;
            }
        }
        cx.notify();
    }

    pub fn invite_search_is_current(&self, query: &str) -> bool {
        ((self.invite_open && self.invite_people_view) || self.active_panel == MeetingPanel::People)
            && self.invite_search_query.trim() == query.trim()
    }

    pub fn set_invite_submission_pending(&mut self, cx: &mut Context<Self>) {
        self.invite_submission = InviteSubmissionState::Pending;
        cx.notify();
    }

    pub fn set_invite_submission_result(&mut self, success: bool, cx: &mut Context<Self>) {
        self.invite_submission = if success {
            self.invite_selected_people.clear();
            InviteSubmissionState::Success
        } else {
            InviteSubmissionState::Failed
        };
        cx.notify();
    }

    fn ensure_invite_search_input(&mut self, cx: &mut Context<Self>) {
        let compact_sidebar = self.active_panel == MeetingPanel::People && !self.invite_open;
        let (height, font_size, insets, border) = if compact_sidebar {
            (
                32.,
                14.,
                (12., 36.),
                self.theme.meeting_participants_input_background(),
            )
        } else {
            (44., 16., (14., 44.), self.theme.meeting_toolbar_divider())
        };
        if let Some(input) = &self.invite_search_input {
            let theme = self.theme;
            let locale = self.locale;
            input.update(cx, |field, cx| {
                field.set_theme_locale(theme, locale, cx);
                field.set_colors(
                    rgb(theme.meeting_participants_input_background()),
                    border,
                    cx,
                );
                field.set_layout_metrics(height, font_size, insets, 4., cx);
            });
            return;
        }
        let live = cx.entity().downgrade();
        let theme = self.theme;
        let locale = self.locale;
        self.invite_search_input = Some(cx.new(move |input_cx| {
            TeamTextField::new(
                input_cx,
                theme,
                locale,
                "meeting.participantsSearchPlaceholder",
                "Digite um nome",
                "",
                Some(100),
                height,
                rgb(theme.meeting_participants_input_background()),
                border,
                true,
                move |query, app| {
                    let _ = live.update(app, |view, cx| {
                        view.update_invite_search_query(query, cx);
                    });
                },
            )
            .with_id("meeting-invite-search")
            .with_font_size(font_size)
            .with_line_height(20.)
            .with_horizontal_insets(insets.0, insets.1)
            .with_corner_radius(4.)
        }));
    }

    fn update_invite_search_query(&mut self, query: String, cx: &mut Context<Self>) {
        if self.invite_search_query == query {
            return;
        }
        self.invite_search_query = query.clone();
        self.invite_search_results.clear();
        self.directory_actions_open_for = None;
        self.invite_searching = query.trim().chars().count() >= 2;
        self.invite_did_search = false;
        self.invite_search_failed = false;
        self.invite_submission = InviteSubmissionState::Idle;
        if self.invite_searching {
            self.dispatch(MeetingLiveAction::SearchInvitePeople(query), cx);
        } else {
            cx.notify();
        }
    }

    fn open_invite_people(&mut self, cx: &mut Context<Self>) {
        self.invite_people_view = true;
        self.invite_feedback = InviteFeedbackState::None;
        self.invite_submission = InviteSubmissionState::Idle;
        self.invite_search_needs_focus = true;
        cx.notify();
    }

    fn copy_meeting_link(&mut self, cx: &mut Context<Self>) {
        if self.meeting_join_url.trim().is_empty() {
            self.invite_feedback = InviteFeedbackState::CopyFailed;
        } else {
            cx.write_to_clipboard(ClipboardItem::new_string(self.meeting_join_url.clone()));
            self.invite_feedback = InviteFeedbackState::Copied;
        }
        cx.notify();
    }

    fn share_meeting_by_email(&mut self, cx: &mut Context<Self>) {
        let parsed = url::Url::parse(self.meeting_join_url.trim());
        let trusted = parsed.is_ok_and(|parsed| {
            parsed.scheme() == "https"
                && parsed.host_str().is_some_and(|host| {
                    host.eq_ignore_ascii_case("teams.microsoft.com")
                        || host.eq_ignore_ascii_case("teams.live.com")
                        || host.ends_with(".teams.microsoft.com")
                })
        });
        if !trusted || self.meeting_title.trim().is_empty() {
            self.invite_feedback = InviteFeedbackState::EmailFailed;
            cx.notify();
            return;
        }
        let title = self.meeting_title.trim();
        let link = self.meeting_join_url.trim();
        let subject = tr_args(
            self.locale,
            "meeting.inviteEmailSubject",
            "Convite para reunião: {title}",
            [("title", title)],
        );
        let body = tr_args(
            self.locale,
            "meeting.inviteEmailBody",
            "Participe da reunião \"{title}\" pelo Microsoft Teams:\n\n{link}",
            [("title", title), ("link", link)],
        );
        let query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("subject", &subject)
            .append_pair("body", &body)
            .finish();
        cx.open_url(&format!("mailto:?{query}"));
        self.invite_feedback = InviteFeedbackState::None;
        cx.notify();
    }

    fn toggle_invite_person(&mut self, person: DirectoryPerson, cx: &mut Context<Self>) {
        self.invite_submission = InviteSubmissionState::Idle;
        if self
            .invite_selected_people
            .iter()
            .any(|selected| selected.id == person.id)
        {
            self.invite_selected_people
                .retain(|selected| selected.id != person.id);
        } else {
            self.invite_selected_people.push(person);
        }
        cx.notify();
    }

    fn toggle_directory_person_actions(&mut self, person_id: &str, cx: &mut Context<Self>) {
        self.directory_actions_open_for =
            if self.directory_actions_open_for.as_deref() == Some(person_id) {
                None
            } else {
                Some(person_id.to_owned())
            };
        cx.notify();
    }

    fn request_directory_person(&mut self, person: DirectoryPerson, cx: &mut Context<Self>) {
        if self.invite_submission == InviteSubmissionState::Pending {
            return;
        }
        self.directory_actions_open_for = None;
        self.invite_selected_people.clear();
        self.invite_selected_people.push(person.clone());
        self.invite_submission = InviteSubmissionState::Pending;
        self.dispatch(MeetingLiveAction::InviteParticipants(vec![person]), cx);
    }

    fn submit_invite_people(&mut self, cx: &mut Context<Self>) {
        if self.invite_selected_people.is_empty()
            || self.invite_submission == InviteSubmissionState::Pending
        {
            return;
        }
        self.invite_submission = InviteSubmissionState::Pending;
        self.dispatch(
            MeetingLiveAction::InviteParticipants(self.invite_selected_people.clone()),
            cx,
        );
    }
    pub fn set_call_state(
        &mut self,
        state: impl Into<String>,
        issue: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        self.call_state = state.into();
        self.call_issue = issue.into();
        self.sync_elapsed_clock(cx);
    }
    pub fn set_network_stats(&mut self, stats: Option<MeetingNetworkStats>) {
        self.network_stats = stats;
    }
    pub fn set_media_state(
        &mut self,
        microphone_on: bool,
        camera_on: bool,
        screen_share_active: bool,
    ) {
        self.microphone_on = microphone_on;
        self.camera_on = camera_on;
        self.screen_share_active = screen_share_active;
        if !screen_share_active {
            self.remote_screen_image = None;
            if self.display_mode == MeetingDisplayMode::FocusContent {
                self.display_mode = MeetingDisplayMode::Gallery;
            }
        }
    }
    pub fn set_remote_screen_image(&mut self, image: Option<Arc<RenderImage>>) {
        self.remote_screen_image = image;
    }
    pub fn set_participant_video_frames(&mut self, frames: HashMap<String, Arc<RenderImage>>) {
        let participant_cameras = self
            .participants
            .iter()
            .map(|participant| (participant.id.clone(), participant.camera))
            .collect::<HashMap<_, _>>();
        self.participant_video_frames = frames
            .into_iter()
            .filter(|(participant_id, _)| {
                participant_cameras
                    .get(participant_id)
                    .is_some_and(|camera| *camera != ParticipantCameraState::Disabled)
            })
            .collect();
        for participant in &mut self.participants {
            let has_frame = self.participant_video_frames.contains_key(&participant.id);
            participant.video = participant_video_presentation_state(
                participant.camera,
                has_frame,
                Some(participant.video),
            );
        }
    }
    pub fn begin_screen_source_picker(&mut self) {
        self.screen_source_picker_open = true;
        self.screen_source_picker_loading = true;
        self.screen_source_picker_issue.clear();
        self.screen_sources.clear();
    }
    pub fn set_screen_source_picker_result(
        &mut self,
        result: Result<Vec<ScreenShareSourceInfo>, String>,
    ) {
        self.screen_source_picker_loading = false;
        match result {
            Ok(sources) => {
                self.screen_sources = sources;
                self.screen_source_picker_issue.clear();
            }
            Err(issue) => {
                self.screen_sources.clear();
                self.screen_source_picker_issue = issue;
            }
        }
    }
    pub fn close_screen_source_picker(&mut self) {
        self.screen_source_picker_open = false;
    }
    pub fn set_active_panel(&mut self, panel: MeetingPanel) {
        self.active_panel = panel;
    }
    pub fn set_elapsed_seconds(&mut self, seconds: u64, cx: &mut Context<Self>) {
        self.ensure_elapsed_clock_entity(cx);
        if let Some(clock) = &self.elapsed_clock {
            clock.update(cx, |clock, cx| clock.set_seconds(seconds, cx));
        }
    }

    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.visible = visible;
        self.sync_elapsed_clock(cx);
        self.sync_waiting_prompt(cx);
    }

    pub fn begin_window_entry(&mut self, camera_on: bool, cx: &mut Context<Self>) {
        self.live_entry_generation = self.live_entry_generation.wrapping_add(1);
        self.visible = true;
        self.call_state = "starting".into();
        self.call_issue.clear();
        self.participants.clear();
        self.dismissed_lobby_notifications.clear();
        self.lobby_notifications_silenced = false;
        self.lobby_information_participant = None;
        self.admission_pending.clear();
        self.admission_confirming.clear();
        self.admission_error = None;
        self.denial_pending.clear();
        self.denial_confirming.clear();
        self.denial_error = None;
        self.network_stats = None;
        self.remote_screen_image = None;
        self.participant_video_frames.clear();
        self.camera_on = camera_on;
        self.hand_raised = false;
        self.recording = false;
        self.display_mode = MeetingDisplayMode::Gallery;
        self.gallery_at_top = true;
        self.incoming_video_disabled = false;
        self.show_videos_first = false;
        self.gallery_size = 16;
        self.active_panel = MeetingPanel::None;
        self.participants_section_expanded = true;
        self.participants_options_open = false;
        self.selected_audio_output =
            tr(self.locale, "meeting.systemDefault", "Padrão do sistema").to_string();
        self.selected_audio_input =
            tr(self.locale, "meeting.systemDefault", "Padrão do sistema").to_string();
        self.noise_suppression = tr(self.locale, "meeting.noiseAuto", "Automática").to_string();
        self.music_mode = false;
        self.camera_device =
            tr(self.locale, "meeting.systemDefault", "Padrão do sistema").to_string();
        self.background_choice = "none".into();
        self.auto_framing = false;
        self.adjust_brightness = false;
        self.soft_focus = false;
        self.active_popup = MeetingPopup::None;
        self.more_submenu = None;
        self.video_avatars_tab = false;
        self.screen_source_picker_open = false;
        self.screen_source_picker_loading = false;
        self.screen_source_picker_issue.clear();
        self.screen_sources.clear();
        self.live_reactions.clear();
        self.chat_message.clear();
        self.last_action = None;
        self.invite_open = false;
        self.invite_people_view = false;
        self.invite_search_query.clear();
        self.invite_search_results.clear();
        self.invite_selected_people.clear();
        self.directory_actions_open_for = None;
        self.invite_searching = false;
        self.invite_did_search = false;
        self.invite_search_failed = false;
        self.invite_submission = InviteSubmissionState::Idle;
        self.invite_feedback = InviteFeedbackState::None;
        self.ensure_elapsed_clock_entity(cx);
        self.ensure_waiting_prompt_entity(cx);
        if let Some(prompt) = &self.waiting_prompt {
            let locale = self.locale;
            prompt.update(cx, |prompt, cx| prompt.set_waiting(false, locale, cx));
        }
        if let Some(clock) = &self.elapsed_clock {
            clock.update(cx, |clock, cx| clock.reset(cx));
        }
    }

    fn ensure_elapsed_clock_entity(&mut self, cx: &mut Context<Self>) {
        if self.elapsed_clock.is_none() {
            self.elapsed_clock = Some(cx.new(|_| MeetingElapsedClock::default()));
        }
    }

    fn sync_elapsed_clock(&mut self, cx: &mut Context<Self>) {
        self.ensure_elapsed_clock_entity(cx);
        let running = self.visible && self.call_state == "connected";
        if let Some(clock) = &self.elapsed_clock {
            clock.update(cx, |clock, cx| clock.set_running(running, cx));
        }
    }

    fn ensure_waiting_prompt_entity(&mut self, cx: &mut Context<Self>) {
        if self.waiting_prompt.is_none() {
            self.waiting_prompt = Some(cx.new(|_| MeetingWaitingPrompt::default()));
        }
    }

    pub fn sync_waiting_prompt(&mut self, cx: &mut Context<Self>) {
        self.ensure_waiting_prompt_entity(cx);
        let waiting = self.is_waiting_for_participants();
        if let Some(prompt) = &self.waiting_prompt {
            let locale = self.locale;
            prompt.update(cx, |prompt, cx| prompt.set_waiting(waiting, locale, cx));
        }
    }

    fn is_waiting_for_participants(&self) -> bool {
        self.visible
            && self.call_state == "connected"
            && self.call_issue.is_empty()
            && !self.camera_on
            && !self.screen_share_active
            && !self
                .participants
                .iter()
                .any(|participant| !participant.in_lobby && !self.is_current_user(participant))
    }
    fn open_panel(&mut self, panel: MeetingPanel, cx: &mut Context<Self>) {
        self.dismiss_overlay_menus();
        self.active_panel = if self.active_panel == panel {
            MeetingPanel::None
        } else {
            panel
        };
        let action = if self.active_panel == MeetingPanel::None {
            MeetingLiveAction::ClosePanel
        } else {
            MeetingLiveAction::OpenPanel(self.active_panel)
        };
        self.dispatch(action, cx);
    }

    fn dismiss_overlay_menus(&mut self) -> bool {
        let was_open = self.active_popup != MeetingPopup::None
            || self.more_submenu.is_some()
            || self.screen_source_picker_open
            || self.participants_options_open;
        self.active_popup = MeetingPopup::None;
        self.more_submenu = None;
        self.screen_source_picker_open = false;
        self.participants_options_open = false;
        was_open
    }

    fn toggle_popup(&mut self, popup: MeetingPopup) {
        if self.active_popup == popup {
            self.dismiss_overlay_menus();
        } else {
            self.dismiss_overlay_menus();
            self.active_popup = popup;
        }
    }

    fn show_popup(&mut self, popup: MeetingPopup) {
        self.dismiss_overlay_menus();
        self.active_popup = popup;
    }

    fn open_effects_panel(&mut self, background: Option<&str>, cx: &mut Context<Self>) {
        if let Some(panel) = &self.effects_panel {
            let selected_background = background
                .map(str::to_owned)
                .unwrap_or_else(|| self.background_choice.clone());
            let camera_on = self.camera_on;
            panel.update(cx, move |panel, cx| {
                panel.selected_background = selected_background;
                panel.camera_enabled = camera_on;
                panel.open();
                cx.notify();
            });
        }
    }
    fn dispatch(&mut self, action: MeetingLiveAction, cx: &mut Context<Self>) {
        self.last_action = Some(action.clone());
        if let Some(handler) = &self.action_handler {
            handler(action);
        }
        cx.notify();
    }
    fn is_current_user(&self, participant: &MeetingParticipant) -> bool {
        let current = normalized_meeting_identity(&self.authenticated_user_id);
        !current.is_empty()
            && [
                participant.id.as_str(),
                participant.user_id.as_deref().unwrap_or_default(),
            ]
            .into_iter()
            .any(|identity| {
                !identity.is_empty() && current == normalized_meeting_identity(identity)
            })
    }

    fn two_participant_stage_pair<'a>(
        &self,
        participants: &'a [MeetingParticipant],
    ) -> Option<(&'a MeetingParticipant, &'a MeetingParticipant)> {
        if participants.len() != 2 {
            return None;
        }
        let local = participants
            .iter()
            .find(|participant| self.is_current_user(participant))?;
        let remote = participants
            .iter()
            .find(|participant| !self.is_current_user(participant))?;
        Some((local, remote))
    }

    fn authenticated_user_avatar(&self, size: f32) -> gpui::AnyElement {
        let initials = meeting_user_initials(&self.authenticated_user_name);
        let photo = self.authenticated_user_image.clone();
        div()
            .relative()
            .flex_none()
            .size(px(size))
            .rounded_full()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(self.theme.brand))
            .text_size(px((size * 0.3).min(36.)))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(self.theme.color_rgb("textOnAccent")))
            .child(initials)
            .when_some(photo, |avatar, source| {
                avatar.child(
                    img(source)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .rounded_full()
                        .object_fit(ObjectFit::Cover)
                        .with_fallback(|| div().into_any_element()),
                )
            })
            .into_any_element()
    }

    fn titlebar_more_button(&self, scale_factor: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        div()
            .id("meeting-live-titlebar-more")
            .size(px(MEETING_TITLEBAR_MORE_BUTTON_SIZE_PHYSICAL / scale_factor))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_sm()
            .hover(|style| style.bg(rgb(t.meeting_control_hover())))
            .cursor_pointer()
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.toggle_popup(MeetingPopup::TitlebarMore);
                    cx.notify();
                    cx.stop_propagation();
                }),
            )
            .child(fluent_icon(
                "MoreHorizontal20Regular",
                if t.is_dark { "dark" } else { "light" },
                MEETING_TITLEBAR_MORE_ICON_SIZE_PHYSICAL / scale_factor,
            ))
    }

    fn titlebar_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.click_count > 1 {
            self.titlebar_drag_press_position = None;
            self.titlebar_drag_started = false;
            if !cfg!(target_os = "macos") || self.mac_titlebar_double_click_action == "maximize" {
                window.zoom_window();
            } else if self.mac_titlebar_double_click_action == "minimize" {
                window.minimize_window();
            }
            cx.stop_propagation();
            return;
        }
        self.titlebar_drag_press_position = Some(event.position);
        self.titlebar_drag_started = false;
    }

    fn titlebar_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        let Some(start) = self.titlebar_drag_press_position else {
            return;
        };
        if !event.dragging() || self.titlebar_drag_started {
            return;
        }
        let dx = (event.position.x - start.x) / px(1.);
        let dy = (event.position.y - start.y) / px(1.);
        if (dx * dx + dy * dy).sqrt() >= 4. {
            self.titlebar_drag_started = true;
            window.start_window_move();
        }
    }

    fn titlebar_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.titlebar_drag_press_position = None;
        self.titlebar_drag_started = false;
        cx.notify();
    }

    fn shield_settings_icon(&self, tone: &str, size: f32) -> gpui::AnyElement {
        let settings_size = size * 0.62;
        div()
            .relative()
            .size(px(size))
            .flex_none()
            .child(fluent_icon("ShieldCheckmarkRegular", tone, size))
            .child(
                div()
                    .absolute()
                    .right(px(-1.))
                    .bottom(px(-1.))
                    .size(px(settings_size))
                    .rounded_full()
                    .bg(rgb(self.theme.meeting_toolbar_background()))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(fluent_icon("Settings24Regular", tone, settings_size * 0.92)),
            )
            .into_any_element()
    }
}

impl Render for MeetingLive {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope("ui.meeting.meeting_live.MeetingLive");
        self.ensure_elapsed_clock_entity(cx);
        self.ensure_waiting_prompt_entity(cx);
        self.sync_elapsed_clock(cx);
        if (self.invite_open && self.invite_people_view)
            || self.active_panel == MeetingPanel::People
        {
            self.ensure_invite_search_input(cx);
            if self.invite_search_needs_focus {
                if let Some(input) = &self.invite_search_input {
                    let focus = input.read(cx).focus_handle();
                    window.focus(&focus, cx);
                }
                self.invite_search_needs_focus = false;
            }
        }
        let t = self.theme;
        if !self.visible {
            return div().size_0().into_any_element();
        }
        let lobby_participant = self.lobby_notification_participant();
        let mut participants = self
            .participants
            .iter()
            .filter(|participant| !participant.in_lobby)
            .cloned()
            .collect::<Vec<_>>();
        let muted_speech_detected = participants
            .iter()
            .any(|participant| participant.speaking_while_muted);
        participants.sort_by_key(|participant| {
            let video_priority = self.show_videos_first
                && !self.incoming_video_disabled
                && participant.camera == ParticipantCameraState::Enabled;
            let speaker_priority =
                self.display_mode == MeetingDisplayMode::Speaker && participant.speaking;
            (!video_priority, !speaker_priority)
        });
        let scale_factor = window.scale_factor().max(1.);
        let linux_client_titlebar = cfg!(target_os = "linux") && uses_client_titlebar(window);
        let show_titlebar = cfg!(target_os = "macos") || linux_client_titlebar;
        let window_corners = crate::ui::windowing::client_window_corner_mask(window);
        let window_corner_radius = px(12.);
        let titlebar_height = if show_titlebar {
            MEETING_TITLEBAR_HEIGHT_POINTS
        } else {
            0.
        };
        let toolbar_height = meeting_layout::TOOLBAR_HEIGHT_POINTS;
        let toolbar_control_height = meeting_layout::TOOLBAR_CONTROL_HEIGHT_POINTS
            .max(32.)
            .min((toolbar_height - 6.).max(1.));
        let toolbar_icon_size = meeting_layout::TOOLBAR_ICON_SIZE_POINTS;
        let toolbar_label_size = meeting_layout::TOOLBAR_LABEL_SIZE_POINTS;
        let toolbar_label_line_height = meeting_layout::TOOLBAR_LABEL_LINE_HEIGHT_POINTS;
        let toolbar_status_icon_size = meeting_layout::TOOLBAR_STATUS_ICON_SIZE_POINTS;
        let toolbar_timer_font_size = meeting_layout::TOOLBAR_TIMER_FONT_SIZE_POINTS;
        let window_width = window.bounds().size.width / px(1.);
        let panel = self.active_panel;
        let people_panel_width = if panel == MeetingPanel::People {
            let preferred = if window_width < 620. {
                window_width * 0.44
            } else {
                (window_width * 0.315).clamp(300., 480.)
            };
            preferred.min((window_width - 300.).max(0.))
        } else {
            0.
        };
        let stage_width = (window_width - people_panel_width).max(0.);
        let content_height =
            (window.bounds().size.height / px(1.) - titlebar_height - toolbar_height).max(0.);
        let elapsed_clock = self
            .elapsed_clock
            .as_ref()
            .expect("elapsed clock initialized before rendering")
            .clone();
        let waiting_prompt = self
            .waiting_prompt
            .as_ref()
            .expect("waiting prompt initialized before rendering")
            .clone();
        let grid_width = (stage_width - 32.).clamp(0., 1280.);
        let grid_height =
            (window.bounds().size.height / px(1.) - titlebar_height - toolbar_height - 32.)
                .clamp(0., 680.);
        let waiting_for_participants = self.is_waiting_for_participants();
        let meeting_stage = self.meeting_stage(
            &participants,
            stage_width,
            content_height,
            grid_width,
            grid_height,
            scale_factor,
            waiting_for_participants,
            waiting_prompt.clone(),
        );
        div()
            .w_full()
            .h_full()
            .relative()
            .flex()
            .flex_col()
            .font(crate::ui::theme::application_ui_font())
            .bg(rgb(t.meeting_content_background()))
            .when(window_corners.top_left, |root| {
                root.rounded_tl(window_corner_radius)
            })
            .when(window_corners.top_right, |root| {
                root.rounded_tr(window_corner_radius)
            })
            .when(window_corners.bottom_right, |root| {
                root.rounded_br(window_corner_radius)
            })
            .when(window_corners.bottom_left, |root| {
                root.rounded_bl(window_corner_radius)
            })
            .text_color(rgb(t.meeting_primary_text()))
            .child(if show_titlebar {
                let title = if self.meeting_title.trim().is_empty() {
                    tr(self.locale, "meeting.titleFallback", "Reunião")
                } else {
                    self.meeting_title.clone().into()
                };
                div()
                    .id("meeting-live-titlebar")
                    .w_full()
                    .h(px(titlebar_height))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    // Leave the native macOS traffic lights unobstructed.
                    .pl(px(if cfg!(target_os = "macos") {
                        MEETING_TITLEBAR_CONTENT_LEFT_INSET_MACOS_POINTS
                    } else {
                        12.
                    }))
                    .pr(px(12.))
                    .bg(rgb(t.meeting_titlebar_background()))
                    .when(window_corners.top_left, |titlebar| {
                        titlebar.rounded_tl(window_corner_radius)
                    })
                    .when(window_corners.top_right, |titlebar| {
                        titlebar.rounded_tr(window_corner_radius)
                    })
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            if this.dismiss_overlay_menus() {
                                cx.notify();
                            }
                        }),
                    )
                    .child(
                        div()
                            .min_w(px(0.))
                            .flex_grow(1.)
                            .text_size(px(13.))
                            .line_height(px(16.))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(rgb(t.meeting_primary_text()))
                            .truncate()
                            .when(
                                cfg!(any(target_os = "macos", target_os = "linux")),
                                |title| {
                                    title
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(Self::titlebar_mouse_down),
                                        )
                                        .on_mouse_move(cx.listener(Self::titlebar_mouse_move))
                                        .on_mouse_up(
                                            MouseButton::Left,
                                            cx.listener(Self::titlebar_mouse_up),
                                        )
                                        .on_mouse_up_out(
                                            MouseButton::Left,
                                            cx.listener(Self::titlebar_mouse_up),
                                        )
                                },
                            )
                            .child(title),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(MEETING_TITLEBAR_CONTENT_GAP_PHYSICAL / scale_factor))
                            .child(self.titlebar_more_button(scale_factor, cx))
                            .child(self.authenticated_user_avatar(
                                MEETING_TITLEBAR_PROFILE_SIZE_PHYSICAL / scale_factor,
                            )),
                    )
                    .when(linux_client_titlebar, |bar| {
                        bar.child(client_window_controls(
                            t,
                            self.locale,
                            window,
                            cx.listener(|this, _, _, cx| {
                                this.dispatch(MeetingLiveAction::Leave, cx)
                            }),
                        ))
                    })
                    .into_any_element()
            } else {
                div().size_0().into_any_element()
            })
            .child(
                div()
                    .id("meeting-live-toolbar")
                    .w_full()
                    .h(px(toolbar_height))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(12.))
                    .border_b_1()
                    .border_color(rgb(t.meeting_toolbar_divider()))
                    .bg(rgb(t.meeting_toolbar_background()))
                    .when(window_corners.bottom_left, |toolbar| {
                        toolbar.rounded_bl(window_corner_radius)
                    })
                    .when(window_corners.bottom_right, |toolbar| {
                        toolbar.rounded_br(window_corner_radius)
                    })
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            if this.dismiss_overlay_menus() {
                                cx.notify();
                            }
                        }),
                    )
                    .child(
                        div()
                            .flex_grow(1.)
                            .min_w(px(0.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(fluent_icon(
                                "ShieldCheckmarkRegular",
                                if t.is_dark { "dark" } else { "light" },
                                toolbar_status_icon_size,
                            ))
                            .child(fluent_icon(
                                "SparkleRegular",
                                if t.is_dark { "muted" } else { "dark" },
                                toolbar_status_icon_size * (16. / 18.),
                            ))
                            .child(
                                div()
                                    .w(px(82.))
                                    .flex_none()
                                    .text_size(px(toolbar_timer_font_size))
                                    .line_height(px(toolbar_timer_font_size * 1.25))
                                    .text_color(rgb(t.meeting_primary_text()))
                                    .child(elapsed_clock.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(1.))
                            .child(self.toolbar_button(
                                if self.microphone_on {
                                    "MicRegular"
                                } else {
                                    "MicOffRegular"
                                },
                                "meeting.toolbarMicrophone",
                                "Microfone",
                                self.microphone_on,
                                self.call_state == "connected",
                                toolbar_control_height,
                                toolbar_icon_size,
                                cx,
                            ))
                            .child(self.device_chevron(
                                "meeting-microphone-device-chevron",
                                MeetingPopup::Audio,
                                toolbar_control_height,
                                cx,
                            ))
                            .child(self.toolbar_button(
                                if self.camera_on {
                                    "VideoRegular"
                                } else {
                                    "VideoOffRegular"
                                },
                                "meeting.toolbarCamera",
                                "Câmera",
                                self.camera_on,
                                self.call_state == "connected",
                                toolbar_control_height,
                                toolbar_icon_size,
                                cx,
                            ))
                            .child(self.device_chevron(
                                "meeting-camera-device-chevron",
                                MeetingPopup::Video,
                                toolbar_control_height,
                                cx,
                            ))
                            .child(self.toolbar_button(
                                "ShareScreenStartRegular",
                                "meeting.share",
                                "Compartilhar",
                                self.screen_share_active,
                                self.call_state == "connected",
                                toolbar_control_height,
                                toolbar_icon_size,
                                cx,
                            ))
                            .child(
                                div()
                                    .w(px(1.))
                                    .h(px((toolbar_height - 16.).max(1.)))
                                    .mx(px(5.))
                                    .bg(rgb(t.meeting_toolbar_divider())),
                            )
                            .child(self.toolbar_button(
                                "EmojiAddRegular",
                                "meeting.react",
                                "Reagir",
                                false,
                                true,
                                toolbar_control_height,
                                toolbar_icon_size,
                                cx,
                            ))
                            .child(self.toolbar_button(
                                "ChatRegular",
                                "meeting.toolbarChatShort",
                                "Chat",
                                panel == MeetingPanel::Chat,
                                true,
                                toolbar_control_height,
                                toolbar_icon_size,
                                cx,
                            ))
                            .child(self.toolbar_button(
                                "PeopleTeamRegular",
                                "meeting.people",
                                "Pessoas",
                                panel == MeetingPanel::People,
                                true,
                                toolbar_control_height,
                                toolbar_icon_size,
                                cx,
                            ))
                            .child(self.toolbar_button(
                                "ShieldSettingsRegular",
                                "meeting.toolbarControlsShort",
                                "Controls",
                                self.active_popup == MeetingPopup::Controls,
                                true,
                                toolbar_control_height,
                                toolbar_icon_size,
                                cx,
                            ))
                            .child(self.toolbar_button(
                                "MoreHorizontalRegular",
                                "meeting.more",
                                "Mais",
                                self.active_popup == MeetingPopup::More,
                                true,
                                toolbar_control_height,
                                toolbar_icon_size,
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .flex_grow(1.)
                            .min_w(px(0.))
                            .flex()
                            .items_center()
                            .justify_end()
                            .pl(px(8.))
                            .child(
                                div()
                                    .id("meeting-live-leave-group")
                                    .h(px(toolbar_control_height))
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .rounded_sm()
                                    .hover(|style| style.bg(rgb(t.meeting_leave_main_hover())))
                                    .child(
                                        div()
                                            .id("meeting-live-leave")
                                            .w(px(54.))
                                            .h(px(toolbar_control_height))
                                            .flex()
                                            .flex_col()
                                            .items_center()
                                            .justify_center()
                                            .gap(px(meeting_layout::TOOLBAR_VERTICAL_GAP_POINTS))
                                            .cursor_pointer()
                                            .on_mouse_up(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    this.dispatch(MeetingLiveAction::Leave, cx);
                                                }),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .h(px(toolbar_icon_size))
                                                    .flex_none()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(fluent_icon(
                                                        "CallEndRegular",
                                                        "danger",
                                                        toolbar_icon_size,
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .px(px(1.))
                                                    .text_center()
                                                    .text_size(px(toolbar_label_size))
                                                    .line_height(px(toolbar_label_line_height))
                                                    .font_weight(FontWeight::NORMAL)
                                                    .whitespace_nowrap()
                                                    .text_color(rgb(t.meeting_primary_text()))
                                                    .child(tr(
                                                        self.locale,
                                                        "meeting.leaveShort",
                                                        "Sair",
                                                    )),
                                            ),
                                    )
                                    .child(self.leave_chevron(toolbar_control_height, cx)),
                            ),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex_grow(1.)
                    .min_h(px(0.))
                    .w_full()
                    .flex()
                    .bg(rgb(t.meeting_content_background()))
                    .child(
                        div()
                            .relative()
                            .flex_grow(1.)
                            .min_w(px(0.))
                            .min_h(px(0.))
                            .h_full()
                            .flex()
                            .bg(rgb(t.meeting_content_background()))
                            .child(meeting_stage)
                            .child(
                                if matches!(panel, MeetingPanel::None | MeetingPanel::People) {
                                    div()
                                } else {
                                    self.panel_view(panel, cx)
                                },
                            ),
                    )
                    .when(panel == MeetingPanel::People, |row| {
                        row.child(self.participants_panel_view(window, people_panel_width, cx))
                    })
                    .child(self.popup_overlay(window_width, titlebar_height, cx))
                    .child(if self.screen_source_picker_open {
                        self.screen_source_picker(cx).into_any_element()
                    } else {
                        div().into_any_element()
                    })
                    .child(if let Some(person) = lobby_participant {
                        self.lobby_notification(&person, scale_factor, window_width, cx)
                    } else {
                        div().into_any_element()
                    }),
            )
            .child(if self.call_issue.is_empty() {
                div().into_any_element()
            } else {
                div()
                    .absolute()
                    .top(px(titlebar_height + toolbar_height + 12.))
                    .left(px(12.))
                    .right(px(12.))
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .max_w(px(560.))
                            .px(px(14.))
                            .py(px(9.))
                            .rounded_sm()
                            .border_1()
                            .border_color(rgb(t.meeting_toolbar_divider()))
                            .bg(rgb(t.surface2))
                            .text_size(px(13.))
                            .text_color(rgb(t.danger))
                            .child(localize_backend_text(self.locale, &self.call_issue)),
                    )
                    .into_any_element()
            })
            .child(if muted_speech_detected {
                div()
                    .id("meeting-live-muted-speech-warning")
                    .absolute()
                    .top(px(titlebar_height + toolbar_height + 12.))
                    .left(px(12.))
                    .right(px(12.))
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .max_w(px(520.))
                            .px(px(14.))
                            .py(px(10.))
                            .flex()
                            .items_center()
                            .gap(px(9.))
                            .rounded_sm()
                            .border_1()
                            .border_color(rgb(t.meeting_toolbar_divider()))
                            .bg(rgb(t.surface2))
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(t.meeting_primary_text()))
                            .child(fluent_icon("MicOffRegular", "danger", 16.))
                            .child(tr(
                                self.locale,
                                "meeting.speakingWhileMuted",
                                "Você está falando com o microfone mudo.",
                            )),
                    )
                    .into_any_element()
            } else {
                div().into_any_element()
            })
            .child(if self.invite_open {
                self.invite_dialog(window, cx)
            } else {
                div().into_any_element()
            })
            .with_animation(
                ("meeting-live-enter", self.live_entry_generation),
                Animation::new(Duration::from_millis(180))
                    .with_easing(|delta| 1.0 - (1.0 - delta).powi(3)),
                |element, delta| element.opacity(delta),
            )
            .into_any_element()
    }
}

impl MeetingLive {
    pub(crate) fn modal_stack_ids(&self) -> Vec<crate::ui::shared::ModalId> {
        use crate::ui::shared::ModalId;

        let mut active = Vec::with_capacity(2);
        if self.screen_source_picker_open {
            active.push(ModalId::MeetingScreenSource);
        }
        if self.invite_open {
            active.push(ModalId::MeetingInvite);
        }
        active
    }

    pub(crate) fn dismiss_modal(&mut self, id: crate::ui::shared::ModalId, cx: &mut Context<Self>) {
        match id {
            crate::ui::shared::ModalId::MeetingInvite => self.close_invite_dialog(cx),
            crate::ui::shared::ModalId::MeetingScreenSource => {
                self.close_screen_source_picker();
                cx.notify();
            }
            _ => {}
        }
    }

    fn invite_dialog(&self, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let width = (window.bounds().size.width / px(1.) - 32.).clamp(280., 420.);
        let title = if self.invite_people_view {
            tr(
                self.locale,
                "meeting.invitePeopleSearchTitle",
                "Adicionar participantes",
            )
        } else {
            tr(
                self.locale,
                "meeting.invitePeopleTitle",
                "Convide pessoas a se juntarem a você",
            )
        };
        let header = div()
            .flex()
            .items_start()
            .gap(px(12.))
            .px(px(20.))
            .pt(px(20.))
            .pb(px(16.))
            .child(if self.invite_people_view {
                div()
                    .id("meeting-invite-back")
                    .size(px(32.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .text_color(rgb(t.muted))
                    .hover(|style| style.bg(rgb(t.surface2)).text_color(rgb(t.text)))
                    .cursor_pointer()
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.invite_people_view = false;
                            this.invite_feedback = InviteFeedbackState::None;
                            cx.notify();
                        }),
                    )
                    .child(fluent_icon("ArrowLeftRegular", "light", 18.))
                    .into_any_element()
            } else {
                div().size_0().into_any_element()
            })
            .child(
                div()
                    .min_w(px(0.))
                    .flex_grow(1.)
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(18.))
                            .line_height(px(24.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(t.text))
                            .child(title),
                    )
                    .when(!self.invite_people_view, |header| {
                        header.child(
                            div()
                                .text_size(px(14.))
                                .line_height(px(20.))
                                .text_color(rgb(t.muted))
                                .child(tr(
                                    self.locale,
                                    "meeting.invitePeopleDescription",
                                    "Copie e compartilhe o link para convidar alguém.",
                                )),
                        )
                    }),
            )
            .child(
                div()
                    .id("meeting-invite-close")
                    .size(px(32.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .text_color(rgb(t.muted))
                    .hover(|style| style.bg(rgb(t.surface2)).text_color(rgb(t.text)))
                    .cursor_pointer()
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.close_invite_dialog(cx);
                        }),
                    )
                    .child(fluent_icon("DismissRegular", "light", 19.)),
            );

        let content = if self.invite_people_view {
            self.invite_people_content(window, cx)
        } else {
            self.invite_actions_content(cx)
        };
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .p(px(16.))
            .bg(crate::ui::shared::modal_backdrop_color(self.theme))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.close_invite_dialog(cx);
                }),
            )
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.close_invite_dialog(cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .id("meeting-invite-dialog")
                    .w(px(width))
                    .max_h(px(620.))
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .rounded(px(crate::ui::shared::MODAL_RADIUS))
                    .border_1()
                    .border_color(rgb(crate::ui::shared::modal_border_color(t)))
                    .bg(crate::ui::shared::modal_surface_color(t))
                    .text_color(rgb(t.text))
                    .shadow(crate::ui::shared::modal_shadow(t))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(header)
                    .child(content),
            )
            .into_any_element()
    }

    fn invite_actions_content(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let copy_icon = if self.invite_feedback == InviteFeedbackState::Copied {
            "CheckmarkRegular"
        } else {
            "LinkRegular"
        };
        let feedback = match self.invite_feedback {
            InviteFeedbackState::Copied => Some((
                tr(
                    self.locale,
                    "meeting.inviteCopied",
                    "Link da reunião copiado.",
                ),
                t.success,
            )),
            InviteFeedbackState::CopyFailed => Some((
                tr(
                    self.locale,
                    "meeting.inviteCopyFailed",
                    "Não foi possível copiar o link da reunião.",
                ),
                t.danger,
            )),
            InviteFeedbackState::EmailFailed => Some((
                tr(
                    self.locale,
                    "meeting.inviteEmailFailed",
                    "Não foi possível abrir o aplicativo de email padrão.",
                ),
                t.danger,
            )),
            InviteFeedbackState::None => None,
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(px(20.))
            .pb(px(20.))
            .child(self.invite_action_button(
                "meeting-invite-copy-link",
                copy_icon,
                tr(
                    self.locale,
                    "meeting.inviteCopyLink",
                    "Copiar link da reunião",
                ),
                cx.listener(|this, _, _, cx| this.copy_meeting_link(cx)),
            ))
            .child(self.invite_action_button(
                "meeting-invite-add-participants",
                "PersonAddRegular",
                tr(
                    self.locale,
                    "meeting.inviteAddParticipants",
                    "Adicionar participantes",
                ),
                cx.listener(|this, _, _, cx| this.open_invite_people(cx)),
            ))
            .child(self.invite_action_button(
                "meeting-invite-share-email",
                "MailRegular",
                tr(
                    self.locale,
                    "meeting.inviteShareEmail",
                    "Compartilhar via email padrão",
                ),
                cx.listener(|this, _, _, cx| this.share_meeting_by_email(cx)),
            ))
            .when_some(feedback, |content, (message, color)| {
                content.child(
                    div()
                        .pt(px(4.))
                        .text_size(px(13.))
                        .text_color(rgb(color))
                        .child(message),
                )
            })
            .into_any_element()
    }

    fn invite_action_button(
        &self,
        id: &'static str,
        icon: &'static str,
        label: gpui::SharedString,
        on_click: impl Fn(&gpui::MouseUpEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> gpui::AnyElement {
        let t = self.theme;
        div()
            .id(id)
            .w_full()
            .h(px(48.))
            .flex()
            .items_center()
            .gap(px(16.))
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(t.color_rgb("line")))
            .bg(t.color("transparent"))
            .px(px(16.))
            .text_size(px(14.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(t.text))
            .hover(|style| style.bg(rgb(t.surface2)))
            .cursor_pointer()
            .on_mouse_up(MouseButton::Left, on_click)
            .child(fluent_icon(icon, "light", 19.))
            .child(label)
            .into_any_element()
    }

    fn invite_people_content(&self, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let points = |value: f32| value;
        let query_len = self.invite_search_query.trim().chars().count();
        let hint = if query_len < 2 {
            tr(
                self.locale,
                "meeting.invitePeopleSearchHint",
                "Digite pelo menos 2 caracteres para pesquisar no diretório.",
            )
        } else if self.invite_searching {
            tr(
                self.locale,
                "meeting.invitePeopleSearching",
                "Pesquisando pessoas…",
            )
        } else if self.invite_search_failed {
            tr(
                self.locale,
                "meeting.invitePeopleSearchFailed",
                "Não foi possível pesquisar pessoas no diretório.",
            )
        } else {
            "".into()
        };
        let rows = self
            .invite_search_results
            .iter()
            .cloned()
            .map(|person| self.invite_person_row(person, cx))
            .collect::<Vec<_>>();
        let search_input = self
            .invite_search_input
            .clone()
            .map(|input| {
                let focused = input.read(cx).is_focused(window);
                div()
                    .relative()
                    .w_full()
                    .h(px(points(44.)))
                    .child(input)
                    .child(
                        div()
                            .absolute()
                            .top(px(0.))
                            .right(px(points(10.)))
                            .h(px(points(44.)))
                            .flex()
                            .items_center()
                            .child(fluent_icon(
                                "SearchRegular",
                                if focused { "brand" } else { "muted" },
                                points(20.),
                            )),
                    )
                    .child(if focused {
                        div()
                            .absolute()
                            .left(px(points(1.)))
                            .right(px(points(1.)))
                            .bottom(px(points(0.)))
                            .h(px(points(2.)))
                            .bg(rgb(t.meeting_active_accent()))
                    } else {
                        div()
                    })
                    .into_any_element()
            })
            .unwrap_or_else(|| div().h(px(points(44.))).into_any_element());
        let selected_names = self
            .invite_selected_people
            .iter()
            .map(|person| {
                person
                    .display_name
                    .as_deref()
                    .filter(|name| !name.trim().is_empty())
                    .or(person.mail.as_deref())
                    .or(person.user_principal_name.as_deref())
                    .unwrap_or_default()
                    .to_owned()
            })
            .collect::<Vec<_>>()
            .join(", ");
        let selected_feedback = if !selected_names.is_empty() {
            div()
                .mt(px(12.))
                .text_size(px(11.))
                .text_color(rgb(t.muted))
                .child(format!(
                    "{}: {selected_names}",
                    tr(self.locale, "meeting.invitePeopleSelected", "Selecionadas")
                ))
                .into_any_element()
        } else {
            div().into_any_element()
        };
        let status = match self.invite_submission {
            InviteSubmissionState::Idle => div().into_any_element(),
            InviteSubmissionState::Pending => div()
                .mt(px(12.))
                .text_size(px(13.))
                .text_color(rgb(t.muted))
                .child(tr(
                    self.locale,
                    "meeting.invitePeopleAdding",
                    "Enviando convite…",
                ))
                .into_any_element(),
            InviteSubmissionState::Success => div()
                .mt(px(12.))
                .text_size(px(13.))
                .text_color(rgb(t.success))
                .child(tr(
                    self.locale,
                    "meeting.invitePeopleSent",
                    "Solicitação de convite enviada à reunião.",
                ))
                .into_any_element(),
            InviteSubmissionState::Failed => div()
                .mt(px(12.))
                .text_size(px(13.))
                .text_color(rgb(t.danger))
                .child(tr(
                    self.locale,
                    "meeting.invitePeopleFailed",
                    "Não foi possível adicionar as pessoas à reunião.",
                ))
                .into_any_element(),
        };
        let empty_state = if self.invite_did_search
            && !self.invite_searching
            && !self.invite_search_failed
            && self.invite_search_results.is_empty()
        {
            div()
                .px(px(12.))
                .py(px(16.))
                .text_size(px(13.))
                .text_color(rgb(t.muted))
                .child(tr(
                    self.locale,
                    "meeting.invitePeopleEmpty",
                    "Nenhuma pessoa encontrada.",
                ))
                .into_any_element()
        } else {
            div().into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .px(px(24.))
            .pb(px(24.))
            .child(search_input)
            .child(
                div()
                    .mt(px(8.))
                    .mb(px(8.))
                    .text_size(px(11.))
                    .text_color(rgb(if self.invite_search_failed {
                        t.danger
                    } else {
                        t.muted
                    }))
                    .child(hint),
            )
            .child(
                div()
                    .id("meeting-invite-people-list")
                    .max_h(px(208.))
                    .overflow_y_scroll()
                    .rounded(px(8.))
                    .children(rows)
                    .child(empty_state),
            )
            .child(selected_feedback)
            .child(status)
            .child(
                div().mt(px(20.)).flex().justify_end().child(
                    div()
                        .id("meeting-invite-submit")
                        .h(px(40.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded(px(8.))
                        .bg(rgb(t.brand))
                        .px(px(16.))
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(t.color_rgb("textOnAccent")))
                        .when(
                            !self.invite_selected_people.is_empty()
                                && self.invite_submission != InviteSubmissionState::Pending,
                            |button| {
                                button
                                    .hover(|style| style.bg(rgb(t.brand_bright)))
                                    .cursor_pointer()
                            },
                        )
                        .when(
                            self.invite_selected_people.is_empty()
                                || self.invite_submission == InviteSubmissionState::Pending,
                            |button| button.opacity(0.5),
                        )
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| this.submit_invite_people(cx)),
                        )
                        .child(tr(
                            self.locale,
                            "meeting.invitePeopleAddSelected",
                            "Adicionar à reunião",
                        )),
                ),
            )
            .into_any_element()
    }

    fn invite_person_row(
        &self,
        person: DirectoryPerson,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        let locale = self.locale;
        let selected = self
            .invite_selected_people
            .iter()
            .any(|selected| selected.id == person.id);
        let name = person
            .display_name
            .as_deref()
            .filter(|name| !name.trim().is_empty())
            .or(person.mail.as_deref())
            .or(person.user_principal_name.as_deref())
            .unwrap_or_default()
            .to_owned();
        let initials = meeting_user_initials(&name);
        let address = person
            .mail
            .as_deref()
            .or(person.user_principal_name.as_deref())
            .unwrap_or_default()
            .to_owned();
        let highlighted_name = directory_name_highlight(&name, &self.invite_search_query)
            .map_or_else(
                || StyledText::new(name.clone()),
                |range| {
                    StyledText::new(name.clone()).with_highlights([(
                        range,
                        HighlightStyle {
                            background_color: Some(rgb(t.meeting_active_accent()).into()),
                            color: Some(rgb(t.color_rgb("textOnAccent")).into()),
                            ..HighlightStyle::default()
                        },
                    )])
                },
            );
        let person_for_click = person.clone();
        let person_id_for_actions = person.id.clone();
        let person_group = format!("meeting-invite-person-row-{}", person.id);
        let action_menu_open = self.directory_actions_open_for.as_deref() == Some(&person.id);
        let can_show_meeting_actions = self.active_panel == MeetingPanel::People;
        let compact_sidebar = can_show_meeting_actions && !self.invite_open;
        let (avatar_size, avatar_font_size, row_height, row_gap, row_vertical_padding) =
            if compact_sidebar {
                (32., 12., 48., 10., 4.)
            } else {
                (44., 14., 64., 14., 8.)
            };
        let avatar_image = person.image_url.as_deref().and_then(avatar_image_source);
        let presence = person.presence.as_deref().and_then(|presence| {
            let normalized = presence.trim();
            (!normalized.is_empty() && !normalized.eq_ignore_ascii_case("unknown"))
                .then(|| normalized.to_owned())
        });
        let mut avatar = div()
            .size(px(avatar_size))
            .flex_none()
            .relative()
            .overflow_hidden()
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(if selected { t.brand } else { t.surface2 }))
            .text_size(px(avatar_font_size))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(if selected {
                t.color_rgb("textOnAccent")
            } else {
                t.muted
            }))
            .child(initials.clone());
        if let Some(image) = avatar_image {
            avatar = avatar.child(
                img(image)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .rounded_full()
                    .object_fit(ObjectFit::Cover)
                    .with_fallback(move || {
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(avatar_font_size))
                            .font_weight(if compact_sidebar {
                                FontWeight::NORMAL
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(rgb(if selected {
                                t.color_rgb("textOnAccent")
                            } else {
                                t.muted
                            }))
                            .child(initials.clone())
                            .into_any_element()
                    }),
            );
        }
        if let Some(presence) = presence {
            avatar = avatar.child(
                avatar_presence_badge(
                    t,
                    &presence,
                    PresenceBadgeVariant::MeetingParticipant {
                        compact: compact_sidebar,
                    },
                    t.meeting_participants_panel_background(),
                )
                .absolute()
                .right(px(0.))
                .bottom(px(0.)),
            );
        }
        let row = div()
            .id(format!("meeting-invite-person-{}", person.id))
            .group(person_group.clone())
            .w_full()
            .min_h(px(row_height))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(row_gap))
            .rounded(px(6.))
            .px(px(12.))
            .py(px(row_vertical_padding))
            .hover(|style| style.bg(rgb(t.surface2)))
            .cursor_pointer()
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.toggle_invite_person(person_for_click.clone(), cx)
                }),
            )
            .child(avatar)
            .child(
                div()
                    .min_w(px(0.))
                    .flex_grow(1.)
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(px(if compact_sidebar { 14. } else { 16. }))
                            .font_weight(if compact_sidebar {
                                FontWeight::NORMAL
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(rgb(t.text))
                            .truncate()
                            .child(highlighted_name),
                    )
                    .when(!address.is_empty(), |row| {
                        row.child(
                            div()
                                .text_size(px(if compact_sidebar { 12. } else { 13. }))
                                .text_color(rgb(t.muted))
                                .truncate()
                                .child(address),
                        )
                    }),
            )
            .when(selected, |row| {
                row.child(fluent_icon(
                    "CheckmarkRegular",
                    "brand",
                    if compact_sidebar { 16. } else { 20. },
                ))
            })
            .when(can_show_meeting_actions, |row| {
                let action_id = person_id_for_actions.clone();
                row.child(
                    div()
                        .id(format!("meeting-invite-person-actions-{}", person.id))
                        .size(px(if compact_sidebar { 28. } else { 36. }))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .text_color(rgb(t.muted))
                        .invisible()
                        .group_hover(person_group.clone(), |style| style.visible())
                        .when(action_menu_open, |button| button.visible())
                        .hover(|style| {
                            style
                                .bg(rgb(t.meeting_control_hover()))
                                .text_color(rgb(t.meeting_primary_text()))
                        })
                        .cursor_pointer()
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.toggle_directory_person_actions(&action_id, cx);
                                cx.stop_propagation();
                            }),
                        )
                        .child(fluent_icon(
                            "MoreHorizontalRegular",
                            if t.is_dark { "light" } else { "dark" },
                            if compact_sidebar { 16. } else { 20. },
                        )),
                )
            });
        div()
            .relative()
            .w_full()
            .flex_none()
            .child(row)
            .when(action_menu_open && can_show_meeting_actions, |row| {
                let request_person = person.clone();
                let request_join = div()
                    .id(format!("meeting-invite-request-{}", person.id))
                    .w_full()
                    .min_h(px(40.))
                    .flex()
                    .items_center()
                    .px(px(12.))
                    .rounded(px(4.))
                    .text_size(px(15.))
                    .text_color(rgb(t.meeting_primary_text()))
                    .hover(|style| style.bg(rgb(t.meeting_control_hover())))
                    .cursor_pointer()
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.request_directory_person(request_person.clone(), cx);
                            cx.stop_propagation();
                        }),
                    )
                    .child(tr(
                        self.locale,
                        "meeting.requestJoin",
                        "Solicitar para ingressar",
                    ));
                let consult_merge = div()
                    .id(format!("meeting-invite-consult-merge-{}", person.id))
                    .w_full()
                    .min_h(px(40.))
                    .flex()
                    .items_center()
                    .px(px(12.))
                    .rounded(px(4.))
                    .text_size(px(15.))
                    .text_color(rgb(t.meeting_secondary_text()))
                    .opacity(0.55)
                    .tooltip(move |_, cx| {
                        cx.new(|_| {
                            crate::ui::shared::StyledToolTip::new(
                                t,
                                tr(
                                    locale,
                                    "meeting.consultativeCallUnavailable",
                                    "Chamadas consultivas/PSTN ainda não estão disponíveis neste cliente.",
                                ),
                            )
                        })
                        .into()
                    })
                    .child(tr(
                        self.locale,
                        "meeting.consultMerge",
                        "Consultar e mesclar",
                    ));
                row.child(
                    div()
                        .absolute()
                    .top(px(if compact_sidebar { 40. } else { 48. }))
                        .right(px(8.))
                        .w(px(236.))
                        .p(px(6.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(rgb(t.meeting_toolbar_divider()))
                        .bg(rgb(t.meeting_toolbar_background()))
                        .shadow(crate::ui::shared::floating_surface_shadow())
                        .child(request_join)
                        .child(consult_merge),
                )
            })
            .into_any_element()
    }

    fn screen_source_picker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let sources = self
            .screen_sources
            .iter()
            .filter(|source| {
                source.available
                    && matches!(
                        source.kind,
                        ScreenShareSourceKind::Display | ScreenShareSourceKind::Window
                    )
            })
            .cloned()
            .map(|source| self.screen_source_row(source, cx))
            .collect::<Vec<_>>();
        let content = if self.screen_source_picker_loading {
            div()
                .p(px(16.))
                .text_color(rgb(t.muted))
                .child(tr(
                    self.locale,
                    "meeting.searchingScreenSources",
                    "Procurando telas e janelas disponíveis…",
                ))
                .into_any_element()
        } else if !self.screen_source_picker_issue.is_empty() {
            div()
                .p(px(16.))
                .text_color(rgb(t.danger))
                .child(self.screen_source_picker_issue.clone())
                .into_any_element()
        } else if sources.is_empty() {
            div()
                .p(px(16.))
                .text_color(rgb(t.muted))
                .child(tr(
                    self.locale,
                    "meeting.noShareSources",
                    "Nenhuma tela ou janela disponível.",
                ))
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .children(sources)
                .into_any_element()
        };
        let stop_button = if self.screen_share_active {
            div()
                .w_full()
                .p(px(10.))
                .rounded_sm()
                .bg(rgb(t.surface2))
                .text_color(rgb(t.text))
                .cursor_pointer()
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.screen_source_picker_open = false;
                        this.dispatch(MeetingLiveAction::StopScreenShare, cx);
                    }),
                )
                .child(tr(
                    self.locale,
                    "meeting.stopScreenShare",
                    "Parar compartilhamento",
                ))
                .into_any_element()
        } else {
            div().into_any_element()
        };

        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::ui::shared::modal_backdrop_color(self.theme))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.screen_source_picker_open = false;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .w(px(440.))
                    .max_h(px(560.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .p(px(16.))
                    .rounded(px(crate::ui::shared::MODAL_RADIUS))
                    .border_1()
                    .border_color(rgb(crate::ui::shared::modal_border_color(t)))
                    .bg(crate::ui::shared::modal_surface_color(t))
                    .shadow(crate::ui::shared::modal_shadow(t))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_size(px(16.))
                            .text_color(rgb(t.text))
                            .child(tr(
                                self.locale,
                                "meeting.shareScreenOrWindow",
                                "Compartilhar tela ou janela",
                            ))
                            .child(
                                div()
                                    .px(px(8.))
                                    .cursor_pointer()
                                    .on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.screen_source_picker_open = false;
                                            cx.notify();
                                        }),
                                    )
                                    .child("×"),
                            ),
                    )
                    .child(stop_button)
                    .child(content),
            )
    }

    fn screen_source_row(
        &self,
        source: ScreenShareSourceInfo,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let id = source.id.clone();
        let kind = source.kind;
        div()
            .id(format!("meeting-screen-source-{}", source.id))
            .w_full()
            .p(px(10.))
            .rounded_sm()
            .bg(rgb(self.theme.surface2))
            .hover(|style| style.bg(rgb(self.theme.surface)))
            .cursor_pointer()
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.screen_source_picker_open = false;
                    this.dispatch(
                        MeetingLiveAction::SelectScreenShareSource {
                            id: id.clone(),
                            kind,
                        },
                        cx,
                    );
                }),
            )
            .child(source.name)
            .into_any_element()
    }

    fn lobby_notification(
        &self,
        participant: &MeetingParticipant,
        scale_factor: f32,
        window_width: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        let scale = scale_factor.max(1.);
        let card_width = (436. / scale).min((window_width - 24. / scale).max(0.));
        let card_left = ((window_width - card_width) / 2.).max(0.);
        let participant_id = participant.id.clone();
        let admission_participant_id = participant_id.clone();
        let denial_participant_id = participant_id.clone();
        let information_participant_id = participant_id.clone();
        let admission_pending = self.admission_pending.contains(&participant_id);
        let admission_confirming = self.admission_confirming.contains(&participant_id);
        let denial_pending = self.denial_pending.contains(&participant_id);
        let denial_confirming = self.denial_confirming.contains(&participant_id);
        let identity_unverified =
            participant.identity_trust == ParticipantIdentityTrust::Unverified;
        let information_open =
            self.lobby_information_participant.as_deref() == Some(participant_id.as_str());
        let notifications_silenced = self.lobby_notifications_silenced;
        let identity_detail = match participant.identity_trust {
            ParticipantIdentityTrust::Unverified => tr(
                self.locale,
                "meeting.lobbyIdentityDetailUnverified",
                "A sessão marcou esta identidade como não verificada.",
            ),
            ParticipantIdentityTrust::Familiar => tr(
                self.locale,
                "meeting.lobbyIdentityDetailFamiliar",
                "A sessão classificou esta identidade como familiar.",
            ),
            ParticipantIdentityTrust::Unfamiliar => tr(
                self.locale,
                "meeting.lobbyIdentityDetailUnfamiliar",
                "A sessão classificou esta identidade como não familiar.",
            ),
            ParticipantIdentityTrust::Guest => tr(
                self.locale,
                "meeting.lobbyIdentityDetailGuest",
                "A sessão classificou esta pessoa como convidada.",
            ),
            ParticipantIdentityTrust::EmailVerified => tr(
                self.locale,
                "meeting.lobbyIdentityDetailEmailVerified",
                "A sessão informa que o email associado foi verificado.",
            ),
            ParticipantIdentityTrust::Unknown => tr(
                self.locale,
                "meeting.lobbyIdentityDetailUnknown",
                "A sessão não forneceu mais informações de identidade para esta solicitação.",
            ),
        };
        let admit_label = if admission_pending {
            if admission_confirming {
                tr(
                    self.locale,
                    "meeting.admissionWaitingConfirmationShort",
                    "Aguardando…",
                )
            } else {
                tr(
                    self.locale,
                    "meeting.admissionSending",
                    "Enviando solicitação…",
                )
            }
        } else {
            tr(self.locale, "meeting.admitParticipant", "Admitir")
        };
        let deny_label = if denial_pending {
            if denial_confirming {
                tr(
                    self.locale,
                    "meeting.denialWaitingConfirmationShort",
                    "Aguardando…",
                )
            } else {
                tr(self.locale, "meeting.denyingParticipant", "Negando…")
            }
        } else {
            tr(self.locale, "meeting.denyParticipant", "Negar")
        };
        let silence_tooltip = if notifications_silenced {
            tr(
                self.locale,
                "meeting.lobbyUnmuteNotifications",
                "Reativar notificações do lobby",
            )
        } else {
            tr(
                self.locale,
                "meeting.lobbyMuteNotifications",
                "Silenciar notificações do lobby",
            )
        };
        let dismiss_tooltip = tr(
            self.locale,
            "meeting.lobbyDismissNotification",
            "Dispensar notificação; a pessoa continua no lobby",
        );

        div()
            .id("meeting-lobby-notification")
            .absolute()
            .top(px(16. / scale))
            .left(px(card_left))
            .w(px(card_width))
            .min_h(px(194. / scale))
            .flex()
            .flex_col()
            .justify_between()
            .gap(px(8. / scale))
            .p(px(17. / scale))
            .rounded(px(11. / scale))
            .border_1()
            .border_color(rgb(t.meeting_lobby_card_border()))
            .bg(rgb(t.meeting_lobby_card_background()))
            .text_color(rgb(t.meeting_primary_text()))
            .shadow(crate::ui::shared::floating_surface_shadow())
            .child(
                div()
                    .h(px(22. / scale))
                    .flex()
                    .items_center()
                    .gap(px(7. / scale))
                    .child(fluent_icon(
                        "PeopleTeamRegular",
                        if t.is_dark { "light" } else { "dark" },
                        18. / scale,
                    ))
                    .child(
                        div()
                            .flex_grow(1.)
                            .min_w(px(0.))
                            .text_size(px(14. / scale))
                            .line_height(px(18. / scale))
                            .font_weight(FontWeight::NORMAL)
                            .truncate()
                            .child(tr(
                                self.locale,
                                "meeting.lobbyNotificationTitle",
                                "Esperando no lobby",
                            )),
                    )
                    .child(
                        div()
                            .id("meeting-lobby-notification-silence")
                            .size(px(28. / scale))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .hover(|style| style.bg(rgb(t.meeting_control_hover())))
                            .cursor_pointer()
                            .tooltip(move |_, cx| {
                                cx.new(|_| {
                                    crate::ui::shared::StyledToolTip::new(
                                        t,
                                        silence_tooltip.clone(),
                                    )
                                })
                                .into()
                            })
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.toggle_lobby_notifications_silenced(cx)
                                }),
                            )
                            .child(fluent_icon(
                                if notifications_silenced {
                                    "AlertRegular"
                                } else {
                                    "AlertOffRegular"
                                },
                                if t.is_dark { "light" } else { "dark" },
                                17. / scale,
                            )),
                    )
                    .child(
                        div()
                            .id("meeting-lobby-notification-dismiss")
                            .size(px(28. / scale))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .hover(|style| style.bg(rgb(t.meeting_control_hover())))
                            .cursor_pointer()
                            .tooltip(move |_, cx| {
                                cx.new(|_| {
                                    crate::ui::shared::StyledToolTip::new(
                                        t,
                                        dismiss_tooltip.clone(),
                                    )
                                })
                                .into()
                            })
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.dismiss_lobby_notification(&participant_id, cx)
                                }),
                            )
                            .child(fluent_icon(
                                "DismissRegular",
                                if t.is_dark { "light" } else { "dark" },
                                17. / scale,
                            )),
                    ),
            )
            .child(
                div()
                    .min_h(px(24. / scale))
                    .flex()
                    .items_center()
                    .gap(px(6. / scale))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(14. / scale))
                            .line_height(px(19. / scale))
                            .text_color(rgb(t.muted))
                            .truncate()
                            .child(participant.name.clone()),
                    )
                    .child(if identity_unverified {
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(4. / scale))
                            .px(px(7. / scale))
                            .py(px(4. / scale))
                            .rounded(px(4. / scale))
                            .bg(rgb(t.color_rgb("textOnAccent")))
                            .text_size(px(12. / scale))
                            .line_height(px(15. / scale))
                            .text_color(rgb(t.color_rgb("appText")))
                            .child(fluent_icon("ShieldCheckmarkRegular", "dark", 14. / scale))
                            .child(tr(
                                self.locale,
                                "meeting.lobbyNotVerified",
                                "Não verificado",
                            ))
                            .into_any_element()
                    } else {
                        div().into_any_element()
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3. / scale))
                    .child(
                        div()
                            .id("meeting-lobby-more-information")
                            .text_size(px(13. / scale))
                            .line_height(px(18. / scale))
                            .text_color(rgb(t.meeting_lobby_link()))
                            .underline()
                            .hover(|style| style.opacity(0.85))
                            .cursor_pointer()
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.toggle_lobby_information(&information_participant_id, cx)
                                }),
                            )
                            .child(tr(
                                self.locale,
                                "meeting.lobbyMoreInformation",
                                "Mais informações",
                            )),
                    )
                    .when(information_open, |this| {
                        this.child(
                            div()
                                .text_size(px(11. / scale))
                                .line_height(px(14. / scale))
                                .text_color(rgb(t.muted))
                                .child(identity_detail),
                        )
                    }),
            )
            .when_some(
                self.denial_error
                    .clone()
                    .or_else(|| self.admission_error.clone()),
                |this, error| {
                    this.child(
                        div()
                            .text_size(px(11. / scale))
                            .line_height(px(14. / scale))
                            .text_color(rgb(t.danger))
                            .child(localize_backend_text(self.locale, &error)),
                    )
                },
            )
            .child(
                div()
                    .flex()
                    .gap(px(11. / scale))
                    .child(
                        div()
                            .id("meeting-lobby-deny")
                            .h(px(44. / scale))
                            .flex_1()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(5. / scale))
                            .border_1()
                            .border_color(rgb(t.meeting_lobby_card_border()))
                            .bg(t.color("transparent"))
                            .text_size(px(14. / scale))
                            .text_color(rgb(
                                if denial_pending
                                    || admission_pending
                                    || self.call_state != "connected"
                                {
                                    t.muted
                                } else {
                                    t.meeting_primary_text()
                                },
                            ))
                            .when(
                                !denial_pending
                                    && !admission_pending
                                    && self.call_state == "connected",
                                |this| {
                                    this.cursor_pointer()
                                        .hover(|style| style.bg(rgb(t.meeting_control_hover())))
                                },
                            )
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.request_denial(denial_participant_id.clone(), cx)
                                }),
                            )
                            .child(deny_label),
                    )
                    .child(
                        div()
                            .id("meeting-lobby-admit")
                            .h(px(44. / scale))
                            .flex_1()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(5. / scale))
                            .bg(rgb(t.meeting_lobby_primary_action()))
                            .text_size(px(14. / scale))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(t.color_rgb("textOnAccent")))
                            .when(
                                !admission_pending
                                    && !denial_pending
                                    && self.call_state == "connected",
                                |this| this.cursor_pointer().hover(|style| style.opacity(0.88)),
                            )
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.request_admission(admission_participant_id.clone(), cx)
                                }),
                            )
                            .child(admit_label),
                    ),
            )
            .into_any_element()
    }

    fn toolbar_button(
        &self,
        icon: &'static str,
        key: &'static str,
        fallback: &'static str,
        active: bool,
        enabled: bool,
        control_height: f32,
        icon_size: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.theme;
        let intent = match icon {
            "MicRegular" | "MicOffRegular" => 0,
            "VideoRegular" | "VideoOffRegular" => 1,
            "ShareAndroidRegular" | "ShareScreenStartRegular" => 2,
            "EmojiAddRegular" | "EmojiRegular" => 3,
            "ChatRegular" => 4,
            "PeopleRegular" | "PeopleTeamRegular" => 5,
            "OptionsRegular" | "ShieldSettingsRegular" => 6,
            _ => 7,
        };
        let width = match intent {
            0 => 58.,
            1 => 56.,
            2 => 76.,
            4 => 56.,
            5 => 58.,
            6 => 66.,
            7 => 48.,
            _ => 54.,
        };
        let label = tr(self.locale, key, fallback);
        let control_id = match intent {
            0 => "meeting-live-microphone",
            1 => "meeting-live-camera",
            2 => "meeting-live-share",
            3 => "meeting-live-reactions",
            4 => "meeting-live-chat",
            5 => "meeting-live-people",
            6 => "meeting-live-controls",
            _ => "meeting-live-more",
        };
        let icon_tone = if !enabled {
            "muted"
        } else if active {
            "brand"
        } else if t.is_dark {
            "dark"
        } else {
            "light"
        };
        let icon_element = if icon == "ShieldSettingsRegular" {
            self.shield_settings_icon(icon_tone, icon_size)
        } else {
            fluent_icon(icon, icon_tone, icon_size)
        };
        let admitted_count = if intent == 5 {
            self.admitted_participant_count()
        } else {
            0
        };
        let waiting_count = if intent == 5 {
            self.lobby_waiting_count()
        } else {
            0
        };
        let scale = (34. / icon_size).max(1.);
        let participant_badge_size = 15. / scale;
        let element = div()
            .id(control_id)
            .w(px(width))
            .h(px(control_height))
            .relative()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(meeting_layout::TOOLBAR_VERTICAL_GAP_POINTS))
            .rounded_sm()
            .bg(t.color("transparent"))
            .when(active && intent != 5, |this| {
                this.bg(rgb(t.meeting_control_hover()))
            })
            .when(enabled, |this| {
                this.hover(|style| style.bg(rgb(t.meeting_control_hover())))
            })
            .when(enabled, |this| this.cursor_pointer())
            .text_color(rgb(t.meeting_primary_text()))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    if enabled {
                        match intent {
                            0 => {
                                let enabled = !this.microphone_on;
                                crate::startup_trace::meeting_event(
                                    "meeting_media_control",
                                    crate::startup_trace::generation(),
                                    "meeting-toolbar",
                                    &format!(
                                        "kind=microphone outcome=dispatched enabled={} call_state={}",
                                        enabled, this.call_state
                                    ),
                                );
                                this.dismiss_overlay_menus();
                                this.dispatch(
                                    MeetingLiveAction::ToggleMicrophone(enabled),
                                    cx,
                                );
                            }
                            1 => {
                                let enabled = !this.camera_on;
                                crate::startup_trace::meeting_event(
                                    "meeting_media_control",
                                    crate::startup_trace::generation(),
                                    "meeting-toolbar",
                                    &format!(
                                        "kind=camera outcome=dispatched enabled={} call_state={}",
                                        enabled, this.call_state
                                    ),
                                );
                                this.dismiss_overlay_menus();
                                this.dispatch(MeetingLiveAction::ToggleCamera(enabled), cx);
                            }
                            2 => {
                                this.dismiss_overlay_menus();
                                this.dispatch(
                                    if this.screen_share_active {
                                        MeetingLiveAction::StopScreenShare
                                    } else {
                                        MeetingLiveAction::ShareScreen
                                    },
                                    cx,
                                );
                            }
                            3 => {
                                this.toggle_popup(MeetingPopup::Reactions);
                                cx.notify();
                                cx.stop_propagation();
                            }
                            4 => this.open_panel(MeetingPanel::Chat, cx),
                            5 => this.open_panel(MeetingPanel::People, cx),
                            6 | 7 => {
                                let popup = if intent == 6 {
                                    MeetingPopup::Controls
                                } else {
                                    MeetingPopup::More
                                };
                                this.toggle_popup(popup);
                                cx.notify();
                                cx.stop_propagation();
                            }
                            _ => {}
                        }
                    } else if intent == 0 || intent == 1 {
                        crate::startup_trace::meeting_event(
                            "meeting_media_control",
                            crate::startup_trace::generation(),
                            "meeting-toolbar",
                            &format!(
                                "kind={} outcome=ignored reason=call_not_connected call_state={}",
                                if intent == 0 { "microphone" } else { "camera" },
                                this.call_state
                            ),
                        );
                    }
                }),
            )
            .child(
                div()
                    .w_full()
                    .h(px(icon_size))
                    .flex_none()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.))
                            .child(icon_element)
                            .when(intent == 5 && admitted_count > 0, |this| {
                                this.child(
                                    div()
                                        .text_size(px(10.5))
                                        .line_height(px(12.))
                                        .font_weight(FontWeight::NORMAL)
                                        .text_color(rgb(t.meeting_primary_text()))
                                        .child(admitted_count.to_string()),
                                )
                            }),
                    )
                    .when(intent == 5 && waiting_count > 0, |this| {
                        this.child(
                            div()
                                .absolute()
                                .top(px(-4. / scale))
                                .right(px(7. / scale))
                                .min_w(px(participant_badge_size))
                                .h(px(participant_badge_size))
                                .px(px(2. / scale))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .bg(rgb(t.danger))
                                .text_size(px(9. / scale))
                                .line_height(px(11. / scale))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(t.color_rgb("textOnAccent")))
                                .child(if waiting_count > 99 {
                                    "99+".to_owned()
                                } else if waiting_count > 9 {
                                    "9+".to_owned()
                                } else {
                                    waiting_count.to_string()
                                }),
                        )
                    }),
            )
            .child(
                div()
                    .w_full()
                    .px(px(1.))
                    .text_center()
                    .text_size(px(meeting_layout::TOOLBAR_LABEL_SIZE_POINTS))
                    .line_height(px(meeting_layout::TOOLBAR_LABEL_LINE_HEIGHT_POINTS))
                    .font_weight(FontWeight::NORMAL)
                    .whitespace_nowrap()
                    .text_color(rgb(if !enabled {
                        t.muted
                    } else if active {
                        t.meeting_active_accent()
                    } else {
                        t.meeting_primary_text()
                    }))
                    .child(label),
            )
            .when(intent == 5 && active, |button| {
                button.child(
                    div()
                        .absolute()
                        .left(px(8.))
                        .right(px(8.))
                        .bottom(px(0.))
                        .h(px(2.))
                        .rounded_sm()
                        .bg(rgb(t.meeting_active_accent())),
                )
            });
        let unavailable_tooltip = match intent {
            2 => Some(
                tr(
                    self.locale,
                    "meeting.screenSharingUnavailable",
                    "Compartilhamento de tela ainda não está disponível",
                )
                .to_string(),
            ),
            _ => None,
        };
        if let Some(tooltip) = unavailable_tooltip {
            element.tooltip(move |_, cx| {
                let tooltip = tooltip.clone();
                cx.new(|_| crate::ui::shared::StyledToolTip::new(t, tooltip))
                    .into()
            })
        } else {
            element
        }
    }

    fn device_chevron(
        &self,
        id: &'static str,
        popup: MeetingPopup,
        control_height: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.theme;
        div()
            .id(id)
            .w(px(20.))
            .h(px(control_height))
            .flex()
            .items_center()
            .justify_center()
            .rounded_sm()
            .hover(|style| style.bg(rgb(t.meeting_control_hover())))
            .cursor_pointer()
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.toggle_popup(popup);
                    cx.notify();
                    cx.stop_propagation();
                }),
            )
            .child(fluent_icon(
                "ChevronDownRegular",
                if t.is_dark { "dark" } else { "light" },
                18.,
            ))
    }

    fn leave_chevron(&self, control_height: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        div()
            .id("meeting-live-leave-chevron")
            .w(px(20.))
            .h(px(control_height))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.toggle_popup(MeetingPopup::Leave);
                    cx.notify();
                    cx.stop_propagation();
                }),
            )
            .child(fluent_icon(
                "ChevronDownRegular",
                if t.is_dark { "dark" } else { "light" },
                18.,
            ))
    }

    #[allow(clippy::too_many_arguments)]
    fn meeting_stage(
        &self,
        participants: &[MeetingParticipant],
        stage_width: f32,
        content_height: f32,
        grid_width: f32,
        grid_height: f32,
        scale_factor: f32,
        waiting_for_participants: bool,
        waiting_prompt: Entity<MeetingWaitingPrompt>,
    ) -> gpui::AnyElement {
        if self.screen_share_active {
            let stage = match self.display_mode {
                MeetingDisplayMode::FocusContent => {
                    self.screen_content_panel(stage_width, content_height)
                }
                MeetingDisplayMode::Speaker => {
                    let speaker = participants
                        .iter()
                        .find(|participant| participant.speaking)
                        .or_else(|| participants.first());
                    if let Some(speaker) = speaker {
                        let speaker_width = (stage_width * 0.27)
                            .clamp(180., 360.)
                            .min((stage_width - 30.).max(0.));
                        div()
                            .w_full()
                            .h_full()
                            .flex()
                            .gap(px(10.))
                            .p(px(10.))
                            .child(self.screen_content_panel(
                                (stage_width - speaker_width - 10.).max(0.),
                                (content_height - 20.).max(0.),
                            ))
                            .child(self.participant_tile(
                                speaker,
                                (speaker_width - 20.).max(0.),
                                (content_height - 20.).max(0.),
                                true,
                                ParticipantTilePresentation::RemoteStage,
                            ))
                            .into_any_element()
                    } else {
                        self.screen_content_panel(stage_width, content_height)
                    }
                }
                MeetingDisplayMode::Gallery
                    if (self.gallery_at_top || stage_width < 720.) && !participants.is_empty() =>
                {
                    let gallery_height = (content_height * 0.23).clamp(126., 190.);
                    div()
                        .w_full()
                        .h_full()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(self.participant_gallery_strip(
                            participants,
                            self.gallery_size,
                            stage_width,
                            gallery_height,
                        ))
                        .child(self.screen_content_panel(
                            stage_width,
                            (content_height - gallery_height - 8.).max(0.),
                        ))
                        .into_any_element()
                }
                MeetingDisplayMode::Gallery if !participants.is_empty() => {
                    let gallery_width = (stage_width * 0.23).clamp(208., 300.);
                    div()
                        .w_full()
                        .h_full()
                        .flex()
                        .gap(px(8.))
                        .p(px(8.))
                        .child(self.screen_content_panel(
                            (stage_width - gallery_width - 24.).max(0.),
                            (content_height - 16.).max(0.),
                        ))
                        .child(self.participant_gallery_rail(
                            participants,
                            self.gallery_size,
                            gallery_width,
                            (content_height - 16.).max(0.),
                        ))
                        .into_any_element()
                }
                MeetingDisplayMode::Gallery => {
                    self.screen_content_panel(stage_width, content_height)
                }
            };
            return stage.into_any_element();
        }

        if waiting_for_participants {
            let avatar_size = WAITING_AVATAR_SIZE_PHYSICAL / scale_factor.max(1.);
            let message_gap = WAITING_MESSAGE_GAP_PHYSICAL / scale_factor.max(1.);
            let message_font_size = WAITING_MESSAGE_FONT_PHYSICAL / scale_factor.max(1.);
            let avatar_left = ((stage_width - avatar_size) / 2.).max(0.);
            let avatar_top = ((content_height - avatar_size) / 2.).max(0.);
            let message_top = content_height / 2. + avatar_size / 2. + message_gap;
            return div()
                .relative()
                .w_full()
                .h_full()
                .child(
                    div()
                        .absolute()
                        .left(px(avatar_left))
                        .top(px(avatar_top))
                        .child(self.authenticated_user_avatar(avatar_size)),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(message_top))
                        .left(px(0.))
                        .right(px(0.))
                        .w_full()
                        .flex()
                        .justify_center()
                        .px(px(24.))
                        .text_center()
                        .text_size(px(message_font_size))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(self.theme.meeting_primary_text()))
                        .child(waiting_prompt),
                )
                .into_any_element();
        }

        if participants.is_empty() {
            return div()
                .w(px((grid_width * 0.65).min(520.)))
                .text_size(px(15.))
                .text_color(rgb(self.theme.muted))
                .text_center()
                .child(if self.call_state == "connected" {
                    tr(
                        self.locale,
                        "meeting.waitingForParticipants",
                        "Waiting for participants",
                    )
                } else {
                    tr(
                        self.locale,
                        "meeting.connecting",
                        "Connecting to the meeting…",
                    )
                })
                .into_any_element();
        }

        if self.display_mode == MeetingDisplayMode::Speaker {
            let speaker = participants
                .iter()
                .find(|participant| participant.speaking)
                .unwrap_or(&participants[0]);
            return div()
                .w_full()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .p(px(12.))
                .child(self.participant_tile(
                    speaker,
                    (stage_width - 24.).max(0.),
                    (content_height - 24.).max(0.),
                    true,
                    ParticipantTilePresentation::RemoteStage,
                ))
                .into_any_element();
        }

        let gallery_count = participants.len().min(self.gallery_size);
        if gallery_count == 2
            && let Some((local, remote)) = self.two_participant_stage_pair(participants)
        {
            return div()
                .w_full()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .child(self.two_participant_stage(
                    remote,
                    local,
                    (stage_width - 24. / scale_factor.max(1.)).max(0.),
                    (content_height - 24. / scale_factor.max(1.)).max(0.),
                    scale_factor,
                ))
                .into_any_element();
        }

        let aspect_ratio = grid_width.max(1.) / grid_height.max(1.);
        let columns = ((gallery_count as f32 * aspect_ratio).sqrt().ceil() as usize).clamp(1, 7);
        let rows = gallery_count.div_ceil(columns).max(1);
        let tile_width = (grid_width - 12. * (columns - 1) as f32) / columns as f32;
        let tile_height = (grid_height - 12. * (rows - 1) as f32) / rows as f32;
        div()
            .w(px(grid_width))
            .h(px(grid_height))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .children(participants.iter().take(gallery_count).enumerate().map(
                |(index, participant)| {
                    self.participant_tile(
                        participant,
                        tile_width,
                        tile_height,
                        index == 0,
                        ParticipantTilePresentation::Gallery,
                    )
                },
            ))
            .into_any_element()
    }

    fn screen_content_panel(&self, width: f32, height: f32) -> gpui::AnyElement {
        let content = if let Some(frame) = self.remote_screen_image.clone() {
            div()
                .w_full()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .child(img(frame).size_full().object_fit(ObjectFit::Contain))
                .into_any_element()
        } else {
            div()
                .w_full()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(15.))
                .text_color(rgb(self.theme.muted))
                .child(tr(
                    self.locale,
                    "meeting.waitingForSharedContent",
                    "Waiting for shared content…",
                ))
                .into_any_element()
        };
        div()
            .relative()
            .w(px(width.max(0.)))
            .h(px(height.max(0.)))
            .min_w(px(0.))
            .min_h(px(0.))
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .rounded_md()
            .bg(rgb(self.theme.color_rgb("meetingVideoSurface")))
            .child(content)
            .into_any_element()
    }

    fn participant_gallery_strip(
        &self,
        participants: &[MeetingParticipant],
        max_count: usize,
        width: f32,
        height: f32,
    ) -> gpui::AnyElement {
        let tile_height = (height - 12.).max(72.);
        div()
            .id("meeting-share-gallery-top")
            .w(px(width.max(0.)))
            .h(px(height.max(0.)))
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .overflow_x_scroll()
            .children(participants.iter().take(max_count).enumerate().map(
                |(index, participant)| {
                    div().flex_none().child(self.participant_tile(
                        participant,
                        184.,
                        tile_height,
                        index == 0,
                        ParticipantTilePresentation::Gallery,
                    ))
                },
            ))
            .into_any_element()
    }

    fn participant_gallery_rail(
        &self,
        participants: &[MeetingParticipant],
        max_count: usize,
        width: f32,
        height: f32,
    ) -> gpui::AnyElement {
        let tile_width = (width - 12.).max(0.);
        div()
            .id("meeting-share-gallery-side")
            .w(px(width.max(0.)))
            .h(px(height.max(0.)))
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(px(4.))
            .overflow_y_scroll()
            .children(participants.iter().take(max_count).enumerate().map(
                |(index, participant)| {
                    div().flex_none().child(self.participant_tile(
                        participant,
                        tile_width,
                        136.,
                        index == 0,
                        ParticipantTilePresentation::Gallery,
                    ))
                },
            ))
            .into_any_element()
    }

    fn two_participant_stage(
        &self,
        remote: &MeetingParticipant,
        local: &MeetingParticipant,
        width: f32,
        height: f32,
        scale_factor: f32,
    ) -> gpui::AnyElement {
        let scale = scale_factor.max(1.);
        let self_view_width = (330. / scale).min((width * 0.4).max(0.));
        let self_view_height = (self_view_width * 9. / 16.).min((height * 0.45).max(0.));
        let inset = 12. / scale;
        div()
            .relative()
            .w(px(width))
            .h(px(height))
            .overflow_hidden()
            .child(self.participant_tile(
                remote,
                width,
                height,
                false,
                ParticipantTilePresentation::RemoteStage,
            ))
            .child(
                div()
                    .absolute()
                    .right(px(inset))
                    .bottom(px(inset))
                    .w(px(self_view_width))
                    .h(px(self_view_height))
                    .child(self.participant_tile(
                        local,
                        self_view_width,
                        self_view_height,
                        self.hand_raised,
                        ParticipantTilePresentation::SelfView,
                    )),
            )
            .into_any_element()
    }

    fn participant_tile(
        &self,
        participant: &MeetingParticipant,
        tile_width: f32,
        tile_height: f32,
        first_participant: bool,
        presentation: ParticipantTilePresentation,
    ) -> impl IntoElement {
        let t = self.theme;
        let is_remote_stage = presentation == ParticipantTilePresentation::RemoteStage;
        let is_self_view = presentation == ParticipantTilePresentation::SelfView;
        let (tile_tint_start, tile_tint_end) = if t.variant == ThemeVariant::HighContrast {
            (0.0, 0.0)
        } else if is_remote_stage && t.is_dark {
            (0.48, 0.28)
        } else if t.is_dark {
            (0.30, 0.16)
        } else {
            (0.09, 0.045)
        };
        let avatar_size = (tile_height * 0.48)
            .min(tile_width * 0.5)
            .min(184.0)
            .max(0.0);
        let video_frame = (!(self.incoming_video_disabled && !self.is_current_user(participant))
            && participant.video == ParticipantVideoPresentationState::Receiving)
            .then(|| self.participant_video_frames.get(&participant.id).cloned())
            .flatten();
        let show_stage_gradient =
            is_remote_stage && video_frame.is_none() && t.variant != ThemeVariant::HighContrast;
        let tile_participant_color = if is_remote_stage {
            subdued_participant_color(participant.color)
        } else {
            participant.color
        };
        let identity_label = (participant.identity_trust == ParticipantIdentityTrust::Unverified)
            .then(|| tr(self.locale, "meeting.lobbyNotVerified", "Não verificado"));
        let participant_photo = if self.is_current_user(participant) {
            self.authenticated_user_image.clone()
        } else {
            participant
                .avatar_source
                .as_deref()
                .and_then(avatar_image_source)
        };
        let avatar_text_color = participant.avatar_text_color;
        div()
            .w(px(tile_width))
            .h(px(tile_height))
            .when(
                presentation == ParticipantTilePresentation::SelfView,
                |tile| tile.min_h(px(72.)),
            )
            .relative()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .border_1()
            .border_color(rgb(t.line))
            .bg(linear_gradient(
                180.,
                linear_color_stop(
                    rgb(subtle_participant_tint(
                        t.meeting_participant_tile_start(),
                        tile_participant_color,
                        tile_tint_start,
                    )),
                    0.,
                ),
                linear_color_stop(
                    rgb(subtle_participant_tint(
                        t.meeting_participant_tile_end(),
                        tile_participant_color,
                        tile_tint_end,
                    )),
                    1.,
                ),
            ))
            .child(if show_stage_gradient {
                div()
                    .absolute()
                    .inset_0()
                    .bg(linear_gradient(
                        90.,
                        linear_color_stop(
                            rgb(subtle_participant_tint(
                                t.meeting_participant_tile_start(),
                                tile_participant_color,
                                0.72,
                            )),
                            0.,
                        ),
                        linear_color_stop(rgb(t.meeting_participant_tile_end()), 1.),
                    ))
                    .opacity(0.16)
            } else {
                div()
            })
            .child(if let Some(frame) = video_frame {
                img(ImageSource::from(frame))
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .into_any_element()
            } else {
                let fallback_initials = participant.initials.clone();
                div()
                    .size(px(avatar_size))
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .overflow_hidden()
                    .bg(rgb(participant.color))
                    .text_size(px((avatar_size * 0.3).max(24.)))
                    .text_color(rgb(avatar_text_color))
                    .child(participant.initials.clone())
                    .when_some(participant_photo, |avatar, source| {
                        let initials = fallback_initials.clone();
                        let fallback_text_size = (avatar_size * 0.3).max(24.);
                        avatar.child(
                            img(source)
                                .absolute()
                                .inset_0()
                                .size_full()
                                .rounded_full()
                                .object_fit(ObjectFit::Cover)
                                .with_fallback(move || {
                                    div()
                                        .size_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(fallback_text_size))
                                        .text_color(rgb(avatar_text_color))
                                        .child(initials.clone())
                                        .into_any_element()
                                }),
                        )
                    })
                    .into_any_element()
            })
            .child(if is_self_view {
                div()
                    .absolute()
                    .bottom(px(8.))
                    .left(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .p(px(6.))
                    .rounded_sm()
                    .bg(t.color("meetingParticipantLabelBackground"))
                    .child(participant.connection_quality.map_or_else(
                        || div().into_any_element(),
                        |level| connection_quality_bars(level, 1.25, t),
                    ))
                    .when(
                        participant.microphone == ParticipantMicrophoneState::Muted,
                        |status| {
                            status.child(fluent_icon(
                                "MicOffRegular",
                                if t.is_dark { "dark" } else { "light" },
                                14.,
                            ))
                        },
                    )
            } else {
                div()
                    .absolute()
                    .bottom(px(10.))
                    .left(px(10.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .p(px(8.))
                    .rounded_sm()
                    .bg(t.color("meetingParticipantLabelBackground"))
                    .child(participant.connection_quality.map_or_else(
                        || div().into_any_element(),
                        |level| connection_quality_bars(level, 1., t),
                    ))
                    .child(
                        div()
                            .max_w(px(250.))
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_size(px(12.))
                            .text_color(rgb(t.color_rgb("textOnAccent")))
                            .child(div().min_w_0().text_ellipsis().child(format!(
                                "{}{}",
                                participant.name,
                                if participant.in_lobby {
                                    " · aguardando no lobby"
                                } else {
                                    ""
                                }
                            )))
                            .when(
                                participant.microphone == ParticipantMicrophoneState::Muted,
                                |label| {
                                    label.child(fluent_icon(
                                        "MicOffRegular",
                                        if t.is_dark { "dark" } else { "light" },
                                        13.,
                                    ))
                                },
                            )
                            .when_some(identity_label.clone(), |label, identity| {
                                label.child(
                                    div()
                                        .ml(px(4.))
                                        .px(px(6.))
                                        .py(px(2.))
                                        .rounded_sm()
                                        .bg(rgb(t.color_rgb("textOnAccent")))
                                        .text_size(px(10.))
                                        .text_color(rgb(t.color_rgb("appText")))
                                        .child(identity),
                                )
                            })
                            .when(
                                is_remote_stage
                                    && identity_label.is_none()
                                    && participant.identity_trust
                                        != ParticipantIdentityTrust::Unknown,
                                |label| label.child(fluent_icon("PersonRegular", "light", 14.)),
                            ),
                    )
            })
            .child(if self.hand_raised && first_participant {
                div()
                    .absolute()
                    .top(px(12.))
                    .right(px(12.))
                    .child(fluent_icon("HandRightRegular", "brand", 24.))
            } else {
                div()
            })
            .child(if participant.speaking {
                div()
                    .absolute()
                    .inset_0()
                    .rounded_md()
                    .border_2()
                    .border_color(rgb(t.meeting_speaking_border()))
            } else {
                div()
            })
            .children(
                self.live_reactions
                    .iter()
                    .filter(|reaction| reaction.value.participant_id == participant.id)
                    .map(|reaction| {
                        let sequence = reaction.value.sequence;
                        let right = 18. + (sequence % 3) as f32 * 44.;
                        let bottom = 38. + (sequence % 2) as f32 * 16.;
                        let emoji = reaction.value.kind.emoji(reaction.value.skin_tone);
                        div()
                            .id(format!("meeting-reaction-float-{sequence}"))
                            .absolute()
                            .right(px(right))
                            .bottom(px(bottom))
                            .w(px(76.))
                            .h(px(76.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(58.))
                            .child(emoji)
                            .with_animation(
                                ("meeting-reaction-rise", sequence),
                                Animation::new(Duration::from_millis(4_800)),
                                move |element, delta| {
                                    let eased = 1.0 - (1.0 - delta).powi(3);
                                    element
                                        .bottom(px(bottom + 148. * eased))
                                        .text_size(px(58. + 8. * eased))
                                        .opacity((1.0 - eased).max(0.0))
                                },
                            )
                    }),
            )
    }

    fn participants_panel_view(
        &self,
        window: &Window,
        width: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        // GPUI px values are logical points; display scaling is automatic.
        // Dividing them by scale_factor shrinks the panel a second time on Retina.
        let points = |value: f32| value;
        let mut current_participants = self
            .participants
            .iter()
            .filter(|participant| !participant.in_lobby)
            .collect::<Vec<_>>();
        current_participants.sort_by_key(|participant| !participant.is_organizer);
        let lobby_participants = self
            .participants
            .iter()
            .filter(|participant| participant.in_lobby)
            .collect::<Vec<_>>();
        let search_input = if self.invite_open && self.invite_people_view {
            div().h(px(points(32.))).into_any_element()
        } else {
            self.invite_search_input
                .clone()
                .map(|input| {
                    let focused = input.read(cx).is_focused(window);
                    div()
                        .relative()
                        .w_full()
                        .h(px(points(32.)))
                        .child(input)
                        .child(
                            div()
                                .absolute()
                                .top(px(0.))
                                .right(px(points(8.)))
                                .h(px(points(32.)))
                                .flex()
                                .items_center()
                                .child(fluent_icon(
                                    "SearchRegular",
                                    if focused { "brand" } else { "muted" },
                                    points(16.),
                                )),
                        )
                        .child(if focused {
                            div()
                                .absolute()
                                .left(px(points(1.)))
                                .right(px(points(1.)))
                                .bottom(px(points(0.)))
                                .h(px(points(2.)))
                                .bg(rgb(t.meeting_active_accent()))
                        } else {
                            div()
                        })
                        .into_any_element()
                })
                .unwrap_or_else(|| div().h(px(points(32.))).into_any_element())
        };
        let query_len = self.invite_search_query.trim().chars().count();
        let searching_people = query_len >= 2;
        let directory_people = self
            .invite_search_results
            .iter()
            .filter(|person| !self.directory_person_is_in_meeting(person))
            .cloned()
            .collect::<Vec<_>>();
        let directory_rows = directory_people
            .into_iter()
            .map(|person| self.invite_person_row(person, cx))
            .collect::<Vec<_>>();
        let all_directory_matches_are_in_meeting = !self.invite_search_results.is_empty()
            && directory_rows.is_empty()
            && self
                .invite_search_results
                .iter()
                .all(|person| self.directory_person_is_in_meeting(person));
        let participant_rows = current_participants
            .iter()
            .map(|participant| self.participant_roster_row(participant, false, cx))
            .collect::<Vec<_>>();
        let lobby_rows = lobby_participants
            .iter()
            .map(|participant| self.participant_roster_row(participant, true, cx))
            .collect::<Vec<_>>();
        let current_count = current_participants.len();
        let lobby_count = lobby_participants.len();
        let search_status = if query_len < 2 {
            div()
                .px(px(points(12.)))
                .py(px(points(12.)))
                .text_size(px(points(12.)))
                .text_color(rgb(t.muted))
                .child(tr(
                    self.locale,
                    "meeting.invitePeopleSearchHint",
                    "Digite pelo menos 2 caracteres para pesquisar no diretório.",
                ))
                .into_any_element()
        } else if self.invite_searching {
            div()
                .w_full()
                .py(px(points(16.)))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(points(8.)))
                .text_color(rgb(t.muted))
                .child(fluent_icon("SpinnerIosRegular", "brand", points(20.)))
                .child(div().text_size(px(points(14.))).child(tr(
                    self.locale,
                    "meeting.invitePeopleSearching",
                    "Pesquisando pessoas…",
                )))
                .into_any_element()
        } else if self.invite_search_failed {
            div()
                .px(px(points(12.)))
                .py(px(points(12.)))
                .text_size(px(points(12.)))
                .text_color(rgb(t.danger))
                .child(tr(
                    self.locale,
                    "meeting.invitePeopleSearchFailed",
                    "Não foi possível pesquisar pessoas no diretório.",
                ))
                .into_any_element()
        } else if self.invite_did_search && directory_rows.is_empty() {
            div()
                .px(px(points(12.)))
                .py(px(points(12.)))
                .text_size(px(points(12.)))
                .text_color(rgb(t.muted))
                .child(if all_directory_matches_are_in_meeting {
                    tr(
                        self.locale,
                        "meeting.invitePeopleAlreadyInMeeting",
                        "Todos os resultados já estão nesta reunião.",
                    )
                } else {
                    tr(
                        self.locale,
                        "meeting.invitePeopleEmpty",
                        "Nenhuma pessoa encontrada.",
                    )
                })
                .into_any_element()
        } else {
            div().into_any_element()
        };
        let invite_status = match self.invite_submission {
            InviteSubmissionState::Idle => div().into_any_element(),
            InviteSubmissionState::Pending => div()
                .mt(px(points(8.)))
                .text_size(px(points(12.)))
                .text_color(rgb(t.muted))
                .child(tr(
                    self.locale,
                    "meeting.invitePeopleAdding",
                    "Enviando convite…",
                ))
                .into_any_element(),
            InviteSubmissionState::Success => div()
                .mt(px(points(8.)))
                .text_size(px(points(12.)))
                .text_color(rgb(t.success))
                .child(tr(
                    self.locale,
                    "meeting.invitePeopleSent",
                    "Solicitação de convite enviada à reunião.",
                ))
                .into_any_element(),
            InviteSubmissionState::Failed => div()
                .mt(px(points(8.)))
                .text_size(px(points(12.)))
                .text_color(rgb(t.danger))
                .child(tr(
                    self.locale,
                    "meeting.invitePeopleFailed",
                    "Não foi possível adicionar as pessoas à reunião.",
                ))
                .into_any_element(),
        };
        let selected_count = self.invite_selected_people.len();
        let icon_tone = if t.is_dark { "light" } else { "dark" };
        div()
            .id("meeting-live-participants-panel")
            .relative()
            .w(px(width))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .min_h(px(0.))
            .border_l_1()
            .border_color(rgb(t.meeting_toolbar_divider()))
            .bg(rgb(t.meeting_participants_panel_background()))
            .text_color(rgb(t.meeting_primary_text()))
            .child(
                div()
                    .h(px(points(58.)))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(points(8.)))
                    .px(px(points(20.)))
                    .border_b_1()
                    .border_color(rgb(t.meeting_toolbar_divider()))
                    .child(
                        div()
                            .min_w(px(0.))
                            .flex_grow(1.)
                            .text_size(px(points(16.)))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(participant_panel_title(self.locale)),
                    )
                    .child(
                        div()
                            .id("meeting-people-options")
                            .size(px(points(40.)))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(rgb(t.meeting_primary_text()))
                            .rounded_sm()
                            .hover(|style| style.bg(rgb(t.meeting_control_hover())))
                            .cursor_pointer()
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.participants_options_open =
                                        !this.participants_options_open;
                                    cx.notify();
                                }),
                            )
                            .child(fluent_icon("MoreHorizontalRegular", icon_tone, points(20.))),
                    )
                    .child(
                        div()
                            .id("meeting-people-close")
                            .size(px(points(40.)))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .text_color(rgb(t.meeting_primary_text()))
                            .hover(|style| {
                                style
                                    .bg(rgb(t.meeting_control_hover()))
                                    .text_color(rgb(t.meeting_primary_text()))
                            })
                            .cursor_pointer()
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.participants_options_open = false;
                                    this.active_panel = MeetingPanel::None;
                                    this.dispatch(MeetingLiveAction::ClosePanel, cx);
                                }),
                            )
                            .child(fluent_icon("DismissRegular", icon_tone, points(20.))),
                    ),
            )
            .child(
                div()
                    .px(px(points(20.)))
                    .pt(px(points(12.)))
                    .child(search_input),
            )
            .child(if searching_people {
                div().into_any_element()
            } else {
                div()
                    .id("meeting-people-share-invite")
                    .mx(px(points(20.)))
                    .mt(px(points(8.)))
                    .h(px(points(32.)))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(points(6.)))
                    .rounded(px(points(5.)))
                    .border_1()
                    .border_color(rgb(t.meeting_toolbar_divider()))
                    .text_size(px(points(14.)))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(t.meeting_primary_text()))
                    .hover(|style| style.bg(rgb(t.meeting_control_hover())))
                    .cursor_pointer()
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.open_invite_dialog(cx)),
                    )
                    .child(fluent_icon("ArrowUploadRegular", icon_tone, points(16.)))
                    .child(tr(
                        self.locale,
                        "meeting.shareInvite",
                        "Compartilhar convite",
                    ))
                    .into_any_element()
            })
            .child(if searching_people {
                div()
                    .id("meeting-people-directory-results")
                    .flex_grow(1.)
                    .min_h(px(0.))
                    .flex()
                    .flex_col()
                    .mt(px(points(12.)))
                    .px(px(points(12.)))
                    .overflow_y_scroll()
                    .child(
                        if self.invite_did_search
                            && !self.invite_searching
                            && !self.invite_search_failed
                            && !directory_rows.is_empty()
                        {
                            div()
                                .px(px(points(8.)))
                                .py(px(points(8.)))
                                .text_size(px(points(12.)))
                                .font_weight(FontWeight::NORMAL)
                                .text_color(rgb(t.meeting_secondary_text()))
                                .child(tr(
                                    self.locale,
                                    "meeting.invitePeopleNotInMeeting",
                                    "Não nesta reunião",
                                ))
                        } else {
                            div()
                        },
                    )
                    .children(directory_rows)
                    .child(search_status)
                    .child(if selected_count > 0 {
                        div()
                            .mx(px(points(8.)))
                            .mt(px(points(8.)))
                            .text_size(px(points(12.)))
                            .text_color(rgb(t.muted))
                            .child(tr_args(
                                self.locale,
                                "meeting.selectedPeopleCount",
                                "Selecionadas: {count}",
                                [("count", selected_count.to_string().as_str())],
                            ))
                    } else {
                        div()
                    })
                    .child(invite_status)
                    .child(if selected_count > 0 {
                        div()
                            .id("meeting-people-add-selected")
                            .mt(px(points(12.)))
                            .mx(px(points(8.)))
                            .h(px(points(32.)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(points(5.)))
                            .bg(rgb(t.meeting_active_accent()))
                            .text_size(px(points(12.)))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(t.color_rgb("textOnAccent")))
                            .when(
                                self.invite_submission != InviteSubmissionState::Pending,
                                |button| button.hover(|style| style.opacity(0.9)).cursor_pointer(),
                            )
                            .when(
                                self.invite_submission == InviteSubmissionState::Pending,
                                |button| button.opacity(0.6),
                            )
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| this.submit_invite_people(cx)),
                            )
                            .child(tr(
                                self.locale,
                                "meeting.requestJoin",
                                "Solicitar para ingressar",
                            ))
                    } else {
                        div().id("meeting-people-add-selected-empty")
                    })
            } else {
                div()
                    .id("meeting-people-roster")
                    .flex_grow(1.)
                    .min_h(px(0.))
                    .flex()
                    .flex_col()
                    .mt(px(points(8.)))
                    .overflow_y_scroll()
                    .child(
                        div()
                            .id("meeting-people-current-section")
                            .h(px(points(36.)))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(points(8.)))
                            .px(px(points(20.)))
                            .text_size(px(points(12.)))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(rgb(t.meeting_secondary_text()))
                            .hover(|style| style.bg(rgb(t.meeting_control_hover())))
                            .cursor_pointer()
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.participants_section_expanded =
                                        !this.participants_section_expanded;
                                    cx.notify();
                                }),
                            )
                            .child(fluent_icon(
                                if self.participants_section_expanded {
                                    "ChevronDownRegular"
                                } else {
                                    "ChevronRightRegular"
                                },
                                icon_tone,
                                points(12.),
                            ))
                            .child(tr_args(
                                self.locale,
                                "meeting.peopleInCurrentMeeting",
                                "Nesta reunião ({count})",
                                [("count", current_count.to_string().as_str())],
                            )),
                    )
                    .children(if self.participants_section_expanded {
                        participant_rows
                    } else {
                        Vec::new()
                    })
                    .child(if lobby_count > 0 {
                        div()
                            .h(px(points(40.)))
                            .flex_none()
                            .flex()
                            .items_center()
                            .px(px(points(20.)))
                            .mt(px(points(8.)))
                            .text_size(px(points(14.)))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(t.meeting_secondary_text()))
                            .child(tr_args(
                                self.locale,
                                "meeting.lobbyCount",
                                "Na sala de espera ({count})",
                                [("count", lobby_count.to_string().as_str())],
                            ))
                    } else {
                        div()
                    })
                    .children(lobby_rows)
                    .when_some(self.admission_error.clone(), |list, error| {
                        list.child(
                            div()
                                .px(px(points(20.)))
                                .py(px(points(8.)))
                                .text_size(px(points(12.)))
                                .text_color(rgb(t.danger))
                                .child(error),
                        )
                    })
            })
            .when(self.participants_options_open, |panel| {
                let silenced = self.lobby_notifications_silenced;
                panel.child(
                    div()
                        .absolute()
                        .top(px(points(48.)))
                        .right(px(points(56.)))
                        .w(px(points(236.)))
                        .p(px(points(6.)))
                        .rounded(px(points(6.)))
                        .border_1()
                        .border_color(rgb(t.meeting_toolbar_divider()))
                        .bg(rgb(t.meeting_toolbar_background()))
                        .shadow(crate::ui::shared::floating_surface_shadow())
                        .child(
                            div()
                                .id("meeting-people-lobby-notifications")
                                .w_full()
                                .min_h(px(points(40.)))
                                .flex()
                                .items_center()
                                .px(px(points(10.)))
                                .rounded_sm()
                                .text_size(px(points(13.)))
                                .hover(|style| style.bg(rgb(t.meeting_control_hover())))
                                .cursor_pointer()
                                .on_mouse_up(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.participants_options_open = false;
                                        this.toggle_lobby_notifications_silenced(cx);
                                    }),
                                )
                                .child(if silenced {
                                    tr(
                                        self.locale,
                                        "meeting.lobbyUnmuteNotifications",
                                        "Reativar notificações do lobby",
                                    )
                                } else {
                                    tr(
                                        self.locale,
                                        "meeting.lobbyMuteNotifications",
                                        "Silenciar notificações do lobby",
                                    )
                                }),
                        ),
                )
            })
            .into_any_element()
    }

    fn participant_roster_row(
        &self,
        participant: &MeetingParticipant,
        in_lobby: bool,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        let locale = self.locale;
        let participant_id = participant.id.clone();
        let is_current_user = self.is_current_user(participant);
        let avatar_size = 32.;
        let image = if is_current_user {
            self.authenticated_user_image.clone().or_else(|| {
                participant
                    .avatar_source
                    .as_deref()
                    .and_then(avatar_image_source)
            })
        } else {
            participant
                .avatar_source
                .as_deref()
                .and_then(avatar_image_source)
        };
        let secondary = if in_lobby {
            Some(tr(
                self.locale,
                "meeting.waitingInLobby",
                "Aguardando no lobby",
            ))
        } else if participant.is_organizer {
            Some(tr(self.locale, "meeting.organizer", "Organizador"))
        } else {
            match participant.identity_trust {
                ParticipantIdentityTrust::Unknown | ParticipantIdentityTrust::Familiar => None,
                ParticipantIdentityTrust::Unverified => Some(tr(
                    self.locale,
                    "meeting.lobbyNotVerified",
                    "Não verificado",
                )),
                ParticipantIdentityTrust::Unfamiliar => {
                    Some(tr(self.locale, "meeting.lobbyUnfamiliar", "Não familiar"))
                }
                ParticipantIdentityTrust::Guest => {
                    Some(tr(self.locale, "meeting.guest", "Convidado"))
                }
                ParticipantIdentityTrust::EmailVerified => Some(tr(
                    self.locale,
                    "meeting.emailVerified",
                    "E-mail verificado",
                )),
            }
        };
        let microphone = match participant.microphone {
            ParticipantMicrophoneState::Unknown => div().size(px(16.)).into_any_element(),
            ParticipantMicrophoneState::Muted => fluent_icon("MicOffRegular", "muted", 16.),
            ParticipantMicrophoneState::Open => fluent_icon(
                "MicRegular",
                if participant.speaking {
                    "brand"
                } else {
                    "muted"
                },
                16.,
            ),
        };
        let admission_pending = self.admission_pending.contains(&participant_id);
        let admission_confirming = self.admission_confirming.contains(&participant_id);
        let avatar_text_color = participant.avatar_text_color;
        let mut name_line = div().min_w(px(0.)).flex().items_center().gap(px(6.)).child(
            div()
                .min_w(px(0.))
                .text_size(px(14.))
                .font_weight(FontWeight::NORMAL)
                .text_color(rgb(t.meeting_primary_text()))
                .truncate()
                .child(participant.name.clone()),
        );
        if participant.is_external {
            let external_badge_background = t.meeting_primary_text();
            let external_badge_foreground = t.meeting_participants_panel_background();
            let external_badge = div()
                .size(px(16.))
                .flex_none()
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(t.meeting_primary_text()))
                .child(fluent_icon(
                    "PersonRegular",
                    if t.is_dark { "light" } else { "dark" },
                    13.,
                ))
                .child(
                    div()
                        .absolute()
                        .right(px(-1.))
                        .bottom(px(-1.))
                        .size(px(9.))
                        .rounded_full()
                        .bg(rgb(external_badge_background))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(8.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(external_badge_foreground))
                        .child("?"),
                )
                .id(format!("meeting-participant-external-{}", participant.id))
                .tooltip(move |_, cx| {
                    cx.new(|_| {
                        crate::ui::shared::StyledToolTip::new(
                            t,
                            tr(
                                locale,
                                "meeting.externalParticipant",
                                "Participante externo",
                            ),
                        )
                    })
                    .into()
                });
            name_line = name_line.child(external_badge);
        }
        div()
            .id(format!("meeting-participant-row-{}", participant.id))
            .w_full()
            .min_h(px(48.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(20.))
            .hover(|style| style.bg(rgb(t.meeting_control_hover())))
            .child(
                div()
                    .size(px(avatar_size))
                    .flex_none()
                    .relative()
                    .overflow_hidden()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgb(participant.color))
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(participant.avatar_text_color))
                    .child(participant.initials.clone())
                    .when_some(image, |avatar, image| {
                        let initials = participant.initials.clone();
                        avatar.child(
                            img(image)
                                .absolute()
                                .inset_0()
                                .size_full()
                                .rounded_full()
                                .object_fit(ObjectFit::Cover)
                                .with_fallback(move || {
                                    div()
                                        .size_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(avatar_text_color))
                                        .child(initials.clone())
                                        .into_any_element()
                                }),
                        )
                    }),
            )
            .child(
                div()
                    .min_w(px(0.))
                    .flex_grow(1.)
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(1.))
                    .child(name_line)
                    .when_some(secondary, |text, secondary| {
                        text.child(
                            div()
                                .min_w(px(0.))
                                .text_size(px(12.))
                                .font_weight(FontWeight::NORMAL)
                                .text_color(rgb(t.meeting_secondary_text()))
                                .truncate()
                                .child(secondary),
                        )
                    }),
            )
            .child(microphone)
            .child(if in_lobby && !is_current_user {
                div()
                    .id(format!("meeting-admit-{}", participant.id))
                    .px(px(10.))
                    .py(px(5.))
                    .rounded_sm()
                    .text_size(px(14.))
                    .text_color(rgb(t.meeting_active_accent()))
                    .when(
                        !admission_pending && self.call_state == "connected",
                        |button| button.cursor_pointer(),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.request_admission(participant_id.clone(), cx)
                        }),
                    )
                    .child(if admission_pending {
                        if admission_confirming {
                            "Aguardando…"
                        } else {
                            "Enviando…"
                        }
                    } else {
                        "Admitir"
                    })
                    .into_any_element()
            } else {
                div().size_0().into_any_element()
            })
            .into_any_element()
    }

    fn panel_view(&self, panel: MeetingPanel, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let title = match panel {
            MeetingPanel::People => participant_panel_title(self.locale),
            MeetingPanel::Chat => tr(self.locale, "meeting.chat", "Chat da reunião"),
            MeetingPanel::Audio => tr(self.locale, "meeting.audioInput", "Dispositivos de áudio"),
            MeetingPanel::Camera => tr(
                self.locale,
                "meeting.cameraSettings",
                "Configurações da câmera",
            ),
            MeetingPanel::None => "".into(),
        };
        div()
            .absolute()
            .top(px(12.))
            .right(px(12.))
            .bottom(px(12.))
            .w(px(340.))
            .flex()
            .flex_col()
            .gap_3()
            .p(px(14.))
            .rounded_lg()
            .border_1()
            .border_color(rgb(t.line))
            .bg(rgb(t.surface))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex_grow(1.)
                            .text_size(px(14.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(if panel == MeetingPanel::People {
                        let silenced = self.lobby_notifications_silenced;
                        let locale = self.locale;
                        div()
                            .id("meeting-people-lobby-notifications")
                            .size(px(30.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .hover(|style| style.bg(rgb(t.meeting_control_hover())))
                            .cursor_pointer()
                            .tooltip(move |_, cx| {
                                let label = if silenced {
                                    tr(
                                        locale,
                                        "meeting.lobbyUnmuteNotifications",
                                        "Reativar notificações do lobby",
                                    )
                                } else {
                                    tr(
                                        locale,
                                        "meeting.lobbyMuteNotifications",
                                        "Silenciar notificações do lobby",
                                    )
                                };
                                cx.new(|_| crate::ui::shared::StyledToolTip::new(t, label))
                                    .into()
                            })
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.toggle_lobby_notifications_silenced(cx)
                                }),
                            )
                            .child(fluent_icon(
                                if silenced {
                                    "AlertRegular"
                                } else {
                                    "AlertOffRegular"
                                },
                                if t.is_dark { "light" } else { "dark" },
                                17.,
                            ))
                            .into_any_element()
                    } else {
                        div().size_0().into_any_element()
                    })
                    .child(if panel == MeetingPanel::People {
                        div()
                            .id("meeting-people-invite")
                            .size(px(30.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .hover(|style| style.bg(rgb(t.meeting_control_hover())))
                            .cursor_pointer()
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| this.open_invite_dialog(cx)),
                            )
                            .child(fluent_icon("PersonAddRegular", "light", 18.))
                            .into_any_element()
                    } else {
                        div().size_0().into_any_element()
                    })
                    .child(
                        div()
                            .px(px(8.))
                            .py(px(4.))
                            .rounded_sm()
                            .bg(rgb(t.surface2))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.active_panel = MeetingPanel::None;
                                    this.dispatch(MeetingLiveAction::ClosePanel, cx);
                                }),
                            )
                            .child("×"),
                    ),
            )
            .child(div().h(px(1.)).w_full().bg(rgb(t.line)))
            .child(match panel {
                MeetingPanel::People => {
                    let people = self
                        .participants
                        .iter()
                        .filter(|person| person.in_lobby)
                        .chain(self.participants.iter().filter(|person| !person.in_lobby));
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .when_some(self.admission_error.clone(), |this, error| {
                            this.child(
                                div()
                                    .px(px(8.))
                                    .py(px(6.))
                                    .text_size(px(12.))
                                    .text_color(rgb(t.danger))
                                    .child(error),
                            )
                        })
                        .children(people.map(|person| {
                            let participant_id = person.id.clone();
                            let admission_participant_id = participant_id.clone();
                            let pending = self.admission_pending.contains(&participant_id);
                            let confirming = self.admission_confirming.contains(&participant_id);
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .p(px(8.))
                                .rounded_sm()
                                .bg(rgb(t.surface2))
                                .child(
                                    div()
                                        .size(px(34.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded_full()
                                        .bg(rgb(person.color))
                                        .text_size(px(10.))
                                        .text_color(rgb(t.color_rgb("textOnAccent")))
                                        .child(person.initials.clone()),
                                )
                                .child(
                                    div()
                                        .flex_grow(1.)
                                        .text_size(px(12.))
                                        .child(format!(
                                            "{}{}",
                                            person.name,
                                            if person.in_lobby {
                                                format!(
                                                    " · {}",
                                                    tr(
                                                        self.locale,
                                                        "meeting.lobbyWaiting",
                                                        "aguarda no lobby",
                                                    )
                                                )
                                            } else {
                                                String::new()
                                            }
                                        ))
                                        .truncate(),
                                )
                                .child(if person.microphone == ParticipantMicrophoneState::Muted {
                                    fluent_icon("MicOffRegular", "muted", 15.)
                                } else {
                                    div().size_0().into_any_element()
                                })
                                .child(if person.in_lobby && !self.is_current_user(person) {
                                    div()
                                        .id(format!("meeting-admit-{}", person.id))
                                        .px(px(10.))
                                        .py(px(6.))
                                        .rounded_sm()
                                        .bg(rgb(t.brand))
                                        .text_size(px(11.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(t.color_rgb("textOnAccent")))
                                        .when(!pending && self.call_state == "connected", |this| {
                                            this.cursor_pointer().hover(|style| style.opacity(0.85))
                                        })
                                        .on_mouse_up(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                this.request_admission(
                                                    admission_participant_id.clone(),
                                                    cx,
                                                )
                                            }),
                                        )
                                        .child(if pending {
                                            if confirming {
                                                tr(
                                                    self.locale,
                                                    "meeting.admissionSubmitted",
                                                    "Admissão solicitada; aguardando confirmação…",
                                                )
                                            } else {
                                                tr(
                                                    self.locale,
                                                    "meeting.admissionSending",
                                                    "Enviando solicitação…",
                                                )
                                            }
                                        } else {
                                            tr(self.locale, "meeting.admitParticipant", "Admitir")
                                        })
                                        .into_any_element()
                                } else {
                                    div().size_0().into_any_element()
                                })
                        }))
                }
                MeetingPanel::Chat => div()
                    .flex_grow(1.)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.))
                    .text_color(rgb(t.muted))
                    .child(tr(
                        self.locale,
                        "meeting.chatUnavailable",
                        "O chat desta reunião ainda não está disponível.",
                    )),
                MeetingPanel::Audio => div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(tr(self.locale, "meeting.audioOutput", "Saída de áudio")),
                    )
                    .child(
                        div()
                            .p(px(9.))
                            .rounded_sm()
                            .bg(rgb(t.surface2))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    let system_default = tr(
                                        this.locale,
                                        "meeting.systemDefault",
                                        "Padrão do sistema",
                                    )
                                    .to_string();
                                    this.selected_audio_output = cycle(
                                        &this.selected_audio_output,
                                        &[
                                            system_default.as_str(),
                                            "Alto-falantes (Realtek)",
                                            "Headphones",
                                        ],
                                    );
                                    this.dispatch(
                                        MeetingLiveAction::SelectAudioDevice {
                                            kind: "output".into(),
                                            id: this.selected_audio_output.clone(),
                                        },
                                        cx,
                                    );
                                }),
                            )
                            .child(format!("{}  ⌄", self.selected_audio_output)),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(tr(self.locale, "meeting.audioInput", "Microfone")),
                    )
                    .child(
                        div()
                            .p(px(9.))
                            .rounded_sm()
                            .bg(rgb(t.surface2))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    let system_default = tr(
                                        this.locale,
                                        "meeting.systemDefault",
                                        "Padrão do sistema",
                                    )
                                    .to_string();
                                    this.selected_audio_input = cycle(
                                        &this.selected_audio_input,
                                        &[
                                            system_default.as_str(),
                                            "Microphone Array",
                                            "Headset microphone",
                                        ],
                                    );
                                    this.dispatch(
                                        MeetingLiveAction::SelectAudioDevice {
                                            kind: "input".into(),
                                            id: this.selected_audio_input.clone(),
                                        },
                                        cx,
                                    );
                                }),
                            )
                            .child(format!("{}  ⌄", self.selected_audio_input)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(fluent_icon("MicRegular", "muted", 15.))
                            .child(
                                div()
                                    .flex_grow(1.)
                                    .h(px(7.))
                                    .rounded_sm()
                                    .bg(rgb(t.surface2))
                                    .child(
                                        div()
                                            .w(gpui::relative(0.46))
                                            .h_full()
                                            .rounded_sm()
                                            .bg(rgb(t.brand_bright)),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(12.)).child(tr(
                                self.locale,
                                "meeting.noiseSuppression",
                                "Supressão de ruído",
                            )))
                            .child(
                                div()
                                    .p(px(9.))
                                    .rounded_sm()
                                    .bg(rgb(t.surface2))
                                    .on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            let automatic =
                                                tr(this.locale, "meeting.noiseAuto", "Automática")
                                                    .to_string();
                                            let low = tr(
                                                this.locale,
                                                "meeting.noiseLow",
                                                "Somente ruído de fundo",
                                            )
                                            .to_string();
                                            let off =
                                                tr(this.locale, "meeting.noiseOff", "Desativada")
                                                    .to_string();
                                            this.noise_suppression = cycle(
                                                &this.noise_suppression,
                                                &[automatic.as_str(), low.as_str(), off.as_str()],
                                            );
                                            this.dispatch(
                                                MeetingLiveAction::SelectNoiseSuppression(
                                                    this.noise_suppression.clone(),
                                                ),
                                                cx,
                                            );
                                        }),
                                    )
                                    .child(format!("{}  ⌄", self.noise_suppression)),
                            ),
                    )
                    .child(
                        div()
                            .p(px(8.))
                            .rounded_sm()
                            .bg(rgb(if self.music_mode {
                                t.surface2
                            } else {
                                t.surface
                            }))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.music_mode = !this.music_mode;
                                    this.dispatch(
                                        MeetingLiveAction::SetMusicMode(this.music_mode),
                                        cx,
                                    );
                                }),
                            )
                            .child(format!(
                                "{} {}",
                                if self.music_mode { "✓" } else { "○" },
                                tr(self.locale, "meeting.musicMode", "Modo de música")
                            )),
                    ),
                MeetingPanel::Camera => div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(tr(self.locale, "meeting.selectCamera", "Selecionar câmera")),
                    )
                    .child(
                        div()
                            .p(px(9.))
                            .rounded_sm()
                            .bg(rgb(t.surface2))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    let system_default = tr(
                                        this.locale,
                                        "meeting.systemDefault",
                                        "Padrão do sistema",
                                    )
                                    .to_string();
                                    this.camera_device = cycle(
                                        &this.camera_device,
                                        &[
                                            system_default.as_str(),
                                            "Integrated Camera",
                                            "USB Camera",
                                        ],
                                    );
                                    this.dispatch(
                                        MeetingLiveAction::SelectAudioDevice {
                                            kind: "camera".into(),
                                            id: this.camera_device.clone(),
                                        },
                                        cx,
                                    );
                                }),
                            )
                            .child(format!("{}  ⌄", self.camera_device)),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(tr(self.locale, "meeting.backgrounds", "Plano de fundo")),
                    )
                    .child(
                        div().flex().gap_1().children(
                            [
                                ("meeting.noBackground", "Nenhum", Some("none")),
                                ("meeting.blurBackground", "Desfoque", Some("blur")),
                                ("meeting.backgroundPickerTitle", "Efeitos", None),
                            ]
                            .iter()
                            .map(|(key, label, background)| {
                                let key = *key;
                                let label = *label;
                                let background = *background;
                                let selected = background
                                    .is_some_and(|choice| self.background_choice == choice);
                                div()
                                    .flex_grow(1.)
                                    .p(px(6.))
                                    .rounded_sm()
                                    .bg(rgb(if selected { t.brand } else { t.surface2 }))
                                    .on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            this.open_effects_panel(background, cx);
                                        }),
                                    )
                                    .child(tr(self.locale, key, label))
                            }),
                        ),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(tr(
                                self.locale,
                                "meeting.cameraAdjustmentsTitle",
                                "Ajustes da câmera",
                            )),
                    )
                    .child(self.camera_adjustment(
                        "Enquadramento automático",
                        "autoFraming",
                        self.auto_framing,
                        cx,
                    ))
                    .child(self.camera_adjustment(
                        "Ajustar brilho",
                        "brightness",
                        self.adjust_brightness,
                        cx,
                    ))
                    .child(self.camera_adjustment("Foco suave", "softFocus", self.soft_focus, cx)),
                MeetingPanel::None => div(),
            })
    }

    fn popup_overlay(
        &self,
        window_width: f32,
        titlebar_height: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        if self.active_popup == MeetingPopup::None {
            return div().size_0().into_any_element();
        }
        div()
            .absolute()
            .inset_0()
            // Keep the backdrop hit-testable while visually transparent.
            .bg(self.theme.color("hitTestTransparent"))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.dismiss_overlay_menus() {
                        cx.notify();
                    }
                }),
            )
            .child(
                self.popup_menu(window_width, titlebar_height, cx)
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|_, _, _, cx| cx.stop_propagation()),
                    ),
            )
            .into_any_element()
    }

    fn popup_menu(
        &self,
        window_width: f32,
        titlebar_height: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let center = window_width / 2.;
        let left = match self.active_popup {
            MeetingPopup::Audio => center - 300.,
            MeetingPopup::Video => center - 205.,
            MeetingPopup::Reactions => center - 108.,
            MeetingPopup::Controls => center + 46.,
            MeetingPopup::More => (center + 205.).min(window_width - 330.),
            MeetingPopup::TitlebarMore => (window_width - 330.).max(8.),
            MeetingPopup::Leave => window_width - 200.,
            MeetingPopup::None => 0.,
        }
        .max(8.);
        match self.active_popup {
            MeetingPopup::Audio => self.audio_popup(left),
            MeetingPopup::Video => self.video_popup(left, cx),
            MeetingPopup::Reactions => self.reactions_popup(left, cx),
            MeetingPopup::Controls => self.controls_popup(left, cx),
            MeetingPopup::More => self.more_menu(window_width, titlebar_height, cx),
            MeetingPopup::TitlebarMore => self.more_menu(window_width, titlebar_height, cx),
            MeetingPopup::Leave => self.leave_popup(left, cx),
            MeetingPopup::None => div(),
        }
    }

    fn popup_card(&self, left: f32, width: f32) -> gpui::Div {
        div()
            .absolute()
            .top(px(8.))
            .left(px(left))
            .w(px(width))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(6.))
            .bg(rgb(self.theme.meeting_toolbar_background()))
            .shadow(crate::ui::shared::floating_surface_shadow())
            .text_color(rgb(self.theme.meeting_primary_text()))
    }

    fn popup_section_title(&self, title: impl Into<gpui::SharedString>) -> gpui::Div {
        div()
            .w_full()
            .px(px(14.))
            .pt(px(15.))
            .pb(px(8.))
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(self.theme.meeting_primary_text()))
            .child(title.into())
    }

    fn popup_divider(&self) -> gpui::Div {
        div()
            .w_full()
            .h(px(1.))
            .my(px(7.))
            .bg(rgb(self.theme.meeting_toolbar_divider()))
    }

    fn popup_radio_row(&self, icon: &'static str, label: String, selected: bool) -> gpui::Div {
        let t = self.theme;
        div()
            .w_full()
            .min_h(px(38.))
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(14.))
            .py(px(6.))
            .text_size(px(13.5))
            .text_color(rgb(t.meeting_primary_text()))
            .child(fluent_icon(
                icon,
                if t.is_dark { "light" } else { "dark" },
                18.,
            ))
            .child(div().flex_grow(1.).child(label))
            .child(
                div()
                    .size(px(16.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(if selected {
                        t.brand_bright
                    } else {
                        t.color_rgb("muted2")
                    }))
                    .when(selected, |radio| {
                        radio.child(div().size(px(8.)).rounded_full().bg(rgb(t.brand_bright)))
                    }),
            )
    }

    fn popup_label_row(
        &self,
        icon: &'static str,
        label: impl Into<gpui::SharedString>,
        muted: bool,
    ) -> gpui::Div {
        let t = self.theme;
        let label = label.into();
        div()
            .w_full()
            .min_h(px(38.))
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(14.))
            .py(px(6.))
            .text_size(px(13.5))
            .text_color(rgb(if muted {
                t.muted
            } else {
                t.meeting_primary_text()
            }))
            .child(fluent_icon(
                icon,
                if muted {
                    "muted"
                } else if t.is_dark {
                    "light"
                } else {
                    "dark"
                },
                18.,
            ))
            .child(label)
    }

    fn audio_popup(&self, left: f32) -> gpui::Div {
        let t = self.theme;
        let meter =
            div().flex().items_center().gap(px(6.)).children(
                (0..16).map(|_| div().w(px(6.)).h(px(16.)).rounded_full().bg(rgb(t.muted2))),
            );
        self.popup_card(left, 294.)
            .child(self.popup_section_title(tr(self.locale, "meeting.audioOutput", "Viva-voz")))
            .child(self.popup_radio_row(
                "Speaker2Regular",
                self.selected_audio_output.clone(),
                true,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(16.))
                    .py(px(5.))
                    .child(fluent_icon("Speaker2Regular", "light", 19.))
                    .child(
                        div()
                            .relative()
                            .h(px(3.))
                            .flex_grow(1.)
                            .rounded_full()
                            .bg(rgb(t.muted2))
                            .child(
                                div()
                                    .absolute()
                                    .left(gpui::relative(0.62))
                                    .top(px(-6.))
                                    .size(px(15.))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(rgb(t.meeting_toolbar_background()))
                                    .bg(rgb(t.brand_bright)),
                            ),
                    ),
            )
            .child(self.popup_divider())
            .child(self.popup_section_title(tr(self.locale, "meeting.audioInput", "Microfone")))
            .child(self.popup_radio_row("MicRegular", self.selected_audio_input.clone(), true))
            .child(self.popup_label_row(
                "MicRegular",
                tr(self.locale, "meeting.microphoneLevel", "Nível do microfone"),
                true,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(18.))
                    .py(px(5.))
                    .child(fluent_icon("MicRegular", "light", 17.))
                    .child(meter),
            )
            .child(self.popup_divider())
            .child(self.popup_switch_row(
                tr(self.locale, "meeting.spatialAudio", "Áudio espacial"),
                false,
                false,
            ))
            .child(self.popup_switch_row(
                tr(
                    self.locale,
                    "meeting.noiseSuppression",
                    "Supressão de ruído",
                ),
                true,
                false,
            ))
            .child(self.popup_radio_row(
                "MicRegular",
                tr(self.locale, "meeting.noiseLow", "Somente ruído de fundo").to_string(),
                true,
            ))
            .child(self.popup_radio_row(
                "MicRegular",
                tr(self.locale, "meeting.voiceIsolation", "Isolamento de voz").to_string(),
                false,
            ))
            .child(self.popup_divider())
            .child(self.popup_label_row(
                "Settings24Regular",
                tr(
                    self.locale,
                    "meeting.moreAudioSettings",
                    "Mais configurações de áudio",
                ),
                false,
            ))
    }

    fn popup_switch_row(
        &self,
        label: impl Into<gpui::SharedString>,
        enabled: bool,
        disabled: bool,
    ) -> gpui::Div {
        let t = self.theme;
        let label = label.into();
        div()
            .w_full()
            .h(px(36.))
            .flex()
            .items_center()
            .justify_between()
            .px(px(14.))
            .text_size(px(13.5))
            .text_color(rgb(if disabled {
                t.muted
            } else {
                t.meeting_primary_text()
            }))
            .child(label)
            .child(
                div()
                    .w(px(36.))
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .p(px(2.))
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(if enabled { t.brand_bright } else { t.muted2 }))
                    .bg(rgb(if enabled {
                        t.brand_bright
                    } else {
                        t.color_rgb("meetingParticipantsInputBackground")
                    }))
                    .child(
                        div()
                            .size(px(14.))
                            .ml(px(if enabled { 14. } else { 0. }))
                            .rounded_full()
                            .bg(rgb(if enabled {
                                t.color_rgb("surface1")
                            } else {
                                t.muted2
                            })),
                    ),
            )
    }

    fn video_popup(&self, left: f32, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let background_button = |this: &Self,
                                 label: gpui::SharedString,
                                 choice: Option<&'static str>,
                                 cx: &mut Context<Self>| {
            let selected = choice.is_some_and(|choice| this.background_choice == choice);
            div()
                .flex_1()
                .h(px(72.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(4.))
                .rounded(px(5.))
                .border_1()
                .border_color(rgb(if selected { t.brand_bright } else { t.line }))
                .bg(rgb(if selected { t.surface2 } else { t.surface }))
                .cursor_pointer()
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.open_effects_panel(choice, cx);
                        this.dismiss_overlay_menus();
                        cx.notify();
                    }),
                )
                .child(fluent_icon(
                    if choice == Some("blur") {
                        "SparkleRegular"
                    } else {
                        "VideoRegular"
                    },
                    if selected { "brand" } else { "muted" },
                    20.,
                ))
                .child(div().text_size(px(10.5)).child(label))
        };

        let tabs = div()
            .flex()
            .items_center()
            .gap(px(16.))
            .px(px(14.))
            .py(px(12.))
            .border_b_1()
            .border_color(rgb(t.meeting_toolbar_divider()))
            .child(
                div()
                    .pb(px(5.))
                    .border_b_2()
                    .border_color(rgb(if self.video_avatars_tab {
                        t.meeting_toolbar_background()
                    } else {
                        t.brand_bright
                    }))
                    .font_weight(FontWeight::SEMIBOLD)
                    .cursor_pointer()
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.video_avatars_tab = false;
                            cx.notify();
                        }),
                    )
                    .child(tr(
                        self.locale,
                        "meeting.cameraSettings",
                        "Efeitos e configurações",
                    )),
            )
            .child(
                div()
                    .pb(px(5.))
                    .border_b_2()
                    .border_color(rgb(if self.video_avatars_tab {
                        t.brand_bright
                    } else {
                        t.meeting_toolbar_background()
                    }))
                    .text_color(rgb(if self.video_avatars_tab {
                        t.meeting_primary_text()
                    } else {
                        t.muted
                    }))
                    .cursor_pointer()
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.video_avatars_tab = true;
                            cx.notify();
                        }),
                    )
                    .child(tr(self.locale, "meeting.avatars", "Avatares")),
            );
        let preview = div()
            .w_full()
            .h(px(148.))
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(t.meeting_content_background()))
            .child(self.authenticated_user_avatar(86.));
        let mut panel = self.popup_card(left, 352.).child(preview).child(tabs);
        if self.video_avatars_tab {
            return panel
                .child(self.popup_section_title(tr(
                    self.locale,
                    "meeting.selectAvatar",
                    "Selecione um avatar",
                )))
                .child(self.popup_label_row(
                    "PersonRegular",
                    tr(self.locale, "meeting.enableAvatars", "Habilitar avatares"),
                    true,
                ));
        }
        panel = panel
            .child(self.popup_section_title(tr(self.locale, "meeting.camera", "Câmera")))
            .child(self.popup_radio_row("CameraRegular", self.camera_device.clone(), true))
            .child(self.popup_divider())
            .child(self.popup_section_title(tr(
                self.locale,
                "meeting.backgrounds",
                "Planos de fundo",
            )))
            .child(
                div().flex().gap(px(6.)).px(px(12.)).children([
                    background_button(
                        self,
                        tr(self.locale, "meeting.backgroundNone", "Nenhum"),
                        Some("none"),
                        cx,
                    )
                    .into_any_element(),
                    background_button(
                        self,
                        tr(self.locale, "meeting.backgroundBlur", "Desfoque"),
                        Some("blur"),
                        cx,
                    )
                    .into_any_element(),
                    background_button(
                        self,
                        tr(self.locale, "meeting.backgroundEffects", "Efeitos"),
                        None,
                        cx,
                    )
                    .into_any_element(),
                ]),
            )
            .child(self.popup_divider())
            .child(self.video_adjustment_switch(
                tr(self.locale, "meeting.adjustBrightness", "Ajustar brilho"),
                "brightness",
                self.adjust_brightness,
                cx,
            ))
            .child(self.video_adjustment_switch(
                tr(self.locale, "meeting.softFocus", "Foco suave"),
                "softFocus",
                self.soft_focus,
                cx,
            ))
            .child(self.popup_divider())
            .child(self.popup_label_row(
                "Settings24Regular",
                tr(
                    self.locale,
                    "meeting.moreVideoEffects",
                    "Mais efeitos e configurações de vídeo",
                ),
                false,
            ));
        panel
    }

    fn video_adjustment_switch(
        &self,
        label: impl Into<gpui::SharedString>,
        name: &'static str,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let t = self.theme;
        let label = label.into();
        div()
            .w_full()
            .h(px(40.))
            .flex()
            .items_center()
            .justify_between()
            .px(px(14.))
            .text_size(px(13.5))
            .text_color(rgb(t.meeting_primary_text()))
            .cursor_pointer()
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    let enabled = if name == "brightness" {
                        this.adjust_brightness = !this.adjust_brightness;
                        this.adjust_brightness
                    } else {
                        this.soft_focus = !this.soft_focus;
                        this.soft_focus
                    };
                    this.dispatch(
                        MeetingLiveAction::SetCameraAdjustment {
                            name: name.into(),
                            enabled,
                        },
                        cx,
                    );
                }),
            )
            .child(label)
            .child(
                div()
                    .w(px(36.))
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .p(px(2.))
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(if enabled { t.brand_bright } else { t.muted2 }))
                    .bg(rgb(if enabled {
                        t.brand_bright
                    } else {
                        t.color_rgb("meetingParticipantsInputBackground")
                    }))
                    .child(
                        div()
                            .size(px(14.))
                            .ml(px(if enabled { 14. } else { 0. }))
                            .rounded_full()
                            .bg(rgb(if enabled {
                                t.color_rgb("surface1")
                            } else {
                                t.muted2
                            })),
                    ),
            )
    }

    fn reactions_popup(&self, left: f32, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        self.popup_card(left, 300.)
            .p(px(10.))
            .child(div().flex().items_center().justify_between().children(
                MeetingReactionKind::ALL.into_iter().map(|reaction| {
                    let reaction_id = reaction.wire_name();
                    let tone = match self.emoji_skin_tone.catalog_index() {
                        1..=5 => Some(self.emoji_skin_tone.catalog_index()),
                        _ => None,
                    };
                    let emoji = reaction.emoji(tone);
                    div()
                        .id(format!("meeting-reaction-{reaction_id}"))
                        .size(px(38.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_sm()
                        .hover(|style| style.bg(rgb(t.meeting_control_hover())))
                        .cursor_pointer()
                        .text_size(px(23.))
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.dismiss_overlay_menus();
                                this.dispatch(MeetingLiveAction::SelectReaction(reaction), cx);
                            }),
                        )
                        .child(emoji)
                }),
            ))
            .child(self.popup_divider())
            .child(
                div()
                    .id("meeting-live-raise-hand")
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(8.))
                    .py(px(5.))
                    .rounded_sm()
                    .hover(|style| style.bg(rgb(t.meeting_control_hover())))
                    .cursor_pointer()
                    .text_size(px(13.))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.hand_raised = !this.hand_raised;
                            this.dismiss_overlay_menus();
                            this.dispatch(MeetingLiveAction::RaiseHand, cx);
                        }),
                    )
                    .child(fluent_icon("HandRightRegular", "light", 19.))
                    .child(if self.hand_raised {
                        tr(self.locale, "meeting.lowerHand", "Abaixar a mão")
                    } else {
                        tr(self.locale, "meeting.raiseHand", "Levantar a mão")
                    }),
            )
    }

    fn controls_popup(&self, left: f32, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        self.popup_card(left, 286.)
            .p(px(6.))
            .child(self.disabled_menu_row(
                tr(self.locale, "meeting.lockMeeting", "Bloquear a reunião"),
                false,
            ))
            .child(self.checked_menu_row(
                tr(self.locale, "meeting.enableLobby", "Habilitar lobby"),
                true,
            ))
            .child(self.popup_divider())
            .child(
                div()
                    .px(px(14.))
                    .pt(px(10.))
                    .pb(px(4.))
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(t.muted))
                    .child(tr(
                        self.locale,
                        "meeting.allowParticipantsTo",
                        "Permitir que todos os participantes:",
                    )),
            )
            .child(self.checked_menu_row(
                tr(self.locale, "meeting.permissionPresent", "Apresentar"),
                true,
            ))
            .child(self.checked_menu_row(tr(self.locale, "meeting.permissionChat", "Chat"), true))
            .child(
                self.checked_menu_row(
                    tr(
                        self.locale,
                        "meeting.permissionUnmuteSelf",
                        "Desativar o som deles mesmos",
                    ),
                    true,
                )
                .opacity(0.45),
            )
            .child(
                self.checked_menu_row(
                    tr(
                        self.locale,
                        "meeting.permissionEnableCameras",
                        "Ativar suas câmeras",
                    ),
                    true,
                )
                .opacity(0.45),
            )
            .child(self.popup_divider())
            .child(
                div()
                    .id("meeting-live-controls-more-options")
                    .w_full()
                    .px(px(14.))
                    .py(px(12.))
                    .rounded_sm()
                    .hover(|style| style.bg(rgb(t.meeting_control_hover())))
                    .cursor_pointer()
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.show_popup(MeetingPopup::More);
                            this.more_submenu = Some(MeetingMoreSubmenu::Settings);
                            cx.notify();
                        }),
                    )
                    .text_size(px(13.5))
                    .child(tr(
                        self.locale,
                        "meeting.showMoreOptions",
                        "Exibir mais opções",
                    )),
            )
    }

    fn checked_menu_row(&self, label: impl Into<gpui::SharedString>, selected: bool) -> gpui::Div {
        let t = self.theme;
        let label = label.into();
        div()
            .w_full()
            .h(px(36.))
            .flex()
            .items_center()
            .justify_between()
            .px(px(14.))
            .text_size(px(13.5))
            .text_color(rgb(t.meeting_primary_text()))
            .child(label)
            .child(if selected {
                fluent_icon(
                    "CheckmarkRegular",
                    if t.is_dark { "light" } else { "dark" },
                    17.,
                )
            } else {
                div().size_0().into_any_element()
            })
    }

    fn disabled_menu_row(&self, label: impl Into<gpui::SharedString>, danger: bool) -> gpui::Div {
        let t = self.theme;
        let label = label.into();
        div()
            .w_full()
            .h(px(36.))
            .flex()
            .items_center()
            .px(px(14.))
            .rounded_sm()
            .text_size(px(13.5))
            .text_color(rgb(if danger {
                t.danger
            } else {
                t.meeting_primary_text()
            }))
            .child(label)
    }

    fn more_menu(
        &self,
        window_width: f32,
        titlebar_height: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let t = self.theme;
        let titlebar_menu = self.active_popup == MeetingPopup::TitlebarMore;
        let main_left = if titlebar_menu {
            (window_width - 334.).max(8.)
        } else {
            (window_width * 0.67).min(window_width - 334.).max(8.)
        };
        let app_tile = |icon: &'static str, label: gpui::SharedString| {
            div()
                .w(px(82.))
                .h(px(62.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(5.))
                .rounded_sm()
                .text_size(px(11.5))
                .text_color(rgb(t.meeting_primary_text()))
                .child(fluent_icon(icon, "light", 23.))
                .child(label)
        };
        let mut root = div().absolute().inset_0().child(
            self.popup_card(main_left, 320.)
                .top(px(if titlebar_menu {
                    titlebar_height + 8.
                } else {
                    8.
                }))
                .p(px(8.))
                .child(div().flex().justify_center().children([
                    app_tile(
                        "RecordRegular",
                        tr(self.locale, "meeting.startRecording", "Iniciar gravação"),
                    ),
                    app_tile(
                        "DocumentTextRegular",
                        tr(self.locale, "meeting.transcription", "Transcrever"),
                    ),
                    app_tile(
                        "TimerRegular",
                        tr(self.locale, "meeting.timer", "Temporizador"),
                    ),
                ]))
                .child(div().flex().justify_center().children([
                    app_tile(
                        "DocumentRegular",
                        tr(self.locale, "meeting.notes", "Anotações"),
                    ),
                    app_tile(
                        "ClosedCaptionRegular",
                        tr(self.locale, "meeting.captions", "Legendas ao vivo"),
                    ),
                    app_tile("GridRegular", tr(self.locale, "meeting.rooms", "Salas")),
                ]))
                .child(div().flex().justify_center().children([
                    app_tile("ChatRegular", tr(self.locale, "meeting.rtt", "RTT")),
                    div().w(px(82.)).h(px(62.)),
                    div().w(px(82.)).h(px(62.)),
                ]))
                .child(
                    div()
                        .mx(px(12.))
                        .my(px(9.))
                        .h(px(38.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_sm()
                        .border_1()
                        .border_color(rgb(t.line))
                        .text_size(px(13.))
                        .text_color(rgb(t.muted))
                        .child(tr(
                            self.locale,
                            "meeting.moreApps",
                            "Obtenha mais aplicativos e agentes",
                        )),
                )
                .child(self.popup_divider())
                .child(self.more_submenu_row(
                    "GridRegular",
                    tr(self.locale, "meeting.display", "Exibição"),
                    MeetingMoreSubmenu::Display,
                    cx,
                ))
                .child(self.more_submenu_row(
                    "InfoRegular",
                    tr(
                        self.locale,
                        "meeting.joinInformation",
                        "Informações para ingresso",
                    ),
                    MeetingMoreSubmenu::JoinInfo,
                    cx,
                ))
                .child(self.more_submenu_row(
                    "Settings24Regular",
                    tr(
                        self.locale,
                        "meeting.controlsTitle",
                        "Configurações da reunião",
                    ),
                    MeetingMoreSubmenu::Settings,
                    cx,
                ))
                .child(self.popup_label_row(
                    "ShieldCheckmarkRegular",
                    tr(
                        self.locale,
                        "meeting.reportConcern",
                        "Relatar uma preocupação",
                    ),
                    false,
                ))
                .child(self.popup_label_row(
                    "InfoRegular",
                    tr(self.locale, "meeting.help", "Ajuda"),
                    false,
                )),
        );

        if let Some(submenu) = self.more_submenu {
            let sub_left = (main_left - 272.).max(8.);
            let submenu_panel = self.more_submenu_panel(sub_left, submenu, cx);
            root = root.child(submenu_panel);
        }
        root
    }

    fn more_submenu_row(
        &self,
        icon: &'static str,
        label: impl Into<gpui::SharedString>,
        submenu: MeetingMoreSubmenu,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let t = self.theme;
        let label = label.into();
        let selected = self.more_submenu == Some(submenu);
        div()
            .w_full()
            .h(px(42.))
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(12.))
            .rounded_sm()
            .when(selected, |row| row.bg(rgb(t.meeting_control_hover())))
            .hover(|style| style.bg(rgb(t.meeting_control_hover())))
            .cursor_pointer()
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.more_submenu = if this.more_submenu == Some(submenu) {
                        None
                    } else {
                        Some(submenu)
                    };
                    cx.notify();
                }),
            )
            .text_size(px(13.5))
            .child(fluent_icon(
                icon,
                if t.is_dark { "light" } else { "dark" },
                18.,
            ))
            .child(div().flex_grow(1.).child(label))
            .child(fluent_icon("ChevronRightRegular", "light", 16.))
    }

    fn more_submenu_panel(
        &self,
        left: f32,
        submenu: MeetingMoreSubmenu,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let t = self.theme;
        let content = match submenu {
            MeetingMoreSubmenu::Display => self.display_submenu_content(cx),
            MeetingMoreSubmenu::JoinInfo => div()
                .child(self.popup_section_title(tr(
                    self.locale,
                    "meeting.joinInformation",
                    "Informações para ingresso",
                )))
                .child(self.popup_label_row(
                    "InfoRegular",
                    tr(
                        self.locale,
                        "meeting.meetingInformation",
                        "Informações sobre a reunião",
                    ),
                    false,
                ))
                .child(self.popup_label_row(
                    "InfoRegular",
                    tr(self.locale, "meeting.callHealth", "Integridade da chamada"),
                    false,
                )),
            MeetingMoreSubmenu::Settings => div()
                .child(self.popup_section_title(tr(
                    self.locale,
                    "meeting.controlsTitle",
                    "Configurações da reunião",
                )))
                .child(self.more_submenu_row(
                    "PersonRegular",
                    tr(
                        self.locale,
                        "meeting.accessibilitySettings",
                        "Configurações de acessibilidade",
                    ),
                    MeetingMoreSubmenu::Accessibility,
                    cx,
                ))
                .child(self.popup_label_row(
                    "ChatRegular",
                    tr(
                        self.locale,
                        "meeting.chatBubblesOff",
                        "Não mostrar os balões de chat",
                    ),
                    false,
                ))
                .child(self.popup_label_row(
                    "EyeOff20Regular",
                    tr(self.locale, "meeting.hideMyself", "Ocultar-me"),
                    false,
                ))
                .child(self.popup_divider())
                .child(
                    div()
                        .w_full()
                        .h(px(42.))
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .px(px(12.))
                        .rounded_sm()
                        .hover(|style| style.bg(rgb(t.meeting_control_hover())))
                        .cursor_pointer()
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.open_effects_panel(None, cx);
                                this.dismiss_overlay_menus();
                                cx.notify();
                            }),
                        )
                        .text_size(px(13.5))
                        .child(fluent_icon("VideoRegular", "light", 18.))
                        .child(tr(
                            self.locale,
                            "meeting.moreVideoEffects",
                            "Mais efeitos e configurações de vídeo",
                        )),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(42.))
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .px(px(12.))
                        .rounded_sm()
                        .hover(|style| style.bg(rgb(t.meeting_control_hover())))
                        .cursor_pointer()
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.show_popup(MeetingPopup::Audio);
                                cx.notify();
                            }),
                        )
                        .text_size(px(13.5))
                        .child(fluent_icon("Speaker2Regular", "light", 18.))
                        .child(tr(
                            self.locale,
                            "meeting.audioSettings",
                            "Configurações de áudio",
                        )),
                )
                .child(self.popup_label_row(
                    "PeopleRegular",
                    tr(self.locale, "meeting.optimizeForRoom", "Otimizar para sala"),
                    false,
                )),
            MeetingMoreSubmenu::Accessibility => div()
                .child(self.popup_label_row(
                    "PersonRegular",
                    tr(
                        self.locale,
                        "meeting.accessibilitySettings",
                        "Configurações de acessibilidade",
                    ),
                    false,
                ))
                .child(self.popup_label_row(
                    "ChatRegular",
                    tr(
                        self.locale,
                        "meeting.chatBubblesOff",
                        "Não mostrar os balões de chat",
                    ),
                    false,
                ))
                .child(self.popup_label_row(
                    "EyeOff20Regular",
                    tr(self.locale, "meeting.hideMyself", "Ocultar-me"),
                    false,
                )),
            MeetingMoreSubmenu::GallerySize => div()
                .child(self.popup_section_title(tr(
                    self.locale,
                    "meeting.viewGallerySize",
                    "Gallery size",
                )))
                .children(
                    [4, 9, 16, 49]
                        .into_iter()
                        .map(|size| self.gallery_size_row(size, cx)),
                ),
        };
        self.popup_card(left, 270.).p(px(8.)).child(content)
    }

    fn display_submenu_content(&self, cx: &mut Context<Self>) -> gpui::Div {
        let incoming_video_label = if self.incoming_video_disabled {
            tr(
                self.locale,
                "meeting.viewTurnOnIncomingVideo",
                "Turn on incoming video",
            )
        } else {
            tr(
                self.locale,
                "meeting.viewTurnOffIncomingVideo",
                "Turn off incoming video",
            )
        };
        div()
            .child(self.layout_menu_row(
                "GridRegular",
                tr(self.locale, "meeting.viewGallery", "Gallery"),
                MeetingDisplayMode::Gallery,
                false,
                cx,
            ))
            .child(self.layout_menu_row(
                "PersonRegular",
                tr(self.locale, "meeting.viewSpeaker", "Speaker"),
                MeetingDisplayMode::Speaker,
                false,
                cx,
            ))
            .child(self.popup_divider())
            .child(self.layout_menu_row(
                "ShareScreenStartRegular",
                tr(self.locale, "meeting.viewFocusContent", "Focus on content"),
                MeetingDisplayMode::FocusContent,
                !self.screen_share_active,
                cx,
            ))
            .child(self.display_option_row(
                "GridRegular",
                tr(
                    self.locale,
                    "meeting.viewShowGalleryTop",
                    "Show gallery at top",
                ),
                self.gallery_at_top,
                MeetingDisplayOption::GalleryAtTop,
                cx,
            ))
            .child(self.gallery_size_selector(cx))
            .child(self.popup_divider())
            .child(self.display_option_row(
                if self.incoming_video_disabled {
                    "VideoRegular"
                } else {
                    "VideoOffRegular"
                },
                incoming_video_label,
                self.incoming_video_disabled,
                MeetingDisplayOption::IncomingVideo,
                cx,
            ))
            .child(self.display_option_row(
                "VideoRegular",
                tr(
                    self.locale,
                    "meeting.viewShowVideosFirst",
                    "Show videos first",
                ),
                self.show_videos_first,
                MeetingDisplayOption::VideosFirst,
                cx,
            ))
    }

    fn layout_menu_row(
        &self,
        icon: &'static str,
        label: gpui::SharedString,
        mode: MeetingDisplayMode,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let t = self.theme;
        let selected = self.display_mode == mode;
        let row = div()
            .w_full()
            .h(px(42.))
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(12.))
            .rounded_sm()
            .text_size(px(13.5))
            .text_color(rgb(if disabled {
                t.muted
            } else {
                t.meeting_primary_text()
            }))
            .child(fluent_icon(
                icon,
                if selected { "brand" } else { "light" },
                18.,
            ))
            .child(div().flex_grow(1.).child(label))
            .child(if selected {
                fluent_icon("CheckmarkRegular", "light", 17.)
            } else {
                div().size_0().into_any_element()
            });
        if disabled {
            row
        } else {
            row.hover(|style| style.bg(rgb(t.meeting_control_hover())))
                .cursor_pointer()
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.display_mode = mode;
                        this.dispatch(
                            MeetingLiveAction::ToggleFocusView(mode != MeetingDisplayMode::Gallery),
                            cx,
                        );
                    }),
                )
        }
    }

    fn display_option_row(
        &self,
        icon: &'static str,
        label: gpui::SharedString,
        selected: bool,
        option: MeetingDisplayOption,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let t = self.theme;
        div()
            .w_full()
            .h(px(42.))
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(12.))
            .rounded_sm()
            .text_size(px(13.5))
            .text_color(rgb(t.meeting_primary_text()))
            .hover(|style| style.bg(rgb(t.meeting_control_hover())))
            .cursor_pointer()
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    match option {
                        MeetingDisplayOption::GalleryAtTop => {
                            this.gallery_at_top = !this.gallery_at_top;
                        }
                        MeetingDisplayOption::IncomingVideo => {
                            this.incoming_video_disabled = !this.incoming_video_disabled;
                        }
                        MeetingDisplayOption::VideosFirst => {
                            this.show_videos_first = !this.show_videos_first;
                        }
                    }
                    this.more_submenu = Some(MeetingMoreSubmenu::Display);
                    cx.notify();
                }),
            )
            .child(fluent_icon(
                icon,
                if t.is_dark { "light" } else { "dark" },
                18.,
            ))
            .child(div().flex_grow(1.).child(label))
            .child(if selected {
                fluent_icon("CheckmarkRegular", "light", 17.)
            } else {
                div().size_0().into_any_element()
            })
    }

    fn gallery_size_selector(&self, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let count = self.gallery_size.to_string();
        let people_count = tr_args(
            self.locale,
            "meeting.viewPeopleCount",
            "{count} people",
            [("count", count.as_str())],
        );
        div()
            .w_full()
            .h(px(42.))
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(12.))
            .rounded_sm()
            .hover(|style| style.bg(rgb(t.meeting_control_hover())))
            .cursor_pointer()
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.more_submenu = Some(MeetingMoreSubmenu::GallerySize);
                    cx.notify();
                }),
            )
            .text_size(px(13.5))
            .child(fluent_icon("GridRegular", "light", 18.))
            .child(div().flex_grow(1.).child(tr(
                self.locale,
                "meeting.viewGallerySize",
                "Gallery size",
            )))
            .child(div().text_color(rgb(t.muted)).child(people_count))
            .child(fluent_icon("ChevronRightRegular", "light", 16.))
    }

    fn gallery_size_row(&self, size: usize, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let count = size.to_string();
        let people_count = tr_args(
            self.locale,
            "meeting.viewPeopleCount",
            "{count} people",
            [("count", count.as_str())],
        );
        div()
            .w_full()
            .h(px(38.))
            .flex()
            .items_center()
            .justify_between()
            .px(px(14.))
            .rounded_sm()
            .text_size(px(13.5))
            .hover(|style| style.bg(rgb(t.meeting_control_hover())))
            .cursor_pointer()
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.gallery_size = size;
                    this.more_submenu = Some(MeetingMoreSubmenu::Display);
                    cx.notify();
                }),
            )
            .child(people_count)
            .child(if self.gallery_size == size {
                fluent_icon("CheckmarkRegular", "light", 17.)
            } else {
                div().size_0().into_any_element()
            })
    }

    fn leave_popup(&self, left: f32, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        self.popup_card(left, 190.)
            .p(px(7.))
            .child(
                div()
                    .w_full()
                    .h(px(38.))
                    .flex()
                    .items_center()
                    .px(px(14.))
                    .rounded_sm()
                    .hover(|style| style.bg(rgb(t.meeting_control_hover())))
                    .cursor_pointer()
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.dismiss_overlay_menus();
                            this.dispatch(MeetingLiveAction::Leave, cx);
                        }),
                    )
                    .text_size(px(13.5))
                    .child(tr(self.locale, "meeting.leave", "Sair")),
            )
            .child(self.disabled_menu_row(
                tr(self.locale, "meeting.endMeeting", "Encerrar reunião"),
                false,
            ))
    }

    fn camera_adjustment(
        &self,
        label: &'static str,
        name: &'static str,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let t = self.theme;
        let label_key = match name {
            "autoFraming" => "meeting.autoFraming",
            "brightness" => "meeting.adjustBrightness",
            "softFocus" => "meeting.softFocus",
            _ => name,
        };
        div()
            .p(px(8.))
            .rounded_sm()
            .bg(rgb(if enabled { t.surface2 } else { t.surface }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    let enabled = match name {
                        "autoFraming" => {
                            this.auto_framing = !this.auto_framing;
                            this.auto_framing
                        }
                        "brightness" => {
                            this.adjust_brightness = !this.adjust_brightness;
                            this.adjust_brightness
                        }
                        _ => {
                            this.soft_focus = !this.soft_focus;
                            this.soft_focus
                        }
                    };
                    this.dispatch(
                        MeetingLiveAction::SetCameraAdjustment {
                            name: name.into(),
                            enabled,
                        },
                        cx,
                    );
                }),
            )
            .child(format!(
                "{}  {}",
                if enabled { "✓" } else { "○" },
                tr(self.locale, label_key, label)
            ))
    }
}

fn cycle(current: &str, options: &[&str]) -> String {
    let index = options
        .iter()
        .position(|value| *value == current)
        .unwrap_or(0);
    options[(index + 1) % options.len()].to_owned()
}

fn normalized_meeting_identity(value: &str) -> String {
    let value = value.trim().to_ascii_lowercase();
    value
        .strip_prefix("8:orgid:")
        .or_else(|| value.strip_prefix("orgid:"))
        .unwrap_or(&value)
        .to_owned()
}

fn meeting_user_initials(name: &str) -> String {
    let initials = name
        .split_whitespace()
        .filter_map(|part| part.chars().next())
        .take(2)
        .collect::<String>()
        .to_uppercase();
    if initials.is_empty() {
        "?".to_owned()
    } else {
        initials
    }
}

fn directory_name_highlight(value: &str, query: &str) -> Option<std::ops::Range<usize>> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return None;
    }
    let characters = value.char_indices().collect::<Vec<_>>();
    for start in 0..characters.len() {
        let mut folded = String::new();
        for end in start..characters.len() {
            folded.extend(characters[end].1.to_lowercase());
            if folded == query {
                let start_byte = characters[start].0;
                let end_byte = characters
                    .get(end + 1)
                    .map(|(index, _)| *index)
                    .unwrap_or(value.len());
                return Some(start_byte..end_byte);
            }
            if folded.len() >= query.len() {
                break;
            }
        }
    }
    None
}

fn subtle_participant_tint(base: u32, participant_color: u32, amount: f32) -> u32 {
    let blend = |shift: u32| {
        let base = ((base >> shift) & 0xff) as f32;
        let tint = ((participant_color >> shift) & 0xff) as f32;
        (base + (tint - base) * amount).round() as u32
    };
    (blend(16) << 16) | (blend(8) << 8) | blend(0)
}

fn subdued_participant_color(color: u32) -> u32 {
    let scale = |shift: u32| (((color >> shift) & 0xff) as f32 * 0.38).round() as u32;
    (scale(16) << 16) | (scale(8) << 8) | scale(0)
}

fn connection_quality_bars(level: u8, size_scale: f32, theme: Theme) -> gpui::AnyElement {
    div()
        .w(px(12. * size_scale))
        .h(px(11. * size_scale))
        .flex()
        .items_end()
        .gap(px(size_scale))
        .children((1..=4).map(move |bar: u8| {
            div()
                .w(px(2. * size_scale))
                .h(px((3. + f32::from(bar - 1) * 2.2) * size_scale))
                .rounded_sm()
                .bg(if bar <= level {
                    rgb(theme.color_rgb("meetingControlForeground"))
                } else {
                    theme.color("meetingControlForegroundMuted")
                })
        }))
        .into_any_element()
}

fn participant_video_presentation_state(
    camera: ParticipantCameraState,
    has_frame: bool,
    previous: Option<ParticipantVideoPresentationState>,
) -> ParticipantVideoPresentationState {
    if camera == ParticipantCameraState::Disabled {
        return ParticipantVideoPresentationState::Unavailable;
    }
    if has_frame {
        return ParticipantVideoPresentationState::Receiving;
    }
    if matches!(
        previous,
        Some(
            ParticipantVideoPresentationState::Receiving
                | ParticipantVideoPresentationState::Interrupted
        )
    ) {
        return ParticipantVideoPresentationState::Interrupted;
    }
    if camera == ParticipantCameraState::Enabled {
        ParticipantVideoPresentationState::WaitingForFirstFrame
    } else {
        ParticipantVideoPresentationState::Unavailable
    }
}
