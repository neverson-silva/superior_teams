//! Single-line text field backed by GPUI's platform input handler. This keeps
//! cursor movement, selection, clipboard operations, and IME composition in the
//! native input path instead of treating key presses as appended characters.

use std::{ops::Range, rc::Rc, time::Duration};

use crate::ui::assets::fluent_icon;
use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, FocusHandle, Focusable, GlobalElementId, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, Render, ShapedLine,
    SharedString, Style, TextRun, UTF16Selection, UnderlineStyle, Window, div, fill, point,
    prelude::*, px, relative, rgb, rgba, size,
};

type ChangeHandler = Rc<dyn Fn(String, &mut App)>;
type SubmitHandler = Rc<dyn Fn(&mut App)>;
type CancelHandler = Rc<dyn Fn(&mut App)>;

pub struct TeamTextField {
    id: SharedString,
    pub theme: crate::ui::theme::Theme,
    pub locale: crate::ui::i18n::Locale,
    pub placeholder_key: &'static str,
    pub placeholder: &'static str,
    placeholder_override: Option<String>,
    pub text: String,
    pub max_chars: Option<usize>,
    digit_mask: Option<String>,
    pub height: f32,
    pub background: gpui::Rgba,
    pub border: u32,
    focus_border: Option<u32>,
    pub enabled: bool,
    font_size: f32,
    line_height: Option<f32>,
    horizontal_padding: (f32, f32),
    corner_radius: f32,
    chrome: bool,
    prefix_icon: Option<(&'static str, &'static str, f32)>,
    focus_handle: FocusHandle,
    focus_watchers_registered: bool,
    caret_blinking: bool,
    caret_visible: bool,
    caret_blink_generation: u64,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    last_layout: Option<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    scroll_x: Pixels,
    is_selecting: bool,
    on_change: ChangeHandler,
    on_submit: Option<SubmitHandler>,
    on_cancel: Option<CancelHandler>,
}

impl TeamTextField {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        cx: &mut Context<Self>,
        theme: crate::ui::theme::Theme,
        locale: crate::ui::i18n::Locale,
        placeholder_key: &'static str,
        placeholder: &'static str,
        text: impl Into<String>,
        max_chars: Option<usize>,
        height: f32,
        background: gpui::Rgba,
        border: u32,
        enabled: bool,
        on_change: impl Fn(String, &mut App) + 'static,
    ) -> Self {
        let text = text.into();
        let cursor = text.len();
        Self {
            id: "team-text-field".into(),
            theme,
            locale,
            placeholder_key,
            placeholder,
            placeholder_override: None,
            text,
            max_chars,
            digit_mask: None,
            height,
            background,
            border,
            focus_border: None,
            enabled,
            font_size: 9.,
            line_height: None,
            horizontal_padding: (8., 8.),
            corner_radius: 4.,
            chrome: true,
            prefix_icon: None,
            focus_handle: cx.focus_handle(),
            focus_watchers_registered: false,
            caret_blinking: false,
            caret_visible: true,
            caret_blink_generation: 0,
            selected_range: cursor..cursor,
            selection_reversed: false,
            marked_range: None,
            last_layout: None,
            last_bounds: None,
            scroll_x: px(0.),
            is_selecting: false,
            on_change: Rc::new(on_change),
            on_submit: None,
            on_cancel: None,
        }
    }

    pub fn with_submit_handler(mut self, handler: impl Fn(&mut App) + 'static) -> Self {
        self.on_submit = Some(Rc::new(handler));
        self
    }

    pub fn with_cancel_handler(mut self, handler: impl Fn(&mut App) + 'static) -> Self {
        self.on_cancel = Some(Rc::new(handler));
        self
    }

    fn start_caret_blink(&mut self, cx: &mut Context<Self>) {
        if self.caret_blinking {
            return;
        }
        self.caret_blinking = true;
        self.caret_visible = true;
        self.caret_blink_generation = self.caret_blink_generation.wrapping_add(1);
        let generation = self.caret_blink_generation;
        let task = cx.spawn(
            async move |field: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| loop {
                cx.background_executor()
                    .timer(Duration::from_millis(530))
                    .await;
                let keep_blinking = field
                    .update(cx, |field, cx| {
                        if !field.caret_blinking || field.caret_blink_generation != generation {
                            return false;
                        }
                        field.caret_visible = !field.caret_visible;
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep_blinking {
                    break;
                }
            },
        );
        task.detach();
    }

    fn stop_caret_blink(&mut self) {
        self.caret_blinking = false;
        self.caret_visible = true;
        self.caret_blink_generation = self.caret_blink_generation.wrapping_add(1);
    }

    pub fn with_id(mut self, id: impl Into<SharedString>) -> Self {
        self.id = id.into();
        self
    }

    pub fn with_tab_stop(mut self, enabled: bool) -> Self {
        self.focus_handle = self.focus_handle.tab_stop(enabled);
        self
    }

    /// Restrict this field to digit slots and insert the mask's literal
    /// separators as the user fills them (for example `9999-99-99` or
    /// `99:99`). Cursor movement, selection, paste and IME replacements are
    /// mapped through the digit positions instead of appending at the end.
    pub fn with_digit_mask(mut self, mask: impl Into<String>) -> Self {
        let mask = mask.into();
        if mask
            .chars()
            .all(|character| character == '9' || !character.is_ascii_digit())
            && mask.contains('9')
        {
            self.text = format_digit_mask(
                &mask,
                &self
                    .text
                    .chars()
                    .filter(char::is_ascii_digit)
                    .collect::<Vec<_>>(),
            );
            let cursor = self.text.len();
            self.selected_range = cursor..cursor;
            self.digit_mask = Some(mask);
        }
        self
    }

    pub fn with_font_size(mut self, font_size: f32) -> Self {
        self.font_size = font_size;
        self
    }

    pub fn with_corner_radius(mut self, corner_radius: f32) -> Self {
        self.corner_radius = corner_radius;
        self
    }

    pub fn with_focus_border(mut self, color: u32) -> Self {
        self.focus_border = Some(color);
        self
    }

    pub fn set_layout_metrics(
        &mut self,
        height: f32,
        font_size: f32,
        horizontal_insets: (f32, f32),
        corner_radius: f32,
        cx: &mut Context<Self>,
    ) {
        let changed = (self.height - height).abs() > f32::EPSILON
            || (self.font_size - font_size).abs() > f32::EPSILON
            || self.horizontal_padding != horizontal_insets
            || (self.corner_radius - corner_radius).abs() > f32::EPSILON;
        if changed {
            self.height = height;
            self.font_size = font_size;
            self.horizontal_padding = horizontal_insets;
            self.corner_radius = corner_radius;
            cx.notify();
        }
    }

    pub fn with_line_height(mut self, line_height: f32) -> Self {
        self.line_height = Some(line_height);
        self
    }

    pub fn with_horizontal_padding(mut self, padding: f32) -> Self {
        self.horizontal_padding = (padding, padding);
        self
    }

    pub fn with_horizontal_insets(mut self, left: f32, right: f32) -> Self {
        self.horizontal_padding = (left, right);
        self
    }

    pub fn without_chrome(mut self) -> Self {
        self.chrome = false;
        self.horizontal_padding = (0., 0.);
        self.corner_radius = 0.;
        self
    }

    pub fn with_style(mut self, font_size: f32, chrome: bool) -> Self {
        self.font_size = font_size;
        if !chrome {
            self.chrome = false;
            self.horizontal_padding = (0., 0.);
            self.corner_radius = 0.;
        }
        self
    }

    pub fn with_prefix_icon(mut self, icon: &'static str, tone: &'static str, size: f32) -> Self {
        self.prefix_icon = Some((icon, tone, size));
        self
    }

    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        let text = text.into();
        let text = self.digit_mask.as_deref().map_or(text.clone(), |mask| {
            let digits = text
                .chars()
                .filter(char::is_ascii_digit)
                .collect::<Vec<_>>();
            format_digit_mask(mask, &digits)
        });
        if self.text == text {
            return;
        }
        self.text = text;
        let end = self.text.len();
        self.selected_range = end..end;
        self.selection_reversed = false;
        self.marked_range = None;
        cx.notify();
    }

    pub fn configure(
        &mut self,
        enabled: bool,
        max_chars: Option<usize>,
        placeholder: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.enabled == enabled
            && self.max_chars == max_chars
            && self.placeholder_override == placeholder
        {
            return;
        }
        self.enabled = enabled;
        self.max_chars = max_chars;
        self.placeholder_override = placeholder;
        cx.notify();
    }

    pub fn set_theme_locale(
        &mut self,
        theme: crate::ui::theme::Theme,
        locale: crate::ui::i18n::Locale,
        cx: &mut Context<Self>,
    ) {
        if self.theme == theme && self.locale == locale {
            return;
        }
        self.theme = theme;
        self.locale = locale;
        cx.notify();
    }

    pub fn set_colors(&mut self, background: gpui::Rgba, border: u32, cx: &mut Context<Self>) {
        if self.background == background && self.border == border {
            return;
        }
        self.background = background;
        self.border = border;
        cx.notify();
    }

    pub fn set_focus_border(&mut self, color: Option<u32>, cx: &mut Context<Self>) {
        if self.focus_border == color {
            return;
        }
        self.focus_border = color;
        cx.notify();
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus_handle.clone()
    }

    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus_handle.is_focused(window)
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        let offset = clamp_char_boundary(&self.text, offset);
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        let offset = clamp_char_boundary(&self.text, offset);
        if self.selection_reversed {
            self.selected_range.start = offset;
        } else {
            self.selected_range.end = offset;
        }
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        cx.notify();
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.text[..offset]
            .char_indices()
            .last()
            .map_or(0, |(index, _)| index)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.text[offset..]
            .chars()
            .next()
            .map_or(self.text.len(), |character| offset + character.len_utf8())
    }

    fn previous_word_boundary(&self, offset: usize) -> usize {
        let mut chars = self.text[..offset].char_indices().rev();
        let mut boundary = offset;
        while let Some((index, character)) = chars.next() {
            if !character.is_whitespace() {
                boundary = index;
                if character.is_alphanumeric() || character == '_' {
                    for (next_index, next) in chars {
                        if next.is_alphanumeric() || next == '_' {
                            boundary = next_index;
                        } else {
                            break;
                        }
                    }
                }
                break;
            }
            boundary = index;
        }
        boundary
    }

    fn next_word_boundary(&self, offset: usize) -> usize {
        let mut chars = self.text[offset..].char_indices();
        let mut boundary = offset;
        while let Some((relative_index, character)) = chars.next() {
            let index = offset + relative_index;
            if !character.is_whitespace() {
                boundary = index + character.len_utf8();
                if character.is_alphanumeric() || character == '_' {
                    for (next_index, next) in chars {
                        if next.is_alphanumeric() || next == '_' {
                            boundary = offset + next_index + next.len_utf8();
                        } else {
                            break;
                        }
                    }
                }
                break;
            }
            boundary = index + character.len_utf8();
        }
        boundary
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        let (Some(bounds), Some(line)) = (self.last_bounds.as_ref(), self.last_layout.as_ref())
        else {
            return 0;
        };
        if position.x < bounds.left() {
            return 0;
        }
        if position.x > bounds.right() {
            return self.text.len();
        }
        clamp_char_boundary(
            &self.text,
            line.closest_index_for_x(position.x - bounds.left() + self.scroll_x),
        )
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.enabled {
            return;
        }
        window.focus(&self.focus_handle, cx);
        self.is_selecting = true;
        let index = self.index_for_mouse_position(event.position);
        if event.modifiers.shift {
            self.select_to(index, cx);
        } else {
            self.move_to(index, cx);
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.enabled && self.is_selecting {
            self.select_to(self.index_for_mouse_position(event.position), cx);
        }
    }

    fn key_down(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.enabled {
            return;
        }
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        if self.digit_mask.is_some() && matches!(key, "backspace" | "delete") {
            self.delete_masked_digits(key == "backspace", cx);
            return;
        }
        if (modifiers.platform || modifiers.control) && !modifiers.alt {
            match key {
                "a" => {
                    self.selected_range = 0..self.text.len();
                    self.selection_reversed = false;
                    cx.notify();
                    return;
                }
                "c" => {
                    if !self.selected_range.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            self.text[self.selected_range.clone()].to_owned(),
                        ));
                    }
                    return;
                }
                "x" => {
                    if !self.selected_range.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            self.text[self.selected_range.clone()].to_owned(),
                        ));
                        self.replace_text_in_range(None, "", window, cx);
                    }
                    return;
                }
                "v" => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                        self.replace_text_in_range(
                            None,
                            &text.replace(['\n', '\r'], " "),
                            window,
                            cx,
                        );
                    }
                    return;
                }
                _ => {}
            }
        }

        match key {
            "backspace" => {
                if self.selected_range.is_empty() {
                    let previous = if modifiers.control || modifiers.alt {
                        self.previous_word_boundary(self.cursor_offset())
                    } else {
                        self.previous_boundary(self.cursor_offset())
                    };
                    self.select_range(previous, self.cursor_offset(), cx);
                }
                self.replace_text_in_range(None, "", window, cx);
            }
            "delete" => {
                if self.selected_range.is_empty() {
                    let next = if modifiers.control || modifiers.alt {
                        self.next_word_boundary(self.cursor_offset())
                    } else {
                        self.next_boundary(self.cursor_offset())
                    };
                    self.select_range(self.cursor_offset(), next, cx);
                }
                self.replace_text_in_range(None, "", window, cx);
            }
            "left" => {
                let target = if self.selected_range.is_empty() {
                    if modifiers.platform {
                        0
                    } else if modifiers.control || modifiers.alt {
                        self.previous_word_boundary(self.cursor_offset())
                    } else {
                        self.previous_boundary(self.cursor_offset())
                    }
                } else {
                    self.selected_range.start
                };
                if modifiers.shift {
                    self.select_to(target, cx);
                } else {
                    self.move_to(target, cx);
                }
            }
            "right" => {
                let target = if self.selected_range.is_empty() {
                    if modifiers.platform {
                        self.text.len()
                    } else if modifiers.control || modifiers.alt {
                        self.next_word_boundary(self.cursor_offset())
                    } else {
                        self.next_boundary(self.cursor_offset())
                    }
                } else {
                    self.selected_range.end
                };
                if modifiers.shift {
                    self.select_to(target, cx);
                } else {
                    self.move_to(target, cx);
                }
            }
            "home" => {
                if modifiers.shift {
                    self.select_to(0, cx);
                } else {
                    self.move_to(0, cx);
                }
            }
            "end" => {
                let end = self.text.len();
                if modifiers.shift {
                    self.select_to(end, cx);
                } else {
                    self.move_to(end, cx);
                }
            }
            "enter" | "return" => {
                if let Some(on_submit) = &self.on_submit {
                    on_submit(&mut *cx);
                }
            }
            "escape" => {
                if let Some(on_cancel) = &self.on_cancel {
                    on_cancel(&mut *cx);
                }
            }
            _ => {}
        }
    }

    fn select_range(&mut self, start: usize, end: usize, cx: &mut Context<Self>) {
        self.selected_range = start.min(end)..start.max(end);
        self.selection_reversed = start > end;
        cx.notify();
    }

    fn changed(&self, cx: &mut Context<Self>) {
        (self.on_change)(self.text.clone(), &mut *cx);
    }

    fn delete_masked_digits(&mut self, backward: bool, cx: &mut Context<Self>) {
        let Some(mask) = self.digit_mask.as_deref() else {
            return;
        };
        let start = digit_count(&self.text[..self.selected_range.start]);
        let end = digit_count(&self.text[..self.selected_range.end]);
        let (remove_start, remove_end) = if start != end {
            (start, end)
        } else if backward {
            (start.saturating_sub(1), start)
        } else {
            (start, (start + 1).min(digit_count(&self.text)))
        };
        let mut digits = self
            .text
            .chars()
            .filter(char::is_ascii_digit)
            .collect::<Vec<_>>();
        if remove_start < remove_end {
            digits.drain(remove_start..remove_end);
        }
        let next = format_digit_mask(mask, &digits);
        let cursor_digit = if start != end || backward {
            remove_start
        } else {
            remove_start
        }
        .min(digits.len());
        let cursor = mask_offset_for_digit(&next, mask, cursor_digit);
        let changed = self.text != next;
        self.text = next;
        self.selected_range = cursor..cursor;
        self.selection_reversed = false;
        self.marked_range = None;
        if changed {
            self.changed(cx);
        }
        cx.notify();
    }

    fn replace_masked_text(
        &mut self,
        range: Range<usize>,
        inserted_text: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(mask) = self.digit_mask.as_deref() else {
            return;
        };
        let start = clamp_char_boundary(&self.text, range.start);
        let end = clamp_char_boundary(&self.text, range.end).max(start);
        let start_digit = digit_count(&self.text[..start]);
        let end_digit = digit_count(&self.text[..end]);
        let mut digits = self
            .text
            .chars()
            .filter(char::is_ascii_digit)
            .collect::<Vec<_>>();
        digits.drain(start_digit..end_digit);
        let capacity = mask.chars().filter(|character| *character == '9').count();
        let mut insertion = inserted_text
            .chars()
            .filter(char::is_ascii_digit)
            .take(capacity.saturating_sub(digits.len()))
            .collect::<Vec<_>>();
        let inserted_count = insertion.len();
        let insert_at = start_digit.min(digits.len());
        digits.splice(insert_at..insert_at, insertion.drain(..));
        let next = format_digit_mask(mask, &digits);
        let cursor_digit = (insert_at + inserted_count).min(digits.len());
        let changed = self.text != next;

        // A typed mask separator advances over its fixed literal position,
        // matching Qt's inputMask behavior without inserting a duplicate.
        if !changed && inserted_count == 0 && start == end {
            let before_literal = mask_offset_for_digit(&self.text, mask, start_digit);
            if let Some(literal) = mask_literal_after_digit(mask, start_digit)
                && inserted_text.starts_with(literal.as_str())
                && self.text[before_literal..].starts_with(literal.as_str())
            {
                let cursor = before_literal + literal.len();
                self.selected_range = cursor..cursor;
                self.selection_reversed = false;
                cx.notify();
                return;
            }
        }

        self.text = next;
        let cursor = mask_offset_for_digit(&self.text, mask, cursor_digit);
        self.selected_range = cursor..cursor;
        self.selection_reversed = false;
        self.marked_range = None;
        if changed {
            self.changed(cx);
        }
        cx.notify();
    }
}

impl EntityInputHandler for TeamTextField {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.text[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked_range = None;
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range| self.range_from_utf16(range))
            .or(self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());
        if self.digit_mask.is_some() {
            self.replace_masked_text(range, new_text, cx);
            return;
        }
        let mut insertion = new_text.replace(['\n', '\r'], " ");
        if let Some(max_chars) = self.max_chars {
            let retained =
                utf16_len(&self.text[..range.start]) + utf16_len(&self.text[range.end..]);
            insertion = take_utf16_units(&insertion, max_chars.saturating_sub(retained));
        }
        self.text = format!(
            "{}{}{}",
            &self.text[..range.start],
            insertion,
            &self.text[range.end..]
        );
        let end = range.start + insertion.len();
        self.selected_range = end..end;
        self.selection_reversed = false;
        self.marked_range = None;
        self.changed(cx);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range| self.range_from_utf16(range))
            .or(self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());
        if self.digit_mask.is_some() {
            self.replace_masked_text(range, new_text, cx);
            return;
        }
        let new_text = new_text.replace(['\n', '\r'], " ");
        let text = if let Some(max_chars) = self.max_chars {
            let retained =
                utf16_len(&self.text[..range.start]) + utf16_len(&self.text[range.end..]);
            take_utf16_units(&new_text, max_chars.saturating_sub(retained))
        } else {
            new_text
        };
        self.text = format!(
            "{}{}{}",
            &self.text[..range.start],
            text,
            &self.text[range.end..]
        );
        self.marked_range = (!text.is_empty()).then_some(range.start..range.start + text.len());
        self.selected_range = new_selected_range_utf16
            .as_ref()
            .map(|new_range| self.range_from_utf16(new_range))
            .map(|new_range| new_range.start + range.start..new_range.end + range.end)
            .unwrap_or_else(|| range.start + text.len()..range.start + text.len());
        self.changed(cx);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let line = self.last_layout.as_ref()?;
        let range = self.range_from_utf16(&range_utf16);
        Some(Bounds::from_corners(
            point(
                bounds.left() + line.x_for_index(range.start) - self.scroll_x,
                bounds.top(),
            ),
            point(
                bounds.left() + line.x_for_index(range.end) - self.scroll_x,
                bounds.bottom(),
            ),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let local_point = self.last_bounds?.localize(&point)?;
        let line = self.last_layout.as_ref()?;
        Some(self.offset_to_utf16(clamp_char_boundary(
            &self.text,
            line.index_for_x(point.x - local_point.x + self.scroll_x)?,
        )))
    }
}

impl Focusable for TeamTextField {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TeamTextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile =
            crate::dev_profiling::profile_scope("ui.teams.team_text_field.TeamTextField");
        let focus = self.focus_handle.clone();
        if !self.focus_watchers_registered {
            self.focus_watchers_registered = true;
            let focus_for_in = focus.clone();
            cx.on_focus_in(&focus_for_in, window, |field, _, cx| {
                field.start_caret_blink(cx);
                cx.notify();
            })
            .detach();
            cx.on_focus_out(&focus, window, |field, _, _, cx| {
                field.stop_caret_blink();
                cx.notify();
            })
            .detach();
            if focus.is_focused(window) {
                self.start_caret_blink(cx);
            }
        }
        let prefix_icon = self.prefix_icon;
        let height = self.height;
        let font_size = self.font_size;
        let line_height = self.line_height.unwrap_or_else(|| (height - 2.).max(18.));
        let (left_padding, right_padding) = self.horizontal_padding;
        let corner_radius = self.corner_radius;
        let chrome = self.chrome;
        let background = self.background;
        let border = if focus.is_focused(window) {
            self.focus_border.unwrap_or(self.border)
        } else {
            self.border
        };
        let text_color = if self.text.is_empty() {
            self.theme.muted
        } else {
            self.theme.text
        };
        div()
            .id(self.id.clone())
            .track_focus(&focus)
            .cursor(if self.enabled {
                CursorStyle::IBeam
            } else {
                CursorStyle::Arrow
            })
            .flex()
            .items_center()
            .h(px(height))
            .w_full()
            .overflow_hidden()
            .pl(px(left_padding))
            .pr(px(right_padding))
            .rounded(px(corner_radius))
            .when(chrome, |field| {
                field.bg(background).border_1().border_color(rgb(border))
            })
            .text_size(px(font_size))
            .text_color(rgb(text_color))
            .line_height(px(line_height))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_key_down(cx.listener(Self::key_down))
            .when_some(prefix_icon, |field, (icon, tone, size)| {
                field
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child(fluent_icon(icon, tone, size))
                    .child(
                        div()
                            .flex_1()
                            .child(TeamTextFieldElement { input: cx.entity() }),
                    )
            })
            .when(prefix_icon.is_none(), |field| {
                field.child(TeamTextFieldElement { input: cx.entity() })
            })
    }
}

struct TeamTextFieldElement {
    input: Entity<TeamTextField>,
}

struct TeamTextPrepaint {
    line: Option<ShapedLine>,
    cursor: Option<PaintQuad>,
    selection: Option<PaintQuad>,
}

impl Element for TeamTextFieldElement {
    type RequestLayoutState = ();
    type PrepaintState = TeamTextPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let (
            text,
            selection,
            marked,
            placeholder,
            theme,
            locale,
            key,
            fallback,
            cursor_offset,
            prior_scroll_x,
            caret_visible,
        ) = {
            let input = self.input.read(cx);
            (
                input.text.clone(),
                input.selected_range.clone(),
                input.marked_range.clone(),
                input.placeholder_override.clone(),
                input.theme,
                input.locale,
                input.placeholder_key,
                input.placeholder,
                input.cursor_offset(),
                input.scroll_x,
                input.caret_visible,
            )
        };
        let style = window.text_style();
        let (display, color) = if text.is_empty() {
            (
                placeholder
                    .map(Into::into)
                    .unwrap_or_else(|| crate::ui::i18n::tr(locale, key, fallback)),
                rgb(theme.muted).into(),
            )
        } else {
            (text.clone().into(), style.color)
        };
        let run = TextRun {
            len: display.len(),
            font: style.font(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = if let Some(marked) = marked.as_ref() {
            vec![
                TextRun {
                    len: marked.start,
                    ..run.clone()
                },
                TextRun {
                    len: marked.end.saturating_sub(marked.start),
                    underline: Some(UnderlineStyle {
                        color: Some(run.color),
                        thickness: px(1.),
                        wavy: false,
                    }),
                    ..run.clone()
                },
                TextRun {
                    len: display.len().saturating_sub(marked.end),
                    ..run.clone()
                },
            ]
            .into_iter()
            .filter(|run| run.len > 0)
            .collect()
        } else {
            vec![run]
        };
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(display, font_size, &runs, None);
        let line_height = window.line_height();
        let text_y = bounds.top() + ((bounds.bottom() - bounds.top() - line_height) / 2.);
        let raw_cursor_x = line.x_for_index(cursor_offset);
        let mut scroll_x = prior_scroll_x;
        if raw_cursor_x > scroll_x + bounds.size.width - px(3.) {
            scroll_x = raw_cursor_x - bounds.size.width + px(3.);
        } else if raw_cursor_x < scroll_x + px(3.) {
            scroll_x = if raw_cursor_x > px(3.) {
                raw_cursor_x - px(3.)
            } else {
                px(0.)
            };
        }
        let max_scroll = if line.width > bounds.size.width {
            line.width - bounds.size.width + px(3.)
        } else {
            px(0.)
        };
        if scroll_x > max_scroll {
            scroll_x = max_scroll;
        }
        if scroll_x < px(0.) {
            scroll_x = px(0.);
        }
        let cursor_x = raw_cursor_x - scroll_x;
        // Field line height includes vertical spacing; the caret follows the font.
        let caret_height = (font_size * 1.2).min(line_height).min(bounds.size.height);
        let caret_y = bounds.top() + (bounds.size.height - caret_height) / 2.;
        let (selection, cursor) = if selection.is_empty() && caret_visible {
            (
                None,
                Some(fill(
                    Bounds::new(
                        point(bounds.left() + cursor_x, caret_y),
                        size(px(1.5), caret_height),
                    ),
                    rgba((theme.brand_bright << 8) | 0xff),
                )),
            )
        } else if selection.is_empty() {
            (None, None)
        } else {
            (
                Some(fill(
                    Bounds::from_corners(
                        point(
                            bounds.left() + line.x_for_index(selection.start) - scroll_x,
                            text_y,
                        ),
                        point(
                            bounds.left() + line.x_for_index(selection.end) - scroll_x,
                            text_y + line_height,
                        ),
                    ),
                    theme.color("brandWash"),
                )),
                None,
            )
        };
        let _ = self.input.update(cx, |input, _| {
            input.last_layout = Some(line.clone());
            input.last_bounds = Some(bounds);
            input.scroll_x = scroll_x;
        });
        TeamTextPrepaint {
            line: Some(line),
            cursor,
            selection,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (focus, enabled) = {
            let input = self.input.read(cx);
            (input.focus_handle.clone(), input.enabled)
        };
        if enabled {
            window.handle_input(
                &focus,
                ElementInputHandler::new(bounds, self.input.clone()),
                cx,
            );
        }
        if let Some(selection) = prepaint.selection.take() {
            window.paint_quad(selection);
        }
        let Some(line) = prepaint.line.take() else {
            return;
        };
        let line_height = window.line_height();
        let text_y = bounds.top() + ((bounds.bottom() - bounds.top() - line_height) / 2.);
        let scroll_x = self.input.read(cx).scroll_x;
        line.paint(
            point(bounds.left() - scroll_x, text_y),
            line_height,
            gpui::TextAlign::Left,
            None,
            window,
            cx,
        )
        .ok();
        if enabled
            && focus.is_focused(window)
            && let Some(cursor) = prepaint.cursor.take()
        {
            window.paint_quad(cursor);
        }
    }
}

fn clamp_char_boundary(text: &str, offset: usize) -> usize {
    let offset = offset.min(text.len());
    if text.is_char_boundary(offset) {
        offset
    } else {
        text.char_indices()
            .map(|(index, _)| index)
            .take_while(|index| *index < offset)
            .last()
            .unwrap_or(0)
    }
}

fn utf16_to_utf8(text: &str, offset: usize) -> usize {
    let mut utf16: usize = 0;
    for (index, character) in text.char_indices() {
        if utf16.saturating_add(character.len_utf16()) > offset {
            return index;
        }
        utf16 += character.len_utf16();
    }
    text.len()
}

fn utf8_to_utf16(text: &str, offset: usize) -> usize {
    text[..clamp_char_boundary(text, offset)]
        .chars()
        .map(char::len_utf16)
        .sum()
}

fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

fn take_utf16_units(text: &str, limit: usize) -> String {
    let mut units = 0;
    text.chars()
        .take_while(|character| {
            let next = units + character.len_utf16();
            if next <= limit {
                units = next;
                true
            } else {
                false
            }
        })
        .collect()
}

fn digit_count(text: &str) -> usize {
    text.chars().filter(char::is_ascii_digit).count()
}

fn format_digit_mask(mask: &str, digits: &[char]) -> String {
    let mut formatted = String::new();
    let mut digit_index = 0;
    for character in mask.chars() {
        if character == '9' {
            let Some(digit) = digits.get(digit_index) else {
                break;
            };
            formatted.push(*digit);
            digit_index += 1;
        } else if digits.len() > digit_index {
            formatted.push(character);
        } else {
            break;
        }
    }
    formatted
}

/// Return the byte offset immediately after `digit_index` digits but before
/// the following fixed separator. Separators appear only when a later digit
/// exists, just like the QML input masks used by calendar controls.
fn mask_offset_for_digit(text: &str, mask: &str, digit_index: usize) -> usize {
    let mut digits_seen = 0;
    let mut offset = 0;
    for character in mask.chars() {
        if character == '9' {
            if digits_seen >= digit_index {
                break;
            }
            if let Some(value) = text[offset..].chars().next() {
                offset += value.len_utf8();
                digits_seen += 1;
            } else {
                break;
            }
        } else if digits_seen < digit_index && text[offset..].starts_with(character) {
            offset += character.len_utf8();
        } else if digits_seen >= digit_index {
            break;
        }
    }
    offset
}

fn mask_literal_after_digit(mask: &str, digit_index: usize) -> Option<String> {
    let mut digits_seen = 0;
    let mut after_slot = false;
    for character in mask.chars() {
        if character == '9' {
            if after_slot {
                return None;
            }
            digits_seen += 1;
            if digits_seen == digit_index {
                after_slot = true;
            }
        } else if after_slot {
            return Some(character.to_string());
        }
    }
    None
}

impl TeamTextField {
    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        utf16_to_utf8(&self.text, range.start)..utf16_to_utf8(&self.text, range.end)
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        utf8_to_utf16(&self.text, range.start)..utf8_to_utf16(&self.text, range.end)
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        utf8_to_utf16(&self.text, offset)
    }
}
