//! Typed, local appearance preferences for the Superior Teams client.
//!
//! Theme and app-rail choices are device preferences. Emoji skin tone is a
//! local presentation preference for the active account profile; no Microsoft
//! profile or Graph property represents it.

use serde::{Deserialize, Serialize};

pub const APPEARANCE_SETTINGS_SCHEMA_VERSION: u16 = 1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
    Classic,
    HighContrast,
}

impl ThemePreference {
    pub fn from_legacy_code(value: Option<&str>) -> Self {
        match value {
            Some("light") => Self::Light,
            Some("dark") => Self::Dark,
            Some("classic") => Self::Classic,
            Some("highContrast" | "high_contrast") => Self::HighContrast,
            Some("system") => Self::System,
            _ => Self::System,
        }
    }

    pub const fn code(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
            Self::Classic => "classic",
            Self::HighContrast => "highContrast",
        }
    }

    pub const fn variant(self) -> ResolvedTheme {
        match self {
            Self::System => ResolvedTheme::Dark,
            Self::Light => ResolvedTheme::Light,
            Self::Dark => ResolvedTheme::Dark,
            Self::Classic => ResolvedTheme::Classic,
            Self::HighContrast => ResolvedTheme::HighContrast,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SystemAppearance {
    Light,
    #[default]
    Dark,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResolvedTheme {
    Light,
    Dark,
    Classic,
    HighContrast,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WindowThemeOverride {
    #[default]
    None,
    Meeting,
}

impl ThemePreference {
    pub const fn resolve(
        self,
        system: SystemAppearance,
        meeting_dark: bool,
        window: WindowThemeOverride,
    ) -> ResolvedTheme {
        // Accessibility always wins over contextual dark-mode preferences.
        if matches!(self, Self::HighContrast) {
            return ResolvedTheme::HighContrast;
        }
        if meeting_dark && matches!(window, WindowThemeOverride::Meeting) {
            return ResolvedTheme::Dark;
        }
        match self {
            Self::System => match system {
                SystemAppearance::Light => ResolvedTheme::Light,
                SystemAppearance::Dark | SystemAppearance::Unavailable => ResolvedTheme::Dark,
            },
            Self::Light => ResolvedTheme::Light,
            Self::Dark => ResolvedTheme::Dark,
            Self::Classic => ResolvedTheme::Classic,
            Self::HighContrast => ResolvedTheme::HighContrast,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmojiSkinTone {
    #[default]
    Default,
    Light,
    MediumLight,
    Medium,
    MediumDark,
    Dark,
}

impl EmojiSkinTone {
    pub const fn unicode_modifier(self) -> Option<char> {
        match self {
            Self::Default => None,
            Self::Light => Some('\u{1f3fb}'),
            Self::MediumLight => Some('\u{1f3fc}'),
            Self::Medium => Some('\u{1f3fd}'),
            Self::MediumDark => Some('\u{1f3fe}'),
            Self::Dark => Some('\u{1f3ff}'),
        }
    }

    pub const fn catalog_index(self) -> u8 {
        match self {
            Self::Default => 0,
            Self::Light => 1,
            Self::MediumLight => 2,
            Self::Medium => 3,
            Self::MediumDark => 4,
            Self::Dark => 5,
        }
    }

    pub const fn to_unicode_skin_tone(self) -> emojis::SkinTone {
        match self {
            Self::Default => emojis::SkinTone::Default,
            Self::Light => emojis::SkinTone::Light,
            Self::MediumLight => emojis::SkinTone::MediumLight,
            Self::Medium => emojis::SkinTone::Medium,
            Self::MediumDark => emojis::SkinTone::MediumDark,
            Self::Dark => emojis::SkinTone::Dark,
        }
    }
}

/// Static emoji catalog lookup and Unicode 17 modifier-base handling are
/// provided by `emojis`; this leaves ZWJ and multi-person sequences intact.
pub fn apply_default_skin_tone(glyph: &str, tone: EmojiSkinTone) -> String {
    if tone == EmojiSkinTone::Default {
        return glyph.to_owned();
    }
    let Some(emoji) = emojis::get(glyph) else {
        return glyph.to_owned();
    };
    match emoji.skin_tone() {
        // A picker entry may already encode an explicit choice. Preserve it.
        Some(current) if current != emojis::SkinTone::Default => glyph.to_owned(),
        Some(_) => emoji
            .with_skin_tone(tone.to_unicode_skin_tone())
            .map(|variant| variant.as_str().to_owned())
            .unwrap_or_else(|| glyph.to_owned()),
        None => glyph.to_owned(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AppearanceSettings {
    pub schema_version: u16,
    pub theme: ThemePreference,
    pub always_dark_meetings: bool,
    pub incoming_call_glass: bool,
    pub emoji_skin_tone: EmojiSkinTone,
    pub app_rail_show_labels: bool,
    pub app_rail_auto_collapse: bool,
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            schema_version: APPEARANCE_SETTINGS_SCHEMA_VERSION,
            theme: ThemePreference::System,
            always_dark_meetings: false,
            incoming_call_glass: true,
            emoji_skin_tone: EmojiSkinTone::Default,
            app_rail_show_labels: false,
            app_rail_auto_collapse: false,
        }
    }
}

impl AppearanceSettings {
    pub fn migrate(mut self) -> Self {
        self.schema_version = APPEARANCE_SETTINGS_SCHEMA_VERSION;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppearanceSettingsChange {
    Theme(ThemePreference),
    AlwaysDarkMeetings(bool),
    IncomingCallGlass(bool),
    EmojiSkinTone(EmojiSkinTone),
    AppRailShowLabels(bool),
    AppRailAutoCollapse(bool),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_resolution_uses_system_and_manual_preferences() {
        assert_eq!(
            ThemePreference::System.resolve(
                SystemAppearance::Light,
                false,
                WindowThemeOverride::None
            ),
            ResolvedTheme::Light
        );
        assert_eq!(
            ThemePreference::System.resolve(
                SystemAppearance::Dark,
                false,
                WindowThemeOverride::None
            ),
            ResolvedTheme::Dark
        );
        assert_eq!(
            ThemePreference::Light.resolve(
                SystemAppearance::Dark,
                false,
                WindowThemeOverride::None
            ),
            ResolvedTheme::Light
        );
        assert_eq!(
            ThemePreference::Dark.resolve(
                SystemAppearance::Light,
                false,
                WindowThemeOverride::None
            ),
            ResolvedTheme::Dark
        );
        assert_eq!(
            ThemePreference::Classic.resolve(
                SystemAppearance::Dark,
                false,
                WindowThemeOverride::None
            ),
            ResolvedTheme::Classic
        );
        assert_eq!(
            ThemePreference::HighContrast.resolve(
                SystemAppearance::Light,
                false,
                WindowThemeOverride::None
            ),
            ResolvedTheme::HighContrast
        );
    }

    #[test]
    fn high_contrast_precedes_dark_meeting_override() {
        assert_eq!(
            ThemePreference::HighContrast.resolve(
                SystemAppearance::Light,
                true,
                WindowThemeOverride::Meeting
            ),
            ResolvedTheme::HighContrast
        );
        assert_eq!(
            ThemePreference::Light.resolve(
                SystemAppearance::Light,
                true,
                WindowThemeOverride::Meeting
            ),
            ResolvedTheme::Dark
        );
        assert_eq!(
            ThemePreference::Light.resolve(
                SystemAppearance::Light,
                true,
                WindowThemeOverride::None
            ),
            ResolvedTheme::Light
        );
    }

    #[test]
    fn theme_resolution_matrix_covers_every_preference_and_context() {
        let preferences = [
            ThemePreference::System,
            ThemePreference::Light,
            ThemePreference::Dark,
            ThemePreference::Classic,
            ThemePreference::HighContrast,
        ];
        let appearances = [
            SystemAppearance::Light,
            SystemAppearance::Dark,
            SystemAppearance::Unavailable,
        ];
        let overrides = [WindowThemeOverride::None, WindowThemeOverride::Meeting];
        for preference in preferences {
            for appearance in appearances {
                for meeting_dark in [false, true] {
                    for window in overrides {
                        let expected = if preference == ThemePreference::HighContrast {
                            ResolvedTheme::HighContrast
                        } else if meeting_dark && window == WindowThemeOverride::Meeting {
                            ResolvedTheme::Dark
                        } else {
                            match preference {
                                ThemePreference::System => match appearance {
                                    SystemAppearance::Light => ResolvedTheme::Light,
                                    SystemAppearance::Dark | SystemAppearance::Unavailable => {
                                        ResolvedTheme::Dark
                                    }
                                },
                                ThemePreference::Light => ResolvedTheme::Light,
                                ThemePreference::Dark => ResolvedTheme::Dark,
                                ThemePreference::Classic => ResolvedTheme::Classic,
                                ThemePreference::HighContrast => ResolvedTheme::HighContrast,
                            }
                        };
                        assert_eq!(
                            preference.resolve(appearance, meeting_dark, window),
                            expected,
                            "{preference:?}, {appearance:?}, meeting={meeting_dark}, {window:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn modifiers_are_applied_only_to_supported_unmodified_emoji() {
        assert_eq!(apply_default_skin_tone("👍", EmojiSkinTone::Light), "👍🏻");
        assert_eq!(apply_default_skin_tone("👍", EmojiSkinTone::Medium), "👍🏽");
        assert_eq!(apply_default_skin_tone("😀", EmojiSkinTone::Dark), "😀");
        assert_eq!(apply_default_skin_tone("👍🏻", EmojiSkinTone::Dark), "👍🏻");
        assert_eq!(apply_default_skin_tone("👩‍❤️‍👨", EmojiSkinTone::Medium), "👩🏽‍❤️‍👨🏽");
    }
}
