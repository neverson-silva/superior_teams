use crate::{
    Color,
    upstream::{self, UpstreamTheme},
};

/// The two published Fluent reference themes plus the four application themes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ThemeId {
    FluentDefaultLight,
    FluentDefaultDark,
    Light,
    #[default]
    Dark,
    Classic,
    HighContrast,
}

impl ThemeId {
    pub const ALL: [Self; 6] = [
        Self::FluentDefaultLight,
        Self::FluentDefaultDark,
        Self::Light,
        Self::Dark,
        Self::Classic,
        Self::HighContrast,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::FluentDefaultLight => "Fluent Light",
            Self::FluentDefaultDark => "Fluent Dark",
            Self::Light => "Light",
            Self::Dark => "Dark",
            Self::Classic => "Classic",
            Self::HighContrast => "High Contrast",
        }
    }

    pub const fn is_reference(self) -> bool {
        matches!(self, Self::FluentDefaultLight | Self::FluentDefaultDark)
    }

    pub const fn is_dark(self) -> bool {
        matches!(
            self,
            Self::FluentDefaultDark | Self::Dark | Self::HighContrast
        )
    }
}

/// Semantic alias layer used by GPUI components.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SemanticColors {
    pub background1: Color,
    pub background1_hover: Color,
    pub background1_pressed: Color,
    pub background1_selected: Color,
    pub background2: Color,
    pub background2_hover: Color,
    pub background2_pressed: Color,
    pub background3: Color,
    pub foreground1: Color,
    pub foreground2: Color,
    pub foreground3: Color,
    pub foreground_disabled: Color,
    pub stroke1: Color,
    pub stroke2: Color,
    pub stroke_accessible: Color,
    pub focus_stroke: Color,
    pub brand_background: Color,
    pub brand_background_hover: Color,
    pub brand_background_pressed: Color,
    pub brand_foreground: Color,
    pub foreground_on_brand: Color,
    pub subtle_hover: Color,
    pub subtle_pressed: Color,
    pub danger_foreground: Color,
    pub success_foreground: Color,
    pub warning_foreground: Color,
}

/// Product-scoped values with no direct Fluent alias in the app's visual model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProductTokens {
    pub conversation_surface: Color,
    pub conversation_selected: Color,
    pub unread_indicator: Color,
    pub incoming_message: Color,
    pub outgoing_message: Color,
    pub meeting_surface: Color,
    pub presence_online: Color,
    pub presence_busy: Color,
    pub presence_away: Color,
}

/// A fully resolved theme snapshot. Resolve once when the selected theme or
/// overrides change, then share this immutable value with views.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResolvedTheme {
    pub id: ThemeId,
    pub is_dark: bool,
    pub colors: SemanticColors,
    pub product: ProductTokens,
}

impl ResolvedTheme {
    pub fn background(&self) -> Color {
        self.colors.background1
    }
    pub fn foreground(&self) -> Color {
        self.colors.foreground1
    }
}

/// Explicit, typed theme customizations. Unknown names cannot silently become
/// colors, and component render paths do not parse token data.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThemeOverrides {
    pub background1: Option<Color>,
    pub background2: Option<Color>,
    pub foreground1: Option<Color>,
    pub foreground2: Option<Color>,
    pub stroke1: Option<Color>,
    pub focus_stroke: Option<Color>,
    pub brand_background: Option<Color>,
    pub brand_background_hover: Option<Color>,
    pub brand_foreground: Option<Color>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ThemeResolver;

impl ThemeResolver {
    pub fn resolve(self, id: ThemeId) -> ResolvedTheme {
        if id.is_reference() {
            let upstream_theme = match id {
                ThemeId::FluentDefaultLight => UpstreamTheme::WebLight,
                ThemeId::FluentDefaultDark => UpstreamTheme::WebDark,
                _ => unreachable!("only reference themes map to web exports"),
            };
            let colors = colors_from_upstream(upstream_theme);
            ResolvedTheme {
                id,
                is_dark: id.is_dark(),
                colors,
                product: product_from_semantic(colors),
            }
        } else {
            colors_from_product(id)
        }
    }

    pub fn resolve_with(self, id: ThemeId, overrides: ThemeOverrides) -> ResolvedTheme {
        let mut theme = self.resolve(id);
        let colors = &mut theme.colors;
        if let Some(value) = overrides.background1 {
            colors.background1 = value;
        }
        if let Some(value) = overrides.background2 {
            colors.background2 = value;
        }
        if let Some(value) = overrides.foreground1 {
            colors.foreground1 = value;
        }
        if let Some(value) = overrides.foreground2 {
            colors.foreground2 = value;
        }
        if let Some(value) = overrides.stroke1 {
            colors.stroke1 = value;
        }
        if let Some(value) = overrides.focus_stroke {
            colors.focus_stroke = value;
        }
        if let Some(value) = overrides.brand_background {
            colors.brand_background = value;
        }
        if let Some(value) = overrides.brand_background_hover {
            colors.brand_background_hover = value;
        }
        if let Some(value) = overrides.brand_foreground {
            colors.brand_foreground = value;
        }
        theme
    }
}

fn colors_from_upstream(theme: UpstreamTheme) -> SemanticColors {
    let color = |name| {
        let value = upstream::value(theme, name)
            .unwrap_or_else(|| panic!("pinned Fluent export is missing token {name}"));
        Color::parse_hex(value)
            .unwrap_or_else(|| panic!("pinned Fluent token {name} is not a hex color: {value}"))
    };
    SemanticColors {
        background1: color("colorNeutralBackground1"),
        background1_hover: color("colorNeutralBackground1Hover"),
        background1_pressed: color("colorNeutralBackground1Pressed"),
        background1_selected: color("colorNeutralBackground1Selected"),
        background2: color("colorNeutralBackground2"),
        background2_hover: color("colorNeutralBackground2Hover"),
        background2_pressed: color("colorNeutralBackground2Pressed"),
        background3: color("colorNeutralBackground3"),
        foreground1: color("colorNeutralForeground1"),
        foreground2: color("colorNeutralForeground2"),
        foreground3: color("colorNeutralForeground3"),
        foreground_disabled: color("colorNeutralForegroundDisabled"),
        stroke1: color("colorNeutralStroke1"),
        stroke2: color("colorNeutralStroke2"),
        stroke_accessible: color("colorNeutralStrokeAccessible"),
        focus_stroke: color("colorStrokeFocus2"),
        brand_background: color("colorBrandBackground"),
        brand_background_hover: color("colorBrandBackgroundHover"),
        brand_background_pressed: color("colorBrandBackgroundPressed"),
        brand_foreground: color("colorBrandForeground1"),
        foreground_on_brand: color("colorNeutralForegroundOnBrand"),
        subtle_hover: color("colorSubtleBackgroundHover"),
        subtle_pressed: color("colorSubtleBackgroundPressed"),
        danger_foreground: color("colorStatusDangerForeground1"),
        success_foreground: color("colorStatusSuccessForeground1"),
        warning_foreground: color("colorStatusWarningForeground1"),
    }
}

fn colors_from_product(id: ThemeId) -> ResolvedTheme {
    // Snapshot from the app's existing `theme-colors.json`. These local values
    // are deliberately kept separate from the official Fluent token exports.
    let palette = match id {
        ThemeId::Light => LegacyPalette::LIGHT,
        ThemeId::Dark => LegacyPalette::DARK,
        ThemeId::Classic => LegacyPalette::CLASSIC_LIGHT,
        ThemeId::HighContrast => LegacyPalette::HIGH_CONTRAST_DARK,
        _ => unreachable!("reference themes are resolved from upstream data"),
    };
    let colors = SemanticColors {
        background1: palette.background,
        background1_hover: palette.background_hover,
        background1_pressed: palette.background_pressed,
        background1_selected: palette.background_selected,
        background2: palette.surface,
        background2_hover: palette.surface_hover,
        background2_pressed: palette.surface_pressed,
        background3: palette.surface_raised,
        foreground1: palette.foreground,
        foreground2: palette.foreground_muted,
        foreground3: palette.foreground_subtle,
        foreground_disabled: palette.foreground_subtle,
        stroke1: palette.stroke,
        stroke2: palette.stroke,
        stroke_accessible: palette.foreground_muted,
        focus_stroke: palette.brand_foreground,
        brand_background: palette.brand,
        brand_background_hover: palette.brand_hover,
        brand_background_pressed: palette.brand_pressed,
        brand_foreground: palette.brand_foreground,
        foreground_on_brand: palette.foreground_on_brand,
        subtle_hover: palette.surface_hover,
        subtle_pressed: palette.surface_pressed,
        danger_foreground: palette.danger,
        success_foreground: palette.success,
        warning_foreground: palette.warning,
    };
    let product = ProductTokens {
        conversation_surface: palette.surface,
        conversation_selected: palette.selected,
        unread_indicator: palette.unread,
        incoming_message: palette.message_incoming,
        outgoing_message: palette.message_outgoing,
        meeting_surface: palette.meeting_surface,
        presence_online: palette.success,
        presence_busy: palette.danger,
        presence_away: palette.warning,
    };
    ResolvedTheme {
        id,
        is_dark: id.is_dark(),
        colors,
        product,
    }
}

fn product_from_semantic(colors: SemanticColors) -> ProductTokens {
    ProductTokens {
        conversation_surface: colors.background2,
        conversation_selected: colors.background1_selected,
        unread_indicator: colors.brand_background,
        incoming_message: colors.background2,
        outgoing_message: colors.brand_background,
        meeting_surface: colors.background1,
        presence_online: colors.success_foreground,
        presence_busy: colors.danger_foreground,
        presence_away: colors.warning_foreground,
    }
}

#[derive(Clone, Copy)]
struct LegacyPalette {
    background: Color,
    background_hover: Color,
    background_pressed: Color,
    background_selected: Color,
    surface: Color,
    surface_hover: Color,
    surface_pressed: Color,
    surface_raised: Color,
    foreground: Color,
    foreground_muted: Color,
    foreground_subtle: Color,
    foreground_on_brand: Color,
    stroke: Color,
    brand: Color,
    brand_hover: Color,
    brand_pressed: Color,
    brand_foreground: Color,
    danger: Color,
    success: Color,
    warning: Color,
    selected: Color,
    unread: Color,
    message_incoming: Color,
    message_outgoing: Color,
    meeting_surface: Color,
}

impl LegacyPalette {
    const DARK: Self = Self::new(
        0x131317, 0x242421, 0x1f1f1f, 0x29292e, 0x2c2b2e, 0x292929, 0x242424, 0x35353b, 0xe4e1e7,
        0xa4a2ae, 0x777784, 0xffffff, 0x383842, 0x5b5fc7, 0x6264a7, 0x4f52b2, 0xaeb0ff, 0xf26b78,
        0x35d07f, 0xf3b24d, 0x242424, 0x5451af, 0x292929, 0x2b2b40, 0x19191d,
    );
    const LIGHT: Self = Self::new(
        0xebebeb, 0xf5f5f5, 0xe5e5e5, 0xe8e8ec, 0xf5f5f5, 0xf0f0fa, 0xe9e9f2, 0xe5e2e1, 0x1f1f1f,
        0x5c5b66, 0x777684, 0xffffff, 0xd5d3d4, 0x5b5fc7, 0x6264a7, 0x4f52b2, 0x4246ad, 0xba1a1a,
        0x16834b, 0x996500, 0xe8e8ec, 0x5451af, 0xf0f0fa, 0xe4e5f0, 0xebebeb,
    );
    const CLASSIC_LIGHT: Self = Self::new(
        0xf3f3f3, 0xe8e8e8, 0xe0e0e0, 0xdcdcdc, 0xe8e8e8, 0xededed, 0xe2e2e2, 0xdedede, 0x1f1f1f,
        0x5c5b66, 0x777684, 0xffffff, 0xd5d3d4, 0x5b5fc7, 0x6264a7, 0x4f52b2, 0x4246ad, 0xba1a1a,
        0x16834b, 0x996500, 0xdcdcdc, 0x5451af, 0xffffff, 0xe5e5e5, 0xf3f3f3,
    );
    const HIGH_CONTRAST_DARK: Self = Self::new(
        0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0xffffff,
        0xffffff, 0xffffff, 0x000000, 0xffffff, 0xffff00, 0xffff00, 0xffff00, 0xffff00, 0xffffff,
        0xffffff, 0xffffff, 0x000000, 0xffff00, 0x000000, 0x000000, 0x000000,
    );

    #[allow(clippy::too_many_arguments)]
    const fn new(
        background: u32,
        background_hover: u32,
        background_pressed: u32,
        background_selected: u32,
        surface: u32,
        surface_hover: u32,
        surface_pressed: u32,
        surface_raised: u32,
        foreground: u32,
        foreground_muted: u32,
        foreground_subtle: u32,
        foreground_on_brand: u32,
        stroke: u32,
        brand: u32,
        brand_hover: u32,
        brand_pressed: u32,
        brand_foreground: u32,
        danger: u32,
        success: u32,
        warning: u32,
        selected: u32,
        unread: u32,
        message_incoming: u32,
        message_outgoing: u32,
        meeting_surface: u32,
    ) -> Self {
        Self {
            background: Color::rgb(background),
            background_hover: Color::rgb(background_hover),
            background_pressed: Color::rgb(background_pressed),
            background_selected: Color::rgb(background_selected),
            surface: Color::rgb(surface),
            surface_hover: Color::rgb(surface_hover),
            surface_pressed: Color::rgb(surface_pressed),
            surface_raised: Color::rgb(surface_raised),
            foreground: Color::rgb(foreground),
            foreground_muted: Color::rgb(foreground_muted),
            foreground_subtle: Color::rgb(foreground_subtle),
            foreground_on_brand: Color::rgb(foreground_on_brand),
            stroke: Color::rgb(stroke),
            brand: Color::rgb(brand),
            brand_hover: Color::rgb(brand_hover),
            brand_pressed: Color::rgb(brand_pressed),
            brand_foreground: Color::rgb(brand_foreground),
            danger: Color::rgb(danger),
            success: Color::rgb(success),
            warning: Color::rgb(warning),
            selected: Color::rgb(selected),
            unread: Color::rgb(unread),
            message_incoming: Color::rgb(message_incoming),
            message_outgoing: Color::rgb(message_outgoing),
            meeting_surface: Color::rgb(meeting_surface),
        }
    }
}
