use crate::ui::{
    i18n::{Locale, tr},
    theme::Theme,
};
use gpui::{ObjectFit, div, img, prelude::*, px, rgb};

pub struct MessageLinkPreview {
    pub locale: Locale,
    pub url: String,
    pub title: String,
    pub description: String,
    pub thumbnail: String,
}

impl MessageLinkPreview {
    pub fn render(&self, theme: Theme) -> impl IntoElement {
        let _profile =
            crate::dev_profiling::profile_scope("ui.chat.message_link_preview.render_fn_1");
        let icon_tone = if theme.variant == crate::ui::theme::ThemeVariant::HighContrast {
            "brand"
        } else if theme.is_dark {
            "muted"
        } else {
            "light"
        };
        let media_background = theme.color_rgb("linkPreviewMediaBackground");
        let locale = self.locale;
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
            .bg(rgb(theme.color_rgb("linkPreviewBackground")))
            .when(!self.thumbnail.is_empty(), |element| {
                let thumbnail = self.thumbnail.clone();
                element.child(
                    div()
                        .relative()
                        .w_full()
                        .h(px(132.))
                        .rounded(px(5.))
                        .bg(rgb(theme.color_rgb("linkPreviewMediaBackground")))
                        .overflow_hidden()
                        .child(
                            img(thumbnail)
                                .size_full()
                                .object_fit(ObjectFit::Cover)
                                .with_fallback(move || {
                                    div()
                                        .size_full()
                                        .bg(rgb(media_background))
                                        .into_any_element()
                                }),
                        )
                        .child(
                            div()
                                .absolute()
                                .size(px(46.))
                                .rounded_full()
                                .bg(theme.color("linkPreviewPlayOverlay"))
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
                    .child(tr(
                        locale,
                        "message-content.youtubePreviewLabel",
                        "youtube.com · Prévia simulada",
                    )),
            )
    }
}
