mod absence;
use crate::application::notifications::NotificationPreferences;
use gpui::{
    Context, FocusHandle, KeyDownEvent, MouseButton, ObjectFit, Render, RenderImage, ScrollHandle,
    SharedString, Window, div, img, prelude::*, px, rgb,
};
use std::rc::Rc;

use crate::domain::appearance_settings::{
    AppearanceSettings, AppearanceSettingsChange, EmojiSkinTone, ThemePreference,
};
use crate::domain::general_settings::{
    ClockFormat, GeneralSettings, GeneralSettingsChange, RegionalFormat, SystemSettingsTarget,
    WindowOpenBehavior,
};
use crate::ui::{
    assets::{fluent_icon, tinted_fluent_icon},
    i18n::{Locale, tr, tr_args},
    shared::{StyledToolTip, SurfaceEdge, SurfaceElevation, elevated_divider},
    teams::TeamTextField,
    theme::{Theme, ThemeVariant},
};

#[derive(Clone, Copy)]
struct SettingsPalette {
    background: u32,
    sidebar: u32,
    header: u32,
    section: u32,
    section_border: u32,
    input: u32,
    border: u32,
    choice_surface: u32,
    choice_border: u32,
    selection_border: u32,
    hover: u32,
    nav_selected: u32,
    nav_selected_hover: u32,
    text: u32,
    secondary: u32,
    disabled: u32,
    icon: u32,
    diagram_canvas: u32,
    diagram_window: u32,
    diagram_border: u32,
    diagram_chrome: u32,
    diagram_rail: u32,
    diagram_sidebar: u32,
    diagram_line: u32,
    diagram_sent: u32,
    diagram_composer: u32,
    diagram_overlay: u32,
    accent: u32,
}

impl SettingsPalette {
    fn from_theme(theme: Theme) -> Self {
        // Settings needs a neutral canvas instead of the global dark `appBg`
        // (#131317), which is intentionally near-black for the chat surface.
        // Keep this adjustment local to Settings so the rest of the app keeps
        // its current surface hierarchy. High Contrast continues to use its
        // explicit system palette.
        if theme.is_dark && !matches!(theme.variant, ThemeVariant::HighContrast) {
            return Self {
                background: 0x1f1f1f,
                sidebar: 0x252425,
                header: 0x1f1f1f,
                section: 0x1f1f1f,
                section_border: 0x666666,
                input: 0x292929,
                border: 0x484848,
                choice_surface: 0x2d2d2d,
                choice_border: 0x666666,
                selection_border: 0x6d6f78,
                hover: 0x353535,
                nav_selected: 0x2d2d2f,
                nav_selected_hover: 0x333335,
                text: theme.color_rgb("appText"),
                secondary: 0xb5b5b8,
                disabled: 0x858585,
                icon: theme.color_rgb("muted"),
                diagram_canvas: 0x29292c,
                diagram_window: 0x303032,
                diagram_border: 0x626266,
                diagram_chrome: 0x242426,
                diagram_rail: 0x28282b,
                diagram_sidebar: 0x38383c,
                diagram_line: 0xb1b1b5,
                diagram_sent: 0x7770c8,
                diagram_composer: 0x303034,
                diagram_overlay: 0x4a4a4e,
                accent: theme.color_rgb("brand"),
            };
        }

        Self {
            background: theme.color_rgb("appBg"),
            sidebar: theme.color_rgb("chatListBackground"),
            header: theme.color_rgb("surface1"),
            section: theme.color_rgb("surface0"),
            section_border: theme.color_rgb("line"),
            input: theme.color_rgb("composerBg"),
            border: theme.color_rgb("line"),
            choice_surface: theme.color_rgb("surface2"),
            choice_border: theme.color_rgb("line"),
            selection_border: theme.color_rgb("brandBright"),
            hover: theme.color_rgb("surface3"),
            nav_selected: blend_rgb(
                theme.color_rgb("brand"),
                theme.color_rgb("chatListBackground"),
                0.08,
            ),
            nav_selected_hover: blend_rgb(
                theme.color_rgb("brand"),
                theme.color_rgb("chatListBackground"),
                0.13,
            ),
            text: theme.color_rgb("appText"),
            secondary: theme.color_rgb("muted"),
            disabled: theme.color_rgb("muted2"),
            icon: theme.color_rgb("muted"),
            diagram_canvas: theme.color_rgb("surface1"),
            diagram_window: theme.color_rgb("surface0"),
            diagram_border: theme.color_rgb("line"),
            diagram_chrome: theme.color_rgb("surface3"),
            diagram_rail: theme.color_rgb("surface1"),
            diagram_sidebar: theme.color_rgb("surface2"),
            diagram_line: theme.color_rgb("muted"),
            diagram_sent: theme.color_rgb("brand"),
            diagram_composer: theme.color_rgb("surface2"),
            diagram_overlay: theme.color_rgb("surface1"),
            accent: theme.color_rgb("brand"),
        }
    }

    fn disabled_foreground(self) -> u32 {
        blend_rgb(self.text, self.section, 0.55)
    }

    fn disabled_secondary(self) -> u32 {
        blend_rgb(self.secondary, self.section, 0.65)
    }

    fn disabled_icon(self) -> u32 {
        blend_rgb(self.icon, self.section, 0.5)
    }

    fn disabled_stroke(self) -> u32 {
        blend_rgb(self.section_border, self.section, 0.42)
    }

    fn disabled_surface(self) -> u32 {
        blend_rgb(self.section, self.background, 0.96)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SettingsSectionState {
    Enabled,
    Disabled,
}

impl SettingsSectionState {
    fn foreground(self, palette: SettingsPalette) -> u32 {
        match self {
            Self::Enabled => palette.text,
            Self::Disabled => palette.disabled_foreground(),
        }
    }

    fn secondary(self, palette: SettingsPalette) -> u32 {
        match self {
            Self::Enabled => palette.secondary,
            Self::Disabled => palette.disabled_secondary(),
        }
    }

    fn icon(self, palette: SettingsPalette) -> u32 {
        match self {
            Self::Enabled => palette.icon,
            Self::Disabled => palette.disabled_icon(),
        }
    }

    fn stroke(self, palette: SettingsPalette) -> u32 {
        match self {
            Self::Enabled => palette.section_border,
            Self::Disabled => palette.disabled_stroke(),
        }
    }

    fn surface(self, palette: SettingsPalette) -> u32 {
        match self {
            Self::Enabled => palette.section,
            Self::Disabled => palette.disabled_surface(),
        }
    }

    fn is_disabled(self) -> bool {
        matches!(self, Self::Disabled)
    }
}

fn blend_rgb(foreground: u32, background: u32, foreground_weight: f32) -> u32 {
    let blend_channel = |shift| {
        let foreground = ((foreground >> shift) & 0xffu32) as f32;
        let background = ((background >> shift) & 0xffu32) as f32;
        (foreground * foreground_weight + background * (1. - foreground_weight))
            .round()
            .clamp(0., 255.) as u32
    };

    (blend_channel(16) << 16) | (blend_channel(8) << 8) | blend_channel(0)
}

#[derive(Clone, Copy)]
enum StartupPreference {
    Login,
    Background,
}

struct SettingsSelect;

impl SettingsSelect {
    fn trigger(
        theme: Theme,
        palette: SettingsPalette,
        id: &'static str,
        label: SharedString,
        value: SharedString,
        expanded: bool,
        focus: &FocusHandle,
        width: f32,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .w(px(width))
            .min_w(px(196.))
            .max_w(px(284.))
            .h(px(32.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .rounded(px(5.))
            .border_1()
            .border_color(rgb(palette.border))
            .bg(rgb(palette.input))
            .px(px(12.))
            .text_size(px(13.))
            .font_weight(gpui::FontWeight::NORMAL)
            .text_color(rgb(palette.text))
            .cursor_pointer()
            .role(gpui::Role::ComboBox)
            .aria_expanded(expanded)
            .aria_label(label)
            .track_focus(focus)
            .focusable()
            .focus_visible(|style| style.border_2().border_color(rgb(palette.accent)))
            .hover(|style| style.bg(rgb(palette.hover)))
            .child(value)
            .child(tinted_fluent_icon(
                "ChevronDownRegular",
                if theme.variant == ThemeVariant::HighContrast {
                    theme.color_rgb("appText")
                } else {
                    palette.secondary
                },
                15.,
            ))
    }

    fn menu(
        palette: SettingsPalette,
        id: &'static str,
        label: SharedString,
        width: f32,
        options: impl IntoElement,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .w(px(width))
            .max_w(px(320.))
            .p(px(5.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .rounded(px(7.))
            .border_1()
            .border_color(rgb(palette.border))
            .bg(rgb(palette.section))
            .shadow(crate::ui::shared::floating_surface_shadow())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .role(gpui::Role::ListBox)
            .aria_label(label)
            .child(options)
    }

    fn option(
        palette: SettingsPalette,
        id: impl Into<gpui::SharedString>,
        label: SharedString,
        selected: bool,
        active: bool,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id.into())
            .w_full()
            .min_h(px(34.))
            .px(px(12.))
            .py(px(7.))
            .rounded(px(5.))
            .bg(rgb(if active {
                palette.nav_selected_hover
            } else if selected {
                palette.hover
            } else {
                palette.section
            }))
            .hover(|style| style.bg(rgb(palette.hover)))
            .focus_visible(|style| style.border_1().border_color(rgb(palette.accent)))
            .text_size(px(13.))
            .font_weight(gpui::FontWeight::NORMAL)
            .text_color(rgb(palette.text))
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .role(gpui::Role::ListBoxOption)
            .aria_label(label.clone())
            .aria_selected(selected)
            .focusable()
            .child(label)
            .when(selected, |option| {
                option.child(tinted_fluent_icon("CheckmarkRegular", palette.accent, 14.))
            })
    }
}

struct SettingsSwitch;

impl SettingsSwitch {
    fn track(theme: Theme, palette: SettingsPalette, checked: bool, enabled: bool) -> gpui::Div {
        let track = if checked {
            palette.accent
        } else {
            palette.input
        };
        let thumb = if checked {
            theme.color_rgb("textOnAccent")
        } else {
            palette.text
        };
        div()
            .flex_none()
            .w(px(40.))
            .h(px(20.))
            .p(px(2.))
            .rounded_full()
            .flex()
            .items_center()
            .justify_start()
            .when(checked, |switch| switch.justify_end())
            .bg(rgb(if enabled {
                track
            } else {
                blend_rgb(track, palette.section, 0.45)
            }))
            .border_1()
            .border_color(rgb(if checked && enabled {
                palette.accent
            } else {
                palette.border
            }))
            .child(div().size(px(14.)).rounded_full().bg(rgb(if enabled {
                thumb
            } else {
                blend_rgb(thumb, palette.section, 0.6)
            })))
    }
}

struct SkinToneSelector;

impl SkinToneSelector {
    fn group(label: SharedString) -> gpui::Stateful<gpui::Div> {
        div()
            .id("settings-skin-tone-selector")
            .flex()
            .items_center()
            .gap(px(6.))
            .role(gpui::Role::RadioGroup)
            .aria_label(label)
    }

    fn option(
        theme: Theme,
        palette: SettingsPalette,
        id: impl Into<SharedString>,
        glyph: &'static str,
        label: SharedString,
        selected: bool,
        tab_stop: bool,
        focus: &FocusHandle,
    ) -> gpui::Stateful<gpui::Div> {
        let tooltip_label = label.clone();
        div()
            .id(id.into())
            .w(px(36.))
            .h(px(44.))
            .flex()
            .items_center()
            .justify_center()
            .flex_col()
            .gap(px(1.))
            .rounded(px(9.))
            .hover(|style| style.bg(rgb(palette.hover)))
            .focus_visible(|style| {
                style
                    .border_1()
                    .border_color(rgb(palette.accent))
                    .rounded(px(9.))
            })
            .cursor_pointer()
            .focusable()
            .tab_stop(tab_stop)
            .track_focus(focus)
            .role(gpui::Role::RadioButton)
            .aria_label(label)
            .aria_selected(selected)
            .tooltip(move |_, cx| {
                cx.new(|_| StyledToolTip::new(theme, tooltip_label.clone()))
                    .into()
            })
            .child(
                div()
                    .h(px(29.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(25.))
                    .child(glyph),
            )
            .child(
                div()
                    .w(px(16.))
                    .h(px(2.))
                    .rounded_full()
                    .bg(rgb(if selected {
                        palette.accent
                    } else {
                        palette.section
                    })),
            )
    }
}

struct SettingsNavigationItem;

impl SettingsNavigationItem {
    fn render(
        theme: Theme,
        palette: SettingsPalette,
        id: &'static str,
        label: SharedString,
        icon: &'static str,
        selected: bool,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .w_full()
            .h(px(38.))
            .flex_none()
            .relative()
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(px(7.))
            .bg(rgb(if selected {
                palette.nav_selected
            } else {
                palette.sidebar
            }))
            .px(px(12.))
            .text_size(px(13.5))
            .font_weight(gpui::FontWeight::NORMAL)
            .text_color(rgb(palette.text))
            .cursor_pointer()
            .hover(|style| {
                style.bg(rgb(if selected {
                    palette.nav_selected_hover
                } else {
                    palette.hover
                }))
            })
            .focusable()
            .tab_index(0)
            .focus_visible(|style| style.border_1().border_color(rgb(palette.accent)))
            .role(gpui::Role::ListBoxOption)
            .aria_label(label.clone())
            .aria_selected(selected)
            .child(tinted_fluent_icon(
                icon,
                if selected {
                    palette.accent
                } else {
                    palette.icon
                },
                20.,
            ))
            .child(label)
            .when(selected, |item| {
                item.child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(8.))
                        .bottom(px(8.))
                        .w(px(2.))
                        .rounded_full()
                        .bg(rgb(if theme.variant == ThemeVariant::HighContrast {
                            theme.color_rgb("appText")
                        } else {
                            palette.accent
                        })),
                )
            })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingsIntent {
    LoadAbsence,
    SaveAbsence(crate::domain::absence::AutomaticReplies),
    LocaleSelected(String),
    ChatPreviewsSelected(bool),
    NotificationsChanged(NotificationPreferences),
    TestNotificationRequested,
    OpenNotificationSettingsRequested,
    GeneralSettingsChanged(GeneralSettingsChange),
    AppearanceSettingsChanged(AppearanceSettingsChange),
    OpenSystemSettings(SystemSettingsTarget),
    DevicesSelected,
    DeviceSettingsChanged(crate::domain::device_settings::DeviceSettings),
    DeviceCameraPreview(bool),
    DeviceTestCallRequested,
    DeviceLocalAudioTestRequested,
    #[cfg(target_os = "linux")]
    NativeTitlebarSelected(bool),
}

pub struct SettingsPageView {
    pub theme: Theme,
    pub locale: Locale,
    pub locale_code: String,
    appearance_settings: AppearanceSettings,
    device_settings: crate::domain::device_settings::DeviceSettings,
    microphone_devices: Vec<DeviceOption>,
    speaker_devices: Vec<DeviceOption>,
    camera_devices: Vec<DeviceOption>,
    open_device_menu: Option<DeviceSelector>,
    camera_preview_running: bool,
    camera_preview_image: Option<std::sync::Arc<RenderImage>>,
    device_test_call_busy: bool,
    device_test_call_feedback: String,
    device_local_test_busy: bool,
    selected_section: SettingsSection,
    absence: absence::AbsenceEditor,
    pub show_chat_previews: bool,
    pub(crate) notifications: NotificationPreferences,
    general_settings: GeneralSettings,
    system_locale: String,
    system_time_zone: String,
    notification_test_feedback: String,
    notification_settings_needed: bool,
    #[cfg(target_os = "linux")]
    use_native_titlebar: bool,
    pub feedback: String,
    pub last_intent: Option<SettingsIntent>,
    intent_handler: Option<Rc<dyn Fn(SettingsIntent)>>,
    locale_menu_open: bool,
    theme_menu_open: bool,
    locale_menu_anchor: Option<gpui::Bounds<gpui::Pixels>>,
    theme_menu_anchor: Option<gpui::Bounds<gpui::Pixels>>,
    locale_menu_index: usize,
    theme_menu_index: usize,
    skin_tone_focus_index: usize,
    locale_focus: Option<FocusHandle>,
    theme_focus: Option<FocusHandle>,
    skin_tone_option_focuses: [Option<FocusHandle>; 6],
    meeting_dark_focus: Option<FocusHandle>,
    rail_labels_focus: Option<FocusHandle>,
    rail_auto_collapse_focus: Option<FocusHandle>,
    preview_focus: Option<FocusHandle>,
    settings_search_field: Option<gpui::Entity<TeamTextField>>,
    settings_search_query: String,
    appearance_scroll: ScrollHandle,
    highlighted_setting: Option<AppearanceSearchTarget>,
    pending_search_focus: Option<AppearanceSearchTarget>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum SettingsSection {
    #[default]
    General,
    Appearance,
    Devices,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DeviceSelector {
    Microphone,
    Speaker,
    Camera,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DeviceOption {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) is_default: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AppearanceSearchTarget {
    Theme,
    SkinTone,
    MeetingDark,
    RailLabels,
    RailAutoCollapse,
}

const THEME_OPTIONS: [ThemePreference; 5] = [
    ThemePreference::System,
    ThemePreference::Light,
    ThemePreference::Dark,
    ThemePreference::Classic,
    ThemePreference::HighContrast,
];

impl AppearanceSearchTarget {
    fn scroll_index(self) -> usize {
        match self {
            Self::Theme => 0,
            Self::SkinTone => 1,
            Self::MeetingDark | Self::RailLabels | Self::RailAutoCollapse => 2,
        }
    }
}

impl SettingsPageView {
    fn ensure_settings_search(&mut self, cx: &mut Context<Self>) -> gpui::Entity<TeamTextField> {
        if let Some(field) = &self.settings_search_field {
            return field.clone();
        }
        let theme = self.theme;
        let locale = self.locale;
        let palette = SettingsPalette::from_theme(theme);
        let weak_self = cx.entity().downgrade();
        let field = cx.new(|field_cx| {
            TeamTextField::new(
                field_cx,
                theme,
                locale,
                "settings.search",
                "Localizar em Configurações",
                "",
                Some(120),
                34.,
                rgb(palette.input),
                palette.border,
                true,
                move |query, app| {
                    let _ = weak_self.update(app, |this, cx| {
                        this.settings_search_query = query;
                        cx.notify();
                    });
                },
            )
            .with_id("settings-search-field")
            .with_prefix_icon("SearchRegular", "muted", 15.)
            .with_font_size(12.5)
            .with_corner_radius(6.)
            .with_focus_border(palette.accent)
            .with_tab_stop(true)
        });
        self.settings_search_field = Some(field.clone());
        field
    }

    pub fn sync_theme_locale(&mut self, theme: Theme, locale: Locale, cx: &mut Context<Self>) {
        self.theme = theme;
        self.locale = locale;
        if let Some(field) = &self.settings_search_field {
            field.update(cx, |field, cx| {
                field.theme = theme;
                field.locale = locale;
                field.background = rgb(SettingsPalette::from_theme(theme).input);
                field.border = SettingsPalette::from_theme(theme).border;
                field.set_focus_border(Some(SettingsPalette::from_theme(theme).accent), cx);
                cx.notify();
            });
        }
        cx.notify();
    }

    fn appearance_search_results(&self) -> Vec<(AppearanceSearchTarget, SharedString)> {
        let query = normalize_settings_search(&self.settings_search_query);
        if query.is_empty() {
            return Vec::new();
        }
        let terms = query.split_whitespace().collect::<Vec<_>>();
        [
            (
                AppearanceSearchTarget::Theme,
                "settings.appearance.themeTitle",
                "Tema",
                "theme tema aparencia appearance escuro dark claro light sistema system clássico classic contraste contrast",
            ),
            (
                AppearanceSearchTarget::SkinTone,
                "settings.skinTone.title",
                "Preferência de tom de pele",
                "emoji emojis reacao reação reaction skin tone tom pele claro médio escuro",
            ),
            (
                AppearanceSearchTarget::MeetingDark,
                "settings.meeting.alwaysDark",
                "Sempre usar o tema escuro para chamadas e reuniões",
                "chamada chamadas call calls meeting reuniao reunião dark escuro tema",
            ),
            (
                AppearanceSearchTarget::RailLabels,
                "settings.appRail.showLabels",
                "Mostrar nomes de aplicativos",
                "aplicativos aplicativos app apps barra app rail nomes labels nomes",
            ),
            (
                AppearanceSearchTarget::RailAutoCollapse,
                "settings.appRail.autoCollapse",
                "Recolher automaticamente a barra de aplicativos",
                "recolher colapsar expandir recolher automaticamente auto collapse expand app rail barra lateral",
            ),
        ]
        .into_iter()
        .filter_map(|(target, key, fallback, keywords)| {
            let label = self.text(key, fallback);
            let haystack = normalize_settings_search(&format!("{label} {keywords}"));
            terms
                .iter()
                .all(|term| haystack.contains(term))
                .then_some((target, label))
        })
        .collect()
    }

    fn select_search_result(&mut self, target: AppearanceSearchTarget, cx: &mut Context<Self>) {
        self.selected_section = SettingsSection::Appearance;
        self.highlighted_setting = Some(target);
        self.pending_search_focus = Some(target);
        self.appearance_scroll
            .scroll_to_item(target.scroll_index() + usize::from(!self.feedback.is_empty()));
        self.settings_search_query.clear();
        if let Some(field) = &self.settings_search_field {
            field.update(cx, |field, cx| field.set_text(String::new(), cx));
        }
        self.locale_menu_open = false;
        self.theme_menu_open = false;
        cx.notify();
    }

    fn text(&self, key: &str, fallback: &str) -> SharedString {
        tr(self.locale, key, fallback)
    }

    pub fn new(
        theme: Theme,
        locale: Locale,
        general_settings: GeneralSettings,
        appearance_settings: AppearanceSettings,
    ) -> Self {
        let skin_tone_focus_index = appearance_settings.emoji_skin_tone.catalog_index() as usize;
        Self {
            theme,
            locale,
            locale_code: match locale {
                Locale::System => "system",
                Locale::PtBr => "pt-BR",
                Locale::Es => "es",
                Locale::EnUs => "en-US",
                Locale::Fr => "fr",
            }
            .to_owned(),
            appearance_settings: appearance_settings.migrate(),
            device_settings: crate::domain::device_settings::DeviceSettings::default(),
            microphone_devices: Vec::new(),
            speaker_devices: Vec::new(),
            camera_devices: Vec::new(),
            open_device_menu: None,
            camera_preview_running: false,
            camera_preview_image: None,
            device_test_call_busy: false,
            device_test_call_feedback: String::new(),
            device_local_test_busy: false,
            selected_section: SettingsSection::General,
            absence: absence::AbsenceEditor::default(),
            show_chat_previews: true,
            notifications: NotificationPreferences::default(),
            general_settings,
            system_locale: sys_locale::get_locale()
                .unwrap_or_else(|| tr(locale, "settings.unavailable", "Unavailable").to_string()),
            system_time_zone: iana_time_zone::get_timezone()
                .unwrap_or_else(|_| tr(locale, "settings.unavailable", "Unavailable").to_string()),
            notification_test_feedback: String::new(),
            notification_settings_needed: false,
            #[cfg(target_os = "linux")]
            use_native_titlebar: false,
            feedback: String::new(),
            last_intent: None,
            intent_handler: None,
            locale_menu_open: false,
            theme_menu_open: false,
            locale_menu_anchor: None,
            theme_menu_anchor: None,
            locale_menu_index: 0,
            theme_menu_index: 0,
            skin_tone_focus_index,
            locale_focus: None,
            theme_focus: None,
            skin_tone_option_focuses: std::array::from_fn(|_| None),
            meeting_dark_focus: None,
            rail_labels_focus: None,
            rail_auto_collapse_focus: None,
            preview_focus: None,
            settings_search_field: None,
            settings_search_query: String::new(),
            appearance_scroll: ScrollHandle::new(),
            highlighted_setting: None,
            pending_search_focus: None,
        }
    }

    pub fn with_device_settings(
        mut self,
        settings: crate::domain::device_settings::DeviceSettings,
    ) -> Self {
        self.device_settings = settings;
        self
    }

    pub fn set_device_settings(
        &mut self,
        settings: crate::domain::device_settings::DeviceSettings,
        cx: &mut Context<Self>,
    ) {
        self.device_settings = settings;
        cx.notify();
    }

    pub fn set_device_inventory(
        &mut self,
        cameras: Vec<DeviceOption>,
        microphones: Vec<DeviceOption>,
        speakers: Vec<DeviceOption>,
        cx: &mut Context<Self>,
    ) {
        self.camera_devices = cameras;
        self.microphone_devices = microphones;
        self.speaker_devices = speakers;
        cx.notify();
    }

    pub fn set_device_camera_preview(
        &mut self,
        running: bool,
        image: Option<std::sync::Arc<RenderImage>>,
        cx: &mut Context<Self>,
    ) {
        self.camera_preview_running = running;
        self.camera_preview_image = image;
        cx.notify();
    }

    pub fn set_device_test_call_feedback(
        &mut self,
        busy: bool,
        feedback: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        self.device_test_call_busy = busy;
        self.device_test_call_feedback = feedback.into();
        cx.notify();
    }

    pub fn set_device_local_test_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.device_local_test_busy = busy;
        cx.notify();
    }

    pub fn selected_device_route_names(&self) -> (String, String) {
        let microphone = self
            .device_settings
            .microphone_id
            .as_deref()
            .and_then(|id| {
                self.microphone_devices
                    .iter()
                    .find(|device| device.id == id)
            })
            .map(|device| device.name.clone())
            .or_else(|| {
                self.microphone_devices
                    .iter()
                    .find(|device| device.is_default)
                    .map(|device| {
                        format!(
                            "{} ({})",
                            device.name,
                            self.text("settings.devices.defaultTag", "padrão")
                        )
                    })
            })
            .unwrap_or_else(|| {
                self.text("settings.devices.systemDefault", "Padrão do sistema")
                    .to_string()
            });
        let speaker = self
            .device_settings
            .speaker_id
            .as_deref()
            .and_then(|id| self.speaker_devices.iter().find(|device| device.id == id))
            .map(|device| device.name.clone())
            .or_else(|| {
                self.speaker_devices
                    .iter()
                    .find(|device| device.is_default)
                    .map(|device| {
                        format!(
                            "{} ({})",
                            device.name,
                            self.text("settings.devices.defaultTag", "padrão")
                        )
                    })
            })
            .unwrap_or_else(|| {
                self.text("settings.devices.systemDefault", "Padrão do sistema")
                    .to_string()
            });
        (microphone, speaker)
    }

    #[cfg(target_os = "linux")]
    pub fn with_native_titlebar(mut self, enabled: bool) -> Self {
        self.use_native_titlebar = enabled;
        self
    }

    pub fn with_intent_handler(mut self, handler: impl Fn(SettingsIntent) + 'static) -> Self {
        self.intent_handler = Some(Rc::new(handler));
        self
    }

    pub fn set_intent_handler(&mut self, handler: impl Fn(SettingsIntent) + 'static) {
        self.intent_handler = Some(Rc::new(handler));
    }

    pub fn set_preferences(
        &mut self,
        locale_code: String,
        theme_choice: String,
        previews: bool,
        cx: &mut Context<Self>,
    ) {
        self.locale = locale_for_code(&locale_code);
        self.locale_code = if locale_code == "Sistema" {
            "system".to_owned()
        } else {
            locale_code
        };
        self.appearance_settings.theme = ThemePreference::from_legacy_code(Some(&theme_choice));
        self.show_chat_previews = previews;
        cx.notify();
    }

    /// Synchronize the persisted chat-preview preference from the shell.
    /// This setter intentionally does not emit an intent, so shell updates do
    /// not echo back as another user change.
    pub fn set_chat_previews_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.show_chat_previews = enabled;
        cx.notify();
    }

    pub fn set_general_settings(&mut self, settings: GeneralSettings, cx: &mut Context<Self>) {
        self.general_settings = settings.migrate();
        cx.notify();
    }

    pub fn set_appearance_settings(
        &mut self,
        settings: AppearanceSettings,
        cx: &mut Context<Self>,
    ) {
        self.appearance_settings = settings.migrate();
        self.skin_tone_focus_index =
            self.appearance_settings.emoji_skin_tone.catalog_index() as usize;
        cx.notify();
    }

    pub fn chat_previews_enabled(&self) -> bool {
        self.show_chat_previews
    }

    pub fn set_feedback(&mut self, feedback: String, cx: &mut Context<Self>) {
        self.feedback = feedback;
        cx.notify();
    }

    pub fn set_notification_test_feedback(
        &mut self,
        feedback: String,
        settings_needed: bool,
        cx: &mut Context<Self>,
    ) {
        self.notification_test_feedback = feedback;
        self.notification_settings_needed = settings_needed;
        cx.notify();
    }

    pub fn take_intent(&mut self) -> Option<SettingsIntent> {
        self.last_intent.take()
    }

    fn emit_intent(&mut self, intent: SettingsIntent) {
        self.last_intent = Some(intent.clone());
        if let Some(handler) = &self.intent_handler {
            handler(intent);
        }
    }

    fn toggle_locale_menu(
        &mut self,
        event: &gpui::ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.is_keyboard() && self.locale_menu_open {
            let value = ["system", "pt-BR", "es", "en-US", "fr"][self.locale_menu_index];
            self.choose_locale(value, event, window, cx);
            return;
        }
        self.locale_menu_open = !self.locale_menu_open;
        self.theme_menu_open = false;
        self.locale_menu_index = self.locale_index();
        if let Some(focus) = &self.locale_focus {
            window.focus(focus, cx);
        }
        cx.notify();
    }

    fn toggle_theme_menu(
        &mut self,
        event: &gpui::ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.is_keyboard() && self.theme_menu_open {
            let value = THEME_OPTIONS[self.theme_menu_index];
            self.choose_theme(value, event, window, cx);
            return;
        }
        self.theme_menu_open = !self.theme_menu_open;
        self.locale_menu_open = false;
        self.theme_menu_index = self.theme_index();
        if let Some(focus) = &self.theme_focus {
            window.focus(focus, cx);
        }
        cx.notify();
    }

    fn close_menus_outside(
        &mut self,
        _: &gpui::MouseDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.locale_menu_open || self.theme_menu_open || self.open_device_menu.is_some() {
            self.locale_menu_open = false;
            self.theme_menu_open = false;
            self.open_device_menu = None;
            cx.notify();
        }
    }

    fn locale_index(&self) -> usize {
        ["system", "pt-BR", "es", "en-US", "fr"]
            .iter()
            .position(|value| *value == self.locale_code)
            .unwrap_or(0)
    }

    fn theme_index(&self) -> usize {
        THEME_OPTIONS
            .iter()
            .position(|value| *value == self.appearance_settings.theme)
            .unwrap_or(0)
    }

    fn on_locale_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        match key {
            "escape" => {
                self.locale_menu_open = false;
            }
            "enter" | "return" | "space" if self.locale_menu_open => {
                let value = ["system", "pt-BR", "es", "en-US", "fr"][self.locale_menu_index];
                self.locale = locale_for_code(value);
                self.locale_code = value.to_owned();
                self.locale_menu_open = false;
                self.locale_menu_index = self.locale_index();
                self.emit_intent(SettingsIntent::LocaleSelected(value.to_owned()));
            }
            "arrowdown" | "down" | "arrowup" | "up" => {
                if !self.locale_menu_open {
                    self.locale_menu_index = self.locale_index();
                }
                self.locale_menu_open = true;
                self.theme_menu_open = false;
                self.locale_menu_index = if matches!(key, "arrowdown" | "down") {
                    (self.locale_menu_index + 1) % 5
                } else {
                    (self.locale_menu_index + 4) % 5
                };
            }
            _ => return,
        }
        if let Some(focus) = &self.locale_focus {
            window.focus(focus, cx);
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn on_theme_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        match key {
            "escape" => {
                self.theme_menu_open = false;
            }
            "enter" | "return" | "space" if self.theme_menu_open => {
                let theme = THEME_OPTIONS[self.theme_menu_index];
                self.appearance_settings.theme = theme;
                self.theme_menu_open = false;
                self.emit_intent(SettingsIntent::AppearanceSettingsChanged(
                    AppearanceSettingsChange::Theme(theme),
                ));
            }
            "enter" | "return" | "space" => {
                self.theme_menu_open = true;
                self.theme_menu_index = self.theme_index();
                self.locale_menu_open = false;
            }
            "arrowdown" | "down" | "arrowup" | "up" => {
                if !self.theme_menu_open {
                    self.theme_menu_index = self.theme_index();
                }
                self.theme_menu_open = true;
                self.locale_menu_open = false;
                self.theme_menu_index = if matches!(key, "arrowdown" | "down") {
                    (self.theme_menu_index + 1) % 5
                } else {
                    (self.theme_menu_index + 4) % 5
                };
            }
            _ => return,
        }
        if let Some(focus) = &self.theme_focus {
            window.focus(focus, cx);
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn choose_locale(
        &mut self,
        value: &'static str,
        _: &gpui::ClickEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.locale = locale_for_code(value);
        self.locale_code = value.to_owned();
        self.locale_menu_index = self.locale_index();
        self.locale_menu_open = false;
        self.emit_intent(SettingsIntent::LocaleSelected(value.to_owned()));
        cx.notify();
    }

    fn choose_theme(
        &mut self,
        value: ThemePreference,
        _: &gpui::ClickEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.appearance_settings.theme = value;
        self.theme_menu_index = self.theme_index();
        self.theme_menu_open = false;
        self.emit_intent(SettingsIntent::AppearanceSettingsChanged(
            AppearanceSettingsChange::Theme(value),
        ));
        cx.notify();
    }

    fn notification_settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let palette = SettingsPalette::from_theme(self.theme);
        let locale = self.locale;
        let preferences = self.notifications;
        let mut card = div()
            .w_full()
            .p(px(16.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(SettingsPalette::from_theme(theme).border))
            .bg(rgb(SettingsPalette::from_theme(theme).section))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.text))
                    .child(tr(locale, "notification.settings", "Notificações")),
            );
        for (id, key, fallback, enabled) in [
            (
                "mentions",
                "notification.mentionsOnly",
                "Somente menções a mim",
                preferences.mentions_only,
            ),
            (
                "preview",
                "notification.preview",
                "Mostrar prévia da mensagem",
                preferences.preview,
            ),
            (
                "sound",
                "notification.sound",
                "Reproduzir som de mensagens",
                preferences.sound,
            ),
            (
                "calls",
                "notification.muteCalls",
                "Silenciar mensagens durante chamadas e reuniões",
                preferences.mute_during_calls,
            ),
        ] {
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .min_h(px(32.))
                    .text_size(px(13.))
                    .text_color(rgb(theme.text))
                    .child(tr(locale, key, fallback))
                    .child(
                        div()
                            .id(format!("notification-setting-{id}"))
                            .w(px(38.))
                            .h(px(22.))
                            .p(px(3.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .flex_none()
                            .justify_between()
                            .cursor_pointer()
                            .focusable()
                            .bg(rgb(if enabled {
                                palette.accent
                            } else {
                                palette.input
                            }))
                            .border_1()
                            .border_color(rgb(if enabled {
                                palette.accent
                            } else {
                                palette.border
                            }))
                            .when(enabled, |toggle| toggle.justify_end())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                match id {
                                    "mentions" => {
                                        this.notifications.mentions_only =
                                            !this.notifications.mentions_only
                                    }
                                    "preview" => {
                                        this.notifications.preview = !this.notifications.preview
                                    }
                                    "sound" => this.notifications.sound = !this.notifications.sound,
                                    "calls" => {
                                        this.notifications.mute_during_calls =
                                            !this.notifications.mute_during_calls
                                    }
                                    _ => return,
                                }
                                this.emit_intent(SettingsIntent::NotificationsChanged(
                                    this.notifications,
                                ));
                                cx.notify();
                            }))
                            .child(div().size(px(14.)).rounded_full().bg(rgb(if enabled {
                                theme.color_rgb("textOnAccent")
                            } else {
                                palette.disabled
                            }))),
                    ),
            );
        }
        let notification_feedback = self.notification_test_feedback.clone();
        let notification_settings_needed = self.notification_settings_needed;
        card = card
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.))
                            .text_color(rgb(theme.muted))
                            .child(tr(
                                locale,
                                "notification.testHint",
                                "Confira como as notificações aparecem no seu sistema.",
                            )),
                    )
                    .child(
                        div()
                            .id("notification-test-button")
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(7.))
                            .h(px(34.))
                            .px(px(12.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(rgb(palette.border))
                            .bg(rgb(palette.input))
                            .hover(|style| style.bg(rgb(palette.hover)))
                            .text_size(px(12.))
                            .text_color(rgb(theme.text))
                            .cursor_pointer()
                            .focusable()
                            .child(crate::ui::assets::fluent_icon(
                                "Alert24Regular",
                                "regular",
                                16.,
                            ))
                            .child(tr(
                                locale,
                                "notification.testButton",
                                "Enviar notificação de teste",
                            ))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.notification_test_feedback = tr(
                                    this.locale,
                                    "notification.testSending",
                                    "Enviando notificação de teste…",
                                )
                                .to_string();
                                this.notification_settings_needed = false;
                                this.emit_intent(SettingsIntent::TestNotificationRequested);
                                cx.notify();
                            })),
                    ),
            )
            .when(!notification_feedback.is_empty(), |card| {
                card.child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(theme.muted))
                        .child(notification_feedback),
                )
            })
            .when(notification_settings_needed, |card| {
                card.child(
                    div().flex().justify_end().child(
                        div()
                            .id("open-notification-settings")
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(7.))
                            .h(px(32.))
                            .px(px(10.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(rgb(palette.border))
                            .bg(rgb(palette.input))
                            .hover(|style| style.bg(rgb(palette.hover)))
                            .text_size(px(12.))
                            .text_color(rgb(theme.text))
                            .cursor_pointer()
                            .focusable()
                            .child(fluent_icon("Settings24Regular", "regular", 16.))
                            .child(tr(
                                locale,
                                "notification.openSettings",
                                "Abrir Ajustes de Notificações",
                            ))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.emit_intent(SettingsIntent::OpenNotificationSettingsRequested);
                                cx.notify();
                            })),
                    ),
                )
            });
        card
    }

    fn toggle_previews(&mut self, _: &gpui::ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.show_chat_previews = !self.show_chat_previews;
        self.emit_intent(SettingsIntent::ChatPreviewsSelected(
            self.show_chat_previews,
        ));
        cx.notify();
    }

    #[cfg(target_os = "linux")]
    fn native_titlebar_setting(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = SettingsPalette::from_theme(self.theme);
        let enabled = self.use_native_titlebar;
        let label = tr(
            self.locale,
            "settings.useNativeTitlebar",
            "Usar barra de título nativa",
        );
        div()
            .id("native-titlebar-switch")
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .rounded(px(10.))
            .border_1()
            .border_color(rgb(palette.border))
            .bg(rgb(palette.section))
            .p(px(16.))
            .cursor_pointer()
            .focusable()
            .on_click(cx.listener(|this, _, _, cx| {
                this.use_native_titlebar = !this.use_native_titlebar;
                this.emit_intent(SettingsIntent::NativeTitlebarSelected(
                    this.use_native_titlebar,
                ));
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(label),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(rgb(theme.muted))
                            .child(tr(
                                self.locale,
                                "settings.useNativeTitlebarHelp",
                                "Usa a barra do sistema quando o ambiente gráfico oferece suporte.",
                            )),
                    ),
            )
            .child(SettingsSwitch::track(theme, palette, enabled, true))
    }

    #[cfg(not(target_os = "linux"))]
    fn native_titlebar_setting(&self, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }

    fn locale_label(&self) -> gpui::SharedString {
        match self.locale_code.as_str() {
            "pt-BR" => tr(self.locale, "settings.ptBR", "Português (Brasil)"),
            "es" => tr(self.locale, "settings.spanish", "Español"),
            "en-US" => tr(self.locale, "settings.english", "English (United States)"),
            "fr" => tr(self.locale, "settings.french", "Français"),
            _ => tr(
                self.locale,
                "settings.systemLanguage",
                "Automático (sistema)",
            ),
        }
    }

    fn theme_label(&self) -> gpui::SharedString {
        match self.appearance_settings.theme {
            ThemePreference::Dark => tr(self.locale, "settings.themeDark", "Escuro"),
            ThemePreference::Light => tr(self.locale, "settings.themeLight", "Claro"),
            ThemePreference::Classic => tr(self.locale, "settings.themeClassic", "Clássico"),
            ThemePreference::HighContrast => {
                tr(self.locale, "settings.themeHighContrast", "Alto contraste")
            }
            ThemePreference::System => tr(self.locale, "settings.themeSystem", "Seguir o sistema"),
        }
    }

    fn locale_option(&self, value: &'static str, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = self.locale_code == value;
        let active = ["system", "pt-BR", "es", "en-US", "fr"]
            .iter()
            .position(|option| *option == value)
            .is_some_and(|index| index == self.locale_menu_index);
        let palette = SettingsPalette::from_theme(self.theme);
        let label = match value {
            "pt-BR" => tr(self.locale, "settings.ptBR", "Português (Brasil)"),
            "es" => tr(self.locale, "settings.spanish", "Español"),
            "en-US" => tr(self.locale, "settings.english", "English (United States)"),
            "fr" => tr(self.locale, "settings.french", "Français"),
            _ => tr(
                self.locale,
                "settings.systemLanguage",
                "Automático (sistema)",
            ),
        };
        SettingsSelect::option(
            palette,
            format!("settings-locale-{value}"),
            label.clone(),
            selected,
            active,
        )
        .on_click(cx.listener(move |this, event, window, cx| {
            cx.stop_propagation();
            this.choose_locale(value, event, window, cx)
        }))
        .on_key_down(cx.listener(Self::on_locale_key_down))
    }

    fn theme_option(&self, value: ThemePreference, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = self.appearance_settings.theme == value;
        let active = THEME_OPTIONS
            .iter()
            .position(|option| *option == value)
            .is_some_and(|index| index == self.theme_menu_index);
        let palette = SettingsPalette::from_theme(self.theme);
        let label = match value {
            ThemePreference::Dark => tr(self.locale, "settings.themeDark", "Escuro"),
            ThemePreference::Light => tr(self.locale, "settings.themeLight", "Claro"),
            ThemePreference::Classic => tr(self.locale, "settings.themeClassic", "Clássico"),
            ThemePreference::HighContrast => {
                tr(self.locale, "settings.themeHighContrast", "Alto contraste")
            }
            ThemePreference::System => tr(self.locale, "settings.themeSystem", "Seguir o sistema"),
        };
        SettingsSelect::option(
            palette,
            SharedString::from(match value {
                ThemePreference::Dark => "settings-theme-dark",
                ThemePreference::Light => "settings-theme-light",
                ThemePreference::Classic => "settings-theme-classic",
                ThemePreference::HighContrast => "settings-theme-high-contrast",
                ThemePreference::System => "settings-theme-system",
            }),
            label.clone(),
            selected,
            active,
        )
        .on_click(cx.listener(move |this, event, window, cx| {
            cx.stop_propagation();
            this.choose_theme(value, event, window, cx)
        }))
        .on_key_down(cx.listener(Self::on_theme_key_down))
    }

    fn choose_appearance_setting(
        &mut self,
        change: AppearanceSettingsChange,
        cx: &mut Context<Self>,
    ) {
        match change {
            AppearanceSettingsChange::Theme(theme) => self.appearance_settings.theme = theme,
            AppearanceSettingsChange::AlwaysDarkMeetings(value) => {
                self.appearance_settings.always_dark_meetings = value;
            }
            AppearanceSettingsChange::EmojiSkinTone(value) => {
                self.appearance_settings.emoji_skin_tone = value;
                self.skin_tone_focus_index = value.catalog_index() as usize;
            }
            AppearanceSettingsChange::AppRailShowLabels(value) => {
                self.appearance_settings.app_rail_show_labels = value;
            }
            AppearanceSettingsChange::AppRailAutoCollapse(value) => {
                self.appearance_settings.app_rail_auto_collapse = value;
            }
        }
        self.emit_intent(SettingsIntent::AppearanceSettingsChanged(change));
        cx.notify();
    }

    fn skin_tone_option(
        &self,
        tone: EmojiSkinTone,
        glyph: &'static str,
        label: SharedString,
        focus_handles: [FocusHandle; 6],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let selected = self.appearance_settings.emoji_skin_tone == tone;
        let tone_index = tone.catalog_index() as usize;
        let focus = focus_handles[tone_index].clone();
        let theme = self.theme;
        let palette = SettingsPalette::from_theme(theme);
        SkinToneSelector::option(
            theme,
            palette,
            format!("emoji-skin-tone-{}", tone.catalog_index()),
            glyph,
            label,
            selected,
            self.skin_tone_focus_index == tone_index,
            &focus,
        )
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            let next = match event.keystroke.key.as_str() {
                "arrowright" | "right" | "arrowdown" | "down" => {
                    (this.skin_tone_focus_index + 1) % 6
                }
                "arrowleft" | "left" | "arrowup" | "up" => (this.skin_tone_focus_index + 5) % 6,
                "enter" | "return" | "space" => this.skin_tone_focus_index,
                _ => return,
            };
            this.skin_tone_focus_index = next;
            window.focus(&focus_handles[next], cx);
            let selected = match next {
                1 => EmojiSkinTone::Light,
                2 => EmojiSkinTone::MediumLight,
                3 => EmojiSkinTone::Medium,
                4 => EmojiSkinTone::MediumDark,
                5 => EmojiSkinTone::Dark,
                _ => EmojiSkinTone::Default,
            };
            this.choose_appearance_setting(AppearanceSettingsChange::EmojiSkinTone(selected), cx);
            cx.stop_propagation();
        }))
        .on_click(cx.listener(move |this, _, window, cx| {
            this.skin_tone_focus_index = tone.catalog_index() as usize;
            window.focus(&focus, cx);
            this.choose_appearance_setting(AppearanceSettingsChange::EmojiSkinTone(tone), cx);
        }))
    }

    fn appearance_checkbox_row(
        &self,
        id: &'static str,
        title: SharedString,
        description: SharedString,
        checked: bool,
        change: AppearanceSettingsChange,
        focus: FocusHandle,
        highlighted: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = SettingsPalette::from_theme(self.theme);
        let highlight_border = palette.accent;
        div()
            .id(id)
            .w_full()
            .role(gpui::Role::CheckBox)
            .tab_index(0)
            .focusable()
            .focus_visible(|style| {
                style
                    .border_1()
                    .border_color(rgb(highlight_border))
                    .rounded(px(5.))
                    .px(px(4.))
            })
            .aria_label(title.clone())
            .aria_toggled(if checked {
                gpui::Toggled::True
            } else {
                gpui::Toggled::False
            })
            .track_focus(&focus)
            .when(highlighted, |row| {
                row.border_1()
                    .border_color(rgb(highlight_border))
                    .rounded(px(5.))
                    .px(px(4.))
            })
            .cursor_pointer()
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    this.choose_appearance_setting(change, cx);
                    cx.stop_propagation();
                }
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.choose_appearance_setting(change, cx);
            }))
            .flex()
            .items_start()
            .gap(px(9.))
            .hover(|style| style.bg(rgb(palette.hover)))
            .child(self.checkbox_control(checked, true).mt(px(2.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .text_color(rgb(palette.text))
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(gpui::FontWeight::NORMAL)
                            .child(title),
                    )
                    .when(!description.is_empty(), |row| {
                        row.child(
                            div()
                                .text_size(px(12.5))
                                .text_color(rgb(palette.secondary))
                                .child(description),
                        )
                    }),
            )
    }

    fn appearance_switch_row(
        &self,
        id: &'static str,
        title: SharedString,
        description: SharedString,
        checked: bool,
        change: AppearanceSettingsChange,
        focus: FocusHandle,
        highlighted: bool,
        state: SettingsSectionState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = self.theme;
        let palette = SettingsPalette::from_theme(theme);
        let enabled = !state.is_disabled();
        let status_label = match (self.locale, checked) {
            (Locale::Es, true) => "Activada",
            (Locale::Es, false) => "Desactivada",
            (Locale::EnUs, true) => "On",
            (Locale::EnUs, false) => "Off",
            (Locale::Fr, true) => "Activé",
            (Locale::Fr, false) => "Désactivé",
            (_, true) => "Ligada",
            (_, false) => "Desligada",
        };
        let control = div()
            .flex_none()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(10.))
            .text_size(px(12.5))
            .font_weight(gpui::FontWeight::NORMAL)
            .text_color(rgb(state.secondary(palette)))
            .child(status_label)
            .child(SettingsSwitch::track(theme, palette, checked, enabled));
        let row = div()
            .id(id)
            .w_full()
            .role(if enabled {
                gpui::Role::Switch
            } else {
                gpui::Role::GenericContainer
            })
            .when(enabled, |row| {
                row.tab_index(0)
                    .focusable()
                    .track_focus(&focus)
                    .aria_label(title.clone())
                    .aria_toggled(if checked {
                        gpui::Toggled::True
                    } else {
                        gpui::Toggled::False
                    })
                    .focus_visible(|style| {
                        style
                            .border_1()
                            .border_color(rgb(palette.accent))
                            .rounded(px(5.))
                            .px(px(4.))
                    })
            })
            .when(highlighted && enabled, |row| {
                row.border_1()
                    .border_color(rgb(palette.accent))
                    .rounded(px(5.))
                    .px(px(4.))
            })
            .when(enabled, |row| {
                row.cursor_pointer()
                    .hover(|style| style.bg(rgb(palette.hover)))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            this.choose_appearance_setting(change, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.choose_appearance_setting(change, cx);
                    }))
            })
            .child(self.settings_row_with_state(title, description, control, state));
        row
    }

    fn settings_card(
        &self,
        icon: &'static str,
        title: impl Into<SharedString>,
        description: impl Into<SharedString>,
        content: impl IntoElement,
    ) -> gpui::Div {
        self.settings_card_with_state(
            icon,
            title,
            description,
            SettingsSectionState::Enabled,
            content,
        )
    }

    fn settings_card_with_state(
        &self,
        icon: &'static str,
        title: impl Into<SharedString>,
        description: impl Into<SharedString>,
        state: SettingsSectionState,
        content: impl IntoElement,
    ) -> gpui::Div {
        self.settings_card_with_custom_header(
            icon,
            title.into(),
            description.into(),
            state,
            None,
            content.into_any_element(),
        )
    }

    fn settings_card_with_header_control(
        &self,
        icon: &'static str,
        title: impl Into<SharedString>,
        description: impl Into<SharedString>,
        header_control: impl IntoElement,
        content: impl IntoElement,
    ) -> gpui::Div {
        self.settings_card_with_custom_header(
            icon,
            title.into(),
            description.into(),
            SettingsSectionState::Enabled,
            Some(header_control.into_any_element()),
            content.into_any_element(),
        )
    }

    fn settings_card_with_custom_header(
        &self,
        icon: &'static str,
        title: SharedString,
        description: SharedString,
        state: SettingsSectionState,
        header_control: Option<gpui::AnyElement>,
        content: gpui::AnyElement,
    ) -> gpui::Div {
        let theme = self.theme;
        let palette = SettingsPalette::from_theme(theme);
        let mut header = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_start()
            .gap(px(12.))
            .child(
                div()
                    .size(px(18.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(tinted_fluent_icon(icon, state.icon(palette), 18.)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(180.))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(15.5))
                            .font_weight(gpui::FontWeight::NORMAL)
                            .text_color(rgb(state.foreground(palette)))
                            .child(title),
                    )
                    .when(!description.is_empty(), |content| {
                        content.child(
                            div()
                                .text_size(px(12.5))
                                .text_color(rgb(state.secondary(palette)))
                                .child(description),
                        )
                    }),
            );
        if let Some(control) = header_control {
            header = header.child(control);
        }
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(state.stroke(palette)))
            .bg(rgb(state.surface(palette)))
            .px(px(18.))
            .py(px(16.))
            .child(header)
            .child(
                div()
                    .ml(px(28.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(content),
            )
    }

    fn settings_row(
        &self,
        title: impl Into<SharedString>,
        description: impl Into<SharedString>,
        control: impl IntoElement,
    ) -> gpui::Div {
        self.settings_row_with_state(title, description, control, SettingsSectionState::Enabled)
    }

    fn settings_row_with_state(
        &self,
        title: impl Into<SharedString>,
        description: impl Into<SharedString>,
        control: impl IntoElement,
        state: SettingsSectionState,
    ) -> gpui::Div {
        let theme = self.theme;
        let palette = SettingsPalette::from_theme(theme);
        let title = title.into();
        let description = description.into();
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(16.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(13.5))
                            .text_color(rgb(state.foreground(palette)))
                            .child(title),
                    )
                    .when(!description.is_empty(), |row| {
                        row.child(
                            div()
                                .text_size(px(12.5))
                                .text_color(rgb(state.secondary(palette)))
                                .child(description.clone()),
                        )
                    }),
            )
            .child(
                div()
                    .w(px(232.))
                    .min_w(px(0.))
                    .flex()
                    .justify_end()
                    .child(control),
            )
    }

    fn settings_info_row(
        &self,
        title: impl Into<SharedString>,
        description: impl Into<SharedString>,
        state: SettingsSectionState,
    ) -> gpui::Div {
        let palette = SettingsPalette::from_theme(self.theme);
        let title = title.into();
        let description = description.into();

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(2.))
            .when(state.is_disabled() && description.is_empty(), |row| {
                // The removed availability captions occupied a second line.
                // Keep the same row height without reserving a status slot.
                row.min_h(px(34.)).justify_center()
            })
            .text_size(px(13.5))
            .text_color(rgb(state.foreground(palette)))
            .child(title)
            .when(!description.is_empty(), |row| {
                row.child(
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(state.secondary(palette)))
                        .child(description),
                )
            })
    }

    fn toggle_control(&self, enabled: bool) -> gpui::Div {
        let theme = self.theme;
        let palette = SettingsPalette::from_theme(theme);
        SettingsSwitch::track(theme, palette, enabled, true)
    }

    fn checkbox_control(&self, checked: bool, available: bool) -> gpui::Div {
        let palette = SettingsPalette::from_theme(self.theme);
        div()
            .size(px(17.))
            .flex_none()
            .rounded(px(3.))
            .border_1()
            .border_color(rgb(if checked && available {
                palette.accent
            } else {
                palette.border
            }))
            .bg(rgb(if checked && available {
                palette.accent
            } else {
                palette.input
            }))
            .flex()
            .items_center()
            .justify_center()
            .when(checked, |box_| {
                box_.child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(if available {
                            self.theme.color_rgb("textOnAccent")
                        } else {
                            palette.disabled
                        }))
                        .child("✓"),
                )
            })
    }

    fn toggle_startup_preference(&mut self, preference: StartupPreference, cx: &mut Context<Self>) {
        let change = match preference {
            StartupPreference::Login => {
                let enabled = !self.general_settings.start_on_login;
                self.general_settings.start_on_login = enabled;
                GeneralSettingsChange::StartOnLogin(enabled)
            }
            StartupPreference::Background => {
                let enabled = !self.general_settings.start_in_background;
                self.general_settings.start_in_background = enabled;
                GeneralSettingsChange::StartInBackground(enabled)
            }
        };
        self.emit_intent(SettingsIntent::GeneralSettingsChanged(change));
        cx.notify();
    }

    fn startup_preference_row(
        &self,
        id: &'static str,
        preference: StartupPreference,
        title: impl Into<SharedString>,
        description: impl Into<SharedString>,
        checked: bool,
        available: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = SettingsPalette::from_theme(self.theme);
        let title = title.into();
        let description = description.into();
        div()
            .id(id)
            .w_full()
            .flex()
            .items_start()
            .gap(px(10.))
            .role(gpui::Role::CheckBox)
            .tab_index(if available { 0 } else { -1 })
            .aria_label(title.clone())
            .aria_toggled(if checked {
                gpui::Toggled::True
            } else {
                gpui::Toggled::False
            })
            .focus_visible(|style| {
                style
                    .border_1()
                    .border_color(rgb(palette.accent))
                    .rounded(px(4.))
            })
            .when(available, |row| {
                row.cursor_pointer()
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            this.toggle_startup_preference(preference, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_startup_preference(preference, cx);
                    }))
            })
            .child(self.checkbox_control(checked, available).mt(px(2.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .text_color(rgb(if available {
                        palette.text
                    } else {
                        palette.disabled
                    }))
                    .child(div().text_size(px(13.5)).child(title))
                    .when(!description.is_empty(), |row| {
                        row.child(
                            div()
                                .text_size(px(12.5))
                                .text_color(rgb(if available {
                                    palette.secondary
                                } else {
                                    palette.disabled
                                }))
                                .child(description),
                        )
                    }),
            )
    }

    fn unavailable_control(&self, label: impl Into<SharedString>) -> gpui::Div {
        let palette = SettingsPalette::from_theme(self.theme);
        div()
            .flex_none()
            .text_size(px(12.))
            .text_color(rgb(palette.disabled))
            .child(label.into())
    }

    fn choice_card(
        &self,
        title: impl Into<SharedString>,
        selected: bool,
        enabled: bool,
    ) -> gpui::Div {
        let theme = self.theme;
        let palette = SettingsPalette::from_theme(theme);
        let title = title.into();
        div()
            .w(px(252.))
            .flex_none()
            .min_h(px(40.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(if selected {
                palette.selection_border
            } else {
                palette.choice_border
            }))
            .bg(rgb(palette.choice_surface))
            .px(px(12.))
            .when(enabled, |option| {
                option
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(palette.hover)))
            })
            .child(
                div()
                    .flex_1()
                    .text_size(px(13.))
                    .text_color(rgb(if enabled {
                        palette.text
                    } else {
                        palette.disabled
                    }))
                    .child(title),
            )
            .child(
                div()
                    .size(px(17.))
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(if selected {
                        palette.accent
                    } else {
                        palette.disabled
                    }))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(selected, |radio| {
                        radio.child(div().size(px(7.)).rounded_full().bg(rgb(palette.accent)))
                    }),
            )
    }

    fn window_choice_card(
        &self,
        title: impl Into<SharedString>,
        selected: bool,
        separate: bool,
        enabled: bool,
    ) -> impl IntoElement {
        let theme = self.theme;
        let palette = SettingsPalette::from_theme(theme);
        let title = title.into();
        div()
            .id(SharedString::from(format!(
                "settings-window-choice-{}",
                title.as_ref()
            )))
            .w(px(176.))
            .min_h(px(144.))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(10.))
            .rounded(px(7.))
            .border_1()
            .border_color(rgb(if selected {
                palette.selection_border
            } else {
                palette.choice_border
            }))
            .bg(rgb(if selected {
                palette.hover
            } else {
                palette.choice_surface
            }))
            .p(px(9.))
            .when(enabled, |card| {
                card.cursor_pointer()
                    .hover(|style| style.bg(rgb(palette.hover)))
            })
            .child(
                WindowLayoutPreview::new(if separate {
                    WindowLayout::SeparateWindow
                } else {
                    WindowLayout::MainWindow
                })
                .render(theme, palette),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .text_size(px(12.5))
                    .text_color(rgb(if enabled || selected {
                        palette.text
                    } else {
                        palette.disabled
                    }))
                    .child(title)
                    .child(
                        div()
                            .size(px(15.))
                            .rounded_full()
                            .border_1()
                            .border_color(rgb(if selected || enabled {
                                palette.accent
                            } else {
                                palette.disabled
                            }))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(selected, |radio| {
                                radio.child(
                                    div().size(px(7.)).rounded_full().bg(rgb(palette.accent)),
                                )
                            }),
                    ),
            )
    }
}

#[derive(Clone, Copy)]
enum WindowLayout {
    MainWindow,
    SeparateWindow,
}

/// Static, shared thumbnail for the two window-opening preference cards.
/// It is composed from GPUI primitives and performs no work after render.
struct WindowLayoutPreview {
    layout: WindowLayout,
}

impl WindowLayoutPreview {
    fn new(layout: WindowLayout) -> Self {
        Self { layout }
    }

    fn render(self, theme: Theme, palette: SettingsPalette) -> gpui::Div {
        let separate = matches!(self.layout, WindowLayout::SeparateWindow);
        let main_window = miniature_app_window(theme, palette);
        let main_window = if separate {
            main_window
                .absolute()
                .left(px(2.))
                .right(px(13.))
                .top(px(12.))
                .bottom(px(2.))
        } else {
            main_window
                .absolute()
                .left(px(2.))
                .right(px(2.))
                .top(px(3.))
                .bottom(px(3.))
        };

        let preview = div()
            .relative()
            .w_full()
            .h(px(86.))
            .rounded(px(5.))
            .bg(rgb(palette.diagram_canvas))
            .child(main_window);

        if separate {
            preview.child(
                div()
                    .absolute()
                    .right(px(1.))
                    .top(px(2.))
                    .w(px(82.))
                    .h(px(58.))
                    .child(miniature_conversation_window(palette)),
            )
        } else {
            preview
        }
    }
}

fn miniature_conversation_window(palette: SettingsPalette) -> gpui::Div {
    div()
        .w_full()
        .h_full()
        .flex()
        .flex_col()
        .rounded(px(5.))
        .border_1()
        .border_color(rgb(palette.diagram_border))
        .bg(rgb(palette.diagram_window))
        .shadow(crate::ui::shared::floating_surface_shadow())
        .child(
            div()
                .h(px(10.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(3.))
                .rounded_t(px(4.))
                .bg(rgb(palette.diagram_chrome))
                .px(px(5.))
                .child(
                    div()
                        .size(px(2.))
                        .rounded_full()
                        .bg(rgb(palette.diagram_line)),
                )
                .child(
                    div()
                        .ml(px(3.))
                        .w(px(31.))
                        .h(px(2.))
                        .rounded_full()
                        .bg(rgb(palette.diagram_line)),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_h(px(0.))
                .flex()
                .flex_col()
                .justify_between()
                .p(px(5.))
                .child(preview_message(palette, 34., false, true))
                .child(preview_message(palette, 43., true, true))
                .child(preview_message(palette, 28., false, true))
                .child(
                    div()
                        .h(px(6.))
                        .flex_none()
                        .rounded(px(2.))
                        .border_1()
                        .border_color(rgb(palette.diagram_border))
                        .bg(rgb(palette.diagram_composer)),
                ),
        )
}

fn miniature_app_window(theme: Theme, palette: SettingsPalette) -> gpui::Div {
    div()
        .w_full()
        .h_full()
        .flex()
        .flex_col()
        .rounded(px(5.))
        .border_1()
        .border_color(rgb(palette.diagram_border))
        .bg(rgb(palette.diagram_window))
        .shadow(crate::ui::shared::floating_surface_shadow())
        .child(
            div()
                .h(px(10.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(3.))
                .rounded_t(px(4.))
                .bg(rgb(palette.diagram_chrome))
                .px(px(5.))
                .child(
                    div()
                        .size(px(2.))
                        .rounded_full()
                        .bg(rgb(palette.diagram_line)),
                )
                .child(
                    div()
                        .size(px(2.))
                        .rounded_full()
                        .bg(rgb(palette.diagram_line)),
                )
                .child(
                    div()
                        .size(px(2.))
                        .rounded_full()
                        .bg(rgb(palette.diagram_line)),
                )
                .child(
                    div()
                        .ml(px(4.))
                        .w(px(25.))
                        .h(px(2.))
                        .rounded_full()
                        .bg(rgb(palette.diagram_line)),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_h(px(0.))
                .flex()
                .child(
                    div()
                        .w(px(9.))
                        .flex_none()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(5.))
                        .pt(px(6.))
                        .bg(rgb(palette.diagram_rail))
                        .child(div().size(px(3.)).rounded_full().bg(rgb(palette.accent)))
                        .child(
                            div()
                                .size(px(3.))
                                .rounded_full()
                                .bg(rgb(palette.diagram_line)),
                        )
                        .child(
                            div()
                                .size(px(3.))
                                .rounded_full()
                                .bg(rgb(palette.diagram_line)),
                        )
                        .child(
                            div()
                                .size(px(3.))
                                .rounded_full()
                                .bg(rgb(palette.diagram_line)),
                        ),
                )
                .child(
                    div()
                        .w(px(39.))
                        .flex_none()
                        .flex()
                        .flex_col()
                        .gap(px(5.))
                        .border_r_1()
                        .border_color(rgb(palette.diagram_border))
                        .bg(rgb(palette.diagram_sidebar))
                        .p(px(5.))
                        .child(preview_chat_row(palette, true))
                        .child(preview_chat_row(palette, false))
                        .child(preview_chat_row(palette, false))
                        .child(preview_chat_row(palette, false)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .bg(rgb(palette.diagram_window))
                        .p(px(5.))
                        .child(
                            div()
                                .w(px(30.))
                                .h(px(3.))
                                .rounded_full()
                                .bg(rgb(palette.diagram_line)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_h(px(0.))
                                .flex()
                                .flex_col()
                                .justify_between()
                                .child(preview_message(palette, 29., false, false))
                                .child(preview_message(palette, 36., true, false))
                                .child(preview_message(palette, 23., false, false)),
                        )
                        .child(
                            div()
                                .h(px(6.))
                                .flex_none()
                                .rounded(px(2.))
                                .border_1()
                                .border_color(rgb(palette.diagram_border))
                                .bg(rgb(palette.diagram_composer)),
                        ),
                ),
        )
}

fn preview_chat_row(palette: SettingsPalette, active: bool) -> gpui::Div {
    div()
        .w_full()
        .h(px(7.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(3.))
        .rounded(px(2.))
        .when(active, |row| row.bg(rgb(palette.diagram_overlay)))
        .px(px(2.))
        .child(
            div()
                .size(px(4.))
                .rounded_full()
                .bg(rgb(palette.diagram_line)),
        )
        .child(
            div()
                .w(px(17.))
                .h(px(2.))
                .rounded_full()
                .bg(rgb(palette.diagram_line)),
        )
}

fn preview_message(palette: SettingsPalette, width: f32, sent: bool, compact: bool) -> gpui::Div {
    div()
        .w_full()
        .flex()
        .justify_end()
        .when(!sent, |message| message.justify_start())
        .child(
            div()
                .w(px(if compact { width * 0.72 } else { width }))
                .h(px(if compact { 3. } else { 4. }))
                .rounded(px(2.))
                .bg(rgb(if sent {
                    palette.diagram_sent
                } else {
                    palette.diagram_line
                })),
        )
}

fn locale_for_code(value: &str) -> Locale {
    match value {
        "pt-BR" => Locale::PtBr,
        "es" => Locale::Es,
        "en-US" => Locale::EnUs,
        "fr" => Locale::Fr,
        _ => Locale::System,
    }
}

fn normalize_settings_search(value: &str) -> String {
    let mut normalized = String::with_capacity(value.len());
    for character in value.to_lowercase().chars() {
        normalized.push_str(match character {
            'á' | 'à' | 'â' | 'ã' | 'ä' => "a",
            'é' | 'è' | 'ê' | 'ë' => "e",
            'í' | 'ì' | 'î' | 'ï' => "i",
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => "o",
            'ú' | 'ù' | 'û' | 'ü' => "u",
            'ç' => "c",
            'ñ' => "n",
            'ß' => "ss",
            _ => {
                normalized.push(character);
                continue;
            }
        });
    }
    normalized
}

#[cfg(test)]
mod appearance_search_tests {
    use super::{SettingsPalette, normalize_settings_search};
    use crate::ui::theme::{Theme, ThemeVariant};

    #[test]
    fn normalizes_localized_and_english_appearance_terms() {
        assert_eq!(normalize_settings_search("tom de pele"), "tom de pele");
        assert_eq!(
            normalize_settings_search("reunião escuro"),
            "reuniao escuro"
        );
        assert_eq!(
            normalize_settings_search("APARÊNCIA clássico"),
            "aparencia classico"
        );
        assert_eq!(
            normalize_settings_search("emoji skin tone"),
            "emoji skin tone"
        );
    }

    #[test]
    fn settings_palette_uses_neutral_dark_surfaces_and_preserves_other_themes() {
        for variant in [ThemeVariant::Dark, ThemeVariant::System] {
            let theme = Theme::from_variant(variant);
            let palette = SettingsPalette::from_theme(theme);
            assert_eq!(palette.background, 0x1f1f1f);
            assert_eq!(palette.sidebar, 0x252425);
            assert_eq!(palette.header, 0x1f1f1f);
            assert_eq!(palette.section, 0x1f1f1f);
            assert_eq!(palette.section_border, 0x666666);
            assert_eq!(palette.choice_surface, 0x2d2d2d);
            assert_eq!(palette.choice_border, 0x666666);
        }

        for variant in [
            ThemeVariant::Light,
            ThemeVariant::Classic,
            ThemeVariant::HighContrast,
        ] {
            let theme = Theme::from_variant(variant);
            let palette = SettingsPalette::from_theme(theme);
            assert_eq!(palette.background, theme.color_rgb("appBg"));
            assert_eq!(palette.sidebar, theme.color_rgb("chatListBackground"));
            assert_eq!(palette.section, theme.color_rgb("surface0"));
            assert_eq!(palette.border, theme.color_rgb("line"));
            assert_eq!(palette.input, theme.color_rgb("composerBg"));
            assert_eq!(palette.text, theme.color_rgb("appText"));
            assert_eq!(palette.secondary, theme.color_rgb("muted"));
        }
    }
}

impl SettingsPageView {
    fn choose_device(
        &mut self,
        selector: DeviceSelector,
        id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        match selector {
            DeviceSelector::Microphone => self.device_settings.microphone_id = id,
            DeviceSelector::Speaker => self.device_settings.speaker_id = id,
            DeviceSelector::Camera => self.device_settings.camera_id = id,
        }
        self.open_device_menu = None;
        self.device_test_call_feedback.clear();
        self.emit_intent(SettingsIntent::DeviceSettingsChanged(
            self.device_settings.clone(),
        ));
        cx.notify();
    }

    fn device_selector_row(
        &mut self,
        selector: DeviceSelector,
        title: SharedString,
        description: SharedString,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let (devices, selected_id) = match selector {
            DeviceSelector::Microphone => (
                self.microphone_devices.clone(),
                self.device_settings.microphone_id.clone(),
            ),
            DeviceSelector::Speaker => (
                self.speaker_devices.clone(),
                self.device_settings.speaker_id.clone(),
            ),
            DeviceSelector::Camera => (
                self.camera_devices.clone(),
                self.device_settings.camera_id.clone(),
            ),
        };
        let selected = selected_id
            .as_deref()
            .and_then(|id| devices.iter().find(|device| device.id == id))
            .map(|device| device.name.clone())
            .unwrap_or_else(|| {
                self.text("settings.devices.systemDefault", "Padrão do sistema")
                    .to_string()
            });
        let open = self.open_device_menu == Some(selector);
        let button_id = match selector {
            DeviceSelector::Microphone => "settings-device-microphone-select",
            DeviceSelector::Speaker => "settings-device-speaker-select",
            DeviceSelector::Camera => "settings-device-camera-select",
        };
        let button = div()
            .id(button_id)
            .w(px(284.))
            .min_w(px(196.))
            .h(px(34.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .rounded(px(5.))
            .border_1()
            .border_color(rgb(SettingsPalette::from_theme(self.theme).border))
            .bg(rgb(SettingsPalette::from_theme(self.theme).input))
            .px(px(12.))
            .text_size(px(13.))
            .text_color(rgb(SettingsPalette::from_theme(self.theme).text))
            .cursor_pointer()
            .role(gpui::Role::ComboBox)
            .aria_expanded(open)
            .aria_label(title.clone())
            .tab_index(0)
            .focusable()
            .focus_visible(|style| {
                style
                    .border_2()
                    .border_color(rgb(SettingsPalette::from_theme(self.theme).accent))
            })
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    this.open_device_menu =
                        (this.open_device_menu != Some(selector)).then_some(selector);
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_device_menu =
                    (this.open_device_menu != Some(selector)).then_some(selector);
                cx.notify();
            }))
            .child(selected)
            .child(tinted_fluent_icon(
                "ChevronDownRegular",
                SettingsPalette::from_theme(self.theme).secondary,
                15.,
            ));
        let mut row = self.settings_row(title.clone(), description, button);
        if open {
            let palette = SettingsPalette::from_theme(self.theme);
            let mut options = div()
                .id(format!("settings-device-{selector:?}-options"))
                .max_h(px(220.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(2.));
            let default_label = self.text("settings.devices.systemDefault", "Padrão do sistema");
            let is_default_selected = selected_id.is_none();
            options = options.child(
                SettingsSelect::option(
                    palette,
                    format!("settings-device-{selector:?}-default"),
                    default_label,
                    is_default_selected,
                    false,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.choose_device(selector, None, cx);
                })),
            );
            for device in devices {
                let id = device.id.clone();
                let label = if device.is_default {
                    format!(
                        "{} · {}",
                        device.name,
                        self.text("settings.devices.defaultTag", "padrão")
                    )
                } else {
                    device.name.clone()
                };
                let selected = selected_id.as_deref() == Some(device.id.as_str());
                options = options.child(
                    SettingsSelect::option(
                        palette,
                        format!("settings-device-{selector:?}-{}", device.id),
                        label.into(),
                        selected,
                        false,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.choose_device(selector, Some(id.clone()), cx);
                    })),
                );
            }
            row = row.child(SettingsSelect::menu(
                palette,
                match selector {
                    DeviceSelector::Microphone => "settings-device-microphone-menu",
                    DeviceSelector::Speaker => "settings-device-speaker-menu",
                    DeviceSelector::Camera => "settings-device-camera-menu",
                },
                title,
                284.,
                options,
            ));
        }
        row
    }

    fn device_switch_row(
        &mut self,
        id: &'static str,
        title: SharedString,
        description: SharedString,
        enabled: bool,
        change: DeviceSettingToggle,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let palette = SettingsPalette::from_theme(self.theme);
        let status_label = match (self.locale, enabled) {
            (Locale::Es, true) => "Activada",
            (Locale::Es, false) => "Desactivada",
            (Locale::EnUs, true) => "On",
            (Locale::EnUs, false) => "Off",
            (Locale::Fr, true) => "Activé",
            (Locale::Fr, false) => "Désactivé",
            (_, true) => "Ligada",
            (_, false) => "Desligada",
        };
        let control = div()
            .flex_none()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(10.))
            .text_size(px(12.5))
            .text_color(rgb(palette.secondary))
            .child(status_label)
            .child(SettingsSwitch::track(self.theme, palette, enabled, true));
        let title_for_accessibility = title.clone();
        self.settings_row(title, description, control)
            .id(id)
            .role(gpui::Role::Switch)
            .tab_index(0)
            .focusable()
            .aria_label(title_for_accessibility)
            .aria_toggled(if enabled {
                gpui::Toggled::True
            } else {
                gpui::Toggled::False
            })
            .cursor_pointer()
            .hover(|style| style.bg(rgb(palette.hover)))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    this.toggle_device_setting(change, cx);
                    cx.stop_propagation();
                }
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_device_setting(change, cx);
            }))
    }

    fn toggle_device_setting(&mut self, change: DeviceSettingToggle, cx: &mut Context<Self>) {
        match change {
            DeviceSettingToggle::AutomaticGain => {
                self.device_settings.automatic_gain = !self.device_settings.automatic_gain
            }
            DeviceSettingToggle::NoiseSuppression => {
                self.device_settings.noise_suppression = !self.device_settings.noise_suppression
            }
            DeviceSettingToggle::Mirror => {
                self.device_settings.mirror_local_video = !self.device_settings.mirror_local_video
            }
            DeviceSettingToggle::Brightness => {
                self.device_settings.adjust_brightness = !self.device_settings.adjust_brightness
            }
            DeviceSettingToggle::SoftFocus => {
                self.device_settings.soft_focus = !self.device_settings.soft_focus
            }
        }
        self.device_test_call_feedback.clear();
        self.emit_intent(SettingsIntent::DeviceSettingsChanged(
            self.device_settings.clone(),
        ));
        cx.notify();
    }

    fn device_unavailable_row(&self, title: &str, description: &str) -> gpui::Div {
        let state = SettingsSectionState::Disabled;
        self.settings_info_row(title, description, state)
            .child(self.unavailable_control(
                self.text("settings.devices.unavailable", "Indisponível nesta engine"),
            ))
    }

    fn render_device_settings(&mut self, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let theme = self.theme;
        let palette = SettingsPalette::from_theme(theme);
        let audio_controls = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(self.device_selector_row(
                DeviceSelector::Speaker,
                self.text("settings.devices.speaker", "Alto-falante"),
                self.text("settings.devices.nextCall", "Usado pela próxima chamada; a alteração não troca o dispositivo de uma chamada já ativa."),
                cx,
            ))
            .child(self.device_selector_row(
                DeviceSelector::Microphone,
                self.text("settings.devices.microphone", "Microfone"),
                self.text("settings.devices.nextCall", "Usado pela próxima chamada; a alteração não troca o dispositivo de uma chamada já ativa."),
                cx,
            ))
            .child(self.device_switch_row(
                "settings-device-agc",
                self.text("settings.devices.automaticGain", "Ajustar automaticamente a sensibilidade do microfone"),
                self.text("settings.devices.agcHelp", "Aplica controle automático de ganho no processamento de captura nativo."),
                self.device_settings.automatic_gain,
                DeviceSettingToggle::AutomaticGain,
                cx,
            ))
            .child(self.device_unavailable_row(
                "settings.devices.hid",
                "settings.devices.hidHelp",
            ));
        let test_call = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(
                        div()
                            .id("settings-device-test-call")
                            .h(px(36.))
                            .px(px(14.))
                            .rounded(px(5.))
                            .border_1()
                            .border_color(rgb(palette.border))
                            .bg(rgb(palette.input))
                            .text_size(px(13.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgb(palette.text))
                            .cursor_pointer()
                            .when(self.device_test_call_busy, |button| {
                                button.opacity(0.55).cursor(gpui::CursorStyle::Arrow)
                            })
                            .when(!self.device_test_call_busy, |button| {
                                button.hover(|style| style.bg(rgb(palette.hover))).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.device_test_call_feedback.clear();
                                        this.device_test_call_busy = true;
                                        this.emit_intent(SettingsIntent::DeviceTestCallRequested);
                                        cx.notify();
                                    }),
                                )
                            })
                            .child(self.text("settings.devices.testCall", "Fazer chamada de teste")),
                    )
                    .child(
                        div()
                            .id("settings-device-local-test-call")
                            .h(px(36.))
                            .px(px(14.))
                            .rounded(px(5.))
                            .border_1()
                            .border_color(rgb(palette.border))
                            .bg(rgb(palette.section))
                            .text_size(px(12.5))
                            .text_color(rgb(palette.secondary))
                            .cursor_pointer()
                            .when(self.device_local_test_busy, |button| {
                                button.opacity(0.55).cursor(gpui::CursorStyle::Arrow)
                            })
                            .when(!self.device_local_test_busy, |button| {
                                button.hover(|style| style.bg(rgb(palette.hover))).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.emit_intent(SettingsIntent::DeviceLocalAudioTestRequested);
                                        cx.notify();
                                    }),
                                )
                            })
                            .child(self.text("settings.devices.localTest", "Teste local de áudio (sem chamada)")),
                    ),
            )
            .child(div().text_size(px(12.5)).text_color(rgb(palette.secondary)).child(self.text(
                "settings.devices.testCallHelp",
                "A chamada pelo Test Call Bot grava uma amostra de voz e reproduz a gravação. O resumo informa os dispositivos usados; a audição da reprodução é conferida por você.",
            )))
            .when(!self.device_test_call_feedback.is_empty(), |area| {
                area.child(
                    div()
                        .w_full()
                        .rounded(px(6.))
                        .bg(rgb(palette.input))
                        .px(px(12.))
                        .py(px(8.))
                        .text_size(px(12.))
                        .text_color(rgb(palette.text))
                        .child(self.device_test_call_feedback.clone()),
                )
            });
        let audio_card_content = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(audio_controls)
            .child(test_call)
            .child(elevated_divider(
                theme,
                SurfaceEdge::Bottom,
                SurfaceElevation::Subtle,
                palette.border,
                px(1.),
                px(0.),
            ))
            .child(self.device_switch_row(
                "settings-device-noise-suppression",
                self.text("settings.devices.noiseSuppression", "Supressão de ruído"),
                self.text(
                    "settings.devices.noiseHelp",
                    "Remove ruído de fundo do sinal do microfone.",
                ),
                self.device_settings.noise_suppression,
                DeviceSettingToggle::NoiseSuppression,
                cx,
            ))
            .child(self.device_unavailable_row(
                "settings.devices.voiceIsolation",
                "settings.devices.voiceIsolationHelp",
            ))
            .child(self.device_unavailable_row(
                "settings.devices.spatialAudio",
                "settings.devices.spatialAudioHelp",
            ))
            .child(self.device_unavailable_row(
                "settings.devices.secondaryRinger",
                "settings.devices.secondaryRingerHelp",
            ));
        let audio_card = self.settings_card(
            "SpeakerSettingsRegular",
            self.text("settings.devices.audio", "Áudio"),
            self.text(
                "settings.devices.audioHelp",
                "Selecione os dispositivos usados pela captura e reprodução de chamadas.",
            ),
            audio_card_content,
        );

        let preview_image = self.camera_preview_image.clone();
        let camera_preview_button = if self.camera_preview_running {
            self.text("settings.devices.stopPreview", "Parar visualização")
        } else {
            self.text("settings.devices.startPreview", "Visualizar")
        };
        let preview = div()
            .w_full()
            .h(px(260.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(5.))
            .overflow_hidden()
            .bg(rgb(palette.input))
            .when_some(preview_image, |container, frame| {
                container.child(img(frame).size_full().object_fit(ObjectFit::Cover))
            })
            .when(self.camera_preview_image.is_none(), |container| {
                container.child(self.text(
                    "settings.devices.previewPlaceholder",
                    "A prévia da câmera aparecerá aqui.",
                ))
            });
        let preview_action = div()
            .id("settings-device-preview-action")
            .w_full()
            .h(px(32.))
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(palette.hover))
            .text_size(px(13.))
            .text_color(rgb(palette.text))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                let start = !this.camera_preview_running;
                this.emit_intent(SettingsIntent::DeviceCameraPreview(start));
                cx.notify();
            }))
            .child(camera_preview_button);
        let video_card_content = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(preview.child(preview_action))
            .child(self.device_selector_row(
                DeviceSelector::Camera,
                self.text("settings.devices.camera", "Câmera"),
                self.text(
                    "settings.devices.nextCall",
                    "Usada pela próxima chamada e pela prévia quando iniciada.",
                ),
                cx,
            ))
            .child(self.device_unavailable_row(
                "settings.devices.greenScreen",
                "settings.devices.greenScreenHelp",
            ))
            .child(self.device_switch_row(
                "settings-device-mirror",
                self.text("settings.devices.mirror", "Espelhar meu vídeo"),
                self.text(
                    "settings.devices.mirrorHelp",
                    "Transforma a imagem local no pipeline de efeitos de vídeo.",
                ),
                self.device_settings.mirror_local_video,
                DeviceSettingToggle::Mirror,
                cx,
            ))
            .child(self.device_switch_row(
                "settings-device-brightness",
                self.text("settings.devices.brightness", "Ajustar brilho"),
                self.text(
                    "settings.devices.brightnessHelp",
                    "Aplica correção de cor e gamma ao vídeo em pouca luz.",
                ),
                self.device_settings.adjust_brightness,
                DeviceSettingToggle::Brightness,
                cx,
            ))
            .child(self.device_switch_row(
                "settings-device-soft-focus",
                self.text("settings.devices.softFocus", "Foco suave"),
                self.text(
                    "settings.devices.softFocusHelp",
                    "Aplica suavização de pele ao vídeo em tempo real.",
                ),
                self.device_settings.soft_focus,
                DeviceSettingToggle::SoftFocus,
                cx,
            ))
            .child(self.device_unavailable_row(
                "settings.devices.superResolution",
                "settings.devices.superResolutionHelp",
            ));
        let video_card = self.settings_card(
            "VideoSettingsRegular",
            self.text("settings.devices.video", "Vídeo"),
            self.text(
                "settings.devices.videoHelp",
                "A prévia e os efeitos usam o pipeline de vídeo nativo.",
            ),
            video_card_content,
        );
        let devices_card = self.settings_card(
            "DeviceEqRegular",
            self.text("settings.devices.connectedDevices", "Dispositivos"),
            self.text("settings.devices.connectedDevicesHelp", "O modo de sala requer gerenciamento de displays e dispositivos de sala, ainda não conectado ao host."),
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(self.device_unavailable_row(
                    "settings.devices.meetingRoomMode",
                    "settings.devices.meetingRoomHelp",
                ))
                .child(
                    div()
                        .id("settings-device-refresh")
                        .h(px(32.))
                        .w(px(150.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(5.))
                        .border_1()
                        .border_color(rgb(palette.border))
                        .text_size(px(12.5))
                        .text_color(rgb(palette.text))
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(palette.hover)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.emit_intent(SettingsIntent::DevicesSelected);
                            cx.notify();
                        }))
                        .child(self.text("settings.devices.refresh", "Atualizar lista")),
                ),
        );
        div()
            .id("settings-devices-content")
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .max_w(px(1160.))
            .mx_auto()
            .flex()
            .flex_col()
            .gap(px(14.))
            .px(px(24.))
            .py(px(18.))
            .overflow_y_scroll()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::close_menus_outside))
            .child(audio_card)
            .child(video_card)
            .child(devices_card)
    }
}

#[derive(Clone, Copy)]
enum DeviceSettingToggle {
    AutomaticGain,
    NoiseSuppression,
    Mirror,
    Brightness,
    SoftFocus,
}

impl Render for SettingsPageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope("ui.settings");
        let locale_focus = self
            .locale_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let theme_focus = self
            .theme_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let skin_tone_focuses = std::array::from_fn(|index| {
            self.skin_tone_option_focuses[index]
                .get_or_insert_with(|| cx.focus_handle())
                .clone()
        });
        let meeting_dark_focus = self
            .meeting_dark_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let rail_labels_focus = self
            .rail_labels_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let rail_auto_collapse_focus = self
            .rail_auto_collapse_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let preview_focus = self
            .preview_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        if let Some(target) = self.pending_search_focus.take() {
            let focus = match target {
                AppearanceSearchTarget::Theme => &theme_focus,
                AppearanceSearchTarget::SkinTone => &skin_tone_focuses[self.skin_tone_focus_index],
                AppearanceSearchTarget::MeetingDark => &meeting_dark_focus,
                AppearanceSearchTarget::RailLabels => &rail_labels_focus,
                AppearanceSearchTarget::RailAutoCollapse => &rail_auto_collapse_focus,
            };
            window.focus(focus, cx);
        }
        let settings_search_field = self.ensure_settings_search(cx);
        let settings_search_query = self.settings_search_query.clone();
        let search_results = self.appearance_search_results();
        let theme = self.theme;
        let palette = SettingsPalette::from_theme(theme);
        let locale_label = self.locale_label();
        let theme_label = self.theme_label();
        let corner_radius = px(crate::ui::windowing::CLIENT_WINDOW_CORNER_RADIUS_POINTS);
        let bottom_right_corner =
            crate::ui::windowing::client_window_corner_mask(window).bottom_right;

        let start_on_login = self.general_settings.start_on_login;
        let start_in_background = self.general_settings.start_in_background;
        let background_start_available =
            start_on_login && self.general_settings.show_menu_bar_extension;
        let system_card = self.settings_card(
            "Settings24Regular",
            self.text("settings.startup.title", "Sistema"),
            self.text(
                "settings.startup.description",
                "Preferências de inicialização deste dispositivo.",
            ),
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(self.startup_preference_row(
                    "settings-start-on-login",
                    StartupPreference::Login,
                    self.text(
                        "settings.startup.startOnLogin",
                        "Iniciar o Teams automaticamente",
                    ),
                    self.text(
                        "settings.startup.startOnLoginHelp",
                        "Adiciona este perfil aos itens de início de sessão do sistema.",
                    ),
                    start_on_login,
                    true,
                    cx,
                ))
                .child(self.startup_preference_row(
                    "settings-start-in-background",
                    StartupPreference::Background,
                    "Abrir o aplicativo em segundo plano",
                    if background_start_available {
                        self.text(
                            "settings.startup.startBackgroundHelp",
                            "Inicia o aplicativo na bandeja.",
                        )
                    } else {
                        self.text(
                            "settings.startup.startBackgroundRequires",
                            "Requer início automático e bandeja do sistema.",
                        )
                    },
                    start_in_background,
                    background_start_available,
                    cx,
                ))
                .child(
                    div().ml(px(27.)).flex().child(
                        div()
                            .id("settings-open-login-items")
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .py(px(3.))
                            .text_size(px(12.))
                            .text_color(rgb(theme.brand))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.emit_intent(SettingsIntent::OpenSystemSettings(
                                    SystemSettingsTarget::LoginItems,
                                ));
                                cx.notify();
                            }))
                            .child(fluent_icon("OpenRegular", "brand", 14.))
                            .child(self.text(
                                "settings.startup.manageLoginItems",
                                "Gerenciar itens de início de sessão",
                            )),
                    ),
                ),
        );

        let content_windows = self.settings_card(
            "ChatRegular",
            self.text(
                "settings.contentWindows.title",
                "Abrindo conteúdo nas janelas do Teams",
            ),
            self.text(
                "settings.contentWindows.description",
                "Escolha onde notificações e links recebidos devem abrir.",
            ),
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(10.))
                        .child(self.window_choice_card(
                            self.text("settings.mainWindow", "Janela principal"),
                            self.general_settings.content_open_behavior
                                == WindowOpenBehavior::MainWindow,
                            false,
                            false,
                        ))
                        .child(self.window_choice_card(
                            self.text("settings.newWindow", "Nova janela"),
                            self.general_settings.content_open_behavior
                                == WindowOpenBehavior::NewWindow,
                            true,
                            false,
                        )),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(palette.disabled))
                        .child(self.text(
                            "settings.contentWindows.unsupported",
                            "A abertura em nova janela está indisponível no momento.",
                        )),
                ),
        );

        let new_chats = self.settings_card(
            "ChatAddRegular",
            self.text("settings.newChats.title", "Iniciando chats"),
            self.text(
                "settings.newChats.description",
                "Onde abrir novos chats iniciados a partir de pessoas e atalhos.",
            ),
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(10.))
                        .child(self.window_choice_card(
                            self.text("settings.mainWindow", "Janela principal"),
                            self.general_settings.new_chat_open_behavior
                                == WindowOpenBehavior::MainWindow,
                            false,
                            false,
                        ))
                        .child(self.window_choice_card(
                            self.text("settings.newWindow", "Nova janela"),
                            self.general_settings.new_chat_open_behavior
                                == WindowOpenBehavior::NewWindow,
                            true,
                            false,
                        )),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(palette.disabled))
                        .child(self.text(
                            "settings.newChats.unsupported",
                            "A abertura de chats em nova janela está indisponível no momento.",
                        )),
                ),
        );

        let confirm_leave = self.general_settings.confirm_leave_meeting;
        let meeting_card = self.settings_card(
            "CalendarClockRegular",
            self.text("settings.meeting.title", "Reunião"),
            self.text(
                "settings.meeting.description",
                "Preferências aplicadas à experiência de reunião.",
            ),
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .child(self.settings_row(
                    self.text(
                        "settings.meeting.alternateControls",
                        "Novos controles de reunião",
                    ),
                    self.text(
                        "settings.meeting.alternateControlsUnavailable",
                        "Indisponível no momento.",
                    ),
                    self.unavailable_control(self.text("settings.future", "Indisponível")),
                ))
                .child(
                    div()
                        .id("settings-confirm-leave-meeting")
                        .w_full()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            let enabled = !this.general_settings.confirm_leave_meeting;
                            this.general_settings.confirm_leave_meeting = enabled;
                            this.emit_intent(SettingsIntent::GeneralSettingsChanged(
                                GeneralSettingsChange::ConfirmLeaveMeeting(enabled),
                            ));
                            cx.notify();
                        }))
                        .child(self.settings_row(
                            self.text(
                                "settings.meeting.confirmLeave",
                                "Pedir confirmação ao sair de uma reunião",
                            ),
                            self.text(
                                "settings.meeting.confirmLeaveHelp",
                                "Mostra uma confirmação antes de encerrar sua participação.",
                            ),
                            self.toggle_control(confirm_leave),
                        )),
                ),
        );

        let locale_menu_open = self.locale_menu_open;
        let locale_options = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(self.locale_option("system", cx))
            .child(self.locale_option("pt-BR", cx))
            .child(self.locale_option("es", cx))
            .child(self.locale_option("en-US", cx))
            .child(self.locale_option("fr", cx));
        let locale_menu = if locale_menu_open {
            self.locale_menu_anchor.map(|anchor| {
                gpui::deferred(
                    gpui::anchored()
                        .attach(anchor, gpui::Anchor::BottomLeft)
                        .anchor(gpui::Anchor::TopLeft)
                        .offset(gpui::point(px(0.), px(4.)))
                        .snap_to_window_with_margin(px(8.))
                        .child(SettingsSelect::menu(
                            palette,
                            "settings-locale-options",
                            self.text(
                                "settings.languageRegion.appLanguage",
                                "Idioma do aplicativo",
                            ),
                            224.,
                            locale_options,
                        )),
                )
                // Keep Settings dropdowns above nested chat/context popovers
                // (which use deferred priorities up to 201) and later cards.
                .priority(250)
            })
        } else {
            None
        };
        let locale_anchor_view = cx.entity().downgrade();
        let app_language_control = div()
            .relative()
            .child(
                SettingsSelect::trigger(
                    theme,
                    palette,
                    "locale-selector",
                    self.text(
                        "settings.languageRegion.appLanguage",
                        "Idioma do aplicativo",
                    ),
                    locale_label,
                    locale_menu_open,
                    &locale_focus,
                    224.,
                )
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(Self::toggle_locale_menu))
                .on_key_down(cx.listener(Self::on_locale_key_down)),
            )
            .on_children_prepainted(move |children, _, app| {
                if let Some(bounds) = children.first().copied()
                    && let Some(view) = locale_anchor_view.upgrade()
                {
                    view.update(app, |this, _| this.locale_menu_anchor = Some(bounds));
                }
            })
            .when_some(locale_menu, |selector, menu| selector.child(menu));

        let language_region = self.settings_card(
            "TranslateRegular",
            self.text("settings.languageRegion.title", "Formatos de idioma e região"),
            self.text("settings.languageRegion.description", "O idioma do aplicativo afeta a interface. Os formatos regionais seguem o dispositivo."),
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .child(
                    self.settings_row(
                        self.text("settings.languageRegion.systemLanguage", "Idioma do sistema"),
                        self.text("settings.languageRegion.detectedBySystem", "Detectado pelo sistema operacional."),
                        div()
                            .flex_none()
                            .text_size(px(13.))
                            .text_color(rgb(theme.muted))
                            .child(self.system_locale.clone()),
                    ),
                )
                .child(self.settings_row(
                    self.text("settings.languageRegion.followSystem", "Seguir configurações do sistema operacional"),
                    self.text("settings.languageRegion.automaticFormats", "Idioma e formatos regionais automáticos estão ativos."),
                    self.unavailable_control(self.text("settings.languageRegion.activeOnSystem", "Ativo no sistema")),
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(16.))
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(14.))
                                .text_color(rgb(theme.color_rgb("appText")))
                                .child(self.text("settings.languageRegion.appLanguage", "Idioma do aplicativo")),
                        )
                        .child(app_language_control),
                )
                .when(locale_menu_open, |body| {
                    // The selector owns the popup; this keeps the card above
                    // the following section while the menu is open.
                    body
                })
                .child(self.settings_row(
                    self.text("settings.languageRegion.dateFormat", "Formato de data"),
                    self.text("settings.languageRegion.followRegion", "Seguindo a região do sistema."),
                    self.unavailable_control(
                        if self.system_locale.to_ascii_lowercase().starts_with("en-us") {
                            match self.general_settings.regional_format {
                                RegionalFormat::System | RegionalFormat::MonthDayYear => {
                                    "MM/DD/YYYY"
                                }
                                RegionalFormat::DayMonthYear => "DD/MM/YYYY",
                                RegionalFormat::YearMonthDay => "YYYY-MM-DD",
                            }
                        } else {
                            match self.general_settings.regional_format {
                                RegionalFormat::System | RegionalFormat::DayMonthYear => {
                                    "DD/MM/YYYY"
                                }
                                RegionalFormat::MonthDayYear => "MM/DD/YYYY",
                                RegionalFormat::YearMonthDay => "YYYY-MM-DD",
                            }
                        },
                    ),
                ))
                .child(self.settings_row(
                    self.text("settings.languageRegion.timeFormat", "Formato de hora"),
                    self.text("settings.languageRegion.followPreference", "Seguindo a preferência do sistema."),
                    self.unavailable_control(
                        if self.system_locale.to_ascii_lowercase().starts_with("en-us") {
                            match self.general_settings.clock_format {
                                ClockFormat::System | ClockFormat::TwelveHour => self.text("settings.languageRegion.time12Hours", "12 horas"),
                                ClockFormat::TwentyFourHour => self.text("settings.languageRegion.time24Hours", "24 horas"),
                            }
                        } else {
                            match self.general_settings.clock_format {
                                ClockFormat::System | ClockFormat::TwentyFourHour => self.text("settings.languageRegion.time24Hours", "24 horas"),
                                ClockFormat::TwelveHour => self.text("settings.languageRegion.time12Hours", "12 horas"),
                            }
                        },
                    ),
                ))
                .child(
                    div().flex().justify_end().child(
                        div()
                            .id("settings-open-language-region")
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .px(px(2.))
                            .py(px(4.))
                            .text_size(px(13.))
                            .text_color(rgb(theme.brand))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.emit_intent(SettingsIntent::OpenSystemSettings(
                                    SystemSettingsTarget::LanguageAndRegion,
                                ));
                                cx.notify();
                            }))
                            .child(fluent_icon("OpenRegular", "brand", 15.))
                            .child(self.text("settings.openSystemSettings", "Gerenciar as configurações do sistema operacional")),
                    ),
                ),
        );

        let timezone = self.settings_card(
            "CalendarClockRegular",
            self.text("settings.timeZone.title", "Fuso horário"),
            self.text(
                "settings.timeZone.description",
                "O calendário converte horários para o fuso local do dispositivo.",
            ),
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .text_size(px(14.))
                        .text_color(rgb(theme.color_rgb("appText")))
                        .child(tr_args(
                            self.locale,
                            "settings.timeZone.current",
                            "Fuso horário atual: {zone}",
                            [("zone", self.system_time_zone.as_str())],
                        )),
                )
                .child(
                    div().flex().justify_end().child(
                        div()
                            .id("settings-open-date-time")
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .px(px(2.))
                            .py(px(4.))
                            .text_size(px(13.))
                            .text_color(rgb(theme.brand))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.emit_intent(SettingsIntent::OpenSystemSettings(
                                    SystemSettingsTarget::DateAndTime,
                                ));
                                cx.notify();
                            }))
                            .child(fluent_icon("OpenRegular", "brand", 15.))
                            .child(self.text(
                                "settings.openSystemSettings",
                                "Gerenciar as configurações do sistema operacional",
                            )),
                    ),
                ),
        );

        let translation = self.settings_card_with_state(
            "TranslateRegular",
            self.text("settings.translation.title", "Tradução"),
            self.text(
                "settings.translation.description",
                "A tradução de mensagens está indisponível no momento.",
            ),
            SettingsSectionState::Disabled,
            div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(self.settings_info_row(
                    self.text(
                        "settings.translation.targetLanguage",
                        "Traduzir mensagens para este idioma",
                    ),
                    "",
                    SettingsSectionState::Disabled,
                ))
                .child(self.settings_info_row(
                    self.text(
                        "settings.translation.handling",
                        "Como lidar com mensagens em outros idiomas",
                    ),
                    "",
                    SettingsSectionState::Disabled,
                )),
        );

        let spellcheck = self.settings_card_with_state(
            "TextEditStyleRegular",
            self.text(
                "settings.spellcheck.title",
                "Verificação ortográfica do editor",
            ),
            self.text(
                "settings.spellcheck.description",
                "As opções de correção estão indisponíveis no momento.",
            ),
            SettingsSectionState::Disabled,
            div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(self.settings_info_row(
                    self.text(
                        "settings.spellcheck.manageLanguages",
                        "Gerenciar idiomas de verificação ortográfica",
                    ),
                    "",
                    SettingsSectionState::Disabled,
                ))
                .child(self.settings_info_row(
                    self.text(
                        "settings.spellcheck.correctWhileTyping",
                        "Corrigir palavras enquanto digita",
                    ),
                    "",
                    SettingsSectionState::Disabled,
                )),
        );

        let temporary_absence = div()
            .w_full()
            .h(px(78.))
            .px(px(20.))
            .border_1()
            .border_color(rgb(palette.section_border))
            .rounded(px(8.))
            .flex()
            .items_center()
            .gap(px(20.))
            .child(absence::absence_icon(palette))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .text_size(px(14.))
                    .child(self.text("settings.absence.title", ""))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(palette.secondary))
                            .child(self.text("settings.absence.description", "")),
                    ),
            )
            .child(
                self.absence_button("absence-schedule", "settings.absence.schedule", false, true)
                    .mr(px(36.))
                    .on_click(cx.listener(|this, _, _, cx| this.open_absence(cx))),
            );

        let keyboard_shortcuts = self.settings_card(
            "Apps16Regular",
            self.text("settings.shortcuts.title", "Atalhos do teclado"),
            self.text(
                "settings.shortcuts.description",
                "Atalhos disponíveis no aplicativo.",
            ),
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(self.settings_row(
                    self.text(
                        "settings.shortcuts.openGlobalSearch",
                        "Abrir pesquisa global",
                    ),
                    "",
                    self.unavailable_control("⌘ E  ·  Ctrl E"),
                ))
                .child(self.settings_row(
                    self.text(
                        "settings.shortcuts.searchConversation",
                        "Pesquisar mensagens da conversa",
                    ),
                    "",
                    self.unavailable_control("⌘ F  ·  Ctrl F"),
                ))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(theme.muted))
                        .child(self.text(
                            "settings.shortcuts.fixedNotice",
                            "Esses atalhos são definidos pelo aplicativo.",
                        )),
                ),
        );

        let enter_space = self.settings_card(
            "WindowHeaderHorizontalRegular",
            self.text(
                "settings.enterSpace.title",
                "Usar Enter ou Barra de espaços para mostrar conteúdo",
            ),
            self.text(
                "settings.enterSpace.description",
                "Pressione uma tecla para abrir um item selecionado em listas.",
            ),
            self.settings_row(
                self.text(
                    "settings.enterSpace.openContent",
                    "Abrir conteúdo com Enter ou Espaço",
                ),
                self.text(
                    "settings.enterSpace.unavailable",
                    "Indisponível no momento.",
                ),
                self.unavailable_control(self.text("settings.future", "Indisponível")),
            ),
        );

        let show_menu_bar = self.general_settings.show_menu_bar_extension;
        let menu_bar = self.settings_card(
            "DesktopToolboxRegular",
            self.text("settings.menuBar.title", "Extensão da barra de menus"),
            self.text(
                "settings.menuBar.description",
                "Mostra o Superior Teams na área de menus ou na bandeja do sistema.",
            ),
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(
                    div()
                        .id("settings-menu-bar-extension")
                        .w_full()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            let enabled = !this.general_settings.show_menu_bar_extension;
                            this.general_settings.show_menu_bar_extension = enabled;
                            this.emit_intent(SettingsIntent::GeneralSettingsChanged(
                                GeneralSettingsChange::ShowMenuBarExtension(enabled),
                            ));
                            cx.notify();
                        }))
                        .child(self.settings_row(
                            self.text(
                                "settings.menuBar.enable",
                                "Habilitar a extensão da barra de menus",
                            ),
                            self.text(
                                "settings.menuBar.changeNotice",
                                "Esta opção adiciona ações rápidas à barra de menus.",
                            ),
                            self.toggle_control(show_menu_bar),
                        )),
                )
                .when(!cfg!(target_os = "macos"), |body| {
                    body.child(div().text_size(px(11.)).text_color(rgb(theme.muted)).child(
                        self.text(
                            "settings.menuBar.notificationArea",
                            "Neste sistema, o ícone aparece na bandeja de notificação.",
                        ),
                    ))
                }),
        );

        let screen_share = self.settings_card(
            "ShareScreenStartRegular",
            self.text("settings.screenShare.title", "Compartilhamento de tela"),
            self.text(
                "settings.screenShare.description",
                "A seleção de tela e janela é fornecida pelo mecanismo nativo de mídia da reunião.",
            ),
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(self.choice_card(
                    self.text(
                        "settings.screenShare.teams",
                        "Compartilhamento de conteúdo do Teams",
                    ),
                    true,
                    true,
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .opacity(0.55)
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(13.))
                                .text_color(rgb(theme.color_rgb("appText")))
                                .child(if cfg!(target_os = "macos") {
                                    self.text(
                                        "settings.screenShare.macos",
                                        "Compartilhamento de conteúdo do macOS",
                                    )
                                } else {
                                    self.text(
                                        "settings.screenShare.alternate",
                                        "Compartilhamento nativo alternativo",
                                    )
                                }),
                        )
                        .child(self.unavailable_control(self.text(
                            "settings.screenShare.noSecondProvider",
                            "Não há segundo provider",
                        ))),
                ),
        );

        let theme_menu_open = self.theme_menu_open;
        let theme_options = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(self.theme_option(ThemePreference::System, cx))
            .child(self.theme_option(ThemePreference::Light, cx))
            .child(self.theme_option(ThemePreference::Dark, cx))
            .child(self.theme_option(ThemePreference::Classic, cx))
            .child(self.theme_option(ThemePreference::HighContrast, cx));
        let theme_menu = if theme_menu_open {
            self.theme_menu_anchor.map(|anchor| {
                gpui::deferred(
                    gpui::anchored()
                        .attach(anchor, gpui::Anchor::BottomLeft)
                        .anchor(gpui::Anchor::TopLeft)
                        .offset(gpui::point(px(0.), px(4.)))
                        .snap_to_window_with_margin(px(8.))
                        .child(SettingsSelect::menu(
                            palette,
                            "settings-theme-options",
                            self.text("settings.appearance.theme", "Tema"),
                            272.,
                            theme_options,
                        )),
                )
                // Keep Settings dropdowns above nested chat/context popovers
                // (which use deferred priorities up to 201) and later cards.
                .priority(250)
            })
        } else {
            None
        };
        let theme_anchor_view = cx.entity().downgrade();
        let theme_selector = div()
            .relative()
            .child(
                SettingsSelect::trigger(
                    theme,
                    palette,
                    "theme-selector",
                    self.text("settings.appearance.theme", "Tema"),
                    theme_label,
                    theme_menu_open,
                    &theme_focus,
                    272.,
                )
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(Self::toggle_theme_menu))
                .on_key_down(cx.listener(Self::on_theme_key_down)),
            )
            .on_children_prepainted(move |children, _, app| {
                if let Some(bounds) = children.first().copied()
                    && let Some(view) = theme_anchor_view.upgrade()
                {
                    view.update(app, |this, _| this.theme_menu_anchor = Some(bounds));
                }
            })
            .when_some(theme_menu, |selector, menu| selector.child(menu));

        let existing_preferences = self.settings_card(
            "OptionsRegular",
            self.text("settings.existing.title", "Preferências existentes"),
            self.text(
                "settings.existing.description",
                "Configurações que já possuem aplicação imediata no cliente.",
            ),
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .child(
                    div()
                        .id("chat-previews-switch")
                        .w_full()
                        .cursor_pointer()
                        .track_focus(&preview_focus)
                        .focusable()
                        .on_click(cx.listener(Self::toggle_previews))
                        .child(self.settings_row(
                            self.text("settings.showPreviews", "Mostrar prévia das mensagens"),
                            self.text(
                                "settings.showPreviewsHelp",
                                "Exibe o conteúdo recente na lista de conversas.",
                            ),
                            self.toggle_control(self.show_chat_previews),
                        )),
                )
                .child(self.native_titlebar_setting(cx)),
        );

        let always_dark_meetings = self.appearance_settings.always_dark_meetings;
        let meeting_dark_row = self.appearance_checkbox_row(
            "settings-always-dark-meetings",
            self.text(
                "settings.meeting.alwaysDark",
                "Sempre usar o tema escuro para chamadas e reuniões",
            ),
            self.text(
                "settings.meeting.alwaysDarkHelp",
                "Aplica-se às janelas de pré-ingresso e reunião.",
            ),
            always_dark_meetings,
            AppearanceSettingsChange::AlwaysDarkMeetings(!always_dark_meetings),
            meeting_dark_focus.clone(),
            self.highlighted_setting == Some(AppearanceSearchTarget::MeetingDark),
            cx,
        );
        let theme_card = self.settings_card_with_header_control(
            "WeatherMoonRegular",
            self.text("settings.appearance.themeTitle", "Tema"),
            self.text(
                "settings.appearance.themeHelp",
                "Escolha como o Superior Teams apresenta cores e superfícies.",
            ),
            theme_selector,
            meeting_dark_row,
        );
        let theme_card = theme_card.when(
            matches!(
                self.highlighted_setting,
                Some(AppearanceSearchTarget::Theme | AppearanceSearchTarget::MeetingDark)
            ),
            |card| card.border_1().border_color(rgb(palette.accent)),
        );

        let tones = [
            (
                EmojiSkinTone::Default,
                "settings.skinTone.default",
                "Padrão",
                "👋",
            ),
            (
                EmojiSkinTone::Light,
                "settings.skinTone.light",
                "Claro",
                "👋🏻",
            ),
            (
                EmojiSkinTone::MediumLight,
                "settings.skinTone.mediumLight",
                "Médio-claro",
                "👋🏼",
            ),
            (
                EmojiSkinTone::Medium,
                "settings.skinTone.medium",
                "Médio",
                "👋🏽",
            ),
            (
                EmojiSkinTone::MediumDark,
                "settings.skinTone.mediumDark",
                "Médio-escuro",
                "👋🏾",
            ),
            (
                EmojiSkinTone::Dark,
                "settings.skinTone.dark",
                "Escuro",
                "👋🏿",
            ),
        ];
        let mut tone_controls = SkinToneSelector::group(
            self.text("settings.skinTone.title", "Preferência de tom de pele"),
        );
        for (tone, key, fallback, glyph) in tones {
            tone_controls = tone_controls.child(self.skin_tone_option(
                tone,
                glyph,
                self.text(key, fallback),
                skin_tone_focuses.clone(),
                cx,
            ));
        }
        let tone_card = self.settings_card(
            "EmojiRegular",
            self.text("settings.skinTone.title", "Preferência de tom de pele"),
            self.text(
                "settings.skinTone.description",
                "As reações e emojis utilizarão o tom de pele selecionado.",
            ),
            tone_controls,
        );
        let tone_card = tone_card.when(
            self.highlighted_setting == Some(AppearanceSearchTarget::SkinTone),
            |card| card.border_1().border_color(rgb(palette.accent)),
        );

        let show_labels = self.appearance_settings.app_rail_show_labels;
        let auto_collapse = self.appearance_settings.app_rail_auto_collapse;
        let app_rail_state = SettingsSectionState::Enabled;
        let app_rail_card = self.settings_card_with_state(
            "Apps24Regular",
            self.text("settings.appRail.title", "Barra de aplicativos"),
            self.text(
                "settings.appRail.description",
                "Ajuste a apresentação da navegação principal.",
            ),
            app_rail_state,
            div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(self.appearance_switch_row(
                    "settings-app-rail-labels",
                    self.text(
                        "settings.appRail.showLabels",
                        "Mostrar nomes de aplicativos",
                    ),
                    self.text(
                        "settings.appRail.showLabelsHelp",
                        "Exibe nomes localizados junto aos ícones.",
                    ),
                    show_labels,
                    AppearanceSettingsChange::AppRailShowLabels(!show_labels),
                    rail_labels_focus.clone(),
                    self.highlighted_setting == Some(AppearanceSearchTarget::RailLabels),
                    app_rail_state,
                    cx,
                ))
                .child(self.appearance_switch_row(
                    "settings-app-rail-auto-collapse",
                    self.text(
                        "settings.appRail.autoCollapse",
                        "Recolher automaticamente a barra de aplicativos",
                    ),
                    self.text(
                        "settings.appRail.autoCollapseHelp",
                        "Após selecionar um aplicativo, a barra volta à apresentação compacta.",
                    ),
                    auto_collapse,
                    AppearanceSettingsChange::AppRailAutoCollapse(!auto_collapse),
                    rail_auto_collapse_focus.clone(),
                    self.highlighted_setting == Some(AppearanceSearchTarget::RailAutoCollapse),
                    app_rail_state,
                    cx,
                )),
        );
        let app_rail_card = app_rail_card.when(
            !app_rail_state.is_disabled()
                && matches!(
                    self.highlighted_setting,
                    Some(
                        AppearanceSearchTarget::RailLabels
                            | AppearanceSearchTarget::RailAutoCollapse
                    )
                ),
            |card| card.border_1().border_color(rgb(palette.accent)),
        );

        let window_width = window.viewport_size().width / px(1.);
        let sidebar_width = (window_width * 0.29)
            .clamp(232., 400.)
            .min(window_width * 0.4);
        let header_height = px(54.);
        let selected_section = self.selected_section;
        let has_search_results = !search_results.is_empty();
        let mut search_results_panel = div()
            .id("settings-search-results")
            .mx(px(14.))
            .mb(px(8.))
            .max_h(px(220.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(2.))
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(palette.border))
            .bg(rgb(palette.section))
            .p(px(4.));
        for (target, label) in search_results {
            search_results_panel = search_results_panel.child(
                div()
                    .id(format!("settings-result-{target:?}"))
                    .h(px(32.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .rounded(px(4.))
                    .px(px(8.))
                    .text_size(px(12.))
                    .text_color(rgb(palette.text))
                    .text_ellipsis()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(palette.hover)))
                    .focus_visible(|style| style.border_1().border_color(rgb(palette.accent)))
                    .role(gpui::Role::ListBoxOption)
                    .tab_index(0)
                    .focusable()
                    .aria_label(label.clone())
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                        if event.keystroke.key == "enter" {
                            this.select_search_result(target, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_search_result(target, cx);
                    }))
                    .child(label),
            );
        }
        if !settings_search_query.trim().is_empty() && !has_search_results {
            search_results_panel = search_results_panel.child(
                div()
                    .px(px(8.))
                    .py(px(7.))
                    .text_size(px(11.))
                    .text_color(rgb(palette.secondary))
                    .child(self.text(
                        "settings.search.noResults",
                        "Nenhuma configuração encontrada",
                    )),
            );
        }
        let general_nav = SettingsNavigationItem::render(
            theme,
            palette,
            "settings-nav-general",
            self.text("settings.general", "Geral"),
            "Settings24Regular",
            selected_section == SettingsSection::General,
        )
        .mx(px(10.))
        .on_click(cx.listener(|this, _, _, cx| {
            this.selected_section = SettingsSection::General;
            this.locale_menu_open = false;
            this.theme_menu_open = false;
            cx.notify();
        }));
        let appearance_nav = SettingsNavigationItem::render(
            theme,
            palette,
            "settings-nav-appearance",
            self.text("settings.appearance", "Aparência"),
            "TextEditStyleRegular",
            selected_section == SettingsSection::Appearance,
        )
        .mx(px(10.))
        .mt(px(5.))
        .on_click(cx.listener(|this, _, _, cx| {
            this.selected_section = SettingsSection::Appearance;
            this.locale_menu_open = false;
            this.theme_menu_open = false;
            cx.notify();
        }));
        let devices_nav = SettingsNavigationItem::render(
            theme,
            palette,
            "settings-nav-devices",
            self.text("settings.devices.title", "Dispositivos"),
            "HeadsetRegular",
            selected_section == SettingsSection::Devices,
        )
        .mx(px(10.))
        .mt(px(5.))
        .on_click(cx.listener(|this, _, _, cx| {
            let changed = this.selected_section != SettingsSection::Devices;
            this.selected_section = SettingsSection::Devices;
            this.locale_menu_open = false;
            this.theme_menu_open = false;
            this.open_device_menu = None;
            if changed {
                this.emit_intent(SettingsIntent::DevicesSelected);
            }
            cx.notify();
        }));
        let sidebar = div()
            .w(px(sidebar_width))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(rgb(palette.border))
            .bg(rgb(palette.sidebar))
            .child(
                div()
                    .h(header_height)
                    .flex_none()
                    .relative()
                    .flex()
                    .items_center()
                    .px(px(24.))
                    .bg(rgb(palette.sidebar))
                    .text_size(px(18.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rgb(palette.text))
                    .child(self.text("settings.settings", "Configurações"))
                    .child(elevated_divider(
                        theme,
                        SurfaceEdge::Bottom,
                        SurfaceElevation::Subtle,
                        palette.border,
                        px(1.),
                        px(0.),
                    )),
            )
            .child(
                div()
                    .mx(px(14.))
                    .mt(px(14.))
                    .mb(px(8.))
                    .flex_none()
                    .child(settings_search_field),
            )
            .when(!settings_search_query.trim().is_empty(), |sidebar| {
                sidebar.child(search_results_panel)
            })
            .child(general_nav)
            .child(appearance_nav)
            .child(devices_nav);

        let general_page_header = div()
            .h(header_height)
            .flex_none()
            .relative()
            .flex()
            .items_center()
            .px(px(26.))
            .bg(rgb(palette.header))
            .text_size(px(18.))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(rgb(palette.text))
            .child(self.text("settings.general", "Geral"))
            .child(elevated_divider(
                theme,
                SurfaceEdge::Bottom,
                SurfaceElevation::Subtle,
                palette.border,
                px(1.),
                px(0.),
            ));

        let general_page_content = div()
            .id("settings-general-content")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::close_menus_outside))
            .child(
                div()
                    .w_full()
                    .max_w(px(1160.))
                    .mx_auto()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .px(px(24.))
                    .py(px(18.))
                    .when(!self.feedback.is_empty(), |body| {
                        body.child(
                            div()
                                .w_full()
                                .rounded(px(6.))
                                .bg(rgb(palette.input))
                                .px(px(12.))
                                .py(px(8.))
                                .text_size(px(12.))
                                .text_color(rgb(palette.text))
                                .child(self.feedback.clone()),
                        )
                    })
                    .child(system_card)
                    .child(content_windows)
                    .child(new_chats)
                    .child(meeting_card)
                    .child(language_region)
                    .child(timezone)
                    .child(translation)
                    .child(spellcheck)
                    .child(temporary_absence)
                    .child(keyboard_shortcuts)
                    .child(enter_space)
                    .child(menu_bar)
                    .child(screen_share)
                    .child(existing_preferences)
                    .child(self.notification_settings(cx)),
            );

        let appearance_page_header = div()
            .h(header_height)
            .flex_none()
            .relative()
            .flex()
            .items_center()
            .px(px(26.))
            .bg(rgb(palette.header))
            .text_size(px(18.))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(rgb(palette.text))
            .child(self.text("settings.appearance", "Aparência"))
            .child(elevated_divider(
                theme,
                SurfaceEdge::Bottom,
                SurfaceElevation::Subtle,
                palette.border,
                px(1.),
                px(0.),
            ));

        let appearance_page_content = div()
            .id("settings-appearance-content")
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .max_w(px(1160.))
            .mx_auto()
            .flex()
            .flex_col()
            .gap(px(12.))
            .px(px(24.))
            .py(px(18.))
            .overflow_y_scroll()
            .track_scroll(&self.appearance_scroll)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::close_menus_outside))
            .when(!self.feedback.is_empty(), |body| {
                body.child(
                    div()
                        .w_full()
                        .rounded(px(6.))
                        .bg(rgb(palette.input))
                        .px(px(12.))
                        .py(px(8.))
                        .text_size(px(12.))
                        .text_color(rgb(palette.text))
                        .child(self.feedback.clone()),
                )
            })
            .child(theme_card)
            .child(tone_card)
            .child(app_rail_card);

        let devices_page_header = div()
            .h(header_height)
            .flex_none()
            .relative()
            .flex()
            .items_center()
            .px(px(26.))
            .bg(rgb(palette.header))
            .text_size(px(18.))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(rgb(palette.text))
            .child(self.text("settings.devices.title", "Dispositivos"))
            .child(elevated_divider(
                theme,
                SurfaceEdge::Bottom,
                SurfaceElevation::Subtle,
                palette.border,
                px(1.),
                px(0.),
            ));
        let devices_page_content = self.render_device_settings(cx);

        let (page_header, page_content): (gpui::AnyElement, gpui::AnyElement) =
            if selected_section == SettingsSection::Devices {
                (
                    devices_page_header.into_any_element(),
                    devices_page_content.into_any_element(),
                )
            } else if selected_section == SettingsSection::Appearance {
                (
                    appearance_page_header.into_any_element(),
                    appearance_page_content.into_any_element(),
                )
            } else if self.absence.open {
                let (header, content) =
                    self.render_absence((window_width - sidebar_width - 82.).clamp(160., 650.), cx);
                (header.into_any_element(), content.into_any_element())
            } else {
                (
                    general_page_header.into_any_element(),
                    general_page_content.into_any_element(),
                )
            };

        let body = div()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(palette.background))
            .child(page_header)
            .child(page_content);

        div()
            .size_full()
            .id("settings-page")
            .flex()
            .bg(rgb(palette.background))
            .when(bottom_right_corner, |root| root.rounded_br(corner_radius))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::close_menus_outside))
            .child(sidebar)
            .child(body)
    }
}
