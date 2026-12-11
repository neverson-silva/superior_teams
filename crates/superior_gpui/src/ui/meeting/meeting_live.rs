use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, tr},
    theme::Theme,
};
use gpui::{
    Animation, AnimationExt, Context, Entity, InteractiveElement, MouseButton, ObjectFit, Render,
    RenderImage, Window, div, img, linear_color_stop, linear_gradient, prelude::*, px, rgb,
};
use std::time::Duration;
use std::{rc::Rc, sync::Arc};
use superiorteams_media_engine::{VideoSourceInfo, VideoSourceKind};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MeetingPanel {
    None,
    People,
    Chat,
    Audio,
    Camera,
}

#[derive(Clone, PartialEq, Eq)]
pub struct MeetingParticipant {
    pub id: String,
    pub name: String,
    pub initials: String,
    pub color: u32,
    pub muted: bool,
    pub in_lobby: bool,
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
    pub elapsed_seconds: u64,
    pub microphone_on: bool,
    pub camera_on: bool,
    pub screen_share_active: bool,
    /// Latest decoded remote screen frame converted to a GPUI RenderImage by the presentation adapter.
    pub remote_screen_image: Option<Arc<RenderImage>>,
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
    pub more_open: bool,
    screen_source_picker_open: bool,
    screen_source_picker_loading: bool,
    screen_source_picker_issue: String,
    screen_sources: Vec<VideoSourceInfo>,
    pub reaction: String,
    pub chat_message: String,
    pub visible: bool,
    pub last_action: Option<MeetingLiveAction>,
    action_handler: Option<Rc<dyn Fn(MeetingLiveAction)>>,
    effects_panel: Option<Entity<super::MeetingEffectsPanel>>,
    timer_generation: u64,
    timer_running: bool,
    live_entry_generation: u64,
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
            elapsed_seconds: 0,
            microphone_on: false,
            camera_on: false,
            screen_share_active: false,
            remote_screen_image: None,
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
            more_open: false,
            screen_source_picker_open: false,
            screen_source_picker_loading: false,
            screen_source_picker_issue: String::new(),
            screen_sources: Vec::new(),
            reaction: String::new(),
            chat_message: String::new(),
            visible: true,
            last_action: None,
            action_handler: None,
            effects_panel: None,
            timer_generation: 0,
            timer_running: false,
            live_entry_generation: 0,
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
    pub fn set_effects_panel(&mut self, panel: Entity<super::MeetingEffectsPanel>) {
        self.effects_panel = Some(panel);
    }
    pub fn set_participants(&mut self, participants: Vec<MeetingParticipant>) {
        self.participants = participants;
    }
    pub fn set_call_state(&mut self, state: impl Into<String>, issue: impl Into<String>) {
        self.call_state = state.into();
        self.call_issue = issue.into();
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
    pub fn set_elapsed_seconds(&mut self, seconds: u64) {
        self.elapsed_seconds = seconds;
    }
    pub fn tick(&mut self) {
        if self.call_state == "connected" {
            self.elapsed_seconds = self.elapsed_seconds.saturating_add(1);
        }
    }
    pub fn reset_elapsed_timer(&mut self) {
        self.timer_generation = self.timer_generation.wrapping_add(1);
        self.timer_running = false;
        self.elapsed_seconds = 0;
    }

    pub fn begin_window_entry(&mut self, camera_on: bool) {
        self.live_entry_generation = self.live_entry_generation.wrapping_add(1);
        self.visible = true;
        self.call_state = "starting".into();
        self.call_issue.clear();
        self.participants.clear();
        self.network_stats = None;
        self.remote_screen_image = None;
        self.camera_on = camera_on;
        self.hand_raised = false;
        self.recording = false;
        self.focus_view = false;
        self.active_panel = MeetingPanel::None;
        self.selected_audio_output = "Padrão do sistema".into();
        self.selected_audio_input = "Padrão do sistema".into();
        self.noise_suppression = "Automático".into();
        self.music_mode = false;
        self.camera_device = "Padrão do sistema".into();
        self.background_choice = "none".into();
        self.auto_framing = false;
        self.adjust_brightness = false;
        self.soft_focus = false;
        self.more_open = false;
        self.screen_source_picker_open = false;
        self.screen_source_picker_loading = false;
        self.screen_source_picker_issue.clear();
        self.screen_sources.clear();
        self.reaction.clear();
        self.chat_message.clear();
        self.last_action = None;
        self.reset_elapsed_timer();
    }

    fn ensure_elapsed_timer(&mut self, cx: &mut Context<Self>) {
        if !self.visible || self.call_state != "connected" || self.timer_running {
            return;
        }

        self.timer_running = true;
        self.timer_generation = self.timer_generation.wrapping_add(1);
        let generation = self.timer_generation;
        cx.spawn(
            async move |view: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let should_continue = view
                    .update(cx, |view, cx| {
                        if view.timer_generation != generation {
                            false
                        } else if view.visible && view.call_state == "connected" {
                            view.tick();
                            cx.notify();
                            true
                        } else {
                            view.timer_running = false;
                            cx.notify();
                            false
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
    pub fn elapsed_label(&self) -> String {
        format!(
            "{:02}:{:02}",
            self.elapsed_seconds / 60,
            self.elapsed_seconds % 60
        )
    }
    fn open_panel(&mut self, panel: MeetingPanel, cx: &mut Context<Self>) {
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
            "PeopleRegular" => "PeopleRegular",
            "ChatRegular" => "ChatRegular",
            "CallEndRegular" => "CallEndRegular",
            "TimerRegular" => "TimerRegular",
            "ShieldCheckmarkRegular" => "ShieldCheckmarkRegular",
            _ => "MoreHorizontalRegular",
        }
    }
}

impl Render for MeetingLive {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_elapsed_timer(cx);
        let t = self.theme;
        if !self.visible {
            return div().size_0().into_any_element();
        }
        let participants = self.participants.clone();
        let visible_participant_count = if self.focus_view {
            participants.len().min(1)
        } else {
            participants.len()
        };
        let grid_width = (window.bounds().size.width / px(1.) - 32.).clamp(0., 1280.);
        let grid_height = (window.bounds().size.height / px(1.) - 96.).clamp(0., 680.);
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
        let panel = self.active_panel;
        div()
            .w_full()
            .h_full()
            .relative()
            .flex()
            .flex_col()
            .font(crate::ui::theme::application_ui_font())
            .bg(rgb(t.background))
            .text_color(rgb(t.text))
            .child(
                div()
                    .w_full()
                    .h(px(64.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px(px(12.))
                    .border_b_1()
                    .border_color(rgb(t.line))
                    .bg(rgb(t.surface))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(fluent_icon("ShieldCheckmarkRegular", "muted", 18.))
                            .child(fluent_icon("TimerRegular", "muted", 15.))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(t.muted))
                                    .child(self.elapsed_label()),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(t.muted))
                                    .truncate()
                                    .child(format!(
                                        "{} {}",
                                        participants.len(),
                                        tr(
                                            self.locale,
                                            "meeting.participantCountLabel",
                                            "participantes"
                                        )
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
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
                                cx,
                            ))
                            .child(self.device_chevron(
                                "meeting-microphone-device-chevron",
                                "Selecione dispositivos antes de ingressar",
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
                                false,
                                cx,
                            ))
                            .child(self.device_chevron(
                                "meeting-camera-device-chevron",
                                "A câmera ainda não está conectada à chamada",
                            ))
                            .child(self.toolbar_button(
                                "ShareAndroidRegular",
                                "meeting.share",
                                "Compartilhar",
                                self.screen_share_active,
                                self.call_state == "connected",
                                cx,
                            ))
                            .child(div().w(px(1.)).h(px(38.)).mx(px(5.)).bg(rgb(t.line)))
                            .child(self.toolbar_button(
                                "EmojiRegular",
                                "meeting.react",
                                "Reagir",
                                false,
                                false,
                                cx,
                            ))
                            .child(self.toolbar_button(
                                "PeopleRegular",
                                "meeting.people",
                                "Pessoas",
                                panel == MeetingPanel::People,
                                true,
                                cx,
                            ))
                            .child(self.toolbar_button(
                                "ChatRegular",
                                "meeting.chat",
                                "Chat",
                                panel == MeetingPanel::Chat,
                                true,
                                cx,
                            ))
                            .child(self.toolbar_button(
                                "OptionsRegular",
                                "meeting.controlsTitle",
                                "Controles",
                                false,
                                true,
                                cx,
                            ))
                            .child(self.toolbar_button(
                                "MoreHorizontalRegular",
                                "meeting.more",
                                "Mais",
                                self.more_open,
                                true,
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .w(px(66.))
                                    .h(px(56.))
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(2.))
                                    .rounded_sm()
                                    .hover(|style| style.bg(gpui::rgba(0x1acc141f)))
                                    .cursor_pointer()
                                    .on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.visible = false;
                                            this.dispatch(MeetingLiveAction::Leave, cx);
                                        }),
                                    )
                                    .child(fluent_icon("CallEndRegular", "danger", 20.))
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(rgb(t.danger))
                                            .truncate()
                                            .child(tr(self.locale, "meeting.leaveShort", "Sair")),
                                    ),
                            )
                            .child(self.more_chevron(cx)),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex_grow(1.)
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgb(if t.is_dark { 0x1f1f1f } else { t.background }))
                    .child(if participants.is_empty() {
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
                                self.call_issue.clone()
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
                    .child(if panel == MeetingPanel::None {
                        div()
                    } else {
                        self.panel_view(panel, cx)
                    })
                    .child(if self.more_open {
                        div()
                            .absolute()
                            .inset_0()
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.more_open = false;
                                    cx.notify();
                                }),
                            )
                            .child(self.more_menu(cx).on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|_, _, _, cx| cx.stop_propagation()),
                            ))
                    } else {
                        div()
                    })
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
                    }),
            )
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

    fn toolbar_button(
        &self,
        icon: &'static str,
        key: &'static str,
        fallback: &'static str,
        _active: bool,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.theme;
        let intent = match icon {
            "MicRegular" | "MicOffRegular" => 0,
            "CameraRegular" | "CameraOffRegular" => 1,
            "ShareAndroidRegular" => 2,
            "PeopleRegular" => 3,
            "ChatRegular" => 4,
            "OptionsRegular" => 5,
            _ => 6,
        };
        let unavailable_toggle =
            (intent == 0 && !self.microphone_on) || (intent == 1 && !self.camera_on);
        let label = tr(self.locale, key, fallback);
        let control_id = match intent {
            0 => "meeting-live-microphone",
            1 => "meeting-live-camera",
            2 => "meeting-live-share",
            3 => "meeting-live-people",
            4 => "meeting-live-chat",
            5 => "meeting-live-options",
            _ => "meeting-live-more",
        };
        let element = div()
            .id(control_id)
            .w(px(56.))
            .h(px(56.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(3.))
            .rounded_sm()
            .bg(gpui::rgba(0x00000000))
            .hover(|style| style.bg(rgb(t.color_rgb("surface3"))))
            .when(enabled, |this| this.cursor_pointer())
            .text_color(rgb(if enabled { t.text } else { t.muted2 }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    if enabled {
                        match intent {
                            0 => {
                                this.dispatch(
                                    MeetingLiveAction::ToggleMicrophone(!this.microphone_on),
                                    cx,
                                );
                            }
                            1 => {
                                this.dispatch(MeetingLiveAction::ToggleCamera(!this.camera_on), cx);
                            }
                            2 => {
                                this.dispatch(MeetingLiveAction::ShareScreen, cx);
                            }
                            3 => this.open_panel(MeetingPanel::People, cx),
                            4 => this.open_panel(MeetingPanel::Chat, cx),
                            5 | 6 => {
                                this.more_open = true;
                                cx.notify();
                            }
                            _ => {}
                        }
                        if intent < 3 {
                            cx.notify();
                        }
                    }
                }),
            )
            .child(fluent_icon(
                Self::glyph(icon),
                if unavailable_toggle {
                    "brand"
                } else if t.is_dark {
                    "light"
                } else {
                    "dark"
                },
                21.,
            ))
            .child(
                div()
                    .w_full()
                    .px(px(2.))
                    .text_size(px(9.))
                    .truncate()
                    .text_color(rgb(if unavailable_toggle {
                        t.brand_bright
                    } else {
                        t.text
                    }))
                    .child(label),
            );
        let unavailable_tooltip = match intent {
            1 => Some("A câmera ainda não está conectada à mídia da chamada"),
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

    fn device_chevron(&self, id: &'static str, tooltip: &'static str) -> impl IntoElement {
        let t = self.theme;
        div()
            .id(id)
            .w(px(20.))
            .h(px(54.))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(12.))
            .text_color(rgb(self.theme.muted))
            .child("⌄")
            .tooltip(move |_, cx| {
                cx.new(|_| crate::ui::shared::StyledToolTip::new(t, tooltip))
                    .into()
            })
    }

    fn more_chevron(&self, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .w(px(24.))
            .h(px(54.))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(12.))
            .text_color(rgb(self.theme.muted))
            .cursor_pointer()
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.more_open = true;
                    cx.notify();
                }),
            )
            .child("⌄")
    }

    fn participant_tile(
        &self,
        participant: &MeetingParticipant,
        tile_width: f32,
        tile_height: f32,
        first_participant: bool,
    ) -> impl IntoElement {
        let t = self.theme;
        let avatar_size = tile_width.min(tile_height) * 0.27;
        div()
            .w(px(tile_width))
            .h(px(tile_height))
            .min_h(px(210.))
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .border_1()
            .border_color(rgb(t.line))
            .bg(linear_gradient(
                180.,
                linear_color_stop(rgb(darken(participant.color, 1.75)), 0.),
                linear_color_stop(rgb(darken(participant.color, 2.8)), 1.),
            ))
            .child(
                div()
                    .size(px(avatar_size))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(rgb(participant.color))
                    .border_1()
                    .border_color(rgb(0xffffff))
                    .text_size(px((avatar_size * 0.3).max(24.)))
                    .text_color(rgb(0xffffff))
                    .child(participant.initials.clone()),
            )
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
                    .child(fluent_icon(
                        if participant.muted {
                            "MicOffRegular"
                        } else {
                            "MicRegular"
                        },
                        "light",
                        14.,
                    ))
                    .child(
                        div()
                            .max_w(px(250.))
                            .text_size(px(12.))
                            .text_color(rgb(0xffffff))
                            .child(format!(
                                "{}{}",
                                participant.name,
                                if participant.in_lobby {
                                    " · aguardando no lobby"
                                } else {
                                    ""
                                }
                            )),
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
    }

    fn panel_view(&self, panel: MeetingPanel, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let title = match panel {
            MeetingPanel::People => tr(self.locale, "meeting.people", "Participantes"),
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
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .children(self.participants.iter().map(|person| {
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
                                                " · aguardando no lobby"
                                            } else {
                                                ""
                                            }
                                        ))
                                        .truncate(),
                                )
                                .child(if person.muted {
                                    fluent_icon("MicOffRegular", "muted", 15.)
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

    fn more_menu(&self, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        div()
            .absolute()
            .top(px(64.))
            .right(px(14.))
            .w(px(280.))
            .flex()
            .flex_col()
            .gap_1()
            .p(px(9.))
            .rounded_md()
            .border_1()
            .border_color(rgb(t.line))
            .bg(rgb(t.surface))
            .child(
                div()
                    .p(px(8.))
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(tr(self.locale, "meeting.more", "Mais opções")),
            )
            .child(
                div()
                    .p(px(9.))
                    .rounded_sm()
                    .bg(rgb(t.surface2))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.focus_view = !this.focus_view;
                            this.more_open = false;
                            this.dispatch(MeetingLiveAction::ToggleFocusView(this.focus_view), cx);
                        }),
                    )
                    .child(if self.focus_view {
                        tr(self.locale, "meeting.galleryView", "Exibição de galeria")
                    } else {
                        tr(self.locale, "meeting.focusView", "Exibição de foco")
                    }),
            )
            .child(
                div()
                    .p(px(9.))
                    .rounded_sm()
                    .text_color(rgb(t.muted2))
                    .bg(rgb(t.surface2))
                    .child(if self.recording {
                        tr(self.locale, "meeting.stopRecording", "Parar gravação")
                    } else {
                        tr(self.locale, "meeting.startRecording", "Iniciar gravação")
                    }),
            )
            .child(
                div()
                    .p(px(9.))
                    .rounded_sm()
                    .text_color(rgb(t.muted2))
                    .bg(rgb(t.surface2))
                    .child(tr(self.locale, "meeting.raiseHand", "Levantar a mão")),
            )
            .child(
                div()
                    .p(px(9.))
                    .rounded_sm()
                    .text_color(rgb(t.danger))
                    .bg(rgb(t.surface2))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.visible = false;
                            this.dispatch(MeetingLiveAction::Leave, cx);
                        }),
                    )
                    .child(tr(self.locale, "meeting.leaveMeeting", "Sair da reunião")),
            )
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

fn darken(color: u32, divisor: f32) -> u32 {
    let r = (color >> 16) & 0xff;
    let g = (color >> 8) & 0xff;
    let b = color & 0xff;
    let darken_channel = |value: u32| (value as f32 / divisor).round() as u32;
    (darken_channel(r) << 16) | (darken_channel(g) << 8) | darken_channel(b)
}
