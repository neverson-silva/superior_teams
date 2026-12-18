//! GPUI combobox with filtering, freeform, multi-selection, and keyboard support.

use gpui::prelude::*;
use gpui::{
    Anchor, App, Bounds, ClipboardItem, Context, ElementInputHandler, EntityInputHandler,
    FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, Render, SharedString, Subscription, TextInputAction, TextInputConfiguration, TextRun,
    Toggled, UTF16Selection, Window, anchored, canvas, deferred, div, point, px, size,
};
use std::ops::Range;

use crate::{ResolvedTheme, foundations::Spacing};

use super::{
    ComponentKind,
    behavior::{BehaviorAction, ComboBoxModel, ComboOption, InteractionKey},
    forms::{FieldControl, FieldControlContext, FieldSize, FieldValidationState},
    native::ComponentSize,
    overlays::OverlayPlacement,
};

type ChangeListener = dyn FnMut(&[BehaviorAction], &mut Window, &mut App) + 'static;
type ValueListener = dyn FnMut(&str, &mut Window, &mut App) + 'static;
type OpenListener = dyn FnMut(bool, &mut Window, &mut App) + 'static;
type SelectedOptionsListener = dyn FnMut(&[String], &mut Window, &mut App) + 'static;
type OptionSelectListener =
    dyn FnMut(&super::behavior::ComboOptionSelection, &mut Window, &mut App) + 'static;
type ActiveOptionListener =
    dyn FnMut(&super::behavior::ComboActiveOptionChange, &mut Window, &mut App) + 'static;
type ModelFocusListener = dyn FnMut(&ComboBoxModel, &mut Window, &mut App) + 'static;
type ModelKeyListener = dyn FnMut(&KeyDownEvent, &ComboBoxModel, &mut Window, &mut App) + 'static;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ComboBoxAppearance {
    #[default]
    Outline,
    FilledDarker,
    FilledLighter,
    Underline,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ComboboxAlignment {
    #[default]
    Start,
    Center,
    End,
}

/// Editable ComboBox view backed by the reusable interaction model.
///
/// The owner can inspect `model()` and receive its action stream in
/// `on_change`. It is a normal GPUI view, so options and selection rerender
/// from the model without an application-level dependency.
pub struct Combobox {
    kind: ComponentKind,
    id: SharedString,
    label: SharedString,
    placeholder: SharedString,
    aria_label: Option<SharedString>,
    theme: ResolvedTheme,
    size: ComponentSize,
    size_explicit: bool,
    appearance: ComboBoxAppearance,
    placement: OverlayPlacement,
    alignment: ComboboxAlignment,
    inline_popup: bool,
    model: ComboBoxModel,
    controlled_open: Option<bool>,
    controlled_value: Option<String>,
    default_input_value: Option<String>,
    controlled_selected_values: Option<Vec<String>>,
    last_active_option: Option<usize>,
    clearable: bool,
    required: bool,
    required_explicit: bool,
    field_description: Option<SharedString>,
    field_validation_state: Option<FieldValidationState>,
    cursor: Option<usize>,
    selection: Option<Range<usize>>,
    selection_anchor: Option<usize>,
    marked_range: Option<Range<usize>>,
    hide_active_descendant: bool,
    last_input_bounds: Option<Bounds<Pixels>>,
    faceplate_bounds: Option<Bounds<Pixels>>,
    is_selecting_text: bool,
    is_typing: bool,
    focus_handle: Option<FocusHandle>,
    clear_focus_handle: Option<FocusHandle>,
    expand_focus_handle: Option<FocusHandle>,
    blur_subscription: Option<Subscription>,
    expand_blur_subscription: Option<Subscription>,
    on_change: Option<Box<ChangeListener>>,
    on_value_change: Option<Box<ValueListener>>,
    on_open_change: Option<Box<OpenListener>>,
    on_selected_options_change: Option<Box<SelectedOptionsListener>>,
    on_option_select: Option<Box<OptionSelectListener>>,
    on_active_option_change: Option<Box<ActiveOptionListener>>,
    on_blur: Option<Box<ModelFocusListener>>,
    on_key_down: Option<Box<ModelKeyListener>>,
}

impl Combobox {
    pub const KIND: ComponentKind = ComponentKind::Combobox;

    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        options: Vec<ComboOption>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            kind: ComponentKind::Combobox,
            id: id.into(),
            label: label.into(),
            placeholder: SharedString::default(),
            aria_label: None,
            theme,
            size: ComponentSize::Medium,
            size_explicit: false,
            appearance: ComboBoxAppearance::Outline,
            placement: OverlayPlacement::Bottom,
            alignment: ComboboxAlignment::Start,
            inline_popup: false,
            model: ComboBoxModel::new(options),
            controlled_open: None,
            controlled_value: None,
            default_input_value: None,
            controlled_selected_values: None,
            last_active_option: None,
            clearable: false,
            required: false,
            required_explicit: false,
            field_description: None,
            field_validation_state: None,
            cursor: None,
            selection: None,
            selection_anchor: None,
            marked_range: None,
            hide_active_descendant: false,
            last_input_bounds: None,
            faceplate_bounds: None,
            is_selecting_text: false,
            is_typing: false,
            focus_handle: None,
            clear_focus_handle: None,
            expand_focus_handle: None,
            blur_subscription: None,
            expand_blur_subscription: None,
            on_change: None,
            on_value_change: None,
            on_open_change: None,
            on_selected_options_change: None,
            on_option_select: None,
            on_active_option_change: None,
            on_blur: None,
            on_key_down: None,
        }
    }

    pub fn placeholder(mut self, value: impl Into<SharedString>) -> Self {
        self.placeholder = value.into();
        self
    }

    pub fn size(mut self, size: ComponentSize) -> Self {
        self.size = size;
        self.size_explicit = true;
        self
    }

    /// Set a direct accessible name. When composed in a Field, the Field label
    /// supplies the name unless this explicit override is present.
    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.aria_label = Some(label.into());
        self
    }

    pub fn appearance(mut self, appearance: ComboBoxAppearance) -> Self {
        self.appearance = appearance;
        self
    }

    /// Position the list above, below, left, or right of the faceplate.
    pub fn placement(mut self, placement: OverlayPlacement) -> Self {
        self.placement = placement;
        self
    }

    /// Align the list to the start, center, or end of a top/bottom trigger.
    pub fn alignment(mut self, alignment: ComboboxAlignment) -> Self {
        self.alignment = alignment;
        self
    }

    /// Render the list in the view hierarchy instead of as an anchored overlay.
    pub fn inline_popup(mut self, inline: bool) -> Self {
        self.inline_popup = inline;
        self
    }

    /// Render a clear-selection affordance for a selected single option.
    pub fn clearable(mut self, enabled: bool) -> Self {
        self.clearable = enabled;
        self
    }

    pub fn required(mut self, required: bool) -> Self {
        self.required = required;
        self.required_explicit = true;
        self
    }

    fn with_field_context(mut self, field: FieldControlContext) -> Self {
        if self.aria_label.is_none()
            && let Some(label) = field.label
        {
            self.label = label;
        }
        self.id = field.control_id;
        if !self.required_explicit {
            self.required = field.required;
        }
        if !self.size_explicit {
            self.size = match field.size {
                FieldSize::Small => ComponentSize::Small,
                FieldSize::Medium => ComponentSize::Medium,
                FieldSize::Large => ComponentSize::Large,
            };
        }
        self.field_description = field.description;
        self.field_validation_state = Some(field.validation_state);
        self
    }

    pub fn selected_values(mut self, values: Vec<String>) -> Self {
        let _ = self.model.set_selected_values(values.clone());
        self.controlled_selected_values = Some(values);
        self.restore_initial_value();
        self
    }

    pub fn default_selected_values(mut self, values: Vec<String>) -> Self {
        let _ = self.model.set_selected_values(values);
        self.restore_initial_value();
        self
    }

    /// Set the initial input text independently from the selected option.
    pub fn value(mut self, value: impl Into<String>) -> Self {
        let value = value.into();
        self.model.set_value(value.clone());
        self.controlled_value = Some(value);
        self.restore_initial_value();
        self.last_active_option = self.model.active_index();
        self
    }

    /// Set initial input text for an uncontrolled Combobox.
    pub fn default_value(mut self, value: impl Into<String>) -> Self {
        self.default_input_value = Some(value.into());
        self.restore_initial_value();
        self.last_active_option = self.model.active_index();
        self
    }

    /// Start open, matching React's `defaultOpen` behavior.
    pub fn default_open(mut self, open: bool) -> Self {
        if open {
            let _ = self.model.open();
        }
        self.last_active_option = self.model.active_index();
        self
    }

    /// Control listbox visibility. User requests are still emitted through
    /// `on_open_change`; the owner commits them by updating this property.
    pub fn open(mut self, open: bool) -> Self {
        self.controlled_open = Some(open);
        self.model.set_open_state(open);
        self.last_active_option = self.model.active_index();
        self
    }

    /// Keep the listbox open without automatically moving its active option.
    pub fn disable_auto_focus(mut self, disable: bool) -> Self {
        self.model = self.model.auto_focus(!disable);
        self.last_active_option = self.model.active_index();
        self
    }

    pub fn freeform(mut self, enabled: bool) -> Self {
        self.model = self.model.freeform(enabled);
        self
    }

    pub fn multiple(mut self, enabled: bool) -> Self {
        self.model = self.model.multiple(enabled);
        self
    }

    pub fn filtering(mut self, enabled: bool) -> Self {
        self.model = self.model.filtering(enabled);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.model = self.model.disabled(disabled);
        self
    }

    pub fn read_only(mut self, read_only: bool) -> Self {
        self.model = self.model.read_only(read_only);
        self
    }

    /// Use the select-only Dropdown interaction contract (button-like trigger,
    /// character typeahead, no text editing or freeform values).
    pub fn select_only(mut self) -> Self {
        self.model = self.model.editable(false).freeform(false).filtering(false);
        self.kind = ComponentKind::Select;
        self
    }

    fn kind(mut self, kind: ComponentKind) -> Self {
        self.kind = kind;
        self
    }

    pub fn on_change(
        mut self,
        listener: impl FnMut(&[BehaviorAction], &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Box::new(listener));
        self
    }

    pub fn on_value_change(
        mut self,
        listener: impl FnMut(&str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_value_change = Some(Box::new(listener));
        self
    }

    pub fn on_open_change(
        mut self,
        listener: impl FnMut(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_change = Some(Box::new(listener));
        self
    }

    pub fn on_selected_options_change(
        mut self,
        listener: impl FnMut(&[String], &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_selected_options_change = Some(Box::new(listener));
        self
    }

    pub fn on_option_select(
        mut self,
        listener: impl FnMut(&super::behavior::ComboOptionSelection, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_option_select = Some(Box::new(listener));
        self
    }

    pub fn on_active_option_change(
        mut self,
        listener: impl FnMut(&super::behavior::ComboActiveOptionChange, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_active_option_change = Some(Box::new(listener));
        self
    }

    pub fn on_blur(
        mut self,
        listener: impl FnMut(&ComboBoxModel, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_blur = Some(Box::new(listener));
        self
    }

    pub fn on_key_down(
        mut self,
        listener: impl FnMut(&KeyDownEvent, &ComboBoxModel, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_key_down = Some(Box::new(listener));
        self
    }

    pub fn model(&self) -> &ComboBoxModel {
        &self.model
    }

    pub fn is_open(&self) -> bool {
        self.controlled_open.unwrap_or_else(|| self.model.is_open())
    }

    fn restore_controlled_open(&mut self) {
        if let Some(open) = self.controlled_open {
            self.model.set_open_state(open);
        }
    }

    fn restore_controlled_values(&mut self) {
        if let Some(values) = &self.controlled_selected_values {
            let _ = self.model.set_selected_values(values.clone());
        }
        if let Some(value) = &self.controlled_value {
            self.model.set_value(value.clone());
        }
    }

    fn restore_initial_value(&mut self) {
        if let Some(value) = self
            .controlled_value
            .as_ref()
            .or(self.default_input_value.as_ref())
        {
            self.model.set_value(value.clone());
        }
    }

    /// Update the input value after the view has been mounted.
    pub fn set_value(&mut self, value: impl Into<String>, cx: &mut Context<Self>) {
        let value = value.into();
        self.controlled_value = Some(value.clone());
        self.model.set_value(value);
        self.last_active_option = self.model.active_index();
        self.cursor = None;
        self.selection = None;
        self.selection_anchor = None;
        self.marked_range = None;
        cx.notify();
    }

    /// Update selected option values after the view has been mounted.
    pub fn set_selected_values(
        &mut self,
        values: impl IntoIterator<Item = String>,
        cx: &mut Context<Self>,
    ) {
        let values = values.into_iter().collect::<Vec<_>>();
        self.controlled_selected_values = Some(values.clone());
        let _ = self.model.set_selected_values(values);
        self.cursor = None;
        self.selection = None;
        self.selection_anchor = None;
        self.marked_range = None;
        cx.notify();
    }

    pub fn set_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let actions = match (open, self.is_open()) {
            (true, false) => self.model.open(),
            (false, true) => self.model.handle_key(InteractionKey::Escape),
            _ => Vec::new(),
        };
        self.is_typing = false;
        self.emit(actions, window, cx);
    }

    pub fn set_controlled_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.controlled_open = Some(open);
        self.model.set_open_state(open);
        self.last_active_option = self.model.active_index();
        cx.notify();
    }

    /// Replace options after mount, preserving the typed query, selected
    /// values, and still-present active option.
    pub fn set_options(
        &mut self,
        options: Vec<ComboOption>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let previous_active = self
            .last_active_option
            .and_then(|index| self.model.option(index))
            .cloned();
        let actions = self.model.set_options(options);
        let next_active = self
            .model
            .active_index()
            .and_then(|index| self.model.option(index))
            .cloned();
        if previous_active.as_ref().map(|option| &option.value)
            != next_active.as_ref().map(|option| &option.value)
        {
            let change = super::behavior::ComboActiveOptionChange {
                previous_option: previous_active,
                next_option: next_active,
            };
            if let Some(listener) = &mut self.on_active_option_change {
                listener(&change, window, cx);
            }
        }
        self.last_active_option = self.model.active_index();
        self.emit(actions, window, cx);
        cx.notify();
    }

    pub fn component_kind(&self) -> ComponentKind {
        self.kind
    }

    fn emit(&mut self, actions: Vec<BehaviorAction>, window: &mut Window, cx: &mut Context<Self>) {
        self.restore_controlled_open();
        self.restore_controlled_values();
        if actions.is_empty() {
            return;
        }
        if let Some(listener) = &mut self.on_change {
            listener(&actions, window, cx);
        }
        for action in &actions {
            match action {
                BehaviorAction::ValueChanged(value) => {
                    if let Some(listener) = &mut self.on_value_change {
                        listener(value, window, cx);
                    }
                }
                BehaviorAction::OpenChanged(open) => {
                    if let Some(listener) = &mut self.on_open_change {
                        listener(*open, window, cx);
                    }
                }
                BehaviorAction::SelectedOptionsChanged(values) => {
                    if let Some(listener) = &mut self.on_selected_options_change {
                        listener(values, window, cx);
                    }
                }
                BehaviorAction::OptionSelected(selection) => {
                    if let Some(listener) = &mut self.on_option_select {
                        listener(selection, window, cx);
                    }
                }
                BehaviorAction::ActiveChanged(next) => {
                    if self.last_active_option != *next {
                        let change = super::behavior::ComboActiveOptionChange {
                            previous_option: self
                                .last_active_option
                                .and_then(|index| self.model.option(index).cloned()),
                            next_option: next.and_then(|index| self.model.option(index).cloned()),
                        };
                        self.last_active_option = *next;
                        if let Some(listener) = &mut self.on_active_option_change {
                            listener(&change, window, cx);
                        }
                    }
                }
                _ => {}
            }
        }
        cx.notify();
    }

    fn clear_selection_and_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let actions = self.model.clear_selection();
        self.emit(actions, window, cx);
        if let Some(focus_handle) = &self.focus_handle {
            window.focus(focus_handle, cx);
        }
    }

    fn input_text(&self) -> String {
        if !self.model.query().is_empty() {
            self.model.query().to_owned()
        } else {
            self.model.selected_label().unwrap_or_default().to_owned()
        }
    }

    fn input_cursor(&self, text: &str) -> usize {
        floor_char_boundary(text, self.cursor.unwrap_or(text.len()))
    }

    fn replace_input_selection(&mut self, inserted: &str) -> Vec<BehaviorAction> {
        if self.model.is_disabled() || self.model.is_read_only() || !self.model.is_editable() {
            return Vec::new();
        }
        let current = self.input_text();
        let cursor = self.input_cursor(&current);
        let range = self.selection.clone().unwrap_or(cursor..cursor);
        let mut next = current;
        next.replace_range(range.clone(), inserted);
        self.cursor = Some(range.start + inserted.len());
        self.selection = None;
        self.selection_anchor = None;
        self.marked_range = None;
        self.model.edit_input(next)
    }

    fn move_input_cursor(&mut self, offset: usize, extend: bool) {
        let text = self.input_text();
        let old = self.input_cursor(&text);
        let offset = floor_char_boundary(&text, offset);
        if extend {
            let anchor = *self.selection_anchor.get_or_insert(old);
            self.selection = Some(anchor.min(offset)..anchor.max(offset));
        } else {
            self.selection = None;
            self.selection_anchor = None;
        }
        self.cursor = Some(offset);
    }

    fn current_selection(&self) -> Range<usize> {
        let text = self.input_text();
        let cursor = self.input_cursor(&text);
        self.selection.clone().unwrap_or(cursor..cursor)
    }

    fn handle_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> Vec<BehaviorAction> {
        let event_key = event.keystroke.key.to_ascii_lowercase();
        self.hide_active_descendant = matches!(
            event_key.as_str(),
            "arrowleft" | "left" | "arrowright" | "right"
        );
        let modifiers = event.keystroke.modifiers;
        let secondary = modifiers.platform || modifiers.control;
        let text = self.input_text();
        let cursor = self.input_cursor(&text);
        let selected_range = self.current_selection();

        if event_key == "arrowup" && modifiers.alt && self.is_open() {
            return self.model.close_select();
        }

        if self.model.is_editable() && !self.model.is_disabled() && !self.model.is_read_only() {
            if secondary && event_key == "a" {
                self.selection = Some(0..text.len());
                self.selection_anchor = Some(0);
                self.cursor = Some(text.len());
                cx.stop_propagation();
                cx.notify();
                return Vec::new();
            }
            if secondary && event_key == "c" {
                cx.stop_propagation();
                if selected_range.start < selected_range.end {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        text[selected_range].to_owned(),
                    ));
                }
                return Vec::new();
            }
            if secondary && event_key == "x" {
                cx.stop_propagation();
                if selected_range.start < selected_range.end {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        text[selected_range.clone()].to_owned(),
                    ));
                    self.selection = Some(selected_range);
                    return self.replace_input_selection("");
                }
                return Vec::new();
            }
            if secondary && event_key == "v" {
                cx.stop_propagation();
                if let Some(value) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    return self.replace_input_selection(&value);
                }
                return Vec::new();
            }

            match event_key.as_str() {
                "arrowleft" => {
                    cx.stop_propagation();
                    let target = if !modifiers.shift && selected_range.start < selected_range.end {
                        selected_range.start
                    } else if modifiers.platform {
                        0
                    } else if modifiers.control || modifiers.alt {
                        previous_word_boundary(&text, cursor)
                    } else {
                        previous_boundary(&text, cursor)
                    };
                    self.move_input_cursor(target, modifiers.shift);
                    cx.notify();
                    return Vec::new();
                }
                "arrowright" => {
                    cx.stop_propagation();
                    let target = if !modifiers.shift && selected_range.start < selected_range.end {
                        selected_range.end
                    } else if modifiers.platform {
                        text.len()
                    } else if modifiers.control || modifiers.alt {
                        next_word_boundary(&text, cursor)
                    } else {
                        next_boundary(&text, cursor)
                    };
                    self.move_input_cursor(target, modifiers.shift);
                    cx.notify();
                    return Vec::new();
                }
                "home" if !self.is_open() => {
                    cx.stop_propagation();
                    self.move_input_cursor(0, modifiers.shift);
                    cx.notify();
                    return Vec::new();
                }
                "end" if !self.is_open() => {
                    cx.stop_propagation();
                    self.move_input_cursor(text.len(), modifiers.shift);
                    cx.notify();
                    return Vec::new();
                }
                "backspace" if !self.is_open() || !text.is_empty() => {
                    cx.stop_propagation();
                    let range = if selected_range.start < selected_range.end {
                        selected_range
                    } else if (modifiers.control || modifiers.alt) && cursor > 0 {
                        previous_word_boundary(&text, cursor)..cursor
                    } else {
                        previous_boundary(&text, cursor)..cursor
                    };
                    if range.start < range.end {
                        self.selection = Some(range);
                        return self.replace_input_selection("");
                    }
                    if self.model.is_multiple() && text.is_empty() {
                        return self.model.handle_key(InteractionKey::Backspace);
                    }
                    return Vec::new();
                }
                "delete" => {
                    cx.stop_propagation();
                    let range = if selected_range.start < selected_range.end {
                        selected_range
                    } else if (modifiers.control || modifiers.alt) && cursor < text.len() {
                        cursor..next_word_boundary(&text, cursor)
                    } else {
                        cursor..next_boundary(&text, cursor)
                    };
                    if range.start < range.end {
                        self.selection = Some(range);
                        return self.replace_input_selection("");
                    }
                    return Vec::new();
                }
                _ => {}
            }

            if matches!(event_key.as_str(), "space" | " ") {
                if self.is_open() && !self.is_typing {
                    cx.stop_propagation();
                    return self.model.handle_key(InteractionKey::Space);
                }
                if !self.is_open() {
                    return self.model.open();
                }
                return Vec::new();
            }
            if !modifiers.control && !modifiers.platform && !modifiers.alt {
                if let Some(character) = event.keystroke.key_char.as_deref() {
                    if !character.chars().all(char::is_control) {
                        self.is_typing = true;
                        return self.model.open();
                    }
                }
            }
            let resets_typing = match event_key.as_str() {
                "arrowdown" | "down" | "arrowup" | "up" => true,
                "home" | "end" | "pageup" | "pagedown" => self.is_open(),
                "enter" => !self.is_open(),
                _ => false,
            };
            if resets_typing {
                self.is_typing = false;
            }
        } else if let Some(character) = event
            .keystroke
            .key_char
            .as_deref()
            .and_then(|text| text.chars().next())
        {
            if !character.is_control() && !character.is_whitespace() {
                return self.model.type_to_select(character);
            }
        }

        let key = match event_key.as_str() {
            "arrowdown" | "down" => InteractionKey::ArrowDown,
            "arrowup" | "up" => InteractionKey::ArrowUp,
            "arrowleft" | "left" => InteractionKey::ArrowLeft,
            "arrowright" | "right" => InteractionKey::ArrowRight,
            "home" => InteractionKey::Home,
            "end" => InteractionKey::End,
            "enter" => InteractionKey::Enter,
            "space" | " " => InteractionKey::Space,
            "escape" | "esc" => InteractionKey::Escape,
            "tab" => InteractionKey::Tab,
            "pageup" => InteractionKey::PageUp,
            "pagedown" => InteractionKey::PageDown,
            "backspace" => InteractionKey::Backspace,
            "delete" => InteractionKey::Delete,
            _ => return Vec::new(),
        };
        let actions = self.model.handle_key(key);
        if matches!(
            key,
            InteractionKey::Escape | InteractionKey::Enter | InteractionKey::Tab
        ) {
            self.cursor = None;
            self.selection = None;
            self.selection_anchor = None;
            self.marked_range = None;
        }
        actions
    }

    fn handle_focus_loss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus_remains_inside = self
            .focus_handle
            .as_ref()
            .is_some_and(|handle| handle.is_focused(window))
            || self
                .clear_focus_handle
                .as_ref()
                .is_some_and(|handle| handle.is_focused(window))
            || self
                .expand_focus_handle
                .as_ref()
                .is_some_and(|handle| handle.is_focused(window));
        let actions = if focus_remains_inside {
            self.model.blur_input()
        } else {
            self.model.blur()
        };
        self.cursor = None;
        self.selection = None;
        self.selection_anchor = None;
        self.marked_range = None;
        self.is_selecting_text = false;
        self.is_typing = false;
        self.emit(actions, window, cx);
        if let Some(listener) = &mut self.on_blur {
            listener(&self.model, window, cx);
        }
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        let text = self.input_text();
        utf16_to_byte(&text, range.start)..utf16_to_byte(&text, range.end)
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        let text = self.input_text();
        byte_to_utf16(&text, range.start)..byte_to_utf16(&text, range.end)
    }

    fn apply_native_edit(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        marked: bool,
        marked_selection_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.accepts_text_input() {
            return;
        }

        let current = self.input_text();
        let range = range_utf16
            .as_ref()
            .map(|range| utf16_to_byte(&current, range.start)..utf16_to_byte(&current, range.end))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| {
                let cursor = self.input_cursor(&current);
                self.selection.clone().unwrap_or(cursor..cursor)
            });
        let insertion = text.replace(['\r', '\n'], " ");
        let insertion_end = range.start + insertion.len();
        let mut next = current;
        next.replace_range(range.clone(), &insertion);
        self.cursor = Some(insertion_end.min(next.len()));
        self.selection = None;
        self.selection_anchor = None;
        self.marked_range = (marked && !insertion.is_empty()).then_some(range.start..insertion_end);
        if let Some(selected) = marked_selection_utf16 {
            let start = utf16_to_byte(&insertion, selected.start);
            let end = utf16_to_byte(&insertion, selected.end);
            let anchor = range.start + start;
            let head = range.start + end;
            self.cursor = Some(head.min(next.len()));
            if anchor != head {
                self.selection = Some(anchor.min(head)..anchor.max(head));
                self.selection_anchor = Some(anchor);
            }
        }
        self.is_typing = true;
        let actions = self.model.edit_input(next);
        self.emit(actions, window, cx);
        if let Some(focus_handle) = &self.focus_handle {
            window.notify_text_input_changed(focus_handle);
            window.notify_text_selection_changed(focus_handle);
        }
        cx.notify();
    }

    fn accepts_text_input(&self) -> bool {
        self.model.is_editable() && !self.model.is_disabled() && !self.model.is_read_only()
    }
}

impl FieldControl for Combobox {
    fn apply_field_context(self, field: FieldControlContext) -> Self {
        self.with_field_context(field)
    }
}

impl EntityInputHandler for Combobox {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let text = self.input_text();
        let range = utf16_to_byte(&text, range_utf16.start)..utf16_to_byte(&text, range_utf16.end);
        adjusted_range.replace(byte_to_utf16(&text, range.start)..byte_to_utf16(&text, range.end));
        Some(text[range].to_owned())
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
            reversed: !range.is_empty() && self.input_cursor(&self.input_text()) == range.start,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        if let Some(focus_handle) = &self.focus_handle {
            window.notify_text_input_changed(focus_handle);
        }
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_native_edit(range_utf16, text, false, None, window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_native_edit(range_utf16, text, true, selected_range_utf16, window, cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let text = self.input_text();
        let line = shape_input_line(&text, window);
        let start = utf16_to_byte(&text, range_utf16.start);
        let end = utf16_to_byte(&text, range_utf16.end);
        let x1 = line.x_for_index(start);
        let x2 = line.x_for_index(end);
        Some(Bounds::new(
            point(element_bounds.left() + x1, element_bounds.top()),
            size((x2 - x1).abs().max(px(1.0)), element_bounds.size.height),
        ))
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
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
        point: Point<Pixels>,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let text = self.input_text();
        let bounds = self.last_input_bounds?;
        let local = bounds.localize(&point)?;
        let index = shape_input_line(&text, window).closest_index_for_x(local.x);
        Some(byte_to_utf16(&text, index))
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.range_from_utf16(&range_utf16);
        self.cursor = Some(range.end);
        self.selection = (range.start < range.end).then_some(range.clone());
        self.selection_anchor = (range.start < range.end).then_some(range.start);
        if let Some(focus_handle) = &self.focus_handle {
            window.notify_text_selection_changed(focus_handle);
        }
        cx.notify();
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.input_text().encode_utf16().count())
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
            autocorrect: true,
            autocapitalize: gpui::Autocapitalize::Sentences,
            suggestions: true,
            input_action: TextInputAction::Search,
        }
    }
}

fn shape_input_line(text: &str, window: &mut Window) -> gpui::ShapedLine {
    let style = window.text_style();
    let color = style.color;
    let run = TextRun {
        len: text.len(),
        font: style.font(),
        color,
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
    let byte = shape_input_line(text, window).closest_index_for_x(local.x);
    floor_char_boundary(text, byte)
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

impl Render for Combobox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.focus_handle.is_none() {
            let focus_handle = cx.focus_handle();
            let expand_focus_handle = cx.focus_handle();
            let subscription = cx.on_blur(&focus_handle, window, |this, window, cx| {
                this.handle_focus_loss(window, cx);
            });
            let expand_blur_subscription =
                cx.on_blur(&expand_focus_handle, window, |this, window, cx| {
                    this.handle_focus_loss(window, cx);
                });
            self.focus_handle = Some(focus_handle);
            self.expand_focus_handle = Some(expand_focus_handle);
            self.blur_subscription = Some(subscription);
            self.expand_blur_subscription = Some(expand_blur_subscription);
        }
        let focus_handle = self
            .focus_handle
            .as_ref()
            .expect("Combobox focus handle is initialized")
            .clone();
        let expand_focus_handle = self
            .expand_focus_handle
            .as_ref()
            .expect("Combobox expand icon focus handle is initialized")
            .clone();
        let colors = self.theme.colors;
        let is_open = self.is_open();
        let disabled = self.model.is_disabled();
        let editable = self.model.is_editable();
        let query = self.model.query().to_owned();
        let display_value = if editable && query.is_empty() {
            self.model.selected_label().unwrap_or_default().to_owned()
        } else {
            self.model.display_value()
        };
        let has_value = !display_value.is_empty();
        let show_caret = editable
            && !disabled
            && self
                .focus_handle
                .as_ref()
                .is_some_and(|handle| handle.is_focused(window));
        let has_selection = self.model.selected().next().is_some();
        let show_clear_icon =
            has_selection && !disabled && self.clearable && !self.model.is_multiple();
        let is_dropdown = self.kind == ComponentKind::Dropdown;
        let clear_focus_handle = if is_dropdown && show_clear_icon {
            Some(
                self.clear_focus_handle
                    .get_or_insert_with(|| cx.focus_handle())
                    .clone(),
            )
        } else {
            None
        };
        let placeholder = self.placeholder.clone();
        let label = self
            .aria_label
            .clone()
            .unwrap_or_else(|| self.label.clone());
        let id = self.id.clone();
        let input_height = match self.size {
            ComponentSize::Small => 24.0,
            ComponentSize::Medium => 32.0,
            ComponentSize::Large => 40.0,
        };

        let (faceplate_bg, mut faceplate_border) = match self.appearance {
            ComboBoxAppearance::Outline => (colors.background1, colors.stroke1),
            ComboBoxAppearance::FilledDarker => (colors.background3, colors.stroke2),
            ComboBoxAppearance::FilledLighter => (colors.background2, colors.stroke2),
            ComboBoxAppearance::Underline => (colors.background1, colors.stroke2),
        };
        if let Some(validation_state) = self.field_validation_state {
            faceplate_border = match validation_state {
                FieldValidationState::Error => colors.danger_foreground,
                FieldValidationState::Warning => colors.warning_foreground,
                FieldValidationState::Success => colors.success_foreground,
                FieldValidationState::None => faceplate_border,
            };
        }
        let role = if editable {
            gpui::Role::EditableComboBox
        } else {
            gpui::Role::ComboBox
        };

        let start = self.input_cursor(&display_value);
        let selection = self
            .selection
            .clone()
            .map(|range| {
                floor_char_boundary(&display_value, range.start)
                    ..floor_char_boundary(&display_value, range.end)
            })
            .unwrap_or(start..start);
        let marked = self.marked_range.as_ref().map(|range| {
            floor_char_boundary(&display_value, range.start)
                ..floor_char_boundary(&display_value, range.end.min(display_value.len()))
        });
        let mut value = div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .items_center()
            .text_size(px(14.0));
        if !has_value {
            if show_caret {
                value = value.child(div().text_color(colors.focus_stroke.to_gpui()).child("│"));
            }
            value = value
                .text_color(colors.foreground3.to_gpui())
                .child(placeholder.clone());
        } else {
            let mut boundaries = vec![0, display_value.len()];
            if selection.start < selection.end {
                boundaries.extend([selection.start, selection.end]);
            }
            if let Some(marked) = &marked {
                boundaries.extend([marked.start, marked.end]);
            }
            if show_caret {
                boundaries.push(start);
            }
            boundaries.sort_unstable();
            boundaries.dedup();
            for (index, boundary) in boundaries.iter().copied().enumerate() {
                if show_caret && boundary == start {
                    value = value.child(div().text_color(colors.focus_stroke.to_gpui()).child("│"));
                }
                let Some(next) = boundaries.get(index + 1).copied() else {
                    continue;
                };
                if next == boundary {
                    continue;
                }
                let mut segment = div().child(display_value[boundary..next].to_owned());
                if selection.start < selection.end
                    && boundary < selection.end
                    && next > selection.start
                {
                    segment = segment.bg(colors.background1_selected.to_gpui());
                }
                if marked
                    .as_ref()
                    .is_some_and(|range| boundary < range.end && next > range.start)
                {
                    segment = segment.underline();
                }
                value = value.child(segment);
            }
        }
        let value_content = value.into_any_element();
        let value_element = div()
            .relative()
            .flex_1()
            .min_w(px(0.0))
            .items_center()
            .child(value_content);
        let value_element = if editable && !disabled {
            let bounds_entity = cx.entity().clone();
            let input_entity = bounds_entity.clone();
            let input_focus_handle = focus_handle.clone();
            let pointer_focus_handle = input_focus_handle.clone();
            value_element.child(
                canvas(
                    move |bounds, window, cx| {
                        let down_entity = bounds_entity.clone();
                        let down_focus_handle = pointer_focus_handle.clone();
                        window.on_mouse_event(move |event: &MouseDownEvent, _, window, cx| {
                            if event.button != MouseButton::Left
                                || !bounds.contains(&event.position)
                            {
                                return;
                            }
                            window.focus(&down_focus_handle, cx);
                            let point = event.position;
                            down_entity.update(cx, |this, cx| {
                                let text = this.input_text();
                                let offset = cursor_for_point(&text, bounds, point, window);
                                this.cursor = Some(offset);
                                this.selection = None;
                                this.selection_anchor = Some(offset);
                                this.is_selecting_text = true;
                                if let Some(focus_handle) = &this.focus_handle {
                                    window.notify_text_selection_changed(focus_handle);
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
                                let text = this.input_text();
                                let offset = cursor_for_point(&text, bounds, point, window);
                                let anchor = this.selection_anchor.unwrap_or(offset);
                                this.cursor = Some(offset);
                                this.selection = (anchor != offset)
                                    .then_some(anchor.min(offset)..anchor.max(offset));
                                if let Some(focus_handle) = &this.focus_handle {
                                    window.notify_text_selection_changed(focus_handle);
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
                        bounds_entity.update(cx, |this, _| {
                            this.last_input_bounds = Some(bounds);
                        });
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
            )
        } else {
            value_element
        };

        let mut input = div()
            .id(format!("{}-input", id))
            .relative()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(Spacing::SMALL))
            .min_h(px(input_height))
            .px(px(Spacing::MEDIUM))
            .rounded_md()
            .when(
                self.appearance == ComboBoxAppearance::Underline,
                |faceplate| faceplate.border_0().border_b_1(),
            )
            .when(
                self.appearance != ComboBoxAppearance::Underline,
                |faceplate| faceplate.border_1(),
            )
            .border_color(
                (if disabled {
                    colors.stroke2
                } else {
                    faceplate_border
                })
                .to_gpui(),
            )
            .bg(faceplate_bg.to_gpui())
            .text_color(
                if disabled {
                    colors.foreground_disabled
                } else if !has_value {
                    colors.foreground3
                } else {
                    colors.foreground1
                }
                .to_gpui(),
            )
            .role(role)
            .accessibility_id(id.clone())
            .aria_label(label.clone())
            .aria_expanded(is_open)
            .aria_value(display_value.clone());

        if !has_value {
            input = input.aria_placeholder(placeholder.clone());
        }
        let mut descriptions = Vec::new();
        if self.required {
            descriptions.push("Required".to_owned());
        }
        if let Some(description) = &self.field_description {
            descriptions.push(description.to_string());
        }
        if !descriptions.is_empty() {
            input = input.aria_description(descriptions.join(". "));
        }
        if !disabled {
            input = input
                .focusable()
                .tab_stop(true)
                .track_focus(&focus_handle)
                .focus_visible(move |style| {
                    style.border_2().border_color(colors.focus_stroke.to_gpui())
                })
                .on_click(cx.listener(|this, _, window, cx| {
                    let actions = if this.is_open() {
                        this.model.handle_key(InteractionKey::Escape)
                    } else {
                        this.model.open()
                    };
                    this.emit(actions, window, cx);
                }))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    let escape_closes_open_popup =
                        event.keystroke.key.eq_ignore_ascii_case("escape") && this.is_open();
                    let key = event.keystroke.key.to_ascii_lowercase();
                    let handled_popup_key = match key.as_str() {
                        "arrowdown" | "down" | "arrowup" | "up" | "home" | "end" | "pageup"
                        | "pagedown" | "enter" => true,
                        "space" | " " => {
                            !this.model.is_editable() || (this.is_open() && !this.is_typing)
                        }
                        _ => false,
                    };
                    let actions = this.handle_key(event, cx);
                    if escape_closes_open_popup || handled_popup_key {
                        cx.stop_propagation();
                    }
                    if this.model.is_editable()
                        && let Some(focus_handle) = &this.focus_handle
                    {
                        window.notify_text_selection_changed(focus_handle);
                    }
                    this.emit(actions, window, cx);
                    if let Some(listener) = &mut this.on_key_down {
                        listener(event, &this.model, window, cx);
                    }
                }));
        }
        input = input.child(value_element);
        if show_clear_icon {
            let mut clear = div()
                .id(format!("{}-clear", id))
                .px(px(Spacing::XS))
                .child("×");
            if is_dropdown {
                let clear_focus_handle = clear_focus_handle
                    .as_ref()
                    .expect("Dropdown clear button focus handle is initialized");
                clear = clear
                    .role(gpui::Role::Button)
                    .aria_label("Clear selection")
                    .focusable()
                    .tab_stop(true)
                    .track_focus(clear_focus_handle)
                    .focus_visible(move |style| {
                        style.border_2().border_color(colors.focus_stroke.to_gpui())
                    });
            } else {
                clear = clear.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        if let Some(focus_handle) = &this.focus_handle {
                            window.focus(focus_handle, cx);
                        }
                    }),
                );
            }
            input = input.child(clear.on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.clear_selection_and_focus(window, cx);
            })));
        }
        let expand_accessible_name = if label.is_empty() {
            "Open".to_owned()
        } else {
            format!("Open {label}")
        };
        let expand_icon = div()
            .id(format!("{}-expand", id))
            .role(gpui::Role::Button)
            .aria_label(expand_accessible_name)
            .aria_expanded(is_open)
            .px(px(Spacing::XS))
            .child(if is_open { "⌃" } else { "⌄" });
        let expand_icon = if disabled {
            expand_icon.tab_stop(false)
        } else {
            expand_icon
                .focusable()
                .tab_stop(!show_clear_icon)
                .track_focus(&expand_focus_handle)
                .focus_visible(move |style| {
                    style.border_2().border_color(colors.focus_stroke.to_gpui())
                })
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    let key = event.keystroke.key.to_ascii_lowercase();
                    let actions = match key.as_str() {
                        "escape" | "esc" if this.is_open() => {
                            cx.stop_propagation();
                            this.model.handle_key(InteractionKey::Escape)
                        }
                        _ => Vec::new(),
                    };
                    if !actions.is_empty() {
                        window.focus(
                            this.focus_handle
                                .as_ref()
                                .expect("Combobox focus handle is initialized"),
                            cx,
                        );
                        this.emit(actions, window, cx);
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    window.focus(
                        this.focus_handle
                            .as_ref()
                            .expect("Combobox focus handle is initialized"),
                        cx,
                    );
                    let actions = if this.is_open() {
                        this.model.handle_key(InteractionKey::Escape)
                    } else {
                        this.model.open()
                    };
                    this.emit(actions, window, cx);
                }))
        };
        input = input.child(expand_icon);
        let faceplate_entity = cx.entity().clone();
        input = input.child(
            canvas(
                move |bounds, _, cx| {
                    faceplate_entity.update(cx, |this, cx| {
                        if this.faceplate_bounds != Some(bounds) {
                            this.faceplate_bounds = Some(bounds);
                            if this.is_open() {
                                cx.notify();
                            }
                        }
                    });
                },
                |_, _, _, _| (),
            )
            .absolute()
            .inset_0(),
        );

        let mut root = div()
            .id(format!("{}-root", id))
            .relative()
            .flex()
            .flex_col()
            .gap(px(Spacing::XS))
            .w_full()
            .child(input);

        if is_open && let Some(faceplate_bounds) = self.faceplate_bounds {
            let indexes = self.model.visible_indexes();
            let mut rows = Vec::with_capacity(indexes.len());
            let mut cursor = 0;
            while cursor < indexes.len() {
                let index = indexes[cursor];
                let group = self
                    .model
                    .option(index)
                    .and_then(|option| option.group.clone());
                if let Some(group_label) = group {
                    let mut group_indexes = Vec::new();
                    while cursor < indexes.len()
                        && self
                            .model
                            .option(indexes[cursor])
                            .and_then(|option| option.group.as_deref())
                            == Some(group_label.as_str())
                    {
                        group_indexes.push(indexes[cursor]);
                        cursor += 1;
                    }
                    let mut group_rows = Vec::with_capacity(group_indexes.len());
                    for group_index in group_indexes {
                        group_rows.push(render_option(self, group_index, &id, cx));
                    }
                    rows.push(
                        div()
                            .id(format!("{}-group-{}", id, cursor))
                            .flex()
                            .flex_col()
                            .gap(px(Spacing::XXS))
                            .role(gpui::Role::Group)
                            .aria_label(group_label.clone())
                            .child(
                                div()
                                    .px(px(Spacing::MEDIUM))
                                    .py(px(Spacing::XS))
                                    .text_color(colors.foreground3.to_gpui())
                                    .text_size(px(12.0))
                                    .child(group_label),
                            )
                            .children(group_rows)
                            .into_any_element(),
                    );
                    continue;
                }
                rows.push(render_option(self, index, &id, cx));
                cursor += 1;
            }
            let popup = div()
                .id(format!("{}-listbox", id))
                .flex()
                .flex_col()
                .gap(px(Spacing::XXS))
                .w(faceplate_bounds.size.width)
                .max_h(px(240.0))
                .overflow_y_scroll()
                .p(px(Spacing::XS))
                .rounded_md()
                .border_1()
                .border_color(colors.stroke2.to_gpui())
                .bg(colors.background1.to_gpui())
                .shadow(crate::foundations::Elevation::Level8.gpui_shadows(&self.theme))
                .role(gpui::Role::ListBox)
                .children(rows);
            if self.inline_popup {
                root = root.child(popup);
            } else {
                let (target_anchor, popup_anchor, offset) = match (self.placement, self.alignment) {
                    (OverlayPlacement::Bottom, ComboboxAlignment::Start) => (
                        Anchor::BottomLeft,
                        Anchor::TopLeft,
                        point(px(0.0), px(Spacing::XS)),
                    ),
                    (OverlayPlacement::Bottom, ComboboxAlignment::Center) => (
                        Anchor::BottomCenter,
                        Anchor::TopCenter,
                        point(px(0.0), px(Spacing::XS)),
                    ),
                    (OverlayPlacement::Bottom, ComboboxAlignment::End) => (
                        Anchor::BottomRight,
                        Anchor::TopRight,
                        point(px(0.0), px(Spacing::XS)),
                    ),
                    (OverlayPlacement::Top, ComboboxAlignment::Start) => (
                        Anchor::TopLeft,
                        Anchor::BottomLeft,
                        point(px(0.0), px(-Spacing::XS)),
                    ),
                    (OverlayPlacement::Top, ComboboxAlignment::Center) => (
                        Anchor::TopCenter,
                        Anchor::BottomCenter,
                        point(px(0.0), px(-Spacing::XS)),
                    ),
                    (OverlayPlacement::Top, ComboboxAlignment::End) => (
                        Anchor::TopRight,
                        Anchor::BottomRight,
                        point(px(0.0), px(-Spacing::XS)),
                    ),
                    (OverlayPlacement::Left, _) => (
                        Anchor::LeftCenter,
                        Anchor::RightCenter,
                        point(px(-Spacing::XS), px(0.0)),
                    ),
                    (OverlayPlacement::Right, _) => (
                        Anchor::RightCenter,
                        Anchor::LeftCenter,
                        point(px(Spacing::XS), px(0.0)),
                    ),
                };
                root = root.child(
                    deferred(
                        anchored()
                            .attach(faceplate_bounds, target_anchor)
                            .anchor(popup_anchor)
                            .offset(offset)
                            .child(popup),
                    )
                    .with_priority(2),
                );
            }
            root = root.on_mouse_down_out(cx.listener(|this, _, window, cx| {
                let actions = this.model.handle_key(InteractionKey::Escape);
                this.cursor = None;
                this.selection = None;
                this.selection_anchor = None;
                this.is_typing = false;
                this.emit(actions, window, cx);
            }));
        }

        root
    }
}

fn render_option(
    this: &mut Combobox,
    index: usize,
    id: &SharedString,
    cx: &mut Context<Combobox>,
) -> gpui::AnyElement {
    let Some(option) = this.model.option(index) else {
        return div()
            .id(format!("{}-missing-option-{index}", id))
            .into_any_element();
    };
    let option_label = option.label.clone();
    let selected = this.model.is_selected(index);
    let active = this.model.active_index() == Some(index);
    let disabled = option.disabled || this.model.is_disabled();
    let multiple = this.model.is_multiple();
    let row_colors = this.theme.colors;
    let role = if multiple {
        gpui::Role::MenuItemCheckBox
    } else {
        gpui::Role::ListBoxOption
    };
    let mut row = div()
        .id(format!("{}-option-{index}", id))
        .flex()
        .items_center()
        .justify_between()
        .min_h(px(32.0))
        .px(px(Spacing::MEDIUM))
        .rounded_sm()
        .text_color(
            if disabled {
                row_colors.foreground_disabled
            } else {
                row_colors.foreground1
            }
            .to_gpui(),
        )
        .role(role)
        .when(!multiple, |row| row.aria_selected(selected))
        .when(active && !this.hide_active_descendant, |row| {
            row.aria_active_descendant()
        })
        .child(option_label.clone());
    if multiple {
        row = row.aria_toggled(if selected {
            Toggled::True
        } else {
            Toggled::False
        });
    }
    if selected {
        row = row
            .bg(row_colors.background1_selected.to_gpui())
            .child(if multiple { "✓" } else { "✔" });
    } else if active {
        row = row.bg(row_colors.subtle_hover.to_gpui());
    } else if !disabled {
        row = row.hover(move |style| style.bg(row_colors.subtle_hover.to_gpui()));
    }
    if !disabled {
        row = row.on_click(cx.listener(move |this, _, window, cx| {
            let actions = this.model.choose(index);
            this.emit(actions, window, cx);
        }));
    }
    row.into_any_element()
}

fn floor_char_boundary(text: &str, offset: usize) -> usize {
    let mut result = 0;
    for (index, _) in text.char_indices() {
        if index > offset {
            break;
        }
        result = index;
    }
    if offset >= text.len() {
        text.len()
    } else {
        result
    }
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
    while chars.peek().is_some_and(|(_, ch)| ch.is_whitespace()) {
        chars.next();
    }
    while chars.peek().is_some_and(|(_, ch)| !ch.is_whitespace()) {
        chars.next();
    }
    chars
        .peek()
        .map_or(0, |(index, character)| *index + character.len_utf8())
}

fn next_word_boundary(text: &str, offset: usize) -> usize {
    let suffix = &text[floor_char_boundary(text, offset)..];
    let mut chars = suffix.char_indices().peekable();
    while chars.peek().is_some_and(|(_, ch)| !ch.is_whitespace()) {
        chars.next();
    }
    while chars.peek().is_some_and(|(_, ch)| ch.is_whitespace()) {
        chars.next();
    }
    chars.peek().map_or(text.len(), |(index, _)| {
        floor_char_boundary(text, offset) + *index
    })
}

/// Alternate capitalization commonly used for this control.
pub type ComboBox = Combobox;

/// Constructor namespace for the select-only control from the same upstream
/// package. It returns the common view with the select-only contract enabled.
pub struct Dropdown;

impl Dropdown {
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        options: Vec<ComboOption>,
        theme: ResolvedTheme,
    ) -> Combobox {
        Combobox::new(id, label, options, theme)
            .select_only()
            .kind(ComponentKind::Dropdown)
    }
}

/// Select-only combobox surface. The constructor returns the shared native
/// selection view with filtering and freeform disabled.
pub struct Select;
impl Select {
    pub const KIND: ComponentKind = ComponentKind::Select;
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        options: Vec<ComboOption>,
        theme: ResolvedTheme,
    ) -> Combobox {
        Combobox::new(id, label, options, theme).select_only()
    }
}
