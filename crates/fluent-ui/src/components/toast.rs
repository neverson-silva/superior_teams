//! Dismissible toast with intent, timeout, and hover pause behavior.

use gpui::prelude::*;
use gpui::{
    App, Context, ElementId, FocusHandle, KeyDownEvent, Render, SharedString, Subscription, Task,
    Window, div, px,
};
use std::time::{Duration, Instant};

use crate::{Color, ResolvedTheme, foundations::Spacing};

type DismissListener = dyn FnMut(&mut App) + 'static;
type DismissFocusListener = dyn FnMut(bool, &mut App) + 'static;
type ActionListener = dyn FnMut(&mut App) + 'static;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToastIntent {
    #[default]
    Info,
    Success,
    Warning,
    Error,
    Neutral,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToastAppearance {
    #[default]
    Tint,
    Outline,
}

/// A single toast surface. A host can stack multiple entities in a region and
/// use this component's timeout/dismiss callback for lifecycle management.
pub struct Toast {
    id: ElementId,
    title: SharedString,
    body: Option<SharedString>,
    intent: ToastIntent,
    appearance: ToastAppearance,
    timeout_ms: Option<u64>,
    remaining_ms: u64,
    dismissible: bool,
    pause_on_hover: bool,
    paused: bool,
    dismissed: bool,
    timer_generation: u64,
    timer_started_at: Option<Instant>,
    timer_task: Task<()>,
    focus_handle: Option<FocusHandle>,
    focus_in_subscription: Option<Subscription>,
    focus_out_subscription: Option<Subscription>,
    focused: bool,
    theme: ResolvedTheme,
    on_dismiss: Option<Box<DismissListener>>,
    on_dismiss_with_focus: Option<Box<DismissFocusListener>>,
    action: Option<(SharedString, Box<ActionListener>)>,
}
impl Toast {
    pub const KIND: super::ComponentKind = super::ComponentKind::Toast;
    pub fn new(
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            body: None,
            intent: ToastIntent::Info,
            appearance: ToastAppearance::Tint,
            timeout_ms: None,
            remaining_ms: 0,
            dismissible: true,
            pause_on_hover: false,
            paused: false,
            dismissed: false,
            timer_generation: 0,
            timer_started_at: None,
            timer_task: Task::ready(()),
            focus_handle: None,
            focus_in_subscription: None,
            focus_out_subscription: None,
            focused: false,
            theme,
            on_dismiss: None,
            on_dismiss_with_focus: None,
            action: None,
        }
    }
    pub fn body(mut self, body: impl Into<SharedString>) -> Self {
        self.body = Some(body.into());
        self
    }
    pub fn intent(mut self, intent: ToastIntent) -> Self {
        self.intent = intent;
        self
    }
    pub fn appearance(mut self, appearance: ToastAppearance) -> Self {
        self.appearance = appearance;
        self
    }
    pub fn timeout(mut self, milliseconds: Option<u64>) -> Self {
        self.timeout_ms = milliseconds;
        self.remaining_ms = milliseconds.unwrap_or(0);
        self
    }
    pub fn dismissible(mut self, dismissible: bool) -> Self {
        self.dismissible = dismissible;
        self
    }
    pub fn pause_on_hover(mut self, pause: bool) -> Self {
        self.pause_on_hover = pause;
        self
    }
    pub fn on_dismiss(mut self, listener: impl FnMut(&mut App) + 'static) -> Self {
        self.on_dismiss = Some(Box::new(listener));
        self
    }
    pub fn on_dismiss_with_focus(mut self, listener: impl FnMut(bool, &mut App) + 'static) -> Self {
        self.on_dismiss_with_focus = Some(Box::new(listener));
        self
    }
    pub fn action(
        mut self,
        label: impl Into<SharedString>,
        listener: impl FnMut(&mut App) + 'static,
    ) -> Self {
        self.action = Some((label.into(), Box::new(listener)));
        self
    }
    pub fn set_title(&mut self, title: impl Into<SharedString>) {
        self.title = title.into();
    }
    pub fn set_body(&mut self, body: Option<SharedString>) {
        self.body = body;
    }
    pub fn set_intent(&mut self, intent: ToastIntent) {
        self.intent = intent;
    }
    pub fn set_timeout(&mut self, timeout: Option<u64>) {
        self.timeout_ms = timeout;
        self.remaining_ms = timeout.unwrap_or(0);
        self.timer_started_at = None;
        self.timer_generation = self.timer_generation.wrapping_add(1);
        self.timer_task = Task::ready(());
    }
    pub fn dismiss_now(&mut self, cx: &mut Context<Self>) {
        self.dismiss(cx);
    }
    pub fn pause(&mut self) {
        self.pause_timer();
    }
    pub fn play(&mut self, cx: &mut Context<Self>) {
        self.resume_timer();
        self.start_timer_if_needed(cx);
    }
    pub(crate) fn contains_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus_handle
            .as_ref()
            .is_some_and(|handle| handle.contains_focused(window, cx))
    }
    pub(crate) fn focus_handle(&self) -> Option<FocusHandle> {
        self.focus_handle.clone()
    }
    pub(crate) fn ensure_focus_handle(&mut self, cx: &mut Context<Self>) -> FocusHandle {
        self.focus_handle
            .get_or_insert_with(|| cx.focus_handle())
            .clone()
    }
    /// Restores this toast from a controlled lifecycle.
    pub fn restore(&mut self) {
        self.dismissed = false;
        self.remaining_ms = self.timeout_ms.unwrap_or(0);
        self.timer_started_at = None;
        self.timer_generation = self.timer_generation.wrapping_add(1);
        self.timer_task = Task::ready(());
    }
    fn dismiss(&mut self, cx: &mut Context<Self>) {
        if self.dismissed {
            return;
        }
        self.dismissed = true;
        self.timer_generation = self.timer_generation.wrapping_add(1);
        self.timer_task = Task::ready(());
        if let Some(listener) = &mut self.on_dismiss_with_focus {
            listener(self.focused, cx);
        }
        if let Some(listener) = &mut self.on_dismiss {
            listener(cx);
        }
        cx.notify();
    }
    fn pause_timer(&mut self) {
        if self.paused || self.dismissed {
            return;
        }
        self.paused = true;
        if let Some(started) = self.timer_started_at.take() {
            self.remaining_ms = self
                .remaining_ms
                .saturating_sub(started.elapsed().as_millis() as u64);
        }
        self.timer_generation = self.timer_generation.wrapping_add(1);
        self.timer_task = Task::ready(());
    }
    fn resume_timer(&mut self) {
        self.paused = false;
    }
    fn start_timer_if_needed(&mut self, cx: &mut Context<Self>) {
        if self.dismissed
            || self.paused
            || self.timeout_ms.is_none()
            || self.remaining_ms == 0
            || self.timer_started_at.is_some()
        {
            return;
        }
        self.timer_generation = self.timer_generation.wrapping_add(1);
        let generation = self.timer_generation;
        let delay = self.remaining_ms;
        self.timer_started_at = Some(Instant::now());
        self.timer_task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(delay))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.timer_generation == generation && !this.paused && !this.dismissed {
                    this.dismissed = true;
                    this.remaining_ms = 0;
                    this.timer_started_at = None;
                    if let Some(listener) = &mut this.on_dismiss_with_focus {
                        listener(this.focused, cx);
                    }
                    if let Some(listener) = &mut this.on_dismiss {
                        listener(cx);
                    }
                    cx.notify();
                }
            });
        });
    }
    fn colors(&self) -> (Color, Color, Color, &'static str) {
        let colors = self.theme.colors;
        match self.intent {
            ToastIntent::Info => (
                Color::parse_hex("#F5F9FF").unwrap_or(colors.background2),
                colors.foreground1,
                colors.brand_background,
                "ⓘ",
            ),
            ToastIntent::Success => (
                Color::parse_hex("#F1FAF1").unwrap_or(colors.background2),
                colors.success_foreground,
                colors.success_foreground,
                "✓",
            ),
            ToastIntent::Warning => (
                Color::parse_hex("#FFF9F5").unwrap_or(colors.background2),
                colors.warning_foreground,
                colors.warning_foreground,
                "▲",
            ),
            ToastIntent::Error => (
                Color::parse_hex("#FDF3F4").unwrap_or(colors.background2),
                colors.danger_foreground,
                colors.danger_foreground,
                "●",
            ),
            ToastIntent::Neutral => (colors.background2, colors.foreground1, colors.stroke2, ""),
        }
    }
}
impl Render for Toast {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.focus_handle.is_none() {
            self.focus_handle = Some(cx.focus_handle());
        }
        if self.focus_in_subscription.is_none() {
            let focus_handle = self
                .focus_handle
                .as_ref()
                .expect("Toast focus handle is initialized")
                .clone();
            self.focus_in_subscription =
                Some(cx.on_focus_in(&focus_handle, _window, |this, _, cx| {
                    this.focused = true;
                    cx.notify();
                }));
            self.focus_out_subscription =
                Some(cx.on_focus_out(&focus_handle, _window, |this, _, _, cx| {
                    this.focused = false;
                    cx.notify();
                }));
        }
        let focus_handle = self
            .focus_handle
            .as_ref()
            .expect("Toast focus handle is initialized")
            .clone();
        self.start_timer_if_needed(cx);
        if self.dismissed {
            return div().id(self.id.clone());
        }
        let (background, foreground, accent, icon) = self.colors();
        let colors = self.theme.colors;
        let mut root = div()
            .id(self.id.clone())
            .role(gpui::Role::ListItem)
            .aria_label(self.title.clone())
            .focusable()
            .tab_stop(true)
            .track_focus(&focus_handle)
            .flex()
            .items_start()
            .gap(px(Spacing::SMALL))
            .w(px(360.0))
            .p(px(Spacing::MEDIUM))
            .rounded_md()
            .border_1()
            .border_color(if self.appearance == ToastAppearance::Outline {
                accent.to_gpui()
            } else {
                background.to_gpui()
            })
            .bg(if self.appearance == ToastAppearance::Outline {
                colors.background1.to_gpui()
            } else {
                background.to_gpui()
            })
            .text_color(foreground.to_gpui())
            .shadow(crate::foundations::Elevation::Level8.gpui_shadows(&self.theme));
        if !icon.is_empty() {
            root = root.child(
                div()
                    .size(px(20.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(accent.to_gpui())
                    .child(icon),
            );
        }
        let mut body = div().flex().flex_col().gap(px(2.0)).flex_1().child(
            div()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_size(px(14.0))
                .child(self.title.clone()),
        );
        if let Some(message) = self.body.clone() {
            body = body.child(
                div()
                    .text_size(px(13.0))
                    .text_color(colors.foreground2.to_gpui())
                    .child(message),
            );
        }
        if let Some((label, _)) = &self.action {
            let action_label = label.clone();
            body = body.child(
                div()
                    .id("toast-action")
                    .role(gpui::Role::Button)
                    .focusable()
                    .tab_stop(true)
                    .text_color(accent.to_gpui())
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(action_label)
                    .on_click(cx.listener(|this, _, _window, cx| {
                        if let Some((_, listener)) = &mut this.action {
                            listener(cx);
                        }
                    })),
            );
        }
        root = root.child(body);
        if self.dismissible {
            root = root.child(
                div()
                    .id("toast-dismiss")
                    .role(gpui::Role::Button)
                    .aria_label("Dismiss notification")
                    .focusable()
                    .tab_stop(true)
                    .child("×")
                    .on_click(cx.listener(|this, _, _window, cx| this.dismiss(cx))),
            );
        }
        root = root.on_key_down(cx.listener(|this, event: &KeyDownEvent, _window, cx| {
            if event.keystroke.key.eq_ignore_ascii_case("delete") {
                this.dismiss(cx);
                cx.stop_propagation();
            }
        }));
        if self.pause_on_hover {
            root = root.on_hover(cx.listener(|this, entered, _window, cx| {
                if *entered {
                    this.pause_timer();
                } else {
                    this.resume_timer();
                    this.start_timer_if_needed(cx);
                }
                cx.notify();
            }));
        }
        root
    }
}
