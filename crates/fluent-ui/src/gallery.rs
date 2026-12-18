use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, Context, Entity, Render, Window, WindowBounds, WindowOptions, div, px,
};

use crate::{
    Color,
    components::behavior::{CheckState, ComboOption},
    components::{
        Accordion, AccordionItem, Avatar, AvatarGroup, AvatarGroupLayout, Badge, BadgeAppearance,
        BadgeColor, BadgeShape, BadgeSize, BadgeTone, Breadcrumb, BreadcrumbFocusMode,
        BreadcrumbItem, Button, ButtonAppearance, ButtonSize, Calendar, Card, CardAppearance,
        CardFooter, CardHeader, CardOrientation, CardPreview, CardSize, Carousel,
        CarouselAppearance, CarouselSlide, CheckControl, ColorPicker, ColorPickerShape, Combobox,
        ComponentKind, CompoundButton, CounterBadge, DataGrid, DatePicker, Dialog, DialogModalType,
        Divider, DividerAppearance, Drawer, DrawerPosition, DrawerSize, Dropdown, Field,
        FieldValidationState, FluentProvider, HsvColor, Image, InfoLabel, Input, InteractionTag,
        Label, Link, LinkAppearance, List, ListDensity, ListItem, ListOrientation,
        ListSelectionMode, Menu, MenuButton, MenuButtonItem, MenuEntry, MenuItemKind, MenuList,
        MessageBar, MessageBarIntent, MessageBarLayout, MessageBarShape, Nav, NavItem, Overflow,
        OverflowDivider, OverflowItem, OverlayPlacement, Persona, PersonaSize, PersonaTextPosition,
        Popover, PopoverAppearance, PopoverSize, Portal, PortalAppearance, PortalHost,
        PortalPosition, PresenceBadge, PresenceStatus, ProgressBar, RadioGroup, RadioGroupLayout,
        RadioOption, Rating, RatingColor, RatingDisplay, SearchBox, Select, Skeleton,
        SkeletonShape, Slider, SliderOrientation, SliderSize, SpinButton, SpinButtonSize, Spinner,
        SplitButton, SwatchOption, SwatchPicker, SwatchPickerLayout, SwatchPickerShape,
        SwatchPickerSize, TabItem, TabList, TabListAppearance, Table, TableColumn, TableRow,
        TableSelectionMode, Tag, TagAppearance, TagGroup, TagGroupItem, TagPicker, TagPickerOption,
        TagShape, TagSize, TeachingPopover, TeachingPopoverStep, Text, TextInputAppearance,
        TextInputSize, TextInputType, TextWeight, Textarea, TimePicker, TimePickerHourCycle,
        ToastIntent, ToastPosition, Toaster, Toolbar, ToolbarItem, ToolbarOrientation, Tooltip,
        TooltipAppearance, TooltipRelationship, Tree, TreeItem, TreeSelectionMode, badge, divider,
        surface,
    },
    foundations::{Elevation, Spacing, TextRole},
    theme::{ResolvedTheme, ThemeId, ThemeResolver},
};

/// Native component gallery used to review the crate without launching the
/// Superior product or importing any of its services and state.
pub struct ComponentGallery {
    theme_id: ThemeId,
    theme: ResolvedTheme,
    selected_component: ComponentKind,
    combobox_demo: Option<Entity<Combobox>>,
    check_demo: Option<(ComponentKind, Entity<CheckControl>)>,
    accordion_demo: Option<Entity<Accordion>>,
    avatar_group_demo: Option<(ComponentKind, Entity<AvatarGroup>)>,
    card_demo: Option<(ComponentKind, Entity<Card>)>,
    compound_button_demo: Option<Entity<CompoundButton>>,
    menu_button_demo: Option<Entity<MenuButton>>,
    split_button_demo: Option<Entity<SplitButton>>,
    radio_demo: Option<Entity<RadioGroup>>,
    tab_demo: Option<Entity<TabList>>,
    rating_demo: Option<Entity<Rating>>,
    breadcrumb_demo: Option<Entity<Breadcrumb>>,
    message_bar_demo: Option<Entity<MessageBar>>,
    info_label_demo: Option<Entity<InfoLabel>>,
    popover_demo: Option<Entity<Popover>>,
    tooltip_demo: Option<Entity<Tooltip>>,
    dialog_demo: Option<Entity<Dialog>>,
    drawer_demo: Option<Entity<Drawer>>,
    interaction_tag_demo: Option<Entity<InteractionTag>>,
    tag_group_demo: Option<Entity<TagGroup>>,
    carousel_demo: Option<(ComponentKind, Entity<Carousel>)>,
    color_picker_demo: Option<Entity<ColorPicker>>,
    swatch_picker_demo: Option<Entity<SwatchPicker>>,
    tag_picker_demo: Option<Entity<TagPicker>>,
    menu_demo: Option<Entity<Menu>>,
    menu_list_demo: Option<Entity<MenuList>>,
    list_demo: Option<Entity<List>>,
    toolbar_demo: Option<Entity<Toolbar>>,
    nav_demo: Option<Entity<Nav>>,
    toast_demo: Option<Entity<Toaster>>,
    tree_demo: Option<Entity<Tree>>,
    teaching_popover_demo: Option<Entity<TeachingPopover>>,
    table_demo: Option<Entity<Table>>,
    data_grid_demo: Option<Entity<DataGrid>>,
    input_demo: Option<Entity<Input>>,
    search_box_demo: Option<Entity<SearchBox>>,
    select_demo: Option<Entity<Combobox>>,
    textarea_demo: Option<Entity<Textarea>>,
    slider_demo: Option<Entity<Slider>>,
    spin_button_demo: Option<Entity<SpinButton>>,
    overflow_demo: Option<Entity<Overflow>>,
    portal_demo: Option<Entity<PortalHost>>,
    calendar_compat_demo: Option<Entity<Calendar>>,
    date_picker_compat_demo: Option<Entity<DatePicker>>,
    time_picker_compat_demo: Option<Entity<TimePicker>>,
}

impl Default for ComponentGallery {
    fn default() -> Self {
        let theme_id = ThemeId::FluentDefaultLight;
        Self {
            theme_id,
            theme: ThemeResolver.resolve(theme_id),
            selected_component: ComponentKind::Button,
            combobox_demo: None,
            check_demo: None,
            accordion_demo: None,
            avatar_group_demo: None,
            card_demo: None,
            compound_button_demo: None,
            menu_button_demo: None,
            split_button_demo: None,
            radio_demo: None,
            tab_demo: None,
            rating_demo: None,
            breadcrumb_demo: None,
            message_bar_demo: None,
            info_label_demo: None,
            popover_demo: None,
            tooltip_demo: None,
            dialog_demo: None,
            drawer_demo: None,
            interaction_tag_demo: None,
            tag_group_demo: None,
            carousel_demo: None,
            color_picker_demo: None,
            swatch_picker_demo: None,
            tag_picker_demo: None,
            menu_demo: None,
            menu_list_demo: None,
            list_demo: None,
            toolbar_demo: None,
            nav_demo: None,
            toast_demo: None,
            tree_demo: None,
            teaching_popover_demo: None,
            table_demo: None,
            data_grid_demo: None,
            input_demo: None,
            search_box_demo: None,
            select_demo: None,
            textarea_demo: None,
            slider_demo: None,
            spin_button_demo: None,
            overflow_demo: None,
            portal_demo: None,
            calendar_compat_demo: None,
            date_picker_compat_demo: None,
            time_picker_compat_demo: None,
        }
    }
}

impl ComponentGallery {
    pub fn new(theme_id: ThemeId) -> Self {
        Self {
            theme_id,
            theme: ThemeResolver.resolve(theme_id),
            selected_component: ComponentKind::Button,
            combobox_demo: None,
            check_demo: None,
            accordion_demo: None,
            avatar_group_demo: None,
            card_demo: None,
            compound_button_demo: None,
            menu_button_demo: None,
            split_button_demo: None,
            radio_demo: None,
            tab_demo: None,
            rating_demo: None,
            breadcrumb_demo: None,
            message_bar_demo: None,
            info_label_demo: None,
            popover_demo: None,
            tooltip_demo: None,
            dialog_demo: None,
            drawer_demo: None,
            interaction_tag_demo: None,
            tag_group_demo: None,
            carousel_demo: None,
            color_picker_demo: None,
            swatch_picker_demo: None,
            tag_picker_demo: None,
            menu_demo: None,
            menu_list_demo: None,
            list_demo: None,
            toolbar_demo: None,
            nav_demo: None,
            toast_demo: None,
            tree_demo: None,
            teaching_popover_demo: None,
            table_demo: None,
            data_grid_demo: None,
            input_demo: None,
            search_box_demo: None,
            select_demo: None,
            textarea_demo: None,
            slider_demo: None,
            spin_button_demo: None,
            overflow_demo: None,
            portal_demo: None,
            calendar_compat_demo: None,
            date_picker_compat_demo: None,
            time_picker_compat_demo: None,
        }
    }

    fn theme_button(&self, theme_id: ThemeId, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let selected = self.theme_id == theme_id;
        let theme = self.theme;
        let id = match theme_id {
            ThemeId::FluentDefaultLight => "theme-fluent-light",
            ThemeId::FluentDefaultDark => "theme-fluent-dark",
            ThemeId::Light => "theme-product-light",
            ThemeId::Dark => "theme-product-dark",
            ThemeId::Classic => "theme-product-classic",
            ThemeId::HighContrast => "theme-product-high-contrast",
        };
        Button::new(id, theme_id.label(), theme)
            .appearance(if selected {
                ButtonAppearance::Primary
            } else {
                ButtonAppearance::Secondary
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.theme_id = theme_id;
                this.theme = ThemeResolver.resolve(theme_id);
                this.combobox_demo = None;
                this.check_demo = None;
                this.accordion_demo = None;
                this.avatar_group_demo = None;
                this.card_demo = None;
                this.compound_button_demo = None;
                this.menu_button_demo = None;
                this.split_button_demo = None;
                this.radio_demo = None;
                this.tab_demo = None;
                this.rating_demo = None;
                this.breadcrumb_demo = None;
                this.message_bar_demo = None;
                this.info_label_demo = None;
                this.popover_demo = None;
                this.tooltip_demo = None;
                this.dialog_demo = None;
                this.drawer_demo = None;
                this.interaction_tag_demo = None;
                this.tag_group_demo = None;
                this.carousel_demo = None;
                this.color_picker_demo = None;
                this.swatch_picker_demo = None;
                this.tag_picker_demo = None;
                this.menu_demo = None;
                this.menu_list_demo = None;
                this.list_demo = None;
                this.toolbar_demo = None;
                this.nav_demo = None;
                this.toast_demo = None;
                this.tree_demo = None;
                this.teaching_popover_demo = None;
                this.table_demo = None;
                this.data_grid_demo = None;
                this.input_demo = None;
                this.search_box_demo = None;
                this.select_demo = None;
                this.textarea_demo = None;
                this.slider_demo = None;
                this.spin_button_demo = None;
                this.overflow_demo = None;
                this.portal_demo = None;
                this.calendar_compat_demo = None;
                this.date_picker_compat_demo = None;
                this.time_picker_compat_demo = None;
                cx.notify();
            }))
            .render()
    }

    fn section_title(&self, text: &'static str) -> impl gpui::IntoElement {
        div()
            .text_size(px(TextRole::Subtitle.metrics().size))
            .font_weight(TextRole::Subtitle.gpui_weight())
            .text_color(self.theme.colors.foreground1.to_gpui())
            .child(text)
    }

    fn swatch(&self, label: &'static str, color: Color) -> impl gpui::IntoElement {
        div()
            .flex()
            .flex_col()
            .gap(px(Spacing::XS))
            .w(px(142.0))
            .child(
                div()
                    .h(px(42.0))
                    .rounded_md()
                    .border_1()
                    .border_color(self.theme.colors.stroke2.to_gpui())
                    .bg(color.to_gpui()),
            )
            .child(
                div()
                    .text_size(px(TextRole::Caption.metrics().size))
                    .text_color(self.theme.colors.foreground2.to_gpui())
                    .child(label),
            )
    }

    fn catalog_button(
        &self,
        kind: ComponentKind,
        cx: &mut Context<Self>,
    ) -> impl gpui::IntoElement + 'static {
        let selected = self.selected_component == kind;
        let theme = self.theme;
        let label = kind
            .contract()
            .title
            .rsplit('/')
            .next()
            .unwrap_or(kind.contract().title);
        Button::new(format!("catalog-{kind:?}"), label, theme)
            .size(ButtonSize::Small)
            .appearance(if selected {
                ButtonAppearance::Primary
            } else {
                ButtonAppearance::Secondary
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected_component = kind;
                this.combobox_demo = None;
                this.check_demo = None;
                this.accordion_demo = None;
                this.avatar_group_demo = None;
                this.card_demo = None;
                this.compound_button_demo = None;
                this.menu_button_demo = None;
                this.split_button_demo = None;
                this.radio_demo = None;
                this.tab_demo = None;
                this.rating_demo = None;
                this.breadcrumb_demo = None;
                this.message_bar_demo = None;
                this.info_label_demo = None;
                this.popover_demo = None;
                this.tooltip_demo = None;
                this.dialog_demo = None;
                this.drawer_demo = None;
                this.interaction_tag_demo = None;
                this.tag_group_demo = None;
                this.carousel_demo = None;
                this.color_picker_demo = None;
                this.swatch_picker_demo = None;
                this.tag_picker_demo = None;
                this.menu_demo = None;
                this.menu_list_demo = None;
                this.list_demo = None;
                this.toolbar_demo = None;
                this.nav_demo = None;
                this.toast_demo = None;
                this.tree_demo = None;
                this.teaching_popover_demo = None;
                this.table_demo = None;
                this.data_grid_demo = None;
                this.input_demo = None;
                this.search_box_demo = None;
                this.select_demo = None;
                this.textarea_demo = None;
                this.slider_demo = None;
                this.spin_button_demo = None;
                this.overflow_demo = None;
                this.portal_demo = None;
                this.calendar_compat_demo = None;
                this.date_picker_compat_demo = None;
                this.time_picker_compat_demo = None;
                cx.notify();
            }))
            .render()
    }

    fn stateful_demo(&mut self, kind: ComponentKind, cx: &mut Context<Self>) -> Option<AnyElement> {
        match kind {
            ComponentKind::ColorPicker => {
                if self.color_picker_demo.is_none() {
                    let theme = self.theme;
                    self.color_picker_demo = Some(cx.new(|_| {
                        ColorPicker::new("gallery-color-picker", theme)
                            .label("Accent color")
                            .shape(ColorPickerShape::Rounded)
                            .default_color(HsvColor {
                                hue: 210.0,
                                saturation: 0.72,
                                value: 0.92,
                                alpha: 1.0,
                            })
                    }));
                }
                self.color_picker_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::SwatchPicker => {
                if self.swatch_picker_demo.is_none() {
                    let theme = self.theme;
                    self.swatch_picker_demo = Some(cx.new(|_| {
                        SwatchPicker::new(
                            "gallery-swatch-picker",
                            "Choose an accent swatch",
                            vec![
                                SwatchOption::new("#F25022", "Orange red"),
                                SwatchOption::new("#7FBA00", "Green"),
                                SwatchOption::new("#00A4EF", "Blue"),
                                SwatchOption::new("#FFB900", "Yellow"),
                                SwatchOption::new("#5C2D91", "Purple"),
                                SwatchOption::new("#E3008C", "Pink"),
                                SwatchOption::new("#737373", "Disabled gray").disabled(true),
                            ],
                            theme,
                        )
                        .default_selected_value("#00A4EF")
                        .layout(SwatchPickerLayout::Grid)
                        .shape(SwatchPickerShape::Circular)
                        .size(SwatchPickerSize::Large)
                        .columns(4)
                    }));
                }
                self.swatch_picker_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::Carousel | ComponentKind::CarouselNav => {
                if self
                    .carousel_demo
                    .as_ref()
                    .is_none_or(|(existing, _)| *existing != kind)
                {
                    let theme = self.theme;
                    self.carousel_demo = Some((
                        kind,
                        cx.new(|_| {
                            Carousel::new(
                                "gallery-carousel",
                                vec![
                                    CarouselSlide::new(
                                        "Foundations",
                                        "Shared tokens define color, type, and spacing.",
                                    ),
                                    CarouselSlide::new(
                                        "Components",
                                        "Each control keeps its own interaction contract.",
                                    ),
                                    CarouselSlide::new(
                                        "Themes",
                                        "The resolver applies light, dark, and high contrast values.",
                                    ),
                                ],
                                theme,
                            )
                            .group_size(1)
                            .circular(true)
                            .appearance(CarouselAppearance::Elevated)
                        }),
                    ));
                }
                self.carousel_demo
                    .as_ref()
                    .map(|(_, entity)| entity.clone().into_any_element())
            }
            ComponentKind::Combobox | ComponentKind::Dropdown => {
                if self.combobox_demo.is_none() {
                    let theme = self.theme;
                    let kind = self.selected_component;
                    self.combobox_demo = Some(cx.new(|_| {
                        let field = Field::new("gallery-combobox-field", theme)
                            .label("Choose a team")
                            .required(true)
                            .hint("Search the available teams.");
                        let options = vec![
                            ComboOption {
                                value: "design".into(),
                                label: "Design".into(),
                                disabled: false,
                                group: Some("Teams".into()),
                            },
                            ComboOption {
                                value: "engineering".into(),
                                label: "Engineering".into(),
                                disabled: false,
                                group: Some("Teams".into()),
                            },
                            ComboOption {
                                value: "research".into(),
                                label: "Research".into(),
                                disabled: true,
                                group: Some("Teams".into()),
                            },
                        ];
                        if kind == ComponentKind::Dropdown {
                            field.configure(
                                Dropdown::new("gallery-dropdown", "Choose a team", options, theme)
                                    .placeholder("Select a team"),
                            )
                        } else {
                            field.configure(
                                Combobox::new("gallery-combobox", "Choose a team", options, theme)
                                    .placeholder("Type to filter teams"),
                            )
                        }
                    }));
                }
                self.combobox_demo.as_ref().cloned().map(|control| {
                    Field::new("gallery-combobox-field", self.theme)
                        .label("Choose a team")
                        .required(true)
                        .hint("Search the available teams.")
                        .child(control)
                        .render()
                })
            }
            ComponentKind::Accordion => {
                if self.accordion_demo.is_none() {
                    let theme = self.theme;
                    self.accordion_demo = Some(cx.new(|_| {
                        Accordion::new(
                            "gallery-accordion",
                            vec![
                                AccordionItem::new(
                                    "foundations",
                                    "Foundations",
                                    "Tokens, typography, spacing and elevation.",
                                ),
                                AccordionItem::new(
                                    "components",
                                    "Components",
                                    "Native controls built from shared GPUI foundations.",
                                ),
                                AccordionItem::new(
                                    "disabled",
                                    "Disabled section",
                                    "This section cannot be expanded by the user.",
                                )
                                .disabled(true),
                            ],
                            theme,
                        )
                        .multiple(true)
                        .collapsible(true)
                    }));
                }
                self.accordion_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::Checkbox | ComponentKind::Switch | ComponentKind::ToggleButton => {
                if self
                    .check_demo
                    .as_ref()
                    .is_none_or(|(existing, _)| *existing != kind)
                {
                    let theme = self.theme;
                    let kind_id = format!("gallery-check-{kind:?}");
                    let label = kind
                        .contract()
                        .title
                        .rsplit('/')
                        .next()
                        .unwrap_or("Toggle")
                        .to_owned();
                    self.check_demo = Some((
                        kind,
                        cx.new(move |_| {
                            CheckControl::new(kind, kind_id, label, CheckState::Unchecked, theme)
                        }),
                    ));
                }
                self.check_demo
                    .as_ref()
                    .map(|(_, entity)| entity.clone().into_any_element())
            }
            ComponentKind::CompoundButton => {
                if self.compound_button_demo.is_none() {
                    let theme = self.theme;
                    self.compound_button_demo = Some(cx.new(|_| {
                        CompoundButton::new("gallery-compound-button", "Create design", theme)
                            .secondary_content("Add a new design to this workspace")
                            .icon("✦")
                            .appearance(ButtonAppearance::Primary)
                    }));
                }
                self.compound_button_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::MenuButton => {
                if self.menu_button_demo.is_none() {
                    let theme = self.theme;
                    self.menu_button_demo = Some(cx.new(|_| {
                        MenuButton::new("gallery-menu-button", "More actions", theme).items([
                            MenuButtonItem::new("edit", "Edit"),
                            MenuButtonItem::new("duplicate", "Duplicate"),
                            MenuButtonItem::new("archive", "Archive"),
                            MenuButtonItem::new("delete", "Delete").disabled(true),
                        ])
                    }));
                }
                self.menu_button_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::SplitButton => {
                if self.split_button_demo.is_none() {
                    let theme = self.theme;
                    self.split_button_demo = Some(cx.new(|_| {
                        SplitButton::new("gallery-split-button", "Save", theme).items([
                            MenuButtonItem::new("save", "Save"),
                            MenuButtonItem::new("save-as", "Save as…"),
                            MenuButtonItem::new("save-copy", "Save a copy"),
                        ])
                    }));
                }
                self.split_button_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::RadioGroup => {
                if self.radio_demo.is_none() {
                    let theme = self.theme;
                    self.radio_demo = Some(cx.new(|_| {
                        RadioGroup::new(
                            "gallery-radio-group",
                            "Choose a layout",
                            vec![
                                RadioOption::new("comfortable", "Comfortable")
                                    .description("More space between controls"),
                                RadioOption::new("compact", "Compact"),
                                RadioOption::new("disabled", "Unavailable").disabled(true),
                            ],
                            theme,
                        )
                        .name("density")
                        .default_value("comfortable")
                        .layout(RadioGroupLayout::Vertical)
                    }));
                }
                self.radio_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::TabList => {
                if self.tab_demo.is_none() {
                    let theme = self.theme;
                    self.tab_demo = Some(cx.new(|_| {
                        TabList::new(
                            "gallery-tabs",
                            vec![
                                TabItem::new("overview", "Overview")
                                    .panel("Overview content for this component."),
                                TabItem::new("usage", "Usage")
                                    .panel("Keyboard arrows move between tabs."),
                                TabItem::new("disabled", "Disabled").disabled(true),
                            ],
                            theme,
                        )
                        .default_selected_value("overview")
                        .appearance(TabListAppearance::Subtle)
                    }));
                }
                self.tab_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::Rating => {
                if self.rating_demo.is_none() {
                    let theme = self.theme;
                    self.rating_demo = Some(cx.new(|_| {
                        Rating::new("gallery-rating", theme)
                            .label("Rate this component")
                            .default_value(3.5)
                            .step(0.5)
                            .color(RatingColor::Marigold)
                    }));
                }
                self.rating_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::RatingDisplay => Some(
                RatingDisplay::new(Some(4.6), self.theme)
                    .count(1260)
                    .color(RatingColor::Marigold)
                    .render(),
            ),
            ComponentKind::Breadcrumb => {
                if self.breadcrumb_demo.is_none() {
                    let theme = self.theme;
                    self.breadcrumb_demo = Some(cx.new(|_| {
                        Breadcrumb::new(
                            "gallery-breadcrumb",
                            vec![
                                BreadcrumbItem::new("Home").href("/"),
                                BreadcrumbItem::new("Design system").href("/design-system"),
                                BreadcrumbItem::new("Components").href("/components"),
                                BreadcrumbItem::new("Navigation").href("/components/navigation"),
                                BreadcrumbItem::new("Breadcrumb"),
                            ],
                            theme,
                        )
                        .max_visible(3)
                        .focus_mode(BreadcrumbFocusMode::Arrow)
                        .on_navigate(|_, _, _| {})
                    }));
                }
                self.breadcrumb_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::Link => Some(
                Link::new("gallery-link", "Read the component guidance", self.theme)
                    .href("/guidance/components")
                    .inline(true)
                    .appearance(LinkAppearance::Default)
                    .on_activate(|_, _| {})
                    .render()
                    .into_any_element(),
            ),
            ComponentKind::Field => Some(
                Field::new("gallery-field", self.theme)
                    .label("Workspace name")
                    .required(true)
                    .validation_state(FieldValidationState::Error)
                    .validation_message("A workspace with this name already exists.")
                    .hint("Use a short, descriptive name.")
                    .child(
                        div()
                            .h(px(36.0))
                            .w(px(280.0))
                            .flex()
                            .items_center()
                            .px(px(Spacing::SMALL))
                            .rounded_md()
                            .border_1()
                            .border_color(self.theme.colors.stroke1.to_gpui())
                            .bg(self.theme.colors.background1.to_gpui())
                            .child("Design Systems"),
                    )
                    .render(),
            ),
            ComponentKind::MessageBar => {
                if self.message_bar_demo.is_none() {
                    let theme = self.theme;
                    self.message_bar_demo = Some(cx.new(|_| {
                        MessageBar::new(
                            "gallery-message-bar",
                            "Your changes were saved to this workspace.",
                            theme,
                        )
                        .title("Saved")
                        .intent(MessageBarIntent::Success)
                        .layout(MessageBarLayout::SingleLine)
                        .shape(MessageBarShape::Rounded)
                        .dismissible(true)
                    }));
                }
                self.message_bar_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::InfoLabel => {
                if self.info_label_demo.is_none() {
                    let theme = self.theme;
                    self.info_label_demo = Some(cx.new(|_| {
                        InfoLabel::new(
                            "gallery-info-label",
                            "Project visibility",
                            "Private projects are only visible to people you invite.",
                            theme,
                        )
                        .required(true)
                    }));
                }
                self.info_label_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::Popover => {
                if self.popover_demo.is_none() {
                    let theme = self.theme;
                    self.popover_demo = Some(cx.new(|_| {
                        Popover::new(
                            "gallery-popover",
                            "Open project details",
                            "This popover is anchored to its trigger and closes with Escape or an outside click.",
                            theme,
                        )
                        .placement(OverlayPlacement::Bottom)
                        .appearance(PopoverAppearance::Brand)
                        .size(PopoverSize::Medium)
                        .with_arrow(true)
                    }));
                }
                self.popover_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::Tooltip => {
                if self.tooltip_demo.is_none() {
                    let theme = self.theme;
                    self.tooltip_demo = Some(cx.new(|_| {
                        Tooltip::new(
                            "gallery-tooltip",
                            "Hover to learn more",
                            "Tooltips provide short descriptions for controls.",
                            theme,
                        )
                        .relationship(TooltipRelationship::Description)
                        .appearance(TooltipAppearance::Normal)
                        .placement(OverlayPlacement::Top)
                        .with_arrow(true)
                    }));
                }
                self.tooltip_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::Dialog => {
                if self.dialog_demo.is_none() {
                    let theme = self.theme;
                    self.dialog_demo = Some(cx.new(|_| {
                        Dialog::new(
                            "gallery-dialog",
                            "Open dialog",
                            "Create this workspace?",
                            "The workspace will be created with the selected members and permissions.",
                            theme,
                        )
                        .modal_type(DialogModalType::Modal)
                        .primary_action("Create workspace")
                        .secondary_action("Cancel")
                    }));
                }
                self.dialog_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::Drawer => {
                if self.drawer_demo.is_none() {
                    let theme = self.theme;
                    self.drawer_demo = Some(cx.new(|_| {
                        Drawer::new(
                            "gallery-drawer",
                            "Open details drawer",
                            "Workspace details",
                            "Members, settings, and recent activity appear in this side panel.",
                            theme,
                        )
                        .position(DrawerPosition::Right)
                        .size(DrawerSize::Medium)
                        .modal(true)
                        .close_on_backdrop(true)
                    }));
                }
                self.drawer_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::Tag => Some(
                Tag::new("gallery-tag", "Design system", self.theme)
                    .appearance(TagAppearance::Brand)
                    .shape(TagShape::Rounded)
                    .size(TagSize::Medium)
                    .icon("✦")
                    .render()
                    .into_any_element(),
            ),
            ComponentKind::InteractionTag => {
                if self.interaction_tag_demo.is_none() {
                    let theme = self.theme;
                    self.interaction_tag_demo = Some(cx.new(|_| {
                        InteractionTag::new("gallery-interaction-tag", "design", "Design", theme)
                            .appearance(TagAppearance::Outline)
                            .default_selected(true)
                    }));
                }
                self.interaction_tag_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::TagGroup => {
                if self.tag_group_demo.is_none() {
                    let theme = self.theme;
                    self.tag_group_demo = Some(cx.new(|_| {
                        TagGroup::new(
                            "gallery-tag-group",
                            vec![
                                TagGroupItem::new("design", "Design"),
                                TagGroupItem::new("engineering", "Engineering"),
                                TagGroupItem::new("research", "Research"),
                            ],
                            theme,
                        )
                        .appearance(TagAppearance::Filled)
                        .size(TagSize::Small)
                        .default_selected_values(["design"])
                        .dismissible(true)
                    }));
                }
                self.tag_group_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::TagPicker => {
                if self.tag_picker_demo.is_none() {
                    let theme = self.theme;
                    self.tag_picker_demo = Some(cx.new(|_| {
                        TagPicker::new(
                            "gallery-tag-picker",
                            "Project teams",
                            vec![
                                TagPickerOption::new("design", "Design")
                                    .group("Product teams")
                                    .secondary_text("Design system and UX"),
                                TagPickerOption::new("engineering", "Engineering")
                                    .group("Product teams"),
                                TagPickerOption::new("research", "Research").group("Product teams"),
                                TagPickerOption::new("operations", "Operations")
                                    .group("Business teams"),
                                TagPickerOption::new("finance", "Finance")
                                    .group("Business teams")
                                    .disabled(true),
                            ],
                            theme,
                        )
                        .placeholder("Search teams")
                        .default_selected_values(["design"])
                        .size(TagSize::Small)
                        .appearance(TagAppearance::Filled)
                    }));
                }
                self.tag_picker_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::Menu => {
                if self.menu_demo.is_none() {
                    let theme = self.theme;
                    self.menu_demo = Some(cx.new(|_| {
                        Menu::new(
                            "gallery-menu",
                            "File actions",
                            vec![
                                MenuEntry::new("new", "New file").icon("＋").group("Create"),
                                MenuEntry::new("duplicate", "Duplicate")
                                    .icon("▣")
                                    .group("Create"),
                                MenuEntry::new("guides", "Show guides")
                                    .kind(MenuItemKind::Checkbox)
                                    .group("View"),
                                MenuEntry::new("align-left", "Align left")
                                    .kind(MenuItemKind::Radio)
                                    .group("Alignment"),
                                MenuEntry::new("align-center", "Align center")
                                    .kind(MenuItemKind::Radio)
                                    .group("Alignment"),
                                MenuEntry::new("delete", "Delete")
                                    .disabled(true)
                                    .group("Danger zone"),
                            ],
                            theme,
                        )
                        .label("File actions")
                        .selected_values(["guides", "align-left"])
                    }));
                }
                self.menu_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::MenuList => {
                if self.menu_list_demo.is_none() {
                    let theme = self.theme;
                    self.menu_list_demo = Some(cx.new(|_| {
                        MenuList::new(
                            "gallery-menu-list",
                            vec![
                                MenuEntry::new("copy", "Copy").icon("⧉").group("Edit"),
                                MenuEntry::new("paste", "Paste").icon("▤").group("Edit"),
                                MenuEntry::new("wrap", "Word wrap")
                                    .kind(MenuItemKind::Checkbox)
                                    .group("View"),
                                MenuEntry::new("rename", "Rename").disabled(true),
                            ],
                            theme,
                        )
                        .selected_values(["wrap"])
                    }));
                }
                self.menu_list_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::List => {
                if self.list_demo.is_none() {
                    let theme = self.theme;
                    self.list_demo = Some(cx.new(|_| {
                        List::new(
                            "gallery-list",
                            "Select teams",
                            vec![
                                ListItem::new("design", "Design")
                                    .description("Design system and UX")
                                    .secondary("12 members"),
                                ListItem::new("engineering", "Engineering")
                                    .description("Application development")
                                    .secondary("28 members"),
                                ListItem::new("research", "Research")
                                    .description("Customer and market research")
                                    .disabled(true),
                            ],
                            theme,
                        )
                        .selection_mode(ListSelectionMode::Multiple)
                        .orientation(ListOrientation::Vertical)
                        .density(ListDensity::Normal)
                        .default_selected_values(["design"])
                    }));
                }
                self.list_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::Toolbar => {
                if self.toolbar_demo.is_none() {
                    let theme = self.theme;
                    self.toolbar_demo = Some(cx.new(|_| {
                        Toolbar::new(
                            "gallery-toolbar",
                            "Text formatting",
                            vec![
                                ToolbarItem::new("bold", "Bold").icon("B").pressed(true),
                                ToolbarItem::new("italic", "Italic").icon("I"),
                                ToolbarItem::new("underline", "Underline").icon("U"),
                                ToolbarItem::new("link", "Insert link")
                                    .icon("↗")
                                    .disabled(true),
                            ],
                            theme,
                        )
                        .orientation(ToolbarOrientation::Horizontal)
                    }));
                }
                self.toolbar_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::Nav => {
                if self.nav_demo.is_none() {
                    let theme = self.theme;
                    self.nav_demo = Some(cx.new(|_| {
                        Nav::new(
                            "gallery-nav",
                            "Workspace navigation",
                            vec![
                                NavItem::new("home", "Home").href("/"),
                                NavItem::new("workspaces", "Workspaces")
                                    .icon("▦")
                                    .children([
                                        NavItem::new("overview", "Overview")
                                            .href("/workspaces/overview"),
                                        NavItem::new("members", "Members")
                                            .href("/workspaces/members"),
                                        NavItem::new("settings", "Settings")
                                            .href("/workspaces/settings"),
                                    ]),
                                NavItem::new("reports", "Reports")
                                    .href("/reports")
                                    .icon("▤"),
                                NavItem::new("disabled", "Unavailable section").disabled(true),
                            ],
                            theme,
                        )
                        .default_selected_value("members")
                        .expanded_values(["workspaces"])
                        .on_navigate(|_, _, _, _| {})
                    }));
                }
                self.nav_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::Toast => {
                if self.toast_demo.is_none() {
                    let theme = self.theme;
                    self.toast_demo = Some(cx.new(|_| {
                        Toaster::new("gallery-toaster", theme)
                            .position(ToastPosition::BottomEnd)
                            .limit(Some(3))
                            .timeout(None)
                            .pause_on_hover(true)
                    }));
                    if let Some(toaster) = self.toast_demo.as_ref().cloned() {
                        toaster.update(cx, |toaster, cx| {
                            toaster.dispatch(
                                "Project saved",
                                Some("Your changes are available to the team.".into()),
                                Some(ToastIntent::Success),
                                0,
                                cx,
                            );
                        });
                    }
                }
                let theme = self.theme;
                let show = Button::new("gallery-show-toast", "Show notification", theme)
                    .appearance(ButtonAppearance::Primary)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(toaster) = this.toast_demo.as_ref() {
                            toaster.update(cx, |toaster, cx| {
                                toaster.dispatch(
                                    "New activity",
                                    Some("A teammate updated the project.".into()),
                                    Some(ToastIntent::Info),
                                    0,
                                    cx,
                                );
                            });
                        }
                    }))
                    .render();
                let dismiss = Button::new("gallery-dismiss-toasts", "Dismiss all", theme)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(toaster) = this.toast_demo.as_ref() {
                            toaster.update(cx, |toaster, cx| toaster.dismiss_all(cx));
                        }
                    }))
                    .render();
                let stack = self.toast_demo.as_ref().cloned();
                Some(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(Spacing::SMALL))
                        .child(
                            div()
                                .flex()
                                .gap(px(Spacing::SMALL))
                                .child(show)
                                .child(dismiss),
                        )
                        .child(
                            div()
                                .relative()
                                .h(px(240.0))
                                .w_full()
                                .border_1()
                                .border_color(theme.colors.stroke2.to_gpui())
                                .rounded_md()
                                .child(stack.unwrap().into_any_element()),
                        )
                        .into_any_element(),
                )
            }
            ComponentKind::Tree => {
                if self.tree_demo.is_none() {
                    let theme = self.theme;
                    self.tree_demo = Some(cx.new(|_| {
                        Tree::new(
                            "gallery-tree",
                            "Workspace files",
                            vec![
                                TreeItem::new("src", "src").icon("▣").children([
                                    TreeItem::new("src-components", "components")
                                        .icon("▣")
                                        .children([
                                            TreeItem::new("src-buttons", "buttons.rs")
                                                .icon("▤")
                                                .description("Button and split button controls"),
                                            TreeItem::new("src-tree", "tree.rs").icon("▤"),
                                        ]),
                                    TreeItem::new("src-theme", "theme.rs").icon("▤"),
                                ]),
                                TreeItem::new("docs", "docs")
                                    .icon("▣")
                                    .children([TreeItem::new("coverage", "COMPONENT_COVERAGE.md")
                                        .icon("▤")]),
                                TreeItem::new("locked", "Restricted folder")
                                    .icon("▣")
                                    .disabled(true),
                            ],
                            theme,
                        )
                        .selection_mode(TreeSelectionMode::Single)
                        .default_selected_values(["src-buttons"])
                        .default_open_values(["src", "src-components"])
                    }));
                }
                self.tree_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::TeachingPopover => {
                if self.teaching_popover_demo.is_none() {
                    let theme = self.theme;
                    self.teaching_popover_demo = Some(cx.new(|_| {
                        TeachingPopover::new(
                            "gallery-teaching-popover",
                            "Show product tour",
                            vec![
                                TeachingPopoverStep::new(
                                    "create",
                                    "Create a workspace",
                                    "Bring projects, people, and files together in one place.",
                                )
                                .media_label("Workspace preview"),
                                TeachingPopoverStep::new(
                                    "invite",
                                    "Invite the team",
                                    "Add collaborators and choose the roles they should have.",
                                ),
                                TeachingPopoverStep::new(
                                    "finish",
                                    "You're ready to go",
                                    "Your workspace is set up. Start with a project or invite more people.",
                                ),
                            ],
                            theme,
                        )
                        .header("Getting started")
                        .placement(OverlayPlacement::Bottom)
                        .with_arrow(true)
                        .default_value("create")
                    }));
                }
                self.teaching_popover_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::Table => {
                if self.table_demo.is_none() {
                    let theme = self.theme;
                    self.table_demo = Some(cx.new(|_| {
                        Table::new(
                            "gallery-table",
                            "Team members",
                            vec![
                                TableColumn::new("name", "Name").width(180.0).sortable(true),
                                TableColumn::new("role", "Role").width(150.0).sortable(true),
                                TableColumn::new("team", "Team").width(140.0).sortable(true),
                            ],
                            vec![
                                TableRow::new(
                                    "adele",
                                    ["Adele Vance", "Product designer", "Design"],
                                ),
                                TableRow::new("kai", ["Kai O'Neil", "Engineer", "Platform"]),
                                TableRow::new("marta", ["Marta Silva", "Researcher", "Insights"]),
                                TableRow::new(
                                    "lee",
                                    ["Lee Robinson", "Engineer", "Design systems"],
                                )
                                .disabled(true),
                            ],
                            theme,
                        )
                        .selection_mode(TableSelectionMode::Multiple)
                        .default_selected_values(["adele"])
                        .on_sort(|_, _, _, _| {})
                    }));
                }
                self.table_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::DataGrid => {
                if self.data_grid_demo.is_none() {
                    let theme = self.theme;
                    self.data_grid_demo = Some(cx.new(|_| {
                        DataGrid::new(
                            "gallery-data-grid",
                            "Release overview",
                            vec![
                                TableColumn::new("project", "Project")
                                    .width(170.0)
                                    .sortable(true),
                                TableColumn::new("owner", "Owner")
                                    .width(140.0)
                                    .sortable(true),
                                TableColumn::new("status", "Status")
                                    .width(120.0)
                                    .sortable(true),
                                TableColumn::new("due", "Due date")
                                    .width(120.0)
                                    .sortable(true),
                            ],
                            vec![
                                TableRow::new(
                                    "alpha",
                                    ["Fluent UI", "Adele Vance", "In progress", "Dec 22"],
                                ),
                                TableRow::new(
                                    "beta",
                                    ["Component gallery", "Kai O'Neil", "Review", "Dec 24"],
                                ),
                                TableRow::new(
                                    "gamma",
                                    ["Native controls", "Marta Silva", "Planned", "Jan 04"],
                                ),
                            ],
                            theme,
                        )
                        .selection_mode(TableSelectionMode::Single)
                        .on_sort(|_, _, _, _| {})
                    }));
                }
                self.data_grid_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::Input => {
                if self.input_demo.is_none() {
                    let theme = self.theme;
                    self.input_demo = Some(cx.new(|_| {
                        Input::new("gallery-input", "Work email", theme)
                            .placeholder("name@company.com")
                            .input_type(TextInputType::Email)
                            .appearance(TextInputAppearance::Outline)
                            .size(TextInputSize::Medium)
                            .required(true)
                            .max_length(120)
                    }));
                }
                self.input_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::SearchBox => {
                if self.search_box_demo.is_none() {
                    let theme = self.theme;
                    self.search_box_demo = Some(cx.new(|_| {
                        SearchBox::new("gallery-search-box", "Search people", theme)
                            .placeholder("Search by name or email")
                            .clearable(true)
                            .on_submit(|_, _, _| {})
                    }));
                }
                self.search_box_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::Select => {
                if self.select_demo.is_none() {
                    let theme = self.theme;
                    self.select_demo = Some(cx.new(|_| {
                        Select::new(
                            "gallery-select",
                            "Project status",
                            vec![
                                ComboOption {
                                    value: "planned".into(),
                                    label: "Planned".into(),
                                    disabled: false,
                                    group: Some("Work status".into()),
                                },
                                ComboOption {
                                    value: "active".into(),
                                    label: "In progress".into(),
                                    disabled: false,
                                    group: Some("Work status".into()),
                                },
                                ComboOption {
                                    value: "review".into(),
                                    label: "In review".into(),
                                    disabled: false,
                                    group: Some("Work status".into()),
                                },
                                ComboOption {
                                    value: "done".into(),
                                    label: "Complete".into(),
                                    disabled: true,
                                    group: Some("Work status".into()),
                                },
                            ],
                            theme,
                        )
                        .selected_values(vec!["active".into()])
                        .on_change(|_, _, _| {})
                    }));
                }
                self.select_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::Textarea => {
                if self.textarea_demo.is_none() {
                    let theme = self.theme;
                    self.textarea_demo = Some(cx.new(|_| {
                        Textarea::new("gallery-textarea", "Description", theme)
                            .default_value("Describe the work and the expected outcome.")
                            .placeholder("Add a description")
                            .rows(4)
                            .max_length(500)
                    }));
                }
                self.textarea_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::Slider => {
                if self.slider_demo.is_none() {
                    let theme = self.theme;
                    self.slider_demo = Some(cx.new(|_| {
                        Slider::new("gallery-slider", "Volume", 0.0, 100.0, theme)
                            .step(5.0)
                            .default_value(65.0)
                            .size(SliderSize::Medium)
                            .orientation(SliderOrientation::Horizontal)
                            .marks([0.0, 25.0, 50.0, 75.0, 100.0])
                    }));
                }
                self.slider_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::SpinButton => {
                if self.spin_button_demo.is_none() {
                    let theme = self.theme;
                    self.spin_button_demo = Some(cx.new(|_| {
                        SpinButton::new("gallery-spin-button", "Number of seats", theme)
                            .range(1.0, 48.0, 1.0)
                            .default_value(8.0)
                            .size(SpinButtonSize::Medium)
                            .required(true)
                    }));
                }
                self.spin_button_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::Overflow => {
                if self.overflow_demo.is_none() {
                    let theme = self.theme;
                    self.overflow_demo = Some(cx.new(|_| {
                        Overflow::new(
                            "gallery-overflow",
                            "Document actions",
                            vec![
                                OverflowItem::new("edit", "Edit")
                                    .icon("✎")
                                    .width(88.0)
                                    .priority(10)
                                    .group_id("primary"),
                                OverflowItem::new("share", "Share")
                                    .icon("↗")
                                    .width(96.0)
                                    .priority(9)
                                    .group_id("primary"),
                                OverflowItem::new("copy", "Copy link")
                                    .icon("⧉")
                                    .width(110.0)
                                    .priority(6)
                                    .group_id("secondary"),
                                OverflowItem::new("download", "Download")
                                    .icon("↓")
                                    .width(122.0)
                                    .priority(5)
                                    .group_id("secondary"),
                                OverflowItem::new("archive", "Archive")
                                    .icon("▣")
                                    .width(104.0)
                                    .priority(2)
                                    .group_id("secondary"),
                                OverflowItem::new("delete", "Delete")
                                    .icon("×")
                                    .width(94.0)
                                    .priority(1)
                                    .pinned(true),
                            ],
                            theme,
                        )
                        .available_width(360.0)
                        .divider(OverflowDivider::new("primary", "share"))
                        .divider(OverflowDivider::new("secondary", "download"))
                        .on_activate(|_, _, _| {})
                    }));
                }
                self.overflow_demo
                    .as_ref()
                    .cloned()
                    .map(IntoElement::into_any_element)
            }
            ComponentKind::Avatar => Some(
                Avatar::new(self.theme)
                    .name("Adele Vance")
                    .color(crate::components::AvatarColor::Colorful)
                    .presence(PresenceStatus::Available)
                    .render(),
            ),
            ComponentKind::FluentProvider => Some(
                FluentProvider::from_theme(self.theme)
                    .wrap(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(Spacing::SMALL))
                            .p(px(Spacing::MEDIUM))
                            .child("This subtree inherits the selected Fluent surface tokens.")
                            .child(
                                Button::new("gallery-provider-child", "Provider child", self.theme)
                                    .render(),
                            ),
                    )
                    .into_any_element(),
            ),
            ComponentKind::Portal => {
                if self.portal_demo.is_none() {
                    let theme = self.theme;
                    self.portal_demo =
                        Some(cx.new(|_| PortalHost::new("gallery-portal-host", theme)));
                }
                let theme = self.theme;
                let mount = Button::new("gallery-mount-portal", "Mount overlay content", theme)
                    .appearance(ButtonAppearance::Primary)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(host) = this.portal_demo.as_ref() {
                            Portal::mount(
                                host,
                                "gallery-overlay",
                                PortalPosition::Center,
                                PortalAppearance::Dimmed,
                                true,
                                || {
                                    div()
                                        .p(px(Spacing::LARGE))
                                        .rounded_lg()
                                        .bg(gpui::white())
                                        .text_color(gpui::black())
                                        .child("Content mounted in the independent portal layer")
                                },
                                cx,
                            );
                        }
                    }))
                    .render();
                let unmount = Button::new("gallery-unmount-portal", "Unmount", theme)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(host) = this.portal_demo.as_ref() {
                            Portal::unmount(host, "gallery-overlay", cx);
                        }
                    }))
                    .render();
                let host = self.portal_demo.as_ref().cloned().unwrap();
                Some(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(Spacing::SMALL))
                        .child(
                            div()
                                .flex()
                                .gap(px(Spacing::SMALL))
                                .child(mount)
                                .child(unmount),
                        )
                        .child(
                            div()
                                .relative()
                                .h(px(240.0))
                                .w_full()
                                .border_1()
                                .border_color(theme.colors.stroke2.to_gpui())
                                .rounded_md()
                                .child(host.into_any_element()),
                        )
                        .into_any_element(),
                )
            }
            ComponentKind::ToMountNodeProps => Some(
                div()
                    .text_color(self.theme.colors.foreground2.to_gpui())
                    .child("Portal helper configuration; use Portal::mount with a PortalHost.")
                    .into_any_element(),
            ),
            ComponentKind::AvatarGroup => {
                if self
                    .avatar_group_demo
                    .as_ref()
                    .is_none_or(|(existing, _)| *existing != kind)
                {
                    let theme = self.theme;
                    let people = [
                        "Johnie McConnell",
                        "Allan Munger",
                        "Erik Nason",
                        "Kristin Patterson",
                        "Daisy Phillips",
                        "Carole Poland",
                        "Carlos Slattery",
                    ];
                    self.avatar_group_demo = Some((
                        kind,
                        cx.new(|_| {
                            AvatarGroup::new("gallery-avatar-group", theme)
                                .avatars(people.into_iter().map(|name| {
                                    Avatar::new(theme)
                                        .name(name)
                                        .color(crate::components::AvatarColor::Colorful)
                                }))
                                .layout(AvatarGroupLayout::Stack)
                                .max_inline_items(5)
                        }),
                    ));
                }
                self.avatar_group_demo
                    .as_ref()
                    .map(|(_, entity)| entity.clone().into_any_element())
            }
            ComponentKind::Persona => Some(
                Persona::new("Adele Vance", self.theme)
                    .secondary_text("Available · Design")
                    .tertiary_text("Seattle")
                    .presence(PresenceStatus::Available)
                    .size(PersonaSize::Large)
                    .text_position(PersonaTextPosition::After)
                    .render(),
            ),
            ComponentKind::Card
            | ComponentKind::CardFooter
            | ComponentKind::CardHeader
            | ComponentKind::CardPreview => {
                if self
                    .card_demo
                    .as_ref()
                    .is_none_or(|(existing, _)| *existing != kind)
                {
                    let theme = self.theme;
                    self.card_demo = Some((
                        kind,
                        cx.new(|_| {
                            Card::new("gallery-card", theme)
                                .appearance(CardAppearance::Filled)
                                .orientation(CardOrientation::Vertical)
                                .size(CardSize::Medium)
                                .default_selected(false)
                                .child(
                                    CardPreview::new(
                                        div()
                                            .w_full()
                                            .h(px(120.0))
                                            .bg(theme.colors.brand_background.to_gpui())
                                            .child("Preview"),
                                    )
                                    .height(120.0)
                                    .render(),
                                )
                                .child(
                                    CardHeader::new(theme)
                                        .header(div().child("Design system updates"))
                                        .description(div().child("Recent Fluent UI release notes"))
                                        .render(),
                                )
                                .child(
                                    CardFooter::new()
                                        .content(div().child("Updated today"))
                                        .render(),
                                )
                        }),
                    ));
                }
                self.card_demo
                    .as_ref()
                    .map(|(_, entity)| entity.clone().into_any_element())
            }
            ComponentKind::Badge => Some(
                cx.new(|_| {
                    Badge::new("New", self.theme)
                        .appearance(BadgeAppearance::Tint)
                        .shape(BadgeShape::Rounded)
                        .size(BadgeSize::Medium)
                        .color(BadgeColor::Brand)
                })
                .into_any_element(),
            ),
            ComponentKind::CounterBadge => Some(
                cx.new(|_| CounterBadge::new(12, self.theme).max(9).show_zero(true))
                    .into_any_element(),
            ),
            ComponentKind::PresenceBadge => Some(
                cx.new(|_| {
                    PresenceBadge::new(PresenceStatus::Available, self.theme).out_of_office(true)
                })
                .into_any_element(),
            ),
            ComponentKind::Divider => Some(
                cx.new(|_| {
                    Divider::new(self.theme)
                        .content("or")
                        .appearance(DividerAppearance::Default)
                })
                .into_any_element(),
            ),
            ComponentKind::Image => Some(
                cx.new(|_| {
                    Image::new(
                        "https://images.unsplash.com/photo-1490730141103-6cac27aaab94?w=640",
                        "Sunset over hills",
                        self.theme,
                    )
                    .size(180.0, 110.0)
                })
                .into_any_element(),
            ),
            ComponentKind::Label => Some(
                cx.new(|_| Label::new("Email address", self.theme).required("*"))
                    .into_any_element(),
            ),
            ComponentKind::ProgressBar => Some(
                cx.new(|_| {
                    ProgressBar::new(self.theme)
                        .value(0.62)
                        .label("Upload progress")
                        .validation(BadgeColor::Brand)
                })
                .into_any_element(),
            ),
            ComponentKind::Skeleton => Some(
                cx.new(|_| {
                    Skeleton::new(self.theme)
                        .shape(SkeletonShape::Text)
                        .lines(3)
                })
                .into_any_element(),
            ),
            ComponentKind::Spinner => Some(
                cx.new(|_| Spinner::new(self.theme).label("Loading"))
                    .into_any_element(),
            ),
            ComponentKind::Text => Some(
                cx.new(|_| {
                    Text::new("A Fluent design system", self.theme)
                        .size(400)
                        .weight(TextWeight::Semibold)
                        .block(true)
                })
                .into_any_element(),
            ),
            _ => None,
        }
    }
}

impl Render for ComponentGallery {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let theme = self.theme;
        if self.calendar_compat_demo.is_none() {
            self.calendar_compat_demo =
                Some(cx.new(|_| {
                    Calendar::new("gallery-compat-calendar", theme).show_month_picker(false)
                }));
        }
        if self.date_picker_compat_demo.is_none() {
            self.date_picker_compat_demo = Some(cx.new(|_| {
                DatePicker::new("gallery-compat-date-picker", "Date", theme)
                    .allow_text_input(true)
                    .show_month_picker(false)
            }));
        }
        if self.time_picker_compat_demo.is_none() {
            self.time_picker_compat_demo = Some(cx.new(|_| {
                TimePicker::new("gallery-compat-time-picker", "Time", theme)
                    .start_hour(8)
                    .end_hour(18)
                    .increment(30)
                    .hour_cycle(Some(TimePickerHourCycle::H12))
            }));
        }
        let calendar_compat_demo = self.calendar_compat_demo.as_ref().cloned().unwrap();
        let date_picker_compat_demo = self.date_picker_compat_demo.as_ref().cloned().unwrap();
        let time_picker_compat_demo = self.time_picker_compat_demo.as_ref().cloned().unwrap();
        let kind = self.selected_component;
        let mut catalog_buttons = Vec::with_capacity(ComponentKind::ALL.len());
        for kind in ComponentKind::ALL {
            catalog_buttons.push(self.catalog_button(kind, cx));
        }
        let contract = kind.contract();
        let profile = kind.behavior_profile();
        let title = contract.title.rsplit('/').next().unwrap_or(contract.title);
        let specialized_demo = self.stateful_demo(kind, cx);
        div()
            .id("fluent-ui-gallery-root")
            .flex()
            .flex_col()
            .size_full()
            .overflow_y_scroll()
            .gap(px(Spacing::XXL))
            .p(px(Spacing::XXL))
            .bg(theme.colors.background1.to_gpui())
            .text_color(theme.colors.foreground1.to_gpui())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(Spacing::XS))
                    .child(
                        div()
                            .text_size(px(TextRole::Title.metrics().size))
                            .font_weight(TextRole::Title.gpui_weight())
                            .child("Fluent UI — Component Gallery"),
                    )
                    .child(
                        div()
                            .text_size(px(TextRole::Body.metrics().size))
                            .text_color(theme.colors.foreground2.to_gpui())
                            .child("Native GPUI components, semantic tokens, and theme profiles"),
                    ),
            )
            .child(divider(&theme))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(Spacing::MEDIUM))
                    .child(self.section_title("Component catalog — 68 upstream pages"))
                    .child(
                        div()
                            .text_size(px(TextRole::Caption.metrics().size))
                            .text_color(theme.colors.foreground2.to_gpui())
                            .child("Story names index the upstream source; samples below use component-specific native views and behaviors."),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(Spacing::XS))
                            .children(catalog_buttons),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(Spacing::SMALL))
                            .p(px(Spacing::LARGE))
                            .rounded_lg()
                            .border_1()
                            .border_color(theme.colors.stroke2.to_gpui())
                            .bg(theme.colors.background2.to_gpui())
                            .child(self.section_title(title))
                            .child(format!(
                                "{} official stories · {:?} family · {:?} behavior profile",
                                contract.story_names.len(),
                                kind.family(),
                                profile
                            ))
                            .child(div().flex().flex_wrap().gap(px(Spacing::XXS)).children(
                                contract.story_names.iter().map(|story| {
                                    div()
                                        .rounded_full()
                                        .bg(theme.colors.background3.to_gpui())
                                        .text_color(theme.colors.foreground2.to_gpui())
                                        .text_size(px(TextRole::Caption.metrics().size))
                                        .px(px(Spacing::SMALL))
                                        .py(px(Spacing::XXS))
                                        .child(*story)
                                }),
                            ))
                            .when(specialized_demo.is_none(), |panel| panel.child(
                                div()
                                    .text_size(px(TextRole::Caption.metrics().size))
                                    .text_color(theme.colors.foreground2.to_gpui())
                                    .child("This upstream entry is a helper without a standalone rendered surface."),
                            ))
                            .when_some(specialized_demo, |panel, demo| {
                                panel.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(Spacing::SMALL))
                                        .pt(px(Spacing::MEDIUM))
                                        .child("Interactive native example")
                                        .child(demo),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(Spacing::MEDIUM))
                    .child(self.section_title("Date and time compatibility controls"))
                    .child(
                        div()
                            .text_size(px(TextRole::Caption.metrics().size))
                            .text_color(theme.colors.foreground2.to_gpui())
                            .child("Calendar, DatePicker, and TimePicker come from Fluent's separately published React compatibility packages."),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(Spacing::MEDIUM))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w(px(300.0))
                                    .gap(px(Spacing::SMALL))
                                    .p(px(Spacing::MEDIUM))
                                    .rounded_md()
                                    .border_1()
                                    .border_color(theme.colors.stroke2.to_gpui())
                                    .bg(theme.colors.background2.to_gpui())
                                    .child(self.section_title("Calendar"))
                                    .child(calendar_compat_demo.into_any_element()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w(px(220.0))
                                    .gap(px(Spacing::SMALL))
                                    .p(px(Spacing::MEDIUM))
                                    .rounded_md()
                                    .border_1()
                                    .border_color(theme.colors.stroke2.to_gpui())
                                    .bg(theme.colors.background2.to_gpui())
                                    .child(self.section_title("DatePicker"))
                                    .child(date_picker_compat_demo.into_any_element()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w(px(220.0))
                                    .gap(px(Spacing::SMALL))
                                    .p(px(Spacing::MEDIUM))
                                    .rounded_md()
                                    .border_1()
                                    .border_color(theme.colors.stroke2.to_gpui())
                                    .bg(theme.colors.background2.to_gpui())
                                    .child(self.section_title("TimePicker"))
                                    .child(time_picker_compat_demo.into_any_element()),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(Spacing::MEDIUM))
                    .child(self.section_title("Themes"))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(Spacing::SMALL))
                            .child(self.theme_button(ThemeId::FluentDefaultLight, cx))
                            .child(self.theme_button(ThemeId::FluentDefaultDark, cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(Spacing::SMALL))
                            .child(self.theme_button(ThemeId::Light, cx))
                            .child(self.theme_button(ThemeId::Dark, cx))
                            .child(self.theme_button(ThemeId::Classic, cx))
                            .child(self.theme_button(ThemeId::HighContrast, cx)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(Spacing::MEDIUM))
                    .child(self.section_title("Actions"))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(Spacing::SMALL))
                            .child(Button::new("gallery-primary", "Primary", theme).render())
                            .child(
                                Button::new("gallery-secondary", "Secondary", theme)
                                    .appearance(ButtonAppearance::Secondary)
                                    .render(),
                            )
                            .child(
                                Button::new("gallery-outline", "Outline", theme)
                                    .appearance(ButtonAppearance::Outline)
                                    .render(),
                            )
                            .child(
                                Button::new("gallery-subtle", "Subtle", theme)
                                    .appearance(ButtonAppearance::Subtle)
                                    .render(),
                            )
                            .child(
                                Button::new("gallery-transparent", "Transparent", theme)
                                    .appearance(ButtonAppearance::Transparent)
                                    .render(),
                            )
                            .child(
                                Button::new("gallery-disabled", "Disabled", theme)
                                    .disabled(true)
                                    .render(),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(Spacing::SMALL))
                            .child(
                                Button::new("gallery-small", "Small", theme)
                                    .size(ButtonSize::Small)
                                    .render(),
                            )
                            .child(
                                Button::new("gallery-medium", "Medium", theme)
                                    .size(ButtonSize::Medium)
                                    .appearance(ButtonAppearance::Secondary)
                                    .render(),
                            )
                            .child(
                                Button::new("gallery-large", "Large", theme)
                                    .size(ButtonSize::Large)
                                    .appearance(ButtonAppearance::Secondary)
                                    .render(),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(Spacing::MEDIUM))
                    .child(self.section_title("Feedback"))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(Spacing::SMALL))
                            .child(badge("Neutral", &theme, BadgeTone::Neutral))
                            .child(badge("Brand", &theme, BadgeTone::Brand))
                            .child(badge("Success", &theme, BadgeTone::Success))
                            .child(badge("Warning", &theme, BadgeTone::Warning))
                            .child(badge("Danger", &theme, BadgeTone::Danger)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(Spacing::MEDIUM))
                    .child(self.section_title("Color foundations"))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(Spacing::MEDIUM))
                            .child(self.swatch("Background 1", theme.colors.background1))
                            .child(self.swatch("Background 2", theme.colors.background2))
                            .child(self.swatch("Background 3", theme.colors.background3))
                            .child(self.swatch("Brand", theme.colors.brand_background))
                            .child(self.swatch("Focus", theme.colors.focus_stroke))
                            .child(self.swatch("Danger", theme.colors.danger_foreground)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(Spacing::MEDIUM))
                    .child(self.section_title("Surface and elevation"))
                    .child(
                        surface(&theme, Elevation::Level8)
                            .child("Floating surfaces use the shared elevation foundation."),
                    ),
            )
            .child(
                div()
                    .text_size(px(TextRole::Caption.metrics().size))
                    .text_color(theme.colors.foreground3.to_gpui())
                    .child(format!("Active profile: {}", self.theme_id.label())),
            )
    }
}

/// Opens the standalone native gallery with the GPUI platform selected for
/// the current operating system.
pub fn run_gallery() {
    gpui_platform::application().run(|cx: &mut App| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                gpui::size(px(1080.0), px(820.0)),
                cx,
            ))),
            window_min_size: Some(gpui::size(px(720.0), px(560.0))),
            focus: true,
            show: true,
            ..Default::default()
        };
        cx.activate(true);
        cx.spawn(async move |cx| {
            let _window = cx
                .open_window(options, |window, cx| {
                    window.set_window_title("Fluent UI Component Gallery");
                    cx.new(|_| ComponentGallery::default())
                })
                .await;
        })
        .detach();
    });
}
