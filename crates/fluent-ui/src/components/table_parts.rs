//! Standalone GPUI building blocks for Fluent Table and DataGrid composition.

use gpui::MouseButton;
use gpui::prelude::*;
use gpui::{
    App, Bounds, Context, ElementId, FocusHandle, KeyDownEvent, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Render, SharedString, Toggled, Window, canvas, div, px,
};

use crate::{Color, ResolvedTheme, foundations::Spacing};

use super::{TableAppearance, TableSize, TableSortDirection};

type ToggleListener = dyn Fn(bool, &mut App) + 'static;
type ResizeListener = dyn FnMut(f32, &mut App) + 'static;

fn cell_surface(
    id: ElementId,
    role: gpui::Role,
    theme: &ResolvedTheme,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .role(role)
        .flex()
        .items_center()
        .min_h(px(40.0))
        .px(px(Spacing::SMALL))
        .border_r_1()
        .border_color(theme.colors.stroke2.to_gpui())
        .text_color(theme.colors.foreground1.to_gpui())
}

/// A semantic table cell for composition outside the `Table` data view.
pub struct TableCell {
    id: ElementId,
    theme: ResolvedTheme,
    size: TableSize,
    appearance: TableAppearance,
    row_index: Option<usize>,
    column_index: Option<usize>,
}

impl TableCell {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
            size: TableSize::Medium,
            appearance: TableAppearance::Subtle,
            row_index: None,
            column_index: None,
        }
    }

    pub fn size(mut self, size: TableSize) -> Self {
        self.size = size;
        self
    }

    pub fn appearance(mut self, appearance: TableAppearance) -> Self {
        self.appearance = appearance;
        self
    }

    pub fn coordinates(mut self, row: usize, column: usize) -> Self {
        self.row_index = Some(row);
        self.column_index = Some(column);
        self
    }

    pub fn render(self, content: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        let height = if self.size == TableSize::Small {
            36.0
        } else {
            44.0
        };
        let mut cell = cell_surface(self.id, gpui::Role::Cell, &self.theme)
            .h(px(height))
            .bg(match self.appearance {
                TableAppearance::Transparent => Color::TRANSPARENT.to_gpui(),
                _ => self.theme.colors.background1.to_gpui(),
            })
            .child(content);
        if let Some(row) = self.row_index {
            cell = cell.aria_row_index(row.saturating_add(1));
        }
        if let Some(column) = self.column_index {
            cell = cell.aria_column_index(column.saturating_add(1));
        }
        cell
    }
}

/// A DataGrid cell with roving tab stop and row/column accessibility indices.
pub struct DataGridCell {
    id: ElementId,
    theme: ResolvedTheme,
    size: TableSize,
    row: Option<usize>,
    column: Option<usize>,
    active: bool,
    selected: bool,
    disabled: bool,
    focus_handle: Option<FocusHandle>,
}

impl DataGridCell {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
            size: TableSize::Medium,
            row: None,
            column: None,
            active: false,
            selected: false,
            disabled: false,
            focus_handle: None,
        }
    }

    pub fn size(mut self, size: TableSize) -> Self {
        self.size = size;
        self
    }

    pub fn coordinates(mut self, row: usize, column: usize) -> Self {
        self.row = Some(row);
        self.column = Some(column);
        self
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn focus_handle(mut self, focus_handle: FocusHandle) -> Self {
        self.focus_handle = Some(focus_handle);
        self
    }

    pub fn render(self, content: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        let height = if self.size == TableSize::Small {
            36.0
        } else {
            44.0
        };
        let mut cell = cell_surface(self.id, gpui::Role::GridCell, &self.theme)
            .h(px(height))
            .aria_selected(self.selected)
            .focusable()
            .tab_stop(self.active && !self.disabled)
            .bg(if self.selected {
                self.theme.colors.brand_background.with_alpha(32).to_gpui()
            } else {
                self.theme.colors.background1.to_gpui()
            })
            .border_color(if self.active {
                self.theme.colors.brand_background.to_gpui()
            } else {
                self.theme.colors.stroke2.to_gpui()
            })
            .text_color(if self.disabled {
                self.theme.colors.foreground_disabled.to_gpui()
            } else {
                self.theme.colors.foreground1.to_gpui()
            })
            .child(content);
        if let Some(focus_handle) = self.focus_handle.as_ref() {
            cell = cell.track_focus(focus_handle);
        }
        if let Some(row) = self.row {
            cell = cell.aria_row_index(row.saturating_add(1));
        }
        if let Some(column) = self.column {
            cell = cell.aria_column_index(column.saturating_add(1));
        }
        cell
    }
}

/// A sortable or static column header cell.
pub struct TableHeaderCell {
    id: ElementId,
    theme: ResolvedTheme,
    size: TableSize,
    sort: TableSortDirection,
    sortable: bool,
}

impl TableHeaderCell {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
            size: TableSize::Medium,
            sort: TableSortDirection::None,
            sortable: false,
        }
    }

    pub fn size(mut self, size: TableSize) -> Self {
        self.size = size;
        self
    }

    pub fn sortable(mut self, direction: TableSortDirection) -> Self {
        self.sortable = true;
        self.sort = direction;
        self
    }

    pub fn when_sortable(self, sortable: bool, direction: TableSortDirection) -> Self {
        if sortable {
            self.sortable(direction)
        } else {
            self
        }
    }

    pub fn render(self, label: impl Into<SharedString>) -> gpui::Stateful<gpui::Div> {
        let label = label.into();
        let arrow = match self.sort {
            TableSortDirection::Ascending => " ↑",
            TableSortDirection::Descending => " ↓",
            TableSortDirection::None => "",
        };
        let height = if self.size == TableSize::Small {
            32.0
        } else {
            40.0
        };
        cell_surface(self.id, gpui::Role::ColumnHeader, &self.theme)
            .h(px(height))
            .justify_between()
            .text_size(px(if self.size == TableSize::Small {
                12.0
            } else {
                13.0
            }))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(self.theme.colors.foreground2.to_gpui())
            .focusable()
            .tab_stop(false)
            .when(self.sortable, |element| element.cursor_pointer())
            .child(label.clone())
            .child(arrow)
            .aria_label(format!("{label}{arrow}"))
    }
}

/// A DataGrid column header with a single roving tab stop.
pub struct DataGridHeaderCell {
    id: ElementId,
    theme: ResolvedTheme,
    size: TableSize,
    active: bool,
    sort: TableSortDirection,
    focus_handle: Option<FocusHandle>,
}

impl DataGridHeaderCell {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
            size: TableSize::Medium,
            active: false,
            sort: TableSortDirection::None,
            focus_handle: None,
        }
    }

    pub fn size(mut self, size: TableSize) -> Self {
        self.size = size;
        self
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn sort(mut self, direction: TableSortDirection) -> Self {
        self.sort = direction;
        self
    }

    pub fn focus_handle(mut self, focus_handle: FocusHandle) -> Self {
        self.focus_handle = Some(focus_handle);
        self
    }

    pub fn render(self, label: impl Into<SharedString>) -> gpui::Stateful<gpui::Div> {
        let label = label.into();
        let arrow = match self.sort {
            TableSortDirection::Ascending => " ↑",
            TableSortDirection::Descending => " ↓",
            TableSortDirection::None => "",
        };
        let height = if self.size == TableSize::Small {
            32.0
        } else {
            40.0
        };
        let mut cell = cell_surface(self.id, gpui::Role::ColumnHeader, &self.theme)
            .h(px(height))
            .justify_between()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .focusable()
            .tab_stop(self.active)
            .when(self.active, |element| {
                element.border_color(self.theme.colors.brand_background.to_gpui())
            })
            .child(label.clone())
            .child(arrow)
            .aria_label(format!("{label}{arrow}"));
        if let Some(focus_handle) = self.focus_handle.as_ref() {
            cell = cell.track_focus(focus_handle);
        }
        cell
    }
}

/// A DataGrid row exposes row selection and the active row tab stop.
pub struct DataGridRow {
    id: ElementId,
    theme: ResolvedTheme,
    index: usize,
    row_count: usize,
    active: bool,
    selected: bool,
    disabled: bool,
}

impl DataGridRow {
    pub fn new(
        id: impl Into<ElementId>,
        index: usize,
        row_count: usize,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            theme,
            index,
            row_count,
            active: false,
            selected: false,
            disabled: false,
        }
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        div()
            .id(self.id)
            .role(gpui::Role::Row)
            .aria_selected(self.selected)
            .aria_position_in_set(self.index.saturating_add(1))
            .aria_size_of_set(self.row_count)
            .flex()
            .items_center()
            .bg(if self.selected {
                self.theme.colors.brand_background.with_alpha(32).to_gpui()
            } else {
                self.theme.colors.background1.to_gpui()
            })
            .text_color(if self.disabled {
                self.theme.colors.foreground_disabled.to_gpui()
            } else {
                self.theme.colors.foreground1.to_gpui()
            })
            .focusable()
            .tab_stop(self.active && !self.disabled)
    }
}

/// Selection checkbox anatomy used inside a Table cell.
pub struct TableSelectionCell {
    id: ElementId,
    label: SharedString,
    checked: bool,
    disabled: bool,
    theme: ResolvedTheme,
    on_toggle: Option<Box<ToggleListener>>,
}

fn selection_checkbox(
    id: impl Into<ElementId>,
    label: SharedString,
    checked: bool,
    disabled: bool,
    theme: ResolvedTheme,
    on_toggle: Option<Box<ToggleListener>>,
) -> gpui::Stateful<gpui::Div> {
    let text = if checked { "☑" } else { "□" };
    let mut checkbox = div()
        .id(id.into())
        .role(gpui::Role::CheckBox)
        .aria_label(label)
        .aria_toggled(if checked {
            Toggled::True
        } else {
            Toggled::False
        })
        .focusable()
        .tab_stop(!disabled)
        .text_color(if disabled {
            theme.colors.foreground_disabled.to_gpui()
        } else if checked {
            theme.colors.brand_background.to_gpui()
        } else {
            theme.colors.foreground2.to_gpui()
        })
        .child(text);
    if let Some(listener) = on_toggle {
        checkbox = checkbox.on_click(move |_, _, cx| listener(!checked, cx));
    }
    checkbox
}

impl TableSelectionCell {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        checked: bool,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            checked,
            disabled: false,
            theme,
            on_toggle: None,
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_toggle(mut self, listener: impl Fn(bool, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Box::new(listener));
        self
    }

    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let checkbox = selection_checkbox(
            format!("{}-checkbox", self.id),
            self.label,
            self.checked,
            self.disabled,
            self.theme,
            self.on_toggle,
        );
        div()
            .id(self.id)
            .role(gpui::Role::Cell)
            .w(px(42.0))
            .flex()
            .items_center()
            .justify_center()
            .child(checkbox)
    }
}

/// Selection checkbox anatomy used in a DataGrid selection cell.
pub struct DataGridSelectionCell(TableSelectionCell);

impl DataGridSelectionCell {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        checked: bool,
        theme: ResolvedTheme,
    ) -> Self {
        Self(TableSelectionCell::new(id, label, checked, theme))
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.0 = self.0.disabled(disabled);
        self
    }

    pub fn on_toggle(mut self, listener: impl Fn(bool, &mut App) + 'static) -> Self {
        self.0 = self.0.on_toggle(listener);
        self
    }

    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let TableSelectionCell {
            id,
            label,
            checked,
            disabled,
            theme,
            on_toggle,
        } = self.0;
        let checkbox = selection_checkbox(
            format!("{}-checkbox", id),
            label,
            checked,
            disabled,
            theme,
            on_toggle,
        );
        div()
            .id(id)
            .role(gpui::Role::GridCell)
            .w(px(42.0))
            .flex()
            .items_center()
            .justify_center()
            .child(checkbox)
    }
}

/// Content layout with optional media and a secondary description.
pub struct TableCellLayout {
    theme: ResolvedTheme,
    media: Option<SharedString>,
    content: SharedString,
    description: Option<SharedString>,
    truncate: bool,
}

impl TableCellLayout {
    pub fn new(content: impl Into<SharedString>, theme: ResolvedTheme) -> Self {
        Self {
            theme,
            media: None,
            content: content.into(),
            description: None,
            truncate: false,
        }
    }

    pub fn media(mut self, media: impl Into<SharedString>) -> Self {
        self.media = Some(media.into());
        self
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn truncate(mut self, truncate: bool) -> Self {
        self.truncate = truncate;
        self
    }

    pub fn render(self) -> gpui::Div {
        let mut content = div()
            .flex()
            .flex_col()
            .min_w(px(0.0))
            .text_color(self.theme.colors.foreground1.to_gpui())
            .child(self.content);
        if let Some(description) = self.description {
            content = content.child(
                div()
                    .text_size(px(12.0))
                    .text_color(self.theme.colors.foreground2.to_gpui())
                    .child(description),
            );
        }
        content = content.when(self.truncate, |element| element.overflow_hidden());
        let mut root = div().flex().items_center().gap(px(Spacing::SMALL));
        if let Some(media) = self.media {
            root = root.child(
                div()
                    .flex_none()
                    .text_color(self.theme.colors.foreground2.to_gpui())
                    .child(media),
            );
        }
        root.child(content)
    }
}

/// Trailing actions for a Table cell.
pub struct TableCellActions {
    theme: ResolvedTheme,
    visible: bool,
}

impl TableCellActions {
    pub fn new(theme: ResolvedTheme) -> Self {
        Self {
            theme,
            visible: true,
        }
    }

    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    pub fn render(self, actions: impl IntoElement) -> gpui::Div {
        div()
            .flex()
            .items_center()
            .gap(px(Spacing::XS))
            .text_color(self.theme.colors.foreground2.to_gpui())
            .opacity(if self.visible { 1.0 } else { 0.0 })
            .child(actions)
    }
}

macro_rules! row_group_component {
    ($name:ident) => {
        pub struct $name {
            id: ElementId,
            label: Option<SharedString>,
        }

        impl $name {
            pub fn new(id: impl Into<ElementId>) -> Self {
                Self {
                    id: id.into(),
                    label: None,
                }
            }

            pub fn label(mut self, label: impl Into<SharedString>) -> Self {
                self.label = Some(label.into());
                self
            }

            pub fn render<C: IntoElement>(
                self,
                children: impl IntoIterator<Item = C>,
            ) -> gpui::Stateful<gpui::Div> {
                let mut group = div()
                    .id(self.id)
                    .role(gpui::Role::RowGroup)
                    .flex()
                    .flex_col()
                    .w_full()
                    .children(children);
                if let Some(label) = self.label {
                    group = group.aria_label(label);
                }
                group
            }
        }
    };
}

row_group_component!(TableHeader);
row_group_component!(TableBody);
row_group_component!(DataGridHeader);
row_group_component!(DataGridBody);

/// Keyboard-resizable divider for a table column.
pub struct TableResizeHandle {
    id: ElementId,
    label: SharedString,
    dragging: bool,
    last_position: Option<Pixels>,
    on_resize: Option<Box<ResizeListener>>,
}

impl TableResizeHandle {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            dragging: false,
            last_position: None,
            on_resize: None,
        }
    }

    pub fn on_resize(mut self, listener: impl FnMut(f32, &mut App) + 'static) -> Self {
        self.on_resize = Some(Box::new(listener));
        self
    }

    fn pointer_axis(&self, point: gpui::Point<Pixels>) -> Pixels {
        point.x
    }

    fn key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let delta = match event.keystroke.key.to_ascii_lowercase().as_str() {
            "arrowleft" => -8.0,
            "arrowright" => 8.0,
            _ => return,
        };
        if let Some(listener) = &mut self.on_resize {
            listener(delta, cx);
        }
        cx.notify();
    }
}

impl Render for TableResizeHandle {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let hit = canvas(
            move |bounds: Bounds<Pixels>, window, _cx| {
                let for_down = entity.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, _, _, cx| {
                    if event.button == MouseButton::Left && bounds.contains(&event.position) {
                        for_down.update(cx, |this, _| {
                            this.dragging = true;
                            this.last_position = Some(this.pointer_axis(event.position));
                        });
                    }
                });
                let for_move = entity.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, _, _, cx| {
                    if !event.dragging() {
                        return;
                    }
                    for_move.update(cx, |this, cx| {
                        if !this.dragging {
                            return;
                        }
                        let position = this.pointer_axis(event.position);
                        let delta = this
                            .last_position
                            .replace(position)
                            .map(|previous| (position - previous).as_f32());
                        if let Some(delta) = delta
                            && let Some(listener) = &mut this.on_resize
                        {
                            listener(delta, cx);
                        }
                    });
                });
                let for_up = entity.clone();
                window.on_mouse_event(move |_: &MouseUpEvent, _, _, cx| {
                    for_up.update(cx, |this, _| {
                        this.dragging = false;
                        this.last_position = None;
                    });
                });
            },
            |_, _, _, _| (),
        )
        .absolute()
        .inset_0();

        div()
            .id(self.id.clone())
            .role(gpui::Role::Splitter)
            .aria_label(self.label.clone())
            .focusable()
            .tab_stop(true)
            .w(px(8.0))
            .h(px(32.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_col_resize()
            .text_color(Color::TRANSPARENT.to_gpui())
            .child(
                div()
                    .w(px(1.0))
                    .h(px(16.0))
                    .bg(Color::TRANSPARENT.to_gpui()),
            )
            .child(hit)
            .on_key_down(
                cx.listener(|this, event: &KeyDownEvent, _window, cx| this.key_down(event, cx)),
            )
    }
}
