use gpui::{BoxShadow, FontWeight, Hsla, px};

use crate::{Color, ResolvedTheme};

/// Fluent's cross-axis spacing scale, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spacing;

impl Spacing {
    pub const NONE: f32 = 0.0;
    pub const XXS: f32 = 2.0;
    pub const XS: f32 = 4.0;
    pub const S_NUDGE: f32 = 6.0;
    pub const SMALL: f32 = 8.0;
    pub const M_NUDGE: f32 = 10.0;
    pub const MEDIUM: f32 = 12.0;
    pub const LARGE: f32 = 16.0;
    pub const XL: f32 = 20.0;
    pub const XXL: f32 = 24.0;
    pub const XXXL: f32 = 32.0;
}

/// Fluent's common corner radii, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Radius;

impl Radius {
    pub const NONE: f32 = 0.0;
    pub const SMALL: f32 = 2.0;
    pub const MEDIUM: f32 = 4.0;
    pub const LARGE: f32 = 6.0;
    pub const XL: f32 = 8.0;
    pub const XXL: f32 = 12.0;
    pub const XXXL: f32 = 16.0;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextRole {
    Caption,
    Body,
    BodyStrong,
    Subtitle,
    Title,
    Display,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextMetrics {
    pub size: f32,
    pub line_height: f32,
    pub weight: f32,
}

impl TextRole {
    pub const fn metrics(self) -> TextMetrics {
        match self {
            Self::Caption => TextMetrics {
                size: 12.0,
                line_height: 16.0,
                weight: 400.0,
            },
            Self::Body => TextMetrics {
                size: 14.0,
                line_height: 20.0,
                weight: 400.0,
            },
            Self::BodyStrong => TextMetrics {
                size: 14.0,
                line_height: 20.0,
                weight: 600.0,
            },
            Self::Subtitle => TextMetrics {
                size: 20.0,
                line_height: 28.0,
                weight: 600.0,
            },
            Self::Title => TextMetrics {
                size: 28.0,
                line_height: 36.0,
                weight: 600.0,
            },
            Self::Display => TextMetrics {
                size: 40.0,
                line_height: 52.0,
                weight: 600.0,
            },
        }
    }

    pub const fn gpui_weight(self) -> FontWeight {
        FontWeight(self.metrics().weight)
    }
}

/// Resolve a system-first UI font name with legal platform fallbacks.
pub const fn font_family() -> &'static str {
    if cfg!(target_os = "windows") {
        "Segoe UI"
    } else {
        ".SystemUIFont"
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Elevation {
    None,
    Level2,
    Level4,
    Level8,
    Level16,
    Level28,
    Level64,
}

impl Elevation {
    /// Creates the two Fluent shadow layers using the selected theme's opacity.
    /// The blur and offset match the frozen `shadow*` token descriptors.
    pub fn gpui_shadows(self, theme: &ResolvedTheme) -> Vec<BoxShadow> {
        let (ambient_blur, key_y, key_blur) = match self {
            Self::None => return Vec::new(),
            Self::Level2 => (2.0, 1.0, 2.0),
            Self::Level4 => (2.0, 2.0, 4.0),
            Self::Level8 => (2.0, 4.0, 8.0),
            Self::Level16 => (2.0, 8.0, 16.0),
            Self::Level28 => (8.0, 14.0, 28.0),
            Self::Level64 => (8.0, 32.0, 64.0),
        };
        let (ambient_alpha, key_alpha) = if theme.is_dark {
            (0.24, 0.28)
        } else {
            (0.12, 0.14)
        };
        let black = Color::rgb(0x000000);
        let rgba_to_hsla = |alpha: f32| -> Hsla { black.to_gpui().alpha(alpha).into() };
        vec![
            BoxShadow::new(px(0.0), px(0.0), rgba_to_hsla(ambient_alpha))
                .blur_radius(px(ambient_blur)),
            BoxShadow::new(px(0.0), px(key_y), rgba_to_hsla(key_alpha)).blur_radius(px(key_blur)),
        ]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Motion;

impl Motion {
    pub const ULTRA_FAST_MS: u64 = 50;
    pub const FASTER_MS: u64 = 100;
    pub const FAST_MS: u64 = 150;
    pub const NORMAL_MS: u64 = 200;
    pub const GENTLE_MS: u64 = 250;
    pub const SLOW_MS: u64 = 300;
}
