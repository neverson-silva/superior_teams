//! Carousel pages and their dedicated pagination controls.

use gpui::prelude::*;
use gpui::{
    Animation, AnimationExt, Context, ElementId, FocusHandle, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, SharedString,
    Subscription, Task, Window, canvas, div, px,
};
use std::{cell::RefCell, rc::Rc, time::Duration};

use crate::{ResolvedTheme, foundations::Spacing};

type ActiveIndexListener = dyn FnMut(usize, usize, &mut Window, &mut gpui::App) + 'static;
type IndexListener = dyn FnMut(&usize, &mut Window, &mut gpui::App) + 'static;
type DetailedActiveIndexListener =
    dyn FnMut(CarouselIndexChange, &mut Window, &mut gpui::App) + 'static;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CarouselIndexChangeType {
    Click,
    Drag,
    Autoplay,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CarouselIndexChange {
    pub index: usize,
    pub total_pages: usize,
    pub change_type: CarouselIndexChangeType,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CarouselAppearance {
    #[default]
    Flat,
    Elevated,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CarouselAlign {
    Start,
    #[default]
    Center,
    End,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CarouselMotion {
    #[default]
    Slide,
    Fade,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CarouselSlide {
    pub title: SharedString,
    pub content: SharedString,
}
impl CarouselSlide {
    pub fn new(title: impl Into<SharedString>, content: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            content: content.into(),
        }
    }
}

/// Stateful slide collection. `active_index` is the current navigation page;
/// `group_size` determines how many slides are visible on each page.
pub struct Carousel {
    id: ElementId,
    slides: Vec<CarouselSlide>,
    active_index: Option<usize>,
    current_index: usize,
    group_size: usize,
    circular: bool,
    appearance: CarouselAppearance,
    align: CarouselAlign,
    disabled: bool,
    autoplay: bool,
    autoplay_interval: Duration,
    motion: CarouselMotion,
    motion_duration: Duration,
    transition_generation: u64,
    last_change_forward: bool,
    draggable: bool,
    drag_start: Option<Point<Pixels>>,
    drag_delta: Option<Pixels>,
    hovered: bool,
    focused: bool,
    autoplay_timer: Task<()>,
    autoplay_generation: u64,
    autoplay_timer_running: bool,
    focus_handle: Option<FocusHandle>,
    previous_button_focus: Option<FocusHandle>,
    next_button_focus: Option<FocusHandle>,
    nav_focus_handles: Vec<FocusHandle>,
    nav_focus_subscriptions: Vec<Option<(Subscription, Subscription)>>,
    nav_focus_page: Option<usize>,
    nav_focused: bool,
    focus_in_subscription: Option<Subscription>,
    focus_out_subscription: Option<Subscription>,
    theme: ResolvedTheme,
    on_index_change: Option<Box<ActiveIndexListener>>,
    on_detailed_index_change: Option<Box<DetailedActiveIndexListener>>,
    on_autoplay_change: Option<Box<dyn FnMut(bool, &mut Window, &mut gpui::App) + 'static>>,
}

impl Carousel {
    pub const KIND: super::ComponentKind = super::ComponentKind::Carousel;

    pub fn new(id: impl Into<ElementId>, slides: Vec<CarouselSlide>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            slides,
            active_index: None,
            current_index: 0,
            group_size: 1,
            circular: false,
            appearance: CarouselAppearance::Flat,
            align: CarouselAlign::Center,
            disabled: false,
            autoplay: false,
            autoplay_interval: Duration::from_millis(4000),
            motion: CarouselMotion::Slide,
            motion_duration: Duration::from_millis(280),
            transition_generation: 0,
            last_change_forward: true,
            draggable: false,
            drag_start: None,
            drag_delta: None,
            hovered: false,
            focused: false,
            autoplay_timer: Task::ready(()),
            autoplay_generation: 0,
            autoplay_timer_running: false,
            focus_handle: None,
            previous_button_focus: None,
            next_button_focus: None,
            nav_focus_handles: Vec::new(),
            nav_focus_subscriptions: Vec::new(),
            nav_focus_page: None,
            nav_focused: false,
            focus_in_subscription: None,
            focus_out_subscription: None,
            theme,
            on_index_change: None,
            on_detailed_index_change: None,
            on_autoplay_change: None,
        }
    }

    pub fn active_index(mut self, index: usize) -> Self {
        self.active_index = Some(index);
        self.current_index = index;
        self
    }
    pub fn default_active_index(mut self, index: usize) -> Self {
        self.current_index = index;
        self
    }
    pub fn group_size(mut self, group_size: usize) -> Self {
        self.group_size = group_size.max(1);
        self
    }
    pub fn circular(mut self, circular: bool) -> Self {
        self.circular = circular;
        self
    }
    pub fn appearance(mut self, appearance: CarouselAppearance) -> Self {
        self.appearance = appearance;
        self
    }
    pub fn align(mut self, align: CarouselAlign) -> Self {
        self.align = align;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    /// Enable automatic page changes. Autoplay is off unless explicitly enabled.
    pub fn autoplay(mut self, enabled: bool) -> Self {
        self.autoplay = enabled;
        self
    }
    pub fn autoplay_interval(mut self, milliseconds: u64) -> Self {
        self.autoplay_interval = Duration::from_millis(milliseconds.max(1));
        self
    }
    pub fn motion(mut self, motion: CarouselMotion) -> Self {
        self.motion = motion;
        self
    }
    /// Set the native transition duration in milliseconds. Fluent's upstream
    /// spring duration is a physics tuning value, so this uses a fixed-time
    /// GPUI animation instead of mapping that value directly.
    pub fn motion_duration(mut self, milliseconds: u64) -> Self {
        self.motion_duration = Duration::from_millis(milliseconds.max(1));
        self
    }
    /// Allow mouse dragging across the slide viewport to change pages.
    /// Dragging is disabled by default, matching Fluent React's Carousel.
    pub fn draggable(mut self, enabled: bool) -> Self {
        self.draggable = enabled;
        self
    }
    pub fn on_autoplay_change(
        mut self,
        listener: impl FnMut(bool, &mut Window, &mut gpui::App) + 'static,
    ) -> Self {
        self.on_autoplay_change = Some(Box::new(listener));
        self
    }

    /// Toggle autoplay from a standalone `CarouselAutoplayButton` callback.
    pub fn set_autoplay(&mut self, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.autoplay == enabled {
            return;
        }
        self.autoplay = enabled;
        self.reset_autoplay_timer();
        if let Some(listener) = &mut self.on_autoplay_change {
            listener(enabled, window, cx);
        }
        self.schedule_autoplay(window, cx);
        cx.notify();
    }

    pub fn is_autoplaying(&self) -> bool {
        self.autoplay
    }
    pub fn on_active_index_change(
        mut self,
        listener: impl FnMut(usize, usize, &mut Window, &mut gpui::App) + 'static,
    ) -> Self {
        self.on_index_change = Some(Box::new(listener));
        self
    }
    /// Receive the page index, page count, and interaction that changed it.
    pub fn on_active_index_change_detailed(
        mut self,
        listener: impl FnMut(CarouselIndexChange, &mut Window, &mut gpui::App) + 'static,
    ) -> Self {
        self.on_detailed_index_change = Some(Box::new(listener));
        self
    }
    /// Updates a controlled active page from the owning view.
    pub fn set_active_index(&mut self, index: usize) {
        let previous_page = self.page();
        self.active_index = Some(index);
        self.current_index = index;
        let page = self.page();
        if !self.nav_focused {
            self.nav_focus_page = Some(page);
        }
        self.record_page_transition(
            previous_page,
            page,
            self.circular && previous_page + 1 == self.total_pages(),
        );
    }
    fn total_pages(&self) -> usize {
        self.slides.len().div_ceil(self.group_size)
    }
    fn page(&self) -> usize {
        self.active_index
            .unwrap_or(self.current_index)
            .min(self.total_pages().saturating_sub(1))
    }
    fn go_to(
        &mut self,
        page: usize,
        change_type: CarouselIndexChangeType,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.go_to_with_direction(page, None, change_type, window, cx);
    }
    fn go_to_with_direction(
        &mut self,
        page: usize,
        direction: Option<bool>,
        change_type: CarouselIndexChangeType,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let total = self.total_pages();
        if self.disabled || total == 0 {
            return;
        }
        let page = if self.circular {
            page % total
        } else {
            page.min(total - 1)
        };
        let previous_page = self.page();
        if page == previous_page {
            return;
        }
        if !self.nav_focused {
            self.nav_focus_page = Some(page);
        }
        if self.active_index.is_none() {
            self.current_index = page;
            self.record_page_transition(
                previous_page,
                page,
                direction.unwrap_or_else(|| {
                    page > previous_page
                        || (self.circular && page == 0 && previous_page + 1 == total)
                }),
            );
        }
        if let Some(listener) = &mut self.on_index_change {
            listener(page, total, window, cx);
        }
        if let Some(listener) = &mut self.on_detailed_index_change {
            listener(
                CarouselIndexChange {
                    index: page,
                    total_pages: total,
                    change_type,
                },
                window,
                cx,
            );
        }
        self.reset_autoplay_timer();
        self.schedule_autoplay(window, cx);
        cx.notify();
    }
    fn record_page_transition(&mut self, previous: usize, next: usize, forward: bool) {
        if previous != next {
            self.last_change_forward = forward;
            self.transition_generation = self.transition_generation.wrapping_add(1);
        }
    }
    fn step(
        &mut self,
        forward: bool,
        change_type: CarouselIndexChangeType,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let page = self.page();
        if forward {
            self.go_to_with_direction(page + 1, Some(true), change_type, window, cx);
        } else if self.circular {
            let previous = if page == 0 {
                self.total_pages().saturating_sub(1)
            } else {
                page - 1
            };
            self.go_to_with_direction(previous, Some(false), change_type, window, cx);
        } else if page > 0 {
            self.go_to_with_direction(page - 1, Some(false), change_type, window, cx);
        }
    }

    fn reset_autoplay_timer(&mut self) {
        self.autoplay_generation = self.autoplay_generation.wrapping_add(1);
        self.autoplay_timer = Task::ready(());
        self.autoplay_timer_running = false;
    }

    fn schedule_autoplay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.autoplay
            || self.hovered
            || self.focused
            || self.disabled
            || self.total_pages() < 2
            || self.autoplay_timer_running
        {
            return;
        }
        self.autoplay_timer_running = true;
        self.autoplay_generation = self.autoplay_generation.wrapping_add(1);
        let generation = self.autoplay_generation;
        let interval = self.autoplay_interval;
        let view = cx.weak_entity();
        self.autoplay_timer = window.spawn(cx, async move |cx| {
            cx.background_executor().timer(interval).await;
            let _ = cx.update(|window, app| {
                let _ = view.update(app, |this, cx| {
                    if this.autoplay_generation == generation
                        && this.autoplay
                        && !this.hovered
                        && !this.focused
                        && !this.disabled
                    {
                        this.autoplay_timer_running = false;
                        let next = this.page() + 1;
                        this.go_to(next, CarouselIndexChangeType::Autoplay, window, cx);
                    }
                });
            });
        });
    }
}

impl Render for Carousel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.focus_handle.is_none() {
            let focus_handle = cx.focus_handle();
            let focus_in_subscription =
                cx.on_focus_in(&focus_handle, window, |this, _window, cx| {
                    if !this.focused {
                        this.focused = true;
                        this.reset_autoplay_timer();
                        cx.notify();
                    }
                });
            let focus_out_subscription =
                cx.on_focus_out(&focus_handle, window, |this, _, window, cx| {
                    if this.focused {
                        this.focused = false;
                        this.schedule_autoplay(window, cx);
                        cx.notify();
                    }
                });
            self.focus_handle = Some(focus_handle);
            self.focus_in_subscription = Some(focus_in_subscription);
            self.focus_out_subscription = Some(focus_out_subscription);
        }
        let focus_handle = self
            .focus_handle
            .as_ref()
            .expect("Carousel focus handle is initialized")
            .clone();
        self.schedule_autoplay(window, cx);
        let colors = self.theme.colors;
        let total = self.total_pages();
        let page = self.page();
        while self.nav_focus_handles.len() < total {
            self.nav_focus_handles.push(cx.focus_handle());
            self.nav_focus_subscriptions.push(None);
        }
        self.nav_focus_handles.truncate(total);
        self.nav_focus_subscriptions.truncate(total);
        for index in 0..total {
            if self.nav_focus_subscriptions[index].is_none() {
                let focus_handle = self.nav_focus_handles[index].clone();
                let focus_in = cx.on_focus(&focus_handle, window, move |this, _, cx| {
                    this.nav_focus_page = Some(index);
                    this.nav_focused = true;
                    cx.notify();
                });
                let focus_out = cx.on_blur(&focus_handle, window, |this, _, cx| {
                    this.nav_focused = false;
                    cx.notify();
                });
                self.nav_focus_subscriptions[index] = Some((focus_in, focus_out));
            }
        }
        if total > 0 {
            let focus_page = self.nav_focus_page.get_or_insert(page);
            *focus_page = (*focus_page).min(total - 1);
        }
        let (previous_button_focus, next_button_focus) = if total > 1 {
            let previous = self
                .previous_button_focus
                .get_or_insert_with(|| cx.focus_handle())
                .clone();
            let next = self
                .next_button_focus
                .get_or_insert_with(|| cx.focus_handle())
                .clone();
            let previous_enabled = self.circular || page > 0;
            let next_enabled = self.circular || page + 1 < total;
            if !previous_enabled && previous.is_focused(window) && next_enabled {
                window.focus(&next, cx);
            } else if !next_enabled && next.is_focused(window) && previous_enabled {
                window.focus(&previous, cx);
            }
            (Some(previous), Some(next))
        } else {
            (None, None)
        };
        let start = page * self.group_size;
        let end = (start + self.group_size).min(self.slides.len());
        let mut root = div()
            .id(self.id.clone())
            .relative()
            .role(gpui::Role::Region)
            .aria_label("Carousel")
            .track_focus(&focus_handle)
            .flex()
            .flex_col()
            .gap(px(Spacing::MEDIUM));
        if self.appearance == CarouselAppearance::Elevated {
            root = root
                .p(px(Spacing::LARGE))
                .rounded_lg()
                .bg(colors.background2.to_gpui())
                .shadow(crate::foundations::Elevation::Level4.gpui_shadows(&self.theme));
        }
        let mut slides = div()
            .id("carousel-slides")
            .role(gpui::Role::Group)
            .aria_label(format!("Slide {} of {}", page + 1, total))
            .relative()
            .overflow_hidden()
            .flex()
            .gap(px(Spacing::MEDIUM));
        slides = match self.align {
            CarouselAlign::Start => slides.justify_start(),
            CarouselAlign::Center => slides.justify_center(),
            CarouselAlign::End => slides.justify_end(),
        };
        for index in start..end {
            let slide = &self.slides[index];
            slides = slides.child(
                div()
                    .id(format!("carousel-slide-{index}"))
                    .role(gpui::Role::Group)
                    .aria_label(format!("Slide {}: {}", index + 1, slide.title))
                    .flex()
                    .flex_col()
                    .gap(px(Spacing::SMALL))
                    .flex_1()
                    .p(px(Spacing::LARGE))
                    .rounded_md()
                    .border_1()
                    .border_color(colors.stroke2.to_gpui())
                    .bg(colors.background1.to_gpui())
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_size(px(16.0))
                            .child(slide.title.clone()),
                    )
                    .child(
                        div()
                            .text_color(colors.foreground2.to_gpui())
                            .child(slide.content.clone()),
                    ),
            );
        }
        if self.draggable && !self.disabled && total > 1 {
            let carousel_entity = cx.entity();
            let slide_viewport = canvas(
                move |bounds, window, _| {
                    let down_entity = carousel_entity.clone();
                    window.on_mouse_event(move |event: &MouseDownEvent, _, _, cx| {
                        if event.button == MouseButton::Left && bounds.contains(&event.position) {
                            down_entity.update(cx, |this, _| {
                                this.drag_start = Some(event.position);
                                this.drag_delta = Some(px(0.0));
                            });
                        }
                    });
                    let move_entity = carousel_entity.clone();
                    window.on_mouse_event(move |event: &MouseMoveEvent, _, _, cx| {
                        if !event.dragging() {
                            return;
                        }
                        move_entity.update(cx, |this, cx| {
                            if let Some(start) = this.drag_start {
                                this.drag_delta = Some(event.position.x - start.x);
                                cx.notify();
                            }
                        });
                    });
                    let up_entity = carousel_entity.clone();
                    window.on_mouse_event(move |event: &MouseUpEvent, _, window, cx| {
                        if event.button != MouseButton::Left {
                            return;
                        }
                        up_entity.update(cx, |this, cx| {
                            let Some(start) = this.drag_start.take() else {
                                return;
                            };
                            this.drag_delta = None;
                            cx.notify();
                            let horizontal_delta = event.position.x - start.x;
                            let swipe_threshold =
                                px((f32::from(bounds.size.width) * 0.18).max(48.0));
                            if horizontal_delta.abs() >= swipe_threshold {
                                this.step(
                                    horizontal_delta < px(0.0),
                                    CarouselIndexChangeType::Drag,
                                    window,
                                    cx,
                                );
                            }
                        });
                    });
                },
                |_, _, _, _| (),
            )
            .absolute()
            .inset_0();
            slides = slides.child(slide_viewport);
        }
        let slides = if let Some(drag_delta) = self.drag_delta {
            slides.left(drag_delta).into_any_element()
        } else if self.transition_generation == 0 {
            slides.into_any_element()
        } else {
            let animation_id = format!("carousel-page-transition-{}", self.transition_generation);
            let animation = Animation::new(self.motion_duration);
            match self.motion {
                CarouselMotion::Slide => {
                    let direction = if self.last_change_forward { 1.0 } else { -1.0 };
                    slides
                        .with_animation(animation_id, animation, move |slides, progress| {
                            slides.left(px(direction * (1.0 - progress) * 32.0))
                        })
                        .into_any_element()
                }
                CarouselMotion::Fade => slides
                    .with_animation(animation_id, animation, |slides, progress| {
                        slides.opacity(progress)
                    })
                    .into_any_element(),
            }
        };
        root = root.child(slides);
        if total > 1 {
            let previous_enabled = self.circular || page > 0;
            let next_enabled = self.circular || page + 1 < total;
            let mut controls = div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(Spacing::SMALL));
            let mut previous = div()
                .id("carousel-previous")
                .role(gpui::Role::Button)
                .aria_label("Previous page")
                .focusable()
                .tab_stop(previous_enabled && !self.disabled)
                .text_color(if previous_enabled && !self.disabled {
                    colors.foreground1.to_gpui()
                } else {
                    colors.foreground_disabled.to_gpui()
                })
                .px(px(Spacing::SMALL))
                .py(px(Spacing::XS))
                .child("‹");
            if let Some(focus_handle) = &previous_button_focus {
                previous = previous.track_focus(focus_handle);
            }
            if previous_enabled && !self.disabled {
                previous = previous.focusable().tab_stop(true).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.step(false, CarouselIndexChangeType::Click, window, cx)
                    },
                ));
            }
            let mut next = div()
                .id("carousel-next")
                .role(gpui::Role::Button)
                .aria_label("Next page")
                .focusable()
                .tab_stop(next_enabled && !self.disabled)
                .text_color(if next_enabled && !self.disabled {
                    colors.foreground1.to_gpui()
                } else {
                    colors.foreground_disabled.to_gpui()
                })
                .px(px(Spacing::SMALL))
                .py(px(Spacing::XS))
                .child("›");
            if let Some(focus_handle) = &next_button_focus {
                next = next.track_focus(focus_handle);
            }
            if next_enabled && !self.disabled {
                next =
                    next.focusable()
                        .tab_stop(true)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.step(true, CarouselIndexChangeType::Click, window, cx)
                        }));
            }
            controls = controls.child(previous).child(
                CarouselNav::new("carousel-nav", total, page, self.theme)
                    .appearance(self.appearance)
                    .focused_page(self.nav_focus_page.unwrap_or(page))
                    .focus_handles(self.nav_focus_handles.iter().take(total).cloned())
                    .on_focus_page_change(cx.listener(|this, page, _, cx| {
                        this.nav_focus_page = Some(*page);
                        cx.notify();
                    }))
                    .on_select(cx.listener(|this, page, window, cx| {
                        this.go_to(*page, CarouselIndexChangeType::Click, window, cx)
                    }))
                    .render(),
            );
            controls = controls.child(next);
            root = root.child(controls);
        }
        root.on_hover(cx.listener(|this, hovered, window, cx| {
            if this.hovered == *hovered {
                return;
            }
            this.hovered = *hovered;
            if *hovered {
                this.reset_autoplay_timer();
            } else {
                this.schedule_autoplay(window, cx);
            }
            cx.notify();
        }))
    }
}

/// Standalone pagination control used with or without a Carousel parent.
pub struct CarouselNav {
    id: ElementId,
    total_pages: usize,
    active_page: usize,
    focused_page: usize,
    focus_handles: Vec<FocusHandle>,
    appearance: CarouselAppearance,
    theme: ResolvedTheme,
    on_select: Option<Rc<RefCell<Box<IndexListener>>>>,
    on_focus_page_change: Option<Rc<RefCell<Box<IndexListener>>>>,
}

impl CarouselNav {
    pub const KIND: super::ComponentKind = super::ComponentKind::CarouselNav;
    pub fn new(
        id: impl Into<ElementId>,
        total_pages: usize,
        active_page: usize,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            total_pages,
            active_page,
            focused_page: active_page,
            focus_handles: Vec::new(),
            appearance: CarouselAppearance::Flat,
            theme,
            on_select: None,
            on_focus_page_change: None,
        }
    }
    pub fn appearance(mut self, appearance: CarouselAppearance) -> Self {
        self.appearance = appearance;
        self
    }
    pub fn focused_page(mut self, page: usize) -> Self {
        self.focused_page = page.min(self.total_pages.saturating_sub(1));
        self
    }
    pub fn focus_handles(mut self, handles: impl IntoIterator<Item = FocusHandle>) -> Self {
        self.focus_handles = handles.into_iter().collect();
        self
    }
    pub fn on_select(
        mut self,
        listener: impl FnMut(&usize, &mut Window, &mut gpui::App) + 'static,
    ) -> Self {
        self.on_select = Some(Rc::new(RefCell::new(Box::new(listener))));
        self
    }
    pub fn on_focus_page_change(
        mut self,
        listener: impl FnMut(&usize, &mut Window, &mut gpui::App) + 'static,
    ) -> Self {
        self.on_focus_page_change = Some(Rc::new(RefCell::new(Box::new(listener))));
        self
    }
    pub fn render(self) -> gpui::AnyElement {
        let mut root = div()
            .id(self.id)
            .role(gpui::Role::TabList)
            .aria_label("Carousel pagination")
            .flex()
            .items_center()
            .gap(px(Spacing::XS));
        let select_listener = self.on_select.clone();
        for page in 0..self.total_pages {
            let selected = page == self.active_page;
            let color = if selected {
                if self.appearance == CarouselAppearance::Elevated {
                    self.theme.colors.brand_background
                } else {
                    self.theme.colors.foreground1
                }
            } else {
                self.theme.colors.foreground3
            };
            let mut button = div()
                .id(format!("carousel-page-{page}"))
                .role(gpui::Role::Tab)
                .aria_label(format!("Page {} of {}", page + 1, self.total_pages))
                .aria_selected(selected)
                .focusable()
                .tab_stop(page == self.focused_page)
                .size(px(if selected { 9.0 } else { 7.0 }))
                .rounded_full()
                .bg(color.to_gpui());
            if let Some(listener) = select_listener.clone() {
                button = button.on_click({
                    let focus_listener = self.on_focus_page_change.clone();
                    move |_, window, cx| {
                        if let Some(focus_listener) = &focus_listener {
                            (focus_listener.borrow_mut())(&page, window, cx);
                        }
                        (listener.borrow_mut())(&page, window, cx);
                    }
                });
            }
            if let Some(focus_handle) = self.focus_handles.get(page) {
                button = button.track_focus(focus_handle);
                let handles = self.focus_handles.clone();
                let focus_listener = self.on_focus_page_change.clone();
                let total_pages = self.total_pages;
                button = button.on_key_down(move |event: &KeyDownEvent, window, cx| {
                    let next_page = match event.keystroke.key.to_ascii_lowercase().as_str() {
                        "arrowleft" => page.checked_sub(1),
                        "arrowright" if page + 1 < total_pages => Some(page + 1),
                        _ => None,
                    };
                    if let Some(next_page) = next_page {
                        if let Some(next_handle) = handles.get(next_page) {
                            window.focus(next_handle, cx);
                        }
                        if let Some(focus_listener) = &focus_listener {
                            (focus_listener.borrow_mut())(&next_page, window, cx);
                        }
                        cx.stop_propagation();
                    }
                });
            }
            root = root.child(button);
        }
        root.into_any_element()
    }
}
