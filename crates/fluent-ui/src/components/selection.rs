//! Stateful radio, tab, and rating composites implemented from the Fluent
//! React selection models and keyboard contracts.

use gpui::prelude::*;
use gpui::{
    ClickEvent, Context, ElementId, FocusHandle, KeyDownEvent, KeyboardButton, Render,
    SharedString, Subscription, Window, div, px,
};

use crate::{Color, ResolvedTheme, foundations::Spacing};

use super::{
    ButtonSize,
    behavior::InteractionKey,
    forms::{FieldControl, FieldControlContext},
};

type ValueListener = dyn FnMut(&str, &mut Window, &mut gpui::App) + 'static;
type RatingListener = dyn FnMut(f64, &mut Window, &mut gpui::App) + 'static;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RadioGroupLayout {
    #[default]
    Vertical,
    Horizontal,
    HorizontalStacked,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RadioOption {
    pub value: String,
    pub label: SharedString,
    pub description: Option<SharedString>,
    pub disabled: bool,
}
impl RadioOption {
    pub fn new(value: impl Into<String>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            description: None,
            disabled: false,
        }
    }
    pub fn description(mut self, value: impl Into<SharedString>) -> Self {
        self.description = Some(value.into());
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

pub struct RadioGroup {
    id: ElementId,
    label: SharedString,
    options: Vec<RadioOption>,
    name: SharedString,
    value: Option<String>,
    default_value: Option<String>,
    current_value: Option<String>,
    active: Option<usize>,
    focus_handles: Vec<FocusHandle>,
    layout: RadioGroupLayout,
    disabled: bool,
    required: bool,
    required_explicit: bool,
    accessibility_id: Option<SharedString>,
    field_description: Option<SharedString>,
    theme: ResolvedTheme,
    on_change: Option<Box<ValueListener>>,
}

impl RadioGroup {
    pub const KIND: super::ComponentKind = super::ComponentKind::RadioGroup;
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        options: Vec<RadioOption>,
        theme: ResolvedTheme,
    ) -> Self {
        let active = options.iter().position(|item| !item.disabled);
        Self {
            id: id.into(),
            label: label.into(),
            options,
            name: "fluent-radio-group".into(),
            value: None,
            default_value: None,
            current_value: None,
            active,
            focus_handles: Vec::new(),
            layout: RadioGroupLayout::Vertical,
            disabled: false,
            required: false,
            required_explicit: false,
            accessibility_id: None,
            field_description: None,
            theme,
            on_change: None,
        }
    }
    pub fn name(mut self, name: impl Into<SharedString>) -> Self {
        self.name = name.into();
        self
    }
    pub fn value(mut self, value: impl Into<String>) -> Self {
        let value = value.into();
        self.active = self
            .options
            .iter()
            .position(|option| option.value == value && !option.disabled)
            .or(self.active);
        self.current_value = Some(value.clone());
        self.value = Some(value);
        self
    }
    pub fn default_value(mut self, value: impl Into<String>) -> Self {
        let value = value.into();
        self.active = self
            .options
            .iter()
            .position(|option| option.value == value && !option.disabled)
            .or(self.active);
        self.current_value = Some(value.clone());
        self.default_value = Some(value);
        self
    }
    pub fn layout(mut self, layout: RadioGroupLayout) -> Self {
        self.layout = layout;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn required(mut self, required: bool) -> Self {
        self.required = required;
        self.required_explicit = true;
        self
    }
    pub fn on_change(
        mut self,
        listener: impl FnMut(&str, &mut Window, &mut gpui::App) + 'static,
    ) -> Self {
        self.on_change = Some(Box::new(listener));
        self
    }
    fn selected(&self) -> Option<&str> {
        self.value.as_deref().or(self.current_value.as_deref())
    }
    fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(option) = self
            .options
            .get(index)
            .filter(|option| !option.disabled && !self.disabled)
        else {
            return;
        };
        let value = option.value.clone();
        self.active = Some(index);
        if self.value.is_none() {
            self.current_value = Some(value.clone());
        }
        if let Some(listener) = &mut self.on_change {
            listener(&value, window, cx);
        }
        cx.notify();
    }
    fn handle_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled || self.options.is_empty() {
            return;
        }
        let (forward_key, backward_key) = if self.layout == RadioGroupLayout::Vertical {
            ("arrowdown", "arrowup")
        } else {
            ("arrowright", "arrowleft")
        };
        let forward = key.eq_ignore_ascii_case(forward_key);
        let backward = key.eq_ignore_ascii_case(backward_key);
        let target = match key.to_ascii_lowercase().as_str() {
            "home" => self.options.iter().position(|item| !item.disabled),
            "end" => self.options.iter().rposition(|item| !item.disabled),
            _ if forward || backward => {
                let start = self
                    .active
                    .unwrap_or(if forward { self.options.len() - 1 } else { 0 });
                (1..=self.options.len()).find_map(|step| {
                    let index = if forward {
                        (start + step) % self.options.len()
                    } else {
                        (start + self.options.len() - step % self.options.len())
                            % self.options.len()
                    };
                    (!self.options[index].disabled).then_some(index)
                })
            }
            _ => None,
        };
        if let Some(index) = target {
            self.choose(index, window, cx);
            if let Some(focus_handle) = self.focus_handles.get(index) {
                window.focus(focus_handle, cx);
            }
        }
    }
}

impl Render for RadioGroup {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.theme.colors;
        while self.focus_handles.len() < self.options.len() {
            self.focus_handles.push(cx.focus_handle());
        }
        self.focus_handles.truncate(self.options.len());
        let selected = self.selected().map(str::to_owned);
        let tab_stop_index = selected
            .as_deref()
            .and_then(|value| {
                self.options
                    .iter()
                    .position(|option| option.value == value && !option.disabled)
            })
            .or_else(|| self.options.iter().position(|option| !option.disabled));
        let horizontal = self.layout != RadioGroupLayout::Vertical;
        let mut root = div()
            .id(self.id.clone())
            .role(gpui::Role::RadioGroup)
            .aria_label(self.label.clone())
            .flex()
            .gap(px(Spacing::SMALL));
        if let Some(accessibility_id) = self.accessibility_id.clone() {
            root = root.accessibility_id(accessibility_id);
        }
        let mut descriptions = Vec::new();
        if self.required {
            descriptions.push("Required".to_owned());
        }
        if let Some(description) = &self.field_description {
            descriptions.push(description.to_string());
        }
        if !descriptions.is_empty() {
            root = root.aria_description(descriptions.join(". "));
        }
        root = if horizontal {
            root.flex_row().items_center()
        } else {
            root.flex_col()
        };
        if self.disabled {
            root = root.opacity(0.6);
        }
        for index in 0..self.options.len() {
            let option = self.options[index].clone();
            let checked = selected.as_deref() == Some(option.value.as_str());
            let disabled = self.disabled || option.disabled;
            let mut radio = div()
                .id(format!("{:?}-radio-{index}", self.id))
                .role(gpui::Role::RadioButton)
                .aria_label(option.label.clone())
                .aria_selected(checked)
                .flex()
                .items_start()
                .gap(px(Spacing::SMALL))
                .px(px(Spacing::XS))
                .py(px(Spacing::XXS));
            radio = radio.child(
                div()
                    .size(px(18.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .border_1()
                    .border_color(if checked {
                        colors.brand_background.to_gpui()
                    } else {
                        colors.stroke1.to_gpui()
                    })
                    .bg(colors.background1.to_gpui())
                    .child(if checked {
                        div()
                            .size(px(8.0))
                            .rounded_full()
                            .bg(colors.brand_background.to_gpui())
                    } else {
                        div().size(px(1.0))
                    }),
            );
            let mut text = div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .text_color(if disabled {
                    colors.foreground_disabled.to_gpui()
                } else {
                    colors.foreground1.to_gpui()
                })
                .child(option.label.clone());
            if let Some(description) = option.description {
                text = text.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(colors.foreground2.to_gpui())
                        .child(description),
                );
            }
            radio = radio.child(text);
            if !disabled {
                radio = radio
                    .focusable()
                    .tab_stop(tab_stop_index == Some(index))
                    .track_focus(&self.focus_handles[index])
                    .hover(move |style| style.bg(colors.background2.to_gpui()))
                    .on_click(cx.listener(
                        move |this, event: &ClickEvent, window, cx| {
                            if matches!(event, ClickEvent::Keyboard(key) if key.button != KeyboardButton::Space) {
                                return;
                            }
                            this.choose(index, window, cx);
                        },
                    ));
            }
            root = root.child(radio);
        }
        root.on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            this.handle_key(&event.keystroke.key, window, cx)
        }))
    }
}

impl FieldControl for RadioGroup {
    fn apply_field_context(mut self, field: FieldControlContext) -> Self {
        if let Some(label) = field.label {
            self.label = label;
        }
        self.accessibility_id = Some(field.control_id);
        if !self.required_explicit {
            self.required = field.required;
        }
        self.field_description = field.description;
        self
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TabListAppearance {
    #[default]
    Transparent,
    Subtle,
    SubtleCircular,
    FilledCircular,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabItem {
    pub value: String,
    pub label: SharedString,
    pub panel: Option<SharedString>,
    pub disabled: bool,
}
impl TabItem {
    pub fn new(value: impl Into<String>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            panel: None,
            disabled: false,
        }
    }
    pub fn panel(mut self, text: impl Into<SharedString>) -> Self {
        self.panel = Some(text.into());
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

pub struct TabList {
    id: ElementId,
    tabs: Vec<TabItem>,
    selected_value: Option<String>,
    default_selected_value: Option<String>,
    current_value: Option<String>,
    active: Option<usize>,
    focus_handles: Vec<FocusHandle>,
    focus_subscriptions: Vec<Option<Subscription>>,
    appearance: TabListAppearance,
    vertical: bool,
    disabled: bool,
    select_on_focus: bool,
    size: ButtonSize,
    theme: ResolvedTheme,
    on_select: Option<Box<ValueListener>>,
}
impl TabList {
    pub const KIND: super::ComponentKind = super::ComponentKind::TabList;
    pub fn new(id: impl Into<ElementId>, tabs: Vec<TabItem>, theme: ResolvedTheme) -> Self {
        let active = tabs.iter().position(|tab| !tab.disabled);
        Self {
            id: id.into(),
            tabs,
            selected_value: None,
            default_selected_value: None,
            current_value: None,
            active,
            focus_handles: Vec::new(),
            focus_subscriptions: Vec::new(),
            appearance: TabListAppearance::Transparent,
            vertical: false,
            disabled: false,
            select_on_focus: false,
            size: ButtonSize::Medium,
            theme,
            on_select: None,
        }
    }
    pub fn selected_value(mut self, value: impl Into<String>) -> Self {
        let value = value.into();
        self.active = self
            .tabs
            .iter()
            .position(|tab| tab.value == value && !tab.disabled)
            .or(self.active);
        self.current_value = Some(value.clone());
        self.selected_value = Some(value);
        self
    }
    pub fn default_selected_value(mut self, value: impl Into<String>) -> Self {
        let value = value.into();
        self.active = self
            .tabs
            .iter()
            .position(|tab| tab.value == value && !tab.disabled)
            .or(self.active);
        self.current_value = Some(value.clone());
        self.default_selected_value = Some(value);
        self
    }
    pub fn appearance(mut self, appearance: TabListAppearance) -> Self {
        self.appearance = appearance;
        self
    }
    pub fn vertical(mut self, vertical: bool) -> Self {
        self.vertical = vertical;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn select_tab_on_focus(mut self, select: bool) -> Self {
        self.select_on_focus = select;
        self
    }
    pub fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }
    pub fn on_select(
        mut self,
        listener: impl FnMut(&str, &mut Window, &mut gpui::App) + 'static,
    ) -> Self {
        self.on_select = Some(Box::new(listener));
        self
    }
    fn selected(&self) -> Option<&str> {
        self.selected_value
            .as_deref()
            .or(self.current_value.as_deref())
    }
    fn select(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self
            .tabs
            .get(index)
            .filter(|tab| !tab.disabled && !self.disabled)
        else {
            return;
        };
        self.active = Some(index);
        let value = tab.value.clone();
        if self.selected_value.is_none() {
            self.current_value = Some(value.clone());
        }
        if let Some(listener) = &mut self.on_select {
            listener(&value, window, cx);
        }
        cx.notify();
    }
    fn handle_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled || self.tabs.is_empty() {
            return;
        }
        let forward_key = if self.vertical {
            "arrowdown"
        } else {
            "arrowright"
        };
        let back_key = if self.vertical {
            "arrowup"
        } else {
            "arrowleft"
        };
        let target = if key.eq_ignore_ascii_case(forward_key) || key.eq_ignore_ascii_case(back_key)
        {
            let forward = key.eq_ignore_ascii_case(forward_key);
            let start = self
                .active
                .unwrap_or(if forward { self.tabs.len() - 1 } else { 0 });
            (1..=self.tabs.len()).find_map(|step| {
                let index = if forward {
                    (start + step) % self.tabs.len()
                } else {
                    (start + self.tabs.len() - step % self.tabs.len()) % self.tabs.len()
                };
                (!self.tabs[index].disabled).then_some(index)
            })
        } else if key.eq_ignore_ascii_case("home") {
            self.tabs.iter().position(|tab| !tab.disabled)
        } else if key.eq_ignore_ascii_case("end") {
            self.tabs.iter().rposition(|tab| !tab.disabled)
        } else {
            None
        };
        if let Some(index) = target {
            self.active = Some(index);
            if let Some(focus_handle) = self.focus_handles.get(index) {
                window.focus(focus_handle, cx);
            }
            cx.notify();
        }
    }
}

impl Render for TabList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.theme.colors;
        while self.focus_handles.len() < self.tabs.len() {
            self.focus_handles.push(cx.focus_handle());
            self.focus_subscriptions.push(None);
        }
        self.focus_handles.truncate(self.tabs.len());
        self.focus_subscriptions.truncate(self.tabs.len());
        for index in 0..self.tabs.len() {
            if !self.tabs[index].disabled && self.focus_subscriptions[index].is_none() {
                let focus_handle = self.focus_handles[index].clone();
                self.focus_subscriptions[index] =
                    Some(cx.on_focus(&focus_handle, window, move |this, window, cx| {
                        this.active = Some(index);
                        if this.select_on_focus {
                            this.select(index, window, cx);
                        } else {
                            cx.notify();
                        }
                    }));
            }
        }
        let selected = self.selected().map(str::to_owned);
        let tab_stop_index = selected
            .as_deref()
            .and_then(|value| {
                self.tabs
                    .iter()
                    .position(|tab| tab.value == value && !tab.disabled)
            })
            .or_else(|| self.tabs.iter().position(|tab| !tab.disabled));
        let (height, font) = match self.size {
            ButtonSize::Small => (28.0, 12.0),
            ButtonSize::Medium => (36.0, 14.0),
            ButtonSize::Large => (44.0, 16.0),
        };
        let mut root = div()
            .id(self.id.clone())
            .role(gpui::Role::TabList)
            .aria_orientation(if self.vertical {
                gpui::Orientation::Vertical
            } else {
                gpui::Orientation::Horizontal
            })
            .flex()
            .gap(px(Spacing::XXS));
        root = if self.vertical {
            root.flex_col()
        } else {
            root.flex_row()
        };
        for index in 0..self.tabs.len() {
            let tab = self.tabs[index].clone();
            let is_selected = selected.as_deref() == Some(tab.value.as_str());
            let disabled = tab.disabled || self.disabled;
            let (background, foreground, radius) = match self.appearance {
                TabListAppearance::Transparent => (
                    if is_selected {
                        colors.background2
                    } else {
                        Color::TRANSPARENT
                    },
                    colors.foreground1,
                    0.0,
                ),
                TabListAppearance::Subtle => (
                    if is_selected {
                        colors.subtle_pressed
                    } else {
                        Color::TRANSPARENT
                    },
                    colors.foreground1,
                    0.0,
                ),
                TabListAppearance::SubtleCircular => (
                    if is_selected {
                        colors.background2
                    } else {
                        Color::TRANSPARENT
                    },
                    colors.foreground1,
                    16.0,
                ),
                TabListAppearance::FilledCircular => (
                    if is_selected {
                        colors.brand_background
                    } else {
                        colors.background2
                    },
                    if is_selected {
                        colors.foreground_on_brand
                    } else {
                        colors.foreground1
                    },
                    16.0,
                ),
            };
            let mut button = div()
                .id(format!("{:?}-tab-{index}", self.id))
                .role(gpui::Role::Tab)
                .aria_label(tab.label.clone())
                .aria_selected(is_selected)
                .flex()
                .items_center()
                .justify_center()
                .h(px(height))
                .px(px(Spacing::MEDIUM))
                .rounded(px(radius))
                .bg(background.to_gpui())
                .text_color(if disabled {
                    colors.foreground_disabled.to_gpui()
                } else {
                    foreground.to_gpui()
                })
                .text_size(px(font))
                .font_weight(if is_selected {
                    gpui::FontWeight::SEMIBOLD
                } else {
                    gpui::FontWeight::NORMAL
                })
                .child(tab.label.clone());
            if !disabled {
                button = button
                    .focusable()
                    .tab_stop(tab_stop_index == Some(index))
                    .track_focus(&self.focus_handles[index])
                    .focus_visible(move |style| {
                        style.border_2().border_color(colors.focus_stroke.to_gpui())
                    })
                    .hover(move |style| style.bg(colors.background2_hover.to_gpui()))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.select(index, window, cx)),
                    )
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        this.handle_key(&event.keystroke.key, window, cx)
                    }));
            }
            root = root.child(button);
        }
        let panel = self
            .tabs
            .iter()
            .find(|tab| Some(tab.value.as_str()) == selected.as_deref())
            .and_then(|tab| tab.panel.clone());
        if let Some(panel) = panel {
            root = root.child(
                div()
                    .id("fluent-tab-panel")
                    .role(gpui::Role::TabPanel)
                    .aria_label("Selected tab content")
                    .child(panel),
            );
        }
        root
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RatingColor {
    Brand,
    Marigold,
    #[default]
    Neutral,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RatingSize {
    Small,
    Medium,
    Large,
    #[default]
    ExtraLarge,
}

pub struct Rating {
    id: ElementId,
    max: usize,
    step: f64,
    value: Option<f64>,
    current_value: f64,
    default_value: Option<f64>,
    hovered_value: Option<f64>,
    disabled: bool,
    read_only: bool,
    size: RatingSize,
    color: RatingColor,
    label: SharedString,
    item_label: Option<Box<dyn Fn(f64) -> String + 'static>>,
    theme: ResolvedTheme,
    on_change: Option<Box<RatingListener>>,
}
impl Rating {
    pub const KIND: super::ComponentKind = super::ComponentKind::Rating;
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            max: 5,
            step: 1.0,
            value: None,
            current_value: 0.0,
            default_value: None,
            hovered_value: None,
            disabled: false,
            read_only: false,
            size: RatingSize::ExtraLarge,
            color: RatingColor::Neutral,
            label: "Rating".into(),
            item_label: None,
            theme,
            on_change: None,
        }
    }
    pub fn max(mut self, max: usize) -> Self {
        self.max = max.max(2);
        self.current_value = self.current_value.min(self.max as f64);
        self
    }
    pub fn step(mut self, step: f64) -> Self {
        self.step = if step < 0.75 { 0.5 } else { 1.0 };
        self
    }
    pub fn value(mut self, value: f64) -> Self {
        let value = value.clamp(0.0, self.max as f64);
        self.value = Some(value);
        self.current_value = value;
        self
    }
    pub fn default_value(mut self, value: f64) -> Self {
        let value = value.clamp(0.0, self.max as f64);
        self.default_value = Some(value);
        self.current_value = value;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }
    pub fn size(mut self, size: ButtonSize) -> Self {
        self.size = match size {
            ButtonSize::Small => RatingSize::Small,
            ButtonSize::Medium => RatingSize::Medium,
            ButtonSize::Large => RatingSize::Large,
        };
        self
    }
    pub fn rating_size(mut self, size: RatingSize) -> Self {
        self.size = size;
        self
    }
    pub fn color(mut self, color: RatingColor) -> Self {
        self.color = color;
        self
    }
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }
    pub fn item_label(mut self, label: impl Fn(f64) -> String + 'static) -> Self {
        self.item_label = Some(Box::new(label));
        self
    }
    pub fn on_change(
        mut self,
        listener: impl FnMut(f64, &mut Window, &mut gpui::App) + 'static,
    ) -> Self {
        self.on_change = Some(Box::new(listener));
        self
    }
    fn current(&self) -> f64 {
        self.value.unwrap_or(self.current_value)
    }
    fn set_value(&mut self, value: f64, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled || self.read_only {
            return;
        }
        let value = (value / self.step).round() * self.step;
        let value = value.clamp(0.0, self.max as f64);
        if (value - self.current()).abs() < f64::EPSILON {
            return;
        }
        if self.value.is_none() {
            self.current_value = value;
        }
        if let Some(listener) = &mut self.on_change {
            listener(value, window, cx);
        }
        cx.notify();
    }
    fn color_value(&self) -> Color {
        match self.color {
            RatingColor::Brand => self.theme.colors.brand_background,
            RatingColor::Marigold => super::display::token_color(
                self.theme,
                "colorPaletteMarigoldForeground2",
                self.theme.colors.warning_foreground,
            ),
            RatingColor::Neutral => self.theme.colors.foreground1,
        }
    }
}
impl Render for Rating {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let size = match self.size {
            RatingSize::Small => 16.0,
            RatingSize::Medium => 20.0,
            RatingSize::Large => 24.0,
            RatingSize::ExtraLarge => 28.0,
        };
        let value = self.hovered_value.unwrap_or_else(|| self.current());
        let star_color = self.color_value().to_gpui();
        let disabled = self.disabled || self.read_only;
        let mut root = div()
            .id(self.id.clone())
            .role(gpui::Role::RadioGroup)
            .aria_label(self.label.clone())
            .flex()
            .items_center()
            .gap(px(Spacing::XXS));
        if self.disabled {
            root = root.opacity(0.55);
        }
        for number in 1..=self.max {
            let number = number as f64;
            let fill = (value - (number - 1.0)).clamp(0.0, 1.0);
            let mut star = div()
                .id(format!("{:?}-star-{}", self.id, number as usize))
                .relative()
                .size(px(size))
                .text_size(px(size))
                .child("☆");
            if fill > 0.0 {
                star = star.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .h_full()
                        .w(px(size * fill as f32))
                        .overflow_hidden()
                        .text_color(star_color)
                        .child("★"),
                );
            }
            if !disabled {
                let steps = if self.step < 1.0 {
                    [number - 0.5, number]
                } else {
                    [number, number]
                };
                for (part, target) in steps.into_iter().enumerate() {
                    if part == 1 || self.step < 1.0 {
                        let left_half = part == 0 && self.step < 1.0;
                        let item_label = self
                            .item_label
                            .as_ref()
                            .map(|label| label(target))
                            .unwrap_or_else(|| target.to_string());
                        let is_selected = (self.current() - target).abs() < f64::EPSILON;
                        let mut hit = div()
                            .id(format!("{:?}-rating-{}-{part}", self.id, number as usize))
                            .absolute()
                            .top_0()
                            .h_full()
                            .w(if self.step < 1.0 {
                                px(size * 0.5)
                            } else {
                                px(size)
                            });
                        hit = if self.step < 1.0 && !left_half {
                            hit.right_0()
                        } else {
                            hit.left_0()
                        };
                        hit = hit
                            .role(gpui::Role::RadioButton)
                            .aria_label(item_label)
                            .aria_selected(is_selected)
                            .focusable()
                            .tab_stop(
                                is_selected || self.current() == 0.0 && number == 1.0 && part == 0,
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.set_value(target, window, cx)
                            }))
                            .on_hover(cx.listener(move |this, entered, _window, cx| {
                                this.hovered_value = if *entered { Some(target) } else { None };
                                cx.notify();
                            }));
                        star = star.child(hit);
                    }
                }
            }
            root = root.child(star);
        }
        if !disabled {
            root = root.on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = match event.keystroke.key.to_ascii_lowercase().as_str() {
                    "arrowright" | "arrowup" => InteractionKey::ArrowRight,
                    "arrowleft" | "arrowdown" => InteractionKey::ArrowLeft,
                    "home" => InteractionKey::Home,
                    "end" => InteractionKey::End,
                    _ => return,
                };
                this.set_value(
                    match key {
                        InteractionKey::ArrowRight => this.current() + this.step,
                        InteractionKey::ArrowLeft => this.current() - this.step,
                        InteractionKey::Home => 0.0,
                        InteractionKey::End => this.max as f64,
                        _ => return,
                    },
                    window,
                    cx,
                );
            }));
        }
        root
    }
}

pub struct RatingDisplay {
    value: Option<f64>,
    count: Option<u64>,
    max: usize,
    compact: bool,
    size: ButtonSize,
    color: RatingColor,
    theme: ResolvedTheme,
}
impl RatingDisplay {
    pub const KIND: super::ComponentKind = super::ComponentKind::RatingDisplay;
    pub fn new(value: Option<f64>, theme: ResolvedTheme) -> Self {
        Self {
            value,
            count: None,
            max: 5,
            compact: false,
            size: ButtonSize::Medium,
            color: RatingColor::Neutral,
            theme,
        }
    }
    pub fn count(mut self, count: u64) -> Self {
        self.count = Some(count);
        self
    }
    pub fn max(mut self, max: usize) -> Self {
        self.max = max.max(2);
        self
    }
    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }
    pub fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }
    pub fn color(mut self, color: RatingColor) -> Self {
        self.color = color;
        self
    }
    pub fn render(self) -> gpui::AnyElement {
        let value = self.value.unwrap_or(0.0).clamp(0.0, self.max as f64);
        let size = match self.size {
            ButtonSize::Small => 14.0,
            ButtonSize::Medium => 18.0,
            ButtonSize::Large => 22.0,
        };
        let color = match self.color {
            RatingColor::Brand => self.theme.colors.brand_background,
            RatingColor::Marigold => super::display::token_color(
                self.theme,
                "colorPaletteMarigoldForeground2",
                self.theme.colors.warning_foreground,
            ),
            RatingColor::Neutral => self.theme.colors.foreground1,
        }
        .to_gpui();
        let count_text = self.count.map(format_count);
        let value_text = self.value.map(|value| format!("{value:.1}"));
        let accessible = format!(
            "{} out of {} stars{}",
            value_text.clone().unwrap_or_else(|| "No rating".into()),
            self.max,
            count_text
                .as_ref()
                .map(|count| format!(", {count} ratings"))
                .unwrap_or_default()
        );
        let mut root = div()
            .id("fluent-rating-display")
            .role(gpui::Role::Image)
            .aria_label(accessible)
            .flex()
            .items_center()
            .gap(px(Spacing::XS));
        if self.compact {
            root = root.child(div().text_size(px(size)).text_color(color).child("★"));
        } else {
            for index in 1..=self.max {
                let fill = (value - (index as f64 - 1.0)).clamp(0.0, 1.0);
                let mut star = div()
                    .relative()
                    .size(px(size))
                    .text_size(px(size))
                    .text_color(self.theme.colors.foreground3.to_gpui())
                    .child("☆");
                if fill > 0.0 {
                    star = star.child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .h_full()
                            .w(px(size * fill as f32))
                            .overflow_hidden()
                            .text_color(color)
                            .child("★"),
                    );
                }
                root = root.child(star);
            }
        }
        if let Some(value) = value_text {
            root = root.child(
                div()
                    .text_size(px(12.0))
                    .text_color(self.theme.colors.foreground1.to_gpui())
                    .child(value),
            );
        }
        if let Some(count) = count_text {
            root = root.child(
                div()
                    .text_size(px(12.0))
                    .text_color(self.theme.colors.foreground2.to_gpui())
                    .child(format!("({count})")),
            );
        }
        root.into_any_element()
    }
}

fn format_count(value: u64) -> String {
    let text = value.to_string();
    let mut out = String::new();
    for (index, ch) in text.chars().enumerate() {
        if index > 0 && (text.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}
