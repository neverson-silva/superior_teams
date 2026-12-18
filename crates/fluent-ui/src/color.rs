use gpui::Rgba;

/// An 8-bit sRGB color, stored as RGBA and independent of GPUI's renderer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Color(u32);

impl Color {
    pub const TRANSPARENT: Self = Self(0x0000_0000);

    /// Builds an opaque color from `0xRRGGBB`.
    pub const fn rgb(hex: u32) -> Self {
        Self((hex << 8) | 0xff)
    }

    /// Builds a color from `0xRRGGBBAA`.
    pub const fn rgba(hex: u32) -> Self {
        Self(hex)
    }

    /// Parses Fluent's generated six or eight digit hexadecimal colors.
    pub fn parse_hex(value: &str) -> Option<Self> {
        let digits = value.strip_prefix('#')?;
        match digits.len() {
            6 => u32::from_str_radix(digits, 16).ok().map(Self::rgb),
            8 => u32::from_str_radix(digits, 16).ok().map(Self::rgba),
            _ => None,
        }
    }

    /// Parses Fluent token values in either hexadecimal or CSS rgba form.
    pub fn parse_css(value: &str) -> Option<Self> {
        if let Some(color) = Self::parse_hex(value) {
            return Some(color);
        }
        let value = value.trim();
        let inner = value
            .strip_prefix("rgba(")
            .or_else(|| value.strip_prefix("rgb("))?
            .strip_suffix(')')?;
        let mut channels = inner.split(',').map(str::trim);
        let red = channels.next()?.parse::<u8>().ok()?;
        let green = channels.next()?.parse::<u8>().ok()?;
        let blue = channels.next()?.parse::<u8>().ok()?;
        let alpha = channels
            .next()
            .map(|alpha| {
                let alpha = alpha.strip_suffix('%').map_or_else(
                    || alpha.parse::<f32>().ok(),
                    |percentage| percentage.parse::<f32>().ok().map(|value| value / 100.0),
                )?;
                Some((alpha.clamp(0.0, 1.0) * 255.0).round() as u8)
            })
            .unwrap_or(Some(255))?;
        if channels.next().is_some() {
            return None;
        }
        Some(Self::rgba(
            ((red as u32) << 24) | ((green as u32) << 16) | ((blue as u32) << 8) | alpha as u32,
        ))
    }

    pub const fn with_alpha(self, alpha: u8) -> Self {
        Self((self.0 & 0xffff_ff00) | alpha as u32)
    }

    pub const fn as_rgba_hex(self) -> u32 {
        self.0
    }

    pub const fn red(self) -> u8 {
        (self.0 >> 24) as u8
    }

    pub const fn green(self) -> u8 {
        (self.0 >> 16) as u8
    }

    pub const fn blue(self) -> u8 {
        (self.0 >> 8) as u8
    }

    pub const fn alpha(self) -> u8 {
        self.0 as u8
    }

    /// Converts the token to the color type accepted by GPUI styles.
    pub fn to_gpui(self) -> Rgba {
        gpui::rgba(self.0)
    }

    /// Returns WCAG relative luminance for contrast checks and diagnostics.
    pub fn relative_luminance(self) -> f32 {
        fn linear(channel: u8) -> f32 {
            let srgb = channel as f32 / 255.0;
            if srgb <= 0.04045 {
                srgb / 12.92
            } else {
                ((srgb + 0.055) / 1.055).powf(2.4)
            }
        }

        0.2126 * linear(self.red()) + 0.7152 * linear(self.green()) + 0.0722 * linear(self.blue())
    }

    pub fn contrast_ratio(self, other: Self) -> f32 {
        let left = self.relative_luminance();
        let right = other.relative_luminance();
        (left.max(right) + 0.05) / (left.min(right) + 0.05)
    }
}
