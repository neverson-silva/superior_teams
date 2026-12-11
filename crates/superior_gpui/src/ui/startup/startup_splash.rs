use std::time::Duration;
use std::{path::PathBuf, rc::Rc};

use gpui::{
    Animation, AnimationExt, Context, CursorStyle, MouseButton, MouseDownEvent, MouseUpEvent,
    Render, Window, div, img, linear_color_stop, linear_gradient, prelude::*, px, rgb, rgba,
};

use crate::ui::{
    i18n::{Locale, tr},
    theme::Theme,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupIntent {
    Finished,
}

pub struct StartupSplashView {
    pub theme: Theme,
    pub locale: Locale,
    pub active: bool,
    pub startup_ready: bool,
    pub startup_stage: usize,
    closing: bool,
    dragging_window: bool,
    pub last_intent: Option<StartupIntent>,
    intent_handler: Option<Rc<dyn Fn(StartupIntent)>>,
    timer_generation: u64,
    close_generation: u64,
}

impl StartupSplashView {
    pub fn new(theme: Theme, locale: Locale) -> Self {
        Self {
            theme,
            locale,
            active: false,
            startup_ready: false,
            startup_stage: 0,
            closing: false,
            dragging_window: false,
            last_intent: None,
            intent_handler: None,
            timer_generation: 0,
            close_generation: 0,
        }
    }

    pub fn with_intent_handler(mut self, handler: impl Fn(StartupIntent) + 'static) -> Self {
        self.intent_handler = Some(Rc::new(handler));
        self
    }

    pub fn set_intent_handler(&mut self, handler: impl Fn(StartupIntent) + 'static) {
        self.intent_handler = Some(Rc::new(handler));
    }

    pub fn set_state(
        &mut self,
        active: bool,
        startup_ready: bool,
        startup_stage: usize,
        closing: bool,
        cx: &mut Context<Self>,
    ) {
        let readiness_changed = active != self.active || startup_ready != self.startup_ready;
        if closing && !self.closing {
            self.close_generation = self.close_generation.wrapping_add(1);
        }
        self.active = active;
        self.startup_ready = startup_ready;
        self.startup_stage = startup_stage.min(3);
        self.closing = closing;
        if !active {
            self.dragging_window = false;
        }
        if readiness_changed {
            self.timer_generation = self.timer_generation.wrapping_add(1);
            if active && startup_ready {
                let generation = self.timer_generation;
                let task = cx.spawn(
                    async move |view: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                        // Qt polls every 80 ms and finishes once the 650 ms
                        // ready interval has elapsed, so the first eligible
                        // tick arrives at 720 ms.
                        cx.background_executor()
                            .timer(Duration::from_millis(720))
                            .await;
                        let _ = view.update(cx, |view, cx| {
                            if view.active
                                && view.startup_ready
                                && view.timer_generation == generation
                            {
                                view.emit_intent(StartupIntent::Finished);
                                cx.notify();
                            }
                        });
                    },
                );
                task.detach();
            }
        }
        cx.notify();
    }

    pub fn take_intent(&mut self) -> Option<StartupIntent> {
        self.last_intent.take()
    }

    fn emit_intent(&mut self, intent: StartupIntent) {
        self.last_intent = Some(intent);
        if let (Some(handler), Some(intent)) = (&self.intent_handler, self.last_intent) {
            handler(intent);
        }
    }

    fn begin_window_move(
        &mut self,
        _: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dragging_window = true;
        window.start_window_move();
        cx.notify();
    }

    fn end_window_move(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.dragging_window = false;
        cx.notify();
    }

    fn status(&self, index: usize) -> gpui::SharedString {
        let (key, fallback) = match index {
            0 => ("startup.statuses.restoring-session", "Restaurando sessão"),
            1 => (
                "startup.statuses.connecting-microsoft",
                "Conectando à Microsoft",
            ),
            2 => (
                "startup.statuses.syncing-catalog",
                "Sincronizando equipes e conversas",
            ),
            _ => (
                "startup.statuses.opening-saved-chats",
                "Abrindo chats salvos",
            ),
        };
        tr(self.locale, key, fallback)
    }
}

impl Render for StartupSplashView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let canvas = theme.color_rgb("startupCanvas");
        let canvas2 = theme.color("startupCanvas2");
        let ink = theme.color_rgb("startupInk");
        let muted = theme.color_rgb("startupMuted");
        let brand = theme.color_rgb("startupBrand");
        let brand_soft = theme.color("startupBrandSoft");
        let track = theme.color_rgb("startupTrack");
        let footnote = theme.color_rgb("startupFootnote");
        let status = self.status(self.startup_stage);
        let dragging_window = self.dragging_window;
        let viewport = window.viewport_size();
        let viewport_width = viewport.width / px(1.);
        let viewport_height = viewport.height / px(1.);
        let glow_opacity = if theme.is_dark { 0.075 } else { 0.055 };
        let logo_path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/microsoft-teams-startup.png");
        let content = div()
            .size_full()
            .relative()
            .font(crate::ui::theme::application_ui_font())
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .rounded(px(18.))
            .bg(linear_gradient(
                180.0,
                linear_color_stop(rgb(canvas), 0.0),
                linear_color_stop(canvas2, 1.0),
            ))
            .child(
                div()
                    .absolute()
                    .left(px((viewport_width - 280.0) / 2.0))
                    .top(px((viewport_height - 280.0) / 2.0 - 30.0))
                    .size(px(280.))
                    .rounded_full()
                    .bg(rgb(brand))
                    .opacity(glow_opacity)
                    .with_animation(
                        "startup-splash-glow",
                        Animation::new(Duration::from_millis(3000)).repeat(),
                        move |element, delta| {
                            let pulse = (1.0 - (std::f32::consts::PI * 2.0 * delta).cos()) / 2.0;
                            let size = 280.0 * (1.0 + 0.08 * pulse);
                            element
                                .left(px((viewport_width - size) / 2.0))
                                .top(px((viewport_height - size) / 2.0 - 30.0))
                                .size(px(size))
                        },
                    ),
            )
            .child(
                div()
                    .w(px(380.))
                    .h(px(390.))
                    .max_w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(0.))
                    .rounded(px(18.))
                    .relative()
                    .child(
                        div()
                            .size(px(76.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .mb(px(14.))
                            .child(img(logo_path).size(px(76.)).with_animation(
                                "startup-splash-logo-scale",
                                Animation::new(Duration::from_millis(680)),
                                |element, delta| {
                                    let eased = 1.0 - (1.0 - delta).powi(3);
                                    element.size(px(76.0 * (0.965 + 0.035 * eased)))
                                },
                            )),
                    )
                    .child(
                        div()
                            .mb(px(8.))
                            .text_size(px(29.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(ink))
                            .child("SuperiorTeams"),
                    )
                    .child(
                        div()
                            .mb(px(34.))
                            .text_size(px(12.))
                            .text_color(rgb(muted))
                            .child(tr(
                                self.locale,
                                "startup.tagline",
                                "Seu trabalho em equipe, em um só lugar",
                            )),
                    )
                    .child(
                        div()
                            .w(px(276.))
                            .h(px(38.))
                            .relative()
                            .mb(px(16.))
                            .child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .top_0()
                                    .h(px(5.))
                                    .right_0()
                                    .overflow_hidden()
                                    .rounded_full()
                                    .bg(rgb(track))
                                    .child(
                                        div()
                                            .absolute()
                                            .top_0()
                                            .w(px(94.))
                                            .h(px(5.))
                                            .rounded_full()
                                            .bg(linear_gradient(
                                                90.0,
                                                linear_color_stop(brand_soft, 0.0),
                                                linear_color_stop(rgb(brand), 1.0),
                                            ))
                                            .with_animation(
                                                "startup-splash-progress",
                                                Animation::new(Duration::from_millis(1700))
                                                    .repeat()
                                                    .with_easing(|delta| {
                                                        if delta < 0.5 {
                                                            4.0 * delta.powi(3)
                                                        } else {
                                                            1.0 - (-2.0 * delta + 2.0).powi(3) / 2.0
                                                        }
                                                    }),
                                                |element, delta| {
                                                    element.left(px(-94.0 + 370.0 * delta))
                                                },
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .right_0()
                                    .top(px(14.))
                                    .text_center()
                                    .text_size(px(11.))
                                    .text_color(rgb(muted))
                                    .child(status),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .child(div().size(px(6.)).rounded_full().bg(rgb(brand)))
                            .child(div().text_size(px(10.)).text_color(rgb(footnote)).child(tr(
                                self.locale,
                                "startup.provider",
                                "Microsoft Teams",
                            ))),
                    ),
            )
            .when(self.active, |this| {
                this.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(px(44.))
                        .bottom_0()
                        .bg(rgba(0x00000000))
                        .cursor(if dragging_window {
                            CursorStyle::ClosedHand
                        } else {
                            CursorStyle::OpenHand
                        })
                        .on_mouse_down(MouseButton::Left, cx.listener(Self::begin_window_move))
                        .on_mouse_up(MouseButton::Left, cx.listener(Self::end_window_move))
                        .on_mouse_up_out(MouseButton::Left, cx.listener(Self::end_window_move)),
                )
            });
        if self.closing {
            content
                .with_animation(
                    ("startup-splash-exit", self.close_generation),
                    Animation::new(Duration::from_millis(190)),
                    |element, delta| element.opacity(1.0 - delta),
                )
                .into_any_element()
        } else {
            content.into_any_element()
        }
    }
}
