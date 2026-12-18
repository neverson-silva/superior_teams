//! In-app controls for the active incoming call.

use gpui::{FontWeight, SharedString, div, prelude::*, px, rgb};

use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, tr},
    theme::Theme,
};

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
    locale: Locale,
    data: &IncomingCallToastData,
    on_accept_audio: impl Fn(&mut T, &mut gpui::Context<T>) + 'static,
    on_accept_video: impl Fn(&mut T, &mut gpui::Context<T>) + 'static,
    on_decline: impl Fn(&mut T, &mut gpui::Context<T>) + 'static,
    cx: &mut gpui::Context<T>,
) -> impl IntoElement {
    let caller = data.caller_name.trim();
    let subject = data.subject.trim();
    let title = if !caller.is_empty() { caller } else { subject }.to_owned();
    let kind = if data.is_group_or_meeting {
        tr(locale, "notification.meetingCall", "Convite para reunião")
    } else if data.has_video_offer {
        tr(
            locale,
            "notification.videoCall",
            "Chamada de vídeo recebida",
        )
    } else {
        tr(
            locale,
            "notification.voiceCall",
            "Chamada de áudio recebida",
        )
    };
    let initials = title
        .split_whitespace()
        .filter_map(|part| part.chars().next())
        .take(2)
        .collect::<String>()
        .to_uppercase();
    let button = |id, icon, label: SharedString, foreground, background| {
        div()
            .id(id)
            .min_h(px(38.))
            .flex()
            .flex_grow(1.)
            .items_center()
            .justify_center()
            .gap(px(6.))
            .px(px(10.))
            .rounded(px(7.))
            .bg(rgb(background))
            .text_color(rgb(foreground))
            .hover(|style| style.opacity(0.85))
            .cursor_pointer()
            .focusable()
            .text_size(px(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(fluent_icon(
                icon,
                if foreground == theme.color_rgb("textOnAccent") || theme.is_dark {
                    "light"
                } else {
                    "dark"
                },
                15.,
            ))
            .child(label)
    };

    div()
        .id("incoming-call-toast")
        .w(px(360.))
        .p(px(16.))
        .rounded(px(14.))
        .border_1()
        .border_color(rgb(theme.line))
        .bg(rgb(theme.surface2))
        .shadow(crate::ui::shared::floating_surface_shadow())
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(12.))
                .text_color(rgb(theme.muted))
                .child(fluent_icon(
                    if data.has_video_offer {
                        "VideoRegular"
                    } else {
                        "CallRegular"
                    },
                    "brand",
                    16.,
                ))
                .child(kind),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(
                    div()
                        .size(px(46.))
                        .rounded_full()
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgb(theme.brand))
                        .text_color(rgb(theme.color_rgb("textOnAccent")))
                        .text_size(px(16.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(initials),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .min_w(px(0.))
                        .child(
                            div()
                                .text_size(px(17.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme.text))
                                .truncate()
                                .child(title),
                        )
                        .when(
                            !subject.is_empty() && subject != caller && !caller.is_empty(),
                            |row| {
                                row.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(rgb(theme.muted))
                                        .truncate()
                                        .child(subject.to_owned()),
                                )
                            },
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .gap(px(8.))
                .child(
                    button(
                        "incoming-call-accept-audio",
                        "CallRegular",
                        tr(locale, "notification.accept", "Atender"),
                        theme.color_rgb("textOnAccent"),
                        theme.brand,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| on_accept_audio(this, cx))),
                )
                .when(data.has_video_offer, |row| {
                    row.child(
                        button(
                            "incoming-call-accept-video",
                            "VideoRegular",
                            tr(locale, "notification.shortVideo", "Vídeo"),
                            theme.text,
                            theme.surface,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| on_accept_video(this, cx))),
                    )
                })
                .child(
                    button(
                        "incoming-call-decline",
                        "CallEndRegular",
                        tr(locale, "notification.decline", "Recusar"),
                        theme.color_rgb("textOnAccent"),
                        theme.danger,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| on_decline(this, cx))),
                ),
        )
}
