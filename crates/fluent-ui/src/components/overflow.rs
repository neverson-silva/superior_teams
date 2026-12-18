//! Priority based responsive command overflow with an accessible trailing menu.

use gpui::prelude::*;
use gpui::{
    Anchor, App, Bounds, Context, ElementId, KeyDownEvent, Pixels, Render, SharedString, Window,
    anchored, canvas, deferred, div, point, px,
};

use super::ComponentKind;
use crate::{ResolvedTheme, foundations::Spacing};

type ActivateListener = dyn FnMut(&str, &mut Window, &mut App) + 'static;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OverflowAxis {
    #[default]
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OverflowDirection {
    #[default]
    End,
    Start,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverflowGroupState {
    Visible,
    Overflow,
    Hidden,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OverflowItem {
    pub value: String,
    pub label: SharedString,
    pub width: f32,
    pub height: f32,
    pub priority: i32,
    pub pinned: bool,
    pub group_id: Option<String>,
    pub icon: Option<SharedString>,
    pub disabled: bool,
}
impl OverflowItem {
    pub fn new(value: impl Into<String>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            width: 96.0,
            height: 32.0,
            priority: 0,
            pinned: false,
            group_id: None,
            icon: None,
            disabled: false,
        }
    }
    pub fn width(mut self, value: f32) -> Self {
        self.width = value.max(36.0);
        self
    }
    pub fn priority(mut self, value: i32) -> Self {
        self.priority = value;
        self
    }
    pub fn height(mut self, value: f32) -> Self {
        self.height = value.max(24.0);
        self
    }
    /// Keep this item visible when the available space is reduced.
    pub fn pinned(mut self, value: bool) -> Self {
        self.pinned = value;
        self
    }
    pub fn group_id(mut self, value: impl Into<String>) -> Self {
        self.group_id = Some(value.into());
        self
    }
    pub fn icon(mut self, value: impl Into<SharedString>) -> Self {
        self.icon = Some(value.into());
        self
    }
    pub fn disabled(mut self, value: bool) -> Self {
        self.disabled = value;
        self
    }
}

/// A separator associated with an overflow group and positioned after an item.
#[derive(Clone, Debug, PartialEq)]
pub struct OverflowDivider {
    pub group_id: String,
    pub after_value: String,
    pub width: f32,
    pub height: f32,
}

/// Renderless order observer for externally reordered Overflow children.
/// Reconstructing `Overflow` after an observed order change reruns its priority
/// packing calculation against the new visual order.
pub struct OverflowReorderObserver {
    observed_order: Vec<String>,
    on_reorder: Option<Box<dyn FnMut(&[String], &mut App) + 'static>>,
}

impl OverflowReorderObserver {
    pub fn new() -> Self {
        Self {
            observed_order: Vec::new(),
            on_reorder: None,
        }
    }

    pub fn on_reorder(mut self, listener: impl FnMut(&[String], &mut App) + 'static) -> Self {
        self.on_reorder = Some(Box::new(listener));
        self
    }

    /// Reports whether the child order changed and calls the host so it can
    /// rebuild or update its `Overflow` item registration.
    pub fn observe(
        &mut self,
        values: impl IntoIterator<Item = impl Into<String>>,
        cx: &mut App,
    ) -> bool {
        let next: Vec<String> = values.into_iter().map(Into::into).collect();
        if next == self.observed_order {
            return false;
        }
        self.observed_order = next;
        if let Some(listener) = &mut self.on_reorder {
            listener(&self.observed_order, cx);
        }
        true
    }

    pub fn observed_order(&self) -> &[String] {
        &self.observed_order
    }
}

impl Default for OverflowReorderObserver {
    fn default() -> Self {
        Self::new()
    }
}
impl OverflowDivider {
    pub fn new(group_id: impl Into<String>, after_value: impl Into<String>) -> Self {
        Self {
            group_id: group_id.into(),
            after_value: after_value.into(),
            width: 1.0,
            height: 16.0,
        }
    }
    pub fn size(mut self, width: f32, height: f32) -> Self {
        self.width = width.max(1.0);
        self.height = height.max(1.0);
        self
    }
}

/// Computes visible controls by priority, then exposes hidden controls in a menu.
pub struct Overflow {
    id: ElementId,
    label: SharedString,
    items: Vec<OverflowItem>,
    dividers: Vec<OverflowDivider>,
    available_width: f32,
    available_height: f32,
    overflow_button_width: f32,
    overflow_button_height: f32,
    axis: OverflowAxis,
    direction: OverflowDirection,
    padding: f32,
    minimum_visible: usize,
    has_hidden_items: bool,
    open: bool,
    active_value: Option<String>,
    trigger_bounds: Option<Bounds<Pixels>>,
    theme: ResolvedTheme,
    on_activate: Option<Box<ActivateListener>>,
}
impl Overflow {
    pub const KIND: ComponentKind = ComponentKind::Overflow;
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        items: Vec<OverflowItem>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            items,
            dividers: Vec::new(),
            available_width: 420.0,
            available_height: 240.0,
            overflow_button_width: 56.0,
            overflow_button_height: 32.0,
            axis: OverflowAxis::Horizontal,
            direction: OverflowDirection::End,
            padding: 10.0,
            minimum_visible: 0,
            has_hidden_items: false,
            open: false,
            active_value: None,
            trigger_bounds: None,
            theme,
            on_activate: None,
        }
    }
    pub fn available_width(mut self, width: f32) -> Self {
        self.available_width = width.max(0.0);
        self
    }
    pub fn available_height(mut self, height: f32) -> Self {
        self.available_height = height.max(0.0);
        self
    }
    pub fn axis(mut self, axis: OverflowAxis) -> Self {
        self.axis = axis;
        self
    }
    pub fn direction(mut self, direction: OverflowDirection) -> Self {
        self.direction = direction;
        self
    }
    pub fn padding(mut self, padding: f32) -> Self {
        self.padding = padding.max(0.0);
        self
    }
    pub fn minimum_visible(mut self, count: usize) -> Self {
        self.minimum_visible = count;
        self
    }
    /// Reserve the overflow trigger even when the caller owns the hidden items.
    pub fn has_hidden_items(mut self, has_hidden_items: bool) -> Self {
        self.has_hidden_items = has_hidden_items;
        self
    }
    pub fn divider(mut self, divider: OverflowDivider) -> Self {
        self.dividers.push(divider);
        self
    }
    pub fn overflow_button_width(mut self, width: f32) -> Self {
        self.overflow_button_width = width.max(32.0);
        self
    }
    pub fn overflow_button_height(mut self, height: f32) -> Self {
        self.overflow_button_height = height.max(24.0);
        self
    }
    pub fn on_activate(
        mut self,
        listener: impl FnMut(&str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_activate = Some(Box::new(listener));
        self
    }
    pub fn is_open(&self) -> bool {
        self.open
    }
    pub fn visible_values(&self) -> Vec<&str> {
        let (visible, _) = self.partition();
        visible
            .into_iter()
            .map(|index| self.items[index].value.as_str())
            .collect()
    }
    pub fn overflow_values(&self) -> Vec<&str> {
        let (_, hidden) = self.partition();
        hidden
            .into_iter()
            .map(|index| self.items[index].value.as_str())
            .collect()
    }
    pub fn group_visibility(&self) -> std::collections::HashMap<&str, OverflowGroupState> {
        let (visible, hidden) = self.partition();
        let mut groups: std::collections::HashMap<&str, (usize, usize)> =
            std::collections::HashMap::new();
        for (index, item) in self.items.iter().enumerate() {
            if let Some(group_id) = item.group_id.as_deref() {
                let counts = groups.entry(group_id).or_default();
                if visible.contains(&index) {
                    counts.0 += 1;
                } else if hidden.contains(&index) {
                    counts.1 += 1;
                }
            }
        }
        groups
            .into_iter()
            .map(|(group, (visible_count, hidden_count))| {
                let state = if visible_count == 0 {
                    OverflowGroupState::Hidden
                } else if hidden_count > 0 {
                    OverflowGroupState::Overflow
                } else {
                    OverflowGroupState::Visible
                };
                (group, state)
            })
            .collect()
    }
    fn occupied_size(&self, visible: &[bool]) -> f32 {
        let item_size = |item: &OverflowItem| match self.axis {
            OverflowAxis::Horizontal => item.width,
            OverflowAxis::Vertical => item.height,
        };
        let mut occupied: f32 = self
            .items
            .iter()
            .enumerate()
            .filter(|(index, _)| visible[*index])
            .map(|(_, item)| item_size(item))
            .sum();
        for divider in &self.dividers {
            let group_is_visible = self.items.iter().enumerate().any(|(index, item)| {
                visible[index] && item.group_id.as_deref() == Some(divider.group_id.as_str())
            });
            if group_is_visible {
                occupied += match self.axis {
                    OverflowAxis::Horizontal => divider.width,
                    OverflowAxis::Vertical => divider.height,
                };
            }
        }
        occupied
    }
    fn partition(&self) -> (Vec<usize>, Vec<usize>) {
        let available = match self.axis {
            OverflowAxis::Horizontal => self.available_width,
            OverflowAxis::Vertical => self.available_height,
        };
        let trigger_size = match self.axis {
            OverflowAxis::Horizontal => self.overflow_button_width,
            OverflowAxis::Vertical => self.overflow_button_height,
        };
        let available = (available - self.padding).max(0.0);
        let mut visible = vec![true; self.items.len()];
        let mut visible_count = visible.len();
        let trigger_reserved = self.has_hidden_items;

        // Fluent starts with all items visible, then hides the lowest priority
        // item until the container fits. Equal priorities overflow from the
        // configured edge; pinned items are never removed from the visible set.
        while visible_count > self.minimum_visible
            && self.occupied_size(&visible)
                + if trigger_reserved || visible_count < self.items.len() {
                    trigger_size
                } else {
                    0.0
                }
                > available
        {
            let candidate = (0..self.items.len())
                .filter(|index| visible[*index] && !self.items[*index].pinned)
                .min_by(|a, b| {
                    self.items[*a]
                        .priority
                        .cmp(&self.items[*b].priority)
                        .then_with(|| match self.direction {
                            OverflowDirection::End => b.cmp(a),
                            OverflowDirection::Start => a.cmp(b),
                        })
                });
            let Some(index) = candidate else { break };
            visible[index] = false;
            visible_count -= 1;
        }

        // The overflow trigger consumes space only when there are hidden
        // entries. If the final hidden entry fits without it, restore that
        // highest-priority item just as the upstream manager does.
        if visible_count < self.items.len() {
            let mut hidden_by_priority: Vec<usize> = (0..self.items.len())
                .filter(|index| !visible[*index])
                .collect();
            hidden_by_priority.sort_by(|a, b| {
                self.items[*b]
                    .priority
                    .cmp(&self.items[*a].priority)
                    .then_with(|| match self.direction {
                        OverflowDirection::End => a.cmp(b),
                        OverflowDirection::Start => b.cmp(a),
                    })
            });
            for index in hidden_by_priority {
                let hidden_after_showing = self.items.len() - visible_count - 1;
                let mut next_visible = visible.clone();
                next_visible[index] = true;
                let next_occupied = self.occupied_size(&next_visible);
                let next_trigger = if hidden_after_showing > 0 || trigger_reserved {
                    trigger_size
                } else {
                    0.0
                };
                if next_occupied + next_trigger <= available {
                    visible[index] = true;
                    visible_count += 1;
                }
            }
        }

        let visible_indexes = (0..self.items.len())
            .filter(|index| visible[*index])
            .collect();
        let hidden_indexes = (0..self.items.len())
            .filter(|index| !visible[*index])
            .collect();
        (visible_indexes, hidden_indexes)
    }
    fn activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(index) else {
            return;
        };
        if item.disabled {
            return;
        }
        let value = item.value.clone();
        self.active_value = Some(value.clone());
        self.open = false;
        if let Some(listener) = &mut self.on_activate {
            listener(&value, window, cx);
        }
        cx.notify();
    }
    fn key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let (_, hidden) = self.partition();
        if hidden.is_empty() {
            return;
        }
        match event.keystroke.key.to_ascii_lowercase().as_str() {
            "escape" => {
                self.open = false;
                cx.notify();
            }
            "arrowdown" if !self.open => {
                self.open = true;
                self.active_value = hidden
                    .iter()
                    .find(|index| !self.items[**index].disabled)
                    .map(|i| self.items[*i].value.clone());
                cx.notify();
            }
            "arrowdown" | "arrowup" | "home" | "end" if self.open => {
                let enabled: Vec<usize> = hidden
                    .into_iter()
                    .filter(|index| !self.items[*index].disabled)
                    .collect();
                if enabled.is_empty() {
                    self.active_value = None;
                    cx.notify();
                    return;
                }
                let current = self
                    .active_value
                    .as_ref()
                    .and_then(|value| {
                        enabled
                            .iter()
                            .position(|index| self.items[*index].value == *value)
                    })
                    .unwrap_or(0);
                let index = match event.keystroke.key.to_ascii_lowercase().as_str() {
                    "arrowdown" => (current + 1).min(enabled.len() - 1),
                    "arrowup" => current.saturating_sub(1),
                    "end" => enabled.len() - 1,
                    _ => 0,
                };
                self.active_value = Some(self.items[enabled[index]].value.clone());
                cx.notify();
            }
            _ => {}
        }
    }
}
impl Render for Overflow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (visible, hidden) = self.partition();
        let groups = self.group_visibility();
        let colors = self.theme.colors;
        let open = self.open;
        let is_horizontal = self.axis == OverflowAxis::Horizontal;
        let root = div()
            .id(self.id.clone())
            .role(gpui::Role::Toolbar)
            .aria_label(self.label.clone())
            .relative()
            .flex()
            .when(!is_horizontal, |element| element.flex_col())
            .items_center()
            .w(px(self.available_width))
            .when(!is_horizontal, |element| {
                element.h(px(self.available_height))
            });
        let mut root = root;
        for index in 0..self.items.len() {
            let item = &self.items[index];
            if visible.contains(&index) {
                let value = item.value.clone();
                let label = item.label.clone();
                let disabled = item.disabled;
                let mut button =
                    div()
                        .id(format!("{}-{}", self.id, value))
                        .role(gpui::Role::Button)
                        .aria_label(label.clone())
                        .focusable()
                        .tab_stop(!disabled)
                        .flex()
                        .items_center()
                        .gap(px(Spacing::XS))
                        .px(px(Spacing::SMALL))
                        .h(px(32.0))
                        .when(is_horizontal, |element| element.w(px(item.width)))
                        .when(!is_horizontal, |element| {
                            element.w(px(self.available_width)).h(px(item.height))
                        })
                        .rounded_md()
                        .bg(colors.background2.to_gpui())
                        .text_color(
                            if disabled {
                                colors.foreground_disabled
                            } else {
                                colors.foreground1
                            }
                            .to_gpui(),
                        )
                        .when(!disabled, |el| {
                            el.on_click(cx.listener(move |this, _, window, cx| {
                                this.activate(index, window, cx)
                            }))
                        });
                if let Some(icon) = item.icon.clone() {
                    button = button.child(icon);
                }
                root = root.child(button.child(label));
            }
            for divider in self
                .dividers
                .iter()
                .filter(|divider| divider.after_value == item.value)
            {
                if matches!(
                    groups.get(divider.group_id.as_str()),
                    Some(OverflowGroupState::Visible | OverflowGroupState::Overflow)
                ) {
                    root = root.child(
                        div()
                            .id(format!(
                                "overflow-divider-{}-{}",
                                divider.group_id, divider.after_value
                            ))
                            .w(px(divider.width))
                            .h(px(divider.height))
                            .bg(colors.stroke2.to_gpui()),
                    );
                }
            }
        }
        if !hidden.is_empty() || self.has_hidden_items {
            let count = hidden.len();
            let mut button = div()
                .id("overflow-trigger")
                .role(gpui::Role::Button)
                .aria_label(format!("{} more actions", count))
                .aria_expanded(open)
                .focusable()
                .tab_stop(true)
                .px(px(Spacing::SMALL))
                .h(px(32.0))
                .rounded_md()
                .bg(colors.background2.to_gpui())
                .text_color(colors.foreground1.to_gpui())
                .child(format!("More +{count}"))
                .when(is_horizontal, |element| {
                    element.w(px(self.overflow_button_width))
                })
                .when(!is_horizontal, |element| {
                    element
                        .w(px(self.available_width))
                        .h(px(self.overflow_button_height))
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.open = !this.open;
                    cx.notify();
                }));
            let bounds_entity = cx.entity().clone();
            button = button.child(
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
            root = root.child(button);
            if open && let Some(trigger_bounds) = self.trigger_bounds {
                let mut menu = div()
                    .id("overflow-menu")
                    .min_w(px(180.0))
                    .p(px(Spacing::XS))
                    .rounded_md()
                    .border_1()
                    .border_color(colors.stroke2.to_gpui())
                    .bg(colors.background1.to_gpui())
                    .shadow(crate::foundations::Elevation::Level8.gpui_shadows(&self.theme))
                    .role(gpui::Role::Menu)
                    .flex()
                    .flex_col()
                    .gap(px(2.0));
                for index in hidden {
                    let item = &self.items[index];
                    let value = item.value.clone();
                    let label = item.label.clone();
                    let disabled = item.disabled;
                    let active = self.active_value.as_deref() == Some(value.as_str());
                    let mut row = div()
                        .id(format!("overflow-menu-{value}"))
                        .role(gpui::Role::MenuItem)
                        .aria_label(label.clone())
                        .focusable()
                        .tab_stop(active)
                        .px(px(Spacing::SMALL))
                        .py(px(Spacing::XS))
                        .rounded_sm()
                        .text_color(
                            if disabled {
                                colors.foreground_disabled
                            } else {
                                colors.foreground1
                            }
                            .to_gpui(),
                        )
                        .when(active, |el| el.bg(colors.subtle_hover.to_gpui()))
                        .when(!disabled, |el| {
                            el.on_click(cx.listener(move |this, _, window, cx| {
                                this.activate(index, window, cx)
                            }))
                        });
                    if let Some(icon) = item.icon.clone() {
                        row = row.child(icon);
                    }
                    menu = menu.child(row.child(label));
                }
                let (target_corner, panel_anchor, offset) = if is_horizontal {
                    (
                        Anchor::BottomRight,
                        Anchor::TopRight,
                        point(px(0.0), px(Spacing::XS)),
                    )
                } else {
                    (
                        Anchor::RightCenter,
                        Anchor::LeftCenter,
                        point(px(Spacing::XS), px(0.0)),
                    )
                };
                root = root.child(
                    deferred(
                        anchored()
                            .attach(trigger_bounds, target_corner)
                            .anchor(panel_anchor)
                            .offset(offset)
                            .child(menu),
                    )
                    .with_priority(2),
                );
            }
        }
        root.on_key_down(
            cx.listener(|this, event: &KeyDownEvent, window, cx| this.key_down(event, window, cx)),
        )
        .on_mouse_down_out(cx.listener(|this, _, _window, cx| {
            if this.open {
                this.open = false;
                cx.notify();
            }
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Overflow, OverflowAxis, OverflowDirection, OverflowDivider, OverflowGroupState,
        OverflowItem,
    };
    use crate::{ThemeId, ThemeResolver};

    fn item(id: &str, priority: i32) -> OverflowItem {
        OverflowItem::new(id, id).width(50.0).priority(priority)
    }

    fn overflow(items: Vec<OverflowItem>, width: f32) -> Overflow {
        let theme = ThemeResolver.resolve(ThemeId::FluentDefaultLight);
        Overflow::new("overflow", "Actions", items, theme)
            .available_width(width)
            .padding(0.0)
            .overflow_button_width(32.0)
    }

    #[test]
    fn lower_priority_items_overflow_first_and_ties_follow_direction() {
        let end = overflow(
            vec![item("first", 1), item("middle", 1), item("last", 1)],
            120.0,
        );
        assert_eq!(end.visible_values(), vec!["first"]);
        assert_eq!(end.overflow_values(), vec!["middle", "last"]);

        let start = overflow(
            vec![item("first", 1), item("middle", 1), item("last", 1)],
            120.0,
        )
        .direction(OverflowDirection::Start);
        assert_eq!(start.visible_values(), vec!["last"]);
    }

    #[test]
    fn pinned_items_and_minimum_visible_rule_survive_small_containers() {
        let pinned = overflow(
            vec![
                item("pinned", 0).pinned(true),
                item("low", 0),
                item("high", 5),
            ],
            100.0,
        );
        assert!(pinned.visible_values().contains(&"pinned"));

        let minimum = overflow(vec![item("one", 0), item("two", 1)], 40.0).minimum_visible(1);
        assert_eq!(minimum.visible_values().len(), 1);
    }

    #[test]
    fn vertical_axis_packs_by_height() {
        let vertical = overflow(
            vec![item("one", 0), item("two", 1), item("three", 2)],
            200.0,
        )
        .axis(OverflowAxis::Vertical)
        .available_height(90.0);
        assert_eq!(vertical.visible_values(), vec!["three"]);
    }

    #[test]
    fn dividers_follow_the_visibility_of_their_group() {
        let grouped = overflow(
            vec![
                item("group-low", 1).group_id("group-a"),
                item("group-high", 3).group_id("group-a"),
                item("other", 2).group_id("group-b"),
            ],
            120.0,
        )
        .divider(OverflowDivider::new("group-a", "group-high"));
        let states = grouped.group_visibility();
        assert_eq!(states.get("group-a"), Some(&OverflowGroupState::Overflow));
        assert_eq!(states.get("group-b"), Some(&OverflowGroupState::Hidden));
    }
}
