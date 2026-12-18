//! Navigation components with explicit link and breadcrumb semantics.

use gpui::prelude::*;
use gpui::{
    Anchor, App, Bounds, ClickEvent, Context, ElementId, KeyDownEvent, KeyboardButton, Pixels,
    Render, SharedString, Window, anchored, canvas, deferred, div, point, px,
};
use std::rc::Rc;

use crate::{ResolvedTheme, foundations::Spacing};

use super::ButtonSize;

type ClickListener = dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static;
type ActivateListener = dyn Fn(&mut Window, &mut App) + 'static;
type NavigateListener = dyn FnMut(&str, &mut Window, &mut App) + 'static;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LinkAppearance {
    #[default]
    Default,
    Subtle,
}

/// Fluent link semantics over a GPUI element. `href` is retained on the
/// component for host navigation; GPUI itself does not expose an anchor URL.
pub struct Link {
    id: ElementId,
    label: SharedString,
    href: Option<SharedString>,
    appearance: LinkAppearance,
    inline: bool,
    disabled: bool,
    disabled_focusable: bool,
    theme: ResolvedTheme,
    on_click: Option<Rc<ClickListener>>,
    on_activate: Option<Rc<ActivateListener>>,
}

impl Link {
    pub const KIND: super::ComponentKind = super::ComponentKind::Link;
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            href: None,
            appearance: LinkAppearance::Default,
            inline: false,
            disabled: false,
            disabled_focusable: false,
            theme,
            on_click: None,
            on_activate: None,
        }
    }
    pub fn href(mut self, href: impl Into<SharedString>) -> Self {
        self.href = Some(href.into());
        self
    }
    pub fn appearance(mut self, appearance: LinkAppearance) -> Self {
        self.appearance = appearance;
        self
    }
    pub fn inline(mut self, inline: bool) -> Self {
        self.inline = inline;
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
        listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(listener));
        self
    }
    pub fn on_activate(mut self, listener: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_activate = Some(Rc::new(listener));
        self
    }
    pub fn url(&self) -> Option<&str> {
        self.href.as_deref()
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let colors = self.theme.colors;
        let foreground = if self.disabled {
            colors.foreground_disabled
        } else if self.appearance == LinkAppearance::Subtle {
            colors.foreground2
        } else {
            colors.brand_background
        };
        let mut root = div()
            .id(self.id)
            .role(if self.href.is_some() {
                gpui::Role::Link
            } else {
                gpui::Role::Button
            })
            .aria_label(self.label.clone())
            .text_color(foreground.to_gpui())
            .text_size(px(14.0))
            .child(self.label.clone());
        if self.inline {
            root = root.underline();
        }
        if !self.disabled || self.disabled_focusable {
            root = root.focusable().tab_stop(true).focus_visible(move |style| {
                style.border_1().border_color(colors.focus_stroke.to_gpui())
            });
        }
        if !self.disabled {
            root = root
                .hover(move |style| {
                    style
                        .underline()
                        .text_color(colors.brand_background_hover.to_gpui())
                })
                .active(move |style| style.text_color(colors.brand_background_pressed.to_gpui()));
            if self.on_click.is_some() || self.on_activate.is_some() {
                let click_listener = self.on_click.clone();
                let click_activate = self.on_activate.clone();
                let is_link = self.href.is_some();
                root = root.on_click(move |event, window, app| {
                    if is_link
                        && matches!(event, ClickEvent::Keyboard(click) if click.button == KeyboardButton::Space)
                    {
                        return;
                    }
                    if let Some(listener) = &click_listener {
                        listener(event, window, app);
                    }
                    if let Some(activate) = &click_activate {
                        activate(window, app);
                    }
                });
            }
        } else {
            root = root.opacity(0.6);
        }
        root
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BreadcrumbFocusMode {
    #[default]
    Tab,
    Arrow,
}

#[derive(Clone, Debug)]
pub struct BreadcrumbItem {
    pub label: SharedString,
    pub href: Option<SharedString>,
    pub disabled: bool,
}

impl BreadcrumbItem {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            href: None,
            disabled: false,
        }
    }
    pub fn href(mut self, href: impl Into<SharedString>) -> Self {
        self.href = Some(href.into());
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

pub struct Breadcrumb {
    id: ElementId,
    items: Vec<BreadcrumbItem>,
    size: ButtonSize,
    focus_mode: BreadcrumbFocusMode,
    max_visible: Option<usize>,
    menu_open: bool,
    trigger_bounds: Option<Bounds<Pixels>>,
    active: Option<usize>,
    label: SharedString,
    theme: ResolvedTheme,
    on_navigate: Option<Box<NavigateListener>>,
}

impl Breadcrumb {
    pub const KIND: super::ComponentKind = super::ComponentKind::Breadcrumb;
    pub fn new(id: impl Into<ElementId>, items: Vec<BreadcrumbItem>, theme: ResolvedTheme) -> Self {
        let active = items.iter().position(|item| !item.disabled);
        Self {
            id: id.into(),
            items,
            size: ButtonSize::Medium,
            focus_mode: BreadcrumbFocusMode::Tab,
            max_visible: None,
            menu_open: false,
            trigger_bounds: None,
            active,
            label: "breadcrumb".into(),
            theme,
            on_navigate: None,
        }
    }
    pub fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }
    pub fn focus_mode(mut self, mode: BreadcrumbFocusMode) -> Self {
        self.focus_mode = mode;
        self
    }
    pub fn max_visible(mut self, count: usize) -> Self {
        self.max_visible = Some(count.max(2));
        self
    }
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }
    pub fn on_navigate(
        mut self,
        listener: impl FnMut(&str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_navigate = Some(Box::new(listener));
        self
    }

    fn navigate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(index).filter(|item| !item.disabled) else {
            return;
        };
        if let Some(href) = &item.href {
            if let Some(listener) = &mut self.on_navigate {
                listener(href, window, cx);
            }
        }
    }

    fn handle_key(&mut self, key: &str, _window: &mut Window, cx: &mut Context<Self>) {
        if self.focus_mode != BreadcrumbFocusMode::Arrow {
            return;
        }
        match key.to_ascii_lowercase().as_str() {
            "arrowleft" | "arrowright" => {
                if self.items.is_empty() {
                    return;
                }
                let forward = key.eq_ignore_ascii_case("arrowright");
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
                        break;
                    }
                }
                cx.notify();
            }
            _ => {}
        }
    }
}

impl Render for Breadcrumb {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.items.len();
        let (visible, hidden): (Vec<usize>, Vec<usize>) =
            if let Some(limit) = self.max_visible.filter(|limit| count > *limit) {
                let trailing = limit - 1;
                let split = count - trailing;
                ((split..count).collect(), (1..split).collect())
            } else {
                ((0..count).collect(), Vec::new())
            };
        let colors = self.theme.colors;
        let (height, _, font) = match self.size {
            ButtonSize::Small => (24.0, 0.0, 12.0),
            ButtonSize::Medium => (32.0, 0.0, 14.0),
            ButtonSize::Large => (40.0, 0.0, 16.0),
        };
        let mut root = div()
            .id(self.id.clone())
            .relative()
            .flex()
            .items_center()
            .role(gpui::Role::Navigation)
            .aria_label(self.label.clone());
        let mut list = div()
            .id("fluent-breadcrumb-list")
            .flex()
            .role(gpui::Role::List);
        let mut visible_with_overflow = Vec::new();
        if !hidden.is_empty() {
            visible_with_overflow.push(0);
            visible_with_overflow.extend(visible);
        } else {
            visible_with_overflow = visible;
        }
        for (position, index) in visible_with_overflow.iter().copied().enumerate() {
            if position > 0 {
                list = list.child(
                    div()
                        .id(format!("breadcrumb-divider-{position}"))
                        .px(px(Spacing::XS))
                        .text_color(colors.foreground3.to_gpui())
                        .child("›"),
                );
            }
            let current = index + 1 == count;
            let item = &self.items[index];
            let mut crumb = div()
                .id(format!("breadcrumb-item-{index}"))
                .role(if item.href.is_some() {
                    gpui::Role::Link
                } else {
                    gpui::Role::ListItem
                })
                .aria_label(item.label.clone())
                .aria_selected(current)
                .flex()
                .items_center()
                .h(px(height))
                .px(px(Spacing::XS))
                .text_size(px(font))
                .text_color(if item.disabled {
                    colors.foreground_disabled.to_gpui()
                } else if current {
                    colors.foreground1.to_gpui()
                } else {
                    colors.brand_background.to_gpui()
                })
                .font_weight(if current {
                    gpui::FontWeight::SEMIBOLD
                } else {
                    gpui::FontWeight::NORMAL
                })
                .child(item.label.clone());
            if !current && !item.disabled && item.href.is_some() {
                crumb = crumb
                    .focusable()
                    .tab_stop(
                        self.focus_mode == BreadcrumbFocusMode::Tab || self.active == Some(index),
                    )
                    .hover(move |style| {
                        style
                            .underline()
                            .text_color(colors.brand_background_hover.to_gpui())
                    })
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.navigate(index, window, cx)),
                    )
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        this.handle_key(&event.keystroke.key, window, cx)
                    }));
            }
            list = list.child(crumb);
            if position == 0 && !hidden.is_empty() {
                let mut trigger = div()
                    .id("breadcrumb-overflow-trigger")
                    .role(gpui::Role::Button)
                    .aria_label("More breadcrumb items")
                    .aria_expanded(self.menu_open)
                    .h(px(height))
                    .px(px(Spacing::XS))
                    .text_color(colors.foreground1.to_gpui())
                    .child("…")
                    .focusable()
                    .tab_stop(true)
                    .on_click(cx.listener(|this, _, _window, cx| {
                        this.menu_open = !this.menu_open;
                        cx.notify();
                    }))
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        match event.keystroke.key.to_ascii_lowercase().as_str() {
                            "arrowdown" => this.menu_open = true,
                            "escape" | "tab" => this.menu_open = false,
                            _ => return,
                        }
                        let _ = window;
                        cx.notify();
                    }));
                let bounds_entity = cx.entity().clone();
                trigger = trigger.child(
                    canvas(
                        move |bounds, _, cx| {
                            bounds_entity.update(cx, |this, cx| {
                                if this.trigger_bounds != Some(bounds) {
                                    this.trigger_bounds = Some(bounds);
                                    if this.menu_open {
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
                list = list
                    .child(
                        div()
                            .px(px(Spacing::XS))
                            .text_color(colors.foreground3.to_gpui())
                            .child("›"),
                    )
                    .child(trigger);
            }
        }
        root = root.child(list);
        if self.menu_open
            && !hidden.is_empty()
            && let Some(trigger_bounds) = self.trigger_bounds
        {
            let mut menu = div()
                .id("breadcrumb-overflow-menu")
                .flex()
                .flex_col()
                .min_w(px(180.0))
                .p(px(Spacing::XS))
                .rounded_md()
                .border_1()
                .border_color(colors.stroke2.to_gpui())
                .bg(colors.background1.to_gpui())
                .shadow(crate::foundations::Elevation::Level8.gpui_shadows(&self.theme))
                .role(gpui::Role::Menu)
                .aria_label("Earlier locations");
            for index in hidden {
                let item = self.items[index].clone();
                let mut row = div()
                    .id(format!("breadcrumb-overflow-{index}"))
                    .role(if item.href.is_some() {
                        gpui::Role::MenuItem
                    } else {
                        gpui::Role::MenuItem
                    })
                    .flex()
                    .items_center()
                    .w_full()
                    .min_h(px(height))
                    .px(px(Spacing::SMALL))
                    .child(item.label);
                if !item.disabled {
                    row = row.focusable().tab_stop(false).on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.navigate(index, window, cx);
                            this.menu_open = false;
                            cx.notify();
                        },
                    ));
                }
                menu = menu.child(row);
            }
            root = root
                .child(
                    deferred(
                        anchored()
                            .attach(trigger_bounds, Anchor::BottomLeft)
                            .anchor(Anchor::TopLeft)
                            .offset(point(px(0.0), px(Spacing::XS)))
                            .child(menu),
                    )
                    .with_priority(2),
                )
                .on_mouse_down_out(cx.listener(|this, _, _window, cx| {
                    this.menu_open = false;
                    cx.notify();
                }));
        }
        root
    }
}
