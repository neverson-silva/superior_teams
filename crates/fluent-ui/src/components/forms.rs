//! Form composition and announcement components, modeled on Fluent React.

use gpui::prelude::*;
use gpui::{Context, ElementId, Render, SharedString, Window, div, px};

use crate::{Color, ResolvedTheme, foundations::Spacing};

use super::{combobox::Combobox, display::token_color};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FieldOrientation {
    #[default]
    Vertical,
    Horizontal,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FieldSize {
    Small,
    #[default]
    Medium,
    Large,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FieldValidationState {
    Error,
    Warning,
    Success,
    #[default]
    None,
}

/// Fluent Field state that can be applied to a supported control before it is
/// mounted. GPUI has no React-style context provider, so composition is explicit.
#[derive(Clone, Debug)]
pub struct FieldControlContext {
    pub(crate) control_id: SharedString,
    pub(crate) label: Option<SharedString>,
    pub(crate) required: bool,
    pub(crate) size: FieldSize,
    pub(crate) validation_state: FieldValidationState,
    pub(crate) description: Option<SharedString>,
}

/// Implemented by Fluent controls that accept the explicit state carried by a
/// [`Field`]. GPUI has no implicit component context, so callers configure the
/// child before creating its view entity.
pub trait FieldControl: Sized {
    #[doc(hidden)]
    fn apply_field_context(self, field: FieldControlContext) -> Self;
}

/// A labeled control with a hint and validation-message region.
///
/// The child remains a normal GPUI element, so controls such as `Combobox`,
/// `RadioGroup`, or an application-owned editor can be composed directly.
pub struct Field {
    id: ElementId,
    label: Option<SharedString>,
    required: bool,
    orientation: FieldOrientation,
    size: FieldSize,
    validation_state: Option<FieldValidationState>,
    validation_message: Option<SharedString>,
    hint: Option<SharedString>,
    child: Option<gpui::AnyElement>,
    theme: ResolvedTheme,
}

impl Field {
    pub const KIND: super::ComponentKind = super::ComponentKind::Field;

    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            label: None,
            required: false,
            orientation: FieldOrientation::Vertical,
            size: FieldSize::Medium,
            validation_state: None,
            validation_message: None,
            hint: None,
            child: None,
            theme,
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn required(mut self, required: bool) -> Self {
        self.required = required;
        self
    }

    pub fn orientation(mut self, orientation: FieldOrientation) -> Self {
        self.orientation = orientation;
        self
    }

    pub fn size(mut self, size: FieldSize) -> Self {
        self.size = size;
        self
    }

    pub fn validation_state(mut self, state: FieldValidationState) -> Self {
        self.validation_state = Some(state);
        self
    }

    pub fn validation_message(mut self, message: impl Into<SharedString>) -> Self {
        self.validation_message = Some(message.into());
        self
    }

    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.child = Some(child.into_any_element());
        self
    }

    /// Apply this Field's label, size, required state, and validation text to a
    /// compatible control before creating its GPUI entity.
    pub fn configure<T: FieldControl>(&self, control: T) -> T {
        control.apply_field_context(self.control_context())
    }

    /// Convenience wrapper for [`Field::configure`] with a Combobox.
    pub fn configure_combobox(&self, control: Combobox) -> Combobox {
        self.configure(control)
    }

    fn control_context(&self) -> FieldControlContext {
        FieldControlContext {
            control_id: format!("{:?}-control", self.id).into(),
            label: self.label.clone(),
            required: self.required,
            size: self.size,
            validation_state: self.validation_state.unwrap_or(
                if self.validation_message.is_some() {
                    FieldValidationState::Error
                } else {
                    FieldValidationState::None
                },
            ),
            description: {
                let parts = self
                    .validation_message
                    .iter()
                    .chain(self.hint.iter())
                    .map(ToString::to_string)
                    .collect::<Vec<_>>();
                (!parts.is_empty()).then(|| parts.join(" ").into())
            },
        }
    }

    pub fn render(self) -> gpui::AnyElement {
        let colors = self.theme.colors;
        let state = self
            .validation_state
            .unwrap_or(if self.validation_message.is_some() {
                FieldValidationState::Error
            } else {
                FieldValidationState::None
            });
        let label_size = match self.size {
            FieldSize::Small => 12.0,
            FieldSize::Medium => 14.0,
            FieldSize::Large => 16.0,
        };
        let mut root = div()
            .id(self.id.clone())
            .role(gpui::Role::Group)
            .flex()
            .gap(px(Spacing::XS));
        root = if self.orientation == FieldOrientation::Horizontal {
            root.flex_row().items_center()
        } else {
            root.flex_col().items_start()
        };

        if let Some(label) = self.label {
            let mut label_view = div()
                .id(format!("{:?}-label", self.id))
                .role(gpui::Role::Label)
                .text_size(px(label_size))
                .text_color(colors.foreground1.to_gpui())
                .child(label);
            if self.required {
                label_view = label_view.child(
                    div()
                        .ml(px(Spacing::XXS))
                        .text_color(colors.danger_foreground.to_gpui())
                        .child("*"),
                );
            }
            root = root.child(label_view);
        }

        if let Some(child) = self.child {
            let mut control = div().flex().flex_col().gap(px(Spacing::XS)).child(child);
            if self.orientation == FieldOrientation::Horizontal {
                control = control.flex_1();
            }
            root = root.child(control);
        }

        let message_color = match state {
            FieldValidationState::Error => colors.danger_foreground,
            FieldValidationState::Warning => colors.warning_foreground,
            FieldValidationState::Success => colors.success_foreground,
            FieldValidationState::None => colors.foreground2,
        };
        if let Some(message) = self.validation_message {
            let (symbol, color) = match state {
                FieldValidationState::Error => ("●", colors.danger_foreground),
                FieldValidationState::Warning => ("▲", colors.warning_foreground),
                FieldValidationState::Success => ("✓", colors.success_foreground),
                FieldValidationState::None => ("", colors.foreground2),
            };
            let mut validation = div()
                .id(format!("{:?}-validation", self.id))
                .role(
                    if matches!(
                        state,
                        FieldValidationState::Error | FieldValidationState::Warning
                    ) {
                        gpui::Role::Alert
                    } else {
                        gpui::Role::Group
                    },
                )
                .flex()
                .items_center()
                .gap(px(Spacing::XS))
                .text_size(px(12.0))
                .text_color(color.to_gpui());
            if !symbol.is_empty() {
                validation = validation.child(symbol);
            }
            root = root.child(validation.child(message));
        }
        if let Some(hint) = self.hint {
            root = root.child(
                div()
                    .text_size(px(12.0))
                    .text_color(message_color.to_gpui())
                    .child(hint),
            );
        }
        root.into_any_element()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MessageBarIntent {
    #[default]
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MessageBarLayout {
    #[default]
    Auto,
    SingleLine,
    MultiLine,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MessageBarShape {
    Square,
    #[default]
    Rounded,
}

type DismissListener = dyn FnMut(&mut Window, &mut gpui::App) + 'static;

/// Intent-specific message with title/body hierarchy and optional dismissal.
pub struct MessageBar {
    id: ElementId,
    title: Option<SharedString>,
    message: SharedString,
    intent: MessageBarIntent,
    layout: MessageBarLayout,
    shape: MessageBarShape,
    dismissible: bool,
    dismissed: bool,
    theme: ResolvedTheme,
    on_dismiss: Option<Box<DismissListener>>,
}

impl MessageBar {
    pub const KIND: super::ComponentKind = super::ComponentKind::MessageBar;

    pub fn new(
        id: impl Into<ElementId>,
        message: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            title: None,
            message: message.into(),
            intent: MessageBarIntent::Info,
            layout: MessageBarLayout::Auto,
            shape: MessageBarShape::Rounded,
            dismissible: false,
            dismissed: false,
            theme,
            on_dismiss: None,
        }
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn intent(mut self, intent: MessageBarIntent) -> Self {
        self.intent = intent;
        self
    }

    pub fn layout(mut self, layout: MessageBarLayout) -> Self {
        self.layout = layout;
        self
    }

    pub fn shape(mut self, shape: MessageBarShape) -> Self {
        self.shape = shape;
        self
    }

    pub fn dismissible(mut self, dismissible: bool) -> Self {
        self.dismissible = dismissible;
        self
    }

    pub fn on_dismiss(
        mut self,
        listener: impl FnMut(&mut Window, &mut gpui::App) + 'static,
    ) -> Self {
        self.on_dismiss = Some(Box::new(listener));
        self
    }

    fn colors(&self) -> (Color, Color, Color, &'static str) {
        let (token, fallback, symbol) = match self.intent {
            MessageBarIntent::Info => (
                "colorStatusInfoBackground1",
                self.theme.colors.background2,
                "ⓘ",
            ),
            MessageBarIntent::Success => (
                "colorStatusSuccessBackground1",
                self.theme.colors.success_foreground,
                "✓",
            ),
            MessageBarIntent::Warning => (
                "colorStatusWarningBackground1",
                self.theme.colors.warning_foreground,
                "▲",
            ),
            MessageBarIntent::Error => (
                "colorStatusDangerBackground1",
                self.theme.colors.danger_foreground,
                "●",
            ),
        };
        let background = token_color(self.theme, token, fallback);
        let foreground = match self.intent {
            MessageBarIntent::Info => self.theme.colors.foreground1,
            MessageBarIntent::Success => self.theme.colors.success_foreground,
            MessageBarIntent::Warning => self.theme.colors.warning_foreground,
            MessageBarIntent::Error => self.theme.colors.danger_foreground,
        };
        (background, foreground, foreground, symbol)
    }
}

impl Render for MessageBar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.dismissed {
            return div().id(self.id.clone());
        }
        let (background, foreground, accent, symbol) = self.colors();
        let long_message = self.message.len() > 76;
        let multiline = match self.layout {
            MessageBarLayout::Auto => long_message,
            MessageBarLayout::SingleLine => false,
            MessageBarLayout::MultiLine => true,
        };
        let title = self.title.clone();
        let message = self.message.clone();
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .flex_1()
            .text_color(foreground.to_gpui());
        if let Some(title) = title {
            body = body.child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_size(px(14.0))
                    .child(title),
            );
        }
        body = body.child(div().text_size(px(14.0)).child(message));
        let mut root = div()
            .id(self.id.clone())
            .role(gpui::Role::Group)
            .aria_label(self.title.clone().unwrap_or_else(|| self.message.clone()))
            .flex()
            .items_start()
            .gap(px(Spacing::MEDIUM))
            .p(px(Spacing::MEDIUM))
            .border_l_2()
            .border_color(accent.to_gpui())
            .bg(background.to_gpui());
        if self.shape == MessageBarShape::Rounded {
            root = root.rounded_md();
        }
        if multiline {
            root = root.items_start().min_w(px(320.0));
        } else {
            root = root.items_center();
        }
        root = root.child(
            div()
                .size(px(20.0))
                .flex()
                .items_center()
                .justify_center()
                .text_color(accent.to_gpui())
                .child(symbol),
        );
        root = root.child(body);
        if self.dismissible {
            root = root.child(
                div()
                    .id("message-bar-dismiss")
                    .role(gpui::Role::Button)
                    .aria_label("Dismiss message")
                    .focusable()
                    .tab_stop(true)
                    .px(px(Spacing::XS))
                    .text_color(foreground.to_gpui())
                    .child("×")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.dismissed = true;
                        if let Some(listener) = &mut this.on_dismiss {
                            listener(window, cx);
                        }
                        cx.notify();
                    })),
            );
        }
        root
    }
}
