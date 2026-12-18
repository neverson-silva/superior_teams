//! Hierarchical navigation with expandable sections and route callbacks.

use gpui::prelude::*;
use gpui::{
    App, ClickEvent, Context, ElementId, FocusHandle, KeyDownEvent, KeyboardButton, Render,
    SharedString, Window, div, px,
};
use std::{cell::RefCell, collections::HashMap, collections::HashSet};

use crate::{ResolvedTheme, foundations::Spacing};

type NavigateListener = dyn FnMut(&str, Option<&str>, &mut Window, &mut App) + 'static;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavItem {
    pub value: String,
    pub label: SharedString,
    pub href: Option<String>,
    pub icon: Option<SharedString>,
    pub disabled: bool,
    pub children: Vec<NavItem>,
}
impl NavItem {
    pub fn new(value: impl Into<String>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            href: None,
            icon: None,
            disabled: false,
            children: Vec::new(),
        }
    }
    pub fn href(mut self, href: impl Into<String>) -> Self {
        self.href = Some(href.into());
        self
    }
    pub fn icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = Some(icon.into());
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn children(mut self, children: impl IntoIterator<Item = NavItem>) -> Self {
        self.children = children.into_iter().collect();
        self
    }
}

/// Navigation tree with expansion, selection, links, and keyboard movement.
pub struct Nav {
    id: ElementId,
    label: SharedString,
    items: Vec<NavItem>,
    selected_value: Option<String>,
    current_value: Option<String>,
    expanded_values: HashSet<String>,
    active_value: Option<String>,
    focus_handles: RefCell<HashMap<String, FocusHandle>>,
    collapsed: bool,
    theme: ResolvedTheme,
    on_navigate: Option<Box<NavigateListener>>,
}
impl Nav {
    pub const KIND: super::ComponentKind = super::ComponentKind::Nav;
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        items: Vec<NavItem>,
        theme: ResolvedTheme,
    ) -> Self {
        let active_value = first_enabled(&items);
        Self {
            id: id.into(),
            label: label.into(),
            items,
            selected_value: None,
            current_value: None,
            expanded_values: HashSet::new(),
            active_value,
            focus_handles: RefCell::new(HashMap::new()),
            collapsed: false,
            theme,
            on_navigate: None,
        }
    }
    pub fn selected_value(mut self, value: impl Into<String>) -> Self {
        let value = value.into();
        self.current_value = Some(value.clone());
        self.selected_value = Some(value.clone());
        self.active_value = Some(value);
        self
    }
    pub fn default_selected_value(mut self, value: impl Into<String>) -> Self {
        let value = value.into();
        self.current_value = Some(value.clone());
        self.active_value = Some(value);
        self
    }
    pub fn expanded_values(mut self, values: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.expanded_values = values.into_iter().map(Into::into).collect();
        self
    }
    pub fn collapsed(mut self, collapsed: bool) -> Self {
        self.collapsed = collapsed;
        self
    }
    pub fn on_navigate(
        mut self,
        listener: impl FnMut(&str, Option<&str>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_navigate = Some(Box::new(listener));
        self
    }
    /// Updates a controlled route selection from the owning view.
    pub fn set_selected_value(&mut self, value: impl Into<String>) {
        let value = value.into();
        self.selected_value = Some(value.clone());
        self.current_value = Some(value.clone());
        self.active_value = Some(value);
    }
    fn selected(&self) -> Option<&str> {
        self.selected_value
            .as_deref()
            .or(self.current_value.as_deref())
    }
    fn is_expanded(&self, value: &str) -> bool {
        self.expanded_values.contains(value)
    }
    fn toggle(&mut self, value: &str, cx: &mut Context<Self>) {
        if !self.expanded_values.insert(value.to_owned()) {
            self.expanded_values.remove(value);
        }
        cx.notify();
    }
    fn select(
        &mut self,
        value: &str,
        href: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active_value = Some(value.to_owned());
        if self.selected_value.is_none() {
            self.current_value = Some(value.to_owned());
        }
        if let Some(listener) = &mut self.on_navigate {
            listener(value, href, window, cx);
        }
        cx.notify();
    }
    fn visible_items(&self) -> Vec<(String, Option<String>, bool)> {
        fn collect(
            items: &[NavItem],
            expanded: &HashSet<String>,
            out: &mut Vec<(String, Option<String>, bool)>,
        ) {
            for item in items {
                out.push((
                    item.value.clone(),
                    item.children.first().map(|_| item.value.clone()),
                    item.disabled,
                ));
                if !item.children.is_empty() && expanded.contains(&item.value) {
                    collect(&item.children, expanded, out);
                }
            }
        }
        let mut out = Vec::new();
        collect(&self.items, &self.expanded_values, &mut out);
        out
    }
    fn handle_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.visible_items();
        if items.is_empty() {
            return;
        }
        let key = key.to_ascii_lowercase();
        let active = self
            .active_value
            .as_ref()
            .and_then(|value| items.iter().position(|item| &item.0 == value))
            .unwrap_or(0);
        match key.as_str() {
            "arrowdown" | "arrowup" => {
                let forward = key == "arrowdown";
                for step in 1..=items.len() {
                    let index = if forward {
                        (active + step) % items.len()
                    } else {
                        (active + items.len() - step % items.len()) % items.len()
                    };
                    if !items[index].2 {
                        self.active_value = Some(items[index].0.clone());
                        break;
                    }
                }
            }
            "home" => {
                self.active_value = items.iter().find(|item| !item.2).map(|item| item.0.clone())
            }
            "end" => {
                self.active_value = items
                    .iter()
                    .rev()
                    .find(|item| !item.2)
                    .map(|item| item.0.clone())
            }
            "arrowright" => {
                if let Some((value, has_children, _)) = items.get(active) {
                    if has_children.is_some() {
                        self.expanded_values.insert(value.clone());
                    }
                }
            }
            "arrowleft" => {
                if let Some((value, _, _)) = items.get(active) {
                    if !self.expanded_values.remove(value) {
                        if let Some(parent) = find_parent(&self.items, value) {
                            self.active_value = Some(parent);
                        }
                    }
                }
            }
            _ => return,
        }
        let focus_handle = self
            .active_value
            .as_ref()
            .and_then(|value| self.focus_handles.borrow().get(value).cloned());
        if let Some(focus_handle) = focus_handle {
            window.focus(&focus_handle, cx);
        }
        cx.notify();
    }
}

fn find_parent(items: &[NavItem], value: &str) -> Option<String> {
    for item in items {
        if item.children.iter().any(|child| child.value == value) {
            return Some(item.value.clone());
        }
        if let Some(parent) = find_parent(&item.children, value) {
            return Some(parent);
        }
    }
    None
}

fn first_enabled(items: &[NavItem]) -> Option<String> {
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

fn render_nav_items(
    items: &[NavItem],
    depth: usize,
    nav: &Nav,
    cx: &mut Context<Nav>,
) -> gpui::Div {
    let colors = nav.theme.colors;
    let selected = nav.selected().map(str::to_owned);
    let mut container = div().flex().flex_col().gap(px(Spacing::XXS));
    for (index, item) in items.iter().enumerate() {
        let item = item.clone();
        let is_selected = selected.as_deref() == Some(item.value.as_str());
        let expanded = nav.is_expanded(&item.value);
        let mut row = div()
            .id(format!("nav-depth-{depth}-item-{index}"))
            .role(if item.href.is_some() {
                gpui::Role::Link
            } else {
                gpui::Role::Button
            })
            .aria_label(item.label.clone())
            .aria_selected(is_selected)
            .aria_expanded(!item.children.is_empty() && expanded)
            .flex()
            .items_center()
            .gap(px(Spacing::SMALL))
            .min_h(px(36.0))
            .pl(px(Spacing::SMALL + depth as f32 * 16.0))
            .pr(px(Spacing::SMALL))
            .rounded_md()
            .text_color(if item.disabled {
                colors.foreground_disabled.to_gpui()
            } else {
                colors.foreground1.to_gpui()
            });
        if is_selected {
            row = row.bg(colors.background1_selected.to_gpui());
        } else if nav.active_value.as_deref() == Some(item.value.as_str()) {
            row = row.bg(colors.background2.to_gpui());
        }
        if let Some(icon) = item.icon.clone() {
            row = row.child(div().w(px(20.0)).child(icon));
        }
        if !nav.collapsed {
            row = row.child(div().flex_1().child(item.label.clone()));
        }
        if !item.children.is_empty() {
            let icon = if expanded { "⌄" } else { "›" };
            let toggle_value = item.value.clone();
            row = row.child(
                div()
                    .id(format!("nav-toggle-{}", item.value))
                    .role(gpui::Role::Button)
                    .aria_label(format!(
                        "{} sections",
                        if expanded { "Collapse" } else { "Expand" }
                    ))
                    .child(icon)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle(&toggle_value, cx)
                    })),
            );
        }
        if !item.disabled {
            let value = item.value.clone();
            let href = item.href.clone();
            let is_link = href.is_some();
            let focus_handle = nav
                .focus_handles
                .borrow_mut()
                .entry(value.clone())
                .or_insert_with(|| cx.focus_handle())
                .clone();
            row = row
                .focusable()
                .tab_stop(nav.active_value.as_deref() == Some(value.as_str()))
                .track_focus(&focus_handle)
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    if is_link
                        && matches!(event, ClickEvent::Keyboard(click) if click.button == KeyboardButton::Space)
                    {
                        return;
                    }
                    this.select(&value, href.as_deref(), window, cx)
                }));
        }
        container = container.child(row);
        if !item.children.is_empty() && expanded {
            container = container.child(render_nav_items(&item.children, depth + 1, nav, cx));
        }
    }
    container
}

impl Render for Nav {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div()
            .id(self.id.clone())
            .role(gpui::Role::Navigation)
            .aria_label(self.label.clone())
            .flex()
            .flex_col()
            .gap(px(Spacing::XS))
            .min_w(px(if self.collapsed { 48.0 } else { 220.0 }))
            .p(px(Spacing::XS));
        root = root.child(render_nav_items(&self.items, 0, self, cx));
        root.on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            this.handle_key(&event.keystroke.key, window, cx)
        }))
    }
}
