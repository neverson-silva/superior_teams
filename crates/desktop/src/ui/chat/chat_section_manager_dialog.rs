use crate::ui::{
    i18n::{Locale, tr},
    theme::Theme,
};
use gpui::{Context, KeyDownEvent, Render, Window, div, prelude::*, px, rgb};

pub struct ChatSectionManagerDialog {
    pub theme: Theme,
    pub locale: Locale,
    pub visible: bool,
    pub section_name: String,
    pub issue: Option<String>,
    pub saving: bool,
}
impl ChatSectionManagerDialog {
    pub fn new(theme: Theme, locale: Locale) -> Self {
        Self {
            theme,
            locale,
            visible: false,
            section_name: String::new(),
            issue: None,
            saving: false,
        }
    }
}

impl Render for ChatSectionManagerDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope(
            "ui.chat.chat_section_manager_dialog.ChatSectionManagerDialog",
        );
        let theme = self.theme;
        let locale = self.locale;
        let element = div()
            .flex()
            .flex_col()
            .size_full()
            .p(px(20.))
            .gap(px(10.))
            .bg(rgb(theme.surface))
            .child(
                div()
                    .text_size(px(17.))
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(tr(locale, "chat-sections.manageTitle", "Gerenciar seções")),
            )
            .child(
                div()
                    .id("section-manager-row")
                    .flex()
                    .gap(px(6.))
                    .child(
                        div()
                            .id("section-manager-input")
                            .flex_1()
                            .h(px(34.))
                            .px(px(9.))
                            .bg(rgb(theme.surface2))
                            .rounded(px(5.))
                            .text_color(rgb(theme.muted))
                            .child(if self.section_name.is_empty() {
                                tr(locale, "chat-sections.addPlaceholder", "Nome da nova seção")
                            } else {
                                self.section_name.clone().into()
                            })
                            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                                if let Some(ch) = &event.keystroke.key_char {
                                    this.section_name.push_str(ch);
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        div()
                            .id("section-manager-add")
                            .px(px(12.))
                            .py(px(7.))
                            .rounded(px(5.))
                            .bg(rgb(theme.brand))
                            .text_color(rgb(theme.color_rgb("textOnAccent")))
                            .child(tr(locale, "chat-sections.add", "Adicionar"))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !this.section_name.trim().is_empty() {
                                    this.issue = None;
                                    this.section_name.clear();
                                }
                                cx.notify();
                            })),
                    ),
            )
            .when(self.issue.is_some(), |el| {
                el.child(
                    div()
                        .text_size(px(10.))
                        .text_color(rgb(theme.danger))
                        .child(self.issue.clone().unwrap_or_default()),
                )
            });
        if self.visible {
            element.into_any_element()
        } else {
            div().into_any_element()
        }
    }
}
