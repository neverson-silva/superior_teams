//! Guided teaching popover with accessible carousel controls and lifecycle callbacks.

use gpui::prelude::*;
use gpui::{
    Anchor, App, Bounds, Context, ElementId, FocusHandle, KeyDownEvent, Pixels, Render,
    SharedString, Window, anchored, canvas, deferred, div, point, px,
};

use super::{OverlayPlacement, PopoverAppearance};
use crate::{Color, ResolvedTheme, foundations::Spacing};

type OpenListener = dyn FnMut(bool, &mut Window, &mut App) + 'static;
type StepListener = dyn FnMut(&str, &mut Window, &mut App) + 'static;
type FinishListener = dyn FnMut(&mut Window, &mut App) + 'static;

#[derive(Clone)]
struct TeachingFocusHandles {
    trigger: FocusHandle,
    close: FocusHandle,
    previous: FocusHandle,
    next: FocusHandle,
    finish: FocusHandle,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeachingPopoverStep {
    pub value: String,
    pub title: SharedString,
    pub body: SharedString,
    pub media_label: Option<SharedString>,
}
impl TeachingPopoverStep {
    pub fn new(
        value: impl Into<String>,
        title: impl Into<SharedString>,
        body: impl Into<SharedString>,
    ) -> Self {
        Self {
            value: value.into(),
            title: title.into(),
            body: body.into(),
            media_label: None,
        }
    }
    pub fn media_label(mut self, label: impl Into<SharedString>) -> Self {
        self.media_label = Some(label.into());
        self
    }
}

/// Popover based guided tour. Use one step for a teaching bubble or several for
/// a carousel; finishing its final page also closes the surface.
pub struct TeachingPopover {
    id: ElementId,
    trigger: SharedString,
    header: Option<SharedString>,
    steps: Vec<TeachingPopoverStep>,
    current_value: Option<String>,
    controlled_value: Option<String>,
    open: Option<bool>,
    current_open: bool,
    placement: OverlayPlacement,
    appearance: PopoverAppearance,
    with_arrow: bool,
    trap_focus: bool,
    close_label: SharedString,
    previous_label: SharedString,
    next_label: SharedString,
    finish_label: SharedString,
    theme: ResolvedTheme,
    on_open_change: Option<Box<OpenListener>>,
    on_value_change: Option<Box<StepListener>>,
    on_finish: Option<Box<FinishListener>>,
    trigger_bounds: Option<Bounds<Pixels>>,
    surface_bounds: Option<Bounds<Pixels>>,
    focus_handles: Option<TeachingFocusHandles>,
    focus_index: usize,
    last_rendered_open: bool,
}
impl TeachingPopover {
    pub const KIND: super::ComponentKind = super::ComponentKind::TeachingPopover;
    pub fn new(
        id: impl Into<ElementId>,
        trigger: impl Into<SharedString>,
        steps: Vec<TeachingPopoverStep>,
        theme: ResolvedTheme,
    ) -> Self {
        let current_value = steps.first().map(|step| step.value.clone());
        Self {
            id: id.into(),
            trigger: trigger.into(),
            header: None,
            steps,
            current_value,
            controlled_value: None,
            open: None,
            current_open: false,
            placement: OverlayPlacement::Bottom,
            appearance: PopoverAppearance::Neutral,
            with_arrow: true,
            trap_focus: true,
            close_label: "Close".into(),
            previous_label: "Previous".into(),
            next_label: "Next".into(),
            finish_label: "Finish".into(),
            theme,
            on_open_change: None,
            on_value_change: None,
            on_finish: None,
            trigger_bounds: None,
            surface_bounds: None,
            focus_handles: None,
            focus_index: 0,
            last_rendered_open: false,
        }
    }
    pub fn header(mut self, label: impl Into<SharedString>) -> Self {
        self.header = Some(label.into());
        self
    }
    pub fn placement(mut self, value: OverlayPlacement) -> Self {
        self.placement = value;
        self
    }
    pub fn appearance(mut self, value: PopoverAppearance) -> Self {
        self.appearance = value;
        self
    }
    pub fn with_arrow(mut self, value: bool) -> Self {
        self.with_arrow = value;
        self
    }
    pub fn trap_focus(mut self, value: bool) -> Self {
        self.trap_focus = value;
        self
    }
    pub fn open(mut self, value: bool) -> Self {
        self.open = Some(value);
        self.current_open = value;
        self
    }
    pub fn default_open(mut self, value: bool) -> Self {
        self.current_open = value;
        self
    }
    pub fn value(mut self, value: impl Into<String>) -> Self {
        let value = value.into();
        self.current_value = Some(value.clone());
        self.controlled_value = Some(value);
        self
    }
    pub fn default_value(mut self, value: impl Into<String>) -> Self {
        self.current_value = Some(value.into());
        self
    }
    pub fn labels(
        mut self,
        previous: impl Into<SharedString>,
        next: impl Into<SharedString>,
        finish: impl Into<SharedString>,
    ) -> Self {
        self.previous_label = previous.into();
        self.next_label = next.into();
        self.finish_label = finish.into();
        self
    }
    pub fn close_label(mut self, label: impl Into<SharedString>) -> Self {
        self.close_label = label.into();
        self
    }
    pub fn on_open_change(
        mut self,
        listener: impl FnMut(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_change = Some(Box::new(listener));
        self
    }
    pub fn on_value_change(
        mut self,
        listener: impl FnMut(&str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_value_change = Some(Box::new(listener));
        self
    }
    pub fn on_finish(mut self, listener: impl FnMut(&mut Window, &mut App) + 'static) -> Self {
        self.on_finish = Some(Box::new(listener));
        self
    }
    pub fn set_open(&mut self, open: bool) {
        self.current_open = open;
    }
    pub fn set_value(&mut self, value: impl Into<String>) {
        self.current_value = Some(value.into());
    }
    fn is_open(&self) -> bool {
        self.open.unwrap_or(self.current_open)
    }
    fn resolved_placement(&self) -> OverlayPlacement {
        let (Some(trigger), Some(surface)) = (self.trigger_bounds, self.surface_bounds) else {
            return self.placement;
        };
        match self.placement {
            OverlayPlacement::Top if surface.bottom() <= trigger.top() => OverlayPlacement::Top,
            OverlayPlacement::Top => OverlayPlacement::Bottom,
            OverlayPlacement::Bottom if surface.top() >= trigger.bottom() => {
                OverlayPlacement::Bottom
            }
            OverlayPlacement::Bottom => OverlayPlacement::Top,
            OverlayPlacement::Left if surface.right() <= trigger.left() => OverlayPlacement::Left,
            OverlayPlacement::Left => OverlayPlacement::Right,
            OverlayPlacement::Right if surface.left() >= trigger.right() => OverlayPlacement::Right,
            OverlayPlacement::Right => OverlayPlacement::Left,
        }
    }
    fn active_index(&self) -> usize {
        self.current_value
            .as_ref()
            .and_then(|value| self.steps.iter().position(|step| &step.value == value))
            .unwrap_or(0)
    }
    fn change_open(&mut self, value: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.is_none() {
            self.current_open = value;
        }
        if let Some(listener) = &mut self.on_open_change {
            listener(value, window, cx);
        }
        cx.notify();
    }
    fn change_step(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(step) = self.steps.get(index) else {
            return;
        };
        let value = step.value.clone();
        if self.controlled_value.is_none() {
            self.current_value = Some(value.clone());
        }
        if let Some(listener) = &mut self.on_value_change {
            listener(&value, window, cx);
        }
        cx.notify();
    }
    fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(listener) = &mut self.on_finish {
            listener(window, cx);
        }
        self.change_open(false, window, cx);
    }
    fn go_previous(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.active_index();
        if index > 0 {
            self.change_step(index - 1, window, cx);
        }
    }
    fn go_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.active_index();
        if index + 1 < self.steps.len() {
            self.change_step(index + 1, window, cx);
        } else {
            self.finish(window, cx);
        }
    }
    fn surface_colors(&self) -> (Color, Color, Color) {
        let colors = self.theme.colors;
        match self.appearance {
            PopoverAppearance::Neutral => (colors.background1, colors.foreground1, colors.stroke2),
            PopoverAppearance::Brand => (
                colors.brand_background,
                colors.foreground_on_brand,
                colors.brand_background,
            ),
            PopoverAppearance::Inverted => (
                Color::rgb(0x242424),
                Color::rgb(0xf5f5f5),
                Color::rgb(0x242424),
            ),
        }
    }
    fn action_button(
        &self,
        id: &'static str,
        label: SharedString,
        primary: bool,
        disabled: bool,
        focus_handle: &FocusHandle,
        cx: &mut Context<Self>,
        action: fn(&mut Self, &mut Window, &mut Context<Self>),
    ) -> impl IntoElement + use<> {
        let colors = self.theme.colors;
        div()
            .id(id)
            .role(gpui::Role::Button)
            .focusable()
            .tab_stop(!disabled)
            .track_focus(focus_handle)
            .px(px(Spacing::SMALL))
            .py(px(Spacing::XS))
            .rounded_md()
            .bg(if primary {
                colors.brand_background
            } else {
                colors.background1
            }
            .to_gpui())
            .text_color(
                if primary {
                    colors.foreground_on_brand
                } else {
                    colors.foreground1
                }
                .to_gpui(),
            )
            .when(disabled, |button| button.opacity(0.55))
            .child(label)
            .when(!disabled, |button| {
                button.on_click(cx.listener(move |this, _, window, cx| action(this, window, cx)))
            })
    }

    fn focus_order(&self) -> Vec<FocusHandle> {
        if self.steps.is_empty() {
            return Vec::new();
        }
        let Some(handles) = &self.focus_handles else {
            return Vec::new();
        };
        let mut order = vec![handles.close.clone()];
        if self.active_index() > 0 {
            order.push(handles.previous.clone());
        }
        if self.active_index() + 1 == self.steps.len() {
            order.push(handles.finish.clone());
        } else {
            order.push(handles.next.clone());
        }
        order
    }
}
impl Render for TeachingPopover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.is_open();
        if self.focus_handles.is_none() {
            self.focus_handles = Some(TeachingFocusHandles {
                trigger: cx.focus_handle(),
                close: cx.focus_handle(),
                previous: cx.focus_handle(),
                next: cx.focus_handle(),
                finish: cx.focus_handle(),
            });
        }
        let focus_handles = self
            .focus_handles
            .as_ref()
            .expect("TeachingPopover focus handles are initialized")
            .clone();
        if open {
            if !self.last_rendered_open && self.trigger_bounds.is_some() {
                self.focus_index = 0;
                if let Some(first) = self.focus_order().first() {
                    window.focus(first, cx);
                }
                self.last_rendered_open = true;
            }
        } else {
            if self.last_rendered_open {
                window.focus(&focus_handles.trigger, cx);
            }
            self.last_rendered_open = false;
        }
        let colors = self.theme.colors;
        let (surface, foreground, border) = self.surface_colors();
        let active_index = self.active_index();
        let step = self.steps.get(active_index).cloned();
        let mut trigger = div()
            .id("teaching-popover-trigger")
            .role(gpui::Role::Button)
            .aria_expanded(open)
            .focusable()
            .tab_stop(true)
            .track_focus(&focus_handles.trigger)
            .px(px(Spacing::SMALL))
            .py(px(Spacing::XS))
            .rounded_md()
            .border_1()
            .border_color(colors.stroke1.to_gpui())
            .bg(colors.background1.to_gpui())
            .child(self.trigger.clone())
            .on_click(
                cx.listener(|this, _, window, cx| this.change_open(!this.is_open(), window, cx)),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.to_ascii_lowercase().as_str() {
                    "arrowleft" => this.go_previous(window, cx),
                    "arrowright" => this.go_next(window, cx),
                    _ => {}
                }
            }));
        if self.trap_focus {
            trigger = trigger.aria_description("A guided walkthrough is open. Use the previous and next controls, or Escape to close.");
        }
        let mut root = div()
            .id(self.id.clone())
            .relative()
            .flex()
            .flex_col()
            .items_start()
            .child(trigger);
        let bounds_entity = cx.entity().clone();
        root = root.child(
            canvas(
                move |bounds, _, cx| {
                    bounds_entity.update(cx, |this, cx| {
                        if this.trigger_bounds != Some(bounds) {
                            this.trigger_bounds = Some(bounds);
                            if this.is_open() {
                                cx.notify();
                            }
                        }
                    });
                },
                |_, _, _, _| (),
            )
            .absolute()
            .inset_0(),
        );
        if open
            && let Some(step) = step
            && let Some(trigger_bounds) = self.trigger_bounds
        {
            let mut panel = div()
                .id("teaching-popover-surface")
                .w(px(360.0))
                .max_w(px(420.0))
                .p(px(Spacing::MEDIUM))
                .rounded_lg()
                .border_1()
                .border_color(border.to_gpui())
                .bg(surface.to_gpui())
                .text_color(foreground.to_gpui())
                .shadow(crate::foundations::Elevation::Level8.gpui_shadows(&self.theme))
                .role(gpui::Role::Dialog)
                .aria_label(step.title.clone())
                .flex()
                .flex_col()
                .gap(px(Spacing::SMALL));
            let (target_corner, panel_anchor, offset) = match self.placement {
                OverlayPlacement::Top => (
                    Anchor::TopCenter,
                    Anchor::BottomCenter,
                    point(px(0.0), px(-Spacing::SMALL)),
                ),
                OverlayPlacement::Bottom => (
                    Anchor::BottomCenter,
                    Anchor::TopCenter,
                    point(px(0.0), px(Spacing::SMALL)),
                ),
                OverlayPlacement::Left => (
                    Anchor::LeftCenter,
                    Anchor::RightCenter,
                    point(px(-Spacing::SMALL), px(0.0)),
                ),
                OverlayPlacement::Right => (
                    Anchor::RightCenter,
                    Anchor::LeftCenter,
                    point(px(Spacing::SMALL), px(0.0)),
                ),
            };
            let surface_entity = cx.entity().clone();
            panel = panel.child(
                canvas(
                    move |bounds, _, cx| {
                        surface_entity.update(cx, |this, cx| {
                            if this.surface_bounds != Some(bounds) {
                                this.surface_bounds = Some(bounds);
                                if this.is_open() {
                                    cx.notify();
                                }
                            }
                        });
                    },
                    |_, _, _, _| (),
                )
                .absolute()
                .inset_0(),
            );
            if self.with_arrow {
                let arrow = |placement: OverlayPlacement| match placement {
                    OverlayPlacement::Top => {
                        div().absolute().left(px(Spacing::MEDIUM)).bottom(px(-8.0))
                    }
                    OverlayPlacement::Bottom => {
                        div().absolute().left(px(Spacing::MEDIUM)).top(px(-8.0))
                    }
                    OverlayPlacement::Left => {
                        div().absolute().right(px(-8.0)).top(px(Spacing::MEDIUM))
                    }
                    OverlayPlacement::Right => {
                        div().absolute().left(px(-8.0)).top(px(Spacing::MEDIUM))
                    }
                };
                panel = panel.child(
                    arrow(self.resolved_placement())
                        .text_color(surface.to_gpui())
                        .text_size(px(18.0))
                        .child("◆"),
                );
            }
            let mut header = div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(Spacing::SMALL));
            if let Some(label) = self.header.clone() {
                header = header.child(
                    div()
                        .flex_1()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(label),
                );
            } else {
                header = header.child(div().flex_1());
            }
            header = header.child(
                div()
                    .id("teaching-popover-close")
                    .role(gpui::Role::Button)
                    .aria_label(self.close_label.clone())
                    .focusable()
                    .tab_stop(true)
                    .track_focus(&focus_handles.close)
                    .px(px(Spacing::XS))
                    .child("×")
                    .on_click(
                        cx.listener(|this, _, window, cx| this.change_open(false, window, cx)),
                    ),
            );
            panel = panel.child(header);
            if let Some(media) = step.media_label.clone() {
                panel = panel.child(
                    div()
                        .h(px(112.0))
                        .rounded_md()
                        .bg(colors.background2.to_gpui())
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(colors.foreground2.to_gpui())
                        .child(media),
                );
            }
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(Spacing::XS))
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_size(px(16.0))
                            .child(step.title),
                    )
                    .child(div().text_size(px(14.0)).child(step.body)),
            );
            let count = if self.steps.is_empty() {
                "0 / 0".to_owned()
            } else {
                format!("{} / {}", active_index + 1, self.steps.len())
            };
            let mut footer = div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(Spacing::SMALL))
                .pt(px(Spacing::SMALL))
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(
                            if self.appearance == PopoverAppearance::Brand {
                                colors.foreground_on_brand
                            } else {
                                colors.foreground2
                            }
                            .to_gpui(),
                        )
                        .child(count),
                );
            footer = footer.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(Spacing::XS))
                    .child(self.action_button(
                        "teaching-popover-previous",
                        self.previous_label.clone(),
                        false,
                        active_index == 0,
                        &focus_handles.previous,
                        cx,
                        Self::go_previous,
                    ))
                    .child(if active_index + 1 == self.steps.len() {
                        self.action_button(
                            "teaching-popover-finish",
                            self.finish_label.clone(),
                            true,
                            false,
                            &focus_handles.finish,
                            cx,
                            Self::finish,
                        )
                    } else {
                        self.action_button(
                            "teaching-popover-next",
                            self.next_label.clone(),
                            true,
                            false,
                            &focus_handles.next,
                            cx,
                            Self::go_next,
                        )
                    }),
            );
            panel = panel.child(footer);
            root = root.child(
                deferred(
                    anchored()
                        .attach(trigger_bounds, target_corner)
                        .anchor(panel_anchor)
                        .offset(offset)
                        .child(panel),
                )
                .with_priority(2),
            );
        }
        root.on_mouse_down_out(cx.listener(|this, _, window, cx| {
            if this.is_open() {
                this.change_open(false, window, cx);
            }
        }))
        .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            let key = event.keystroke.key.to_ascii_lowercase();
            if key == "escape" && this.is_open() {
                this.change_open(false, window, cx);
                cx.stop_propagation();
            } else if key == "tab" && this.is_open() && this.trap_focus {
                let order = this.focus_order();
                if !order.is_empty() {
                    if event.keystroke.modifiers.shift {
                        this.focus_index = if this.focus_index == 0 {
                            order.len() - 1
                        } else {
                            this.focus_index - 1
                        };
                    } else {
                        this.focus_index = (this.focus_index + 1) % order.len();
                    }
                    window.focus(&order[this.focus_index], cx);
                    cx.stop_propagation();
                }
            }
        }))
    }
}
