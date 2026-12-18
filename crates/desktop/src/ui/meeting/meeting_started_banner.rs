//! Cross-platform GPUI floating banner when a scheduled meeting starts live
//! (`Event/Call` + `awareness_conversationLiveState == "Active"`).

use gpui::{FontWeight, MouseButton, div, prelude::*, px, rgb};

use crate::{
    application::live_meeting_monitor::LiveMeetingInfo,
    ui::{
        assets::fluent_icon,
        i18n::{Locale, tr, tr_args},
        theme::Theme,
    },
};

pub fn render_meeting_started_banner<T: 'static>(
    theme: Theme,
    locale: Locale,
    meeting: &LiveMeetingInfo,
    on_join: impl Fn(&mut T, &mut gpui::Context<T>) + 'static,
    on_open_chat: impl Fn(&mut T, &mut gpui::Context<T>) + 'static,
    on_dismiss: impl Fn(&mut T, &mut gpui::Context<T>) + 'static,
    cx: &mut gpui::Context<T>,
) -> gpui::AnyElement {
    let subtitle = match meeting.participant_count {
        Some(n) if n > 1 => {
            let count = n.to_string();
            tr_args(
                locale,
                "meeting.startedPeople",
                "Reunião iniciada · {count} pessoas na chamada",
                [("count", count.as_str())],
            )
            .to_string()
        }
        Some(1) => tr(
            locale,
            "meeting.startedOneWaiting",
            "Reunião iniciada · 1 pessoa aguardando",
        )
        .to_string(),
        _ => tr(locale, "meeting.startedNow", "Reunião iniciada agora").to_string(),
    };

    div()
        .id("meeting-started-banner")
        .w(px(340.))
        .p(px(12.))
        .rounded(px(12.))
        .border_1()
        .border_color(rgb(theme.line))
        .bg(rgb(theme.surface2))
        .shadow(crate::ui::shared::floating_surface_shadow())
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .size(px(32.))
                        .flex_none()
                        .rounded(px(8.))
                        .bg(rgb(theme.color_rgb("brandWash")))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(fluent_icon("VideoRegular", "brand", 16.)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme.text))
                                .truncate()
                                .child(meeting.title.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(theme.muted))
                                .truncate()
                                .child(subtitle),
                        ),
                )
                .child(
                    div()
                        .id("meeting-started-dismiss")
                        .size(px(24.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(theme.surface)))
                        .text_size(px(14.))
                        .text_color(rgb(theme.muted))
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| on_dismiss(this, cx)),
                        )
                        .child("×"),
                ),
        )
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .id("meeting-started-join")
                        .flex_1()
                        .h(px(30.))
                        .rounded(px(6.))
                        .bg(rgb(theme.brand))
                        .hover(|s| s.bg(rgb(theme.brand_bright)))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme.color_rgb("textOnAccent")))
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| on_join(this, cx)),
                        )
                        .child(tr(locale, "meeting.joinNow", "Ingressar agora")),
                )
                .child(
                    div()
                        .id("meeting-started-chat")
                        .h(px(30.))
                        .px(px(12.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(rgb(theme.line))
                        .hover(|s| s.bg(rgb(theme.surface)))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(12.))
                        .text_color(rgb(theme.text))
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| on_open_chat(this, cx)),
                        )
                        .child(tr(locale, "meeting.startedChat", "Chat")),
                ),
        )
        .into_any_element()
}
