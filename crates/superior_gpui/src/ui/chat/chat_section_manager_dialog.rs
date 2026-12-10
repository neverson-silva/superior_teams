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

pub(super) fn render(theme: Theme, locale: Locale) -> impl IntoElement {
    let header = div()
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .text_size(px(17.))
                .font_weight(gpui::FontWeight::BOLD)
                .child(tr(locale, "chat-sections.manageTitle", "Gerenciar seções")),
        )
        .child(div().text_color(rgb(theme.muted)).child("×"));
    let description = div()
        .text_size(px(10.))
        .text_color(rgb(theme.muted))
        .child(tr(
            locale,
            "chat-sections.manageDescription",
            "Organize seus chats em seções personalizadas.",
        ));
    let rows = ["Favoritos", "Conversas", "MeusOps"]
        .into_iter()
        .map(|name| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .p(px(8.))
                .rounded(px(5.))
                .bg(rgb(theme.surface2))
                .text_size(px(11.))
                .child(name)
                .child(div().text_color(rgb(theme.muted)).child("⠿"))
        });
    let list = div().flex().flex_col().gap(px(4.)).children(rows);
    let add_row = div()
        .flex()
        .gap(px(8.))
        .child(
            div()
                .flex_1()
                .h(px(34.))
                .px(px(10.))
                .rounded(px(5.))
                .bg(rgb(theme.surface2))
                .text_color(rgb(theme.muted))
                .flex()
                .items_center()
                .text_size(px(10.))
                .child(tr(
                    locale,
                    "chat-sections.addPlaceholder",
                    "Nome da nova seção",
                )),
        )
        .child(
            div()
                .px(px(10.))
                .py(px(7.))
                .rounded(px(5.))
                .bg(rgb(theme.brand))
                .text_color(rgb(0xffffff))
                .text_size(px(10.))
                .child(tr(locale, "chat-sections.add", "Adicionar")),
        );
    let footer = div().flex().justify_end().child(
        div()
            .px(px(14.))
            .py(px(7.))
            .rounded(px(5.))
            .bg(rgb(theme.surface2))
            .text_size(px(10.))
            .child(tr(locale, "chat-sections.close", "Fechar")),
    );
    let panel = div()
        .flex()
        .flex_col()
        .w(px(420.))
        .p(px(20.))
        .gap(px(12.))
        .rounded(px(10.))
        .border_1()
        .border_color(rgb(theme.line))
        .bg(rgb(theme.surface))
        .child(header)
        .child(description)
        .child(list)
        .child(add_row)
        .child(footer);
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(gpui::rgba(0x00000066))
        .child(panel)
}

impl Render for ChatSectionManagerDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
                            .text_color(rgb(0xffffff))
                            .child(tr(locale, "chat-sections.add", "Adicionar")),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.section_name.trim().is_empty() {
                            this.issue = None;
                            this.section_name.clear();
                        }
                        cx.notify();
                    })),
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
