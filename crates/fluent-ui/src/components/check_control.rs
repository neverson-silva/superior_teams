//! Stateful checkbox, switch, and toggle-button control built on GPUI.

use gpui::prelude::*;
use gpui::{
    App, ClickEvent, Context, KeyboardButton, Render, SharedString, Toggled, Window, div, px,
};

use crate::{Color, ResolvedTheme, foundations::Spacing};

use super::{
    ButtonAppearance, ButtonShape, ButtonSize, ComponentKind,
    behavior::{CheckModel, CheckState},
    forms::{FieldControl, FieldControlContext, FieldSize, FieldValidationState},
    native::{ComponentAppearance, NativeComponent},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SwitchLabelPosition {
    Above,
    Before,
    #[default]
    After,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SwitchSize {
    Small,
    #[default]
    Medium,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CheckboxLabelPosition {
    Before,
    #[default]
    After,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CheckboxShape {
    #[default]
    Square,
    Circular,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CheckboxSize {
    #[default]
    Medium,
    Large,
}

/// Constructor for the Checkbox behavior/view.
pub struct Checkbox;
impl Checkbox {
    pub const KIND: ComponentKind = ComponentKind::Checkbox;
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> CheckControl {
        Self::with_state(id, label, CheckState::Unchecked, theme)
    }
    pub fn with_state(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        state: CheckState,
        theme: ResolvedTheme,
    ) -> CheckControl {
        CheckControl::new(Self::KIND, id, label, state, theme)
    }
    pub fn controlled(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        state: CheckState,
        theme: ResolvedTheme,
    ) -> CheckControl {
        Self::with_state(id, label, state, theme).controlled_state(state)
    }
}

/// Constructor for the Switch behavior/view.
pub struct Switch;
impl Switch {
    pub const KIND: ComponentKind = ComponentKind::Switch;
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> CheckControl {
        Self::with_state(id, label, CheckState::Unchecked, theme)
    }
    pub fn with_state(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        state: CheckState,
        theme: ResolvedTheme,
    ) -> CheckControl {
        CheckControl::new(Self::KIND, id, label, state, theme)
    }
    pub fn controlled(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        state: CheckState,
        theme: ResolvedTheme,
    ) -> CheckControl {
        Self::with_state(id, label, state, theme).controlled_state(state)
    }
}

/// Constructor for the pressed/unpressed ToggleButton behavior/view.
pub struct ToggleButton;
impl ToggleButton {
    pub const KIND: ComponentKind = ComponentKind::ToggleButton;
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> CheckControl {
        Self::with_state(id, label, CheckState::Unchecked, theme)
    }
    pub fn with_state(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        state: CheckState,
        theme: ResolvedTheme,
    ) -> CheckControl {
        CheckControl::new(Self::KIND, id, label, state, theme)
    }
    pub fn controlled(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        state: CheckState,
        theme: ResolvedTheme,
    ) -> CheckControl {
        Self::with_state(id, label, state, theme).controlled_state(state)
    }
}

type ChangeListener = dyn FnMut(CheckState, &mut Window, &mut App) + 'static;

pub struct CheckControl {
    kind: ComponentKind,
    id: SharedString,
    label: SharedString,
    theme: ResolvedTheme,
    model: CheckModel,
    controlled: bool,
    disabled_focusable: bool,
    appearance: ComponentAppearance,
    button_appearance: ButtonAppearance,
    button_size: ButtonSize,
    button_shape: ButtonShape,
    icon: Option<SharedString>,
    icon_after: bool,
    is_accessible: bool,
    switch_label_position: SwitchLabelPosition,
    switch_size: SwitchSize,
    switch_size_explicit: bool,
    checkbox_label_position: CheckboxLabelPosition,
    checkbox_shape: CheckboxShape,
    checkbox_size: CheckboxSize,
    checkbox_size_explicit: bool,
    required: bool,
    required_explicit: bool,
    invalid: bool,
    invalid_explicit: bool,
    accessibility_id: Option<SharedString>,
    field_description: Option<SharedString>,
    on_change: Option<Box<ChangeListener>>,
}

impl CheckControl {
    pub fn new(
        kind: ComponentKind,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        state: CheckState,
        theme: ResolvedTheme,
    ) -> Self {
        assert!(matches!(
            kind,
            ComponentKind::Checkbox | ComponentKind::Switch | ComponentKind::ToggleButton
        ));
        Self {
            kind,
            id: id.into(),
            label: label.into(),
            theme,
            model: CheckModel::new(state),
            controlled: false,
            disabled_focusable: false,
            appearance: ComponentAppearance::Default,
            button_appearance: ButtonAppearance::Secondary,
            button_size: ButtonSize::Medium,
            button_shape: ButtonShape::Rounded,
            icon: None,
            icon_after: false,
            is_accessible: false,
            switch_label_position: SwitchLabelPosition::After,
            switch_size: SwitchSize::Medium,
            switch_size_explicit: false,
            checkbox_label_position: CheckboxLabelPosition::After,
            checkbox_shape: CheckboxShape::Square,
            checkbox_size: CheckboxSize::Medium,
            checkbox_size_explicit: false,
            required: false,
            required_explicit: false,
            invalid: false,
            invalid_explicit: false,
            accessibility_id: None,
            field_description: None,
            on_change: None,
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.model.disabled = disabled;
        self
    }

    pub fn disabled_focusable(mut self, disabled_focusable: bool) -> Self {
        self.disabled_focusable = disabled_focusable;
        self
    }

    pub fn controlled_state(mut self, state: CheckState) -> Self {
        self.model.state = state;
        self.controlled = true;
        self
    }

    pub fn set_state(&mut self, state: CheckState) {
        self.model.state = state;
    }

    pub fn state(&self) -> CheckState {
        self.model.state
    }

    pub fn read_only(mut self, read_only: bool) -> Self {
        self.model.read_only = read_only;
        self
    }

    pub fn appearance(mut self, appearance: ComponentAppearance) -> Self {
        self.appearance = appearance;
        self
    }

    pub fn button_appearance(mut self, appearance: ButtonAppearance) -> Self {
        self.button_appearance = appearance;
        self
    }

    pub fn button_size(mut self, size: ButtonSize) -> Self {
        self.button_size = size;
        self
    }

    pub fn button_shape(mut self, shape: ButtonShape) -> Self {
        self.button_shape = shape;
        self
    }

    pub fn icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn icon_after(mut self, icon_after: bool) -> Self {
        self.icon_after = icon_after;
        self
    }

    pub fn is_accessible(mut self, is_accessible: bool) -> Self {
        self.is_accessible = is_accessible;
        self
    }

    pub fn switch_label_position(mut self, position: SwitchLabelPosition) -> Self {
        self.switch_label_position = position;
        self
    }

    pub fn switch_size(mut self, size: SwitchSize) -> Self {
        self.switch_size = size;
        self.switch_size_explicit = true;
        self
    }

    pub fn checkbox_label_position(mut self, position: CheckboxLabelPosition) -> Self {
        self.checkbox_label_position = position;
        self
    }

    pub fn checkbox_shape(mut self, shape: CheckboxShape) -> Self {
        self.checkbox_shape = shape;
        self
    }

    pub fn checkbox_size(mut self, size: CheckboxSize) -> Self {
        self.checkbox_size = size;
        self.checkbox_size_explicit = true;
        self
    }

    pub fn required(mut self, required: bool) -> Self {
        self.required = required;
        self.required_explicit = true;
        self
    }

    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self.invalid_explicit = true;
        self
    }

    pub fn on_change(
        mut self,
        listener: impl FnMut(CheckState, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Box::new(listener));
        self
    }

    fn activate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = if self.controlled {
            if self.model.disabled || self.model.read_only {
                None
            } else {
                Some(if self.model.state == CheckState::Checked {
                    CheckState::Unchecked
                } else {
                    CheckState::Checked
                })
            }
        } else {
            self.model.activate()
        };
        if let Some(state) = state {
            if !self.controlled {
                self.model.state = state;
            }
            self.notify_change(state, window, cx);
        }
    }

    fn notify_change(&mut self, state: CheckState, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(listener) = &mut self.on_change {
            listener(state, window, cx);
        }
        cx.notify();
    }
}

impl Render for CheckControl {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let toggled = match self.model.state {
            CheckState::Unchecked => Toggled::False,
            CheckState::Checked => Toggled::True,
            CheckState::Mixed => Toggled::Mixed,
        };
        let checked = self.model.state == CheckState::Checked;
        let disabled = self.model.disabled;
        let read_only = self.model.read_only;
        let kind = self.kind;
        let id = self.id.clone();
        let label = if self.required {
            format!("{} *", self.label).into()
        } else {
            self.label.clone()
        };
        let colors = self.theme.colors;

        if kind == ComponentKind::ToggleButton {
            let mut button = super::Button::new(id, label, self.theme)
                .appearance(self.button_appearance)
                .size(self.button_size)
                .shape(self.button_shape)
                .selected(checked)
                .accessible_selected(self.is_accessible)
                .disabled(disabled || read_only)
                .disabled_focusable(self.disabled_focusable);
            if let Some(icon) = self.icon.clone() {
                button = button.icon(icon).icon_after(self.icon_after);
            }
            let mut root = button
                .on_click(cx.listener(|this, _, window, cx| this.activate(window, cx)))
                .render()
                .aria_toggled(toggled);
            if let Some(accessibility_id) = self.accessibility_id.clone() {
                root = root.accessibility_id(accessibility_id);
            }
            if let Some(description) = self.field_description.clone() {
                root = root.aria_description(description);
            }
            return root;
        }

        let content = if kind == ComponentKind::Switch {
            let (track_width, track_height, thumb_size) = match self.switch_size {
                SwitchSize::Small => (32.0, 16.0, 12.0),
                SwitchSize::Medium => (40.0, 20.0, 16.0),
            };
            let thumb_offset = track_width - thumb_size - 4.0;
            let track_color = if checked {
                colors.brand_background
            } else {
                colors.stroke1
            };
            let indicator = div()
                .flex()
                .items_center()
                .justify_start()
                .w(px(track_width))
                .h(px(track_height))
                .px(px(2.0))
                .rounded_full()
                .bg(track_color.to_gpui())
                .child(
                    div()
                        .size(px(thumb_size))
                        .rounded_full()
                        .bg(colors.background1.to_gpui())
                        .when(checked, |thumb| thumb.ml(px(thumb_offset))),
                );
            let label_node = div().child(label.clone());
            match self.switch_label_position {
                SwitchLabelPosition::Above => div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(Spacing::SMALL))
                    .child(label_node)
                    .child(indicator),
                SwitchLabelPosition::Before => div()
                    .flex()
                    .items_center()
                    .gap(px(Spacing::SMALL))
                    .child(label_node)
                    .child(indicator),
                SwitchLabelPosition::After => div()
                    .flex()
                    .items_center()
                    .gap(px(Spacing::SMALL))
                    .child(indicator)
                    .child(label_node),
            }
        } else if kind == ComponentKind::Checkbox {
            let mark = match (self.model.state, self.checkbox_shape) {
                (CheckState::Unchecked, _) => " ",
                (CheckState::Checked, _) => "✓",
                (CheckState::Mixed, CheckboxShape::Square) => "−",
                (CheckState::Mixed, CheckboxShape::Circular) => "●",
            };
            let indicator_size = match self.checkbox_size {
                CheckboxSize::Medium => 16.0,
                CheckboxSize::Large => 20.0,
            };
            let indicator = div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(indicator_size))
                .when(
                    self.checkbox_shape == CheckboxShape::Circular,
                    |indicator| indicator.rounded_full(),
                )
                .when(self.checkbox_shape == CheckboxShape::Square, |indicator| {
                    indicator.rounded_sm()
                })
                .border_1()
                .border_color(
                    if checked || self.model.state == CheckState::Mixed {
                        colors.brand_background
                    } else {
                        colors.stroke1
                    }
                    .to_gpui(),
                )
                .bg(if checked {
                    colors.brand_background
                } else {
                    Color::TRANSPARENT
                }
                .to_gpui())
                .text_color(
                    if checked {
                        colors.foreground_on_brand
                    } else {
                        colors.brand_background
                    }
                    .to_gpui(),
                )
                .text_size(px(if self.checkbox_size == CheckboxSize::Large {
                    16.0
                } else {
                    12.0
                }))
                .child(mark);
            let label_node = div().child(label);
            match self.checkbox_label_position {
                CheckboxLabelPosition::Before => div()
                    .flex()
                    .items_center()
                    .gap(px(Spacing::SMALL))
                    .child(label_node)
                    .child(indicator),
                CheckboxLabelPosition::After => div()
                    .flex()
                    .items_center()
                    .gap(px(Spacing::SMALL))
                    .child(indicator)
                    .child(label_node),
            }
        } else {
            div().child(label)
        };

        let mut native = NativeComponent::new(kind, id, self.label.clone(), self.theme)
            .appearance(if kind == ComponentKind::ToggleButton && checked {
                ComponentAppearance::Primary
            } else {
                self.appearance
            })
            .checked(toggled)
            .disabled(disabled || read_only)
            .disabled_focusable(self.disabled_focusable)
            .required(self.required)
            .invalid(self.invalid);
        if let Some(description) = self.field_description.clone() {
            native = native.description(description);
        }
        let mut root = native
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                if matches!(event, ClickEvent::Keyboard(key) if key.button != KeyboardButton::Space)
                {
                    return;
                }
                this.activate(window, cx);
            }))
            .render_with(content);
        if let Some(accessibility_id) = self.accessibility_id.clone() {
            root = root.accessibility_id(accessibility_id);
        }
        root
    }
}

impl FieldControl for CheckControl {
    fn apply_field_context(mut self, field: FieldControlContext) -> Self {
        if self.kind == ComponentKind::ToggleButton {
            return self;
        }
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
        match self.kind {
            ComponentKind::Checkbox if !self.checkbox_size_explicit => {
                self.checkbox_size = match field.size {
                    FieldSize::Large => CheckboxSize::Large,
                    FieldSize::Small | FieldSize::Medium => CheckboxSize::Medium,
                };
            }
            ComponentKind::Switch if !self.switch_size_explicit => {
                self.switch_size = match field.size {
                    FieldSize::Small => SwitchSize::Small,
                    FieldSize::Medium | FieldSize::Large => SwitchSize::Medium,
                };
            }
            _ => {}
        }
        self.field_description = field.description;
        self
    }
}
