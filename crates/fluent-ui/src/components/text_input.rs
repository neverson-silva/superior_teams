//! Fluent text controls with selection, clipboard shortcuts, validation, and search clearing.

use gpui::prelude::*;
use gpui::{
    App, Autocapitalize, Bounds, ClickEvent, ClipboardItem, Context, CursorStyle, Element,
    ElementId, ElementInputHandler, Entity, EntityInputHandler, FocusHandle, GlobalElementId,
    KeyDownEvent, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad,
    Pixels, Point, Render, SharedString, Style, Subscription, TextInputAction,
    TextInputConfiguration, TextRun, UTF16Selection, UnderlineStyle, Window, WrappedLine, div,
    fill, point, px, relative, size,
};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

use super::{
    ComponentKind,
    forms::{FieldControl, FieldControlContext, FieldSize, FieldValidationState},
};
use crate::{ResolvedTheme, foundations::Spacing};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextInputSize {
    Small,
    #[default]
    Medium,
    Large,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextInputAppearance {
    #[default]
    Outline,
    FilledDarker,
    FilledLighter,
    Underline,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextInputType {
    #[default]
    Text,
    Email,
    Number,
    Password,
    Search,
    Telephone,
    Url,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextareaResize {
    #[default]
    None,
    Horizontal,
    Vertical,
    Both,
}

type ChangeListener = dyn FnMut(&str, &mut App) + 'static;
type SubmitListener = dyn FnMut(&str, &mut Window, &mut App) + 'static;
type FocusListener = dyn FnMut(&mut Window, &mut App) + 'static;
type KeyDownListener = dyn FnMut(&KeyDownEvent, &mut Window, &mut App) -> bool + 'static;
type ClickListener = dyn FnMut(&ClickEvent, &mut Window, &mut App) + 'static;

struct TextFieldState {
    kind: ComponentKind,
    id: ElementId,
    label: SharedString,
    value: String,
    controlled_value: bool,
    placeholder: SharedString,
    prefix: Option<SharedString>,
    suffix: Option<SharedString>,
    input_type: TextInputType,
    appearance: TextInputAppearance,
    borderless: bool,
    size: TextInputSize,
    disabled: bool,
    read_only: bool,
    required: bool,
    required_explicit: bool,
    invalid: bool,
    invalid_explicit: bool,
    size_explicit: bool,
    accessibility_id: Option<SharedString>,
    field_description: Option<SharedString>,
    clearable: bool,
    max_length: Option<usize>,
    rows: usize,
    textarea_resize: TextareaResize,
    textarea_dimensions: Option<(Pixels, Pixels)>,
    resize_drag_start: Option<(Point<Pixels>, Pixels, Pixels)>,
    cursor: usize,
    selection: Option<Range<usize>>,
    selection_anchor: Option<usize>,
    marked_range: Option<Range<usize>>,
    last_display_text: Option<String>,
    last_positions: Vec<(usize, Point<Pixels>)>,
    last_bounds: Option<Bounds<Pixels>>,
    last_line_height: Pixels,
    text_scroll_offset: Point<Pixels>,
    is_selecting: bool,
    theme: ResolvedTheme,
    focus_handle: Option<FocusHandle>,
    focus_subscription: Option<Subscription>,
    blur_subscription: Option<Subscription>,
    on_change: Option<Box<ChangeListener>>,
    on_submit: Option<Box<SubmitListener>>,
    on_focus: Option<Box<FocusListener>>,
    on_blur: Option<Box<FocusListener>>,
    on_key_down: Option<Box<KeyDownListener>>,
    on_click: Option<Box<ClickListener>>,
}
impl TextFieldState {
    fn new(
        kind: ComponentKind,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            kind,
            id: id.into(),
            label: label.into(),
            value: String::new(),
            controlled_value: false,
            placeholder: SharedString::default(),
            prefix: None,
            suffix: None,
            input_type: if kind == ComponentKind::SearchBox {
                TextInputType::Search
            } else {
                TextInputType::Text
            },
            appearance: TextInputAppearance::Outline,
            borderless: false,
            size: TextInputSize::Medium,
            disabled: false,
            read_only: false,
            required: false,
            required_explicit: false,
            invalid: false,
            invalid_explicit: false,
            size_explicit: false,
            accessibility_id: None,
            field_description: None,
            clearable: kind == ComponentKind::SearchBox,
            max_length: None,
            rows: 2,
            textarea_resize: TextareaResize::None,
            textarea_dimensions: None,
            resize_drag_start: None,
            focus_handle: None,
            focus_subscription: None,
            blur_subscription: None,
            cursor: 0,
            selection: None,
            selection_anchor: None,
            marked_range: None,
            last_display_text: None,
            last_positions: Vec::new(),
            last_bounds: None,
            last_line_height: px(20.0),
            text_scroll_offset: point(px(0.0), px(0.0)),
            theme,
            on_change: None,
            on_submit: None,
            on_focus: None,
            on_blur: None,
            on_key_down: None,
            on_click: None,
            is_selecting: false,
        }
    }
    fn apply_field_context(&mut self, field: FieldControlContext) {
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
                FieldSize::Small => TextInputSize::Small,
                FieldSize::Medium => TextInputSize::Medium,
                FieldSize::Large => TextInputSize::Large,
            };
        }
        self.field_description = field.description;
    }
    fn set_value(&mut self, value: impl Into<String>, controlled: bool) {
        self.value = value.into();
        self.cursor = floor_char_boundary(&self.value, self.cursor.min(self.value.len()));
        self.controlled_value = controlled;
        self.selection = None;
        self.selection_anchor = None;
        self.marked_range = None;
    }
    fn set_text(&mut self, value: String, cx: &mut Context<impl Sized + 'static>) {
        self.cursor = floor_char_boundary(&value, self.cursor.min(value.len()));
        self.value = value;
        if let Some(listener) = &mut self.on_change {
            listener(&self.value, cx);
        }
        cx.notify();
    }
    fn selected_range(&self) -> Range<usize> {
        self.selection.clone().unwrap_or(self.cursor..self.cursor)
    }
    fn replace_selection<T: 'static>(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<T>,
    ) {
        if self.disabled || self.read_only {
            return;
        }
        let range = self.selected_range();
        let insertion = sanitize_native_text(text, self.input_type, self.kind);
        let insertion = limited_insertion(&self.value, range.clone(), &insertion, self.max_length);
        let mut next = self.value.clone();
        next.replace_range(range.clone(), &insertion);
        if next == self.value {
            return;
        }
        self.cursor = range.start + insertion.len();
        self.selection = None;
        self.selection_anchor = None;
        if self.controlled_value {
            if let Some(listener) = &mut self.on_change {
                listener(&next, cx);
            }
        } else {
            self.set_text(next, cx);
        }
        if let Some(focus_handle) = &self.focus_handle {
            window.notify_text_input_changed(focus_handle);
            window.notify_text_selection_changed(focus_handle);
        }
        cx.notify();
    }
    fn move_cursor(
        &mut self,
        offset: usize,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<impl Sized + 'static>,
    ) {
        let old = self.cursor;
        let offset = floor_char_boundary(&self.value, offset);
        if extend {
            let anchor = *self.selection_anchor.get_or_insert(old);
            self.selection = Some(anchor.min(offset)..anchor.max(offset));
        } else {
            self.selection = None;
            self.selection_anchor = None;
        }
        self.cursor = offset;
        if let Some(focus_handle) = &self.focus_handle {
            window.notify_text_selection_changed(focus_handle);
        }
        cx.notify();
    }
    fn key_down<T: 'static>(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<T>,
    ) -> bool {
        if self.disabled {
            return true;
        }
        let key = event.keystroke.key.to_ascii_lowercase();
        let modifiers = event.keystroke.modifiers;
        let secondary = modifiers.platform || modifiers.control;
        if secondary
            && self.kind == ComponentKind::Textarea
            && matches!(key.as_str(), "home" | "end")
        {
            let target = if key == "home" { 0 } else { self.value.len() };
            self.move_cursor(target, modifiers.shift, window, cx);
            return true;
        }
        if secondary && key == "a" {
            self.selection = Some(0..self.value.len());
            self.selection_anchor = Some(0);
            self.cursor = self.value.len();
            if let Some(focus_handle) = &self.focus_handle {
                window.notify_text_selection_changed(focus_handle);
            }
            cx.notify();
            return true;
        }
        if secondary && key == "c" {
            let range = self.selected_range();
            if range.start < range.end {
                cx.write_to_clipboard(ClipboardItem::new_string(self.value[range].to_owned()));
            }
            return true;
        }
        if secondary && key == "x" {
            let range = self.selected_range();
            if range.start < range.end {
                cx.write_to_clipboard(ClipboardItem::new_string(
                    self.value[range.clone()].to_owned(),
                ));
                self.selection = Some(range);
                self.replace_selection("", window, cx);
            }
            return true;
        }
        if secondary && key == "v" {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                self.replace_selection(&text, window, cx);
            }
            return true;
        }
        match key.as_str() {
            "backspace" => {
                if self.selection.is_none() {
                    let start = previous_boundary(&self.value, self.cursor);
                    if start == self.cursor {
                        return true;
                    }
                    self.selection = Some(start..self.cursor);
                }
                self.replace_selection("", window, cx);
            }
            "delete" => {
                if self.selection.is_none() {
                    let end = next_boundary(&self.value, self.cursor);
                    if end == self.cursor {
                        return true;
                    }
                    self.selection = Some(self.cursor..end);
                }
                self.replace_selection("", window, cx);
            }
            "arrowleft" => {
                let range = self.selected_range();
                let target = if !modifiers.shift && range.start < range.end {
                    range.start
                } else {
                    previous_boundary(&self.value, self.cursor)
                };
                self.move_cursor(target, modifiers.shift, window, cx);
            }
            "arrowright" => {
                let range = self.selected_range();
                let target = if !modifiers.shift && range.start < range.end {
                    range.end
                } else {
                    next_boundary(&self.value, self.cursor)
                };
                self.move_cursor(target, modifiers.shift, window, cx);
            }
            "arrowup" if self.kind == ComponentKind::Textarea => {
                let target = self.vertical_cursor_target(self.cursor, false);
                self.move_cursor(target, modifiers.shift, window, cx);
            }
            "arrowdown" if self.kind == ComponentKind::Textarea => {
                let target = self.vertical_cursor_target(self.cursor, true);
                self.move_cursor(target, modifiers.shift, window, cx);
            }
            "home" => self.move_cursor(
                if self.kind == ComponentKind::Textarea {
                    self.visual_line_edge(self.cursor, false)
                } else {
                    0
                },
                modifiers.shift,
                window,
                cx,
            ),
            "end" => self.move_cursor(
                if self.kind == ComponentKind::Textarea {
                    self.visual_line_edge(self.cursor, true)
                } else {
                    self.value.len()
                },
                modifiers.shift,
                window,
                cx,
            ),
            "enter" if self.kind == ComponentKind::Textarea => return false,
            "enter" if !modifiers.shift => {
                if let Some(listener) = &mut self.on_submit {
                    listener(&self.value, window, cx);
                }
                return true;
            }
            _ => return false,
        }
        true
    }
    fn clear<T: 'static>(&mut self, window: &mut Window, cx: &mut Context<T>) {
        if self.disabled || self.read_only {
            return;
        }
        self.cursor = 0;
        self.selection = None;
        self.selection_anchor = None;
        self.marked_range = None;
        if self.controlled_value {
            if let Some(listener) = &mut self.on_change {
                listener("", cx);
            }
        } else {
            self.set_text(String::new(), cx);
        }
        if let Some(focus_handle) = &self.focus_handle {
            window.notify_text_input_changed(focus_handle);
            window.notify_text_selection_changed(focus_handle);
            window.focus(focus_handle, cx);
        }
        cx.notify();
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        utf16_to_byte(&self.value, range.start)..utf16_to_byte(&self.value, range.end)
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        byte_to_utf16(&self.value, range.start)..byte_to_utf16(&self.value, range.end)
    }

    fn apply_native_edit<T: 'static>(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        marked: bool,
        marked_selection_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<T>,
    ) {
        if self.disabled || self.read_only {
            return;
        }

        let range = range_utf16
            .as_ref()
            .map(|range| self.range_from_utf16(range))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range());
        let insertion = sanitize_native_text(text, self.input_type, self.kind);
        let insertion = limited_insertion(&self.value, range.clone(), &insertion, self.max_length);
        let insertion_end = range.start + insertion.len();
        let mut next = self.value.clone();
        next.replace_range(range.clone(), &insertion);
        if next == self.value {
            if self.marked_range.take().is_some()
                && let Some(focus_handle) = &self.focus_handle
            {
                window.notify_text_input_changed(focus_handle);
                cx.notify();
            }
            return;
        }
        self.cursor = insertion_end.min(next.len());
        self.selection = None;
        self.selection_anchor = None;
        self.marked_range = if marked && !insertion.is_empty() {
            Some(range.start..insertion_end)
        } else {
            None
        };

        if let Some(selected) = marked_selection_utf16 {
            let start = utf16_to_byte(&insertion, selected.start);
            let end = utf16_to_byte(&insertion, selected.end);
            let anchor = range.start + start;
            let head = range.start + end;
            self.cursor = head.min(next.len());
            if anchor != head {
                self.selection = Some(anchor.min(head)..anchor.max(head));
                self.selection_anchor = Some(anchor);
            }
        }

        if self.controlled_value {
            if let Some(listener) = &mut self.on_change {
                listener(&next, cx);
            }
        } else {
            self.value = next;
        }
        if let Some(focus_handle) = &self.focus_handle {
            window.notify_text_input_changed(focus_handle);
            window.notify_text_selection_changed(focus_handle);
        }
        cx.notify();
    }

    fn display_offset_for_content(&self, byte_offset: usize) -> usize {
        if self.input_type == TextInputType::Password {
            self.value[..floor_char_boundary(&self.value, byte_offset)]
                .chars()
                .count()
                * '•'.len_utf8()
        } else {
            floor_char_boundary(&self.value, byte_offset)
        }
    }

    fn content_offset_for_display(&self, byte_offset: usize) -> usize {
        if self.input_type == TextInputType::Password {
            let count = byte_offset / '•'.len_utf8();
            self.value
                .char_indices()
                .nth(count)
                .map(|(index, _)| index)
                .unwrap_or(self.value.len())
        } else {
            floor_char_boundary(&self.value, byte_offset.min(self.value.len()))
        }
    }

    fn byte_offset_for_point(&self, screen_point: Point<Pixels>) -> Option<usize> {
        let bounds = self.last_bounds?;
        self.last_display_text.as_deref()?;
        let local = bounds.localize(&screen_point)?;
        let display_index = self
            .last_positions
            .iter()
            .min_by(|(_, a), (_, b)| {
                let a_distance = (a.y - local.y).abs() * 4.0 + (a.x - local.x).abs();
                let b_distance = (b.y - local.y).abs() * 4.0 + (b.x - local.x).abs();
                a_distance
                    .partial_cmp(&b_distance)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })?
            .0;
        Some(self.content_offset_for_display(display_index))
    }

    fn set_cursor_from_point<T: 'static>(
        &mut self,
        point: Point<Pixels>,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<T>,
    ) {
        if let Some(offset) = self.byte_offset_for_point(point) {
            self.move_cursor(offset, extend, window, cx);
        }
    }

    fn begin_resize(&mut self, screen_point: Point<Pixels>) -> bool {
        if self.kind != ComponentKind::Textarea || self.textarea_resize == TextareaResize::None {
            return false;
        }
        let Some(bounds) = self.last_bounds else {
            return false;
        };
        let local = screen_point - bounds.origin;
        let near_right = local.x >= bounds.size.width - px(24.0);
        let near_bottom = local.y >= bounds.size.height - px(24.0);
        let hit = self.textarea_resize != TextareaResize::None && near_right && near_bottom;
        if hit {
            self.resize_drag_start = Some((screen_point, bounds.size.width, bounds.size.height));
        }
        hit
    }

    fn update_resize<T: 'static>(&mut self, screen_point: Point<Pixels>, cx: &mut Context<T>) {
        let Some((origin, width, height)) = self.resize_drag_start else {
            return;
        };
        self.textarea_dimensions = Some(resized_dimensions(
            self.textarea_resize,
            width,
            height,
            screen_point - origin,
            self.last_line_height,
        ));
        cx.notify();
    }

    fn visual_line_edge(&self, cursor: usize, end: bool) -> usize {
        let fallback = if end {
            line_end(&self.value, cursor)
        } else {
            line_start(&self.value, cursor)
        };
        let display_cursor = self.display_offset_for_content(cursor);
        let Some(position) = position_from_cache(&self.last_positions, display_cursor) else {
            return fallback;
        };
        self.last_positions
            .iter()
            .filter(|(_, candidate)| candidate.y == position.y)
            .map(|(index, _)| self.content_offset_for_display(*index))
            .reduce(|left, right| {
                if end {
                    left.max(right)
                } else {
                    left.min(right)
                }
            })
            .unwrap_or(fallback)
    }

    fn vertical_cursor_target(&self, cursor: usize, down: bool) -> usize {
        let Some(position) = position_from_cache(
            &self.last_positions,
            self.display_offset_for_content(cursor),
        ) else {
            return cursor;
        };
        let Some(min_y) = self.last_positions.iter().map(|(_, p)| p.y).min() else {
            return cursor;
        };
        let Some(max_y) = self.last_positions.iter().map(|(_, p)| p.y).max() else {
            return cursor;
        };
        let target_y = if down {
            (position.y + self.last_line_height).min(max_y)
        } else {
            (position.y - self.last_line_height).max(min_y)
        };
        self.last_positions
            .iter()
            .filter(|(_, candidate)| candidate.y == target_y)
            .min_by(|(_, left), (_, right)| {
                (left.x - position.x)
                    .abs()
                    .partial_cmp(&(right.x - position.x).abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|(index, _)| self.content_offset_for_display(*index))
            .unwrap_or(cursor)
    }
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

fn truncate_utf16(text: &str, max_units: usize) -> String {
    let mut units = 0;
    let mut end = 0;
    for (byte, character) in text.char_indices() {
        let next = units + character.len_utf16();
        if next > max_units {
            break;
        }
        units = next;
        end = byte + character.len_utf8();
    }
    text[..end].to_owned()
}

fn limited_insertion(
    value: &str,
    range: Range<usize>,
    insertion: &str,
    max: Option<usize>,
) -> String {
    let Some(max) = max else {
        return insertion.to_owned();
    };
    let retained_units = value.encode_utf16().count() - value[range.clone()].encode_utf16().count();
    truncate_utf16(insertion, max.saturating_sub(retained_units))
}

fn sanitize_native_text(text: &str, input_type: TextInputType, kind: ComponentKind) -> String {
    let mut text = if kind == ComponentKind::Textarea {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text.chars()
            .filter(|character| !matches!(character, '\n' | '\r'))
            .collect()
    };
    if input_type == TextInputType::Number {
        text.retain(|character| {
            character.is_ascii_digit() || matches!(character, '.' | '-' | '+' | 'e' | 'E')
        });
    }
    text
}

fn resized_dimensions(
    resize: TextareaResize,
    width: Pixels,
    height: Pixels,
    delta: Point<Pixels>,
    line_height: Pixels,
) -> (Pixels, Pixels) {
    let width = if matches!(resize, TextareaResize::Horizontal | TextareaResize::Both) {
        (width + delta.x).max(px(80.0))
    } else {
        width
    };
    let height = if matches!(resize, TextareaResize::Vertical | TextareaResize::Both) {
        (height + delta.y).max(line_height * 2.0)
    } else {
        height
    };
    (width, height)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_ranges_clamp_inside_surrogate_pairs_without_splitting_utf8() {
        let value = "A😀é";
        assert_eq!(utf16_to_byte(value, 0), 0);
        assert_eq!(utf16_to_byte(value, 1), 1);
        assert_eq!(utf16_to_byte(value, 2), 1);
        assert_eq!(utf16_to_byte(value, 3), 5);
        assert_eq!(utf16_to_byte(value, 4), value.len());
        assert_eq!(byte_to_utf16(value, 5), 3);
    }

    #[test]
    fn max_length_uses_utf16_units_without_dropping_existing_suffix() {
        assert_eq!(truncate_utf16("A😀B", 3), "A😀");
        assert_eq!(limited_insertion("abcd", 2..2, "XY", Some(4)), "");
        assert_eq!(limited_insertion("abcd", 1..2, "XY", Some(4)), "X");
        assert_eq!(limited_insertion("a😀", 1..1, "b", Some(3)), "");
    }

    #[test]
    fn text_input_sanitizes_single_line_and_numeric_edits_but_keeps_textarea_newlines() {
        assert_eq!(
            sanitize_native_text("one\r\ntwo", TextInputType::Text, ComponentKind::Input),
            "onetwo"
        );
        assert_eq!(
            sanitize_native_text("1a-2.3e+4", TextInputType::Number, ComponentKind::Input),
            "1-2.3e+4"
        );
        assert_eq!(
            sanitize_native_text("one\r\ntwo", TextInputType::Text, ComponentKind::Textarea),
            "one\ntwo"
        );
    }

    #[test]
    fn editing_boundaries_follow_grapheme_clusters() {
        let value = "a\u{301}😀";
        let emoji_start = "a\u{301}".len();
        assert_eq!(previous_boundary(value, value.len()), emoji_start);
        assert_eq!(previous_boundary(value, emoji_start), 0);
        assert_eq!(next_boundary(value, 0), emoji_start);
        assert_eq!(next_boundary(value, emoji_start), value.len());
    }

    #[test]
    fn textarea_resize_obeys_allowed_axes_and_keeps_minimum_dimensions() {
        assert_eq!(TextareaResize::default(), TextareaResize::None);
        assert_eq!(
            resized_dimensions(
                TextareaResize::Horizontal,
                px(180.0),
                px(80.0),
                point(px(-150.0), px(60.0)),
                px(20.0),
            ),
            (px(80.0), px(80.0))
        );
        assert_eq!(
            resized_dimensions(
                TextareaResize::Vertical,
                px(180.0),
                px(80.0),
                point(px(60.0), px(40.0)),
                px(20.0),
            ),
            (px(180.0), px(120.0))
        );
    }

    #[test]
    fn searchbox_defaults_to_search_semantics_and_clear_action() {
        let theme = crate::ThemeResolver.resolve(crate::ThemeId::FluentDefaultLight);
        let search = TextFieldState::new(ComponentKind::SearchBox, "search", "Search", theme);
        assert_eq!(search.input_type, TextInputType::Search);
        assert!(search.clearable);

        let textarea = TextFieldState::new(ComponentKind::Textarea, "textarea", "Message", theme);
        assert_eq!(textarea.rows, 2);
        assert_eq!(textarea.textarea_resize, TextareaResize::None);
    }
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
    text.grapheme_indices(true)
        .map(|(index, _)| index)
        .take_while(|index| *index < offset)
        .last()
        .unwrap_or(0)
}
fn next_boundary(text: &str, offset: usize) -> usize {
    text.grapheme_indices(true)
        .map(|(index, _)| index)
        .find(|index| *index > offset)
        .unwrap_or(text.len())
}
fn line_start(text: &str, offset: usize) -> usize {
    text[..floor_char_boundary(text, offset)]
        .rfind('\n')
        .map(|index| index + 1)
        .unwrap_or(0)
}
fn line_end(text: &str, offset: usize) -> usize {
    text[floor_char_boundary(text, offset)..]
        .find('\n')
        .map(|index| floor_char_boundary(text, offset) + index)
        .unwrap_or(text.len())
}

trait TextFieldView: EntityInputHandler {
    fn text_field(&mut self) -> &mut TextFieldState;
    fn text_field_ref(&self) -> &TextFieldState;
}
macro_rules! text_field_api {
    ($name:ident, $kind:ident) => {
        pub struct $name(TextFieldState);
        impl $name {
            pub const KIND: ComponentKind = ComponentKind::$kind;
            pub fn new(
                id: impl Into<ElementId>,
                label: impl Into<SharedString>,
                theme: ResolvedTheme,
            ) -> Self {
                Self(TextFieldState::new(ComponentKind::$kind, id, label, theme))
            }
            pub fn value(mut self, value: impl Into<String>) -> Self {
                self.0.set_value(value, true);
                self
            }
            pub fn default_value(mut self, value: impl Into<String>) -> Self {
                self.0.set_value(value, false);
                self
            }
            pub fn placeholder(mut self, value: impl Into<SharedString>) -> Self {
                self.0.placeholder = value.into();
                self
            }
            pub fn prefix(mut self, value: impl Into<SharedString>) -> Self {
                self.0.prefix = Some(value.into());
                self
            }
            pub fn suffix(mut self, value: impl Into<SharedString>) -> Self {
                self.0.suffix = Some(value.into());
                self
            }
            pub fn input_type(mut self, value: TextInputType) -> Self {
                self.0.input_type = value;
                self
            }
            pub fn appearance(mut self, value: TextInputAppearance) -> Self {
                self.0.appearance = value;
                self
            }
            pub fn borderless(mut self, value: bool) -> Self {
                self.0.borderless = value;
                self
            }
            pub fn size(mut self, value: TextInputSize) -> Self {
                self.0.size = value;
                self.0.size_explicit = true;
                self
            }
            pub fn disabled(mut self, value: bool) -> Self {
                self.0.disabled = value;
                self
            }
            pub fn read_only(mut self, value: bool) -> Self {
                self.0.read_only = value;
                self
            }
            pub fn required(mut self, value: bool) -> Self {
                self.0.required = value;
                self.0.required_explicit = true;
                self
            }
            pub fn invalid(mut self, value: bool) -> Self {
                self.0.invalid = value;
                self.0.invalid_explicit = true;
                self
            }
            pub fn max_length(mut self, value: usize) -> Self {
                self.0.max_length = Some(value);
                self
            }
            pub fn on_change(mut self, listener: impl FnMut(&str, &mut App) + 'static) -> Self {
                self.0.on_change = Some(Box::new(listener));
                self
            }
            pub fn on_submit(
                mut self,
                listener: impl FnMut(&str, &mut Window, &mut App) + 'static,
            ) -> Self {
                self.0.on_submit = Some(Box::new(listener));
                self
            }
            pub fn on_focus(
                mut self,
                listener: impl FnMut(&mut Window, &mut App) + 'static,
            ) -> Self {
                self.0.on_focus = Some(Box::new(listener));
                self
            }
            pub fn on_blur(
                mut self,
                listener: impl FnMut(&mut Window, &mut App) + 'static,
            ) -> Self {
                self.0.on_blur = Some(Box::new(listener));
                self
            }
            pub fn on_key_down(
                mut self,
                listener: impl FnMut(&KeyDownEvent, &mut Window, &mut App) -> bool + 'static,
            ) -> Self {
                self.0.on_key_down = Some(Box::new(listener));
                self
            }
            pub fn on_click(
                mut self,
                listener: impl FnMut(&ClickEvent, &mut Window, &mut App) + 'static,
            ) -> Self {
                self.0.on_click = Some(Box::new(listener));
                self
            }
            pub fn set_value(&mut self, value: impl Into<String>) {
                self.0.set_value(value, true);
            }
            pub fn set_invalid(&mut self, invalid: bool) {
                self.0.invalid = invalid;
            }
            pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
                if let Some(handle) = &self.0.focus_handle {
                    window.focus(handle, cx);
                }
            }
        }
        impl TextFieldView for $name {
            fn text_field(&mut self) -> &mut TextFieldState {
                &mut self.0
            }
            fn text_field_ref(&self) -> &TextFieldState {
                &self.0
            }
        }
        impl EntityInputHandler for $name {
            fn text_for_range(
                &mut self,
                range_utf16: Range<usize>,
                adjusted_range: &mut Option<Range<usize>>,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> Option<String> {
                let range = self.0.range_from_utf16(&range_utf16);
                adjusted_range.replace(self.0.range_to_utf16(&range));
                Some(self.0.value[range].to_owned())
            }
            fn selected_text_range(
                &mut self,
                _ignore_disabled_input: bool,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> Option<UTF16Selection> {
                let range = self.0.selected_range();
                Some(UTF16Selection {
                    range: self.0.range_to_utf16(&range),
                    reversed: !range.is_empty() && self.0.cursor == range.start,
                })
            }
            fn marked_text_range(
                &self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> Option<Range<usize>> {
                self.0
                    .marked_range
                    .as_ref()
                    .map(|range| self.0.range_to_utf16(range))
            }
            fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
                self.0.marked_range = None;
                if let Some(focus_handle) = &self.0.focus_handle {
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
                self.0
                    .apply_native_edit(range_utf16, text, false, None, window, cx);
            }
            fn replace_and_mark_text_in_range(
                &mut self,
                range_utf16: Option<Range<usize>>,
                text: &str,
                selected_range_utf16: Option<Range<usize>>,
                window: &mut Window,
                cx: &mut Context<Self>,
            ) {
                self.0
                    .apply_native_edit(range_utf16, text, true, selected_range_utf16, window, cx);
            }
            fn bounds_for_range(
                &mut self,
                range_utf16: Range<usize>,
                element_bounds: Bounds<Pixels>,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> Option<Bounds<Pixels>> {
                let range = self.0.range_from_utf16(&range_utf16);
                let display_range = self.0.display_offset_for_content(range.start)
                    ..self.0.display_offset_for_content(range.end);
                self.0.last_display_text.as_deref()?;
                text_range_bounds_from_positions(
                    &self.0.last_positions,
                    display_range,
                    element_bounds,
                    self.0.last_line_height,
                )
            }
            fn selection_bounds_for_range(
                &mut self,
                range_utf16: Range<usize>,
                element_bounds: Bounds<Pixels>,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> Vec<Bounds<Pixels>> {
                let range = self.0.range_from_utf16(&range_utf16);
                let display_range = self.0.display_offset_for_content(range.start)
                    ..self.0.display_offset_for_content(range.end);
                text_range_rects_from_positions(
                    self.0.last_display_text.as_deref().unwrap_or_default(),
                    &self.0.last_positions,
                    display_range,
                    element_bounds,
                    self.0.last_line_height,
                )
            }
            fn character_index_for_point(
                &mut self,
                point: Point<Pixels>,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> Option<usize> {
                self.0
                    .byte_offset_for_point(point)
                    .map(|byte| byte_to_utf16(&self.0.value, byte))
            }
            fn set_selected_text_range(
                &mut self,
                range_utf16: Range<usize>,
                window: &mut Window,
                cx: &mut Context<Self>,
            ) {
                let range = self.0.range_from_utf16(&range_utf16);
                self.0.cursor = range.end;
                self.0.selection = (range.start < range.end).then_some(range.clone());
                self.0.selection_anchor = (range.start < range.end).then_some(range.start);
                if let Some(focus_handle) = &self.0.focus_handle {
                    window.notify_text_selection_changed(focus_handle);
                }
                cx.notify();
            }
            fn text_length_utf16(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> Option<usize> {
                Some(self.0.value.encode_utf16().count())
            }
            fn accepts_text_input(&self, _window: &mut Window, _cx: &mut Context<Self>) -> bool {
                !self.0.disabled && !self.0.read_only
            }
            fn text_input_configuration(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> TextInputConfiguration {
                let no_assistance = matches!(
                    self.0.input_type,
                    TextInputType::Password
                        | TextInputType::Number
                        | TextInputType::Email
                        | TextInputType::Telephone
                        | TextInputType::Url
                );
                TextInputConfiguration {
                    autocorrect: !no_assistance,
                    autocapitalize: if no_assistance
                        || matches!(self.0.input_type, TextInputType::Email | TextInputType::Url)
                    {
                        Autocapitalize::None
                    } else {
                        Autocapitalize::Sentences
                    },
                    suggestions: !no_assistance,
                    input_action: match self.0.kind {
                        ComponentKind::Textarea => TextInputAction::Enter,
                        ComponentKind::SearchBox => TextInputAction::Search,
                        _ => TextInputAction::Done,
                    },
                }
            }
        }
        impl Render for $name {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                render_text_field(self, window, cx)
            }
        }
    };
}
text_field_api!(Input, Input);
text_field_api!(SearchBox, SearchBox);
text_field_api!(Textarea, Textarea);

macro_rules! field_control_for_text_field {
    ($name:ident) => {
        impl FieldControl for $name {
            fn apply_field_context(mut self, field: FieldControlContext) -> Self {
                self.0.apply_field_context(field);
                self
            }
        }
    };
}
field_control_for_text_field!(Input);
field_control_for_text_field!(SearchBox);
field_control_for_text_field!(Textarea);

impl Textarea {
    pub fn rows(mut self, value: usize) -> Self {
        self.0.rows = value.max(1);
        self
    }

    pub fn resize(mut self, value: TextareaResize) -> Self {
        self.0.textarea_resize = value;
        self
    }
}

impl SearchBox {
    pub fn clearable(mut self, value: bool) -> Self {
        self.0.clearable = value;
        self
    }
}

struct TextElement<T> {
    input: Entity<T>,
}

struct TextElementPrepaint {
    text: String,
    lines: Vec<WrappedLine>,
    line_height: Pixels,
    scroll_offset: Point<Pixels>,
    selection: Vec<PaintQuad>,
    cursor: Option<PaintQuad>,
}

impl<T: TextFieldView + EntityInputHandler> Element for TextElement<T> {
    type RequestLayoutState = ();
    type PrepaintState = TextElementPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let state = self.input.read(cx).text_field_ref();
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        let height = state
            .textarea_dimensions
            .map(|(_, height)| height)
            .unwrap_or_else(|| {
                window.line_height()
                    * if state.kind == ComponentKind::Textarea {
                        state.rows as f32
                    } else {
                        1.0
                    }
            });
        style.size.height = height.into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let state = self.input.read(cx).text_field_ref();
        let placeholder = state.value.is_empty();
        let multiline = state.kind == ComponentKind::Textarea;
        let text = if placeholder {
            state.placeholder.to_string()
        } else if state.input_type == TextInputType::Password {
            "•".repeat(state.value.chars().count())
        } else {
            state.value.clone()
        };
        let style = window.text_style();
        let line_height = window.line_height();
        let color = if placeholder {
            state.theme.colors.foreground2.to_gpui()
        } else if state.disabled {
            state.theme.colors.foreground_disabled.to_gpui()
        } else {
            state.theme.colors.foreground1.to_gpui()
        }
        .into();
        let base_run = TextRun {
            len: text.len(),
            font: style.font(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = if !placeholder
            && state.input_type != TextInputType::Password
            && let Some(marked) = state.marked_range.as_ref()
        {
            let start = marked.start.min(text.len());
            let end = marked.end.min(text.len());
            vec![
                TextRun {
                    len: start,
                    ..base_run.clone()
                },
                TextRun {
                    len: end.saturating_sub(start),
                    underline: Some(UnderlineStyle {
                        color: Some(color),
                        thickness: px(1.0),
                        wavy: false,
                    }),
                    ..base_run.clone()
                },
                TextRun {
                    len: text.len().saturating_sub(end),
                    ..base_run
                },
            ]
        } else {
            vec![base_run]
        };
        let lines = window
            .text_system()
            .shape_text(
                text.clone().into(),
                style.font_size.to_pixels(window.rem_size()),
                &runs,
                multiline.then_some(bounds.size.width),
                None,
            )
            .map(|lines| lines.into_vec())
            .unwrap_or_default();

        let mut scroll_offset = state.text_scroll_offset;
        if !placeholder
            && let Some(cursor) = text_position(
                &text,
                &lines,
                state.display_offset_for_content(state.cursor),
                line_height,
            )
        {
            if multiline {
                if cursor.y + scroll_offset.y < px(0.0) {
                    scroll_offset.y = -cursor.y;
                } else if cursor.y + line_height + scroll_offset.y > bounds.size.height {
                    scroll_offset.y = bounds.size.height - cursor.y - line_height;
                }
            } else if cursor.x + scroll_offset.x < px(0.0) {
                scroll_offset.x = -cursor.x;
            } else if cursor.x + scroll_offset.x > bounds.size.width - px(2.0) {
                scroll_offset.x = bounds.size.width - cursor.x - px(2.0);
            }
        }
        let text_bounds = Bounds::new(
            point(
                bounds.left() + scroll_offset.x,
                bounds.top() + scroll_offset.y,
            ),
            bounds.size,
        );

        let (selection, cursor) = if placeholder {
            (Vec::new(), None)
        } else {
            let selection = state.selected_range();
            let display_selection = state.display_offset_for_content(selection.start)
                ..state.display_offset_for_content(selection.end);
            let selection_quads =
                text_range_rects(&text, &lines, display_selection, text_bounds, line_height)
                    .into_iter()
                    .map(|rect| {
                        fill(
                            rect,
                            state.theme.colors.brand_background.with_alpha(48).to_gpui(),
                        )
                    })
                    .collect();
            let cursor = if selection.is_empty() && !state.disabled {
                let offset = state.display_offset_for_content(state.cursor);
                text_range_bounds(&text, &lines, offset..offset, text_bounds, line_height).map(
                    |rect| {
                        fill(
                            Bounds::new(rect.origin, size(px(1.5), line_height)),
                            state.theme.colors.brand_foreground.to_gpui(),
                        )
                    },
                )
            } else {
                None
            };
            (selection_quads, cursor)
        };

        TextElementPrepaint {
            text,
            lines,
            line_height,
            scroll_offset,
            selection,
            cursor,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).text_field_ref().focus_handle.clone();
        if let Some(focus_handle) = &focus_handle {
            window.handle_input(
                focus_handle,
                ElementInputHandler::new(bounds, self.input.clone()),
                cx,
            );
        }
        for selection in prepaint.selection.drain(..) {
            window.paint_quad(selection);
        }
        let mut paragraph_y = px(0.0);
        for line in &prepaint.lines {
            let origin = point(
                bounds.left() + prepaint.scroll_offset.x,
                bounds.top() + paragraph_y + prepaint.scroll_offset.y,
            );
            let _ = line.paint(
                origin,
                prepaint.line_height,
                gpui::TextAlign::Left,
                Some(bounds),
                window,
                cx,
            );
            paragraph_y += line.size(prepaint.line_height).height;
        }
        if focus_handle
            .as_ref()
            .is_some_and(|handle| handle.is_focused(window))
            && let Some(cursor) = prepaint.cursor.take()
        {
            window.paint_quad(cursor);
        }
        self.input.update(cx, |view, _cx| {
            let state = view.text_field();
            state.last_display_text = Some(prepaint.text.clone());
            state.last_positions =
                character_positions(&prepaint.text, &prepaint.lines, prepaint.line_height)
                    .into_iter()
                    .map(|(offset, position)| {
                        (
                            offset,
                            point(
                                position.x + prepaint.scroll_offset.x,
                                position.y + prepaint.scroll_offset.y,
                            ),
                        )
                    })
                    .collect();
            state.last_bounds = Some(bounds);
            state.last_line_height = prepaint.line_height;
            state.text_scroll_offset = prepaint.scroll_offset;
        });
    }
}

fn text_range_bounds(
    text: &str,
    lines: &[WrappedLine],
    range: Range<usize>,
    bounds: Bounds<Pixels>,
    line_height: Pixels,
) -> Option<Bounds<Pixels>> {
    let point = text_position(text, lines, range.start, line_height)?;
    let end = text_position(text, lines, range.end, line_height).unwrap_or(point);
    Some(Bounds::new(
        gpui::point(bounds.left() + point.x, bounds.top() + point.y),
        size((end.x - point.x).abs().max(px(1.0)), line_height),
    ))
}

fn character_positions(
    text: &str,
    lines: &[WrappedLine],
    line_height: Pixels,
) -> Vec<(usize, Point<Pixels>)> {
    let mut positions = text
        .grapheme_indices(true)
        .filter_map(|(offset, _)| {
            text_position(text, lines, offset, line_height).map(|point| (offset, point))
        })
        .collect::<Vec<_>>();
    if !positions.iter().any(|(offset, _)| *offset == text.len())
        && let Some(point) = text_position(text, lines, text.len(), line_height)
    {
        positions.push((text.len(), point));
    }
    if positions.is_empty()
        && let Some(point) = text_position(text, lines, 0, line_height)
    {
        positions.push((0, point));
    }
    positions
}

fn position_from_cache(
    positions: &[(usize, Point<Pixels>)],
    offset: usize,
) -> Option<Point<Pixels>> {
    positions
        .iter()
        .find(|(index, _)| *index == offset)
        .or_else(|| positions.iter().rev().find(|(index, _)| *index <= offset))
        .or_else(|| positions.first())
        .map(|(_, point)| *point)
}

fn text_range_bounds_from_positions(
    positions: &[(usize, Point<Pixels>)],
    range: Range<usize>,
    bounds: Bounds<Pixels>,
    line_height: Pixels,
) -> Option<Bounds<Pixels>> {
    let start = position_from_cache(positions, range.start)?;
    let end = position_from_cache(positions, range.end).unwrap_or(start);
    let y = if start.y == end.y { start.y } else { end.y };
    let x = if start.y == end.y { start.x } else { end.x };
    Some(Bounds::new(
        gpui::point(bounds.left() + x, bounds.top() + y),
        size(px(1.0), line_height),
    ))
}

fn text_range_rects_from_positions(
    text: &str,
    positions: &[(usize, Point<Pixels>)],
    range: Range<usize>,
    bounds: Bounds<Pixels>,
    line_height: Pixels,
) -> Vec<Bounds<Pixels>> {
    if range.is_empty() {
        return Vec::new();
    }
    let start = floor_char_boundary(text, range.start.min(text.len()));
    let end = floor_char_boundary(text, range.end.min(text.len()));
    let mut rects = Vec::<Bounds<Pixels>>::new();
    for (byte, character) in text.char_indices() {
        let next = byte + character.len_utf8();
        if next <= start || byte >= end || character == '\n' {
            continue;
        }
        let (Some(from), Some(to)) = (
            position_from_cache(positions, byte.max(start)),
            position_from_cache(positions, next.min(end)),
        ) else {
            continue;
        };
        let mut segments = vec![(from.y, from.x, to.x)];
        if to.y > from.y {
            segments[0].2 = bounds.size.width;
            segments.push((to.y, px(0.0), to.x));
        }
        for (y, x1, x2) in segments {
            let left = x1.min(x2);
            let width = (x2 - x1).abs().max(px(1.0));
            if let Some(last) = rects.last_mut()
                && (last.top() - (bounds.top() + y)).abs() < px(0.5)
                && last.right() >= bounds.left() + left
            {
                last.size.width = (bounds.left() + left + width - last.left()).max(last.size.width);
            } else {
                rects.push(Bounds::new(
                    gpui::point(bounds.left() + left, bounds.top() + y),
                    size(width, line_height),
                ));
            }
        }
    }
    rects
}

fn text_range_rects(
    text: &str,
    lines: &[WrappedLine],
    range: Range<usize>,
    bounds: Bounds<Pixels>,
    line_height: Pixels,
) -> Vec<Bounds<Pixels>> {
    if range.is_empty() {
        return Vec::new();
    }
    let start = floor_char_boundary(text, range.start.min(text.len()));
    let end = floor_char_boundary(text, range.end.min(text.len()));
    let mut rects = Vec::<Bounds<Pixels>>::new();
    for (byte, character) in text.char_indices() {
        let next = byte + character.len_utf8();
        if next <= start || byte >= end || character == '\n' {
            continue;
        }
        let Some(from) = text_position(text, lines, byte.max(start), line_height) else {
            continue;
        };
        let Some(to) = text_position(text, lines, next.min(end), line_height) else {
            continue;
        };
        let mut segments = vec![(from.y, from.x, to.x)];
        if to.y > from.y {
            segments[0].2 = lines
                .iter()
                .map(|line| line.width())
                .max()
                .unwrap_or(bounds.size.width);
            segments.push((to.y, px(0.0), to.x));
        }
        for (y, x1, x2) in segments {
            let left = x1.min(x2);
            let width = (x2 - x1).abs().max(px(1.0));
            if let Some(last) = rects.last_mut()
                && (last.top() - (bounds.top() + y)).abs() < px(0.5)
                && last.right() >= bounds.left() + left
            {
                last.size.width = (bounds.left() + left + width - last.left()).max(last.size.width);
            } else {
                rects.push(Bounds::new(
                    gpui::point(bounds.left() + left, bounds.top() + y),
                    size(width, line_height),
                ));
            }
        }
    }
    rects
}

fn text_position(
    text: &str,
    lines: &[WrappedLine],
    byte_offset: usize,
    line_height: Pixels,
) -> Option<Point<Pixels>> {
    let offset = floor_char_boundary(text, byte_offset.min(text.len()));
    let mut paragraph_start = 0;
    let mut paragraph_y = px(0.0);
    for (index, line) in lines.iter().enumerate() {
        let paragraph_end = paragraph_start + line.text.len();
        if offset <= paragraph_end || index + 1 == lines.len() {
            let local = offset.saturating_sub(paragraph_start).min(line.text.len());
            let position = line.position_for_index(local, line_height)?;
            return Some(gpui::point(position.x, paragraph_y + position.y));
        }
        paragraph_start = paragraph_end + 1;
        paragraph_y += line.size(line_height).height;
    }
    Some(gpui::point(px(0.0), paragraph_y))
}

fn render_text_field<T: TextFieldView + 'static>(
    view: &mut T,
    window: &mut Window,
    cx: &mut Context<T>,
) -> impl IntoElement {
    if view.text_field().focus_handle.is_none() {
        let focus_handle = cx.focus_handle();
        let focus_subscription = cx.on_focus(&focus_handle, window, |this, window, cx| {
            let state = this.text_field();
            if let Some(listener) = &mut state.on_focus {
                listener(window, cx);
            }
        });
        let blur_subscription = cx.on_blur(&focus_handle, window, |this, window, cx| {
            let state = this.text_field();
            if let Some(listener) = &mut state.on_blur {
                listener(window, cx);
            }
        });
        let state = view.text_field();
        state.focus_handle = Some(focus_handle);
        state.focus_subscription = Some(focus_subscription);
        state.blur_subscription = Some(blur_subscription);
    }
    let state = view.text_field();
    let focus_handle = state
        .focus_handle
        .as_ref()
        .expect("focus initialized")
        .clone();
    let colors = state.theme.colors;
    let multiline = state.kind == ComponentKind::Textarea;
    let search = state.kind == ComponentKind::SearchBox;
    let disabled = state.disabled;
    let invalid = state.invalid;
    let focused = !disabled && focus_handle.is_focused(window);
    let textarea_dimensions = state.textarea_dimensions;
    let textarea_resize = state.textarea_resize;
    let text_size = match state.size {
        TextInputSize::Small | TextInputSize::Medium => 14.0,
        TextInputSize::Large => 16.0,
    };
    let h = textarea_dimensions.map_or_else(
        || match (multiline, state.size) {
            (true, _) => px(state.rows as f32 * 24.0 + 16.0),
            (_, TextInputSize::Small) => px(32.0),
            (_, TextInputSize::Medium) => px(40.0),
            (_, TextInputSize::Large) => px(48.0),
        },
        |(_, height)| height + px(16.0),
    );
    let border = if invalid {
        colors.danger_foreground
    } else if focused {
        colors.focus_stroke
    } else if state.appearance == TextInputAppearance::Outline && !state.borderless {
        colors.stroke1
    } else {
        colors.stroke2
    };
    let bg = match state.appearance {
        TextInputAppearance::FilledDarker => colors.background3,
        TextInputAppearance::FilledLighter => colors.background2,
        TextInputAppearance::Outline | TextInputAppearance::Underline if disabled => {
            colors.background2
        }
        TextInputAppearance::Outline | TextInputAppearance::Underline => colors.background1,
    };
    let accessible_value: SharedString = if state.input_type == TextInputType::Password {
        "•".repeat(state.value.chars().count()).into()
    } else {
        state.value.clone().into()
    };
    let mut root = div()
        .id(state.id.clone())
        .role(if multiline {
            gpui::Role::MultilineTextInput
        } else if search {
            gpui::Role::SearchInput
        } else {
            gpui::Role::TextInput
        })
        .aria_label(state.label.clone())
        .aria_value(accessible_value)
        .aria_placeholder(state.placeholder.clone())
        .when(!disabled, |el| el.focusable())
        .tab_stop(!disabled)
        .track_focus(&focus_handle)
        .flex()
        .items_start()
        .relative()
        .gap(px(Spacing::SMALL))
        .when(!(multiline && textarea_dimensions.is_some()), |el| {
            el.w_full()
        })
        .when(multiline && textarea_dimensions.is_some(), |el| {
            el.w(textarea_dimensions.unwrap().0 + px(16.0))
        })
        .min_h(h)
        .px(px(Spacing::SMALL))
        .py(px(if multiline {
            Spacing::SMALL
        } else {
            Spacing::XS
        }))
        .rounded_md()
        .border_color(border.to_gpui())
        .bg(bg.to_gpui())
        .text_color(
            if disabled {
                colors.foreground_disabled
            } else {
                colors.foreground1
            }
            .to_gpui(),
        )
        .when(state.appearance == TextInputAppearance::Underline, |el| {
            el.rounded_none().border_0().border_b_1()
        })
        .when(
            state.appearance != TextInputAppearance::Underline && state.borderless,
            |el| el.border_0(),
        )
        .when(
            state.appearance != TextInputAppearance::Underline && !state.borderless,
            |el| el.border_1(),
        )
        .when(focused && !state.borderless, |el| {
            if state.appearance == TextInputAppearance::Underline {
                el.border_b_2()
            } else {
                el.border_2()
            }
        })
        .when(multiline, |el| el.items_start())
        .when(!disabled, |el| {
            el.on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.text_field().key_down(event, window, cx) {
                    cx.stop_propagation();
                }
                let state = this.text_field();
                if let Some(listener) = &mut state.on_key_down
                    && listener(event, window, cx)
                {
                    cx.stop_propagation();
                }
            }))
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, event: &MouseDownEvent, window, cx| {
                let state = this.text_field();
                if !state.disabled {
                    if !state.begin_resize(event.position) {
                        state.is_selecting = true;
                        state.set_cursor_from_point(
                            event.position,
                            event.modifiers.shift,
                            window,
                            cx,
                        );
                        window.request_virtual_keyboard();
                    }
                }
            }),
        )
        .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
            let state = this.text_field();
            if state.resize_drag_start.is_some() {
                state.update_resize(event.position, cx);
            } else if state.is_selecting {
                state.set_cursor_from_point(event.position, true, window, cx);
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _: &MouseUpEvent, _, _| {
                let state = this.text_field();
                state.is_selecting = false;
                state.resize_drag_start = None;
            }),
        );
    if let Some(accessibility_id) = state.accessibility_id.clone() {
        root = root.accessibility_id(accessibility_id);
    }
    if state.on_click.is_some() {
        root = root.on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
            if let Some(listener) = &mut this.text_field().on_click {
                listener(event, window, cx);
            }
        }));
    }
    if search {
        root = root.child(div().text_color(colors.foreground2.to_gpui()).child("⌕"));
    }
    if let Some(prefix) = state.prefix.clone() {
        root = root.child(div().text_color(colors.foreground2.to_gpui()).child(prefix));
    }
    let mut text = div()
        .flex_1()
        .min_w(px(40.0))
        .text_size(px(text_size))
        .overflow_hidden()
        .child(TextElement {
            input: cx.entity().clone(),
        });
    if multiline {
        text = text.flex().items_start();
    }
    root = root.child(text);
    if let Some(suffix) = state.suffix.clone() {
        root = root.child(div().text_color(colors.foreground2.to_gpui()).child(suffix));
    }
    if multiline && textarea_resize != TextareaResize::None {
        let cursor = match textarea_resize {
            TextareaResize::None => CursorStyle::Arrow,
            TextareaResize::Horizontal => CursorStyle::ResizeLeftRight,
            TextareaResize::Vertical => CursorStyle::ResizeDown,
            TextareaResize::Both => CursorStyle::ResizeUpRightDownLeft,
        };
        root = root.child(
            div()
                .absolute()
                .right_0()
                .bottom_0()
                .w(px(16.0))
                .h(px(16.0))
                .cursor(cursor)
                .text_color(colors.foreground3.to_gpui())
                .child("⋱"),
        );
    }
    if search && state.clearable && !state.value.is_empty() {
        root = root.child(
            div()
                .id("search-clear")
                .role(gpui::Role::Button)
                .aria_label("Clear search")
                .focusable()
                .tab_stop(false)
                .cursor(CursorStyle::PointingHand)
                .px(px(Spacing::XS))
                .child("×")
                .on_click(cx.listener(|this, _, window, cx| {
                    if !this.text_field().disabled && !this.text_field().read_only {
                        this.text_field().clear(window, cx);
                    }
                })),
        );
    }
    let mut descriptions = Vec::new();
    if state.required {
        descriptions.push("Required".to_owned());
    }
    if let Some(description) = &state.field_description {
        descriptions.push(description.to_string());
    }
    if !descriptions.is_empty() {
        root = root.aria_description(descriptions.join(". "));
    }
    root
}
