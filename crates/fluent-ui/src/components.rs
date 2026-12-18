//! Native Fluent component roots and shared state reducers for GPUI.

pub mod accordion;
pub mod behavior;
pub mod buttons;
pub mod carousel;
pub mod carousel_parts;
pub mod catalog;
pub mod catalog_components;
pub mod check_control;
pub mod collections;
pub mod color_picker;
pub mod combobox;
pub mod combobox_parts;
pub mod compound_parts;
pub mod control_parts;
pub mod date_picker;
pub mod date_time;
pub mod display;
pub mod forms;
pub mod identity;
pub mod interaction_parts;
pub mod menu;
pub mod native;
pub mod nav;
pub mod navigation;
pub mod navigation_parts;
pub mod numeric;
pub mod overflow;
pub mod overlays;
pub mod portal;
pub mod provider;
pub mod selection;
pub mod table;
pub mod table_parts;
pub mod tag_picker_parts;
pub mod tags;
pub mod teaching_popover;
pub mod teaching_popover_parts;
pub mod text_input;
pub mod time_picker;
pub mod toast;
pub mod toaster;
pub mod tree;
pub use accordion::{Accordion, AccordionItem};
pub use buttons::{CompoundButton, MenuButton, MenuButtonItem, SplitButton};
pub use carousel::{
    Carousel, CarouselAlign, CarouselAppearance, CarouselIndexChange, CarouselIndexChangeType,
    CarouselMotion, CarouselNav, CarouselSlide,
};
pub use carousel_parts::{
    CarouselAutoplayButton, CarouselButton, CarouselCard, CarouselDirection, CarouselNavButton,
    CarouselNavContainer, CarouselNavImageButton, CarouselSlider, CarouselViewport,
};
pub use catalog::{ComponentFamily, ComponentKind};
pub use check_control::{
    CheckControl, Checkbox, CheckboxLabelPosition, CheckboxShape, CheckboxSize, Switch,
    SwitchLabelPosition, SwitchSize, ToggleButton,
};
pub use collections::{
    List, ListDensity, ListItem, ListOrientation, ListSelectionMode, Toolbar, ToolbarItem,
    ToolbarItemKind, ToolbarOrientation, ToolbarSize,
};
pub use color_picker::{
    ColorPicker, ColorPickerShape, HsvColor, SwatchOption, SwatchPicker, SwatchPickerFocusMode,
    SwatchPickerLayout, SwatchPickerShape, SwatchPickerSize,
};
pub use combobox::{ComboBox, ComboBoxAppearance, Combobox, ComboboxAlignment, Dropdown, Select};
pub use combobox_parts::Option;
pub use compound_parts::{
    DialogActions, DialogBody, DialogContent, DialogSurface, DialogTitle, DialogTrigger,
    DrawerBody, DrawerFooter, DrawerHeader, DrawerHeaderNavigation, DrawerHeaderTitle,
    InlineDrawer, MenuDivider, MenuGroup, MenuGroupHeader, MenuItemCheckbox, MenuItemLink,
    MenuItemSwitch, MenuPopover, MenuSplitGroup, MenuTrigger, MessageBarActions, MessageBarBody,
    MessageBarGroup, MessageBarTitle, OverlayDrawer, PopoverSurface, PopoverTrigger, ToastBody,
    ToastFooter, ToastTitle, ToastTrigger, ToolbarButton, ToolbarDivider, ToolbarGroup,
    ToolbarRadioButton, ToolbarRadioGroup, ToolbarToggleButton,
};
pub use control_parts::{
    InfoButton, MenuItem, MenuItemRadio, Radio, RadioLabelPosition, Tab, TabSize,
};
pub use date_picker::{DatePicker, DatePickerValidationError, DatePickerValidationResult};
pub use date_time::{
    Calendar, CalendarDate, CalendarDay, CalendarDayGrid, CalendarMonth, CalendarPickerView,
    CalendarRangeType, CalendarStrings, CalendarYear, FirstWeekOfYear,
};
pub use display::{
    Badge, BadgeAppearance, BadgeColor, BadgeIconPosition, BadgeShape, BadgeSize, CounterBadge,
    Divider, DividerAppearance, Image, ImageFit, ImageShape, Label, PresenceBadge,
    PresenceBadgeSize, PresenceStatus, ProgressBar, ProgressBarColor, ProgressBarShape,
    ProgressBarThickness, Skeleton, SkeletonAnimation, SkeletonAppearance, SkeletonItemSize,
    SkeletonShape, Spinner, SpinnerAppearance, SpinnerLabelPosition, SpinnerSize, Text, TextAlign,
    TextFont, TextPreset, TextWeight,
};
pub use forms::{
    Field, FieldOrientation, FieldSize, FieldValidationState, MessageBar, MessageBarIntent,
    MessageBarLayout, MessageBarShape,
};
pub use identity::{
    Avatar, AvatarActive, AvatarActiveAppearance, AvatarColor, AvatarGroup, AvatarGroupLayout,
    AvatarNamedColor, AvatarShape, Card, CardAppearance, CardFocusMode, CardFooter, CardHeader,
    CardOrientation, CardPreview, CardSize, Persona, PersonaSize, PersonaTextAlignment,
    PersonaTextPosition,
};
pub use interaction_parts::{
    AccordionExpandIconPosition, AccordionHeader, AccordionHeaderSize, AccordionPanel, AlphaSlider,
    AvatarGroupIndicator, AvatarGroupItem, AvatarGroupPopover, BreadcrumbButton,
    BreadcrumbButtonSize, BreadcrumbDivider, ColorArea, ColorSlider, ColorSliderChannel,
    ColorSwatch, EmptySwatch, FlatTreeItem, ImageSwatch, InteractionTagPrimary,
    InteractionTagSecondary, Listbox, OptionGroup, RatingItem, SkeletonItem, SwatchPickerRow,
    TreeItemLayout, TreeItemPersonaLayout,
};
pub use menu::{Menu, MenuEntry, MenuItemKind, MenuList};
pub use native::{ComponentAppearance, ComponentSize, NativeComponent};
pub use nav::{Nav, NavItem};
pub use navigation::{Breadcrumb, BreadcrumbFocusMode, BreadcrumbItem, Link, LinkAppearance};
pub use navigation_parts::{
    AppItem, AppItemStatic, Hamburger, NavCategory, NavCategoryItem, NavDivider, NavDrawer,
    NavDrawerBody, NavDrawerFooter, NavDrawerHeader, NavSectionHeader, NavSubItem, NavSubItemGroup,
    SplitNavItem,
};
pub use numeric::{
    Slider, SliderAppearance, SliderOrientation, SliderSize, SpinButton, SpinButtonAppearance,
    SpinButtonChange, SpinButtonSize,
};
pub use overflow::{
    Overflow, OverflowAxis, OverflowDirection, OverflowDivider, OverflowGroupState, OverflowItem,
    OverflowReorderObserver,
};
pub use overlays::{
    Dialog, DialogModalType, DialogOpenReason, Drawer, DrawerPosition, DrawerSize, InfoLabel,
    OverlayPlacement, Popover, PopoverAppearance, PopoverSize, Tooltip, TooltipAppearance,
    TooltipRelationship,
};
pub use portal::{Portal, PortalAppearance, PortalHost, PortalPosition};
pub use provider::FluentProvider;
pub use selection::{
    RadioGroup, RadioGroupLayout, RadioOption, Rating, RatingColor, RatingDisplay, RatingSize,
    TabItem, TabList, TabListAppearance,
};
pub use table::{
    DataGrid, Table, TableAppearance, TableColumn, TableRow, TableSelectionMode, TableSize,
    TableSortDirection,
};
pub use table_parts::{
    DataGridBody, DataGridCell, DataGridHeader, DataGridHeaderCell, DataGridRow,
    DataGridSelectionCell, TableBody, TableCell, TableCellActions, TableCellLayout, TableHeader,
    TableHeaderCell, TableResizeHandle, TableSelectionCell,
};
pub use tag_picker_parts::{
    TagPickerButton, TagPickerControl, TagPickerGroup, TagPickerInput, TagPickerList,
    TagPickerOptionGroup,
};
pub use tags::{
    InteractionTag, Tag, TagAppearance, TagGroup, TagGroupItem, TagPicker, TagPickerOption,
    TagShape, TagSize,
};
pub use teaching_popover::{TeachingPopover, TeachingPopoverStep};
pub use teaching_popover_parts::{
    TeachingPopoverBody, TeachingPopoverCarousel, TeachingPopoverCarouselCard,
    TeachingPopoverCarouselFooter, TeachingPopoverCarouselNav, TeachingPopoverCarouselNavButton,
    TeachingPopoverCarouselPageCount, TeachingPopoverFooter, TeachingPopoverHeader,
    TeachingPopoverSurface, TeachingPopoverTitle, TeachingPopoverTrigger,
};
pub use text_input::{
    Input, SearchBox, TextInputAppearance, TextInputSize, TextInputType, Textarea, TextareaResize,
};
pub use time_picker::{
    TimeFormatOptions, TimePicker, TimePickerChangeData, TimePickerHourCycle,
    TimePickerValidationError, TimePickerValidationResult,
};
pub use toast::{Toast, ToastAppearance, ToastIntent};
pub use toaster::{ToastId, ToastPosition, ToastStatus, ToastUpdate, Toaster};
pub use tree::Tree as FlatTree;
pub use tree::{Tree, TreeAppearance, TreeItem, TreeSelectionMode, TreeSize};

use gpui::prelude::*;
use gpui::{App, ClickEvent, Div, ElementId, SharedString, Stateful, Window, div, px};

use crate::{
    Color, ResolvedTheme,
    foundations::{Elevation, Radius, Spacing},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonAppearance {
    Primary,
    #[default]
    Secondary,
    Outline,
    Subtle,
    Transparent,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonSize {
    Small,
    #[default]
    Medium,
    Large,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonShape {
    #[default]
    Rounded,
    Circular,
    Square,
}

/// A styled GPUI button. Add an event handler to the returned `Stateful<Div>`
/// with GPUI's `on_click` API; the design system owns its visual behavior.
pub struct Button {
    id: ElementId,
    label: SharedString,
    theme: ResolvedTheme,
    appearance: ButtonAppearance,
    size: ButtonSize,
    shape: ButtonShape,
    icon: std::option::Option<SharedString>,
    icon_after: bool,
    selected: bool,
    accessible_selected: bool,
    disabled: bool,
    disabled_focusable: bool,
    on_click: std::option::Option<Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
}

impl Button {
    pub const KIND: ComponentKind = ComponentKind::Button;

    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            theme,
            appearance: ButtonAppearance::Secondary,
            size: ButtonSize::Medium,
            shape: ButtonShape::Rounded,
            icon: None,
            icon_after: false,
            selected: false,
            accessible_selected: false,
            disabled: false,
            disabled_focusable: false,
            on_click: None,
        }
    }

    pub fn appearance(mut self, appearance: ButtonAppearance) -> Self {
        self.appearance = appearance;
        self
    }

    pub fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }

    pub fn shape(mut self, shape: ButtonShape) -> Self {
        self.shape = shape;
        self
    }

    pub fn icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn icon_after(mut self, after: bool) -> Self {
        self.icon_after = after;
        self
    }

    /// Render the selected appearance used by toggle buttons.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Use the higher-contrast brand treatment for a selected toggle button.
    pub fn accessible_selected(mut self, accessible: bool) -> Self {
        self.accessible_selected = accessible;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn disabled_focusable(mut self, disabled_focusable: bool) -> Self {
        self.disabled_focusable = disabled_focusable;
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
        let colors = self.theme.colors;
        let (mut background, mut foreground, mut border, mut hover, mut pressed) =
            match self.appearance {
                ButtonAppearance::Primary => (
                    colors.brand_background,
                    colors.foreground_on_brand,
                    colors.brand_background,
                    colors.brand_background_hover,
                    colors.brand_background_pressed,
                ),
                ButtonAppearance::Secondary => (
                    colors.background2,
                    colors.foreground1,
                    colors.stroke1,
                    colors.background2_hover,
                    colors.background2_pressed,
                ),
                ButtonAppearance::Outline => (
                    Color::TRANSPARENT,
                    colors.foreground1,
                    colors.stroke1,
                    colors.subtle_hover,
                    colors.subtle_pressed,
                ),
                ButtonAppearance::Subtle => (
                    Color::TRANSPARENT,
                    colors.foreground1,
                    Color::TRANSPARENT,
                    colors.subtle_hover,
                    colors.subtle_pressed,
                ),
                ButtonAppearance::Transparent => (
                    Color::TRANSPARENT,
                    colors.foreground1,
                    Color::TRANSPARENT,
                    Color::TRANSPARENT,
                    colors.subtle_pressed,
                ),
            };
        if self.selected {
            if self.accessible_selected {
                background = colors.brand_background;
                foreground = colors.foreground_on_brand;
                border = colors.brand_background;
                hover = colors.brand_background_hover;
                pressed = colors.brand_background_pressed;
            } else {
                match self.appearance {
                    ButtonAppearance::Primary => {
                        background = colors.brand_background;
                        foreground = colors.foreground_on_brand;
                        border = colors.brand_background;
                    }
                    ButtonAppearance::Secondary => {
                        background = colors.background1_selected;
                        foreground = colors.foreground1;
                        border = colors.stroke1;
                    }
                    ButtonAppearance::Outline => {
                        background = colors.background1_selected;
                        foreground = colors.foreground1;
                        border = colors.stroke1;
                    }
                    ButtonAppearance::Subtle | ButtonAppearance::Transparent => {
                        background = colors.background1_selected;
                        foreground = colors.foreground2;
                        border = Color::TRANSPARENT;
                    }
                }
            }
        }
        let (height, horizontal_padding, font_size) = match self.size {
            ButtonSize::Small => (24.0, Spacing::SMALL, 12.0),
            ButtonSize::Medium => (32.0, Spacing::MEDIUM, 14.0),
            ButtonSize::Large => (40.0, Spacing::LARGE, 16.0),
        };
        let disabled = self.disabled;
        let background = if disabled {
            colors.background2
        } else {
            background
        };
        let foreground = if disabled {
            colors.foreground_disabled
        } else {
            foreground
        };

        let mut button = div()
            .id(self.id)
            .role(gpui::Role::Button)
            .aria_label(self.label.clone())
            .flex()
            .items_center()
            .justify_center()
            .h(px(height))
            .px(px(horizontal_padding))
            .border_1()
            .border_color(border.to_gpui())
            .bg(background.to_gpui())
            .text_color(foreground.to_gpui())
            .text_size(px(font_size))
            .font_weight(gpui::FontWeight::MEDIUM);
        button = match self.shape {
            ButtonShape::Rounded => button.rounded_md(),
            ButtonShape::Circular => button.rounded_full(),
            ButtonShape::Square => button.rounded_none(),
        };
        if let Some(icon) = self.icon {
            let icon = div()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(font_size + 2.0))
                .child(icon);
            button = if self.icon_after {
                button.child(self.label.clone()).child(icon)
            } else {
                button.child(icon).child(self.label.clone())
            };
        } else {
            button = button.child(self.label.clone());
        }

        if disabled {
            button = button.opacity(0.6);
            if self.disabled_focusable {
                button = button
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(move |style| {
                        style.border_2().border_color(colors.focus_stroke.to_gpui())
                    });
            }
        } else {
            button = button
                .focusable()
                .tab_stop(true)
                .hover(move |style| style.bg(hover.to_gpui()))
                .active(move |style| style.bg(pressed.to_gpui()))
                .focus_visible(move |style| {
                    style.border_2().border_color(colors.focus_stroke.to_gpui())
                });
            if let Some(listener) = self.on_click {
                button = button.on_click(listener);
            }
        }
        button
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BadgeTone {
    #[default]
    Neutral,
    Brand,
    Success,
    Warning,
    Danger,
}

pub fn badge(label: impl Into<SharedString>, theme: &ResolvedTheme, tone: BadgeTone) -> Div {
    let label = label.into();
    let (background, foreground) = match tone {
        BadgeTone::Neutral => (theme.colors.background3, theme.colors.foreground2),
        BadgeTone::Brand => (
            theme.colors.brand_background,
            theme.colors.foreground_on_brand,
        ),
        BadgeTone::Success => (theme.product.presence_online, theme.colors.background1),
        BadgeTone::Warning => (theme.product.presence_away, theme.colors.background1),
        BadgeTone::Danger => (theme.product.presence_busy, theme.colors.background1),
    };
    div()
        .flex()
        .items_center()
        .justify_center()
        .px(px(Spacing::SMALL))
        .py(px(Spacing::XXS))
        .rounded_full()
        .bg(background.to_gpui())
        .text_color(foreground.to_gpui())
        .text_size(px(12.0))
        .child(label)
}

pub fn divider(theme: &ResolvedTheme) -> Div {
    div().w_full().h(px(1.0)).bg(theme.colors.stroke2.to_gpui())
}

pub fn surface(theme: &ResolvedTheme, elevation: Elevation) -> Div {
    div()
        .rounded_lg()
        .border_1()
        .border_color(theme.colors.stroke2.to_gpui())
        .bg(theme.colors.background2.to_gpui())
        .text_color(theme.colors.foreground1.to_gpui())
        .shadow(elevation.gpui_shadows(theme))
        .p(px(Spacing::LARGE))
}

pub fn focus_ring_color(theme: &ResolvedTheme) -> Color {
    theme.colors.focus_stroke
}

#[allow(dead_code)]
const DEFAULT_BUTTON_RADIUS: f32 = Radius::MEDIUM;
