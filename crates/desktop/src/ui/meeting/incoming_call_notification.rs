//! Compact desktop push surface. No document chrome, owner or app activation.
use crate::{
    domain::incoming_call::{
        IncomingCallAction, IncomingCallKind, IncomingCallPhase, IncomingCallSnapshot,
    },
    ui::{
        assets::tinted_fluent_icon,
        i18n::{Locale, tr},
        theme::Theme,
        windowing::incoming_call_surface::{IncomingBackdrop, IncomingSurface},
    },
};
use gpui::{
    App, Context, FontWeight, IntoElement, KeyDownEvent, Render, SharedString, Window, div, img,
    prelude::*, px, rgb, rgba,
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

pub(crate) const INCOMING_NOTIFICATION_WIDTH: f32 = 328.;
pub(crate) const INCOMING_NOTIFICATION_HEIGHT: f32 = 310.;
pub(crate) const INCOMING_CARD_RADIUS: f32 = 20.;
pub(crate) const INCOMING_AVATAR_SIZE: f32 = 58.;
pub(crate) const INCOMING_ACTION_BUTTON_SIZE: f32 = 46.;
pub(crate) const INCOMING_ACCEPT_COLOR: u32 = 0x62c161;
pub(crate) const INCOMING_DECLINE_COLOR: u32 = 0xdf4a4f;
pub(crate) const INCOMING_SOLID_BG: u32 = crate::ui::notifications::NOTIFICATION_CARD_BACKGROUND;
pub(crate) const INCOMING_AVATAR_BG: u32 = 0xaaa2bd;
pub(crate) const INCOMING_TEXT_COLOR: u32 = 0xf5f5fa;
pub(crate) const INCOMING_MUTED_COLOR: u32 = 0xd3d0df;
pub(crate) const INCOMING_SUBTITLE_COLOR: u32 = 0xd5d2df;
pub(crate) const INCOMING_SUBJECT_COLOR: u32 = 0xb8b4c6;

pub(crate) struct IncomingCallNotificationView {
    pub data: IncomingCallSnapshot,
    avatar: Option<String>,
    locale: Locale,
    theme: Theme,
    surface: IncomingSurface,
    started: Instant,
    exiting: Option<Instant>,
    preview: bool,
    on_action: Arc<dyn Fn(IncomingCallAction)>,
}

impl IncomingCallNotificationView {
    pub fn new(
        data: IncomingCallSnapshot,
        locale: Locale,
        theme: Theme,
        surface: IncomingSurface,
        preview: bool,
        on_action: Arc<dyn Fn(IncomingCallAction)>,
    ) -> Self {
        Self {
            data,
            avatar: None,
            locale,
            theme,
            surface,
            started: Instant::now(),
            exiting: None,
            preview,
            on_action,
        }
    }
    pub fn update_data(
        &mut self,
        data: IncomingCallSnapshot,
        avatar: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if data.caller_name.trim().is_empty() {
            self.avatar = None;
        } else if avatar.is_some() {
            self.avatar = avatar;
        }
        self.data = data;
        cx.notify();
    }
    pub fn exit(&mut self, cx: &mut Context<Self>) {
        if self.exiting.is_none() {
            self.exiting = Some(Instant::now());
            cx.notify();
        }
    }
    fn dispatch(&mut self, action: IncomingCallAction, cx: &mut Context<Self>) {
        if self.exiting.is_some() || self.data.phase != IncomingCallPhase::Ringing {
            return;
        }
        (self.on_action)(action);
        if action == IncomingCallAction::Dismiss {
            self.exit(cx);
        } else {
            self.data.phase = if action == IncomingCallAction::Decline {
                IncomingCallPhase::Declining
            } else {
                IncomingCallPhase::Accepting
            };
            cx.notify();
        }
    }
    fn action(
        &self,
        id: &'static str,
        icon: &'static str,
        key: &'static str,
        fallback: &'static str,
        action: IncomingCallAction,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = self.data.phase == IncomingCallPhase::Ringing && self.exiting.is_none();
        let label = tr(self.locale, key, fallback);
        let color = if action == IncomingCallAction::Decline {
            INCOMING_DECLINE_COLOR
        } else {
            INCOMING_ACCEPT_COLOR
        };
        div()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(label.clone())
            .tab_stop(active)
            .focusable()
            .w(px(88.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(7.))
            .rounded(px(10.))
            .when(active, |el| el.cursor_pointer().hover(|s| s.opacity(0.82)))
            .when(!active, |el| el.opacity(0.48))
            .focus_visible(|s| s.border_2().border_color(rgb(0xb6b4ff)))
            .child(
                div()
                    .size(px(46.))
                    .rounded_full()
                    .bg(rgb(color))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(tinted_fluent_icon(icon, 0xffffff, 22.)),
            )
            .child(
                div()
                    .max_w(px(88.))
                    .min_h(px(32.))
                    .text_center()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(rgb(0xf5f5fa))
                    .child(label),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.dispatch(action, cx)))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    this.dispatch(action, cx);
                    cx.stop_propagation();
                }
            }))
    }
}
impl Render for IncomingCallNotificationView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let reduced = cx.reduce_motion() || self.surface.reduce_motion;
        let exiting = self.exiting.is_some();
        let elapsed = self.exiting.unwrap_or(self.started).elapsed();
        let duration = if exiting {
            Duration::from_millis(140)
        } else {
            Duration::from_millis(220)
        };
        let t = if reduced {
            1.
        } else {
            (elapsed.as_secs_f32() / duration.as_secs_f32()).clamp(0., 1.)
        };
        let progress = 1. - (1. - t).powi(3);
        self.surface.animate(window, progress, exiting);
        if t < 1. {
            window.request_animation_frame();
        } else if exiting {
            window.defer(cx, |window, _| window.remove_window());
        }
        let opacity = if cfg!(target_os = "macos") {
            1.
        } else if exiting {
            1. - progress
        } else {
            progress
        };
        let locale = self.locale;
        let (offset_x, offset_y) = if reduced || cfg!(target_os = "macos") {
            (0., 0.)
        } else {
            crate::ui::windowing::notification_policy::resolve_system_position(cx.compositor_name())
                .position
                .custom_surface_fallback()
                .entry_offset(14. * (1. - opacity))
        };
        let private = self.data.caller_name.trim().is_empty();
        let name = if private {
            tr(locale, "incoming.callerUnknown", "Chamada recebida").to_string()
        } else {
            self.data.caller_name.clone()
        };
        let context = match self.data.phase {
            IncomingCallPhase::Accepting => {
                tr(locale, "incoming.accepting", "Conectando à chamada…")
            }
            IncomingCallPhase::Declining => tr(locale, "incoming.declining", "Recusando chamada…"),
            IncomingCallPhase::Failed => tr(
                locale,
                "incoming.failed",
                "Não foi possível concluir. Tente novamente.",
            ),
            _ => match self.data.kind {
                IncomingCallKind::Direct => {
                    tr(locale, "incoming.directContext", "Está ligando para você")
                }
                IncomingCallKind::GroupInvitation => tr(
                    locale,
                    "incoming.groupContext",
                    "Convidou você para uma chamada em andamento",
                ),
                IncomingCallKind::MeetingInvitation => tr(
                    locale,
                    "incoming.meetingContext",
                    "Convidou você para uma reunião em andamento",
                ),
            },
        };
        let title = if self.preview {
            tr(locale, "incoming.preview", "Simulação de desenvolvimento")
        } else {
            tr(locale, "incoming.title", "Chamada recebida")
        };
        let initials = name
            .split_whitespace()
            .filter_map(|word| word.chars().next())
            .take(2)
            .flat_map(char::to_uppercase)
            .collect::<String>();
        let avatar = div()
            .size(px(58.))
            .flex_none()
            .rounded_full()
            .overflow_hidden()
            .bg(rgb(0xaaa2bd))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(21.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(0xf5f1fc))
            .child(if let Some(source) = &self.avatar {
                img(source.clone())
                    .size_full()
                    .object_fit(gpui::ObjectFit::Cover)
                    .into_any_element()
            } else if private {
                tinted_fluent_icon("PersonRegular", 0xf5f1fc, 38.)
            } else {
                div().child(initials).into_any_element()
            });
        let background = match self.surface.backdrop {
            IncomingBackdrop::Solid => rgb(INCOMING_SOLID_BG).into(),
            IncomingBackdrop::Blur => rgba(0x2422318f),
            IncomingBackdrop::LiquidGlass => rgba(0x17151f40),
        };
        div()
            .size_full()
            .font(crate::ui::theme::application_ui_font())
            .opacity(opacity)
            .child(
                div()
                    .id("incoming-call-notification")
                    .size_full()
                    .relative()
                    .left(px(offset_x))
                    .top(px(offset_y))
                    .rounded(px(20.))
                    .overflow_hidden()
                    .bg(background)
                    .border_1()
                    .border_color(rgba(if self.surface.backdrop == IncomingBackdrop::Solid {
                        0xffffff18
                    } else {
                        0xffffff36
                    }))
                    .flex()
                    .flex_col()
                    .items_center()
                    .pt(px(22.))
                    .px(px(22.))
                    .pb(px(18.))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(px(16.))
                            .text_color(rgb(0xd3d0df))
                            .child(title),
                    )
                    .child(
                        div()
                            .id("incoming-notification-dismiss")
                            .role(gpui::Role::Button)
                            .aria_label(tr(locale, "incoming.dismiss", "Dispensar notificação"))
                            .tab_stop(true)
                            .focusable()
                            .absolute()
                            .left(px(11.))
                            .top(px(10.))
                            .size(px(25.))
                            .rounded_full()
                            .bg(rgba(0xffffff12))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgba(0xffffff25)))
                            .focus_visible(|s| s.border_2().border_color(rgb(0xb6b4ff)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(tinted_fluent_icon("DismissRegular", 0xd5d2df, 14.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dispatch(IncomingCallAction::Dismiss, cx)
                            }))
                            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                                if matches!(e.keystroke.key.as_str(), "enter" | "space") {
                                    this.dispatch(IncomingCallAction::Dismiss, cx);
                                    cx.stop_propagation();
                                }
                            })),
                    )
                    .child(div().mt(px(18.)).child(avatar))
                    .child(
                        div()
                            .mt(px(10.))
                            .w_full()
                            .text_center()
                            .line_clamp(2)
                            .text_ellipsis()
                            .text_size(px(15.))
                            .line_height(px(19.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0xffffff))
                            .child(name),
                    )
                    .child(
                        div()
                            .mt(px(4.))
                            .w_full()
                            .text_center()
                            .line_clamp(2)
                            .text_ellipsis()
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(rgb(0xd5d2df))
                            .child(context),
                    )
                    .when(!self.data.subject.trim().is_empty(), |el| {
                        el.child(
                            div()
                                .w_full()
                                .truncate()
                                .text_center()
                                .text_size(px(11.))
                                .text_color(rgb(0xb8b4c6))
                                .child(self.data.subject.clone()),
                        )
                    })
                    .child(div().flex_grow(1.))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .justify_center()
                            .gap(px(7.))
                            .when(self.data.has_video_offer, |row| {
                                row.child(self.action(
                                    "incoming-accept-video",
                                    "VideoRegular",
                                    "incoming.acceptVideo",
                                    "Aceitar com vídeo",
                                    IncomingCallAction::AcceptVideo,
                                    cx,
                                ))
                            })
                            .child(self.action(
                                "incoming-accept-audio",
                                "CallRegular",
                                "incoming.acceptAudio",
                                "Aceitar com áudio",
                                IncomingCallAction::AcceptAudio,
                                cx,
                            ))
                            .child(self.action(
                                "incoming-decline",
                                "CallEndRegular",
                                "incoming.decline",
                                "Recusar chamada",
                                IncomingCallAction::Decline,
                                cx,
                            )),
                    ),
            )
    }
}
