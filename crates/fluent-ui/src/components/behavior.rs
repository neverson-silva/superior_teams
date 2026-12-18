//! Shared interaction state machines used by Fluent controls and composites.
//!
//! These models are independent of view construction so selection, keyboard,
//! overlay, and lifecycle behavior can be tested without a renderer. GPUI
//! components own a model and render the returned state snapshot.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use super::ComponentKind;

/// State reducer recommended for each catalog component. The mapping is
/// exhaustive over the pinned upstream Storybook inventory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BehaviorProfile {
    Stateless,
    Action,
    Selection,
    Check,
    TextInput,
    ComboBox,
    Numeric,
    Disclosure,
    Overlay,
    Toast,
    Carousel,
    Tree,
    Rating,
}

impl ComponentKind {
    pub const fn behavior_profiles(self) -> &'static [BehaviorProfile] {
        use BehaviorProfile::*;
        use ComponentKind::*;
        match self {
            Accordion => &[Disclosure],
            Avatar | AvatarGroup | Badge | CounterBadge | PresenceBadge | Card | CardFooter
            | CardHeader | CardPreview | Divider | FluentProvider | Image | Label | Persona
            | Portal | ToMountNodeProps | ProgressBar | RatingDisplay | Skeleton | Spinner
            | Text => &[Stateless],
            Breadcrumb | CarouselNav | MenuList | Nav | Overflow | RadioGroup | TabList | Table
            | DataGrid | List | InteractionTag | Tag | TagGroup | ColorPicker | SwatchPicker => {
                &[Selection]
            }
            Button | CompoundButton | Link => &[Action],
            ToggleButton | Checkbox | Switch => &[Check],
            MenuButton => &[Action, Overlay, Selection],
            SplitButton => &[Action, Overlay],
            Combobox => &[TextInput, ComboBox, Selection],
            Dropdown | Select => &[ComboBox, Selection],
            SearchBox => &[TextInput, ComboBox],
            TagPicker => &[TextInput, ComboBox, Selection],
            Dialog | Drawer | Popover | TeachingPopover | Tooltip | InfoLabel | MessageBar => {
                &[Overlay]
            }
            Field => &[Stateless],
            Input | Textarea => &[TextInput],
            Menu => &[Overlay, Selection],
            ComponentKind::Carousel => &[BehaviorProfile::Carousel, Selection],
            ComponentKind::Rating => &[BehaviorProfile::Rating],
            Slider | SpinButton => &[Numeric],
            ComponentKind::Toast => &[BehaviorProfile::Toast],
            Toolbar => &[Action, Selection],
            ComponentKind::Tree => &[BehaviorProfile::Tree, Selection],
        }
    }

    pub const fn behavior_profile(self) -> BehaviorProfile {
        self.behavior_profiles()[0]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InteractionKey {
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    Home,
    End,
    PageUp,
    PageDown,
    Enter,
    Space,
    Escape,
    Tab,
    Backspace,
    Delete,
    Character(char),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BehaviorAction {
    ActiveChanged(Option<usize>),
    SelectionChanged(Vec<usize>),
    SelectedOptionsChanged(Vec<String>),
    OptionSelected(ComboOptionSelection),
    OpenChanged(bool),
    ValueChanged(String),
    Activated(usize),
    Dismissed,
    FocusReturned,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionMode {
    None,
    Single,
    Multiple,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Orientation {
    Horizontal,
    Vertical,
    Both,
}

/// Roving focus and selection model shared by tabs, radio groups, menus,
/// toolbars, list rows, grid cells, and navigation items.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectionModel {
    enabled: Vec<bool>,
    selected: BTreeSet<usize>,
    active: Option<usize>,
    mode: SelectionMode,
    orientation: Orientation,
    wrap: bool,
    select_on_focus: bool,
}

impl SelectionModel {
    pub fn new(enabled: impl IntoIterator<Item = bool>, mode: SelectionMode) -> Self {
        let enabled = enabled.into_iter().collect::<Vec<_>>();
        let active = enabled.iter().position(|enabled| *enabled);
        Self {
            enabled,
            selected: BTreeSet::new(),
            active,
            mode,
            orientation: Orientation::Both,
            wrap: true,
            select_on_focus: false,
        }
    }

    pub fn orientation(mut self, orientation: Orientation) -> Self {
        self.orientation = orientation;
        self
    }

    pub fn wrap(mut self, wrap: bool) -> Self {
        self.wrap = wrap;
        self
    }

    pub fn select_on_focus(mut self, select_on_focus: bool) -> Self {
        self.select_on_focus = select_on_focus;
        self
    }

    pub fn active(&self) -> Option<usize> {
        self.active
    }

    pub fn selected(&self) -> Vec<usize> {
        self.selected.iter().copied().collect()
    }

    pub fn is_enabled(&self, index: usize) -> bool {
        self.enabled.get(index).copied().unwrap_or(false)
    }

    pub fn set_selected(&mut self, indexes: impl IntoIterator<Item = usize>) {
        self.selected.clear();
        for index in indexes {
            if self.is_enabled(index) {
                self.select(index);
                if self.mode == SelectionMode::Single {
                    break;
                }
            }
        }
    }

    pub fn select(&mut self, index: usize) -> bool {
        if !self.is_enabled(index) || self.mode == SelectionMode::None {
            return false;
        }
        if self.mode == SelectionMode::Single {
            self.selected.clear();
        }
        self.selected.insert(index)
    }

    pub fn toggle(&mut self, index: usize) -> bool {
        if !self.is_enabled(index) || self.mode == SelectionMode::None {
            return false;
        }
        if self.mode == SelectionMode::Single {
            if self.selected.contains(&index) {
                return false;
            }
            self.selected.clear();
            return self.selected.insert(index);
        }
        if self.selected.remove(&index) {
            false
        } else {
            self.selected.insert(index)
        }
    }

    pub fn handle_key(&mut self, key: InteractionKey) -> Vec<BehaviorAction> {
        let direction = match key {
            InteractionKey::ArrowRight if self.orientation != Orientation::Vertical => Some(1),
            InteractionKey::ArrowLeft if self.orientation != Orientation::Vertical => Some(-1),
            InteractionKey::ArrowDown if self.orientation != Orientation::Horizontal => Some(1),
            InteractionKey::ArrowUp if self.orientation != Orientation::Horizontal => Some(-1),
            InteractionKey::PageDown => Some(10),
            InteractionKey::PageUp => Some(-10),
            _ => None,
        };
        if let Some(delta) = direction {
            if let Some(index) = self.next_enabled(delta) {
                self.active = Some(index);
                let mut actions = vec![BehaviorAction::ActiveChanged(self.active)];
                if self.select_on_focus && self.mode == SelectionMode::Single {
                    self.select(index);
                    actions.push(BehaviorAction::SelectionChanged(self.selected()));
                }
                return actions;
            }
            return Vec::new();
        }

        let active = match key {
            InteractionKey::Home => self.first_enabled(),
            InteractionKey::End => self.last_enabled(),
            _ => None,
        };
        if let Some(index) = active {
            self.active = Some(index);
            let mut actions = vec![BehaviorAction::ActiveChanged(self.active)];
            if self.select_on_focus && self.mode == SelectionMode::Single {
                self.select(index);
                actions.push(BehaviorAction::SelectionChanged(self.selected()));
            }
            return actions;
        }

        if matches!(key, InteractionKey::Enter | InteractionKey::Space) {
            if let Some(index) = self.active.filter(|index| self.is_enabled(*index)) {
                let changed = self.toggle(index);
                let mut actions = Vec::new();
                if changed {
                    actions.push(BehaviorAction::SelectionChanged(self.selected()));
                }
                actions.push(BehaviorAction::Activated(index));
                return actions;
            }
        }
        Vec::new()
    }

    fn first_enabled(&self) -> Option<usize> {
        self.enabled.iter().position(|enabled| *enabled)
    }

    fn last_enabled(&self) -> Option<usize> {
        self.enabled.iter().rposition(|enabled| *enabled)
    }

    fn next_enabled(&self, delta: isize) -> Option<usize> {
        let len = self.enabled.len();
        if len == 0 {
            return None;
        }
        let start = self.active.unwrap_or(0) as isize;
        let stride = delta.abs().max(1);
        let max_steps = if self.wrap {
            len
        } else {
            len.saturating_sub(1)
        };
        for step in 0..max_steps {
            let candidate = start + delta.signum() * (stride + step as isize);
            let candidate = if self.wrap {
                candidate.rem_euclid(len as isize) as usize
            } else if candidate < 0 || candidate >= len as isize {
                continue;
            } else {
                candidate as usize
            };
            if self.enabled[candidate] {
                return Some(candidate);
            }
        }
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckState {
    Unchecked,
    Checked,
    Mixed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CheckModel {
    pub state: CheckState,
    pub disabled: bool,
    pub read_only: bool,
}

impl CheckModel {
    pub const fn new(state: CheckState) -> Self {
        Self {
            state,
            disabled: false,
            read_only: false,
        }
    }

    pub fn activate(&mut self) -> Option<CheckState> {
        if self.disabled || self.read_only {
            return None;
        }
        self.state = if self.state == CheckState::Checked {
            CheckState::Unchecked
        } else {
            CheckState::Checked
        };
        Some(self.state)
    }

    pub fn handle_key(&mut self, key: InteractionKey) -> Option<CheckState> {
        matches!(key, InteractionKey::Space | InteractionKey::Enter)
            .then(|| self.activate())
            .flatten()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComboOption {
    pub value: String,
    pub label: String,
    pub disabled: bool,
    pub group: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComboOptionSelection {
    pub option_value: Option<String>,
    pub option_text: Option<String>,
    pub selected_options: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComboActiveOptionChange {
    pub previous_option: Option<ComboOption>,
    pub next_option: Option<ComboOption>,
}

/// Editable/selectable model for Combobox, Dropdown, Select, SearchBox, and
/// TagPicker. It supports filtered options, freeform input, multiple selection,
/// disabled items, and standard listbox key handling.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComboBoxModel {
    options: Vec<ComboOption>,
    query: String,
    selected: Vec<String>,
    active: Option<usize>,
    typeahead: String,
    typeahead_updated: Option<Instant>,
    open: bool,
    disabled: bool,
    read_only: bool,
    auto_focus: bool,
    freeform: bool,
    multiple: bool,
    filtering: bool,
    editable: bool,
}

impl ComboBoxModel {
    pub fn new(options: Vec<ComboOption>) -> Self {
        Self {
            options,
            query: String::new(),
            selected: Vec::new(),
            active: None,
            typeahead: String::new(),
            typeahead_updated: None,
            open: false,
            disabled: false,
            read_only: false,
            auto_focus: true,
            freeform: false,
            multiple: false,
            filtering: true,
            editable: true,
        }
    }

    pub fn disabled(mut self, value: bool) -> Self {
        self.disabled = value;
        self
    }
    pub fn read_only(mut self, value: bool) -> Self {
        self.read_only = value;
        self
    }
    pub fn auto_focus(mut self, value: bool) -> Self {
        self.auto_focus = value;
        if self.open {
            let selected_active = (!self.multiple)
                .then(|| self.selected.first())
                .flatten()
                .and_then(|selected| {
                    self.options
                        .iter()
                        .position(|option| option.value == *selected)
                });
            self.active = selected_active.or_else(|| {
                self.auto_focus
                    .then(|| self.visible_indexes().first().copied())
                    .flatten()
            });
        }
        self
    }
    pub fn freeform(mut self, value: bool) -> Self {
        self.freeform = value;
        self
    }
    pub fn multiple(mut self, value: bool) -> Self {
        self.multiple = value;
        self
    }
    pub fn filtering(mut self, value: bool) -> Self {
        self.filtering = value;
        self
    }
    /// Makes this a select-only dropdown. Printable keys use type-to-select
    /// instead of modifying the displayed value.
    pub fn editable(mut self, value: bool) -> Self {
        self.editable = value;
        self
    }
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Apply a parent-controlled popup state without emitting interaction
    /// actions; user initiated requests still flow through `open`/`handle_key`.
    pub fn set_open_state(&mut self, value: bool) {
        self.open = value && !self.disabled;
        if self.open {
            let selected_active = (!self.multiple)
                .then(|| self.selected.first())
                .flatten()
                .and_then(|selected| {
                    self.options
                        .iter()
                        .position(|option| option.value == *selected)
                });
            self.active = selected_active.or_else(|| {
                self.auto_focus
                    .then(|| self.visible_indexes().first().copied())
                    .flatten()
            });
        } else {
            self.active = None;
        }
    }
    pub fn is_disabled(&self) -> bool {
        self.disabled
    }
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }
    pub fn set_value(&mut self, value: impl Into<String>) {
        self.query = value.into();
    }
    pub fn options(&self) -> &[ComboOption] {
        &self.options
    }

    /// Replace the option collection without discarding the user's query or
    /// selected values. When the list is open, keep the active option by value
    /// or move to the first visible option if the previous one was removed.
    pub fn set_options(&mut self, options: Vec<ComboOption>) -> Vec<BehaviorAction> {
        let active_value = self
            .active
            .and_then(|index| self.options.get(index))
            .map(|option| option.value.clone());
        self.options = options;
        self.active = active_value
            .as_ref()
            .and_then(|value| {
                self.options
                    .iter()
                    .position(|option| &option.value == value)
            })
            .filter(|index| self.visible_indexes().contains(index));
        if self.open && self.auto_focus && self.active.is_none() {
            self.active = self.visible_indexes().first().copied();
        }
        let next_value = self
            .active
            .and_then(|index| self.options.get(index))
            .map(|option| option.value.as_str());
        if active_value.as_deref() != next_value {
            vec![BehaviorAction::ActiveChanged(self.active)]
        } else {
            Vec::new()
        }
    }

    pub fn option(&self, index: usize) -> Option<&ComboOption> {
        self.options.get(index)
    }
    pub fn is_selected(&self, index: usize) -> bool {
        self.options
            .get(index)
            .is_some_and(|option| self.selected.contains(&option.value))
    }
    pub fn is_multiple(&self) -> bool {
        self.multiple
    }
    pub fn is_editable(&self) -> bool {
        self.editable
    }
    pub fn query(&self) -> &str {
        &self.query
    }
    pub fn selected(&self) -> impl Iterator<Item = &str> {
        self.selected.iter().map(String::as_str)
    }

    pub fn selected_label(&self) -> Option<&str> {
        if self.multiple && self.editable {
            return None;
        }
        self.selected.first().map(|value| {
            self.options
                .iter()
                .find(|option| option.value == *value)
                .map_or(value.as_str(), |option| option.label.as_str())
        })
    }

    pub fn display_value(&self) -> String {
        if self.editable {
            return self.query.clone();
        }
        self.selected
            .iter()
            .filter_map(|value| {
                self.options
                    .iter()
                    .find(|option| option.value == *value)
                    .map(|option| option.label.as_str())
                    .or(Some(value.as_str()))
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub fn active_index(&self) -> Option<usize> {
        self.active
    }

    pub fn set_selected_values(
        &mut self,
        values: impl IntoIterator<Item = String>,
    ) -> Vec<BehaviorAction> {
        self.selected.clear();
        self.query.clear();
        for value in values {
            let exists = self.options.iter().any(|option| option.value == value);
            if exists || self.freeform {
                if !self.selected.contains(&value) {
                    self.selected.push(value.clone());
                }
                if !self.multiple {
                    self.query = String::new();
                    break;
                }
            }
        }
        vec![
            BehaviorAction::SelectionChanged(self.selected_indices()),
            BehaviorAction::SelectedOptionsChanged(self.selected.clone()),
            BehaviorAction::ValueChanged(self.query.clone()),
        ]
    }

    pub fn visible_indexes(&self) -> Vec<usize> {
        self.options
            .iter()
            .enumerate()
            .filter_map(|(index, option)| {
                (!self.filtering
                    || self.query.is_empty()
                    || option
                        .label
                        .to_lowercase()
                        .starts_with(&self.query.trim().to_lowercase()))
                .then_some(index)
            })
            .collect()
    }

    fn navigable_indexes(&self) -> Vec<usize> {
        self.visible_indexes()
    }

    pub fn input(&mut self, value: impl Into<String>) -> Vec<BehaviorAction> {
        self.update_input(value.into(), true)
    }

    /// Apply a native input edit without changing the popup's open state.
    /// React's input onChange does not itself open or close a Combobox; the
    /// key handler decides that before the DOM edit for printable key presses.
    pub fn edit_input(&mut self, value: impl Into<String>) -> Vec<BehaviorAction> {
        self.update_input(value.into(), false)
    }

    fn update_input(&mut self, value: String, open_on_input: bool) -> Vec<BehaviorAction> {
        if self.disabled || self.read_only || !self.editable {
            return Vec::new();
        }
        let was_open = self.open;
        self.query = value;
        let search = self.query.trim().to_lowercase();
        self.active = (!search.is_empty())
            .then(|| {
                self.options
                    .iter()
                    .position(|option| option.label.to_lowercase().starts_with(&search))
            })
            .flatten();
        if open_on_input {
            self.open = true;
        }
        let mut actions = vec![
            BehaviorAction::ValueChanged(self.query.clone()),
            BehaviorAction::ActiveChanged(self.active),
        ];
        if !was_open && self.open {
            actions.push(BehaviorAction::OpenChanged(true));
        }
        if !self.multiple
            && self.selected.len() == 1
            && (self.query.is_empty() || self.active.is_none())
        {
            self.selected.clear();
            actions.push(BehaviorAction::SelectionChanged(Vec::new()));
            actions.push(BehaviorAction::SelectedOptionsChanged(Vec::new()));
            actions.push(BehaviorAction::OptionSelected(ComboOptionSelection {
                option_value: None,
                option_text: None,
                selected_options: Vec::new(),
            }));
        }
        actions
    }

    pub fn open(&mut self) -> Vec<BehaviorAction> {
        if self.disabled || self.open {
            return Vec::new();
        }
        self.open = true;
        let selected_active = (!self.multiple)
            .then(|| self.selected.first())
            .flatten()
            .and_then(|value| {
                self.options
                    .iter()
                    .position(|option| option.value == *value)
            });
        self.active = selected_active.or_else(|| {
            self.auto_focus
                .then(|| self.navigable_indexes().first().copied())
                .flatten()
        });
        vec![
            BehaviorAction::OpenChanged(true),
            BehaviorAction::ActiveChanged(self.active),
        ]
    }

    pub fn clear(&mut self) -> Vec<BehaviorAction> {
        if self.disabled || self.read_only {
            return Vec::new();
        }
        self.query.clear();
        self.selected.clear();
        self.active = self.navigable_indexes().first().copied();
        vec![
            BehaviorAction::ValueChanged(String::new()),
            BehaviorAction::SelectionChanged(Vec::new()),
            BehaviorAction::SelectedOptionsChanged(Vec::new()),
            BehaviorAction::OptionSelected(ComboOptionSelection {
                option_value: None,
                option_text: None,
                selected_options: Vec::new(),
            }),
        ]
    }

    /// Clear selected options while retaining the current input text.
    pub fn clear_selection(&mut self) -> Vec<BehaviorAction> {
        if self.disabled || self.read_only || self.selected.is_empty() {
            return Vec::new();
        }
        self.selected.clear();
        vec![
            BehaviorAction::SelectionChanged(Vec::new()),
            BehaviorAction::SelectedOptionsChanged(Vec::new()),
            BehaviorAction::OptionSelected(ComboOptionSelection {
                option_value: None,
                option_text: None,
                selected_options: Vec::new(),
            }),
        ]
    }

    /// Apply the blur contract of Fluent's editable input trigger.
    pub fn blur(&mut self) -> Vec<BehaviorAction> {
        if self.open {
            return self.handle_key(InteractionKey::Escape);
        }
        self.blur_input()
    }

    /// Apply the input-trigger blur behavior without closing an open listbox.
    /// The React root owns popup dismissal; the input only commits or clears
    /// draft text while the popup is already collapsed.
    pub fn blur_input(&mut self) -> Vec<BehaviorAction> {
        if self.open {
            return Vec::new();
        }
        if self.freeform || self.query.is_empty() {
            return Vec::new();
        }
        if let Some(index) = self.active.filter(|index| {
            self.options
                .get(*index)
                .is_some_and(|option| option.label.trim().eq_ignore_ascii_case(self.query.trim()))
        }) {
            if self.options[index].disabled {
                self.query.clear();
                self.active = None;
                return vec![
                    BehaviorAction::ValueChanged(String::new()),
                    BehaviorAction::ActiveChanged(None),
                ];
            }
            return self.choose(index);
        }
        self.query.clear();
        self.active = None;
        vec![
            BehaviorAction::ValueChanged(String::new()),
            BehaviorAction::ActiveChanged(None),
        ]
    }

    pub fn handle_key(&mut self, key: InteractionKey) -> Vec<BehaviorAction> {
        if self.disabled {
            return Vec::new();
        }
        match key {
            InteractionKey::Escape if self.open => {
                self.open = false;
                self.active = None;
                if !self.freeform {
                    self.query.clear();
                }
                vec![
                    BehaviorAction::OpenChanged(false),
                    BehaviorAction::ActiveChanged(None),
                    BehaviorAction::ValueChanged(self.query.clone()),
                ]
            }
            InteractionKey::ArrowDown | InteractionKey::ArrowUp => {
                if !self.open {
                    return self.open();
                }
                let indexes = self.navigable_indexes();
                if indexes.is_empty() {
                    return Vec::new();
                }
                let current = self
                    .active
                    .and_then(|current| indexes.iter().position(|index| *index == current));
                let next = match (key, current) {
                    (InteractionKey::ArrowDown, Some(current)) => {
                        (current + 1).min(indexes.len() - 1)
                    }
                    (InteractionKey::ArrowUp, Some(current)) => current.saturating_sub(1),
                    (InteractionKey::ArrowDown, None) => 0,
                    (InteractionKey::ArrowUp, None) => 0,
                    _ => unreachable!(),
                };
                self.active = Some(indexes[next]);
                vec![BehaviorAction::ActiveChanged(self.active)]
            }
            InteractionKey::Home if self.open => self.move_active_to_edge(false),
            InteractionKey::End if self.open => self.move_active_to_edge(true),
            InteractionKey::PageDown if self.open => self.move_active_by(10),
            InteractionKey::PageUp if self.open => self.move_active_by(-10),
            InteractionKey::Enter if !self.open => self.open(),
            InteractionKey::Enter if self.multiple => self
                .active
                .map_or_else(Vec::new, |index| self.choose(index)),
            InteractionKey::Enter => self.close_select(),
            InteractionKey::Tab => {
                let mut actions = if self.multiple {
                    Vec::new()
                } else if let Some(index) = self.active {
                    self.choose(index)
                } else {
                    Vec::new()
                };
                if self.open {
                    self.open = false;
                    self.active = None;
                    actions.push(BehaviorAction::OpenChanged(false));
                    actions.push(BehaviorAction::ActiveChanged(None));
                    if !self.freeform {
                        self.query.clear();
                        actions.push(BehaviorAction::ValueChanged(String::new()));
                    }
                }
                actions
            }
            InteractionKey::Space if self.open && self.multiple => self
                .active
                .map_or_else(Vec::new, |index| self.choose(index)),
            InteractionKey::Space if self.open => self.close_select(),
            InteractionKey::Space if self.editable && self.freeform && !self.read_only => {
                let mut query = self.query.clone();
                query.push(' ');
                self.input(query)
            }
            InteractionKey::Space if !self.open => self.open(),
            InteractionKey::Backspace
                if !self.read_only && self.multiple && self.query.is_empty() =>
            {
                if self.selected.pop().is_some() {
                    vec![
                        BehaviorAction::SelectionChanged(self.selected_indices()),
                        BehaviorAction::SelectedOptionsChanged(self.selected.clone()),
                    ]
                } else {
                    Vec::new()
                }
            }
            InteractionKey::Backspace if !self.read_only && !self.query.is_empty() => {
                let mut query = self.query.clone();
                query.pop();
                self.input(query)
            }
            InteractionKey::Character(ch) if !self.read_only => {
                if !self.editable {
                    return self.type_to_select(ch);
                }
                let mut query = self.query.clone();
                query.push(ch);
                self.input(query)
            }
            _ => Vec::new(),
        }
    }

    pub fn choose(&mut self, index: usize) -> Vec<BehaviorAction> {
        if self.disabled
            || self.read_only
            || self.options.get(index).is_none_or(|option| option.disabled)
        {
            return Vec::new();
        }
        let was_open = self.open;
        let previous_active = self.active;
        self.active = Some(index);
        let value = self.options[index].value.clone();
        if self.multiple {
            if let Some(selected_index) =
                self.selected.iter().position(|selected| selected == &value)
            {
                self.selected.remove(selected_index);
            } else {
                self.selected.push(value.clone());
            }
        } else {
            self.selected.clear();
            self.selected.push(value.clone());
            self.query.clear();
            self.open = false;
            self.active = None;
        }
        let mut actions = Vec::new();
        if previous_active != Some(index) {
            actions.push(BehaviorAction::ActiveChanged(Some(index)));
        }
        actions.extend([
            BehaviorAction::SelectionChanged(self.selected_indices()),
            BehaviorAction::SelectedOptionsChanged(self.selected.clone()),
            BehaviorAction::OptionSelected(ComboOptionSelection {
                option_value: Some(value),
                option_text: Some(self.options[index].label.clone()),
                selected_options: self.selected.clone(),
            }),
        ]);
        if !self.multiple {
            if was_open {
                actions.push(BehaviorAction::OpenChanged(false));
            }
            actions.push(BehaviorAction::ActiveChanged(None));
            actions.push(BehaviorAction::ValueChanged(String::new()));
        }
        actions
    }

    fn commit_active(&mut self) -> Vec<BehaviorAction> {
        if let Some(index) = self.active {
            return self.choose(index);
        }
        Vec::new()
    }

    pub fn close_select(&mut self) -> Vec<BehaviorAction> {
        if self.multiple {
            return self
                .active
                .map_or_else(Vec::new, |index| self.choose(index));
        }
        if self
            .active
            .and_then(|index| self.options.get(index))
            .is_some_and(|option| option.disabled)
        {
            return Vec::new();
        }
        let mut actions = Vec::new();
        if self.freeform && self.active.is_none() && !self.query.is_empty() {
            let value = self.query.clone();
            if self.selected.len() != 1 || self.selected[0] != value {
                self.selected.clear();
                self.selected.push(value.clone());
                actions.push(BehaviorAction::SelectionChanged(Vec::new()));
                actions.push(BehaviorAction::SelectedOptionsChanged(vec![value.clone()]));
                actions.push(BehaviorAction::ValueChanged(value));
            }
        }
        actions.extend(self.commit_active());
        if self.open {
            self.open = false;
            self.active = None;
            actions.push(BehaviorAction::OpenChanged(false));
            actions.push(BehaviorAction::ActiveChanged(None));
            if !self.freeform {
                self.query.clear();
                actions.push(BehaviorAction::ValueChanged(String::new()));
            }
        }
        actions
    }

    fn move_active_to_edge(&mut self, last: bool) -> Vec<BehaviorAction> {
        self.active = if last {
            self.navigable_indexes().last().copied()
        } else {
            self.navigable_indexes().first().copied()
        };
        vec![BehaviorAction::ActiveChanged(self.active)]
    }

    fn move_active_by(&mut self, delta: isize) -> Vec<BehaviorAction> {
        let indexes = self.navigable_indexes();
        if indexes.is_empty() {
            return Vec::new();
        }
        let current = self
            .active
            .and_then(|active| indexes.iter().position(|index| *index == active))
            .unwrap_or(0);
        let next = (current as isize + delta).clamp(0, indexes.len() as isize - 1) as usize;
        self.active = Some(indexes[next]);
        vec![BehaviorAction::ActiveChanged(self.active)]
    }

    pub fn type_to_select(&mut self, character: char) -> Vec<BehaviorAction> {
        if self.disabled || self.read_only || character.is_control() {
            return Vec::new();
        }
        if self
            .typeahead_updated
            .is_some_and(|updated| updated.elapsed() > Duration::from_millis(500))
        {
            self.typeahead.clear();
        }
        self.typeahead.push(character);
        self.typeahead_updated = Some(Instant::now());
        let repeated_character = self
            .typeahead
            .chars()
            .all(|typed| typed.eq_ignore_ascii_case(&character));
        let query = if repeated_character {
            character.to_lowercase().to_string()
        } else {
            self.typeahead.to_lowercase()
        };
        let was_open = self.open;
        if !was_open {
            return self.open();
        }
        let active_position = self.active.unwrap_or(0);
        let start = if repeated_character && self.typeahead.chars().count() > 1 {
            active_position.saturating_add(1)
        } else {
            active_position
        };
        let match_index = (0..self.options.len())
            .map(|offset| (start + offset) % self.options.len().max(1))
            .find(|index| {
                self.options[*index]
                    .label
                    .to_lowercase()
                    .starts_with(&query)
            });
        self.active = match_index;
        vec![BehaviorAction::ActiveChanged(self.active)]
    }

    fn selected_indices(&self) -> Vec<usize> {
        self.selected
            .iter()
            .filter_map(|value| {
                self.options
                    .iter()
                    .position(|option| &option.value == value)
            })
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NumericControlModel {
    pub value: f64,
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub disabled: bool,
    pub read_only: bool,
    pub vertical: bool,
}

impl NumericControlModel {
    pub fn new(value: f64, min: f64, max: f64, step: f64) -> Self {
        let min = min.min(max);
        let max = max.max(min);
        Self {
            value: value.clamp(min, max),
            min,
            max,
            step: step.abs().max(f64::EPSILON),
            disabled: false,
            read_only: false,
            vertical: false,
        }
    }

    pub fn set_value(&mut self, value: f64) -> Option<f64> {
        if self.disabled || self.read_only {
            return None;
        }
        let value = value.clamp(self.min, self.max);
        if (value - self.value).abs() <= f64::EPSILON {
            return None;
        }
        self.value = value;
        Some(value)
    }

    pub fn handle_key(&mut self, key: InteractionKey) -> Option<f64> {
        if self.disabled || self.read_only {
            return None;
        }
        let next = match key {
            InteractionKey::ArrowRight | InteractionKey::ArrowUp if !self.vertical => {
                self.value + self.step
            }
            InteractionKey::ArrowRight if self.vertical => return None,
            InteractionKey::ArrowLeft | InteractionKey::ArrowDown if !self.vertical => {
                self.value - self.step
            }
            InteractionKey::ArrowDown if self.vertical => self.value + self.step,
            InteractionKey::ArrowUp if self.vertical => self.value - self.step,
            InteractionKey::PageUp => self.value + self.step * 10.0,
            InteractionKey::PageDown => self.value - self.step * 10.0,
            InteractionKey::Home => self.min,
            InteractionKey::End => self.max,
            _ => return None,
        };
        self.set_value(next)
    }
}

/// Controlled single-line, multiline, and search text state. It enforces
/// maximum length and prevents edits while disabled or read-only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextInputModel {
    value: String,
    pub disabled: bool,
    pub read_only: bool,
    pub required: bool,
    pub invalid: bool,
    pub multiline: bool,
    pub max_length: Option<usize>,
}

impl TextInputModel {
    pub fn new(value: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            disabled: false,
            read_only: false,
            required: false,
            invalid: false,
            multiline: false,
            max_length: None,
        }
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    pub fn set_value(&mut self, value: impl Into<String>) -> Option<BehaviorAction> {
        if self.disabled || self.read_only {
            return None;
        }
        let mut value = value.into();
        if let Some(limit) = self.max_length {
            value.truncate(
                value
                    .char_indices()
                    .nth(limit)
                    .map_or(value.len(), |(index, _)| index),
            );
        }
        if self.value == value {
            return None;
        }
        self.value = value;
        Some(BehaviorAction::ValueChanged(self.value.clone()))
    }

    pub fn clear(&mut self) -> Option<BehaviorAction> {
        self.set_value("")
    }

    pub fn handle_key(&mut self, key: InteractionKey) -> Vec<BehaviorAction> {
        if self.disabled || self.read_only {
            return Vec::new();
        }
        match key {
            InteractionKey::Backspace => {
                self.value.pop();
                vec![BehaviorAction::ValueChanged(self.value.clone())]
            }
            InteractionKey::Character(character) => {
                let mut next = self.value.clone();
                next.push(character);
                self.set_value(next).into_iter().collect()
            }
            InteractionKey::Enter if !self.multiline => vec![BehaviorAction::Activated(0)],
            _ => Vec::new(),
        }
    }
}

/// Controlled star/step rating used by Rating and read-only RatingDisplay.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RatingModel {
    pub value: f64,
    pub max: f64,
    pub step: f64,
    pub disabled: bool,
    pub read_only: bool,
}

impl RatingModel {
    pub fn new(value: f64, max: f64, step: f64) -> Self {
        let max = max.max(1.0);
        let step = step.abs().max(f64::EPSILON);
        Self {
            value: value.clamp(0.0, max),
            max,
            step,
            disabled: false,
            read_only: false,
        }
    }

    pub fn set_value(&mut self, value: f64) -> Option<f64> {
        if self.disabled || self.read_only {
            return None;
        }
        let value = (value / self.step)
            .round()
            .mul_add(self.step, 0.0)
            .clamp(0.0, self.max);
        if (self.value - value).abs() < f64::EPSILON {
            return None;
        }
        self.value = value;
        Some(value)
    }

    pub fn handle_key(&mut self, key: InteractionKey) -> Option<f64> {
        let next = match key {
            InteractionKey::ArrowRight | InteractionKey::ArrowUp => self.value + self.step,
            InteractionKey::ArrowLeft | InteractionKey::ArrowDown => self.value - self.step,
            InteractionKey::Home => 0.0,
            InteractionKey::End => self.max,
            _ => return None,
        };
        self.set_value(next)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisclosureModel {
    count: usize,
    disabled: BTreeSet<usize>,
    open: BTreeSet<usize>,
    active: Option<usize>,
    multiple: bool,
    collapsible: bool,
    navigation: Option<AccordionNavigation>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccordionNavigation {
    Linear,
    Circular,
}

impl DisclosureModel {
    pub fn new(count: usize, multiple: bool) -> Self {
        Self {
            count,
            disabled: BTreeSet::new(),
            open: BTreeSet::new(),
            active: (count > 0).then_some(0),
            multiple,
            collapsible: false,
            navigation: None,
        }
    }
    pub fn collapsible(mut self, collapsible: bool) -> Self {
        self.collapsible = collapsible;
        self
    }
    pub fn navigation(mut self, navigation: Option<AccordionNavigation>) -> Self {
        self.navigation = navigation;
        self
    }
    pub fn multiple(mut self, multiple: bool) -> Self {
        self.multiple = multiple;
        if !multiple && self.open.len() > 1 {
            let first = self.open.first().copied();
            self.open.clear();
            self.open.extend(first);
        }
        self
    }
    pub fn disable(&mut self, index: usize) {
        if index < self.count {
            self.disabled.insert(index);
            if self.active == Some(index) {
                self.active = (0..self.count).find(|candidate| !self.disabled.contains(candidate));
            }
        }
    }
    pub fn is_open(&self, index: usize) -> bool {
        self.open.contains(&index)
    }
    pub fn is_collapsible(&self) -> bool {
        self.collapsible
    }
    pub fn active(&self) -> Option<usize> {
        self.active
    }

    pub fn set_active(&mut self, index: usize) {
        if index < self.count && !self.disabled.contains(&index) {
            self.active = Some(index);
        }
    }

    pub fn open_items(&self) -> Vec<usize> {
        self.open.iter().copied().collect()
    }

    pub fn set_open_items(&mut self, indexes: impl IntoIterator<Item = usize>) {
        self.open.clear();
        for index in indexes {
            if index < self.count {
                self.open.insert(index);
                if !self.multiple {
                    break;
                }
            }
        }
    }

    pub fn toggle(&mut self, index: usize) -> Vec<BehaviorAction> {
        if index >= self.count || self.disabled.contains(&index) {
            return Vec::new();
        }
        let was_open = self.open.contains(&index);
        if self.multiple {
            if self.open.contains(&index) {
                if self.open.len() > 1 || self.collapsible {
                    self.open.remove(&index);
                }
            } else {
                self.open.insert(index);
            }
        } else if self.open.contains(&index) {
            if self.collapsible {
                self.open.clear();
            }
        } else {
            self.open.clear();
            self.open.insert(index);
        }
        if self.open.contains(&index) == was_open {
            return Vec::new();
        }
        vec![BehaviorAction::OpenChanged(self.open.contains(&index))]
    }

    pub fn handle_key(&mut self, key: InteractionKey) -> Vec<BehaviorAction> {
        let current = self.active.unwrap_or(0);
        let next = match key {
            InteractionKey::Home if self.navigation.is_some() => {
                (0..self.count).find(|index| !self.disabled.contains(index))
            }
            InteractionKey::End if self.navigation.is_some() => (0..self.count)
                .rev()
                .find(|index| !self.disabled.contains(index)),
            InteractionKey::ArrowDown if self.navigation.is_some() => self.next_enabled(current, 1),
            InteractionKey::ArrowUp if self.navigation.is_some() => self.next_enabled(current, -1),
            InteractionKey::Enter | InteractionKey::Space => return self.toggle(current),
            _ => return Vec::new(),
        };
        let Some(next) = next else {
            return Vec::new();
        };
        if self.active == Some(next) {
            return Vec::new();
        }
        self.active = Some(next);
        vec![BehaviorAction::ActiveChanged(Some(next))]
    }

    fn next_enabled(&self, start: usize, direction: isize) -> Option<usize> {
        if self.count == 0 {
            return None;
        }
        for step in 1..=self.count {
            let candidate = start as isize + direction * step as isize;
            let index = match self.navigation {
                Some(AccordionNavigation::Circular) => {
                    candidate.rem_euclid(self.count as isize) as usize
                }
                _ if candidate >= 0 && candidate < self.count as isize => candidate as usize,
                _ => continue,
            };
            if !self.disabled.contains(&index) {
                return Some(index);
            }
        }
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayKind {
    Dialog,
    Drawer,
    Popover,
    TeachingPopover,
    Menu,
    Tooltip,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DismissReason {
    Escape,
    OutsideClick,
    Trigger,
    Explicit,
    Timeout,
}

/// Dismissal and focus-return policy shared by overlays. `modal` traps tab
/// traversal; only the topmost opened overlay should receive Escape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OverlayModel {
    pub kind: OverlayKind,
    pub open: bool,
    pub modal: bool,
    pub dismiss_on_escape: bool,
    pub dismiss_on_outside_click: bool,
    pub prevent_close: bool,
    pub return_focus: bool,
}

impl OverlayModel {
    pub fn new(kind: OverlayKind) -> Self {
        Self {
            kind,
            open: false,
            modal: matches!(kind, OverlayKind::Dialog),
            dismiss_on_escape: true,
            dismiss_on_outside_click: true,
            prevent_close: false,
            return_focus: true,
        }
    }
    pub fn show(&mut self) -> Option<BehaviorAction> {
        if self.open {
            return None;
        }
        self.open = true;
        Some(BehaviorAction::OpenChanged(true))
    }
    pub fn dismiss(&mut self, reason: DismissReason) -> Vec<BehaviorAction> {
        if !self.open || self.prevent_close {
            return Vec::new();
        }
        if reason == DismissReason::Escape && !self.dismiss_on_escape {
            return Vec::new();
        }
        if reason == DismissReason::OutsideClick && !self.dismiss_on_outside_click {
            return Vec::new();
        }
        self.open = false;
        let mut actions = vec![
            BehaviorAction::OpenChanged(false),
            BehaviorAction::Dismissed,
        ];
        if self.return_focus {
            actions.push(BehaviorAction::FocusReturned);
        }
        actions
    }
    pub fn handle_key(&mut self, key: InteractionKey) -> Vec<BehaviorAction> {
        if key == InteractionKey::Escape {
            self.dismiss(DismissReason::Escape)
        } else {
            Vec::new()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastIntent {
    Neutral,
    Success,
    Warning,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToastLifecycle {
    pub intent: ToastIntent,
    pub timeout_ms: Option<u64>,
    pub elapsed_ms: u64,
    pub paused_by_hover: bool,
    pub paused_by_window: bool,
    pub dismissed: bool,
}

impl ToastLifecycle {
    pub fn new(intent: ToastIntent, timeout_ms: Option<u64>) -> Self {
        Self {
            intent,
            timeout_ms,
            elapsed_ms: 0,
            paused_by_hover: false,
            paused_by_window: false,
            dismissed: false,
        }
    }
    pub fn advance(&mut self, elapsed_ms: u64) -> bool {
        if self.dismissed || self.paused_by_hover || self.paused_by_window {
            return false;
        }
        self.elapsed_ms = self.elapsed_ms.saturating_add(elapsed_ms);
        if self
            .timeout_ms
            .is_some_and(|timeout| self.elapsed_ms >= timeout)
        {
            self.dismissed = true;
        }
        self.dismissed
    }
    pub fn pause_hover(&mut self, paused: bool) {
        self.paused_by_hover = paused;
    }
    pub fn pause_window(&mut self, paused: bool) {
        self.paused_by_window = paused;
    }
    pub fn dismiss(&mut self) {
        self.dismissed = true;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CarouselModel {
    pub item_count: usize,
    pub active: usize,
    pub loop_navigation: bool,
    pub autoplay: bool,
    pub paused: bool,
    pub reduced_motion: bool,
}

impl CarouselModel {
    pub fn new(item_count: usize) -> Self {
        Self {
            item_count,
            active: 0,
            loop_navigation: true,
            autoplay: false,
            paused: false,
            reduced_motion: false,
        }
    }
    pub fn select(&mut self, index: usize) -> bool {
        if index >= self.item_count || index == self.active {
            return false;
        }
        self.active = index;
        true
    }
    pub fn next(&mut self) -> bool {
        if self.item_count <= 1 {
            return false;
        }
        self.move_next()
    }
    pub fn advance_autoplay(&mut self) -> bool {
        if !self.autoplay || self.paused || self.reduced_motion {
            return false;
        }
        self.move_next()
    }
    fn move_next(&mut self) -> bool {
        if self.active + 1 < self.item_count {
            self.active += 1;
            true
        } else if self.loop_navigation {
            self.active = 0;
            true
        } else {
            false
        }
    }
    pub fn previous(&mut self) -> bool {
        if self.item_count <= 1 {
            return false;
        }
        if self.active > 0 {
            self.active -= 1;
            true
        } else if self.loop_navigation {
            self.active = self.item_count - 1;
            true
        } else {
            false
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeNode {
    pub id: String,
    pub parent: Option<String>,
    pub disabled: bool,
    pub expandable: bool,
}

/// Flattened tree navigation model for Tree and tree-grid modes. Collapsed
/// descendants are excluded from keyboard movement, while selected IDs remain
/// stable across insertion/reordering.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeModel {
    nodes: Vec<TreeNode>,
    open: BTreeSet<String>,
    selected: BTreeSet<String>,
    active: Option<String>,
    multiple: bool,
}

impl TreeModel {
    pub fn new(nodes: Vec<TreeNode>, multiple: bool) -> Self {
        let active = nodes
            .iter()
            .find(|node| !node.disabled)
            .map(|node| node.id.clone());
        Self {
            nodes,
            open: BTreeSet::new(),
            selected: BTreeSet::new(),
            active,
            multiple,
        }
    }
    pub fn active(&self) -> Option<&str> {
        self.active.as_deref()
    }
    pub fn selected(&self) -> impl Iterator<Item = &str> {
        self.selected.iter().map(String::as_str)
    }
    pub fn is_open(&self, id: &str) -> bool {
        self.open.contains(id)
    }
    pub fn visible_ids(&self) -> Vec<&str> {
        let mut visible = Vec::new();
        let mut hidden_parent: Option<&str> = None;
        for node in &self.nodes {
            if hidden_parent.is_some_and(|parent| is_descendant_of(node, parent, &self.nodes)) {
                continue;
            }
            hidden_parent = None;
            visible.push(node.id.as_str());
            if node.expandable && !self.open.contains(&node.id) {
                hidden_parent = Some(node.id.as_str());
            }
        }
        visible
    }
    pub fn toggle_open(&mut self, id: &str) -> bool {
        let Some(node) = self
            .nodes
            .iter()
            .find(|node| node.id == id && node.expandable && !node.disabled)
        else {
            return false;
        };
        let id = node.id.clone();
        if !self.open.remove(&id) {
            self.open.insert(id);
        }
        true
    }
    pub fn select_active(&mut self) -> bool {
        let Some(active) = self.active.clone() else {
            return false;
        };
        let Some(node) = self
            .nodes
            .iter()
            .find(|node| node.id == active && !node.disabled)
        else {
            return false;
        };
        let id = node.id.clone();
        if self.multiple {
            if !self.selected.remove(&id) {
                self.selected.insert(id);
            }
        } else {
            self.selected.clear();
            self.selected.insert(id);
        }
        true
    }
    pub fn handle_key(&mut self, key: InteractionKey) -> bool {
        let visible = self
            .visible_ids()
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let Some(active) = self.active.clone() else {
            return false;
        };
        let Some(index) = visible.iter().position(|id| id == &active) else {
            return false;
        };
        match key {
            InteractionKey::ArrowDown | InteractionKey::ArrowUp => {
                let direction = if key == InteractionKey::ArrowDown {
                    1isize
                } else {
                    -1isize
                };
                for step in 1..=visible.len() {
                    let candidate = (index as isize + direction * step as isize)
                        .rem_euclid(visible.len() as isize)
                        as usize;
                    let id = &visible[candidate];
                    if self
                        .nodes
                        .iter()
                        .any(|node| &node.id == id && !node.disabled)
                    {
                        self.active = Some(id.clone());
                        return true;
                    }
                }
                false
            }
            InteractionKey::ArrowRight => {
                let expandable = self
                    .nodes
                    .iter()
                    .any(|node| node.id == active && node.expandable);
                if expandable && !self.open.contains(&active) {
                    self.toggle_open(&active)
                } else if let Some(child) = self
                    .nodes
                    .iter()
                    .find(|node| node.parent.as_deref() == Some(active.as_str()) && !node.disabled)
                {
                    self.active = Some(child.id.clone());
                    true
                } else {
                    false
                }
            }
            InteractionKey::ArrowLeft => {
                if self.open.contains(&active) {
                    self.toggle_open(&active)
                } else if let Some(parent) = self
                    .nodes
                    .iter()
                    .find(|node| node.id == active)
                    .and_then(|node| node.parent.clone())
                {
                    self.active = Some(parent);
                    true
                } else {
                    false
                }
            }
            InteractionKey::Enter | InteractionKey::Space => self.select_active(),
            InteractionKey::Home => {
                self.active = visible
                    .iter()
                    .find(|id| {
                        self.nodes
                            .iter()
                            .any(|node| node.id.as_str() == id.as_str() && !node.disabled)
                    })
                    .cloned();
                self.active.is_some()
            }
            InteractionKey::End => {
                self.active = visible
                    .iter()
                    .rev()
                    .find(|id| {
                        self.nodes
                            .iter()
                            .any(|node| node.id.as_str() == id.as_str() && !node.disabled)
                    })
                    .cloned();
                self.active.is_some()
            }
            _ => false,
        }
    }
}

fn is_descendant_of(node: &TreeNode, ancestor: &str, nodes: &[TreeNode]) -> bool {
    let mut current = node.parent.as_deref();
    while let Some(parent) = current {
        if parent == ancestor {
            return true;
        }
        current = nodes
            .iter()
            .find(|candidate| candidate.id == parent)
            .and_then(|candidate| candidate.parent.as_deref());
    }
    false
}
