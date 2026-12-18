//! Shared native GPUI implementation for the pinned Fluent component catalog.
//!
//! The component catalogue is versioned from the upstream Storybook index. This
//! renderer provides a common Fluent surface, interaction, and accessibility
//! contract; stateful composites keep their state in the behavior models.

use gpui::prelude::*;
use gpui::{App, ClickEvent, Div, ElementId, SharedString, Stateful, Toggled, Window, div, px};

use crate::{
    Color, ResolvedTheme,
    foundations::{Elevation, Spacing},
};

use super::{ComponentFamily, ComponentKind};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ComponentSize {
    Small,
    #[default]
    Medium,
    Large,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ComponentAppearance {
    #[default]
    Default,
    Primary,
    Secondary,
    Outline,
    Subtle,
    Transparent,
    Danger,
}

/// Fluent styled GPUI root for every component in the imported Storybook
/// catalogue. Consumers own the model and feed its current state into this
/// declarative renderer on each GPUI render pass.
pub struct NativeComponent {
    kind: ComponentKind,
    id: ElementId,
    label: SharedString,
    description: Option<SharedString>,
    value: Option<SharedString>,
    placeholder: Option<SharedString>,
    theme: ResolvedTheme,
    size: ComponentSize,
    appearance: ComponentAppearance,
    disabled: bool,
    disabled_focusable: bool,
    selected: Option<bool>,
    expanded: Option<bool>,
    toggled: Option<Toggled>,
    loading: bool,
    required: bool,
    invalid: bool,
    numeric_value: Option<f64>,
    numeric_range: Option<(f64, f64, f64)>,
    on_click: Option<Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
}

impl NativeComponent {
    pub fn new(
        kind: ComponentKind,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            kind,
            id: id.into(),
            label: label.into(),
            description: None,
            value: None,
            placeholder: None,
            theme,
            size: ComponentSize::Medium,
            appearance: ComponentAppearance::Default,
            disabled: false,
            disabled_focusable: false,
            selected: None,
            expanded: None,
            toggled: None,
            loading: false,
            required: false,
            invalid: false,
            numeric_value: None,
            numeric_range: None,
            on_click: None,
        }
    }

    pub fn kind(&self) -> ComponentKind {
        self.kind
    }
    pub fn size(mut self, size: ComponentSize) -> Self {
        self.size = size;
        self
    }
    pub fn appearance(mut self, appearance: ComponentAppearance) -> Self {
        self.appearance = appearance;
        self
    }
    pub fn description(mut self, value: impl Into<SharedString>) -> Self {
        self.description = Some(value.into());
        self
    }
    pub fn value(mut self, value: impl Into<SharedString>) -> Self {
        self.value = Some(value.into());
        self
    }
    pub fn placeholder(mut self, value: impl Into<SharedString>) -> Self {
        self.placeholder = Some(value.into());
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    /// Keep a disabled interactive root in the tab order without attaching
    /// activation handlers, matching Fluent's `disabledFocusable` contract.
    pub fn disabled_focusable(mut self, disabled_focusable: bool) -> Self {
        self.disabled_focusable = disabled_focusable;
        self
    }
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = Some(selected);
        self
    }
    pub fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = Some(expanded);
        self
    }
    pub fn checked(mut self, checked: Toggled) -> Self {
        self.toggled = Some(checked);
        self
    }
    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }
    pub fn required(mut self, required: bool) -> Self {
        self.required = required;
        self
    }
    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }
    pub fn numeric_value(mut self, value: f64) -> Self {
        self.numeric_value = Some(value);
        self
    }
    pub fn numeric_range(mut self, min: f64, max: f64, step: f64) -> Self {
        self.numeric_range = Some((min, max, step));
        self
    }
    pub fn on_click(
        mut self,
        listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(listener));
        self
    }

    pub fn render(self) -> Stateful<Div> {
        let label = if self.required {
            format!("{} *", self.label)
        } else {
            self.label.to_string()
        };
        self.render_content(label)
    }

    fn render_content(self, content: impl IntoElement) -> Stateful<Div> {
        let colors = self.theme.colors;
        let interactive = is_interactive(self.kind);
        let (height, horizontal_padding, font_size) = match self.size {
            ComponentSize::Small => (24.0, Spacing::SMALL, 12.0),
            ComponentSize::Medium => (32.0, Spacing::MEDIUM, 14.0),
            ComponentSize::Large => (40.0, Spacing::LARGE, 16.0),
        };

        let (mut background, mut foreground, mut border) = match self.appearance {
            ComponentAppearance::Primary => (
                colors.brand_background,
                colors.foreground_on_brand,
                colors.brand_background,
            ),
            ComponentAppearance::Secondary => {
                (colors.background2, colors.foreground1, colors.stroke1)
            }
            ComponentAppearance::Outline => {
                (colors.background1, colors.foreground1, colors.stroke1)
            }
            ComponentAppearance::Subtle => {
                (Color::TRANSPARENT, colors.foreground1, Color::TRANSPARENT)
            }
            ComponentAppearance::Transparent => {
                (Color::TRANSPARENT, colors.foreground1, Color::TRANSPARENT)
            }
            ComponentAppearance::Danger => (
                colors.background2,
                colors.danger_foreground,
                colors.danger_foreground,
            ),
            ComponentAppearance::Default => match self.kind.family() {
                ComponentFamily::Action => (colors.background2, colors.foreground1, colors.stroke1),
                ComponentFamily::Input => (colors.background1, colors.foreground1, colors.stroke1),
                ComponentFamily::Overlay => {
                    (colors.background1, colors.foreground1, colors.stroke2)
                }
                ComponentFamily::Feedback => {
                    (colors.background2, colors.foreground1, colors.stroke2)
                }
                ComponentFamily::Navigation
                | ComponentFamily::Data
                | ComponentFamily::Layout
                | ComponentFamily::Provider => {
                    (Color::TRANSPARENT, colors.foreground1, Color::TRANSPARENT)
                }
            },
        };

        if self.disabled {
            background = colors.background2;
            foreground = colors.foreground_disabled;
            border = colors.stroke2;
        } else if self.invalid {
            border = colors.danger_foreground;
        } else if self.selected == Some(true) {
            background = colors.background1_selected;
            foreground = colors.foreground1;
            border = colors.stroke1;
        }

        let mut root = div()
            .id(self.id)
            .flex()
            .items_center()
            .gap(px(Spacing::SMALL))
            .min_h(px(height))
            .px(px(horizontal_padding))
            .rounded_md()
            .border_1()
            .border_color(border.to_gpui())
            .bg(background.to_gpui())
            .text_color(foreground.to_gpui())
            .text_size(px(font_size))
            .font_weight(gpui::FontWeight::NORMAL);

        if matches!(
            self.kind,
            ComponentKind::Card
                | ComponentKind::Dialog
                | ComponentKind::Drawer
                | ComponentKind::Popover
                | ComponentKind::TeachingPopover
                | ComponentKind::Tooltip
        ) {
            root = root.rounded_lg();
        }
        if matches!(
            self.kind,
            ComponentKind::Badge
                | ComponentKind::CounterBadge
                | ComponentKind::PresenceBadge
                | ComponentKind::Tag
                | ComponentKind::InteractionTag
        ) {
            root = root.rounded_full().px(px(Spacing::SMALL));
        }
        if matches!(
            self.kind,
            ComponentKind::Card
                | ComponentKind::Dialog
                | ComponentKind::Drawer
                | ComponentKind::Popover
                | ComponentKind::TeachingPopover
        ) {
            root = root.shadow(Elevation::Level4.gpui_shadows(&self.theme));
        }
        if matches!(self.kind, ComponentKind::Divider) {
            root = root
                .h(px(1.0))
                .min_h(px(1.0))
                .px(px(0.0))
                .border_0()
                .bg(colors.stroke2.to_gpui());
        }
        if matches!(self.kind, ComponentKind::Skeleton) {
            root = root.bg(colors.background3.to_gpui());
        }
        if matches!(
            self.kind,
            ComponentKind::Spinner | ComponentKind::ProgressBar
        ) && self.loading
        {
            root = root.bg(colors.brand_background.to_gpui());
        }
        if self.loading {
            root = root.opacity(if self.disabled { 0.6 } else { 0.9 });
        }

        let role = role_for(self.kind);
        if let Some(role) = role {
            root = root.role(role);
        }
        if !self.label.is_empty() {
            let label = if self.required {
                format!("{}, required", self.label)
            } else {
                self.label.to_string()
            };
            root = root.aria_label(label);
        }
        if let Some(description) = self.description {
            root = root.aria_description(description);
        }
        if let Some(value) = self.value {
            root = root.aria_value(value);
        }
        if let Some(placeholder) = self.placeholder {
            root = root.aria_placeholder(placeholder);
        }
        if let Some(selected) = self.selected {
            root = root.aria_selected(selected);
        }
        if let Some(expanded) = self.expanded {
            root = root.aria_expanded(expanded);
        }
        if let Some(toggled) = self.toggled {
            root = root.aria_toggled(toggled);
        }
        if let Some(value) = self.numeric_value {
            root = root.aria_numeric_value(value);
        }
        if let Some((min, max, step)) = self.numeric_range {
            root = root
                .aria_min_numeric_value(min)
                .aria_max_numeric_value(max)
                .aria_numeric_value_step(step);
        }

        if interactive && (!self.disabled || self.disabled_focusable) {
            root = root.focusable().tab_stop(true).focus_visible(move |style| {
                style.border_2().border_color(colors.focus_stroke.to_gpui())
            });
            if !self.disabled {
                let hover = if self.appearance == ComponentAppearance::Primary {
                    colors.brand_background_hover
                } else {
                    colors.subtle_hover
                };
                let pressed = if self.appearance == ComponentAppearance::Primary {
                    colors.brand_background_pressed
                } else {
                    colors.subtle_pressed
                };
                root = root
                    .hover(move |style| style.bg(hover.to_gpui()))
                    .active(move |style| style.bg(pressed.to_gpui()));
                if let Some(listener) = self.on_click {
                    root = root.on_click(listener);
                }
            }
        } else if !interactive {
            root = root.tab_stop(false);
        }

        root.child(content)
    }

    /// Render arbitrary GPUI content inside the same Fluent root and state
    /// contract. This is the slot hook for composite components.
    pub fn render_with(self, content: impl IntoElement) -> Stateful<Div> {
        self.render_content(content)
    }
}

fn is_interactive(kind: ComponentKind) -> bool {
    use ComponentKind::*;
    matches!(
        kind,
        Accordion
            | Breadcrumb
            | Button
            | CompoundButton
            | MenuButton
            | SplitButton
            | ToggleButton
            | CarouselNav
            | Checkbox
            | ColorPicker
            | Combobox
            | Dialog
            | Drawer
            | Dropdown
            | InfoLabel
            | Input
            | Link
            | Menu
            | MenuList
            | Nav
            | Overflow
            | Popover
            | RadioGroup
            | Rating
            | SearchBox
            | Select
            | Slider
            | SpinButton
            | SwatchPicker
            | Switch
            | TabList
            | InteractionTag
            | Tag
            | TagPicker
            | TeachingPopover
            | Textarea
            | Toolbar
            | Tooltip
            | Tree
    )
}

fn role_for(kind: ComponentKind) -> Option<gpui::Role> {
    use ComponentKind::*;
    use gpui::Role;
    if kind == Divider {
        return None;
    }
    Some(match kind {
        Accordion => Role::List,
        Avatar | AvatarGroup | Image => Role::Image,
        Badge | CounterBadge | PresenceBadge | RatingDisplay => Role::Status,
        Breadcrumb | Nav => Role::Navigation,
        Button | CompoundButton | MenuButton | SplitButton | ToggleButton | Link | InfoLabel
        | InteractionTag | Tag | CarouselNav => Role::Button,
        Card => Role::Article,
        CardFooter | CardHeader | CardPreview | Field | FluentProvider | Portal
        | ToMountNodeProps | Toolbar => Role::Group,
        Carousel => Role::Group,
        Checkbox => Role::CheckBox,
        ColorPicker | SwatchPicker => Role::ColorWell,
        Combobox | Dropdown | Select | TagPicker => Role::ComboBox,
        DataGrid => Role::Grid,
        Dialog => Role::Dialog,
        Drawer => Role::Dialog,
        Input | SearchBox => Role::TextInput,
        Label | Text => Role::Label,
        List | TagGroup => Role::List,
        Menu => Role::Menu,
        MenuList => Role::MenuListPopup,
        MessageBar | Toast => Role::Alert,
        Overflow => Role::Group,
        Persona => Role::Group,
        Popover | TeachingPopover => Role::Dialog,
        ProgressBar | Spinner => Role::ProgressIndicator,
        RadioGroup => Role::RadioGroup,
        Rating => Role::Slider,
        Skeleton => Role::ProgressIndicator,
        Slider => Role::Slider,
        SpinButton => Role::SpinButton,
        Switch => Role::Switch,
        TabList => Role::TabList,
        Table => Role::Table,
        Textarea => Role::MultilineTextInput,
        Tooltip => Role::Tooltip,
        Tree => Role::Tree,
        // These nodes are structural. An absent role allows their children to
        // retain their own semantics without inventing an accessibility role.
        _ => return None,
    })
}
