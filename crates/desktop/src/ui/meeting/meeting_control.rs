use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, tr},
    theme::{Theme, ThemeVariant},
};
use gpui::{Context, InteractiveElement, MouseButton, Render, Window, div, prelude::*, px, rgb};
use std::rc::Rc;

#[derive(Clone, PartialEq, Eq)]
pub enum MeetingControlAction {
    Activate(String),
}

pub struct MeetingControl {
    pub theme: Theme,
    pub locale: Locale,
    pub icon_name: String,
    pub label: String,
    pub intent_name: String,
    pub tone: String,
    pub enabled: bool,
    pub active: bool,
    pub last_action: Option<MeetingControlAction>,
    action_handler: Option<Rc<dyn Fn(MeetingControlAction)>>,
}

impl Default for MeetingControl {
    fn default() -> Self {
        Self {
            theme: Theme::dark(),
            locale: Locale::PtBr,
            icon_name: String::new(),
            label: String::new(),
            intent_name: String::new(),
            tone: "dark".into(),
            enabled: true,
            active: false,
            last_action: None,
            action_handler: None,
        }
    }
}

impl MeetingControl {
    pub fn new(
        theme: Theme,
        locale: Locale,
        icon_name: impl Into<String>,
        label: impl Into<String>,
        intent_name: impl Into<String>,
    ) -> Self {
        Self {
            theme,
            locale,
            icon_name: icon_name.into(),
            label: label.into(),
            intent_name: intent_name.into(),
            ..Self::default()
        }
    }
    pub fn with_action_handler(
        theme: Theme,
        locale: Locale,
        icon_name: impl Into<String>,
        label: impl Into<String>,
        intent_name: impl Into<String>,
        handler: impl Fn(MeetingControlAction) + 'static,
    ) -> Self {
        let mut view = Self::new(theme, locale, icon_name, label, intent_name);
        view.action_handler = Some(Rc::new(handler));
        view
    }
    pub fn set_action_handler(&mut self, handler: impl Fn(MeetingControlAction) + 'static) {
        self.action_handler = Some(Rc::new(handler));
    }
    pub fn set_tone(&mut self, tone: impl Into<String>) {
        self.tone = tone.into();
    }
}

impl Render for MeetingControl {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile =
            crate::dev_profiling::profile_scope("ui.meeting.meeting_control.MeetingControl");
        let t = self.theme;
        let intent = self.intent_name.clone();
        div()
            .w(px(56.))
            .h(px(56.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(3.))
            .rounded(px(6.))
            .bg(t.color("transparent"))
            .text_color(rgb(if self.enabled { t.text } else { t.muted2 }))
            .hover(|style| style.bg(rgb(t.color_rgb("surface3"))))
            .when(self.enabled, |this| this.cursor_pointer())
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    if this.enabled {
                        let action = MeetingControlAction::Activate(intent.clone());
                        this.last_action = Some(action.clone());
                        if let Some(handler) = &this.action_handler {
                            handler(action);
                        }
                        cx.notify();
                    }
                }),
            )
            .child(fluent_icon(
                Self::icon_asset(&self.icon_name),
                if self.tone == "brand" || t.variant == ThemeVariant::HighContrast {
                    "brand"
                } else if t.is_dark {
                    "dark"
                } else {
                    "light"
                },
                21.,
            ))
            .child(
                div()
                    .w_full()
                    .px(px(2.))
                    .text_size(px(9.))
                    .truncate()
                    .text_color(rgb(if self.tone == "brand" {
                        t.brand_bright
                    } else {
                        t.text
                    }))
                    .child(if self.label.is_empty() {
                        tr(self.locale, "meeting.control", "Controle").to_string()
                    } else {
                        self.label.clone()
                    }),
            )
    }
}

impl MeetingControl {
    fn icon_asset(name: &str) -> &str {
        name
    }
}
