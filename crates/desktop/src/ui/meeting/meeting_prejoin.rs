use crate::ui::{
    assets::{fluent_icon, image as app_image},
    chat::avatar_image_source,
    i18n::{Locale, localize_backend_text, tr, tr_args},
    shared::StyledToolTip,
    theme::{Theme, ThemeVariant},
    windowing::{
        MEETING_TITLEBAR_CONTENT_GAP_PHYSICAL, MEETING_TITLEBAR_CONTENT_LEFT_INSET_MACOS_POINTS,
        MEETING_TITLEBAR_HEIGHT_POINTS, MEETING_TITLEBAR_MORE_BUTTON_SIZE_PHYSICAL,
        MEETING_TITLEBAR_MORE_ICON_SIZE_PHYSICAL, MEETING_TITLEBAR_PROFILE_SIZE_PHYSICAL,
        client_window_controls, uses_client_titlebar,
    },
};
use gpui::{
    Anchor, Animation, AnimationExt, AnyElement, Bounds, Context, CursorStyle, Entity, FocusHandle,
    Focusable, FontWeight, ImageSource, InteractiveElement, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, Pixels, Point, Render, RenderImage,
    SharedString, Window, anchored, deferred, div, img, point, prelude::*, px, rgb,
};
use std::{cell::RefCell, rc::Rc, sync::Arc, time::Duration};

const CAMERA_TOOLBAR_HEIGHT: f32 = 42.;
const CAMERA_SELECTOR_HEIGHT: f32 = 32.;
const CAMERA_SELECTOR_ICON_SIZE: f32 = 18.;
const DEVICE_CHEVRON_SIZE: f32 = 12.;
const CAMERA_SELECTOR_GAP: f32 = 6.;
const DEVICE_SWITCH_WIDTH: f32 = 32.;
const DEVICE_SWITCH_HEIGHT: f32 = 18.;
const DEVICE_SWITCH_THUMB_SIZE: f32 = 12.;
const DEVICE_SWITCH_THUMB_INSET: f32 = 2.;
const DEVICE_MENU_MIN_WIDTH: f32 = 200.;
const DEVICE_MENU_MAX_WIDTH: f32 = 340.;
const DEVICE_MENU_ITEM_HEIGHT: f32 = 32.;
const DEVICE_MENU_PADDING: f32 = 4.;
const DEVICE_MENU_TRIGGER_GAP: f32 = 4.;
const DEVICE_MENU_RADIUS: f32 = 6.;
const DEVICE_MENU_CHECKMARK_SIZE: f32 = 14.;

pub(super) fn render_connecting_screen(
    theme: Theme,
    locale: Locale,
    user_name: &str,
    user_image: Option<ImageSource>,
) -> AnyElement {
    let initials = user_initials(user_name);
    let avatar = div()
        .id("meeting-connecting-avatar")
        .relative()
        .size(px(104.))
        .rounded_full()
        .overflow_hidden()
        .bg(rgb(theme.color_rgb("topProfileBackground")))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(30.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme.text))
        .child(initials)
        .when_some(user_image, |element, source| {
            element.child(
                img(source)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .rounded_full()
                    .object_fit(ObjectFit::Cover)
                    .with_fallback(|| div().size_0().into_any_element()),
            )
        });

    let animated_avatar = avatar.with_animation(
        "meeting-connecting-avatar-pulse",
        Animation::new(Duration::from_millis(1400))
            .repeat()
            .with_max_fps(24.),
        |avatar, progress| {
            let wave = if progress <= 0.5 {
                progress * 2.
            } else {
                (1. - progress) * 2.
            };
            let pulse = wave * wave * (3. - 2. * wave);
            avatar.size(px(104. + pulse * 10.))
        },
    );

    let connecting_dot = |id: &'static str, phase_offset: f32| {
        div()
            .size(px(6.))
            .rounded_full()
            .bg(rgb(theme.brand))
            .with_animation(
                id,
                Animation::new(Duration::from_millis(900))
                    .repeat_synced()
                    .with_max_fps(24.),
                move |dot, progress| {
                    let phase = (progress + phase_offset) % 1.;
                    let pulse = if phase < 0.25 {
                        phase / 0.25
                    } else if phase < 0.5 {
                        (0.5 - phase) / 0.25
                    } else {
                        0.
                    };
                    dot.size(px(6. + pulse * 2.)).opacity(0.28 + pulse * 0.72)
                },
            )
            .into_any_element()
    };

    div()
        .id("meeting-connecting-screen")
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(18.))
        .bg(rgb(theme.color_rgb("meetingPrejoinWindowBackground")))
        .child(
            div()
                .relative()
                .size(px(124.))
                .flex()
                .items_center()
                .justify_center()
                .child(animated_avatar),
        )
        .child(
            div()
                .text_size(px(16.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme.text))
                .child(tr(locale, "meeting.connecting", "Conectando…")),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .h(px(10.))
                .child(connecting_dot("meeting-connecting-dot-1", 0.))
                .child(connecting_dot("meeting-connecting-dot-2", 0.333))
                .child(connecting_dot("meeting-connecting-dot-3", 0.666)),
        )
        .into_any_element()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AudioMode {
    Computer,
    None,
    Phone,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CameraPreviewState {
    Off,
    Requesting,
    Ready,
    Error,
}

#[derive(Clone, PartialEq, Eq)]
pub struct MediaDevice {
    pub id: String,
    pub description: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MediaDeviceMenu {
    Camera,
    Microphone,
    Speaker,
}

impl MediaDeviceMenu {
    fn index(self) -> usize {
        match self {
            Self::Camera => 0,
            Self::Microphone => 1,
            Self::Speaker => 2,
        }
    }

    fn selector_id(self) -> &'static str {
        match self {
            Self::Camera => "prejoin-camera-selector",
            Self::Microphone => "prejoin-microphone-selector",
            Self::Speaker => "prejoin-speaker-selector",
        }
    }

    fn empty_label(self, locale: Locale) -> SharedString {
        match self {
            Self::Camera => tr(locale, "meeting.noCamera", "Nenhuma câmera detectada"),
            Self::Microphone => tr(locale, "meeting.noMicrophone", "Nenhum microfone detectado"),
            Self::Speaker => tr(locale, "meeting.noSpeaker", "Saída de áudio indisponível"),
        }
    }

    fn tooltip_label(self, locale: Locale) -> SharedString {
        match self {
            Self::Camera => tr(locale, "meeting.selectCamera", "Selecionar câmera"),
            Self::Microphone => tr(locale, "meeting.microphoneLabel", "Microfone"),
            Self::Speaker => tr(locale, "meeting.speakerLabel", "Alto-falante"),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum MeetingPrejoinAction {
    Join {
        camera_enabled: bool,
        microphone_enabled: bool,
        audio_mode: AudioMode,
    },
    RetryCreate,
    Cancel,
    ToggleCamera(bool),
    ToggleMicrophone(bool),
    SelectAudioMode(AudioMode),
    SelectCamera(String),
    SelectMicrophone(String),
    SelectSpeaker(String),
    RefreshDevices,
    RetryCamera,
    TestAudio(bool),
    OpenEffects,
    SelectBackground(String),
    LoadCustomBackground,
    SetCameraAdjustment {
        name: String,
        enabled: bool,
    },
    SetSoftFocusStrength(u8),
    SetWindowTopmost(bool),
}

pub struct MeetingPrejoin {
    pub theme: Theme,
    pub locale: Locale,
    pub meeting_title: String,
    pub join_url: String,
    pub calendar_event_id: String,
    pub meeting_participants: Vec<String>,
    pub meeting_participant_count: Option<u32>,
    pub meeting_participants_loading: bool,
    pub meeting_participants_issue: String,
    pub meeting_participants_open: bool,
    meeting_participants_trigger_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    meeting_participants_popover_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    pub mute_notice_count: Option<u32>,
    /// Instant meetings are created remotely only after the user presses Join.
    pub create_on_join: bool,
    pub authenticated_user_name: String,
    authenticated_user_photo: String,
    authenticated_user_image: Option<ImageSource>,
    is_connecting: bool,
    pub preparing_meeting: bool,
    pub join_issue: String,
    pub camera_on: bool,
    camera_toggle_generation: u64,
    pub camera_state: CameraPreviewState,
    pub camera_issue: String,
    /// Latest camera frame converted by the media presentation adapter to a GPUI image.
    /// Capture and format conversion stay outside this view.
    pub camera_preview_image: Option<Arc<RenderImage>>,
    pub microphone_on: bool,
    microphone_toggle_generation: u64,
    pub audio_mode: AudioMode,
    pub background_choice: String,
    pub audio_test_active: bool,
    pub camera_devices: Vec<MediaDevice>,
    pub microphone_devices: Vec<MediaDevice>,
    pub speaker_devices: Vec<MediaDevice>,
    pub selected_camera: usize,
    pub selected_microphone: usize,
    pub selected_speaker: usize,
    open_device_menu: Option<MediaDeviceMenu>,
    highlighted_device_index: Option<usize>,
    devices_discovered: bool,
    /// Window-coordinate bounds of each device selector trigger button,
    /// captured during prepaint so popovers anchor directly to their trigger.
    device_trigger_bounds: Rc<RefCell<[Option<Bounds<Pixels>>; 3]>>,
    device_popover_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    effects_trigger_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    focus_handle: Option<FocusHandle>,
    window_activation_subscription: Option<gpui::Subscription>,
    window_was_active: bool,
    more_actions_open: bool,
    window_always_on_top: bool,
    drag_press_position: Option<Point<Pixels>>,
    titlebar_drag_started: bool,
    mac_titlebar_double_click_action: String,
    pub visible: bool,
    pub last_action: Option<MeetingPrejoinAction>,
    action_handler: Option<Rc<dyn Fn(MeetingPrejoinAction)>>,
    effects_panel: Option<Entity<super::MeetingEffectsPanel>>,
}

impl Default for MeetingPrejoin {
    fn default() -> Self {
        Self {
            theme: Theme::dark(),
            locale: Locale::PtBr,
            meeting_title: tr(Locale::PtBr, "meeting.instantTitle", "Reunião instantânea")
                .to_string(),
            join_url: String::new(),
            calendar_event_id: String::new(),
            meeting_participants: Vec::new(),
            meeting_participant_count: None,
            meeting_participants_loading: false,
            meeting_participants_issue: String::new(),
            meeting_participants_open: false,
            meeting_participants_trigger_bounds: Rc::new(RefCell::new(None)),
            meeting_participants_popover_bounds: Rc::new(RefCell::new(None)),
            mute_notice_count: None,
            create_on_join: false,
            authenticated_user_name: String::new(),
            authenticated_user_photo: String::new(),
            authenticated_user_image: None,
            is_connecting: false,
            preparing_meeting: false,
            join_issue: String::new(),
            camera_on: false,
            camera_toggle_generation: 0,
            camera_state: CameraPreviewState::Off,
            camera_issue: String::new(),
            camera_preview_image: None,
            microphone_on: false,
            microphone_toggle_generation: 0,
            audio_mode: AudioMode::Computer,
            background_choice: "none".into(),
            audio_test_active: false,
            camera_devices: vec![MediaDevice {
                id: "default-camera".into(),
                description: tr(Locale::PtBr, "meeting.defaultCamera", "Câmera padrão").to_string(),
            }],
            microphone_devices: vec![MediaDevice {
                id: "default-microphone".into(),
                description: tr(
                    Locale::PtBr,
                    "meeting.defaultMicrophone",
                    "Microfone padrão",
                )
                .to_string(),
            }],
            speaker_devices: vec![MediaDevice {
                id: "default-speaker".into(),
                description: tr(
                    Locale::PtBr,
                    "meeting.defaultSpeaker",
                    "Alto-falante padrão",
                )
                .to_string(),
            }],
            selected_camera: 0,
            selected_microphone: 0,
            selected_speaker: 0,
            open_device_menu: None,
            highlighted_device_index: None,
            devices_discovered: false,
            device_trigger_bounds: Rc::new(RefCell::new([None; 3])),
            device_popover_bounds: Rc::new(RefCell::new(None)),
            effects_trigger_bounds: Rc::new(RefCell::new(None)),
            focus_handle: None,
            window_activation_subscription: None,
            window_was_active: false,
            more_actions_open: false,
            window_always_on_top: false,
            drag_press_position: None,
            titlebar_drag_started: false,
            mac_titlebar_double_click_action: "maximize".to_owned(),
            visible: true,
            last_action: None,
            action_handler: None,
            effects_panel: None,
        }
    }
}

impl MeetingPrejoin {
    pub(super) fn show_connecting(&mut self, cx: &mut Context<Self>) {
        self.is_connecting = true;
        self.preparing_meeting = false;
        self.camera_preview_image = None;
        self.open_device_menu = None;
        self.more_actions_open = false;
        self.audio_test_active = false;
        self.join_issue.clear();
        cx.notify();
    }

    pub fn reset_connecting(&mut self, cx: &mut Context<Self>) {
        self.is_connecting = false;
        self.preparing_meeting = false;
        cx.notify();
    }

    pub fn new(theme: Theme, locale: Locale) -> Self {
        let mut view = Self {
            theme,
            locale,
            ..Self::default()
        };
        view.refresh_localized_defaults();
        view
    }

    pub(crate) fn set_locale(&mut self, locale: Locale) {
        let previous = self.locale;
        if self.meeting_title
            == tr(previous, "meeting.instantTitle", "Reunião instantânea").as_ref()
        {
            self.meeting_title =
                tr(locale, "meeting.instantTitle", "Reunião instantânea").to_string();
        }
        self.locale = locale;
        self.refresh_localized_default_devices();
    }

    fn refresh_localized_defaults(&mut self) {
        self.meeting_title =
            tr(self.locale, "meeting.instantTitle", "Reunião instantânea").to_string();
        self.refresh_localized_default_devices();
    }

    fn refresh_localized_default_devices(&mut self) {
        for device in &mut self.camera_devices {
            if device.id == "default-camera" {
                device.description =
                    tr(self.locale, "meeting.defaultCamera", "Câmera padrão").to_string();
            }
        }
        for device in &mut self.microphone_devices {
            if device.id == "default-microphone" {
                device.description =
                    tr(self.locale, "meeting.defaultMicrophone", "Microfone padrão").to_string();
            }
        }
        for device in &mut self.speaker_devices {
            if device.id == "default-speaker" {
                device.description =
                    tr(self.locale, "meeting.defaultSpeaker", "Alto-falante padrão").to_string();
            }
        }
    }
    pub fn with_action_handler(
        theme: Theme,
        locale: Locale,
        handler: impl Fn(MeetingPrejoinAction) + 'static,
    ) -> Self {
        let mut view = Self::new(theme, locale);
        view.action_handler = Some(Rc::new(handler));
        view
    }
    pub fn set_action_handler(&mut self, handler: impl Fn(MeetingPrejoinAction) + 'static) {
        self.action_handler = Some(Rc::new(handler));
    }
    pub fn set_authenticated_user(&mut self, name: String, photo: &str, cx: &mut Context<Self>) {
        let changed =
            self.authenticated_user_name != name || self.authenticated_user_photo != photo;
        if !changed {
            return;
        }
        self.authenticated_user_image = avatar_image_source(photo);
        self.authenticated_user_name = name;
        self.authenticated_user_photo = photo.to_owned();
        cx.notify();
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
    pub fn set_devices(
        &mut self,
        cameras: Vec<MediaDevice>,
        microphones: Vec<MediaDevice>,
        speakers: Vec<MediaDevice>,
    ) {
        let _ = self.apply_discovered_devices(cameras, microphones, speakers);
    }

    pub fn sync_devices(
        &mut self,
        cameras: Vec<MediaDevice>,
        microphones: Vec<MediaDevice>,
        speakers: Vec<MediaDevice>,
        cx: &mut Context<Self>,
    ) {
        if let Some(action) = self.apply_discovered_devices(cameras, microphones, speakers) {
            self.dispatch(action, cx);
        } else {
            cx.notify();
        }
    }

    pub fn select_preferred_devices(
        &mut self,
        camera_id: Option<&str>,
        microphone_id: Option<&str>,
        speaker_id: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if let Some(index) = camera_id.and_then(|id| {
            self.camera_devices
                .iter()
                .position(|device| device.id == id)
        }) {
            self.selected_camera = index;
        }
        if let Some(index) = microphone_id.and_then(|id| {
            self.microphone_devices
                .iter()
                .position(|device| device.id == id)
        }) {
            self.selected_microphone = index;
        }
        if let Some(index) = speaker_id.and_then(|id| {
            self.speaker_devices
                .iter()
                .position(|device| device.id == id)
        }) {
            self.selected_speaker = index;
        }
        cx.notify();
    }

    fn apply_discovered_devices(
        &mut self,
        cameras: Vec<MediaDevice>,
        microphones: Vec<MediaDevice>,
        speakers: Vec<MediaDevice>,
    ) -> Option<MeetingPrejoinAction> {
        let had_discovered_cameras = self.devices_discovered;
        let prev_camera_id = self
            .camera_devices
            .get(self.selected_camera)
            .map(|device| device.id.clone());
        let prev_microphone_id = self
            .microphone_devices
            .get(self.selected_microphone)
            .map(|device| device.id.clone());
        let prev_speaker_id = self
            .speaker_devices
            .get(self.selected_speaker)
            .map(|device| device.id.clone());

        self.devices_discovered = true;
        self.camera_devices = cameras;
        self.microphone_devices = microphones;
        self.speaker_devices = speakers;

        let camera_still_present = prev_camera_id
            .as_deref()
            .and_then(|id| self.camera_devices.iter().position(|d| d.id == id));
        self.selected_camera = camera_still_present.unwrap_or(0);
        self.selected_microphone = prev_microphone_id
            .as_deref()
            .and_then(|id| self.microphone_devices.iter().position(|d| d.id == id))
            .unwrap_or(0);
        self.selected_speaker = prev_speaker_id
            .as_deref()
            .and_then(|id| self.speaker_devices.iter().position(|d| d.id == id))
            .unwrap_or(0);

        // Preserve any open dropdown across hotplug updates and clamp keyboard highlight.
        if let Some(menu) = self.open_device_menu {
            let count = self.device_list(menu).len();
            self.highlighted_device_index = if count == 0 {
                None
            } else {
                Some(
                    self.highlighted_device_index
                        .unwrap_or_else(|| self.selected_device_index(menu))
                        .min(count - 1),
                )
            };
        }

        if !self.camera_on {
            return None;
        }

        if self.camera_devices.is_empty() {
            self.camera_preview_image = None;
            self.camera_state = CameraPreviewState::Error;
            self.camera_issue =
                tr(self.locale, "meeting.noCamera", "Nenhuma câmera detectada").to_string();
            return None;
        }

        let camera_lost = had_discovered_cameras && camera_still_present.is_none();
        let recovering_from_error = self.camera_state == CameraPreviewState::Error;
        if camera_lost || recovering_from_error {
            self.camera_issue.clear();
            self.camera_state = CameraPreviewState::Requesting;
            return self
                .camera_devices
                .get(self.selected_camera)
                .map(|device| MeetingPrejoinAction::SelectCamera(device.id.clone()));
        }

        None
    }

    fn device_list(&self, menu: MediaDeviceMenu) -> &[MediaDevice] {
        match menu {
            MediaDeviceMenu::Camera => &self.camera_devices,
            MediaDeviceMenu::Microphone => &self.microphone_devices,
            MediaDeviceMenu::Speaker => &self.speaker_devices,
        }
    }

    fn selected_device_index(&self, menu: MediaDeviceMenu) -> usize {
        match menu {
            MediaDeviceMenu::Camera => self.selected_camera,
            MediaDeviceMenu::Microphone => self.selected_microphone,
            MediaDeviceMenu::Speaker => self.selected_speaker,
        }
    }
    pub fn set_preferences(
        &mut self,
        camera_on: bool,
        microphone_on: bool,
        audio_mode: AudioMode,
        background: impl Into<String>,
    ) {
        self.camera_on = camera_on;
        self.microphone_on = microphone_on;
        self.audio_mode = audio_mode;
        self.background_choice = background.into();
        self.camera_state = if camera_on {
            CameraPreviewState::Requesting
        } else {
            self.camera_preview_image = None;
            CameraPreviewState::Off
        };
    }
    pub fn set_camera_status(&mut self, state: CameraPreviewState, issue: impl Into<String>) {
        // The call takes ownership of capture while prejoin remains visible.
        // Retain its last presented frame during that handoff, without running
        // a second capture pipeline.
        if self.preparing_meeting && self.camera_on && state == CameraPreviewState::Off {
            return;
        }
        self.camera_state = state;
        self.camera_issue = issue.into();
        if state == CameraPreviewState::Off || state == CameraPreviewState::Error {
            self.camera_preview_image = None;
        }
    }
    pub fn set_camera_preview_image(&mut self, image: Option<Arc<RenderImage>>) {
        if self.preparing_meeting && self.camera_on && image.is_none() {
            return;
        }
        self.camera_preview_image = image;
        if self.camera_preview_image.is_some() && self.camera_on {
            self.camera_state = CameraPreviewState::Ready;
            self.camera_issue.clear();
        }
    }
    pub fn set_join_status(&mut self, preparing: bool, issue: impl Into<String>) {
        self.preparing_meeting = preparing;
        if preparing {
            self.open_device_menu = None;
            self.highlighted_device_index = None;
            self.more_actions_open = false;
            self.audio_test_active = false;
        }
        self.join_issue = if preparing {
            String::new()
        } else {
            issue.into()
        };
    }

    pub fn set_calendar_context(&mut self, event_id: String, cx: &mut Context<Self>) {
        self.calendar_event_id = event_id;
        self.meeting_participants.clear();
        self.meeting_participant_count = None;
        self.meeting_participants_loading = true;
        self.meeting_participants_issue.clear();
        self.meeting_participants_open = false;
        *self.meeting_participants_trigger_bounds.borrow_mut() = None;
        *self.meeting_participants_popover_bounds.borrow_mut() = None;
        self.mute_notice_count = None;
        cx.notify();
    }

    pub fn set_meeting_participants(
        &mut self,
        participants: Vec<String>,
        count: Option<u32>,
        issue: String,
        cx: &mut Context<Self>,
    ) {
        self.meeting_participants = participants;
        self.meeting_participant_count = count;
        self.meeting_participants_loading = false;
        self.meeting_participants_issue = issue;
        if let Some(count) = count.filter(|count| *count > 0)
            && self.microphone_on
        {
            self.microphone_on = false;
            self.microphone_toggle_generation = self.microphone_toggle_generation.wrapping_add(1);
            self.mute_notice_count = Some(count);
            self.dispatch(MeetingPrejoinAction::ToggleMicrophone(false), cx);
        }
        cx.notify();
    }

    pub fn reset_for_new_window(&mut self) {
        self.join_url.clear();
        self.calendar_event_id.clear();
        self.meeting_participants.clear();
        self.meeting_participant_count = None;
        self.meeting_participants_loading = false;
        self.meeting_participants_issue.clear();
        self.meeting_participants_open = false;
        *self.meeting_participants_trigger_bounds.borrow_mut() = None;
        *self.meeting_participants_popover_bounds.borrow_mut() = None;
        self.mute_notice_count = None;
        self.create_on_join = false;
        self.preparing_meeting = false;
        self.join_issue.clear();
        self.camera_preview_image = None;
        self.camera_issue.clear();
        self.camera_state = if self.camera_on {
            CameraPreviewState::Requesting
        } else {
            CameraPreviewState::Off
        };
        self.audio_test_active = false;
        self.audio_mode = AudioMode::Computer;
        self.open_device_menu = None;
        self.highlighted_device_index = None;
        *self.device_popover_bounds.borrow_mut() = None;
        self.more_actions_open = false;
        self.window_always_on_top = false;
        self.visible = false;
    }
    fn camera_toggle(&mut self, cx: &mut Context<Self>) {
        self.camera_on = !self.camera_on;
        self.camera_toggle_generation = self.camera_toggle_generation.wrapping_add(1);
        self.camera_issue.clear();
        if !self.camera_on {
            self.camera_preview_image = None;
        }
        self.camera_state = if self.camera_on {
            CameraPreviewState::Requesting
        } else {
            CameraPreviewState::Off
        };
        if let Some(panel) = &self.effects_panel {
            let camera_on = self.camera_on;
            panel.update(cx, |panel, cx| {
                panel.set_camera_enabled(camera_on, cx);
            });
        }
        self.dispatch(MeetingPrejoinAction::ToggleCamera(self.camera_on), cx);
    }
    fn microphone_toggle(&mut self, cx: &mut Context<Self>) {
        self.microphone_on = !self.microphone_on;
        self.mute_notice_count = None;
        self.microphone_toggle_generation = self.microphone_toggle_generation.wrapping_add(1);
        self.dispatch(
            MeetingPrejoinAction::ToggleMicrophone(self.microphone_on),
            cx,
        );
    }
    fn close_device_menu(&mut self) {
        self.open_device_menu = None;
        self.highlighted_device_index = None;
        *self.device_popover_bounds.borrow_mut() = None;
    }

    fn toggle_device_menu(
        &mut self,
        menu: MediaDeviceMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.more_actions_open = false;
        if self.open_device_menu == Some(menu) {
            self.close_device_menu();
        } else {
            *self.device_popover_bounds.borrow_mut() = None;
            self.open_device_menu = Some(menu);
            let count = self.device_list(menu).len();
            self.highlighted_device_index = if count == 0 {
                None
            } else {
                Some(self.selected_device_index(menu).min(count - 1))
            };
            if let Some(focus) = &self.focus_handle {
                window.focus(focus, cx);
            }
        }
        cx.notify();
    }

    fn select_device(&mut self, menu: MediaDeviceMenu, index: usize, cx: &mut Context<Self>) {
        let already_selected = self.selected_device_index(menu) == index;
        let action = match menu {
            MediaDeviceMenu::Camera => self.camera_devices.get(index).and_then(|device| {
                // Avoid tearing down and restarting the active capture pipeline
                // when the user re-selects the currently active camera.
                if already_selected && self.camera_state != CameraPreviewState::Error {
                    return None;
                }
                self.selected_camera = index;
                self.camera_issue.clear();
                if self.camera_on {
                    self.camera_state = CameraPreviewState::Requesting;
                }
                Some(MeetingPrejoinAction::SelectCamera(device.id.clone()))
            }),
            MediaDeviceMenu::Microphone => self.microphone_devices.get(index).and_then(|device| {
                if already_selected {
                    return None;
                }
                self.selected_microphone = index;
                Some(MeetingPrejoinAction::SelectMicrophone(device.id.clone()))
            }),
            MediaDeviceMenu::Speaker => self.speaker_devices.get(index).and_then(|device| {
                if already_selected {
                    return None;
                }
                self.selected_speaker = index;
                Some(MeetingPrejoinAction::SelectSpeaker(device.id.clone()))
            }),
        };
        self.close_device_menu();
        if let Some(action) = action {
            self.dispatch(action, cx);
        } else {
            cx.notify();
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        if let Some(menu) = self.open_device_menu {
            let count = self.device_list(menu).len();
            match key {
                "escape" => {
                    self.close_device_menu();
                    cx.stop_propagation();
                    cx.notify();
                }
                "down" if count > 0 => {
                    let next = self
                        .highlighted_device_index
                        .map(|index| (index + 1) % count)
                        .unwrap_or(0);
                    self.highlighted_device_index = Some(next);
                    cx.stop_propagation();
                    cx.notify();
                }
                "up" if count > 0 => {
                    let prev = self
                        .highlighted_device_index
                        .map(|index| if index == 0 { count - 1 } else { index - 1 })
                        .unwrap_or(count - 1);
                    self.highlighted_device_index = Some(prev);
                    cx.stop_propagation();
                    cx.notify();
                }
                "home" if count > 0 => {
                    self.highlighted_device_index = Some(0);
                    cx.stop_propagation();
                    cx.notify();
                }
                "end" if count > 0 => {
                    self.highlighted_device_index = Some(count - 1);
                    cx.stop_propagation();
                    cx.notify();
                }
                "enter" | "space" if count > 0 => {
                    let index = self
                        .highlighted_device_index
                        .unwrap_or_else(|| self.selected_device_index(menu))
                        .min(count - 1);
                    self.select_device(menu, index, cx);
                    cx.stop_propagation();
                }
                _ => {}
            }
            return;
        }
        if self.more_actions_open && key == "escape" {
            self.more_actions_open = false;
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn titlebar_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.click_count > 1 {
            self.drag_press_position = None;
            self.titlebar_drag_started = false;
            if !cfg!(target_os = "macos") || self.mac_titlebar_double_click_action == "maximize" {
                window.zoom_window();
            } else if self.mac_titlebar_double_click_action == "minimize" {
                window.minimize_window();
            }
            cx.stop_propagation();
            return;
        }
        self.drag_press_position = Some(event.position);
        self.titlebar_drag_started = false;
    }

    fn titlebar_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        let Some(start) = self.drag_press_position else {
            return;
        };
        if !event.dragging() || self.titlebar_drag_started {
            return;
        }
        let dx = (event.position.x - start.x) / px(1.);
        let dy = (event.position.y - start.y) / px(1.);
        if (dx * dx + dy * dy).sqrt() >= 4.0 {
            self.titlebar_drag_started = true;
            window.start_window_move();
        }
    }

    fn titlebar_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.drag_press_position = None;
        self.titlebar_drag_started = false;
        cx.notify();
    }

    fn device_toggle(&self, menu: MediaDeviceMenu, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let enabled = match menu {
            MediaDeviceMenu::Camera => self.camera_on,
            MediaDeviceMenu::Microphone => self.microphone_on,
            MediaDeviceMenu::Speaker => false,
        };
        let (toggle_id, animation_key, animation_generation, tooltip) = match menu {
            MediaDeviceMenu::Camera => (
                "prejoin-camera-toggle",
                "prejoin-camera-toggle",
                self.camera_toggle_generation,
                if enabled {
                    tr(self.locale, "meeting.cameraOff", "Desativar câmera")
                } else {
                    tr(self.locale, "meeting.cameraOn", "Ativar câmera")
                },
            ),
            MediaDeviceMenu::Microphone => (
                "prejoin-microphone-toggle",
                "prejoin-microphone-toggle",
                self.microphone_toggle_generation,
                tr(self.locale, "meeting.toolbarMicrophone", "Microfone"),
            ),
            MediaDeviceMenu::Speaker => (
                "prejoin-speaker-toggle",
                "prejoin-speaker-toggle",
                0,
                tr(self.locale, "meeting.speakerLabel", "Alto-falante"),
            ),
        };
        let off_left = DEVICE_SWITCH_THUMB_INSET;
        let on_left =
            DEVICE_SWITCH_WIDTH - 2. - DEVICE_SWITCH_THUMB_SIZE - DEVICE_SWITCH_THUMB_INSET;
        let knob = div()
            .absolute()
            .top(px(DEVICE_SWITCH_THUMB_INSET))
            .size(px(DEVICE_SWITCH_THUMB_SIZE))
            .rounded_full()
            .bg(rgb(if enabled {
                theme.color_rgb("meetingPrejoinJoinForeground")
            } else {
                theme.muted
            }));
        let knob = if animation_generation == 0 {
            knob.left(px(if enabled { on_left } else { off_left }))
                .into_any_element()
        } else {
            knob.with_animation(
                (animation_key, animation_generation),
                Animation::new(Duration::from_millis(140)),
                move |element, delta| {
                    let start = if enabled { off_left } else { on_left };
                    let end = if enabled { on_left } else { off_left };
                    element.left(px(start + (end - start) * delta))
                },
            )
            .into_any_element()
        };
        div()
            .id(toggle_id)
            .role(gpui::Role::Button)
            .aria_label(tooltip.clone())
            .tab_index(0)
            .relative()
            .flex_none()
            .w(px(DEVICE_SWITCH_WIDTH))
            .h(px(DEVICE_SWITCH_HEIGHT))
            .rounded_full()
            .border_1()
            .border_color(rgb(if enabled {
                theme.brand
            } else {
                theme.color_rgb("meetingPrejoinSwitchBorder")
            }))
            .bg(rgb(if enabled {
                theme.brand
            } else {
                theme.color_rgb("meetingPrejoinSwitchBackground")
            }))
            .hover(|style| {
                style.border_color(rgb(if enabled {
                    theme.color_rgb("brandHover")
                } else {
                    theme.muted
                }))
            })
            .focus_visible(|style| style.border_color(rgb(theme.brand_bright)))
            .cursor_pointer()
            .tooltip(move |_, cx| {
                cx.new(|_| StyledToolTip::new(theme, tooltip.clone()))
                    .into()
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                match menu {
                    MediaDeviceMenu::Camera => this.camera_toggle(cx),
                    MediaDeviceMenu::Microphone => this.microphone_toggle(cx),
                    MediaDeviceMenu::Speaker => {}
                }
                cx.stop_propagation();
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    match menu {
                        MediaDeviceMenu::Camera => this.camera_toggle(cx),
                        MediaDeviceMenu::Microphone => this.microphone_toggle(cx),
                        MediaDeviceMenu::Speaker => {}
                    }
                    cx.stop_propagation();
                }
            }))
            .child(knob)
    }

    fn device_selector(
        &self,
        menu: MediaDeviceMenu,
        icon: &'static str,
        name: String,
        show_name: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.theme;
        let is_open = self.open_device_menu == Some(menu);
        let icon_tone = if t.is_dark { "dark" } else { "light" };
        let chevron_tone = if t.variant == ThemeVariant::HighContrast {
            icon_tone
        } else if t.is_dark {
            "muted"
        } else {
            "light"
        };
        let chevron = div()
            .size(px(DEVICE_CHEVRON_SIZE))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .child(fluent_icon(
                "ChevronDownRegular",
                chevron_tone,
                DEVICE_CHEVRON_SIZE,
            ));

        let tooltip = if show_name {
            SharedString::from(name.clone())
        } else {
            menu.tooltip_label(self.locale)
        };
        let (trigger_height, trigger_gap, icon_size, leading_tone) = if show_name {
            (34., 8., 16., chevron_tone)
        } else {
            (
                CAMERA_SELECTOR_HEIGHT,
                CAMERA_SELECTOR_GAP,
                CAMERA_SELECTOR_ICON_SIZE,
                icon_tone,
            )
        };

        let trigger = div()
            .id(menu.selector_id())
            .tab_index(0)
            .when(show_name, |style| style.w_full())
            .h(px(trigger_height))
            .flex()
            .items_center()
            .when(!show_name, |style| style.justify_center())
            .gap(px(trigger_gap))
            .px(px(8.))
            .rounded(px(4.))
            .when(is_open, |style| {
                style.bg(rgb(t.color_rgb("meetingPrejoinControlHover")))
            })
            .hover(|style| style.bg(rgb(t.color_rgb("meetingPrejoinControlHover"))))
            .active(|style| style.bg(rgb(t.color_rgb("meetingPrejoinControlPressed"))))
            .focus_visible(|style| style.border_1().border_color(rgb(t.brand_bright)))
            .cursor_pointer()
            .tooltip(move |_, cx| cx.new(|_| StyledToolTip::new(t, tooltip.clone())).into())
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    this.toggle_device_menu(menu, window, cx);
                    cx.stop_propagation();
                }),
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space" | "down") {
                    this.toggle_device_menu(menu, window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .size(px(icon_size))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(fluent_icon(icon, leading_tone, icon_size)),
            )
            .when(show_name, |el| {
                el.child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(px(13.))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(rgb(t.text))
                        .truncate()
                        .child(name),
                )
            })
            .child(chevron);

        let bounds_slot = Rc::clone(&self.device_trigger_bounds);
        let bounds_index = menu.index();
        let container = if show_name {
            div().flex_1().min_w(px(0.))
        } else {
            div().flex_none()
        };
        container
            .on_children_prepainted(move |children, _, _| {
                if let Some(bounds) = children.first() {
                    bounds_slot.borrow_mut()[bounds_index] = Some(*bounds);
                }
            })
            .child(trigger)
    }

    fn device_popover(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(menu) = self.open_device_menu else {
            return div().into_any_element();
        };
        let Some(trigger_bounds) = self.device_trigger_bounds.borrow()[menu.index()] else {
            return div().into_any_element();
        };
        let t = self.theme;
        let devices = self.device_list(menu);
        let selected_index = self.selected_device_index(menu);
        let highlighted = self.highlighted_device_index;
        let checkmark_tone = if t.variant == ThemeVariant::HighContrast {
            if t.is_dark { "dark" } else { "light" }
        } else {
            "brand"
        };

        let menu_body = div()
            .map(|body| match menu {
                MediaDeviceMenu::Camera => body
                    .min_w(px(DEVICE_MENU_MIN_WIDTH))
                    .max_w(px(DEVICE_MENU_MAX_WIDTH)),
                MediaDeviceMenu::Microphone | MediaDeviceMenu::Speaker => {
                    body.w(trigger_bounds.size.width.max(px(DEVICE_MENU_MIN_WIDTH)))
                }
            })
            .flex()
            .flex_col()
            .gap(px(2.))
            .p(px(DEVICE_MENU_PADDING))
            .rounded(px(DEVICE_MENU_RADIUS))
            .border_1()
            .border_color(rgb(t.color_rgb("meetingPrejoinMenuBorder")))
            .bg(rgb(t.color_rgb("meetingPrejoinMenuBackground")))
            .shadow(crate::ui::shared::floating_surface_shadow())
            .when(devices.is_empty(), |container| {
                container.child(
                    div()
                        .w_full()
                        .h(px(DEVICE_MENU_ITEM_HEIGHT))
                        .flex()
                        .items_center()
                        .px(px(10.))
                        .text_size(px(13.))
                        .text_color(rgb(t.muted))
                        .child(menu.empty_label(self.locale)),
                )
            })
            .when(!devices.is_empty(), |container| {
                container.children(devices.iter().enumerate().map(|(index, device)| {
                    let description = device.description.clone();
                    let tooltip_description = description.clone();
                    let selected = selected_index == index;
                    let is_highlighted = highlighted == Some(index);
                    let row_bg = if selected {
                        rgb(t.color_rgb("meetingPrejoinMenuSelected"))
                    } else if is_highlighted {
                        rgb(t.color_rgb("meetingPrejoinMenuHover"))
                    } else {
                        t.color("transparent")
                    };
                    div()
                        .id(("prejoin-device-menu-item", menu.index() * 1024 + index))
                        .w_full()
                        .h(px(DEVICE_MENU_ITEM_HEIGHT))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .px(px(10.))
                        .rounded(px(4.))
                        .bg(row_bg)
                        .hover(|style| style.bg(rgb(t.color_rgb("meetingPrejoinMenuHover"))))
                        .active(|style| style.bg(rgb(t.color_rgb("meetingPrejoinControlPressed"))))
                        .cursor_pointer()
                        .tooltip(move |_, cx| {
                            cx.new(|_| StyledToolTip::new(t, tooltip_description.clone()))
                                .into()
                        })
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.select_device(menu, index, cx);
                                cx.stop_propagation();
                            }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(13.))
                                .font_weight(FontWeight::NORMAL)
                                .text_color(rgb(t.text))
                                .truncate()
                                .child(description),
                        )
                        .child(
                            div()
                                .size(px(DEVICE_MENU_CHECKMARK_SIZE))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(selected, |slot| {
                                    slot.child(fluent_icon(
                                        "CheckmarkRegular",
                                        checkmark_tone,
                                        DEVICE_MENU_CHECKMARK_SIZE,
                                    ))
                                }),
                        )
                }))
            });

        let popover_bounds_slot = Rc::clone(&self.device_popover_bounds);
        deferred(
            anchored()
                .attach(trigger_bounds, Anchor::BottomLeft)
                .anchor(Anchor::TopLeft)
                .offset(point(px(0.), px(DEVICE_MENU_TRIGGER_GAP)))
                .snap_to_window_with_margin(px(8.))
                .child(
                    div()
                        .on_children_prepainted(move |children, _, _| {
                            *popover_bounds_slot.borrow_mut() = children.first().copied();
                        })
                        .child(menu_body),
                ),
        )
        .priority(100)
        .into_any_element()
    }

    fn audio_option(
        &self,
        mode: Option<AudioMode>,
        key: &'static str,
        fallback: &'static str,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = self.theme;
        let active = mode.is_some_and(|mode| self.audio_mode == mode);
        div()
            .w_full()
            .h(px(38.))
            .flex()
            .items_center()
            .gap_3()
            .px(px(10.))
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(theme.color_rgb("meetingPrejoinBorder")))
            .bg(rgb(theme.color_rgb("meetingPrejoinPanelBackground")))
            .when(enabled, |element| element.cursor_pointer())
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    if enabled {
                        if let Some(mode) = mode {
                            this.audio_mode = mode;
                            this.dispatch(MeetingPrejoinAction::SelectAudioMode(mode), cx);
                        }
                    }
                }),
            )
            .child(
                div()
                    .size(px(16.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(if active {
                        theme.brand_bright
                    } else {
                        theme.muted2
                    }))
                    .child(if active {
                        div()
                            .size(px(8.))
                            .rounded_full()
                            .bg(rgb(theme.brand_bright))
                    } else {
                        div().size_0()
                    }),
            )
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(gpui::FontWeight::NORMAL)
                    .text_color(rgb(if enabled {
                        theme.text
                    } else {
                        theme.color_rgb("meetingPrejoinDisabledText")
                    }))
                    .child(tr(self.locale, key, fallback)),
            )
    }

    fn dispatch(&mut self, action: MeetingPrejoinAction, cx: &mut Context<Self>) {
        self.last_action = Some(action.clone());
        if let Some(handler) = &self.action_handler {
            handler(action);
        }
        cx.notify();
    }

    fn open_effects_panel(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = &self.effects_panel {
            let selected_background = self.background_choice.clone();
            let camera_on = self.camera_on;
            let anchor_bounds = *self.effects_trigger_bounds.borrow();
            panel.update(cx, move |panel, cx| {
                panel.selected_background = selected_background;
                panel.camera_enabled = camera_on;
                panel.open_anchored(anchor_bounds, cx);
            });
        }
        self.dispatch(MeetingPrejoinAction::OpenEffects, cx);
    }
}

impl Render for MeetingPrejoin {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile =
            crate::dev_profiling::profile_scope("ui.meeting.meeting_prejoin.MeetingPrejoin");
        if !self.visible {
            return div().size_0().into_any_element();
        }
        if self.is_connecting {
            return render_connecting_screen(
                self.theme,
                self.locale,
                &self.authenticated_user_name,
                self.authenticated_user_image.clone(),
            );
        }
        if self.window_activation_subscription.is_none() {
            self.window_was_active = window.is_window_active();
            self.window_activation_subscription =
                Some(cx.observe_window_activation(window, |this, window, cx| {
                    let active = window.is_window_active();
                    let became_active = active && !this.window_was_active;
                    this.window_was_active = active;
                    if became_active && this.visible {
                        this.dispatch(MeetingPrejoinAction::RefreshDevices, cx);
                    }
                }));
        }

        let theme = self.theme;
        let window_corners = crate::ui::windowing::client_window_corner_mask(window);
        let window_corner_radius = px(12.);
        let scale_factor = window.scale_factor().max(1.);
        let viewport_width = window.viewport_size().width / px(1.);
        let content_width = (viewport_width - 48.0).clamp(0.0, 960.0);
        let available_panel_width = (content_width - 12.0).max(0.0);
        let camera_width = available_panel_width * 0.53;
        let audio_width = available_panel_width - camera_width;
        let preview_height = camera_width * 9.0 / 16.0;
        let title_width = content_width.min(420.0);
        let camera_name = self
            .camera_devices
            .get(self.selected_camera)
            .map(|device| device.description.clone())
            .unwrap_or_else(|| {
                tr(
                    self.locale,
                    "meeting.cameraUnavailable",
                    "Câmera indisponível",
                )
                .to_string()
            });
        let microphone_name = self
            .microphone_devices
            .get(self.selected_microphone)
            .map(|device| device.description.clone())
            .unwrap_or_else(|| {
                tr(
                    self.locale,
                    "meeting.microphoneUnavailable",
                    "Microfone indisponível",
                )
                .to_string()
            });
        let speaker_name = self
            .speaker_devices
            .get(self.selected_speaker)
            .map(|device| device.description.clone())
            .unwrap_or_else(|| {
                tr(
                    self.locale,
                    "meeting.speakerUnavailable",
                    "Alto-falante indisponível",
                )
                .to_string()
            });
        let camera_icon = if self.camera_state == CameraPreviewState::Error || !self.camera_on {
            "VideoOffRegular"
        } else {
            "VideoRegular"
        };
        let effects_label: String = match self.background_choice.as_str() {
            "none" | "" => String::new(),
            "blur" => tr(
                self.locale,
                "meeting.backgroundSelectedBlur",
                "Borrar fundo",
            )
            .to_string(),
            "custom" => tr(
                self.locale,
                "meeting.backgroundCustom",
                "Imagem personalizada",
            )
            .to_string(),
            id => self
                .effects_panel
                .as_ref()
                .and_then(|panel| {
                    panel
                        .read(cx)
                        .backgrounds
                        .iter()
                        .find(|bg| bg.id == id)
                        .map(|bg| bg.name.clone())
                })
                .unwrap_or_else(|| {
                    tr(
                        self.locale,
                        "meeting.backgroundCustom",
                        "Imagem personalizada",
                    )
                    .to_string()
                }),
        };
        let preview_image = self.camera_preview_image.clone();
        let initials = user_initials(&self.authenticated_user_name);
        let focus_handle = self
            .focus_handle
            .get_or_insert_with(|| cx.focus_handle())
            .clone();

        let avatar = if let Some(source) = self.authenticated_user_image.clone() {
            div()
                .size(px(MEETING_TITLEBAR_PROFILE_SIZE_PHYSICAL / scale_factor))
                .rounded_full()
                .overflow_hidden()
                .border_1()
                .border_color(rgb(theme.color_rgb("meetingPrejoinBorder")))
                .child(img(source).size_full().object_fit(ObjectFit::Cover))
                .into_any_element()
        } else {
            div()
                .size(px(MEETING_TITLEBAR_PROFILE_SIZE_PHYSICAL / scale_factor))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_1()
                .border_color(rgb(theme.color_rgb("meetingPrejoinBorder")))
                .bg(rgb(theme.color_rgb("topProfileBackground")))
                .text_size(px(10. / scale_factor))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(theme.color_rgb("textOnAccent")))
                .child(initials)
                .into_any_element()
        };

        let client_titlebar = cfg!(target_os = "linux") && uses_client_titlebar(window);
        let actions_menu = if self.more_actions_open {
            div()
                .absolute()
                .top(px(40.))
                .right(px(if client_titlebar {
                    144.
                } else if cfg!(target_os = "linux") {
                    12.
                } else {
                    42.
                }))
                .w(px(224.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .p(px(6.))
                .rounded_md()
                .border_1()
                .border_color(rgb(theme.color_rgb("meetingPrejoinBorder")))
                .bg(rgb(theme.color_rgb("meetingPrejoinPanelBackground")))
                .child(
                    div()
                        .h(px(34.))
                        .flex()
                        .items_center()
                        .gap_2()
                        .px(px(8.))
                        .rounded_sm()
                        .hover(|style| style.bg(rgb(theme.color_rgb("meetingPrejoinControlHover"))))
                        .cursor_pointer()
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.window_always_on_top = !this.window_always_on_top;
                                let enabled = this.window_always_on_top;
                                this.more_actions_open = false;
                                this.dispatch(MeetingPrejoinAction::SetWindowTopmost(enabled), cx);
                            }),
                        )
                        .child(
                            div()
                                .w(px(16.))
                                .text_size(px(12.))
                                .text_color(rgb(theme.brand_bright))
                                .child(if self.window_always_on_top { "✓" } else { "" }),
                        )
                        .child(div().text_size(px(12.)).child(tr(
                            self.locale,
                            "meeting.windowKeepOnTop",
                            "Manter janela no topo",
                        ))),
                )
                .child(
                    div()
                        .h(px(34.))
                        .flex()
                        .items_center()
                        .gap_2()
                        .px(px(8.))
                        .rounded_sm()
                        .hover(|style| style.bg(rgb(theme.color_rgb("meetingPrejoinControlHover"))))
                        .cursor_pointer()
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                this.more_actions_open = false;
                                window.zoom_window();
                                cx.notify();
                            }),
                        )
                        .child(div().w(px(16.)).child("□"))
                        .child(div().text_size(px(12.)).child(if window.is_maximized() {
                            tr(self.locale, "meeting.windowRestore", "Restaurar janela")
                        } else {
                            tr(self.locale, "meeting.windowMaximize", "Maximizar janela")
                        })),
                )
        } else {
            div()
        };

        let drag_region = div()
            .h_full()
            .flex_grow(1.)
            .flex()
            .items_center()
            .cursor(CursorStyle::Arrow)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::titlebar_mouse_down))
            .on_mouse_move(cx.listener(Self::titlebar_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::titlebar_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::titlebar_mouse_up))
            .child(
                div()
                    .min_w(px(0.))
                    .text_size(px(13.))
                    .line_height(px(16.))
                    .text_ellipsis()
                    .child(format!(
                        "{} | {}",
                        tr(self.locale, "meeting.windowTitle", "Ingresso na reunião"),
                        self.meeting_title
                    )),
            );

        let camera_panel = div()
            .w(px(camera_width))
            .flex()
            .flex_col()
            .rounded(px(7.))
            .border_1()
            .border_color(rgb(theme.color_rgb("meetingPrejoinBorder")))
            .bg(rgb(theme.color_rgb("meetingPrejoinPanelBackground")))
            .overflow_hidden()
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(preview_height))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .bg(rgb(theme.color_rgb("meetingPrejoinCameraBackground")))
                    .when_some(preview_image, |element, frame| {
                        element.child(img(frame).size_full().object_fit(ObjectFit::Cover))
                    })
                    .when(self.camera_preview_image.is_none(), |element| {
                        element
                            .child(fluent_icon(camera_icon, "muted", 24.))
                            .child(if self.camera_state == CameraPreviewState::Requesting {
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(theme.brand_bright))
                                    .child("◌")
                            } else {
                                div()
                            })
                            .child(
                                div()
                                    .px(px(12.))
                                    .text_center()
                                    .text_size(px(13.))
                                    .text_color(rgb(
                                        if self.camera_state == CameraPreviewState::Error {
                                            theme.danger
                                        } else {
                                            theme.muted
                                        },
                                    ))
                                    .child(match self.camera_state {
                                        CameraPreviewState::Off => tr(
                                            self.locale,
                                            "meeting.cameraOffTitle",
                                            "Sua câmera está desativada",
                                        )
                                        .to_string(),
                                        CameraPreviewState::Requesting => tr(
                                            self.locale,
                                            "meeting.connectingCamera",
                                            "Conectando à câmera…",
                                        )
                                        .to_string(),
                                        CameraPreviewState::Ready => camera_name.clone(),
                                        CameraPreviewState::Error => {
                                            if self.camera_issue == "camera_permission_denied"
                                                || self.camera_issue.contains(
                                                    "camera access is not authorized",
                                                )
                                            {
                                                tr(
                                                    self.locale,
                                                    "meeting.cameraPermission",
                                                    "O acesso à câmera foi negado. Confira as permissões do sistema e tente novamente.",
                                                )
                                                .to_string()
                                            } else if matches!(
                                                self.camera_issue.as_str(),
                                                "camera_permission_request_timeout"
                                                    | "camera_permission_request_failed"
                                            ) {
                                                tr(
                                                    self.locale,
                                                    "meeting.cameraStartFailed",
                                                    "Não foi possível iniciar a câmera. Confira a permissão do app nas configurações do sistema.",
                                                )
                                                .to_string()
                                            } else if self.camera_issue.is_empty() {
                                                tr(
                                                    self.locale,
                                                    "meeting.cameraPermissionIssue",
                                                    "Não foi possível acessar a câmera.",
                                                )
                                                .to_string()
                                            } else {
                                                self.camera_issue.clone()
                                            }
                                        }
                                    }),
                            )
                            .when(self.camera_state == CameraPreviewState::Error, |element| {
                                element.child(
                                    div()
                                        .id("prejoin-camera-retry")
                                        .px(px(10.))
                                        .py(px(4.))
                                        .rounded(px(4.))
                                        .text_size(px(12.))
                                        .text_color(rgb(theme.brand_bright))
                                        .hover(|style| {
                                            style.bg(rgb(
                                                theme.color_rgb("meetingPrejoinControlHover")
                                            ))
                                        })
                                        .cursor_pointer()
                                        .on_mouse_up(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                this.camera_issue.clear();
                                                this.camera_state = CameraPreviewState::Requesting;
                                                this.dispatch(
                                                    MeetingPrejoinAction::RetryCamera,
                                                    cx,
                                                );
                                            }),
                                        )
                                        .child(tr(
                                            self.locale,
                                            "meeting.retry",
                                            "Tentar novamente",
                                        )),
                                )
                            })
                    }),
            )
            .child(
                div()
                    .w_full()
                    .h(px(CAMERA_TOOLBAR_HEIGHT))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(10.))
                    .border_t_1()
                    .border_color(rgb(theme.color_rgb("meetingPrejoinDivider")))
                    .bg(rgb(theme.color_rgb("meetingPrejoinPanelBackground")))
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(self.device_selector(
                                MediaDeviceMenu::Camera,
                                camera_icon,
                                camera_name,
                                false,
                                cx,
                            ))
                            .child(self.device_toggle(MediaDeviceMenu::Camera, cx)),
                    )
                    .child(
                        div()
                            .w(px(1.))
                            .h(px(24.))
                            .flex_none()
                            .bg(rgb(theme.color_rgb("meetingPrejoinDivider"))),
                    )
                    .child({
                        let bounds_slot = Rc::clone(&self.effects_trigger_bounds);
                        div()
                            .flex_none()
                            .on_children_prepainted(move |children, _, _| {
                                if let Some(bounds) = children.first() {
                                    *bounds_slot.borrow_mut() = Some(*bounds);
                                }
                            })
                            .child(
                                div()
                                    .id("prejoin-effects-button")
                                    .role(gpui::Role::Button)
                                    .aria_label(tr(self.locale, "meeting.effectsAndAvatars", "Efeitos e avatares"))
                                    .h(px(CAMERA_SELECTOR_HEIGHT))
                                    .flex()
                                    .items_center()
                                    .gap(px(7.))
                                    .px(px(8.))
                                    .rounded(px(4.))
                                    .hover(|style| {
                                        style.bg(rgb(theme.color_rgb("meetingPrejoinControlHover")))
                                    })
                                    .active(|style| {
                                        style.bg(rgb(
                                            theme.color_rgb("meetingPrejoinControlPressed")
                                        ))
                                    })
                                    .cursor_pointer()
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.open_effects_panel(cx)),
                                    )
                                    .child(
                                        div()
                                            .size(px(16.))
                                            .flex_none()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(fluent_icon(
                                                "SparkleRegular",
                                                if theme.is_dark { "muted" } else { "light" },
                                                16.,
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::NORMAL)
                                            .child(tr(
                                                self.locale,
                                                "meeting.effectsAndAvatars",
                                                "Efeitos e avatares",
                                            )),
                                    ),
                            )
                    })
                    .child(div().flex_grow(1.))
                    .when(!effects_label.is_empty(), |toolbar| {
                        toolbar.child(
                            div()
                                .max_w(px(140.))
                                .text_size(px(11.))
                                .text_color(rgb(theme.muted))
                                .truncate()
                                .child(effects_label),
                        )
                    }),
            );

        let computer_audio = div()
            .w_full()
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(theme.color_rgb("meetingPrejoinBorder")))
            .bg(rgb(theme.color_rgb("meetingPrejoinPanelBackground")))
            .overflow_hidden()
            .child(
                div()
                    .w_full()
                    .h(px(40.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px(px(12.))
                    .bg(rgb(theme.color_rgb("meetingPrejoinPanelBackground")))
                    .cursor_pointer()
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.audio_mode = AudioMode::Computer;
                            this.dispatch(
                                MeetingPrejoinAction::SelectAudioMode(AudioMode::Computer),
                                cx,
                            );
                        }),
                    )
                    .child(
                        div()
                            .size(px(16.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .border_1()
                            .border_color(rgb(if self.audio_mode == AudioMode::Computer {
                                theme.brand_bright
                            } else {
                                theme.muted2
                            }))
                            .child(if self.audio_mode == AudioMode::Computer {
                                div()
                                    .size(px(8.))
                                    .rounded_full()
                                    .bg(rgb(theme.brand_bright))
                            } else {
                                div().size_0()
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(tr(
                                self.locale,
                                "meeting.computerAudio",
                                "Áudio do computador",
                            )),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .p(px(6.))
                    .border_t_1()
                    .border_color(rgb(theme.color_rgb("meetingPrejoinBorder")))
                    .bg(rgb(theme.color_rgb("meetingPrejoinAudioContentBackground")))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(self.device_selector(
                                MediaDeviceMenu::Microphone,
                                "MicRegular",
                                microphone_name,
                                true,
                                cx,
                            ))
                            .child(self.device_toggle(MediaDeviceMenu::Microphone, cx)),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .child(self.device_selector(
                                MediaDeviceMenu::Speaker,
                                "Speaker2Regular",
                                speaker_name,
                                true,
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(26.))
                            .flex()
                            .items_center()
                            .justify_end()
                            .px(px(6.))
                            .rounded_sm()
                            .text_size(px(12.))
                            .text_color(rgb(theme.brand_bright))
                            .hover(|style| {
                                style.bg(rgb(theme.color_rgb("meetingPrejoinControlHover")))
                            })
                            .cursor_pointer()
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.audio_test_active = !this.audio_test_active;
                                    this.dispatch(
                                        MeetingPrejoinAction::TestAudio(this.audio_test_active),
                                        cx,
                                    );
                                }),
                            )
                            .child(if self.audio_test_active {
                                tr(
                                    self.locale,
                                    "meeting.cancelAudioTest",
                                    "Cancelar teste de áudio",
                                )
                            } else {
                                tr(
                                    self.locale,
                                    "meeting.testAudio",
                                    "Testar o microfone e alto-falante",
                                )
                            }),
                    ),
            );

        let alternatives = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(self.audio_option(
                Some(AudioMode::Phone),
                "meeting.phoneAudio",
                "Áudio do telefone",
                false,
                cx,
            ))
            .child(self.audio_option(None, "meeting.roomAudio", "Áudio da sala", false, cx))
            .child(self.audio_option(
                Some(AudioMode::None),
                "meeting.noAudio",
                "Não usar áudio",
                true,
                cx,
            ));

        let mute_notice_count = self.mute_notice_count;
        let audio_panel = div()
            .relative()
            .w(px(audio_width))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(computer_audio)
            .child(alternatives)
            .when_some(mute_notice_count, |panel, count| {
                let count_text = count.to_string();
                panel.child(
                    div()
                        .id("prejoin-auto-mute-notice")
                        .absolute()
                        .top(px(48.))
                        .right(px(8.))
                        .w(px(audio_width.min(320.)))
                        .flex()
                        .items_start()
                        .gap(px(8.))
                        .p(px(10.))
                        .rounded(px(6.))
                        .bg(rgb(theme.brand))
                        .shadow(crate::ui::shared::floating_surface_shadow())
                        .text_size(px(12.))
                        .text_color(rgb(theme.color_rgb("textOnAccent")))
                        .child(fluent_icon("MicOffRegular", "light", 16.))
                        .child(div().flex_1().min_w(px(0.)).child(tr_args(
                            self.locale,
                            if count == 1 {
                                "meeting.prejoinAutoMutedNoticeOne"
                            } else {
                                "meeting.prejoinAutoMutedNotice"
                            },
                            if count == 1 {
                                "Já há 1 pessoa na reunião. Ativamos o mudo no microfone."
                            } else {
                                "Já há {count} pessoas na reunião. Ativamos o mudo no microfone."
                            },
                            [("count", count_text.as_str())],
                        )))
                        .child(
                            div()
                                .id("prejoin-auto-mute-notice-dismiss")
                                .ml(px(2.))
                                .cursor_pointer()
                                .text_size(px(14.))
                                .on_mouse_up(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.mute_notice_count = None;
                                        cx.notify();
                                    }),
                                )
                                .child("×"),
                        ),
                )
            });

        let panels = div()
            .relative()
            .w(px(content_width))
            .flex()
            .items_start()
            .gap(px(12.))
            .child(camera_panel)
            .child(audio_panel)
            .when(self.preparing_meeting, |element| {
                element.child(div().absolute().inset_0().occlude())
            });

        let participant_count_text = self
            .meeting_participant_count
            .unwrap_or_default()
            .to_string();
        let participants_link_label = if self.meeting_participants_loading {
            tr(
                self.locale,
                "meeting.prejoinParticipantsLoading",
                "Carregando participantes…",
            )
        } else if !self.meeting_participants_issue.is_empty()
            || self.meeting_participant_count.is_none()
        {
            tr(
                self.locale,
                "meeting.prejoinParticipantsUnavailable",
                "Participantes indisponíveis",
            )
        } else {
            let count = self.meeting_participant_count.unwrap_or_default();
            tr_args(
                self.locale,
                if count == 1 {
                    "meeting.prejoinParticipantsCountOne"
                } else {
                    "meeting.prejoinParticipantsCount"
                },
                if count == 1 {
                    "1 pessoa na reunião"
                } else {
                    "{count} pessoas na reunião"
                },
                [("count", participant_count_text.as_str())],
            )
        };
        let participant_popover_content = if self.meeting_participants_open {
            let participant_body = if self.meeting_participants_loading {
                div()
                    .text_size(px(12.))
                    .text_color(rgb(theme.muted))
                    .child(tr(
                        self.locale,
                        "meeting.prejoinParticipantsLoading",
                        "Carregando participantes…",
                    ))
                    .into_any_element()
            } else if !self.meeting_participants_issue.is_empty()
                || self.meeting_participant_count.is_none()
            {
                div()
                    .text_size(px(12.))
                    .text_color(rgb(theme.muted))
                    .child(tr(
                        self.locale,
                        "meeting.prejoinParticipantsLoadFailed",
                        "Não foi possível carregar quem já está na reunião.",
                    ))
                    .into_any_element()
            } else if self.meeting_participants.is_empty()
                && self.meeting_participant_count == Some(0)
            {
                div()
                    .text_size(px(12.))
                    .text_color(rgb(theme.muted))
                    .child(tr(
                        self.locale,
                        "meeting.prejoinNoParticipants",
                        "Ninguém entrou nesta reunião ainda.",
                    ))
                    .into_any_element()
            } else {
                let mut participant_names = self.meeting_participants.clone();
                let expected_count =
                    self.meeting_participant_count
                        .unwrap_or(participant_names.len() as u32) as usize;
                while participant_names.len() < expected_count {
                    participant_names.push(
                        tr(
                            self.locale,
                            "meeting.prejoinParticipantNameUnavailable",
                            "Participante",
                        )
                        .to_string(),
                    );
                }
                let rows = participant_names.iter().enumerate().map(|(index, name)| {
                    div()
                        .id(("prejoin-meeting-participant", index))
                        .w_full()
                        .min_h(px(30.))
                        .flex()
                        .items_center()
                        .px(px(8.))
                        .border_b_1()
                        .border_color(rgb(theme.color_rgb("meetingPrejoinDivider")))
                        .text_size(px(12.))
                        .text_color(rgb(theme.text))
                        .child(name.clone())
                });
                div()
                    .id("prejoin-meeting-participant-list")
                    .w_full()
                    .max_h(px(240.))
                    .overflow_y_scroll()
                    .children(rows)
                    .into_any_element()
            };
            Some(
                div()
                    .w(px(300.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .p(px(10.))
                    .rounded(px(7.))
                    .border_1()
                    .border_color(rgb(theme.color_rgb("meetingPrejoinBorder")))
                    .bg(rgb(theme.color_rgb("meetingPrejoinPanelBackground")))
                    .shadow(crate::ui::shared::floating_surface_shadow())
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.text))
                            .child(tr(
                                self.locale,
                                "meeting.prejoinParticipantsTitle",
                                "Pessoas na reunião",
                            )),
                    )
                    .child(participant_body),
            )
        } else {
            None
        };
        let participant_popover = participant_popover_content.and_then(|content| {
            let trigger_bounds = *self.meeting_participants_trigger_bounds.borrow();
            let trigger_bounds = trigger_bounds?;
            let popover_bounds_slot = Rc::clone(&self.meeting_participants_popover_bounds);
            Some(
                deferred(
                    anchored()
                        .attach(trigger_bounds, Anchor::BottomLeft)
                        .anchor(Anchor::TopLeft)
                        .offset(point(px(0.), px(6.)))
                        .snap_to_window_with_margin(px(8.))
                        .child(
                            div()
                                .on_children_prepainted(move |children, _, _| {
                                    *popover_bounds_slot.borrow_mut() = children.first().copied();
                                })
                                .child(content),
                        ),
                )
                .priority(100)
                .into_any_element(),
            )
        });
        let header = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(5.))
            .child(app_image("logo_st.png", 96.))
            .child(
                div()
                    .text_size(px(19.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(tr(
                        self.locale,
                        "meeting.prejoinHeading",
                        "Prévia da reunião",
                    )),
            )
            .child(
                div()
                    .w(px(title_width))
                    .h(px(34.))
                    .flex()
                    .items_center()
                    .px(px(12.))
                    .rounded(px(5.))
                    .border_1()
                    .border_color(rgb(theme.color_rgb("meetingPrejoinBorder")))
                    .bg(rgb(theme.color_rgb("meetingPrejoinPanelBackground")))
                    .text_size(px(13.))
                    .text_ellipsis()
                    .child(self.meeting_title.clone()),
            )
            .when(!self.calendar_event_id.is_empty(), |header| {
                let trigger_bounds_slot = Rc::clone(&self.meeting_participants_trigger_bounds);
                header.child(
                    div()
                        .on_children_prepainted(move |children, _, _| {
                            *trigger_bounds_slot.borrow_mut() = children.first().copied();
                        })
                        .child(
                            div()
                                .id("prejoin-meeting-participants-link")
                                .px(px(5.))
                                .py(px(2.))
                                .rounded(px(3.))
                                .text_size(px(12.))
                                .text_color(rgb(theme.brand_bright))
                                .underline()
                                .hover(|style| {
                                    style.bg(rgb(theme.color_rgb("meetingPrejoinControlHover")))
                                })
                                .cursor_pointer()
                                .on_mouse_up(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.meeting_participants_open =
                                            !this.meeting_participants_open;
                                        if !this.meeting_participants_open {
                                            *this
                                                .meeting_participants_popover_bounds
                                                .borrow_mut() = None;
                                        }
                                        cx.notify();
                                    }),
                                )
                                .child(participants_link_label),
                        ),
                )
            });

        let can_join = !self.preparing_meeting
            && (!self.join_url.trim().is_empty()
                || (self.create_on_join && self.join_issue.is_empty()));
        let can_retry_create = !self.preparing_meeting
            && self.join_url.trim().is_empty()
            && serde_json::from_str::<serde_json::Value>(&self.join_issue)
                .ok()
                .and_then(|issue| issue.get("retryable").and_then(serde_json::Value::as_bool))
                .unwrap_or(false);
        let meeting_action_available = can_join || can_retry_create;
        let meeting_action_label = if self.preparing_meeting {
            tr(self.locale, "meeting.joining", "Conectando…")
        } else if can_retry_create {
            tr(self.locale, "meeting.retry", "Tentar novamente")
        } else {
            tr(self.locale, "meeting.joinNow", "Ingressar agora")
        };

        let actions = div()
            .w_full()
            .flex()
            .justify_end()
            .gap(px(8.))
            .child(
                div()
                    .id("prejoin-cancel")
                    .role(gpui::Role::Button)
                    .aria_label(tr(self.locale, "meeting.cancel", "Cancelar"))
                    .h(px(36.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .px(px(14.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(theme.color_rgb("meetingPrejoinBorder")))
                    .bg(rgb(theme.color_rgb("meetingPrejoinCancelBackground")))
                    .text_size(px(13.))
                    .hover(|style| style.bg(rgb(theme.color_rgb("meetingPrejoinControlHover"))))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.visible = false;
                        this.dispatch(MeetingPrejoinAction::Cancel, cx);
                    }))
                    .child(tr(self.locale, "meeting.cancel", "Cancelar")),
            )
            .child(
                div()
                    .id("prejoin-join")
                    .role(gpui::Role::Button)
                    .aria_label(meeting_action_label.clone())
                    .h(px(36.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .px(px(16.))
                    .rounded(px(4.))
                    .bg(rgb(if !meeting_action_available {
                        theme.color_rgb("meetingPrejoinDisabledBackground")
                    } else {
                        theme.color_rgb("meetingPrejoinJoinBackground")
                    }))
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rgb(if !meeting_action_available {
                        theme.color_rgb("meetingPrejoinDisabledText")
                    } else {
                        theme.color_rgb("meetingPrejoinJoinForeground")
                    }))
                    .when(meeting_action_available, |element| {
                        element
                            .cursor_pointer()
                            .hover(|style| style.bg(rgb(theme.color_rgb("brandHover"))))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let action =
                                    if this.join_url.trim().is_empty() && !this.create_on_join {
                                        this.preparing_meeting = true;
                                        this.join_issue.clear();
                                        MeetingPrejoinAction::RetryCreate
                                    } else {
                                        // The child view can repaint this lightweight local
                                        // presentation before the root consumes its queued intent.
                                        // That keeps a loading button and live camera preview from
                                        // appearing as an intermediate frame.
                                        this.show_connecting(cx);
                                        MeetingPrejoinAction::Join {
                                            camera_enabled: this.camera_on,
                                            microphone_enabled: this.microphone_on,
                                            audio_mode: this.audio_mode,
                                        }
                                    };
                                this.dispatch(action, cx);
                            }))
                    })
                    .child(meeting_action_label),
            );

        let content = div()
            .w(px(content_width))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .child(header)
            .child(panels)
            .child(actions)
            .when(!self.join_issue.is_empty(), |element| {
                element.child(
                    div()
                        .w_full()
                        .text_right()
                        .text_size(px(12.))
                        .text_color(rgb(theme.danger))
                        .child(localize_backend_text(self.locale, &self.join_issue)),
                )
            });

        let open_menu = self.open_device_menu;
        let trigger_bounds =
            open_menu.and_then(|menu| self.device_trigger_bounds.borrow()[menu.index()]);
        let popover_bounds = *self.device_popover_bounds.borrow();
        let participant_trigger_bounds = *self.meeting_participants_trigger_bounds.borrow();
        let participant_popover_bounds = *self.meeting_participants_popover_bounds.borrow();

        let show_titlebar = !cfg!(target_os = "linux") || client_titlebar;
        let more_button = div()
            .size(px(MEETING_TITLEBAR_MORE_BUTTON_SIZE_PHYSICAL / scale_factor))
            .flex()
            .items_center()
            .justify_center()
            .rounded_sm()
            .hover(|style| style.bg(rgb(theme.color_rgb("meetingPrejoinControlHover"))))
            .cursor_pointer()
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.more_actions_open = !this.more_actions_open;
                    this.close_device_menu();
                    cx.notify();
                }),
            )
            .child(fluent_icon(
                "MoreHorizontalRegular",
                if theme.is_dark { "muted" } else { "light" },
                MEETING_TITLEBAR_MORE_ICON_SIZE_PHYSICAL / scale_factor,
            ));

        div()
            .relative()
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .track_focus(&focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .when(
                open_menu.is_some() || self.meeting_participants_open,
                |root| {
                    root.capture_any_mouse_down(cx.listener(
                        move |this, event: &MouseDownEvent, _, cx| {
                            let in_trigger = trigger_bounds
                                .is_some_and(|bounds| bounds.contains(&event.position));
                            let in_popover = popover_bounds
                                .is_some_and(|bounds| bounds.contains(&event.position));
                            let in_participant_trigger = participant_trigger_bounds
                                .is_some_and(|bounds| bounds.contains(&event.position));
                            let in_participant_popover = participant_popover_bounds
                                .is_some_and(|bounds| bounds.contains(&event.position));
                            if this.meeting_participants_open
                                && !in_participant_trigger
                                && !in_participant_popover
                            {
                                this.meeting_participants_open = false;
                                *this.meeting_participants_popover_bounds.borrow_mut() = None;
                                cx.notify();
                            }
                            if open_menu.is_some() && !in_trigger && !in_popover {
                                this.close_device_menu();
                                cx.notify();
                            }
                        },
                    ))
                },
            )
            .font(crate::ui::theme::application_ui_font())
            .bg(rgb(theme.color_rgb("meetingPrejoinWindowBackground")))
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
            .text_color(rgb(theme.text))
            .child(if show_titlebar {
                div()
                    .w_full()
                    .h(px(MEETING_TITLEBAR_HEIGHT_POINTS))
                    .flex()
                    .items_center()
                    .gap(px(MEETING_TITLEBAR_CONTENT_GAP_PHYSICAL / scale_factor))
                    .pl(if cfg!(target_os = "macos") {
                        px(MEETING_TITLEBAR_CONTENT_LEFT_INSET_MACOS_POINTS)
                    } else {
                        px(12.)
                    })
                    .pr(px(12.))
                    .bg(rgb(theme.color_rgb("meetingPrejoinTitlebarBackground")))
                    .when(window_corners.top_left, |titlebar| {
                        titlebar.rounded_tl(window_corner_radius)
                    })
                    .when(window_corners.top_right, |titlebar| {
                        titlebar.rounded_tr(window_corner_radius)
                    })
                    .child(drag_region)
                    .child(more_button)
                    .child(avatar)
                    .when(client_titlebar, |bar| {
                        bar.child(client_window_controls(
                            theme,
                            self.locale,
                            window,
                            cx.listener(|this, _, _, cx| {
                                this.dispatch(MeetingPrejoinAction::Cancel, cx)
                            }),
                        ))
                    })
            } else {
                div()
                    .absolute()
                    .top(px(6.))
                    .right(px(12.))
                    .child(more_button)
            })
            .child(
                div()
                    .w_full()
                    .flex_grow(1.)
                    .flex()
                    .justify_center()
                    .items_center()
                    .overflow_hidden()
                    .px(px(24.))
                    .child(content),
            )
            .child(
                div()
                    .w_full()
                    .h(px(34.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.))
                    .text_color(rgb(theme.brand_bright))
                    .child(tr(self.locale, "meeting.helpLink", "Precisa de ajuda?")),
            )
            .child(actions_menu)
            .child(self.device_popover(cx))
            .when_some(participant_popover, |root, popover| root.child(popover))
            .into_any_element()
    }
}

impl Focusable for MeetingPrejoin {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.focus_handle
            .clone()
            .unwrap_or_else(|| cx.focus_handle())
    }
}

pub(super) fn user_initials(name: &str) -> String {
    let mut words = name.split_whitespace();
    let Some(first) = words.next() else {
        return "?".to_owned();
    };
    let initials = if let Some(last) = words.next_back() {
        first
            .chars()
            .take(1)
            .chain(last.chars().take(1))
            .collect::<String>()
    } else {
        first.chars().take(2).collect::<String>()
    };
    initials.to_uppercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reopening_prejoin_clears_window_state_but_keeps_media_preferences() {
        let mut prejoin = MeetingPrejoin::default();
        prejoin.camera_on = true;
        prejoin.microphone_on = true;
        prejoin.join_url = "https://teams.example/join".into();
        prejoin.preparing_meeting = true;
        prejoin.join_issue = "old meeting error".into();
        prejoin.camera_state = CameraPreviewState::Error;
        prejoin.camera_issue = "camera unavailable".into();
        prejoin.audio_mode = AudioMode::None;
        prejoin.audio_test_active = true;
        prejoin.open_device_menu = Some(MediaDeviceMenu::Camera);
        prejoin.more_actions_open = true;
        prejoin.window_always_on_top = true;

        prejoin.reset_for_new_window();

        assert!(prejoin.join_url.is_empty());
        assert!(!prejoin.preparing_meeting);
        assert!(prejoin.join_issue.is_empty());
        assert!(prejoin.camera_issue.is_empty());
        assert!(prejoin.camera_state == CameraPreviewState::Requesting);
        assert!(prejoin.audio_mode == AudioMode::Computer);
        assert!(!prejoin.audio_test_active);
        assert!(prejoin.open_device_menu.is_none());
        assert!(!prejoin.more_actions_open);
        assert!(!prejoin.window_always_on_top);
        assert!(!prejoin.visible);
        assert!(prejoin.camera_on);
        assert!(prejoin.microphone_on);
    }

    fn device(id: &str, description: &str) -> MediaDevice {
        MediaDevice {
            id: id.into(),
            description: description.into(),
        }
    }

    #[test]
    fn hotplug_preserves_selected_camera_by_id_and_keeps_dropdown_open() {
        let mut prejoin = MeetingPrejoin::default();
        prejoin.camera_on = true;
        prejoin.camera_state = CameraPreviewState::Ready;
        prejoin.set_devices(
            vec![
                device("cam-builtin", "Câmera do MacBook Pro"),
                device("cam-usb", "USB Camera"),
            ],
            vec![device("mic-1", "Microfone padrão")],
            vec![device("spk-1", "Alto-falante padrão")],
        );
        prejoin.selected_camera = 0;
        prejoin.open_device_menu = Some(MediaDeviceMenu::Camera);
        prejoin.highlighted_device_index = Some(1);

        // New virtual camera appears first; builtin shifts to index 1.
        let action = prejoin.apply_discovered_devices(
            vec![
                device("cam-iriun", "Iriun Camera"),
                device("cam-builtin", "Câmera do MacBook Pro"),
                device("cam-usb", "USB Camera"),
            ],
            vec![device("mic-1", "Microfone padrão")],
            vec![device("spk-1", "Alto-falante padrão")],
        );

        assert!(action.is_none());
        assert_eq!(prejoin.selected_camera, 1);
        assert_eq!(prejoin.camera_devices[1].id, "cam-builtin");
        assert!(prejoin.open_device_menu == Some(MediaDeviceMenu::Camera));
        assert_eq!(prejoin.highlighted_device_index, Some(1));
    }

    #[test]
    fn disconnecting_selected_active_camera_switches_to_fallback_camera() {
        let mut prejoin = MeetingPrejoin::default();
        prejoin.camera_on = true;
        prejoin.camera_state = CameraPreviewState::Ready;
        prejoin.set_devices(
            vec![
                device("cam-builtin", "Câmera do MacBook Pro"),
                device("cam-iriun", "Iriun Camera"),
            ],
            vec![],
            vec![],
        );
        prejoin.selected_camera = 1;
        prejoin.open_device_menu = Some(MediaDeviceMenu::Camera);
        prejoin.highlighted_device_index = Some(1);

        // Iriun Camera disconnects while selected and dropdown is open.
        let action = prejoin.apply_discovered_devices(
            vec![device("cam-builtin", "Câmera do MacBook Pro")],
            vec![],
            vec![],
        );

        assert_eq!(prejoin.selected_camera, 0);
        assert!(matches!(
            action,
            Some(MeetingPrejoinAction::SelectCamera(ref id)) if id == "cam-builtin"
        ));
        assert!(prejoin.camera_state == CameraPreviewState::Requesting);
        assert!(prejoin.open_device_menu == Some(MediaDeviceMenu::Camera));
        assert_eq!(prejoin.highlighted_device_index, Some(0));
    }

    #[test]
    fn disconnecting_last_camera_marks_error_and_reconnecting_recovers() {
        let mut prejoin = MeetingPrejoin::default();
        prejoin.camera_on = true;
        prejoin.camera_state = CameraPreviewState::Ready;
        prejoin.set_devices(
            vec![device("cam-builtin", "Câmera do MacBook Pro")],
            vec![],
            vec![],
        );

        let disconnected = prejoin.apply_discovered_devices(vec![], vec![], vec![]);
        assert!(disconnected.is_none());
        assert!(prejoin.camera_state == CameraPreviewState::Error);
        assert!(prejoin.camera_preview_image.is_none());

        let reconnected = prejoin.apply_discovered_devices(
            vec![device("cam-builtin", "Câmera do MacBook Pro")],
            vec![],
            vec![],
        );
        assert!(matches!(
            reconnected,
            Some(MeetingPrejoinAction::SelectCamera(ref id)) if id == "cam-builtin"
        ));
        assert!(prejoin.camera_state == CameraPreviewState::Requesting);
    }
}
