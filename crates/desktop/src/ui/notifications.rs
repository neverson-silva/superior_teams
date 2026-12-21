use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use crate::{
    application::notifications::{DesktopEvent, Notice},
    ui::{
        assets::{fluent_icon, image},
        i18n::{Locale, tr},
        teams::TeamTextField,
        theme::{Theme, ThemeVariant},
        windowing::notification_policy::NotificationPosition,
    },
};
use gpui::{
    Animation, AnimationExt, BoxShadow, Context, Entity, FontWeight, Hsla, ImageSource,
    InteractiveElement, IntoElement, Render, SharedString, Window, div, img, point, prelude::*, px,
    rgb,
};
use tokio::sync::mpsc::UnboundedSender;

pub(crate) const NOTIFICATION_SURFACE_WIDTH: f32 = 405.05;
pub(crate) const NOTIFICATION_CARD_HEIGHT: f32 = 214.;
pub(crate) const MEETING_TOAST_WIDTH: f32 = 300.;
pub(crate) const MEETING_TOAST_HEIGHT: f32 = 218.;
pub(crate) const MEETING_TOAST_RADIUS: f32 = 17.;
pub(crate) const MEETING_TOAST_FOOTER_HEIGHT: f32 = 52.;
pub(crate) const MEETING_TOAST_CIRCLE_SIZE: f32 = 60.;
pub(crate) const MEETING_TOAST_ICON_SIZE: f32 = 24.;
pub(crate) const MEETING_TOAST_BLUR_BG: u32 = 0x6f6696c4;
pub(crate) const MEETING_TOAST_CIRCLE_BG: u32 = 0xf0f0f5;
pub(crate) const MEETING_TOAST_ICON_COLOR: u32 = 0x242424;
pub(crate) const MEETING_TOAST_TEXT_COLOR: u32 = 0xffffff;
pub(crate) const MEETING_TOAST_SUBTITLE_COLOR: u32 = 0xebe9f4;
pub(crate) const NOTIFICATION_CARD_BACKGROUND: u32 = 0x44468A;
pub(crate) const MEETING_TOAST_SOLID_BG: u32 = NOTIFICATION_CARD_BACKGROUND;
pub(crate) const NOTIFICATION_REPLY_BACKGROUND: u32 = 0x353766;
pub(crate) const NOTIFICATION_TEXT: u32 = 0xFFFFFF;
pub(crate) const NOTIFICATION_BORDER: u32 = 0x54568F;

#[derive(Clone, Copy)]
pub(crate) struct NotificationPalette {
    pub card: u32,
    pub reply: u32,
    pub text: u32,
    pub muted: u32,
    pub border: u32,
}

pub(crate) const fn notification_palette(theme: Theme) -> NotificationPalette {
    if matches!(theme.variant, ThemeVariant::HighContrast) {
        NotificationPalette {
            card: theme.surface,
            reply: theme.background,
            text: theme.text,
            muted: theme.muted,
            border: theme.line,
        }
    } else {
        NotificationPalette {
            card: NOTIFICATION_CARD_BACKGROUND,
            reply: NOTIFICATION_REPLY_BACKGROUND,
            text: NOTIFICATION_TEXT,
            muted: NOTIFICATION_TEXT,
            border: NOTIFICATION_BORDER,
        }
    }
}
const NOTIFICATION_SHADOW_INSET: f32 = 18.;
const NOTIFICATION_AVATAR_SIZE: f32 = 48.;
const NOTIFICATION_REPLY_HEIGHT: f32 = 42.;

pub(crate) fn notification_window_size(notice: &Notice) -> (f32, f32) {
    let body_lines = if notice.preview_enabled || notice.call {
        estimated_line_count(&notice.body, 36).min(3)
    } else {
        1
    };
    let context_height = has_conversation_context(notice)
        .then_some(16.)
        .unwrap_or(0.);
    let content_gaps = if context_height > 0. { 4. } else { 2. };
    let content_height =
        NOTIFICATION_AVATAR_SIZE.max(20. + context_height + content_gaps + body_lines as f32 * 19.);
    let extra_height = if notice.call {
        Some(32.)
    } else if should_show_reply_input(notice) {
        Some(NOTIFICATION_REPLY_HEIGHT)
    } else {
        None
    };
    let surface_height = 2.
        + 14.
        + 22.
        + 10.
        + content_height
        + extra_height.map_or(0., |height| 10. + height)
        + 14.;
    let card_height = if should_show_reply_input(notice) {
        NOTIFICATION_CARD_HEIGHT
    } else {
        surface_height
    };
    (
        NOTIFICATION_SURFACE_WIDTH + NOTIFICATION_SHADOW_INSET * 2.,
        card_height + NOTIFICATION_SHADOW_INSET * 2.,
    )
}

fn has_conversation_context(notice: &Notice) -> bool {
    notice.preview_enabled
        && !notice.call
        && !notice.title.trim().is_empty()
        && notice
            .sender_name
            .as_deref()
            .is_none_or(|sender| !notice.title.trim().eq_ignore_ascii_case(sender.trim()))
        && !notice.title.trim().starts_with("Superior Teams ·")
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

fn should_show_reply_input(notice: &Notice) -> bool {
    notice.preview_enabled && !notice.call && has_action(notice, "reply")
}

fn notification_sender_name(notice: &Notice, locale: Locale) -> String {
    let fallback = tr(locale, "notification.newMessage", "Nova mensagem").to_string();
    notice
        .sender_name
        .as_deref()
        .filter(|name| !name.trim().is_empty())
        .or_else(|| (notice.call && notice.preview_enabled).then_some(notice.title.as_str()))
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(fallback.as_str())
        .to_owned()
}

fn notification_message_body(notice: &Notice, locale: Locale) -> String {
    if notice.preview_enabled || notice.call {
        notice.body.trim().to_owned()
    } else {
        tr(locale, "notification.messageSent", "Enviou uma mensagem").to_string()
    }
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
    reply_sending: bool,
    reply_error: Option<String>,
    closing: bool,
    hovered: Arc<AtomicBool>,
    test_notice: bool,
}

impl DesktopNotificationView {
    pub(crate) fn new(
        notice: Notice,
        locale: Locale,
        theme: Theme,
        position: NotificationPosition,
        avatar: Option<ImageSource>,
        events: UnboundedSender<DesktopEvent>,
        test_notice: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let reply = Arc::new(Mutex::new(String::new()));
        let hovered = Arc::new(AtomicBool::new(false));
        let palette = notification_palette(theme);
        let reply_input = if should_show_reply_input(&notice) {
            let mut reply_theme = theme;
            reply_theme.text = palette.text;
            reply_theme.muted = palette.muted;
            reply_theme.brand_bright = palette.text;
            let changed = Arc::clone(&reply);
            let submitted = Arc::clone(&reply);
            let sender = events.clone();
            let id = notice.id.clone();
            let pointer_inside = Arc::clone(&hovered);
            let pause_sender = events.clone();
            let pause_id = notice.id.clone();
            Some(cx.new(|input_cx| {
                TeamTextField::new(
                    input_cx,
                    reply_theme,
                    locale,
                    "notification.quickReplyPlaceholder",
                    "Envie uma resposta rápida",
                    "",
                    Some(4000),
                    NOTIFICATION_REPLY_HEIGHT,
                    gpui::rgb(palette.reply),
                    palette.reply,
                    true,
                    move |value, _| {
                        if let Ok(mut current) = changed.lock() {
                            *current = value.clone();
                        }
                        let paused =
                            pointer_inside.load(Ordering::Acquire) || !value.trim().is_empty();
                        let _ = pause_sender.send(DesktopEvent::TimeoutPaused {
                            id: pause_id.clone(),
                            paused,
                        });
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
            reply_sending: false,
            reply_error: None,
            closing: false,
            hovered,
            test_notice,
        }
    }

    pub(crate) fn set_reply_sending(&mut self, sending: bool, cx: &mut Context<Self>) {
        self.reply_sending = sending;
        if sending {
            self.reply_error = None;
        }
        self.notify_timeout_pause(self.should_pause_timeout());
        cx.notify();
    }

    pub(crate) fn set_reply_error(&mut self, error: String, cx: &mut Context<Self>) {
        self.reply_sending = false;
        self.reply_error = Some(error);
        self.notify_timeout_pause(self.should_pause_timeout());
        cx.notify();
    }

    pub(crate) fn set_closing(&mut self, closing: bool, cx: &mut Context<Self>) {
        self.closing = closing;
        cx.notify();
    }

    fn submit_reply(&mut self, cx: &mut Context<Self>) {
        if self.reply_sending {
            return;
        }
        let text = self
            .reply
            .lock()
            .map(|value| value.trim().to_owned())
            .unwrap_or_default();
        if text.is_empty() {
            return;
        }
        self.reply_sending = true;
        self.reply_error = None;
        self.notify_timeout_pause(true);
        let _ = self.events.send(DesktopEvent::Action {
            id: self.notice.id.clone(),
            action: "reply".into(),
            reply: Some(text),
        });
        cx.notify();
    }

    fn set_hovered(&mut self, hovered: bool) {
        if self.test_notice {
            return;
        }
        if self.hovered.load(Ordering::Acquire) == hovered {
            return;
        }
        self.hovered.store(hovered, Ordering::Release);
        self.notify_timeout_pause(self.should_pause_timeout());
    }

    fn should_pause_timeout(&self) -> bool {
        self.hovered.load(Ordering::Acquire)
            || self.reply_sending
            || self
                .reply
                .lock()
                .is_ok_and(|value| !value.trim().is_empty())
    }

    fn notify_timeout_pause(&self, paused: bool) {
        let _ = self.events.send(DesktopEvent::TimeoutPaused {
            id: self.notice.id.clone(),
            paused,
        });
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
        notification_sender_name(&self.notice, self.locale)
    }

    fn avatar(&self, name: &str) -> gpui::AnyElement {
        if self.notice.sender_name.is_none() {
            return div()
                .size(px(NOTIFICATION_AVATAR_SIZE))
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
                .size(px(NOTIFICATION_AVATAR_SIZE))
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
            .size(px(NOTIFICATION_AVATAR_SIZE))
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
        let palette = notification_palette(self.theme);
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
            .border_color(rgb(palette.border))
            .bg(rgb(palette.reply))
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
                    .text_color(rgb(palette.text))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(palette.card)))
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
        let palette = notification_palette(self.theme);
        let background = palette.card;
        let border = palette.border;
        let primary = palette.text;
        let secondary = palette.muted;
        let icon_tone = "white";
        let title = if self.notice.call && !self.notice.preview_enabled {
            tr(self.locale, "incoming.title", "Chamada recebida").to_string()
        } else {
            name.clone()
        };
        let body = notification_message_body(&self.notice, self.locale);
        let context = has_conversation_context(&self.notice).then(|| self.notice.title.clone());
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
                    .hover(|style| style.bg(rgb(palette.reply)))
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
                .hover(|style| style.bg(rgb(palette.reply)))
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
            .gap(px(12.))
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
                            .text_size(px(16.))
                            .line_height(px(20.))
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
                    .when_some(context, |element, context| {
                        element.child(
                            div()
                                .w_full()
                                .overflow_hidden()
                                .text_size(px(12.))
                                .line_height(px(16.))
                                .text_color(rgb(secondary))
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(context),
                        )
                    })
                    .child(
                        div()
                            .w_full()
                            .text_size(px(14.))
                            .line_height(px(19.))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(rgb(primary))
                            .line_clamp(3)
                            .child(body),
                    ),
            )
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, _| this.dispatch("default")));

        let reply_row = self.reply_input.clone().map(|input| {
            div()
                .relative()
                .w_full()
                .h(px(NOTIFICATION_REPLY_HEIGHT))
                .rounded(px(5.))
                .border_1()
                .border_color(rgb(palette.reply))
                .bg(rgb(palette.reply))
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
                        .hover(|style| style.bg(rgb(palette.card)))
                        .aria_label(tr(self.locale, "notification.sendReply", "Enviar resposta"))
                        .child(fluent_icon(
                            if self.reply_sending {
                                "ArrowSyncRegular"
                            } else {
                                "SendRegular"
                            },
                            icon_tone,
                            19.,
                        ))
                        .on_click(cx.listener(|this, _, _, cx| this.submit_reply(cx))),
                )
        });
        let reply_error = self.reply_error.clone().map(|error| {
            div()
                .absolute()
                .left(px(14.))
                .right(px(14.))
                .bottom(px(1.))
                .h(px(12.))
                .overflow_hidden()
                .text_size(px(10.))
                .line_height(px(12.))
                .text_ellipsis()
                .whitespace_nowrap()
                .text_color(rgb(palette.text))
                .child(error)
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
                            palette.reply
                        }))
                        .text_size(px(12.))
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

        let (entry_offset_x, entry_offset_y) = self.position.entry_offset(10.);
        let shadow_inset = NOTIFICATION_SHADOW_INSET;
        let reduce_motion = cx.reduce_motion();
        let closing = self.closing;
        div()
            .size_full()
            .relative()
            .on_mouse_move(cx.listener(|this, _, _, _| this.set_hovered(true)))
            .on_mouse_exit(cx.listener(|this, _, _, _| this.set_hovered(false)))
            .child(
                div()
                    .absolute()
                    .left(px(shadow_inset + entry_offset_x))
                    .top(px(shadow_inset + entry_offset_y))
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
                            .justify_between()
                            .px(px(14.))
                            .pt(px(14.))
                            .pb(px(14.))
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
                                            .size(px(18.))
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
                            .when_some(reply_error, |element, error| element.child(error))
                            .child(action_menu),
                    )
                    .with_animation(
                        "desktop-notification-enter",
                        Animation::new(Duration::from_millis(230))
                            .with_easing(|progress| 1. - (1. - progress).powi(3)),
                        move |element, progress| {
                            if reduce_motion {
                                element.opacity(if closing { 0. } else { 1. })
                            } else if closing {
                                element
                                    .left(px(shadow_inset + entry_offset_x * progress))
                                    .top(px(shadow_inset + entry_offset_y * progress))
                                    .opacity(1. - progress)
                            } else {
                                element
                                    .left(px(shadow_inset + entry_offset_x * (1. - progress)))
                                    .top(px(shadow_inset + entry_offset_y * (1. - progress)))
                                    .opacity(progress)
                            }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(preview_enabled: bool) -> Notice {
        Notice {
            id: "notification-test".into(),
            title: "Equipe de suporte".into(),
            body: "Uma mensagem longa com conteúdo e emojis 🙂 que ocupa mais de uma linha.".into(),
            sender_name: Some("Ana Costa".into()),
            sender_id: Some("ana".into()),
            preview_enabled,
            is_message: true,
            sound: false,
            call: false,
            actions: vec![("reply", "Responder".into())],
        }
    }

    #[test]
    fn hidden_preview_omits_reply_row_and_uses_compact_height() {
        let hidden = notification_window_size(&notice(false));
        let visible = notification_window_size(&notice(true));

        assert_eq!(hidden.0, visible.0);
        assert!(hidden.1 < visible.1);
        assert!((visible.0 - NOTIFICATION_SHADOW_INSET * 2. - 405.05).abs() < 0.01);
        assert!((visible.1 - NOTIFICATION_SHADOW_INSET * 2. - 214.).abs() < 0.01);
    }

    #[test]
    fn branded_notification_palette_matches_the_approved_colors() {
        let palette = notification_palette(Theme::from_variant(ThemeVariant::Dark));
        assert_eq!(palette.card, 0x44468A);
        assert_eq!(palette.reply, 0x353766);
        assert_eq!(palette.text, 0xFFFFFF);
        assert_eq!(palette.muted, 0xFFFFFF);
    }

    #[test]
    fn high_contrast_notifications_keep_the_accessibility_palette() {
        let theme = Theme::from_variant(ThemeVariant::HighContrast);
        let palette = notification_palette(theme);
        assert_eq!(palette.card, theme.surface);
        assert_eq!(palette.reply, theme.background);
        assert_eq!(palette.text, theme.text);
        assert_eq!(palette.border, theme.line);
    }

    #[test]
    fn notification_context_is_only_present_with_message_preview() {
        assert!(!has_conversation_context(&notice(false)));
        assert!(has_conversation_context(&notice(true)));
    }

    #[test]
    fn disabled_preview_keeps_sender_and_replaces_message_text() {
        let hidden = notice(false);

        assert_eq!(notification_sender_name(&hidden, Locale::PtBr), "Ana Costa");
        assert_eq!(
            notification_message_body(&hidden, Locale::PtBr),
            "Enviou uma mensagem"
        );
        assert!(!should_show_reply_input(&hidden));
        assert!(should_show_reply_input(&notice(true)));
    }

    #[test]
    fn missing_message_sender_never_falls_back_to_group_title() {
        let mut missing_sender = notice(true);
        missing_sender.sender_name = None;

        assert_eq!(
            notification_sender_name(&missing_sender, Locale::PtBr),
            "Nova mensagem"
        );
    }
}
