use crate::ui::{
    i18n::{Locale, tr},
    theme::Theme,
};
use gpui::{Context, FocusHandle, KeyDownEvent, Render, Window, div, prelude::*, px, rgb};

/// Composer state used by main and detached conversation views.
pub struct MessageComposer {
    pub theme: Theme,
    pub locale: Locale,
    pub draft: String,
    pub attachment: Option<String>,
    pub important: bool,
    focus: Option<FocusHandle>,
}
impl MessageComposer {
    pub fn new(theme: Theme, locale: Locale) -> Self {
        Self {
            theme,
            locale,
            draft: String::new(),
            attachment: None,
            important: false,
            focus: None,
        }
    }
    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "backspace" {
            self.draft.pop();
        } else if event.keystroke.key == "enter" || event.keystroke.key == "return" {
            self.draft.clear();
            self.attachment = None;
        } else if let Some(ch) = &event.keystroke.key_char {
            self.draft.push_str(ch);
        }
        cx.notify();
    }
}
impl Render for MessageComposer {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.focus.is_none() {
            self.focus = Some(cx.focus_handle());
        }
        let focus = self.focus.clone().expect("composer focus initialized");
        let theme = self.theme;
        let locale = self.locale;
        let input = div()
            .id("composer-input")
            .track_focus(&focus)
            .min_h(px(50.))
            .px(px(13.))
            .py(px(10.))
            .text_size(px(13.))
            .text_color(rgb(if self.draft.is_empty() {
                theme.muted
            } else {
                theme.text
            }))
            .child(if self.draft.is_empty() {
                tr(
                    locale,
                    "message-composer.placeholder",
                    "Digite uma mensagem",
                )
            } else {
                self.draft.clone().into()
            })
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    if let Some(focus) = &this.focus {
                        window.focus(focus, cx);
                    }
                }),
            )
            .on_key_down(cx.listener(Self::on_key_down));
        let tools = div()
            .flex()
            .gap(px(3.))
            .children(["＋", "B", "I", "☺", "!"].into_iter().map(|icon| {
                div()
                    .size(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(13.))
                    .text_color(rgb(theme.muted))
                    .rounded(px(4.))
                    .hover(|s| s.bg(rgb(theme.surface2)))
                    .child(icon)
            }));
        let send = div()
            .px(px(13.))
            .py(px(6.))
            .rounded(px(5.))
            .bg(rgb(theme.brand))
            .text_color(rgb(0xffffff))
            .text_size(px(11.))
            .child(tr(locale, "message-composer.send", "Enviar"));
        let toolbar = div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(40.))
            .px(px(8.))
            .border_t_1()
            .border_color(rgb(theme.line))
            .child(tools)
            .child(send);
        div()
            .flex()
            .flex_col()
            .mx(px(16.))
            .mb(px(12.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.surface))
            .child(input)
            .child(toolbar)
    }
}
