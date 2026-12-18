//! Selectable leaf controls used inside Fluent groups and compound surfaces.

use gpui::prelude::*;
use gpui::{
    Anchor, App, Bounds, ClickEvent, Context, ElementId, FocusHandle, KeyDownEvent, Pixels, Render,
    SharedString, Subscription, Window, anchored, canvas, deferred, div, point, px,
};
use std::rc::Rc;

use crate::{ResolvedTheme, foundations::Spacing};

type ClickListener = dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static;
type MenuActivateListener = dyn Fn(&ClickEvent, bool, &mut Window, &mut App) + 'static;
type ToggleListener = dyn Fn(bool, &mut Window, &mut App) + 'static;
type InfoButtonOpenListener = dyn FnMut(bool, &mut Window, &mut App) + 'static;

/// Information disclosure button used by InfoLabel.
pub struct InfoButton {
    id: ElementId,
    info: SharedString,
    info_content: Option<Box<dyn Fn() -> gpui::AnyElement>>,
    icon: SharedString,
    open: Option<bool>,
    current_open: bool,
    disabled: bool,
    size: super::ButtonSize,
    popover_placement: super::OverlayPlacement,
    popover_size: Option<super::PopoverSize>,
    popover_appearance: super::PopoverAppearance,
    with_arrow: bool,
    label: SharedString,
    theme: ResolvedTheme,
    trigger_bounds: Option<Bounds<Pixels>>,
    trigger_focus: Option<FocusHandle>,
    info_focus: Option<FocusHandle>,
    trigger_blur: Option<Subscription>,
    info_blur: Option<Subscription>,
    last_rendered_open: bool,
    on_open_change: Option<Box<InfoButtonOpenListener>>,
}
impl InfoButton {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            info: SharedString::default(),
            info_content: None,
            icon: "i".into(),
            open: None,
            current_open: false,
            disabled: false,
            size: super::ButtonSize::Medium,
            popover_placement: super::OverlayPlacement::Top,
            popover_size: None,
            popover_appearance: super::PopoverAppearance::Neutral,
            with_arrow: true,
            label: "information".into(),
            theme,
            trigger_bounds: None,
            trigger_focus: None,
            info_focus: None,
            trigger_blur: None,
            info_blur: None,
            last_rendered_open: false,
            on_open_change: None,
        }
    }
    pub fn info(mut self, info: impl Into<SharedString>) -> Self {
        self.info = info.into();
        self.info_content = None;
        self
    }
    pub fn info_view(mut self, render: impl Fn() -> gpui::AnyElement + 'static) -> Self {
        self.info_content = Some(Box::new(render));
        self
    }
    pub fn icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = icon.into();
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
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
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
    pub fn placement(mut self, placement: super::OverlayPlacement) -> Self {
        self.popover_placement = placement;
        self
    }
    pub fn popover_size(mut self, size: super::PopoverSize) -> Self {
        self.popover_size = Some(size);
        self
    }
    pub fn popover_appearance(mut self, appearance: super::PopoverAppearance) -> Self {
        self.popover_appearance = appearance;
        self
    }
    pub fn with_arrow(mut self, with_arrow: bool) -> Self {
        self.with_arrow = with_arrow;
        self
    }
    pub fn on_open_change(
        mut self,
        listener: impl FnMut(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_change = Some(Box::new(listener));
        self
    }
    pub fn set_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let old_open = self.is_open();
        if self.open.is_some() {
            self.open = Some(open);
        } else {
            self.current_open = open;
        }
        if old_open != open {
            if let Some(listener) = &mut self.on_open_change {
                listener(open, window, cx);
            }
            cx.notify();
        }
    }

    fn is_open(&self) -> bool {
        self.open.unwrap_or(self.current_open)
    }

    fn change_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_open() == open {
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
        let focus_is_inside = self
            .trigger_focus
            .as_ref()
            .is_some_and(|handle| handle.contains_focused(window, cx))
            || self
                .info_focus
                .as_ref()
                .is_some_and(|handle| handle.contains_focused(window, cx));
        if self.is_open() && !focus_is_inside {
            self.change_open(false, window, cx);
        }
    }
}

impl Render for InfoButton {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let trigger_focus = self
            .trigger_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let info_focus = self
            .info_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        if self.trigger_blur.is_none() {
            self.trigger_blur = Some(cx.on_blur(&trigger_focus, window, |this, window, cx| {
                this.close_if_focus_left(window, cx);
            }));
        }
        if self.info_blur.is_none() {
            self.info_blur = Some(cx.on_blur(&info_focus, window, |this, window, cx| {
                this.close_if_focus_left(window, cx);
            }));
        }
        let is_open = self.is_open();
        if is_open {
            if !self.last_rendered_open && self.trigger_bounds.is_some() {
                window.focus(&info_focus, cx);
                self.last_rendered_open = true;
            }
        } else {
            if self.last_rendered_open {
                window.focus(&trigger_focus, cx);
            }
            self.last_rendered_open = false;
        }

        let icon_size = match self.size {
            super::ButtonSize::Small => 12.0,
            super::ButtonSize::Medium => 16.0,
            super::ButtonSize::Large => 20.0,
        };
        let popover_size = self.popover_size.unwrap_or(match self.size {
            super::ButtonSize::Large => super::PopoverSize::Medium,
            super::ButtonSize::Small | super::ButtonSize::Medium => super::PopoverSize::Small,
        });
        let colors = self.theme.colors;
        let mut root = div().id(self.id.clone()).relative().flex().items_center();
        let icon_padding = match self.size {
            super::ButtonSize::Large => Spacing::XXS,
            super::ButtonSize::Small | super::ButtonSize::Medium => Spacing::XS,
        };
        let selected_background = colors.background1_selected.to_gpui();
        let hover_background = colors.background1_hover.to_gpui();
        let pressed_background = colors.background1_pressed.to_gpui();
        let mut trigger = div()
            .id(format!("{:?}-trigger", self.id))
            .role(gpui::Role::Button)
            .aria_label(self.label.clone())
            .aria_expanded(is_open)
            .focusable()
            .tab_stop(!self.disabled)
            .track_focus(&trigger_focus)
            .px(px(icon_padding))
            .py(px(icon_padding))
            .rounded_md()
            .flex()
            .items_center()
            .justify_center()
            .when(is_open && !self.disabled, |element| {
                element.bg(selected_background)
            })
            .text_color(if self.disabled {
                colors.foreground_disabled.to_gpui()
            } else {
                colors.foreground2.to_gpui()
            })
            .focus_visible(move |style| {
                style.border_2().border_color(colors.focus_stroke.to_gpui())
            })
            .child(
                div()
                    .size(px(icon_size))
                    .rounded_full()
                    .border_1()
                    .border_color(if self.disabled {
                        colors.foreground_disabled.to_gpui()
                    } else {
                        colors.foreground2.to_gpui()
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(icon_size * 0.7))
                    .child(self.icon.clone()),
            );
        if !self.disabled {
            trigger =
                trigger
                    .hover(move |style| {
                        style
                            .bg(hover_background)
                            .text_color(colors.brand_foreground.to_gpui())
                    })
                    .active(move |style| style.bg(pressed_background))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.change_open(!this.is_open(), window, cx)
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
                            _ => {}
                        }
                    }));
        }
        let bounds_entity = cx.entity().clone();
        trigger = trigger.child(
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
        root = root.child(trigger);
        if is_open && let Some(target) = self.trigger_bounds {
            let (popover_padding, popover_min_width) = match popover_size {
                super::PopoverSize::Small => (Spacing::SMALL, 120.0),
                super::PopoverSize::Medium => (Spacing::MEDIUM, 180.0),
                super::PopoverSize::Large => (Spacing::LARGE, 240.0),
            };
            let (background, foreground, border) = match self.popover_appearance {
                super::PopoverAppearance::Neutral => {
                    (colors.background1, colors.foreground1, colors.stroke2)
                }
                super::PopoverAppearance::Brand => (
                    colors.brand_background,
                    colors.foreground_on_brand,
                    colors.brand_background,
                ),
                super::PopoverAppearance::Inverted => (
                    crate::Color::rgb(0x242424),
                    crate::Color::rgb(0xf5f5f5),
                    crate::Color::rgb(0x242424),
                ),
            };
            let mut panel = div()
                .id(format!("{:?}-info", self.id))
                .relative()
                .min_w(px(popover_min_width))
                .max_w(px(264.0))
                .p(px(popover_padding))
                .rounded_md()
                .border_1()
                .border_color(border.to_gpui())
                .bg(background.to_gpui())
                .text_color(foreground.to_gpui())
                .shadow(crate::foundations::Elevation::Level8.gpui_shadows(&self.theme))
                .role(gpui::Role::Note)
                .focusable()
                .tab_stop(false)
                .track_focus(&info_focus)
                .text_size(px(match popover_size {
                    super::PopoverSize::Small => 12.0,
                    super::PopoverSize::Medium => 14.0,
                    super::PopoverSize::Large => 16.0,
                }))
                .when(!self.info.is_empty(), |panel| {
                    panel.aria_label(self.info.clone())
                });
            if let Some(render_info) = &self.info_content {
                panel = panel.child(render_info());
            } else {
                panel = panel.child(self.info.clone());
            }
            if self.with_arrow {
                panel = match self.popover_placement {
                    super::OverlayPlacement::Top => panel.child(
                        div()
                            .absolute()
                            .left(px(popover_padding))
                            .bottom(px(-8.0))
                            .text_color(background.to_gpui())
                            .child("◆"),
                    ),
                    super::OverlayPlacement::Bottom => panel.child(
                        div()
                            .absolute()
                            .left(px(popover_padding))
                            .top(px(-8.0))
                            .text_color(background.to_gpui())
                            .child("◆"),
                    ),
                    super::OverlayPlacement::Left => panel.child(
                        div()
                            .absolute()
                            .right(px(-8.0))
                            .top(px(popover_padding))
                            .text_color(background.to_gpui())
                            .child("◆"),
                    ),
                    super::OverlayPlacement::Right => panel.child(
                        div()
                            .absolute()
                            .left(px(-8.0))
                            .top(px(popover_padding))
                            .text_color(background.to_gpui())
                            .child("◆"),
                    ),
                };
            }
            let (target_anchor, panel_anchor, offset) = match self.popover_placement {
                super::OverlayPlacement::Top => (
                    Anchor::TopLeft,
                    Anchor::BottomLeft,
                    point(px(0.0), px(-Spacing::SMALL)),
                ),
                super::OverlayPlacement::Bottom => (
                    Anchor::BottomLeft,
                    Anchor::TopLeft,
                    point(px(0.0), px(Spacing::SMALL)),
                ),
                super::OverlayPlacement::Left => (
                    Anchor::LeftCenter,
                    Anchor::RightCenter,
                    point(px(-Spacing::SMALL), px(0.0)),
                ),
                super::OverlayPlacement::Right => (
                    Anchor::RightCenter,
                    Anchor::LeftCenter,
                    point(px(Spacing::SMALL), px(0.0)),
                ),
            };
            root = root.child(
                deferred(
                    anchored()
                        .attach(target, target_anchor)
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
            if this.is_open() && event.keystroke.key.eq_ignore_ascii_case("escape") {
                this.change_open(false, window, cx);
                if let Some(trigger_focus) = &this.trigger_focus {
                    window.focus(trigger_focus, cx);
                }
                cx.stop_propagation();
            }
        }))
    }
}

/// Action, persistent action, or submenu trigger inside a MenuList.
pub struct MenuItem {
    id: ElementId,
    label: SharedString,
    icon: Option<SharedString>,
    secondary: Option<SharedString>,
    subtext: Option<SharedString>,
    disabled: bool,
    has_submenu: bool,
    submenu_open: bool,
    persist_on_click: bool,
    theme: ResolvedTheme,
    on_click: Option<Box<ClickListener>>,
    on_activate: Option<Box<MenuActivateListener>>,
    on_submenu_change: Option<Rc<ToggleListener>>,
}
impl MenuItem {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            secondary: None,
            subtext: None,
            disabled: false,
            has_submenu: false,
            submenu_open: false,
            persist_on_click: false,
            theme,
            on_click: None,
            on_activate: None,
            on_submenu_change: None,
        }
    }
    pub fn icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = Some(icon.into());
        self
    }
    pub fn secondary_content(mut self, text: impl Into<SharedString>) -> Self {
        self.secondary = Some(text.into());
        self
    }
    pub fn subtext(mut self, text: impl Into<SharedString>) -> Self {
        self.subtext = Some(text.into());
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn has_submenu(mut self, has_submenu: bool) -> Self {
        self.has_submenu = has_submenu;
        self
    }
    pub fn submenu_open(mut self, open: bool) -> Self {
        self.submenu_open = open;
        self
    }
    pub fn persist_on_click(mut self, persist: bool) -> Self {
        self.persist_on_click = persist;
        self
    }
    pub fn on_click(
        mut self,
        listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(listener));
        self
    }
    /// Receives the React `persistOnClick` policy with the activation event so
    /// the owner can decide whether to keep its menu surface open.
    pub fn on_activate(
        mut self,
        listener: impl Fn(&ClickEvent, bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_activate = Some(Box::new(listener));
        self
    }
    pub fn on_submenu_change(
        mut self,
        listener: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_submenu_change = Some(Rc::new(listener));
        self
    }
    pub fn render(self, submenu: Option<impl IntoElement>) -> gpui::Stateful<gpui::Div> {
        let mut row = div()
            .id(self.id.clone())
            .role(gpui::Role::MenuItem)
            .aria_label(self.label.clone())
            .aria_expanded(
                self.has_submenu
                    .then_some(self.submenu_open)
                    .unwrap_or(false),
            )
            .focusable()
            .tab_stop(false)
            .flex()
            .items_center()
            .gap(px(Spacing::SMALL))
            .w_full()
            .min_h(px(36.0))
            .px(px(Spacing::SMALL))
            .rounded_sm()
            .text_color(if self.disabled {
                self.theme.colors.foreground_disabled.to_gpui()
            } else {
                self.theme.colors.foreground1.to_gpui()
            });
        if let Some(icon) = self.icon {
            row = row.child(
                div()
                    .w(px(20.0))
                    .text_color(self.theme.colors.foreground2.to_gpui())
                    .child(icon),
            );
        }
        let mut content = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.0))
            .text_size(px(14.0))
            .child(self.label);
        if let Some(subtext) = self.subtext {
            content = content.child(
                div()
                    .text_size(px(12.0))
                    .text_color(self.theme.colors.foreground2.to_gpui())
                    .child(subtext),
            );
        }
        row = row.child(content);
        if let Some(secondary) = self.secondary {
            row = row.child(
                div()
                    .text_size(px(12.0))
                    .text_color(self.theme.colors.foreground2.to_gpui())
                    .child(secondary),
            );
        }
        if self.has_submenu {
            row = row.child(if self.submenu_open { "‹" } else { "›" });
        }
        if !self.disabled {
            row = row.hover(|style| style.bg(self.theme.colors.background2_hover.to_gpui()));
            if self.has_submenu {
                if let Some(on_change) = self.on_submenu_change {
                    let next = !self.submenu_open;
                    let on_change_for_click = on_change.clone();
                    let on_change_for_key = on_change.clone();
                    row = row.on_click(move |_, window, cx| on_change_for_click(next, window, cx));
                    row = row.on_key_down(move |event: &KeyDownEvent, window, cx| {
                        let is_open = event.keystroke.key == "ArrowRight";
                        let is_close = event.keystroke.key == "ArrowLeft";
                        if (is_open && next) || (is_close && !next) {
                            on_change_for_key(is_open, window, cx);
                        }
                    });
                }
            } else if let Some(on_activate) = self.on_activate {
                let persist = self.persist_on_click;
                row =
                    row.on_click(move |event, window, cx| on_activate(event, persist, window, cx));
            } else if let Some(on_click) = self.on_click {
                row = row.on_click(move |event, window, cx| on_click(event, window, cx));
            }
        }
        let mut root = div()
            .id(format!("{}-container", self.id))
            .relative()
            .child(row);
        if self.has_submenu && self.submenu_open {
            if let Some(submenu) = submenu {
                root = root.child(div().absolute().left_full().top_0().child(submenu));
            }
        }
        root
    }
}

/// Single-choice menu item that reports selection to its radio-group owner.
pub struct MenuItemRadio {
    id: ElementId,
    value: String,
    label: SharedString,
    checked: bool,
    disabled: bool,
    theme: ResolvedTheme,
    on_select: Option<Box<dyn Fn(&str, &mut Window, &mut App) + 'static>>,
}
impl MenuItemRadio {
    pub fn new(
        id: impl Into<ElementId>,
        value: impl Into<String>,
        label: impl Into<SharedString>,
        checked: bool,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            value: value.into(),
            label: label.into(),
            checked,
            disabled: false,
            theme,
            on_select: None,
        }
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn on_select(mut self, listener: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Box::new(listener));
        self
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let mut item = div()
            .id(self.id)
            .role(gpui::Role::MenuItemRadio)
            .aria_label(self.label.clone())
            .aria_selected(self.checked)
            .focusable()
            .tab_stop(false)
            .flex()
            .items_center()
            .gap(px(Spacing::SMALL))
            .min_h(px(36.0))
            .px(px(Spacing::SMALL))
            .rounded_sm()
            .text_color(if self.disabled {
                self.theme.colors.foreground_disabled.to_gpui()
            } else {
                self.theme.colors.foreground1.to_gpui()
            })
            .child(if self.checked { "●" } else { "○" })
            .child(self.label);
        if !self.disabled {
            if let Some(on_select) = self.on_select {
                let value = self.value;
                item = item.on_click(move |_, window, cx| on_select(&value, window, cx));
            }
        }
        item
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RadioLabelPosition {
    #[default]
    After,
    Below,
}

/// A single Radio control with an optional description and label placement.
pub struct Radio {
    id: ElementId,
    value: String,
    label: SharedString,
    description: Option<SharedString>,
    checked: bool,
    disabled: bool,
    label_position: RadioLabelPosition,
    theme: ResolvedTheme,
    on_change: Option<Box<dyn Fn(&str, &mut Window, &mut App) + 'static>>,
}
impl Radio {
    pub fn new(
        id: impl Into<ElementId>,
        value: impl Into<String>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            value: value.into(),
            label: label.into(),
            description: None,
            checked: false,
            disabled: false,
            label_position: RadioLabelPosition::After,
            theme,
            on_change: None,
        }
    }
    pub fn description(mut self, text: impl Into<SharedString>) -> Self {
        self.description = Some(text.into());
        self
    }
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn label_position(mut self, position: RadioLabelPosition) -> Self {
        self.label_position = position;
        self
    }
    pub fn on_change(mut self, listener: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Box::new(listener));
        self
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let mut label = div()
            .id(self.id)
            .role(gpui::Role::RadioButton)
            .aria_label(self.label.clone())
            .aria_toggled(if self.checked {
                gpui::Toggled::True
            } else {
                gpui::Toggled::False
            })
            .focusable()
            .tab_stop(!self.disabled)
            .flex()
            .items_center()
            .gap(px(Spacing::SMALL))
            .text_color(if self.disabled {
                self.theme.colors.foreground_disabled.to_gpui()
            } else {
                self.theme.colors.foreground1.to_gpui()
            });
        let indicator = div()
            .w(px(16.0))
            .h(px(16.0))
            .rounded_full()
            .border_1()
            .border_color(if self.checked {
                self.theme.colors.brand_background.to_gpui()
            } else {
                self.theme.colors.stroke2.to_gpui()
            })
            .flex()
            .items_center()
            .justify_center()
            .child(if self.checked {
                div().w(px(8.0)).h(px(8.0)).rounded_full().bg(self
                    .theme
                    .colors
                    .brand_background
                    .to_gpui())
            } else {
                div()
            });
        let mut text = div().flex().flex_col().child(self.label);
        if let Some(description) = self.description {
            text = text.child(
                div()
                    .text_size(px(12.0))
                    .text_color(self.theme.colors.foreground2.to_gpui())
                    .child(description),
            );
        }
        if self.label_position == RadioLabelPosition::Below {
            label = label.flex_col().items_start().child(indicator).child(text);
        } else {
            label = label.flex_row().child(indicator).child(text);
        }
        if !self.disabled {
            if let Some(on_change) = self.on_change {
                let value = self.value;
                label = label.on_click(move |_, window, cx| on_change(&value, window, cx));
            }
        }
        label
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TabSize {
    Small,
    #[default]
    Medium,
    Large,
}

/// Tab button that delegates selection and panel activation to its TabList.
pub struct Tab {
    id: ElementId,
    value: String,
    label: SharedString,
    icon: Option<SharedString>,
    selected: bool,
    disabled: bool,
    size: TabSize,
    theme: ResolvedTheme,
    on_select: Option<Box<dyn Fn(&str, &mut Window, &mut App) + 'static>>,
}
impl Tab {
    pub fn new(
        id: impl Into<ElementId>,
        value: impl Into<String>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            value: value.into(),
            label: label.into(),
            icon: None,
            selected: false,
            disabled: false,
            size: TabSize::Medium,
            theme,
            on_select: None,
        }
    }
    pub fn icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = Some(icon.into());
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
    pub fn size(mut self, size: TabSize) -> Self {
        self.size = size;
        self
    }
    pub fn on_select(mut self, listener: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Box::new(listener));
        self
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let (font, height) = match self.size {
            TabSize::Small => (12.0, 32.0),
            TabSize::Medium => (14.0, 40.0),
            TabSize::Large => (16.0, 48.0),
        };
        let mut tab = div()
            .id(self.id)
            .role(gpui::Role::Tab)
            .aria_label(self.label.clone())
            .aria_selected(self.selected)
            .focusable()
            .tab_stop(self.selected && !self.disabled)
            .flex()
            .items_center()
            .justify_center()
            .gap(px(Spacing::XS))
            .min_h(px(height))
            .px(px(Spacing::MEDIUM))
            .border_b_2()
            .border_color(if self.selected {
                self.theme.colors.brand_background.to_gpui()
            } else {
                self.theme.colors.stroke2.to_gpui()
            })
            .text_size(px(font))
            .text_color(if self.disabled {
                self.theme.colors.foreground_disabled.to_gpui()
            } else if self.selected {
                self.theme.colors.brand_foreground.to_gpui()
            } else {
                self.theme.colors.foreground1.to_gpui()
            });
        if let Some(icon) = self.icon {
            tab = tab.child(icon);
        }
        tab = tab.child(self.label);
        if !self.disabled {
            if let Some(on_select) = self.on_select {
                let value = self.value;
                tab = tab.on_click(move |_, window, cx| on_select(&value, window, cx));
            }
        }
        tab
    }
}
