//! Menu and MenuList with action, checkbox, and radio item behavior.

use gpui::prelude::*;
use gpui::{
    Anchor, App, Bounds, ClickEvent, Context, ElementId, FocusHandle, KeyDownEvent, Pixels, Render,
    SharedString, Window, anchored, canvas, deferred, div, point, px,
};
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use crate::{ResolvedTheme, foundations::Spacing};

type SelectListener = dyn FnMut(&str, bool, &mut Window, &mut App) + 'static;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MenuItemKind {
    #[default]
    Action,
    Checkbox,
    Radio,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuEntry {
    pub value: String,
    pub label: SharedString,
    pub secondary_text: Option<SharedString>,
    pub icon: Option<SharedString>,
    pub group: Option<SharedString>,
    pub kind: MenuItemKind,
    pub disabled: bool,
}
impl MenuEntry {
    pub fn new(value: impl Into<String>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            secondary_text: None,
            icon: None,
            group: None,
            kind: MenuItemKind::Action,
            disabled: false,
        }
    }
    pub fn secondary_text(mut self, text: impl Into<SharedString>) -> Self {
        self.secondary_text = Some(text.into());
        self
    }
    pub fn icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = Some(icon.into());
        self
    }
    pub fn group(mut self, group: impl Into<SharedString>) -> Self {
        self.group = Some(group.into());
        self
    }
    pub fn kind(mut self, kind: MenuItemKind) -> Self {
        self.kind = kind;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

fn render_item(
    id: impl Into<ElementId>,
    item: &MenuEntry,
    selected: bool,
    active: bool,
    theme: ResolvedTheme,
    focus: Option<FocusHandle>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let colors = theme.colors;
    let role = match item.kind {
        MenuItemKind::Action => gpui::Role::MenuItem,
        MenuItemKind::Checkbox => gpui::Role::MenuItemCheckBox,
        MenuItemKind::Radio => gpui::Role::MenuItemRadio,
    };
    let mut row = div()
        .id(id)
        .role(role)
        .aria_label(item.label.clone())
        .flex()
        .items_center()
        .gap(px(Spacing::SMALL))
        .w_full()
        .min_h(px(36.0))
        .px(px(Spacing::SMALL))
        .rounded_md()
        .text_color(if item.disabled {
            colors.foreground_disabled.to_gpui()
        } else {
            colors.foreground1.to_gpui()
        });
    if item.kind != MenuItemKind::Action {
        row = row.aria_toggled(if selected {
            gpui::Toggled::True
        } else {
            gpui::Toggled::False
        });
    }
    if active {
        row = row
            .bg(colors.background2.to_gpui())
            .aria_active_descendant();
    }
    if let Some(icon) = &item.icon {
        row = row.child(div().w(px(20.0)).child(icon.clone()));
    }
    let marker = match item.kind {
        MenuItemKind::Action => None,
        MenuItemKind::Checkbox => Some(if selected { "✓" } else { "□" }),
        MenuItemKind::Radio => Some(if selected { "●" } else { "○" }),
    };
    if let Some(marker) = marker {
        row = row.child(div().w(px(16.0)).child(marker));
    }
    let mut text = div()
        .flex()
        .flex_col()
        .flex_1()
        .text_size(px(14.0))
        .child(item.label.clone());
    if let Some(secondary) = &item.secondary_text {
        text = text.child(
            div()
                .text_size(px(12.0))
                .text_color(colors.foreground2.to_gpui())
                .child(secondary.clone()),
        );
    }
    row = row.child(text);
    if !item.disabled {
        row = row
            .focusable()
            .tab_stop(false)
            .hover(move |style| style.bg(colors.background2_hover.to_gpui()))
            .on_click(on_click);
        if let Some(focus) = focus {
            row = row.track_focus(&focus);
        }
    }
    row
}

fn render_group_label(group: SharedString, theme: ResolvedTheme) -> gpui::Div {
    div()
        .px(px(Spacing::SMALL))
        .py(px(Spacing::XS))
        .text_size(px(11.0))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(theme.colors.foreground2.to_gpui())
        .child(group)
}

/// MenuList is a standalone menu surface with roving active item and selectable
/// action/checkbox/radio entries.
pub struct MenuList {
    id: ElementId,
    items: Vec<MenuEntry>,
    selected: HashSet<String>,
    active: Option<usize>,
    typeahead: String,
    typeahead_updated: Option<Instant>,
    theme: ResolvedTheme,
    on_select: Option<Box<SelectListener>>,
}
impl MenuList {
    pub const KIND: super::ComponentKind = super::ComponentKind::MenuList;
    pub fn new(id: impl Into<ElementId>, items: Vec<MenuEntry>, theme: ResolvedTheme) -> Self {
        let active = items.iter().position(|item| !item.disabled);
        Self {
            id: id.into(),
            items,
            selected: HashSet::new(),
            active,
            typeahead: String::new(),
            typeahead_updated: None,
            theme,
            on_select: None,
        }
    }
    pub fn selected_values(mut self, values: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.selected = values.into_iter().map(Into::into).collect();
        self
    }
    pub fn on_item_select(
        mut self,
        listener: impl FnMut(&str, bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Box::new(listener));
        self
    }
    fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(index).filter(|item| !item.disabled) else {
            return;
        };
        self.active = Some(index);
        let value = item.value.clone();
        let selected = if item.kind == MenuItemKind::Action {
            false
        } else if item.kind == MenuItemKind::Radio {
            self.selected.clear();
            self.selected.insert(value.clone());
            true
        } else if self.selected.remove(&value) {
            false
        } else {
            self.selected.insert(value.clone());
            true
        };
        if let Some(listener) = &mut self.on_select {
            listener(&value, selected, window, cx);
        }
        cx.notify();
    }
    fn move_active(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.items.is_empty() {
            return;
        }
        let (forward, edge) = match key {
            "arrowdown" | "arrowright" => (Some(true), None),
            "arrowup" | "arrowleft" => (Some(false), None),
            "home" => (None, Some(true)),
            "end" => (None, Some(false)),
            _ => return,
        };
        let index = if let Some(first) = edge {
            if first {
                self.items.iter().position(|item| !item.disabled)
            } else {
                self.items.iter().rposition(|item| !item.disabled)
            }
        } else {
            let forward = forward.unwrap();
            let start = self
                .active
                .unwrap_or(if forward { self.items.len() - 1 } else { 0 });
            (1..=self.items.len()).find_map(|step| {
                let target = if forward {
                    (start + step) % self.items.len()
                } else {
                    (start + self.items.len() - step % self.items.len()) % self.items.len()
                };
                (!self.items[target].disabled).then_some(target)
            })
        };
        if let Some(index) = index {
            self.active = Some(index);
            cx.notify();
        }
        let _ = window;
    }
    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.to_ascii_lowercase();
        if !event.keystroke.modifiers.control
            && !event.keystroke.modifiers.platform
            && !event.keystroke.modifiers.alt
            && let Some(character) = event
                .keystroke
                .key_char
                .as_deref()
                .and_then(|text| text.chars().next())
            && !character.is_control()
            && !character.is_whitespace()
        {
            if let Some(index) = typeahead_match(
                &self.items,
                self.active,
                &mut self.typeahead,
                &mut self.typeahead_updated,
                character,
            ) {
                self.active = Some(index);
                cx.notify();
            }
            return;
        }
        if matches!(
            key.as_str(),
            "arrowdown" | "arrowup" | "arrowleft" | "arrowright" | "home" | "end"
        ) {
            self.move_active(&key, window, cx);
        }
    }
}
impl Render for MenuList {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div()
            .id(self.id.clone())
            .role(gpui::Role::Menu)
            .aria_label("Menu items")
            .flex()
            .flex_col()
            .min_w(px(180.0))
            .max_w(px(320.0))
            .p(px(Spacing::XS))
            .rounded_md()
            .border_1()
            .border_color(self.theme.colors.stroke2.to_gpui())
            .bg(self.theme.colors.background1.to_gpui())
            .shadow(crate::foundations::Elevation::Level4.gpui_shadows(&self.theme))
            .focusable()
            .tab_stop(true);
        let mut previous_group: Option<SharedString> = None;
        for index in 0..self.items.len() {
            let item = self.items[index].clone();
            if item.group != previous_group {
                if let Some(group) = item.group.clone() {
                    root = root.child(render_group_label(group.clone(), self.theme));
                }
                previous_group = item.group.clone();
            }
            let active = self.active == Some(index);
            let selected = self.selected.contains(&item.value);
            root = root.child(render_item(
                format!("{:?}-menu-item-{index}", self.id),
                &item,
                selected,
                active,
                self.theme,
                None,
                cx.listener(move |this, _, window, cx| this.choose(index, window, cx)),
            ));
        }
        root.on_key_down(
            cx.listener(|this, event: &KeyDownEvent, window, cx| this.on_key(event, window, cx)),
        )
    }
}

/// Triggered menu with controlled/uncontrolled open state and dismissal rules.
pub struct Menu {
    id: ElementId,
    trigger: SharedString,
    label: SharedString,
    items: Vec<MenuEntry>,
    open: Option<bool>,
    current_open: bool,
    active: Option<usize>,
    typeahead: String,
    typeahead_updated: Option<Instant>,
    selected: HashSet<String>,
    close_on_select: bool,
    open_on_hover: bool,
    trigger_focus: Option<FocusHandle>,
    trigger_bounds: Option<Bounds<Pixels>>,
    item_focus_handles: HashMap<usize, FocusHandle>,
    focus_active_on_render: bool,
    theme: ResolvedTheme,
    on_select: Option<Box<SelectListener>>,
    on_open_change: Option<Box<dyn FnMut(bool, &mut Window, &mut App) + 'static>>,
}
impl Menu {
    pub const KIND: super::ComponentKind = super::ComponentKind::Menu;
    pub fn new(
        id: impl Into<ElementId>,
        trigger: impl Into<SharedString>,
        items: Vec<MenuEntry>,
        theme: ResolvedTheme,
    ) -> Self {
        let active = items.iter().position(|item| !item.disabled);
        Self {
            id: id.into(),
            trigger: trigger.into(),
            label: "Menu".into(),
            items,
            open: None,
            current_open: false,
            active,
            typeahead: String::new(),
            typeahead_updated: None,
            selected: HashSet::new(),
            close_on_select: true,
            open_on_hover: false,
            trigger_focus: None,
            trigger_bounds: None,
            item_focus_handles: HashMap::new(),
            focus_active_on_render: false,
            theme,
            on_select: None,
            on_open_change: None,
        }
    }
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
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
    pub fn selected_values(mut self, values: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.selected = values.into_iter().map(Into::into).collect();
        self
    }
    pub fn close_on_select(mut self, close: bool) -> Self {
        self.close_on_select = close;
        self
    }
    pub fn open_on_hover(mut self, open_on_hover: bool) -> Self {
        self.open_on_hover = open_on_hover;
        self
    }
    pub fn on_item_select(
        mut self,
        listener: impl FnMut(&str, bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Box::new(listener));
        self
    }
    pub fn on_open_change(
        mut self,
        listener: impl FnMut(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_change = Some(Box::new(listener));
        self
    }
    /// Updates a controlled open value from the owning view.
    pub fn set_open(&mut self, open: bool) {
        self.open = Some(open);
        self.current_open = open;
    }
    fn is_open(&self) -> bool {
        self.open.unwrap_or(self.current_open)
    }
    fn change_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let old_open = self.is_open();
        if self.open.is_none() {
            self.current_open = open;
        }
        if old_open != open {
            if let Some(listener) = &mut self.on_open_change {
                listener(open, window, cx);
            }
        }
        cx.notify();
    }
    fn focus_trigger(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(focus) = &self.trigger_focus {
            window.focus(focus, cx);
        }
    }
    fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(index).filter(|item| !item.disabled) else {
            return;
        };
        self.active = Some(index);
        let value = item.value.clone();
        let selected = if item.kind == MenuItemKind::Action {
            false
        } else if item.kind == MenuItemKind::Radio {
            self.selected.clear();
            self.selected.insert(value.clone());
            true
        } else if self.selected.remove(&value) {
            false
        } else {
            self.selected.insert(value.clone());
            true
        };
        if let Some(listener) = &mut self.on_select {
            listener(&value, selected, window, cx);
        }
        if self.close_on_select && item.kind == MenuItemKind::Action {
            self.change_open(false, window, cx);
            self.focus_trigger(window, cx);
        } else {
            cx.notify();
        }
    }
    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.to_ascii_lowercase();
        if !event.keystroke.modifiers.control
            && !event.keystroke.modifiers.platform
            && !event.keystroke.modifiers.alt
            && let Some(character) = event
                .keystroke
                .key_char
                .as_deref()
                .and_then(|text| text.chars().next())
            && !character.is_control()
            && !character.is_whitespace()
        {
            if let Some(index) = typeahead_match(
                &self.items,
                self.active,
                &mut self.typeahead,
                &mut self.typeahead_updated,
                character,
            ) {
                self.active = Some(index);
                cx.notify();
            }
            return;
        }
        match key.as_str() {
            "arrowdown" => {
                if !self.is_open() {
                    self.focus_active_on_render = true;
                    self.change_open(true, window, cx);
                    return;
                }
                self.move_active(true, cx);
            }
            "arrowup" => {
                if !self.is_open() {
                    if let Some(last) = self.items.iter().rposition(|item| !item.disabled) {
                        self.active = Some(last);
                    }
                    self.focus_active_on_render = true;
                    self.change_open(true, window, cx);
                    return;
                }
                self.move_active(false, cx);
            }
            "home" => self.active = self.items.iter().position(|item| !item.disabled),
            "end" => self.active = self.items.iter().rposition(|item| !item.disabled),
            "escape" => {
                self.change_open(false, window, cx);
                self.focus_trigger(window, cx);
            }
            "tab" => self.change_open(false, window, cx),
            _ => return,
        }
        cx.notify();
    }
    fn move_active(&mut self, forward: bool, cx: &mut Context<Self>) {
        if self.items.is_empty() {
            return;
        }
        let start = self
            .active
            .unwrap_or(if forward { self.items.len() - 1 } else { 0 });
        for step in 1..=self.items.len() {
            let index = if forward {
                (start + step) % self.items.len()
            } else {
                (start + self.items.len() - step % self.items.len()) % self.items.len()
            };
            if !self.items[index].disabled {
                self.active = Some(index);
                cx.notify();
                break;
            }
        }
    }
}
impl Render for Menu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_open = self.is_open();
        let colors = self.theme.colors;
        let trigger_focus = self
            .trigger_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let mut trigger = div()
            .id("menu-trigger")
            .role(gpui::Role::Button)
            .aria_label(self.label.clone())
            .aria_expanded(is_open)
            .flex()
            .items_center()
            .gap(px(Spacing::SMALL))
            .px(px(Spacing::MEDIUM))
            .py(px(Spacing::SMALL))
            .rounded_md()
            .border_1()
            .border_color(colors.stroke1.to_gpui())
            .bg(colors.background1.to_gpui())
            .focusable()
            .tab_stop(true)
            .track_focus(&trigger_focus)
            .child(self.trigger.clone());
        trigger = if self.open_on_hover {
            trigger.on_hover(
                cx.listener(|this, hovered, window, cx| this.change_open(*hovered, window, cx)),
            )
        } else {
            trigger.on_click(cx.listener(|this, _, window, cx| {
                let opening = !this.is_open();
                this.change_open(opening, window, cx);
                if opening {
                    this.focus_active_on_render = true;
                } else {
                    this.focus_trigger(window, cx);
                }
            }))
        };
        let mut root = div().id(self.id.clone()).relative().child(trigger);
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
        if is_open && let Some(trigger_bounds) = self.trigger_bounds {
            let mut panel = div()
                .id("menu-surface")
                .w(trigger_bounds.size.width.max(px(180.0)))
                .min_w(px(180.0))
                .max_w(px(320.0))
                .flex()
                .flex_col()
                .p(px(Spacing::XS))
                .rounded_md()
                .border_1()
                .border_color(colors.stroke2.to_gpui())
                .bg(colors.background1.to_gpui())
                .shadow(crate::foundations::Elevation::Level8.gpui_shadows(&self.theme))
                .role(gpui::Role::Menu)
                .aria_label(self.label.clone());
            let mut previous_group: Option<SharedString> = None;
            for index in 0..self.items.len() {
                let item = self.items[index].clone();
                if item.group != previous_group {
                    if let Some(group) = item.group.clone() {
                        panel = panel.child(render_group_label(group.clone(), self.theme));
                    }
                    previous_group = item.group.clone();
                }
                let selected = self.selected.contains(&item.value);
                let item_focus = self
                    .item_focus_handles
                    .entry(index)
                    .or_insert_with(|| cx.focus_handle())
                    .clone();
                if self.focus_active_on_render && self.active == Some(index) {
                    window.focus(&item_focus, cx);
                    self.focus_active_on_render = false;
                }
                panel = panel.child(render_item(
                    format!("{:?}-menu-item-{index}", self.id),
                    &item,
                    selected,
                    self.active == Some(index),
                    self.theme,
                    Some(item_focus),
                    cx.listener(move |this, _, window, cx| this.choose(index, window, cx)),
                ));
            }
            root = root
                .child(
                    deferred(
                        anchored()
                            .attach(trigger_bounds, Anchor::BottomLeft)
                            .anchor(Anchor::TopLeft)
                            .offset(point(px(0.0), px(Spacing::XS)))
                            .child(panel),
                    )
                    .with_priority(2),
                )
                .on_mouse_down_out(
                    cx.listener(|this, _, window, cx| this.change_open(false, window, cx)),
                );
        }
        root.on_key_down(
            cx.listener(|this, event: &KeyDownEvent, window, cx| this.key(event, window, cx)),
        )
    }
}

fn typeahead_match(
    items: &[MenuEntry],
    active: Option<usize>,
    typed: &mut String,
    updated: &mut Option<Instant>,
    character: char,
) -> Option<usize> {
    if updated.is_some_and(|time| time.elapsed() > Duration::from_millis(500)) {
        typed.clear();
    }
    typed.extend(character.to_lowercase());
    *updated = Some(Instant::now());
    let repeated = typed.chars().all(|ch| ch.eq_ignore_ascii_case(&character));
    let query = if repeated {
        character.to_lowercase().to_string()
    } else {
        typed.clone()
    };
    let start = if repeated && typed.chars().count() > 1 {
        active.map_or(0, |index| (index + 1) % items.len().max(1))
    } else {
        0
    };
    (0..items.len())
        .map(|offset| (start + offset) % items.len().max(1))
        .find(|index| {
            !items[*index].disabled
                && items[*index]
                    .label
                    .to_string()
                    .to_lowercase()
                    .starts_with(&query)
        })
}
