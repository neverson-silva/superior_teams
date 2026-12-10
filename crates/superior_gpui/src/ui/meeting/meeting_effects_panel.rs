use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, tr},
    theme::Theme,
};
use gpui::{
    Context, FocusHandle, InteractiveElement, MouseButton, Render, Window, div, prelude::*, px, rgb,
};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CameraAdjustment {
    AutoFraming,
    AdjustBrightness,
    SoftFocus,
}

#[derive(Clone, PartialEq, Eq)]
pub enum MeetingEffectsAction {
    SelectBackground(String),
    ToggleAdjustment(CameraAdjustment),
    SetSoftFocusStrength(u8),
    LoadCustomBackground,
    ToggleExpanded,
    Close,
}

type ContextActionHandler =
    dyn for<'a> Fn(MeetingEffectsAction, &mut Context<'a, MeetingEffectsPanel>);

pub struct MeetingEffectsPanel {
    pub theme: Theme,
    pub locale: Locale,
    pub visible: bool,
    pub selected_background: String,
    pub expanded: bool,
    pub auto_framing: bool,
    pub adjust_brightness: bool,
    pub soft_focus: bool,
    pub soft_focus_strength: u8,
    pub last_action: Option<MeetingEffectsAction>,
    action_handler: Option<Rc<dyn Fn(MeetingEffectsAction)>>,
    context_action_handler: Option<Rc<ContextActionHandler>>,
    focus_handle: Option<FocusHandle>,
    needs_focus: bool,
}

impl Default for MeetingEffectsPanel {
    fn default() -> Self {
        Self {
            theme: Theme::dark(),
            locale: Locale::PtBr,
            visible: false,
            selected_background: "none".into(),
            expanded: false,
            auto_framing: false,
            adjust_brightness: false,
            soft_focus: false,
            soft_focus_strength: 35,
            last_action: None,
            action_handler: None,
            context_action_handler: None,
            focus_handle: None,
            needs_focus: false,
        }
    }
}

impl MeetingEffectsPanel {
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
        handler: impl Fn(MeetingEffectsAction) + 'static,
    ) -> Self {
        let mut view = Self::new(theme, locale);
        view.action_handler = Some(Rc::new(handler));
        view
    }
    pub fn set_action_handler(&mut self, handler: impl Fn(MeetingEffectsAction) + 'static) {
        self.action_handler = Some(Rc::new(handler));
    }
    pub fn set_context_action_handler(
        &mut self,
        handler: impl for<'a> Fn(MeetingEffectsAction, &mut Context<'a, Self>) + 'static,
    ) {
        self.context_action_handler = Some(Rc::new(handler));
    }
    pub fn open(&mut self) {
        self.visible = true;
        self.last_action = None;
        self.needs_focus = true;
    }
    pub fn set_effects_state(
        &mut self,
        selected_background: impl Into<String>,
        expanded: bool,
        auto_framing: bool,
        adjust_brightness: bool,
        soft_focus: bool,
        soft_focus_strength: u8,
    ) {
        self.selected_background = selected_background.into();
        self.expanded = expanded;
        self.auto_framing = auto_framing;
        self.adjust_brightness = adjust_brightness;
        self.soft_focus = soft_focus;
        self.soft_focus_strength = soft_focus_strength.min(100);
    }
    fn toggle(&mut self, setting: CameraAdjustment, cx: &mut Context<Self>) {
        match setting {
            CameraAdjustment::AutoFraming => self.auto_framing = !self.auto_framing,
            CameraAdjustment::AdjustBrightness => self.adjust_brightness = !self.adjust_brightness,
            CameraAdjustment::SoftFocus => self.soft_focus = !self.soft_focus,
        }
        self.dispatch(MeetingEffectsAction::ToggleAdjustment(setting), cx);
    }
    fn dispatch(&mut self, action: MeetingEffectsAction, cx: &mut Context<Self>) {
        self.last_action = Some(action.clone());
        if let Some(handler) = &self.action_handler {
            handler(action.clone());
        }
        if let Some(handler) = &self.context_action_handler {
            handler(action, cx);
        }
        cx.notify();
    }
}

impl Render for MeetingEffectsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        if !self.visible {
            return div().size_0();
        }
        let focus = self
            .focus_handle
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        if self.needs_focus {
            window.focus(&focus, cx);
            self.needs_focus = false;
        }
        let panel_width = (window.bounds().size.width - px(32.)).min(px(360.));
        let panel_height = (window.bounds().size.height - px(28.)).min(px(if self.expanded {
            670.
        } else {
            435.
        }));
        let backgrounds: [(&str, &str, &str, &str); 5] = [
            ("none", "meeting.backgroundNone", "Nenhum", "none"),
            ("blur", "meeting.backgroundBlur", "Desfoque", "blur"),
            ("office", "meeting.backgroundOffice", "Escritório", "office"),
            ("bright", "meeting.backgroundBright", "Sala clara", "bright"),
            (
                "gradient",
                "meeting.backgroundGradient",
                "Gradiente",
                "gradient",
            ),
        ];
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(t.color("overlayModal"))
            .track_focus(&focus)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.visible = false;
                    this.dispatch(MeetingEffectsAction::Close, cx);
                }
            }))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(gpui::rgba(0x00000001))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.visible = false;
                            this.dispatch(MeetingEffectsAction::Close, cx);
                        }),
                    ),
            )
            .child(
                div()
                    .id("meeting-effects-content")
                    .w(panel_width)
                    .h(panel_height)
                    .max_h(panel_height)
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .gap_3()
                    .p(px(12.))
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
                                    .text_size(px(14.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(tr(
                                        self.locale,
                                        "meeting.backgroundPickerTitle",
                                        "Efeitos de vídeo",
                                    )),
                            )
                            .child(
                                div()
                                    .px(px(8.))
                                    .py(px(5.))
                                    .size(px(32.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_sm()
                                    .bg(rgb(t.surface2))
                                    .on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.visible = false;
                                            this.dispatch(MeetingEffectsAction::Close, cx);
                                        }),
                                    )
                                    .child(fluent_icon("DismissRegular", "muted", 16.)),
                            ),
                    )
                    .child(div().text_size(px(10.)).text_color(rgb(t.muted)).child(tr(
                        self.locale,
                        "meeting.backgroundTitle",
                        "Plano de fundo",
                    )))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .children(backgrounds.iter().map(|(key, label_key, fallback, kind)| {
                                let key_owned = (*key).to_owned();
                                let selected = self.selected_background == *key;
                                let label = match *key {
                                    "office" => match self.locale {
                                        Locale::Es => "Oficina".to_owned(),
                                        Locale::EnUs => "Office".to_owned(),
                                        Locale::Fr => "Bureau".to_owned(),
                                        _ => "Escritório".to_owned(),
                                    },
                                    "bright" => match self.locale {
                                        Locale::Es => "Sala luminosa".to_owned(),
                                        Locale::EnUs => "Bright room".to_owned(),
                                        Locale::Fr => "Pièce claire".to_owned(),
                                        _ => "Sala clara".to_owned(),
                                    },
                                    "gradient" => match self.locale {
                                        Locale::Es => "Degradado".to_owned(),
                                        Locale::EnUs => "Gradient".to_owned(),
                                        Locale::Fr => "Dégradé".to_owned(),
                                        _ => "Gradiente".to_owned(),
                                    },
                                    _ => tr(self.locale, label_key, fallback).to_string(),
                                };
                                let preview_color = match *kind {
                                    "none" => t.color_rgb("surface3"),
                                    "blur" => t.color_rgb("brandWash"),
                                    "office" => 0x46574d,
                                    "bright" => 0x9caaac,
                                    _ => 0x525086,
                                };
                                let preview_icon = match *kind {
                                    "none" => "PersonRegular",
                                    "blur" => "SparkleRegular",
                                    _ => "ImageAddRegular",
                                };
                                div()
                                    .w(px(if self.expanded { 160. } else { 100. }))
                                    .h(px(if self.expanded { 104. } else { 88. }))
                                    .p(px(5.))
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap(px(4.))
                                    .rounded_md()
                                    .border_1()
                                    .border_color(rgb(if selected {
                                        t.brand_bright
                                    } else {
                                        t.line
                                    }))
                                    .bg(rgb(if selected { t.color_rgb("brandWash") } else { t.surface }))
                                    .on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            this.selected_background = key_owned.clone();
                                            this.visible = false;
                                            this.dispatch(
                                                MeetingEffectsAction::SelectBackground(
                                                    key_owned.clone(),
                                                ),
                                                cx,
                                            );
                                        }),
                                    )
                                    .child(
                                        div()
                                            .relative()
                                            .w_full()
                                            .flex_grow(1.)
                                            .min_h(px(48.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .rounded_sm()
                                            .bg(rgb(preview_color))
                                            .child(fluent_icon(
                                                preview_icon,
                                                if *kind == "blur" { "brand" } else { "muted" },
                                                20.,
                                            ))
                                            .when(selected, |this| this.child(
                                                div()
                                                    .absolute()
                                                    .top(px(3.))
                                                    .right(px(3.))
                                                    .size(px(18.))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .rounded_full()
                                                    .bg(rgb(t.brand_bright))
                                                    .child(fluent_icon("CheckmarkRegular", "light", 11.)),
                                            )),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .text_size(px(9.))
                                            .text_color(rgb(t.text))
                                            .truncate()
                                            .child(label),
                                    )
                            })),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .w_full()
                                    .p(px(9.))
                                    .rounded_sm()
                                    .bg(rgb(t.surface2))
                                    .hover(|style| style.bg(rgb(t.color_rgb("lineSoft"))))
                                    .on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.selected_background = "custom".into();
                                            this.visible = false;
                                            this.dispatch(
                                                MeetingEffectsAction::LoadCustomBackground,
                                                cx,
                                            )
                                        }),
                                    )
                                    .child(tr(
                                        self.locale,
                                        "meeting.backgroundUpload",
                                        "Carregar imagem personalizada",
                                    )),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .p(px(8.))
                                    .rounded_sm()
                                    .bg(rgb(t.surface2))
                                    .on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.expanded = !this.expanded;
                                            this.dispatch(MeetingEffectsAction::ToggleExpanded, cx);
                                        }),
                                    )
                                    .child(if self.expanded {
                                        tr(self.locale, "meeting.backgroundSeeLess", "Ver menos")
                                    } else {
                                        tr(self.locale, "meeting.backgroundSeeMore", "Ver mais")
                                    }),
                            ),
                    )
                    .child(div().h(px(1.)).w_full().bg(rgb(t.line)))
                    .child(if self.expanded {
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(tr(
                                        self.locale,
                                        "meeting.cameraAdjustmentsTitle",
                                        "Ajustes da câmera",
                                    )),
                            )
                            .child(self.toggle_row(
                                "meeting.autoFraming",
                                "Enquadramento automático",
                                CameraAdjustment::AutoFraming,
                                self.auto_framing,
                                cx,
                            ))
                            .child(self.toggle_row(
                                "meeting.adjustBrightness",
                                "Ajustar brilho",
                                CameraAdjustment::AdjustBrightness,
                                self.adjust_brightness,
                                cx,
                            ))
                            .child(self.toggle_row(
                                "meeting.softFocus",
                                "Foco suave",
                                CameraAdjustment::SoftFocus,
                                self.soft_focus,
                                cx,
                            ))
                            .child(if self.soft_focus {
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(tr(
                                        self.locale,
                                        "meeting.softFocusStrength",
                                        "Intensidade",
                                    ))
                                    .child(
                                        div()
                                            .flex_grow(1.)
                                            .flex()
                                            .items_center()
                                            .children((0..=100).map(|step| {
                                                let value = step;
                                                let enabled = value <= self.soft_focus_strength as usize;
                                                div()
                                                    .flex_grow(1.)
                                                    .h(px(8.))
                                                    .rounded_full()
                                                    .bg(rgb(if enabled { t.brand_bright } else { t.surface2 }))
                                                    .cursor_pointer()
                                                    .on_mouse_up(
                                                        MouseButton::Left,
                                                        cx.listener(move |this, _, _, cx| {
                                                            this.soft_focus_strength = value as u8;
                                                            this.dispatch(
                                                                MeetingEffectsAction::SetSoftFocusStrength(value as u8),
                                                                cx,
                                                            );
                                                        }),
                                                    )
                                                    .on_mouse_move(cx.listener(move |this, event: &gpui::MouseMoveEvent, _, cx| {
                                                        if event.pressed_button == Some(MouseButton::Left)
                                                            && this.soft_focus_strength != value as u8
                                                        {
                                                            this.soft_focus_strength = value as u8;
                                                            this.dispatch(
                                                                MeetingEffectsAction::SetSoftFocusStrength(value as u8),
                                                                cx,
                                                            );
                                                        }
                                                    }))
                                            })),
                                    )
                                    .child(div().text_size(px(9.)).text_color(rgb(t.muted)).child(format!("{}%", self.soft_focus_strength)))
                            } else {
                                div()
                            })
                            .child(div().text_size(px(8.)).text_color(rgb(t.muted)).child(tr(
                                self.locale,
                                "meeting.backgroundHint",
                                "Escolha o que as outras pessoas verão quando você entrar.",
                            )))
                    } else {
                        div()
                    }),
            )
    }
}

impl MeetingEffectsPanel {
    fn toggle_row(
        &self,
        key: &'static str,
        fallback: &'static str,
        setting: CameraAdjustment,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.theme;
        div()
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| this.toggle(setting, cx)),
            )
            .child(
                div()
                    .size(px(16.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(2.))
                    .border_1()
                    .border_color(rgb(if enabled { t.brand_bright } else { t.muted }))
                    .bg(rgb(if enabled { t.brand_bright } else { t.surface }))
                    .child(if enabled {
                        fluent_icon("CheckmarkRegular", "light", 12.)
                    } else {
                        div().size_0().into_any_element()
                    }),
            )
            .child(
                div()
                    .text_size(px(10.))
                    .child(tr(self.locale, key, fallback)),
            )
    }
}
