//! Wrapped, native-input multiline text area used for editing a Teams post.

use std::{ops::Range, rc::Rc, sync::Arc};

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, FocusHandle, Focusable, GlobalElementId, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, Render, SharedString,
    Style, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, WrappedLine, div, fill,
    point, prelude::*, px, relative, rgb, rgba, size,
};

type ChangeHandler = Rc<dyn Fn(String, &mut App)>;
type CancelHandler = Rc<dyn Fn(&mut App)>;
type SubmitHandler = Rc<dyn Fn(&mut App)>;
type KeyHandler = Rc<dyn Fn(&gpui::KeyDownEvent, &mut App) -> bool>;

#[derive(Clone)]
struct ParagraphLayout {
    start: usize,
    end: usize,
    top: Pixels,
    line: Arc<WrappedLine>,
}

pub struct TeamTextArea {
    id: SharedString,
    pub theme: crate::ui::theme::Theme,
    pub locale: crate::ui::i18n::Locale,
    pub placeholder_key: &'static str,
    pub placeholder: &'static str,
    placeholder_override: Option<String>,
    hide_placeholder_on_focus: bool,
    pub text: String,
    pub width: f32,
    pub height: f32,
    font_size: f32,
    line_height: f32,
    horizontal_padding: f32,
    vertical_padding: f32,
    pub background: gpui::Rgba,
    pub border: u32,
    enabled: bool,
    read_only: bool,
    framed: bool,
    code: Option<CodeFormatting>,
    focus_handle: FocusHandle,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    paragraphs: Vec<ParagraphLayout>,
    last_bounds: Option<Bounds<Pixels>>,
    scroll_y: Pixels,
    ensure_cursor_visible: bool,
    preferred_x: Option<Pixels>,
    is_selecting: bool,
    on_change: ChangeHandler,
    on_cancel: Option<CancelHandler>,
    on_submit: Option<SubmitHandler>,
    on_key_down: Option<KeyHandler>,
}

struct CodeFormatting {
    outgoing: bool,
    spans: Vec<(Range<usize>, u8)>,
    _task: gpui::Task<()>,
}

impl TeamTextArea {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        cx: &mut Context<Self>,
        theme: crate::ui::theme::Theme,
        locale: crate::ui::i18n::Locale,
        placeholder_key: &'static str,
        placeholder: &'static str,
        text: impl Into<String>,
        width: f32,
        height: f32,
        background: gpui::Rgba,
        border: u32,
        on_change: impl Fn(String, &mut App) + 'static,
    ) -> Self {
        let text = text.into();
        let cursor = text.len();
        Self {
            id: "team-text-area".into(),
            theme,
            locale,
            placeholder_key,
            placeholder,
            placeholder_override: None,
            hide_placeholder_on_focus: false,
            text,
            width,
            height,
            font_size: 10.,
            line_height: 14.,
            horizontal_padding: 9.,
            vertical_padding: 8.,
            background,
            border,
            enabled: true,
            read_only: false,
            framed: true,
            code: None,
            focus_handle: cx.focus_handle(),
            selected_range: cursor..cursor,
            selection_reversed: false,
            marked_range: None,
            paragraphs: Vec::new(),
            last_bounds: None,
            scroll_y: px(0.),
            ensure_cursor_visible: true,
            preferred_x: None,
            is_selecting: false,
            on_change: Rc::new(on_change),
            on_cancel: None,
            on_submit: None,
            on_key_down: None,
        }
    }

    pub fn with_id(mut self, id: impl Into<SharedString>) -> Self {
        self.id = id.into();
        self
    }

    /// Keep selection, scrolling, select-all, and copy enabled while rejecting edits.
    pub fn with_read_only(mut self) -> Self {
        self.read_only = true;
        self
    }

    /// The composer owns the border and background around both input and actions.
    pub fn without_frame(mut self) -> Self {
        self.framed = false;
        self
    }

    pub fn hide_placeholder_on_focus(mut self) -> Self {
        self.hide_placeholder_on_focus = true;
        self
    }

    pub(crate) fn with_code(
        mut self,
        language: String,
        outgoing: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        self.read_only = true;
        self.framed = false;
        self.horizontal_padding = 0.;
        self.vertical_padding = 0.;
        self.selected_range = 0..0;
        self.ensure_cursor_visible = false;
        let text = self.text.clone();
        let task = cx.spawn(async move |view, cx| {
            let spans = cx
                .background_executor()
                .spawn(async move { crate::syntax_highlighting::spans(&text, &language) })
                .await;
            let _ = view.update(cx, |field, cx| {
                if let Some(code) = &mut field.code {
                    code.spans = spans;
                    cx.notify();
                }
            });
        });
        self.code = Some(CodeFormatting {
            outgoing,
            spans: Vec::new(),
            _task: task,
        });
        self
    }

    pub fn with_text_metrics(mut self, font_size: f32, line_height: f32) -> Self {
        self.font_size = font_size.max(1.);
        self.line_height = line_height.max(self.font_size);
        self
    }

    pub fn with_cancel_handler(mut self, handler: impl Fn(&mut App) + 'static) -> Self {
        self.on_cancel = Some(Rc::new(handler));
        self
    }

    pub fn with_submit_handler(mut self, handler: impl Fn(&mut App) + 'static) -> Self {
        self.on_submit = Some(Rc::new(handler));
        self
    }

    /// Let the host consume context-specific keys (for example, mention-picker navigation).
    /// Returning `true` prevents the text area from applying its standard key behavior.
    pub fn with_key_handler(
        mut self,
        handler: impl Fn(&gpui::KeyDownEvent, &mut App) -> bool + 'static,
    ) -> Self {
        self.on_key_down = Some(Rc::new(handler));
        self
    }

    /// Current selection as UTF-8 byte offsets, including the active caret end.
    pub fn selected_range(&self) -> Range<usize> {
        self.selected_range.clone()
    }

    /// Replace a UTF-8 byte range and leave the caret after the inserted text.
    pub fn replace_range(
        &mut self,
        range: Range<usize>,
        replacement: &str,
        cx: &mut Context<Self>,
    ) {
        let start = clamp_char_boundary(&self.text, range.start);
        let end = clamp_char_boundary(&self.text, range.end).max(start);
        let insertion = replacement.replace("\r\n", "\n").replace('\r', "\n");
        self.text.replace_range(start..end, &insertion);
        let cursor = start + insertion.len();
        self.selected_range = cursor..cursor;
        self.selection_reversed = false;
        self.marked_range = None;
        self.preferred_x = None;
        self.ensure_cursor_visible = true;
        self.changed(cx);
        cx.notify();
    }

    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        let text = text.into();
        if self.text == text {
            return;
        }
        self.text = text;
        let end = self.text.len();
        self.selected_range = end..end;
        self.selection_reversed = false;
        self.marked_range = None;
        self.preferred_x = None;
        self.ensure_cursor_visible = true;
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

    pub fn configure_placeholder(&mut self, placeholder: String, cx: &mut Context<Self>) {
        if self.placeholder_override.as_deref() == Some(placeholder.as_str()) {
            return;
        }
        self.placeholder_override = Some(placeholder);
        cx.notify();
    }

    pub fn configure_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.enabled == enabled {
            return;
        }
        self.enabled = enabled;
        if !enabled {
            self.is_selecting = false;
        }
        cx.notify();
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus_handle, cx);
    }

    pub fn configure_metrics(
        &mut self,
        font_size: f32,
        line_height: f32,
        horizontal_padding: f32,
        vertical_padding: f32,
        cx: &mut Context<Self>,
    ) {
        if self.font_size == font_size
            && self.line_height == line_height
            && self.horizontal_padding == horizontal_padding
            && self.vertical_padding == vertical_padding
        {
            return;
        }
        self.font_size = font_size;
        self.line_height = line_height;
        self.horizontal_padding = horizontal_padding;
        self.vertical_padding = vertical_padding;
        cx.notify();
    }

    pub fn configure_size(&mut self, width: f32, height: f32, cx: &mut Context<Self>) {
        if self.width == width && self.height == height {
            return;
        }
        self.width = width;
        self.height = height;
        cx.notify();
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
        self.preferred_x = None;
        self.ensure_cursor_visible = true;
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
        self.preferred_x = None;
        self.ensure_cursor_visible = true;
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

    fn position_for_index(&self, index: usize, line_height: Pixels) -> Point<Pixels> {
        if self.paragraphs.is_empty() {
            return point(px(0.), px(0.));
        }
        let paragraph = self
            .paragraphs
            .iter()
            .find(|paragraph| index <= paragraph.end)
            .or_else(|| self.paragraphs.last())
            .expect("paragraph list is nonempty");
        let local_index = index
            .saturating_sub(paragraph.start)
            .min(paragraph.line.len());
        let position = paragraph
            .line
            .position_for_index(local_index, line_height)
            .unwrap_or_else(|| point(px(0.), px(0.)));
        point(position.x, paragraph.top + position.y)
    }

    fn index_for_position(&self, position: Point<Pixels>, line_height: Pixels) -> usize {
        if self.paragraphs.is_empty() {
            return 0;
        }
        let paragraph = self
            .paragraphs
            .iter()
            .find(|paragraph| position.y <= paragraph.top + paragraph.line.size(line_height).height)
            .unwrap_or_else(|| self.paragraphs.last().expect("paragraph list is nonempty"));
        let local = point(position.x, position.y - paragraph.top);
        let index = paragraph
            .line
            .closest_index_for_position(local, line_height)
            .unwrap_or_else(|index| index);
        paragraph.start + index.min(paragraph.line.len())
    }

    fn current_visual_line_bounds(
        &self,
        offset: usize,
        line_height: Pixels,
    ) -> (usize, usize, Pixels) {
        if self.paragraphs.is_empty() {
            return (0, self.text.len(), px(0.));
        }
        let paragraph = self
            .paragraphs
            .iter()
            .find(|paragraph| offset <= paragraph.end)
            .or_else(|| self.paragraphs.last())
            .expect("paragraph list is nonempty");
        let local = offset
            .saturating_sub(paragraph.start)
            .min(paragraph.line.len());
        let y = paragraph
            .line
            .position_for_index(local, line_height)
            .map_or(px(0.), |point| point.y);
        let mut start = local;
        let mut end = local;
        for (byte_index, _) in paragraph.line.text.char_indices() {
            let position = paragraph
                .line
                .position_for_index(byte_index, line_height)
                .map_or(px(0.), |point| point.y);
            if position == y {
                start = start.min(byte_index);
                end = end.max(byte_index);
            }
        }
        for (byte_index, character) in paragraph.line.text.char_indices() {
            let end_index = byte_index + character.len_utf8();
            let position = paragraph
                .line
                .position_for_index(end_index, line_height)
                .map_or(px(0.), |point| point.y);
            if position == y {
                end = end.max(end_index);
            }
        }
        (paragraph.start + start, paragraph.start + end, y)
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>, line_height: Pixels) -> usize {
        let Some(bounds) = self.last_bounds else {
            return 0;
        };
        let local = position.relative_to(&bounds.origin);
        self.index_for_position(
            point(
                local.x.max(px(0.)).min(bounds.size.width),
                (local.y + self.scroll_y).max(px(0.)),
            ),
            line_height,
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
        let line_height = px(self.line_height);
        let index = self.index_for_mouse_position(event.position, line_height);
        if event.click_count >= 3 && !event.modifiers.shift {
            let (start, end, _) = self.current_visual_line_bounds(index, line_height);
            self.select_range(start, end, cx);
        } else if event.click_count == 2 && !event.modifiers.shift {
            let end_probe = self.next_boundary(index);
            let start = self.previous_word_boundary(end_probe);
            let end = self.next_word_boundary(index);
            self.select_range(start, end.max(start), cx);
        } else if event.modifiers.shift {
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
            let index = self.index_for_mouse_position(event.position, px(self.line_height));
            self.select_to(index, cx);
        }
    }

    fn on_scroll(
        &mut self,
        event: &gpui::ScrollWheelEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.enabled {
            return;
        }
        let Some(bounds) = self.last_bounds else {
            return;
        };
        let line_height = px(self.line_height);
        let total_height = self
            .paragraphs
            .last()
            .map_or(bounds.size.height, |paragraph| {
                paragraph.top + paragraph.line.size(line_height).height
            });
        let max_scroll = (total_height - bounds.size.height).max(px(0.));
        let delta = event.delta.pixel_delta(line_height);
        self.scroll_y = (self.scroll_y - delta.y).max(px(0.)).min(max_scroll);
        self.ensure_cursor_visible = false;
        cx.notify();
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
        if self
            .on_key_down
            .as_ref()
            .is_some_and(|handler| handler(event, &mut *cx))
        {
            return;
        }
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        let line_height = px(self.line_height);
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
                    if !self.read_only && !self.selected_range.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            self.text[self.selected_range.clone()].to_owned(),
                        ));
                        self.replace_text_in_range(None, "", window, cx);
                    }
                    return;
                }
                "v" => {
                    if !self.read_only
                        && let Some(text) = cx.read_from_clipboard().and_then(|item| item.text())
                    {
                        self.replace_text_in_range(None, &text, window, cx);
                    }
                    return;
                }
                _ => {}
            }
        }
        if self.read_only
            && !matches!(
                key,
                "left" | "right" | "up" | "down" | "pageup" | "pagedown" | "home" | "end"
            )
        {
            return;
        }
        match key {
            "backspace" => {
                if self.selected_range.is_empty() {
                    let cursor = self.cursor_offset();
                    let start = if modifiers.control || modifiers.alt {
                        self.previous_word_boundary(cursor)
                    } else {
                        self.previous_boundary(cursor)
                    };
                    self.select_range(start, cursor, cx);
                }
                self.replace_text_in_range(None, "", window, cx);
            }
            "delete" => {
                if self.selected_range.is_empty() {
                    let cursor = self.cursor_offset();
                    let end = if modifiers.control || modifiers.alt {
                        self.next_word_boundary(cursor)
                    } else {
                        self.next_boundary(cursor)
                    };
                    self.select_range(cursor, end, cx);
                }
                self.replace_text_in_range(None, "", window, cx);
            }
            "left" | "right" => {
                let start = key == "left";
                let cursor = self.cursor_offset();
                let target = if !self.selected_range.is_empty() {
                    if start {
                        self.selected_range.start
                    } else {
                        self.selected_range.end
                    }
                } else if modifiers.platform {
                    if start { 0 } else { self.text.len() }
                } else if modifiers.control || modifiers.alt {
                    if start {
                        self.previous_word_boundary(cursor)
                    } else {
                        self.next_word_boundary(cursor)
                    }
                } else if start {
                    self.previous_boundary(cursor)
                } else {
                    self.next_boundary(cursor)
                };
                if modifiers.shift {
                    self.select_to(target, cx);
                } else {
                    self.move_to(target, cx);
                }
            }
            "up" | "down" => {
                let direction = if key == "up" { -1 } else { 1 };
                let cursor = self.cursor_offset();
                let current = self.position_for_index(cursor, line_height);
                let x = *self.preferred_x.get_or_insert(current.x);
                let target = self.index_for_position(
                    point(x, current.y + line_height * direction as f32),
                    line_height,
                );
                if modifiers.shift {
                    self.select_to(target, cx);
                } else {
                    self.move_to(target, cx);
                    self.preferred_x = Some(x);
                }
            }
            "pageup" | "pagedown" => {
                let direction = if key == "pageup" { -1. } else { 1. };
                let cursor = self.cursor_offset();
                let current = self.position_for_index(cursor, line_height);
                let page_height = self
                    .last_bounds
                    .map_or(line_height * 8., |bounds| bounds.size.height);
                let target = self.index_for_position(
                    point(current.x, current.y + page_height * direction),
                    line_height,
                );
                if modifiers.shift {
                    self.select_to(target, cx);
                } else {
                    self.move_to(target, cx);
                    self.preferred_x = Some(current.x);
                }
            }
            "home" | "end" => {
                let cursor = self.cursor_offset();
                let target = if modifiers.platform || modifiers.control {
                    if key == "home" { 0 } else { self.text.len() }
                } else {
                    let (start, end, _) = self.current_visual_line_bounds(cursor, line_height);
                    if key == "home" { start } else { end }
                };
                if modifiers.shift {
                    self.select_to(target, cx);
                } else {
                    self.move_to(target, cx);
                }
            }
            "enter" | "return" => {
                if !modifiers.shift {
                    if let Some(on_submit) = &self.on_submit {
                        on_submit(&mut *cx);
                        return;
                    }
                }
                self.replace_text_in_range(None, "\n", window, cx);
            }
            "tab" => self.replace_text_in_range(None, "\t", window, cx),
            "escape" => {
                if let Some(on_cancel) = &self.on_cancel {
                    on_cancel(&mut *cx);
                }
            }
            _ => {}
        }
    }

    pub fn select_range(&mut self, start: usize, end: usize, cx: &mut Context<Self>) {
        let start = clamp_char_boundary(&self.text, start);
        let end = clamp_char_boundary(&self.text, end);
        self.selected_range = start.min(end)..start.max(end);
        self.selection_reversed = start > end;
        self.preferred_x = None;
        cx.notify();
    }

    fn changed(&self, cx: &mut Context<Self>) {
        (self.on_change)(self.text.clone(), &mut *cx);
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.enabled || self.read_only {
            return;
        }
        let range = range_utf16
            .as_ref()
            .map(|range| self.range_from_utf16(range))
            .or(self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());
        let insertion = new_text.replace("\r\n", "\n").replace('\r', "\n");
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
        self.preferred_x = None;
        self.ensure_cursor_visible = true;
        self.changed(cx);
        cx.notify();
        let _ = window;
    }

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

impl EntityInputHandler for TeamTextArea {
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
        if !self.enabled || self.read_only {
            return;
        }
        let range = range_utf16
            .as_ref()
            .map(|range| self.range_from_utf16(range))
            .or(self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());
        let insertion = new_text.replace("\r\n", "\n").replace('\r', "\n");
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
        self.preferred_x = None;
        self.ensure_cursor_visible = true;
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
        if !self.enabled || self.read_only {
            return;
        }
        let range = range_utf16
            .as_ref()
            .map(|range| self.range_from_utf16(range))
            .or(self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());
        let text = new_text.replace("\r\n", "\n").replace('\r', "\n");
        self.text = format!(
            "{}{}{}",
            &self.text[..range.start],
            text,
            &self.text[range.end..]
        );
        self.marked_range = (!text.is_empty()).then_some(range.start..range.start + text.len());
        self.selected_range = new_selected_range_utf16
            .as_ref()
            .map(|new_range| {
                utf16_to_utf8(&text, new_range.start)..utf16_to_utf8(&text, new_range.end)
            })
            .map(|new_range| new_range.start + range.start..new_range.end + range.start)
            .unwrap_or_else(|| range.start + text.len()..range.start + text.len());
        self.ensure_cursor_visible = true;
        self.changed(cx);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range_utf16);
        let line_height = px(self.line_height);
        let start = self.position_for_index(range.start, line_height);
        let end = self.position_for_index(range.end, line_height);
        Some(Bounds::from_corners(
            point(
                bounds.left() + start.x,
                bounds.top() + start.y - self.scroll_y,
            ),
            point(
                bounds.left() + end.x,
                bounds.top() + end.y + line_height - self.scroll_y,
            ),
        ))
    }

    fn character_index_for_point(
        &mut self,
        screen_point: Point<Pixels>,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let bounds = self.last_bounds?;
        let local = screen_point.relative_to(&bounds.origin);
        let index = self.index_for_position(
            point(local.x, local.y + self.scroll_y),
            px(self.line_height),
        );
        Some(self.offset_to_utf16(index.min(self.text.len())))
    }
}

impl Focusable for TeamTextArea {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TeamTextArea {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus_handle.clone();
        let theme = self.theme;
        div()
            .id(self.id.clone())
            .track_focus(&focus)
            .cursor(if self.enabled {
                CursorStyle::IBeam
            } else {
                CursorStyle::Arrow
            })
            .flex()
            .when(self.framed, |field| {
                field
                    .w(px(self.width))
                    .rounded(px(5.))
                    .border_1()
                    .border_color(rgb(self.border))
                    .bg(self.background)
            })
            .when(!self.framed, |field| field.w_full())
            .h(px(self.height))
            .px(px(self.horizontal_padding))
            .py(px(self.vertical_padding))
            .overflow_hidden()
            .text_size(px(self.font_size))
            .line_height(px(self.line_height))
            .text_color(rgb(theme.text))
            .when_some(self.code.as_ref(), |field, code| {
                field
                    .font_family(if cfg!(target_os = "macos") {
                        "Menlo"
                    } else {
                        "monospace"
                    })
                    .text_color(theme.color(if code.outgoing {
                        "messageOutgoingText"
                    } else {
                        "messageIncomingText"
                    }))
            })
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_scroll_wheel(cx.listener(Self::on_scroll))
            .on_key_down(cx.listener(Self::key_down))
            .child(TeamTextAreaElement { input: cx.entity() })
    }
}

struct TeamTextAreaElement {
    input: Entity<TeamTextArea>,
}

struct TeamTextAreaPrepaint {
    paragraphs: Vec<ParagraphLayout>,
    selection: Vec<PaintQuad>,
    cursor: Option<PaintQuad>,
    line_height: Pixels,
}

impl Element for TeamTextAreaElement {
    type RequestLayoutState = ();
    type PrepaintState = TeamTextAreaPrepaint;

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
            cursor,
            ensure_cursor_visible,
            focused,
            hide_placeholder_on_focus,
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
                input.ensure_cursor_visible,
                input.enabled && input.focus_handle.is_focused(window),
                input.hide_placeholder_on_focus,
            )
        };
        let style = window.text_style();
        let (display, text_color) = if text.is_empty() && !(focused && hide_placeholder_on_focus) {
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
            color: text_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let code = self.input.read(cx).code.as_ref();
        let runs = if let Some(code) = code.filter(|code| !code.spans.is_empty()) {
            let mut runs = Vec::with_capacity(code.spans.len() * 2 + 1);
            let mut offset = 0;
            for (range, category) in &code.spans {
                if range.start > offset {
                    runs.push(TextRun {
                        len: range.start - offset,
                        ..run.clone()
                    });
                }
                let mut span = TextRun {
                    len: range.len(),
                    ..run.clone()
                };
                span.color = match category {
                    1 => rgb(theme.brand_bright).into(),
                    2 => {
                        span.font.weight = gpui::FontWeight::SEMIBOLD;
                        text_color
                    }
                    3 => theme.color("good").into(),
                    4 => theme.color("warning").into(),
                    5 => rgb(theme.muted).into(),
                    6 => {
                        span.font.style = gpui::FontStyle::Italic;
                        rgb(theme.muted).into()
                    }
                    _ => text_color,
                };
                runs.push(span);
                offset = range.end;
            }
            if offset < display.len() {
                runs.push(TextRun {
                    len: display.len() - offset,
                    ..run
                });
            }
            runs
        } else if let Some(marked) = marked.as_ref() {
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
            .collect::<Vec<_>>()
        } else {
            vec![run]
        };
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = px(self.input.read(cx).line_height);
        let shaped = window
            .text_system()
            .shape_text(
                display,
                font_size,
                &runs,
                code.is_none().then_some(bounds.size.width),
                None,
            )
            .unwrap_or_default();
        let mut start = 0;
        let mut top = px(0.);
        let paragraphs = shaped
            .into_iter()
            .map(|line| {
                let end = start + line.len();
                let height = line.size(line_height).height;
                let paragraph = ParagraphLayout {
                    start,
                    end,
                    top,
                    line: Arc::new(line),
                };
                top += height;
                start = end + 1;
                paragraph
            })
            .collect::<Vec<_>>();
        let cursor_position = position_in_paragraphs(&paragraphs, cursor, line_height);
        let total_height = paragraphs.last().map_or(bounds.size.height, |paragraph| {
            paragraph.top + paragraph.line.size(line_height).height
        });
        let mut scroll_y = self.input.read(cx).scroll_y;
        if ensure_cursor_visible && cursor_position.y < scroll_y + px(2.) {
            scroll_y = if cursor_position.y > px(2.) {
                cursor_position.y - px(2.)
            } else {
                px(0.)
            };
        } else if ensure_cursor_visible
            && cursor_position.y > scroll_y + bounds.size.height - line_height
        {
            scroll_y = cursor_position.y - bounds.size.height + line_height;
        }
        let max_scroll = if total_height > bounds.size.height {
            total_height - bounds.size.height
        } else {
            px(0.)
        };
        if scroll_y > max_scroll {
            scroll_y = max_scroll;
        }
        if scroll_y < px(0.) {
            scroll_y = px(0.);
        }
        let selection_rects = selection_rects(
            &paragraphs,
            selection.clone(),
            line_height,
            bounds,
            scroll_y,
            rgba((theme.brand_bright << 8) | 0x55),
        );
        let cursor_quad = (selection.is_empty() && focused).then(|| {
            fill(
                Bounds::new(
                    point(
                        bounds.left() + cursor_position.x,
                        bounds.top() + cursor_position.y - scroll_y,
                    ),
                    size(px(1.5), line_height),
                ),
                rgba((theme.brand_bright << 8) | 0xff),
            )
        });
        let _ = self.input.update(cx, |input, _| {
            input.paragraphs = paragraphs.clone();
            input.last_bounds = Some(bounds);
            input.scroll_y = scroll_y;
            input.ensure_cursor_visible = false;
        });
        TeamTextAreaPrepaint {
            paragraphs,
            selection: selection_rects,
            cursor: cursor_quad,
            line_height,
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
        let (focus, scroll_y) = {
            let input = self.input.read(cx);
            (input.focus_handle.clone(), input.scroll_y)
        };
        if self.input.read(cx).enabled {
            window.handle_input(
                &focus,
                ElementInputHandler::new(bounds, self.input.clone()),
                cx,
            );
        }
        for selection in prepaint.selection.drain(..) {
            window.paint_quad(selection);
        }
        for paragraph in &prepaint.paragraphs {
            let origin = point(bounds.left(), bounds.top() + paragraph.top - scroll_y);
            let _ = paragraph.line.paint(
                origin,
                prepaint.line_height,
                TextAlign::Left,
                Some(bounds),
                window,
                cx,
            );
        }
        if let Some(cursor) = prepaint.cursor.take() {
            window.paint_quad(cursor);
        }
    }
}

fn position_in_paragraphs(
    paragraphs: &[ParagraphLayout],
    index: usize,
    line_height: Pixels,
) -> Point<Pixels> {
    let Some(paragraph) = paragraphs
        .iter()
        .find(|paragraph| index <= paragraph.end)
        .or_else(|| paragraphs.last())
    else {
        return point(px(0.), px(0.));
    };
    let local = index
        .saturating_sub(paragraph.start)
        .min(paragraph.line.len());
    let position = paragraph
        .line
        .position_for_index(local, line_height)
        .unwrap_or_else(|| point(px(0.), px(0.)));
    point(position.x, paragraph.top + position.y)
}

fn selection_rects(
    paragraphs: &[ParagraphLayout],
    selection: Range<usize>,
    line_height: Pixels,
    bounds: Bounds<Pixels>,
    scroll_y: Pixels,
    selection_color: gpui::Rgba,
) -> Vec<PaintQuad> {
    if selection.is_empty() {
        return Vec::new();
    }
    let mut quads = Vec::new();
    for paragraph in paragraphs {
        let start = selection.start.max(paragraph.start);
        let end = selection.end.min(paragraph.end);
        if start < end {
            for (byte_index, character) in paragraph.line.text.char_indices() {
                let char_start = paragraph.start + byte_index;
                let char_end = char_start + character.len_utf8();
                if char_end <= start || char_start >= end {
                    continue;
                }
                let first = paragraph
                    .line
                    .position_for_index(byte_index, line_height)
                    .unwrap_or_else(|| point(px(0.), px(0.)));
                let second = paragraph
                    .line
                    .position_for_index(byte_index + character.len_utf8(), line_height)
                    .unwrap_or(first);
                if first.y == second.y {
                    quads.push(fill(
                        Bounds::new(
                            point(
                                bounds.left() + first.x.min(second.x),
                                bounds.top() + paragraph.top + first.y - scroll_y,
                            ),
                            size((second.x - first.x).abs().max(px(1.)), line_height),
                        ),
                        selection_color,
                    ));
                } else {
                    quads.push(fill(
                        Bounds::new(
                            point(
                                bounds.left() + first.x,
                                bounds.top() + paragraph.top + first.y - scroll_y,
                            ),
                            size(
                                (bounds.right() - bounds.left() - first.x).max(px(1.)),
                                line_height,
                            ),
                        ),
                        selection_color,
                    ));
                    quads.push(fill(
                        Bounds::new(
                            point(
                                bounds.left(),
                                bounds.top() + paragraph.top + second.y - scroll_y,
                            ),
                            size(second.x.max(px(1.)), line_height),
                        ),
                        selection_color,
                    ));
                }
            }
        }
        if selection.start <= paragraph.end && selection.end > paragraph.end {
            let position = paragraph
                .line
                .position_for_index(paragraph.line.len(), line_height)
                .unwrap_or_else(|| point(px(0.), px(0.)));
            quads.push(fill(
                Bounds::new(
                    point(
                        bounds.left() + position.x,
                        bounds.top() + paragraph.top + position.y - scroll_y,
                    ),
                    size(px(4.), line_height),
                ),
                selection_color,
            ));
        }
    }
    quads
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
        if utf16 + character.len_utf16() > offset {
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
