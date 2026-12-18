//! Fluent Tag, InteractionTag, and TagGroup anatomy and selection behavior.

use gpui::prelude::*;
use gpui::{
    Anchor, App, Autocapitalize, Bounds, ClickEvent, ClipboardItem, Context, ElementId,
    ElementInputHandler, EntityInputHandler, FocusHandle, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, SharedString,
    TextInputAction, TextInputConfiguration, TextRun, UTF16Selection, Window, anchored, canvas,
    deferred, div, point, px, size,
};
use std::collections::HashMap;
use std::ops::Range;

use crate::{Color, ResolvedTheme, foundations::Spacing};

type SelectListener = dyn FnMut(&str, bool, &mut Window, &mut App) + 'static;
type DismissListener = dyn FnMut(&str, &mut Window, &mut App) + 'static;
type TagPickerOpenListener = dyn FnMut(bool, &mut Window, &mut App) + 'static;
type TagPickerSelectionListener = dyn FnMut(&[String], &mut Window, &mut App) + 'static;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TagAppearance {
    #[default]
    Filled,
    Outline,
    Brand,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TagShape {
    #[default]
    Rounded,
    Circular,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TagSize {
    ExtraSmall,
    Small,
    #[default]
    Medium,
}

fn tag_metrics(size: TagSize) -> (f32, f32, f32) {
    match size {
        TagSize::ExtraSmall => (20.0, 10.0, 6.0),
        TagSize::Small => (24.0, 12.0, 8.0),
        TagSize::Medium => (28.0, 14.0, 10.0),
    }
}

fn tag_colors(
    theme: ResolvedTheme,
    appearance: TagAppearance,
    selected: bool,
    disabled: bool,
) -> (Color, Color, Color) {
    let c = theme.colors;
    if disabled {
        return (c.background2, c.foreground_disabled, c.stroke1);
    }
    match appearance {
        TagAppearance::Filled => (
            if selected {
                c.background1_selected
            } else {
                c.background3
            },
            c.foreground1,
            if selected {
                c.stroke_accessible
            } else {
                c.background3
            },
        ),
        TagAppearance::Outline => (
            if selected {
                c.background2
            } else {
                Color::TRANSPARENT
            },
            c.foreground1,
            if selected {
                c.stroke_accessible
            } else {
                c.stroke1
            },
        ),
        TagAppearance::Brand => (
            c.brand_background,
            c.foreground_on_brand,
            c.brand_background,
        ),
    }
}

/// Non-interactive Tag with optional secondary text, icon, and dismiss slot.
pub struct Tag {
    id: ElementId,
    label: SharedString,
    secondary_text: Option<SharedString>,
    value: Option<String>,
    appearance: TagAppearance,
    shape: TagShape,
    size: TagSize,
    disabled: bool,
    selected: bool,
    dismissible: bool,
    media: Option<SharedString>,
    icon: Option<SharedString>,
    theme: ResolvedTheme,
    on_dismiss: Option<Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
}

impl Tag {
    pub const KIND: super::ComponentKind = super::ComponentKind::Tag;

    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            secondary_text: None,
            value: None,
            appearance: TagAppearance::Filled,
            shape: TagShape::Rounded,
            size: TagSize::Medium,
            disabled: false,
            selected: false,
            dismissible: false,
            media: None,
            icon: None,
            theme,
            on_dismiss: None,
        }
    }

    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.value = Some(value.into());
        self
    }

    pub fn secondary_text(mut self, text: impl Into<SharedString>) -> Self {
        self.secondary_text = Some(text.into());
        self
    }

    pub fn appearance(mut self, appearance: TagAppearance) -> Self {
        self.appearance = appearance;
        self
    }

    pub fn shape(mut self, shape: TagShape) -> Self {
        self.shape = shape;
        self
    }

    pub fn size(mut self, size: TagSize) -> Self {
        self.size = size;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn dismissible(mut self, dismissible: bool) -> Self {
        self.dismissible = dismissible;
        self
    }

    pub fn media(mut self, media: impl Into<SharedString>) -> Self {
        self.media = Some(media.into());
        self
    }

    pub fn icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn on_dismiss(
        mut self,
        listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_dismiss = Some(Box::new(listener));
        self
    }

    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let (height, font, padding) = tag_metrics(self.size);
        let (background, foreground, border) =
            tag_colors(self.theme, self.appearance, self.selected, self.disabled);
        let mut root = div()
            .id(self.id)
            .role(gpui::Role::Group)
            .flex()
            .items_center()
            .gap(px(Spacing::XS))
            .h(px(height))
            .px(px(padding))
            .border_1()
            .border_color(border.to_gpui())
            .bg(background.to_gpui())
            .text_color(foreground.to_gpui())
            .text_size(px(font));
        root = if self.shape == TagShape::Circular {
            root.rounded_full()
        } else {
            root.rounded_md()
        };
        if let Some(media) = self.media {
            root = root.child(
                div()
                    .size(px(height - 4.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(self.theme.colors.background1.to_gpui())
                    .child(media),
            );
        }
        if let Some(icon) = self.icon {
            root = root.child(div().child(icon));
        }
        root = root.child(self.label);
        if let Some(secondary) = self.secondary_text {
            root = root.child(
                div()
                    .text_size(px((font - 1.0).max(9.0)))
                    .text_color(self.theme.colors.foreground2.to_gpui())
                    .child(secondary),
            );
        }
        if self.dismissible {
            let mut dismiss = div()
                .id("tag-dismiss")
                .role(gpui::Role::Button)
                .aria_label(format!("Remove {}", self.value.unwrap_or_default()))
                .size(px(height - 4.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .text_size(px(font))
                .child("×");
            if !self.disabled {
                if let Some(listener) = self.on_dismiss {
                    dismiss = dismiss.on_click(listener);
                }
                dismiss = dismiss.focusable().tab_stop(true);
            }
            root = root.child(dismiss);
        }
        if self.disabled {
            root = root.opacity(0.65);
        }
        root
    }
}

/// Selectable tag presented as a button.
pub struct InteractionTag {
    id: ElementId,
    value: String,
    label: SharedString,
    appearance: TagAppearance,
    shape: TagShape,
    size: TagSize,
    selected: Option<bool>,
    current_selected: bool,
    disabled: bool,
    theme: ResolvedTheme,
    on_select: Option<Box<SelectListener>>,
}

impl InteractionTag {
    pub const KIND: super::ComponentKind = super::ComponentKind::InteractionTag;

    pub fn new(
        id: impl Into<ElementId>,
        value: impl Into<String>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            value: value.into(),
            label: label.into(),
            appearance: TagAppearance::Filled,
            shape: TagShape::Rounded,
            size: TagSize::Medium,
            selected: None,
            current_selected: false,
            disabled: false,
            theme,
            on_select: None,
        }
    }

    pub fn appearance(mut self, appearance: TagAppearance) -> Self {
        self.appearance = appearance;
        self
    }
    pub fn shape(mut self, shape: TagShape) -> Self {
        self.shape = shape;
        self
    }
    pub fn size(mut self, size: TagSize) -> Self {
        self.size = size;
        self
    }
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = Some(selected);
        self.current_selected = selected;
        self
    }
    pub fn default_selected(mut self, selected: bool) -> Self {
        self.current_selected = selected;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn on_select(
        mut self,
        listener: impl FnMut(&str, bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Box::new(listener));
        self
    }
    fn is_selected(&self) -> bool {
        self.selected.unwrap_or(self.current_selected)
    }
    fn select(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled {
            return;
        }
        let selected = !self.is_selected();
        if self.selected.is_none() {
            self.current_selected = selected;
        }
        if let Some(listener) = &mut self.on_select {
            listener(&self.value, selected, window, cx);
        }
        cx.notify();
    }
}

impl Render for InteractionTag {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = self.is_selected();
        let (height, font, padding) = tag_metrics(self.size);
        let (background, foreground, border) =
            tag_colors(self.theme, self.appearance, selected, self.disabled);
        let mut root = div()
            .id(self.id.clone())
            .role(gpui::Role::Button)
            .aria_label(self.label.clone())
            .aria_selected(selected)
            .flex()
            .items_center()
            .gap(px(Spacing::XS))
            .h(px(height))
            .px(px(padding))
            .rounded(if self.shape == TagShape::Circular {
                px(100.0)
            } else {
                px(6.0)
            })
            .border_1()
            .border_color(border.to_gpui())
            .bg(background.to_gpui())
            .text_color(foreground.to_gpui())
            .text_size(px(font))
            .child(self.label.clone());
        if self.disabled {
            root = root.opacity(0.6);
        } else {
            root = root
                .focusable()
                .tab_stop(true)
                .hover(move |style| {
                    style
                        .border_color(self.theme.colors.stroke_accessible.to_gpui())
                        .bg(self.theme.colors.background2_hover.to_gpui())
                })
                .on_click(cx.listener(|this, _, window, cx| this.select(window, cx)));
        }
        root
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagGroupItem {
    pub value: String,
    pub label: SharedString,
}
impl TagGroupItem {
    pub fn new(value: impl Into<String>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
        }
    }
}

/// Selection and dismissal context for a row or collection of tags.
pub struct TagGroup {
    id: ElementId,
    items: Vec<TagGroupItem>,
    selected_values: Option<Vec<String>>,
    current_selected_values: Vec<String>,
    disabled: bool,
    dismissible: bool,
    appearance: TagAppearance,
    size: TagSize,
    shape: TagShape,
    theme: ResolvedTheme,
    on_select: Option<Box<SelectListener>>,
    on_dismiss: Option<Box<DismissListener>>,
}

impl TagGroup {
    pub const KIND: super::ComponentKind = super::ComponentKind::TagGroup;

    pub fn new(id: impl Into<ElementId>, items: Vec<TagGroupItem>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            items,
            selected_values: None,
            current_selected_values: Vec::new(),
            disabled: false,
            dismissible: false,
            appearance: TagAppearance::Filled,
            size: TagSize::Medium,
            shape: TagShape::Rounded,
            theme,
            on_select: None,
            on_dismiss: None,
        }
    }
    pub fn selected_values(mut self, values: impl IntoIterator<Item = impl Into<String>>) -> Self {
        let values: Vec<String> = values.into_iter().map(Into::into).collect();
        self.current_selected_values = values.clone();
        self.selected_values = Some(values);
        self
    }
    pub fn default_selected_values(
        mut self,
        values: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        self.current_selected_values = values.into_iter().map(Into::into).collect();
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn dismissible(mut self, dismissible: bool) -> Self {
        self.dismissible = dismissible;
        self
    }
    pub fn appearance(mut self, appearance: TagAppearance) -> Self {
        self.appearance = appearance;
        self
    }
    pub fn size(mut self, size: TagSize) -> Self {
        self.size = size;
        self
    }
    pub fn shape(mut self, shape: TagShape) -> Self {
        self.shape = shape;
        self
    }
    pub fn on_tag_select(
        mut self,
        listener: impl FnMut(&str, bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Box::new(listener));
        self
    }
    pub fn on_dismiss(
        mut self,
        listener: impl FnMut(&str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_dismiss = Some(Box::new(listener));
        self
    }
    fn selected(&self) -> &[String] {
        self.selected_values
            .as_deref()
            .unwrap_or(&self.current_selected_values)
    }
    fn toggle(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled {
            return;
        }
        let selected = !self.selected().iter().any(|existing| existing == value);
        if self.selected_values.is_none() {
            if selected {
                self.current_selected_values.push(value.to_owned());
            } else {
                self.current_selected_values
                    .retain(|existing| existing != value);
            }
        }
        if let Some(listener) = &mut self.on_select {
            listener(value, selected, window, cx);
        }
        cx.notify();
    }
    fn dismiss(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled || !self.dismissible || index >= self.items.len() {
            return;
        }
        let value = self.items[index].value.clone();
        self.items.remove(index);
        self.current_selected_values
            .retain(|selected| selected != &value);
        if let Some(listener) = &mut self.on_dismiss {
            listener(&value, window, cx);
        }
        cx.notify();
    }
}

impl Render for TagGroup {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = self.selected().to_vec();
        let mut root = div()
            .id(self.id.clone())
            .role(gpui::Role::List)
            .aria_label("Tags")
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(Spacing::SMALL));
        for index in 0..self.items.len() {
            let item = self.items[index].clone();
            let is_selected = selected.iter().any(|value| value == &item.value);
            let (height, font, padding) = tag_metrics(self.size);
            let (background, foreground, border) =
                tag_colors(self.theme, self.appearance, is_selected, self.disabled);
            let mut tag = div()
                .id(format!("{:?}-tag-{}", self.id, index))
                .role(gpui::Role::ListItem)
                .flex()
                .items_center()
                .gap(px(Spacing::XS))
                .h(px(height))
                .px(px(padding))
                .border_1()
                .border_color(border.to_gpui())
                .bg(background.to_gpui())
                .text_color(foreground.to_gpui())
                .text_size(px(font));
            tag = if self.shape == TagShape::Circular {
                tag.rounded_full()
            } else {
                tag.rounded_md()
            };
            tag = tag.child(item.label.clone());
            if !self.disabled {
                tag = tag.focusable().tab_stop(false).on_click(cx.listener(
                    move |this, _, window, cx| {
                        let value = this.items.get(index).map(|item| item.value.clone());
                        if let Some(value) = value {
                            this.toggle(&value, window, cx);
                        }
                    },
                ));
            }
            if self.dismissible && !self.disabled {
                tag = tag.child(
                    div()
                        .id(format!("{:?}-tag-dismiss-{index}", self.id))
                        .role(gpui::Role::Button)
                        .aria_label(format!("Remove {}", item.label))
                        .px(px(Spacing::XXS))
                        .child("×")
                        .focusable()
                        .tab_stop(false)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.dismiss(index, window, cx)
                        })),
                );
            }
            root = root.child(tag);
        }
        if self.disabled {
            root = root.opacity(0.6);
        }
        root
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagPickerOption {
    pub value: String,
    pub label: SharedString,
    pub secondary_text: Option<SharedString>,
    pub group: Option<SharedString>,
    pub disabled: bool,
}
impl TagPickerOption {
    pub fn new(value: impl Into<String>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            secondary_text: None,
            group: None,
            disabled: false,
        }
    }
    pub fn secondary_text(mut self, text: impl Into<SharedString>) -> Self {
        self.secondary_text = Some(text.into());
        self
    }
    pub fn group(mut self, group: impl Into<SharedString>) -> Self {
        self.group = Some(group.into());
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

/// Multi-select tag picker with searchable options, keyboard movement, and
/// removable selected chips.
pub struct TagPicker {
    id: ElementId,
    label: SharedString,
    placeholder: SharedString,
    options: Vec<TagPickerOption>,
    selected_values: Option<Vec<String>>,
    current_values: Vec<String>,
    query: String,
    cursor: usize,
    selection: Option<Range<usize>>,
    selection_anchor: Option<usize>,
    marked_range: Option<Range<usize>>,
    last_input_bounds: Option<Bounds<Pixels>>,
    faceplate_bounds: Option<Bounds<Pixels>>,
    is_selecting_text: bool,
    focus_handle: Option<FocusHandle>,
    dismiss_focus_handles: HashMap<String, FocusHandle>,
    is_typing: bool,
    active: Option<usize>,
    open: Option<bool>,
    current_open: bool,
    no_popover: bool,
    disabled: bool,
    size: TagSize,
    appearance: TagAppearance,
    theme: ResolvedTheme,
    on_select: Option<Box<SelectListener>>,
    on_dismiss: Option<Box<DismissListener>>,
    on_open_change: Option<Box<TagPickerOpenListener>>,
    on_selection_change: Option<Box<TagPickerSelectionListener>>,
}
impl TagPicker {
    pub const KIND: super::ComponentKind = super::ComponentKind::TagPicker;
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        options: Vec<TagPickerOption>,
        theme: ResolvedTheme,
    ) -> Self {
        let active = (!options.is_empty()).then_some(0);
        Self {
            id: id.into(),
            label: label.into(),
            placeholder: "Select options".into(),
            options,
            selected_values: None,
            current_values: Vec::new(),
            query: String::new(),
            cursor: 0,
            selection: None,
            selection_anchor: None,
            marked_range: None,
            last_input_bounds: None,
            faceplate_bounds: None,
            is_selecting_text: false,
            focus_handle: None,
            dismiss_focus_handles: HashMap::new(),
            is_typing: false,
            active,
            open: None,
            current_open: false,
            no_popover: false,
            disabled: false,
            size: TagSize::Medium,
            appearance: TagAppearance::Filled,
            theme,
            on_select: None,
            on_dismiss: None,
            on_open_change: None,
            on_selection_change: None,
        }
    }
    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }
    pub fn selected_values(mut self, values: impl IntoIterator<Item = impl Into<String>>) -> Self {
        let values = values.into_iter().map(Into::into).collect::<Vec<_>>();
        self.current_values = values.clone();
        self.selected_values = Some(values);
        self
    }
    pub fn default_selected_values(
        mut self,
        values: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        self.current_values = values.into_iter().map(Into::into).collect();
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self.current_open = open;
        self
    }
    pub fn default_open(mut self, open: bool) -> Self {
        self.current_open = open;
        self
    }
    pub fn no_popover(mut self, no_popover: bool) -> Self {
        self.no_popover = no_popover;
        self
    }
    pub fn size(mut self, size: TagSize) -> Self {
        self.size = size;
        self
    }
    pub fn appearance(mut self, appearance: TagAppearance) -> Self {
        self.appearance = appearance;
        self
    }
    pub fn on_option_select(
        mut self,
        listener: impl FnMut(&str, bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Box::new(listener));
        self
    }
    pub fn on_tag_dismiss(
        mut self,
        listener: impl FnMut(&str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_dismiss = Some(Box::new(listener));
        self
    }
    pub fn on_open_change(
        mut self,
        listener: impl FnMut(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_change = Some(Box::new(listener));
        self
    }
    pub fn on_selection_change(
        mut self,
        listener: impl FnMut(&[String], &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_selection_change = Some(Box::new(listener));
        self
    }
    /// Updates a controlled selection from the owning view.
    pub fn set_selected_values(&mut self, values: Vec<String>) {
        self.selected_values = Some(values.clone());
        self.current_values = values;
    }
    fn selected(&self) -> &[String] {
        self.selected_values
            .as_deref()
            .unwrap_or(&self.current_values)
    }
    pub fn set_open(&mut self, open: bool) {
        self.open = Some(open);
        self.current_open = open;
    }
    fn is_open(&self) -> bool {
        self.open.unwrap_or(self.current_open)
    }
    fn change_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let old_open = self.is_open();
        if self.open.is_none() {
            self.current_open = open;
        }
        if old_open != open {
            if let Some(listener) = &mut self.on_open_change {
                listener(open, window, cx);
            }
            cx.notify();
        }
    }
    fn focus_last_tag(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(value) = self.selected().last() else {
            return false;
        };
        let Some(handle) = self.dismiss_focus_handles.get(value) else {
            return false;
        };
        window.focus(handle, cx);
        true
    }
    fn focus_adjacent_tag(
        &self,
        current: &str,
        offset: isize,
        input: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selected = self.selected();
        let Some(index) = selected.iter().position(|value| value == current) else {
            return;
        };
        let target = index as isize + offset;
        if let Some(value) = selected.get(target as usize).filter(|_| target >= 0) {
            if let Some(handle) = self.dismiss_focus_handles.get(value) {
                window.focus(handle, cx);
            }
        } else if offset > 0 {
            window.focus(input, cx);
        }
    }
    fn matches(&self) -> Vec<usize> {
        self.options
            .iter()
            .enumerate()
            .filter_map(|(index, option)| {
                let matches = self.query.is_empty()
                    || option
                        .label
                        .to_ascii_lowercase()
                        .contains(&self.query.to_ascii_lowercase());
                matches.then_some(index)
            })
            .collect()
    }
    fn add(
        &mut self,
        index: usize,
        close_after: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }
        let Some(option) = self.options.get(index).filter(|option| !option.disabled) else {
            return;
        };
        let value = option.value.clone();
        let mut next_values = self.selected().to_vec();
        if !next_values.contains(&value) {
            next_values.push(value.clone());
        }
        if self.selected_values.is_none() {
            self.current_values = next_values.clone();
        }
        if let Some(listener) = &mut self.on_select {
            listener(&value, true, window, cx);
        }
        if let Some(listener) = &mut self.on_selection_change {
            listener(&next_values, window, cx);
        }
        self.query.clear();
        self.cursor = 0;
        self.selection = None;
        self.selection_anchor = None;
        let matches = self.matches();
        self.active = matches.first().copied();
        self.change_open(!close_after, window, cx);
        cx.notify();
    }
    fn remove(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled {
            return;
        }
        let mut next_values = self.selected().to_vec();
        next_values.retain(|current| current != value);
        if self.selected_values.is_none() {
            self.current_values = next_values.clone();
        }
        if let Some(listener) = &mut self.on_dismiss {
            listener(value, window, cx);
        }
        if let Some(listener) = &mut self.on_selection_change {
            listener(&next_values, window, cx);
        }
        cx.notify();
    }
    fn selected_query_range(&self) -> Range<usize> {
        self.selection
            .clone()
            .unwrap_or(self.cursor.min(self.query.len())..self.cursor.min(self.query.len()))
    }
    fn replace_query(
        &mut self,
        text: &str,
        open_popup: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.selected_query_range();
        let mut next = self.query.clone();
        next.replace_range(range.clone(), text);
        self.cursor = range.start + text.len();
        self.selection = None;
        self.selection_anchor = None;
        self.marked_range = None;
        self.query = next;
        if open_popup {
            self.change_open(true, window, cx);
        }
        if self.is_open() {
            self.active = self.matches().into_iter().next();
        }
        cx.notify();
    }
    fn move_query_cursor(&mut self, target: usize, extend: bool, cx: &mut Context<Self>) {
        let target = floor_char_boundary(&self.query, target);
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
        if self.disabled {
            return;
        }
        let range = range_utf16
            .as_ref()
            .map(|range| {
                utf16_to_byte(&self.query, range.start)..utf16_to_byte(&self.query, range.end)
            })
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_query_range());
        let insertion = inserted_text.replace(['\r', '\n'], " ");
        let end = range.start + insertion.len();
        self.selection = Some(range.clone());
        self.cursor = range.end;
        self.replace_query(&insertion, true, window, cx);
        self.marked_range = (marked && !insertion.is_empty()).then_some(range.start..end);
        if let Some(selected) = marked_selection_utf16 {
            let anchor = range.start + utf16_to_byte(&insertion, selected.start);
            let head = range.start + utf16_to_byte(&insertion, selected.end);
            self.cursor = head.min(self.query.len());
            if anchor != head {
                self.selection = Some(anchor.min(head)..anchor.max(head));
                self.selection_anchor = Some(anchor);
            }
        }
        self.is_typing = true;
        if let Some(handle) = &self.focus_handle {
            window.notify_text_input_changed(handle);
            window.notify_text_selection_changed(handle);
        }
        cx.notify();
    }

    fn accepts_text_input(&self) -> bool {
        !self.disabled
    }

    fn handle_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled {
            return;
        }
        let key = event.keystroke.key.to_ascii_lowercase();
        let modifiers = event.keystroke.modifiers;
        let secondary = modifiers.platform || modifiers.control;
        let was_typing = self.is_typing;
        self.is_typing = false;
        if secondary && key == "a" {
            cx.stop_propagation();
            self.selection = Some(0..self.query.len());
            self.selection_anchor = Some(0);
            self.cursor = self.query.len();
            cx.notify();
            return;
        }
        if secondary && key == "c" {
            cx.stop_propagation();
            let range = self.selected_query_range();
            if range.start < range.end {
                cx.write_to_clipboard(ClipboardItem::new_string(self.query[range].to_owned()));
            }
            return;
        }
        if secondary && key == "x" {
            cx.stop_propagation();
            let range = self.selected_query_range();
            if range.start < range.end {
                cx.write_to_clipboard(ClipboardItem::new_string(
                    self.query[range.clone()].to_owned(),
                ));
                self.selection = Some(range);
                self.replace_query("", false, window, cx);
            }
            return;
        }
        if secondary && key == "v" {
            cx.stop_propagation();
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                self.replace_query(&text, true, window, cx);
            }
            return;
        }
        match key.as_str() {
            "escape" => self.change_open(false, window, cx),
            "arrowdown" | "arrowup" => {
                cx.stop_propagation();
                let was_open = self.is_open();
                self.change_open(true, window, cx);
                let matches = self.matches();
                if !matches.is_empty() {
                    let down = key == "arrowdown";
                    let current = self
                        .active
                        .and_then(|active| matches.iter().position(|index| *index == active));
                    let position = if !was_open {
                        if down { 0 } else { matches.len() - 1 }
                    } else if down {
                        current.map_or(0, |position| (position + 1).min(matches.len() - 1))
                    } else {
                        current.map_or(matches.len() - 1, |position| position.saturating_sub(1))
                    };
                    self.active = Some(matches[position]);
                }
                cx.notify();
                return;
            }
            "arrowleft" => {
                cx.stop_propagation();
                let selected = self.selected_query_range();
                if !modifiers.shift && selected.start == selected.end && self.cursor == 0 {
                    if self.focus_last_tag(window, cx) {
                        return;
                    }
                }
                let target = if !modifiers.shift && selected.start < selected.end {
                    selected.start
                } else {
                    previous_text_boundary(&self.query, self.cursor)
                };
                self.move_query_cursor(target, modifiers.shift, cx);
                return;
            }
            "arrowright" => {
                cx.stop_propagation();
                let selected = self.selected_query_range();
                let target = if !modifiers.shift && selected.start < selected.end {
                    selected.end
                } else {
                    next_text_boundary(&self.query, self.cursor)
                };
                self.move_query_cursor(target, modifiers.shift, cx);
                return;
            }
            "home" => {
                cx.stop_propagation();
                self.move_query_cursor(0, modifiers.shift, cx);
                return;
            }
            "end" => {
                cx.stop_propagation();
                self.move_query_cursor(self.query.len(), modifiers.shift, cx);
                return;
            }
            "enter" => {
                cx.stop_propagation();
                if self.is_open() {
                    if let Some(index) = self.active {
                        self.add(index, false, window, cx);
                    }
                } else {
                    self.change_open(true, window, cx);
                }
            }
            "backspace" => {
                cx.stop_propagation();
                let selected = self.selected_query_range();
                if selected.start < selected.end {
                    self.replace_query("", false, window, cx);
                } else if self.cursor > 0 {
                    let start = previous_text_boundary(&self.query, self.cursor);
                    self.selection = Some(start..self.cursor);
                    self.replace_query("", false, window, cx);
                } else if self.focus_last_tag(window, cx) {
                    return;
                }
            }
            "delete" => {
                cx.stop_propagation();
                let selected = self.selected_query_range();
                if selected.start < selected.end {
                    self.replace_query("", false, window, cx);
                } else if self.cursor < self.query.len() {
                    let end = next_text_boundary(&self.query, self.cursor);
                    self.selection = Some(self.cursor..end);
                    self.replace_query("", false, window, cx);
                }
            }
            "tab" => self.change_open(false, window, cx),
            "space" => {
                if self.is_open() && !was_typing {
                    cx.stop_propagation();
                    self.change_open(false, window, cx);
                } else {
                    if !self.is_open() {
                        self.change_open(true, window, cx);
                    }
                    return;
                }
            }
            _ => {
                if !modifiers.control && !modifiers.platform && !modifiers.alt {
                    if let Some(character) = event.keystroke.key_char.as_deref() {
                        if !character.is_empty() && !character.chars().any(char::is_control) {
                            self.is_typing = character.chars().count() == 1 && key != "space";
                            if !self.is_open() {
                                self.change_open(true, window, cx);
                            }
                            return;
                        }
                    }
                }
                self.is_typing = false;
                return;
            }
        }
        cx.notify();
    }
}

impl EntityInputHandler for TagPicker {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = utf16_to_byte(&self.query, range_utf16.start)
            ..utf16_to_byte(&self.query, range_utf16.end);
        adjusted_range.replace(byte_range_to_utf16(&self.query, &range));
        Some(self.query[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let range = self.selected_query_range();
        Some(UTF16Selection {
            range: byte_range_to_utf16(&self.query, &range),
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
            .map(|range| byte_range_to_utf16(&self.query, range))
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
        let start = utf16_to_byte(&self.query, range_utf16.start);
        let end = utf16_to_byte(&self.query, range_utf16.end);
        let line = shape_picker_text(&self.query, window);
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
        Some(byte_to_utf16(
            &self.query,
            shape_picker_text(&self.query, window).closest_index_for_x(local.x),
        ))
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let start = utf16_to_byte(&self.query, range_utf16.start);
        let end = utf16_to_byte(&self.query, range_utf16.end);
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
        Some(self.query.encode_utf16().count())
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

fn shape_picker_text(text: &str, window: &mut Window) -> gpui::ShapedLine {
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

fn byte_range_to_utf16(text: &str, range: &Range<usize>) -> Range<usize> {
    byte_to_utf16(text, range.start)..byte_to_utf16(text, range.end)
}

fn cursor_for_picker_point(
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
        shape_picker_text(text, window).closest_index_for_x(local.x),
    )
}

impl Render for TagPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.theme.colors;
        let selected = self.selected().to_vec();
        let focus = self
            .focus_handle
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let input_focused = focus.is_focused(window);
        let mut root = div()
            .id(self.id.clone())
            .relative()
            .role(gpui::Role::Group)
            .flex()
            .flex_col()
            .gap(px(Spacing::XS));
        let mut faceplate = div()
            .id("tag-picker-faceplate")
            .relative()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(Spacing::XS))
            .min_h(px(40.0))
            .p(px(Spacing::XS))
            .rounded_md()
            .border_1()
            .border_color(colors.stroke1.to_gpui())
            .bg(colors.background1.to_gpui());
        for (index, value) in selected.iter().enumerate() {
            if let Some(option) = self.options.iter().find(|option| &option.value == value) {
                let dismiss_focus = self
                    .dismiss_focus_handles
                    .entry(value.clone())
                    .or_insert_with(|| cx.focus_handle())
                    .clone();
                let (height, font, padding) = tag_metrics(self.size);
                let (background, foreground, border) =
                    tag_colors(self.theme, self.appearance, false, self.disabled);
                let mut chip = div()
                    .id(format!("tag-picker-chip-{index}"))
                    .flex()
                    .items_center()
                    .gap(px(Spacing::XS))
                    .h(px(height))
                    .px(px(padding))
                    .rounded_md()
                    .border_1()
                    .border_color(border.to_gpui())
                    .bg(background.to_gpui())
                    .text_color(foreground.to_gpui())
                    .text_size(px(font))
                    .child(option.label.clone());
                if dismiss_focus.is_focused(window) {
                    chip = chip.border_color(self.theme.colors.focus_stroke.to_gpui());
                }
                if !self.disabled {
                    let value = value.clone();
                    let click_value = value.clone();
                    let key_value = value;
                    let click_restore_focus = focus.clone();
                    let key_restore_focus = focus.clone();
                    chip = chip.child(
                        div()
                            .id(format!("tag-picker-remove-{index}"))
                            .role(gpui::Role::Button)
                            .aria_label(format!("Remove {}", option.label))
                            .child("×")
                            .focusable()
                            .tab_stop(true)
                            .track_focus(&dismiss_focus)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.remove(&click_value, window, cx);
                                window.focus(&click_restore_focus, cx);
                            }))
                            .on_key_down(cx.listener(
                                move |this, event: &KeyDownEvent, window, cx| {
                                    match event.keystroke.key.to_ascii_lowercase().as_str() {
                                        "backspace" | "delete" => {
                                            cx.stop_propagation();
                                            this.remove(&key_value, window, cx);
                                            window.focus(&key_restore_focus, cx);
                                        }
                                        "arrowleft" => {
                                            cx.stop_propagation();
                                            this.focus_adjacent_tag(
                                                &key_value,
                                                -1,
                                                &key_restore_focus,
                                                window,
                                                cx,
                                            );
                                        }
                                        "arrowright" => {
                                            cx.stop_propagation();
                                            this.focus_adjacent_tag(
                                                &key_value,
                                                1,
                                                &key_restore_focus,
                                                window,
                                                cx,
                                            );
                                        }
                                        _ => {}
                                    }
                                },
                            )),
                    );
                }
                faceplate = faceplate.child(chip);
            }
        }
        let selected_query = self.selected_query_range();
        let show_caret = input_focused && !self.disabled;
        let marked = self.marked_range.as_ref().map(|range| {
            floor_char_boundary(&self.query, range.start)
                ..floor_char_boundary(&self.query, range.end.min(self.query.len()))
        });
        let mut boundaries = vec![0, self.query.len()];
        if selected_query.start < selected_query.end {
            boundaries.extend([selected_query.start, selected_query.end]);
        }
        if let Some(range) = &marked {
            boundaries.extend([range.start, range.end]);
        }
        if show_caret {
            boundaries.push(self.cursor);
        }
        boundaries.sort_unstable();
        boundaries.dedup();
        let mut query_display = div().flex().items_center().text_size(px(14.0));
        if self.query.is_empty() {
            if show_caret {
                query_display =
                    query_display.child(div().text_color(colors.focus_stroke.to_gpui()).child("│"));
            }
            query_display = query_display
                .text_color(colors.foreground3.to_gpui())
                .child(self.placeholder.clone());
        } else {
            for (index, boundary) in boundaries.iter().copied().enumerate() {
                if show_caret && boundary == self.cursor {
                    query_display = query_display
                        .child(div().text_color(colors.focus_stroke.to_gpui()).child("│"));
                }
                let Some(next) = boundaries.get(index + 1).copied() else {
                    continue;
                };
                if next == boundary {
                    continue;
                }
                let mut segment = div().child(self.query[boundary..next].to_owned());
                if selected_query.start < selected_query.end
                    && boundary < selected_query.end
                    && next > selected_query.start
                {
                    segment = segment
                        .bg(colors.focus_stroke.to_gpui())
                        .text_color(colors.foreground1.to_gpui());
                }
                if marked
                    .as_ref()
                    .is_some_and(|range| boundary < range.end && next > range.start)
                {
                    segment = segment.underline();
                }
                query_display = query_display.child(segment);
            }
        }
        let click_focus = focus.clone();
        let mut query_input_area = div()
            .relative()
            .flex_1()
            .min_w(px(0.0))
            .child(query_display);
        if !self.disabled {
            let bounds_entity = cx.entity().clone();
            let input_entity = bounds_entity.clone();
            let input_focus = focus.clone();
            let pointer_focus = input_focus.clone();
            query_input_area = query_input_area.child(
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
                                    cursor_for_picker_point(&this.query, bounds, point, window);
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
                                    cursor_for_picker_point(&this.query, bounds, point, window);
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
        faceplate = faceplate.child(
            div()
                .id("tag-picker-input")
                .role(gpui::Role::EditableComboBox)
                .aria_label(self.label.clone())
                .aria_expanded(self.is_open())
                .track_focus(&focus)
                .tab_stop(!self.disabled)
                .flex_1()
                .min_w(px(100.0))
                .py(px(Spacing::XS))
                .focusable()
                .child(query_input_area)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.disabled {
                        return;
                    }
                    this.change_open(true, window, cx);
                    window.focus(&click_focus, cx);
                    cx.notify();
                })),
        );
        let faceplate_entity = cx.entity().clone();
        faceplate = faceplate.child(
            canvas(
                move |bounds, _, cx| {
                    faceplate_entity.update(cx, |this, cx| {
                        if this.faceplate_bounds != Some(bounds) {
                            this.faceplate_bounds = Some(bounds);
                            if this.is_open() && !this.no_popover {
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
        if self.disabled {
            faceplate = faceplate.opacity(0.6);
        }
        root = root.child(faceplate);
        if self.is_open()
            && !self.no_popover
            && let Some(faceplate_bounds) = self.faceplate_bounds
        {
            let mut list = div()
                .id("tag-picker-listbox")
                .w(faceplate_bounds.size.width)
                .max_h(px(240.0))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .p(px(Spacing::XS))
                .rounded_md()
                .border_1()
                .border_color(colors.stroke2.to_gpui())
                .bg(colors.background1.to_gpui())
                .shadow(crate::foundations::Elevation::Level8.gpui_shadows(&self.theme))
                .role(gpui::Role::ListBox)
                .aria_label(self.label.clone());
            let visible = self.matches();
            let mut groups: Vec<(Option<SharedString>, Vec<gpui::AnyElement>)> = Vec::new();
            for index in visible {
                let option = self.options[index].clone();
                let active = self.active == Some(index);
                if groups
                    .last()
                    .is_none_or(|(group, _)| *group != option.group)
                {
                    groups.push((option.group.clone(), Vec::new()));
                }
                let mut row = div()
                    .id(format!("tag-picker-option-{index}"))
                    .role(gpui::Role::ListBoxOption)
                    .aria_label(option.label.clone())
                    .aria_selected(self.selected().iter().any(|value| value == &option.value))
                    .flex()
                    .flex_col()
                    .w_full()
                    .p(px(Spacing::SMALL))
                    .rounded_md()
                    .child(option.label.clone());
                if active {
                    row = row.aria_active_descendant();
                }
                if let Some(secondary) = option.secondary_text {
                    row = row.child(
                        div()
                            .text_size(px(12.0))
                            .text_color(colors.foreground2.to_gpui())
                            .child(secondary),
                    );
                }
                if active {
                    row = row
                        .bg(colors.background2.to_gpui())
                        .border_1()
                        .border_color(colors.focus_stroke.to_gpui());
                }
                if option.disabled {
                    row = row.text_color(colors.foreground_disabled.to_gpui());
                } else {
                    row = row.focusable().tab_stop(false).on_click(
                        cx.listener(move |this, _, window, cx| this.add(index, true, window, cx)),
                    );
                }
                if let Some((_, rows)) = groups.last_mut() {
                    rows.push(row.into_any_element());
                }
            }
            for (group_index, (group, rows)) in groups.into_iter().enumerate() {
                if let Some(group) = group {
                    list = list.child(
                        div()
                            .id(format!("{:?}-option-group-{group_index}", self.id))
                            .role(gpui::Role::Group)
                            .aria_label(group.clone())
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .px(px(Spacing::SMALL))
                                    .py(px(Spacing::XS))
                                    .text_size(px(11.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(colors.foreground2.to_gpui())
                                    .child(group),
                            )
                            .children(rows),
                    );
                } else {
                    list = list.children(rows);
                }
            }
            root = root.child(
                deferred(
                    anchored()
                        .attach(faceplate_bounds, Anchor::BottomLeft)
                        .anchor(Anchor::TopLeft)
                        .offset(point(px(0.0), px(Spacing::XS)))
                        .child(list),
                )
                .with_priority(2),
            );
            root = root.on_mouse_down_out(cx.listener(|this, _, window, cx| {
                this.change_open(false, window, cx);
            }));
        }
        root.on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            this.handle_key(event, window, cx);
            if let Some(handle) = &this.focus_handle {
                window.notify_text_input_changed(handle);
                window.notify_text_selection_changed(handle);
            }
        }))
    }
}

fn floor_char_boundary(value: &str, index: usize) -> usize {
    let mut index = index.min(value.len());
    while !value.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn previous_text_boundary(value: &str, index: usize) -> usize {
    let index = floor_char_boundary(value, index);
    value[..index]
        .char_indices()
        .next_back()
        .map_or(0, |(position, _)| position)
}

fn next_text_boundary(value: &str, index: usize) -> usize {
    let index = floor_char_boundary(value, index);
    value[index..]
        .chars()
        .next()
        .map_or(value.len(), |character| index + character.len_utf8())
}
