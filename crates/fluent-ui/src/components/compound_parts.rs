//! Typed composition parts for Fluent's compound components.
//!
//! Each part owns its Fluent role, spacing, and interaction policy. Parent
//! views such as [`super::Dialog`], [`super::Menu`], and [`super::Toast`]
//! continue to own open state and lifecycle behavior.

use gpui::prelude::*;
use gpui::{App, ClickEvent, ElementId, SharedString, Window, div, px};

use crate::{Color, ResolvedTheme, foundations::Spacing};

type ClickListener = dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static;
type ToggleListener = dyn Fn(bool, &mut Window, &mut App) + 'static;

fn surface(
    id: impl Into<ElementId>,
    role: gpui::Role,
    theme: &ResolvedTheme,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .role(role)
        .flex()
        .flex_col()
        .text_color(theme.colors.foreground1.to_gpui())
}

fn label(
    id: impl Into<ElementId>,
    role: gpui::Role,
    text: SharedString,
    theme: &ResolvedTheme,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .role(role)
        .text_color(theme.colors.foreground1.to_gpui())
        .child(text)
}

/// Dialog content surface; open state, modality, and dismissal are controlled
/// by [`super::Dialog`].
pub struct DialogSurface {
    id: ElementId,
    theme: ResolvedTheme,
    width: f32,
}

impl DialogSurface {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
            width: 480.0,
        }
    }
    pub fn width(mut self, width: f32) -> Self {
        self.width = width.max(240.0);
        self
    }
    pub fn render(self, content: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        surface(self.id, gpui::Role::Dialog, &self.theme)
            .w(px(self.width))
            .max_w_full()
            .gap(px(Spacing::MEDIUM))
            .p(px(Spacing::LARGE))
            .rounded_md()
            .border_1()
            .border_color(self.theme.colors.stroke2.to_gpui())
            .bg(self.theme.colors.background1.to_gpui())
            .shadow_lg()
            .child(content)
    }
}

/// Dialog title with heading semantics.
pub struct DialogTitle {
    id: ElementId,
    text: SharedString,
    theme: ResolvedTheme,
}
impl DialogTitle {
    pub fn new(
        id: impl Into<ElementId>,
        text: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            theme,
        }
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        label(self.id, gpui::Role::Heading, self.text, &self.theme)
            .text_size(px(20.0))
            .font_weight(gpui::FontWeight::SEMIBOLD)
    }
}

/// Main dialog content region.
pub struct DialogContent {
    id: ElementId,
    theme: ResolvedTheme,
}
impl DialogContent {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
        }
    }
    pub fn render(self, content: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        surface(self.id, gpui::Role::Group, &self.theme)
            .gap(px(Spacing::SMALL))
            .child(content)
    }
}

/// Dialog body slot with readable line spacing and muted body color.
pub struct DialogBody {
    id: ElementId,
    theme: ResolvedTheme,
}
impl DialogBody {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
        }
    }
    pub fn render(self, content: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        surface(self.id, gpui::Role::Group, &self.theme)
            .gap(px(Spacing::SMALL))
            .text_color(self.theme.colors.foreground2.to_gpui())
            .child(content)
    }
}

/// Dialog action row aligned to the end of the surface.
pub struct DialogActions {
    id: ElementId,
    theme: ResolvedTheme,
}
impl DialogActions {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
        }
    }
    pub fn render(self, actions: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        surface(self.id, gpui::Role::Group, &self.theme)
            .flex_row()
            .justify_end()
            .items_center()
            .gap(px(Spacing::SMALL))
            .child(actions)
    }
}

/// Trigger button for a parent dialog view.
pub struct DialogTrigger {
    id: ElementId,
    text: SharedString,
    disabled: bool,
    on_click: Option<Box<ClickListener>>,
    theme: ResolvedTheme,
}
impl DialogTrigger {
    pub fn new(
        id: impl Into<ElementId>,
        text: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            disabled: false,
            on_click: None,
            theme,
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
        let mut trigger = div()
            .id(self.id)
            .role(gpui::Role::Button)
            .focusable()
            .tab_stop(!self.disabled)
            .px(px(Spacing::MEDIUM))
            .py(px(Spacing::SMALL))
            .rounded_md()
            .bg(self.theme.colors.brand_background.to_gpui())
            .text_color(self.theme.colors.foreground_on_brand.to_gpui())
            .child(self.text);
        if !self.disabled {
            if let Some(listener) = self.on_click {
                trigger = trigger.on_click(move |event, window, cx| listener(event, window, cx));
            }
        }
        trigger
    }
}

/// Drawer header area.
pub struct DrawerHeader {
    id: ElementId,
    theme: ResolvedTheme,
}
impl DrawerHeader {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
        }
    }
    pub fn render(self, content: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        surface(self.id, gpui::Role::Group, &self.theme)
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(Spacing::MEDIUM))
            .pb(px(Spacing::MEDIUM))
            .border_b_1()
            .border_color(self.theme.colors.stroke2.to_gpui())
            .child(content)
    }
}

/// Drawer heading.
pub struct DrawerHeaderTitle {
    id: ElementId,
    text: SharedString,
    theme: ResolvedTheme,
}
impl DrawerHeaderTitle {
    pub fn new(
        id: impl Into<ElementId>,
        text: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            theme,
        }
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        label(self.id, gpui::Role::Heading, self.text, &self.theme)
            .text_size(px(18.0))
            .font_weight(gpui::FontWeight::SEMIBOLD)
    }
}

/// Drawer navigation slot, commonly used for the close button.
pub struct DrawerHeaderNavigation {
    id: ElementId,
    theme: ResolvedTheme,
}
impl DrawerHeaderNavigation {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
        }
    }
    pub fn render(self, navigation: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        surface(self.id, gpui::Role::Group, &self.theme)
            .flex_row()
            .items_center()
            .gap(px(Spacing::SMALL))
            .child(navigation)
    }
}

/// Scrollable content area for a drawer.
pub struct DrawerBody {
    id: ElementId,
    theme: ResolvedTheme,
}
impl DrawerBody {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
        }
    }
    pub fn render(self, content: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        surface(self.id, gpui::Role::Group, &self.theme)
            .flex_1()
            .overflow_y_scroll()
            .py(px(Spacing::MEDIUM))
            .child(content)
    }
}

/// Footer actions for a drawer.
pub struct DrawerFooter {
    id: ElementId,
    theme: ResolvedTheme,
}
impl DrawerFooter {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
        }
    }
    pub fn render(self, content: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        surface(self.id, gpui::Role::Group, &self.theme)
            .flex_row()
            .justify_end()
            .gap(px(Spacing::SMALL))
            .pt(px(Spacing::MEDIUM))
            .border_t_1()
            .border_color(self.theme.colors.stroke2.to_gpui())
            .child(content)
    }
}

/// Inline drawer presentation, which participates in parent layout.
pub struct InlineDrawer {
    id: ElementId,
    theme: ResolvedTheme,
    width: f32,
}
impl InlineDrawer {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
            width: 320.0,
        }
    }
    pub fn width(mut self, width: f32) -> Self {
        self.width = width.max(0.0);
        self
    }
    pub fn render(self, content: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        surface(self.id, gpui::Role::Complementary, &self.theme)
            .w(px(self.width))
            .h_full()
            .border_r_1()
            .border_color(self.theme.colors.stroke2.to_gpui())
            .bg(self.theme.colors.background1.to_gpui())
            .p(px(Spacing::MEDIUM))
            .child(content)
    }
}

/// Overlay drawer panel. Use with [`super::Drawer`] when dismissal and focus
/// restoration are required.
pub struct OverlayDrawer {
    id: ElementId,
    theme: ResolvedTheme,
    width: f32,
    placement: super::DrawerPosition,
}
impl OverlayDrawer {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
            width: 320.0,
            placement: super::DrawerPosition::Right,
        }
    }
    pub fn width(mut self, width: f32) -> Self {
        self.width = width.max(0.0);
        self
    }
    pub fn placement(mut self, placement: super::DrawerPosition) -> Self {
        self.placement = placement;
        self
    }
    pub fn render(self, content: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        let edge = match self.placement {
            super::DrawerPosition::Left => "left",
            super::DrawerPosition::Right => "right",
            super::DrawerPosition::Bottom => "bottom",
        };
        surface(self.id, gpui::Role::Dialog, &self.theme)
            .absolute()
            .top_0()
            .bottom_0()
            .when(edge == "left", |el| el.left_0())
            .when(edge == "right", |el| el.right_0())
            .when(edge == "bottom", |el| {
                el.left_0().right_0().top_auto().h(px(self.width))
            })
            .when(edge != "bottom", |el| el.w(px(self.width)))
            .bg(self.theme.colors.background1.to_gpui())
            .border_1()
            .border_color(self.theme.colors.stroke2.to_gpui())
            .shadow_lg()
            .p(px(Spacing::MEDIUM))
            .child(content)
    }
}

/// Popover surface part with Fluent elevation and semantic grouping.
pub struct PopoverSurface {
    id: ElementId,
    theme: ResolvedTheme,
    appearance: super::PopoverAppearance,
}
impl PopoverSurface {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
            appearance: super::PopoverAppearance::Neutral,
        }
    }
    pub fn appearance(mut self, appearance: super::PopoverAppearance) -> Self {
        self.appearance = appearance;
        self
    }
    pub fn render(self, content: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        let (background, foreground) = match self.appearance {
            super::PopoverAppearance::Neutral => {
                (self.theme.colors.background1, self.theme.colors.foreground1)
            }
            super::PopoverAppearance::Brand => (
                self.theme.colors.brand_background,
                self.theme.colors.foreground_on_brand,
            ),
            super::PopoverAppearance::Inverted => (Color::rgb(0x242424), Color::rgb(0xffffff)),
        };
        surface(self.id, gpui::Role::Group, &self.theme)
            .gap(px(Spacing::SMALL))
            .p(px(Spacing::MEDIUM))
            .rounded_md()
            .border_1()
            .border_color(self.theme.colors.stroke2.to_gpui())
            .bg(background.to_gpui())
            .text_color(foreground.to_gpui())
            .shadow_md()
            .child(content)
    }
}

/// Focusable trigger part for a parent popover.
pub struct PopoverTrigger {
    id: ElementId,
    text: SharedString,
    disabled: bool,
    listener: Option<Box<ClickListener>>,
    theme: ResolvedTheme,
}
impl PopoverTrigger {
    pub fn new(
        id: impl Into<ElementId>,
        text: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            disabled: false,
            listener: None,
            theme,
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
        self.listener = Some(Box::new(listener));
        self
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let mut trigger = div()
            .id(self.id)
            .role(gpui::Role::Button)
            .focusable()
            .tab_stop(!self.disabled)
            .px(px(Spacing::SMALL))
            .py(px(Spacing::XS))
            .rounded_sm()
            .text_color(self.theme.colors.foreground1.to_gpui())
            .child(self.text);
        if !self.disabled {
            if let Some(listener) = self.listener {
                trigger = trigger.on_click(move |event, window, cx| listener(event, window, cx));
            }
        }
        trigger
    }
}

/// Menu trigger button with expanded state.
pub struct MenuTrigger {
    id: ElementId,
    text: SharedString,
    open: bool,
    disabled: bool,
    listener: Option<Box<ClickListener>>,
    theme: ResolvedTheme,
}
impl MenuTrigger {
    pub fn new(
        id: impl Into<ElementId>,
        text: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            open: false,
            disabled: false,
            listener: None,
            theme,
        }
    }
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn on_click(
        mut self,
        listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.listener = Some(Box::new(listener));
        self
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let mut trigger = div()
            .id(self.id)
            .role(gpui::Role::Button)
            .aria_expanded(self.open)
            .focusable()
            .tab_stop(!self.disabled)
            .px(px(Spacing::SMALL))
            .py(px(Spacing::XS))
            .rounded_sm()
            .bg(self.theme.colors.background2.to_gpui())
            .text_color(self.theme.colors.foreground1.to_gpui())
            .child(self.text);
        if !self.disabled {
            if let Some(listener) = self.listener {
                trigger = trigger.on_click(move |event, window, cx| listener(event, window, cx));
            }
        }
        trigger
    }
}

/// Menu popup surface.
pub struct MenuPopover {
    id: ElementId,
    theme: ResolvedTheme,
}
impl MenuPopover {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
        }
    }
    pub fn render(self, items: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        surface(self.id, gpui::Role::Menu, &self.theme)
            .min_w(px(180.0))
            .max_h(px(480.0))
            .overflow_y_scroll()
            .p(px(Spacing::XS))
            .rounded_md()
            .border_1()
            .border_color(self.theme.colors.stroke2.to_gpui())
            .bg(self.theme.colors.background1.to_gpui())
            .shadow_lg()
            .child(items)
    }
}

/// Named menu grouping with its own accessible group label.
pub struct MenuGroup {
    id: ElementId,
    label: Option<SharedString>,
    theme: ResolvedTheme,
}
impl MenuGroup {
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
    pub fn render(self, items: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        let mut group = surface(self.id, gpui::Role::Group, &self.theme)
            .flex_col()
            .gap(px(Spacing::XXS))
            .py(px(Spacing::XS))
            .child(items);
        if let Some(label) = self.label {
            group = group.aria_label(label);
        }
        group
    }
}

/// Heading used at the beginning of a menu group.
pub struct MenuGroupHeader {
    id: ElementId,
    text: SharedString,
    theme: ResolvedTheme,
}
impl MenuGroupHeader {
    pub fn new(
        id: impl Into<ElementId>,
        text: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            theme,
        }
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        label(self.id, gpui::Role::Heading, self.text, &self.theme)
            .px(px(Spacing::SMALL))
            .py(px(Spacing::XS))
            .text_size(px(11.0))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(self.theme.colors.foreground2.to_gpui())
    }
}

/// Visual and semantic separator between menu sections.
pub struct MenuDivider {
    id: ElementId,
    theme: ResolvedTheme,
}
impl MenuDivider {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
        }
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        div()
            .id(self.id)
            .w_full()
            .h(px(1.0))
            .my(px(Spacing::XS))
            .bg(self.theme.colors.stroke2.to_gpui())
    }
}

/// Side-by-side primary and menu-trigger region for compound menu buttons.
pub struct MenuSplitGroup {
    id: ElementId,
    theme: ResolvedTheme,
}
impl MenuSplitGroup {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
        }
    }
    pub fn render(
        self,
        primary: impl IntoElement,
        menu_trigger: impl IntoElement,
    ) -> gpui::Stateful<gpui::Div> {
        surface(self.id, gpui::Role::Group, &self.theme)
            .flex_row()
            .items_center()
            .gap(px(1.0))
            .rounded_md()
            .overflow_hidden()
            .child(primary)
            .child(menu_trigger)
    }
}

/// Checkbox action inside a menu; checked state is controlled by its owner.
pub struct MenuItemCheckbox {
    id: ElementId,
    label: SharedString,
    checked: bool,
    disabled: bool,
    theme: ResolvedTheme,
    on_change: Option<Box<ToggleListener>>,
}
impl MenuItemCheckbox {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        checked: bool,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            checked,
            disabled: false,
            theme,
            on_change: None,
        }
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn on_change(mut self, listener: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Box::new(listener));
        self
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let mut row = div()
            .id(self.id)
            .role(gpui::Role::MenuItemCheckBox)
            .aria_label(self.label.clone())
            .aria_selected(self.checked)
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
            .min_h(px(36.0))
            .px(px(Spacing::SMALL))
            .rounded_sm()
            .text_color(if self.disabled {
                self.theme.colors.foreground_disabled.to_gpui()
            } else {
                self.theme.colors.foreground1.to_gpui()
            })
            .child(if self.checked { "☑" } else { "□" })
            .child(self.label);
        if !self.disabled {
            if let Some(on_change) = self.on_change {
                let next = !self.checked;
                row = row.on_click(move |_, window, cx| on_change(next, window, cx));
            }
        }
        row
    }
}

/// Switch-styled checkable menu item, preserving menu-item checkbox semantics.
pub struct MenuItemSwitch {
    id: ElementId,
    label: SharedString,
    checked: bool,
    disabled: bool,
    theme: ResolvedTheme,
    on_change: Option<Box<ToggleListener>>,
}
impl MenuItemSwitch {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        checked: bool,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            checked,
            disabled: false,
            theme,
            on_change: None,
        }
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn on_change(mut self, listener: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Box::new(listener));
        self
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let mut row = div()
            .id(self.id)
            .role(gpui::Role::MenuItemCheckBox)
            .aria_label(self.label.clone())
            .aria_selected(self.checked)
            .aria_toggled(if self.checked {
                gpui::Toggled::True
            } else {
                gpui::Toggled::False
            })
            .focusable()
            .tab_stop(!self.disabled)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(Spacing::MEDIUM))
            .min_h(px(36.0))
            .px(px(Spacing::SMALL))
            .rounded_sm()
            .text_color(if self.disabled {
                self.theme.colors.foreground_disabled.to_gpui()
            } else {
                self.theme.colors.foreground1.to_gpui()
            })
            .child(self.label)
            .child(if self.checked { "●" } else { "○" });
        if !self.disabled {
            if let Some(on_change) = self.on_change {
                let next = !self.checked;
                row = row.on_click(move |_, window, cx| on_change(next, window, cx));
            }
        }
        row
    }
}

/// Link action inside a menu. The host owns URL routing.
pub struct MenuItemLink {
    id: ElementId,
    label: SharedString,
    url: SharedString,
    disabled: bool,
    theme: ResolvedTheme,
    on_activate: Option<Box<ClickListener>>,
}
impl MenuItemLink {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        url: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            url: url.into(),
            disabled: false,
            theme,
            on_activate: None,
        }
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
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let mut row = div()
            .id(self.id)
            .role(gpui::Role::MenuItem)
            .aria_label(self.label.clone())
            .focusable()
            .tab_stop(!self.disabled)
            .flex()
            .items_center()
            .justify_between()
            .min_h(px(36.0))
            .px(px(Spacing::SMALL))
            .rounded_sm()
            .text_color(if self.disabled {
                self.theme.colors.foreground_disabled.to_gpui()
            } else {
                self.theme.colors.foreground1.to_gpui()
            })
            .child(self.label)
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(self.theme.colors.foreground2.to_gpui())
                    .child(self.url),
            );
        if !self.disabled {
            if let Some(listener) = self.on_activate {
                row = row.on_click(move |event, window, cx| listener(event, window, cx));
            }
        }
        row
    }
}

/// MessageBar action region.
pub struct MessageBarActions {
    id: ElementId,
    theme: ResolvedTheme,
}
impl MessageBarActions {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
        }
    }
    pub fn render(self, actions: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        surface(self.id, gpui::Role::Group, &self.theme)
            .flex_row()
            .items_center()
            .gap(px(Spacing::SMALL))
            .ml_auto()
            .child(actions)
    }
}

/// MessageBar primary message text.
pub struct MessageBarBody {
    id: ElementId,
    theme: ResolvedTheme,
}
impl MessageBarBody {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
        }
    }
    pub fn render(self, body: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        surface(self.id, gpui::Role::Group, &self.theme)
            .flex_1()
            .text_color(self.theme.colors.foreground1.to_gpui())
            .child(body)
    }
}

/// Heading for a MessageBar.
pub struct MessageBarTitle {
    id: ElementId,
    text: SharedString,
    theme: ResolvedTheme,
}
impl MessageBarTitle {
    pub fn new(
        id: impl Into<ElementId>,
        text: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            theme,
        }
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        label(self.id, gpui::Role::Heading, self.text, &self.theme)
            .font_weight(gpui::FontWeight::SEMIBOLD)
    }
}

/// Collection region for multiple MessageBars.
pub struct MessageBarGroup {
    id: ElementId,
    label: SharedString,
    theme: ResolvedTheme,
}
impl MessageBarGroup {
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
    pub fn render(self, messages: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        surface(self.id, gpui::Role::List, &self.theme)
            .aria_label(self.label)
            .gap(px(Spacing::SMALL))
            .child(messages)
    }
}

/// Title part of an accessible toast notification.
pub struct ToastTitle {
    id: ElementId,
    text: SharedString,
    theme: ResolvedTheme,
}
impl ToastTitle {
    pub fn new(
        id: impl Into<ElementId>,
        text: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            theme,
        }
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        label(self.id, gpui::Role::Heading, self.text, &self.theme)
            .font_weight(gpui::FontWeight::SEMIBOLD)
    }
}

/// Descriptive text slot for a toast.
pub struct ToastBody {
    id: ElementId,
    theme: ResolvedTheme,
}
impl ToastBody {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
        }
    }
    pub fn render(self, body: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        surface(self.id, gpui::Role::Group, &self.theme)
            .text_color(self.theme.colors.foreground2.to_gpui())
            .child(body)
    }
}

/// Toast action row.
pub struct ToastFooter {
    id: ElementId,
    theme: ResolvedTheme,
}
impl ToastFooter {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
        }
    }
    pub fn render(self, actions: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        surface(self.id, gpui::Role::Group, &self.theme)
            .flex_row()
            .justify_end()
            .items_center()
            .gap(px(Spacing::SMALL))
            .pt(px(Spacing::SMALL))
            .child(actions)
    }
}

/// Action that opens or dismisses a parent toast surface.
pub struct ToastTrigger {
    id: ElementId,
    text: SharedString,
    disabled: bool,
    theme: ResolvedTheme,
    listener: Option<Box<ClickListener>>,
}
impl ToastTrigger {
    pub fn new(
        id: impl Into<ElementId>,
        text: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            disabled: false,
            theme,
            listener: None,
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
        self.listener = Some(Box::new(listener));
        self
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let mut button = div()
            .id(self.id)
            .role(gpui::Role::Button)
            .focusable()
            .tab_stop(!self.disabled)
            .px(px(Spacing::SMALL))
            .py(px(Spacing::XS))
            .rounded_sm()
            .text_color(self.theme.colors.foreground1.to_gpui())
            .child(self.text);
        if !self.disabled {
            if let Some(listener) = self.listener {
                button = button.on_click(move |event, window, cx| listener(event, window, cx));
            }
        }
        button
    }
}

/// Horizontal toolbar grouping with a labeled accessible boundary.
pub struct ToolbarGroup {
    id: ElementId,
    label: Option<SharedString>,
    theme: ResolvedTheme,
}
impl ToolbarGroup {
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
    pub fn render(self, controls: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        let mut group = surface(self.id, gpui::Role::Group, &self.theme)
            .flex_row()
            .items_center()
            .gap(px(Spacing::XS))
            .child(controls);
        if let Some(label) = self.label {
            group = group.aria_label(label);
        }
        group
    }
}

/// Toolbar separator.
pub struct ToolbarDivider {
    id: ElementId,
    theme: ResolvedTheme,
}
impl ToolbarDivider {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
        }
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        div()
            .id(self.id)
            .w(px(1.0))
            .h(px(24.0))
            .mx(px(Spacing::XS))
            .bg(self.theme.colors.stroke2.to_gpui())
    }
}

/// Button slot for a toolbar action.
pub struct ToolbarButton {
    id: ElementId,
    label: SharedString,
    disabled: bool,
    theme: ResolvedTheme,
    on_click: Option<Box<ClickListener>>,
}
impl ToolbarButton {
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
        let mut button = div()
            .id(self.id)
            .role(gpui::Role::Button)
            .aria_label(self.label.clone())
            .focusable()
            .tab_stop(!self.disabled)
            .px(px(Spacing::SMALL))
            .py(px(Spacing::XS))
            .rounded_sm()
            .bg(self.theme.colors.background2.to_gpui())
            .text_color(if self.disabled {
                self.theme.colors.foreground_disabled.to_gpui()
            } else {
                self.theme.colors.foreground1.to_gpui()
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

/// Checkable toggle button slot for a toolbar.
pub struct ToolbarToggleButton {
    id: ElementId,
    label: SharedString,
    pressed: bool,
    disabled: bool,
    theme: ResolvedTheme,
    on_change: Option<Box<ToggleListener>>,
}
impl ToolbarToggleButton {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        pressed: bool,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            pressed,
            disabled: false,
            theme,
            on_change: None,
        }
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn on_change(mut self, listener: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Box::new(listener));
        self
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let mut button = div()
            .id(self.id)
            .role(gpui::Role::Button)
            .aria_toggled(if self.pressed {
                gpui::Toggled::True
            } else {
                gpui::Toggled::False
            })
            .focusable()
            .tab_stop(!self.disabled)
            .px(px(Spacing::SMALL))
            .py(px(Spacing::XS))
            .rounded_sm()
            .bg(if self.pressed {
                self.theme.colors.brand_background.to_gpui()
            } else {
                self.theme.colors.background2.to_gpui()
            })
            .text_color(if self.pressed {
                self.theme.colors.foreground_on_brand.to_gpui()
            } else {
                self.theme.colors.foreground1.to_gpui()
            })
            .child(self.label);
        if !self.disabled {
            if let Some(on_change) = self.on_change {
                let next = !self.pressed;
                button = button.on_click(move |_, window, cx| on_change(next, window, cx));
            }
        }
        button
    }
}

/// Radio option button for a toolbar radio group.
pub struct ToolbarRadioButton {
    id: ElementId,
    label: SharedString,
    selected: bool,
    disabled: bool,
    theme: ResolvedTheme,
    on_select: Option<Box<ClickListener>>,
}
impl ToolbarRadioButton {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        selected: bool,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            selected,
            disabled: false,
            theme,
            on_select: None,
        }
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
        let mut radio = div()
            .id(self.id)
            .role(gpui::Role::RadioButton)
            .aria_label(self.label.clone())
            .aria_toggled(if self.selected {
                gpui::Toggled::True
            } else {
                gpui::Toggled::False
            })
            .focusable()
            .tab_stop(self.selected && !self.disabled)
            .px(px(Spacing::SMALL))
            .py(px(Spacing::XS))
            .rounded_sm()
            .bg(if self.selected {
                self.theme.colors.brand_background.with_alpha(32).to_gpui()
            } else {
                self.theme.colors.background2.to_gpui()
            })
            .text_color(if self.disabled {
                self.theme.colors.foreground_disabled.to_gpui()
            } else {
                self.theme.colors.foreground1.to_gpui()
            })
            .child(self.label);
        if !self.disabled {
            if let Some(on_select) = self.on_select {
                radio = radio.on_click(move |event, window, cx| on_select(event, window, cx));
            }
        }
        radio
    }
}

/// Radio group boundary within a toolbar.
pub struct ToolbarRadioGroup {
    id: ElementId,
    label: SharedString,
    theme: ResolvedTheme,
}
impl ToolbarRadioGroup {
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
    pub fn render(self, radios: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        surface(self.id, gpui::Role::RadioGroup, &self.theme)
            .aria_label(self.label)
            .flex_row()
            .items_center()
            .gap(px(Spacing::XXS))
            .child(radios)
    }
}
