//! Table and DataGrid with sorting, selectable rows, and keyboard grid navigation.

use gpui::prelude::*;
use gpui::{
    App, Context, ElementId, FocusHandle, KeyDownEvent, Render, SharedString, Window, div, px,
};
use std::collections::{HashMap, HashSet};

use super::{
    ComponentKind,
    table_parts::{
        DataGridBody, DataGridCell, DataGridHeader, DataGridHeaderCell, DataGridRow,
        DataGridSelectionCell, TableBody, TableCell, TableHeader, TableHeaderCell,
        TableResizeHandle, TableSelectionCell,
    },
};
use crate::{Color, ResolvedTheme};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TableSelectionMode {
    #[default]
    None,
    Single,
    Multiple,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TableSortDirection {
    #[default]
    None,
    Ascending,
    Descending,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TableSize {
    Small,
    #[default]
    Medium,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TableAppearance {
    #[default]
    Subtle,
    SubtleAlpha,
    Transparent,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TableColumn {
    pub key: String,
    pub label: SharedString,
    pub width: Option<f32>,
    pub min_width: f32,
    pub max_width: Option<f32>,
    pub sortable: bool,
    pub resizable: bool,
}
impl TableColumn {
    pub fn new(key: impl Into<String>, label: impl Into<SharedString>) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            width: None,
            min_width: 48.0,
            max_width: None,
            sortable: false,
            resizable: false,
        }
    }
    pub fn width(mut self, width: f32) -> Self {
        let width = width.max(self.min_width);
        self.width = Some(self.max_width.map_or(width, |max| width.min(max)));
        self
    }
    pub fn sortable(mut self, sortable: bool) -> Self {
        self.sortable = sortable;
        self
    }
    pub fn min_width(mut self, width: f32) -> Self {
        self.min_width = width.max(24.0);
        if let Some(max) = self.max_width {
            self.min_width = self.min_width.min(max);
        }
        if let Some(width) = self.width {
            self.width = Some(width.max(self.min_width));
        }
        self
    }
    pub fn max_width(mut self, width: f32) -> Self {
        let max = width.max(self.min_width);
        self.max_width = Some(max);
        if let Some(width) = self.width {
            self.width = Some(width.min(max));
        }
        self
    }
    pub fn resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableRow {
    pub value: String,
    pub cells: Vec<SharedString>,
    pub disabled: bool,
    pub description: Option<SharedString>,
}
impl TableRow {
    pub fn new(
        value: impl Into<String>,
        cells: impl IntoIterator<Item = impl Into<SharedString>>,
    ) -> Self {
        Self {
            value: value.into(),
            cells: cells.into_iter().map(Into::into).collect(),
            disabled: false,
            description: None,
        }
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }
}

type SelectionListener = dyn FnMut(&[String], &mut Window, &mut App) + 'static;
type SortListener = dyn FnMut(&str, TableSortDirection, &mut Window, &mut App) + 'static;
type RowListener = dyn FnMut(&str, &mut Window, &mut App) + 'static;
type ColumnResizeListener = dyn FnMut(&str, f32, &mut App) + 'static;

struct TableState {
    kind: ComponentKind,
    id: ElementId,
    label: SharedString,
    columns: Vec<TableColumn>,
    rows: Vec<TableRow>,
    selection_mode: TableSelectionMode,
    appearance: TableAppearance,
    size: TableSize,
    selected_values: HashSet<String>,
    controlled_selection: bool,
    sort_key: Option<String>,
    sort_direction: TableSortDirection,
    controlled_sort: bool,
    active_row: usize,
    active_column: usize,
    active_header: bool,
    grid_focus_handles: HashMap<(usize, usize), FocusHandle>,
    resize_handles: HashMap<usize, gpui::Entity<TableResizeHandle>>,
    resizable_columns: bool,
    theme: ResolvedTheme,
    on_selection_change: Option<Box<SelectionListener>>,
    on_sort: Option<Box<SortListener>>,
    on_row_click: Option<Box<RowListener>>,
    on_column_resize: Option<Box<ColumnResizeListener>>,
}
impl TableState {
    fn new(
        kind: ComponentKind,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        columns: Vec<TableColumn>,
        rows: Vec<TableRow>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            kind,
            id: id.into(),
            label: label.into(),
            columns,
            rows,
            selection_mode: TableSelectionMode::None,
            appearance: TableAppearance::Subtle,
            size: TableSize::Medium,
            selected_values: HashSet::new(),
            controlled_selection: false,
            sort_key: None,
            sort_direction: TableSortDirection::None,
            controlled_sort: false,
            active_row: 0,
            active_column: 0,
            active_header: true,
            grid_focus_handles: HashMap::new(),
            resize_handles: HashMap::new(),
            resizable_columns: false,
            theme,
            on_selection_change: None,
            on_sort: None,
            on_row_click: None,
            on_column_resize: None,
        }
    }
    fn selection_mode(&mut self, mode: TableSelectionMode) {
        self.selection_mode = mode;
    }
    fn appearance(&mut self, appearance: TableAppearance) {
        self.appearance = appearance;
    }
    fn size(&mut self, size: TableSize) {
        self.size = size;
    }
    fn resizable_columns(&mut self, enabled: bool) {
        self.resizable_columns = enabled;
    }
    fn selected_values(
        &mut self,
        values: impl IntoIterator<Item = impl Into<String>>,
        controlled: bool,
    ) {
        self.selected_values = values.into_iter().map(Into::into).collect();
        self.controlled_selection = controlled;
    }
    fn sort(&mut self, key: impl Into<String>, direction: TableSortDirection, controlled: bool) {
        self.sort_key = Some(key.into());
        self.sort_direction = direction;
        self.controlled_sort = controlled;
    }
    fn resize_column(&mut self, index: usize, delta: f32, cx: &mut App) {
        let Some(column) = self.columns.get_mut(index) else {
            return;
        };
        if !column.resizable {
            return;
        }
        let old_width = column.width.unwrap_or(160.0);
        let width = resized_width(old_width, column.min_width, column.max_width, delta);
        column.width = Some(width);
        let key = column.key.clone();
        if let Some(listener) = &mut self.on_column_resize {
            listener(&key, width, cx);
        }
    }
    fn rows_in_order(&self) -> Vec<usize> {
        let mut indices: Vec<usize> = (0..self.rows.len()).collect();
        let Some(key) = self.sort_key.as_deref() else {
            return indices;
        };
        let Some(column) = self.columns.iter().position(|column| column.key == key) else {
            return indices;
        };
        if self.sort_direction == TableSortDirection::None {
            return indices;
        }
        indices.sort_by(|left, right| {
            let a = self.rows[*left]
                .cells
                .get(column)
                .map(|v| v.to_lowercase())
                .unwrap_or_default();
            let b = self.rows[*right]
                .cells
                .get(column)
                .map(|v| v.to_lowercase())
                .unwrap_or_default();
            let order = a.cmp(&b);
            if self.sort_direction == TableSortDirection::Descending {
                order.reverse()
            } else {
                order
            }
        });
        indices
    }
    fn toggle_sort<T: 'static>(&mut self, key: &str, window: &mut Window, cx: &mut Context<T>) {
        let direction = if self.sort_key.as_deref() != Some(key) {
            TableSortDirection::Ascending
        } else {
            match self.sort_direction {
                TableSortDirection::None | TableSortDirection::Descending => {
                    TableSortDirection::Ascending
                }
                TableSortDirection::Ascending => TableSortDirection::Descending,
            }
        };
        if !self.controlled_sort {
            self.sort_key = Some(key.to_owned());
            self.sort_direction = direction;
        }
        if let Some(listener) = &mut self.on_sort {
            listener(key, direction, window, cx);
        }
        cx.notify();
    }
    fn toggle_selection(
        &mut self,
        row_index: usize,
        window: &mut Window,
        cx: &mut Context<impl Sized + 'static>,
    ) {
        if row_index >= self.rows.len()
            || self.rows[row_index].disabled
            || self.selection_mode == TableSelectionMode::None
        {
            return;
        }
        let value = self.rows[row_index].value.clone();
        let mut next = if self.selection_mode == TableSelectionMode::Single {
            HashSet::new()
        } else {
            self.selected_values.clone()
        };
        if self.selection_mode == TableSelectionMode::Single {
            next.insert(value);
        } else if !next.insert(value.clone()) {
            next.remove(&value);
        }
        if !self.controlled_selection {
            self.selected_values = next.clone();
        }
        let values: Vec<String> = next.into_iter().collect();
        if let Some(listener) = &mut self.on_selection_change {
            listener(&values, window, cx);
        }
        cx.notify();
    }
}

macro_rules! table_api {
    ($name:ident, $kind:ident) => {
        pub struct $name(TableState);
        impl $name {
            pub const KIND: ComponentKind = ComponentKind::$kind;
            pub fn new(
                id: impl Into<ElementId>,
                label: impl Into<SharedString>,
                columns: Vec<TableColumn>,
                rows: Vec<TableRow>,
                theme: ResolvedTheme,
            ) -> Self {
                Self(TableState::new(
                    ComponentKind::$kind,
                    id,
                    label,
                    columns,
                    rows,
                    theme,
                ))
            }
            pub fn selection_mode(mut self, mode: TableSelectionMode) -> Self {
                self.0.selection_mode(mode);
                self
            }
            pub fn appearance(mut self, value: TableAppearance) -> Self {
                self.0.appearance(value);
                self
            }
            pub fn size(mut self, value: TableSize) -> Self {
                self.0.size(value);
                self
            }
            pub fn resizable_columns(mut self, enabled: bool) -> Self {
                self.0.resizable_columns(enabled);
                self
            }
            pub fn selected_values(
                mut self,
                values: impl IntoIterator<Item = impl Into<String>>,
            ) -> Self {
                self.0.selected_values(values, true);
                self
            }
            pub fn default_selected_values(
                mut self,
                values: impl IntoIterator<Item = impl Into<String>>,
            ) -> Self {
                self.0.selected_values(values, false);
                self
            }
            pub fn sort(mut self, key: impl Into<String>, direction: TableSortDirection) -> Self {
                self.0.sort(key, direction, true);
                self
            }
            pub fn on_selection_change(
                mut self,
                listener: impl FnMut(&[String], &mut Window, &mut App) + 'static,
            ) -> Self {
                self.0.on_selection_change = Some(Box::new(listener));
                self
            }
            pub fn on_sort(
                mut self,
                listener: impl FnMut(&str, TableSortDirection, &mut Window, &mut App) + 'static,
            ) -> Self {
                self.0.on_sort = Some(Box::new(listener));
                self
            }
            pub fn on_row_click(
                mut self,
                listener: impl FnMut(&str, &mut Window, &mut App) + 'static,
            ) -> Self {
                self.0.on_row_click = Some(Box::new(listener));
                self
            }
            pub fn on_column_resize(
                mut self,
                listener: impl FnMut(&str, f32, &mut App) + 'static,
            ) -> Self {
                self.0.on_column_resize = Some(Box::new(listener));
                self
            }
            pub fn set_selected_values(
                &mut self,
                values: impl IntoIterator<Item = impl Into<String>>,
            ) {
                self.0.selected_values(values, true);
            }
            pub fn set_sort(&mut self, key: impl Into<String>, direction: TableSortDirection) {
                self.0.sort(key, direction, true);
            }
        }
        impl TableViewState for $name {
            fn table_state(&mut self) -> &mut TableState {
                &mut self.0
            }
        }
        impl Render for $name {
            fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                render_table(self, cx)
            }
        }
    };
}
table_api!(Table, Table);
table_api!(DataGrid, DataGrid);

trait TableViewState {
    fn table_state(&mut self) -> &mut TableState;
}

fn render_table<T: TableViewState + 'static>(
    view: &mut T,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let state = view.table_state();
    let colors = state.theme.colors;
    let grid = state.kind == ComponentKind::DataGrid;
    let dense = state.size == TableSize::Small;
    let rows_order = state.rows_in_order();
    if grid {
        for column_index in 0..state.columns.len() {
            state
                .grid_focus_handles
                .entry((usize::MAX, column_index))
                .or_insert_with(|| cx.focus_handle());
        }
        for row_index in 0..rows_order.len() {
            for column_index in 0..state.columns.len() {
                state
                    .grid_focus_handles
                    .entry((row_index, column_index))
                    .or_insert_with(|| cx.focus_handle());
            }
        }
    }
    let mut root = div()
        .id(state.id.clone())
        .role(if grid {
            gpui::Role::Grid
        } else {
            gpui::Role::Table
        })
        .aria_label(state.label.clone())
        .flex()
        .flex_col()
        .w_full()
        .border_1()
        .border_color(colors.stroke2.to_gpui())
        .rounded_md()
        .overflow_hidden();
    let mut header = div()
        .id("table-header-row")
        .role(gpui::Role::Row)
        .flex()
        .items_center()
        .bg(colors.background2.to_gpui())
        .border_b_1()
        .border_color(colors.stroke2.to_gpui());
    if state.selection_mode != TableSelectionMode::None {
        header = header.child(div().w(px(42.0)).h(px(if dense { 32.0 } else { 40.0 })));
    }
    for (column_index, column) in state.columns.iter().enumerate() {
        let key = column.key.clone();
        let direction = if state.sort_key.as_deref() == Some(key.as_str()) {
            state.sort_direction
        } else {
            TableSortDirection::None
        };
        let id = format!("table-header-{}-{column_index}", state.id);
        let column_label = column.label.clone();
        let resizable = column.resizable && state.resizable_columns && grid;
        let mut cell = if grid {
            DataGridHeaderCell::new(id, state.theme)
                .size(state.size)
                .active(state.active_header && state.active_column == column_index)
                .sort(direction)
                .focus_handle(
                    state
                        .grid_focus_handles
                        .get(&(usize::MAX, column_index))
                        .expect("grid header focus handle is initialized")
                        .clone(),
                )
                .render(column_label.clone())
        } else {
            TableHeaderCell::new(id, state.theme)
                .size(state.size)
                .when_sortable(column.sortable, direction)
                .render(column_label.clone())
        };
        if let Some(width) = column.width {
            cell = cell.w(px(width));
        } else if resizable {
            cell = cell.w(px(160.0));
        } else {
            cell = cell.flex_1();
        }
        if grid {
            cell = cell.on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                handle_grid_key(this.table_state(), None, column_index, event, window, cx)
            }));
            cell = cell.on_click(cx.listener(move |this, _, _, cx| {
                let state = this.table_state();
                state.active_header = true;
                state.active_column = column_index;
                cx.notify();
            }));
        }
        if column.sortable {
            cell = cell.on_click(cx.listener(move |this, _, window, cx| {
                let state = this.table_state();
                if grid {
                    state.active_header = true;
                    state.active_column = column_index;
                }
                state.toggle_sort(&key, window, cx)
            }));
        }
        if resizable {
            let handle = if let Some(handle) = state.resize_handles.get(&column_index) {
                handle.clone()
            } else {
                let parent = cx.entity();
                let resize_id = format!("{}-resize-{column_index}", state.id);
                let resize_label = format!("Resize {} column", column.label);
                let handle = cx.new(|_| {
                    TableResizeHandle::new(resize_id, resize_label).on_resize(move |delta, app| {
                        let _ = parent.update(app, |this, cx| {
                            this.table_state().resize_column(column_index, delta, cx);
                            cx.notify();
                        });
                    })
                });
                state.resize_handles.insert(column_index, handle.clone());
                handle
            };
            cell = cell.child(handle.into_any_element());
        }
        header = header.child(cell);
    }
    let header_group = if grid {
        DataGridHeader::new("data-grid-header").render(std::iter::once(header))
    } else {
        TableHeader::new("table-header").render(std::iter::once(header))
    };
    root = root.child(header_group);
    let mut body_rows = Vec::with_capacity(rows_order.len());
    for (visual_index, row_index) in rows_order.into_iter().enumerate() {
        let row = &state.rows[row_index];
        let selected = state.selected_values.contains(&row.value);
        let disabled = row.disabled;
        let background = if selected {
            colors.brand_background.with_alpha(32)
        } else if state.appearance == TableAppearance::Transparent {
            Color::TRANSPARENT
        } else if visual_index % 2 == 1 && state.appearance == TableAppearance::SubtleAlpha {
            colors.background2
        } else {
            colors.background1
        };
        let row_id = row.value.clone();
        let row_element = if grid {
            DataGridRow::new(
                format!("{}-row-{}", state.id, row.value),
                visual_index,
                state.rows.len(),
                state.theme,
            )
            .active(false)
            .selected(selected)
            .disabled(disabled)
            .render()
        } else {
            div()
                .id(format!("{}-row-{}", state.id, row.value))
                .role(gpui::Role::Row)
                .aria_selected(selected)
                .aria_position_in_set(visual_index + 1)
                .aria_size_of_set(state.rows.len())
                .flex()
                .items_center()
                .bg(background.to_gpui())
                .border_b_1()
                .border_color(colors.stroke2.to_gpui())
                .text_color(
                    if disabled {
                        colors.foreground_disabled
                    } else {
                        colors.foreground1
                    }
                    .to_gpui(),
                )
        };
        let mut row_element = row_element.when(
            (!disabled && state.selection_mode != TableSelectionMode::None)
                || state.on_row_click.is_some(),
            |el| {
                let row_id = row_id.clone();
                el.on_click(cx.listener(move |this, _, window, cx| {
                    let state = this.table_state();
                    if !disabled && state.selection_mode != TableSelectionMode::None {
                        state.toggle_selection(row_index, window, cx);
                    }
                    if let Some(listener) = &mut state.on_row_click {
                        listener(&row_id, window, cx);
                    }
                }))
            },
        );
        if state.selection_mode != TableSelectionMode::None {
            let selection_id = format!("{}-selection-{visual_index}", state.id);
            let label = format!("Select row {}", row.value);
            let selection_cell = if grid {
                DataGridSelectionCell::new(selection_id, label, selected, state.theme)
                    .disabled(disabled)
                    .render()
            } else {
                TableSelectionCell::new(selection_id, label, selected, state.theme)
                    .disabled(disabled)
                    .render()
            };
            row_element = row_element.child(selection_cell);
        }
        for (column_index, column) in state.columns.iter().enumerate() {
            let cell_id = format!("{}-cell-{visual_index}-{column_index}", state.id);
            let content = row.cells.get(column_index).cloned().unwrap_or_default();
            let mut cell = if grid {
                DataGridCell::new(cell_id, state.theme)
                    .size(state.size)
                    .coordinates(visual_index + 1, column_index + 1)
                    .active(
                        !state.active_header
                            && state.active_row == visual_index
                            && state.active_column == column_index,
                    )
                    .selected(selected)
                    .disabled(disabled)
                    .focus_handle(
                        state
                            .grid_focus_handles
                            .get(&(visual_index, column_index))
                            .expect("grid cell focus handle is initialized")
                            .clone(),
                    )
                    .render(content)
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        handle_grid_key(
                            this.table_state(),
                            Some(visual_index),
                            column_index,
                            event,
                            window,
                            cx,
                        )
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let state = this.table_state();
                        state.active_header = false;
                        state.active_row = visual_index;
                        state.active_column = column_index;
                        cx.notify();
                    }))
            } else {
                TableCell::new(cell_id, state.theme)
                    .size(state.size)
                    .appearance(state.appearance)
                    .coordinates(visual_index, column_index)
                    .render(content)
            };
            if let Some(width) = column.width {
                cell = cell.w(px(width));
            } else {
                cell = cell.flex_1();
            }
            row_element = row_element.child(cell);
        }
        if let Some(description) = row.description.clone() {
            row_element = row_element.aria_description(description);
        }
        body_rows.push(row_element);
    }
    let body = if grid {
        DataGridBody::new("data-grid-body").render(body_rows)
    } else {
        TableBody::new("table-body").render(body_rows)
    };
    root = root.child(body);
    root
}
fn handle_grid_key<T: 'static>(
    state: &mut TableState,
    row_index: Option<usize>,
    column_index: usize,
    event: &KeyDownEvent,
    window: &mut Window,
    cx: &mut Context<T>,
) {
    let row_order = state.rows_in_order();
    let row_count = row_order.len();
    let column_count = state.columns.len();
    if column_count == 0 {
        return;
    }
    let key = event.keystroke.key.to_ascii_lowercase();
    let control = event.keystroke.modifiers.platform || event.keystroke.modifiers.control;
    if let Some((next_row, next_column)) = next_grid_position(
        row_index,
        column_index,
        row_count,
        column_count,
        &key,
        control,
    ) {
        state.active_header = next_row.is_none();
        if let Some(row) = next_row {
            state.active_row = row;
        }
        state.active_column = next_column;
        let focus_row = next_row.unwrap_or(usize::MAX);
        if let Some(focus_handle) = state.grid_focus_handles.get(&(focus_row, next_column)) {
            window.focus(focus_handle, cx);
        }
        cx.notify();
        return;
    }
}

fn next_grid_position(
    current_row: Option<usize>,
    current_column: usize,
    row_count: usize,
    column_count: usize,
    key: &str,
    control: bool,
) -> Option<(Option<usize>, usize)> {
    if column_count == 0 {
        return None;
    }
    let last_column = column_count - 1;
    let next = match (current_row, key) {
        (row, "arrowleft") => (row, current_column.saturating_sub(1)),
        (row, "arrowright") => (row, (current_column + 1).min(last_column)),
        (None, "arrowdown") if row_count > 0 => (Some(0), current_column),
        (Some(row), "arrowdown") if row_count > 0 => {
            (Some((row + 1).min(row_count - 1)), current_column)
        }
        (Some(0), "arrowup") => (None, current_column),
        (Some(row), "arrowup") => (Some(row.saturating_sub(1)), current_column),
        (None, "arrowup") => (None, current_column),
        (Some(row), "home") if !control => (Some(row), 0),
        (Some(row), "end") if !control => (Some(row), last_column),
        (None, "home") if !control => (None, 0),
        (None, "end") if !control => (None, last_column),
        (_, "home") if control => (None, 0),
        (_, "end") if control && row_count > 0 => (Some(row_count - 1), last_column),
        (row, "pageup") if row_count > 0 => {
            (Some(row.unwrap_or(0).saturating_sub(10)), current_column)
        }
        (row, "pagedown") if row_count > 0 => (
            Some((row.unwrap_or(0) + 10).min(row_count - 1)),
            current_column,
        ),
        _ => return None,
    };
    Some(next)
}

fn resized_width(current: f32, minimum: f32, maximum: Option<f32>, delta: f32) -> f32 {
    let minimum = minimum.max(24.0);
    let maximum = maximum.unwrap_or(f32::MAX).max(minimum);
    (current + delta).clamp(minimum, maximum)
}

#[cfg(test)]
mod tests {
    use super::{TableColumn, next_grid_position, resized_width};

    #[test]
    fn data_grid_arrows_move_between_header_and_cells() {
        assert_eq!(
            next_grid_position(None, 1, 3, 4, "arrowdown", false),
            Some((Some(0), 1))
        );
        assert_eq!(
            next_grid_position(Some(0), 1, 3, 4, "arrowup", false),
            Some((None, 1))
        );
        assert_eq!(
            next_grid_position(Some(2), 3, 3, 4, "arrowdown", false),
            Some((Some(2), 3))
        );
        assert_eq!(
            next_grid_position(Some(1), 0, 3, 4, "arrowleft", false),
            Some((Some(1), 0))
        );
    }

    #[test]
    fn data_grid_home_end_and_control_navigation_match_fluent() {
        assert_eq!(
            next_grid_position(Some(1), 2, 5, 4, "home", false),
            Some((Some(1), 0))
        );
        assert_eq!(
            next_grid_position(Some(1), 2, 5, 4, "end", false),
            Some((Some(1), 3))
        );
        assert_eq!(
            next_grid_position(Some(3), 2, 5, 4, "home", true),
            Some((None, 0))
        );
        assert_eq!(
            next_grid_position(Some(1), 2, 5, 4, "end", true),
            Some((Some(4), 3))
        );
    }

    #[test]
    fn data_grid_page_navigation_moves_by_ten_rows() {
        assert_eq!(
            next_grid_position(Some(3), 1, 30, 4, "pageup", false),
            Some((Some(0), 1))
        );
        assert_eq!(
            next_grid_position(Some(3), 1, 30, 4, "pagedown", false),
            Some((Some(13), 1))
        );
        assert_eq!(next_grid_position(None, 0, 0, 4, "arrowdown", false), None);
        assert_eq!(next_grid_position(None, 0, 0, 4, "pagedown", false), None);
    }

    #[test]
    fn resizable_column_widths_obey_minimum_and_maximum() {
        assert_eq!(resized_width(100.0, 64.0, Some(180.0), 24.0), 124.0);
        assert_eq!(resized_width(100.0, 64.0, Some(180.0), -64.0), 64.0);
        assert_eq!(resized_width(170.0, 64.0, Some(180.0), 40.0), 180.0);
        let column = TableColumn::new("name", "Name")
            .min_width(80.0)
            .max_width(120.0)
            .width(200.0)
            .resizable(true);
        assert_eq!(column.width, Some(120.0));
        assert!(column.resizable);
    }
}
