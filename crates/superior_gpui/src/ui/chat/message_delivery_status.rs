use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, tr},
    theme::Theme,
};
use gpui::{div, prelude::*, px};

pub struct MessageDeliveryStatus {
    pub delivery_state: String,
    pub read_receipt_state: String,
}
impl MessageDeliveryStatus {
    pub fn render(&self, theme: Theme, locale: Locale, outgoing: bool) -> impl IntoElement {
        render(
            theme,
            locale,
            &self.delivery_state,
            &self.read_receipt_state,
            outgoing,
        )
    }
}

pub(super) fn render(
    theme: Theme,
    locale: Locale,
    delivery_state: &str,
    read_receipt_state: &str,
    outgoing: bool,
) -> gpui::AnyElement {
    let is_read = matches!(read_receipt_state, "read" | "seen");
    let (icon, tone, label) = if is_read {
        (
            "EyeRegular",
            "brand",
            tr(locale, "chat-screen.read", "Visualizada"),
        )
    } else {
        match delivery_state {
            "failed" => (
                "ErrorCircleRegular",
                if theme.variant == crate::ui::theme::ThemeVariant::HighContrast {
                    "brand"
                } else {
                    "danger"
                },
                tr(locale, "chat-screen-labels.notSent", "Não enviado"),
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
            "sent" => (
                "CheckmarkCircleRegular",
                "brand",
                tr(locale, "chat-screen.sent", "Enviada"),
            ),
            _ => return div().into_any_element(),
        }
    };
    let tooltip = label.clone();
    div()
        .id("message-delivery-status")
        .when(outgoing, |el| {
            el.size(px(14.))
                .flex()
                .items_center()
                .justify_center()
                .child(fluent_icon(icon, tone, 14.))
                .tooltip(move |_, cx| {
                    cx.new(|_| crate::ui::shared::StyledToolTip::new(theme, tooltip.clone()))
                        .into()
                })
        })
        .into_any_element()
}
