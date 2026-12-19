use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, tr},
    theme::Theme,
};
use gpui::{Animation, AnimationExt, div, prelude::*, px};
use std::time::Duration;

pub struct MessageDeliveryStatus {
    pub delivery_state: String,
    pub read_receipt_state: String,
}
impl MessageDeliveryStatus {
    pub fn render(&self, theme: Theme, locale: Locale, outgoing: bool) -> impl IntoElement {
        let _profile =
            crate::dev_profiling::profile_scope("ui.chat.message_delivery_status.render_fn_1");
        render(
            theme,
            locale,
            &self.delivery_state,
            &self.read_receipt_state,
            outgoing,
            true,
        )
    }
}

pub(super) fn render(
    theme: Theme,
    locale: Locale,
    delivery_state: &str,
    read_receipt_state: &str,
    outgoing: bool,
    show_sent_checkmark: bool,
) -> gpui::AnyElement {
    let _profile =
        crate::dev_profiling::profile_scope("ui.chat.message_delivery_status.render_fn_2");
    let is_read = matches!(read_receipt_state, "read" | "seen");
    let (icon, tone, label) = if is_read {
        (
            "EyeRegular",
            "brand",
            tr(locale, "chat-screen.read", "Visualizada"),
        )
    } else {
        match delivery_state {
            "uploading" => (
                "ArrowUploadRegular",
                "brand",
                tr(
                    locale,
                    "message-composer.uploadingFile",
                    "Enviando arquivo…",
                ),
            ),
            "failed" => (
                "ErrorCircleRegular",
                if theme.variant == crate::ui::theme::ThemeVariant::HighContrast {
                    "brand"
                } else {
                    "danger"
                },
                tr(locale, "chat-screen-labels.notSent", "Não enviado"),
            ),
            "uncertain" => (
                "ErrorCircleRegular",
                if theme.variant == crate::ui::theme::ThemeVariant::HighContrast {
                    "brand"
                } else {
                    "warning"
                },
                tr(
                    locale,
                    "chat-screen-labels.sendUnconfirmed",
                    "Envio não confirmado. Confira no Teams antes de reenviar para evitar duplicação.",
                ),
            ),
            "scheduled" => (
                "CalendarClockRegular",
                "brand",
                tr(locale, "chat-screen.scheduled", "Agendada"),
            ),
            "pending" => (
                "ClockRegular",
                if theme.variant == crate::ui::theme::ThemeVariant::HighContrast {
                    "brand"
                } else if theme.is_dark {
                    "muted"
                } else {
                    "light"
                },
                tr(locale, "chat-screen.sending", "Enviando…"),
            ),
            "sent" if show_sent_checkmark => (
                "CheckmarkCircleRegular",
                "brand",
                tr(locale, "chat-screen.sent", "Enviada"),
            ),
            "sent" => {
                return div()
                    .when(outgoing, |el| el.size(px(14.)))
                    .into_any_element();
            }
            _ => return div().into_any_element(),
        }
    };
    let tooltip = label.clone();
    let icon = div()
        .id("message-delivery-status-icon")
        .size(px(14.))
        .flex()
        .items_center()
        .justify_center()
        .child(fluent_icon(icon, tone, 14.));
    let icon = if delivery_state == "uploading" {
        icon.with_animation(
            ("message-delivery-upload", 1u64),
            Animation::new(Duration::from_millis(820))
                .repeat()
                .with_max_fps(24.),
            |element, progress| element.opacity(0.5 + progress * 0.5),
        )
        .into_any_element()
    } else {
        icon.into_any_element()
    };
    div()
        .id("message-delivery-status")
        .when(outgoing, |el| {
            el.size(px(14.))
                .flex()
                .items_center()
                .justify_center()
                .child(icon)
                .tooltip(move |_, cx| {
                    cx.new(|_| crate::ui::shared::StyledToolTip::new(theme, tooltip.clone()))
                        .into()
                })
        })
        .into_any_element()
}
