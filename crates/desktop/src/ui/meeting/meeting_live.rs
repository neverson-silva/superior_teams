use super::meeting_layout_engine::{
    LayoutBounds, MeetingLayoutMode, MeetingLayoutRequest, MeetingLayoutResult,
    ResolvedMeetingLayoutMode, solve_meeting_layout,
};
use crate::domain::media::{ScreenShareSourceInfo, ScreenShareSourceKind};
use crate::domain::meeting::{
    LiveMeetingReaction, MeetingParticipantMedia, MeetingParticipantRole, MeetingReactionKind,
};
use crate::domain::user::DirectoryPerson;
use crate::ui::{
    assets::{fluent_icon, tinted_fluent_icon},
    chat::{PresenceBadgeVariant, avatar_image_source, avatar_presence_badge},
    i18n::{Locale, localize_backend_text, tr, tr_args},
    teams::TeamTextField,
    theme::{Theme, ThemeVariant, meeting_layout},
    windowing::{
        MEETING_TITLEBAR_CONTENT_LEFT_INSET_MACOS_POINTS, client_window_controls,
        uses_client_titlebar,
    },
};
use gpui::{
    Animation, AnimationExt, AnyElement, Bounds, ClipboardItem, Context, Entity, FontWeight,
    HighlightStyle, ImageSource, InteractiveElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ObjectFit, Pixels, Point, Render, RenderImage, ScrollHandle, StyledText, Window,
    div, img, linear_color_stop, linear_gradient, point, prelude::*, px, rgb, size,
};
#[cfg(feature = "dev-profiling")]
use std::cell::RefCell;
use std::time::Duration;
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};

const LEAVE_POPUP_MAX_WIDTH_POINTS: f32 = 260.;
const POPUP_SAFE_EDGE_INSET_POINTS: f32 = 24.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MeetingPanel {
    None,
    People,
    Chat,
    Audio,
    Camera,
    Captions,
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
    MeetingOptions,
    CaptionSettings,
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CaptionSize {
    Small,
    #[default]
    Medium,
    Large,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CaptionPosition {
    Top,
    #[default]
    Bottom,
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

fn participant_microphone_status_icon(
    state: ParticipantMicrophoneState,
    size: f32,
) -> Option<AnyElement> {
    match state {
        ParticipantMicrophoneState::Unknown => None,
        ParticipantMicrophoneState::Muted => Some(fluent_icon("MicOffRegular", "dark", size)),
        ParticipantMicrophoneState::Open => Some(fluent_icon("MicRegular", "dark", size)),
    }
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
    pub role: MeetingParticipantRole,
    pub spotlighted: bool,
    pub microphone_restricted: bool,
    pub camera_restricted: bool,
    pub is_self: bool,
    pub hand_rank: Option<u64>,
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
    PictureInPicture,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct PictureInPictureLayout {
    width: f32,
    height: f32,
    right_inset: f32,
    bottom_inset: f32,
}

fn picture_in_picture_layout(
    stage_width: f32,
    stage_height: f32,
    right_occlusion: f32,
) -> PictureInPictureLayout {
    const EDGE_INSET: f32 = 8.0;
    const MIN_WIDTH_RATIO: f32 = 0.21;
    const PREFERRED_WIDTH_RATIO: f32 = 0.28;
    const MAX_WIDTH_RATIO: f32 = 0.30;
    const MIN_WIDTH: f32 = 193.0;
    const MAX_WIDTH: f32 = 482.0;
    const ASPECT_WIDTH: f32 = 16.0;
    const ASPECT_HEIGHT: f32 = 9.0;

    let stage_width = stage_width.max(0.0);
    let stage_height = stage_height.max(0.0);
    let right_occlusion = right_occlusion.max(0.0);
    let visible_stage_width = (stage_width - right_occlusion).max(0.0);
    let available_width = (visible_stage_width - EDGE_INSET * 2.0).max(0.0);
    let available_height = (stage_height - EDGE_INSET * 2.0).max(0.0);
    let width_limited_by_height = available_height * ASPECT_WIDTH / ASPECT_HEIGHT;
    let max_width = (visible_stage_width * MAX_WIDTH_RATIO)
        .min(MAX_WIDTH)
        .min(available_width)
        .min(width_limited_by_height);
    let min_width = (visible_stage_width * MIN_WIDTH_RATIO)
        .max(96.0)
        .min(MIN_WIDTH)
        .min(max_width);
    let width = (visible_stage_width * PREFERRED_WIDTH_RATIO).clamp(min_width, max_width);

    PictureInPictureLayout {
        width,
        height: width * ASPECT_HEIGHT / ASPECT_WIDTH,
        right_inset: right_occlusion + EDGE_INSET,
        bottom_inset: EDGE_INSET,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct MeetingLiveRect {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct MeetingLiveLayout {
    titlebar: MeetingLiveRect,
    toolbar: MeetingLiveRect,
    content: MeetingLiveRect,
    stage: MeetingLiveRect,
    people_panel: MeetingLiveRect,
}

/// Resolves the live meeting's vertical regions in GPUI logical pixels.
/// The supplied size must be the app content viewport, after any Linux frame
/// inset has been removed by `Window::inner_window_bounds`.
fn meeting_live_layout(
    width: f32,
    height: f32,
    titlebar_height: f32,
    toolbar_height: f32,
    people_panel_width: f32,
) -> MeetingLiveLayout {
    let width = width.max(0.0);
    let height = height.max(0.0);
    let titlebar_height = titlebar_height.max(0.0);
    let toolbar_height = toolbar_height.max(0.0);
    let content_y = titlebar_height + toolbar_height;
    let content_height = (height - content_y).max(0.0);
    let people_panel_width = people_panel_width.clamp(0.0, width);
    let stage_width = width - people_panel_width;

    MeetingLiveLayout {
        titlebar: MeetingLiveRect {
            x: 0.0,
            y: 0.0,
            width,
            height: titlebar_height,
        },
        toolbar: MeetingLiveRect {
            x: 0.0,
            y: titlebar_height,
            width,
            height: toolbar_height,
        },
        content: MeetingLiveRect {
            x: 0.0,
            y: content_y,
            width,
            height: content_height,
        },
        stage: MeetingLiveRect {
            x: 0.0,
            y: content_y,
            width: stage_width,
            height: content_height,
        },
        people_panel: MeetingLiveRect {
            x: stage_width,
            y: content_y,
            width: people_panel_width,
            height: content_height,
        },
    }
}

fn meeting_frame_content_bounds(
    outer: MeetingLiveRect,
    frame_inner: MeetingLiveRect,
) -> MeetingLiveRect {
    const FRAME_BORDER_POINTS: f32 = 1.0;
    let border_left = if frame_inner.x > outer.x {
        FRAME_BORDER_POINTS
    } else {
        0.0
    };
    let border_top = if frame_inner.y > outer.y {
        FRAME_BORDER_POINTS
    } else {
        0.0
    };
    let border_right = if frame_inner.x + frame_inner.width < outer.x + outer.width {
        FRAME_BORDER_POINTS
    } else {
        0.0
    };
    let border_bottom = if frame_inner.y + frame_inner.height < outer.y + outer.height {
        FRAME_BORDER_POINTS
    } else {
        0.0
    };

    MeetingLiveRect {
        x: frame_inner.x + border_left,
        y: frame_inner.y + border_top,
        width: (frame_inner.width - border_left - border_right).max(0.0),
        height: (frame_inner.height - border_top - border_bottom).max(0.0),
    }
}

fn meeting_live_rect_from_bounds(bounds: Bounds<Pixels>) -> MeetingLiveRect {
    MeetingLiveRect {
        x: bounds.origin.x / px(1.0),
        y: bounds.origin.y / px(1.0),
        width: bounds.size.width / px(1.0),
        height: bounds.size.height / px(1.0),
    }
}

fn participant_label_content_width(tile_width: f32) -> f32 {
    (tile_width - 24.0).max(0.0)
}

fn shared_screen_reaction_left(sequence: u64, width: f32) -> f32 {
    const REACTION_SIZE: f32 = 76.0;
    const EDGE_INSET: f32 = 18.0;

    let max_left = (width - REACTION_SIZE).max(0.0);
    let min_left = EDGE_INSET.min(max_left);
    let mut bits = sequence.wrapping_add(0x9E37_79B9_7F4A_7C15);
    bits = (bits ^ (bits >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    bits = (bits ^ (bits >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    bits ^= bits >> 31;
    let random = (bits >> 40) as f32 / ((1_u32 << 24) - 1) as f32;

    min_left + (max_left - min_left).max(0.0) * random
}

fn raised_hand_badge(rank: u64, theme: Theme, compact: bool) -> AnyElement {
    let high_contrast = theme.variant == ThemeVariant::HighContrast;
    let accent = if high_contrast {
        theme.brand
    } else {
        theme.warning
    };
    let text_color = if high_contrast {
        theme.brand
    } else {
        theme.color_rgb("warningText")
    };
    let (font_size, icon_size, padding_x, padding_y) = if compact {
        (11.0, 13.0, 6.0, 2.0)
    } else {
        (14.0, 17.0, 9.0, 5.0)
    };

    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(4.))
        .px(px(padding_x))
        .py(px(padding_y))
        .rounded_full()
        .bg(theme.color("meetingParticipantLabelBackground"))
        .text_size(px(font_size))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(text_color))
        .child(rank.max(1).to_string())
        .child(tinted_fluent_icon("HandRightRegular", accent, icon_size))
        .into_any_element()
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
    AdmitAll,
    DenyParticipant(String),
    MuteParticipant(String),
    MuteAll,
    LowerAllHands,
    LowerParticipantHand(String),
    RemoveParticipant(String),
    SpotlightParticipant {
        participant_id: String,
        enabled: bool,
    },
    SetParticipantRole {
        participant_id: String,
        role: MeetingParticipantRole,
    },
    SetMeetingLock(bool),
    SetParticipantRestriction {
        participant_id: String,
        media: MeetingParticipantMedia,
        restricted: bool,
    },
    OpenMeetingOptions,
    SaveMeetingOptions(crate::domain::meeting::MeetingOptions),
    SetCaptions(bool),
    SetCaptionLanguage(String),
    SetRecording(crate::domain::meeting::MeetingRecordingCommand),
    ConsentToRecording,
    OpenCaptionSettings,
    ShowTranscript,
    SetCaptionSize(CaptionSize),
    SetCaptionPosition(CaptionPosition),
    Leave,
    EndForAll,
    SelectReaction(MeetingReactionKind),
    ToggleFocusView(bool),
    SetVideoFocus(Option<String>),
    StartRecording(bool),
    SetHand(bool),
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
    pub meeting_locked: bool,
    pub network_stats: Option<MeetingNetworkStats>,
    elapsed_clock: Option<Entity<MeetingElapsedClock>>,
    waiting_prompt: Option<Entity<MeetingWaitingPrompt>>,
    pub microphone_on: bool,
    pub camera_on: bool,
    camera_requested: bool,
    pending_camera_toggle: Option<(bool, std::time::Instant)>,
    pub screen_share_active: bool,
    /// Latest decoded remote screen frame converted to a GPUI RenderImage by the presentation adapter.
    pub remote_screen_image: Option<Arc<RenderImage>>,
    participant_video_frames: HashMap<String, Arc<RenderImage>>,
    meeting_layout_cache: Option<(MeetingLayoutRequest, MeetingLayoutResult)>,
    #[cfg(feature = "dev-profiling")]
    last_layout_diagnostic: Option<[u32; 14]>,
    #[cfg(feature = "dev-profiling")]
    layout_probe_bounds: Rc<RefCell<HashMap<&'static str, [u32; 4]>>>,
    display_mode: MeetingDisplayMode,
    /// A local viewing preference; it is intentionally not sent to other attendees.
    pinned_participant_id: Option<String>,
    gallery_at_top: bool,
    incoming_video_disabled: bool,
    show_videos_first: bool,
    video_priority_snapshot: HashSet<String>,
    pub hand_raised: bool,
    pub recording: bool,
    pub active_panel: MeetingPanel,
    meeting_options: Option<crate::domain::meeting::MeetingOptions>,
    meeting_options_saved: Option<crate::domain::meeting::MeetingOptions>,
    meeting_options_loading: bool,
    meeting_options_saving: bool,
    meeting_options_error: Option<String>,
    pub media_status: crate::domain::meeting::MeetingMediaStatus,
    caption_overlay: Option<crate::domain::meeting::LiveCaptionEntry>,
    caption_overlay_generation: u64,
    caption_language: String,
    caption_size: CaptionSize,
    caption_position: CaptionPosition,
    caption_search_query: String,
    caption_search_input: Option<Entity<TeamTextField>>,
    caption_scroll: ScrollHandle,
    pub selected_audio_output: String,
    pub selected_audio_input: String,
    pub noise_suppression: String,
    pub music_mode: bool,
    pub camera_device: String,
    camera_devices: Vec<super::MediaDevice>,
    selected_camera_id: String,
    blur_menu_open: bool,
    camera_panel_tab: u8,
    camera_panel_expanded: bool,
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
    participant_actions_open_for: Option<String>,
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
const MEETING_PANEL_VIEW_WIDTH: f32 = 340.;
const MEETING_PANEL_EDGE_INSET: f32 = 12.;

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
        ParticipantVideoPresentationState, directory_name_highlight, meeting_live_layout,
        participant_label_content_width, participant_video_presentation_state,
        picture_in_picture_layout,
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
            role: crate::domain::meeting::MeetingParticipantRole::Attendee,
            spotlighted: false,
            microphone_restricted: false,
            camera_restricted: false,
            is_self: false,
            hand_rank: None,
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
    fn picture_in_picture_prefers_twenty_eight_percent_with_a_sixteen_by_nine_ratio() {
        let stage = picture_in_picture_layout(1180.0, 700.0, 0.0);

        assert!((stage.width / 1180.0 - 0.28).abs() < 0.001);
        assert!((stage.width / stage.height - 16.0 / 9.0).abs() < 0.001);
        assert_eq!(stage.right_inset, 8.0);
        assert_eq!(stage.bottom_inset, 8.0);
    }

    #[test]
    fn live_stage_starts_after_fixed_titlebar_and_toolbar_inside_frame_content() {
        // A 32pt inset and 1pt border on each edge leave this content viewport.
        let layout = meeting_live_layout(1114.0, 714.0, 30.0, 68.0, 0.0);

        assert_eq!(layout.titlebar.y, 0.0);
        assert_eq!(layout.titlebar.height, 30.0);
        assert_eq!(layout.toolbar.y, layout.titlebar.y + layout.titlebar.height);
        assert_eq!(layout.toolbar.height, 68.0);
        assert_eq!(layout.stage.y, layout.toolbar.y + layout.toolbar.height);
        assert_eq!(layout.stage.height, 616.0);
        assert_eq!(layout.stage.y + layout.stage.height, 714.0);
    }

    #[test]
    fn frame_content_bounds_exclude_client_border_as_well_as_transparent_inset() {
        let content = super::meeting_frame_content_bounds(
            super::MeetingLiveRect {
                x: 0.0,
                y: 0.0,
                width: 1180.0,
                height: 780.0,
            },
            super::MeetingLiveRect {
                x: 32.0,
                y: 32.0,
                width: 1116.0,
                height: 716.0,
            },
        );

        assert_eq!(content.x, 33.0);
        assert_eq!(content.y, 33.0);
        assert_eq!(content.width, 1114.0);
        assert_eq!(content.height, 714.0);
    }

    #[test]
    fn people_panel_reduces_stage_width_without_changing_vertical_bounds() {
        let layout = meeting_live_layout(1114.0, 714.0, 30.0, 68.0, 352.0);

        assert_eq!(layout.stage.width, 762.0);
        assert_eq!(layout.people_panel.x, layout.stage.x + layout.stage.width);
        assert_eq!(layout.people_panel.width, 352.0);
        assert_eq!(layout.people_panel.y, layout.stage.y);
        assert_eq!(layout.people_panel.height, layout.stage.height);
    }

    #[test]
    fn local_preview_fits_inside_the_resolved_stage() {
        let layout = meeting_live_layout(1114.0, 714.0, 30.0, 68.0, 0.0);
        let preview = picture_in_picture_layout(layout.stage.width, layout.stage.height, 0.0);

        assert!(layout.stage.y >= layout.toolbar.y + layout.toolbar.height);
        assert!(preview.width + preview.right_inset <= layout.stage.width);
        assert!(preview.height + preview.bottom_inset <= layout.stage.height);
    }

    #[test]
    fn toolbar_logical_dimensions_do_not_depend_on_monitor_scale() {
        for scale_factor in [1.0, 1.25, 1.5, 2.0] {
            let layout = meeting_live_layout(1114.0, 714.0, 30.0, 68.0, 0.0);
            let physical_height = layout.toolbar.height * scale_factor;
            assert!((physical_height / scale_factor - 68.0).abs() < 0.001);
            assert_eq!(layout.stage.y, 98.0);
        }
    }

    #[test]
    fn picture_in_picture_recalculates_from_the_available_stage_width() {
        let wide_stage = picture_in_picture_layout(1200.0, 700.0, 0.0);
        let stage_with_sidebar = picture_in_picture_layout(840.0, 700.0, 0.0);

        assert!((wide_stage.width - 336.0).abs() < 0.001);
        assert!((stage_with_sidebar.width - 235.2).abs() < 0.001);
        assert!(stage_with_sidebar.width < wide_stage.width);
    }

    #[test]
    fn picture_in_picture_fits_short_and_narrow_stages_without_overflow() {
        for (width, height) in [(1180.0, 120.0), (480.0, 220.0), (240.0, 160.0)] {
            let stage = picture_in_picture_layout(width, height, 0.0);

            assert!(stage.width >= 0.0);
            assert!(stage.height >= 0.0);
            assert!(stage.width + stage.right_inset * 2.0 <= width + 0.001);
            assert!(stage.height + stage.bottom_inset * 2.0 <= height + 0.001);
            assert!((stage.width / stage.height - 16.0 / 9.0).abs() < 0.001);
        }
    }

    #[test]
    fn picture_in_picture_caps_its_width_on_ultrawide_stages() {
        let stage = picture_in_picture_layout(2400.0, 1200.0, 0.0);

        assert_eq!(stage.width, 482.0);
        assert!((stage.width / stage.height - 16.0 / 9.0).abs() < 0.001);
    }

    #[test]
    fn picture_in_picture_reaches_the_reference_width_on_a_large_stage() {
        let stage = picture_in_picture_layout(1720.0, 1000.0, 0.0);

        assert!((stage.width - 481.6).abs() < 0.001);
        assert!((stage.height - 270.9).abs() < 0.1);
        assert!((stage.width / stage.height - 16.0 / 9.0).abs() < 0.001);
    }

    #[test]
    fn picture_in_picture_stays_left_of_a_floating_meeting_panel() {
        let full_stage = picture_in_picture_layout(1200.0, 700.0, 0.0);
        let stage_with_floating_panel = picture_in_picture_layout(1200.0, 700.0, 352.0);

        assert!(stage_with_floating_panel.width < full_stage.width);
        assert_eq!(stage_with_floating_panel.right_inset, 360.0);
        assert!(
            stage_with_floating_panel.right_inset + stage_with_floating_panel.width + 8.0 <= 1200.0
        );
        assert!((stage_with_floating_panel.width / 848.0 - 0.28).abs() < 0.001);
    }

    #[test]
    fn participant_label_content_stays_inside_the_tile_gutters() {
        let tile_width = 248.0;
        let label_width = participant_label_content_width(tile_width);

        assert_eq!(label_width, 224.0);
        assert!(6.0 + 6.0 + label_width + 6.0 + 6.0 <= tile_width);
        assert_eq!(participant_label_content_width(20.0), 0.0);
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
            meeting_locked: false,
            network_stats: None,
            elapsed_clock: None,
            waiting_prompt: None,
            microphone_on: false,
            camera_on: false,
            camera_requested: false,
            pending_camera_toggle: None,
            screen_share_active: false,
            remote_screen_image: None,
            participant_video_frames: HashMap::new(),
            meeting_layout_cache: None,
            #[cfg(feature = "dev-profiling")]
            last_layout_diagnostic: None,
            #[cfg(feature = "dev-profiling")]
            layout_probe_bounds: Rc::default(),
            display_mode: MeetingDisplayMode::Gallery,
            pinned_participant_id: None,
            gallery_at_top: true,
            incoming_video_disabled: false,
            show_videos_first: false,
            video_priority_snapshot: HashSet::new(),
            hand_raised: false,
            recording: false,
            active_panel: MeetingPanel::None,
            meeting_options: None,
            meeting_options_saved: None,
            meeting_options_loading: false,
            meeting_options_saving: false,
            meeting_options_error: None,
            media_status: crate::domain::meeting::MeetingMediaStatus::default(),
            caption_overlay: None,
            caption_overlay_generation: 0,
            caption_language: "en-US".to_owned(),
            caption_size: CaptionSize::Medium,
            caption_position: CaptionPosition::Bottom,
            caption_search_query: String::new(),
            caption_search_input: None,
            caption_scroll: ScrollHandle::new(),
            selected_audio_output: tr(Locale::PtBr, "meeting.systemDefault", "Padrão do sistema")
                .to_string(),
            selected_audio_input: tr(Locale::PtBr, "meeting.systemDefault", "Padrão do sistema")
                .to_string(),
            noise_suppression: tr(Locale::PtBr, "meeting.noiseAuto", "Automática").to_string(),
            music_mode: false,
            camera_device: tr(Locale::PtBr, "meeting.systemDefault", "Padrão do sistema")
                .to_string(),
            camera_devices: Vec::new(),
            selected_camera_id: String::new(),
            blur_menu_open: false,
            camera_panel_tab: 0,
            camera_panel_expanded: false,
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
            participant_actions_open_for: None,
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
        let previous_participant_ids = self
            .participants
            .iter()
            .map(|participant| participant.id.clone())
            .collect::<HashSet<_>>();
        let new_lobby_participant_arrived = participants.iter().any(|participant| {
            participant.in_lobby
                && !participant.is_self
                && !self.is_current_user(participant)
                && !self
                    .participants
                    .iter()
                    .any(|previous| previous.id == participant.id && previous.in_lobby)
        });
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
        self.hand_raised = participants
            .iter()
            .any(|participant| participant.is_self && participant.hand_rank.is_some());
        self.participants = participants;
        if self.show_videos_first {
            let current_participant_ids = self
                .participants
                .iter()
                .map(|participant| participant.id.as_str())
                .collect::<HashSet<_>>();
            self.video_priority_snapshot
                .retain(|id| current_participant_ids.contains(id.as_str()));
            self.video_priority_snapshot.extend(
                self.participants
                    .iter()
                    .filter(|participant| {
                        !previous_participant_ids.contains(&participant.id)
                            && participant.camera == ParticipantCameraState::Enabled
                    })
                    .map(|participant| participant.id.clone()),
            );
        } else {
            self.video_priority_snapshot.clear();
        }
        if self
            .participant_actions_open_for
            .as_ref()
            .is_some_and(|id| {
                !self
                    .participants
                    .iter()
                    .any(|participant| participant.id == *id && !participant.in_lobby)
            })
        {
            self.participant_actions_open_for = None;
        }
        if self.pinned_participant_id.as_ref().is_some_and(|id| {
            !self
                .participants
                .iter()
                .any(|participant| participant.id == *id && !participant.in_lobby)
        }) {
            self.pinned_participant_id = None;
        }
        if new_lobby_participant_arrived && self.invite_open && !self.invite_people_view {
            self.reset_invite_dialog_state();
        }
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

    pub fn set_camera_devices(&mut self, devices: Vec<super::MediaDevice>, selected_id: String) {
        self.camera_devices = devices;
        self.selected_camera_id = selected_id;
    }

    fn local_video_frame(&self) -> Option<Arc<RenderImage>> {
        self.participants
            .iter()
            .find(|participant| self.is_current_user(participant))
            .and_then(|participant| self.participant_video_frames.get(&participant.id).cloned())
    }

    pub fn set_caption_preferences(&mut self, language: &str, size: &str, position: &str) {
        const LANGUAGES: &[&str] = &[
            "en-US", "en-GB", "de-DE", "fr-FR", "es-ES", "it-IT", "nl-NL", "pt-BR", "ja-JP",
            "zh-CN", "sv-SE", "pl-PL",
        ];
        if LANGUAGES.contains(&language) {
            self.caption_language = language.to_owned();
        }
        self.caption_size = match size {
            "small" => CaptionSize::Small,
            "large" => CaptionSize::Large,
            _ => CaptionSize::Medium,
        };
        self.caption_position = if position == "top" {
            CaptionPosition::Top
        } else {
            CaptionPosition::Bottom
        };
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
        self.reset_invite_dialog_state();
        if let Some(input) = &self.invite_search_input {
            input.update(cx, |input, cx| input.set_text("", cx));
        }
        cx.notify();
    }

    fn reset_invite_dialog_state(&mut self) {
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

    fn ensure_caption_search_input(&mut self, cx: &mut Context<Self>) {
        if let Some(input) = &self.caption_search_input {
            let theme = self.theme;
            let locale = self.locale;
            input.update(cx, |field, cx| {
                field.set_theme_locale(theme, locale, cx);
                field.set_colors(
                    rgb(theme.meeting_participants_input_background()),
                    theme.meeting_toolbar_divider(),
                    cx,
                );
                field.set_layout_metrics(34., 13., (12., 34.), 4., cx);
            });
            return;
        }
        let live = cx.entity().downgrade();
        let theme = self.theme;
        let locale = self.locale;
        self.caption_search_input = Some(cx.new(move |input_cx| {
            TeamTextField::new(
                input_cx,
                theme,
                locale,
                "meeting.captionSearch",
                "Pesquisar transcrição",
                "",
                Some(100),
                34.,
                rgb(theme.meeting_participants_input_background()),
                theme.meeting_toolbar_divider(),
                true,
                move |query, app| {
                    let _ = live.update(app, |view, cx| {
                        view.update_caption_search_query(query, cx);
                    });
                },
            )
            .with_id("meeting-caption-search")
            .with_font_size(13.)
            .with_line_height(18.)
            .with_horizontal_insets(12., 34.)
            .with_corner_radius(4.)
        }));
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
        if self.call_state != "connected"
            || self.call_issue.contains("meeting_camera")
            || self.call_issue.contains("meeting_recording_consent")
        {
            self.pending_camera_toggle = None;
        }
        self.sync_elapsed_clock(cx);
    }
    pub fn set_network_stats(&mut self, stats: Option<MeetingNetworkStats>) {
        self.network_stats = stats;
    }
    pub fn set_media_state(
        &mut self,
        microphone_on: bool,
        camera_on: bool,
        camera_requested: bool,
        screen_share_active: bool,
    ) {
        self.microphone_on = microphone_on;
        self.camera_on = camera_on;
        self.camera_requested = camera_requested;
        if self
            .pending_camera_toggle
            .is_some_and(|(expected, _)| expected == camera_requested)
        {
            self.pending_camera_toggle = None;
        }
        self.screen_share_active = screen_share_active;
        if !screen_share_active {
            self.remote_screen_image = None;
            if self.display_mode == MeetingDisplayMode::FocusContent {
                self.display_mode = MeetingDisplayMode::Gallery;
            }
        }
    }
    fn camera_requested(&self) -> bool {
        self.pending_camera_toggle
            .filter(|(_, started_at)| started_at.elapsed() < std::time::Duration::from_millis(1500))
            .map_or(self.camera_requested, |(requested, _)| requested)
    }
    pub fn set_remote_screen_image(&mut self, image: Option<Arc<RenderImage>>) {
        self.remote_screen_image = image;
    }
    pub fn set_participant_video_frames(&mut self, frames: HashMap<String, Arc<RenderImage>>) {
        #[cfg(feature = "dev-profiling")]
        for (participant, image) in &frames {
            crate::dev_profiling::video_image_view_applied(participant, image.id.0);
        }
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
    pub fn set_meeting_locked(&mut self, locked: bool, cx: &mut Context<Self>) {
        if self.meeting_locked != locked {
            self.meeting_locked = locked;
            cx.notify();
        }
    }

    pub fn open_meeting_options(&mut self, cx: &mut Context<Self>) {
        self.meeting_options_loading = true;
        self.meeting_options_saving = false;
        self.meeting_options_error = None;
        self.show_popup(MeetingPopup::MeetingOptions);
        self.dispatch(MeetingLiveAction::OpenMeetingOptions, cx);
        cx.notify();
    }

    pub fn set_meeting_options_result(
        &mut self,
        result: Result<crate::domain::meeting::MeetingOptions, String>,
        cx: &mut Context<Self>,
    ) {
        self.meeting_options_loading = false;
        self.meeting_options_saving = false;
        match result {
            Ok(options) => {
                self.meeting_options = Some(options.clone());
                self.meeting_options_saved = Some(options);
                self.meeting_options_error = None;
            }
            Err(error) => {
                self.meeting_options_error = Some(error);
            }
        }
        cx.notify();
    }

    fn save_meeting_options(
        &mut self,
        options: crate::domain::meeting::MeetingOptions,
        cx: &mut Context<Self>,
    ) {
        if self.meeting_options_saving {
            return;
        }
        self.meeting_options = Some(options.clone());
        self.meeting_options_saving = true;
        self.meeting_options_error = None;
        self.dispatch(MeetingLiveAction::SaveMeetingOptions(options), cx);
        cx.notify();
    }

    pub fn set_meeting_options_save_result(
        &mut self,
        result: Result<crate::domain::meeting::MeetingOptions, String>,
        cx: &mut Context<Self>,
    ) {
        self.meeting_options_saving = false;
        match result {
            Ok(options) => {
                self.meeting_options = Some(options.clone());
                self.meeting_options_saved = Some(options);
                self.meeting_options_error = None;
            }
            Err(error) => {
                self.meeting_options = self.meeting_options_saved.clone();
                self.meeting_options_error = Some(error);
            }
        }
        cx.notify();
    }

    pub fn set_media_status_json(&mut self, json: &str, cx: &mut Context<Self>) {
        let Ok(status) = serde_json::from_str::<crate::domain::meeting::MeetingMediaStatus>(json)
        else {
            return;
        };
        if self.media_status == status {
            return;
        }
        let previous_caption = self.media_status.captions.last();
        let newest_caption = status.captions.last().cloned();
        let new_caption_arrived = newest_caption.as_ref().is_some_and(|caption| {
            previous_caption
                .is_none_or(|previous| previous.id != caption.id || previous.text != caption.text)
        });
        self.media_status = status;
        if !self.media_status.captions_enabled && !self.media_status.captions_starting {
            self.caption_overlay = None;
        } else if new_caption_arrived {
            self.caption_overlay = newest_caption;
            self.caption_overlay_generation = self.caption_overlay_generation.wrapping_add(1);
            let generation = self.caption_overlay_generation;
            let live = cx.entity().downgrade();
            cx.spawn(async move |_, cx| {
                cx.background_executor().timer(Duration::from_secs(4)).await;
                let _ = live.update(cx, |live, cx| {
                    if live.caption_overlay_generation == generation {
                        live.caption_overlay = None;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        self.recording = self.media_status.recording;
        if self.active_panel == MeetingPanel::Captions {
            self.caption_scroll.scroll_to_bottom();
        }
        cx.notify();
    }

    fn update_caption_search_query(&mut self, query: String, cx: &mut Context<Self>) {
        if self.caption_search_query != query {
            self.caption_search_query = query;
            cx.notify();
        }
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

    pub fn begin_window_entry(&mut self, camera_requested: bool, cx: &mut Context<Self>) {
        self.live_entry_generation = self.live_entry_generation.wrapping_add(1);
        self.visible = true;
        self.call_state = "starting".into();
        self.call_issue.clear();
        self.participants.clear();
        self.meeting_locked = false;
        self.participant_actions_open_for = None;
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
        self.camera_on = false;
        self.camera_requested = camera_requested;
        self.pending_camera_toggle = None;
        self.hand_raised = false;
        self.recording = false;
        self.display_mode = MeetingDisplayMode::Gallery;
        self.pinned_participant_id = None;
        self.gallery_at_top = true;
        self.incoming_video_disabled = false;
        self.show_videos_first = false;
        self.video_priority_snapshot.clear();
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
        if self.active_panel == MeetingPanel::Captions {
            self.caption_scroll.scroll_to_bottom();
        }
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
            || self.blur_menu_open
            || self.screen_source_picker_open
            || self.participants_options_open
            || self.participant_actions_open_for.is_some();
        self.active_popup = MeetingPopup::None;
        self.more_submenu = None;
        self.blur_menu_open = false;
        self.screen_source_picker_open = false;
        self.participants_options_open = false;
        self.participant_actions_open_for = None;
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

    fn toggle_local_pin_for_me(&mut self, participant_id: &str, cx: &mut Context<Self>) {
        let can_pin = self
            .participants
            .iter()
            .any(|participant| participant.id == participant_id && !participant.in_lobby);
        if !can_pin {
            return;
        }
        if self.pinned_participant_id.as_deref() == Some(participant_id) {
            self.pinned_participant_id = None;
        } else {
            self.pinned_participant_id = Some(participant_id.to_owned());
        }
        self.dispatch(
            MeetingLiveAction::SetVideoFocus(self.pinned_participant_id.clone()),
            cx,
        );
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

    fn current_user_is_organizer(&self) -> bool {
        self.participants
            .iter()
            .any(|participant| self.is_current_user(participant) && participant.is_organizer)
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

    fn titlebar_more_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        div()
            .id("meeting-live-titlebar-more")
            .size(px(meeting_layout::TITLEBAR_MORE_BUTTON_SIZE_POINTS))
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
                meeting_layout::TITLEBAR_MORE_ICON_SIZE_POINTS,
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
        if self.active_panel == MeetingPanel::Captions {
            self.ensure_caption_search_input(cx);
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
            let pinned_priority =
                self.pinned_participant_id.as_deref() == Some(participant.id.as_str());
            let video_priority =
                self.show_videos_first && self.video_priority_snapshot.contains(&participant.id);
            let speaker_priority =
                self.display_mode == MeetingDisplayMode::Speaker && participant.speaking;
            (!pinned_priority, !video_priority, !speaker_priority)
        });
        let scale_factor = window.scale_factor().max(1.);
        let linux_client_titlebar = cfg!(target_os = "linux") && uses_client_titlebar(window);
        let show_titlebar = cfg!(target_os = "macos") || linux_client_titlebar;
        let window_corners = crate::ui::windowing::client_window_corner_mask(window);
        let window_corner_radius = px(12.);
        let titlebar_height = if show_titlebar {
            meeting_layout::TITLEBAR_HEIGHT_POINTS
        } else {
            0.
        };
        let toolbar_height = if cfg!(target_os = "linux") {
            meeting_layout::LINUX_TOOLBAR_HEIGHT_POINTS
        } else {
            meeting_layout::TOOLBAR_HEIGHT_POINTS
        };
        let toolbar_control_height = meeting_layout::TOOLBAR_CONTROL_HEIGHT_POINTS
            .max(32.)
            .min((toolbar_height - 6.).max(1.));
        let toolbar_icon_size = meeting_layout::TOOLBAR_ICON_SIZE_POINTS;
        let toolbar_label_size = meeting_layout::TOOLBAR_LABEL_SIZE_POINTS;
        let toolbar_label_line_height = meeting_layout::TOOLBAR_LABEL_LINE_HEIGHT_POINTS;
        let toolbar_status_icon_size = meeting_layout::TOOLBAR_STATUS_ICON_SIZE_POINTS;
        let toolbar_timer_font_size = meeting_layout::TOOLBAR_TIMER_FONT_SIZE_POINTS;
        // LinuxWindowFrame applies a client inset before laying out this view.
        // `bounds()` still includes that transparent frame and shadow area, so
        // using it here gives the video stage more height and width than GPUI
        // can allocate. Use the exact inset-adjusted surface bounds on Linux.
        let window_bounds = window.bounds();
        let content_bounds =
            if cfg!(target_os = "linux") && !window.is_maximized() && !window.is_fullscreen() {
                let frame_inner = window.inner_window_bounds().get_bounds();
                let content_rect = meeting_frame_content_bounds(
                    meeting_live_rect_from_bounds(window_bounds),
                    meeting_live_rect_from_bounds(frame_inner),
                );
                Bounds::new(
                    point(px(content_rect.x), px(content_rect.y)),
                    size(px(content_rect.width), px(content_rect.height)),
                )
            } else {
                // Maximized/fullscreen GPUI inner_window_bounds contains restore
                // geometry on Linux. The client frame has no inset in these states,
                // so the current drawable bounds are the exact content viewport.
                window_bounds
            };
        let window_width = content_bounds.size.width / px(1.);
        let window_height = content_bounds.size.height / px(1.);
        let reduce_motion = cx.reduce_motion();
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
        let live_layout = meeting_live_layout(
            window_width,
            window_height,
            titlebar_height,
            toolbar_height,
            people_panel_width,
        );
        let stage_width = live_layout.stage.width;
        let content_height = live_layout.content.height;
        #[cfg(feature = "dev-profiling")]
        if crate::dev_profiling::profiling_requested() {
            let diagnostic = [
                window_bounds.origin.x / px(1.),
                window_bounds.origin.y / px(1.),
                window_bounds.size.width / px(1.),
                window_bounds.size.height / px(1.),
                content_bounds.origin.x / px(1.),
                content_bounds.origin.y / px(1.),
                content_bounds.size.width / px(1.),
                content_bounds.size.height / px(1.),
                live_layout.toolbar.y,
                live_layout.toolbar.height,
                live_layout.stage.y,
                live_layout.stage.height,
                live_layout.stage.width,
                live_layout.people_panel.width,
            ]
            .map(f32::to_bits);
            if self.last_layout_diagnostic != Some(diagnostic) {
                tracing::info!(
                    target: "superior_teams::meeting_layout",
                    window_x = window_bounds.origin.x / px(1.),
                    window_y = window_bounds.origin.y / px(1.),
                    window_width = window_bounds.size.width / px(1.),
                    window_height = window_bounds.size.height / px(1.),
                    content_x = content_bounds.origin.x / px(1.),
                    content_y = content_bounds.origin.y / px(1.),
                    content_width = content_bounds.size.width / px(1.),
                    content_height = content_bounds.size.height / px(1.),
                    scale_factor,
                    titlebar_height,
                    titlebar_x = live_layout.titlebar.x,
                    titlebar_y = live_layout.titlebar.y,
                    titlebar_width = live_layout.titlebar.width,
                    titlebar_resolved_height = live_layout.titlebar.height,
                    toolbar_x = live_layout.toolbar.x,
                    toolbar_y = live_layout.toolbar.y,
                    toolbar_width = live_layout.toolbar.width,
                    toolbar_height = live_layout.toolbar.height,
                    content_layout_x = live_layout.content.x,
                    content_layout_y = live_layout.content.y,
                    content_layout_width = live_layout.content.width,
                    content_layout_height = live_layout.content.height,
                    stage_x = live_layout.stage.x,
                    stage_y = live_layout.stage.y,
                    stage_width = live_layout.stage.width,
                    stage_height = live_layout.stage.height,
                    people_panel_x = live_layout.people_panel.x,
                    people_panel_y = live_layout.people_panel.y,
                    people_panel_width = live_layout.people_panel.width,
                    people_panel_height = live_layout.people_panel.height,
                    "resolved live meeting layout in logical pixels"
                );
                self.last_layout_diagnostic = Some(diagnostic);
            }
        }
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
        let waiting_for_participants = self.is_waiting_for_participants();
        let meeting_stage = self.meeting_stage(
            &participants,
            stage_width,
            content_height,
            scale_factor,
            reduce_motion,
            waiting_for_participants,
            waiting_prompt.clone(),
            cx,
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
                        meeting_layout::TITLEBAR_PADDING_X_POINTS
                    }))
                    .pr(px(meeting_layout::TITLEBAR_PADDING_X_POINTS))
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
                            .text_size(px(meeting_layout::TITLEBAR_TITLE_FONT_SIZE_POINTS))
                            .line_height(px(meeting_layout::TITLEBAR_TITLE_LINE_HEIGHT_POINTS))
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
                            .gap(px(meeting_layout::TITLEBAR_CONTENT_GAP_POINTS))
                            .child(self.titlebar_more_button(cx))
                            .child(self.authenticated_user_avatar(
                                meeting_layout::TITLEBAR_AVATAR_SIZE_POINTS,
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
                    .when(cfg!(feature = "dev-profiling"), |bar| {
                        bar.child(self.layout_probe("TitleBar"))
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
                    .min_h(px(toolbar_height))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(meeting_layout::TOOLBAR_GROUP_GAP_POINTS))
                    .px(px(meeting_layout::TOOLBAR_PADDING_X_POINTS))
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
                    .child({
                        let effects_active = (!self.background_choice.is_empty()
                            && self.background_choice != "none")
                            || self.auto_framing
                            || self.adjust_brightness
                            || self.soft_focus;
                        let muted_tone = if t.is_dark { "muted" } else { "light" };
                        div()
                            .flex_grow(1.)
                            .min_w(px(0.))
                            .flex()
                            .items_center()
                            .gap(px(meeting_layout::TOOLBAR_STATUS_GROUP_GAP_POINTS))
                            .child(fluent_icon(
                                "ShieldRegular",
                                muted_tone,
                                toolbar_status_icon_size,
                            ))
                            .child(fluent_icon(
                                if effects_active {
                                    "SparkleFilled"
                                } else {
                                    "SparkleRegular"
                                },
                                if effects_active { "brand" } else { muted_tone },
                                toolbar_status_icon_size,
                            ))
                            .child(
                                div()
                                    .min_w(px(meeting_layout::TOOLBAR_TIMER_MIN_WIDTH_POINTS))
                                    .flex_none()
                                    .text_size(px(toolbar_timer_font_size))
                                    .line_height(px(
                                        meeting_layout::TOOLBAR_TIMER_LINE_HEIGHT_POINTS,
                                    ))
                                    .font_weight(FontWeight::NORMAL)
                                    .text_color(rgb(t.meeting_secondary_text()))
                                    .child(elapsed_clock.clone()),
                            )
                    })
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(meeting_layout::TOOLBAR_CONTROL_GAP_POINTS))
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
                                    .h(px(meeting_layout::TOOLBAR_DIVIDER_HEIGHT_POINTS))
                                    .mx(px(meeting_layout::TOOLBAR_DIVIDER_MARGIN_X_POINTS))
                                    .bg(rgb(t.meeting_toolbar_divider())),
                            )
                            .child(self.toolbar_button(
                                "EmojiHandRegular",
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
                                            .w(px(
                                                meeting_layout::TOOLBAR_LEAVE_BUTTON_WIDTH_POINTS,
                                            ))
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
                                                        "CallEndFilled",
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
                                                    .text_color(rgb(t.meeting_secondary_text()))
                                                    .child(tr(
                                                        self.locale,
                                                        "meeting.leaveShort",
                                                        "Sair",
                                                    )),
                                            ),
                                    )
                                    .child(self.leave_chevron(toolbar_control_height, cx)),
                            ),
                    )
                    .when(cfg!(feature = "dev-profiling"), |toolbar| {
                        toolbar.child(self.layout_probe("MeetingToolbar"))
                    }),
            )
            .child(
                div()
                    .id("meeting-live-content")
                    .relative()
                    .flex_grow(1.)
                    .min_h(px(0.))
                    .w_full()
                    .flex()
                    .bg(rgb(t.meeting_content_background()))
                    .child(
                        div()
                            .id("meeting-live-video-stage")
                            .relative()
                            .flex_grow(1.)
                            .min_w(px(0.))
                            .min_h(px(0.))
                            .overflow_hidden()
                            .flex()
                            .bg(rgb(t.meeting_content_background()))
                            .child(meeting_stage)
                            .child(self.media_status_overlay(cx))
                            .child(
                                if matches!(panel, MeetingPanel::None | MeetingPanel::People) {
                                    div()
                                } else {
                                    self.panel_view(panel, cx)
                                },
                            )
                            .when(cfg!(feature = "dev-profiling"), |stage| {
                                stage.child(self.layout_probe("VideoStage"))
                            }),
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
                        self.lobby_notification(&person, window_width, cx)
                    } else {
                        div().into_any_element()
                    })
                    .when(cfg!(feature = "dev-profiling"), |content| {
                        content.child(self.layout_probe("MeetingContent"))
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
            .when(cfg!(feature = "dev-profiling"), |root| {
                root.child(self.layout_probe("MeetingWindowContent"))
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
    fn layout_probe(&self, name: &'static str) -> AnyElement {
        #[cfg(feature = "dev-profiling")]
        {
            if !crate::dev_profiling::profiling_requested() {
                return div().size_0().into_any_element();
            }
            let observed_bounds = self.layout_probe_bounds.clone();
            let probe = gpui::canvas(
                move |bounds, _, _| {
                    if !crate::dev_profiling::profiling_requested() {
                        return;
                    }
                    let rect = [
                        bounds.origin.x / px(1.),
                        bounds.origin.y / px(1.),
                        bounds.size.width / px(1.),
                        bounds.size.height / px(1.),
                    ]
                    .map(f32::to_bits);
                    let changed = {
                        let mut observed = observed_bounds.borrow_mut();
                        observed.insert(name, rect) != Some(rect)
                    };
                    if changed {
                        tracing::info!(
                            target: "superior_teams::meeting_layout",
                            element = name,
                            x = f32::from_bits(rect[0]),
                            y = f32::from_bits(rect[1]),
                            width = f32::from_bits(rect[2]),
                            height = f32::from_bits(rect[3]),
                            "measured meeting element bounds in logical pixels"
                        );
                    }
                },
                |_, _, _, _| {},
            );
            return div()
                .absolute()
                .inset_0()
                .child(probe.size_full())
                .into_any_element();
        }
        #[cfg(not(feature = "dev-profiling"))]
        {
            let _ = name;
            div().size_0().into_any_element()
        }
    }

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
        window_width: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        // Keep this compact in logical points; GPUI applies display density.
        let card_width = 360.0_f32.min((window_width - 24.).max(0.));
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
            .top(px(16.))
            .left(px(card_left))
            .w(px(card_width))
            .min_h(px(172.))
            .flex()
            .flex_col()
            .justify_between()
            .gap(px(6.))
            .p(px(14.))
            .rounded(px(10.))
            .border_1()
            .border_color(rgb(t.meeting_lobby_card_border()))
            .bg(rgb(t.meeting_lobby_card_background()))
            .text_color(rgb(t.meeting_primary_text()))
            .shadow(crate::ui::shared::floating_surface_shadow())
            .child(
                div()
                    .h(px(22.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(fluent_icon(
                        "PeopleTeamRegular",
                        if t.is_dark { "light" } else { "dark" },
                        16.,
                    ))
                    .child(
                        div()
                            .flex_grow(1.)
                            .min_w(px(0.))
                            .text_size(px(14.))
                            .line_height(px(18.))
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
                            .size(px(24.))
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
                                15.,
                            )),
                    )
                    .child(
                        div()
                            .id("meeting-lobby-notification-dismiss")
                            .size(px(24.))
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
                                15.,
                            )),
                    ),
            )
            .child(
                div()
                    .min_h(px(22.))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(14.))
                            .line_height(px(19.))
                            .text_color(rgb(t.muted))
                            .truncate()
                            .child(participant.name.clone()),
                    )
                    .child(if identity_unverified {
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(3.))
                            .px(px(6.))
                            .py(px(3.))
                            .rounded(px(4.))
                            .bg(rgb(t.color_rgb("textOnAccent")))
                            .text_size(px(12.))
                            .line_height(px(15.))
                            .text_color(rgb(t.color_rgb("appText")))
                            .child(fluent_icon("ShieldCheckmarkRegular", "dark", 12.))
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
                    .gap(px(3.))
                    .child(
                        div()
                            .id("meeting-lobby-more-information")
                            .text_size(px(13.))
                            .line_height(px(18.))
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
                                .text_size(px(11.))
                                .line_height(px(14.))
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
                            .text_size(px(11.))
                            .line_height(px(14.))
                            .text_color(rgb(t.danger))
                            .child(localize_backend_text(self.locale, &error)),
                    )
                },
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .id("meeting-lobby-deny")
                            .h(px(38.))
                            .flex_1()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(rgb(t.meeting_lobby_card_border()))
                            .bg(t.color("transparent"))
                            .text_size(px(13.))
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
                            .h(px(38.))
                            .flex_1()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .bg(rgb(t.meeting_lobby_primary_action()))
                            .text_size(px(13.))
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
            "EmojiHandRegular" | "EmojiAddRegular" | "EmojiRegular" => 3,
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
        let label = if intent == 1 && !self.camera_on && self.camera_requested() {
            tr(self.locale, "common.cancel", "Cancelar")
        } else {
            tr(self.locale, key, fallback)
        };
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
        let icon_element = fluent_icon(icon, icon_tone, icon_size);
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
                                let enabled = !this.camera_requested();
                                crate::startup_trace::meeting_event(
                                    "meeting_media_control",
                                    crate::startup_trace::generation(),
                                    "meeting-toolbar",
                                    &format!(
                                        "kind=camera outcome=dispatched enabled={} call_state={}",
                                        enabled, this.call_state
                                    ),
                                );
                                this.pending_camera_toggle =
                                    Some((enabled, std::time::Instant::now()));
                                this.dismiss_overlay_menus();
                                this.dispatch(MeetingLiveAction::ToggleCamera(enabled), cx);
                                cx.notify();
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
                        t.meeting_primary_text()
                    } else {
                        t.meeting_secondary_text()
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
            .w(px(meeting_layout::TOOLBAR_CHEVRON_WIDTH_POINTS))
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
                "ChevronDown16Regular",
                if t.is_dark { "dark" } else { "light" },
                meeting_layout::TOOLBAR_CHEVRON_ICON_SIZE_POINTS,
            ))
    }

    fn leave_chevron(&self, control_height: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        div()
            .id("meeting-live-leave-chevron")
            .w(px(meeting_layout::TOOLBAR_CHEVRON_WIDTH_POINTS))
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
                "ChevronDown16Regular",
                if t.is_dark { "dark" } else { "light" },
                meeting_layout::TOOLBAR_CHEVRON_ICON_SIZE_POINTS,
            ))
    }

    #[allow(clippy::too_many_arguments)]
    fn meeting_stage(
        &mut self,
        participants: &[MeetingParticipant],
        stage_width: f32,
        content_height: f32,
        scale_factor: f32,
        reduce_motion: bool,
        waiting_for_participants: bool,
        waiting_prompt: Entity<MeetingWaitingPrompt>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let panel_occlusion = if matches!(
            self.active_panel,
            MeetingPanel::Chat
                | MeetingPanel::Audio
                | MeetingPanel::Camera
                | MeetingPanel::Captions
        ) {
            MEETING_PANEL_VIEW_WIDTH + MEETING_PANEL_EDGE_INSET * 2.0
        } else {
            0.0
        };
        let viewport_width = (stage_width - panel_occlusion).max(0.0);

        if self.screen_share_active {
            match self.display_mode {
                MeetingDisplayMode::FocusContent => {
                    return self
                        .screen_content_panel(viewport_width, content_height)
                        .into_any_element();
                }
                MeetingDisplayMode::Speaker => {
                    let speaker = self
                        .pinned_participant_id
                        .as_deref()
                        .and_then(|pinned_id| {
                            participants
                                .iter()
                                .find(|participant| participant.id == pinned_id)
                        })
                        .or_else(|| participants.iter().find(|participant| participant.speaking))
                        .or_else(|| participants.first());
                    if let Some(speaker) = speaker {
                        let speaker_width = (viewport_width * 0.27)
                            .clamp(180., 360.)
                            .min((viewport_width - 30.).max(0.));
                        let mut stage = div().relative().w_full().h_full().child(
                            div().absolute().left(px(0.0)).top_0().child(
                                self.screen_content_panel(
                                    (viewport_width - speaker_width - 10.).max(0.),
                                    (content_height - 20.).max(0.),
                                ),
                            ),
                        );
                        let speaker_bounds = self.layout_for(MeetingLayoutRequest {
                            viewport_width: (speaker_width - 20.).max(0.0),
                            viewport_height: (content_height - 20.).max(0.0),
                            participant_count: 1,
                            max_visible_participants: 1,
                            mode: MeetingLayoutMode::Gallery,
                        });
                        if let Some(bounds) = speaker_bounds.participant_tiles.first().copied() {
                            let x = (viewport_width - speaker_width - 10.0).max(0.0)
                                + (speaker_width - 20.0 - bounds.width).max(0.0) / 2.0;
                            let y = (content_height - bounds.height).max(0.0) / 2.0;
                            stage = stage.child(div().absolute().left(px(x)).top(px(y)).child(
                                self.participant_tile(
                                    speaker,
                                    bounds.width,
                                    bounds.height,
                                    true,
                                    ParticipantTilePresentation::RemoteStage,
                                ),
                            ));
                        }
                        return stage.into_any_element();
                    } else {
                        return self
                            .screen_content_panel(viewport_width, content_height)
                            .into_any_element();
                    }
                }
                MeetingDisplayMode::Gallery if !participants.is_empty() => {
                    let layout = self.layout_for(MeetingLayoutRequest {
                        viewport_width,
                        viewport_height: content_height,
                        participant_count: participants.len(),
                        max_visible_participants: self.gallery_size,
                        mode: MeetingLayoutMode::Presentation {
                            prefer_top_strip: self.gallery_at_top,
                        },
                    });
                    let mut stage = div().relative().w_full().h_full();
                    if let Some(shared) = layout.shared_content {
                        stage = stage.child(
                            div()
                                .absolute()
                                .left(px(shared.x))
                                .top(px(shared.y))
                                .child(self.screen_content_panel(shared.width, shared.height)),
                        );
                    }
                    stage = stage.child(self.participant_layout_layer(
                        participants,
                        &layout,
                        ParticipantTilePresentation::Gallery,
                    ));
                    if layout.overflow_count > 0 {
                        stage = stage.child(self.participant_overflow_control(
                            layout.overflow_count,
                            layout.participant_region,
                            cx,
                        ));
                    }
                    return stage.into_any_element();
                }
                MeetingDisplayMode::Gallery => {
                    return self
                        .screen_content_panel(viewport_width, content_height)
                        .into_any_element();
                }
            }
        }

        if waiting_for_participants {
            let avatar_size = WAITING_AVATAR_SIZE_PHYSICAL / scale_factor.max(1.);
            let message_gap = WAITING_MESSAGE_GAP_PHYSICAL / scale_factor.max(1.);
            let message_font_size = WAITING_MESSAGE_FONT_PHYSICAL / scale_factor.max(1.);
            let avatar_left = ((viewport_width - avatar_size) / 2.).max(0.);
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
                        .w(px(viewport_width))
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
                .w(px((viewport_width * 0.65).min(520.)))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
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
            let speaker = self
                .pinned_participant_id
                .as_deref()
                .and_then(|pinned_id| {
                    participants
                        .iter()
                        .find(|participant| participant.id == pinned_id)
                })
                .or_else(|| participants.iter().find(|participant| participant.speaking))
                .unwrap_or(&participants[0]);
            let layout = self.layout_for(MeetingLayoutRequest {
                viewport_width,
                viewport_height: content_height,
                participant_count: 1,
                max_visible_participants: 1,
                mode: MeetingLayoutMode::Gallery,
            });
            return div()
                .relative()
                .w_full()
                .h_full()
                .child(self.participant_layout_layer(
                    std::slice::from_ref(speaker),
                    &layout,
                    ParticipantTilePresentation::RemoteStage,
                ))
                .into_any_element();
        }

        let gallery_count = participants.len().min(self.gallery_size);
        if gallery_count == 2
            && let Some((local, remote)) = self.two_participant_stage_pair(participants)
        {
            let local_is_pinned = self.pinned_participant_id.as_deref() == Some(local.id.as_str());
            return div()
                .w_full()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .child(self.two_participant_stage(
                    remote,
                    local,
                    local_is_pinned,
                    stage_width,
                    content_height,
                    reduce_motion,
                ))
                .into_any_element();
        }

        let layout = self.layout_for(MeetingLayoutRequest {
            viewport_width,
            viewport_height: content_height,
            participant_count: participants.len(),
            max_visible_participants: self.gallery_size,
            mode: MeetingLayoutMode::Gallery,
        });
        let mut stage = div()
            .relative()
            .w_full()
            .h_full()
            .child(self.participant_layout_layer(
                participants,
                &layout,
                ParticipantTilePresentation::Gallery,
            ));
        if layout.overflow_count > 0 {
            stage = stage.child(self.participant_overflow_control(
                layout.overflow_count,
                layout.participant_region,
                cx,
            ));
        }
        stage.into_any_element()
    }

    fn layout_for(&mut self, request: MeetingLayoutRequest) -> MeetingLayoutResult {
        let request = request.normalized();
        if let Some((cached_request, cached_layout)) = &self.meeting_layout_cache
            && *cached_request == request
        {
            return cached_layout.clone();
        }

        let layout = solve_meeting_layout(request);
        self.meeting_layout_cache = Some((request, layout.clone()));
        layout
    }

    fn participant_layout_layer(
        &self,
        participants: &[MeetingParticipant],
        layout: &MeetingLayoutResult,
        presentation: ParticipantTilePresentation,
    ) -> gpui::AnyElement {
        let region = layout.participant_region;
        let content_width = layout.participant_content_width.max(region.width);
        let content_height = layout.participant_content_height.max(region.height);
        let canvas = div()
            .relative()
            .w(px(content_width))
            .h(px(content_height))
            .children(
                layout
                    .participant_tiles
                    .iter()
                    .zip(participants.iter())
                    .enumerate()
                    .map(|(index, (bounds, participant))| {
                        div()
                            .id(format!("meeting-participant-{}", participant.id))
                            .absolute()
                            .left(px(bounds.x))
                            .top(px(bounds.y))
                            .w(px(bounds.width))
                            .h(px(bounds.height))
                            .child(self.participant_tile(
                                participant,
                                bounds.width,
                                bounds.height,
                                index == 0,
                                presentation,
                            ))
                    }),
            );
        let layer_id = match layout.mode {
            ResolvedMeetingLayoutMode::Gallery => "meeting-gallery-layout",
            ResolvedMeetingLayoutMode::PresentationTop => "meeting-presentation-strip",
            ResolvedMeetingLayoutMode::PresentationRail => "meeting-presentation-rail",
        };
        div()
            .id(layer_id)
            .absolute()
            .left(px(region.x))
            .top(px(region.y))
            .w(px(region.width))
            .h(px(region.height))
            .when(
                layout.mode == ResolvedMeetingLayoutMode::PresentationTop,
                |layer| layer.overflow_x_scroll(),
            )
            .when(
                layout.mode == ResolvedMeetingLayoutMode::PresentationRail,
                |layer| layer.overflow_y_scroll(),
            )
            .child(canvas)
            .into_any_element()
    }

    fn participant_overflow_control(
        &self,
        overflow_count: usize,
        region: LayoutBounds,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let width = 76.0;
        let height = 34.0;
        let left = region.x + (region.width - width - 8.0).max(0.0);
        let top = region.y + (region.height - height - 8.0).max(0.0);
        div()
            .id("meeting-participant-overflow-control")
            .absolute()
            .left(px(left))
            .top(px(top))
            .h(px(height))
            .px(px(9.0))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(5.0))
            .rounded_full()
            .border_1()
            .border_color(rgb(self.theme.line))
            .bg(self.theme.color("meetingParticipantLabelBackground"))
            .text_size(px(12.0))
            .text_color(rgb(self.theme.color_rgb("textOnAccent")))
            .cursor_pointer()
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.open_panel(MeetingPanel::People, cx)),
            )
            .child(fluent_icon(
                "PeopleRegular",
                if self.theme.is_dark { "light" } else { "dark" },
                15.0,
            ))
            .child(format!("+{overflow_count}"))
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
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(self.theme.line))
            .bg(rgb(self.theme.color_rgb("meetingVideoSurface")))
            .child(content)
            .children(self.live_reactions.iter().map(|reaction| {
                let sequence = reaction.value.sequence;
                let left = shared_screen_reaction_left(sequence, width.max(0.));
                let bottom = 20.0;
                let rise = (height - bottom - 76.0 - 12.0).clamp(0.0, 180.0);
                let emoji = reaction.value.kind.emoji(reaction.value.skin_tone);
                div()
                    .id(format!("meeting-shared-screen-reaction-{sequence}"))
                    .absolute()
                    .left(px(left))
                    .bottom(px(bottom))
                    .w(px(76.))
                    .h(px(76.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(58.))
                    .child(emoji)
                    .with_animation(
                        ("meeting-shared-screen-reaction-rise", sequence),
                        Animation::new(Duration::from_millis(4_800)),
                        move |element, progress| {
                            let eased = 1.0 - (1.0 - progress).powi(3);
                            element
                                .bottom(px(bottom + rise * eased))
                                .text_size(px(58. + 8. * eased))
                                .opacity((1.0 - eased).max(0.0))
                        },
                    )
            }))
            .into_any_element()
    }

    fn two_participant_stage(
        &self,
        remote: &MeetingParticipant,
        local: &MeetingParticipant,
        local_is_pinned: bool,
        width: f32,
        height: f32,
        reduce_motion: bool,
    ) -> gpui::AnyElement {
        let right_occlusion = match self.active_panel {
            MeetingPanel::Chat
            | MeetingPanel::Audio
            | MeetingPanel::Camera
            | MeetingPanel::Captions => MEETING_PANEL_VIEW_WIDTH + MEETING_PANEL_EDGE_INSET,
            MeetingPanel::None | MeetingPanel::People => 0.,
        };
        let picture_in_picture = picture_in_picture_layout(width, height, right_occlusion);
        let (primary, inset_participant, primary_first, inset_presentation) = if local_is_pinned {
            (
                local,
                remote,
                self.hand_raised,
                ParticipantTilePresentation::PictureInPicture,
            )
        } else {
            (remote, local, false, ParticipantTilePresentation::SelfView)
        };
        let theme = self.theme;
        let picture_in_picture_element = div()
            .id("meeting-stage-picture-in-picture")
            .absolute()
            .right(px(picture_in_picture.right_inset))
            .bottom(px(picture_in_picture.bottom_inset))
            .w(px(picture_in_picture.width))
            .h(px(picture_in_picture.height))
            .rounded(px(6.))
            .overflow_hidden()
            .shadow(crate::ui::shared::floating_surface_shadow())
            .child(self.participant_tile(
                inset_participant,
                picture_in_picture.width,
                picture_in_picture.height,
                !local_is_pinned && self.hand_raised,
                inset_presentation,
            ));
        // GPUI animates in logical points on every platform; keep the motion independent of OS DPI.
        let picture_in_picture_element = if reduce_motion {
            picture_in_picture_element.into_any_element()
        } else {
            picture_in_picture_element
                .with_animation(
                    format!(
                        "meeting-stage-picture-in-picture-enter-{}",
                        inset_participant.id
                    ),
                    Animation::new(Duration::from_millis(360))
                        .with_easing(|progress| 1.0 - (1.0 - progress).powi(3)),
                    move |element, progress| {
                        element
                            .bottom(px(picture_in_picture.bottom_inset - 14.0 * (1.0 - progress)))
                            .opacity(progress)
                    },
                )
                .into_any_element()
        };
        div()
            .relative()
            .w(px(width))
            .h(px(height))
            .rounded(px(6.))
            .overflow_hidden()
            .bg(rgb(theme.meeting_content_background()))
            .child(self.participant_tile(
                primary,
                width,
                height,
                primary_first,
                ParticipantTilePresentation::RemoteStage,
            ))
            .child(picture_in_picture_element)
            .into_any_element()
    }

    fn participant_tile(
        &self,
        participant: &MeetingParticipant,
        tile_width: f32,
        tile_height: f32,
        _first_participant: bool,
        presentation: ParticipantTilePresentation,
    ) -> impl IntoElement {
        let t = self.theme;
        let is_remote_stage = presentation == ParticipantTilePresentation::RemoteStage;
        let is_self_view = presentation == ParticipantTilePresentation::SelfView;
        let is_self_participant = self.is_current_user(participant);
        let _is_picture_in_picture = matches!(
            presentation,
            ParticipantTilePresentation::SelfView | ParticipantTilePresentation::PictureInPicture
        );
        let (tile_tint_start, tile_tint_end) = if t.variant == ThemeVariant::HighContrast {
            (0.0, 0.0)
        } else if is_remote_stage && t.is_dark {
            (0.30, 0.18)
        } else if t.is_dark {
            (0.14, 0.08)
        } else {
            (0.045, 0.025)
        };
        let avatar_size = (tile_height * 0.48)
            .min(tile_width * 0.5)
            .min(184.0)
            .max(0.0);
        let video_frame = (!(self.incoming_video_disabled && !is_self_participant)
            && participant.video == ParticipantVideoPresentationState::Receiving)
            .then(|| self.participant_video_frames.get(&participant.id).cloned())
            .flatten();
        #[cfg(feature = "dev-profiling")]
        if let Some(image) = &video_frame {
            crate::dev_profiling::video_image_selected(&participant.id, image.id.0);
        }
        let show_stage_gradient =
            is_remote_stage && video_frame.is_none() && t.variant != ThemeVariant::HighContrast;
        let tile_participant_color = if is_remote_stage {
            subdued_participant_color(participant.color)
        } else {
            participant.color
        };
        let identity_label = (participant.identity_trust == ParticipantIdentityTrust::Unverified)
            .then(|| tr(self.locale, "meeting.lobbyNotVerified", "Não verificado"));
        let pinned_for_me = self.pinned_participant_id.as_deref() == Some(participant.id.as_str());
        let hand_raised = participant.hand_rank.is_some()
            || (self.hand_raised && (participant.is_self || self.is_current_user(participant)));
        let participant_photo = if is_self_participant {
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
            .relative()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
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
                div()
                    .absolute()
                    .inset_0()
                    .bg(rgb(0x000000))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        img(ImageSource::from(frame))
                            .size_full()
                            .object_fit(ObjectFit::Contain),
                    )
                    .into_any_element()
            } else {
                let fallback_initials = participant.initials.clone();
                let avatar = div()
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
                    });
                if participant.speaking {
                    let aura_color = t.meeting_speaking_border();
                    let outer_pad = (avatar_size * 0.24).clamp(10., 28.);
                    let inner_pad = (avatar_size * 0.11).clamp(5., 14.);
                    div()
                        .size(px(avatar_size + outer_pad))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(gpui::rgba((aura_color << 8) | 0x2a))
                        .child(
                            div()
                                .size(px(avatar_size + inner_pad))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .bg(gpui::rgba((aura_color << 8) | 0x55))
                                .border_1()
                                .border_color(rgb(aura_color))
                                .child(avatar),
                        )
                        .into_any_element()
                } else {
                    avatar.into_any_element()
                }
            })
            .child(if pinned_for_me {
                div()
                    .absolute()
                    .top(px(8.))
                    .right(px(8.))
                    .size(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .bg(t.color("meetingParticipantLabelBackground"))
                    .child(fluent_icon("PinFilled", "brand", 13.))
            } else {
                div()
            })
            .child(if is_self_view {
                div()
                    .absolute()
                    .bottom(px(6.))
                    .left(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(3.))
                    .px(px(5.))
                    .py(px(3.))
                    .rounded_sm()
                    .bg(t.color("meetingParticipantLabelBackground"))
                    .child(participant.connection_quality.map_or_else(
                        || div().into_any_element(),
                        |level| connection_quality_bars(level, 0.9, t),
                    ))
                    .when_some(
                        participant_microphone_status_icon(participant.microphone, 13.),
                        |status, icon| status.child(icon),
                    )
            } else {
                div()
                    .absolute()
                    .bottom(px(6.))
                    .left(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .px(px(6.))
                    .py(px(3.))
                    .rounded_sm()
                    .bg(t.color("meetingParticipantLabelBackground"))
                    .child(participant.connection_quality.map_or_else(
                        || div().into_any_element(),
                        |level| connection_quality_bars(level, 1., t),
                    ))
                    .child(
                        div()
                            .max_w(px(participant_label_content_width(tile_width)))
                            .flex()
                            .items_center()
                            .gap(px(4.))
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
                            .when_some(
                                participant_microphone_status_icon(participant.microphone, 13.),
                                |label, icon| label.child(icon),
                            )
                            .when_some(identity_label.clone(), |label, identity| {
                                label.child(
                                    div()
                                        .ml(px(3.))
                                        .px(px(5.))
                                        .py(px(1.))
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
                                |label| label.child(fluent_icon("PersonRegular", "light", 12.)),
                            ),
                    )
            })
            .child(if hand_raised {
                div()
                    .absolute()
                    .top(px(8.))
                    .left(px(8.))
                    .child(raised_hand_badge(
                        participant.hand_rank.unwrap_or(1),
                        t,
                        false,
                    ))
            } else {
                div()
            })
            .child(if hand_raised {
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(6.))
                    .border_2()
                    .border_color(rgb(t.warning))
            } else if participant.speaking {
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(6.))
                    .border_2()
                    .border_color(rgb(t.meeting_speaking_border()))
            } else {
                div()
            })
            .children(
                self.live_reactions
                    .iter()
                    .filter(|reaction| {
                        !self.screen_share_active && reaction.value.participant_id == participant.id
                    })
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
            .when(
                is_self_participant && cfg!(feature = "dev-profiling"),
                |tile| tile.child(self.layout_probe("SelfView")),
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
        current_participants.sort_by_key(|participant| {
            (
                participant.hand_rank.is_none(),
                participant.hand_rank.unwrap_or_default(),
                !participant.is_organizer,
            )
        });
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
        let show_role_groups = current_participants.iter().any(|participant| {
            matches!(
                participant.role,
                MeetingParticipantRole::Presenter | MeetingParticipantRole::Attendee
            )
        });
        let participant_rows = if show_role_groups {
            let mut rows = Vec::new();
            for (role, label_key, fallback) in [
                (
                    MeetingParticipantRole::Organizer,
                    "meeting.organizers",
                    "Organizadores",
                ),
                (
                    MeetingParticipantRole::Presenter,
                    "meeting.presenters",
                    "Apresentadores",
                ),
                (
                    MeetingParticipantRole::Attendee,
                    "meeting.attendees",
                    "Participantes",
                ),
            ] {
                let group = current_participants
                    .iter()
                    .copied()
                    .filter(|participant| {
                        if role == MeetingParticipantRole::Organizer {
                            participant.is_organizer
                                || participant.role == MeetingParticipantRole::Organizer
                        } else if role == MeetingParticipantRole::Attendee {
                            matches!(
                                participant.role,
                                MeetingParticipantRole::Attendee | MeetingParticipantRole::Unknown
                            )
                        } else {
                            participant.role == role
                        }
                    })
                    .collect::<Vec<_>>();
                if group.is_empty() {
                    continue;
                }
                rows.push(
                    div()
                        .h(px(points(32.)))
                        .flex_none()
                        .flex()
                        .items_center()
                        .px(px(points(20.)))
                        .text_size(px(points(11.5)))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(t.meeting_secondary_text()))
                        .child(tr_args(
                            self.locale,
                            label_key,
                            fallback,
                            [("count", group.len().to_string().as_str())],
                        ))
                        .into_any_element(),
                );
                rows.extend(
                    group
                        .into_iter()
                        .map(|participant| self.participant_roster_row(participant, false, cx)),
                );
            }
            rows
        } else {
            current_participants
                .iter()
                .map(|participant| self.participant_roster_row(participant, false, cx))
                .collect::<Vec<_>>()
        };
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
                            .flex()
                            .items_center()
                            .gap(px(points(8.)))
                            .text_size(px(points(16.)))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(participant_panel_title(self.locale))
                            .child(if self.meeting_locked {
                                div()
                                    .px(px(points(7.)))
                                    .py(px(points(2.)))
                                    .rounded_full()
                                    .bg(rgb(t.warning))
                                    .text_size(px(points(10.)))
                                    .text_color(rgb(t.color_rgb("textOnAccent")))
                                    .child(tr(self.locale, "meeting.meetingLocked", "Bloqueada"))
                            } else {
                                div().size_0()
                            }),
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
                    .child(if self.meeting_locked && self.current_user_is_organizer() {
                        div()
                            .mx(px(points(16.)))
                            .mb(px(points(8.)))
                            .px(px(points(12.)))
                            .py(px(points(9.)))
                            .rounded_sm()
                            .bg(rgb(t.warning))
                            .text_size(px(points(12.)))
                            .text_color(rgb(t.color_rgb("textOnAccent")))
                            .child(tr(
                                self.locale,
                                "meeting.meetingLockedOrganizerBanner",
                                "A reunião está bloqueada. Novas pessoas não podem entrar.",
                            ))
                    } else {
                        div().size_0()
                    })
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
                    .child(
                        if lobby_count > 0
                            && self.current_user_is_organizer()
                            && self.call_state == "connected"
                        {
                            div()
                                .id("meeting-admit-all")
                                .mx(px(points(20.)))
                                .my(px(points(6.)))
                                .px(px(points(12.)))
                                .py(px(points(7.)))
                                .flex_none()
                                .rounded_sm()
                                .bg(rgb(t.meeting_active_accent()))
                                .text_size(px(points(12.)))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(t.color_rgb("textOnAccent")))
                                .hover(|style| style.opacity(0.9))
                                .cursor_pointer()
                                .on_mouse_up(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.dispatch(MeetingLiveAction::AdmitAll, cx);
                                    }),
                                )
                                .child(tr(self.locale, "meeting.admitAll", "Admitir todos"))
                                .into_any_element()
                        } else {
                            div().size_0().into_any_element()
                        },
                    )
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
                let locked = self.meeting_locked;
                let organizer = self.current_user_is_organizer();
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
                        )
                        .child(if organizer {
                            div()
                                .id("meeting-people-lock-toggle")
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
                                    cx.listener(move |this, _, _, cx| {
                                        this.participants_options_open = false;
                                        this.dispatch(
                                            MeetingLiveAction::SetMeetingLock(!locked),
                                            cx,
                                        );
                                    }),
                                )
                                .child(tr(
                                    self.locale,
                                    if locked {
                                        "meeting.unlockMeeting"
                                    } else {
                                        "meeting.lockMeeting"
                                    },
                                    if locked {
                                        "Desbloquear a reunião"
                                    } else {
                                        "Bloquear a reunião"
                                    },
                                ))
                                .into_any_element()
                        } else {
                            div().size_0().into_any_element()
                        })
                        .child(if organizer {
                            div()
                                .id("meeting-people-mute-all")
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
                                        this.dispatch(MeetingLiveAction::MuteAll, cx);
                                    }),
                                )
                                .child(tr(self.locale, "meeting.muteAll", "Silenciar todos"))
                                .into_any_element()
                        } else {
                            div().size_0().into_any_element()
                        }),
                )
            })
            .into_any_element()
    }

    fn participant_action_menu_item(
        &self,
        id: &'static str,
        label_key: &'static str,
        fallback: &'static str,
        action: MeetingLiveAction,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        div()
            .id(id)
            .w_full()
            .h(px(34.))
            .flex()
            .items_center()
            .px(px(10.))
            .rounded_sm()
            .text_size(px(12.5))
            .text_color(rgb(t.meeting_primary_text()))
            .hover(|style| style.bg(rgb(t.meeting_control_hover())))
            .cursor_pointer()
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.participant_actions_open_for = None;
                    this.dispatch(action.clone(), cx);
                }),
            )
            .child(tr(self.locale, label_key, fallback))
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
        let pinned_for_me = self.pinned_participant_id.as_deref() == Some(participant.id.as_str());
        let can_pin_for_me = !in_lobby && self.call_state == "connected";
        let pin_tooltip = tr(
            self.locale,
            if pinned_for_me {
                "meeting.unpinForMe"
            } else {
                "meeting.pinForMe"
            },
            if pinned_for_me {
                "Desafixar da minha exibição"
            } else {
                "Fixar para mim"
            },
        );
        let pin_participant_id = participant.id.clone();
        let can_mute = !in_lobby
            && !is_current_user
            && self.current_user_is_organizer()
            && self.call_state == "connected"
            && participant.microphone != ParticipantMicrophoneState::Muted;
        let mute_participant_id = participant.id.clone();
        let can_manage = !in_lobby
            && !is_current_user
            && self.current_user_is_organizer()
            && self.call_state == "connected";
        let actions_open =
            self.participant_actions_open_for.as_deref() == Some(participant.id.as_str());
        let spotlight_participant_id = participant.id.clone();
        let role_participant_id = participant.id.clone();
        let audio_participant_id = participant.id.clone();
        let video_participant_id = participant.id.clone();
        let hand_participant_id = participant.id.clone();
        let remove_participant_id = participant.id.clone();
        let mut actions_menu = div()
            .absolute()
            .top(px(34.))
            .right(px(38.))
            .w(px(218.))
            .p(px(5.))
            .rounded_md()
            .border_1()
            .border_color(rgb(t.line))
            .bg(rgb(t.surface))
            .shadow(crate::ui::shared::floating_surface_shadow());
        actions_menu = actions_menu
            .child(self.participant_action_menu_item(
                "meeting-roster-spotlight",
                if participant.spotlighted {
                    "meeting.stopSpotlight"
                } else {
                    "meeting.spotlight"
                },
                if participant.spotlighted {
                    "Remover destaque"
                } else {
                    "Destacar para todos"
                },
                MeetingLiveAction::SpotlightParticipant {
                    participant_id: spotlight_participant_id,
                    enabled: !participant.spotlighted,
                },
                cx,
            ))
            .child(self.participant_action_menu_item(
                "meeting-roster-role",
                if participant.role == MeetingParticipantRole::Presenter {
                    "meeting.makeAttendee"
                } else {
                    "meeting.makePresenter"
                },
                if participant.role == MeetingParticipantRole::Presenter {
                    "Tornar participante"
                } else {
                    "Tornar apresentador"
                },
                MeetingLiveAction::SetParticipantRole {
                    participant_id: role_participant_id,
                    role: if participant.role == MeetingParticipantRole::Presenter {
                        MeetingParticipantRole::Attendee
                    } else {
                        MeetingParticipantRole::Presenter
                    },
                },
                cx,
            ))
            .child(self.participant_action_menu_item(
                "meeting-roster-audio-restriction",
                if participant.microphone_restricted {
                    "meeting.allowMicrophone"
                } else {
                    "meeting.disableMicrophone"
                },
                if participant.microphone_restricted {
                    "Permitir microfone"
                } else {
                    "Desativar microfone"
                },
                MeetingLiveAction::SetParticipantRestriction {
                    participant_id: audio_participant_id,
                    media: MeetingParticipantMedia::Audio,
                    restricted: !participant.microphone_restricted,
                },
                cx,
            ))
            .child(self.participant_action_menu_item(
                "meeting-roster-video-restriction",
                if participant.camera_restricted {
                    "meeting.allowCamera"
                } else {
                    "meeting.disableCamera"
                },
                if participant.camera_restricted {
                    "Permitir câmera"
                } else {
                    "Desativar câmera"
                },
                MeetingLiveAction::SetParticipantRestriction {
                    participant_id: video_participant_id,
                    media: MeetingParticipantMedia::Video,
                    restricted: !participant.camera_restricted,
                },
                cx,
            ));
        if participant.hand_rank.is_some() {
            actions_menu = actions_menu.child(self.participant_action_menu_item(
                "meeting-roster-lower-hand",
                "meeting.lowerParticipantHand",
                "Abaixar mão",
                MeetingLiveAction::LowerParticipantHand(hand_participant_id),
                cx,
            ));
        }
        actions_menu = actions_menu
            .child(div().my(px(3.)).h(px(1.)).bg(rgb(t.line)))
            .child(self.participant_action_menu_item(
                "meeting-roster-remove",
                "meeting.removeParticipant",
                "Remover da reunião",
                MeetingLiveAction::RemoveParticipant(remove_participant_id),
                cx,
            ));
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
        } else if participant.role == MeetingParticipantRole::Presenter {
            Some(tr(self.locale, "meeting.presenter", "Apresentador"))
        } else if participant.role == MeetingParticipantRole::Attendee {
            Some(tr(self.locale, "meeting.attendee", "Participante"))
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
        if participant.hand_rank.is_some()
            || (self.hand_raised && (participant.is_self || self.is_current_user(participant)))
        {
            name_line = name_line.child(raised_hand_badge(
                participant.hand_rank.unwrap_or(1),
                t,
                true,
            ));
        }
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
            .relative()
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
            .child(if can_pin_for_me {
                div()
                    .id(format!("meeting-pin-for-me-{}", participant.id))
                    .size(px(28.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .text_color(rgb(if pinned_for_me {
                        t.meeting_active_accent()
                    } else {
                        t.meeting_secondary_text()
                    }))
                    .hover(|style| style.bg(rgb(t.meeting_control_hover())))
                    .cursor_pointer()
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.toggle_local_pin_for_me(&pin_participant_id, cx)
                        }),
                    )
                    .tooltip(move |_, cx| {
                        let pin_tooltip = pin_tooltip.clone();
                        cx.new(|_| crate::ui::shared::StyledToolTip::new(t, pin_tooltip))
                            .into()
                    })
                    .child(fluent_icon(
                        if pinned_for_me {
                            "PinFilled"
                        } else {
                            "PinRegular"
                        },
                        if pinned_for_me { "brand" } else { "muted" },
                        16.,
                    ))
                    .into_any_element()
            } else {
                div().size_0().into_any_element()
            })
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
            .child(if can_mute {
                div()
                    .id(format!("meeting-mute-participant-{}", participant.id))
                    .size(px(28.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .text_color(rgb(t.meeting_secondary_text()))
                    .hover(|style| style.bg(rgb(t.meeting_control_hover())))
                    .cursor_pointer()
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.dispatch(
                                MeetingLiveAction::MuteParticipant(mute_participant_id.clone()),
                                cx,
                            );
                        }),
                    )
                    .tooltip(move |_, cx| {
                        cx.new(|_| {
                            crate::ui::shared::StyledToolTip::new(
                                t,
                                tr(locale, "meeting.muteParticipant", "Silenciar participante"),
                            )
                        })
                        .into()
                    })
                    .child(fluent_icon("MicOffRegular", "muted", 15.))
                    .into_any_element()
            } else {
                div().size_0().into_any_element()
            })
            .child(if can_manage {
                let actions_participant_id = participant.id.clone();
                div()
                    .id(format!("meeting-participant-actions-{}", participant.id))
                    .size(px(28.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .text_color(rgb(if actions_open {
                        t.meeting_active_accent()
                    } else {
                        t.meeting_secondary_text()
                    }))
                    .hover(|style| style.bg(rgb(t.meeting_control_hover())))
                    .cursor_pointer()
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.participant_actions_open_for =
                                if this.participant_actions_open_for.as_deref()
                                    == Some(actions_participant_id.as_str())
                                {
                                    None
                                } else {
                                    Some(actions_participant_id.clone())
                                };
                            cx.notify();
                        }),
                    )
                    .tooltip(move |_, cx| {
                        cx.new(|_| {
                            crate::ui::shared::StyledToolTip::new(
                                t,
                                tr(locale, "meeting.moreParticipantOptions", "Mais opções"),
                            )
                        })
                        .into()
                    })
                    .child(fluent_icon("MoreHorizontalRegular", "muted", 17.))
                    .into_any_element()
            } else {
                div().size_0().into_any_element()
            })
            .when(can_manage && actions_open, |row| row.child(actions_menu))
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
                "meeting.videoEffectsAndSettings",
                "Efeitos de vídeo e configurações",
            ),
            MeetingPanel::Captions => {
                tr(self.locale, "meeting.transcript", "Transcrição da reunião")
            }
            MeetingPanel::None => "".into(),
        };
        div()
            .absolute()
            .top(px(MEETING_PANEL_EDGE_INSET))
            .right(px(MEETING_PANEL_EDGE_INSET))
            .bottom(px(MEETING_PANEL_EDGE_INSET))
            .w(px(MEETING_PANEL_VIEW_WIDTH))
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
                MeetingPanel::Camera => self.camera_settings_sidebar_content(cx),
                MeetingPanel::Captions => {
                    let query = self.caption_search_query.trim().to_lowercase();
                    let captions = self
                        .media_status
                        .captions
                        .iter()
                        .filter(|caption| {
                            query.is_empty()
                                || caption.text.to_lowercase().contains(&query)
                                || caption.speaker.to_lowercase().contains(&query)
                        })
                        .cloned()
                        .collect::<Vec<_>>();
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h(px(0.))
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .relative()
                                        .flex_grow(1.)
                                        .h(px(34.))
                                        .child(self.caption_search_input.clone().unwrap()),
                                )
                                .child(
                                    div()
                                        .id("meeting-caption-jump-latest")
                                        .h(px(34.))
                                        .px(px(8.))
                                        .flex()
                                        .items_center()
                                        .rounded_sm()
                                        .bg(rgb(t.surface2))
                                        .hover(|style| style.bg(rgb(t.meeting_control_hover())))
                                        .cursor_pointer()
                                        .text_size(px(11.5))
                                        .on_mouse_up(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                this.caption_search_query.clear();
                                                if let Some(input) = &this.caption_search_input {
                                                    input.update(cx, |field, cx| {
                                                        field.set_text(String::new(), cx)
                                                    });
                                                }
                                                this.caption_scroll.scroll_to_bottom();
                                                cx.notify();
                                            }),
                                        )
                                        .child(tr(
                                            self.locale,
                                            "meeting.jumpToLatest",
                                            "Ir para o mais recente",
                                        )),
                                ),
                        )
                        .when_some(self.media_status.captions_error.clone(), |panel, error| {
                            panel.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(t.danger))
                                    .child(localize_backend_text(self.locale, &error)),
                            )
                        })
                        .child(
                            div()
                                .id("meeting-caption-transcript-scroll")
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_h(px(0.))
                                .gap_2()
                                .overflow_y_scroll()
                                .track_scroll(&self.caption_scroll)
                                .when(captions.is_empty(), |list| {
                                    list.child(
                                        div()
                                            .p(px(8.))
                                            .text_size(px(12.))
                                            .text_color(rgb(t.muted))
                                            .child(tr(
                                                self.locale,
                                                "meeting.transcriptEmpty",
                                                "Nenhuma fala corresponde à pesquisa.",
                                            )),
                                    )
                                })
                                .children(captions.into_iter().map(|caption| {
                                    let speaker = if caption.speaker.trim().is_empty() {
                                        self.participants
                                            .iter()
                                            .find(|person| person.id == caption.participant_id)
                                            .map(|person| person.name.clone())
                                            .unwrap_or_else(|| {
                                                tr(
                                                    self.locale,
                                                    "meeting.unknownSpeaker",
                                                    "Participante",
                                                )
                                                .to_string()
                                            })
                                    } else {
                                        caption.speaker.clone()
                                    };
                                    let elapsed = format!(
                                        "{:02}:{:02}",
                                        caption.elapsed_seconds / 60,
                                        caption.elapsed_seconds % 60
                                    );
                                    div()
                                        .w_full()
                                        .flex()
                                        .items_start()
                                        .gap(px(8.))
                                        .p(px(8.))
                                        .rounded_sm()
                                        .bg(rgb(t.surface2))
                                        .child(
                                            div()
                                                .w(px(38.))
                                                .flex_none()
                                                .text_size(px(10.5))
                                                .text_color(rgb(t.muted))
                                                .child(elapsed),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(2.))
                                                .child(
                                                    div()
                                                        .text_size(px(11.5))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(rgb(t.meeting_primary_text()))
                                                        .child(speaker),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .text_color(rgb(t.meeting_secondary_text()))
                                                        .child(caption.text),
                                                ),
                                        )
                                })),
                        )
                }
                MeetingPanel::None => div(),
            })
    }

    fn media_status_overlay(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let locale = self.locale;
        let mut overlay = div().absolute().inset_0();
        let has_status = self.media_status.recording
            || self.media_status.transcribing
            || self.media_status.recording_pending
            || self.media_status.transcription_pending
            || self.media_status.captions_starting
            || self.media_status.recording_error.is_some()
            || self.media_status.captions_error.is_some();
        if has_status {
            let recording_label = if self.media_status.recording_audio_only {
                tr(locale, "meeting.recordingAudio", "Gravando áudio")
            } else {
                tr(locale, "meeting.recording", "Gravando")
            };
            let status = div()
                .absolute()
                .top(px(12.))
                .left(px(12.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .children(
                    [
                        (
                            self.media_status.recording,
                            "RecordRegular",
                            recording_label,
                            t.danger,
                        ),
                        (
                            self.media_status.transcribing,
                            "DocumentTextRegular",
                            tr(locale, "meeting.transcribing", "Transcrevendo"),
                            t.brand_bright,
                        ),
                        (
                            self.media_status.recording_pending,
                            "RecordRegular",
                            tr(locale, "meeting.startingRecording", "Iniciando gravação…"),
                            t.brand_bright,
                        ),
                        (
                            self.media_status.transcription_pending,
                            "DocumentTextRegular",
                            tr(
                                locale,
                                "meeting.startingTranscription",
                                "Iniciando transcrição…",
                            ),
                            t.brand_bright,
                        ),
                        (
                            self.media_status.captions_starting,
                            "ClosedCaptionRegular",
                            tr(locale, "meeting.captionsStarting", "Iniciando legendas…"),
                            t.brand_bright,
                        ),
                    ]
                    .into_iter()
                    .filter(|(visible, _, _, _)| *visible)
                    .map(|(_, icon, label, color)| {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .px(px(10.))
                            .py(px(6.))
                            .rounded_sm()
                            .border_1()
                            .border_color(rgb(t.line))
                            .bg(rgb(t.surface))
                            .text_size(px(12.))
                            .text_color(rgb(t.meeting_primary_text()))
                            .child(fluent_icon(icon, "light", 15.))
                            .child(div().size(px(7.)).rounded_full().bg(rgb(color)))
                            .child(label)
                    }),
                )
                .when_some(
                    self.media_status
                        .recording_error
                        .as_ref()
                        .or(self.media_status.captions_error.as_ref())
                        .map(|error| localize_backend_text(locale, error)),
                    |bar, error| {
                        bar.child(
                            div()
                                .max_w(px(340.))
                                .px(px(10.))
                                .py(px(6.))
                                .rounded_sm()
                                .bg(rgb(t.surface))
                                .text_size(px(11.))
                                .text_color(rgb(t.danger))
                                .child(error),
                        )
                    },
                );
            overlay = overlay.child(status);
        }

        if let Some(caption) = self.caption_overlay.as_ref() {
            let speaker = if caption.speaker.trim().is_empty() {
                self.participants
                    .iter()
                    .find(|person| person.id == caption.participant_id)
                    .map(|person| person.name.clone())
                    .unwrap_or_else(|| {
                        tr(locale, "meeting.unknownSpeaker", "Participante").to_string()
                    })
            } else {
                caption.speaker.clone()
            };
            let font_size = match self.caption_size {
                CaptionSize::Small => 16.,
                CaptionSize::Medium => 20.,
                CaptionSize::Large => 24.,
            };
            let position = match self.caption_position {
                CaptionPosition::Top => ("top", 14.),
                CaptionPosition::Bottom => ("bottom", 18.),
            };
            let caption_box = div()
                .absolute()
                .left(px(0.))
                .right(px(0.))
                .when(position.0 == "top", |box_| box_.top(px(position.1)))
                .when(position.0 == "bottom", |box_| box_.bottom(px(position.1)))
                .flex()
                .justify_center()
                .child(
                    div()
                        .w(gpui::relative(0.72))
                        .max_w(px(820.))
                        .max_h(px(font_size * 4.2))
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .px(px(16.))
                        .py(px(10.))
                        .rounded(px(7.))
                        .bg(rgb(t.meeting_toolbar_background()))
                        .text_color(rgb(t.meeting_primary_text()))
                        .child(
                            div()
                                .text_size(px(font_size * 0.78))
                                .font_weight(FontWeight::BOLD)
                                .child(speaker),
                        )
                        .child(
                            div()
                                .text_size(px(font_size))
                                .line_height(px(font_size * 1.25))
                                .child(caption.text.clone()),
                        ),
                );
            overlay = overlay.child(caption_box);
        }

        if self.media_status.consent_required {
            let consent = div()
                .absolute()
                .left(px(0.))
                .right(px(0.))
                .bottom(px(24.))
                .flex()
                .justify_center()
                .child(
                    div()
                        .w(px(440.))
                        .max_w(gpui::relative(0.92))
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .p(px(16.))
                        .rounded_lg()
                        .border_1()
                        .border_color(rgb(t.line))
                        .bg(rgb(t.surface))
                        .shadow(crate::ui::shared::floating_surface_shadow())
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(tr(
                                    locale,
                                    "meeting.recordingConsent",
                                    "A gravação exige seu consentimento. Deseja continuar?",
                                )),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(t.meeting_secondary_text()))
                                .child(tr(
                                    locale,
                                    "meeting.consentRequiredBody",
                                    "Seu microfone e sua câmera permanecerão desligados até você concordar.",
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .child(
                                    div()
                                        .id("meeting-recording-consent")
                                        .px(px(12.))
                                        .py(px(8.))
                                        .rounded_sm()
                                        .bg(rgb(t.brand))
                                        .text_color(rgb(t.color_rgb("textOnAccent")))
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .hover(|style| style.opacity(0.9))
                                        .cursor_pointer()
                                        .on_mouse_up(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                this.dispatch(
                                                    MeetingLiveAction::ConsentToRecording,
                                                    cx,
                                                );
                                            }),
                                        )
                                        .child(tr(
                                            locale,
                                            "meeting.confirmConsent",
                                            "Concordar e continuar",
                                        )),
                                ),
                        ),
                );
            overlay = overlay.child(consent);
        }

        overlay.into_any_element()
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
        let leave_popup_width = LEAVE_POPUP_MAX_WIDTH_POINTS.min((window_width - 16.).max(0.));
        let left = match self.active_popup {
            MeetingPopup::Audio => center - 300.,
            MeetingPopup::Video => center - 205.,
            MeetingPopup::Reactions => center - 108.,
            MeetingPopup::Controls => center + 46.,
            MeetingPopup::More => (center + 205.).min(window_width - 330.),
            MeetingPopup::MeetingOptions => (center - 220.).max(8.),
            MeetingPopup::CaptionSettings => (center - 170.).max(8.),
            MeetingPopup::TitlebarMore => (window_width - 330.).max(8.),
            MeetingPopup::Leave => {
                (window_width - leave_popup_width - POPUP_SAFE_EDGE_INSET_POINTS).max(8.)
            }
            MeetingPopup::None => 0.,
        }
        .max(8.);
        match self.active_popup {
            MeetingPopup::Audio => self.audio_popup(left),
            MeetingPopup::Video => self.video_popup(left, cx),
            MeetingPopup::Reactions => self.reactions_popup(left, cx),
            MeetingPopup::Controls => self.controls_popup(left, cx),
            MeetingPopup::More => self.more_menu(window_width, titlebar_height, cx),
            MeetingPopup::MeetingOptions => self.meeting_options_popup(left, cx),
            MeetingPopup::CaptionSettings => self.caption_settings_popup(left, cx),
            MeetingPopup::TitlebarMore => self.more_menu(window_width, titlebar_height, cx),
            MeetingPopup::Leave => self.leave_popup(left, leave_popup_width, cx),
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
            .mx(px(14.))
            .h(px(1.))
            .my(px(6.))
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

    fn camera_switch_control(&self, enabled: bool, disabled: bool) -> gpui::Div {
        let t = self.theme;
        let (track_bg, border_color, thumb_bg) = if disabled {
            (
                t.meeting_toolbar_background(),
                t.meeting_toolbar_divider(),
                t.muted,
            )
        } else if enabled {
            (t.brand_bright, t.brand_bright, t.color_rgb("textOnAccent"))
        } else {
            (
                t.meeting_toolbar_background(),
                t.meeting_toolbar_divider(),
                t.muted,
            )
        };
        div()
            .w(px(36.))
            .h(px(20.))
            .flex_none()
            .flex()
            .items_center()
            .p(px(2.))
            .rounded_full()
            .border_1()
            .border_color(rgb(border_color))
            .bg(rgb(track_bg))
            .when(disabled, |el| el.opacity(0.55))
            .child(
                div()
                    .size(px(14.))
                    .ml(px(if enabled { 14. } else { 0. }))
                    .rounded_full()
                    .bg(rgb(thumb_bg)),
            )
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
            .text_size(px(13.))
            .font_weight(FontWeight::NORMAL)
            .text_color(rgb(if disabled {
                t.muted
            } else {
                t.meeting_primary_text()
            }))
            .child(label)
            .child(self.camera_switch_control(enabled, disabled))
    }

    fn camera_radio_row(
        &self,
        id: String,
        label: String,
        selected: bool,
        available: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let t = self.theme;
        let row_id = format!("meeting-camera-device-{id}");
        let device_id = id.clone();
        let device_label = label.clone();
        div()
            .id(row_id)
            .w_full()
            .min_h(px(34.))
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(14.))
            .py(px(4.))
            .rounded_sm()
            .when(available, |el| {
                el.cursor_pointer()
                    .hover(|style| style.bg(rgb(t.meeting_control_hover())))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.selected_camera_id = device_id.clone();
                            this.camera_device = device_label.clone();
                            this.dispatch(
                                MeetingLiveAction::SelectAudioDevice {
                                    kind: "camera".into(),
                                    id: device_id.clone(),
                                },
                                cx,
                            );
                            cx.notify();
                            cx.stop_propagation();
                        }),
                    )
            })
            .child(
                div()
                    .size(px(16.))
                    .flex_none()
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(if !available {
                        t.meeting_toolbar_divider()
                    } else if selected {
                        t.brand_bright
                    } else {
                        t.muted
                    }))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(selected && available, |outer| {
                        outer.child(div().size(px(8.)).rounded_full().bg(rgb(t.brand_bright)))
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(13.))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(rgb(if !available {
                        t.muted
                    } else {
                        t.meeting_primary_text()
                    }))
                    .child(label),
            )
    }

    fn effective_camera_devices(&self) -> Vec<(String, String)> {
        if !self.camera_devices.is_empty() {
            self.camera_devices
                .iter()
                .map(|device| (device.id.clone(), device.description.clone()))
                .collect()
        } else {
            vec![(self.camera_device.clone(), self.camera_device.clone())]
        }
    }

    fn is_camera_selected(&self, id: &str, name: &str) -> bool {
        if !self.selected_camera_id.is_empty() {
            self.selected_camera_id == id
        } else {
            self.camera_device == name || self.camera_device == id
        }
    }

    fn camera_preview_surface(&self, width: f32) -> gpui::Div {
        let t = self.theme;
        let height = (width * 9.0 / 16.0).round();
        let frame = if self.camera_on {
            self.local_video_frame()
        } else {
            None
        };
        div()
            .w(px(width))
            .h(px(height))
            .flex_none()
            .rounded(px(6.))
            .overflow_hidden()
            .bg(rgb(t.meeting_content_background()))
            .flex()
            .items_center()
            .justify_center()
            .child(if let Some(frame) = frame {
                img(frame)
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .into_any_element()
            } else if self.camera_on {
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.))
                    .child(fluent_icon("VideoRegular", "muted", 24.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(t.meeting_secondary_text()))
                            .child(tr(
                                self.locale,
                                "meeting.cameraInitializing",
                                "Iniciando câmera…",
                            )),
                    )
                    .into_any_element()
            } else {
                self.authenticated_user_avatar(68.)
            })
    }

    fn blur_context_menu(&self, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let t = self.theme;
        let standard_selected = self.background_choice == "blur";
        let portrait_selected = self.background_choice == "blur_portrait";
        let option_row = |id: &'static str,
                          choice: &'static str,
                          label: gpui::SharedString,
                          selected: bool,
                          cx: &mut Context<Self>| {
            div()
                .id(id)
                .w_full()
                .h(px(34.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded_sm()
                .cursor_pointer()
                .hover(|style| style.bg(rgb(t.meeting_control_hover())))
                .text_size(px(13.))
                .font_weight(FontWeight::NORMAL)
                .text_color(rgb(t.meeting_primary_text()))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.background_choice = choice.into();
                        this.blur_menu_open = false;
                        this.dispatch(MeetingLiveAction::SetBackground(choice.into()), cx);
                        cx.notify();
                        cx.stop_propagation();
                    }),
                )
                .child(
                    div()
                        .w(px(14.))
                        .flex_none()
                        .child(if selected { "✓" } else { "" }),
                )
                .child(label)
        };
        div()
            .id("meeting-camera-blur-menu")
            .w(px(184.))
            .p(px(4.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(t.meeting_toolbar_divider()))
            .bg(rgb(t.surface))
            .shadow(crate::ui::shared::floating_surface_shadow())
            .child(option_row(
                "meeting-blur-standard",
                "blur",
                tr(self.locale, "meeting.blurStandard", "Desfoque padrão"),
                standard_selected,
                cx,
            ))
            .child(option_row(
                "meeting-blur-portrait",
                "blur_portrait",
                tr(self.locale, "meeting.blurPortrait", "Desfoque retrato"),
                portrait_selected,
                cx,
            ))
    }

    fn camera_settings_sidebar_content(&self, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let is_effects_tab = self.camera_panel_tab == 0;
        let cached_backgrounds = self
            .effects_panel
            .as_ref()
            .map(|panel| {
                panel
                    .read(cx)
                    .backgrounds
                    .iter()
                    .filter(|bg| bg.thumbnail_path.is_some())
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

        let tab_button = |index: u8, label: gpui::SharedString, cx: &mut Context<Self>| {
            let active = self.camera_panel_tab == index;
            div()
                .id(("meeting-camera-sidebar-tab", usize::from(index)))
                .pb(px(6.))
                .border_b_2()
                .border_color(rgb(if active { t.brand_bright } else { t.surface }))
                .text_size(px(13.))
                .font_weight(if active {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .text_color(rgb(if active {
                    t.meeting_primary_text()
                } else {
                    t.meeting_secondary_text()
                }))
                .cursor_pointer()
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.camera_panel_tab = index;
                        cx.notify();
                    }),
                )
                .child(label)
        };

        let tabs = div()
            .flex()
            .items_center()
            .gap(px(16.))
            .border_b_1()
            .border_color(rgb(t.meeting_toolbar_divider()))
            .child(tab_button(
                0,
                tr(self.locale, "meeting.videoEffectsTab", "Efeitos de vídeo"),
                cx,
            ))
            .child(tab_button(
                1,
                tr(self.locale, "meeting.settingsTab", "Configurações"),
                cx,
            ));

        let body = if is_effects_tab {
            let blur_active = matches!(self.background_choice.as_str(), "blur" | "blur_portrait");
            let none_selected =
                self.background_choice.is_empty() || self.background_choice == "none";
            let visible_count = if self.camera_panel_expanded {
                cached_backgrounds.len()
            } else {
                cached_backgrounds.len().min(9)
            };
            let has_more = cached_backgrounds.len() > 9;
            let blur_label = if self.background_choice == "blur_portrait" {
                tr(self.locale, "meeting.blurPortrait", "Desfoque retrato")
            } else {
                tr(self.locale, "meeting.blurStandard", "Desfoque padrão")
            };

            let tile_w = 82.;
            let tile_h = 56.;
            let mut tiles: Vec<gpui::AnyElement> = vec![
                div()
                    .id("meeting-sidebar-bg-none")
                    .w(px(tile_w))
                    .h(px(tile_h))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(3.))
                    .rounded(px(5.))
                    .border_1()
                    .border_color(rgb(if none_selected {
                        t.brand_bright
                    } else {
                        t.meeting_toolbar_divider()
                    }))
                    .bg(rgb(t.surface2))
                    .cursor_pointer()
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.background_choice = "none".into();
                            this.dispatch(MeetingLiveAction::SetBackground("none".into()), cx);
                            cx.notify();
                        }),
                    )
                    .child(fluent_icon(
                        "ProhibitedRegular",
                        if t.is_dark { "light" } else { "dark" },
                        18.,
                    ))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(rgb(t.meeting_primary_text()))
                            .child(tr(self.locale, "meeting.backgroundNone", "Nenhum")),
                    )
                    .into_any_element(),
                div()
                    .id("meeting-sidebar-bg-blur")
                    .w(px(tile_w))
                    .h(px(tile_h))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(3.))
                    .rounded(px(5.))
                    .border_1()
                    .border_color(rgb(if blur_active {
                        t.brand_bright
                    } else {
                        t.meeting_toolbar_divider()
                    }))
                    .bg(rgb(t.surface2))
                    .cursor_pointer()
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            let next = if this.background_choice == "blur" {
                                "blur_portrait"
                            } else {
                                "blur"
                            };
                            this.background_choice = next.into();
                            this.dispatch(MeetingLiveAction::SetBackground(next.into()), cx);
                            cx.notify();
                        }),
                    )
                    .child(fluent_icon(
                        if blur_active {
                            "SparkleFilled"
                        } else {
                            "SparkleRegular"
                        },
                        if blur_active { "brand" } else { "muted" },
                        18.,
                    ))
                    .child(
                        div()
                            .max_w(px(tile_w - 8.))
                            .truncate()
                            .text_size(px(10.5))
                            .text_color(rgb(t.meeting_primary_text()))
                            .child(blur_label),
                    )
                    .into_any_element(),
                div()
                    .id("meeting-sidebar-bg-add")
                    .w(px(tile_w))
                    .h(px(tile_h))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(3.))
                    .rounded(px(5.))
                    .border_1()
                    .border_color(rgb(t.meeting_toolbar_divider()))
                    .bg(rgb(t.surface2))
                    .cursor_pointer()
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.dispatch(MeetingLiveAction::LoadCustomBackground, cx);
                        }),
                    )
                    .child(fluent_icon("AddRegular", "muted", 18.))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(rgb(t.meeting_primary_text()))
                            .child(tr(self.locale, "meeting.addNewBackground", "Adicionar")),
                    )
                    .into_any_element(),
            ];

            for bg in cached_backgrounds.iter().take(visible_count) {
                let bg_id = bg.id.clone();
                let selected = self.background_choice == bg_id;
                let thumb = bg.thumbnail_path.clone();
                tiles.push(
                    div()
                        .id(format!("meeting-sidebar-bg-{bg_id}"))
                        .w(px(tile_w))
                        .h(px(tile_h))
                        .rounded(px(5.))
                        .overflow_hidden()
                        .border_1()
                        .border_color(rgb(if selected {
                            t.brand_bright
                        } else {
                            t.meeting_toolbar_divider()
                        }))
                        .cursor_pointer()
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.background_choice = bg_id.clone();
                                this.dispatch(MeetingLiveAction::SetBackground(bg_id.clone()), cx);
                                cx.notify();
                            }),
                        )
                        .when_some(thumb, |tile, path| {
                            tile.child(img(path).size_full().object_fit(ObjectFit::Cover))
                        })
                        .into_any_element(),
                );
            }

            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(t.meeting_secondary_text()))
                        .child(tr(self.locale, "meeting.backgrounds", "Telas de fundo")),
                )
                .child(div().flex().flex_wrap().gap(px(6.)).children(tiles))
                .when(has_more, |el| {
                    el.child(
                        div()
                            .id("meeting-sidebar-bg-toggle-expand")
                            .h(px(30.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .border_1()
                            .border_color(rgb(t.meeting_toolbar_divider()))
                            .text_size(px(12.))
                            .text_color(rgb(t.meeting_primary_text()))
                            .cursor_pointer()
                            .hover(|style| style.bg(rgb(t.meeting_control_hover())))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.camera_panel_expanded = !this.camera_panel_expanded;
                                    cx.notify();
                                }),
                            )
                            .child(if self.camera_panel_expanded {
                                tr(self.locale, "meeting.showLess", "Mostrar menos")
                            } else {
                                tr(self.locale, "meeting.showAll", "Mostrar tudo")
                            }),
                    )
                })
        } else {
            let devices = self.effective_camera_devices();
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(t.meeting_secondary_text()))
                        .child(tr(self.locale, "meeting.camera", "Câmera")),
                )
                .children(devices.into_iter().map(|(id, name)| {
                    let selected = self.is_camera_selected(&id, &name);
                    self.camera_radio_row(id, name, selected, true, cx)
                }))
                .child(
                    div()
                        .w_full()
                        .h(px(1.))
                        .my(px(4.))
                        .bg(rgb(t.meeting_toolbar_divider())),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(t.meeting_secondary_text()))
                        .child(tr(self.locale, "meeting.appearance", "Aparência")),
                )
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
                .child(
                    div()
                        .w_full()
                        .h(px(1.))
                        .my(px(4.))
                        .bg(rgb(t.meeting_toolbar_divider())),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(t.meeting_secondary_text()))
                        .child(tr(
                            self.locale,
                            "meeting.advancedSettings",
                            "Configurações avançadas",
                        )),
                )
                .child(self.video_adjustment_switch(
                    tr(
                        self.locale,
                        "meeting.autoFraming",
                        "Enquadramento automático",
                    ),
                    "autoFraming",
                    self.auto_framing,
                    cx,
                ))
        };

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .gap(px(12.))
            .child(tabs)
            .child(
                div()
                    .id("meeting-camera-sidebar-scroll")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .child(body),
            )
    }

    fn video_popup(&self, left: f32, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let popup_width = 352.;
        let preview_width = popup_width - 28.;
        let blur_active = matches!(self.background_choice.as_str(), "blur" | "blur_portrait");
        let none_selected = self.background_choice.is_empty() || self.background_choice == "none";
        let cached_thumbs = self
            .effects_panel
            .as_ref()
            .map(|panel| {
                panel
                    .read(cx)
                    .backgrounds
                    .iter()
                    .filter(|bg| bg.thumbnail_path.is_some())
                    .take(2)
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

        let header = div()
            .flex()
            .items_center()
            .px(px(14.))
            .pt(px(10.))
            .pb(px(8.))
            .border_b_1()
            .border_color(rgb(t.meeting_toolbar_divider()))
            .child(
                div()
                    .pb(px(4.))
                    .border_b_2()
                    .border_color(rgb(t.brand_bright))
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(t.meeting_primary_text()))
                    .child(tr(
                        self.locale,
                        "meeting.cameraSettings",
                        "Efeitos e configurações",
                    )),
            );

        let preview = div()
            .w_full()
            .px(px(14.))
            .pt(px(14.))
            .child(self.camera_preview_surface(preview_width));

        let devices = self.effective_camera_devices();
        let camera_list = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .children(devices.into_iter().map(|(id, name)| {
                let selected = self.is_camera_selected(&id, &name);
                self.camera_radio_row(id, name, selected, true, cx)
            }));

        let blur_card_label = if self.background_choice == "blur_portrait" {
            tr(self.locale, "meeting.blurPortrait", "Desfoque retrato")
        } else {
            tr(self.locale, "meeting.blurStandard", "Desfoque padrão")
        };

        let mut bg_cards: Vec<gpui::AnyElement> = vec![
            div()
                .id("meeting-camera-bg-none")
                .flex_1()
                .h(px(56.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(3.))
                .rounded(px(5.))
                .border_1()
                .border_color(rgb(if none_selected {
                    t.brand_bright
                } else {
                    t.meeting_toolbar_divider()
                }))
                .bg(rgb(t.surface2))
                .cursor_pointer()
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.background_choice = "none".into();
                        this.blur_menu_open = false;
                        this.dispatch(MeetingLiveAction::SetBackground("none".into()), cx);
                        cx.notify();
                        cx.stop_propagation();
                    }),
                )
                .child(fluent_icon(
                    "ProhibitedRegular",
                    if t.is_dark { "light" } else { "dark" },
                    18.,
                ))
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(rgb(t.meeting_primary_text()))
                        .child(tr(self.locale, "meeting.backgroundNone", "Nenhum")),
                )
                .into_any_element(),
            div()
                .id("meeting-camera-bg-blur")
                .relative()
                .flex_1()
                .h(px(56.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(3.))
                .rounded(px(5.))
                .border_1()
                .border_color(rgb(if blur_active {
                    t.brand_bright
                } else {
                    t.meeting_toolbar_divider()
                }))
                .bg(rgb(t.surface2))
                .cursor_pointer()
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        let choice = if this.background_choice == "blur_portrait" {
                            "blur_portrait"
                        } else {
                            "blur"
                        };
                        this.background_choice = choice.into();
                        this.dispatch(MeetingLiveAction::SetBackground(choice.into()), cx);
                        cx.notify();
                        cx.stop_propagation();
                    }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(fluent_icon(
                            if blur_active {
                                "SparkleFilled"
                            } else {
                                "SparkleRegular"
                            },
                            if blur_active { "brand" } else { "muted" },
                            16.,
                        ))
                        .child(
                            div()
                                .id("meeting-camera-blur-chevron")
                                .size(px(18.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_sm()
                                .hover(|style| style.bg(rgb(t.meeting_control_hover())))
                                .on_mouse_up(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.blur_menu_open = !this.blur_menu_open;
                                        cx.notify();
                                        cx.stop_propagation();
                                    }),
                                )
                                .child(fluent_icon("ChevronDown16Regular", "muted", 12.)),
                        ),
                )
                .child(
                    div()
                        .max_w(px(72.))
                        .truncate()
                        .text_size(px(10.5))
                        .text_color(rgb(t.meeting_primary_text()))
                        .child(blur_card_label),
                )
                .into_any_element(),
        ];

        for bg in cached_thumbs {
            let bg_id = bg.id.clone();
            let selected = self.background_choice == bg_id;
            let thumb = bg.thumbnail_path.clone();
            bg_cards.push(
                div()
                    .id(format!("meeting-camera-bg-{bg_id}"))
                    .flex_1()
                    .h(px(56.))
                    .rounded(px(5.))
                    .overflow_hidden()
                    .border_1()
                    .border_color(rgb(if selected {
                        t.brand_bright
                    } else {
                        t.meeting_toolbar_divider()
                    }))
                    .cursor_pointer()
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.background_choice = bg_id.clone();
                            this.blur_menu_open = false;
                            this.dispatch(MeetingLiveAction::SetBackground(bg_id.clone()), cx);
                            cx.notify();
                            cx.stop_propagation();
                        }),
                    )
                    .when_some(thumb, |tile, path| {
                        tile.child(img(path).size_full().object_fit(ObjectFit::Cover))
                    })
                    .into_any_element(),
            );
        }

        let more_row = div()
            .id("meeting-camera-more-effects")
            .w_full()
            .h(px(38.))
            .px(px(14.))
            .flex()
            .items_center()
            .gap(px(10.))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(t.meeting_control_hover())))
            .text_size(px(13.))
            .font_weight(FontWeight::NORMAL)
            .text_color(rgb(t.meeting_primary_text()))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.dismiss_overlay_menus();
                    this.open_panel(MeetingPanel::Camera, cx);
                    cx.notify();
                    cx.stop_propagation();
                }),
            )
            .child(fluent_icon("Settings24Regular", "muted", 16.))
            .child(tr(
                self.locale,
                "meeting.moreVideoEffects",
                "Mais efeitos e configurações de vídeo",
            ));

        self.popup_card(left, popup_width)
            .relative()
            .child(preview)
            .child(header)
            .child(self.popup_section_title(tr(self.locale, "meeting.camera", "Câmera")))
            .child(camera_list)
            .child(self.popup_divider())
            .child(self.popup_section_title(tr(
                self.locale,
                "meeting.backgrounds",
                "Telas de fundo",
            )))
            .child(div().flex().gap(px(6.)).px(px(14.)).children(bg_cards))
            .when(self.blur_menu_open, |panel| {
                panel.child(
                    div()
                        .absolute()
                        .top(px(368.))
                        .left(px(88.))
                        .child(self.blur_context_menu(cx)),
                )
            })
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
            .child(more_row)
    }

    fn video_adjustment_switch(
        &self,
        label: impl Into<gpui::SharedString>,
        name: &'static str,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let t = self.theme;
        let label = label.into();
        div()
            .id(format!("meeting-camera-switch-{name}"))
            .w_full()
            .h(px(38.))
            .flex()
            .items_center()
            .justify_between()
            .px(px(14.))
            .text_size(px(13.))
            .font_weight(FontWeight::NORMAL)
            .text_color(rgb(t.meeting_primary_text()))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(t.meeting_control_hover())))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    let enabled = match name {
                        "brightness" => {
                            this.adjust_brightness = !this.adjust_brightness;
                            this.adjust_brightness
                        }
                        "autoFraming" => {
                            this.auto_framing = !this.auto_framing;
                            this.auto_framing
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
                    cx.notify();
                    cx.stop_propagation();
                }),
            )
            .child(label)
            .child(self.camera_switch_control(enabled, false))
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
                            let raised = !this.hand_raised;
                            this.dismiss_overlay_menus();
                            this.dispatch(MeetingLiveAction::SetHand(raised), cx);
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
            .when(self.current_user_is_organizer(), |menu| {
                menu.child(
                    div()
                        .id("meeting-mute-all")
                        .w_full()
                        .h(px(36.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .px(px(14.))
                        .rounded_sm()
                        .text_size(px(13.5))
                        .hover(|style| style.bg(rgb(t.meeting_control_hover())))
                        .cursor_pointer()
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.dismiss_overlay_menus();
                                this.dispatch(MeetingLiveAction::MuteAll, cx);
                            }),
                        )
                        .child(fluent_icon("MicOffRegular", "muted", 17.))
                        .child(tr(self.locale, "meeting.muteAll", "Silenciar todos")),
                )
                .when(
                    self.participants
                        .iter()
                        .any(|participant| participant.hand_rank.is_some()),
                    |menu| {
                        menu.child(
                            div()
                                .id("meeting-lower-all-hands")
                                .w_full()
                                .h(px(36.))
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .px(px(14.))
                                .rounded_sm()
                                .text_size(px(13.5))
                                .hover(|style| style.bg(rgb(t.meeting_control_hover())))
                                .cursor_pointer()
                                .on_mouse_up(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.dismiss_overlay_menus();
                                        this.dispatch(MeetingLiveAction::LowerAllHands, cx);
                                    }),
                                )
                                .child(fluent_icon("HandRightRegular", "brand", 17.))
                                .child(tr(
                                    self.locale,
                                    "meeting.lowerAllHands",
                                    "Abaixar todas as mãos",
                                )),
                        )
                    },
                )
            })
            .child(
                div()
                    .id("meeting-lock-control")
                    .w_full()
                    .h(px(36.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(14.))
                    .rounded_sm()
                    .text_size(px(13.5))
                    .hover(|style| style.bg(rgb(t.meeting_control_hover())))
                    .when(self.current_user_is_organizer(), |row| {
                        row.cursor_pointer().on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                let locked = !this.meeting_locked;
                                this.dismiss_overlay_menus();
                                this.dispatch(MeetingLiveAction::SetMeetingLock(locked), cx);
                            }),
                        )
                    })
                    .child(fluent_icon("LockClosedRegular", "muted", 17.))
                    .child(tr(
                        self.locale,
                        if self.meeting_locked {
                            "meeting.unlockMeeting"
                        } else {
                            "meeting.lockMeeting"
                        },
                        if self.meeting_locked {
                            "Desbloquear a reunião"
                        } else {
                            "Bloquear a reunião"
                        },
                    )),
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
            .min_h(px(36.))
            .flex()
            .items_center()
            .px(px(14.))
            .py(px(6.))
            .rounded_sm()
            .text_size(px(13.5))
            .text_color(rgb(if danger { t.danger } else { t.muted }))
            .child(
                div()
                    .min_w(px(0.))
                    .flex_grow(1.)
                    .line_height(px(17.))
                    .child(label),
            )
    }

    fn meeting_options_popup(&self, left: f32, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let mut panel = self
            .popup_card(left, 440.)
            .max_h(px(720.))
            .p(px(12.))
            .gap(px(4.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(4.))
                    .pb(px(8.))
                    .child(self.popup_section_title(tr(
                        self.locale,
                        "meeting.optionsTitle",
                        "Opções da reunião",
                    )))
                    .child(
                        div()
                            .id("meeting-options-close")
                            .size(px(30.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .hover(|style| style.bg(rgb(t.meeting_control_hover())))
                            .cursor_pointer()
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.dismiss_overlay_menus();
                                    cx.notify();
                                }),
                            )
                            .child(fluent_icon("DismissRegular", "light", 17.)),
                    ),
            );

        if self.meeting_options_loading {
            panel = panel.child(
                div()
                    .px(px(8.))
                    .py(px(16.))
                    .text_size(px(13.))
                    .text_color(rgb(t.meeting_secondary_text()))
                    .child(tr(
                        self.locale,
                        "meeting.optionsLoading",
                        "Carregando as opções atuais da reunião…",
                    )),
            );
        }

        if let Some(options) = self.meeting_options.as_ref() {
            let bypass_choices = [
                ("Everyone", "meeting.choiceEveryone", "Todos"),
                (
                    "EveryoneInSameAndFederatedCompany",
                    "meeting.choiceTrustedOrgs",
                    "Minha organização e organizações confiáveis",
                ),
                (
                    "EveryoneInCompany",
                    "meeting.choiceOrg",
                    "Pessoas da minha organização",
                ),
                (
                    "EveryoneInCompanyExcludingGuests",
                    "meeting.choiceOrgNoGuests",
                    "Pessoas da minha organização, exceto convidados",
                ),
                (
                    "InvitedUsers",
                    "meeting.choiceInvitedOnly",
                    "Pessoas convidadas",
                ),
                (
                    "OrganizerOnly",
                    "meeting.choiceOrganizerOnly",
                    "Somente organizadores",
                ),
            ];
            let presenter_choices = [
                ("Everyone", "meeting.choiceEveryone", "Todos"),
                (
                    "EveryoneInCompany",
                    "meeting.choiceOrg",
                    "Pessoas da minha organização",
                ),
                (
                    "OrganizerOnly",
                    "meeting.choiceOrganizerOnly",
                    "Somente organizadores",
                ),
            ];
            let chat_choices = [
                ("Enabled", "meeting.optionsOn", "Ativado"),
                (
                    "InMeeting",
                    "meeting.optionsInMeeting",
                    "Somente durante a reunião",
                ),
                ("Disabled", "meeting.optionsOff", "Desativado"),
            ];

            let next_bypass = cycle_meeting_option(&options.bypass_lobby, &bypass_choices);
            panel = panel.child(self.meeting_option_row(
                "meeting-option-bypass-lobby",
                tr(
                    self.locale,
                    "meeting.bypassLobby",
                    "Quem pode ignorar o lobby",
                ),
                meeting_option_label(self.locale, &next_bypass, &bypass_choices),
                {
                    let mut next = options.clone();
                    next.bypass_lobby = next_bypass;
                    next
                },
                cx,
            ));

            let next_presenters = cycle_meeting_option(&options.presenters, &presenter_choices);
            panel = panel.child(self.meeting_option_row(
                "meeting-option-presenters",
                tr(self.locale, "meeting.whoCanPresent", "Quem pode apresentar"),
                meeting_option_label(self.locale, &next_presenters, &presenter_choices),
                {
                    let mut next = options.clone();
                    next.presenters = next_presenters;
                    next
                },
                cx,
            ));

            let mut next = options.clone();
            next.attendee_mic = !next.attendee_mic;
            panel = panel.child(self.meeting_option_row(
                "meeting-option-attendee-mic",
                tr(
                    self.locale,
                    "meeting.attendeeMic",
                    "Permitir microfone dos participantes",
                ),
                tr(
                    self.locale,
                    if next.attendee_mic {
                        "meeting.optionsOn"
                    } else {
                        "meeting.optionsOff"
                    },
                    if next.attendee_mic {
                        "Ativado"
                    } else {
                        "Desativado"
                    },
                ),
                next,
                cx,
            ));

            let mut next = options.clone();
            next.attendee_camera = !next.attendee_camera;
            panel = panel.child(self.meeting_option_row(
                "meeting-option-attendee-camera",
                tr(
                    self.locale,
                    "meeting.attendeeCamera",
                    "Permitir câmera dos participantes",
                ),
                tr(
                    self.locale,
                    if next.attendee_camera {
                        "meeting.optionsOn"
                    } else {
                        "meeting.optionsOff"
                    },
                    if next.attendee_camera {
                        "Ativado"
                    } else {
                        "Desativado"
                    },
                ),
                next,
                cx,
            ));

            let next_chat = cycle_meeting_option(&options.meeting_chat, &chat_choices);
            panel = panel.child(self.meeting_option_row(
                "meeting-option-chat",
                tr(self.locale, "meeting.meetingChat", "Chat da reunião"),
                meeting_option_label(self.locale, &next_chat, &chat_choices),
                {
                    let mut next = options.clone();
                    next.meeting_chat = next_chat;
                    next
                },
                cx,
            ));

            let mut next = options.clone();
            next.reactions = !next.reactions;
            panel = panel.child(self.meeting_option_row(
                "meeting-option-reactions",
                tr(self.locale, "meeting.reactions", "Permitir reações"),
                tr(
                    self.locale,
                    if next.reactions {
                        "meeting.optionsOn"
                    } else {
                        "meeting.optionsOff"
                    },
                    if next.reactions {
                        "Ativado"
                    } else {
                        "Desativado"
                    },
                ),
                next,
                cx,
            ));

            let mut next = options.clone();
            next.record_automatically = !next.record_automatically;
            panel = panel.child(self.meeting_option_row(
                "meeting-option-auto-record",
                tr(
                    self.locale,
                    "meeting.autoRecord",
                    "Gravar e transcrever automaticamente",
                ),
                tr(
                    self.locale,
                    if next.record_automatically {
                        "meeting.optionsOn"
                    } else {
                        "meeting.optionsOff"
                    },
                    if next.record_automatically {
                        "Ativado"
                    } else {
                        "Desativado"
                    },
                ),
                next,
                cx,
            ));
        }

        if self.meeting_options_saving {
            panel = panel.child(
                div()
                    .px(px(8.))
                    .py(px(7.))
                    .text_size(px(12.))
                    .text_color(rgb(t.meeting_secondary_text()))
                    .child(tr(
                        self.locale,
                        "meeting.optionsSaving",
                        "Salvando alteração…",
                    )),
            );
        }
        if let Some(error) = self.meeting_options_error.as_deref() {
            panel = panel.child(
                div()
                    .px(px(8.))
                    .py(px(8.))
                    .rounded_sm()
                    .bg(rgb(t.meeting_control_hover()))
                    .text_size(px(12.))
                    .text_color(rgb(t.danger))
                    .child(error.to_owned()),
            );
        }
        panel
    }

    fn meeting_option_row(
        &self,
        id: &'static str,
        label: impl Into<gpui::SharedString>,
        value: impl Into<gpui::SharedString>,
        next: crate::domain::meeting::MeetingOptions,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.theme;
        let label = label.into();
        let value = value.into();
        div()
            .id(id)
            .w_full()
            .min_h(px(42.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .px(px(10.))
            .py(px(5.))
            .rounded_sm()
            .text_size(px(12.5))
            .when(!self.meeting_options_saving, |row| {
                row.hover(|style| style.bg(rgb(t.meeting_control_hover())))
                    .cursor_pointer()
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.save_meeting_options(next.clone(), cx);
                        }),
                    )
            })
            .child(div().flex_grow(1.).child(label))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .text_color(rgb(t.meeting_secondary_text()))
                    .child(value)
                    .child(fluent_icon("ChevronRightRegular", "light", 15.)),
            )
    }

    fn activate_media_menu_action(&mut self, action: MeetingLiveAction, cx: &mut Context<Self>) {
        match &action {
            MeetingLiveAction::SetCaptions(enabled) => {
                self.media_status.captions_starting = *enabled;
                if !enabled {
                    self.media_status.captions_enabled = false;
                    self.caption_overlay = None;
                }
                self.dismiss_overlay_menus();
            }
            MeetingLiveAction::SetCaptionLanguage(language) => {
                self.caption_language = language.clone();
                self.dismiss_overlay_menus();
            }
            MeetingLiveAction::SetCaptionSize(size) => {
                self.caption_size = *size;
                self.dismiss_overlay_menus();
            }
            MeetingLiveAction::SetCaptionPosition(position) => {
                self.caption_position = *position;
                self.dismiss_overlay_menus();
            }
            MeetingLiveAction::OpenCaptionSettings => {
                self.show_popup(MeetingPopup::CaptionSettings);
            }
            MeetingLiveAction::ShowTranscript
            | MeetingLiveAction::OpenPanel(MeetingPanel::Captions) => {
                self.active_panel = MeetingPanel::Captions;
                self.caption_scroll.scroll_to_bottom();
                self.dismiss_overlay_menus();
            }
            MeetingLiveAction::OpenPanel(panel) => {
                self.active_panel = *panel;
                self.dismiss_overlay_menus();
            }
            MeetingLiveAction::SetRecording(_) => {
                self.dismiss_overlay_menus();
            }
            _ => {}
        }
        self.dispatch(action, cx);
    }

    fn meeting_media_action_row(
        &self,
        id: &'static str,
        icon: &'static str,
        label: impl Into<gpui::SharedString>,
        action: MeetingLiveAction,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let t = self.theme;
        let label = label.into();
        div()
            .id(id)
            .w_full()
            .min_h(px(40.))
            .flex()
            .items_center()
            .gap(px(11.))
            .px(px(12.))
            .py(px(5.))
            .rounded_sm()
            .hover(|style| style.bg(rgb(t.meeting_control_hover())))
            .cursor_pointer()
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.activate_media_menu_action(action.clone(), cx);
                }),
            )
            .text_size(px(12.5))
            .text_color(rgb(t.meeting_primary_text()))
            .child(fluent_icon(
                icon,
                if t.is_dark { "light" } else { "dark" },
                17.,
            ))
            .child(label)
    }

    fn caption_choice_row(
        &self,
        id: &'static str,
        label: impl Into<gpui::SharedString>,
        selected: bool,
        action: MeetingLiveAction,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let t = self.theme;
        div()
            .id(id)
            .w_full()
            .min_h(px(34.))
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(12.))
            .rounded_sm()
            .hover(|style| style.bg(rgb(t.meeting_control_hover())))
            .cursor_pointer()
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.activate_media_menu_action(action.clone(), cx);
                }),
            )
            .text_size(px(12.5))
            .text_color(rgb(t.meeting_primary_text()))
            .child(div().flex_grow(1.).child(label.into()))
            .child(
                div()
                    .size(px(16.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(if selected { t.brand_bright } else { t.muted2 }))
                    .when(selected, |radio| {
                        radio.child(div().size(px(8.)).rounded_full().bg(rgb(t.brand_bright)))
                    }),
            )
    }

    fn caption_settings_popup(&self, left: f32, cx: &mut Context<Self>) -> gpui::Div {
        let locale = self.locale;
        let languages = [
            ("en-US", "English (United States)"),
            ("en-GB", "English (United Kingdom)"),
            ("pt-BR", "Português (Brasil)"),
            ("es-ES", "Español"),
            ("fr-FR", "Français"),
            ("de-DE", "Deutsch"),
            ("it-IT", "Italiano"),
            ("nl-NL", "Nederlands"),
            ("ja-JP", "日本語"),
            ("zh-CN", "中文（简体）"),
            ("sv-SE", "Svenska"),
            ("pl-PL", "Polski"),
        ];
        let language_rows = languages
            .into_iter()
            .map(|(code, label)| {
                let action = MeetingLiveAction::SetCaptionLanguage(code.to_owned());
                self.caption_choice_row(
                    match code {
                        "en-US" => "caption-language-en-us",
                        "en-GB" => "caption-language-en-gb",
                        "pt-BR" => "caption-language-pt-br",
                        "es-ES" => "caption-language-es-es",
                        "fr-FR" => "caption-language-fr-fr",
                        "de-DE" => "caption-language-de-de",
                        "it-IT" => "caption-language-it-it",
                        "nl-NL" => "caption-language-nl-nl",
                        "ja-JP" => "caption-language-ja-jp",
                        "zh-CN" => "caption-language-zh-cn",
                        "sv-SE" => "caption-language-sv-se",
                        _ => "caption-language-pl-pl",
                    },
                    label,
                    self.caption_language == code,
                    action,
                    cx,
                )
            })
            .collect::<Vec<_>>();
        let size_rows = [
            (
                CaptionSize::Small,
                "caption-size-small",
                tr(locale, "meeting.captionSizeSmall", "Pequeno"),
            ),
            (
                CaptionSize::Medium,
                "caption-size-medium",
                tr(locale, "meeting.captionSizeMedium", "Médio"),
            ),
            (
                CaptionSize::Large,
                "caption-size-large",
                tr(locale, "meeting.captionSizeLarge", "Grande"),
            ),
        ]
        .into_iter()
        .map(|(size, id, label)| {
            self.caption_choice_row(
                id,
                label,
                self.caption_size == size,
                MeetingLiveAction::SetCaptionSize(size),
                cx,
            )
        })
        .collect::<Vec<_>>();
        let position_rows = [
            (
                CaptionPosition::Top,
                "caption-position-top",
                tr(locale, "meeting.captionPositionTop", "Topo"),
            ),
            (
                CaptionPosition::Bottom,
                "caption-position-bottom",
                tr(locale, "meeting.captionPositionBottom", "Base"),
            ),
        ]
        .into_iter()
        .map(|(position, id, label)| {
            self.caption_choice_row(
                id,
                label,
                self.caption_position == position,
                MeetingLiveAction::SetCaptionPosition(position),
                cx,
            )
        })
        .collect::<Vec<_>>();
        self.popup_card(left, 340.)
            .max_h(px(620.))
            .p(px(8.))
            .child(self.popup_section_title(tr(
                locale,
                "meeting.captionSettings",
                "Configurações de legendas",
            )))
            .child(
                div()
                    .id("meeting-caption-settings-scroll")
                    .max_h(px(520.))
                    .overflow_y_scroll()
                    .child(self.popup_section_title(tr(
                        locale,
                        "meeting.captionLanguage",
                        "Idioma falado",
                    )))
                    .children(language_rows)
                    .child(self.popup_divider())
                    .child(self.popup_section_title(tr(
                        locale,
                        "meeting.captionSize",
                        "Tamanho do texto",
                    )))
                    .children(size_rows)
                    .child(self.popup_divider())
                    .child(self.popup_section_title(tr(
                        locale,
                        "meeting.captionPosition",
                        "Posição da legenda",
                    )))
                    .children(position_rows),
            )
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
        let mut root = div().absolute().inset_0().child(
            self.popup_card(main_left, 320.)
                .top(px(if titlebar_menu {
                    titlebar_height + 8.
                } else {
                    8.
                }))
                .p(px(8.))
                .id("meeting-more-menu-scroll")
                .max_h(px(680.))
                .overflow_y_scroll()
                .child(self.popup_section_title(tr(
                    self.locale,
                    "meeting.recordTranscribe",
                    "Gravar e transcrever",
                )))
                .when(self.current_user_is_organizer(), |menu| {
                    menu.when(
                        !(self.media_status.recording
                            || self.media_status.transcribing
                            || self.media_status.recording_pending
                            || self.media_status.transcription_pending),
                        |menu| {
                            menu.child(self.meeting_media_action_row(
                        "meeting-start-video-recording",
                        "RecordRegular",
                        tr(self.locale, "meeting.startRecording", "Iniciar gravação"),
                        MeetingLiveAction::SetRecording(
                            crate::domain::meeting::MeetingRecordingCommand::Start(
                                crate::domain::meeting::RecordingKind::Video,
                            ),
                        ),
                        cx,
                    ))
                    .child(self.meeting_media_action_row(
                        "meeting-start-audio-recording",
                        "RecordRegular",
                        tr(self.locale, "meeting.recordAudioOnly", "Gravar somente áudio"),
                        MeetingLiveAction::SetRecording(
                            crate::domain::meeting::MeetingRecordingCommand::Start(
                                crate::domain::meeting::RecordingKind::AudioOnly,
                            ),
                        ),
                        cx,
                    ))
                    .child(self.meeting_media_action_row(
                        "meeting-start-transcription",
                        "DocumentTextRegular",
                        tr(
                            self.locale,
                            "meeting.transcriptionOnly",
                            "Iniciar apenas transcrição",
                        ),
                        MeetingLiveAction::SetRecording(
                            crate::domain::meeting::MeetingRecordingCommand::Start(
                                crate::domain::meeting::RecordingKind::TranscriptOnly,
                            ),
                        ),
                        cx,
                    ))
                        },
                    )
                    .when(
                        self.media_status.recording
                            || self.media_status.transcribing,
                        |menu| {
                            menu.child(self.popup_divider())
                                .child(self.popup_section_title(tr(
                                    self.locale,
                                    "meeting.stopOptions",
                                    "Parar",
                                )))
                                .when(self.media_status.recording, |menu| {
                                    menu.child(self.meeting_media_action_row(
                                        "meeting-stop-recording",
                                        "RecordStopRegular",
                                        tr(
                                            self.locale,
                                            "meeting.stopRecording",
                                            "Parar gravação",
                                        ),
                                        MeetingLiveAction::SetRecording(
                                            crate::domain::meeting::MeetingRecordingCommand::Stop(
                                                crate::domain::meeting::RecordingStopScope::RecordingOnly,
                                            ),
                                        ),
                                        cx,
                                    ))
                                })
                                .when(self.media_status.transcribing, |menu| {
                                    menu.child(self.meeting_media_action_row(
                                        "meeting-stop-transcription",
                                        "DocumentTextRegular",
                                        tr(
                                            self.locale,
                                            "meeting.stopTranscription",
                                            "Parar transcrição",
                                        ),
                                        MeetingLiveAction::SetRecording(
                                            crate::domain::meeting::MeetingRecordingCommand::Stop(
                                                crate::domain::meeting::RecordingStopScope::TranscriptionOnly,
                                            ),
                                        ),
                                        cx,
                                    ))
                                })
                                .child(self.meeting_media_action_row(
                                    "meeting-stop-recording-and-transcription",
                                    "StopRegular",
                                    tr(
                                        self.locale,
                                        "meeting.stopBoth",
                                        "Parar gravação e transcrição",
                                    ),
                                    MeetingLiveAction::SetRecording(
                                        crate::domain::meeting::MeetingRecordingCommand::Stop(
                                            crate::domain::meeting::RecordingStopScope::Both,
                                        ),
                                    ),
                                    cx,
                                ))
                        },
                    )
                    .when_some(self.media_status.recording_error.clone(), |menu, error| {
                        menu.child(
                            div()
                                .px(px(12.))
                                .py(px(6.))
                                .text_size(px(11.))
                                .text_color(rgb(t.danger))
                                .child(localize_backend_text(self.locale, &error)),
                        )
                    })
                })
                .child(self.popup_divider())
                .child(self.popup_section_title(tr(
                    self.locale,
                    "meeting.captions",
                    "Legendas ao vivo",
                )))
                .child(self.meeting_media_action_row(
                    "meeting-toggle-live-captions",
                    "ClosedCaptionRegular",
                    if self.media_status.captions_enabled || self.media_status.captions_starting {
                        tr(self.locale, "meeting.stopCaptions", "Desativar legendas ao vivo")
                    } else {
                        tr(self.locale, "meeting.startCaptions", "Iniciar legendas ao vivo")
                    },
                    MeetingLiveAction::SetCaptions(
                        !(self.media_status.captions_enabled || self.media_status.captions_starting),
                    ),
                    cx,
                ))
                .child(self.meeting_media_action_row(
                    "meeting-caption-settings",
                    "Settings24Regular",
                    tr(
                        self.locale,
                        "meeting.captionSettings",
                        "Configurações de legendas",
                    ),
                    MeetingLiveAction::OpenCaptionSettings,
                    cx,
                ))
                .child(self.meeting_media_action_row(
                    "meeting-show-transcript",
                    "DocumentTextRegular",
                    tr(self.locale, "meeting.showTranscript", "Mostrar transcrição"),
                    MeetingLiveAction::ShowTranscript,
                    cx,
                ))
                .when(self.current_user_is_organizer(), |menu| {
                    menu.child(self.popup_divider())
                    .child(div()
                            .id("meeting-options-entry")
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
                                    this.open_meeting_options(cx);
                                }),
                            )
                            .text_size(px(13.5))
                            .child(fluent_icon(
                                "Settings24Regular",
                                if t.is_dark { "light" } else { "dark" },
                                18.,
                            ))
                            .child(tr(
                                self.locale,
                                "meeting.optionsTitle",
                                "Opções da reunião",
                            )))
                })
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
                            this.video_priority_snapshot.clear();
                            if this.show_videos_first {
                                this.video_priority_snapshot.extend(
                                    this.participants
                                        .iter()
                                        .filter(|participant| {
                                            participant.camera == ParticipantCameraState::Enabled
                                        })
                                        .map(|participant| participant.id.clone()),
                                );
                            }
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

    fn leave_popup(&self, left: f32, width: f32, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        self.popup_card(left, width)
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
            .child(if self.current_user_is_organizer() {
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
                            this.dispatch(MeetingLiveAction::EndForAll, cx);
                        }),
                    )
                    .text_size(px(13.5))
                    .child(tr(self.locale, "meeting.endMeeting", "Encerrar para todos"))
                    .into_any_element()
            } else {
                self.disabled_menu_row(
                    tr(self.locale, "meeting.endMeeting", "Encerrar para todos"),
                    false,
                )
                .into_any_element()
            })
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

fn cycle_meeting_option(current: &str, choices: &[(&str, &str, &str)]) -> String {
    let current_index = choices
        .iter()
        .position(|(value, _, _)| *value == current)
        .unwrap_or(choices.len().saturating_sub(1));
    choices[(current_index + 1) % choices.len()].0.to_owned()
}

fn meeting_option_label(
    locale: Locale,
    value: &str,
    choices: &[(&str, &str, &str)],
) -> gpui::SharedString {
    let Some((_, key, fallback)) = choices.iter().find(|(choice, _, _)| *choice == value) else {
        return value.to_owned().into();
    };
    tr(locale, key, fallback)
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
