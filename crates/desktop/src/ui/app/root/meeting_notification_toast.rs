use super::*;
use crate::ui::windowing::notification_placement::{
    NotificationHorizontal, NotificationPosition, NotificationVertical,
};
use std::time::Duration;

#[derive(Clone, Debug)]
pub(super) struct MeetingToastData {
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
    theme: Theme,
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
            theme,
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
    ) -> gpui::Stateful<gpui::Div> {
        let sender = self.intents.clone();
        let event_id = self.data.notification_id.clone();
        div()
            .id(id)
            .h(px(48.))
            .flex()
            .flex_grow(1.)
            .items_center()
            .justify_center()
            .gap(px(7.))
            .text_size(px(13.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(rgb(self.theme.text))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(self.theme.surface2)))
            .child(crate::ui::assets::fluent_icon(
                icon,
                if self.theme.is_dark { "light" } else { "dark" },
                17.,
            ))
            .child(label)
            .on_click(move |_, _, _| {
                let _ = sender.send(AppIntent::MeetingToastAction {
                    notification_id: event_id.clone(),
                    action,
                });
            })
    }
}

impl Render for MeetingToastView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let locale = self.locale;
        let data = &self.data;
        let time = chrono::DateTime::parse_from_rfc3339(&data.starts_at)
            .ok()
            .map(|value| {
                value
                    .with_timezone(&chrono::Local)
                    .format("%H:%M")
                    .to_string()
            });
        let detail = match (data.organizer_name.trim(), time.as_deref()) {
            (organizer, Some(time)) if !organizer.is_empty() => format!("{organizer} · {time}"),
            (organizer, _) if !organizer.is_empty() => organizer.to_owned(),
            (_, Some(time)) => format!("{} · {time}", tr(locale, "calls.meeting", "Reunião")),
            _ => tr(locale, "calls.meeting", "Reunião").to_string(),
        };
        let close_sender = self.intents.clone();
        let close_id = data.notification_id.clone();
        let join = (!data.join_url.trim().is_empty()).then(|| {
            self.action_button(
                "meeting-toast-join",
                "VideoRegular",
                tr(locale, "calls.joinMeeting", "Entrar na reunião"),
                MeetingToastAction::Join,
            )
        });
        let message = (!data.chat_target.trim().is_empty()).then(|| {
            self.action_button(
                "meeting-toast-message",
                "ChatRegular",
                tr(locale, "calls.openConversation", "Mensagem"),
                MeetingToastAction::Message,
            )
        });
        let has_join = join.is_some();
        let has_message = message.is_some();
        let direction = self.position;
        let card = div()
            .id("meeting-toast-card")
            .w(px(328.))
            .h(px(238.))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(17.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.call_popover_background()))
            .shadow(crate::ui::shared::floating_surface_shadow())
            .child(
                div()
                    .relative()
                    .h(px(80.))
                    .flex_none()
                    .px(px(30.))
                    .pt(px(19.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(5.))
                    .child(
                        div()
                            .w_full()
                            .text_center()
                            .text_size(px(14.))
                            .line_height(px(18.))
                            .line_clamp(2)
                            .text_ellipsis()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.text))
                            .child(data.title.clone()),
                    )
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .text_center()
                            .text_size(px(11.5))
                            .text_color(rgb(theme.muted))
                            .child(detail),
                    )
                    .child(
                        div()
                            .id("meeting-toast-dismiss")
                            .absolute()
                            .top(px(7.))
                            .right(px(8.))
                            .size(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(rgb(theme.surface2))
                            .text_color(rgb(theme.muted))
                            .cursor_pointer()
                            .hover(|style| style.bg(rgb(theme.line)))
                            .child(crate::ui::assets::fluent_icon(
                                "DismissRegular",
                                if theme.is_dark { "light" } else { "dark" },
                                12.,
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
                    .flex_grow(1.)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .size(px(56.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(rgb(theme.surface2))
                            .child(crate::ui::assets::fluent_icon(
                                "CalendarLtrRegular",
                                "brand",
                                27.,
                            )),
                    ),
            )
            .child(
                div()
                    .h(px(49.))
                    .flex_none()
                    .flex()
                    .border_t_1()
                    .border_color(rgb(theme.line))
                    .when_some(join, |row, button| row.child(button))
                    .when(has_join && has_message, |row| {
                        row.child(div().h_full().w(px(1.)).bg(rgb(theme.line)))
                    })
                    .when_some(message, |row, button| row.child(button)),
            )
            .relative()
            .with_animation(
                "meeting-toast-enter",
                Animation::new(Duration::from_millis(280))
                    .with_easing(|progress| 1. - (1. - progress).powi(3)),
                move |element, progress| {
                    let distance = 18. * (1. - progress);
                    let offset = match direction.horizontal {
                        NotificationHorizontal::Right => distance,
                        NotificationHorizontal::Left => -distance,
                        NotificationHorizontal::Center => 0.,
                    };
                    let vertical_offset = match direction.vertical {
                        NotificationVertical::Top => distance,
                        NotificationVertical::Bottom => -distance,
                    };
                    if direction.horizontal == NotificationHorizontal::Center {
                        element.top(px(vertical_offset)).opacity(progress)
                    } else {
                        element.left(px(offset)).opacity(progress)
                    }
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
