/// Shared radius for transparent startup and authentication window surfaces.
pub(crate) const APP_WINDOW_CORNER_RADIUS_POINTS: f32 = 18.;

/// System-first UI font with explicit cross-platform fallbacks, matching the
/// app's CSS-style preference order. GPUI's `.SystemUIFont` resolves to the
/// native system UI face (including Apple's system font on macOS).
pub fn application_ui_font() -> gpui::Font {
    let mut font = gpui::font(".SystemUIFont");
    let fallback_families: &[&str] = if cfg!(target_os = "linux") {
        // Unix's default fallback order can pick monochrome Symbols glyphs
        // before Noto Color Emoji. Put the color font first for chat emoji.
        &[
            "Noto Color Emoji",
            "Segoe UI",
            "Apple Color Emoji",
            "Segoe UI Emoji",
            "Segoe UI Web",
            "sans-serif",
        ]
    } else {
        &[
            "Segoe UI",
            "Apple Color Emoji",
            "Segoe UI Emoji",
            "Segoe UI Web",
            "sans-serif",
        ]
    };
    font.fallbacks = Some(gpui::FontFallbacks::from_fonts(
        fallback_families
            .iter()
            .map(|family| (*family).to_owned())
            .collect(),
    ));
    font
}

/// Conversation typography stays scoped to the history, never the app chrome.
pub(crate) fn conversation_font_family() -> &'static str {
    if cfg!(target_os = "windows") {
        "Segoe UI"
    } else {
        ".SystemUIFont"
    }
}

/// GPUI's CoreGraphics backend dilates bright glyphs by up to four levels.
/// The native light face compensates that optical weight on macOS while rich
/// content keeps its explicit bold runs. Other backends use regular weight.
pub(crate) fn conversation_font_weight() -> gpui::FontWeight {
    if cfg!(target_os = "macos") {
        gpui::FontWeight(300.)
    } else {
        gpui::FontWeight::NORMAL
    }
}

/// Match the Teams system banner metrics without changing the app-wide font.
/// Teams uses Segoe UI in its Windows client; macOS has no native Segoe UI, so
/// use the installed Avenir Next face; its regular stroke density is closer to
/// the Teams reference than PT Sans Caption while staying within its measured
/// text width and height range.
pub fn other_device_call_banner_font() -> gpui::Font {
    let family = if cfg!(target_os = "macos") {
        "Avenir Next"
    } else if cfg!(target_os = "windows") {
        "Segoe UI"
    } else {
        ".SystemUIFont"
    };
    let mut font = gpui::font(family);
    font.fallbacks = Some(gpui::FontFallbacks::from_fonts(
        ["Segoe UI", "Arial", ".SystemUIFont"]
            .into_iter()
            .map(str::to_owned)
            .collect(),
    ));
    font
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeVariant {
    Dark,
    Light,
    Classic,
    HighContrast,
    System,
}

/// Logical-point tokens for the live meeting title bar and control strip.
/// GPUI applies the backing display scale automatically, so these values
/// must not be divided by `window.scale_factor()`.
pub(crate) mod meeting_layout {
    // Live meeting title bar
    pub const TITLEBAR_HEIGHT_POINTS: f32 = 30.;
    pub const TITLEBAR_PADDING_X_POINTS: f32 = 12.;
    pub const TITLEBAR_CONTENT_GAP_POINTS: f32 = 8.;
    pub const TITLEBAR_TITLE_FONT_SIZE_POINTS: f32 = 13.;
    pub const TITLEBAR_TITLE_LINE_HEIGHT_POINTS: f32 = 18.;
    pub const TITLEBAR_AVATAR_SIZE_POINTS: f32 = 24.;
    pub const TITLEBAR_MORE_BUTTON_SIZE_POINTS: f32 = 24.;
    pub const TITLEBAR_MORE_ICON_SIZE_POINTS: f32 = 18.;

    // Meeting control strip (toolbar)
    pub const TOOLBAR_HEIGHT_POINTS: f32 = 56.;
    // Linux meeting controls need a little more vertical room for the full
    // 48pt hit targets and their labels inside the client decorated window.
    pub const LINUX_TOOLBAR_HEIGHT_POINTS: f32 = 68.;
    pub const TOOLBAR_PADDING_X_POINTS: f32 = 12.;
    pub const TOOLBAR_GROUP_GAP_POINTS: f32 = 8.;
    pub const TOOLBAR_CONTROL_HEIGHT_POINTS: f32 = 48.;
    pub const TOOLBAR_CONTROL_GAP_POINTS: f32 = 2.;
    pub const TOOLBAR_ICON_SIZE_POINTS: f32 = 22.;
    pub const TOOLBAR_CHEVRON_WIDTH_POINTS: f32 = 18.;
    pub const TOOLBAR_CHEVRON_ICON_SIZE_POINTS: f32 = 15.;
    pub const TOOLBAR_STATUS_GROUP_GAP_POINTS: f32 = 6.;
    pub const TOOLBAR_STATUS_ICON_SIZE_POINTS: f32 = 15.5;
    pub const TOOLBAR_TIMER_FONT_SIZE_POINTS: f32 = 14.5;
    pub const TOOLBAR_TIMER_LINE_HEIGHT_POINTS: f32 = 18.;
    pub const TOOLBAR_TIMER_MIN_WIDTH_POINTS: f32 = 52.;
    pub const TOOLBAR_LABEL_SIZE_POINTS: f32 = 11.5;
    pub const TOOLBAR_LABEL_LINE_HEIGHT_POINTS: f32 = 14.;
    pub const TOOLBAR_VERTICAL_GAP_POINTS: f32 = 2.;
    pub const TOOLBAR_DIVIDER_HEIGHT_POINTS: f32 = 28.;
    pub const TOOLBAR_DIVIDER_MARGIN_X_POINTS: f32 = 6.;
    pub const TOOLBAR_LEAVE_BUTTON_WIDTH_POINTS: f32 = 52.;
}

/// Layout values shared by the conversation header, history and composer.
/// The rail follows the responsive thresholds in Qt's Theme.qml.
pub(crate) mod chat_layout {
    pub const HEADER_HEIGHT: f32 = 60.;
    pub const AVATAR_SIZE: f32 = 30.;
    pub const AVATAR_GUTTER: f32 = 9.;
    pub const COMPOSER_RADIUS: f32 = 6.;
    pub const COMPOSER_BOTTOM_MARGIN: f32 = 22.;
    pub const MESSAGE_WIDTH_RATIO: f32 = 0.89;
    pub const REACTION_OVERLAP: f32 = 5.;
    pub const COMPOSER_FONT_SIZE: f32 = 14.;
    pub const COMPOSER_MIN_LINE_HEIGHT: f32 = 20.;
    pub const COMPOSER_INPUT_PADDING_X: f32 = 13.;
    pub const COMPOSER_INPUT_PADDING_Y: f32 = 12.;
    pub const COMPOSER_MIN_INPUT_HEIGHT: f32 = 44.;
    pub const COMPOSER_ACTIONS_HEIGHT: f32 = 36.;
    pub const COMPOSER_MAX_WIDTH: f32 = 912.;
    pub const COMPOSER_ACTION_BUTTON_SIZE: f32 = 32.;
    pub const COMPOSER_ACTION_ICON_SIZE: f32 = 20.;
    pub const COMPOSER_DIVIDER_HEIGHT: f32 = 24.;
    pub const COMPOSER_MAX_INPUT_HEIGHT: f32 = 160.;
    pub const COMPOSER_FOCUS_HEIGHT: f32 = 2.;

    /// Width/height in logical points for a one-device-pixel hairline.
    pub fn physical_hairline(scale_factor: f32) -> f32 {
        1. / scale_factor.max(f32::EPSILON)
    }

    pub fn rail_inset(available_width: f32) -> f32 {
        let rail_width = available_width.min(1056.);
        let padding = if rail_width >= 672. {
            36.
        } else if rail_width >= 384. {
            32.
        } else {
            20.
        };
        (available_width - rail_width) / 2. + padding
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    pub variant: ThemeVariant,
    pub is_dark: bool,
    pub background: u32,
    pub surface: u32,
    pub surface2: u32,
    pub line: u32,
    pub text: u32,
    pub muted: u32,
    pub muted2: u32,
    pub brand: u32,
    pub brand_bright: u32,
    pub danger: u32,
    pub success: u32,
    pub warning: u32,
    transitioned_colors: Option<[u32; 6]>,
}

const TRANSITIONED_THEME_TOKENS: [&str; 6] = [
    "appBg",
    "chatList",
    "surface2",
    "appText",
    "muted",
    "messageOutgoing",
];

impl Theme {
    pub const fn dark() -> Self {
        Self::from_variant(ThemeVariant::Dark)
    }

    pub const fn from_variant(variant: ThemeVariant) -> Self {
        // `System` is initialized dark for compatibility with callers that do
        // not have a window yet. Shells should use `from_variant_for_appearance`
        // once GPUI exposes the window's current appearance.
        Self::from_variant_with_dark(
            variant,
            !matches!(variant, ThemeVariant::Light | ThemeVariant::Classic),
        )
    }

    /// Build the selected theme using the appearance reported by GPUI. This
    /// preserves `System` as the selected option while resolving its colors to
    /// the current operating-system light or dark appearance.
    pub fn from_variant_for_appearance(
        variant: ThemeVariant,
        appearance: gpui::WindowAppearance,
    ) -> Self {
        let is_dark = match variant {
            ThemeVariant::System => matches!(
                appearance,
                gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
            ),
            ThemeVariant::Dark | ThemeVariant::HighContrast => true,
            // Classic is its own light, neutral preset rather than an alias
            // for either the current dark theme or the standard light palette.
            ThemeVariant::Classic => false,
            ThemeVariant::Light => false,
        };
        Self::from_variant_with_dark(variant, is_dark)
    }

    const fn from_variant_with_dark(variant: ThemeVariant, is_dark: bool) -> Self {
        let high_contrast = matches!(variant, ThemeVariant::HighContrast);
        let classic = matches!(variant, ThemeVariant::Classic);

        let background = if high_contrast {
            if is_dark { 0x000000 } else { 0xffffff }
        } else if classic {
            if is_dark { 0x1b1b1b } else { 0xf3f3f3 }
        } else if is_dark {
            0x131317
        } else {
            0xebebeb
        };
        let surface = if high_contrast {
            background
        } else if classic {
            if is_dark { 0x303030 } else { 0xe8e8e8 }
        } else if is_dark {
            0x2c2b2e
        } else {
            0xf5f5f5
        };
        let surface2 = if high_contrast {
            background
        } else if classic {
            if is_dark { 0x292929 } else { 0xededed }
        } else if is_dark {
            0x29292e
        } else {
            0xf0f0fa
        };
        let line = if high_contrast {
            if is_dark { 0xffffff } else { 0x000000 }
        } else if is_dark {
            0x383842
        } else {
            0xd5d3d4
        };
        let text = if high_contrast {
            if is_dark { 0xffffff } else { 0x000000 }
        } else if is_dark {
            0xe4e1e7
        } else {
            0x1f1f1f
        };
        let muted = if high_contrast {
            text
        } else if is_dark {
            0xa4a2ae
        } else {
            0x5c5b66
        };
        let muted2 = if high_contrast { text } else { 0x777784 };
        let brand = if high_contrast {
            if is_dark { 0xffff00 } else { 0x0000aa }
        } else {
            0x5b5fc7
        };
        let brand_bright = if high_contrast {
            brand
        } else if is_dark {
            0xaeb0ff
        } else {
            0x4246ad
        };
        let danger = if high_contrast {
            text
        } else if is_dark {
            0xf26b78
        } else {
            0xba1a1a
        };
        let warning = if high_contrast {
            text
        } else if is_dark {
            0xf3b24d
        } else {
            0x996500
        };
        let success = if high_contrast {
            text
        } else if is_dark {
            0x6bbf86
        } else {
            0x237a3b
        };

        Self {
            variant,
            is_dark,
            background,
            surface,
            surface2,
            line,
            text,
            muted,
            muted2,
            brand,
            brand_bright,
            danger,
            success,
            warning,
            transitioned_colors: None,
        }
    }

    /// Preserve the selected variant while linearly blending the six colors
    /// animated by Qt's AppWindow. All other tokens come from `target`.
    pub fn interpolate_app_window_colors(from: Self, target: Self, progress: f32) -> Self {
        let progress = progress.clamp(0.0, 1.0);
        let colors = std::array::from_fn(|index| {
            let token = TRANSITIONED_THEME_TOKENS[index];
            interpolate_rgba(from.token_rgba(token), target.token_rgba(token), progress)
        });

        let mut theme = target;
        theme.transitioned_colors = Some(colors);
        theme.background = packed_rgb(colors[0]);
        theme.surface2 = packed_rgb(colors[2]);
        theme.text = packed_rgb(colors[3]);
        theme.muted = packed_rgb(colors[4]);
        theme
    }

    fn catalog_variant_name(&self) -> &'static str {
        match self.variant {
            ThemeVariant::Dark => "dark",
            ThemeVariant::System if self.is_dark => "dark",
            ThemeVariant::System => "light",
            ThemeVariant::Light => "light",
            ThemeVariant::Classic if self.is_dark => "classic_dark",
            ThemeVariant::Classic => "classic_light",
            ThemeVariant::HighContrast if self.is_dark => "high_contrast_dark",
            ThemeVariant::HighContrast => "high_contrast_light",
        }
    }

    fn token_rgba(&self, name: &str) -> u32 {
        if let (Some(index), Some(colors)) = (
            TRANSITIONED_THEME_TOKENS
                .iter()
                .position(|token| *token == name),
            self.transitioned_colors,
        ) {
            return colors[index];
        }

        let values = color_catalog()
            .get(self.catalog_variant_name())
            .and_then(|tokens| tokens.get(name))
            .and_then(serde_json::Value::as_array);
        let Some(values) = values else {
            return (self.text << 8) | 0xff;
        };
        let channel = |index| {
            values
                .get(index)
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(255)
                .min(255) as u32
        };
        let alpha = values
            .get(3)
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(1.0)
            .clamp(0.0, 1.0)
            .mul_add(255.0, 0.5) as u32;
        (channel(0) << 24) | (channel(1) << 16) | (channel(2) << 8) | alpha
    }

    /// Return any named color token copied from `qml/Theme.qml`, including
    /// alpha values used by overlays, shadows, and subtle status backgrounds.
    pub fn color(&self, name: &str) -> gpui::Rgba {
        gpui::rgba(self.token_rgba(name))
    }

    pub fn color_rgb(&self, name: &str) -> u32 {
        packed_rgb(self.token_rgba(name))
    }

    /// Deterministic, theme-aware colors used for generated user and team avatars.
    pub fn avatar_palette_color(&self, index: usize) -> u32 {
        const TOKENS: [&str; 8] = [
            "avatarPalette0",
            "avatarPalette1",
            "avatarPalette2",
            "avatarPalette3",
            "avatarPalette4",
            "avatarPalette5",
            "avatarPalette6",
            "avatarPalette7",
        ];
        self.color_rgb(TOKENS[index % TOKENS.len()])
    }

    /// Stable background and foreground pair for generated meeting avatars.
    pub fn meeting_avatar_palette(&self, index: usize) -> (u32, u32) {
        const BACKGROUNDS: [&str; 8] = [
            "meetingAvatarBackground0",
            "meetingAvatarBackground1",
            "meetingAvatarBackground2",
            "meetingAvatarBackground3",
            "meetingAvatarBackground4",
            "meetingAvatarBackground5",
            "meetingAvatarBackground6",
            "meetingAvatarBackground7",
        ];
        const FOREGROUNDS: [&str; 8] = [
            "meetingAvatarForeground0",
            "meetingAvatarForeground1",
            "meetingAvatarForeground2",
            "meetingAvatarForeground3",
            "meetingAvatarForeground4",
            "meetingAvatarForeground5",
            "meetingAvatarForeground6",
            "meetingAvatarForeground7",
        ];
        let index = index % BACKGROUNDS.len();
        (
            self.color_rgb(BACKGROUNDS[index]),
            self.color_rgb(FOREGROUNDS[index]),
        )
    }

    /// Surface shared by the chat list header, filters, and conversation rows.
    pub fn chat_list_surface_background(&self) -> gpui::Rgba {
        self.color("chatListBackground")
    }

    /// Dark contact shadow between adjacent horizontal chat surfaces.
    pub const fn chat_surface_recessed_divider(self) -> u32 {
        if self.is_dark && !matches!(self.variant, ThemeVariant::HighContrast) {
            0x0a0a0a
        } else {
            self.line
        }
    }

    /// Vertical boundary between the chat list and the conversation panel.
    pub const fn chat_panel_boundary(self) -> u32 {
        if self.is_dark && !matches!(self.variant, ThemeVariant::HighContrast) {
            0x3b393a
        } else {
            self.line
        }
    }

    pub fn app_chrome_background(&self, blurred: bool) -> gpui::Rgba {
        let mut color = gpui::rgb(self.color_rgb("appRailMaterial"));
        if blurred {
            color.a = 0.85;
        }
        color
    }

    /// Bot and rich-card message bubbles use the Teams dark card surface.
    /// Keep regular messages, light mode, and high-contrast themes on their
    /// existing semantic tokens.
    pub fn message_bubble_background_rgb(&self, outgoing: bool, rich_content: bool) -> u32 {
        if rich_content && self.is_dark && !matches!(self.variant, ThemeVariant::HighContrast) {
            0x333333
        } else {
            self.color_rgb(if outgoing {
                "messageOutgoing"
            } else {
                "messageIncoming"
            })
        }
    }

    /// Surface inside an Adaptive Card or another rich card.
    pub fn rich_card_background_rgb(&self) -> u32 {
        if self.is_dark && !matches!(self.variant, ThemeVariant::HighContrast) {
            0x333333
        } else {
            self.color_rgb("surface2")
        }
    }

    pub fn rich_card_action_background_rgb(&self) -> u32 {
        if self.is_dark && !matches!(self.variant, ThemeVariant::HighContrast) {
            0x292929
        } else {
            self.color_rgb("surface2")
        }
    }

    pub fn rich_card_action_hover_background_rgb(&self) -> u32 {
        if self.is_dark && !matches!(self.variant, ThemeVariant::HighContrast) {
            0x3d3d3d
        } else {
            self.color_rgb("surface3")
        }
    }

    pub fn rich_card_action_border_rgb(&self) -> u32 {
        if self.is_dark && !matches!(self.variant, ThemeVariant::HighContrast) {
            0x292929
        } else {
            self.line
        }
    }

    pub fn rich_card_action_text_rgb(&self) -> u32 {
        if self.is_dark && !matches!(self.variant, ThemeVariant::HighContrast) {
            0xffffff
        } else {
            self.text
        }
    }

    pub const fn call_popover_background(&self) -> u32 {
        if self.is_dark && !matches!(self.variant, ThemeVariant::HighContrast) {
            0x292929
        } else {
            self.surface2
        }
    }

    /// Semantic colors for the live meeting chrome, kept here so the exact
    /// reference palette is not duplicated across meeting elements.
    pub const fn meeting_titlebar_background(self) -> u32 {
        if matches!(self.variant, ThemeVariant::HighContrast) {
            if self.is_dark { 0x000000 } else { 0xffffff }
        } else if self.is_dark {
            0x0a0a0a
        } else {
            0xf5f5f5
        }
    }

    /// Title surface for scheduled-meeting chats, matching the Teams dark
    /// conversation header while preserving light and high-contrast themes.
    pub const fn meeting_chat_header_background(self) -> u32 {
        if matches!(self.variant, ThemeVariant::HighContrast) {
            if self.is_dark { 0x000000 } else { 0xffffff }
        } else if self.is_dark {
            0x2f2f4a
        } else {
            self.surface
        }
    }

    pub const fn meeting_toolbar_background(self) -> u32 {
        if matches!(self.variant, ThemeVariant::HighContrast) {
            if self.is_dark { 0x000000 } else { 0xffffff }
        } else if self.is_dark {
            0x292929
        } else if matches!(self.variant, ThemeVariant::Classic) {
            0xe8e8e8
        } else {
            0xf2f2f2
        }
    }

    pub const fn meeting_content_background(self) -> u32 {
        if matches!(self.variant, ThemeVariant::HighContrast) {
            if self.is_dark { 0x000000 } else { 0xffffff }
        } else if self.is_dark {
            if matches!(self.variant, ThemeVariant::Classic) {
                0x1b1b1b
            } else {
                0x1f1f1f
            }
        } else {
            0xf7f7f7
        }
    }

    pub const fn meeting_participants_panel_background(self) -> u32 {
        if matches!(self.variant, ThemeVariant::HighContrast) {
            if self.is_dark { 0x000000 } else { 0xffffff }
        } else if self.is_dark {
            0x1f1f1f
        } else {
            self.surface
        }
    }

    pub const fn meeting_participants_input_background(self) -> u32 {
        if matches!(self.variant, ThemeVariant::HighContrast) {
            if self.is_dark { 0x000000 } else { 0xffffff }
        } else if self.is_dark {
            0x292929
        } else {
            self.surface2
        }
    }

    pub const fn meeting_active_accent(self) -> u32 {
        if matches!(self.variant, ThemeVariant::HighContrast) {
            self.brand
        } else if self.is_dark {
            0x7f85f5
        } else {
            self.brand
        }
    }

    pub const fn meeting_secondary_text(self) -> u32 {
        if matches!(self.variant, ThemeVariant::HighContrast) {
            if self.is_dark { 0xffffff } else { 0x000000 }
        } else if self.is_dark {
            0xc7c7c7
        } else {
            self.muted
        }
    }

    pub const fn meeting_participant_tile_start(self) -> u32 {
        if self.is_dark && !matches!(self.variant, ThemeVariant::HighContrast) {
            0x2b2727
        } else {
            self.meeting_content_background()
        }
    }

    pub const fn meeting_participant_tile_end(self) -> u32 {
        if self.is_dark && !matches!(self.variant, ThemeVariant::HighContrast) {
            0x202126
        } else {
            self.meeting_content_background()
        }
    }

    pub const fn meeting_lobby_card_background(self) -> u32 {
        if matches!(self.variant, ThemeVariant::HighContrast) {
            self.surface
        } else if self.is_dark {
            0x252525
        } else {
            self.surface
        }
    }

    pub const fn meeting_lobby_card_border(self) -> u32 {
        if matches!(self.variant, ThemeVariant::HighContrast) {
            self.line
        } else if self.is_dark {
            0x404040
        } else {
            self.line
        }
    }

    pub const fn meeting_lobby_primary_action(self) -> u32 {
        if matches!(self.variant, ThemeVariant::HighContrast) {
            self.brand
        } else if self.is_dark {
            0x514fac
        } else {
            self.brand
        }
    }

    pub const fn meeting_lobby_link(self) -> u32 {
        if self.is_dark && !matches!(self.variant, ThemeVariant::HighContrast) {
            0x9597ff
        } else {
            self.brand_bright
        }
    }

    pub const fn meeting_toolbar_divider(self) -> u32 {
        if matches!(self.variant, ThemeVariant::HighContrast) {
            if self.is_dark { 0xffffff } else { 0x000000 }
        } else if self.is_dark {
            0x454545
        } else {
            0xd5d3d4
        }
    }

    pub const fn meeting_primary_text(self) -> u32 {
        if matches!(self.variant, ThemeVariant::HighContrast) {
            if self.is_dark { 0xffffff } else { 0x000000 }
        } else if self.is_dark {
            0xf5f5f5
        } else {
            0x1f1f1f
        }
    }

    pub const fn meeting_speaking_border(self) -> u32 {
        if matches!(self.variant, ThemeVariant::HighContrast) {
            self.brand
        } else if self.is_dark {
            0x8587ed
        } else {
            0x5356bb
        }
    }

    pub const fn meeting_control_hover(self) -> u32 {
        if matches!(self.variant, ThemeVariant::HighContrast) {
            if self.is_dark { 0x303030 } else { 0xe8e8e8 }
        } else if self.is_dark {
            0x383838
        } else {
            0xe8e8e8
        }
    }

    pub const fn meeting_leave_main_hover(self) -> u32 {
        if matches!(self.variant, ThemeVariant::HighContrast) {
            self.meeting_control_hover()
        } else if self.is_dark {
            0x411200
        } else {
            0xfce8e6
        }
    }
}

fn packed_rgb(rgba: u32) -> u32 {
    (rgba >> 8) & 0x00ff_ffff
}

fn interpolate_rgba(from: u32, to: u32, progress: f32) -> u32 {
    let channel = |shift| {
        let from = ((from >> shift) & 0xffu32) as f32;
        let to = ((to >> shift) & 0xffu32) as f32;
        (from + ((to - from) * progress)).round() as u32
    };
    (channel(24) << 24) | (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

fn color_catalog() -> &'static serde_json::Value {
    use std::sync::OnceLock;

    static CATALOG: OnceLock<serde_json::Value> = OnceLock::new();
    CATALOG.get_or_init(|| {
        serde_json::from_str(include_str!("../../assets/theme-colors.json"))
            .expect("the converted Qt theme tokens must be valid JSON")
    })
}

#[cfg(test)]
mod message_background_tests {
    use super::{Theme, ThemeVariant};

    #[test]
    fn dark_bot_and_rich_card_surfaces_use_333333() {
        let theme = Theme::dark();

        assert_eq!(theme.message_bubble_background_rgb(false, true), 0x333333);
        assert_eq!(theme.rich_card_background_rgb(), 0x333333);
        assert_ne!(theme.message_bubble_background_rgb(false, false), 0x333333);
    }

    #[test]
    fn light_and_high_contrast_keep_their_accessible_theme_surfaces() {
        let light = Theme::from_variant(ThemeVariant::Light);
        assert_eq!(
            light.message_bubble_background_rgb(false, true),
            light.color_rgb("messageIncoming")
        );
        assert_eq!(
            light.rich_card_background_rgb(),
            light.color_rgb("surface2")
        );

        let high_contrast = Theme::from_variant(ThemeVariant::HighContrast);
        assert_eq!(
            high_contrast.message_bubble_background_rgb(false, true),
            high_contrast.color_rgb("messageIncoming")
        );
        assert_eq!(
            high_contrast.rich_card_background_rgb(),
            high_contrast.color_rgb("surface2")
        );
    }
}

#[cfg(test)]
mod meeting_speaking_token_tests {
    use super::{Theme, ThemeVariant};

    #[test]
    fn speaking_border_uses_meeting_color_and_respects_high_contrast() {
        assert_eq!(Theme::dark().meeting_speaking_border(), 0x8587ed);
        assert_eq!(
            Theme::from_variant(ThemeVariant::HighContrast).meeting_speaking_border(),
            Theme::from_variant(ThemeVariant::HighContrast).brand
        );
        assert_ne!(
            Theme::from_variant(ThemeVariant::Light).meeting_speaking_border(),
            Theme::from_variant(ThemeVariant::Light).line
        );
    }
}

#[cfg(test)]
mod appearance_theme_tests {
    use super::{Theme, ThemeVariant};

    #[test]
    fn classic_is_a_distinct_preset_from_standard_light() {
        let light = Theme::from_variant(ThemeVariant::Light);
        let classic = Theme::from_variant(ThemeVariant::Classic);

        assert_ne!(light.color_rgb("appBg"), classic.color_rgb("appBg"));
        assert_ne!(light.color_rgb("surface0"), classic.color_rgb("surface0"));
        assert_ne!(light.color_rgb("chatList"), classic.color_rgb("chatList"));
        assert!(!classic.is_dark);
    }

    #[test]
    fn high_contrast_text_and_controls_meet_wcag_contrast_for_large_surfaces() {
        for variant in [ThemeVariant::HighContrast] {
            let theme = Theme::from_variant(variant);
            for surface in [
                "appBg",
                "surface0",
                "surface2",
                "searchInputBackground",
                "modalSurface",
            ] {
                let background = theme.color_rgb(surface);
                assert!(contrast_ratio(theme.text, background) >= 4.5, "{surface}");
                assert!(contrast_ratio(theme.muted, background) >= 4.5, "{surface}");
            }
            assert!(contrast_ratio(theme.brand, theme.background) >= 4.5);
        }
    }

    fn contrast_ratio(foreground: u32, background: u32) -> f32 {
        fn luminance(color: u32) -> f32 {
            let channel = |shift: u32| {
                let value = ((color >> shift) & 0xffu32) as f32 / 255.0;
                if value <= 0.04045 {
                    value / 12.92
                } else {
                    ((value + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
        }

        let foreground = luminance(foreground);
        let background = luminance(background);
        (foreground.max(background) + 0.05) / (foreground.min(background) + 0.05)
    }
}
