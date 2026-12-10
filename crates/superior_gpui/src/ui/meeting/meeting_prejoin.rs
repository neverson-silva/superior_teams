use crate::ui::{
    assets::{fluent_icon, image},
    i18n::{Locale, tr},
    theme::Theme,
};
use gpui::{
    Animation, AnimationExt, Context, Entity, InteractiveElement, MouseButton, ObjectFit, Render,
    RenderImage, Window, div, img, prelude::*, px, rgb,
};
use std::{rc::Rc, sync::Arc, time::Duration};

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

#[derive(Clone, PartialEq, Eq)]
pub enum MeetingPrejoinAction {
    Join {
        camera_enabled: bool,
        microphone_enabled: bool,
        audio_mode: AudioMode,
    },
    Cancel,
    ToggleCamera(bool),
    ToggleMicrophone(bool),
    SelectAudioMode(AudioMode),
    SelectCamera(String),
    SelectMicrophone(String),
    SelectSpeaker(String),
    TestAudio(bool),
    OpenEffects,
    SelectBackground(String),
}

pub struct MeetingPrejoin {
    pub theme: Theme,
    pub locale: Locale,
    pub meeting_title: String,
    pub join_url: String,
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
            meeting_title: "Reunião instantânea".into(),
            join_url: String::new(),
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
                description: "Câmera padrão".into(),
            }],
            microphone_devices: vec![MediaDevice {
                id: "default-microphone".into(),
                description: "Microfone padrão".into(),
            }],
            speaker_devices: vec![MediaDevice {
                id: "default-speaker".into(),
                description: "Alto-falante padrão".into(),
            }],
            selected_camera: 0,
            selected_microphone: 0,
            selected_speaker: 0,
            open_device_menu: None,
            visible: true,
            last_action: None,
            action_handler: None,
            effects_panel: None,
        }
    }
}

impl MeetingPrejoin {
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
        handler: impl Fn(MeetingPrejoinAction) + 'static,
    ) -> Self {
        let mut view = Self::new(theme, locale);
        view.action_handler = Some(Rc::new(handler));
        view
    }
    pub fn set_action_handler(&mut self, handler: impl Fn(MeetingPrejoinAction) + 'static) {
        self.action_handler = Some(Rc::new(handler));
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
        self.camera_devices = cameras;
        self.microphone_devices = microphones;
        self.speaker_devices = speakers;
        self.open_device_menu = None;
        self.selected_camera = self
            .selected_camera
            .min(self.camera_devices.len().saturating_sub(1));
        self.selected_microphone = self
            .selected_microphone
            .min(self.microphone_devices.len().saturating_sub(1));
        self.selected_speaker = self
            .selected_speaker
            .min(self.speaker_devices.len().saturating_sub(1));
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
        self.camera_state = state;
        self.camera_issue = issue.into();
        if state == CameraPreviewState::Off || state == CameraPreviewState::Error {
            self.camera_preview_image = None;
        }
    }
    pub fn set_camera_preview_image(&mut self, image: Option<Arc<RenderImage>>) {
        self.camera_preview_image = image;
        if self.camera_preview_image.is_some() && self.camera_on {
            self.camera_state = CameraPreviewState::Ready;
            self.camera_issue.clear();
        }
    }
    pub fn set_join_status(&mut self, preparing: bool, issue: impl Into<String>) {
        self.preparing_meeting = preparing;
        self.join_issue = issue.into();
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
        self.dispatch(MeetingPrejoinAction::ToggleCamera(self.camera_on), cx);
    }
    fn microphone_toggle(&mut self, cx: &mut Context<Self>) {
        self.microphone_on = !self.microphone_on;
        self.microphone_toggle_generation = self.microphone_toggle_generation.wrapping_add(1);
        self.dispatch(
            MeetingPrejoinAction::ToggleMicrophone(self.microphone_on),
            cx,
        );
    }
    fn toggle_device_menu(&mut self, menu: MediaDeviceMenu, cx: &mut Context<Self>) {
        self.open_device_menu = if self.open_device_menu == Some(menu) {
            None
        } else {
            Some(menu)
        };
        cx.notify();
    }

    fn select_device(&mut self, menu: MediaDeviceMenu, index: usize, cx: &mut Context<Self>) {
        let action = match menu {
            MediaDeviceMenu::Camera => self
                .camera_devices
                .get(index)
                .map(|device| device.id.clone())
                .map(|id| {
                    self.selected_camera = index;
                    self.camera_issue.clear();
                    if self.camera_on {
                        self.camera_state = CameraPreviewState::Requesting;
                    }
                    MeetingPrejoinAction::SelectCamera(id)
                }),
            MediaDeviceMenu::Microphone => self
                .microphone_devices
                .get(index)
                .map(|device| device.id.clone())
                .map(|id| {
                    self.selected_microphone = index;
                    MeetingPrejoinAction::SelectMicrophone(id)
                }),
            MediaDeviceMenu::Speaker => self
                .speaker_devices
                .get(index)
                .map(|device| device.id.clone())
                .map(|id| {
                    self.selected_speaker = index;
                    MeetingPrejoinAction::SelectSpeaker(id)
                }),
        };
        self.open_device_menu = None;
        if let Some(action) = action {
            self.dispatch(action, cx);
        } else {
            cx.notify();
        }
    }

    fn device_toggle(&self, menu: MediaDeviceMenu, cx: &mut Context<Self>) -> gpui::Div {
        let theme = self.theme;
        let enabled = match menu {
            MediaDeviceMenu::Camera => self.camera_on,
            MediaDeviceMenu::Microphone => self.microphone_on,
            MediaDeviceMenu::Speaker => false,
        };
        let animation_key = match menu {
            MediaDeviceMenu::Camera => "prejoin-camera-toggle",
            MediaDeviceMenu::Microphone => "prejoin-microphone-toggle",
            MediaDeviceMenu::Speaker => "prejoin-speaker-toggle",
        };
        let animation_generation = match menu {
            MediaDeviceMenu::Camera => self.camera_toggle_generation,
            MediaDeviceMenu::Microphone => self.microphone_toggle_generation,
            MediaDeviceMenu::Speaker => 0,
        };
        let knob = div()
            .absolute()
            .top(px(1.))
            .size(px(16.))
            .rounded_full()
            .bg(rgb(if enabled {
                theme.color_rgb("cameraDisabledBackground")
            } else {
                theme.muted
            }));
        let knob = if animation_generation == 0 {
            knob.left(px(if enabled { 21. } else { 1. }))
                .into_any_element()
        } else {
            knob.with_animation(
                (animation_key, animation_generation),
                Animation::new(Duration::from_millis(140)),
                move |element, delta| {
                    let start = if enabled { 1.0 } else { 21.0 };
                    let end = if enabled { 21.0 } else { 1.0 };
                    element.left(px(start + (end - start) * delta))
                },
            )
            .into_any_element()
        };
        div()
            .relative()
            .w(px(40.))
            .h(px(20.))
            .rounded_full()
            .border_1()
            .border_color(rgb(if enabled {
                theme.brand
            } else {
                theme.color_rgb("cameraPreviewBorder")
            }))
            .bg(rgb(if enabled {
                theme.brand
            } else {
                theme.color_rgb("deviceToggleBackground")
            }))
            .cursor_pointer()
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    match menu {
                        MediaDeviceMenu::Camera => this.camera_toggle(cx),
                        MediaDeviceMenu::Microphone => this.microphone_toggle(cx),
                        MediaDeviceMenu::Speaker => {}
                    }
                    cx.stop_propagation();
                }),
            )
            .child(knob)
    }

    fn device_picker(
        &self,
        menu: MediaDeviceMenu,
        icon: &'static str,
        name: String,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.theme;
        let (devices, selected_index) = match menu {
            MediaDeviceMenu::Camera => (&self.camera_devices, self.selected_camera),
            MediaDeviceMenu::Microphone => (&self.microphone_devices, self.selected_microphone),
            MediaDeviceMenu::Speaker => (&self.speaker_devices, self.selected_speaker),
        };
        let is_open = self.open_device_menu == Some(menu);
        let menu_element = if is_open {
            div()
                .absolute()
                .top(px(36.))
                .left(px(0.))
                .w(px(280.))
                .flex()
                .flex_col()
                .gap_1()
                .p(px(6.))
                .rounded_md()
                .border_1()
                .border_color(rgb(t.line))
                .bg(rgb(t.surface))
                .children(devices.iter().enumerate().map(|(index, device)| {
                    let description = device.description.clone();
                    let selected = selected_index == index;
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .p(px(8.))
                        .rounded_sm()
                        .bg(rgb(if selected { t.surface2 } else { t.surface }))
                        .text_color(rgb(t.text))
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.select_device(menu, index, cx);
                            }),
                        )
                        .child(description)
                        .child(if selected { "✓" } else { "" })
                }))
        } else {
            div()
        };

        div()
            .relative()
            .flex_grow(1.)
            .min_w(px(0.))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px(px(10.))
                    .py(px(7.))
                    .rounded_sm()
                    .bg(rgb(t.surface2))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| this.toggle_device_menu(menu, cx)),
                    )
                    .child(fluent_icon(icon, "muted", 17.))
                    .child(div().flex_grow(1.).text_size(px(12.)).child(name))
                    .child("⌄")
                    .child(if menu == MediaDeviceMenu::Speaker {
                        div().size_0()
                    } else {
                        self.device_toggle(menu, cx)
                    }),
            )
            .child(menu_element)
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
            .h(px(46.))
            .flex()
            .items_center()
            .gap_3()
            .px(px(16.))
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(if active {
                theme.brand
            } else {
                theme.color_rgb("cameraPreviewBorder")
            }))
            .bg(rgb(if active {
                theme.surface2
            } else {
                theme.surface
            }))
            .opacity(if enabled { 1. } else { 0.62 })
            .cursor_pointer()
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
                    .size(px(20.))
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
                            .size(px(10.))
                            .rounded_full()
                            .bg(rgb(theme.brand_bright))
                    } else {
                        div().size_0()
                    }),
            )
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(if enabled { theme.text } else { theme.muted }))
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
            panel.update(cx, move |panel, cx| {
                panel.selected_background = selected_background;
                panel.open();
                cx.notify();
            });
        }
        self.dispatch(MeetingPrejoinAction::OpenEffects, cx);
    }
}

impl Render for MeetingPrejoin {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.visible {
            return div().size_0();
        }

        let t = self.theme;
        let camera_name = self
            .camera_devices
            .get(self.selected_camera)
            .map(|device| device.description.clone())
            .unwrap_or_else(|| "Câmera indisponível".into());
        let microphone_name = self
            .microphone_devices
            .get(self.selected_microphone)
            .map(|device| device.description.clone())
            .unwrap_or_else(|| "Microfone indisponível".into());
        let speaker_name = self
            .speaker_devices
            .get(self.selected_speaker)
            .map(|device| device.description.clone())
            .unwrap_or_else(|| "Alto-falante indisponível".into());
        let camera_icon = if self.camera_state == CameraPreviewState::Error || !self.camera_on {
            "VideoOffRegular"
        } else {
            "CameraRegular"
        };
        let effects_label = if self.background_choice == "none" {
            ""
        } else if self.background_choice == "blur" {
            "blur"
        } else {
            "custom"
        };
        let preview_image = self.camera_preview_image.clone();

        div()
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .items_center()
            .gap_3()
            .p(px(24.))
            .bg(rgb(t.surface))
            .text_color(rgb(t.text))
            .child(image("microsoft-teams-startup.png", 48.))
            .child(
                div()
                    .text_size(px(20.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(tr(
                        self.locale,
                        "meeting.prejoinHeading",
                        "Prévia da reunião",
                    )),
            )
            .child(
                div()
                    .w(px(360.))
                    .h(px(40.))
                    .flex()
                    .items_center()
                    .px(px(16.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(t.color_rgb("cameraPreviewBorder")))
                    .bg(rgb(t.surface2))
                    .text_size(px(16.))
                    .child(self.meeting_title.clone()),
            )
            .child(
                div()
                    .w_full()
                    .flex_grow(1.)
                    .flex()
                    .gap_4()
                    .justify_center()
                    .items_start()
                    .child(
                        div()
                            .flex_grow(1.)
                            .max_w(px(620.))
                            .flex()
                            .flex_col()
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(t.color_rgb("cameraPreviewBorder")))
                            .bg(rgb(t.surface))
                            .child(
                                div()
                                    .relative()
                                    .w_full()
                                    .h(px(349.))
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .justify_center()
                                    .gap_3()
                                    .bg(rgb(t.surface2))
                                    .when_some(preview_image, |this, frame| {
                                        this.child(
                                            img(frame)
                                                .size_full()
                                                .object_fit(ObjectFit::Cover),
                                        )
                                    })
                                    .when(self.camera_preview_image.is_none(), |this| {
                                        this.child(fluent_icon(camera_icon, "muted", 34.))
                                            .child(if self.camera_state == CameraPreviewState::Requesting {
                                                div()
                                                    .text_size(px(12.))
                                                    .text_color(rgb(t.brand_bright))
                                                    .child("◌")
                                            } else {
                                                div()
                                            })
                                            .child(
                                                div()
                                                    .text_size(px(14.))
                                                    .text_color(rgb(
                                                        if self.camera_state == CameraPreviewState::Error {
                                                            t.danger
                                                        } else {
                                                            t.muted
                                                        },
                                                    ))
                                                    .child(match self.camera_state {
                                                        CameraPreviewState::Off => tr(
                                                            self.locale,
                                                            "meeting.cameraOffTitle",
                                                            "Sua câmera está desativada",
                                                        ).to_string(),
                                                        CameraPreviewState::Requesting => tr(
                                                            self.locale,
                                                            "meeting.connectingCamera",
                                                            "Conectando à câmera…",
                                                        ).to_string(),
                                                        CameraPreviewState::Ready => camera_name.clone(),
                                                        CameraPreviewState::Error => {
                                                            if self.camera_issue.is_empty() {
                                                                tr(
                                                                    self.locale,
                                                                    "meeting.cameraPermissionIssue",
                                                                    "Não foi possível acessar a câmera.",
                                                                ).to_string()
                                                            } else {
                                                                self.camera_issue.clone()
                                                            }
                                                        }
                                                    }),
                                            )
                                    })
                                    .when(self.camera_state == CameraPreviewState::Ready, |this| {
                                        this.child(
                                            div()
                                                .absolute()
                                                .bottom(px(12.))
                                                .left(px(12.))
                                                .size(px(28.))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .rounded_full()
                                                .bg(gpui::rgba(0x00000085))
                                                .child(fluent_icon("CameraRegular", "light", 16.)),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .p(px(10.))
                                    .border_t_1()
                                    .border_color(rgb(t.line))
                                    .child(self.device_picker(
                                        MediaDeviceMenu::Camera,
                                        "CameraRegular",
                                        camera_name,
                                        cx,
                                    ))
                                    .child(div().w(px(1.)).h(px(28.)).bg(rgb(t.line)))
                                    .child(
                                        div()
                                            .px(px(10.))
                                            .py(px(7.))
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .rounded_sm()
                                            .hover(|style| style.bg(rgb(t.surface2)))
                                            .cursor_pointer()
                                            .on_mouse_up(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    this.open_effects_panel(cx)
                                                }),
                                            )
                                            .child(fluent_icon("SparkleRegular", "muted", 16.))
                                            .child(tr(
                                                self.locale,
                                                "meeting.effectsAndAvatars",
                                                "Efeitos e avatares",
                                            )),
                                    )
                                    .child(div().flex_grow(1.))
                                    .child(if effects_label.is_empty() {
                                        div()
                                    } else {
                                        div().text_size(px(11.)).text_color(rgb(t.muted)).child(
                                            if effects_label == "blur" {
                                                tr(
                                                    self.locale,
                                                    "meeting.backgroundSelectedBlur",
                                                    "Desfoque",
                                                )
                                            } else {
                                                tr(
                                                    self.locale,
                                                    "meeting.backgroundCustom",
                                                    "Personalizado",
                                                )
                                            },
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .w(px(390.))
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .p(px(14.))
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(rgb(if self.audio_mode == AudioMode::Computer {
                                        t.brand_bright
                                    } else {
                                        t.line
                                    }))
                                    .bg(rgb(t.surface))
                                    .child(
                                        div()
                                            .w_full()
                                            .h(px(52.))
                                            .flex()
                                            .items_center()
                                            .gap_3()
                                            .px(px(16.))
                                            .rounded_sm()
                                            .bg(rgb(if self.audio_mode == AudioMode::Computer {
                                                t.surface2
                                            } else {
                                                t.surface
                                            }))
                                            .cursor_pointer()
                                            .on_mouse_up(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    this.audio_mode = AudioMode::Computer;
                                                    this.dispatch(
                                                        MeetingPrejoinAction::SelectAudioMode(
                                                            AudioMode::Computer,
                                                        ),
                                                        cx,
                                                    );
                                                }),
                                            )
                                            .child(
                                                div()
                                                    .size(px(20.))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .rounded_full()
                                                    .border_1()
                                                    .border_color(rgb(
                                                        if self.audio_mode == AudioMode::Computer {
                                                            t.brand_bright
                                                        } else {
                                                            t.muted
                                                        },
                                                    ))
                                                    .child(
                                                        if self.audio_mode == AudioMode::Computer {
                                                            div()
                                                                .size(px(10.))
                                                                .rounded_full()
                                                                .bg(rgb(t.brand_bright))
                                                        } else {
                                                            div().size_0()
                                                        },
                                                    ),
                                            )
                                            .child(tr(
                                                self.locale,
                                                "meeting.computerAudio",
                                                "Áudio do computador",
                                            )),
                                    )
                                    .child(self.device_picker(
                                        MediaDeviceMenu::Microphone,
                                        "MicRegular",
                                        microphone_name,
                                        cx,
                                    ))
                                    .child(self.device_picker(
                                        MediaDeviceMenu::Speaker,
                                        "Speaker2Regular",
                                        speaker_name,
                                        cx,
                                    ))
                                    .child(
                                        div()
                                            .w_full()
                                            .text_right()
                                            .text_size(px(12.))
                                            .text_color(rgb(t.brand_bright))
                                            .cursor_pointer()
                                            .on_mouse_up(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    this.audio_test_active =
                                                        !this.audio_test_active;
                                                    this.dispatch(
                                                        MeetingPrejoinAction::TestAudio(
                                                            this.audio_test_active,
                                                        ),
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
                            )
                            .child(
                                div()
                                    .p(px(14.))
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(rgb(t.line))
                                    .bg(rgb(t.surface))
                                    .child(
                                        div()
                                            .text_size(px(14.))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .child(tr(
                                                self.locale,
                                                "meeting.audioOptions",
                                                "Opções de áudio",
                                            )),
                                    )
                                    .child(self.audio_option(
                                        Some(AudioMode::Phone),
                                        "meeting.phoneAudio",
                                        "Telefone",
                                        false,
                                        cx,
                                    ))
                                    .child(self.audio_option(
                                        None,
                                        "meeting.roomAudio",
                                        "Áudio da sala",
                                        false,
                                        cx,
                                    ))
                                    .child(self.audio_option(
                                        Some(AudioMode::None),
                                        "meeting.noAudio",
                                        "Sem áudio",
                                        true,
                                        cx,
                                    )),
                            ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        div()
                            .px(px(14.))
                            .py(px(9.))
                            .rounded_sm()
                            .bg(rgb(t.surface2))
                            .cursor_pointer()
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.visible = false;
                                    this.dispatch(MeetingPrejoinAction::Cancel, cx);
                                }),
                            )
                            .child(tr(self.locale, "meeting.cancel", "Cancelar")),
                    )
                    .child(
                        div()
                            .px(px(16.))
                            .py(px(9.))
                            .rounded_sm()
                            .bg(rgb(
                                if self.preparing_meeting || self.join_url.trim().is_empty() {
                                    t.muted2
                                } else {
                                    t.brand
                                },
                            ))
                            .text_color(rgb(0xffffff))
                            .cursor_pointer()
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    if !this.preparing_meeting && !this.join_url.trim().is_empty() {
                                        this.preparing_meeting = true;
                                        this.join_issue.clear();
                                        this.dispatch(
                                            MeetingPrejoinAction::Join {
                                                camera_enabled: this.camera_on,
                                                microphone_enabled: this.microphone_on,
                                                audio_mode: this.audio_mode,
                                            },
                                            cx,
                                        );
                                    }
                                    cx.notify();
                                }),
                            )
                            .child(if self.preparing_meeting {
                                tr(self.locale, "meeting.joining", "Entrando…")
                            } else {
                                tr(self.locale, "meeting.joinNow", "Ingressar agora")
                            }),
                    ),
            )
            .child(if self.join_issue.is_empty() {
                div()
            } else {
                div()
                    .w_full()
                    .text_center()
                    .text_size(px(12.))
                    .text_color(rgb(t.danger))
                    .child(self.join_issue.clone())
            })
            .child(
                div()
                    .mt(px(20.))
                    .text_size(px(12.))
                    .text_color(rgb(t.brand_bright))
                    .child(tr(self.locale, "meeting.helpLink", "Precisa de ajuda?")),
            )
    }
}
