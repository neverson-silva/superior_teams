use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use crate::{
    application::notifications::{DesktopEvent, Notice},
    ui::{
        assets::{fluent_icon, image},
        i18n::{Locale, tr},
        teams::TeamTextField,
        theme::{Theme, ThemeVariant},
        windowing::notification_placement::{NotificationPosition, NotificationVertical},
    },
};
use gpui::{
    Animation, AnimationExt, BoxShadow, Context, Entity, FontWeight, Hsla, ImageSource,
    IntoElement, Render, SharedString, Window, div, img, point, prelude::*, px, rgb,
};
use tokio::sync::mpsc::UnboundedSender;

pub(crate) const NOTIFICATION_SURFACE_WIDTH: f32 = 400.;
const NOTIFICATION_SHADOW_INSET: f32 = 22.;

pub(crate) fn notification_window_size(notice: &Notice) -> (f32, f32) {
    let body_lines = if notice.preview_enabled {
        estimated_line_count(&notice.body, 34).min(3)
    } else {
        1
    };
    let content_height = if notice.preview_enabled {
        (22. + 2. + body_lines as f32 * 24.).max(64.)
    } else {
        64.
    };
    let extra_height = if notice.call {
        Some(36.)
    } else if notice.preview_enabled && has_action(notice, "reply") {
        Some(44.)
    } else {
        None
    };
    let surface_height = 2.
        + 18.
        + 22.
        + 12.
        + content_height
        + extra_height.map_or(0., |height| 12. + height)
        + 24.;
    (
        NOTIFICATION_SURFACE_WIDTH + NOTIFICATION_SHADOW_INSET * 2.,
        surface_height + NOTIFICATION_SHADOW_INSET * 2.,
    )
}

fn estimated_line_count(text: &str, characters_per_line: usize) -> usize {
    if text.trim().is_empty() {
        return 1;
    }
    text.split_whitespace()
        .fold((0usize, 0usize), |(lines, used), word| {
            let word_len = word.chars().count();
            if used == 0 {
                (lines + 1, word_len.min(characters_per_line))
            } else if used + 1 + word_len <= characters_per_line {
                (lines, used + 1 + word_len)
            } else {
                (lines + 1, word_len.min(characters_per_line))
            }
        })
        .0
        .max(1)
}

fn has_action(notice: &Notice, action: &str) -> bool {
    notice
        .actions
        .iter()
        .any(|(candidate, _)| *candidate == action)
}

pub(crate) struct DesktopNotificationView {
    notice: Notice,
    locale: Locale,
    theme: Theme,
    position: NotificationPosition,
    avatar: Option<ImageSource>,
    events: UnboundedSender<DesktopEvent>,
    reply: Arc<Mutex<String>>,
    reply_input: Option<Entity<TeamTextField>>,
    more_open: bool,
}

impl DesktopNotificationView {
    pub(crate) fn new(
        notice: Notice,
        locale: Locale,
        theme: Theme,
        position: NotificationPosition,
        avatar: Option<ImageSource>,
        events: UnboundedSender<DesktopEvent>,
        cx: &mut Context<Self>,
    ) -> Self {
        let reply = Arc::new(Mutex::new(String::new()));
        let reply_input = if notice.preview_enabled && !notice.call && has_action(&notice, "reply")
        {
            let changed = Arc::clone(&reply);
            let submitted = Arc::clone(&reply);
            let sender = events.clone();
            let id = notice.id.clone();
            Some(cx.new(|input_cx| {
                TeamTextField::new(
                    input_cx,
                    theme,
                    locale,
                    "notification.quickReplyPlaceholder",
                    "Envie uma resposta rápida",
                    "",
                    Some(4000),
                    44.,
                    theme.color("appBg"),
                    theme.line,
                    true,
                    move |value, _| {
                        if let Ok(mut current) = changed.lock() {
                            *current = value;
                        }
                    },
                )
                .with_id(format!("desktop-notification-reply-{id}"))
                .with_style(18., false)
                .without_chrome()
                .with_horizontal_insets(14., 48.)
                .with_line_height(22.)
                .with_submit_handler(move |_| {
                    let text = submitted
                        .lock()
                        .map(|value| value.trim().to_owned())
                        .unwrap_or_default();
                    if !text.is_empty() {
                        let _ = sender.send(DesktopEvent::Action {
                            id: id.clone(),
                            action: "reply".into(),
                            reply: Some(text),
                        });
                    }
                })
            }))
        } else {
            None
        };
        Self {
            notice,
            locale,
            theme,
            position,
            avatar,
            events,
            reply,
            reply_input,
            more_open: false,
        }
    }

    fn dispatch(&mut self, action: &'static str) {
        self.more_open = false;
        let _ = self.events.send(DesktopEvent::Action {
            id: self.notice.id.clone(),
            action: action.into(),
            reply: None,
        });
    }

    fn dismiss(&self) {
        let _ = self
            .events
            .send(DesktopEvent::Closed(self.notice.id.clone()));
    }

    fn sender_name(&self) -> String {
        if !self.notice.preview_enabled {
            return tr(self.locale, "notification.newMessage", "Nova mensagem").to_string();
        }
        let fallback = tr(self.locale, "notification.newMessage", "Nova mensagem").to_string();
        self.notice
            .sender_name
            .as_deref()
            .filter(|name| !name.trim().is_empty())
            .or_else(|| {
                (!self.notice.title.trim().is_empty()).then_some(self.notice.title.as_str())
            })
            .unwrap_or(fallback.as_str())
            .to_owned()
    }

    fn avatar(&self, name: &str) -> gpui::AnyElement {
        if !self.notice.preview_enabled || self.notice.sender_name.is_none() {
            return div()
                .size(px(64.))
                .flex_none()
                .rounded_full()
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(self.theme.surface2))
                .child(image("app-icon.png", 42.))
                .into_any_element();
        }
        if let Some(source) = &self.avatar {
            return img(source.clone())
                .size(px(64.))
                .flex_none()
                .rounded_full()
                .object_fit(gpui::ObjectFit::Cover)
                .into_any_element();
        }
        let palette_index = self
            .notice
            .sender_id
            .as_deref()
            .unwrap_or(name)
            .bytes()
            .fold(0usize, |value, byte| {
                value.wrapping_mul(31).wrapping_add(byte as usize)
            });
        let (background, foreground) = self.theme.meeting_avatar_palette(palette_index);
        let initials = name
            .split_whitespace()
            .filter_map(|part| part.chars().next())
            .take(2)
            .flat_map(char::to_uppercase)
            .collect::<String>();
        div()
            .size(px(64.))
            .flex_none()
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(background))
            .text_size(px(22.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(foreground))
            .child(if initials.is_empty() {
                "?".to_owned()
            } else {
                initials
            })
            .into_any_element()
    }

    fn render_action_menu(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let actions = self
            .notice
            .actions
            .iter()
            .filter(|(action, _)| matches!(*action, "read" | "hide"))
            .cloned()
            .collect::<Vec<_>>();
        if !self.more_open || actions.is_empty() {
            return div().into_any_element();
        }
        div()
            .absolute()
            .top(px(44.))
            .right(px(18.))
            .w(px(184.))
            .flex()
            .flex_col()
            .p(px(4.))
            .gap(px(2.))
            .rounded(px(7.))
            .border_1()
            .border_color(rgb(self.theme.line))
            .bg(rgb(self.theme.surface2))
            .shadow(notification_shadow(self.theme))
            .children(actions.into_iter().map(|(action, label)| {
                div()
                    .id(SharedString::from(format!("notification-action-{action}")))
                    .w_full()
                    .min_h(px(32.))
                    .flex()
                    .items_center()
                    .px(px(8.))
                    .rounded(px(4.))
                    .text_size(px(13.))
                    .text_color(rgb(self.theme.text))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(self.theme.background)))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, _| this.dispatch(action)))
            }))
            .into_any_element()
    }
}

impl Render for DesktopNotificationView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let name = self.sender_name();
        let avatar = self.avatar(&name);
        let background = self.theme.surface;
        let border = self.theme.line;
        let primary = self.theme.text;
        let secondary = self.theme.muted;
        let icon_tone = if self.theme.is_dark { "light" } else { "dark" };
        let title = if self.notice.preview_enabled {
            name.clone()
        } else if self.notice.call {
            tr(self.locale, "incoming.title", "Chamada recebida").to_string()
        } else {
            tr(self.locale, "notification.newMessage", "Nova mensagem").to_string()
        };
        let body = if self.notice.preview_enabled {
            self.notice.body.trim().to_owned()
        } else if self.notice.call {
            tr(self.locale, "incoming.title", "Chamada recebida").to_string()
        } else {
            String::new()
        };
        let has_more_actions = self
            .notice
            .actions
            .iter()
            .any(|(action, _)| matches!(*action, "read" | "hide"));
        let action_menu = self.render_action_menu(cx);

        let mut header_actions = div().flex().items_center().gap(px(8.));
        if has_more_actions {
            header_actions = header_actions.child(
                div()
                    .id("desktop-notification-more")
                    .size(px(28.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .text_color(rgb(secondary))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(self.theme.surface2)))
                    .aria_label(tr(self.locale, "notification.moreActions", "Mais ações"))
                    .child(fluent_icon("MoreHorizontalRegular", icon_tone, 18.))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.more_open = !this.more_open;
                        cx.notify();
                    })),
            );
        }
        header_actions = header_actions.child(
            div()
                .id("desktop-notification-dismiss")
                .size(px(28.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .text_color(rgb(secondary))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(self.theme.surface2)))
                .aria_label(tr(
                    self.locale,
                    "notification.dismiss",
                    "Dispensar notificação",
                ))
                .child(fluent_icon("DismissRegular", icon_tone, 18.))
                .on_click(cx.listener(|this, _, _, _| this.dismiss())),
        );

        let content = div()
            .id("desktop-notification-open")
            .flex()
            .items_start()
            .gap(px(15.))
            .child(avatar)
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .w_full()
                            .overflow_hidden()
                            .text_size(px(18.))
                            .line_height(px(22.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(primary))
                            .child(
                                div()
                                    .min_w_0()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(title),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_size(px(18.))
                            .line_height(px(24.))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(rgb(if self.notice.preview_enabled {
                                primary
                            } else {
                                secondary
                            }))
                            .line_clamp(3)
                            .child(body),
                    ),
            )
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, _| this.dispatch("default")));

        let reply_row = self.reply_input.clone().map(|input| {
            let input_events = self.events.clone();
            let reply = Arc::clone(&self.reply);
            let id = self.notice.id.clone();
            div()
                .relative()
                .w_full()
                .h(px(44.))
                .rounded(px(5.))
                .border_1()
                .border_color(rgb(border))
                .bg(rgb(self.theme.background))
                .child(input)
                .child(
                    div()
                        .id("desktop-notification-send")
                        .absolute()
                        .top_0()
                        .right_0()
                        .bottom_0()
                        .w(px(44.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .text_color(rgb(secondary))
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(self.theme.surface2)))
                        .aria_label(tr(self.locale, "notification.sendReply", "Enviar resposta"))
                        .child(fluent_icon("SendRegular", icon_tone, 21.))
                        .on_click(move |_, _, _| {
                            let text = reply
                                .lock()
                                .map(|value| value.trim().to_owned())
                                .unwrap_or_default();
                            if !text.is_empty() {
                                let _ = input_events.send(DesktopEvent::Action {
                                    id: id.clone(),
                                    action: "reply".into(),
                                    reply: Some(text),
                                });
                            }
                        }),
                )
        });

        let call_actions = if self.notice.call {
            let actions = self
                .notice
                .actions
                .iter()
                .filter(|(action, _)| matches!(*action, "accept" | "video" | "decline"))
                .cloned()
                .collect::<Vec<_>>();
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(8.))
                .children(actions.into_iter().map(|(action, label)| {
                    let intent = action;
                    div()
                        .id(SharedString::from(format!("notification-call-{intent}")))
                        .min_w(px(72.))
                        .h(px(32.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .px(px(10.))
                        .rounded(px(5.))
                        .bg(rgb(if intent == "decline" {
                            self.theme.danger
                        } else {
                            self.theme.brand
                        }))
                        .text_size(px(13.))
                        .text_color(rgb(primary))
                        .cursor_pointer()
                        .hover(|style| style.opacity(0.86))
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, _| this.dispatch(intent)))
                }))
                .into_any_element()
        } else {
            div().into_any_element()
        };

        let entry_offset = if self.position.vertical == NotificationVertical::Top {
            -10.
        } else {
            10.
        };
        let shadow_inset = NOTIFICATION_SHADOW_INSET;
        div().size_full().relative().child(
            div()
                .absolute()
                .left(px(shadow_inset))
                .top(px(shadow_inset + entry_offset))
                .w(px(NOTIFICATION_SURFACE_WIDTH))
                .h(px(
                    notification_window_size(&self.notice).1 - shadow_inset * 2.
                ))
                .flex()
                .flex_col()
                .rounded(px(8.))
                .shadow(notification_shadow(self.theme))
                .child(
                    div()
                        .relative()
                        .w_full()
                        .h(px(
                            notification_window_size(&self.notice).1 - shadow_inset * 2.
                        ))
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .px(px(20.))
                        .pt(px(18.))
                        .pb(px(24.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgb(border))
                        .bg(rgb(background))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .h(px(22.))
                                .gap(px(12.))
                                .child(
                                    img(crate::ui::assets::asset_path("app-icon.png"))
                                        .size(px(20.))
                                        .flex_none()
                                        .object_fit(gpui::ObjectFit::Cover),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px(16.))
                                        .line_height(px(20.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(primary))
                                        .child("Superior Teams"),
                                )
                                .child(header_actions),
                        )
                        .child(content)
                        .when_some(reply_row, |element, reply| element.child(reply))
                        .when(self.notice.call, |element| element.child(call_actions))
                        .child(action_menu),
                )
                .with_animation(
                    "desktop-notification-enter",
                    Animation::new(Duration::from_millis(180))
                        .with_easing(|progress| 1. - (1. - progress).powi(3)),
                    move |element, progress| {
                        element
                            .top(px(shadow_inset + entry_offset * (1. - progress)))
                            .opacity(progress)
                    },
                ),
        )
    }
}

fn notification_shadow(theme: Theme) -> Vec<BoxShadow> {
    if theme.variant == ThemeVariant::HighContrast {
        return Vec::new();
    }
    let mut ambient: Hsla = theme.color("floatingSurfaceShadowAmbient").into();
    let mut contact: Hsla = theme.color("floatingSurfaceShadowContact").into();
    if !theme.is_dark {
        ambient.a *= 0.78;
        contact.a *= 0.78;
    }
    vec![
        BoxShadow {
            color: ambient,
            blur_radius: px(4.),
            spread_radius: px(0.),
            offset: point(px(0.), px(1.)),
            inset: false,
        },
        BoxShadow {
            color: contact,
            blur_radius: px(6.),
            spread_radius: px(0.),
            offset: point(px(0.), px(2.)),
            inset: false,
        },
    ]
}
