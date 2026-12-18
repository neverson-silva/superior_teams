//! Component-specific building blocks for the Fluent carousel family.

use gpui::prelude::*;
use gpui::{App, ClickEvent, ElementId, SharedString, Window, div, px};

use crate::{ResolvedTheme, foundations::Spacing};

type ClickListener = dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CarouselDirection {
    #[default]
    Previous,
    Next,
}

/// Toggle button for starting and pausing carousel autoplay.
pub struct CarouselAutoplayButton {
    id: ElementId,
    playing: bool,
    label: SharedString,
    disabled: bool,
    theme: ResolvedTheme,
    on_change: Option<Box<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
}
impl CarouselAutoplayButton {
    pub fn new(id: impl Into<ElementId>, playing: bool, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            playing,
            label: if playing {
                "Pause slideshow".into()
            } else {
                "Play slideshow".into()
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
        let glyph = if self.playing { "Ⅱ" } else { "▶" };
        let mut button = div()
            .id(self.id)
            .role(gpui::Role::Button)
            .aria_label(self.label)
            .aria_toggled(if self.playing {
                gpui::Toggled::True
            } else {
                gpui::Toggled::False
            })
            .focusable()
            .tab_stop(!self.disabled)
            .w(px(36.0))
            .h(px(36.0))
            .rounded_full()
            .bg(self.theme.colors.background2.to_gpui())
            .text_color(if self.disabled {
                self.theme.colors.foreground_disabled.to_gpui()
            } else {
                self.theme.colors.foreground1.to_gpui()
            })
            .child(glyph);
        if !self.disabled {
            if let Some(listener) = self.on_change {
                let next = !self.playing;
                button = button.on_click(move |_, window, cx| listener(next, window, cx));
            }
        }
        button
    }
}

/// Previous or next carousel control.
pub struct CarouselButton {
    id: ElementId,
    direction: CarouselDirection,
    label: SharedString,
    disabled: bool,
    theme: ResolvedTheme,
    on_click: Option<Box<ClickListener>>,
}
impl CarouselButton {
    pub fn new(
        id: impl Into<ElementId>,
        direction: CarouselDirection,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: match direction {
                CarouselDirection::Previous => "Previous slide".into(),
                CarouselDirection::Next => "Next slide".into(),
            },
            direction,
            disabled: false,
            theme,
            on_click: None,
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
    pub fn on_click(
        mut self,
        listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(listener));
        self
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let glyph = if self.direction == CarouselDirection::Previous {
            "‹"
        } else {
            "›"
        };
        let mut button = div()
            .id(self.id)
            .role(gpui::Role::Button)
            .aria_label(self.label)
            .focusable()
            .tab_stop(!self.disabled)
            .w(px(36.0))
            .h(px(36.0))
            .rounded_full()
            .bg(self.theme.colors.background1.to_gpui())
            .text_color(if self.disabled {
                self.theme.colors.foreground_disabled.to_gpui()
            } else {
                self.theme.colors.foreground1.to_gpui()
            })
            .child(glyph);
        if !self.disabled {
            if let Some(listener) = self.on_click {
                button = button.on_click(move |event, window, cx| listener(event, window, cx));
            }
        }
        button
    }
}

/// Card slide with distinct media, title, description, and action positions.
pub struct CarouselCard {
    id: ElementId,
    theme: ResolvedTheme,
}
impl CarouselCard {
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
        description: impl IntoElement,
        action: Option<impl IntoElement>,
    ) -> gpui::Stateful<gpui::Div> {
        let mut card = div()
            .id(self.id)
            .role(gpui::Role::Group)
            .flex()
            .items_center()
            .gap(px(Spacing::MEDIUM))
            .min_h(px(180.0))
            .p(px(Spacing::MEDIUM))
            .rounded_lg()
            .border_1()
            .border_color(self.theme.colors.stroke2.to_gpui())
            .bg(self.theme.colors.background1.to_gpui());
        if let Some(media) = media {
            card = card.child(div().flex_none().child(media));
        }
        let mut copy = div()
            .flex()
            .flex_col()
            .flex_1()
            .gap(px(Spacing::SMALL))
            .text_color(self.theme.colors.foreground1.to_gpui())
            .child(title)
            .child(
                div()
                    .text_color(self.theme.colors.foreground2.to_gpui())
                    .child(description),
            );
        if let Some(action) = action {
            copy = copy.child(action);
        }
        card.child(copy)
    }
}

/// Dotted navigation button for a carousel page.
pub struct CarouselNavButton {
    id: ElementId,
    index: usize,
    label: SharedString,
    selected: bool,
    disabled: bool,
    theme: ResolvedTheme,
    on_select: Option<Box<dyn Fn(usize, &mut Window, &mut App) + 'static>>,
}
impl CarouselNavButton {
    pub fn new(
        id: impl Into<ElementId>,
        index: usize,
        selected: bool,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            index,
            label: format!("Go to slide {}", index.saturating_add(1)).into(),
            selected,
            disabled: false,
            theme,
            on_select: None,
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
            .tab_stop(self.selected && !self.disabled)
            .w(px(if self.selected { 20.0 } else { 8.0 }))
            .h(px(8.0))
            .rounded_full()
            .bg(if self.selected {
                self.theme.colors.brand_background.to_gpui()
            } else {
                self.theme.colors.stroke2.to_gpui()
            });
        if !self.disabled {
            if let Some(listener) = self.on_select {
                let index = self.index;
                dot = dot.on_click(move |_, window, cx| listener(index, window, cx));
            }
        }
        dot
    }
}

/// Navigation container for page buttons, exposed as a tab list.
pub struct CarouselNavContainer {
    id: ElementId,
    label: SharedString,
    theme: ResolvedTheme,
}
impl CarouselNavContainer {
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
            .justify_center()
            .gap(px(Spacing::SMALL))
            .py(px(Spacing::SMALL))
            .text_color(self.theme.colors.foreground1.to_gpui())
            .child(buttons)
    }
}

/// Image thumbnail page button.
pub struct CarouselNavImageButton {
    id: ElementId,
    index: usize,
    label: SharedString,
    image: SharedString,
    selected: bool,
    theme: ResolvedTheme,
    on_select: Option<Box<dyn Fn(usize, &mut Window, &mut App) + 'static>>,
}
impl CarouselNavImageButton {
    pub fn new(
        id: impl Into<ElementId>,
        index: usize,
        label: impl Into<SharedString>,
        image: impl Into<SharedString>,
        selected: bool,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            index,
            label: label.into(),
            image: image.into(),
            selected,
            theme,
            on_select: None,
        }
    }
    pub fn on_select(mut self, listener: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Box::new(listener));
        self
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let mut thumb = div()
            .id(self.id)
            .role(gpui::Role::Button)
            .aria_label(self.label)
            .aria_selected(self.selected)
            .focusable()
            .tab_stop(self.selected)
            .w(px(72.0))
            .h(px(48.0))
            .rounded_md()
            .overflow_hidden()
            .border_2()
            .border_color(if self.selected {
                self.theme.colors.brand_background.to_gpui()
            } else {
                self.theme.colors.stroke2.to_gpui()
            })
            .bg(self.theme.colors.background2.to_gpui())
            .child(self.image);
        if let Some(listener) = self.on_select {
            let index = self.index;
            thumb = thumb.on_click(move |_, window, cx| listener(index, window, cx));
        }
        thumb
    }
}

/// Horizontal slide track. The owner controls which slide is visible.
pub struct CarouselSlider {
    id: ElementId,
    label: SharedString,
    theme: ResolvedTheme,
}
impl CarouselSlider {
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
    pub fn render(self, slides: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        div()
            .id(self.id)
            .role(gpui::Role::Group)
            .aria_label(self.label)
            .flex()
            .flex_row()
            .items_stretch()
            .gap(px(Spacing::MEDIUM))
            .w_full()
            .overflow_x_scroll()
            .text_color(self.theme.colors.foreground1.to_gpui())
            .child(slides)
    }
}

/// Viewport clips inactive carousel slides and announces the active page.
pub struct CarouselViewport {
    id: ElementId,
    label: SharedString,
    active_page: usize,
    page_count: usize,
    theme: ResolvedTheme,
}
impl CarouselViewport {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        active_page: usize,
        page_count: usize,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            active_page,
            page_count,
            theme,
        }
    }
    pub fn render(self, active_slide: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        div()
            .id(self.id)
            .role(gpui::Role::Group)
            .aria_label(format!(
                "{}, slide {} of {}",
                self.label,
                self.active_page.saturating_add(1),
                self.page_count.max(1)
            ))
            .flex()
            .w_full()
            .overflow_hidden()
            .text_color(self.theme.colors.foreground1.to_gpui())
            .child(active_slide)
    }
}
