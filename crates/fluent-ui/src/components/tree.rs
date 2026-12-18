//! Nested tree view with expansion, selection, checked state, and roving keyboard navigation.

use gpui::prelude::*;
use gpui::{
    App, ClickEvent, Context, ElementId, FocusHandle, KeyDownEvent, KeyboardButton, Render,
    SharedString, Window, div, px,
};
use std::collections::{HashMap, HashSet};

use crate::{Color, ResolvedTheme, foundations::Spacing};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TreeSelectionMode {
    #[default]
    None,
    Single,
    Multiselect,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TreeAppearance {
    #[default]
    Subtle,
    SubtleAlpha,
    Transparent,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TreeSize {
    Small,
    #[default]
    Medium,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeItem {
    pub value: String,
    pub label: SharedString,
    pub description: Option<SharedString>,
    pub icon: Option<SharedString>,
    pub disabled: bool,
    pub children: Vec<TreeItem>,
}
impl TreeItem {
    pub fn new(value: impl Into<String>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            description: None,
            icon: None,
            disabled: false,
            children: Vec::new(),
        }
    }
    pub fn description(mut self, value: impl Into<SharedString>) -> Self {
        self.description = Some(value.into());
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
    pub fn children(mut self, items: impl IntoIterator<Item = TreeItem>) -> Self {
        self.children = items.into_iter().collect();
        self
    }
}

type SelectionListener = dyn FnMut(&[String], &mut Window, &mut App) + 'static;
type OpenListener = dyn FnMut(&str, bool, &mut Window, &mut App) + 'static;

#[derive(Clone)]
struct VisibleItem {
    item: TreeItem,
    level: usize,
    set_size: usize,
    position: usize,
}

/// Tree supports nested items; the separate upstream FlatTree data model can be
/// represented by one-level entries with stable values and no children.
pub struct Tree {
    id: ElementId,
    label: SharedString,
    items: Vec<TreeItem>,
    selection_mode: TreeSelectionMode,
    appearance: TreeAppearance,
    size: TreeSize,
    selected_values: HashSet<String>,
    controlled_selection: bool,
    expanded_values: HashSet<String>,
    controlled_expansion: bool,
    active_value: Option<String>,
    focus_handles: HashMap<String, FocusHandle>,
    typeahead: String,
    theme: ResolvedTheme,
    on_selection_change: Option<Box<SelectionListener>>,
    on_open_change: Option<Box<OpenListener>>,
}
impl Tree {
    pub const KIND: super::ComponentKind = super::ComponentKind::Tree;
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        items: Vec<TreeItem>,
        theme: ResolvedTheme,
    ) -> Self {
        let active_value = first_enabled(&items);
        Self {
            id: id.into(),
            label: label.into(),
            items,
            selection_mode: TreeSelectionMode::None,
            appearance: TreeAppearance::Subtle,
            size: TreeSize::Medium,
            selected_values: HashSet::new(),
            controlled_selection: false,
            expanded_values: HashSet::new(),
            controlled_expansion: false,
            active_value,
            focus_handles: HashMap::new(),
            typeahead: String::new(),
            theme,
            on_selection_change: None,
            on_open_change: None,
        }
    }
    pub fn selection_mode(mut self, mode: TreeSelectionMode) -> Self {
        self.selection_mode = mode;
        self
    }
    pub fn appearance(mut self, appearance: TreeAppearance) -> Self {
        self.appearance = appearance;
        self
    }
    pub fn size(mut self, size: TreeSize) -> Self {
        self.size = size;
        self
    }
    pub fn selected_values(mut self, values: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.selected_values = values.into_iter().map(Into::into).collect();
        self.controlled_selection = true;
        self
    }
    pub fn default_selected_values(
        mut self,
        values: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        self.selected_values = values.into_iter().map(Into::into).collect();
        self
    }
    pub fn open_values(mut self, values: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.expanded_values = values.into_iter().map(Into::into).collect();
        self.controlled_expansion = true;
        self
    }
    pub fn default_open_values(
        mut self,
        values: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        self.expanded_values = values.into_iter().map(Into::into).collect();
        self
    }
    pub fn checked_values(mut self, values: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.selected_values = values.into_iter().map(Into::into).collect();
        self.controlled_selection = true;
        self
    }
    pub fn on_selection_change(
        mut self,
        listener: impl FnMut(&[String], &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_selection_change = Some(Box::new(listener));
        self
    }
    pub fn on_open_change(
        mut self,
        listener: impl FnMut(&str, bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_change = Some(Box::new(listener));
        self
    }
    pub fn set_selected_values(&mut self, values: impl IntoIterator<Item = impl Into<String>>) {
        self.selected_values = values.into_iter().map(Into::into).collect();
        self.controlled_selection = true;
    }
    pub fn set_open_values(&mut self, values: impl IntoIterator<Item = impl Into<String>>) {
        self.expanded_values = values.into_iter().map(Into::into).collect();
        self.controlled_expansion = true;
    }
    fn visible_items(&self) -> Vec<VisibleItem> {
        fn walk(
            items: &[TreeItem],
            level: usize,
            expanded: &HashSet<String>,
            out: &mut Vec<VisibleItem>,
        ) {
            let count = items.len();
            for (index, item) in items.iter().enumerate() {
                out.push(VisibleItem {
                    item: item.clone(),
                    level,
                    set_size: count,
                    position: index + 1,
                });
                if !item.children.is_empty() && expanded.contains(&item.value) {
                    walk(&item.children, level + 1, expanded, out);
                }
            }
        }
        let mut rows = Vec::new();
        walk(&self.items, 1, &self.expanded_values, &mut rows);
        rows
    }
    fn set_active(&mut self, value: String) {
        self.active_value = Some(value);
    }
    fn toggle_expansion(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        let open = !self.expanded_values.contains(value);
        if !self.controlled_expansion {
            if open {
                self.expanded_values.insert(value.to_owned());
            } else {
                self.expanded_values.remove(value);
            }
        }
        if let Some(listener) = &mut self.on_open_change {
            listener(value, open, window, cx);
        }
        cx.notify();
    }
    fn select(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection_mode == TreeSelectionMode::None {
            return;
        }
        let mut next = if self.selection_mode == TreeSelectionMode::Single {
            HashSet::new()
        } else {
            self.selected_values.clone()
        };
        if self.selection_mode == TreeSelectionMode::Single {
            next.insert(value.to_owned());
        } else if !next.insert(value.to_owned()) {
            next.remove(value);
        }
        if !self.controlled_selection {
            self.selected_values = next.clone();
        }
        let selected: Vec<String> = next.into_iter().collect();
        if let Some(listener) = &mut self.on_selection_change {
            listener(&selected, window, cx);
        }
        cx.notify();
    }
    fn activate(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = find_item(&self.items, value) else {
            return;
        };
        let disabled = item.disabled;
        let branch = !item.children.is_empty();
        if disabled {
            return;
        }
        self.set_active(value.to_owned());
        if branch {
            self.toggle_expansion(value, window, cx);
        }
        self.select(value, window, cx);
    }
    fn navigate(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.visible_items();
        if rows.is_empty() {
            return;
        }
        let active = self
            .active_value
            .as_ref()
            .and_then(|v| rows.iter().position(|row| &row.item.value == v))
            .unwrap_or(0);
        let current = &rows[active];
        let next = match key.to_ascii_lowercase().as_str() {
            "arrowdown" => next_enabled(&rows, active, 1),
            "arrowup" => next_enabled(&rows, active, -1),
            "home" => rows.iter().position(|row| !row.item.disabled),
            "end" => rows.iter().rposition(|row| !row.item.disabled),
            "arrowright"
                if !current.item.children.is_empty()
                    && !self.expanded_values.contains(&current.item.value) =>
            {
                self.toggle_expansion(&current.item.value, window, cx);
                None
            }
            "arrowright" if !current.item.children.is_empty() => rows
                .get(active + 1)
                .filter(|row| row.level > current.level && !row.item.disabled)
                .map(|_| active + 1),
            "arrowleft"
                if !current.item.children.is_empty()
                    && self.expanded_values.contains(&current.item.value) =>
            {
                self.toggle_expansion(&current.item.value, window, cx);
                None
            }
            "arrowleft" => rows[..active]
                .iter()
                .rposition(|row| !row.item.disabled && row.level + 1 == current.level),
            _ => {
                let ch = key.chars().last().unwrap_or(' ');
                if key.chars().count() == 1 && ch.is_alphanumeric() {
                    self.typeahead.push(ch.to_ascii_lowercase());
                    let query = self.typeahead.clone();
                    (1..=rows.len())
                        .map(|offset| (active + offset) % rows.len())
                        .find(|index| {
                            !rows[*index].item.disabled
                                && rows[*index].item.label.to_lowercase().starts_with(&query)
                        })
                } else {
                    None
                }
            }
        };
        if let Some(index) = next {
            if let Some(row) = rows.get(index) {
                let value = row.item.value.clone();
                self.active_value = Some(value.clone());
                if let Some(focus_handle) = self.focus_handles.get(&value) {
                    window.focus(focus_handle, cx);
                }
                cx.notify();
            }
        }
    }
}
fn find_item<'a>(items: &'a [TreeItem], value: &str) -> Option<&'a TreeItem> {
    for item in items {
        if item.value == value {
            return Some(item);
        }
        if let Some(found) = find_item(&item.children, value) {
            return Some(found);
        }
    }
    None
}
fn first_enabled(items: &[TreeItem]) -> Option<String> {
    for item in items {
        if !item.disabled {
            return Some(item.value.clone());
        }
        if let Some(value) = first_enabled(&item.children) {
            return Some(value);
        }
    }
    None
}
fn next_enabled(rows: &[VisibleItem], current: usize, direction: isize) -> Option<usize> {
    let count = rows.len() as isize;
    for step in 1..=rows.len() {
        let index = (current as isize + direction * step as isize).rem_euclid(count) as usize;
        if !rows[index].item.disabled {
            return Some(index);
        }
    }
    None
}
impl Render for Tree {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.visible_items();
        let colors = self.theme.colors;
        let active = self.active_value.clone();
        let mut root = div()
            .id(self.id.clone())
            .role(gpui::Role::Tree)
            .aria_label(self.label.clone())
            .flex()
            .flex_col()
            .gap(px(2.0))
            .w_full()
            .max_w(px(460.0));
        for row in rows {
            let value = row.item.value.clone();
            let label = row.item.label.clone();
            let description = row.item.description.clone();
            let icon = row.item.icon.clone();
            let disabled = row.item.disabled;
            let branch = !row.item.children.is_empty();
            let expanded = self.expanded_values.contains(&value);
            let selected = self.selected_values.contains(&value);
            let checked = selected;
            let is_active = active.as_deref() == Some(value.as_str());
            let small = self.size == TreeSize::Small;
            let focus_handle = if disabled {
                None
            } else {
                Some(
                    self.focus_handles
                        .entry(value.clone())
                        .or_insert_with(|| cx.focus_handle())
                        .clone(),
                )
            };
            let bg = match self.appearance {
                TreeAppearance::Subtle | TreeAppearance::SubtleAlpha => {
                    if selected {
                        colors.subtle_pressed
                    } else {
                        Color::TRANSPARENT
                    }
                }
                TreeAppearance::Transparent => Color::TRANSPARENT,
            };
            let mut row_element = div()
                .id(format!("{}-item-{value}", self.id))
                .role(gpui::Role::TreeItem)
                .aria_label(label.clone())
                .aria_level(row.level)
                .aria_position_in_set(row.position)
                .aria_size_of_set(row.set_size)
                .aria_selected(selected)
                .aria_expanded(branch.then_some(expanded).unwrap_or(false))
                .flex()
                .items_center()
                .gap(px(Spacing::SMALL))
                .pl(px(
                    Spacing::SMALL + (row.level.saturating_sub(1) as f32 * 20.0)
                ))
                .pr(px(Spacing::SMALL))
                .h(px(if small { 28.0 } else { 36.0 }))
                .rounded_md()
                .bg(bg.to_gpui())
                .text_color(
                    if disabled {
                        colors.foreground_disabled
                    } else {
                        colors.foreground1
                    }
                    .to_gpui(),
                )
                .when(is_active, |el| {
                    el.border_1()
                        .border_color(colors.brand_background.to_gpui())
                });
            if let Some(focus_handle) = focus_handle.as_ref() {
                row_element = row_element
                    .focusable()
                    .tab_stop(is_active)
                    .track_focus(focus_handle)
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        if matches!(event, ClickEvent::Keyboard(click) if click.button == KeyboardButton::Space) {
                            this.select(&value, window, cx);
                        } else {
                            this.activate(&value, window, cx);
                        }
                    }))
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        this.navigate(&event.keystroke.key, window, cx)
                    }));
            }
            if branch {
                row_element = row_element.child(
                    div()
                        .w(px(14.0))
                        .text_color(colors.foreground2.to_gpui())
                        .child(if expanded { "⌄" } else { "›" }),
                );
            } else {
                row_element = row_element.child(div().w(px(14.0)));
            }
            if self.selection_mode == TreeSelectionMode::Multiselect {
                row_element = row_element.child(
                    div()
                        .size(px(14.0))
                        .rounded_sm()
                        .border_1()
                        .border_color(
                            if checked {
                                colors.brand_background
                            } else {
                                colors.stroke1
                            }
                            .to_gpui(),
                        )
                        .bg(if checked {
                            colors.brand_background
                        } else {
                            colors.background1
                        }
                        .to_gpui())
                        .text_color(colors.foreground_on_brand.to_gpui())
                        .text_size(px(10.0))
                        .child(if checked { "✓" } else { "" }),
                );
            } else if self.selection_mode == TreeSelectionMode::Single {
                row_element = row_element.child(
                    div()
                        .size(px(14.0))
                        .rounded_full()
                        .border_1()
                        .border_color(
                            if selected {
                                colors.brand_background
                            } else {
                                colors.stroke1
                            }
                            .to_gpui(),
                        )
                        .bg(if selected {
                            colors.brand_background
                        } else {
                            colors.background1
                        }
                        .to_gpui()),
                );
            }
            if let Some(icon) = icon {
                row_element =
                    row_element.child(div().text_color(colors.foreground2.to_gpui()).child(icon));
            }
            let mut text = div().flex().flex_col().flex_1().child(label);
            if let Some(description) = description {
                text = text.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(colors.foreground2.to_gpui())
                        .child(description),
                );
            }
            root = root.child(row_element.child(text));
        }
        root
    }
}
