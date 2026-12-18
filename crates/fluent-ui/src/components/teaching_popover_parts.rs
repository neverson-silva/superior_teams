//! Individual content and navigation parts for TeachingPopover.

use gpui::prelude::*;
use gpui::{App, ElementId, SharedString, Window, div, px};

use crate::{ResolvedTheme, foundations::Spacing};

type OpenListener = dyn Fn(bool, &mut Window, &mut App) + 'static;

/// Focusable control that opens a teaching popover.
pub struct TeachingPopoverTrigger {
    id: ElementId,
    label: SharedString,
    open: bool,
    disabled: bool,
    theme: ResolvedTheme,
    on_change: Option<Box<OpenListener>>,
}
impl TeachingPopoverTrigger {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            open: false,
            disabled: false,
            theme,
            on_change: None,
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
    pub fn on_open_change(
        mut self,
        listener: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Box::new(listener));
        self
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let mut trigger = div()
            .id(self.id)
            .role(gpui::Role::Button)
            .aria_expanded(self.open)
            .aria_label(self.label.clone())
            .focusable()
            .tab_stop(!self.disabled)
            .px(px(Spacing::SMALL))
            .py(px(Spacing::XS))
            .rounded_md()
            .bg(self.theme.colors.brand_background.to_gpui())
            .text_color(self.theme.colors.foreground_on_brand.to_gpui())
            .child(self.label);
        if !self.disabled {
            if let Some(on_change) = self.on_change {
                let next = !self.open;
                trigger = trigger.on_click(move |_, window, cx| on_change(next, window, cx));
            }
        }
        trigger
    }
}

/// Elevated teaching popover surface with an optional directional arrow.
pub struct TeachingPopoverSurface {
    id: ElementId,
    theme: ResolvedTheme,
    arrow: bool,
}
impl TeachingPopoverSurface {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
            arrow: false,
        }
    }
    pub fn arrow(mut self, arrow: bool) -> Self {
        self.arrow = arrow;
        self
    }
    pub fn render(self, content: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        let mut surface = div()
            .id(self.id)
            .role(gpui::Role::Dialog)
            .flex()
            .flex_col()
            .gap(px(Spacing::MEDIUM))
            .w(px(360.0))
            .max_w_full()
            .p(px(Spacing::MEDIUM))
            .rounded_lg()
            .border_1()
            .border_color(self.theme.colors.stroke2.to_gpui())
            .bg(self.theme.colors.background1.to_gpui())
            .text_color(self.theme.colors.foreground1.to_gpui())
            .shadow_lg()
            .child(content);
        if self.arrow {
            surface = surface.child(
                div()
                    .absolute()
                    .top(px(-6.0))
                    .left(px(24.0))
                    .size(px(12.0))
                    .bg(self.theme.colors.background1.to_gpui())
                    .border_l_1()
                    .border_t_1()
                    .border_color(self.theme.colors.stroke2.to_gpui()),
            );
        }
        surface
    }
}

/// Heading and optional close action row for a teaching popover.
pub struct TeachingPopoverHeader {
    id: ElementId,
    theme: ResolvedTheme,
}
impl TeachingPopoverHeader {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
        }
    }
    pub fn render(
        self,
        title: impl IntoElement,
        close: Option<impl IntoElement>,
    ) -> gpui::Stateful<gpui::Div> {
        let mut header = div()
            .id(self.id)
            .role(gpui::Role::Header)
            .flex()
            .items_start()
            .justify_between()
            .gap(px(Spacing::MEDIUM))
            .text_color(self.theme.colors.foreground1.to_gpui())
            .child(title);
        if let Some(close) = close {
            header = header.child(close);
        }
        header
    }
}

/// Primary heading for a teaching popover step.
pub struct TeachingPopoverTitle {
    id: ElementId,
    title: SharedString,
    theme: ResolvedTheme,
}
impl TeachingPopoverTitle {
    pub fn new(
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            theme,
        }
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        div()
            .id(self.id)
            .role(gpui::Role::Heading)
            .text_size(px(18.0))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(self.theme.colors.foreground1.to_gpui())
            .child(self.title)
    }
}

/// Description and media region for one teaching step.
pub struct TeachingPopoverBody {
    id: ElementId,
    theme: ResolvedTheme,
}
impl TeachingPopoverBody {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
        }
    }
    pub fn render(
        self,
        body: impl IntoElement,
        media: Option<impl IntoElement>,
    ) -> gpui::Stateful<gpui::Div> {
        let mut region = div()
            .id(self.id)
            .role(gpui::Role::Group)
            .flex()
            .flex_col()
            .gap(px(Spacing::SMALL))
            .text_color(self.theme.colors.foreground2.to_gpui())
            .child(body);
        if let Some(media) = media {
            region = region.child(div().w_full().overflow_hidden().rounded_md().child(media));
        }
        region
    }
}

/// Main action row for completing or dismissing a teaching popover.
pub struct TeachingPopoverFooter {
    id: ElementId,
    theme: ResolvedTheme,
}
impl TeachingPopoverFooter {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
        }
    }
    pub fn render(self, actions: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        div()
            .id(self.id)
            .role(gpui::Role::Group)
            .flex()
            .items_center()
            .justify_end()
            .gap(px(Spacing::SMALL))
            .pt(px(Spacing::SMALL))
            .border_t_1()
            .border_color(self.theme.colors.stroke2.to_gpui())
            .child(actions)
    }
}

/// Horizontally navigable collection of teaching steps.
pub struct TeachingPopoverCarousel {
    id: ElementId,
    current: usize,
    count: usize,
    theme: ResolvedTheme,
}
impl TeachingPopoverCarousel {
    pub fn new(
        id: impl Into<ElementId>,
        current: usize,
        count: usize,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            current,
            count,
            theme,
        }
    }
    pub fn render(self, active_step: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        div()
            .id(self.id)
            .role(gpui::Role::Group)
            .aria_label(format!(
                "Step {} of {}",
                self.current.saturating_add(1),
                self.count.max(1)
            ))
            .flex()
            .flex_col()
            .gap(px(Spacing::MEDIUM))
            .text_color(self.theme.colors.foreground1.to_gpui())
            .child(active_step)
    }
}

/// Card content for one teaching step in a carousel.
pub struct TeachingPopoverCarouselCard {
    id: ElementId,
    theme: ResolvedTheme,
}
impl TeachingPopoverCarouselCard {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
        }
    }
    pub fn render(
        self,
        media: Option<impl IntoElement>,
        title: impl IntoElement,
        body: impl IntoElement,
    ) -> gpui::Stateful<gpui::Div> {
        let mut card = div()
            .id(self.id)
            .role(gpui::Role::Article)
            .flex()
            .flex_col()
            .gap(px(Spacing::SMALL))
            .text_color(self.theme.colors.foreground1.to_gpui());
        if let Some(media) = media {
            card = card.child(
                div()
                    .w_full()
                    .max_h(px(180.0))
                    .overflow_hidden()
                    .rounded_md()
                    .child(media),
            );
        }
        card.child(title).child(
            div()
                .text_color(self.theme.colors.foreground2.to_gpui())
                .child(body),
        )
    }
}

/// Footer used by the step carousel, combining progress navigation and actions.
pub struct TeachingPopoverCarouselFooter {
    id: ElementId,
    theme: ResolvedTheme,
}
impl TeachingPopoverCarouselFooter {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
        }
    }
    pub fn render(
        self,
        navigation: impl IntoElement,
        actions: impl IntoElement,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(self.id)
            .role(gpui::Role::Group)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(Spacing::MEDIUM))
            .border_t_1()
            .border_color(self.theme.colors.stroke2.to_gpui())
            .pt(px(Spacing::SMALL))
            .text_color(self.theme.colors.foreground1.to_gpui())
            .child(navigation)
            .child(actions)
    }
}

/// Page-dot collection for the teaching carousel.
pub struct TeachingPopoverCarouselNav {
    id: ElementId,
    label: SharedString,
    theme: ResolvedTheme,
}
impl TeachingPopoverCarouselNav {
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
    pub fn render(self, buttons: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        div()
            .id(self.id)
            .role(gpui::Role::TabList)
            .aria_label(self.label)
            .flex()
            .items_center()
            .gap(px(Spacing::XS))
            .text_color(self.theme.colors.foreground1.to_gpui())
            .child(buttons)
    }
}

/// Page navigation button for the teaching carousel.
pub struct TeachingPopoverCarouselNavButton {
    id: ElementId,
    index: usize,
    selected: bool,
    label: SharedString,
    theme: ResolvedTheme,
    on_select: Option<Box<dyn Fn(usize, &mut Window, &mut App) + 'static>>,
}
impl TeachingPopoverCarouselNavButton {
    pub fn new(
        id: impl Into<ElementId>,
        index: usize,
        selected: bool,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            index,
            selected,
            label: format!("Go to step {}", index.saturating_add(1)).into(),
            theme,
            on_select: None,
        }
    }
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }
    pub fn on_select(mut self, listener: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Box::new(listener));
        self
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let mut dot = div()
            .id(self.id)
            .role(gpui::Role::Button)
            .aria_label(self.label)
            .aria_selected(self.selected)
            .focusable()
            .tab_stop(self.selected)
            .w(px(if self.selected { 18.0 } else { 8.0 }))
            .h(px(8.0))
            .rounded_full()
            .bg(if self.selected {
                self.theme.colors.brand_background.to_gpui()
            } else {
                self.theme.colors.stroke2.to_gpui()
            });
        if let Some(on_select) = self.on_select {
            let index = self.index;
            dot = dot.on_click(move |_, window, cx| on_select(index, window, cx));
        }
        dot
    }
}

/// Text page counter for assistive and visual progress in a teaching carousel.
pub struct TeachingPopoverCarouselPageCount {
    id: ElementId,
    current: usize,
    count: usize,
    theme: ResolvedTheme,
}
impl TeachingPopoverCarouselPageCount {
    pub fn new(
        id: impl Into<ElementId>,
        current: usize,
        count: usize,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            current,
            count,
            theme,
        }
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        div()
            .id(self.id)
            .role(gpui::Role::Status)
            .aria_label(format!(
                "Step {} of {}",
                self.current.saturating_add(1),
                self.count.max(1)
            ))
            .text_size(px(12.0))
            .text_color(self.theme.colors.foreground2.to_gpui())
            .child(format!(
                "{} / {}",
                self.current.saturating_add(1),
                self.count.max(1)
            ))
    }
}
