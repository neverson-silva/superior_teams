//! Numeric controls: pointer/keyboard slider and editable spin button.

use gpui::prelude::*;
use gpui::{
    App, Autocapitalize, Bounds, ClipboardItem, Context, ElementId, ElementInputHandler,
    EntityInputHandler, FocusHandle, KeyDownEvent, KeyUpEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, SharedString, Subscription, Task,
    TextInputAction, TextInputConfiguration, TextRun, UTF16Selection, Window, canvas, div, point,
    px, size,
};
use std::ops::RangeInclusive;
use std::time::Duration;

const DEFAULT_SPIN_DELAY_MS: u64 = 300;
const MIN_SPIN_DELAY_MS: u64 = 80;
const MAX_SPIN_TIME_MS: u64 = 1_000;

use super::{
    ComponentKind,
    forms::{FieldControl, FieldControlContext, FieldSize, FieldValidationState},
};
use crate::{ResolvedTheme, foundations::Spacing};

type SliderListener = dyn FnMut(f64, &mut App) + 'static;
type NumberListener = dyn FnMut(f64, &mut App) + 'static;
type SpinButtonChangeListener = dyn FnMut(SpinButtonChange, &mut App) + 'static;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SliderOrientation {
    #[default]
    Horizontal,
    Vertical,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SliderSize {
    Small,
    #[default]
    Medium,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SliderAppearance {
    #[default]
    Brand,
    Neutral,
}

pub struct Slider {
    id: ElementId,
    label: SharedString,
    min: f64,
    max: f64,
    step: f64,
    value: f64,
    controlled: bool,
    disabled: bool,
    orientation: SliderOrientation,
    size: SliderSize,
    size_explicit: bool,
    required: bool,
    required_explicit: bool,
    accessibility_id: Option<SharedString>,
    field_description: Option<SharedString>,
    field_label_applied: bool,
    appearance: SliderAppearance,
    dragging: bool,
    marks: Vec<f64>,
    theme: ResolvedTheme,
    on_change: Option<Box<SliderListener>>,
}
impl Slider {
    pub const KIND: ComponentKind = ComponentKind::Slider;
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        min: f64,
        max: f64,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            min: min.min(max),
            max: max.max(min),
            step: 1.0,
            value: min,
            controlled: false,
            disabled: false,
            orientation: SliderOrientation::Horizontal,
            size: SliderSize::Medium,
            size_explicit: false,
            required: false,
            required_explicit: false,
            accessibility_id: None,
            field_description: None,
            field_label_applied: false,
            appearance: SliderAppearance::Brand,
            dragging: false,
            marks: Vec::new(),
            theme,
            on_change: None,
        }
    }
    /// Creates a Slider with Fluent's upstream defaults (`min=0`, `max=100`).
    pub fn with_defaults(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self::new(id, label, 0.0, 100.0, theme)
    }
    pub fn min(mut self, value: f64) -> Self {
        self.min = value;
        self.normalize_bounds();
        self.value = self.normalize(self.value);
        self
    }
    pub fn max(mut self, value: f64) -> Self {
        self.max = value;
        self.normalize_bounds();
        self.value = self.normalize(self.value);
        self
    }
    pub fn step(mut self, value: f64) -> Self {
        self.step = value.abs().max(f64::EPSILON);
        self.value = self.normalize(self.value);
        self
    }
    pub fn value(mut self, value: f64) -> Self {
        self.value = self.normalize(value);
        self.controlled = true;
        self
    }
    pub fn default_value(mut self, value: f64) -> Self {
        self.value = self.normalize(value);
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn orientation(mut self, value: SliderOrientation) -> Self {
        self.orientation = value;
        self
    }
    pub fn size(mut self, value: SliderSize) -> Self {
        self.size = value;
        self.size_explicit = true;
        self
    }
    pub fn required(mut self, required: bool) -> Self {
        self.required = required;
        self.required_explicit = true;
        self
    }
    pub fn appearance(mut self, value: SliderAppearance) -> Self {
        self.appearance = value;
        self
    }
    pub fn marks(mut self, values: impl IntoIterator<Item = f64>) -> Self {
        self.marks = values
            .into_iter()
            .filter(|value| *value >= self.min && *value <= self.max)
            .collect();
        self
    }
    pub fn on_change(mut self, listener: impl FnMut(f64, &mut App) + 'static) -> Self {
        self.on_change = Some(Box::new(listener));
        self
    }
    pub fn set_value(&mut self, value: f64) {
        self.value = self.normalize(value);
        self.controlled = true;
    }
    pub fn value_range(&self) -> RangeInclusive<f64> {
        self.min..=self.max
    }
    fn normalize(&self, value: f64) -> f64 {
        let value = value.clamp(self.min, self.max);
        let quantized = ((value - self.min) / self.step).round() * self.step + self.min;
        quantized.clamp(self.min, self.max)
    }
    fn normalize_bounds(&mut self) {
        if self.min > self.max {
            std::mem::swap(&mut self.min, &mut self.max);
        }
    }
    fn set(&mut self, value: f64, cx: &mut Context<Self>) {
        let value = self.normalize(value);
        if (value - self.value).abs() <= f64::EPSILON {
            return;
        }
        if !self.controlled {
            self.value = value;
        }
        if let Some(listener) = &mut self.on_change {
            listener(value, cx);
        }
        cx.notify();
    }
    fn pointer_value(
        &mut self,
        point: gpui::Point<gpui::Pixels>,
        bounds: Bounds<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) {
        let ratio = match self.orientation {
            SliderOrientation::Horizontal => {
                ((point.x - bounds.left()) / bounds.size.width).clamp(0.0, 1.0) as f64
            }
            SliderOrientation::Vertical => {
                (1.0 - ((point.y - bounds.top()) / bounds.size.height).clamp(0.0, 1.0)) as f64
            }
        };
        self.set(self.min + ratio * (self.max - self.min), cx);
    }
    fn keyboard(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if self.disabled {
            return;
        }
        match event.keystroke.key.to_ascii_lowercase().as_str() {
            "arrowright" | "arrowup" => self.set(self.value + self.step, cx),
            "arrowleft" | "arrowdown" => self.set(self.value - self.step, cx),
            "pageup" => self.set(self.value + self.step * 10.0, cx),
            "pagedown" => self.set(self.value - self.step * 10.0, cx),
            "home" => self.set(self.min, cx),
            "end" => self.set(self.max, cx),
            _ => {}
        }
    }
}
impl Render for Slider {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.theme.colors;
        let disabled = self.disabled;
        let range = self.max - self.min;
        let ratio = if range <= 0.0 {
            0.0
        } else {
            ((self.value - self.min) / range).clamp(0.0, 1.0)
        };
        let vertical = self.orientation == SliderOrientation::Vertical;
        let track_size = if self.size == SliderSize::Small {
            4.0
        } else {
            6.0
        };
        let fill_color = if self.appearance == SliderAppearance::Brand {
            colors.brand_background
        } else {
            colors.foreground2
        };
        let mut root = div()
            .id(self.id.clone())
            .flex()
            .flex_col()
            .gap(px(Spacing::XS))
            .w(px(if vertical { 44.0 } else { 320.0 }))
            .text_color(
                if disabled {
                    colors.foreground_disabled
                } else {
                    colors.foreground1
                }
                .to_gpui(),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_size(px(13.0))
                    .when(!self.field_label_applied, |header| {
                        header.child(self.label.clone())
                    })
                    .child(format_number(self.value)),
            );
        let track = if vertical {
            div()
                .id("slider-track")
                .relative()
                .w(px(track_size))
                .h(px(180.0))
                .mx(px(18.0))
                .my(px(Spacing::SMALL))
                .rounded_full()
                .bg(colors.stroke2.to_gpui())
                .child(
                    div()
                        .absolute()
                        .bottom_0()
                        .w_full()
                        .h(px(180.0 * ratio as f32))
                        .rounded_full()
                        .bg(fill_color.to_gpui()),
                )
                .child(
                    div()
                        .absolute()
                        .bottom(px(180.0 * ratio as f32 - 8.0))
                        .left(px(-7.0))
                        .size(px(20.0))
                        .rounded_full()
                        .border_2()
                        .border_color(fill_color.to_gpui())
                        .bg(colors.background1.to_gpui()),
                )
        } else {
            div()
                .id("slider-track")
                .relative()
                .w(px(320.0))
                .h(px(24.0))
                .flex()
                .items_center()
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .h(px(track_size))
                        .rounded_full()
                        .bg(colors.stroke2.to_gpui()),
                )
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .h(px(track_size))
                        .w(px(320.0 * ratio as f32))
                        .rounded_full()
                        .bg(fill_color.to_gpui()),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(320.0 * ratio as f32 - 8.0))
                        .size(px(20.0))
                        .rounded_full()
                        .border_2()
                        .border_color(fill_color.to_gpui())
                        .bg(colors.background1.to_gpui()),
                )
        };
        let entity = cx.entity();
        let disabled_pointer = self.disabled;
        let hit = canvas(
            move |bounds, window, _cx| {
                if disabled_pointer {
                    return;
                }
                let entity_for_down = entity.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, _, _, cx| {
                    if event.button == MouseButton::Left && bounds.contains(&event.position) {
                        entity_for_down.update(cx, |this, cx| {
                            this.dragging = true;
                            this.pointer_value(event.position, bounds, cx);
                        });
                    }
                });
                let entity_for_move = entity.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, _, _, cx| {
                    if event.dragging() {
                        entity_for_move.update(cx, |this, cx| {
                            if this.dragging {
                                this.pointer_value(event.position, bounds, cx);
                            }
                        });
                    }
                });
                let entity_for_up = entity.clone();
                window.on_mouse_event(move |_: &MouseUpEvent, _, _, cx| {
                    entity_for_up.update(cx, |this, cx| {
                        this.dragging = false;
                        cx.notify();
                    });
                });
            },
            |_, _, _, _| (),
        )
        .absolute()
        .inset_0();
        let track = div()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .child(track)
            .child(hit)
            .when(vertical, |el| el.h(px(200.0)).w(px(44.0)))
            .when(!vertical, |el| el.h(px(28.0)).w(px(320.0)))
            .on_key_down(
                cx.listener(|this, event: &KeyDownEvent, _window, cx| this.keyboard(event, cx)),
            );
        root = root.child(track);
        if !self.marks.is_empty() && !vertical {
            root = root.child(
                div()
                    .flex()
                    .justify_between()
                    .w(px(320.0))
                    .text_size(px(11.0))
                    .text_color(colors.foreground2.to_gpui())
                    .children(
                        self.marks
                            .iter()
                            .map(|value| div().child(format_number(*value))),
                    ),
            );
        }
        let mut root = root
            .role(gpui::Role::Slider)
            .aria_label(self.label.clone())
            .aria_orientation(if vertical {
                gpui::Orientation::Vertical
            } else {
                gpui::Orientation::Horizontal
            })
            .aria_min_numeric_value(self.min)
            .aria_max_numeric_value(self.max)
            .aria_numeric_value(self.value)
            .aria_numeric_value_step(self.step)
            .when(!disabled, |el| el.focusable().tab_stop(true))
            .when(disabled, |el| {
                el.text_color(colors.foreground_disabled.to_gpui())
            });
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
        root
    }
}

impl FieldControl for Slider {
    fn apply_field_context(mut self, field: FieldControlContext) -> Self {
        if let Some(label) = field.label {
            self.label = label;
            self.field_label_applied = true;
        }
        self.accessibility_id = Some(field.control_id);
        if !self.required_explicit {
            self.required = field.required;
        }
        if !self.size_explicit {
            self.size = match field.size {
                FieldSize::Small => SliderSize::Small,
                FieldSize::Medium | FieldSize::Large => SliderSize::Medium,
            };
        }
        self.field_description = field.description;
        self
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpinButtonSize {
    Small,
    #[default]
    Medium,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpinButtonAppearance {
    #[default]
    Outline,
    Underline,
    FilledDarker,
    FilledLighter,
}
/// Payload produced when a SpinButton value or formatted draft is committed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpinButtonChange {
    /// The committed numeric value. It is absent when a controlled formatted
    /// display string changed without changing the numeric `value` prop.
    pub value: Option<f64>,
    /// The user's committed text, when the edit changed the display string.
    pub display_value: Option<String>,
}
pub struct SpinButton {
    id: ElementId,
    label: SharedString,
    text: String,
    value: Option<f64>,
    pending_value: Option<Option<f64>>,
    display_value: Option<String>,
    previous_text_value: Option<String>,
    controlled: bool,
    min: Option<f64>,
    max: Option<f64>,
    step: f64,
    step_page: f64,
    precision: i32,
    precision_explicit: bool,
    disabled: bool,
    read_only: bool,
    invalid: bool,
    invalid_explicit: bool,
    required: bool,
    required_explicit: bool,
    size_explicit: bool,
    accessibility_id: Option<SharedString>,
    field_description: Option<SharedString>,
    spin_state: SpinButtonSpinState,
    cursor: usize,
    selection: Option<std::ops::Range<usize>>,
    selection_anchor: Option<usize>,
    marked_range: Option<std::ops::Range<usize>>,
    last_input_bounds: Option<Bounds<Pixels>>,
    is_selecting_text: bool,
    size: SpinButtonSize,
    appearance: SpinButtonAppearance,
    theme: ResolvedTheme,
    on_change: Option<Box<NumberListener>>,
    on_change_data: Option<Box<SpinButtonChangeListener>>,
    focus_handle: Option<FocusHandle>,
    blur_subscription: Option<Subscription>,
    repeat_task: Task<()>,
    repeat_generation: u64,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum SpinButtonSpinState {
    #[default]
    Rest,
    Up,
    Down,
}
impl SpinButton {
    pub const KIND: ComponentKind = ComponentKind::SpinButton;
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            text: "0".into(),
            value: Some(0.0),
            pending_value: None,
            display_value: None,
            previous_text_value: None,
            controlled: false,
            min: None,
            max: None,
            step: 1.0,
            step_page: 1.0,
            precision: 0,
            precision_explicit: false,
            disabled: false,
            read_only: false,
            invalid: false,
            invalid_explicit: false,
            required: false,
            required_explicit: false,
            size_explicit: false,
            accessibility_id: None,
            field_description: None,
            spin_state: SpinButtonSpinState::Rest,
            cursor: 1,
            selection: None,
            selection_anchor: None,
            marked_range: None,
            last_input_bounds: None,
            is_selecting_text: false,
            size: SpinButtonSize::Medium,
            appearance: SpinButtonAppearance::Outline,
            theme,
            on_change: None,
            on_change_data: None,
            focus_handle: None,
            blur_subscription: None,
            repeat_task: Task::ready(()),
            repeat_generation: 0,
        }
    }
    pub fn value(mut self, value: f64) -> Self {
        self.value = Some(value);
        self.pending_value = None;
        self.controlled = true;
        self.text = self.format(Some(value));
        self.reset_input_selection();
        self
    }
    /// Sets a controlled numeric value, including `None` for an empty control.
    pub fn optional_value(mut self, value: Option<f64>) -> Self {
        self.value = value;
        self.pending_value = None;
        self.controlled = true;
        self.text = self.format(value);
        self.reset_input_selection();
        self
    }
    pub fn default_value(mut self, value: f64) -> Self {
        self.value = Some(value);
        self.pending_value = None;
        self.text = self.format(Some(value));
        self.reset_input_selection();
        self
    }
    /// Sets the initial uncontrolled value, including `None` for an empty control.
    pub fn default_optional_value(mut self, value: Option<f64>) -> Self {
        self.value = value;
        self.pending_value = None;
        self.text = self.format(value);
        self.reset_input_selection();
        self
    }
    pub fn range(mut self, min: f64, max: f64, step: f64) -> Self {
        self.min = Some(min.min(max));
        self.max = Some(max.max(min));
        self.step = step.abs().max(f64::EPSILON);
        if !self.precision_explicit {
            self.precision = calculate_precision(self.step).max(0);
        }
        self.text = self.format(self.value);
        self.reset_input_selection();
        self
    }
    pub fn min(mut self, value: f64) -> Self {
        self.min = Some(value);
        self
    }
    pub fn max(mut self, value: f64) -> Self {
        self.max = Some(value);
        self
    }
    pub fn step(mut self, value: f64) -> Self {
        self.step = value;
        if !self.precision_explicit {
            self.precision = calculate_precision(value).max(0);
        }
        self.text = self.format(self.value);
        self.reset_input_selection();
        self
    }
    pub fn precision(mut self, places: i32) -> Self {
        self.precision = places.clamp(-308, 308);
        self.precision_explicit = true;
        self.text = self.format(self.value);
        self.reset_input_selection();
        self
    }
    /// Uses a controlled display string for a controlled numeric value.
    pub fn display_value(mut self, value: impl Into<String>) -> Self {
        self.display_value = Some(value.into());
        self.text = self.format(self.value);
        self.reset_input_selection();
        self
    }
    pub fn step_page(mut self, value: f64) -> Self {
        self.step_page = value.abs().max(f64::EPSILON);
        self
    }
    pub fn disabled(mut self, value: bool) -> Self {
        self.disabled = value;
        self
    }
    pub fn read_only(mut self, value: bool) -> Self {
        self.read_only = value;
        self
    }
    pub fn invalid(mut self, value: bool) -> Self {
        self.invalid = value;
        self.invalid_explicit = true;
        self
    }
    pub fn required(mut self, value: bool) -> Self {
        self.required = value;
        self.required_explicit = true;
        self
    }
    pub fn size(mut self, value: SpinButtonSize) -> Self {
        self.size = value;
        self.size_explicit = true;
        self
    }
    pub fn appearance(mut self, value: SpinButtonAppearance) -> Self {
        self.appearance = value;
        self
    }
    pub fn on_change(mut self, listener: impl FnMut(f64, &mut App) + 'static) -> Self {
        self.on_change = Some(Box::new(listener));
        self
    }
    /// Registers the complete React-style change payload, including draft text.
    pub fn on_change_data(
        mut self,
        listener: impl FnMut(SpinButtonChange, &mut App) + 'static,
    ) -> Self {
        self.on_change_data = Some(Box::new(listener));
        self
    }
    pub fn set_value(&mut self, value: f64) {
        self.value = Some(precision_round(value, self.precision));
        self.pending_value = None;
        self.controlled = true;
        self.text = self.format(self.value);
        self.reset_input_selection();
    }
    pub fn set_optional_value(&mut self, value: Option<f64>) {
        self.value = value.map(|value| precision_round(value, self.precision));
        self.pending_value = None;
        self.controlled = true;
        self.text = self.format(self.value);
        self.reset_input_selection();
    }
    fn format(&self, value: Option<f64>) -> String {
        let Some(value) = value else {
            return if self.controlled {
                self.display_value.clone().unwrap_or_default()
            } else {
                String::new()
            };
        };
        let rounded = precision_round(value, self.precision);
        if self.controlled {
            if let Some(display_value) = &self.display_value {
                return display_value.clone();
            }
        }
        if rounded == 0.0 {
            return "0".into();
        }
        let mut rendered = format!("{:.*}", self.precision.max(0) as usize, rounded);
        if rendered.contains('.') {
            while rendered.ends_with('0') {
                rendered.pop();
            }
            if rendered.ends_with('.') {
                rendered.pop();
            }
        }
        rendered
    }
    fn reset_input_selection(&mut self) {
        self.cursor = self.text.len();
        self.selection = None;
        self.selection_anchor = None;
        self.marked_range = None;
        self.is_selecting_text = false;
    }
    fn clamp(&self, value: f64) -> f64 {
        value
            .max(self.min.unwrap_or(f64::NEG_INFINITY))
            .min(self.max.unwrap_or(f64::INFINITY))
    }
    fn value_for_step(&self) -> Option<f64> {
        if self.text != self.format(self.value) {
            self.text
                .trim()
                .parse::<f64>()
                .ok()
                .or_else(|| self.pending_value.flatten().or(self.value))
        } else {
            self.pending_value.flatten().or(self.value)
        }
    }
    fn set(&mut self, value: Option<f64>, cx: &mut Context<Self>) {
        let value = value.map(|value| self.clamp(precision_round(value, self.precision)));
        let current = self.pending_value.unwrap_or(self.value);
        let changed = match (value, current) {
            (Some(value), Some(current)) => (value - current).abs() > f64::EPSILON,
            (None, None) => false,
            _ => true,
        };
        if !changed {
            self.text = self.format(self.value);
            self.reset_input_selection();
            cx.notify();
            return;
        }
        if !self.controlled {
            self.value = value;
            self.pending_value = None;
        } else {
            self.pending_value = Some(value);
        }
        self.text = self.format(if self.controlled { self.value } else { value });
        self.reset_input_selection();
        self.emit_change(
            SpinButtonChange {
                value,
                display_value: None,
            },
            cx,
        );
        cx.notify();
    }
    fn emit_change(&mut self, change: SpinButtonChange, cx: &mut Context<Self>) {
        if let (Some(listener), Some(value)) = (&mut self.on_change, change.value) {
            listener(value, cx);
        }
        if let Some(listener) = &mut self.on_change_data {
            listener(change, cx);
        }
    }
    fn commit_text(&mut self, cx: &mut Context<Self>) {
        if self.text == self.format(self.value) {
            self.previous_text_value = None;
            return;
        }
        let display_value = self.text.clone();
        let display_changed = self
            .previous_text_value
            .as_ref()
            .is_some_and(|previous| previous != &display_value);
        self.previous_text_value = None;
        if self.controlled {
            if display_changed {
                self.emit_change(
                    SpinButtonChange {
                        value: None,
                        display_value: Some(display_value),
                    },
                    cx,
                );
            }
            self.text = self.format(self.value);
            self.reset_input_selection();
            cx.notify();
        } else {
            let parsed_value = self
                .text
                .trim()
                .parse::<f64>()
                .ok()
                .map(|value| self.clamp(precision_round(value, self.precision)));
            let value_changed = match (parsed_value, self.value) {
                (Some(next), Some(current)) => (next - current).abs() > f64::EPSILON,
                (Some(_), None) => true,
                _ => false,
            };
            if value_changed {
                self.value = parsed_value;
                self.pending_value = None;
                if let (Some(listener), Some(value)) = (&mut self.on_change, parsed_value) {
                    listener(value, cx);
                }
            }
            if display_changed {
                if let Some(listener) = &mut self.on_change_data {
                    listener(
                        SpinButtonChange {
                            value: None,
                            display_value: Some(display_value),
                        },
                        cx,
                    );
                }
            }
            self.text = self.format(self.value);
            self.reset_input_selection();
            cx.notify();
        }
    }
    fn cancel_text(&mut self, cx: &mut Context<Self>) {
        self.previous_text_value = None;
        self.text = self.format(self.value);
        self.reset_input_selection();
        cx.notify();
    }
    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled || self.read_only {
            return;
        }
        let key = event.keystroke.key.to_ascii_lowercase();
        let modifiers = event.keystroke.modifiers;
        let secondary = modifiers.platform || modifiers.control;
        let selected = self.current_selection();
        if secondary && key == "a" {
            self.selection = Some(0..self.text.len());
            self.selection_anchor = Some(0);
            self.cursor = self.text.len();
            cx.stop_propagation();
            if let Some(handle) = &self.focus_handle {
                window.notify_text_selection_changed(handle);
            }
            cx.notify();
            return;
        }
        if secondary && key == "c" {
            cx.stop_propagation();
            if selected.start < selected.end {
                cx.write_to_clipboard(ClipboardItem::new_string(
                    self.text[selected.clone()].to_owned(),
                ));
            }
            return;
        }
        if secondary && key == "x" {
            cx.stop_propagation();
            if selected.start < selected.end {
                cx.write_to_clipboard(ClipboardItem::new_string(
                    self.text[selected.clone()].to_owned(),
                ));
                let range_utf16 = self.range_to_utf16(&selected);
                self.apply_native_edit(Some(range_utf16), "", false, None, window, cx);
            }
            return;
        }
        if secondary && key == "v" {
            cx.stop_propagation();
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                self.apply_native_edit(None, &text, false, None, window, cx);
            }
            return;
        }
        self.spin_state = match key.as_str() {
            "arrowup" | "pageup" => SpinButtonSpinState::Up,
            "arrowdown" | "pagedown" => SpinButtonSpinState::Down,
            "home" if !event.keystroke.modifiers.shift && self.min.is_some() => {
                SpinButtonSpinState::Down
            }
            "end" if !event.keystroke.modifiers.shift && self.max.is_some() => {
                SpinButtonSpinState::Up
            }
            _ => SpinButtonSpinState::Rest,
        };
        let edit_value = self
            .value_for_step()
            .unwrap_or_else(|| self.min.unwrap_or(0.0));
        match key.as_str() {
            "arrowup" => self.set(Some(edit_value + self.step), cx),
            "arrowdown" => self.set(Some(edit_value - self.step), cx),
            "pageup" => {
                cx.stop_propagation();
                self.set(Some(edit_value + self.step_page), cx);
            }
            "pagedown" => {
                cx.stop_propagation();
                self.set(Some(edit_value - self.step_page), cx);
            }
            "home" if !event.keystroke.modifiers.shift => {
                if let Some(min) = self.min {
                    self.set(Some(min), cx)
                }
            }
            "end" if !event.keystroke.modifiers.shift => {
                if let Some(max) = self.max {
                    self.set(Some(max), cx)
                }
            }
            "enter" => self.commit_text(cx),
            "escape" => self.cancel_text(cx),
            "home" if event.keystroke.modifiers.shift => {
                cx.stop_propagation();
                self.move_cursor(0, true, window, cx);
            }
            "end" if event.keystroke.modifiers.shift => {
                cx.stop_propagation();
                self.move_cursor(self.text.len(), true, window, cx);
            }
            "arrowleft" | "arrowright" => {
                cx.stop_propagation();
                let cursor = self.cursor;
                let target = if key == "arrowleft" {
                    if !modifiers.shift && selected.start < selected.end {
                        selected.start
                    } else if modifiers.platform {
                        0
                    } else if modifiers.control || modifiers.alt {
                        previous_word_boundary(&self.text, cursor)
                    } else {
                        previous_boundary(&self.text, cursor)
                    }
                } else if !modifiers.shift && selected.start < selected.end {
                    selected.end
                } else if modifiers.platform {
                    self.text.len()
                } else if modifiers.control || modifiers.alt {
                    next_word_boundary(&self.text, cursor)
                } else {
                    next_boundary(&self.text, cursor)
                };
                self.move_cursor(target, modifiers.shift, window, cx);
            }
            _ => {}
        }
    }
    fn key_up(&mut self, _event: &KeyUpEvent, cx: &mut Context<Self>) {
        if self.spin_state != SpinButtonSpinState::Rest {
            self.spin_state = SpinButtonSpinState::Rest;
            cx.notify();
        }
    }
    fn begin_text_edit(&mut self) {
        if self.previous_text_value.is_none() {
            self.previous_text_value = Some(self.text.clone());
        }
    }

    fn current_selection(&self) -> std::ops::Range<usize> {
        self.selection.clone().unwrap_or(self.cursor..self.cursor)
    }

    fn move_cursor(
        &mut self,
        offset: usize,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let offset = floor_char_boundary(&self.text, offset);
        if extend {
            let anchor = *self.selection_anchor.get_or_insert(self.cursor);
            self.selection = Some(anchor.min(offset)..anchor.max(offset));
        } else {
            self.selection = None;
            self.selection_anchor = None;
        }
        self.cursor = offset;
        if let Some(handle) = &self.focus_handle {
            window.notify_text_selection_changed(handle);
        }
        cx.notify();
    }

    fn range_from_utf16(&self, range: &std::ops::Range<usize>) -> std::ops::Range<usize> {
        utf16_to_byte(&self.text, range.start)..utf16_to_byte(&self.text, range.end)
    }

    fn range_to_utf16(&self, range: &std::ops::Range<usize>) -> std::ops::Range<usize> {
        byte_to_utf16(&self.text, range.start)..byte_to_utf16(&self.text, range.end)
    }

    fn apply_native_edit(
        &mut self,
        range_utf16: Option<std::ops::Range<usize>>,
        inserted_text: &str,
        marked: bool,
        marked_selection_utf16: Option<std::ops::Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled || self.read_only {
            return;
        }
        let range = range_utf16
            .as_ref()
            .map(|range| self.range_from_utf16(range))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.current_selection());
        let insertion = inserted_text.replace(['\r', '\n'], " ");
        let end = range.start + insertion.len();
        self.begin_text_edit();
        self.text.replace_range(range.clone(), &insertion);
        self.cursor = end.min(self.text.len());
        self.selection = None;
        self.selection_anchor = None;
        self.marked_range = (marked && !insertion.is_empty()).then_some(range.start..end);
        if let Some(selected) = marked_selection_utf16 {
            let anchor = range.start + utf16_to_byte(&insertion, selected.start);
            let head = range.start + utf16_to_byte(&insertion, selected.end);
            self.cursor = head.min(self.text.len());
            if anchor != head {
                self.selection = Some(anchor.min(head)..anchor.max(head));
                self.selection_anchor = Some(anchor);
            }
        }
        if let Some(handle) = &self.focus_handle {
            window.notify_text_input_changed(handle);
            window.notify_text_selection_changed(handle);
        }
        cx.notify();
    }

    fn accepts_text_input(&self) -> bool {
        !self.disabled && !self.read_only
    }

    fn start_repeat(&mut self, direction: f64, cx: &mut Context<Self>) {
        if self.disabled || self.read_only {
            return;
        }
        let value = if self.controlled {
            self.pending_value.flatten().or(self.value)
        } else {
            self.value_for_step()
        }
        .unwrap_or_else(|| self.min.unwrap_or(0.0));
        self.spin_state = if direction > 0.0 {
            SpinButtonSpinState::Up
        } else {
            SpinButtonSpinState::Down
        };
        self.commit_text(cx);
        self.set(Some(value + direction * self.step), cx);
        self.repeat_generation = self.repeat_generation.wrapping_add(1);
        let generation = self.repeat_generation;
        self.repeat_task = cx.spawn(async move |this, cx| {
            let mut delay_ms = DEFAULT_SPIN_DELAY_MS;
            let mut elapsed_ms = 0_u64;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(delay_ms))
                    .await;
                let should_continue = this
                    .update(cx, |this, cx| {
                        if this.repeat_generation != generation || this.disabled || this.read_only {
                            return false;
                        }
                        let next = this
                            .value_for_step()
                            .unwrap_or_else(|| this.min.unwrap_or(0.0))
                            + direction * this.step;
                        if this.max.is_some_and(|max| next > max)
                            || this.min.is_some_and(|min| next < min)
                        {
                            return false;
                        }
                        this.set(Some(next), cx);
                        true
                    })
                    .unwrap_or(false);
                if !should_continue {
                    break;
                }
                elapsed_ms = elapsed_ms.saturating_add(delay_ms);
                delay_ms = repeat_delay(elapsed_ms);
            }
        });
    }

    fn stop_repeat(&mut self) {
        self.repeat_generation = self.repeat_generation.wrapping_add(1);
        self.repeat_task = Task::ready(());
        self.spin_state = SpinButtonSpinState::Rest;
    }
}

impl EntityInputHandler for SpinButton {
    fn text_for_range(
        &mut self,
        range_utf16: std::ops::Range<usize>,
        adjusted_range: &mut Option<std::ops::Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        adjusted_range.replace(self.range_to_utf16(&range));
        Some(self.text[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let range = self.current_selection();
        Some(UTF16Selection {
            range: self.range_to_utf16(&range),
            reversed: !range.is_empty() && self.cursor == range.start,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<std::ops::Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        if let Some(handle) = &self.focus_handle {
            window.notify_text_input_changed(handle);
        }
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<std::ops::Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_native_edit(range_utf16, text, false, None, window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<std::ops::Range<usize>>,
        text: &str,
        selected_range_utf16: Option<std::ops::Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_native_edit(range_utf16, text, true, selected_range_utf16, window, cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: std::ops::Range<usize>,
        element_bounds: Bounds<Pixels>,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range_utf16);
        let line = shape_spin_text(&self.text, window);
        let x1 = line.x_for_index(range.start);
        let x2 = line.x_for_index(range.end);
        Some(Bounds::new(
            point(element_bounds.left() + x1, element_bounds.top()),
            size((x2 - x1).abs().max(px(1.0)), element_bounds.size.height),
        ))
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: std::ops::Range<usize>,
        element_bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range_utf16, element_bounds, window, cx)
            .into_iter()
            .collect()
    }

    fn character_index_for_point(
        &mut self,
        screen_point: Point<Pixels>,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let bounds = self.last_input_bounds?;
        let local = bounds.localize(&screen_point)?;
        Some(byte_to_utf16(
            &self.text,
            shape_spin_text(&self.text, window).closest_index_for_x(local.x),
        ))
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.range_from_utf16(&range_utf16);
        self.cursor = range.end;
        self.selection = (range.start < range.end).then_some(range.clone());
        self.selection_anchor = (range.start < range.end).then_some(range.start);
        if let Some(handle) = &self.focus_handle {
            window.notify_text_selection_changed(handle);
        }
        cx.notify();
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.text.encode_utf16().count())
    }

    fn accepts_text_input(&self, _window: &mut Window, _cx: &mut Context<Self>) -> bool {
        self.accepts_text_input()
    }

    fn text_input_configuration(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> TextInputConfiguration {
        TextInputConfiguration {
            autocorrect: false,
            autocapitalize: Autocapitalize::None,
            suggestions: false,
            input_action: TextInputAction::Done,
        }
    }
}

fn shape_spin_text(text: &str, window: &mut Window) -> gpui::ShapedLine {
    let style = window.text_style();
    let run = TextRun {
        len: text.len(),
        font: style.font(),
        color: style.color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(text.to_owned().into(), px(14.0), &[run], None)
}

fn cursor_for_point(
    text: &str,
    bounds: Bounds<Pixels>,
    screen_point: Point<Pixels>,
    window: &mut Window,
) -> usize {
    let local = bounds
        .localize(&screen_point)
        .unwrap_or_else(|| point((screen_point.x - bounds.left()).max(px(0.0)), px(0.0)));
    floor_char_boundary(
        text,
        shape_spin_text(text, window).closest_index_for_x(local.x),
    )
}

fn utf16_to_byte(text: &str, offset: usize) -> usize {
    let mut units = 0;
    for (byte, character) in text.char_indices() {
        let next_units = units + character.len_utf16();
        if offset < next_units {
            return byte;
        }
        units = next_units;
        if offset == units {
            return byte + character.len_utf8();
        }
    }
    text.len()
}

fn byte_to_utf16(text: &str, offset: usize) -> usize {
    text[..floor_char_boundary(text, offset.min(text.len()))]
        .encode_utf16()
        .count()
}

fn floor_char_boundary(text: &str, mut offset: usize) -> usize {
    offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

fn previous_boundary(text: &str, offset: usize) -> usize {
    text.char_indices()
        .map(|(index, _)| index)
        .take_while(|index| *index < offset)
        .last()
        .unwrap_or(0)
}

fn next_boundary(text: &str, offset: usize) -> usize {
    text.char_indices()
        .map(|(index, _)| index)
        .find(|index| *index > offset)
        .unwrap_or(text.len())
}

fn previous_word_boundary(text: &str, offset: usize) -> usize {
    let prefix = &text[..floor_char_boundary(text, offset)];
    let mut chars = prefix.char_indices().rev().peekable();
    while chars
        .peek()
        .is_some_and(|(_, character)| character.is_whitespace())
    {
        chars.next();
    }
    while chars
        .peek()
        .is_some_and(|(_, character)| !character.is_whitespace())
    {
        chars.next();
    }
    chars
        .peek()
        .map_or(0, |(index, character)| *index + character.len_utf8())
}

fn next_word_boundary(text: &str, offset: usize) -> usize {
    let start = floor_char_boundary(text, offset);
    let mut chars = text[start..].char_indices().peekable();
    while chars
        .peek()
        .is_some_and(|(_, character)| !character.is_whitespace())
    {
        chars.next();
    }
    while chars
        .peek()
        .is_some_and(|(_, character)| character.is_whitespace())
    {
        chars.next();
    }
    chars.peek().map_or(text.len(), |(index, _)| start + *index)
}

impl Render for SpinButton {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.focus_handle.is_none() {
            let focus_handle = cx.focus_handle();
            let blur_subscription = cx.on_blur(&focus_handle, window, |this, window, cx| {
                this.commit_text(cx);
                this.selection = None;
                this.selection_anchor = None;
                this.marked_range = None;
                this.is_selecting_text = false;
                if let Some(handle) = &this.focus_handle {
                    window.notify_text_selection_changed(handle);
                }
                cx.notify();
            });
            self.focus_handle = Some(focus_handle);
            self.blur_subscription = Some(blur_subscription);
        }
        let focus_handle = self
            .focus_handle
            .as_ref()
            .expect("SpinButton focus handle is initialized")
            .clone();
        let colors = self.theme.colors;
        let height = match self.size {
            SpinButtonSize::Small => 24.0,
            SpinButtonSize::Medium => 32.0,
        };
        let disabled = self.disabled;
        let up_pressed = self.spin_state == SpinButtonSpinState::Up;
        let down_pressed = self.spin_state == SpinButtonSpinState::Down;
        let filled = matches!(
            self.appearance,
            SpinButtonAppearance::FilledDarker | SpinButtonAppearance::FilledLighter
        );
        let border = if self.invalid {
            colors.danger_foreground
        } else {
            colors.stroke1
        };
        let background = match self.appearance {
            SpinButtonAppearance::FilledDarker => colors.background3,
            SpinButtonAppearance::Outline
            | SpinButtonAppearance::Underline
            | SpinButtonAppearance::FilledLighter => colors.background1,
        };
        let mut root = div()
            .id(self.id.clone())
            .role(gpui::Role::SpinButton)
            .aria_label(self.label.clone())
            .aria_numeric_value_step(self.step)
            .track_focus(&focus_handle)
            .flex()
            .items_center()
            .gap(px(Spacing::SMALL))
            .h(px(height))
            .px(px(Spacing::SMALL))
            .rounded_md()
            .border_1()
            .border_color(border.to_gpui())
            .bg(if disabled {
                colors.background2
            } else {
                background
            }
            .to_gpui())
            .text_color(
                if disabled {
                    colors.foreground_disabled
                } else {
                    colors.foreground1
                }
                .to_gpui(),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.key(event, window, cx);
                if let Some(handle) = &this.focus_handle {
                    window.notify_text_input_changed(handle);
                    window.notify_text_selection_changed(handle);
                }
            }))
            .on_key_up(cx.listener(|this, event: &KeyUpEvent, _window, cx| this.key_up(event, cx)));
        if let Some(accessibility_id) = self.accessibility_id.clone() {
            root = root.accessibility_id(accessibility_id);
        }
        let show_caret = !disabled && focus_handle.is_focused(window);
        let selection = self.selection.clone().unwrap_or(self.cursor..self.cursor);
        let marked = self.marked_range.clone().map(|range| {
            floor_char_boundary(&self.text, range.start)
                ..floor_char_boundary(&self.text, range.end.min(self.text.len()))
        });
        let mut boundaries = vec![0, self.text.len()];
        if selection.start < selection.end {
            boundaries.extend([selection.start, selection.end]);
        }
        if let Some(range) = &marked {
            boundaries.extend([range.start, range.end]);
        }
        if show_caret {
            boundaries.push(self.cursor);
        }
        boundaries.sort_unstable();
        boundaries.dedup();
        let mut text_editor = div()
            .relative()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .items_center()
            .text_size(px(14.0));
        for (index, boundary) in boundaries.iter().copied().enumerate() {
            if show_caret && boundary == self.cursor {
                text_editor =
                    text_editor.child(div().text_color(colors.focus_stroke.to_gpui()).child("│"));
            }
            let Some(next) = boundaries.get(index + 1).copied() else {
                continue;
            };
            if next == boundary {
                continue;
            }
            let mut segment = div().child(self.text[boundary..next].to_owned());
            if selection.start < selection.end && boundary < selection.end && next > selection.start
            {
                segment = segment.bg(colors.background1_selected.to_gpui());
            }
            if marked
                .as_ref()
                .is_some_and(|range| boundary < range.end && next > range.start)
            {
                segment = segment.underline();
            }
            text_editor = text_editor.child(segment);
        }
        let bounds_entity = cx.entity().clone();
        let input_entity = bounds_entity.clone();
        let input_focus_handle = focus_handle.clone();
        let pointer_focus_handle = input_focus_handle.clone();
        text_editor = text_editor.child(
            canvas(
                move |bounds, window, cx| {
                    let down_entity = bounds_entity.clone();
                    let down_focus = pointer_focus_handle.clone();
                    window.on_mouse_event(move |event: &MouseDownEvent, _, window, cx| {
                        if disabled
                            || event.button != MouseButton::Left
                            || !bounds.contains(&event.position)
                        {
                            return;
                        }
                        window.focus(&down_focus, cx);
                        let point = event.position;
                        down_entity.update(cx, |this, cx| {
                            this.cursor = cursor_for_point(&this.text, bounds, point, window);
                            this.selection = None;
                            this.selection_anchor = Some(this.cursor);
                            this.is_selecting_text = true;
                            if let Some(handle) = &this.focus_handle {
                                window.notify_text_selection_changed(handle);
                            }
                            cx.notify();
                        });
                    });
                    let move_entity = bounds_entity.clone();
                    window.on_mouse_event(move |event: &MouseMoveEvent, _, window, cx| {
                        if !event.dragging() {
                            return;
                        }
                        let point = event.position;
                        move_entity.update(cx, |this, cx| {
                            if !this.is_selecting_text {
                                return;
                            }
                            let offset = cursor_for_point(&this.text, bounds, point, window);
                            let anchor = this.selection_anchor.unwrap_or(offset);
                            this.cursor = offset;
                            this.selection = (anchor != offset)
                                .then_some(anchor.min(offset)..anchor.max(offset));
                            if let Some(handle) = &this.focus_handle {
                                window.notify_text_selection_changed(handle);
                            }
                            cx.notify();
                        });
                    });
                    let up_entity = bounds_entity.clone();
                    window.on_mouse_event(move |_: &MouseUpEvent, _, _, cx| {
                        up_entity.update(cx, |this, cx| {
                            this.is_selecting_text = false;
                            cx.notify();
                        });
                    });
                    bounds_entity.update(cx, |this, _| this.last_input_bounds = Some(bounds));
                },
                move |bounds, _, window, cx| {
                    window.handle_input(
                        &input_focus_handle,
                        ElementInputHandler::new(bounds, input_entity.clone()),
                        cx,
                    );
                },
            )
            .absolute()
            .inset_0(),
        );
        root = root.child(text_editor);
        if let Some(value) = self.pending_value.flatten().or(self.value) {
            root = root.aria_numeric_value(precision_round(value, self.precision));
        }
        if self.controlled
            && let Some(display_value) = &self.display_value
        {
            root = root.aria_value(display_value.clone());
        }
        root = root.when(!disabled, |el| el.focusable().tab_stop(true));
        if let Some(min) = self.min {
            root = root.aria_min_numeric_value(min);
        }
        if let Some(max) = self.max {
            root = root.aria_max_numeric_value(max);
        }
        let current_edit_value = self.pending_value.flatten().or(self.value);
        let down_disabled = disabled
            || self.read_only
            || current_edit_value.is_some_and(|value| self.min.is_some_and(|min| value <= min));
        let up_disabled = disabled
            || self.read_only
            || current_edit_value.is_some_and(|value| self.max.is_some_and(|max| value >= max));
        root = root.child(
            div()
                .flex()
                .flex_col()
                .gap(px(1.0))
                .child(
                    div()
                        .id("spin-up")
                        .role(gpui::Role::Button)
                        .aria_label("Increment value")
                        .focusable()
                        .tab_stop(false)
                        .text_size(px(10.0))
                        .text_color(if up_disabled {
                            colors.foreground_disabled.to_gpui()
                        } else if up_pressed {
                            colors.foreground2.to_gpui()
                        } else {
                            colors.foreground1.to_gpui()
                        })
                        .when(up_pressed, |button| {
                            button.bg(colors.subtle_pressed.to_gpui())
                        })
                        .child("▲")
                        .when(!up_disabled, |button| {
                            button
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.start_repeat(1.0, cx);
                                    }),
                                )
                                .on_mouse_up(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, _| {
                                        this.stop_repeat();
                                    }),
                                )
                                .on_mouse_up_out(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, _| {
                                        this.stop_repeat();
                                    }),
                                )
                                .on_mouse_exit(cx.listener(|this, _, _, _| this.stop_repeat()))
                        }),
                )
                .child(
                    div()
                        .id("spin-down")
                        .role(gpui::Role::Button)
                        .aria_label("Decrement value")
                        .focusable()
                        .tab_stop(false)
                        .text_size(px(10.0))
                        .text_color(if down_disabled {
                            colors.foreground_disabled.to_gpui()
                        } else if down_pressed {
                            colors.foreground2.to_gpui()
                        } else {
                            colors.foreground1.to_gpui()
                        })
                        .when(down_pressed, |button| {
                            button.bg(colors.subtle_pressed.to_gpui())
                        })
                        .child("▼")
                        .when(!down_disabled, |button| {
                            button
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.start_repeat(-1.0, cx);
                                    }),
                                )
                                .on_mouse_up(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, _| {
                                        this.stop_repeat();
                                    }),
                                )
                                .on_mouse_up_out(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, _| {
                                        this.stop_repeat();
                                    }),
                                )
                                .on_mouse_exit(cx.listener(|this, _, _, _| this.stop_repeat()))
                        }),
                ),
        );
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
        root.when(filled && !self.invalid, |el| el.border_0())
            .when(self.appearance == SpinButtonAppearance::Underline, |el| {
                el.rounded_none().border_0().border_b_1()
            })
    }
}

impl FieldControl for SpinButton {
    fn apply_field_context(mut self, field: FieldControlContext) -> Self {
        if let Some(label) = field.label {
            self.label = label;
        }
        self.accessibility_id = Some(field.control_id);
        if !self.required_explicit {
            self.required = field.required;
        }
        if !self.invalid_explicit {
            self.invalid = field.validation_state == FieldValidationState::Error;
        }
        if !self.size_explicit {
            self.size = match field.size {
                FieldSize::Small => SpinButtonSize::Small,
                FieldSize::Medium | FieldSize::Large => SpinButtonSize::Medium,
            };
        }
        self.field_description = field.description;
        self
    }
}

fn repeat_delay(elapsed_ms: u64) -> u64 {
    let progress = (elapsed_ms as f64 / MAX_SPIN_TIME_MS as f64).clamp(0.0, 1.0);
    (DEFAULT_SPIN_DELAY_MS as f64
        + (MIN_SPIN_DELAY_MS as f64 - DEFAULT_SPIN_DELAY_MS as f64) * progress)
        .round() as u64
}
fn precision_round(value: f64, precision: i32) -> f64 {
    let factor = 10_f64.powi(precision.clamp(-308, 308));
    ((value * factor + 0.5).floor()) / factor
}
fn calculate_precision(value: f64) -> i32 {
    let absolute = value.abs();
    let rendered = if value != 0.0 && (absolute < 1e-6 || absolute >= 1e21) {
        format!("{value:e}")
    } else {
        format!("{value}")
    };
    if let Some((_, decimals)) = rendered.split_once('.') {
        let decimals = decimals
            .split_once(['e', 'E'])
            .map_or(decimals, |(digits, _)| digits);
        return decimals.len().min(308) as i32;
    }
    let mantissa = rendered
        .split_once(['e', 'E'])
        .map_or(rendered.as_str(), |(mantissa, _)| mantissa);
    let trailing_zeroes = mantissa
        .chars()
        .rev()
        .take_while(|character| *character == '0')
        .count();
    if trailing_zeroes == 0 {
        0
    } else {
        -(trailing_zeroes.min(308) as i32)
    }
}
fn format_number(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DEFAULT_SPIN_DELAY_MS, MAX_SPIN_TIME_MS, MIN_SPIN_DELAY_MS, SpinButton,
        calculate_precision, precision_round, repeat_delay,
    };
    use crate::{ThemeId, ThemeResolver};

    #[test]
    fn spin_button_infers_step_precision_and_formats_without_padding() {
        let theme = ThemeResolver.resolve(ThemeId::FluentDefaultLight);
        let spin = SpinButton::new("spin", "Quantity", theme).range(0.0, 10.0, 0.25);
        assert_eq!(spin.precision, 2);
        assert_eq!(spin.format(Some(1.5)), "1.5");
        assert_eq!(spin.format(Some(1.999)), "2");
        assert_eq!(spin.format(Some(-1.125)), "-1.12");
        assert_eq!(calculate_precision(1.0), 0);
        assert_eq!(calculate_precision(0.125), 3);
        assert_eq!(calculate_precision(200.0), -2);
        assert_eq!(calculate_precision(32_100_012_300_000.0), -5);
        assert_eq!(calculate_precision(0.000_000_1), 0);
        assert_eq!(precision_round(-1.5, 0), -1.0);
        assert_eq!(precision_round(1.125, 2), 1.13);
        assert_eq!(precision_round(1_234.0, -1), 1_230.0);
        assert_eq!(precision_round(1_234.0, -3), 1_000.0);
        assert_eq!(precision_round(1_250.0, -2), 1_300.0);
        assert_eq!(precision_round(1_249.0, -2), 1_200.0);
    }

    #[test]
    fn spin_button_supports_empty_controlled_values_and_display_text() {
        let theme = ThemeResolver.resolve(ThemeId::FluentDefaultLight);
        let empty = SpinButton::new("empty-spin", "Quantity", theme).optional_value(None);
        assert_eq!(empty.text, "");

        let formatted = SpinButton::new("formatted-spin", "Cost", theme)
            .display_value("$1.00")
            .value(1.0);
        assert_eq!(formatted.text, "$1.00");
        assert_eq!(formatted.value, Some(1.0));

        let empty_with_display = SpinButton::new("empty-display-spin", "Quantity", theme)
            .optional_value(None)
            .display_value("No quantity");
        assert_eq!(empty_with_display.text, "No quantity");
    }

    #[test]
    fn spin_button_explicit_precision_rounds_to_negative_decimal_places() {
        let theme = ThemeResolver.resolve(ThemeId::FluentDefaultLight);
        let spin = SpinButton::new("spin", "Quantity", theme)
            .precision(-2)
            .default_value(1_249.0);
        assert_eq!(spin.precision, -2);
        assert_eq!(spin.text, "1200");
    }

    #[test]
    fn spin_button_accepts_independent_bounds_step_and_upstream_appearances() {
        let theme = ThemeResolver.resolve(ThemeId::FluentDefaultLight);
        let spin = SpinButton::new("spin", "Quantity", theme)
            .min(2.0)
            .step(0.125)
            .max(9.0)
            .appearance(super::SpinButtonAppearance::FilledDarker);
        assert_eq!(spin.min, Some(2.0));
        assert_eq!(spin.max, Some(9.0));
        assert_eq!(spin.step, 0.125);
        assert_eq!(spin.precision, 3);
    }

    #[test]
    fn slider_uses_scalar_step_snapping_and_clamps_to_bounds() {
        let theme = ThemeResolver.resolve(ThemeId::FluentDefaultLight);
        let slider = super::Slider::new("slider", "Volume", 10.0, 30.0, theme).step(5.0);
        assert_eq!(slider.normalize(12.0), 10.0);
        assert_eq!(slider.normalize(13.0), 15.0);
        assert_eq!(slider.normalize(40.0), 30.0);

        let defaults = super::Slider::with_defaults("default-slider", "Volume", theme);
        assert_eq!(*defaults.value_range().start(), 0.0);
        assert_eq!(*defaults.value_range().end(), 100.0);
        let configured = super::Slider::with_defaults("configured-slider", "Volume", theme)
            .min(20.0)
            .max(40.0)
            .default_value(35.0);
        assert_eq!(*configured.value_range().start(), 20.0);
        assert_eq!(*configured.value_range().end(), 40.0);
        assert_eq!(configured.value, 35.0);
    }

    #[test]
    fn spin_button_mouse_repeat_accelerates_from_300_to_80_milliseconds() {
        assert_eq!(repeat_delay(0), DEFAULT_SPIN_DELAY_MS);
        assert_eq!(repeat_delay(300), 234);
        assert_eq!(repeat_delay(MAX_SPIN_TIME_MS), MIN_SPIN_DELAY_MS);
        assert_eq!(repeat_delay(MAX_SPIN_TIME_MS * 2), MIN_SPIN_DELAY_MS);
    }
}
