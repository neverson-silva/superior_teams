// Generated from the official Fluent UI React Storybook index. Do not edit by hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ComponentKind {
    Accordion, // Components/Accordion
    Avatar, // Components/Avatar
    AvatarGroup, // Components/AvatarGroup
    Badge, // Components/Badge/Badge
    CounterBadge, // Components/Badge/Counter Badge
    PresenceBadge, // Components/Badge/PresenceBadge
    Breadcrumb, // Components/Breadcrumb
    Button, // Components/Button/Button
    CompoundButton, // Components/Button/CompoundButton
    MenuButton, // Components/Button/MenuButton
    SplitButton, // Components/Button/SplitButton
    ToggleButton, // Components/Button/ToggleButton
    Card, // Components/Card/Card
    CardFooter, // Components/Card/CardFooter
    CardHeader, // Components/Card/CardHeader
    CardPreview, // Components/Card/CardPreview
    Carousel, // Components/Carousel/Carousel
    CarouselNav, // Components/Carousel/CarouselNav
    Checkbox, // Components/Checkbox
    ColorPicker, // Components/ColorPicker
    Combobox, // Components/Combobox
    DataGrid, // Components/DataGrid
    Dialog, // Components/Dialog
    Divider, // Components/Divider
    Drawer, // Components/Drawer
    Dropdown, // Components/Dropdown
    Field, // Components/Field
    FluentProvider, // Components/FluentProvider
    Image, // Components/Image
    InfoLabel, // Components/InfoLabel
    Input, // Components/Input
    Label, // Components/Label
    Link, // Components/Link
    List, // Components/List
    Menu, // Components/Menu/Menu
    MenuList, // Components/Menu/MenuList
    MessageBar, // Components/MessageBar
    Nav, // Components/Nav
    Overflow, // Components/Overflow
    Persona, // Components/Persona
    Popover, // Components/Popover
    Portal, // Components/Portal/Portal
    ToMountNodeProps, // Components/Portal/toMountNodeProps
    ProgressBar, // Components/ProgressBar
    RadioGroup, // Components/RadioGroup
    Rating, // Components/Rating
    RatingDisplay, // Components/RatingDisplay
    SearchBox, // Components/SearchBox
    Select, // Components/Select
    Skeleton, // Components/Skeleton
    Slider, // Components/Slider
    SpinButton, // Components/SpinButton
    Spinner, // Components/Spinner
    SwatchPicker, // Components/SwatchPicker
    Switch, // Components/Switch
    TabList, // Components/TabList
    Table, // Components/Table
    InteractionTag, // Components/Tag/InteractionTag
    Tag, // Components/Tag/Tag
    TagGroup, // Components/Tag/TagGroup
    TagPicker, // Components/TagPicker
    TeachingPopover, // Components/TeachingPopover
    Text, // Components/Text
    Textarea, // Components/Textarea
    Toast, // Components/Toast
    Toolbar, // Components/Toolbar
    Tooltip, // Components/Tooltip
    Tree, // Components/Tree
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ComponentFamily { Action, Input, Navigation, Data, Feedback, Overlay, Layout, Provider }
impl ComponentKind {
    pub const ALL: [Self; 68] = [
    ComponentKind::Accordion,
    ComponentKind::Avatar,
    ComponentKind::AvatarGroup,
    ComponentKind::Badge,
    ComponentKind::CounterBadge,
    ComponentKind::PresenceBadge,
    ComponentKind::Breadcrumb,
    ComponentKind::Button,
    ComponentKind::CompoundButton,
    ComponentKind::MenuButton,
    ComponentKind::SplitButton,
    ComponentKind::ToggleButton,
    ComponentKind::Card,
    ComponentKind::CardFooter,
    ComponentKind::CardHeader,
    ComponentKind::CardPreview,
    ComponentKind::Carousel,
    ComponentKind::CarouselNav,
    ComponentKind::Checkbox,
    ComponentKind::ColorPicker,
    ComponentKind::Combobox,
    ComponentKind::DataGrid,
    ComponentKind::Dialog,
    ComponentKind::Divider,
    ComponentKind::Drawer,
    ComponentKind::Dropdown,
    ComponentKind::Field,
    ComponentKind::FluentProvider,
    ComponentKind::Image,
    ComponentKind::InfoLabel,
    ComponentKind::Input,
    ComponentKind::Label,
    ComponentKind::Link,
    ComponentKind::List,
    ComponentKind::Menu,
    ComponentKind::MenuList,
    ComponentKind::MessageBar,
    ComponentKind::Nav,
    ComponentKind::Overflow,
    ComponentKind::Persona,
    ComponentKind::Popover,
    ComponentKind::Portal,
    ComponentKind::ToMountNodeProps,
    ComponentKind::ProgressBar,
    ComponentKind::RadioGroup,
    ComponentKind::Rating,
    ComponentKind::RatingDisplay,
    ComponentKind::SearchBox,
    ComponentKind::Select,
    ComponentKind::Skeleton,
    ComponentKind::Slider,
    ComponentKind::SpinButton,
    ComponentKind::Spinner,
    ComponentKind::SwatchPicker,
    ComponentKind::Switch,
    ComponentKind::TabList,
    ComponentKind::Table,
    ComponentKind::InteractionTag,
    ComponentKind::Tag,
    ComponentKind::TagGroup,
    ComponentKind::TagPicker,
    ComponentKind::TeachingPopover,
    ComponentKind::Text,
    ComponentKind::Textarea,
    ComponentKind::Toast,
    ComponentKind::Toolbar,
    ComponentKind::Tooltip,
    ComponentKind::Tree,
    ];
    pub const fn storybook_title(self) -> &'static str {
        match self {
            Self::Accordion => "Components/Accordion",
            Self::Avatar => "Components/Avatar",
            Self::AvatarGroup => "Components/AvatarGroup",
            Self::Badge => "Components/Badge/Badge",
            Self::CounterBadge => "Components/Badge/Counter Badge",
            Self::PresenceBadge => "Components/Badge/PresenceBadge",
            Self::Breadcrumb => "Components/Breadcrumb",
            Self::Button => "Components/Button/Button",
            Self::CompoundButton => "Components/Button/CompoundButton",
            Self::MenuButton => "Components/Button/MenuButton",
            Self::SplitButton => "Components/Button/SplitButton",
            Self::ToggleButton => "Components/Button/ToggleButton",
            Self::Card => "Components/Card/Card",
            Self::CardFooter => "Components/Card/CardFooter",
            Self::CardHeader => "Components/Card/CardHeader",
            Self::CardPreview => "Components/Card/CardPreview",
            Self::Carousel => "Components/Carousel/Carousel",
            Self::CarouselNav => "Components/Carousel/CarouselNav",
            Self::Checkbox => "Components/Checkbox",
            Self::ColorPicker => "Components/ColorPicker",
            Self::Combobox => "Components/Combobox",
            Self::DataGrid => "Components/DataGrid",
            Self::Dialog => "Components/Dialog",
            Self::Divider => "Components/Divider",
            Self::Drawer => "Components/Drawer",
            Self::Dropdown => "Components/Dropdown",
            Self::Field => "Components/Field",
            Self::FluentProvider => "Components/FluentProvider",
            Self::Image => "Components/Image",
            Self::InfoLabel => "Components/InfoLabel",
            Self::Input => "Components/Input",
            Self::Label => "Components/Label",
            Self::Link => "Components/Link",
            Self::List => "Components/List",
            Self::Menu => "Components/Menu/Menu",
            Self::MenuList => "Components/Menu/MenuList",
            Self::MessageBar => "Components/MessageBar",
            Self::Nav => "Components/Nav",
            Self::Overflow => "Components/Overflow",
            Self::Persona => "Components/Persona",
            Self::Popover => "Components/Popover",
            Self::Portal => "Components/Portal/Portal",
            Self::ToMountNodeProps => "Components/Portal/toMountNodeProps",
            Self::ProgressBar => "Components/ProgressBar",
            Self::RadioGroup => "Components/RadioGroup",
            Self::Rating => "Components/Rating",
            Self::RatingDisplay => "Components/RatingDisplay",
            Self::SearchBox => "Components/SearchBox",
            Self::Select => "Components/Select",
            Self::Skeleton => "Components/Skeleton",
            Self::Slider => "Components/Slider",
            Self::SpinButton => "Components/SpinButton",
            Self::Spinner => "Components/Spinner",
            Self::SwatchPicker => "Components/SwatchPicker",
            Self::Switch => "Components/Switch",
            Self::TabList => "Components/TabList",
            Self::Table => "Components/Table",
            Self::InteractionTag => "Components/Tag/InteractionTag",
            Self::Tag => "Components/Tag/Tag",
            Self::TagGroup => "Components/Tag/TagGroup",
            Self::TagPicker => "Components/TagPicker",
            Self::TeachingPopover => "Components/TeachingPopover",
            Self::Text => "Components/Text",
            Self::Textarea => "Components/Textarea",
            Self::Toast => "Components/Toast",
            Self::Toolbar => "Components/Toolbar",
            Self::Tooltip => "Components/Tooltip",
            Self::Tree => "Components/Tree",
        }
    }
    pub const fn family(self) -> ComponentFamily {
        match self {
            Self::Accordion => ComponentFamily::Navigation,
            Self::Avatar => ComponentFamily::Data,
            Self::AvatarGroup => ComponentFamily::Data,
            Self::Badge => ComponentFamily::Data,
            Self::CounterBadge => ComponentFamily::Data,
            Self::PresenceBadge => ComponentFamily::Data,
            Self::Breadcrumb => ComponentFamily::Navigation,
            Self::Button => ComponentFamily::Action,
            Self::CompoundButton => ComponentFamily::Action,
            Self::MenuButton => ComponentFamily::Action,
            Self::SplitButton => ComponentFamily::Action,
            Self::ToggleButton => ComponentFamily::Action,
            Self::Card => ComponentFamily::Layout,
            Self::CardFooter => ComponentFamily::Layout,
            Self::CardHeader => ComponentFamily::Layout,
            Self::CardPreview => ComponentFamily::Layout,
            Self::Carousel => ComponentFamily::Layout,
            Self::CarouselNav => ComponentFamily::Layout,
            Self::Checkbox => ComponentFamily::Input,
            Self::ColorPicker => ComponentFamily::Input,
            Self::Combobox => ComponentFamily::Input,
            Self::DataGrid => ComponentFamily::Data,
            Self::Dialog => ComponentFamily::Overlay,
            Self::Divider => ComponentFamily::Layout,
            Self::Drawer => ComponentFamily::Overlay,
            Self::Dropdown => ComponentFamily::Input,
            Self::Field => ComponentFamily::Input,
            Self::FluentProvider => ComponentFamily::Provider,
            Self::Image => ComponentFamily::Data,
            Self::InfoLabel => ComponentFamily::Input,
            Self::Input => ComponentFamily::Input,
            Self::Label => ComponentFamily::Input,
            Self::Link => ComponentFamily::Action,
            Self::List => ComponentFamily::Data,
            Self::Menu => ComponentFamily::Navigation,
            Self::MenuList => ComponentFamily::Navigation,
            Self::MessageBar => ComponentFamily::Feedback,
            Self::Nav => ComponentFamily::Navigation,
            Self::Overflow => ComponentFamily::Navigation,
            Self::Persona => ComponentFamily::Data,
            Self::Popover => ComponentFamily::Overlay,
            Self::Portal => ComponentFamily::Overlay,
            Self::ToMountNodeProps => ComponentFamily::Overlay,
            Self::ProgressBar => ComponentFamily::Feedback,
            Self::RadioGroup => ComponentFamily::Input,
            Self::Rating => ComponentFamily::Input,
            Self::RatingDisplay => ComponentFamily::Data,
            Self::SearchBox => ComponentFamily::Input,
            Self::Select => ComponentFamily::Input,
            Self::Skeleton => ComponentFamily::Feedback,
            Self::Slider => ComponentFamily::Input,
            Self::SpinButton => ComponentFamily::Input,
            Self::Spinner => ComponentFamily::Feedback,
            Self::SwatchPicker => ComponentFamily::Input,
            Self::Switch => ComponentFamily::Input,
            Self::TabList => ComponentFamily::Navigation,
            Self::Table => ComponentFamily::Data,
            Self::InteractionTag => ComponentFamily::Data,
            Self::Tag => ComponentFamily::Data,
            Self::TagGroup => ComponentFamily::Data,
            Self::TagPicker => ComponentFamily::Input,
            Self::TeachingPopover => ComponentFamily::Overlay,
            Self::Text => ComponentFamily::Data,
            Self::Textarea => ComponentFamily::Input,
            Self::Toast => ComponentFamily::Feedback,
            Self::Toolbar => ComponentFamily::Action,
            Self::Tooltip => ComponentFamily::Overlay,
            Self::Tree => ComponentFamily::Navigation,
        }
    }
}
