//! Compound, menu, and split button implementations. Menu buttons retain the
//! trigger, menu, active item and open state in GPUI rather than delegating to
//! a generic catalog surface.

use gpui::prelude::*;
use gpui::{
    Anchor, AnyElement, App, Bounds, ClickEvent, Context, ElementId, FocusHandle, KeyDownEvent,
    Pixels, Render, SharedString, Window, anchored, canvas, deferred, div, point, px,
};
use std::time::{Duration, Instant};

use crate::{Color, ResolvedTheme, foundations::Spacing};

use super::{ButtonAppearance, ButtonShape, ButtonSize};

type ClickListener = dyn FnMut(&ClickEvent, &mut Window, &mut App) + 'static;
type ItemListener = dyn FnMut(&str, &mut Window, &mut App) + 'static;
type OpenListener = dyn FnMut(bool, &mut Window, &mut App) + 'static;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuButtonItem {
    pub value: String,
    pub label: SharedString,
    pub disabled: bool,
}

impl MenuButtonItem {
    pub fn new(value: impl Into<String>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            disabled: false,
        }
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

pub struct CompoundButton {
    id: ElementId,
    label: SharedString,
    secondary: Option<SharedString>,
    icon: Option<SharedString>,
    icon_after: bool,
    appearance: ButtonAppearance,
    size: ButtonSize,
    disabled: bool,
    disabled_focusable: bool,
    theme: ResolvedTheme,
    on_click: Option<Box<ClickListener>>,
}

impl CompoundButton {
    pub const KIND: super::ComponentKind = super::ComponentKind::CompoundButton;
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            secondary: None,
            icon: None,
            icon_after: false,
            appearance: ButtonAppearance::Secondary,
            size: ButtonSize::Medium,
            disabled: false,
            disabled_focusable: false,
            theme,
            on_click: None,
        }
    }
    pub fn secondary_content(mut self, text: impl Into<SharedString>) -> Self {
        self.secondary = Some(text.into());
        self
    }
    pub fn icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = Some(icon.into());
        self
    }
    pub fn icon_after(mut self, after: bool) -> Self {
        self.icon_after = after;
        self
    }
    pub fn appearance(mut self, appearance: ButtonAppearance) -> Self {
        self.appearance = appearance;
        self
    }
    pub fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn disabled_focusable(mut self, value: bool) -> Self {
        self.disabled_focusable = value;
        self
    }
    pub fn on_click(
        mut self,
        listener: impl FnMut(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(listener));
        self
    }
}

impl Render for CompoundButton {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let paint = button_paint(self.appearance, self.disabled, self.theme);
        let (height, padding, font) = button_metrics(self.size);
        let mut root = div()
            .id(self.id.clone())
            .role(gpui::Role::Button)
            .aria_label(self.label.clone())
            .flex()
            .items_center()
            .gap(px(Spacing::SMALL))
            .min_h(px(height))
            .px(px(padding))
            .py(px(Spacing::XS))
            .rounded_md()
            .border_1()
            .border_color(paint.border.to_gpui())
            .bg(paint.background.to_gpui())
            .text_color(paint.foreground.to_gpui())
            .text_size(px(font))
            .font_weight(gpui::FontWeight::MEDIUM);
        let mut content = div().flex().flex_col().items_start().gap(px(2.0));
        content = content.child(div().text_size(px(font)).child(self.label.clone()));
        if let Some(secondary) = &self.secondary {
            content = content.child(
                div()
                    .text_size(px((font - 2.0).max(10.0)))
                    .text_color(paint.secondary.to_gpui())
                    .child(secondary.clone()),
            );
        }
        if let Some(icon) = &self.icon {
            let icon = div()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(font + 2.0))
                .child(icon.clone());
            root = if self.icon_after {
                root.child(content).child(icon)
            } else {
                root.child(icon).child(content)
            };
        } else {
            root = root.child(content);
        }
        if !self.disabled || self.disabled_focusable {
            root = root
                .focusable()
                .tab_stop(true)
                .focus_visible(move |style| style.border_2().border_color(paint.focus.to_gpui()));
        }
        if !self.disabled {
            root = root
                .hover(move |style| style.bg(paint.hover.to_gpui()))
                .active(move |style| style.bg(paint.pressed.to_gpui()));
            if self.on_click.is_some() {
                root = root.on_click(cx.listener(|this, event, window, cx| {
                    if let Some(listener) = &mut this.on_click {
                        listener(event, window, cx);
                    }
                }));
            }
        } else {
            root = root.opacity(0.6);
        }
        root
    }
}

pub struct MenuButton {
    id: ElementId,
    label: SharedString,
    items: Vec<MenuButtonItem>,
    open: Option<bool>,
    current_open: bool,
    active: Option<usize>,
    typeahead: String,
    typeahead_updated: Option<Instant>,
    appearance: ButtonAppearance,
    size: ButtonSize,
    shape: ButtonShape,
    icon: Option<Box<dyn Fn() -> AnyElement>>,
    icon_after: bool,
    menu_icon: Option<Box<dyn Fn() -> AnyElement>>,
    disabled: bool,
    disabled_focusable: bool,
    trigger_focus: Option<FocusHandle>,
    trigger_bounds: Option<Bounds<Pixels>>,
    menu_focus: Option<FocusHandle>,
    focus_active_on_render: bool,
    theme: ResolvedTheme,
    on_click: Option<Box<ClickListener>>,
    on_select: Option<Box<ItemListener>>,
    on_open_change: Option<Box<OpenListener>>,
}

impl MenuButton {
    pub const KIND: super::ComponentKind = super::ComponentKind::MenuButton;
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            items: Vec::new(),
            open: None,
            current_open: false,
            active: None,
            typeahead: String::new(),
            typeahead_updated: None,
            appearance: ButtonAppearance::Secondary,
            size: ButtonSize::Medium,
            shape: ButtonShape::Rounded,
            icon: None,
            icon_after: false,
            menu_icon: None,
            disabled: false,
            disabled_focusable: false,
            trigger_focus: None,
            trigger_bounds: None,
            menu_focus: None,
            focus_active_on_render: false,
            theme,
            on_click: None,
            on_select: None,
            on_open_change: None,
        }
    }
    pub fn item(mut self, item: MenuButtonItem) -> Self {
        self.items.push(item);
        self
    }
    pub fn items(mut self, items: impl IntoIterator<Item = MenuButtonItem>) -> Self {
        self.items.extend(items);
        self
    }
    pub fn appearance(mut self, appearance: ButtonAppearance) -> Self {
        self.appearance = appearance;
        self
    }
    pub fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }
    pub fn shape(mut self, shape: ButtonShape) -> Self {
        self.shape = shape;
        self
    }
    pub fn icon(mut self, icon: impl Into<SharedString>) -> Self {
        let icon = icon.into();
        self.icon = Some(Box::new(move || {
            div().child(icon.clone()).into_any_element()
        }));
        self
    }
    pub fn icon_view(mut self, render: impl Fn() -> AnyElement + 'static) -> Self {
        self.icon = Some(Box::new(render));
        self
    }
    pub fn icon_after(mut self, after: bool) -> Self {
        self.icon_after = after;
        self
    }
    pub fn menu_icon(mut self, icon: impl Into<SharedString>) -> Self {
        let icon = icon.into();
        self.menu_icon = Some(Box::new(move || {
            div().child(icon.clone()).into_any_element()
        }));
        self
    }
    pub fn menu_icon_view(mut self, render: impl Fn() -> AnyElement + 'static) -> Self {
        self.menu_icon = Some(Box::new(render));
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn disabled_focusable(mut self, disabled_focusable: bool) -> Self {
        self.disabled_focusable = disabled_focusable;
        self
    }
    pub fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self.current_open = open;
        self.active = open
            .then(|| self.items.iter().position(|item| !item.disabled))
            .flatten();
        self.focus_active_on_render = open;
        self
    }
    pub fn default_open(mut self, open: bool) -> Self {
        self.current_open = open;
        self.active = open
            .then(|| self.items.iter().position(|item| !item.disabled))
            .flatten();
        self.focus_active_on_render = open;
        self
    }
    pub fn on_click(
        mut self,
        listener: impl FnMut(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(listener));
        self
    }
    pub fn on_select(
        mut self,
        listener: impl FnMut(&str, &mut Window, &mut App) + 'static,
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

    pub fn set_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.open = Some(open);
        self.current_open = open;
        self.active = open
            .then(|| self.items.iter().position(|item| !item.disabled))
            .flatten();
        self.focus_active_on_render = open;
        cx.notify();
    }
    fn is_open(&self) -> bool {
        self.open.unwrap_or(self.current_open)
    }
    fn change_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let old_open = self.is_open();
        if self.open.is_none() {
            self.current_open = open;
        }
        if open {
            self.active = self.items.iter().position(|item| !item.disabled);
            self.focus_active_on_render = true;
        } else {
            self.focus_active_on_render = false;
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
    fn move_active(&mut self, forward: bool) {
        if self.items.is_empty() {
            self.active = None;
            return;
        }
        let start = self
            .active
            .unwrap_or(if forward { self.items.len() - 1 } else { 0 });
        for step in 1..=self.items.len() {
            let index = if forward {
                (start + step) % self.items.len()
            } else {
                (start + self.items.len() - (step % self.items.len())) % self.items.len()
            };
            if !self.items[index].disabled {
                self.active = Some(index);
                return;
            }
        }
        self.active = None;
    }
    fn activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(index).filter(|item| !item.disabled) else {
            return;
        };
        let value = item.value.clone();
        if let Some(listener) = &mut self.on_select {
            listener(&value, window, cx);
        }
        self.change_open(false, window, cx);
        self.focus_trigger(window, cx);
    }
    fn handle_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled {
            return;
        }
        if self.is_open()
            && !event.keystroke.modifiers.control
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
            if let Some(index) = menu_button_typeahead(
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
        let key = event.keystroke.key.as_str();
        match key.to_ascii_lowercase().as_str() {
            "arrowdown" | "down" => {
                if !self.is_open() {
                    self.change_open(true, window, cx);
                } else {
                    self.move_active(true);
                    cx.notify();
                }
            }
            "arrowup" | "up" => {
                if !self.is_open() {
                    self.change_open(true, window, cx);
                    self.active = self.items.iter().rposition(|item| !item.disabled);
                    self.focus_active_on_render = true;
                    cx.notify();
                } else {
                    self.move_active(false);
                    cx.notify();
                }
            }
            "home" if self.is_open() => {
                self.active = self.items.iter().position(|item| !item.disabled);
                cx.notify();
            }
            "end" if self.is_open() => {
                self.active = self.items.iter().rposition(|item| !item.disabled);
                cx.notify();
            }
            "escape" if self.is_open() => {
                self.change_open(false, window, cx);
                self.focus_trigger(window, cx);
            }
            "tab" if self.is_open() => {
                self.change_open(false, window, cx);
            }
            _ => {}
        }
    }
}

fn menu_button_typeahead(
    items: &[MenuButtonItem],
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

impl Render for MenuButton {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let paint = button_paint(self.appearance, self.disabled, self.theme);
        let (height, padding, font) = button_metrics(self.size);
        let is_open = self.is_open();
        let trigger_focus = self
            .trigger_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let mut trigger = div()
            .id(self.id.clone())
            .role(gpui::Role::Button)
            .aria_label(self.label.clone())
            .aria_expanded(is_open)
            .flex()
            .items_center()
            .justify_center()
            .gap(px(Spacing::SMALL))
            .h(px(height))
            .px(px(padding))
            .border_1()
            .border_color(paint.border.to_gpui())
            .bg(paint.background.to_gpui())
            .text_color(paint.foreground.to_gpui())
            .text_size(px(font))
            .font_weight(gpui::FontWeight::MEDIUM)
            .track_focus(&trigger_focus);
        trigger = match self.shape {
            ButtonShape::Rounded => trigger.rounded_md(),
            ButtonShape::Circular => trigger.rounded_full(),
            ButtonShape::Square => trigger.rounded_none(),
        };
        let menu_icon = self
            .menu_icon
            .as_ref()
            .map(|render| render())
            .unwrap_or_else(|| div().child("⌄").into_any_element());
        if let Some(render_icon) = self.icon.as_ref() {
            let icon = render_icon();
            trigger = if self.icon_after {
                trigger
                    .child(self.label.clone())
                    .child(icon)
                    .child(menu_icon)
            } else {
                trigger
                    .child(icon)
                    .child(self.label.clone())
                    .child(menu_icon)
            };
        } else {
            trigger = trigger.child(self.label.clone()).child(menu_icon);
        }
        if !self.disabled || self.disabled_focusable {
            trigger = trigger
                .focusable()
                .tab_stop(true)
                .focus_visible(move |style| style.border_2().border_color(paint.focus.to_gpui()));
        }
        if !self.disabled {
            trigger = trigger
                .hover(move |style| style.bg(paint.hover.to_gpui()))
                .active(move |style| style.bg(paint.pressed.to_gpui()))
                .on_click(cx.listener(|this, event, window, cx| {
                    if let Some(listener) = &mut this.on_click {
                        listener(event, window, cx);
                    }
                    this.change_open(!this.is_open(), window, cx);
                }))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    this.handle_key(event, window, cx)
                }));
        } else {
            trigger = trigger.opacity(0.6);
            if self.disabled_focusable {
                trigger =
                    trigger.on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        this.handle_key(event, window, cx)
                    }));
            }
        }
        let mut root = div()
            .id(format!("{:?}-menu-root", self.id))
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
        if is_open && let Some(trigger_bounds) = self.trigger_bounds {
            let colors = self.theme.colors;
            let menu_focus = self
                .menu_focus
                .get_or_insert_with(|| cx.focus_handle())
                .clone();
            let mut menu = div()
                .id("fluent-menu-button-menu")
                .min_w(px(180.0))
                .w(trigger_bounds.size.width.max(px(180.0)))
                .min_w(px(180.0))
                .max_h(px(320.0))
                .overflow_y_scroll()
                .p(px(Spacing::XS))
                .flex()
                .flex_col()
                .rounded_md()
                .border_1()
                .border_color(colors.stroke2.to_gpui())
                .bg(colors.background1.to_gpui())
                .shadow(crate::foundations::Elevation::Level8.gpui_shadows(&self.theme))
                .role(gpui::Role::Menu)
                .aria_label("Actions")
                .focusable()
                .tab_stop(true)
                .track_focus(&menu_focus);
            if self.focus_active_on_render {
                window.focus(&menu_focus, cx);
                self.focus_active_on_render = false;
            }
            for index in 0..self.items.len() {
                let item = self.items[index].clone();
                let active = self.active == Some(index);
                let mut row = div()
                    .id(format!("fluent-menu-button-item-{index}"))
                    .role(gpui::Role::MenuItem)
                    .flex()
                    .items_center()
                    .w_full()
                    .min_h(px(32.0))
                    .px(px(Spacing::SMALL))
                    .rounded_sm()
                    .text_color(if item.disabled {
                        colors.foreground_disabled.to_gpui()
                    } else {
                        colors.foreground1.to_gpui()
                    })
                    .bg(if active {
                        colors.background2.to_gpui()
                    } else {
                        colors.background1.to_gpui()
                    })
                    .child(item.label.clone());
                if active {
                    row = row.aria_active_descendant();
                }
                if !item.disabled {
                    row = row.focusable().tab_stop(false).on_click(
                        cx.listener(move |this, _, window, cx| this.activate(index, window, cx)),
                    );
                }
                menu = menu.child(row);
            }
            root = root
                .child(
                    deferred(
                        anchored()
                            .attach(trigger_bounds, Anchor::BottomLeft)
                            .anchor(Anchor::TopLeft)
                            .offset(point(px(0.0), px(2.0)))
                            .child(menu),
                    )
                    .with_priority(2),
                )
                .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                    this.change_open(false, window, cx);
                }))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    this.handle_key(event, window, cx)
                }));
        }
        root
    }
}

pub struct SplitButton {
    id: ElementId,
    label: SharedString,
    items: Vec<MenuButtonItem>,
    open: Option<bool>,
    current_open: bool,
    active: Option<usize>,
    typeahead: String,
    typeahead_updated: Option<Instant>,
    appearance: ButtonAppearance,
    size: ButtonSize,
    shape: ButtonShape,
    icon: Option<Box<dyn Fn() -> AnyElement>>,
    icon_after: bool,
    menu_icon: Option<Box<dyn Fn() -> AnyElement>>,
    disabled: bool,
    disabled_focusable: bool,
    trigger_focus: Option<FocusHandle>,
    trigger_bounds: Option<Bounds<Pixels>>,
    menu_focus: Option<FocusHandle>,
    focus_active_on_render: bool,
    theme: ResolvedTheme,
    on_click: Option<Box<ClickListener>>,
    on_select: Option<Box<ItemListener>>,
    on_open_change: Option<Box<OpenListener>>,
}

impl SplitButton {
    pub const KIND: super::ComponentKind = super::ComponentKind::SplitButton;
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            items: Vec::new(),
            open: None,
            current_open: false,
            active: None,
            typeahead: String::new(),
            typeahead_updated: None,
            appearance: ButtonAppearance::Secondary,
            size: ButtonSize::Medium,
            shape: ButtonShape::Rounded,
            icon: None,
            icon_after: false,
            menu_icon: None,
            disabled: false,
            disabled_focusable: false,
            trigger_focus: None,
            trigger_bounds: None,
            menu_focus: None,
            focus_active_on_render: false,
            theme,
            on_click: None,
            on_select: None,
            on_open_change: None,
        }
    }
    pub fn item(mut self, item: MenuButtonItem) -> Self {
        self.items.push(item);
        self
    }
    pub fn items(mut self, items: impl IntoIterator<Item = MenuButtonItem>) -> Self {
        self.items.extend(items);
        self
    }
    pub fn appearance(mut self, appearance: ButtonAppearance) -> Self {
        self.appearance = appearance;
        self
    }
    pub fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }
    pub fn shape(mut self, shape: ButtonShape) -> Self {
        self.shape = shape;
        self
    }
    pub fn icon(mut self, icon: impl Into<SharedString>) -> Self {
        let icon = icon.into();
        self.icon = Some(Box::new(move || {
            div().child(icon.clone()).into_any_element()
        }));
        self
    }
    pub fn icon_view(mut self, render: impl Fn() -> AnyElement + 'static) -> Self {
        self.icon = Some(Box::new(render));
        self
    }
    pub fn icon_after(mut self, after: bool) -> Self {
        self.icon_after = after;
        self
    }
    pub fn menu_icon(mut self, icon: impl Into<SharedString>) -> Self {
        let icon = icon.into();
        self.menu_icon = Some(Box::new(move || {
            div().child(icon.clone()).into_any_element()
        }));
        self
    }
    pub fn menu_icon_view(mut self, render: impl Fn() -> AnyElement + 'static) -> Self {
        self.menu_icon = Some(Box::new(render));
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn disabled_focusable(mut self, value: bool) -> Self {
        self.disabled_focusable = value;
        self
    }
    pub fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self.current_open = open;
        self.active = open
            .then(|| self.items.iter().position(|item| !item.disabled))
            .flatten();
        self.focus_active_on_render = open;
        self
    }
    pub fn default_open(mut self, open: bool) -> Self {
        self.current_open = open;
        self.active = open
            .then(|| self.items.iter().position(|item| !item.disabled))
            .flatten();
        self.focus_active_on_render = open;
        self
    }
    pub fn on_click(
        mut self,
        listener: impl FnMut(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(listener));
        self
    }
    pub fn on_select(
        mut self,
        listener: impl FnMut(&str, &mut Window, &mut App) + 'static,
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
    pub fn set_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.open = Some(open);
        self.current_open = open;
        self.active = open
            .then(|| self.items.iter().position(|item| !item.disabled))
            .flatten();
        self.focus_active_on_render = open;
        cx.notify();
    }
    fn is_open(&self) -> bool {
        self.open.unwrap_or(self.current_open)
    }
    fn change_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let old_open = self.is_open();
        if self.open.is_none() {
            self.current_open = open;
        }
        if open {
            self.active = self.items.iter().position(|item| !item.disabled);
            self.focus_active_on_render = true;
        } else {
            self.focus_active_on_render = false;
        }
        if old_open != open
            && let Some(listener) = &mut self.on_open_change
        {
            listener(open, window, cx);
        }
        cx.notify();
    }
    fn move_active(&mut self, forward: bool) {
        if self.items.is_empty() {
            self.active = None;
            return;
        }
        let start = self
            .active
            .unwrap_or(if forward { self.items.len() - 1 } else { 0 });
        for step in 1..=self.items.len() {
            let index = if forward {
                (start + step) % self.items.len()
            } else {
                (start + self.items.len() - (step % self.items.len())) % self.items.len()
            };
            if !self.items[index].disabled {
                self.active = Some(index);
                return;
            }
        }
        self.active = None;
    }
    fn activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(item) = self.items.get(index).filter(|item| !item.disabled) {
            let value = item.value.clone();
            if let Some(listener) = &mut self.on_select {
                listener(&value, window, cx);
            }
            self.change_open(false, window, cx);
            if let Some(focus) = &self.trigger_focus {
                window.focus(focus, cx);
            }
        }
    }
    fn handle_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled {
            return;
        }
        if self.is_open()
            && !event.keystroke.modifiers.control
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
            if let Some(index) = menu_button_typeahead(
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
        match event.keystroke.key.to_ascii_lowercase().as_str() {
            "arrowdown" | "down" => {
                if !self.is_open() {
                    self.change_open(true, window, cx);
                } else {
                    self.move_active(true);
                    cx.notify();
                }
            }
            "arrowup" | "up" => {
                if !self.is_open() {
                    self.change_open(true, window, cx);
                    self.active = self.items.iter().rposition(|item| !item.disabled);
                    self.focus_active_on_render = true;
                    cx.notify();
                } else {
                    self.move_active(false);
                    cx.notify();
                }
            }
            "home" if self.is_open() => {
                self.active = self.items.iter().position(|item| !item.disabled);
                cx.notify();
            }
            "end" if self.is_open() => {
                self.active = self.items.iter().rposition(|item| !item.disabled);
                cx.notify();
            }
            "escape" if self.is_open() => {
                self.change_open(false, window, cx);
                if let Some(focus) = &self.trigger_focus {
                    window.focus(focus, cx);
                }
            }
            "tab" if self.is_open() => self.change_open(false, window, cx),
            _ => {}
        }
    }
}

impl Render for SplitButton {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let paint = button_paint(self.appearance, self.disabled, self.theme);
        let (height, padding, font) = button_metrics(self.size);
        let is_open = self.is_open();
        let trigger_focus = self
            .trigger_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let mut primary = div()
            .id(format!("{:?}-primary", self.id))
            .role(gpui::Role::Button)
            .aria_label(self.label.clone())
            .flex()
            .items_center()
            .justify_center()
            .h(px(height))
            .px(px(padding))
            .border_1()
            .border_color(paint.border.to_gpui())
            .bg(paint.background.to_gpui())
            .text_color(paint.foreground.to_gpui())
            .text_size(px(font))
            .font_weight(gpui::FontWeight::MEDIUM);
        primary = match self.shape {
            ButtonShape::Rounded => primary.rounded_l_md(),
            ButtonShape::Circular => primary.rounded_full(),
            ButtonShape::Square => primary.rounded_none(),
        };
        if let Some(render_icon) = self.icon.as_ref() {
            let icon = render_icon();
            primary = if self.icon_after {
                primary.child(self.label.clone()).child(icon)
            } else {
                primary.child(icon).child(self.label.clone())
            };
        } else {
            primary = primary.child(self.label.clone());
        }
        let mut trigger = div()
            .id(format!("{:?}-menu", self.id))
            .role(gpui::Role::Button)
            .aria_label(self.label.clone())
            .aria_expanded(is_open)
            .flex()
            .items_center()
            .justify_center()
            .size(px(height))
            .border_1()
            .border_color(paint.border.to_gpui())
            .bg(paint.background.to_gpui())
            .text_color(paint.foreground.to_gpui())
            .text_size(px(font))
            .track_focus(&trigger_focus);
        trigger = match self.shape {
            ButtonShape::Rounded => trigger.rounded_r_md(),
            ButtonShape::Circular => trigger.rounded_full(),
            ButtonShape::Square => trigger.rounded_none(),
        };
        let menu_icon = self
            .menu_icon
            .as_ref()
            .map(|render| render())
            .unwrap_or_else(|| div().child("⌄").into_any_element());
        trigger = trigger.child(menu_icon);
        if !self.disabled || self.disabled_focusable {
            primary = primary
                .focusable()
                .tab_stop(true)
                .focus_visible(move |style| style.border_2().border_color(paint.focus.to_gpui()));
            trigger = trigger
                .focusable()
                .tab_stop(true)
                .focus_visible(move |style| style.border_2().border_color(paint.focus.to_gpui()));
        }
        if !self.disabled {
            primary = primary
                .hover(move |style| style.bg(paint.hover.to_gpui()))
                .active(move |style| style.bg(paint.pressed.to_gpui()))
                .on_click(cx.listener(|this, event, window, cx| {
                    if let Some(listener) = &mut this.on_click {
                        listener(event, window, cx);
                    }
                }));
            trigger =
                trigger
                    .hover(move |style| style.bg(paint.hover.to_gpui()))
                    .active(move |style| style.bg(paint.pressed.to_gpui()))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.change_open(!this.is_open(), window, cx)
                    }))
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        this.handle_key(event, window, cx)
                    }));
        } else {
            primary = primary.opacity(0.6);
            trigger = trigger.opacity(0.6);
            if self.disabled_focusable {
                trigger =
                    trigger.on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        this.handle_key(event, window, cx)
                    }));
            }
        }
        let mut root = div()
            .id(format!("{:?}-root", self.id))
            .relative()
            .flex()
            .items_start()
            .child(primary)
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
        if is_open && let Some(trigger_bounds) = self.trigger_bounds {
            let colors = self.theme.colors;
            let menu_focus = self
                .menu_focus
                .get_or_insert_with(|| cx.focus_handle())
                .clone();
            let mut menu = div()
                .id("fluent-split-button-menu")
                .w(trigger_bounds.size.width.max(px(180.0)))
                .min_w(px(180.0))
                .p(px(Spacing::XS))
                .flex()
                .flex_col()
                .rounded_md()
                .border_1()
                .border_color(colors.stroke2.to_gpui())
                .bg(colors.background1.to_gpui())
                .shadow(crate::foundations::Elevation::Level8.gpui_shadows(&self.theme))
                .role(gpui::Role::Menu)
                .aria_label("More actions")
                .focusable()
                .tab_stop(true)
                .track_focus(&menu_focus);
            if self.focus_active_on_render {
                window.focus(&menu_focus, cx);
                self.focus_active_on_render = false;
            }
            for index in 0..self.items.len() {
                let item = self.items[index].clone();
                let active = self.active == Some(index);
                let mut row = div()
                    .id(format!("fluent-split-button-item-{index}"))
                    .role(gpui::Role::MenuItem)
                    .flex()
                    .items_center()
                    .w_full()
                    .min_h(px(32.0))
                    .px(px(Spacing::SMALL))
                    .rounded_sm()
                    .bg(if active {
                        colors.background2.to_gpui()
                    } else {
                        colors.background1.to_gpui()
                    })
                    .text_color(if item.disabled {
                        colors.foreground_disabled.to_gpui()
                    } else {
                        colors.foreground1.to_gpui()
                    })
                    .child(item.label.clone());
                if active {
                    row = row.aria_active_descendant();
                }
                if !item.disabled {
                    row = row.focusable().tab_stop(false).on_click(
                        cx.listener(move |this, _, window, cx| this.activate(index, window, cx)),
                    );
                }
                menu = menu.child(row);
            }
            root = root
                .child(
                    deferred(
                        anchored()
                            .attach(trigger_bounds, Anchor::BottomRight)
                            .anchor(Anchor::TopRight)
                            .offset(point(px(0.0), px(2.0)))
                            .child(menu),
                    )
                    .with_priority(2),
                )
                .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                    this.change_open(false, window, cx);
                }))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    this.handle_key(event, window, cx)
                }));
        }
        root
    }
}

#[derive(Clone, Copy)]
struct ButtonPaint {
    background: Color,
    foreground: Color,
    border: Color,
    hover: Color,
    pressed: Color,
    focus: Color,
    secondary: Color,
}
fn button_paint(appearance: ButtonAppearance, disabled: bool, theme: ResolvedTheme) -> ButtonPaint {
    let c = theme.colors;
    let (background, foreground, border, hover, pressed) = match appearance {
        ButtonAppearance::Primary => (
            c.brand_background,
            c.foreground_on_brand,
            c.brand_background,
            c.brand_background_hover,
            c.brand_background_pressed,
        ),
        ButtonAppearance::Secondary => (
            c.background2,
            c.foreground1,
            c.stroke1,
            c.background2_hover,
            c.background2_pressed,
        ),
        ButtonAppearance::Outline => (
            Color::TRANSPARENT,
            c.foreground1,
            c.stroke1,
            c.subtle_hover,
            c.subtle_pressed,
        ),
        ButtonAppearance::Subtle => (
            Color::TRANSPARENT,
            c.foreground1,
            Color::TRANSPARENT,
            c.subtle_hover,
            c.subtle_pressed,
        ),
        ButtonAppearance::Transparent => (
            Color::TRANSPARENT,
            c.foreground1,
            Color::TRANSPARENT,
            Color::TRANSPARENT,
            c.subtle_pressed,
        ),
    };
    ButtonPaint {
        background: if disabled { c.background2 } else { background },
        foreground: if disabled {
            c.foreground_disabled
        } else {
            foreground
        },
        border,
        hover,
        pressed,
        focus: c.focus_stroke,
        secondary: c.foreground2,
    }
}
fn button_metrics(size: ButtonSize) -> (f32, f32, f32) {
    match size {
        ButtonSize::Small => (24.0, Spacing::SMALL, 12.0),
        ButtonSize::Medium => (32.0, Spacing::MEDIUM, 14.0),
        ButtonSize::Large => (40.0, Spacing::LARGE, 16.0),
    }
}
