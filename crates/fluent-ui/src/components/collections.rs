//! Selectable list rows and roving-focus toolbars.

use gpui::prelude::*;
use gpui::{
    App, Context, ElementId, FocusHandle, KeyDownEvent, Render, SharedString, Window, div, px,
};
use std::collections::{HashMap, HashSet};

use crate::{ResolvedTheme, foundations::Spacing};

type ValueListener = dyn FnMut(&str, bool, &mut Window, &mut App) + 'static;
type ActionListener = dyn FnMut(&str, &mut Window, &mut App) + 'static;
type CheckedValuesListener = dyn FnMut(&str, &[String], &mut Window, &mut App) + 'static;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ListSelectionMode {
    Single,
    Multiple,
    #[default]
    None,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ListOrientation {
    #[default]
    Vertical,
    Horizontal,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ListDensity {
    Compact,
    #[default]
    Normal,
    Comfortable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListItem {
    pub value: String,
    pub label: SharedString,
    pub description: Option<SharedString>,
    pub secondary: Option<SharedString>,
    pub disabled: bool,
}
impl ListItem {
    pub fn new(value: impl Into<String>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            description: None,
            secondary: None,
            disabled: false,
        }
    }
    pub fn description(mut self, text: impl Into<SharedString>) -> Self {
        self.description = Some(text.into());
        self
    }
    pub fn secondary(mut self, text: impl Into<SharedString>) -> Self {
        self.secondary = Some(text.into());
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

/// Selectable list of items with single/multiple selection and orientation
/// specific keyboard movement.
pub struct List {
    id: ElementId,
    label: SharedString,
    items: Vec<ListItem>,
    mode: ListSelectionMode,
    orientation: ListOrientation,
    density: ListDensity,
    selected_values: Option<HashSet<String>>,
    current_values: HashSet<String>,
    active: Option<usize>,
    disabled: bool,
    theme: ResolvedTheme,
    on_select: Option<Box<ValueListener>>,
}
impl List {
    pub const KIND: super::ComponentKind = super::ComponentKind::List;
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        items: Vec<ListItem>,
        theme: ResolvedTheme,
    ) -> Self {
        let active = items.iter().position(|item| !item.disabled);
        Self {
            id: id.into(),
            label: label.into(),
            items,
            mode: ListSelectionMode::None,
            orientation: ListOrientation::Vertical,
            density: ListDensity::Normal,
            selected_values: None,
            current_values: HashSet::new(),
            active,
            disabled: false,
            theme,
            on_select: None,
        }
    }
    pub fn selection_mode(mut self, mode: ListSelectionMode) -> Self {
        self.mode = mode;
        self
    }
    pub fn orientation(mut self, orientation: ListOrientation) -> Self {
        self.orientation = orientation;
        self
    }
    pub fn density(mut self, density: ListDensity) -> Self {
        self.density = density;
        self
    }
    pub fn selected_values(mut self, values: impl IntoIterator<Item = impl Into<String>>) -> Self {
        let values = values.into_iter().map(Into::into).collect::<HashSet<_>>();
        self.current_values = values.clone();
        self.selected_values = Some(values);
        self
    }
    pub fn default_selected_values(
        mut self,
        values: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        self.current_values = values.into_iter().map(Into::into).collect();
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn on_select(
        mut self,
        listener: impl FnMut(&str, bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Box::new(listener));
        self
    }
    /// Updates a controlled value set from the owning view.
    pub fn set_selected_values(&mut self, values: impl IntoIterator<Item = impl Into<String>>) {
        let values = values.into_iter().map(Into::into).collect::<HashSet<_>>();
        self.selected_values = Some(values.clone());
        self.current_values = values;
    }
    fn selected(&self) -> &HashSet<String> {
        self.selected_values
            .as_ref()
            .unwrap_or(&self.current_values)
    }
    fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled {
            return;
        }
        let Some(item) = self.items.get(index).filter(|item| !item.disabled) else {
            return;
        };
        self.active = Some(index);
        let value = item.value.clone();
        let selected = match self.mode {
            ListSelectionMode::None => false,
            ListSelectionMode::Single => {
                let selected = !self.selected().contains(&value);
                if self.selected_values.is_none() {
                    self.current_values.clear();
                    if selected {
                        self.current_values.insert(value.clone());
                    }
                }
                selected
            }
            ListSelectionMode::Multiple => {
                let selected = !self.selected().contains(&value);
                if self.selected_values.is_none() {
                    if selected {
                        self.current_values.insert(value.clone());
                    } else {
                        self.current_values.remove(&value);
                    }
                }
                selected
            }
        };
        if let Some(listener) = &mut self.on_select {
            listener(&value, selected, window, cx);
        }
        cx.notify();
    }
    fn move_active(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.items.is_empty() {
            return;
        }
        let (forward_key, backward_key) = if self.orientation == ListOrientation::Vertical {
            ("arrowdown", "arrowup")
        } else {
            ("arrowright", "arrowleft")
        };
        let forward = if key.eq_ignore_ascii_case(forward_key) {
            Some(true)
        } else if key.eq_ignore_ascii_case(backward_key) {
            Some(false)
        } else {
            None
        };
        let target = match key.to_ascii_lowercase().as_str() {
            "home" => self.items.iter().position(|item| !item.disabled),
            "end" => self.items.iter().rposition(|item| !item.disabled),
            _ => forward.and_then(|forward| {
                let start = self
                    .active
                    .unwrap_or(if forward { self.items.len() - 1 } else { 0 });
                (1..=self.items.len()).find_map(|step| {
                    let index = if forward {
                        (start + step) % self.items.len()
                    } else {
                        (start + self.items.len() - step % self.items.len()) % self.items.len()
                    };
                    (!self.items[index].disabled).then_some(index)
                })
            }),
        };
        if let Some(index) = target {
            self.active = Some(index);
            cx.notify();
        }
    }
}
impl Render for List {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.theme.colors;
        let selected = self.selected().clone();
        let (min_height, padding) = match self.density {
            ListDensity::Compact => (32.0, Spacing::XS),
            ListDensity::Normal => (44.0, Spacing::SMALL),
            ListDensity::Comfortable => (56.0, Spacing::MEDIUM),
        };
        let mut root = div()
            .id(self.id.clone())
            .role(if self.mode == ListSelectionMode::None {
                gpui::Role::List
            } else {
                gpui::Role::ListBox
            })
            .aria_label(self.label.clone())
            .flex()
            .gap(px(Spacing::XXS));
        if self.mode != ListSelectionMode::None {
            root = root.focusable().tab_stop(true);
        }
        root = if self.orientation == ListOrientation::Vertical {
            root.flex_col()
        } else {
            root.flex_row()
        };
        for index in 0..self.items.len() {
            let item = self.items[index].clone();
            let is_selected = selected.contains(&item.value);
            let active = self.mode != ListSelectionMode::None && self.active == Some(index);
            let disabled = self.disabled || item.disabled;
            let role = if self.mode == ListSelectionMode::None {
                gpui::Role::ListItem
            } else {
                gpui::Role::ListBoxOption
            };
            let mut row = div()
                .id(format!("{:?}-list-item-{index}", self.id))
                .role(role)
                .aria_label(item.label.clone())
                .flex()
                .items_center()
                .justify_between()
                .gap(px(Spacing::SMALL))
                .min_h(px(min_height))
                .px(px(padding))
                .rounded_md()
                .text_color(if disabled {
                    colors.foreground_disabled.to_gpui()
                } else {
                    colors.foreground1.to_gpui()
                });
            if self.mode != ListSelectionMode::None {
                row = row.aria_selected(is_selected);
            }
            if is_selected {
                row = row.bg(colors.background1_selected.to_gpui());
            } else if active {
                row = row.bg(colors.background2.to_gpui());
            }
            if active && self.mode != ListSelectionMode::None {
                row = row.aria_active_descendant();
            }
            let mut text = div()
                .flex()
                .flex_col()
                .flex_1()
                .text_size(px(14.0))
                .child(item.label.clone());
            if let Some(description) = item.description {
                text = text.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(colors.foreground2.to_gpui())
                        .child(description),
                );
            }
            row = row.child(text);
            if let Some(secondary) = item.secondary {
                row = row.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(colors.foreground2.to_gpui())
                        .child(secondary),
                );
            }
            if self.mode != ListSelectionMode::None && !disabled {
                row = row.on_click(
                    cx.listener(move |this, _, window, cx| this.choose(index, window, cx)),
                );
            }
            root = root.child(row);
        }
        if self.mode == ListSelectionMode::None {
            root
        } else {
            root.on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = event.keystroke.key.to_ascii_lowercase();
                if matches!(key.as_str(), "enter" | "space") {
                    if let Some(index) = this.active {
                        this.choose(index, window, cx);
                    }
                } else {
                    this.move_active(&key, cx);
                }
            }))
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolbarItem {
    pub value: String,
    pub label: SharedString,
    pub icon: Option<SharedString>,
    pub disabled: bool,
    pub pressed: bool,
    pub kind: ToolbarItemKind,
}

/// Action model for the stateful `Toolbar` item builder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ToolbarItemKind {
    #[default]
    Button,
    Toggle {
        group: String,
    },
    Radio {
        group: String,
    },
}

impl ToolbarItem {
    pub fn new(value: impl Into<String>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            icon: None,
            disabled: false,
            pressed: false,
            kind: ToolbarItemKind::Button,
        }
    }
    pub fn icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = Some(icon.into());
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn pressed(mut self, pressed: bool) -> Self {
        self.pressed = pressed;
        self
    }
    pub fn toggle(mut self, group: impl Into<String>) -> Self {
        self.kind = ToolbarItemKind::Toggle {
            group: group.into(),
        };
        self
    }
    pub fn radio(mut self, group: impl Into<String>) -> Self {
        self.kind = ToolbarItemKind::Radio {
            group: group.into(),
        };
        self
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToolbarOrientation {
    #[default]
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToolbarSize {
    Small,
    #[default]
    Medium,
    Large,
}

/// Toolbar with labeled/icon controls and one tab stop across its roving group.
pub struct Toolbar {
    id: ElementId,
    label: SharedString,
    items: Vec<ToolbarItem>,
    orientation: ToolbarOrientation,
    size: ToolbarSize,
    active: Option<usize>,
    focus_handles: Vec<FocusHandle>,
    checked_values: Option<HashMap<String, Vec<String>>>,
    current_checked_values: HashMap<String, Vec<String>>,
    theme: ResolvedTheme,
    on_action: Option<Box<ActionListener>>,
    on_checked_value_change: Option<Box<CheckedValuesListener>>,
}
impl Toolbar {
    pub const KIND: super::ComponentKind = super::ComponentKind::Toolbar;
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        items: Vec<ToolbarItem>,
        theme: ResolvedTheme,
    ) -> Self {
        let active = items.iter().position(|item| !item.disabled);
        Self {
            id: id.into(),
            label: label.into(),
            items,
            orientation: ToolbarOrientation::Horizontal,
            size: ToolbarSize::Medium,
            active,
            focus_handles: Vec::new(),
            checked_values: None,
            current_checked_values: HashMap::new(),
            theme,
            on_action: None,
            on_checked_value_change: None,
        }
    }
    pub fn orientation(mut self, orientation: ToolbarOrientation) -> Self {
        self.orientation = orientation;
        self
    }
    pub fn size(mut self, size: ToolbarSize) -> Self {
        self.size = size;
        self
    }
    pub fn on_action(
        mut self,
        listener: impl FnMut(&str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_action = Some(Box::new(listener));
        self
    }
    pub fn checked_values(mut self, values: HashMap<String, Vec<String>>) -> Self {
        self.current_checked_values = values.clone();
        self.checked_values = Some(values);
        self
    }
    pub fn default_checked_values(mut self, values: HashMap<String, Vec<String>>) -> Self {
        self.current_checked_values = values;
        self
    }
    pub fn on_checked_value_change(
        mut self,
        listener: impl FnMut(&str, &[String], &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_checked_value_change = Some(Box::new(listener));
        self
    }
    pub fn set_checked_values(&mut self, values: HashMap<String, Vec<String>>) {
        self.current_checked_values = values.clone();
        self.checked_values = Some(values);
    }
    fn checked_for(&self, group: &str) -> &[String] {
        self.checked_values
            .as_ref()
            .unwrap_or(&self.current_checked_values)
            .get(group)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }
    fn move_active(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.items.is_empty() {
            return;
        }
        let target = if key.eq_ignore_ascii_case("home") {
            self.items.iter().position(|item| !item.disabled)
        } else if key.eq_ignore_ascii_case("end") {
            self.items.iter().rposition(|item| !item.disabled)
        } else if matches!(
            key.to_ascii_lowercase().as_str(),
            "arrowright" | "arrowdown" | "arrowleft" | "arrowup"
        ) {
            // React configures Toolbar's Tabster mover on both axes. Right and
            // Down advance; Left and Up move backward, independent of layout.
            let go_forward =
                key.eq_ignore_ascii_case("arrowright") || key.eq_ignore_ascii_case("arrowdown");
            let start = self
                .active
                .unwrap_or(if go_forward { self.items.len() - 1 } else { 0 });
            (1..=self.items.len()).find_map(|step| {
                let index = if go_forward {
                    (start + step) % self.items.len()
                } else {
                    (start + self.items.len() - step % self.items.len()) % self.items.len()
                };
                (!self.items[index].disabled).then_some(index)
            })
        } else {
            None
        };
        if let Some(index) = target {
            self.active = Some(index);
            if let Some(focus_handle) = self.focus_handles.get(index) {
                window.focus(focus_handle, cx);
            }
            cx.notify();
        }
    }
    fn activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(index).filter(|item| !item.disabled) else {
            return;
        };
        self.active = Some(index);
        let value = item.value.clone();
        match item.kind.clone() {
            ToolbarItemKind::Button => {}
            ToolbarItemKind::Toggle { group } => {
                let mut checked = self.checked_for(&group).to_vec();
                if let Some(position) = checked.iter().position(|item| item == &value) {
                    checked.remove(position);
                } else {
                    checked.push(value.clone());
                }
                if self.checked_values.is_none() {
                    self.current_checked_values
                        .insert(group.clone(), checked.clone());
                }
                if let Some(listener) = &mut self.on_checked_value_change {
                    listener(&group, &checked, window, cx);
                }
            }
            ToolbarItemKind::Radio { group } => {
                let checked = vec![value.clone()];
                if self.checked_values.is_none() {
                    self.current_checked_values
                        .insert(group.clone(), checked.clone());
                }
                if let Some(listener) = &mut self.on_checked_value_change {
                    listener(&group, &checked, window, cx);
                }
            }
        }
        if let Some(listener) = &mut self.on_action {
            listener(&value, window, cx);
        }
        cx.notify();
    }
}
impl Render for Toolbar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.theme.colors;
        let control_size = match self.size {
            ToolbarSize::Small => 24.0,
            ToolbarSize::Medium => 32.0,
            ToolbarSize::Large => 40.0,
        };
        while self.focus_handles.len() < self.items.len() {
            self.focus_handles.push(cx.focus_handle());
        }
        self.focus_handles.truncate(self.items.len());
        let mut root = div()
            .id(self.id.clone())
            .role(gpui::Role::Toolbar)
            .aria_label(self.label.clone())
            .aria_orientation(if self.orientation == ToolbarOrientation::Horizontal {
                gpui::Orientation::Horizontal
            } else {
                gpui::Orientation::Vertical
            })
            .flex()
            .items_center()
            .gap(px(Spacing::XXS))
            .px(px(match self.size {
                ToolbarSize::Small => 4.0,
                ToolbarSize::Medium => 8.0,
                ToolbarSize::Large => 20.0,
            }))
            .py(px(if self.size == ToolbarSize::Small {
                0.0
            } else {
                4.0
            }));
        root = if self.orientation == ToolbarOrientation::Horizontal {
            root.flex_row()
        } else {
            root.flex_col()
        };
        for index in 0..self.items.len() {
            let item = self.items[index].clone();
            let active = self.active == Some(index);
            let checked = match &item.kind {
                ToolbarItemKind::Button => item.pressed,
                ToolbarItemKind::Toggle { group } | ToolbarItemKind::Radio { group } => self
                    .checked_for(group)
                    .iter()
                    .any(|value| value == &item.value),
            };
            let role = match &item.kind {
                ToolbarItemKind::Radio { .. } => gpui::Role::RadioButton,
                ToolbarItemKind::Button | ToolbarItemKind::Toggle { .. } => gpui::Role::Button,
            };
            let item_size = match &item.kind {
                ToolbarItemKind::Button => 32.0,
                ToolbarItemKind::Toggle { .. } | ToolbarItemKind::Radio { .. } => control_size,
            };
            let mut button = div()
                .id(format!("{:?}-toolbar-item-{index}", self.id))
                .role(role)
                .aria_label(item.label.clone())
                .flex()
                .items_center()
                .justify_center()
                .gap(px(Spacing::XS))
                .min_h(px(item_size))
                .min_w(px(item_size))
                .px(px(Spacing::SMALL))
                .rounded_md()
                .bg(if checked {
                    colors.background1_selected.to_gpui()
                } else {
                    colors.background1.to_gpui()
                })
                .text_color(if item.disabled {
                    colors.foreground_disabled.to_gpui()
                } else {
                    colors.foreground1.to_gpui()
                });
            if !matches!(&item.kind, ToolbarItemKind::Button) {
                button = button.aria_toggled(if checked {
                    gpui::Toggled::True
                } else {
                    gpui::Toggled::False
                });
            }
            if let Some(icon) = item.icon {
                button = button.child(icon);
            }
            button = button.child(item.label.clone());
            if !item.disabled {
                button = button
                    .focusable()
                    .tab_stop(active)
                    .track_focus(&self.focus_handles[index])
                    .focus_visible(move |style| {
                        style.border_2().border_color(colors.focus_stroke.to_gpui())
                    })
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.activate(index, window, cx)),
                    );
            }
            root = root.child(button);
        }
        root.on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            this.move_active(&event.keystroke.key.to_ascii_lowercase(), window, cx)
        }))
    }
}
