//! Concrete subcomponents used by Fluent compound controls.

use gpui::prelude::*;
use gpui::{
    App, Bounds, ClickEvent, ElementId, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, SharedString, Window, canvas, div, linear_gradient, px, svg,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::color_picker::{ColorPickerShape, HsvColor};
use super::display::{
    SkeletonAnimation, SkeletonAppearance, SkeletonItemWidth, SkeletonShape, skeleton_item_view,
};
use super::identity::AvatarGroupLayout;
use super::overlays::{OverlayPlacement, Popover, PopoverSize};
use crate::{Color, ResolvedTheme, foundations::Spacing};

type ClickListener = dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static;
type ToggleListener = dyn Fn(bool, &mut Window, &mut App) + 'static;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AccordionHeaderSize {
    Small,
    #[default]
    Medium,
    Large,
    ExtraLarge,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AccordionExpandIconPosition {
    Start,
    #[default]
    End,
}

/// Button and heading anatomy for one Accordion item.
pub struct AccordionHeader {
    id: ElementId,
    label: SharedString,
    open: bool,
    disabled: bool,
    inline: bool,
    heading_level: usize,
    size: AccordionHeaderSize,
    icon_position: AccordionExpandIconPosition,
    theme: ResolvedTheme,
    on_toggle: Option<Box<ToggleListener>>,
}

impl AccordionHeader {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        open: bool,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            open,
            disabled: false,
            inline: false,
            heading_level: 3,
            size: AccordionHeaderSize::Medium,
            icon_position: AccordionExpandIconPosition::End,
            theme,
            on_toggle: None,
        }
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn inline(mut self, inline: bool) -> Self {
        self.inline = inline;
        self
    }
    pub fn heading_level(mut self, level: usize) -> Self {
        self.heading_level = level.clamp(1, 6);
        self
    }
    pub fn size(mut self, size: AccordionHeaderSize) -> Self {
        self.size = size;
        self
    }
    pub fn expand_icon_position(mut self, position: AccordionExpandIconPosition) -> Self {
        self.icon_position = position;
        self
    }
    pub fn on_toggle(mut self, listener: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Box::new(listener));
        self
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let (height, font) = match self.size {
            AccordionHeaderSize::Small => (32.0, 13.0),
            AccordionHeaderSize::Medium => (40.0, 14.0),
            AccordionHeaderSize::Large => (48.0, 16.0),
            AccordionHeaderSize::ExtraLarge => (56.0, 18.0),
        };
        let icon = if self.open { "⌄" } else { "›" };
        let mut row = div()
            .id(format!("{}-button", self.id))
            .role(gpui::Role::Button)
            .aria_expanded(self.open)
            .focusable()
            .tab_stop(!self.disabled)
            .flex()
            .items_center()
            .gap(px(Spacing::SMALL))
            .min_h(px(height))
            .w_full()
            .px(px(Spacing::SMALL))
            .rounded_sm()
            .text_size(px(font))
            .text_color(if self.disabled {
                self.theme.colors.foreground_disabled.to_gpui()
            } else {
                self.theme.colors.foreground1.to_gpui()
            });
        if self.icon_position == AccordionExpandIconPosition::Start {
            row = row.child(icon);
        }
        row = row.child(div().flex_1().child(self.label));
        if self.icon_position == AccordionExpandIconPosition::End {
            row = row.child(icon);
        }
        if !self.disabled {
            row = row.hover(|style| style.bg(self.theme.colors.background2_hover.to_gpui()));
            if let Some(on_toggle) = self.on_toggle {
                let next = !self.open;
                row = row.on_click(move |_, window, cx| on_toggle(next, window, cx));
            }
        }
        let mut heading = div()
            .id(self.id)
            .role(gpui::Role::Heading)
            .aria_level(self.heading_level)
            .w_full()
            .child(row);
        if self.inline {
            heading = heading
                .border_b_1()
                .border_color(self.theme.colors.stroke2.to_gpui());
        }
        heading
    }
}

/// Accordion panel content is removed from the accessibility and layout tree
/// while closed; the parent Accordion owns the transition state.
pub struct AccordionPanel {
    id: ElementId,
    open: bool,
    theme: ResolvedTheme,
}
impl AccordionPanel {
    pub fn new(id: impl Into<ElementId>, open: bool, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            open,
            theme,
        }
    }
    pub fn render(self, content: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        div()
            .id(self.id)
            .role(gpui::Role::Group)
            .when(self.open, |panel| {
                panel
                    .w_full()
                    .pl(px(Spacing::MEDIUM))
                    .py(px(Spacing::SMALL))
                    .text_color(self.theme.colors.foreground2.to_gpui())
                    .child(content)
            })
    }
}

/// One avatar and its overflow label in an AvatarGroup list.
pub struct AvatarGroupItem {
    id: ElementId,
    label: SharedString,
    overflow: bool,
    theme: ResolvedTheme,
}
impl AvatarGroupItem {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            overflow: false,
            theme,
        }
    }
    pub fn overflow(mut self, overflow: bool) -> Self {
        self.overflow = overflow;
        self
    }
    pub fn render(self, avatar: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        let mut item = div()
            .id(self.id)
            .role(gpui::Role::ListItem)
            .flex()
            .items_center()
            .gap(px(Spacing::SMALL))
            .py(px(Spacing::XS))
            .text_color(self.theme.colors.foreground1.to_gpui())
            .child(avatar);
        if self.overflow {
            item = item.child(div().text_size(px(13.0)).child(self.label));
        }
        item
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AvatarGroupIndicator {
    #[default]
    Count,
    Icon,
}

/// Count or icon trigger for overflowed AvatarGroup items.
pub struct AvatarGroupPopover {
    id: ElementId,
    count: usize,
    size: f32,
    layout: AvatarGroupLayout,
    indicator: Option<AvatarGroupIndicator>,
    open: bool,
    controlled_open: bool,
    disabled: bool,
    theme: ResolvedTheme,
    on_open_change: Option<Rc<RefCell<Box<ToggleListener>>>>,
}
impl AvatarGroupPopover {
    pub fn new(id: impl Into<ElementId>, count: usize, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            count,
            size: 32.0,
            layout: AvatarGroupLayout::Spread,
            indicator: None,
            open: false,
            controlled_open: false,
            disabled: false,
            theme,
            on_open_change: None,
        }
    }
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self.controlled_open = true;
        self
    }
    /// Set the initial open state. Use `into_popover` for an uncontrolled,
    /// interactive view that retains this state after rendering.
    pub fn default_open(mut self, open: bool) -> Self {
        self.open = open;
        self.controlled_open = false;
        self
    }
    /// Use one of Fluent Avatar's supported size steps (16 through 128 px).
    pub fn size(mut self, size: f32) -> Self {
        self.size = supported_avatar_group_size(size);
        self
    }
    pub fn layout(mut self, layout: AvatarGroupLayout) -> Self {
        self.layout = layout;
        self
    }
    pub fn indicator(mut self, indicator: AvatarGroupIndicator) -> Self {
        self.indicator = Some(indicator);
        self
    }
    pub fn icon_indicator(mut self, show_icon: bool) -> Self {
        self.indicator = Some(if show_icon {
            AvatarGroupIndicator::Icon
        } else {
            AvatarGroupIndicator::Count
        });
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn on_open_change(
        mut self,
        listener: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_change = Some(Rc::new(RefCell::new(Box::new(listener))));
        self
    }
    pub fn render(self, overflow_items: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        let indicator = self.indicator.unwrap_or(if self.size < 24.0 {
            AvatarGroupIndicator::Icon
        } else {
            AvatarGroupIndicator::Count
        });
        let name = "View more people.".to_owned();
        let border = if self.size < 36.0 {
            1.0
        } else if self.size < 56.0 {
            2.0
        } else if self.size < 72.0 {
            3.0
        } else {
            4.0
        };
        let count_text = if self.count > 99 {
            "99+".to_owned()
        } else {
            format!("+{}", self.count)
        };
        let indicator_view = match (self.layout, indicator) {
            (AvatarGroupLayout::Pie, _) => div().into_any_element(),
            (_, AvatarGroupIndicator::Icon) => div()
                .size(px(avatar_group_icon_size(self.size)))
                .child(
                    svg()
                        .size(px(avatar_group_icon_size(self.size)))
                        .data(AVATAR_GROUP_MORE_ICON),
                )
                .into_any_element(),
            (_, AvatarGroupIndicator::Count) => div()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_size(px(avatar_group_count_size(self.size)))
                .child(count_text)
                .into_any_element(),
        };
        let mut trigger = div()
            .id(self.id.clone())
            .role(gpui::Role::Button)
            .aria_label(name.clone())
            .aria_expanded(self.open)
            .focusable()
            .tab_stop(!self.disabled)
            .size(px(self.size))
            .rounded_full()
            .border(px(border))
            .border_color(self.theme.colors.stroke1.to_gpui())
            .flex()
            .items_center()
            .justify_center()
            .bg(if self.open {
                self.theme.colors.background2.to_gpui()
            } else {
                self.theme.colors.background1.to_gpui()
            })
            .text_color(self.theme.colors.foreground1.to_gpui())
            .child(indicator_view);
        if !self.disabled {
            if let Some(on_open_change) = self.on_open_change.clone() {
                let next = !self.open;
                trigger = trigger
                    .on_click({
                        let listener = on_open_change.clone();
                        move |_, window, cx| (listener.borrow_mut())(next, window, cx)
                    })
                    .on_key_down(move |event: &KeyDownEvent, window, cx| {
                        let key = event.keystroke.key.as_str();
                        if key.eq_ignore_ascii_case("enter") || key.eq_ignore_ascii_case("space") {
                            cx.stop_propagation();
                            (on_open_change.borrow_mut())(next, window, cx);
                        }
                    });
            }
        }
        let mut root = div()
            .id(format!("{}-root", self.id))
            .relative()
            .flex()
            .items_center()
            .child(trigger);
        if self.open {
            root = root.child(
                div()
                    .id(format!("{}-overflow", self.id))
                    .role(gpui::Role::Dialog)
                    .absolute()
                    .top(px(self.size + Spacing::XS))
                    .right_0()
                    .aria_label("Overflow")
                    .w(px(220.0))
                    .min_h(px(80.0))
                    .max_h(px(220.0))
                    .p(px(Spacing::SMALL))
                    .rounded_md()
                    .border_1()
                    .border_color(self.theme.colors.stroke1.to_gpui())
                    .bg(self.theme.colors.background1.to_gpui())
                    .shadow_md()
                    .focusable()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .id(format!("{}-overflow-list", self.id))
                            .role(gpui::Role::List)
                            .aria_label("More people")
                            .flex()
                            .flex_col()
                            .child(overflow_items),
                    ),
            );
            if let Some(on_open_change) = self.on_open_change.clone() {
                let outside_listener = on_open_change.clone();
                root = root.on_mouse_down_out(move |_, window, cx| {
                    (outside_listener.borrow_mut())(false, window, cx);
                });
                root = root.on_key_down(move |event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key.eq_ignore_ascii_case("escape") {
                        cx.stop_propagation();
                        (on_open_change.borrow_mut())(false, window, cx);
                    }
                });
            }
        }
        root
    }

    /// Mount the popover using Fluent's focus-aware Popover view. This variant
    /// provides surface focus, focus-out dismissal, Escape restoration and
    /// trap-focus behavior. The child closure is called again on each render.
    pub fn into_popover(
        self,
        content_view: impl Fn() -> gpui::AnyElement + 'static,
        cx: &mut App,
    ) -> gpui::Entity<Popover> {
        let indicator = self.indicator.unwrap_or(if self.size < 24.0 {
            AvatarGroupIndicator::Icon
        } else {
            AvatarGroupIndicator::Count
        });
        let size = self.size;
        let count = self.count;
        let layout = self.layout;
        let theme = self.theme;
        let is_disabled = self.disabled;
        let trigger_label: SharedString = "View more people.".into();
        let trigger = move || {
            let border = if size < 36.0 {
                1.0
            } else if size < 56.0 {
                2.0
            } else if size < 72.0 {
                3.0
            } else {
                4.0
            };
            let indicator_view = match (layout, indicator) {
                (AvatarGroupLayout::Pie, _) => div().into_any_element(),
                (_, AvatarGroupIndicator::Icon) => div()
                    .size(px(avatar_group_icon_size(size)))
                    .child(
                        svg()
                            .size(px(avatar_group_icon_size(size)))
                            .data(AVATAR_GROUP_MORE_ICON),
                    )
                    .into_any_element(),
                (_, AvatarGroupIndicator::Count) => div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_size(px(avatar_group_count_size(size)))
                    .child(if count > 99 {
                        "99+".to_owned()
                    } else {
                        format!("+{count}")
                    })
                    .into_any_element(),
            };
            let colors = theme.colors;
            div()
                .id("avatar-group-popover-trigger-face")
                .size(px(size))
                .rounded_full()
                .border(px(border))
                .border_color(colors.stroke1.to_gpui())
                .bg(colors.background1.to_gpui())
                .text_color(colors.foreground1.to_gpui())
                .flex()
                .items_center()
                .justify_center()
                .when(is_disabled, |trigger| trigger.opacity(0.5))
                .child(indicator_view)
                .into_any_element()
        };
        let content = move || {
            let padding = Spacing::SMALL;
            div()
                .id("avatar-group-popover-content")
                .role(gpui::Role::List)
                .aria_label("More people")
                .w(px(220.0 - padding * 2.0))
                .min_h(px(80.0 - padding * 2.0))
                .max_h(px(220.0 - padding * 2.0))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .child(content_view())
                .into_any_element()
        };
        let mut popover = Popover::new(self.id, "", "", theme)
            .trigger_view(trigger)
            .content_view(content)
            .placement(OverlayPlacement::Bottom)
            .size(PopoverSize::Small)
            .disabled(self.disabled)
            .bare_trigger(true)
            .trigger_aria_label(trigger_label)
            .surface_role(gpui::Role::Dialog)
            .surface_aria_label("Overflow")
            .trap_focus(true);
        if self.controlled_open {
            popover = popover.open(self.open);
        } else {
            popover = popover.default_open(self.open);
        }
        if let Some(listener) = self.on_open_change {
            popover = popover
                .on_open_change(move |open, window, cx| (listener.borrow_mut())(open, window, cx));
        }
        cx.new(|_| popover)
    }
}

fn supported_avatar_group_size(size: f32) -> f32 {
    const SIZES: [f32; 15] = [
        16.0, 20.0, 24.0, 28.0, 32.0, 36.0, 40.0, 48.0, 56.0, 64.0, 72.0, 96.0, 120.0, 128.0, 128.0,
    ];
    SIZES
        .into_iter()
        .find(|candidate| *candidate >= size.max(16.0))
        .unwrap_or(128.0)
}

fn avatar_group_count_size(size: f32) -> f32 {
    if size <= 24.0 {
        11.0
    } else if size <= 28.0 {
        12.0
    } else if size <= 40.0 {
        14.0
    } else if size <= 56.0 {
        16.0
    } else if size <= 96.0 {
        20.0
    } else {
        28.0
    }
}

fn avatar_group_icon_size(size: f32) -> f32 {
    if size <= 16.0 {
        12.0
    } else if size <= 24.0 {
        16.0
    } else if size <= 40.0 {
        20.0
    } else if size <= 48.0 {
        24.0
    } else if size <= 56.0 {
        28.0
    } else if size <= 72.0 {
        32.0
    } else {
        48.0
    }
}

const AVATAR_GROUP_MORE_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20"><circle cx="4" cy="10" r="1.5" fill="currentColor"/><circle cx="10" cy="10" r="1.5" fill="currentColor"/><circle cx="16" cy="10" r="1.5" fill="currentColor"/></svg>"#;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BreadcrumbButtonSize {
    Small,
    #[default]
    Medium,
    Large,
}

/// Current or navigable breadcrumb item.
pub struct BreadcrumbButton {
    id: ElementId,
    label: SharedString,
    current: bool,
    disabled: bool,
    disabled_focusable: bool,
    size: BreadcrumbButtonSize,
    theme: ResolvedTheme,
    on_click: Option<Box<ClickListener>>,
}
impl BreadcrumbButton {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            current: false,
            disabled: false,
            disabled_focusable: false,
            size: BreadcrumbButtonSize::Medium,
            theme,
            on_click: None,
        }
    }
    pub fn current(mut self, current: bool) -> Self {
        self.current = current;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn disabled_focusable(mut self, focusable: bool) -> Self {
        self.disabled_focusable = focusable;
        self
    }
    pub fn size(mut self, size: BreadcrumbButtonSize) -> Self {
        self.size = size;
        self
    }
    pub fn on_click(
        mut self,
        listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(listener));
        self
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let (font, pad) = match self.size {
            BreadcrumbButtonSize::Small => (12.0, 4.0),
            BreadcrumbButtonSize::Medium => (14.0, 6.0),
            BreadcrumbButtonSize::Large => (16.0, 8.0),
        };
        let mut button = div()
            .id(self.id)
            .role(gpui::Role::Button)
            .aria_selected(self.current)
            .focusable()
            .tab_stop(!self.disabled || self.disabled_focusable)
            .px(px(pad))
            .text_size(px(font))
            .text_color(if self.disabled {
                self.theme.colors.foreground_disabled.to_gpui()
            } else if self.current {
                self.theme.colors.foreground1.to_gpui()
            } else {
                self.theme.colors.brand_foreground.to_gpui()
            })
            .child(self.label);
        if !self.disabled {
            if let Some(listener) = self.on_click {
                button = button.on_click(move |event, window, cx| listener(event, window, cx));
            }
        }
        button
    }
}

/// Breadcrumb list separator.
pub struct BreadcrumbDivider {
    id: ElementId,
    size: BreadcrumbButtonSize,
    theme: ResolvedTheme,
}
impl BreadcrumbDivider {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            size: BreadcrumbButtonSize::Medium,
            theme,
        }
    }
    pub fn size(mut self, size: BreadcrumbButtonSize) -> Self {
        self.size = size;
        self
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let font = match self.size {
            BreadcrumbButtonSize::Small => 11.0,
            BreadcrumbButtonSize::Medium => 13.0,
            BreadcrumbButtonSize::Large => 15.0,
        };
        div()
            .id(self.id)
            .role(gpui::Role::ListItem)
            .px(px(Spacing::XS))
            .text_size(px(font))
            .text_color(self.theme.colors.foreground2.to_gpui())
            .child("/")
    }
}

/// A single interactive rating symbol, normally composed by `Rating`.
pub struct RatingItem {
    id: ElementId,
    value: f32,
    fill: f32,
    disabled: bool,
    read_only: bool,
    label: SharedString,
    theme: ResolvedTheme,
    on_select: Option<Box<dyn Fn(f32, &mut Window, &mut App) + 'static>>,
}
impl RatingItem {
    pub fn new(
        id: impl Into<ElementId>,
        value: f32,
        fill: f32,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            value: value.max(0.0),
            fill: fill.clamp(0.0, 1.0),
            disabled: false,
            read_only: false,
            label: label.into(),
            theme,
            on_select: None,
        }
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }
    pub fn on_select(mut self, listener: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Box::new(listener));
        self
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let symbol = if self.fill >= 1.0 {
            "★"
        } else if self.fill > 0.0 {
            "◐"
        } else {
            "☆"
        };
        let mut item = div()
            .id(self.id)
            .role(gpui::Role::RadioButton)
            .aria_label(self.label)
            .aria_numeric_value(self.value as f64)
            .aria_toggled(if self.fill > 0.0 {
                gpui::Toggled::True
            } else {
                gpui::Toggled::False
            })
            .focusable()
            .tab_stop(!self.disabled && !self.read_only)
            .text_size(px(22.0))
            .text_color(if self.disabled {
                self.theme.colors.foreground_disabled.to_gpui()
            } else {
                self.theme.colors.brand_foreground.to_gpui()
            })
            .child(symbol);
        if !self.disabled && !self.read_only {
            if let Some(on_select) = self.on_select {
                let value = self.value;
                item = item.on_click(move |_, window, cx| on_select(value, window, cx));
            }
        }
        item
    }
}

/// One rectangle, circle, or text-row skeleton primitive.
pub struct SkeletonItem {
    id: ElementId,
    width: Option<f32>,
    height: f32,
    shape: SkeletonShape,
    shape_explicit: bool,
    animation: SkeletonAnimation,
    animation_explicit: bool,
    appearance: SkeletonAppearance,
    appearance_explicit: bool,
    size_explicit: bool,
    animate: bool,
    reduced_motion: bool,
    theme: ResolvedTheme,
}
impl SkeletonItem {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            width: None,
            height: 16.0,
            shape: SkeletonShape::Rectangle,
            shape_explicit: false,
            animation: SkeletonAnimation::Wave,
            animation_explicit: false,
            appearance: SkeletonAppearance::Opaque,
            appearance_explicit: false,
            size_explicit: false,
            animate: true,
            reduced_motion: false,
            theme,
        }
    }
    pub fn size(mut self, width: f32, height: f32) -> Self {
        self.width = Some(width.max(0.0));
        self.height = height.max(0.0);
        self.size_explicit = true;
        self
    }
    pub fn circle(mut self, circle: bool) -> Self {
        self.shape = if circle {
            SkeletonShape::Circle
        } else {
            SkeletonShape::Rectangle
        };
        self.shape_explicit = true;
        self
    }
    pub fn shape(mut self, shape: SkeletonShape) -> Self {
        self.shape = shape;
        self.shape_explicit = true;
        self
    }
    pub fn fluent_size(self, size: u32) -> Self {
        self.item_size(size)
    }
    pub fn item_size(mut self, size: impl Into<super::display::SkeletonItemSize>) -> Self {
        let size = size.into().pixels() as f32;
        if matches!(self.shape, SkeletonShape::Square | SkeletonShape::Circle) {
            self.width = Some(size);
        }
        self.height = size;
        self.size_explicit = true;
        self
    }
    pub fn animation(mut self, animation: SkeletonAnimation) -> Self {
        self.animation = animation;
        self.animation_explicit = true;
        self
    }
    pub fn appearance(mut self, appearance: SkeletonAppearance) -> Self {
        self.appearance = appearance;
        self.appearance_explicit = true;
        self
    }
    pub fn animate(mut self, animate: bool) -> Self {
        self.animate = animate;
        self
    }
    pub fn reduced_motion(mut self, reduced_motion: bool) -> Self {
        self.reduced_motion = reduced_motion;
        self
    }
    pub(super) fn apply_skeleton_defaults(
        mut self,
        animation: SkeletonAnimation,
        appearance: SkeletonAppearance,
        shape: Option<SkeletonShape>,
        size: Option<super::display::SkeletonItemSize>,
    ) -> Self {
        if !self.animation_explicit {
            self.animation = animation;
        }
        if !self.appearance_explicit {
            self.appearance = appearance;
        }
        if let Some(shape) = shape
            && !self.shape_explicit
        {
            self.shape = shape;
        }
        if let Some(size) = size
            && !self.size_explicit
        {
            self.height = size.pixels() as f32;
            if matches!(self.shape, SkeletonShape::Circle | SkeletonShape::Square) {
                self.width = Some(self.height);
            }
        }
        self
    }
    pub fn render(self) -> impl IntoElement {
        skeleton_item_view(
            self.id,
            self.width
                .map_or(SkeletonItemWidth::Fill, SkeletonItemWidth::Fixed),
            self.height,
            self.shape,
            self.animation,
            self.appearance,
            self.animate,
            self.reduced_motion,
            self.theme,
        )
    }
}

/// A tree row with expansion, selection, level, and position semantics.
pub struct FlatTreeItem {
    id: ElementId,
    label: SharedString,
    level: usize,
    expanded: bool,
    selected: bool,
    disabled: bool,
    theme: ResolvedTheme,
    on_activate: Option<Box<ClickListener>>,
}
impl FlatTreeItem {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        level: usize,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            level,
            expanded: false,
            selected: false,
            disabled: false,
            theme,
            on_activate: None,
        }
    }
    pub fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = expanded;
        self
    }
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn on_activate(
        mut self,
        listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_activate = Some(Box::new(listener));
        self
    }
    pub fn render(self, children: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        let mut row = div()
            .id(self.id)
            .role(gpui::Role::TreeItem)
            .aria_label(self.label.clone())
            .aria_level(self.level.max(1))
            .aria_expanded(self.expanded)
            .aria_selected(self.selected)
            .focusable()
            .tab_stop(!self.disabled)
            .flex()
            .items_center()
            .gap(px(Spacing::SMALL))
            .min_h(px(36.0))
            .pl(px((self.level.saturating_sub(1) as f32) * 20.0))
            .px(px(Spacing::SMALL))
            .rounded_sm()
            .bg(if self.selected {
                self.theme.colors.brand_background.with_alpha(32).to_gpui()
            } else {
                self.theme.colors.background1.to_gpui()
            })
            .text_color(if self.disabled {
                self.theme.colors.foreground_disabled.to_gpui()
            } else {
                self.theme.colors.foreground1.to_gpui()
            })
            .child(children);
        if !self.disabled {
            if let Some(on_activate) = self.on_activate {
                row = row.on_click(move |event, window, cx| on_activate(event, window, cx));
            }
        }
        row
    }
}

/// Default text/avatar/description arrangement for one tree item.
pub struct TreeItemLayout {
    theme: ResolvedTheme,
}
impl TreeItemLayout {
    pub fn new(theme: ResolvedTheme) -> Self {
        Self { theme }
    }
    pub fn render(
        self,
        label: impl Into<SharedString>,
        description: Option<SharedString>,
    ) -> gpui::Div {
        let mut text = div()
            .flex()
            .flex_col()
            .min_w(px(0.0))
            .text_color(self.theme.colors.foreground1.to_gpui())
            .child(label.into());
        if let Some(description) = description {
            text = text.child(
                div()
                    .text_size(px(12.0))
                    .text_color(self.theme.colors.foreground2.to_gpui())
                    .child(description),
            );
        }
        div()
            .flex()
            .items_center()
            .gap(px(Spacing::SMALL))
            .flex_1()
            .child(text)
    }
}

/// Tree item layout with a person avatar and secondary description.
pub struct TreeItemPersonaLayout {
    theme: ResolvedTheme,
}
impl TreeItemPersonaLayout {
    pub fn new(theme: ResolvedTheme) -> Self {
        Self { theme }
    }
    pub fn render(
        self,
        avatar: impl IntoElement,
        name: impl Into<SharedString>,
        description: Option<SharedString>,
    ) -> gpui::Div {
        let mut text = div()
            .flex()
            .flex_col()
            .min_w(px(0.0))
            .text_color(self.theme.colors.foreground1.to_gpui())
            .child(name.into());
        if let Some(description) = description {
            text = text.child(
                div()
                    .text_size(px(12.0))
                    .text_color(self.theme.colors.foreground2.to_gpui())
                    .child(description),
            );
        }
        div()
            .flex()
            .items_center()
            .gap(px(Spacing::SMALL))
            .child(avatar)
            .child(text)
    }
}

/// Primary interactive region of an InteractionTag.
pub struct InteractionTagPrimary {
    id: ElementId,
    label: SharedString,
    disabled: bool,
    theme: ResolvedTheme,
    on_click: Option<Box<ClickListener>>,
}
impl InteractionTagPrimary {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            disabled: false,
            theme,
            on_click: None,
        }
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn on_click(
        mut self,
        listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(listener));
        self
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let mut primary = div()
            .id(self.id)
            .role(gpui::Role::Button)
            .aria_label(self.label.clone())
            .focusable()
            .tab_stop(!self.disabled)
            .px(px(Spacing::SMALL))
            .py(px(Spacing::XS))
            .text_color(if self.disabled {
                self.theme.colors.foreground_disabled.to_gpui()
            } else {
                self.theme.colors.foreground1.to_gpui()
            })
            .child(self.label);
        if !self.disabled {
            if let Some(on_click) = self.on_click {
                primary = primary.on_click(move |event, window, cx| on_click(event, window, cx));
            }
        }
        primary
    }
}

/// Secondary dismiss/action region of an InteractionTag.
pub struct InteractionTagSecondary {
    id: ElementId,
    label: SharedString,
    disabled: bool,
    theme: ResolvedTheme,
    on_click: Option<Box<ClickListener>>,
}
impl InteractionTagSecondary {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            disabled: false,
            theme,
            on_click: None,
        }
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn on_click(
        mut self,
        listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(listener));
        self
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let mut secondary = div()
            .id(self.id)
            .role(gpui::Role::Button)
            .aria_label(self.label.clone())
            .focusable()
            .tab_stop(!self.disabled)
            .px(px(Spacing::XS))
            .text_color(if self.disabled {
                self.theme.colors.foreground_disabled.to_gpui()
            } else {
                self.theme.colors.foreground2.to_gpui()
            })
            .child("×");
        if !self.disabled {
            if let Some(on_click) = self.on_click {
                secondary =
                    secondary.on_click(move |event, window, cx| on_click(event, window, cx));
            }
        }
        secondary
    }
}

/// A color chip with a stable accessible name and selected state.
pub struct ColorSwatch {
    id: ElementId,
    label: SharedString,
    color: Color,
    selected: bool,
    disabled: bool,
    theme: ResolvedTheme,
    on_select: Option<Box<ClickListener>>,
}
impl ColorSwatch {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        color: Color,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            color,
            selected: false,
            disabled: false,
            theme,
            on_select: None,
        }
    }
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn on_select(
        mut self,
        listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Box::new(listener));
        self
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let mut swatch = div()
            .id(self.id)
            .role(gpui::Role::RadioButton)
            .aria_label(self.label)
            .aria_selected(self.selected)
            .focusable()
            .tab_stop(self.selected && !self.disabled)
            .w(px(32.0))
            .h(px(32.0))
            .rounded_full()
            .border_2()
            .border_color(if self.selected {
                self.theme.colors.foreground1.to_gpui()
            } else {
                self.theme.colors.stroke2.to_gpui()
            })
            .bg(self.color.to_gpui());
        if !self.disabled {
            if let Some(on_select) = self.on_select {
                swatch = swatch.on_click(move |event, window, cx| on_select(event, window, cx));
            }
        }
        swatch
    }
}

/// Empty color option in a swatch picker.
pub struct EmptySwatch {
    id: ElementId,
    label: SharedString,
    selected: bool,
    disabled: bool,
    theme: ResolvedTheme,
    on_select: Option<Box<ClickListener>>,
}
impl EmptySwatch {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            selected: false,
            disabled: false,
            theme,
            on_select: None,
        }
    }
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn on_select(
        mut self,
        listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Box::new(listener));
        self
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let mut swatch = div()
            .id(self.id)
            .role(gpui::Role::RadioButton)
            .aria_label(self.label)
            .aria_selected(self.selected)
            .focusable()
            .tab_stop(self.selected && !self.disabled)
            .w(px(32.0))
            .h(px(32.0))
            .rounded_full()
            .border_1()
            .border_color(self.theme.colors.stroke2.to_gpui())
            .bg(self.theme.colors.background1.to_gpui())
            .text_color(self.theme.colors.foreground2.to_gpui())
            .child("∅");
        if !self.disabled {
            if let Some(on_select) = self.on_select {
                swatch = swatch.on_click(move |event, window, cx| on_select(event, window, cx));
            }
        }
        swatch
    }
}

/// Image-backed swatch option.
pub struct ImageSwatch {
    id: ElementId,
    label: SharedString,
    image: SharedString,
    selected: bool,
    disabled: bool,
    theme: ResolvedTheme,
    on_select: Option<Box<ClickListener>>,
}
impl ImageSwatch {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        image: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            image: image.into(),
            selected: false,
            disabled: false,
            theme,
            on_select: None,
        }
    }
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn on_select(
        mut self,
        listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Box::new(listener));
        self
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let mut swatch = div()
            .id(self.id)
            .role(gpui::Role::RadioButton)
            .aria_label(self.label)
            .aria_selected(self.selected)
            .focusable()
            .tab_stop(self.selected && !self.disabled)
            .w(px(36.0))
            .h(px(36.0))
            .rounded_md()
            .border_2()
            .border_color(if self.selected {
                self.theme.colors.brand_background.to_gpui()
            } else {
                self.theme.colors.stroke2.to_gpui()
            })
            .overflow_hidden()
            .child(
                div()
                    .size_full()
                    .bg(self.theme.colors.background2.to_gpui())
                    .child(self.image),
            );
        if !self.disabled {
            if let Some(on_select) = self.on_select {
                swatch = swatch.on_click(move |event, window, cx| on_select(event, window, cx));
            }
        }
        swatch
    }
}

/// One labeled row in a swatch picker.
pub struct SwatchPickerRow {
    id: ElementId,
    label: Option<SharedString>,
    theme: ResolvedTheme,
}
impl SwatchPickerRow {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            label: None,
            theme,
        }
    }
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }
    pub fn render(self, swatches: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        let mut row = div()
            .id(self.id)
            .role(gpui::Role::Group)
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(Spacing::SMALL))
            .text_color(self.theme.colors.foreground1.to_gpui())
            .child(swatches);
        if let Some(label) = self.label {
            row = row.aria_label(label);
        }
        row
    }
}

/// Accessible listbox surface for standalone option composition.
pub struct Listbox {
    id: ElementId,
    label: SharedString,
    multiselect: bool,
    theme: ResolvedTheme,
}
impl Listbox {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            multiselect: false,
            theme,
        }
    }
    pub fn multiselect(mut self, multiselect: bool) -> Self {
        self.multiselect = multiselect;
        self
    }
    pub fn render(self, options: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        div()
            .id(self.id)
            .role(gpui::Role::ListBox)
            .aria_label(if self.multiselect {
                format!("{} (multiple selection)", self.label)
            } else {
                self.label.to_string()
            })
            .flex()
            .flex_col()
            .max_h(px(320.0))
            .overflow_y_scroll()
            .p(px(Spacing::XXS))
            .rounded_md()
            .border_1()
            .border_color(self.theme.colors.stroke2.to_gpui())
            .bg(self.theme.colors.background1.to_gpui())
            .child(options)
    }
}

/// Named option group for a listbox or combobox popup.
pub struct OptionGroup {
    id: ElementId,
    label: SharedString,
    theme: ResolvedTheme,
}
impl OptionGroup {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            theme,
        }
    }
    pub fn render(self, options: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        div()
            .id(self.id)
            .role(gpui::Role::Group)
            .aria_label(self.label.clone())
            .flex()
            .flex_col()
            .py(px(Spacing::XXS))
            .child(
                div()
                    .px(px(Spacing::SMALL))
                    .py(px(Spacing::XXS))
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(self.theme.colors.foreground2.to_gpui())
                    .child(self.label),
            )
            .child(options)
    }
}

/// A swatch-picker row container with independent roving selection focus.
pub struct ColorArea {
    id: ElementId,
    label: SharedString,
    hue: f32,
    saturation: f32,
    value: f32,
    disabled: bool,
    shape: ColorPickerShape,
    theme: ResolvedTheme,
    on_change: Option<Box<dyn Fn(f32, f32, f32, &mut Window, &mut App) + 'static>>,
}
impl ColorArea {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        hue: f32,
        saturation: f32,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            hue: hue.clamp(0.0, 360.0),
            saturation: saturation.clamp(0.0, 1.0),
            value: 1.0,
            disabled: false,
            shape: ColorPickerShape::Rounded,
            theme,
            on_change: None,
        }
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn value(mut self, value: f32) -> Self {
        self.value = value.clamp(0.0, 1.0);
        self
    }
    pub fn shape(mut self, shape: ColorPickerShape) -> Self {
        self.shape = shape;
        self
    }
    pub fn on_change(
        mut self,
        listener: impl Fn(f32, f32, f32, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Box::new(listener));
        self
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let saturation_id = format!("{:?}-area-saturation-slider", self.id);
        let brightness_id = format!("{:?}-area-brightness-slider", self.id);
        let hue_color = hsv_preview(self.hue, 1.0, 1.0);
        let mut area = div()
            .id(self.id)
            .role(gpui::Role::Group)
            .aria_label(self.label)
            .relative()
            .w(px(220.0))
            .h(px(144.0))
            .rounded_md()
            .border_1()
            .border_color(self.theme.colors.stroke2.to_gpui())
            .bg(hue_color.to_gpui())
            .overflow_hidden()
            .child(div().absolute().inset_0().bg(linear_gradient(
                90.0,
                gpui::linear_color_stop(gpui::rgba(0xffff_ffff), 0.0),
                gpui::linear_color_stop(gpui::rgba(0xffff_ff00), 1.0),
            )))
            .child(div().absolute().inset_0().bg(linear_gradient(
                180.0,
                gpui::linear_color_stop(gpui::rgba(0x0000_0000), 0.0),
                gpui::linear_color_stop(gpui::rgba(0x0000_00ff), 1.0),
            )))
            .child(
                div()
                    .absolute()
                    .left(px(220.0 * self.saturation - 7.0))
                    .bottom(px(144.0 * self.value - 7.0))
                    .size(px(14.0))
                    .rounded_full()
                    .border_2()
                    .border_color(gpui::rgba(0xffff_ffff))
                    .bg(hsv_preview(self.hue, self.saturation, self.value).to_gpui()),
            );
        area = if self.shape == ColorPickerShape::Rounded {
            area.rounded_md()
        } else {
            area.rounded_none()
        };
        if !self.disabled {
            if let Some(on_change) = self.on_change {
                let on_change: Rc<dyn Fn(f32, f32, f32, &mut Window, &mut App)> =
                    Rc::from(on_change);
                let hue = self.hue;
                let saturation = self.saturation;
                let value = self.value;
                let dragging = Rc::new(Cell::new(false));
                let pointer_change = on_change.clone();
                let pointer_dragging = dragging.clone();
                area = area.child(
                    canvas(
                        move |bounds, window, _cx| {
                            let down_change = pointer_change.clone();
                            let down_dragging = pointer_dragging.clone();
                            window.on_mouse_event(move |event: &MouseDownEvent, _, window, cx| {
                                if event.button != MouseButton::Left
                                    || !bounds.contains(&event.position)
                                {
                                    return;
                                }
                                down_dragging.set(true);
                                let (saturation, value) = color_area_coordinates(
                                    bounds,
                                    event.position.x.as_f32(),
                                    event.position.y.as_f32(),
                                );
                                down_change(hue, saturation, value, window, cx);
                            });
                            let move_change = pointer_change.clone();
                            let move_dragging = pointer_dragging.clone();
                            window.on_mouse_event(move |event: &MouseMoveEvent, _, window, cx| {
                                if !event.dragging() || !move_dragging.get() {
                                    return;
                                }
                                let (saturation, value) = color_area_coordinates(
                                    bounds,
                                    event.position.x.as_f32(),
                                    event.position.y.as_f32(),
                                );
                                move_change(hue, saturation, value, window, cx);
                            });
                            let up_dragging = pointer_dragging.clone();
                            window.on_mouse_event(move |_: &MouseUpEvent, _, _, _| {
                                up_dragging.set(false);
                            });
                        },
                        |_, _, _, _| (),
                    )
                    .absolute()
                    .inset_0(),
                );

                let x_change = on_change.clone();
                area = area.child(
                    div()
                        .id(saturation_id)
                        .absolute()
                        .left_0()
                        .top_0()
                        .size(px(1.0))
                        .opacity(0.0)
                        .role(gpui::Role::Slider)
                        .aria_label("Saturation")
                        .aria_orientation(gpui::Orientation::Horizontal)
                        .aria_numeric_value((saturation * 100.0).round() as f64)
                        .aria_min_numeric_value(0.0)
                        .aria_max_numeric_value(100.0)
                        .focusable()
                        .tab_stop(true)
                        .on_key_down(move |event: &KeyDownEvent, window, cx| {
                            let delta = match event.keystroke.key.as_str() {
                                "ArrowLeft" => -0.01,
                                "ArrowRight" => 0.01,
                                _ => return,
                            };
                            x_change(hue, (saturation + delta).clamp(0.0, 1.0), value, window, cx);
                        }),
                );
                area = area.child(
                    div()
                        .id(brightness_id)
                        .absolute()
                        .left_0()
                        .top_0()
                        .size(px(1.0))
                        .opacity(0.0)
                        .role(gpui::Role::Slider)
                        .aria_label("Brightness")
                        .aria_orientation(gpui::Orientation::Vertical)
                        .aria_numeric_value((value * 100.0).round() as f64)
                        .aria_min_numeric_value(0.0)
                        .aria_max_numeric_value(100.0)
                        .focusable()
                        .tab_stop(true)
                        .on_key_down(move |event: &KeyDownEvent, window, cx| {
                            let delta = match event.keystroke.key.as_str() {
                                "ArrowDown" => -0.01,
                                "ArrowUp" => 0.01,
                                _ => return,
                            };
                            on_change(hue, saturation, (value + delta).clamp(0.0, 1.0), window, cx);
                        }),
                );
            }
        }
        area
    }
}

fn color_area_coordinates(bounds: Bounds<gpui::Pixels>, x: f32, y: f32) -> (f32, f32) {
    let width = bounds.size.width.as_f32().max(1.0);
    let height = bounds.size.height.as_f32().max(1.0);
    let saturation = ((x - bounds.origin.x.as_f32()) / width).clamp(0.0, 1.0);
    let value = (1.0 - (y - bounds.origin.y.as_f32()) / height).clamp(0.0, 1.0);
    (
        (saturation * 100.0).round() / 100.0,
        (value * 100.0).round() / 100.0,
    )
}

/// Horizontal alpha channel slider.
pub struct AlphaSlider {
    id: ElementId,
    label: SharedString,
    value: f32,
    disabled: bool,
    transparency: bool,
    vertical: bool,
    reversed: bool,
    shape: ColorPickerShape,
    color: Color,
    theme: ResolvedTheme,
    on_change: Option<Box<dyn Fn(f32, &mut Window, &mut App) + 'static>>,
}
impl AlphaSlider {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        value: f32,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            value: value.clamp(0.0, 1.0),
            disabled: false,
            transparency: false,
            vertical: false,
            reversed: false,
            shape: ColorPickerShape::Rounded,
            color: theme.colors.brand_background,
            theme,
            on_change: None,
        }
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn transparency(mut self, transparency: bool) -> Self {
        self.transparency = transparency;
        self
    }
    pub fn vertical(mut self, vertical: bool) -> Self {
        self.vertical = vertical;
        self
    }
    pub fn reversed(mut self, reversed: bool) -> Self {
        self.reversed = reversed;
        self
    }
    pub fn shape(mut self, shape: ColorPickerShape) -> Self {
        self.shape = shape;
        self
    }
    pub fn color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }
    pub fn on_change(mut self, listener: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Box::new(listener));
        self
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let visual_value = if self.transparency {
            1.0 - self.value
        } else {
            self.value
        };
        let orientation = if self.vertical {
            gpui::Orientation::Vertical
        } else {
            gpui::Orientation::Horizontal
        };
        let track_width = if self.vertical { 16.0 } else { 180.0 };
        let track_height = if self.vertical { 180.0 } else { 16.0 };
        let mut slider = div()
            .id(self.id)
            .role(gpui::Role::Slider)
            .aria_label(self.label)
            .aria_orientation(orientation)
            .aria_numeric_value((visual_value * 100.0).round() as f64)
            .aria_min_numeric_value(0.0)
            .aria_max_numeric_value(100.0)
            .focusable()
            .tab_stop(!self.disabled)
            .relative()
            .w(px(track_width))
            .h(px(track_height))
            .border_1()
            .border_color(self.theme.colors.stroke2.to_gpui())
            .bg(self.theme.colors.background2.to_gpui())
            .overflow_hidden();
        slider = if self.shape == ColorPickerShape::Rounded {
            slider.rounded_full()
        } else {
            slider.rounded_none()
        };
        for row in 0..2 {
            for column in 0..12 {
                let shade = if (row + column) % 2 == 0 {
                    self.theme.colors.background1
                } else {
                    self.theme.colors.background3
                };
                slider = slider.child(
                    div()
                        .absolute()
                        .left(px(if self.vertical {
                            row as f32 * 8.0
                        } else {
                            column as f32 * 15.0
                        }))
                        .top(px(if self.vertical {
                            column as f32 * 15.0
                        } else {
                            row as f32 * 8.0
                        }))
                        .w(px(if self.vertical { 8.0 } else { 15.0 }))
                        .h(px(if self.vertical { 15.0 } else { 8.0 }))
                        .bg(shade.to_gpui()),
                );
            }
        }
        let alpha_from = self
            .color
            .with_alpha(if self.transparency { 255 } else { 0 });
        let alpha_to = self
            .color
            .with_alpha(if self.transparency { 0 } else { 255 });
        slider = slider.child(div().absolute().inset_0().bg(linear_gradient(
            if self.vertical {
                0.0
            } else if self.reversed {
                270.0
            } else {
                90.0
            },
            gpui::linear_color_stop(alpha_from.to_gpui(), 0.0),
            gpui::linear_color_stop(alpha_to.to_gpui(), 1.0),
        )));
        slider = slider.child(
            div()
                .absolute()
                .left(px(if self.vertical {
                    2.0
                } else {
                    180.0 * visual_value - 6.0
                }))
                .top(px(if self.vertical {
                    180.0 * (1.0 - visual_value) - 6.0
                } else {
                    1.0
                }))
                .w(px(if self.vertical { 12.0 } else { 10.0 }))
                .h(px(if self.vertical { 10.0 } else { 12.0 }))
                .rounded_full()
                .border_2()
                .border_color(self.theme.colors.background1.to_gpui())
                .bg(self
                    .color
                    .with_alpha((self.value * 255.0).round() as u8)
                    .to_gpui()),
        );
        if !self.disabled {
            if let Some(on_change) = self.on_change {
                let on_change: Rc<dyn Fn(f32, &mut Window, &mut App)> = Rc::from(on_change);
                let value = self.value;
                let transparency = self.transparency;
                let vertical = self.vertical;
                let reversed = self.reversed;
                let pointer_change = on_change.clone();
                slider = slider
                    .child(pointer_hit_target(
                        Rc::new(move |ratio, window, cx| {
                            let ratio = (ratio * 100.0).round() / 100.0;
                            pointer_change(
                                if transparency { 1.0 - ratio } else { ratio },
                                window,
                                cx,
                            );
                        }),
                        vertical,
                        reversed,
                    ))
                    .on_key_down(move |event: &KeyDownEvent, window, cx| {
                        let display_value = if transparency { 1.0 - value } else { value };
                        let delta = 0.01;
                        let next = match event.keystroke.key.as_str() {
                            "ArrowLeft" if !vertical && !reversed => Some(display_value - delta),
                            "ArrowRight" if !vertical && !reversed => Some(display_value + delta),
                            "ArrowLeft" if !vertical && reversed => Some(display_value + delta),
                            "ArrowRight" if !vertical && reversed => Some(display_value - delta),
                            "ArrowDown" if vertical => Some(display_value - delta),
                            "ArrowUp" if vertical => Some(display_value + delta),
                            "PageDown" => Some(display_value - 0.1),
                            "PageUp" => Some(display_value + 0.1),
                            "Home" => Some(0.0),
                            "End" => Some(1.0),
                            _ => None,
                        };
                        if let Some(next) = next {
                            let next = next.clamp(0.0, 1.0);
                            on_change(if transparency { 1.0 - next } else { next }, window, cx);
                        }
                    });
            }
        }
        slider
    }
}

/// Hue channel slider with keyboard step control.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorSliderChannel {
    #[default]
    Hue,
    Saturation,
    Value,
}

pub struct ColorSlider {
    id: ElementId,
    label: SharedString,
    value: f32,
    min: f32,
    max: f32,
    step: f32,
    disabled: bool,
    vertical: bool,
    reversed: bool,
    rtl: bool,
    channel: ColorSliderChannel,
    color: HsvColor,
    shape: ColorPickerShape,
    theme: ResolvedTheme,
    on_change: Option<Box<dyn Fn(f32, &mut Window, &mut App) + 'static>>,
}
impl ColorSlider {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        value: f32,
        max: f32,
        theme: ResolvedTheme,
    ) -> Self {
        let max = max.max(1.0);
        Self {
            id: id.into(),
            label: label.into(),
            value: value.clamp(0.0, max),
            min: 0.0,
            max,
            step: 1.0,
            disabled: false,
            vertical: false,
            reversed: false,
            rtl: false,
            channel: ColorSliderChannel::Hue,
            color: HsvColor::default(),
            shape: ColorPickerShape::Rounded,
            theme,
            on_change: None,
        }
    }
    pub fn range(mut self, min: f32, max: f32) -> Self {
        self.min = min;
        self.max = max.max(min + f32::EPSILON);
        self.value = self.value.clamp(self.min, self.max);
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn step(mut self, step: f32) -> Self {
        self.step = step.abs().max(f32::EPSILON);
        self
    }
    pub fn vertical(mut self, vertical: bool) -> Self {
        self.vertical = vertical;
        self
    }
    pub fn reversed(mut self, reversed: bool) -> Self {
        self.reversed = reversed;
        self
    }
    pub fn rtl(mut self, rtl: bool) -> Self {
        self.rtl = rtl;
        self
    }
    pub fn channel(mut self, channel: ColorSliderChannel) -> Self {
        self.channel = channel;
        let channel_max = match channel {
            ColorSliderChannel::Hue => 360.0,
            ColorSliderChannel::Saturation | ColorSliderChannel::Value => 100.0,
        };
        self.max = channel_max;
        self.min = 0.0;
        self.value = self.value.clamp(self.min, self.max);
        self.step = 1.0;
        self
    }
    pub fn color(mut self, color: HsvColor) -> Self {
        self.color = color;
        self
    }
    pub fn shape(mut self, shape: ColorPickerShape) -> Self {
        self.shape = shape;
        self
    }
    pub fn on_change(mut self, listener: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Box::new(listener));
        self
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let mut ratio = ((self.value - self.min) / (self.max - self.min)).clamp(0.0, 1.0);
        let reversed = self.reversed ^ (self.rtl && !self.vertical);
        if reversed {
            ratio = 1.0 - ratio;
        }
        let orientation = if self.vertical {
            gpui::Orientation::Vertical
        } else {
            gpui::Orientation::Horizontal
        };
        let width = if self.vertical { 16.0 } else { 180.0 };
        let height = if self.vertical { 180.0 } else { 16.0 };
        let mut slider = div()
            .id(self.id)
            .role(gpui::Role::Slider)
            .aria_label(self.label)
            .aria_orientation(orientation)
            .aria_numeric_value(self.value as f64)
            .aria_min_numeric_value(self.min as f64)
            .aria_max_numeric_value(self.max as f64)
            .focusable()
            .tab_stop(!self.disabled)
            .relative()
            .w(px(width))
            .h(px(height))
            .border_1()
            .border_color(self.theme.colors.stroke2.to_gpui())
            .bg(self.theme.colors.background2.to_gpui())
            .overflow_hidden();
        slider = if self.shape == ColorPickerShape::Rounded {
            slider.rounded_full()
        } else {
            slider.rounded_none()
        };
        let gradient = match self.channel {
            ColorSliderChannel::Hue => None,
            ColorSliderChannel::Saturation => Some((
                hsv_preview(self.color.hue, 0.0, self.color.value),
                hsv_preview(self.color.hue, 1.0, self.color.value),
            )),
            ColorSliderChannel::Value => Some((
                hsv_preview(self.color.hue, self.color.saturation, 0.0),
                hsv_preview(self.color.hue, self.color.saturation, 1.0),
            )),
        };
        if let Some((from, to)) = gradient {
            slider = slider.child(div().absolute().inset_0().bg(linear_gradient(
                if self.vertical { 0.0 } else { 90.0 },
                gpui::linear_color_stop(from.to_gpui(), 0.0),
                gpui::linear_color_stop(to.to_gpui(), 1.0),
            )));
        } else {
            for part in 0..6 {
                let from = hsv_preview(part as f32 * 60.0, 1.0, 1.0);
                let to = hsv_preview((part + 1) as f32 * 60.0, 1.0, 1.0);
                slider = slider.child(
                    div()
                        .absolute()
                        .left(px(if self.vertical {
                            0.0
                        } else {
                            width * part as f32 / 6.0
                        }))
                        .top(px(if self.vertical {
                            height * (5 - part) as f32 / 6.0
                        } else {
                            0.0
                        }))
                        .w(px(if self.vertical {
                            width
                        } else {
                            width / 6.0 + 1.0
                        }))
                        .h(px(if self.vertical {
                            height / 6.0 + 1.0
                        } else {
                            height
                        }))
                        .bg(linear_gradient(
                            if self.vertical { 0.0 } else { 90.0 },
                            gpui::linear_color_stop(from.to_gpui(), 0.0),
                            gpui::linear_color_stop(to.to_gpui(), 1.0),
                        )),
                );
            }
        }
        slider = slider.child(
            div()
                .absolute()
                .left(px(if self.vertical {
                    2.0
                } else {
                    width * ratio - 6.0
                }))
                .top(px(if self.vertical {
                    height * (1.0 - ratio) - 6.0
                } else {
                    1.0
                }))
                .w(px(if self.vertical { 12.0 } else { 10.0 }))
                .h(px(if self.vertical { 10.0 } else { 12.0 }))
                .rounded_full()
                .border_2()
                .border_color(self.theme.colors.brand_background.to_gpui())
                .bg(self.theme.colors.background1.to_gpui()),
        );
        if !self.disabled {
            if let Some(on_change) = self.on_change {
                let on_change: Rc<dyn Fn(f32, &mut Window, &mut App)> = Rc::from(on_change);
                let value = self.value;
                let min = self.min;
                let max = self.max;
                let step = self.step;
                let vertical = self.vertical;
                let rtl = self.rtl;
                let reversed = self.reversed;
                let pointer_change = on_change.clone();
                slider = slider
                    .child(pointer_hit_target(
                        Rc::new(move |ratio, window, cx| {
                            let ratio = if reversed ^ (rtl && !vertical) {
                                1.0 - ratio
                            } else {
                                ratio
                            };
                            let value = min + ratio * (max - min);
                            let value = min + ((value - min) / step).round() * step;
                            pointer_change(value.clamp(min, max), window, cx);
                        }),
                        vertical,
                        reversed ^ (rtl && !vertical),
                    ))
                    .on_key_down(move |event: &KeyDownEvent, window, cx| {
                        let next = match event.keystroke.key.as_str() {
                            "ArrowLeft" if !rtl => Some(value - step),
                            "ArrowRight" if !rtl => Some(value + step),
                            "ArrowLeft" if rtl => Some(value + step),
                            "ArrowRight" if rtl => Some(value - step),
                            "ArrowDown" => Some(value - step),
                            "ArrowUp" => Some(value + step),
                            "PageDown" => Some(value - step * 10.0),
                            "PageUp" => Some(value + step * 10.0),
                            "Home" => Some(min),
                            "End" => Some(max),
                            _ => None,
                        };
                        if let Some(value) = next {
                            on_change(value.clamp(min, max), window, cx);
                        }
                    });
            }
        }
        slider
    }
}

fn pointer_hit_target(
    on_change: Rc<dyn Fn(f32, &mut Window, &mut App) + 'static>,
    vertical: bool,
    reversed: bool,
) -> gpui::Canvas<()> {
    let dragging = Rc::new(Cell::new(false));
    canvas(
        move |bounds, window, _cx| {
            let down_change = on_change.clone();
            let down_dragging = dragging.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, _, window, cx| {
                if event.button != MouseButton::Left || !bounds.contains(&event.position) {
                    return;
                }
                down_dragging.set(true);
                down_change(
                    normalized_track_position(
                        bounds,
                        event.position.x.as_f32(),
                        event.position.y.as_f32(),
                        vertical,
                        reversed,
                    ),
                    window,
                    cx,
                );
            });
            let move_change = on_change.clone();
            let move_dragging = dragging.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, _, window, cx| {
                if !event.dragging() || !move_dragging.get() {
                    return;
                }
                move_change(
                    normalized_track_position(
                        bounds,
                        event.position.x.as_f32(),
                        event.position.y.as_f32(),
                        vertical,
                        reversed,
                    ),
                    window,
                    cx,
                );
            });
            window.on_mouse_event(move |_: &MouseUpEvent, _, _, _| dragging.set(false));
        },
        |_, _, _, _| (),
    )
    .absolute()
    .inset_0()
}

fn normalized_track_position(
    bounds: Bounds<gpui::Pixels>,
    x: f32,
    y: f32,
    vertical: bool,
    reversed: bool,
) -> f32 {
    let ratio = if vertical {
        1.0 - (y - bounds.origin.y.as_f32()) / bounds.size.height.as_f32().max(1.0)
    } else {
        (x - bounds.origin.x.as_f32()) / bounds.size.width.as_f32().max(1.0)
    }
    .clamp(0.0, 1.0);
    let ratio = if reversed { 1.0 - ratio } else { ratio };
    ratio
}

fn hsv_preview(hue: f32, saturation: f32, value: f32) -> Color {
    let chroma = value * saturation;
    let x = chroma * (1.0 - ((hue / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = value - chroma;
    let (r, g, b) = match hue.rem_euclid(360.0) {
        h if h < 60.0 => (chroma, x, 0.0),
        h if h < 120.0 => (x, chroma, 0.0),
        h if h < 180.0 => (0.0, chroma, x),
        h if h < 240.0 => (0.0, x, chroma),
        h if h < 300.0 => (x, 0.0, chroma),
        _ => (chroma, 0.0, x),
    };
    Color::rgb(
        ((255.0 * (r + m)) as u32) * 0x10000
            + ((255.0 * (g + m)) as u32) * 0x100
            + (255.0 * (b + m)) as u32,
    )
}
