use crate::domain::user::DirectoryPerson;
use crate::ui::{
    assets::fluent_icon,
    chat::avatar_image_source,
    i18n::{Locale, localize_backend_text, tr, tr_args},
    teams::TeamTextField,
    theme::Theme,
    windowing::MEETING_TITLEBAR_HEIGHT_POINTS,
};
use gpui::{
    Animation, AnimationExt, ClipboardItem, Context, Entity, FontWeight, ImageSource,
    InteractiveElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit,
    Pixels, Point, Render, RenderImage, Window, div, img, linear_color_stop, linear_gradient,
    prelude::*, px, rgb,
};
use std::time::Duration;
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};
use superiorteams_media_engine::{VideoSourceInfo, VideoSourceKind};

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
    pub name: String,
    pub initials: String,
    pub color: u32,
    /// True only when the live roster explicitly identifies this participant as organizer.
    pub is_organizer: bool,
    pub microphone: ParticipantMicrophoneState,
    pub speaking: bool,
    pub camera: ParticipantCameraState,
    pub video: ParticipantVideoPresentationState,
    pub connection_quality: Option<u8>,
    pub avatar_source: Option<String>,
    pub in_lobby: bool,
    pub identity_trust: ParticipantIdentityTrust,
}

fn participant_panel_title(locale: Locale) -> gpui::SharedString {
    let fallback = match locale {
        Locale::EnUs => "Participants",
        Locale::Fr => "Participants",
        Locale::PtBr | Locale::Es | Locale::System => "Participantes",
    };
    tr(locale, "meeting.participantsTitle", fallback)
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
    SelectScreenShareSource { id: String, kind: VideoSourceKind },
    OpenPanel(MeetingPanel),
    ClosePanel,
    SearchInvitePeople(String),
    InviteParticipants(Vec<DirectoryPerson>),
    AdmitParticipant(String),
    DenyParticipant(String),
    Leave,
    SelectReaction(String),
    ToggleFocusView(bool),
    StartRecording(bool),
    RaiseHand,
    ChatMessage(String),
    SelectAudioDevice { kind: String, id: String },
    SelectNoiseSuppression(String),
    SetMusicMode(bool),
    SetBackground(String),
    LoadCustomBackground,
    SetCameraAdjustment { name: String, enabled: bool },
    SetSoftFocusStrength(u8),
}

pub struct MeetingLive {
    pub theme: Theme,
    pub locale: Locale,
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
    pub focus_view: bool,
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
    screen_sources: Vec<VideoSourceInfo>,
    pub reaction: String,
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

// Backing-pixel design measurements are converted in render using the active
// display scale, leaving the AppKit traffic lights inside this transparent row.
const LIVE_TOOLBAR_HEIGHT_PHYSICAL: f32 = 82.;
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
        div().child(self.elapsed_label())
    }
}

struct MeetingWaitingPrompt {
    waiting: bool,
    invite_prompt_visible: bool,
    timer_generation: u64,
}

impl Default for MeetingWaitingPrompt {
    fn default() -> Self {
        Self {
            waiting: false,
            invite_prompt_visible: false,
            timer_generation: 0,
        }
    }
}

impl MeetingWaitingPrompt {
    fn set_waiting(&mut self, waiting: bool, cx: &mut Context<Self>) {
        if self.waiting == waiting {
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
        if self.invite_prompt_visible {
            div().child("Convide pessoas a se juntarem a você")
        } else {
            div().child("Aguardando o ingresso de outros participantes...")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        MeetingElapsedClock, MeetingLive, MeetingMoreSubmenu, MeetingPanel, MeetingParticipant,
        MeetingPopup, ParticipantCameraState, ParticipantIdentityTrust, ParticipantMicrophoneState,
        ParticipantVideoPresentationState, participant_video_presentation_state,
    };

    fn lobby_participant(id: &str, in_lobby: bool) -> MeetingParticipant {
        MeetingParticipant {
            id: id.to_owned(),
            name: id.to_owned(),
            initials: id.chars().take(2).collect(),
            color: 0x555555,
            is_organizer: false,
            microphone: ParticipantMicrophoneState::Unknown,
            speaking: false,
            camera: ParticipantCameraState::Unknown,
            video: ParticipantVideoPresentationState::Unavailable,
            connection_quality: None,
            avatar_source: None,
            in_lobby,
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
            focus_view: false,
            hand_raised: false,
            recording: false,
            active_panel: MeetingPanel::None,
            selected_audio_output: "Padrão do sistema".into(),
            selected_audio_input: "Padrão do sistema".into(),
            noise_suppression: "Automático".into(),
            music_mode: false,
            camera_device: "Padrão do sistema".into(),
            background_choice: "none".into(),
            meeting_title: "Reunião de equipe".into(),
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
            reaction: String::new(),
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
        Self {
            theme,
            locale,
            ..Self::default()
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

    fn ensure_invite_search_input(&mut self, scale_factor: f32, cx: &mut Context<Self>) {
        let scale_factor = scale_factor.max(1.);
        if let Some(input) = &self.invite_search_input {
            let theme = self.theme;
            let locale = self.locale;
            input.update(cx, |field, cx| {
                field.set_theme_locale(theme, locale, cx);
                field.set_colors(
                    rgb(theme.meeting_participants_input_background()),
                    theme.meeting_toolbar_divider(),
                    cx,
                );
                field.set_layout_metrics(
                    40. / scale_factor,
                    14. / scale_factor,
                    (12. / scale_factor, 38. / scale_factor),
                    4. / scale_factor,
                    cx,
                );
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
                40. / scale_factor,
                rgb(theme.meeting_participants_input_background()),
                theme.meeting_toolbar_divider(),
                true,
                move |query, app| {
                    let _ = live.update(app, |view, cx| {
                        view.update_invite_search_query(query, cx);
                    });
                },
            )
            .with_id("meeting-invite-search")
            .with_font_size(14. / scale_factor)
            .with_horizontal_insets(12. / scale_factor, 38. / scale_factor)
            .with_corner_radius(4. / scale_factor)
        }));
    }

    fn update_invite_search_query(&mut self, query: String, cx: &mut Context<Self>) {
        if self.invite_search_query == query {
            return;
        }
        self.invite_search_query = query.clone();
        self.invite_search_results.clear();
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
        result: Result<Vec<VideoSourceInfo>, String>,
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
        self.focus_view = false;
        self.active_panel = MeetingPanel::None;
        self.participants_section_expanded = true;
        self.participants_options_open = false;
        self.selected_audio_output = "Padrão do sistema".into();
        self.selected_audio_input = "Padrão do sistema".into();
        self.noise_suppression = "Automático".into();
        self.music_mode = false;
        self.camera_device = "Padrão do sistema".into();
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
        self.reaction.clear();
        self.chat_message.clear();
        self.last_action = None;
        self.invite_open = false;
        self.invite_people_view = false;
        self.invite_search_query.clear();
        self.invite_search_results.clear();
        self.invite_selected_people.clear();
        self.invite_searching = false;
        self.invite_did_search = false;
        self.invite_search_failed = false;
        self.invite_submission = InviteSubmissionState::Idle;
        self.invite_feedback = InviteFeedbackState::None;
        self.ensure_elapsed_clock_entity(cx);
        self.ensure_waiting_prompt_entity(cx);
        if let Some(prompt) = &self.waiting_prompt {
            prompt.update(cx, |prompt, cx| prompt.set_waiting(false, cx));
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
            prompt.update(cx, |prompt, cx| prompt.set_waiting(waiting, cx));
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
    fn glyph(name: &str) -> &'static str {
        match name {
            "MicRegular" => "MicRegular",
            "MicOffRegular" => "MicOffRegular",
            "CameraRegular" => "CameraRegular",
            "CameraOffRegular" => "CameraOffRegular",
            "EmojiRegular" => "EmojiRegular",
            "ShareAndroidRegular" => "ShareAndroidRegular",
            "ShareScreenStartRegular" => "ShareScreenStartRegular",
            "PeopleRegular" => "PeopleRegular",
            "ChatRegular" => "ChatRegular",
            "OptionsRegular" => "OptionsRegular",
            "ShieldSettingsRegular" => "ShieldSettingsRegular",
            "MoreHorizontalRegular" => "MoreHorizontalRegular",
            "ChevronDownRegular" => "ChevronDownRegular",
            "CallEndRegular" => "CallEndRegular",
            "TimerRegular" => "TimerRegular",
            "ShieldCheckmarkRegular" => "ShieldCheckmarkRegular",
            _ => "MoreHorizontalRegular",
        }
    }

    fn is_current_user(&self, participant: &MeetingParticipant) -> bool {
        let current = normalized_meeting_identity(&self.authenticated_user_id);
        !current.is_empty() && current == normalized_meeting_identity(&participant.id)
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
            .text_color(rgb(0xffffff))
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
            .size(px(28. / scale_factor))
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
                20. / scale_factor,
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
        self.ensure_elapsed_clock_entity(cx);
        self.ensure_waiting_prompt_entity(cx);
        self.sync_elapsed_clock(cx);
        if (self.invite_open && self.invite_people_view)
            || self.active_panel == MeetingPanel::People
        {
            self.ensure_invite_search_input(window.scale_factor(), cx);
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
        let participants = self
            .participants
            .iter()
            .filter(|participant| !participant.in_lobby)
            .cloned()
            .collect::<Vec<_>>();
        let visible_participant_count = if self.focus_view {
            participants.len().min(1)
        } else {
            participants.len()
        };
        let scale_factor = window.scale_factor().max(1.);
        let titlebar_height = if cfg!(any(target_os = "macos", target_os = "linux")) {
            MEETING_TITLEBAR_HEIGHT_POINTS
        } else {
            0.
        };
        let toolbar_height = LIVE_TOOLBAR_HEIGHT_PHYSICAL / scale_factor;
        let toolbar_control_height = (74. / scale_factor)
            .max(32.)
            .min((toolbar_height - 4.).max(1.));
        let toolbar_icon_size = 34. / scale_factor;
        let waiting_avatar_size = WAITING_AVATAR_SIZE_PHYSICAL / scale_factor;
        let waiting_message_gap = WAITING_MESSAGE_GAP_PHYSICAL / scale_factor;
        let waiting_message_font_size = WAITING_MESSAGE_FONT_PHYSICAL / scale_factor;
        let window_width = window.bounds().size.width / px(1.);
        let panel = self.active_panel;
        let people_panel_width = if panel == MeetingPanel::People {
            let preferred = if window_width < 620. {
                window_width * 0.44
            } else {
                (window_width * 0.315).clamp(300., 420.)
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
        let columns = if !self.focus_view && grid_width >= 900. {
            2
        } else {
            1
        };
        let rows = visible_participant_count.div_ceil(columns).max(1);
        let tile_width = (grid_width - 12. * (columns - 1) as f32) / columns as f32;
        let tile_height = (grid_height - 12. * (rows - 1) as f32) / rows as f32;
        let remote_screen_image = self.remote_screen_image.clone();
        let screen_share_active = self.screen_share_active;
        let waiting_for_participants = self.is_waiting_for_participants();
        div()
            .w_full()
            .h_full()
            .relative()
            .flex()
            .flex_col()
            .font(crate::ui::theme::application_ui_font())
            .bg(rgb(t.meeting_content_background()))
            .text_color(rgb(t.meeting_primary_text()))
            .child(if cfg!(any(target_os = "macos", target_os = "linux")) {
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
                    .pl(px(if cfg!(target_os = "macos") { 82. } else { 12. }))
                    .pr(px(12.))
                    .bg(rgb(t.meeting_titlebar_background()))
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
                            .gap(px(8. / scale_factor))
                            .child(self.titlebar_more_button(scale_factor, cx))
                            .child(self.authenticated_user_avatar(28. / scale_factor)),
                    )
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
                                18.,
                            ))
                            .child(fluent_icon(
                                "SparkleRegular",
                                if t.is_dark { "muted" } else { "dark" },
                                16.,
                            ))
                            .child(
                                div()
                                    .w(px(64.))
                                    .flex_none()
                                    .text_size(px(12.))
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
                                    "CameraRegular"
                                } else {
                                    "CameraOffRegular"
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
                                    .h(px((toolbar_height - 8.).max(1.)))
                                    .mx(px(5.))
                                    .bg(rgb(t.meeting_toolbar_divider())),
                            )
                            .child(self.toolbar_button(
                                "EmojiRegular",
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
                                "PeopleRegular",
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
                                match self.locale {
                                    Locale::EnUs => "Controls",
                                    Locale::Fr => "Contrôles",
                                    Locale::PtBr | Locale::Es | Locale::System => "Controles",
                                },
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
                                    .id("meeting-live-leave")
                                    .w(px(54.))
                                    .h(px(toolbar_control_height))
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(2.))
                                    .rounded_sm()
                                    .hover(|style| style.bg(rgb(t.meeting_leave_main_hover())))
                                    .cursor_pointer()
                                    .on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.set_visible(false, cx);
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
                                            .text_size(px(7.25))
                                            .line_height(px(10.))
                                            .font_weight(FontWeight::NORMAL)
                                            .whitespace_nowrap()
                                            .text_color(rgb(t.meeting_primary_text()))
                                            .child(tr(self.locale, "meeting.leaveShort", "Sair")),
                                    ),
                            )
                            .child(self.leave_chevron(toolbar_control_height, cx)),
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
                            .h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(rgb(t.meeting_content_background()))
                            .child(if waiting_for_participants {
                                let avatar_left =
                                    ((stage_width - waiting_avatar_size) / 2.).max(0.);
                                let avatar_top =
                                    ((content_height - waiting_avatar_size) / 2.).max(0.);
                                let message_top = content_height / 2.
                                    + waiting_avatar_size / 2.
                                    + waiting_message_gap;
                                div()
                                    .absolute()
                                    .inset_0()
                                    .child(
                                        div()
                                            .absolute()
                                            .left(px(avatar_left))
                                            .top(px(avatar_top))
                                            .child(
                                                self.authenticated_user_avatar(waiting_avatar_size),
                                            ),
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
                                            .text_size(px(waiting_message_font_size))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(t.meeting_primary_text()))
                                            .child(waiting_prompt.clone()),
                                    )
                            } else if participants.is_empty() {
                                div()
                                    .w(px((grid_width * 0.65).min(520.)))
                                    .text_size(px(15.))
                                    .text_color(rgb(if self.call_issue.is_empty() {
                                        t.muted
                                    } else {
                                        t.danger
                                    }))
                                    .text_center()
                                    .child(if !self.call_issue.is_empty() {
                                        localize_backend_text(self.locale, &self.call_issue)
                                    } else if self.call_state == "connected" {
                                        "Aguardando participantes".into()
                                    } else {
                                        "Conectando à reunião…".into()
                                    })
                            } else {
                                div()
                                    .w(px(grid_width))
                                    .h(px(grid_height))
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(12.))
                                    .children(
                                        participants
                                            .iter()
                                            .take(if self.focus_view {
                                                1
                                            } else {
                                                participants.len()
                                            })
                                            .enumerate()
                                            .map(|(index, participant)| {
                                                self.participant_tile(
                                                    participant,
                                                    tile_width,
                                                    tile_height,
                                                    index == 0,
                                                )
                                            }),
                                    )
                            })
                            .when_some(remote_screen_image, |this, frame| {
                                if screen_share_active {
                                    this.child(
                                        div()
                                            .absolute()
                                            .inset_0()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                div()
                                                    .w_full()
                                                    .h_full()
                                                    .max_w(px(1100.))
                                                    .max_h(px(760.))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(
                                                        img(frame)
                                                            .size_full()
                                                            .object_fit(ObjectFit::Contain),
                                                    ),
                                            ),
                                    )
                                } else {
                                    this
                                }
                            })
                            .child(if self.screen_share_active {
                                div()
                                    .absolute()
                                    .top(px(16.))
                                    .right(px(16.))
                                    .p(px(8.))
                                    .rounded_sm()
                                    .bg(rgb(t.surface))
                                    .child("Compartilhamento de tela recebido")
                            } else {
                                div()
                            })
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
                    .child(if !self.reaction.is_empty() {
                        div()
                            .absolute()
                            .bottom(px(30.))
                            .left(px(20.))
                            .p(px(8.))
                            .rounded_md()
                            .bg(rgb(t.surface2))
                            .text_size(px(26.))
                            .child(self.reaction.clone())
                    } else {
                        div()
                    })
                    .child(if let Some(person) = lobby_participant {
                        self.lobby_notification(&person, scale_factor, window_width, cx)
                    } else {
                        div().into_any_element()
                    }),
            )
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
            .bg(gpui::rgba(0x00000099))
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
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(t.line))
                    .bg(rgb(0x292929))
                    .text_color(rgb(t.text))
                    .shadow_lg()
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
            .border_color(rgb(0x555555))
            .bg(gpui::rgba(0x00000000))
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
        let scale_factor = window.scale_factor().max(1.);
        let scaled = |physical: f32| physical / scale_factor;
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
            .map(|person| self.invite_person_row(person, scale_factor, cx))
            .collect::<Vec<_>>();
        let search_input = self
            .invite_search_input
            .clone()
            .map(|input| {
                let focused = input.read(cx).is_focused(window);
                div()
                    .relative()
                    .w_full()
                    .h(px(scaled(40.)))
                    .child(input)
                    .child(
                        div()
                            .absolute()
                            .top(px(0.))
                            .right(px(scaled(10.)))
                            .h(px(scaled(40.)))
                            .flex()
                            .items_center()
                            .child(fluent_icon(
                                "SearchRegular",
                                if focused { "brand" } else { "muted" },
                                scaled(17.),
                            )),
                    )
                    .child(if focused {
                        div()
                            .absolute()
                            .left(px(scaled(1.)))
                            .right(px(scaled(1.)))
                            .bottom(px(scaled(0.)))
                            .h(px(scaled(2.)))
                            .bg(rgb(t.meeting_active_accent()))
                    } else {
                        div()
                    })
                    .into_any_element()
            })
            .unwrap_or_else(|| div().h(px(scaled(40.))).into_any_element());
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
                        .text_color(rgb(0xffffff))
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
        scale_factor: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        let scale_factor = scale_factor.max(1.);
        let scaled = |physical: f32| physical / scale_factor;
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
        let address = person
            .mail
            .as_deref()
            .or(person.user_principal_name.as_deref())
            .unwrap_or_default()
            .to_owned();
        let person_for_click = person.clone();
        div()
            .id(format!("meeting-invite-person-{}", person.id))
            .w_full()
            .flex()
            .items_center()
            .gap(px(scaled(12.)))
            .rounded(px(scaled(8.)))
            .px(px(scaled(12.)))
            .py(px(scaled(10.)))
            .hover(|style| style.bg(rgb(t.surface2)))
            .cursor_pointer()
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.toggle_invite_person(person_for_click.clone(), cx)
                }),
            )
            .child(
                div()
                    .size(px(scaled(36.)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(rgb(if selected { t.brand } else { t.surface2 }))
                    .text_color(rgb(if selected { 0xffffff } else { t.muted }))
                    .child(fluent_icon(
                        if selected {
                            "CheckmarkRegular"
                        } else {
                            "PeopleTeamRegular"
                        },
                        if selected { "light" } else { "muted" },
                        17.,
                    )),
            )
            .child(
                div()
                    .min_w(px(0.))
                    .flex_grow(1.)
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(px(scaled(13.)))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(t.text))
                            .truncate()
                            .child(name),
                    )
                    .when(!address.is_empty(), |row| {
                        row.child(
                            div()
                                .text_size(px(scaled(11.)))
                                .text_color(rgb(t.muted))
                                .truncate()
                                .child(address),
                        )
                    }),
            )
            .when(selected, |row| {
                row.child(fluent_icon("CheckmarkRegular", "brand", 17.))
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
                        VideoSourceKind::Display | VideoSourceKind::Window
                    )
            })
            .cloned()
            .map(|source| self.screen_source_row(source, cx))
            .collect::<Vec<_>>();
        let content = if self.screen_source_picker_loading {
            div()
                .p(px(16.))
                .text_color(rgb(t.muted))
                .child("Procurando telas e janelas disponíveis…")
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
                .child("Nenhuma tela ou janela disponível")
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
                .child("Parar compartilhamento")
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
            .bg(gpui::rgba(0x00000099))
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
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(t.line))
                    .bg(rgb(t.surface))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_size(px(16.))
                            .text_color(rgb(t.text))
                            .child("Compartilhar tela ou janela")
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
        source: VideoSourceInfo,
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
            .shadow_lg()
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
                            .bg(rgb(0xffffff))
                            .text_size(px(12. / scale))
                            .line_height(px(15. / scale))
                            .text_color(rgb(0x242424))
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
                            .bg(gpui::rgba(0x00000000))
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
                            .text_color(rgb(0xffffff))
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
            "CameraRegular" | "CameraOffRegular" => 1,
            "ShareAndroidRegular" | "ShareScreenStartRegular" => 2,
            "EmojiRegular" => 3,
            "ChatRegular" => 4,
            "PeopleRegular" => 5,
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
            fluent_icon(Self::glyph(icon), icon_tone, icon_size)
        };
        let participant_count = if intent == 5 {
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
            .gap(px(2.))
            .rounded_sm()
            .bg(gpui::rgba(0x00000000))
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
                                this.dismiss_overlay_menus();
                                this.dispatch(
                                    MeetingLiveAction::ToggleMicrophone(!this.microphone_on),
                                    cx,
                                );
                            }
                            1 => {
                                this.dismiss_overlay_menus();
                                this.dispatch(MeetingLiveAction::ToggleCamera(!this.camera_on), cx);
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
                    .child(icon_element)
                    .when(intent == 5 && participant_count > 0, |this| {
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
                                .text_color(rgb(0xffffff))
                                .child(if participant_count > 99 {
                                    "99+".to_owned()
                                } else if participant_count > 9 {
                                    "9+".to_owned()
                                } else {
                                    participant_count.to_string()
                                }),
                        )
                    }),
            )
            .child(
                div()
                    .w_full()
                    .px(px(1.))
                    .text_center()
                    .text_size(px(7.25))
                    .line_height(px(10.))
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
            2 => Some("Compartilhamento de tela ainda não está disponível"),
            _ => None,
        };
        if let Some(tooltip) = unavailable_tooltip {
            element.tooltip(move |_, cx| {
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
                14.,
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
            .rounded_sm()
            .hover(|style| style.bg(rgb(t.meeting_leave_menu_hover())))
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
                14.,
            ))
    }

    fn participant_tile(
        &self,
        participant: &MeetingParticipant,
        tile_width: f32,
        tile_height: f32,
        first_participant: bool,
    ) -> impl IntoElement {
        let t = self.theme;
        let avatar_size = (tile_height * 0.48)
            .min(tile_width * 0.5)
            .min(184.0)
            .max(0.0);
        let video_frame = (participant.video == ParticipantVideoPresentationState::Receiving)
            .then(|| self.participant_video_frames.get(&participant.id).cloned())
            .flatten();
        let participant_photo = if self.is_current_user(participant) {
            self.authenticated_user_image.clone()
        } else {
            participant
                .avatar_source
                .as_deref()
                .and_then(avatar_image_source)
        };
        div()
            .w(px(tile_width))
            .h(px(tile_height))
            .min_h(px(210.))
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
                        participant.color,
                        0.06,
                    )),
                    0.,
                ),
                linear_color_stop(
                    rgb(subtle_participant_tint(
                        t.meeting_participant_tile_end(),
                        participant.color,
                        0.035,
                    )),
                    1.,
                ),
            ))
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
                    .text_color(rgb(0xffffff))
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
                                        .text_color(rgb(0xffffff))
                                        .child(initials.clone())
                                        .into_any_element()
                                }),
                        )
                    })
                    .into_any_element()
            })
            .child(
                div()
                    .absolute()
                    .bottom(px(10.))
                    .left(px(10.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .p(px(8.))
                    .rounded_sm()
                    .bg(gpui::rgba(0xa6000000))
                    .child(participant.connection_quality.map_or_else(
                        || div().into_any_element(),
                        |level| {
                            div()
                                .w(px(12.))
                                .h(px(11.))
                                .flex()
                                .items_end()
                                .gap(px(1.))
                                .children((1..=4).map(move |bar| {
                                    div()
                                        .w(px(2.))
                                        .h(px(3. + (bar - 1) as f32 * 2.2))
                                        .rounded_sm()
                                        .bg(if bar <= i32::from(level) {
                                            rgb(0xffffff)
                                        } else {
                                            gpui::rgba(0x66ffffff)
                                        })
                                }))
                                .into_any_element()
                        },
                    ))
                    .child(
                        div()
                            .max_w(px(250.))
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_size(px(12.))
                            .text_color(rgb(0xffffff))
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
                            ),
                    ),
            )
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
    }

    fn participants_panel_view(
        &self,
        window: &Window,
        width: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        let scale_factor = window.scale_factor().max(1.);
        let scaled = |physical: f32| physical / scale_factor;
        let current_participants = self
            .participants
            .iter()
            .filter(|participant| !participant.in_lobby)
            .collect::<Vec<_>>();
        let lobby_participants = self
            .participants
            .iter()
            .filter(|participant| participant.in_lobby)
            .collect::<Vec<_>>();
        let search_input = if self.invite_open && self.invite_people_view {
            div().h(px(scaled(40.))).into_any_element()
        } else {
            self.invite_search_input
                .clone()
                .map(|input| {
                    let focused = input.read(cx).is_focused(window);
                    div()
                        .relative()
                        .w_full()
                        .h(px(scaled(40.)))
                        .child(input)
                        .child(
                            div()
                                .absolute()
                                .top(px(0.))
                                .right(px(scaled(10.)))
                                .h(px(scaled(40.)))
                                .flex()
                                .items_center()
                                .child(fluent_icon(
                                    "SearchRegular",
                                    if focused { "brand" } else { "muted" },
                                    scaled(17.),
                                )),
                        )
                        .child(if focused {
                            div()
                                .absolute()
                                .left(px(scaled(1.)))
                                .right(px(scaled(1.)))
                                .bottom(px(scaled(0.)))
                                .h(px(scaled(2.)))
                                .bg(rgb(t.meeting_active_accent()))
                        } else {
                            div()
                        })
                        .into_any_element()
                })
                .unwrap_or_else(|| div().h(px(scaled(40.))).into_any_element())
        };
        let query_len = self.invite_search_query.trim().chars().count();
        let searching_people = query_len >= 2;
        let directory_rows = self
            .invite_search_results
            .iter()
            .cloned()
            .map(|person| self.invite_person_row(person, scale_factor, cx))
            .collect::<Vec<_>>();
        let participant_rows = current_participants
            .iter()
            .map(|participant| self.participant_roster_row(participant, false, scale_factor, cx))
            .collect::<Vec<_>>();
        let lobby_rows = lobby_participants
            .iter()
            .map(|participant| self.participant_roster_row(participant, true, scale_factor, cx))
            .collect::<Vec<_>>();
        let current_count = current_participants.len();
        let lobby_count = lobby_participants.len();
        let search_status = if query_len < 2 {
            div()
                .px(px(scaled(12.)))
                .py(px(scaled(12.)))
                .text_size(px(scaled(12.)))
                .text_color(rgb(t.muted))
                .child("Digite pelo menos 2 caracteres para pesquisar no diretório.")
                .into_any_element()
        } else if self.invite_searching {
            div()
                .px(px(scaled(12.)))
                .py(px(scaled(12.)))
                .text_size(px(scaled(12.)))
                .text_color(rgb(t.muted))
                .child("Pesquisando pessoas…")
                .into_any_element()
        } else if self.invite_search_failed {
            div()
                .px(px(scaled(12.)))
                .py(px(scaled(12.)))
                .text_size(px(scaled(12.)))
                .text_color(rgb(t.danger))
                .child("Não foi possível pesquisar pessoas no diretório.")
                .into_any_element()
        } else if self.invite_did_search && self.invite_search_results.is_empty() {
            div()
                .px(px(scaled(12.)))
                .py(px(scaled(12.)))
                .text_size(px(scaled(12.)))
                .text_color(rgb(t.muted))
                .child("Nenhuma pessoa encontrada.")
                .into_any_element()
        } else {
            div().into_any_element()
        };
        let invite_status = match self.invite_submission {
            InviteSubmissionState::Idle => div().into_any_element(),
            InviteSubmissionState::Pending => div()
                .mt(px(scaled(8.)))
                .text_size(px(scaled(12.)))
                .text_color(rgb(t.muted))
                .child("Enviando convite…")
                .into_any_element(),
            InviteSubmissionState::Success => div()
                .mt(px(scaled(8.)))
                .text_size(px(scaled(12.)))
                .text_color(rgb(t.success))
                .child("Solicitação de convite enviada à reunião.")
                .into_any_element(),
            InviteSubmissionState::Failed => div()
                .mt(px(scaled(8.)))
                .text_size(px(scaled(12.)))
                .text_color(rgb(t.danger))
                .child("Não foi possível adicionar as pessoas à reunião.")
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
                    .h(px(scaled(58.)))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(scaled(8.)))
                    .px(px(scaled(20.)))
                    .border_b_1()
                    .border_color(rgb(t.meeting_toolbar_divider()))
                    .child(
                        div()
                            .min_w(px(0.))
                            .flex_grow(1.)
                            .text_size(px(scaled(18.)))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(participant_panel_title(self.locale)),
                    )
                    .child(
                        div()
                            .id("meeting-people-options")
                            .size(px(scaled(32.)))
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
                                    this.participants_options_open =
                                        !this.participants_options_open;
                                    cx.notify();
                                }),
                            )
                            .child(fluent_icon("MoreHorizontalRegular", icon_tone, scaled(18.))),
                    )
                    .child(
                        div()
                            .id("meeting-people-close")
                            .size(px(scaled(32.)))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .text_color(rgb(t.muted))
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
                            .child(fluent_icon("DismissRegular", icon_tone, scaled(18.))),
                    ),
            )
            .child(
                div()
                    .px(px(scaled(20.)))
                    .pt(px(scaled(14.)))
                    .child(search_input),
            )
            .child(
                div()
                    .id("meeting-people-share-invite")
                    .mx(px(scaled(20.)))
                    .mt(px(scaled(10.)))
                    .h(px(scaled(40.)))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(scaled(8.)))
                    .rounded(px(scaled(5.)))
                    .border_1()
                    .border_color(rgb(t.meeting_toolbar_divider()))
                    .text_size(px(scaled(13.)))
                    .text_color(rgb(t.meeting_primary_text()))
                    .hover(|style| style.bg(rgb(t.meeting_control_hover())))
                    .cursor_pointer()
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.open_invite_dialog(cx)),
                    )
                    .child(fluent_icon("ShareRegular", icon_tone, scaled(16.)))
                    .child("Compartilhar convite"),
            )
            .child(if searching_people {
                div()
                    .id("meeting-people-directory-results")
                    .flex_grow(1.)
                    .min_h(px(0.))
                    .flex()
                    .flex_col()
                    .mt(px(scaled(12.)))
                    .px(px(scaled(12.)))
                    .overflow_y_scroll()
                    .children(directory_rows)
                    .child(search_status)
                    .child(if selected_count > 0 {
                        div()
                            .mx(px(scaled(8.)))
                            .mt(px(scaled(8.)))
                            .text_size(px(scaled(12.)))
                            .text_color(rgb(t.muted))
                            .child(format!("Selecionadas: {selected_count}"))
                    } else {
                        div()
                    })
                    .child(invite_status)
                    .child(if selected_count > 0 {
                        div()
                            .id("meeting-people-add-selected")
                            .mt(px(scaled(12.)))
                            .mx(px(scaled(8.)))
                            .h(px(scaled(40.)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(scaled(5.)))
                            .bg(rgb(t.meeting_active_accent()))
                            .text_size(px(scaled(13.)))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(0xffffff))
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
                            .child("Adicionar à reunião")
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
                    .mt(px(scaled(14.)))
                    .overflow_y_scroll()
                    .child(
                        div()
                            .id("meeting-people-current-section")
                            .h(px(scaled(40.)))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(scaled(8.)))
                            .px(px(scaled(20.)))
                            .text_size(px(scaled(14.)))
                            .font_weight(FontWeight::MEDIUM)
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
                                scaled(14.),
                            ))
                            .child(format!("Nesta reunião ({current_count})")),
                    )
                    .children(if self.participants_section_expanded {
                        participant_rows
                    } else {
                        Vec::new()
                    })
                    .child(if lobby_count > 0 {
                        div()
                            .h(px(scaled(40.)))
                            .flex_none()
                            .flex()
                            .items_center()
                            .px(px(scaled(20.)))
                            .mt(px(scaled(8.)))
                            .text_size(px(scaled(14.)))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(t.meeting_secondary_text()))
                            .child(format!("Na sala de espera ({lobby_count})"))
                    } else {
                        div()
                    })
                    .children(lobby_rows)
                    .when_some(self.admission_error.clone(), |list, error| {
                        list.child(
                            div()
                                .px(px(scaled(20.)))
                                .py(px(scaled(8.)))
                                .text_size(px(scaled(12.)))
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
                        .top(px(scaled(48.)))
                        .right(px(scaled(56.)))
                        .w(px(scaled(236.)))
                        .p(px(scaled(6.)))
                        .rounded(px(scaled(6.)))
                        .border_1()
                        .border_color(rgb(t.meeting_toolbar_divider()))
                        .bg(rgb(t.meeting_toolbar_background()))
                        .shadow_lg()
                        .child(
                            div()
                                .id("meeting-people-lobby-notifications")
                                .w_full()
                                .min_h(px(scaled(40.)))
                                .flex()
                                .items_center()
                                .px(px(scaled(10.)))
                                .rounded_sm()
                                .text_size(px(scaled(13.)))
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
                                    "Reativar notificações do lobby"
                                } else {
                                    "Silenciar notificações do lobby"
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
        scale_factor: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        let scale_factor = scale_factor.max(1.);
        let scaled = move |physical: f32| physical / scale_factor;
        let participant_id = participant.id.clone();
        let is_current_user = self.is_current_user(participant);
        let avatar_size = scaled(34.);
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
            Some("Aguardando no lobby")
        } else if participant.is_organizer {
            Some("Organizador")
        } else {
            match participant.identity_trust {
                ParticipantIdentityTrust::Unknown | ParticipantIdentityTrust::Familiar => None,
                ParticipantIdentityTrust::Unverified => Some("Não verificado"),
                ParticipantIdentityTrust::Unfamiliar => Some("Não familiar"),
                ParticipantIdentityTrust::Guest => Some("Convidado"),
                ParticipantIdentityTrust::EmailVerified => Some("Email verificado"),
            }
        };
        let microphone = match participant.microphone {
            ParticipantMicrophoneState::Unknown => div().size(px(scaled(18.))).into_any_element(),
            ParticipantMicrophoneState::Muted => fluent_icon("MicOffRegular", "muted", scaled(17.)),
            ParticipantMicrophoneState::Open => fluent_icon(
                "MicRegular",
                if participant.speaking {
                    "brand"
                } else {
                    "muted"
                },
                scaled(17.),
            ),
        };
        let admission_pending = self.admission_pending.contains(&participant_id);
        let admission_confirming = self.admission_confirming.contains(&participant_id);
        div()
            .id(format!("meeting-participant-row-{}", participant.id))
            .w_full()
            .min_h(px(scaled(51.)))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(scaled(12.)))
            .px(px(scaled(20.)))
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
                    .text_size(px(scaled(11.)))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(0xffffff))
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
                                        .text_size(px(scaled(11.)))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(0xffffff))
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
                    .gap(px(scaled(1.)))
                    .child(
                        div()
                            .min_w(px(0.))
                            .text_size(px(scaled(14.)))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(rgb(t.meeting_primary_text()))
                            .truncate()
                            .child(participant.name.clone()),
                    )
                    .when_some(secondary, |text, secondary| {
                        text.child(
                            div()
                                .min_w(px(0.))
                                .text_size(px(scaled(12.)))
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
                    .px(px(scaled(10.)))
                    .py(px(scaled(5.)))
                    .rounded_sm()
                    .text_size(px(scaled(12.)))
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
                                    "Reativar notificações do lobby"
                                } else {
                                    "Silenciar notificações do lobby"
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
                                        .text_color(rgb(0xffffff))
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
                                        .text_color(rgb(0xffffff))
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
                    .child("O chat desta reunião ainda não está conectado."),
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
                                    this.selected_audio_output = cycle(
                                        &this.selected_audio_output,
                                        &[
                                            "Padrão do sistema",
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
                                    this.selected_audio_input = cycle(
                                        &this.selected_audio_input,
                                        &[
                                            "Padrão do sistema",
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
                                            this.noise_suppression = cycle(
                                                &this.noise_suppression,
                                                &["Automático", "Baixa", "Desativada"],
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
                                    this.camera_device = cycle(
                                        &this.camera_device,
                                        &["Padrão do sistema", "Integrated Camera", "USB Camera"],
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
            .shadow_lg()
            .text_color(rgb(self.theme.meeting_primary_text()))
    }

    fn popup_section_title(&self, title: &'static str) -> gpui::Div {
        div()
            .w_full()
            .px(px(14.))
            .pt(px(15.))
            .pb(px(8.))
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(self.theme.meeting_primary_text()))
            .child(title)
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
                    .border_color(rgb(if selected { t.brand_bright } else { 0xa6a6a6 }))
                    .when(selected, |radio| {
                        radio.child(div().size(px(8.)).rounded_full().bg(rgb(t.brand_bright)))
                    }),
            )
    }

    fn popup_label_row(&self, icon: &'static str, label: &'static str, muted: bool) -> gpui::Div {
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
            .child(self.popup_section_title("Viva-voz"))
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
            .child(self.popup_section_title("Microfone"))
            .child(self.popup_radio_row("MicRegular", self.selected_audio_input.clone(), true))
            .child(self.popup_label_row("MicRegular", "Nível de entrada", true))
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
            .child(self.popup_switch_row("Áudio espacial", false, false))
            .child(self.popup_switch_row("Supressão de ruído", true, false))
            .child(self.popup_radio_row("MicRegular", "Somente ruído de fundo".into(), true))
            .child(self.popup_radio_row("MicRegular", "Isolamento de voz".into(), false))
            .child(self.popup_divider())
            .child(self.popup_label_row("Settings24Regular", "Mais configurações de áudio", false))
    }

    fn popup_switch_row(&self, label: &'static str, enabled: bool, disabled: bool) -> gpui::Div {
        let t = self.theme;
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
                    .bg(rgb(if enabled { t.brand_bright } else { 0x292929 }))
                    .child(
                        div()
                            .size(px(14.))
                            .ml(px(if enabled { 14. } else { 0. }))
                            .rounded_full()
                            .bg(rgb(if enabled { 0x1f1f1f } else { t.muted2 })),
                    ),
            )
    }

    fn video_popup(&self, left: f32, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let background_button = |this: &Self,
                                 label: &'static str,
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
                    .child("Efeitos e configurações"),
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
                    .child("Avatares"),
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
                .child(self.popup_section_title("Selecione um avatar"))
                .child(self.popup_label_row("PersonRegular", "Habilitar avatares", true));
        }
        panel = panel
            .child(self.popup_section_title("Câmera"))
            .child(self.popup_radio_row("CameraRegular", self.camera_device.clone(), true))
            .child(self.popup_divider())
            .child(self.popup_section_title("Telas de fundo"))
            .child(div().flex().gap(px(6.)).px(px(12.)).children([
                background_button(self, "Nenhum", Some("none"), cx).into_any_element(),
                background_button(self, "Desfoque", Some("blur"), cx).into_any_element(),
                background_button(self, "Efeitos", None, cx).into_any_element(),
            ]))
            .child(self.popup_divider())
            .child(self.video_adjustment_switch(
                "Ajustar brilho",
                "brightness",
                self.adjust_brightness,
                cx,
            ))
            .child(self.video_adjustment_switch("Foco suave", "softFocus", self.soft_focus, cx))
            .child(self.popup_divider())
            .child(self.popup_label_row(
                "Settings24Regular",
                "Mais efeitos e configurações de vídeo",
                false,
            ));
        panel
    }

    fn video_adjustment_switch(
        &self,
        label: &'static str,
        name: &'static str,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let t = self.theme;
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
                    .bg(rgb(if enabled { t.brand_bright } else { 0x292929 }))
                    .child(
                        div()
                            .size(px(14.))
                            .ml(px(if enabled { 14. } else { 0. }))
                            .rounded_full()
                            .bg(rgb(if enabled { 0x1f1f1f } else { t.muted2 })),
                    ),
            )
    }

    fn reactions_popup(&self, left: f32, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let reactions = ["👍", "❤️", "😂", "😮", "😢", "😡"];
        self.popup_card(left, 300.)
            .p(px(10.))
            .child(div().flex().items_center().justify_between().children(
                reactions.into_iter().map(|reaction| {
                    div()
                        .id(format!("meeting-reaction-{reaction}"))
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
                                this.reaction = reaction.to_owned();
                                this.dismiss_overlay_menus();
                                this.dispatch(
                                    MeetingLiveAction::SelectReaction(reaction.to_owned()),
                                    cx,
                                );
                            }),
                        )
                        .child(reaction)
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
                        "Abaixar a mão"
                    } else {
                        "Levantar a mão"
                    }),
            )
    }

    fn controls_popup(&self, left: f32, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        self.popup_card(left, 286.)
            .p(px(6.))
            .child(self.disabled_menu_row("Bloquear a Reunião", false))
            .child(self.checked_menu_row("Habilitar lobby", true))
            .child(self.popup_divider())
            .child(
                div()
                    .px(px(14.))
                    .pt(px(10.))
                    .pb(px(4.))
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(t.muted))
                    .child("Permitir que todos os participantes:"),
            )
            .child(self.checked_menu_row("Apresentar", true))
            .child(self.checked_menu_row("Chat", true))
            .child(
                self.checked_menu_row("Desativar o som deles mesmos", true)
                    .opacity(0.45),
            )
            .child(
                self.checked_menu_row("Ativar suas câmeras", true)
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
                    .child("Exibir mais opções"),
            )
    }

    fn checked_menu_row(&self, label: &'static str, selected: bool) -> gpui::Div {
        let t = self.theme;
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

    fn disabled_menu_row(&self, label: &'static str, danger: bool) -> gpui::Div {
        let t = self.theme;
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
        let app_tile = |icon: &'static str, label: &'static str| {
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
                    app_tile("RecordRegular", "Gravar"),
                    app_tile("DocumentTextRegular", "Transcrever"),
                    app_tile("TimerRegular", "Temporizador"),
                ]))
                .child(div().flex().justify_center().children([
                    app_tile("DocumentRegular", "Anotações"),
                    app_tile("ClosedCaptionRegular", "Legendas"),
                    app_tile("GridRegular", "Salas"),
                ]))
                .child(div().flex().justify_center().children([
                    app_tile("ChatRegular", "RTT"),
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
                        .child("Obtenha mais aplicativos e agentes"),
                )
                .child(self.popup_divider())
                .child(self.more_submenu_row(
                    "GridRegular",
                    "Exibição",
                    MeetingMoreSubmenu::Display,
                    cx,
                ))
                .child(self.more_submenu_row(
                    "InfoRegular",
                    "Informações para ingresso",
                    MeetingMoreSubmenu::JoinInfo,
                    cx,
                ))
                .child(self.more_submenu_row(
                    "Settings24Regular",
                    "Configurações",
                    MeetingMoreSubmenu::Settings,
                    cx,
                ))
                .child(self.popup_label_row(
                    "ShieldCheckmarkRegular",
                    "Relatar uma preocupação",
                    false,
                ))
                .child(self.popup_label_row("InfoRegular", "Ajuda", false)),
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
        label: &'static str,
        submenu: MeetingMoreSubmenu,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let t = self.theme;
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
                .child(self.popup_section_title("Informações para ingresso"))
                .child(self.popup_label_row("InfoRegular", "Informações sobre a reunião", false))
                .child(self.popup_label_row("InfoRegular", "Integridade da chamada", false)),
            MeetingMoreSubmenu::Settings => div()
                .child(self.popup_section_title("Configurações"))
                .child(self.more_submenu_row(
                    "PersonRegular",
                    "Configurações de acessibilidade",
                    MeetingMoreSubmenu::Accessibility,
                    cx,
                ))
                .child(self.popup_label_row("ChatRegular", "Não mostrar os balões de chat", false))
                .child(self.popup_label_row("EyeOff20Regular", "Ocultar-me", false))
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
                        .child("Efeitos de vídeo e configurações"),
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
                        .child("Configurações de áudio"),
                )
                .child(self.popup_label_row("PeopleRegular", "Otimizar para sala", false)),
            MeetingMoreSubmenu::Accessibility => div()
                .child(self.popup_label_row(
                    "PersonRegular",
                    "Configurações de acessibilidade",
                    false,
                ))
                .child(self.popup_label_row("ChatRegular", "Não mostrar os balões de chat", false))
                .child(self.popup_label_row("EyeOff20Regular", "Ocultar-me", false)),
            MeetingMoreSubmenu::GallerySize => div()
                .child(self.popup_section_title("Tamanho da galeria"))
                .children(
                    [4, 9, 16, 49]
                        .into_iter()
                        .map(|size| self.gallery_size_row(size, cx)),
                ),
        };
        self.popup_card(left, 270.).p(px(8.)).child(content)
    }

    fn display_submenu_content(&self, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        div()
            .child(self.layout_menu_row("GridRegular", "Galeria", !self.focus_view, false, cx))
            .child(self.layout_menu_row("PersonRegular", "Locutor", self.focus_view, false, cx))
            .child(self.popup_divider())
            .child(
                self.disabled_menu_row("Foco no conteúdo", false)
                    .opacity(0.45),
            )
            .child(self.popup_label_row("GridRegular", "Mostrar galeria na parte superior", false))
            .child(self.gallery_size_selector(cx))
            .child(self.popup_divider())
            .child(self.popup_label_row("VideoOffRegular", "Desativar outros vídeos", false))
            .child(self.popup_label_row("VideoRegular", "Mostrar vídeos primeiro", false))
            .when(t.is_dark, |this| this)
    }

    fn layout_menu_row(
        &self,
        icon: &'static str,
        label: &'static str,
        selected: bool,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let t = self.theme;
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
                        this.focus_view = label == "Locutor";
                        this.dispatch(MeetingLiveAction::ToggleFocusView(this.focus_view), cx);
                    }),
                )
        }
    }

    fn gallery_size_selector(&self, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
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
            .child(div().flex_grow(1.).child("Tamanho da galeria"))
            .child(
                div()
                    .text_color(rgb(t.muted))
                    .child(format!("{} pessoas", self.gallery_size)),
            )
            .child(fluent_icon("ChevronRightRegular", "light", 16.))
    }

    fn gallery_size_row(&self, size: usize, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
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
            .child(format!("{size} pessoas"))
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
                            this.set_visible(false, cx);
                            this.dispatch(MeetingLiveAction::Leave, cx);
                        }),
                    )
                    .text_size(px(13.5))
                    .child("Sair"),
            )
            .child(self.disabled_menu_row("Encerrar Reunião", false))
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

fn subtle_participant_tint(base: u32, participant_color: u32, amount: f32) -> u32 {
    let blend = |shift: u32| {
        let base = ((base >> shift) & 0xff) as f32;
        let tint = ((participant_color >> shift) & 0xff) as f32;
        (base + (tint - base) * amount).round() as u32
    };
    (blend(16) << 16) | (blend(8) << 8) | blend(0)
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
