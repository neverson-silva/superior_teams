//! Focusable and structural pieces for Fluent navigation layouts.

use gpui::prelude::*;
use gpui::{App, ClickEvent, ElementId, SharedString, Window, div, px};

use crate::{ResolvedTheme, foundations::Spacing};

type ClickListener = dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static;
type ToggleListener = dyn Fn(bool, &mut Window, &mut App) + 'static;

/// Selectable application destination used in an app rail.
pub struct AppItem {
    id: ElementId,
    label: SharedString,
    icon: SharedString,
    selected: bool,
    disabled: bool,
    theme: ResolvedTheme,
    on_activate: Option<Box<ClickListener>>,
}
impl AppItem {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        icon: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: icon.into(),
            selected: false,
            disabled: false,
            theme,
            on_activate: None,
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
    pub fn on_activate(
        mut self,
        listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_activate = Some(Box::new(listener));
        self
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let mut item = div()
            .id(self.id.clone())
            .role(gpui::Role::Button)
            .aria_label(self.label.clone())
            .aria_selected(self.selected)
            .focusable()
            .tab_stop(!self.disabled)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(Spacing::XS))
            .w(px(64.0))
            .min_h(px(64.0))
            .px(px(Spacing::XS))
            .py(px(Spacing::SMALL))
            .rounded_md()
            .bg(if self.selected {
                self.theme.colors.background2.to_gpui()
            } else {
                self.theme.colors.background1.to_gpui()
            })
            .text_color(if self.disabled {
                self.theme.colors.foreground_disabled.to_gpui()
            } else if self.selected {
                self.theme.colors.brand_foreground.to_gpui()
            } else {
                self.theme.colors.foreground2.to_gpui()
            })
            .child(div().text_size(px(20.0)).child(self.icon))
            .child(div().text_size(px(11.0)).child(self.label));
        if !self.disabled {
            item = item.hover(|style| style.bg(self.theme.colors.background2_hover.to_gpui()));
            if let Some(on_activate) = self.on_activate {
                item = item.on_click(move |event, window, cx| on_activate(event, window, cx));
            }
        }
        item
    }
}

/// Non-interactive app-rail item for branding or status content.
pub struct AppItemStatic {
    id: ElementId,
    label: SharedString,
    icon: SharedString,
    theme: ResolvedTheme,
}
impl AppItemStatic {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        icon: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: icon.into(),
            theme,
        }
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        div()
            .id(self.id.clone())
            .role(gpui::Role::Group)
            .aria_label(self.label.clone())
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(Spacing::XS))
            .w(px(64.0))
            .min_h(px(64.0))
            .text_color(self.theme.colors.foreground2.to_gpui())
            .child(div().text_size(px(20.0)).child(self.icon))
            .child(div().text_size(px(11.0)).child(self.label))
    }
}

/// Accessible button for expanding or collapsing navigation.
pub struct Hamburger {
    id: ElementId,
    expanded: bool,
    label: SharedString,
    disabled: bool,
    theme: ResolvedTheme,
    on_change: Option<Box<ToggleListener>>,
}
impl Hamburger {
    pub fn new(id: impl Into<ElementId>, expanded: bool, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            expanded,
            label: if expanded {
                "Collapse navigation".into()
            } else {
                "Expand navigation".into()
            },
            disabled: false,
            theme,
            on_change: None,
        }
    }
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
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
            .aria_label(self.label)
            .aria_expanded(self.expanded)
            .focusable()
            .tab_stop(!self.disabled)
            .w(px(40.0))
            .h(px(40.0))
            .rounded_md()
            .text_size(px(20.0))
            .text_color(if self.disabled {
                self.theme.colors.foreground_disabled.to_gpui()
            } else {
                self.theme.colors.foreground1.to_gpui()
            })
            .child("☰");
        if !self.disabled {
            if let Some(on_change) = self.on_change {
                let next = !self.expanded;
                button = button.on_click(move |_, window, cx| on_change(next, window, cx));
            }
        }
        button
    }
}

/// Heading for a navigation category.
pub struct NavCategory {
    id: ElementId,
    label: SharedString,
    theme: ResolvedTheme,
}
impl NavCategory {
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
    pub fn render(self, items: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        div()
            .id(self.id.clone())
            .role(gpui::Role::Group)
            .aria_label(self.label.clone())
            .flex()
            .flex_col()
            .gap(px(Spacing::XXS))
            .py(px(Spacing::XS))
            .text_color(self.theme.colors.foreground1.to_gpui())
            .child(
                div()
                    .id(format!("{}-heading", self.id))
                    .role(gpui::Role::Heading)
                    .px(px(Spacing::SMALL))
                    .py(px(Spacing::XS))
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(self.theme.colors.foreground2.to_gpui())
                    .child(self.label),
            )
            .child(items)
    }
}

/// Expandable navigation category row.
pub struct NavCategoryItem {
    id: ElementId,
    label: SharedString,
    expanded: bool,
    disabled: bool,
    theme: ResolvedTheme,
    on_change: Option<Box<ToggleListener>>,
}
impl NavCategoryItem {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        expanded: bool,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            expanded,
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
            .aria_label(self.label.clone())
            .aria_expanded(self.expanded)
            .focusable()
            .tab_stop(!self.disabled)
            .flex()
            .items_center()
            .justify_between()
            .min_h(px(36.0))
            .w_full()
            .px(px(Spacing::SMALL))
            .rounded_sm()
            .text_color(if self.disabled {
                self.theme.colors.foreground_disabled.to_gpui()
            } else {
                self.theme.colors.foreground1.to_gpui()
            })
            .child(self.label)
            .child(if self.expanded { "⌄" } else { "›" });
        if !self.disabled {
            if let Some(on_change) = self.on_change {
                let next = !self.expanded;
                button = button.on_click(move |_, window, cx| on_change(next, window, cx));
            }
        }
        button
    }
}

/// Thin navigation section separator.
pub struct NavDivider {
    id: ElementId,
    theme: ResolvedTheme,
}
impl NavDivider {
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
            .my(px(Spacing::SMALL))
            .bg(self.theme.colors.stroke2.to_gpui())
    }
}

/// Navigation drawer with a fixed header/footer and scrollable item body.
pub struct NavDrawer {
    id: ElementId,
    label: SharedString,
    collapsed: bool,
    theme: ResolvedTheme,
}
impl NavDrawer {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            collapsed: false,
            theme,
        }
    }
    pub fn collapsed(mut self, collapsed: bool) -> Self {
        self.collapsed = collapsed;
        self
    }
    pub fn render(
        self,
        header: impl IntoElement,
        body: impl IntoElement,
        footer: Option<impl IntoElement>,
    ) -> gpui::Stateful<gpui::Div> {
        let width = if self.collapsed { 56.0 } else { 256.0 };
        let mut drawer = div()
            .id(self.id.clone())
            .role(gpui::Role::Navigation)
            .aria_label(self.label)
            .flex()
            .flex_col()
            .w(px(width))
            .h_full()
            .border_r_1()
            .border_color(self.theme.colors.stroke2.to_gpui())
            .bg(self.theme.colors.background1.to_gpui())
            .child(header)
            .child(
                div()
                    .id(format!("{}-scroll", self.id))
                    .role(gpui::Role::Group)
                    .flex()
                    .flex_col()
                    .flex_1()
                    .overflow_y_scroll()
                    .py(px(Spacing::SMALL))
                    .child(body),
            );
        if let Some(footer) = footer {
            drawer = drawer.child(footer);
        }
        drawer
    }
}

/// Scrollable navigation drawer body.
pub struct NavDrawerBody {
    id: ElementId,
    theme: ResolvedTheme,
}
impl NavDrawerBody {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
        }
    }
    pub fn render(self, items: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        div()
            .id(self.id)
            .role(gpui::Role::Group)
            .flex()
            .flex_col()
            .flex_1()
            .gap(px(Spacing::XXS))
            .overflow_y_scroll()
            .text_color(self.theme.colors.foreground1.to_gpui())
            .child(items)
    }
}

/// Drawer header region for logo and collapse controls.
pub struct NavDrawerHeader {
    id: ElementId,
    theme: ResolvedTheme,
}
impl NavDrawerHeader {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
        }
    }
    pub fn render(self, content: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        div()
            .id(self.id)
            .role(gpui::Role::Header)
            .flex()
            .items_center()
            .justify_between()
            .min_h(px(52.0))
            .px(px(Spacing::SMALL))
            .border_b_1()
            .border_color(self.theme.colors.stroke2.to_gpui())
            .text_color(self.theme.colors.foreground1.to_gpui())
            .child(content)
    }
}

/// Persistent navigation drawer footer.
pub struct NavDrawerFooter {
    id: ElementId,
    theme: ResolvedTheme,
}
impl NavDrawerFooter {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
        }
    }
    pub fn render(self, content: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        div()
            .id(self.id)
            .role(gpui::Role::Footer)
            .flex()
            .flex_col()
            .gap(px(Spacing::XS))
            .px(px(Spacing::SMALL))
            .py(px(Spacing::SMALL))
            .border_t_1()
            .border_color(self.theme.colors.stroke2.to_gpui())
            .text_color(self.theme.colors.foreground1.to_gpui())
            .child(content)
    }
}

/// Label separating groups of primary or secondary navigation links.
pub struct NavSectionHeader {
    id: ElementId,
    label: SharedString,
    theme: ResolvedTheme,
}
impl NavSectionHeader {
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
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        div()
            .id(self.id)
            .role(gpui::Role::Heading)
            .px(px(Spacing::SMALL))
            .py(px(Spacing::XS))
            .text_size(px(11.0))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(self.theme.colors.foreground2.to_gpui())
            .child(self.label)
    }
}

/// Nested destination inside a navigation drawer.
pub struct NavSubItem {
    id: ElementId,
    label: SharedString,
    selected: bool,
    disabled: bool,
    level: usize,
    theme: ResolvedTheme,
    on_activate: Option<Box<ClickListener>>,
}
impl NavSubItem {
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
            level: 1,
            theme,
            on_activate: None,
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
    pub fn level(mut self, level: usize) -> Self {
        self.level = level.max(1);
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
        let mut item = div()
            .id(self.id)
            .role(gpui::Role::Link)
            .aria_label(self.label.clone())
            .aria_selected(self.selected)
            .focusable()
            .tab_stop(!self.disabled)
            .flex()
            .items_center()
            .min_h(px(32.0))
            .ml(px((self.level as f32) * 16.0))
            .px(px(Spacing::SMALL))
            .rounded_sm()
            .text_color(if self.disabled {
                self.theme.colors.foreground_disabled.to_gpui()
            } else if self.selected {
                self.theme.colors.brand_foreground.to_gpui()
            } else {
                self.theme.colors.foreground1.to_gpui()
            })
            .child(self.label);
        if !self.disabled {
            if let Some(on_activate) = self.on_activate {
                item = item.on_click(move |event, window, cx| on_activate(event, window, cx));
            }
        }
        item
    }
}

/// Child list for one expanded navigation item.
pub struct NavSubItemGroup {
    id: ElementId,
    label: SharedString,
    theme: ResolvedTheme,
}
impl NavSubItemGroup {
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
    pub fn render(self, items: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        div()
            .id(self.id)
            .role(gpui::Role::Group)
            .aria_label(self.label)
            .flex()
            .flex_col()
            .gap(px(Spacing::XXS))
            .border_l_1()
            .border_color(self.theme.colors.stroke2.to_gpui())
            .ml(px(Spacing::MEDIUM))
            .child(items)
    }
}

/// Destination and independent disclosure action in one navigation row.
pub struct SplitNavItem {
    id: ElementId,
    label: SharedString,
    expanded: bool,
    selected: bool,
    disabled: bool,
    theme: ResolvedTheme,
    on_activate: Option<Box<ClickListener>>,
    on_expand: Option<Box<ToggleListener>>,
}
impl SplitNavItem {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            expanded: false,
            selected: false,
            disabled: false,
            theme,
            on_activate: None,
            on_expand: None,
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
    pub fn on_expand(mut self, listener: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_expand = Some(Box::new(listener));
        self
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let mut root = div()
            .id(self.id.clone())
            .role(gpui::Role::Group)
            .flex()
            .items_center()
            .min_h(px(36.0))
            .rounded_sm();
        let mut destination = div()
            .id(format!("{}-link", self.id))
            .role(gpui::Role::Link)
            .aria_label(self.label.clone())
            .aria_selected(self.selected)
            .focusable()
            .tab_stop(!self.disabled)
            .flex_1()
            .items_center()
            .h_full()
            .px(px(Spacing::SMALL))
            .text_color(if self.disabled {
                self.theme.colors.foreground_disabled.to_gpui()
            } else {
                self.theme.colors.foreground1.to_gpui()
            })
            .child(self.label);
        if !self.disabled {
            if let Some(on_activate) = self.on_activate {
                destination =
                    destination.on_click(move |event, window, cx| on_activate(event, window, cx));
            }
        }
        root = root.child(destination);
        let mut expand = div()
            .id(format!("{}-expand", self.id))
            .role(gpui::Role::Button)
            .aria_label("Expand section")
            .aria_expanded(self.expanded)
            .focusable()
            .tab_stop(!self.disabled)
            .px(px(Spacing::SMALL))
            .text_color(self.theme.colors.foreground2.to_gpui())
            .child(if self.expanded { "⌄" } else { "›" });
        if !self.disabled {
            if let Some(on_expand) = self.on_expand {
                let next = !self.expanded;
                expand = expand.on_click(move |_, window, cx| on_expand(next, window, cx));
            }
        }
        root.child(expand)
    }
}
