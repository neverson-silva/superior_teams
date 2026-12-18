//! Keyboard accessible color swatches and HSV color selection.

use gpui::prelude::*;
use gpui::{
    Context, ElementId, FocusHandle, KeyDownEvent, Render, SharedString, Subscription, Window, div,
    px,
};

use super::{AlphaSlider, ColorArea, ColorSlider, ColorSliderChannel};
use crate::{Color, ResolvedTheme, foundations::Spacing};

type SwatchListener = dyn FnMut(&str, &str, &mut Window, &mut gpui::App) + 'static;
type ColorListener = dyn FnMut(HsvColor, &mut Window, &mut gpui::App) + 'static;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwatchOption {
    pub value: String,
    pub label: SharedString,
    pub disabled: bool,
}
impl SwatchOption {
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SwatchPickerLayout {
    #[default]
    Row,
    Grid,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SwatchPickerShape {
    Rounded,
    #[default]
    Square,
    Circular,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SwatchPickerSize {
    ExtraSmall,
    Small,
    #[default]
    Medium,
    Large,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SwatchPickerFocusMode {
    #[default]
    Arrow,
    Tab,
}

/// Swatch grid/row with controlled selection, roving keyboard movement and
/// disabled swatches.
pub struct SwatchPicker {
    id: ElementId,
    label: SharedString,
    swatches: Vec<SwatchOption>,
    selected_value: Option<String>,
    current_value: Option<String>,
    active: Option<usize>,
    focus_handles: Vec<FocusHandle>,
    focus_subscriptions: Vec<Option<Subscription>>,
    layout: SwatchPickerLayout,
    shape: SwatchPickerShape,
    size: SwatchPickerSize,
    focus_mode: SwatchPickerFocusMode,
    columns: usize,
    spacing: f32,
    theme: ResolvedTheme,
    on_select: Option<Box<SwatchListener>>,
}
impl SwatchPicker {
    pub const KIND: super::ComponentKind = super::ComponentKind::SwatchPicker;
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        swatches: Vec<SwatchOption>,
        theme: ResolvedTheme,
    ) -> Self {
        let active = swatches.iter().position(|swatch| !swatch.disabled);
        Self {
            id: id.into(),
            label: label.into(),
            swatches,
            selected_value: None,
            current_value: None,
            active,
            focus_handles: Vec::new(),
            focus_subscriptions: Vec::new(),
            layout: SwatchPickerLayout::Row,
            shape: SwatchPickerShape::Square,
            size: SwatchPickerSize::Medium,
            focus_mode: SwatchPickerFocusMode::Arrow,
            columns: 5,
            spacing: 4.0,
            theme,
            on_select: None,
        }
    }
    pub fn selected_value(mut self, value: impl Into<String>) -> Self {
        let value = value.into();
        self.current_value = Some(value.clone());
        self.selected_value = Some(value);
        self
    }
    pub fn default_selected_value(mut self, value: impl Into<String>) -> Self {
        self.current_value = Some(value.into());
        self
    }
    pub fn layout(mut self, layout: SwatchPickerLayout) -> Self {
        self.layout = layout;
        self
    }
    pub fn shape(mut self, shape: SwatchPickerShape) -> Self {
        self.shape = shape;
        self
    }
    pub fn size(mut self, size: SwatchPickerSize) -> Self {
        self.size = size;
        self
    }
    pub fn focus_mode(mut self, mode: SwatchPickerFocusMode) -> Self {
        self.focus_mode = mode;
        self
    }
    pub fn columns(mut self, columns: usize) -> Self {
        self.columns = columns.max(1);
        self
    }
    pub fn spacing(mut self, spacing: f32) -> Self {
        self.spacing = spacing.max(0.0);
        self
    }
    pub fn on_selection_change(
        mut self,
        listener: impl FnMut(&str, &str, &mut Window, &mut gpui::App) + 'static,
    ) -> Self {
        self.on_select = Some(Box::new(listener));
        self
    }
    /// Updates a controlled selected value from the owning view.
    pub fn set_selected_value(&mut self, value: impl Into<String>) {
        let value = value.into();
        self.selected_value = Some(value.clone());
        self.current_value = Some(value.clone());
        self.active = self
            .swatches
            .iter()
            .position(|swatch| swatch.value == value && !swatch.disabled);
    }
    fn selected(&self) -> Option<&str> {
        self.selected_value
            .as_deref()
            .or(self.current_value.as_deref())
    }
    fn select(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(swatch) = self.swatches.get(index).filter(|swatch| !swatch.disabled) else {
            return;
        };
        let value = swatch.value.clone();
        self.active = Some(index);
        if self.selected_value.is_none() {
            self.current_value = Some(value.clone());
        }
        if let Some(listener) = &mut self.on_select {
            listener(&value, &value, window, cx);
        }
        cx.notify();
    }
    fn move_active(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus_mode != SwatchPickerFocusMode::Arrow || self.swatches.is_empty() {
            return;
        }
        let forward = match key {
            "arrowright" | "arrowdown" => true,
            "arrowleft" | "arrowup" => false,
            "home" => {
                if let Some(index) = self.swatches.iter().position(|item| !item.disabled) {
                    self.focus_swatch(index, window, cx);
                }
                return;
            }
            "end" => {
                if let Some(index) = self.swatches.iter().rposition(|item| !item.disabled) {
                    self.focus_swatch(index, window, cx);
                }
                return;
            }
            _ => return,
        };
        let delta = if self.layout == SwatchPickerLayout::Grid {
            match key {
                "arrowup" => -(self.columns as isize),
                "arrowdown" => self.columns as isize,
                "arrowleft" => -1,
                _ => 1,
            }
        } else if forward {
            1
        } else {
            -1
        };
        let start = self.active.unwrap_or(0) as isize;
        for step in 1..=self.swatches.len() {
            let candidate =
                (start + delta * step as isize).rem_euclid(self.swatches.len() as isize) as usize;
            if !self.swatches[candidate].disabled {
                self.focus_swatch(candidate, window, cx);
                return;
            }
        }
    }

    fn focus_swatch(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.active = Some(index);
        if let Some(focus_handle) = self.focus_handles.get(index) {
            window.focus(focus_handle, cx);
        }
        cx.notify();
    }

    fn handle_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.move_active(key, window, cx);
    }
}
impl Render for SwatchPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        while self.focus_handles.len() < self.swatches.len() {
            self.focus_handles.push(cx.focus_handle());
            self.focus_subscriptions.push(None);
        }
        self.focus_handles.truncate(self.swatches.len());
        self.focus_subscriptions.truncate(self.swatches.len());
        for index in 0..self.swatches.len() {
            if !self.swatches[index].disabled && self.focus_subscriptions[index].is_none() {
                let focus_handle = self.focus_handles[index].clone();
                self.focus_subscriptions[index] =
                    Some(cx.on_focus(&focus_handle, window, move |this, _, cx| {
                        this.active = Some(index);
                        cx.notify();
                    }));
            }
        }
        let selected = self.selected().map(str::to_owned);
        let shape = self.shape;
        let hover_border = self.theme.colors.stroke_accessible.to_gpui();
        let size = match self.size {
            SwatchPickerSize::ExtraSmall => 16.0,
            SwatchPickerSize::Small => 20.0,
            SwatchPickerSize::Medium => 28.0,
            SwatchPickerSize::Large => 36.0,
        };
        let mut root = div()
            .id(self.id.clone())
            .role(if self.layout == SwatchPickerLayout::Grid {
                gpui::Role::Grid
            } else {
                gpui::Role::RadioGroup
            })
            .aria_label(self.label.clone())
            .flex()
            .gap(px(self.spacing));
        root = if self.layout == SwatchPickerLayout::Grid {
            root.flex_wrap()
                .max_w(px((size + self.spacing) * self.columns as f32))
        } else {
            root.flex_row()
        };
        for index in 0..self.swatches.len() {
            let swatch = self.swatches[index].clone();
            let color = Color::parse_hex(&swatch.value).unwrap_or(self.theme.colors.background3);
            let is_selected = selected.as_deref() == Some(swatch.value.as_str());
            let active = self.active == Some(index);
            let role = if self.layout == SwatchPickerLayout::Grid {
                gpui::Role::GridCell
            } else {
                gpui::Role::RadioButton
            };
            let mut button = div()
                .id(format!("{:?}-swatch-{index}", self.id))
                .role(role)
                .aria_label(swatch.label.clone())
                .size(px(size))
                .border_2()
                .border_color(if is_selected {
                    self.theme.colors.foreground1.to_gpui()
                } else {
                    self.theme.colors.stroke2.to_gpui()
                })
                .bg(color.to_gpui())
                .when(swatch.disabled, |item| item.opacity(0.45));
            if self.layout == SwatchPickerLayout::Grid {
                button = button.aria_selected(is_selected);
            }
            button = match shape {
                SwatchPickerShape::Circular => button.rounded_full(),
                SwatchPickerShape::Rounded => button.rounded_md(),
                SwatchPickerShape::Square => button.rounded_none(),
            };
            if !swatch.disabled {
                button = button
                    .focusable()
                    .tab_stop(self.focus_mode == SwatchPickerFocusMode::Tab || active)
                    .track_focus(&self.focus_handles[index])
                    .hover(move |style| style.border_color(hover_border))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.select(index, window, cx)),
                    );
            }
            root = root.child(button);
        }
        root.on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            this.handle_key(&event.keystroke.key.to_ascii_lowercase(), window, cx)
        }))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HsvColor {
    pub hue: f32,
    pub saturation: f32,
    pub value: f32,
    pub alpha: f32,
}
impl Default for HsvColor {
    fn default() -> Self {
        Self {
            hue: 210.0,
            saturation: 0.55,
            value: 0.9,
            alpha: 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorPickerShape {
    #[default]
    Rounded,
    Square,
}

/// Native HSV palette with hue, saturation, and brightness choices.
pub struct ColorPicker {
    id: ElementId,
    color: Option<HsvColor>,
    current_color: HsvColor,
    shape: ColorPickerShape,
    disabled: bool,
    label: SharedString,
    theme: ResolvedTheme,
    on_change: Option<Box<ColorListener>>,
}
impl ColorPicker {
    pub const KIND: super::ComponentKind = super::ComponentKind::ColorPicker;
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            color: None,
            current_color: HsvColor::default(),
            shape: ColorPickerShape::Rounded,
            disabled: false,
            label: "Choose color".into(),
            theme,
            on_change: None,
        }
    }
    pub fn color(mut self, color: HsvColor) -> Self {
        self.color = Some(color);
        self.current_color = color;
        self
    }
    pub fn default_color(mut self, color: HsvColor) -> Self {
        self.current_color = color;
        self
    }
    pub fn shape(mut self, shape: ColorPickerShape) -> Self {
        self.shape = shape;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }
    pub fn on_color_change(
        mut self,
        listener: impl FnMut(HsvColor, &mut Window, &mut gpui::App) + 'static,
    ) -> Self {
        self.on_change = Some(Box::new(listener));
        self
    }
    /// Updates a controlled color from the owning view.
    pub fn set_color(&mut self, color: HsvColor) {
        self.color = Some(color);
        self.current_color = color;
    }
    fn current(&self) -> HsvColor {
        self.color.unwrap_or(self.current_color)
    }
    fn update_color(&mut self, color: HsvColor, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled {
            return;
        }
        let color = HsvColor {
            hue: color.hue.rem_euclid(360.0),
            saturation: color.saturation.clamp(0.0, 1.0),
            value: color.value.clamp(0.0, 1.0),
            alpha: color.alpha.clamp(0.0, 1.0),
        };
        if self.color.is_none() {
            self.current_color = color;
        }
        if let Some(listener) = &mut self.on_change {
            listener(color, window, cx);
        }
        cx.notify();
    }
}
impl Render for ColorPicker {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.current();
        let entity = cx.entity();
        let colors = self.theme.colors;
        let color = hsv_to_color(current);
        let hex = if current.alpha < 1.0 {
            format!(
                "#{:02X}{:02X}{:02X}{:02X}",
                color.red(),
                color.green(),
                color.blue(),
                (current.alpha * 255.0).round() as u8
            )
        } else {
            format!(
                "#{:02X}{:02X}{:02X}",
                color.red(),
                color.green(),
                color.blue()
            )
        };
        let mut root = div()
            .id(self.id.clone())
            .role(gpui::Role::Group)
            .aria_label(self.label.clone())
            .flex()
            .flex_col()
            .gap(px(Spacing::MEDIUM))
            .p(px(Spacing::MEDIUM))
            .border_1()
            .border_color(colors.stroke2.to_gpui())
            .bg(colors.background1.to_gpui());
        root = if self.shape == ColorPickerShape::Rounded {
            root.rounded_lg()
        } else {
            root.rounded_none()
        };
        root = root.child(
            div()
                .flex()
                .items_center()
                .gap(px(Spacing::SMALL))
                .child(
                    div()
                        .size(px(32.0))
                        .rounded_md()
                        .border_1()
                        .border_color(colors.stroke1.to_gpui())
                        .bg(color.to_gpui()),
                )
                .child(hex),
        );
        let area_entity = entity.clone();
        let area = ColorArea::new(
            "color-picker-area",
            "Saturation and brightness",
            current.hue,
            current.saturation,
            self.theme,
        )
        .value(current.value)
        .shape(self.shape)
        .disabled(self.disabled)
        .on_change(move |hue, saturation, value, window, app| {
            area_entity.update(app, |this, cx| {
                this.update_color(
                    HsvColor {
                        hue,
                        saturation,
                        value,
                        ..this.current()
                    },
                    window,
                    cx,
                );
            });
        });

        let hue_entity = entity.clone();
        let hue_slider =
            ColorSlider::new("color-picker-hue", "Hue", current.hue, 360.0, self.theme)
                .channel(ColorSliderChannel::Hue)
                .color(current)
                .shape(self.shape)
                .disabled(self.disabled)
                .on_change(move |hue, window, app| {
                    hue_entity.update(app, |this, cx| {
                        let mut next = this.current();
                        next.hue = hue;
                        this.update_color(next, window, cx);
                    });
                });

        let saturation_entity = entity.clone();
        let saturation_slider = ColorSlider::new(
            "color-picker-saturation",
            "Saturation",
            current.saturation * 100.0,
            100.0,
            self.theme,
        )
        .channel(ColorSliderChannel::Saturation)
        .color(current)
        .shape(self.shape)
        .disabled(self.disabled)
        .on_change(move |saturation, window, app| {
            saturation_entity.update(app, |this, cx| {
                let mut next = this.current();
                next.saturation = saturation / 100.0;
                this.update_color(next, window, cx);
            });
        });

        let value_entity = entity.clone();
        let value_slider = ColorSlider::new(
            "color-picker-value",
            "Brightness",
            current.value * 100.0,
            100.0,
            self.theme,
        )
        .channel(ColorSliderChannel::Value)
        .color(current)
        .shape(self.shape)
        .disabled(self.disabled)
        .on_change(move |value, window, app| {
            value_entity.update(app, |this, cx| {
                let mut next = this.current();
                next.value = value / 100.0;
                this.update_color(next, window, cx);
            });
        });

        let alpha_entity = entity;
        let alpha_slider =
            AlphaSlider::new("color-picker-alpha", "Opacity", current.alpha, self.theme)
                .color(color.with_alpha(255))
                .shape(self.shape)
                .disabled(self.disabled)
                .on_change(move |alpha, window, app| {
                    alpha_entity.update(app, |this, cx| {
                        let mut next = this.current();
                        next.alpha = alpha;
                        this.update_color(next, window, cx);
                    });
                });

        root.child(area.render())
            .child(hue_slider.render())
            .child(saturation_slider.render())
            .child(value_slider.render())
            .child(alpha_slider.render())
    }
}

fn hsv_to_color(hsv: HsvColor) -> Color {
    let hue = hsv.hue.rem_euclid(360.0) / 60.0;
    let chroma = hsv.value * hsv.saturation;
    let x = chroma * (1.0 - (hue.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match hue as u8 {
        0 => (chroma, x, 0.0),
        1 => (x, chroma, 0.0),
        2 => (0.0, chroma, x),
        3 => (0.0, x, chroma),
        4 => (x, 0.0, chroma),
        _ => (chroma, 0.0, x),
    };
    let m = hsv.value - chroma;
    let to_byte = |value: f32| ((value + m).clamp(0.0, 1.0) * 255.0).round() as u32;
    let rgb = (to_byte(r) << 16) | (to_byte(g) << 8) | to_byte(b);
    Color::rgba((rgb << 8) | (hsv.alpha.clamp(0.0, 1.0) * 255.0).round() as u32)
}
