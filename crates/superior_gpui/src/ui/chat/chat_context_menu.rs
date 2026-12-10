use crate::ui::{
    i18n::{Locale, tr},
    theme::Theme,
};
use gpui::{Context, Render, SharedString, Window, div, prelude::*, px, rgb};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatMenuAction {
    OpenWindow,
    MarkRead,
    MarkUnread,
    Mute,
    MoveToSection,
    ManageApps,
    Workflows,
    CopyLink,
    RemoveHistory,
    Hide,
}

/// Context menu for chat rows and the active conversation.
pub struct ChatContextMenu {
    pub theme: Theme,
    pub locale: Locale,
    pub chat_title: String,
    pub unread: bool,
    pub muted: bool,
    pub selected_action: Option<ChatMenuAction>,
}
impl ChatContextMenu {
    pub fn new(theme: Theme, locale: Locale, chat_title: impl Into<String>) -> Self {
        Self {
            theme,
            locale,
            chat_title: chat_title.into(),
            unread: false,
            muted: false,
            selected_action: None,
        }
    }
}
pub(super) fn render(theme: Theme, locale: Locale, title: &str) -> impl IntoElement {
    div()
        .absolute()
        .top(px(115.))
        .right(px(20.))
        .w(px(232.))
        .p(px(6.))
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(theme.line))
        .bg(rgb(theme.surface2))
        .shadow_lg()
        .child(
            div()
                .px(px(8.))
                .py(px(7.))
                .text_size(px(10.))
                .text_color(rgb(theme.muted))
                .child(title.to_owned()),
        )
        .children(
            [
                tr(
                    locale,
                    "chat-context.openWindow",
                    "Abrir em uma nova janela",
                ),
                tr(locale, "chat-context.markRead", "Marcar como lido"),
                tr(locale, "chat-context.markUnread", "Marcar como não lido"),
                tr(locale, "chat-context.mute", "Silenciar"),
                tr(locale, "chat-context.moveToSection", "Mover para seção"),
                tr(locale, "chat-context.manageApps", "Gerenciar aplicativos"),
                tr(
                    locale,
                    "chat-context.workflows",
                    "Definir fluxos de trabalho",
                ),
                tr(locale, "chat-context.copyLink", "Copiar link"),
                tr(locale, "chat-context.removeHistory", "Remover histórico"),
                tr(locale, "chat-context.hide", "Ocultar"),
            ]
            .into_iter()
            .map(|label| {
                div()
                    .px(px(9.))
                    .py(px(7.))
                    .rounded(px(4.))
                    .text_size(px(11.))
                    .text_color(rgb(theme.text))
                    .hover(|s| s.bg(rgb(theme.brand)))
                    .child(label)
            }),
        )
}

impl Render for ChatContextMenu {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let locale = self.locale;
        div()
            .flex()
            .flex_col()
            .w(px(245.))
            .p(px(6.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.surface2))
            .shadow_lg()
            .child(
                div()
                    .px(px(9.))
                    .py(px(6.))
                    .text_size(px(10.))
                    .text_color(rgb(theme.muted))
                    .child(self.chat_title.clone()),
            )
            .children(
                [
                    (ChatMenuAction::OpenWindow, "Abrir em uma nova janela"),
                    (ChatMenuAction::MarkRead, "Marcar como lido"),
                    (ChatMenuAction::MarkUnread, "Marcar como não lido"),
                    (ChatMenuAction::Mute, "Silenciar"),
                    (ChatMenuAction::MoveToSection, "Mover para seção"),
                    (ChatMenuAction::ManageApps, "Gerenciar aplicativos"),
                    (ChatMenuAction::Workflows, "Definir fluxos de trabalho"),
                    (ChatMenuAction::CopyLink, "Copiar link"),
                    (ChatMenuAction::RemoveHistory, "Remover histórico"),
                    (ChatMenuAction::Hide, "Ocultar"),
                ]
                .into_iter()
                .map(|(action, fallback)| {
                    let action_copy = action;
                    div()
                        .id(SharedString::from(format!(
                            "chat-context-action-{action:?}"
                        )))
                        .px(px(9.))
                        .py(px(7.))
                        .rounded(px(4.))
                        .text_size(px(11.))
                        .text_color(rgb(theme.text))
                        .hover(|s| s.bg(rgb(theme.brand)))
                        .child(tr(
                            locale,
                            match action {
                                ChatMenuAction::OpenWindow => "chat-context.openWindow",
                                ChatMenuAction::MarkRead => "chat-context.markRead",
                                ChatMenuAction::MarkUnread => "chat-context.markUnread",
                                ChatMenuAction::Mute => "chat-context.mute",
                                ChatMenuAction::MoveToSection => "chat-context.moveToSection",
                                ChatMenuAction::ManageApps => "chat-context.manageApps",
                                ChatMenuAction::Workflows => "chat-context.workflows",
                                ChatMenuAction::CopyLink => "chat-context.copyLink",
                                ChatMenuAction::RemoveHistory => "chat-context.removeHistory",
                                ChatMenuAction::Hide => "chat-context.hide",
                            },
                            fallback,
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.selected_action = Some(action_copy);
                            cx.notify();
                        }))
                }),
            )
    }
}
