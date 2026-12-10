use crate::ui::theme::Theme;
use gpui::{ObjectFit, div, img, prelude::*, px, rgb, rgba};

pub struct MessageLinkPreview {
    pub url: String,
    pub title: String,
    pub description: String,
    pub thumbnail: String,
}

impl MessageLinkPreview {
    pub fn render(&self, theme: Theme) -> impl IntoElement {
        let icon_tone = if theme.variant == crate::ui::theme::ThemeVariant::HighContrast {
            "brand"
        } else if theme.is_dark {
            "muted"
        } else {
            "light"
        };
        div()
            .id("message-link-preview")
            .flex()
            .flex_col()
            .gap(px(6.))
            .w_full()
            .p(px(8.))
            .rounded(px(7.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(0x222226))
            .when(!self.thumbnail.is_empty(), |element| {
                let thumbnail = self.thumbnail.clone();
                element.child(
                    div()
                        .relative()
                        .w_full()
                        .h(px(132.))
                        .rounded(px(5.))
                        .bg(rgb(0x17171a))
                        .overflow_hidden()
                        .child(
                            img(thumbnail)
                                .size_full()
                                .object_fit(ObjectFit::Cover)
                                .with_fallback(|| {
                                    div().size_full().bg(rgb(0x17171a)).into_any_element()
                                }),
                        )
                        .child(
                            div()
                                .absolute()
                                .size(px(46.))
                                .rounded_full()
                                .bg(rgba(0x10101ad9))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(crate::ui::assets::fluent_icon(
                                    "PlayFilled",
                                    icon_tone,
                                    22.,
                                )),
                        ),
                )
            })
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(self.title.clone()),
            )
            .child(
                div()
                    .line_clamp(2)
                    .text_size(px(11.))
                    .line_height(px(15.))
                    .text_color(rgb(theme.muted))
                    .child(self.description.clone()),
            )
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(rgb(theme.muted))
                    .child("youtube.com  ·  Prévia simulada"),
            )
    }
}
