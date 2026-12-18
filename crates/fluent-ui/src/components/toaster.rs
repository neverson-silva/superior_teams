//! Imperative toast host with priority queue, update/dismiss, limits, and positioning.

use gpui::prelude::*;
use gpui::{
    App, Context, Entity, FocusHandle, KeyDownEvent, Render, SharedString, Subscription, Window,
    div, px,
};

use super::{Toast, ToastIntent};
use crate::{ResolvedTheme, foundations::Spacing};

pub type ToastId = String;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ToastPosition {
    TopStart,
    TopEnd,
    TopCenter,
    Top,
    BottomStart,
    #[default]
    BottomEnd,
    BottomCenter,
    Bottom,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastStatus {
    Queued,
    Visible,
    Dismissed,
}
#[derive(Clone, Debug, Default)]
pub struct ToastUpdate {
    pub title: Option<SharedString>,
    pub body: Option<Option<SharedString>>,
    pub intent: Option<ToastIntent>,
    pub timeout_ms: Option<Option<u64>>,
    pub priority: Option<i32>,
}

type StatusListener = dyn FnMut(&str, ToastStatus, &mut App) + 'static;
struct ToastEntry {
    id: ToastId,
    entity: Entity<Toast>,
    priority: i32,
    order: u64,
    visible: bool,
}

/// Toast host. It can be placed at one of Fluent's supported viewport regions;
/// put this view at the application root for the position to align to that root.
pub struct Toaster {
    id: SharedString,
    theme: ResolvedTheme,
    position: ToastPosition,
    horizontal_offset: f32,
    vertical_offset: f32,
    limit: Option<usize>,
    timeout_ms: Option<u64>,
    pause_on_hover: bool,
    default_intent: ToastIntent,
    next_id: u64,
    next_order: u64,
    entries: Vec<ToastEntry>,
    on_status_change: Option<Box<StatusListener>>,
    pending_focus_restore: Option<FocusHandle>,
    focus_handle: Option<FocusHandle>,
    focus_in_subscription: Option<Subscription>,
    focus_out_subscription: Option<Subscription>,
}
impl Toaster {
    pub const KIND: super::ComponentKind = super::ComponentKind::Toast;
    pub fn new(id: impl Into<SharedString>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
            position: ToastPosition::BottomEnd,
            horizontal_offset: 24.0,
            vertical_offset: 24.0,
            limit: None,
            timeout_ms: Some(3000),
            pause_on_hover: false,
            default_intent: ToastIntent::Info,
            next_id: 1,
            next_order: 0,
            entries: Vec::new(),
            on_status_change: None,
            pending_focus_restore: None,
            focus_handle: None,
            focus_in_subscription: None,
            focus_out_subscription: None,
        }
    }
    pub fn position(mut self, position: ToastPosition) -> Self {
        self.position = position;
        self
    }
    pub fn offset(mut self, horizontal: f32, vertical: f32) -> Self {
        self.horizontal_offset = horizontal.max(0.0);
        self.vertical_offset = vertical.max(0.0);
        self
    }
    pub fn limit(mut self, limit: Option<usize>) -> Self {
        self.limit = limit.map(|value| value.max(1));
        self
    }
    pub fn timeout(mut self, milliseconds: Option<u64>) -> Self {
        self.timeout_ms = milliseconds;
        self
    }
    pub fn pause_on_hover(mut self, value: bool) -> Self {
        self.pause_on_hover = value;
        self
    }
    pub fn default_intent(mut self, intent: ToastIntent) -> Self {
        self.default_intent = intent;
        self
    }
    pub fn on_status_change(
        mut self,
        listener: impl FnMut(&str, ToastStatus, &mut App) + 'static,
    ) -> Self {
        self.on_status_change = Some(Box::new(listener));
        self
    }
    pub fn visible_count(&self) -> usize {
        self.entries.iter().filter(|entry| entry.visible).count()
    }
    pub fn toast_ids(&self) -> Vec<&str> {
        self.entries.iter().map(|entry| entry.id.as_str()).collect()
    }
    pub fn is_visible(&self, id: &str) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.id == id && entry.visible)
    }

    /// Adds a toast; when `limit` is reached it remains queued by priority and insertion order.
    pub fn dispatch(
        &mut self,
        title: impl Into<SharedString>,
        body: Option<SharedString>,
        intent: Option<ToastIntent>,
        priority: i32,
        cx: &mut Context<Self>,
    ) -> ToastId {
        let id = format!("{}-{}", self.id, self.next_id);
        self.next_id = self.next_id.wrapping_add(1);
        self.next_order = self.next_order.wrapping_add(1);
        let visible = self.limit.is_none_or(|limit| self.visible_count() < limit);
        let host = cx.entity();
        let dismiss_id = id.clone();
        let theme = self.theme;
        let mut toast = Toast::new(id.clone(), title, theme)
            .intent(intent.unwrap_or(self.default_intent))
            .timeout(self.timeout_ms)
            .pause_on_hover(self.pause_on_hover)
            .on_dismiss_with_focus(move |was_focused, app| {
                let _ = host.update(app, |this, cx| this.remove(&dismiss_id, was_focused, cx));
            });
        if let Some(body) = body {
            toast = toast.body(body);
        }
        let entity = cx.new(|toast_cx| {
            let mut toast = toast;
            toast.ensure_focus_handle(toast_cx);
            toast
        });
        self.entries.push(ToastEntry {
            id: id.clone(),
            entity,
            priority,
            order: self.next_order,
            visible,
        });
        self.notify_status(
            &id,
            if visible {
                ToastStatus::Visible
            } else {
                ToastStatus::Queued
            },
            cx,
        );
        cx.notify();
        id
    }
    /// Replaces the user-facing fields and timeout of an existing toast.
    pub fn update_toast(&mut self, id: &str, update: ToastUpdate, cx: &mut Context<Self>) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) else {
            return false;
        };
        if let Some(priority) = update.priority {
            entry.priority = priority;
        }
        entry.entity.update(cx, |toast, cx| {
            if let Some(title) = update.title {
                toast.set_title(title);
            }
            if let Some(body) = update.body {
                toast.set_body(body);
            }
            if let Some(intent) = update.intent {
                toast.set_intent(intent);
            }
            if let Some(timeout) = update.timeout_ms {
                toast.set_timeout(timeout);
            }
            cx.notify();
        });
        cx.notify();
        true
    }
    pub fn dismiss_toast(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let Some(entry) = self.entries.iter().find(|entry| entry.id == id) else {
            return false;
        };
        let entity = entry.entity.clone();
        if entry.visible {
            entity.update(cx, |toast, cx| toast.dismiss_now(cx));
        } else {
            self.remove(id, false, cx);
        }
        true
    }
    pub fn dismiss_all(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<ToastId> = self.entries.iter().map(|entry| entry.id.clone()).collect();
        self.entries.clear();
        self.pending_focus_restore = None;
        for id in ids {
            self.notify_status(&id, ToastStatus::Dismissed, cx);
        }
        cx.notify();
    }
    pub fn pause_toast(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(entry) = self.entries.iter().find(|entry| entry.id == id) {
            let entity = entry.entity.clone();
            entity.update(cx, |toast, _| toast.pause());
        }
    }
    pub fn play_toast(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(entry) = self.entries.iter().find(|entry| entry.id == id) {
            let entity = entry.entity.clone();
            entity.update(cx, |toast, cx| toast.play(cx));
        }
    }
    fn pause_all_toasts(&mut self, cx: &mut Context<Self>) {
        for entity in self.entries.iter().map(|entry| entry.entity.clone()) {
            entity.update(cx, |toast, _| toast.pause());
        }
    }
    fn play_all_toasts(&mut self, cx: &mut Context<Self>) {
        for entity in self.entries.iter().map(|entry| entry.entity.clone()) {
            entity.update(cx, |toast, cx| toast.play(cx));
        }
    }
    fn notify_status(&mut self, id: &str, status: ToastStatus, cx: &mut Context<Self>) {
        if let Some(listener) = &mut self.on_status_change {
            listener(id, status, cx);
        }
    }
    fn remove(&mut self, id: &str, was_focused: bool, cx: &mut Context<Self>) {
        let Some(index) = self.entries.iter().position(|entry| entry.id == id) else {
            return;
        };
        self.entries.remove(index);
        self.notify_status(id, ToastStatus::Dismissed, cx);
        if let Some(limit) = self.limit {
            let visible_count = self.visible_count();
            if visible_count < limit {
                if let Some((next_index, _)) = self
                    .entries
                    .iter()
                    .enumerate()
                    .filter(|(_, entry)| !entry.visible)
                    .max_by(|(_, a), (_, b)| {
                        a.priority
                            .cmp(&b.priority)
                            .then_with(|| b.order.cmp(&a.order))
                    })
                {
                    let next = &mut self.entries[next_index];
                    next.visible = true;
                    let next_id = next.id.clone();
                    self.notify_status(&next_id, ToastStatus::Visible, cx);
                }
            }
        }
        if was_focused {
            self.pending_focus_restore = self
                .entries
                .iter()
                .filter(|entry| entry.visible)
                .max_by_key(|entry| entry.order)
                .and_then(|entry| entry.entity.read(cx).focus_handle());
        }
        cx.notify();
    }
}
impl Render for Toaster {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.focus_handle.is_none() {
            let focus_handle = cx.focus_handle();
            let focus_in_subscription = cx.on_focus_in(&focus_handle, window, |this, _, cx| {
                this.pause_all_toasts(cx);
            });
            let focus_out_subscription =
                cx.on_focus_out(&focus_handle, window, |this, _, _, cx| {
                    this.play_all_toasts(cx)
                });
            self.focus_handle = Some(focus_handle);
            self.focus_in_subscription = Some(focus_in_subscription);
            self.focus_out_subscription = Some(focus_out_subscription);
        }
        let focus_handle = self
            .focus_handle
            .as_ref()
            .expect("Toaster focus handle is initialized")
            .clone();
        if let Some(focus_restore) = self.pending_focus_restore.take() {
            window.focus(&focus_restore, cx);
        }
        let mut root = div()
            .id(self.id.clone())
            .role(gpui::Role::List)
            .aria_label("Notifications")
            .track_focus(&focus_handle)
            .absolute()
            .flex()
            .flex_col()
            .gap(px(Spacing::SMALL))
            .w_full()
            .p(px(Spacing::SMALL));
        root = match self.position {
            ToastPosition::TopStart => root
                .top(px(self.vertical_offset))
                .left(px(self.horizontal_offset))
                .items_start(),
            ToastPosition::TopEnd => root
                .top(px(self.vertical_offset))
                .right(px(self.horizontal_offset))
                .items_end(),
            ToastPosition::TopCenter | ToastPosition::Top => root
                .top(px(self.vertical_offset))
                .left_0()
                .right_0()
                .items_center(),
            ToastPosition::BottomStart => root
                .bottom(px(self.vertical_offset))
                .left(px(self.horizontal_offset))
                .items_start(),
            ToastPosition::BottomEnd => root
                .bottom(px(self.vertical_offset))
                .right(px(self.horizontal_offset))
                .items_end(),
            ToastPosition::BottomCenter | ToastPosition::Bottom => root
                .bottom(px(self.vertical_offset))
                .left_0()
                .right_0()
                .items_center(),
        };
        let mut visible: Vec<(i32, u64, Entity<Toast>)> = self
            .entries
            .iter()
            .filter(|entry| entry.visible)
            .map(|entry| (entry.priority, entry.order, entry.entity.clone()))
            .collect();
        visible.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        root = root.children(
            visible
                .into_iter()
                .map(|(_, _, entity)| entity.into_any_element()),
        );
        root.on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            match event.keystroke.key.to_ascii_lowercase().as_str() {
                "escape" => {
                    this.dismiss_all(cx);
                    cx.stop_propagation();
                }
                "arrowdown" | "arrowup" => {
                    let mut visible: Vec<(i32, u64, Entity<Toast>)> = this
                        .entries
                        .iter()
                        .filter(|entry| entry.visible)
                        .map(|entry| (entry.priority, entry.order, entry.entity.clone()))
                        .collect();
                    visible.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
                    let Some(current) = visible
                        .iter()
                        .position(|(_, _, entity)| entity.read(cx).contains_focus(window, cx))
                    else {
                        return;
                    };
                    let next = if event.keystroke.key.eq_ignore_ascii_case("arrowdown") {
                        (current + 1) % visible.len()
                    } else if current == 0 {
                        visible.len() - 1
                    } else {
                        current - 1
                    };
                    if let Some(handle) = visible[next].2.read(cx).focus_handle() {
                        window.focus(&handle, cx);
                        cx.stop_propagation();
                    }
                }
                _ => {}
            }
        }))
    }
}
