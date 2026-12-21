use super::*;
use crate::ui::windowing::notification_policy::NotificationPosition;
use gpui::rgba;
use std::time::Duration;

pub(super) use crate::ui::notifications::{
    MEETING_TOAST_CIRCLE_BG, MEETING_TOAST_CIRCLE_SIZE, MEETING_TOAST_FOOTER_HEIGHT,
    MEETING_TOAST_HEIGHT, MEETING_TOAST_ICON_COLOR, MEETING_TOAST_ICON_SIZE, MEETING_TOAST_RADIUS,
    MEETING_TOAST_SOLID_BG, MEETING_TOAST_SUBTITLE_COLOR, MEETING_TOAST_TEXT_COLOR,
    MEETING_TOAST_WIDTH,
};

#[derive(Clone, Debug)]
pub(super) struct MeetingToastData {
    pub is_test: bool,
    pub notification_id: String,
    pub title: String,
    pub starts_at: String,
    pub organizer_name: String,
    pub join_url: String,
    pub chat_target: String,
}

pub(super) struct MeetingToastView {
    data: MeetingToastData,
    locale: Locale,
    _theme: Theme,
    position: NotificationPosition,
    intents: mpsc::UnboundedSender<AppIntent>,
}

impl MeetingToastView {
    pub fn new(
        data: MeetingToastData,
        locale: Locale,
        theme: Theme,
        position: NotificationPosition,
        intents: mpsc::UnboundedSender<AppIntent>,
    ) -> Self {
        Self {
            data,
            locale,
            _theme: theme,
            position,
            intents,
        }
    }

    fn action_button(
        &self,
        id: &'static str,
        icon: &'static str,
        label: SharedString,
        action: MeetingToastAction,
        enabled: bool,
    ) -> gpui::Stateful<gpui::Div> {
        let sender = self.intents.clone();
        let event_id = self.data.notification_id.clone();
        div()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(label.clone())
            .tab_stop(enabled)
            .focusable()
            .h_full()
            .flex()
            .flex_basis(gpui::relative(0.5))
            .flex_grow(1.)
            .items_center()
            .justify_center()
            .gap(px(8.))
            .text_size(px(13.))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(rgb(MEETING_TOAST_TEXT_COLOR))
            .when(enabled, |el| {
                el.cursor_pointer()
                    .hover(|style| style.bg(rgba(0xffffff1a)))
                    .active(|style| style.bg(rgba(0xffffff26)))
            })
            .when(!enabled, |el| el.opacity(0.45))
            .focus_visible(|style| style.border_2().border_color(rgba(0xffffff80)))
            .child(crate::ui::assets::tinted_fluent_icon(
                icon,
                MEETING_TOAST_TEXT_COLOR,
                18.,
            ))
            .child(label)
            .on_click(move |_, _, _| {
                if !enabled {
                    return;
                }
                let _ = sender.send(AppIntent::MeetingToastAction {
                    notification_id: event_id.clone(),
                    action,
                });
            })
    }
}

pub(super) fn meeting_toast_subtitle(data: &MeetingToastData, locale: Locale) -> String {
    let time = chrono::DateTime::parse_from_rfc3339(&data.starts_at)
        .ok()
        .map(|value| {
            value
                .with_timezone(&chrono::Local)
                .format("%H:%M")
                .to_string()
        });
    match (data.organizer_name.trim(), time.as_deref()) {
        (organizer, Some(time)) if !organizer.is_empty() => format!("{organizer} · {time}"),
        (organizer, _) if !organizer.is_empty() => organizer.to_owned(),
        (_, Some(time)) => format!("{} · {time}", tr(locale, "calls.meeting", "Reunião")),
        _ => tr(locale, "meeting.startedNow", "Reunião iniciada agora").to_string(),
    }
}

impl Render for MeetingToastView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.locale;
        let data = &self.data;
        let detail = meeting_toast_subtitle(data, locale);
        let close_sender = self.intents.clone();
        let close_id = data.notification_id.clone();
        let can_join = data.is_test || !data.join_url.trim().is_empty();
        let can_message = data.is_test || !data.chat_target.trim().is_empty();
        let join = self.action_button(
            "meeting-toast-join",
            "Video20Filled",
            tr(locale, "meeting.joinShort", "Entrar"),
            MeetingToastAction::Join,
            can_join,
        );
        let message = self.action_button(
            "meeting-toast-message",
            "Chat24Filled",
            tr(locale, "meeting.messageShort", "Mensagem"),
            MeetingToastAction::Message,
            can_message,
        );
        let direction = self.position;
        let reduce_motion = cx.reduce_motion();
        let background = rgb(MEETING_TOAST_SOLID_BG);
        let card = div()
            .id("meeting-toast-card")
            .w(px(MEETING_TOAST_WIDTH))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(MEETING_TOAST_RADIUS))
            .border_1()
            .border_color(rgba(0xffffff26))
            .bg(background)
            .shadow(crate::ui::shared::floating_surface_shadow())
            .child(
                div()
                    .relative()
                    .flex_none()
                    .px(px(36.))
                    .pt(px(20.))
                    .pb(px(4.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(3.))
                    .child(
                        div()
                            .w_full()
                            .text_center()
                            .text_size(px(14.))
                            .line_height(px(18.))
                            .line_clamp(2)
                            .text_ellipsis()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(MEETING_TOAST_TEXT_COLOR))
                            .child(data.title.clone()),
                    )
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .text_center()
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(rgb(MEETING_TOAST_SUBTITLE_COLOR))
                            .child(detail),
                    )
                    .child(
                        div()
                            .id("meeting-toast-dismiss")
                            .role(gpui::Role::Button)
                            .aria_label(tr(locale, "incoming.dismiss", "Dispensar notificação"))
                            .tab_stop(true)
                            .focusable()
                            .absolute()
                            .top(px(10.))
                            .left(px(10.))
                            .size(px(22.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(rgba(0x2b263d73))
                            .cursor_pointer()
                            .hover(|style| style.bg(rgba(0x2b263da6)))
                            .focus_visible(|style| style.border_2().border_color(rgba(0xffffff80)))
                            .child(crate::ui::assets::tinted_fluent_icon(
                                "Dismiss16Regular",
                                MEETING_TOAST_TEXT_COLOR,
                                11.,
                            ))
                            .on_click(move |_, _, _| {
                                let _ = close_sender.send(AppIntent::MeetingToastAction {
                                    notification_id: close_id.clone(),
                                    action: MeetingToastAction::Dismiss,
                                });
                            }),
                    ),
            )
            .child(
                div()
                    .mt(px(18.))
                    .mb(px(22.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .size(px(MEETING_TOAST_CIRCLE_SIZE))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(rgb(MEETING_TOAST_CIRCLE_BG))
                            .child(crate::ui::assets::tinted_fluent_icon(
                                "CalendarMonth24Regular",
                                MEETING_TOAST_ICON_COLOR,
                                MEETING_TOAST_ICON_SIZE,
                            )),
                    ),
            )
            .child(
                div()
                    .h(px(MEETING_TOAST_FOOTER_HEIGHT))
                    .flex_none()
                    .flex()
                    .border_t_1()
                    .border_color(rgba(0xffffff2b))
                    .child(join)
                    .child(div().h_full().w(px(1.)).bg(rgba(0xffffff2b)))
                    .child(message),
            )
            .relative()
            .with_animation(
                "meeting-toast-enter",
                Animation::new(Duration::from_millis(260))
                    .with_easing(|progress| 1. - (1. - progress).powi(3)),
                move |element, progress| {
                    let (offset_x, offset_y) = direction.entry_offset(if reduce_motion {
                        0.
                    } else {
                        16. * (1. - progress)
                    });
                    element
                        .left(px(offset_x))
                        .top(px(offset_y))
                        .opacity(progress)
                },
            );

        div()
            .id("meeting-toast-window-content")
            .size_full()
            .flex()
            .items_start()
            .justify_start()
            .child(card)
            .into_any_element()
    }
}
