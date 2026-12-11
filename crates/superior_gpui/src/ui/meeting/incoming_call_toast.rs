//! Cross-platform GPUI floating toast for incoming Teams calls (`evt: 107 / 109`).

use gpui::{FontWeight, MouseButton, div, prelude::*, px, rgb};

use crate::ui::{assets::fluent_icon, theme::Theme};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IncomingCallToastData {
    pub call_id: String,
    pub caller_name: String,
    pub subject: String,
    pub is_group_or_meeting: bool,
    pub has_video_offer: bool,
    pub thread_id: Option<String>,
}

pub fn render_incoming_call_toast<T: 'static>(
    theme: Theme,
    data: &IncomingCallToastData,
    on_accept_audio: impl Fn(&mut T, &mut gpui::Context<T>) + 'static,
    on_accept_video: impl Fn(&mut T, &mut gpui::Context<T>) + 'static,
    on_decline: impl Fn(&mut T, &mut gpui::Context<T>) + 'static,
    cx: &mut gpui::Context<T>,
) -> impl IntoElement {
    let title = if !data.subject.trim().is_empty() {
        data.subject.clone()
    } else {
        data.caller_name.clone()
    };
    let subtitle = if data.is_group_or_meeting {
        format!("{} está chamando você para uma reunião", data.caller_name)
    } else if data.has_video_offer {
        "Chamada de vídeo recebida".to_owned()
    } else {
        "Ligação de áudio recebida".to_owned()
    };
    let initials: String = title
        .split_whitespace()
        .filter_map(|part| part.chars().next())
        .take(2)
        .collect::<String>()
        .to_uppercase();

    div()
        .id("incoming-call-toast")
        .w(px(340.))
        .p(px(14.))
        .rounded(px(12.))
        .border_1()
        .border_color(rgb(theme.brand_bright))
        .bg(rgb(theme.surface2))
        .shadow_lg()
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .size(px(40.))
                        .flex_none()
                        .rounded_full()
                        .bg(rgb(theme.brand))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0xffffff))
                        .child(if initials.is_empty() {
                            "T".to_owned()
                        } else {
                            initials
                        }),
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
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme.text))
                                .truncate()
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(theme.muted))
                                .truncate()
                                .child(subtitle),
                        ),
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
                        .id("incoming-call-accept-audio")
                        .flex_1()
                        .h(px(34.))
                        .rounded(px(8.))
                        .bg(rgb(0x13a10e))
                        .hover(|s| s.bg(rgb(0x10890c)))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(6.))
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0xffffff))
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| on_accept_audio(this, cx)),
                        )
                        .child(fluent_icon("CallRegular", "dark", 14.))
                        .child("Aceitar"),
                )
                .when(data.has_video_offer, |row| {
                    row.child(
                        div()
                            .id("incoming-call-accept-video")
                            .flex_1()
                            .h(px(34.))
                            .rounded(px(8.))
                            .bg(rgb(theme.brand))
                            .hover(|s| s.bg(rgb(theme.brand_bright)))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(6.))
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0xffffff))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| on_accept_video(this, cx)),
                            )
                            .child(fluent_icon("VideoRegular", "dark", 14.))
                            .child("Vídeo"),
                    )
                })
                .child(
                    div()
                        .id("incoming-call-decline")
                        .w(px(38.))
                        .h(px(34.))
                        .rounded(px(8.))
                        .bg(rgb(0xc4314b))
                        .hover(|s| s.bg(rgb(0xa8253c)))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| on_decline(this, cx)),
                        )
                        .child(fluent_icon("CallEndRegular", "dark", 15.)),
                ),
        )
}
