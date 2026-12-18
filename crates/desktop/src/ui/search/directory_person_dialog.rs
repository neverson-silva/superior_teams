use std::rc::Rc;

use gpui::{Context, FocusHandle, MouseButton, Render, Window, div, prelude::*, px, rgb};

use crate::ui::{
    i18n::{Locale, tr},
    theme::Theme,
};

use super::PersonSearchResult;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DirectoryPersonDialogIntent {
    Close,
    Message {
        user_id: String,
        display_name: String,
        conversation_title: String,
    },
}

/// Search directory profile dialog from the Qt `directoryPersonDialog`.
pub struct DirectoryPersonDialog {
    pub theme: Theme,
    pub locale: Locale,
    pub visible: bool,
    pub person: PersonSearchResult,
    last_intent: Option<DirectoryPersonDialogIntent>,
    intent_handler: Option<Rc<dyn Fn(DirectoryPersonDialogIntent)>>,
    focus_handle: Option<FocusHandle>,
    previous_focus: Option<FocusHandle>,
    needs_focus: bool,
    was_visible: bool,
}

impl DirectoryPersonDialog {
    pub fn new(theme: Theme, locale: Locale) -> Self {
        Self {
            theme,
            locale,
            visible: false,
            person: PersonSearchResult::default(),
            last_intent: None,
            intent_handler: None,
            focus_handle: None,
            previous_focus: None,
            needs_focus: false,
            was_visible: false,
        }
    }

    pub fn with_intent_handler(
        theme: Theme,
        locale: Locale,
        handler: impl Fn(DirectoryPersonDialogIntent) + 'static,
    ) -> Self {
        let mut dialog = Self::new(theme, locale);
        dialog.intent_handler = Some(Rc::new(handler));
        dialog
    }

    pub fn set_intent_handler(&mut self, handler: impl Fn(DirectoryPersonDialogIntent) + 'static) {
        self.intent_handler = Some(Rc::new(handler));
    }

    pub fn set_theme_locale(&mut self, theme: Theme, locale: Locale) {
        self.theme = theme;
        self.locale = locale;
    }

    pub fn open(&mut self, person: PersonSearchResult, cx: &mut Context<Self>) {
        self.person = person;
        self.visible = true;
        self.needs_focus = true;
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        self.emit(DirectoryPersonDialogIntent::Close);
        cx.notify();
    }

    pub fn take_intent(&mut self) -> Option<DirectoryPersonDialogIntent> {
        self.last_intent.take()
    }

    fn emit(&mut self, intent: DirectoryPersonDialogIntent) {
        self.last_intent = Some(intent.clone());
        if let Some(handler) = &self.intent_handler {
            handler(intent);
        }
    }

    fn message(&mut self, _: &gpui::ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let intent = DirectoryPersonDialogIntent::Message {
            user_id: self.person.user_id.clone(),
            display_name: self.person.display_name.clone(),
            conversation_title: if self.person.conversation_title.is_empty() {
                self.person.display_name.clone()
            } else {
                self.person.conversation_title.clone()
            },
        };
        self.visible = false;
        self.emit(intent);
        cx.notify();
    }
}

impl Render for DirectoryPersonDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope(
            "ui.search.directory_person_dialog.DirectoryPersonDialog",
        );
        if !self.visible {
            if self.was_visible {
                if let (Some(focus), Some(previous)) =
                    (&self.focus_handle, self.previous_focus.take())
                {
                    if focus.contains_focused(window, cx) {
                        window.focus(&previous, cx);
                    }
                }
                self.was_visible = false;
            }
            return div().size_0().into_any_element();
        }
        let focus = self
            .focus_handle
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        if self.needs_focus {
            if !focus.contains_focused(window, cx) {
                self.previous_focus = window.focused(cx);
            }
            window.focus(&focus, cx);
            self.needs_focus = false;
        }
        self.was_visible = true;

        let theme = self.theme;
        let locale = self.locale;
        let person = self.person.clone();
        let initials = if person.initials.trim().is_empty() {
            initials(&person.display_name)
        } else {
            person.initials.clone()
        };
        let close_label = tr(locale, "chat-sections.close", "Fechar");
        let message_label = tr(locale, "message-dialog.message", "Mensagem");

        div()
            .absolute()
            .inset_0()
            .track_focus(&focus)
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::ui::shared::modal_backdrop_color(self.theme))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key.as_str() == "escape" {
                    this.close(cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.close(cx)),
            )
            .child(
                div()
                    .w(px(380.))
                    .max_w_full()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .p(px(20.))
                    .rounded(px(crate::ui::shared::MODAL_RADIUS))
                    .border_1()
                    .border_color(rgb(crate::ui::shared::modal_border_color(theme)))
                    .bg(crate::ui::shared::modal_surface_color(theme))
                    .shadow(crate::ui::shared::modal_shadow(theme))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.color_rgb("appText")))
                            .child(tr(self.locale, "search.directory.profileTitle", "Perfil")),
                    )
                    .child(
                        div()
                            .w(px(340.))
                            .max_w_full()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(9.))
                            .child(
                                div()
                                    .size(px(68.))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(rgb(person.tint))
                                    .text_size(px(18.))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(theme.color_rgb("textOnAccent")))
                                    .child(initials),
                            )
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme.color_rgb("appText")))
                                    .child(person.display_name),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(theme.muted))
                                    .child(person.role),
                            )
                            .child(div().w_full().my(px(4.)).h(px(1.)).bg(rgb(theme.line)))
                            .child(
                                div()
                                    .w_full()
                                    .text_size(px(10.))
                                    .text_color(rgb(theme.muted))
                                    .child(tr(
                                        self.locale,
                                        "search.directory.samplePresence",
                                        "Disponível · superior.example",
                                    )),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .id("directory-person-message")
                                            .flex_1()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .px(px(10.))
                                            .py(px(7.))
                                            .rounded(px(6.))
                                            .bg(rgb(theme.brand))
                                            .text_size(px(11.))
                                            .text_color(rgb(theme.color_rgb("textOnAccent")))
                                            .cursor_pointer()
                                            .on_click(cx.listener(Self::message))
                                            .child(message_label),
                                    )
                                    .child(
                                        div()
                                            .id("directory-person-close")
                                            .flex_1()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .px(px(10.))
                                            .py(px(7.))
                                            .rounded(px(6.))
                                            .bg(rgb(theme.surface2))
                                            .text_size(px(11.))
                                            .text_color(rgb(theme.color_rgb("appText")))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                                            .child(close_label.clone()),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .justify_end()
                            .border_t_1()
                            .border_color(rgb(theme.line))
                            .pt(px(10.))
                            .child(
                                div()
                                    .id("directory-person-standard-close")
                                    .px(px(12.))
                                    .py(px(7.))
                                    .rounded(px(4.))
                                    .bg(rgb(theme.surface2))
                                    .text_size(px(11.))
                                    .text_color(rgb(theme.color_rgb("appText")))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                                    .child(close_label),
                            ),
                    ),
            )
            .into_any_element()
    }
}

fn initials(name: &str) -> String {
    name.split_whitespace()
        .filter_map(|part| part.chars().next())
        .take(2)
        .collect::<String>()
        .to_uppercase()
}
