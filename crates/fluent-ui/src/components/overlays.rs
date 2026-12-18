//! Positioned overlays with component-specific triggers and dismissal rules.

use gpui::prelude::*;
use gpui::{
    Anchor, Bounds, Context, ElementId, Entity, FocusHandle, Global, KeyDownEvent, Pixels, Render,
    ScrollEvent, SharedString, Subscription, Task, Window, anchored, canvas, deferred, div, point,
    px,
};
use std::time::Duration;

use crate::{Color, ResolvedTheme, foundations::Spacing};

type OpenListener = dyn FnMut(bool, &mut Window, &mut gpui::App) + 'static;
type VisibleListener = dyn FnMut(bool, &mut gpui::App) + 'static;

#[derive(Default)]
struct ActiveTooltip {
    entity: Option<Entity<Tooltip>>,
}

impl Global for ActiveTooltip {}

#[derive(Clone)]
struct DialogFocusHandles {
    surface: FocusHandle,
    trigger: FocusHandle,
    close: FocusHandle,
    secondary: FocusHandle,
    primary: FocusHandle,
}

#[derive(Clone)]
struct DrawerFocusHandles {
    panel: FocusHandle,
    trigger: FocusHandle,
    close: FocusHandle,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OverlayPlacement {
    Top,
    #[default]
    Bottom,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PopoverAppearance {
    #[default]
    Neutral,
    Brand,
    Inverted,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PopoverSize {
    Small,
    #[default]
    Medium,
    Large,
}

/// Click or hover anchored popover. Its surface stays within the GPUI view
/// hierarchy, so it follows the trigger without an external portal service.
pub struct Popover {
    id: ElementId,
    trigger: SharedString,
    content: SharedString,
    trigger_content: Option<Box<dyn Fn() -> gpui::AnyElement>>,
    content_view: Option<Box<dyn Fn() -> gpui::AnyElement>>,
    placement: OverlayPlacement,
    appearance: PopoverAppearance,
    size: PopoverSize,
    open: Option<bool>,
    current_open: bool,
    default_open: bool,
    open_on_hover: bool,
    disabled: bool,
    with_arrow: bool,
    bare_trigger: bool,
    trigger_aria_label: Option<SharedString>,
    surface_role: gpui::Role,
    surface_aria_label: Option<SharedString>,
    trap_focus: bool,
    close_on_scroll: bool,
    trigger_bounds: Option<Bounds<Pixels>>,
    surface_bounds: Option<Bounds<Pixels>>,
    trigger_focus: Option<FocusHandle>,
    surface_focus: Option<FocusHandle>,
    trigger_focus_in_subscription: Option<Subscription>,
    trigger_focus_out_subscription: Option<Subscription>,
    surface_focus_in_subscription: Option<Subscription>,
    surface_focus_out_subscription: Option<Subscription>,
    focus_was_inside: bool,
    last_rendered_open: bool,
    theme: ResolvedTheme,
    on_open_change: Option<Box<OpenListener>>,
}

impl Popover {
    pub const KIND: super::ComponentKind = super::ComponentKind::Popover;

    pub fn new(
        id: impl Into<ElementId>,
        trigger: impl Into<SharedString>,
        content: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            trigger: trigger.into(),
            content: content.into(),
            trigger_content: None,
            content_view: None,
            placement: OverlayPlacement::Bottom,
            appearance: PopoverAppearance::Neutral,
            size: PopoverSize::Medium,
            open: None,
            current_open: false,
            default_open: false,
            open_on_hover: false,
            disabled: false,
            with_arrow: false,
            bare_trigger: false,
            trigger_aria_label: None,
            surface_role: gpui::Role::Group,
            surface_aria_label: None,
            trap_focus: false,
            close_on_scroll: false,
            trigger_bounds: None,
            surface_bounds: None,
            trigger_focus: None,
            surface_focus: None,
            trigger_focus_in_subscription: None,
            trigger_focus_out_subscription: None,
            surface_focus_in_subscription: None,
            surface_focus_out_subscription: None,
            focus_was_inside: false,
            last_rendered_open: false,
            theme,
            on_open_change: None,
        }
    }

    pub fn trigger_view(mut self, render: impl Fn() -> gpui::AnyElement + 'static) -> Self {
        self.trigger_content = Some(Box::new(render));
        self
    }

    pub fn content_view(mut self, render: impl Fn() -> gpui::AnyElement + 'static) -> Self {
        self.content_view = Some(Box::new(render));
        self
    }

    pub fn placement(mut self, placement: OverlayPlacement) -> Self {
        self.placement = placement;
        self
    }

    pub fn appearance(mut self, appearance: PopoverAppearance) -> Self {
        self.appearance = appearance;
        self
    }

    pub fn size(mut self, size: PopoverSize) -> Self {
        self.size = size;
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self.current_open = open;
        self
    }

    pub fn default_open(mut self, open: bool) -> Self {
        self.default_open = open;
        self.current_open = open;
        self
    }

    pub fn open_on_hover(mut self, open_on_hover: bool) -> Self {
        self.open_on_hover = open_on_hover;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn with_arrow(mut self, with_arrow: bool) -> Self {
        self.with_arrow = with_arrow;
        self
    }

    /// Let a custom trigger view provide its own visual treatment while the
    /// Popover keeps button semantics, focus tracking and activation.
    pub fn bare_trigger(mut self, bare: bool) -> Self {
        self.bare_trigger = bare;
        self
    }

    pub fn trigger_aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.trigger_aria_label = Some(label.into());
        self
    }

    pub fn surface_role(mut self, role: gpui::Role) -> Self {
        self.surface_role = role;
        self
    }

    pub fn surface_aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.surface_aria_label = Some(label.into());
        self
    }

    /// Close on focus leaving the trigger and surface, matching Fluent's
    /// `trapFocus` outside-dismissal contract.
    pub fn trap_focus(mut self, enabled: bool) -> Self {
        self.trap_focus = enabled;
        self
    }

    /// Close when a scroll begins outside the trigger and surface.
    pub fn close_on_scroll(mut self, enabled: bool) -> Self {
        self.close_on_scroll = enabled;
        self
    }

    pub fn on_open_change(
        mut self,
        listener: impl FnMut(bool, &mut Window, &mut gpui::App) + 'static,
    ) -> Self {
        self.on_open_change = Some(Box::new(listener));
        self
    }

    fn is_open(&self) -> bool {
        self.open.unwrap_or(self.current_open)
    }

    fn change_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        if open == self.is_open() {
            return;
        }
        if self.open.is_none() {
            self.current_open = open;
        }
        if let Some(listener) = &mut self.on_open_change {
            listener(open, window, cx);
        }
        cx.notify();
    }

    fn close_if_focus_left(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.trap_focus || !self.is_open() {
            return;
        }
        let focus_is_inside = self
            .trigger_focus
            .as_ref()
            .is_some_and(|handle| handle.contains_focused(window, cx))
            || self
                .surface_focus
                .as_ref()
                .is_some_and(|handle| handle.contains_focused(window, cx));
        if focus_is_inside {
            self.focus_was_inside = true;
        } else if self.focus_was_inside {
            self.focus_was_inside = false;
            self.change_open(false, window, cx);
        }
    }

    fn close_if_scrolled_outside(
        &mut self,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.close_on_scroll || !self.is_open() {
            return;
        }
        let scrolled_inside = self
            .trigger_bounds
            .as_ref()
            .is_some_and(|bounds| bounds.contains(&event.position))
            || self
                .surface_bounds
                .as_ref()
                .is_some_and(|bounds| bounds.contains(&event.position));
        if !scrolled_inside {
            self.change_open(false, window, cx);
        }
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
}

impl Render for Popover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.is_open();
        let trigger_focus = self
            .trigger_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let surface_focus = self
            .surface_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        if self.trap_focus && self.trigger_focus_in_subscription.is_none() {
            self.trigger_focus_in_subscription = Some(cx.on_focus_in(
                &trigger_focus,
                window,
                |this, _window, _cx| this.focus_was_inside = true,
            ));
            self.trigger_focus_out_subscription = Some(cx.on_focus_out(
                &trigger_focus,
                window,
                |this, _event, window, cx| this.close_if_focus_left(window, cx),
            ));
            self.surface_focus_in_subscription = Some(cx.on_focus_in(
                &surface_focus,
                window,
                |this, _window, _cx| this.focus_was_inside = true,
            ));
            self.surface_focus_out_subscription = Some(cx.on_focus_out(
                &surface_focus,
                window,
                |this, _event, window, cx| this.close_if_focus_left(window, cx),
            ));
        }
        if open {
            if !self.last_rendered_open && self.trigger_bounds.is_some() {
                window.focus(&surface_focus, cx);
                self.last_rendered_open = true;
            }
        } else {
            self.last_rendered_open = false;
        }
        let (background, foreground, border) = self.surface_colors();
        let (padding, min_width) = match self.size {
            PopoverSize::Small => (Spacing::SMALL, 120.0),
            PopoverSize::Medium => (Spacing::MEDIUM, 180.0),
            PopoverSize::Large => (Spacing::LARGE, 240.0),
        };
        let mut root = div()
            .id(self.id.clone())
            .relative()
            .flex()
            .flex_col()
            .items_start();
        if self.close_on_scroll {
            root = root.on_scroll(cx.listener(|this, event, window, cx| {
                this.close_if_scrolled_outside(event, window, cx)
            }));
        }
        let mut trigger = div()
            .id("popover-trigger")
            .relative()
            .role(gpui::Role::Button)
            .aria_expanded(open)
            .focusable()
            .tab_stop(!self.disabled)
            .track_focus(&trigger_focus);
        if self.bare_trigger {
            trigger = trigger.flex().items_center().justify_center();
        } else {
            trigger = trigger
                .px(px(Spacing::SMALL))
                .py(px(Spacing::XS))
                .rounded_md()
                .border_1()
                .border_color(self.theme.colors.stroke1.to_gpui())
                .bg(self.theme.colors.background1.to_gpui());
        }
        if let Some(label) = &self.trigger_aria_label {
            trigger = trigger.aria_label(label.clone());
        }
        if let Some(render_trigger) = &self.trigger_content {
            trigger = trigger.child(render_trigger());
        } else {
            trigger = trigger.child(self.trigger.clone());
        }
        trigger = trigger
            .on_click(cx.listener(|this, _, window, cx| {
                if !this.disabled {
                    this.change_open(!this.is_open(), window, cx)
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.to_ascii_lowercase().as_str() {
                    "escape" if this.is_open() => {
                        cx.stop_propagation();
                        this.change_open(false, window, cx);
                        if let Some(trigger_focus) = &this.trigger_focus {
                            window.focus(trigger_focus, cx);
                        }
                    }
                    "enter" | "space" if !this.disabled => {
                        cx.stop_propagation();
                        this.change_open(!this.is_open(), window, cx);
                    }
                    _ => {}
                }
            }));
        if self.open_on_hover {
            trigger = trigger.on_hover(cx.listener(|this, hovered, window, cx| {
                if !this.disabled {
                    this.change_open(*hovered, window, cx)
                }
            }));
        }
        let trigger_entity = cx.entity().clone();
        trigger = trigger.child(
            canvas(
                move |bounds, _, cx| {
                    trigger_entity.update(cx, |this, cx| {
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
        root = root.child(trigger);
        if open && let Some(target) = self.trigger_bounds {
            let mut panel = div()
                .id("popover-surface")
                .min_w(px(min_width))
                .max_w(px(360.0))
                .p(px(padding))
                .rounded_md()
                .border_1()
                .border_color(border.to_gpui())
                .bg(background.to_gpui())
                .text_color(foreground.to_gpui())
                .shadow(crate::foundations::Elevation::Level8.gpui_shadows(&self.theme))
                .role(self.surface_role)
                .focusable()
                .tab_stop(false)
                .track_focus(&surface_focus);
            if let Some(label) = &self.surface_aria_label {
                panel = panel.aria_label(label.clone());
            }
            if let Some(render_content) = &self.content_view {
                panel = panel.child(render_content());
            } else {
                panel = panel.child(self.content.clone());
            }
            let surface_entity = cx.entity().clone();
            panel = panel.child(
                canvas(
                    move |bounds, _, cx| {
                        surface_entity.update(cx, |this, cx| {
                            if this.surface_bounds != Some(bounds) {
                                this.surface_bounds = Some(bounds);
                                cx.notify();
                            }
                        });
                    },
                    |_, _, _, _| (),
                )
                .absolute()
                .inset_0(),
            );
            if self.with_arrow {
                panel = match self.resolved_placement() {
                    OverlayPlacement::Top => panel.child(
                        div()
                            .absolute()
                            .left(px(padding))
                            .bottom(px(-8.0))
                            .text_color(background.to_gpui())
                            .child("◆"),
                    ),
                    OverlayPlacement::Bottom => panel.child(
                        div()
                            .absolute()
                            .left(px(padding))
                            .top(px(-8.0))
                            .text_color(background.to_gpui())
                            .child("◆"),
                    ),
                    OverlayPlacement::Left => panel.child(
                        div()
                            .absolute()
                            .right(px(-8.0))
                            .top(px(padding))
                            .text_color(background.to_gpui())
                            .child("◆"),
                    ),
                    OverlayPlacement::Right => panel.child(
                        div()
                            .absolute()
                            .left(px(-8.0))
                            .top(px(padding))
                            .text_color(background.to_gpui())
                            .child("◆"),
                    ),
                };
            }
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
            root = root.child(
                deferred(
                    anchored()
                        .attach(target, target_corner)
                        .anchor(panel_anchor)
                        .offset(offset)
                        .child(panel),
                )
                .with_priority(1),
            );
            root = root
                .on_mouse_down_out(
                    cx.listener(|this, _, window, cx| this.change_open(false, window, cx)),
                )
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key.eq_ignore_ascii_case("escape") {
                        cx.stop_propagation();
                        this.change_open(false, window, cx);
                        if let Some(trigger_focus) = &this.trigger_focus {
                            window.focus(trigger_focus, cx);
                        }
                    }
                }));
        }
        root
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TooltipRelationship {
    Label,
    #[default]
    Description,
    Inaccessible,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TooltipAppearance {
    #[default]
    Normal,
    Inverted,
}

/// Hover/focus tooltip with label, description, or intentionally inaccessible
/// trigger relationship.
pub struct Tooltip {
    id: ElementId,
    trigger: SharedString,
    content: SharedString,
    content_view: Option<Box<dyn Fn() -> gpui::AnyElement>>,
    relationship: TooltipRelationship,
    appearance: TooltipAppearance,
    placement: OverlayPlacement,
    with_arrow: bool,
    visible: Option<bool>,
    current_visible: bool,
    show_delay_ms: u64,
    hide_delay_ms: u64,
    transition_generation: u64,
    pending_transition: Task<()>,
    focus_handle: Option<FocusHandle>,
    focus_subscription: Option<Subscription>,
    blur_subscription: Option<Subscription>,
    trigger_bounds: Option<Bounds<Pixels>>,
    content_bounds: Option<Bounds<Pixels>>,
    theme: ResolvedTheme,
    on_visible_change: Option<Box<VisibleListener>>,
}

impl Tooltip {
    pub const KIND: super::ComponentKind = super::ComponentKind::Tooltip;

    pub fn new(
        id: impl Into<ElementId>,
        trigger: impl Into<SharedString>,
        content: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            trigger: trigger.into(),
            content: content.into(),
            content_view: None,
            relationship: TooltipRelationship::Description,
            appearance: TooltipAppearance::Normal,
            placement: OverlayPlacement::Top,
            with_arrow: false,
            visible: None,
            current_visible: false,
            show_delay_ms: 250,
            hide_delay_ms: 250,
            transition_generation: 0,
            pending_transition: Task::ready(()),
            focus_handle: None,
            focus_subscription: None,
            blur_subscription: None,
            trigger_bounds: None,
            content_bounds: None,
            theme,
            on_visible_change: None,
        }
    }

    pub fn content_view(mut self, render: impl Fn() -> gpui::AnyElement + 'static) -> Self {
        self.content_view = Some(Box::new(render));
        self
    }

    pub fn relationship(mut self, relationship: TooltipRelationship) -> Self {
        self.relationship = relationship;
        self
    }

    pub fn appearance(mut self, appearance: TooltipAppearance) -> Self {
        self.appearance = appearance;
        self
    }

    pub fn placement(mut self, placement: OverlayPlacement) -> Self {
        self.placement = placement;
        self
    }

    pub fn with_arrow(mut self, with_arrow: bool) -> Self {
        self.with_arrow = with_arrow;
        self
    }

    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = Some(visible);
        self.current_visible = visible;
        self
    }

    pub fn show_delay(mut self, milliseconds: u64) -> Self {
        self.show_delay_ms = milliseconds;
        self
    }

    pub fn hide_delay(mut self, milliseconds: u64) -> Self {
        self.hide_delay_ms = milliseconds;
        self
    }

    pub fn on_visible_change(
        mut self,
        listener: impl FnMut(bool, &mut gpui::App) + 'static,
    ) -> Self {
        self.on_visible_change = Some(Box::new(listener));
        self
    }

    fn is_visible(&self) -> bool {
        self.visible.unwrap_or(self.current_visible)
    }

    fn resolved_placement(&self) -> OverlayPlacement {
        let (Some(trigger), Some(content)) = (self.trigger_bounds, self.content_bounds) else {
            return self.placement;
        };
        match self.placement {
            OverlayPlacement::Top if content.bottom() <= trigger.top() => OverlayPlacement::Top,
            OverlayPlacement::Top => OverlayPlacement::Bottom,
            OverlayPlacement::Bottom if content.top() >= trigger.bottom() => {
                OverlayPlacement::Bottom
            }
            OverlayPlacement::Bottom => OverlayPlacement::Top,
            OverlayPlacement::Left if content.right() <= trigger.left() => OverlayPlacement::Left,
            OverlayPlacement::Left => OverlayPlacement::Right,
            OverlayPlacement::Right if content.left() >= trigger.right() => OverlayPlacement::Right,
            OverlayPlacement::Right => OverlayPlacement::Left,
        }
    }

    fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        let opening_over_visible_tooltip = visible
            && cx
                .try_global::<ActiveTooltip>()
                .and_then(|state| state.entity.as_ref())
                .is_some_and(|entity| entity.entity_id() != cx.entity_id());
        let delay = if opening_over_visible_tooltip {
            0
        } else if visible {
            self.show_delay_ms
        } else {
            self.hide_delay_ms
        };
        self.set_visible_after(visible, delay, cx);
    }

    fn set_visible_after(&mut self, visible: bool, delay_ms: u64, cx: &mut Context<Self>) {
        if visible == self.is_visible() {
            self.transition_generation = self.transition_generation.wrapping_add(1);
            self.pending_transition = Task::ready(());
            return;
        }
        self.transition_generation = self.transition_generation.wrapping_add(1);
        let generation = self.transition_generation;
        let tooltip_entity = cx.entity();
        self.pending_transition = cx.spawn(async move |this, cx| {
            if delay_ms > 0 {
                cx.background_executor()
                    .timer(Duration::from_millis(delay_ms))
                    .await;
            }
            let entity = tooltip_entity.clone();
            let _ = this.update(cx, |this, cx| {
                if this.transition_generation == generation {
                    let was_visible = this.is_visible();
                    if this.visible.is_none() {
                        this.current_visible = visible;
                    }
                    if was_visible != visible {
                        if this.is_visible() {
                            activate_tooltip(&entity, cx);
                        } else {
                            deactivate_tooltip(&entity, cx);
                        }
                        if let Some(listener) = &mut this.on_visible_change {
                            listener(visible, cx);
                        }
                    }
                    cx.notify();
                }
            });
        });
    }

    fn hide_for_another_tooltip(&mut self, cx: &mut Context<Self>) {
        let was_visible = self.is_visible();
        let entity = cx.entity();
        self.transition_generation = self.transition_generation.wrapping_add(1);
        self.pending_transition = Task::ready(());
        if self.visible.is_none() {
            self.current_visible = false;
        }
        if was_visible {
            deactivate_tooltip(&entity, cx);
            if let Some(listener) = &mut self.on_visible_change {
                listener(false, cx);
            }
            cx.notify();
        }
    }
}

fn activate_tooltip(entity: &Entity<Tooltip>, cx: &mut Context<Tooltip>) {
    let current_id = entity.entity_id();
    let previous = cx
        .try_global::<ActiveTooltip>()
        .and_then(|state| state.entity.clone());
    if previous
        .as_ref()
        .is_some_and(|active| active.entity_id() == current_id)
    {
        return;
    }
    if let Some(previous) = previous {
        let _ = previous.update(cx, |previous, cx| previous.hide_for_another_tooltip(cx));
    }
    cx.update_default_global::<ActiveTooltip, _>(|state, _| {
        state.entity = Some(entity.clone());
    });
}

fn deactivate_tooltip(entity: &Entity<Tooltip>, cx: &mut Context<Tooltip>) {
    let current_id = entity.entity_id();
    cx.update_default_global::<ActiveTooltip, _>(|state, _| {
        if state
            .entity
            .as_ref()
            .is_some_and(|active| active.entity_id() == current_id)
        {
            state.entity = None;
        }
    });
}

impl Render for Tooltip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.focus_handle.is_none() {
            let focus_handle = cx.focus_handle();
            let focus_subscription = cx.on_focus_in(&focus_handle, window, |this, _window, cx| {
                this.set_visible(true, cx);
            });
            let blur_subscription = cx.on_blur(&focus_handle, window, |this, _window, cx| {
                this.set_visible_after(false, 0, cx);
            });
            self.focus_handle = Some(focus_handle);
            self.focus_subscription = Some(focus_subscription);
            self.blur_subscription = Some(blur_subscription);
        }
        let focus_handle = self
            .focus_handle
            .as_ref()
            .expect("Tooltip focus handle is initialized")
            .clone();
        let visible = self.is_visible();
        if visible {
            let entity = cx.entity();
            activate_tooltip(&entity, cx);
        }
        let colors = self.theme.colors;
        let (background, foreground) = match self.appearance {
            TooltipAppearance::Normal => (colors.background1, colors.foreground1),
            TooltipAppearance::Inverted => (Color::rgb(0x242424), Color::rgb(0xf5f5f5)),
        };
        let mut trigger = div()
            .id(self.id.clone())
            .relative()
            .role(gpui::Role::Button)
            .focusable()
            .tab_stop(true)
            .track_focus(&focus_handle)
            .child(self.trigger.clone())
            .on_hover(cx.listener(|this, hovered, _window, cx| this.set_visible(*hovered, cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _window, cx| {
                if event.keystroke.key.eq_ignore_ascii_case("escape") {
                    this.set_visible_after(false, 0, cx);
                    cx.stop_propagation();
                }
            }));
        let bounds_entity = cx.entity().clone();
        trigger = trigger.child(
            canvas(
                move |bounds, _, cx| {
                    bounds_entity.update(cx, |this, cx| {
                        if this.trigger_bounds != Some(bounds) {
                            this.trigger_bounds = Some(bounds);
                            if this.is_visible() {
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
        if self.relationship == TooltipRelationship::Label {
            if !self.content.is_empty() {
                trigger = trigger.aria_label(self.content.clone());
            }
        } else if self.relationship == TooltipRelationship::Description {
            if !self.content.is_empty() {
                trigger = trigger.aria_description(self.content.clone());
            }
        }
        if visible && let Some(target) = self.trigger_bounds {
            let mut bubble = div()
                .id("tooltip-content")
                .min_w(px(40.0))
                .max_w(px(280.0))
                .px(px(Spacing::SMALL))
                .py(px(Spacing::XS))
                .rounded_md()
                .bg(background.to_gpui())
                .text_color(foreground.to_gpui())
                .text_size(px(12.0))
                .shadow(crate::foundations::Elevation::Level8.gpui_shadows(&self.theme))
                .role(gpui::Role::Tooltip);
            if let Some(render_content) = &self.content_view {
                bubble = bubble.child(render_content());
            } else {
                bubble = bubble.child(self.content.clone());
            }
            let content_bounds_entity = cx.entity().clone();
            bubble = bubble.child(
                canvas(
                    move |bounds, _, cx| {
                        content_bounds_entity.update(cx, |this, cx| {
                            if this.content_bounds != Some(bounds) {
                                this.content_bounds = Some(bounds);
                                if this.is_visible() {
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
            bubble = bubble
                .on_hover(cx.listener(|this, hovered, _window, cx| this.set_visible(*hovered, cx)));
            if self.with_arrow {
                bubble = match self.resolved_placement() {
                    OverlayPlacement::Top => bubble.child(
                        div()
                            .absolute()
                            .left(px(Spacing::SMALL))
                            .bottom(px(-8.0))
                            .text_color(background.to_gpui())
                            .child("◆"),
                    ),
                    OverlayPlacement::Bottom => bubble.child(
                        div()
                            .absolute()
                            .left(px(Spacing::SMALL))
                            .top(px(-8.0))
                            .text_color(background.to_gpui())
                            .child("◆"),
                    ),
                    OverlayPlacement::Left => bubble.child(
                        div()
                            .absolute()
                            .right(px(-8.0))
                            .top(px(Spacing::SMALL))
                            .text_color(background.to_gpui())
                            .child("◆"),
                    ),
                    OverlayPlacement::Right => bubble.child(
                        div()
                            .absolute()
                            .left(px(-8.0))
                            .top(px(Spacing::SMALL))
                            .text_color(background.to_gpui())
                            .child("◆"),
                    ),
                };
            }
            let (target_corner, bubble_anchor, offset) = match self.placement {
                OverlayPlacement::Top => (
                    Anchor::TopCenter,
                    Anchor::BottomCenter,
                    point(px(0.0), px(-Spacing::XS)),
                ),
                OverlayPlacement::Bottom => (
                    Anchor::BottomCenter,
                    Anchor::TopCenter,
                    point(px(0.0), px(Spacing::XS)),
                ),
                OverlayPlacement::Left => (
                    Anchor::LeftCenter,
                    Anchor::RightCenter,
                    point(px(-Spacing::XS), px(0.0)),
                ),
                OverlayPlacement::Right => (
                    Anchor::RightCenter,
                    Anchor::LeftCenter,
                    point(px(Spacing::XS), px(0.0)),
                ),
            };
            trigger = trigger.child(
                deferred(
                    anchored()
                        .attach(target, target_corner)
                        .anchor(bubble_anchor)
                        .offset(offset)
                        .child(bubble),
                )
                .with_priority(2),
            );
        }
        trigger
    }
}

/// Label with an InfoButton-style disclosure popover.
pub struct InfoLabel {
    id: ElementId,
    label: SharedString,
    info: SharedString,
    info_content: Option<Box<dyn Fn() -> gpui::AnyElement>>,
    required: bool,
    disabled: bool,
    size: super::ButtonSize,
    open: bool,
    trigger_bounds: Option<Bounds<Pixels>>,
    trigger_focus_handle: Option<FocusHandle>,
    info_focus_handle: Option<FocusHandle>,
    trigger_blur_subscription: Option<Subscription>,
    info_blur_subscription: Option<Subscription>,
    last_rendered_open: bool,
    theme: ResolvedTheme,
}

impl InfoLabel {
    pub const KIND: super::ComponentKind = super::ComponentKind::InfoLabel;

    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        info: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            info: info.into(),
            info_content: None,
            required: false,
            disabled: false,
            size: super::ButtonSize::Medium,
            open: false,
            trigger_bounds: None,
            trigger_focus_handle: None,
            info_focus_handle: None,
            trigger_blur_subscription: None,
            info_blur_subscription: None,
            last_rendered_open: false,
            theme,
        }
    }

    pub fn required(mut self, required: bool) -> Self {
        self.required = required;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn size(mut self, size: super::ButtonSize) -> Self {
        self.size = size;
        self
    }

    pub fn info_view(mut self, render: impl Fn() -> gpui::AnyElement + 'static) -> Self {
        self.info = SharedString::default();
        self.info_content = Some(Box::new(render));
        self
    }

    fn close_if_focus_left(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus_is_inside = self
            .trigger_focus_handle
            .as_ref()
            .is_some_and(|handle| handle.contains_focused(window, cx))
            || self
                .info_focus_handle
                .as_ref()
                .is_some_and(|handle| handle.contains_focused(window, cx));
        if self.open && !focus_is_inside {
            self.open = false;
            cx.notify();
        }
    }
}

impl Render for InfoLabel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let trigger_focus_handle = self
            .trigger_focus_handle
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let info_focus_handle = self
            .info_focus_handle
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        if self.trigger_blur_subscription.is_none() {
            self.trigger_blur_subscription = Some(cx.on_blur(
                &trigger_focus_handle,
                window,
                |this, window, cx| this.close_if_focus_left(window, cx),
            ));
        }
        if self.info_blur_subscription.is_none() {
            self.info_blur_subscription =
                Some(cx.on_blur(&info_focus_handle, window, |this, window, cx| {
                    this.close_if_focus_left(window, cx)
                }));
        }
        if self.open {
            if !self.last_rendered_open && self.trigger_bounds.is_some() {
                window.focus(&info_focus_handle, cx);
                self.last_rendered_open = true;
            }
        } else {
            self.last_rendered_open = false;
        }
        let colors = self.theme.colors;
        let has_info = !self.info.is_empty() || self.info_content.is_some();
        let (font, icon_size, popover_min_width) = match self.size {
            super::ButtonSize::Small => (12.0, 12.0, 120.0),
            super::ButtonSize::Medium => (14.0, 16.0, 120.0),
            super::ButtonSize::Large => (16.0, 20.0, 180.0),
        };
        let mut label = div()
            .id("info-label-text")
            .role(gpui::Role::Label)
            .text_size(px(font))
            .text_color(if self.disabled {
                colors.foreground_disabled.to_gpui()
            } else {
                colors.foreground1.to_gpui()
            })
            .child(self.label.clone());
        if self.required {
            label = label.child(
                div()
                    .ml(px(Spacing::XXS))
                    .text_color(colors.danger_foreground.to_gpui())
                    .child("*"),
            );
        }
        let mut root = div()
            .id(self.id.clone())
            .relative()
            .flex()
            .items_center()
            .gap(px(Spacing::XS))
            .child(label);
        let icon_padding = if self.size == super::ButtonSize::Large {
            Spacing::XXS
        } else {
            Spacing::XS
        };
        let selected_background = colors.background1_selected.to_gpui();
        let hover_background = colors.background1_hover.to_gpui();
        let pressed_background = colors.background1_pressed.to_gpui();
        let trigger = div()
            .id("info-label-trigger")
            .relative()
            .role(gpui::Role::Button)
            .aria_label(format!("More information about {}", self.label))
            .aria_expanded(self.open)
            .px(px(icon_padding))
            .py(px(icon_padding))
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .when(self.open, |element| element.bg(selected_background))
            .text_color(colors.foreground2.to_gpui())
            .focusable()
            .tab_stop(true)
            .track_focus(&trigger_focus_handle)
            .focus_visible(move |style| {
                style.border_2().border_color(colors.focus_stroke.to_gpui())
            })
            .child(
                div()
                    .size(px(icon_size))
                    .rounded_full()
                    .border_1()
                    .border_color(colors.foreground2.to_gpui())
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(icon_size * 0.7))
                    .child("i"),
            )
            .hover(move |style| {
                style
                    .bg(hover_background)
                    .text_color(colors.brand_foreground.to_gpui())
            })
            .active(move |style| style.bg(pressed_background))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _window, cx| {
                this.open = !this.open;
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.to_ascii_lowercase().as_str() {
                    "escape" if this.open => {
                        this.open = false;
                        window.focus(
                            this.trigger_focus_handle
                                .as_ref()
                                .expect("InfoLabel trigger focus handle is initialized"),
                            cx,
                        );
                        cx.stop_propagation();
                    }
                    _ => return,
                }
                cx.notify();
            }));
        let bounds_entity = cx.entity().clone();
        let trigger = match self.size {
            super::ButtonSize::Small | super::ButtonSize::Medium => {
                trigger.mt(px(-Spacing::XXS)).mb(px(-Spacing::XXS))
            }
            super::ButtonSize::Large => trigger.mt(px(-1.0)).mb(px(-1.0)),
        };
        let trigger = trigger.child(
            canvas(
                move |bounds, _, cx| {
                    bounds_entity.update(cx, |this, cx| {
                        if this.trigger_bounds != Some(bounds) {
                            this.trigger_bounds = Some(bounds);
                            if this.open {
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
        if has_info {
            root = root.child(trigger);
        }
        if has_info
            && self.open
            && let Some(target) = self.trigger_bounds
        {
            let mut panel = div()
                .id("info-label-popover")
                .relative()
                .min_w(px(popover_min_width))
                .max_w(px(264.0))
                .p(px(if self.size == super::ButtonSize::Large {
                    Spacing::MEDIUM
                } else {
                    Spacing::SMALL
                }))
                .rounded_md()
                .border_1()
                .border_color(colors.stroke2.to_gpui())
                .bg(colors.background1.to_gpui())
                .text_color(colors.foreground1.to_gpui())
                .shadow(crate::foundations::Elevation::Level8.gpui_shadows(&self.theme))
                .role(gpui::Role::Note)
                .focusable()
                .tab_stop(false)
                .track_focus(&info_focus_handle)
                .text_size(px(match self.size {
                    super::ButtonSize::Small | super::ButtonSize::Medium => 12.0,
                    super::ButtonSize::Large => 14.0,
                }));
            if !self.info.is_empty() {
                panel = panel.aria_label(self.info.clone());
            }
            if let Some(render_info) = &self.info_content {
                panel = panel.child(render_info());
            } else {
                panel = panel.child(self.info.clone());
            }
            if !self.info.is_empty() {
                panel = panel.aria_label(self.info.clone());
            }
            panel = panel.child(
                div()
                    .absolute()
                    .left(px(Spacing::MEDIUM))
                    .bottom(px(-8.0))
                    .text_color(colors.background1.to_gpui())
                    .child("◆"),
            );
            root = root.child(
                deferred(
                    anchored()
                        .attach(target, Anchor::TopLeft)
                        .anchor(Anchor::BottomLeft)
                        .offset(point(px(0.0), px(-Spacing::SMALL)))
                        .child(panel),
                )
                .with_priority(1),
            );
        }
        root.on_mouse_down_out(cx.listener(|this, _, _window, cx| {
            if this.open {
                this.open = false;
                cx.notify();
            }
        }))
        .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            if this.open && event.keystroke.key.eq_ignore_ascii_case("escape") {
                this.open = false;
                if let Some(trigger_focus_handle) = &this.trigger_focus_handle {
                    window.focus(trigger_focus_handle, cx);
                }
                cx.stop_propagation();
                cx.notify();
            }
        }))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DialogModalType {
    #[default]
    Modal,
    NonModal,
    Alert,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogOpenReason {
    Trigger,
    Escape,
    Backdrop,
    CloseButton,
}

type DialogListener = dyn FnMut(bool, DialogOpenReason, &mut Window, &mut gpui::App) + 'static;
type DialogActionListener = dyn FnMut(&mut Window, &mut gpui::App) + 'static;

/// Modal, non-modal, or alert dialog with trigger, surface, and action slots.
pub struct Dialog {
    id: ElementId,
    trigger: SharedString,
    title: SharedString,
    content: SharedString,
    primary_action: Option<SharedString>,
    secondary_action: Option<SharedString>,
    modal_type: DialogModalType,
    open: Option<bool>,
    current_open: bool,
    theme: ResolvedTheme,
    on_open_change: Option<Box<DialogListener>>,
    on_primary_action: Option<Box<DialogActionListener>>,
    on_secondary_action: Option<Box<DialogActionListener>>,
    focus_handles: Option<DialogFocusHandles>,
    last_rendered_open: bool,
    focus_index: usize,
}

impl Dialog {
    pub const KIND: super::ComponentKind = super::ComponentKind::Dialog;

    pub fn new(
        id: impl Into<ElementId>,
        trigger: impl Into<SharedString>,
        title: impl Into<SharedString>,
        content: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            trigger: trigger.into(),
            title: title.into(),
            content: content.into(),
            primary_action: None,
            secondary_action: None,
            modal_type: DialogModalType::Modal,
            open: None,
            current_open: false,
            theme,
            on_open_change: None,
            on_primary_action: None,
            on_secondary_action: None,
            focus_handles: None,
            last_rendered_open: false,
            focus_index: 0,
        }
    }

    pub fn modal_type(mut self, modal_type: DialogModalType) -> Self {
        self.modal_type = modal_type;
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self.current_open = open;
        self
    }

    pub fn default_open(mut self, open: bool) -> Self {
        self.current_open = open;
        self
    }

    pub fn primary_action(mut self, label: impl Into<SharedString>) -> Self {
        self.primary_action = Some(label.into());
        self
    }

    pub fn secondary_action(mut self, label: impl Into<SharedString>) -> Self {
        self.secondary_action = Some(label.into());
        self
    }

    pub fn on_open_change(
        mut self,
        listener: impl FnMut(bool, DialogOpenReason, &mut Window, &mut gpui::App) + 'static,
    ) -> Self {
        self.on_open_change = Some(Box::new(listener));
        self
    }

    pub fn on_primary_action(
        mut self,
        listener: impl FnMut(&mut Window, &mut gpui::App) + 'static,
    ) -> Self {
        self.on_primary_action = Some(Box::new(listener));
        self
    }

    pub fn on_secondary_action(
        mut self,
        listener: impl FnMut(&mut Window, &mut gpui::App) + 'static,
    ) -> Self {
        self.on_secondary_action = Some(Box::new(listener));
        self
    }

    fn is_open(&self) -> bool {
        self.open.unwrap_or(self.current_open)
    }

    fn request_open(
        &mut self,
        open: bool,
        reason: DialogOpenReason,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.modal_type == DialogModalType::Alert
            && !open
            && reason != DialogOpenReason::CloseButton
        {
            return;
        }
        if self.open.is_none() {
            self.current_open = open;
        }
        if let Some(listener) = &mut self.on_open_change {
            listener(open, reason, window, cx);
        }
        cx.notify();
    }

    fn focus_order(&self) -> Vec<FocusHandle> {
        let Some(handles) = &self.focus_handles else {
            return Vec::new();
        };
        let mut order = Vec::new();
        if self.modal_type != DialogModalType::Alert {
            order.push(handles.close.clone());
        }
        if self.secondary_action.is_some() {
            order.push(handles.secondary.clone());
        }
        if self.primary_action.is_some() {
            order.push(handles.primary.clone());
        }
        if order.is_empty() {
            order.push(handles.surface.clone());
        }
        order
    }
}

impl Render for Dialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_open = self.is_open();
        if self.focus_handles.is_none() {
            self.focus_handles = Some(DialogFocusHandles {
                surface: cx.focus_handle(),
                trigger: cx.focus_handle(),
                close: cx.focus_handle(),
                secondary: cx.focus_handle(),
                primary: cx.focus_handle(),
            });
        }
        let focus_handles = self
            .focus_handles
            .as_ref()
            .expect("Dialog focus handles are initialized")
            .clone();
        if is_open != self.last_rendered_open {
            if is_open {
                self.focus_index = 0;
                if let Some(first) = self.focus_order().first() {
                    window.focus(first, cx);
                }
            } else {
                window.focus(&focus_handles.trigger, cx);
            }
            self.last_rendered_open = is_open;
        }
        let colors = self.theme.colors;
        let trigger = div()
            .id("dialog-trigger")
            .role(gpui::Role::Button)
            .track_focus(&focus_handles.trigger)
            .focusable()
            .tab_stop(true)
            .px(px(Spacing::MEDIUM))
            .py(px(Spacing::SMALL))
            .rounded_md()
            .border_1()
            .border_color(colors.stroke1.to_gpui())
            .bg(colors.background1.to_gpui())
            .text_color(colors.foreground1.to_gpui())
            .child(self.trigger.clone())
            .on_click(cx.listener(|this, _, window, cx| {
                this.request_open(true, DialogOpenReason::Trigger, window, cx)
            }));
        let root = div().id(self.id.clone()).relative().child(trigger);
        if !is_open {
            return root;
        }
        let title = self.title.clone();
        let content = self.content.clone();
        let mut surface = div()
            .id("dialog-surface")
            .relative()
            .w(px(440.0))
            .max_w(px(640.0))
            .p(px(Spacing::XL))
            .rounded_lg()
            .border_1()
            .border_color(colors.stroke2.to_gpui())
            .bg(colors.background1.to_gpui())
            .text_color(colors.foreground1.to_gpui())
            .shadow(crate::foundations::Elevation::Level16.gpui_shadows(&self.theme))
            .role(if self.modal_type == DialogModalType::Alert {
                gpui::Role::AlertDialog
            } else {
                gpui::Role::Dialog
            })
            .focusable()
            .tab_stop(false)
            .track_focus(&focus_handles.surface)
            .aria_label(title.clone());
        let heading = div()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_size(px(20.0))
            .child(title);
        surface = surface.child(heading).child(
            div()
                .mt(px(Spacing::MEDIUM))
                .text_size(px(14.0))
                .text_color(colors.foreground2.to_gpui())
                .child(content),
        );
        if self.modal_type != DialogModalType::Alert {
            surface = surface.child(
                div()
                    .id("dialog-close")
                    .absolute()
                    .right(px(Spacing::MEDIUM))
                    .top(px(Spacing::MEDIUM))
                    .role(gpui::Role::Button)
                    .aria_label("Close dialog")
                    .focusable()
                    .tab_stop(true)
                    .track_focus(&focus_handles.close)
                    .child("×")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.request_open(false, DialogOpenReason::CloseButton, window, cx)
                    })),
            );
        }
        let mut actions = div()
            .mt(px(Spacing::LARGE))
            .flex()
            .justify_end()
            .gap(px(Spacing::SMALL));
        if let Some(label) = self.secondary_action.clone() {
            actions = actions.child(
                div()
                    .id("dialog-secondary-action")
                    .role(gpui::Role::Button)
                    .focusable()
                    .tab_stop(true)
                    .track_focus(&focus_handles.secondary)
                    .px(px(Spacing::MEDIUM))
                    .py(px(Spacing::SMALL))
                    .rounded_md()
                    .bg(colors.background2.to_gpui())
                    .child(label)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(listener) = &mut this.on_secondary_action {
                            listener(window, cx);
                        }
                    })),
            );
        }
        if let Some(label) = self.primary_action.clone() {
            actions = actions.child(
                div()
                    .id("dialog-primary-action")
                    .role(gpui::Role::Button)
                    .focusable()
                    .tab_stop(true)
                    .track_focus(&focus_handles.primary)
                    .px(px(Spacing::MEDIUM))
                    .py(px(Spacing::SMALL))
                    .rounded_md()
                    .bg(colors.brand_background.to_gpui())
                    .text_color(colors.foreground_on_brand.to_gpui())
                    .child(label)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(listener) = &mut this.on_primary_action {
                            listener(window, cx);
                        }
                        this.request_open(false, DialogOpenReason::CloseButton, window, cx);
                    })),
            );
        }
        surface = surface
            .child(actions)
            .on_click(|_, _, cx| cx.stop_propagation());
        let mut layer = if self.modal_type == DialogModalType::NonModal {
            div()
                .id("dialog-layer")
                .absolute()
                .top_0()
                .left_0()
                .p(px(Spacing::XL))
                .child(surface)
        } else {
            div()
                .id("dialog-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .bottom_0()
                .flex()
                .items_center()
                .justify_center()
                .p(px(Spacing::XL))
                .bg(Color::rgba(0x00000066).to_gpui())
                .child(surface)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.request_open(false, DialogOpenReason::Backdrop, window, cx)
                }))
        };
        layer = layer.on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key.eq_ignore_ascii_case("escape") {
                this.request_open(false, DialogOpenReason::Escape, window, cx);
            } else if event.keystroke.key.eq_ignore_ascii_case("tab")
                && this.modal_type != DialogModalType::NonModal
            {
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
        }));
        root.child(layer)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DrawerPosition {
    Left,
    #[default]
    Right,
    Bottom,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DrawerSize {
    Small,
    #[default]
    Medium,
    Large,
    Full,
}

/// Edge-aligned drawer with modal backdrop, dismiss button, and Escape rule.
pub struct Drawer {
    id: ElementId,
    trigger: SharedString,
    title: SharedString,
    content: SharedString,
    position: DrawerPosition,
    size: DrawerSize,
    modal: bool,
    close_on_backdrop: bool,
    open: Option<bool>,
    current_open: bool,
    theme: ResolvedTheme,
    on_open_change: Option<Box<OpenListener>>,
    focus_handles: Option<DrawerFocusHandles>,
    last_rendered_open: bool,
}

impl Drawer {
    pub const KIND: super::ComponentKind = super::ComponentKind::Drawer;

    pub fn new(
        id: impl Into<ElementId>,
        trigger: impl Into<SharedString>,
        title: impl Into<SharedString>,
        content: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            trigger: trigger.into(),
            title: title.into(),
            content: content.into(),
            position: DrawerPosition::Right,
            size: DrawerSize::Medium,
            modal: true,
            close_on_backdrop: true,
            open: None,
            current_open: false,
            theme,
            on_open_change: None,
            focus_handles: None,
            last_rendered_open: false,
        }
    }

    pub fn position(mut self, position: DrawerPosition) -> Self {
        self.position = position;
        self
    }

    pub fn size(mut self, size: DrawerSize) -> Self {
        self.size = size;
        self
    }

    pub fn modal(mut self, modal: bool) -> Self {
        self.modal = modal;
        self
    }

    pub fn close_on_backdrop(mut self, close_on_backdrop: bool) -> Self {
        self.close_on_backdrop = close_on_backdrop;
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self.current_open = open;
        self
    }

    pub fn default_open(mut self, open: bool) -> Self {
        self.current_open = open;
        self
    }

    pub fn on_open_change(
        mut self,
        listener: impl FnMut(bool, &mut Window, &mut gpui::App) + 'static,
    ) -> Self {
        self.on_open_change = Some(Box::new(listener));
        self
    }

    fn is_open(&self) -> bool {
        self.open.unwrap_or(self.current_open)
    }

    fn set_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.is_none() {
            self.current_open = open;
        }
        if let Some(listener) = &mut self.on_open_change {
            listener(open, window, cx);
        }
        cx.notify();
    }
}

impl Render for Drawer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.focus_handles.is_none() {
            self.focus_handles = Some(DrawerFocusHandles {
                panel: cx.focus_handle(),
                trigger: cx.focus_handle(),
                close: cx.focus_handle(),
            });
        }
        let focus_handles = self
            .focus_handles
            .as_ref()
            .expect("Drawer focus handles are initialized")
            .clone();
        let is_open = self.is_open();
        if is_open != self.last_rendered_open {
            if is_open && self.modal {
                window.focus(&focus_handles.close, cx);
            } else if !is_open {
                window.focus(&focus_handles.trigger, cx);
            }
            self.last_rendered_open = is_open;
        }
        let colors = self.theme.colors;
        let mut root = div().id(self.id.clone()).relative().child(
            div()
                .id("drawer-trigger")
                .role(gpui::Role::Button)
                .track_focus(&focus_handles.trigger)
                .focusable()
                .tab_stop(true)
                .px(px(Spacing::MEDIUM))
                .py(px(Spacing::SMALL))
                .rounded_md()
                .border_1()
                .border_color(colors.stroke1.to_gpui())
                .child(self.trigger.clone())
                .on_click(cx.listener(|this, _, window, cx| this.set_open(true, window, cx))),
        );
        if is_open {
            let width = match self.size {
                DrawerSize::Small => 280.0,
                DrawerSize::Medium => 380.0,
                DrawerSize::Large => 520.0,
                DrawerSize::Full => 720.0,
            };
            let mut panel = div()
                .id("drawer-surface")
                .absolute()
                .p(px(Spacing::LARGE))
                .bg(colors.background1.to_gpui())
                .text_color(colors.foreground1.to_gpui())
                .shadow(crate::foundations::Elevation::Level16.gpui_shadows(&self.theme))
                .role(gpui::Role::Dialog)
                .focusable()
                .tab_stop(false)
                .track_focus(&focus_handles.panel)
                .aria_label(self.title.clone());
            panel = match self.position {
                DrawerPosition::Left => panel.left_0().top_0().bottom_0().w(px(width)),
                DrawerPosition::Right => panel.right_0().top_0().bottom_0().w(px(width)),
                DrawerPosition::Bottom => {
                    panel.bottom_0().left_0().right_0().h(px(width.min(720.0)))
                }
            };
            panel = panel
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_size(px(20.0))
                        .child(self.title.clone())
                        .child(
                            div()
                                .id("drawer-close")
                                .role(gpui::Role::Button)
                                .aria_label("Close drawer")
                                .focusable()
                                .tab_stop(true)
                                .track_focus(&focus_handles.close)
                                .child("×")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.set_open(false, window, cx)
                                })),
                        ),
                )
                .child(div().mt(px(Spacing::LARGE)).child(self.content.clone()));
            let mut backdrop = div()
                .id("drawer-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .bottom_0()
                .child(panel);
            if self.modal {
                backdrop = backdrop.bg(Color::rgba(0x00000055).to_gpui());
            }
            if self.close_on_backdrop {
                backdrop = backdrop.on_mouse_down_out(
                    cx.listener(|this, _, window, cx| this.set_open(false, window, cx)),
                );
            }
            backdrop =
                backdrop.on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key.eq_ignore_ascii_case("escape") {
                        this.set_open(false, window, cx);
                    } else if event.keystroke.key.eq_ignore_ascii_case("tab") && this.modal {
                        let focus = this
                            .focus_handles
                            .as_ref()
                            .map(|handles| handles.close.clone());
                        if let Some(focus) = focus {
                            window.focus(&focus, cx);
                            cx.stop_propagation();
                        }
                    }
                }));
            root = root.child(backdrop);
        }
        root
    }
}
