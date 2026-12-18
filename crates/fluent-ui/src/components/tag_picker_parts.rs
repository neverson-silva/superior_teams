//! Slot components for an editable, multi-select Fluent TagPicker.

use gpui::prelude::*;
use gpui::{
    App, Autocapitalize, Bounds, ClipboardItem, Context, ElementId, ElementInputHandler,
    EntityInputHandler, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Render, SharedString, TextInputAction, TextInputConfiguration,
    TextRun, UTF16Selection, Window, canvas, div, point, px, size,
};
use std::ops::Range;

use crate::{ResolvedTheme, foundations::Spacing};

type OpenListener = dyn Fn(bool, &mut Window, &mut App) + 'static;
type ChangeListener = dyn FnMut(&str, &mut Window, &mut App) + 'static;

/// Primary button that opens or closes a TagPicker listbox.
pub struct TagPickerButton {
    id: ElementId,
    label: SharedString,
    open: bool,
    disabled: bool,
    theme: ResolvedTheme,
    on_open_change: Option<Box<OpenListener>>,
}
impl TagPickerButton {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            open: false,
            disabled: false,
            theme,
            on_open_change: None,
        }
    }
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn on_open_change(
        mut self,
        listener: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_change = Some(Box::new(listener));
        self
    }
    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let mut button = div()
            .id(self.id)
            .role(gpui::Role::Button)
            .aria_label(self.label)
            .aria_expanded(self.open)
            .focusable()
            .tab_stop(!self.disabled)
            .w(px(32.0))
            .h(px(32.0))
            .rounded_md()
            .text_color(if self.disabled {
                self.theme.colors.foreground_disabled.to_gpui()
            } else {
                self.theme.colors.foreground1.to_gpui()
            })
            .child(if self.open { "⌃" } else { "⌄" });
        if !self.disabled {
            if let Some(listener) = self.on_open_change {
                let next = !self.open;
                button = button.on_click(move |_, window, cx| listener(next, window, cx));
            }
        }
        button
    }
}

/// Focusable root that groups selected chips and the editable input.
pub struct TagPickerControl {
    id: ElementId,
    disabled: bool,
    invalid: bool,
    theme: ResolvedTheme,
}
impl TagPickerControl {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            disabled: false,
            invalid: false,
            theme,
        }
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }
    pub fn render(
        self,
        selected_tags: impl IntoElement,
        input: impl IntoElement,
    ) -> gpui::Stateful<gpui::Div> {
        let border = if self.invalid {
            self.theme.colors.danger_foreground
        } else if self.disabled {
            self.theme.colors.stroke2
        } else {
            self.theme.colors.stroke1
        };
        div()
            .id(self.id)
            .role(gpui::Role::Group)
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(Spacing::XS))
            .min_h(px(40.0))
            .w_full()
            .px(px(Spacing::SMALL))
            .py(px(Spacing::XS))
            .rounded_md()
            .border_1()
            .border_color(border.to_gpui())
            .bg(if self.disabled {
                self.theme.colors.background2.to_gpui()
            } else {
                self.theme.colors.background1.to_gpui()
            })
            .child(selected_tags)
            .child(input)
    }
}

/// Named group of TagPicker options.
pub struct TagPickerGroup {
    id: ElementId,
    label: SharedString,
    theme: ResolvedTheme,
}
impl TagPickerGroup {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            theme,
        }
    }
    pub fn render(self, options: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        div()
            .id(self.id)
            .role(gpui::Role::Group)
            .aria_label(self.label.clone())
            .flex()
            .flex_col()
            .py(px(Spacing::XXS))
            .child(
                div()
                    .px(px(Spacing::SMALL))
                    .py(px(Spacing::XXS))
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(self.theme.colors.foreground2.to_gpui())
                    .child(self.label),
            )
            .child(options)
    }
}

/// Text editor dedicated to TagPicker query text, including cursor editing and
/// keyboard deletion. Chip selection/removal is owned by the parent picker.
pub struct TagPickerInput {
    id: ElementId,
    label: SharedString,
    value: String,
    controlled: bool,
    cursor: usize,
    selection: Option<Range<usize>>,
    selection_anchor: Option<usize>,
    marked_range: Option<Range<usize>>,
    last_input_bounds: Option<Bounds<Pixels>>,
    is_selecting_text: bool,
    placeholder: SharedString,
    disabled: bool,
    read_only: bool,
    clearable: bool,
    theme: ResolvedTheme,
    focus_handle: Option<FocusHandle>,
    on_change: Option<Box<ChangeListener>>,
    on_submit: Option<Box<ChangeListener>>,
    on_backspace: Option<Box<dyn FnMut(&mut Window, &mut App) + 'static>>,
}

impl TagPickerInput {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            label: "Search options".into(),
            value: String::new(),
            controlled: false,
            cursor: 0,
            selection: None,
            selection_anchor: None,
            marked_range: None,
            last_input_bounds: None,
            is_selecting_text: false,
            placeholder: SharedString::default(),
            disabled: false,
            read_only: false,
            clearable: false,
            theme,
            focus_handle: None,
            on_change: None,
            on_submit: None,
            on_backspace: None,
        }
    }
    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.set_value(value);
        self
    }
    pub fn default_value(mut self, value: impl Into<String>) -> Self {
        self.value = value.into();
        self.cursor = self.value.len();
        self.selection = None;
        self.selection_anchor = None;
        self.marked_range = None;
        self.controlled = false;
        self
    }
    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }
    pub fn set_value(&mut self, value: impl Into<String>) {
        self.value = value.into();
        self.cursor = self.value.len();
        self.selection = None;
        self.selection_anchor = None;
        self.marked_range = None;
        self.is_selecting_text = false;
        self.controlled = true;
    }
    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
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
    pub fn clearable(mut self, clearable: bool) -> Self {
        self.clearable = clearable;
        self
    }
    pub fn on_change(
        mut self,
        listener: impl FnMut(&str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Box::new(listener));
        self
    }
    pub fn on_submit(
        mut self,
        listener: impl FnMut(&str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_submit = Some(Box::new(listener));
        self
    }
    pub fn on_backspace(mut self, listener: impl FnMut(&mut Window, &mut App) + 'static) -> Self {
        self.on_backspace = Some(Box::new(listener));
        self
    }

    fn change(&mut self, next: String, window: &mut Window, cx: &mut Context<Self>) {
        self.cursor = floor_boundary(&next, self.cursor.min(next.len()));
        self.selection = None;
        self.selection_anchor = None;
        self.marked_range = None;
        if !self.controlled {
            self.value = next.clone();
        }
        if let Some(listener) = &mut self.on_change {
            listener(&next, window, cx);
        }
        cx.notify();
    }

    fn selected_range(&self) -> Range<usize> {
        self.selection.clone().unwrap_or(self.cursor..self.cursor)
    }

    fn replace_selection(&mut self, inserted: &str, window: &mut Window, cx: &mut Context<Self>) {
        let range = self.selected_range();
        let mut next = self.value.clone();
        next.replace_range(range.clone(), inserted);
        self.cursor = range.start + inserted.len();
        self.selection = None;
        self.selection_anchor = None;
        self.change(next, window, cx);
    }

    fn move_cursor(&mut self, target: usize, extend: bool, cx: &mut Context<Self>) {
        let target = floor_boundary(&self.value, target);
        if extend {
            let anchor = *self.selection_anchor.get_or_insert(self.cursor);
            self.selection = Some(anchor.min(target)..anchor.max(target));
        } else {
            self.selection = None;
            self.selection_anchor = None;
        }
        self.cursor = target;
        self.marked_range = None;
        cx.notify();
    }

    fn apply_native_edit(
        &mut self,
        range_utf16: Option<Range<usize>>,
        inserted_text: &str,
        marked: bool,
        marked_selection_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled || self.read_only {
            return;
        }
        let range = range_utf16
            .as_ref()
            .map(|range| {
                part_utf16_to_byte(&self.value, range.start)
                    ..part_utf16_to_byte(&self.value, range.end)
            })
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range());
        let insertion = inserted_text.replace(['\r', '\n'], " ");
        let end = range.start + insertion.len();
        let mut next = self.value.clone();
        next.replace_range(range.clone(), &insertion);
        self.cursor = end.min(next.len());
        self.selection = None;
        self.selection_anchor = None;
        let marked_range = (marked && !insertion.is_empty()).then_some(range.start..end);
        let mut composition_selection = None;
        if let Some(selected) = marked_selection_utf16 {
            let anchor = range.start + part_utf16_to_byte(&insertion, selected.start);
            let head = range.start + part_utf16_to_byte(&insertion, selected.end);
            self.cursor = head.min(next.len());
            if anchor != head {
                composition_selection = Some((anchor, head));
            }
        }
        self.change(next, window, cx);
        self.marked_range = marked_range;
        if let Some((anchor, head)) = composition_selection {
            self.selection = Some(anchor.min(head)..anchor.max(head));
            self.selection_anchor = Some(anchor);
        }
        if let Some(handle) = &self.focus_handle {
            window.notify_text_input_changed(handle);
            window.notify_text_selection_changed(handle);
        }
    }

    fn accepts_text_input(&self) -> bool {
        !self.disabled && !self.read_only
    }

    fn handle_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled {
            return;
        }
        let key = event.keystroke.key.to_ascii_lowercase();
        let modifiers = event.keystroke.modifiers;
        let secondary = modifiers.control || modifiers.platform;
        if secondary && key == "a" {
            cx.stop_propagation();
            self.selection = Some(0..self.value.len());
            self.selection_anchor = Some(0);
            self.cursor = self.value.len();
            cx.notify();
            return;
        }
        if secondary && key == "c" {
            cx.stop_propagation();
            let range = self.selected_range();
            if range.start < range.end {
                cx.write_to_clipboard(ClipboardItem::new_string(self.value[range].to_owned()));
            }
            return;
        }
        if secondary && key == "x" {
            cx.stop_propagation();
            let range = self.selected_range();
            if range.start < range.end {
                cx.write_to_clipboard(ClipboardItem::new_string(
                    self.value[range.clone()].to_owned(),
                ));
                if !self.read_only {
                    self.selection = Some(range);
                    self.replace_selection("", window, cx);
                }
            }
            return;
        }
        if secondary && key == "v" {
            cx.stop_propagation();
            if !self.read_only
                && let Some(text) = cx.read_from_clipboard().and_then(|item| item.text())
            {
                self.replace_selection(&text, window, cx);
            }
            return;
        }
        match key.as_str() {
            "arrowleft" => {
                cx.stop_propagation();
                let range = self.selected_range();
                let target = if !modifiers.shift && range.start < range.end {
                    range.start
                } else {
                    previous_boundary(&self.value, self.cursor)
                };
                self.move_cursor(target, modifiers.shift, cx);
            }
            "arrowright" => {
                cx.stop_propagation();
                let range = self.selected_range();
                let target = if !modifiers.shift && range.start < range.end {
                    range.end
                } else {
                    next_boundary(&self.value, self.cursor)
                };
                self.move_cursor(target, modifiers.shift, cx);
            }
            "home" => {
                cx.stop_propagation();
                self.move_cursor(0, modifiers.shift, cx);
            }
            "end" => {
                cx.stop_propagation();
                self.move_cursor(self.value.len(), modifiers.shift, cx);
            }
            "backspace" if !self.read_only => {
                cx.stop_propagation();
                let range = self.selected_range();
                if range.start < range.end {
                    self.replace_selection("", window, cx);
                } else if self.cursor > 0 {
                    let start = previous_boundary(&self.value, self.cursor);
                    self.selection = Some(start..self.cursor);
                    self.replace_selection("", window, cx);
                } else if self.value.is_empty() {
                    if let Some(listener) = &mut self.on_backspace {
                        listener(window, cx);
                    }
                }
            }
            "delete" if !self.read_only => {
                cx.stop_propagation();
                let range = self.selected_range();
                if range.start < range.end {
                    self.replace_selection("", window, cx);
                } else if self.cursor < self.value.len() {
                    let end = next_boundary(&self.value, self.cursor);
                    self.selection = Some(self.cursor..end);
                    self.replace_selection("", window, cx);
                }
            }
            "enter" => {
                cx.stop_propagation();
                if let Some(listener) = &mut self.on_submit {
                    listener(&self.value, window, cx);
                }
            }
            _ => {}
        }
    }
}

impl EntityInputHandler for TagPickerInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = part_utf16_to_byte(&self.value, range_utf16.start)
            ..part_utf16_to_byte(&self.value, range_utf16.end);
        adjusted_range.replace(part_byte_range_to_utf16(&self.value, &range));
        Some(self.value[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let range = self.selected_range();
        Some(UTF16Selection {
            range: part_byte_range_to_utf16(&self.value, &range),
            reversed: !range.is_empty() && self.cursor == range.start,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| part_byte_range_to_utf16(&self.value, range))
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
        let start = part_utf16_to_byte(&self.value, range_utf16.start);
        let end = part_utf16_to_byte(&self.value, range_utf16.end);
        let line = shape_tag_input(&self.value, window);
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
        screen_point: Point<Pixels>,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let bounds = self.last_input_bounds?;
        let local = bounds.localize(&screen_point)?;
        Some(byte_to_part_utf16(
            &self.value,
            shape_tag_input(&self.value, window).closest_index_for_x(local.x),
        ))
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let start = part_utf16_to_byte(&self.value, range_utf16.start);
        let end = part_utf16_to_byte(&self.value, range_utf16.end);
        self.cursor = end;
        self.selection = (start < end).then_some(start..end);
        self.selection_anchor = (start < end).then_some(start);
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
        Some(self.value.encode_utf16().count())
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
            autocapitalize: Autocapitalize::Sentences,
            suggestions: true,
            input_action: TextInputAction::Search,
        }
    }
}

fn shape_tag_input(text: &str, window: &mut Window) -> gpui::ShapedLine {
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

fn part_utf16_to_byte(text: &str, offset: usize) -> usize {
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

fn byte_to_part_utf16(text: &str, offset: usize) -> usize {
    text[..floor_boundary(text, offset.min(text.len()))]
        .encode_utf16()
        .count()
}

fn part_byte_range_to_utf16(text: &str, range: &Range<usize>) -> Range<usize> {
    byte_to_part_utf16(text, range.start)..byte_to_part_utf16(text, range.end)
}

fn cursor_for_tag_input(
    text: &str,
    bounds: Bounds<Pixels>,
    screen_point: Point<Pixels>,
    window: &mut Window,
) -> usize {
    let local = bounds
        .localize(&screen_point)
        .unwrap_or_else(|| point((screen_point.x - bounds.left()).max(px(0.0)), px(0.0)));
    floor_boundary(
        text,
        shape_tag_input(text, window).closest_index_for_x(local.x),
    )
}

impl Render for TagPickerInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self
            .focus_handle
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let selected = self.selected_range();
        let has_focus = focus.is_focused(window);
        let show_caret = has_focus && !self.disabled;
        let marked = self.marked_range.as_ref().map(|range| {
            floor_boundary(&self.value, range.start)
                ..floor_boundary(&self.value, range.end.min(self.value.len()))
        });
        let mut boundaries = vec![0, self.value.len()];
        if selected.start < selected.end {
            boundaries.extend([selected.start, selected.end]);
        }
        if let Some(range) = &marked {
            boundaries.extend([range.start, range.end]);
        }
        if show_caret {
            boundaries.push(self.cursor);
        }
        boundaries.sort_unstable();
        boundaries.dedup();
        let mut displayed = div().flex().items_center().text_size(px(14.0));
        if self.value.is_empty() {
            if show_caret {
                displayed = displayed.child(
                    div()
                        .text_color(self.theme.colors.focus_stroke.to_gpui())
                        .child("│"),
                );
            }
            displayed = displayed
                .text_color(self.theme.colors.foreground2.to_gpui())
                .child(self.placeholder.clone());
        } else {
            for (index, boundary) in boundaries.iter().copied().enumerate() {
                if show_caret && boundary == self.cursor {
                    displayed = displayed.child(
                        div()
                            .text_color(self.theme.colors.focus_stroke.to_gpui())
                            .child("│"),
                    );
                }
                let Some(next) = boundaries.get(index + 1).copied() else {
                    continue;
                };
                if next == boundary {
                    continue;
                }
                let mut segment = div().child(self.value[boundary..next].to_owned());
                if selected.start < selected.end && boundary < selected.end && next > selected.start
                {
                    segment = segment
                        .bg(self.theme.colors.focus_stroke.to_gpui())
                        .text_color(self.theme.colors.foreground1.to_gpui());
                }
                if marked
                    .as_ref()
                    .is_some_and(|range| boundary < range.end && next > range.start)
                {
                    segment = segment.underline();
                }
                displayed = displayed.child(segment);
            }
            displayed = displayed.text_color(self.theme.colors.foreground1.to_gpui());
        }
        if self.disabled {
            displayed = displayed.text_color(self.theme.colors.foreground_disabled.to_gpui());
        }
        let mut input_contents = div().relative().flex_1().min_w(px(0.0)).child(displayed);
        if !self.disabled {
            let bounds_entity = cx.entity().clone();
            let input_entity = bounds_entity.clone();
            let input_focus = focus.clone();
            let pointer_focus = input_focus.clone();
            input_contents = input_contents.child(
                canvas(
                    move |bounds, window, cx| {
                        let down_entity = bounds_entity.clone();
                        let down_focus = pointer_focus.clone();
                        window.on_mouse_event(move |event: &MouseDownEvent, _, window, cx| {
                            if event.button != MouseButton::Left
                                || !bounds.contains(&event.position)
                            {
                                return;
                            }
                            window.focus(&down_focus, cx);
                            let point = event.position;
                            down_entity.update(cx, |this, cx| {
                                this.cursor =
                                    cursor_for_tag_input(&this.value, bounds, point, window);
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
                                let offset =
                                    cursor_for_tag_input(&this.value, bounds, point, window);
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
                            &input_focus,
                            ElementInputHandler::new(bounds, input_entity.clone()),
                            cx,
                        );
                    },
                )
                .absolute()
                .inset_0(),
            );
        }
        let field = div()
            .id(format!("{}-field", self.id))
            .role(gpui::Role::TextInput)
            .aria_label(self.label.clone())
            .when(!self.disabled, |field| {
                field.focusable().track_focus(&focus).tab_stop(true)
            })
            .when(self.disabled, |field| field.tab_stop(false))
            .min_w(px(80.0))
            .flex_1()
            .px(px(Spacing::XS))
            .text_size(px(14.0))
            .text_color(if self.disabled {
                self.theme.colors.foreground_disabled.to_gpui()
            } else if self.value.is_empty() {
                self.theme.colors.foreground2.to_gpui()
            } else {
                self.theme.colors.foreground1.to_gpui()
            })
            .child(input_contents)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.handle_key(event, window, cx);
                if let Some(handle) = &this.focus_handle {
                    window.notify_text_input_changed(handle);
                    window.notify_text_selection_changed(handle);
                }
            }));
        let mut control = div()
            .id(self.id.clone())
            .role(gpui::Role::Group)
            .flex()
            .items_center()
            .flex_1()
            .child(field);
        if self.clearable && !self.value.is_empty() && !self.disabled && !self.read_only {
            let clear = div()
                .id(format!("{}-clear", self.id))
                .role(gpui::Role::Button)
                .aria_label("Clear query")
                .focusable()
                .tab_stop(true)
                .px(px(Spacing::XS))
                .text_color(self.theme.colors.foreground2.to_gpui())
                .child("×")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.cursor = 0;
                    this.change(String::new(), window, cx);
                }));
            control = control.child(clear);
        }
        control
    }
}

/// Open or closed listbox that contains TagPicker options.
pub struct TagPickerList {
    id: ElementId,
    label: SharedString,
    open: bool,
    theme: ResolvedTheme,
}
impl TagPickerList {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            open: false,
            theme,
        }
    }
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }
    pub fn render(self, options: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        div()
            .id(self.id)
            .role(gpui::Role::ListBox)
            .aria_label(self.label)
            .when(self.open, |list| {
                list.flex()
                    .flex_col()
                    .max_h(px(320.0))
                    .overflow_y_scroll()
                    .p(px(Spacing::XXS))
                    .rounded_md()
                    .border_1()
                    .border_color(self.theme.colors.stroke2.to_gpui())
                    .bg(self.theme.colors.background1.to_gpui())
                    .shadow_md()
                    .child(options)
            })
    }
}

/// Labeled option category within the TagPicker list.
pub struct TagPickerOptionGroup {
    id: ElementId,
    label: SharedString,
    theme: ResolvedTheme,
}
impl TagPickerOptionGroup {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            theme,
        }
    }
    pub fn render(self, options: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        div()
            .id(self.id)
            .role(gpui::Role::Group)
            .aria_label(self.label.clone())
            .flex()
            .flex_col()
            .py(px(Spacing::XXS))
            .child(
                div()
                    .px(px(Spacing::SMALL))
                    .py(px(Spacing::XXS))
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(self.theme.colors.foreground2.to_gpui())
                    .child(self.label),
            )
            .child(options)
    }
}

fn previous_boundary(value: &str, cursor: usize) -> usize {
    value
        .char_indices()
        .map(|(index, _)| index)
        .take_while(|index| *index < cursor)
        .last()
        .unwrap_or(0)
}
fn floor_boundary(value: &str, mut index: usize) -> usize {
    index = index.min(value.len());
    while !value.is_char_boundary(index) {
        index -= 1;
    }
    index
}
fn next_boundary(value: &str, cursor: usize) -> usize {
    value
        .char_indices()
        .map(|(index, _)| index)
        .find(|index| *index > cursor)
        .unwrap_or(value.len())
}

#[allow(dead_code)]
fn _selection_range(cursor: usize) -> Range<usize> {
    cursor..cursor
}
