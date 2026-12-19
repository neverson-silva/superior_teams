use crate::ui::{
    i18n::{Locale, tr},
    theme::Theme,
};
use gpui::{Context, Render, SharedString, Window, div, prelude::*, px, rgb};

/// Standalone sectioned chat list. The main page uses the same row renderer
/// while retaining list selection in its parent view.
pub struct ChatList {
    pub theme: Theme,
    pub locale: Locale,
    pub filter: String,
    pub selected: usize,
    collapsed: [bool; 2],
}

impl ChatList {
    pub fn new(theme: Theme, locale: Locale) -> Self {
        Self {
            theme,
            locale,
            filter: String::new(),
            selected: 0,
            collapsed: [false; 2],
        }
    }
}

impl Render for ChatList {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope("ui.chat.chat_list.ChatList");
        let t = self.theme;
        let locale = self.locale;
        let sections = [
            (
                "favorites",
                tr(locale, "chat-sections.favorites", "Favoritos"),
            ),
            (
                "conversations",
                tr(locale, "chat-sections.conversations", "Conversas"),
            ),
        ];
        div()
            .id("standalone-chat-list")
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(t.surface))
            .overflow_y_scroll()
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .text_size(px(20.))
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(tr(locale, "chat-list.chat", "Chat")),
            )
            .children(
                sections
                    .into_iter()
                    .enumerate()
                    .map(|(section_index, (_, title))| {
                        let collapsed = self.collapsed[section_index];
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .id(SharedString::from(format!(
                                        "section-toggle-{section_index}"
                                    )))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px(px(12.))
                                    .py(px(8.))
                                    .text_size(px(10.))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(t.muted))
                                    .child(title)
                                    .child(div().text_color(rgb(t.muted)).child(if collapsed {
                                        "›"
                                    } else {
                                        "⌄"
                                    }))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.collapsed[section_index] =
                                            !this.collapsed[section_index];
                                        cx.notify();
                                    })),
                            )
                            .when(!collapsed, |el| el)
                    }),
            )
    }
}
