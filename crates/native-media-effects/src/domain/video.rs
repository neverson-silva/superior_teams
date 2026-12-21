//! Domain models and validation rules for real-time video effects.

use std::{path::PathBuf, sync::Arc};

use crate::domain::errors::EffectsError;

/// Background blur strength.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BlurIntensity {
    #[default]
    Off,
    Low,
    Medium,
    High,
}

impl BlurIntensity {
    /// Blur radius in pixels at 1080p reference resolution.
    pub fn radius_px(self) -> u32 {
        match self {
            Self::Off => 0,
            Self::Low => 5,
            Self::Medium => 11,
            Self::High => 19,
        }
    }

    /// Standard Gaussian sigma combined from the legacy blur passes for the
    /// current frame width. The 640px reference keeps low-resolution previews
    /// from becoming overly soft while preserving the existing strength on HD
    /// camera frames.
    pub fn sigma_px(self, frame_width: u32) -> f32 {
        let scale = (frame_width as f32 / 640.0).clamp(0.5, 2.5);
        match self {
            Self::Off => 0.0,
            Self::Low => (3.0 * scale).clamp(1.5, 5.0),
            Self::Medium => {
                let first = (4.0 * scale).clamp(2.0, 6.5);
                let second = (4.5 * scale).clamp(2.0, 6.5);
                let stride = if frame_width >= 960 { 2.0 } else { 1.0 };
                (first * first + (second * stride) * (second * stride)).sqrt()
            }
            Self::High => {
                let first = (5.5 * scale).clamp(2.5, 8.5);
                let second = (6.5 * scale).clamp(2.5, 8.5);
                let stride = if frame_width >= 960 { 2.0 } else { 1.0 };
                (first * first + (second * stride) * (second * stride)).sqrt()
            }
        }
    }
}

/// Virtual background mode.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum BackgroundMode {
    #[default]
    None,
    Blur(BlurIntensity),
    SolidColor {
        r: u8,
        g: u8,
        b: u8,
    },
    Image {
        path: PathBuf,
    },
    /// Raw RGBA background image buffer already decoded in memory.
    ImageRgba {
        width: u32,
        height: u32,
        rgba: Arc<[u8]>,
    },
    /// Removes the background by setting alpha = mask (for RGBA/BGRA outputs).
    Remove,
}

/// Color & lighting adjustments applied to the video frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorAdjustments {
    /// Brightness offset in `-1.0..=1.0` (`0.0` = neutral).
    pub brightness: f32,
    /// Contrast multiplier in `0.2..=2.5` (`1.0` = neutral).
    pub contrast: f32,
    /// Saturation multiplier in `0.0..=2.5` (`1.0` = neutral).
    pub saturation: f32,
    /// Gamma exponent in `0.4..=2.5` (`1.0` = neutral).
    pub gamma: f32,
}

impl Default for ColorAdjustments {
    fn default() -> Self {
        Self {
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            gamma: 1.0,
        }
    }
}

impl ColorAdjustments {
    pub fn is_neutral(&self) -> bool {
        self.brightness.abs() < 1e-4
            && (self.contrast - 1.0).abs() < 1e-4
            && (self.saturation - 1.0).abs() < 1e-4
            && (self.gamma - 1.0).abs() < 1e-4
    }

    pub fn validate(&self) -> Result<(), EffectsError> {
        if !(-1.0..=1.0).contains(&self.brightness) || !self.brightness.is_finite() {
            return Err(EffectsError::InvalidConfiguration(
                "brightness must be finite and within -1.0..=1.0".to_owned(),
            ));
        }
        if !(0.2..=2.5).contains(&self.contrast) || !self.contrast.is_finite() {
            return Err(EffectsError::InvalidConfiguration(
                "contrast must be finite and within 0.2..=2.5".to_owned(),
            ));
        }
        if !(0.0..=2.5).contains(&self.saturation) || !self.saturation.is_finite() {
            return Err(EffectsError::InvalidConfiguration(
                "saturation must be finite and within 0.0..=2.5".to_owned(),
            ));
        }
        if !(0.4..=2.5).contains(&self.gamma) || !self.gamma.is_finite() {
            return Err(EffectsError::InvalidConfiguration(
                "gamma must be finite and within 0.4..=2.5".to_owned(),
            ));
        }
        Ok(())
    }
}

/// Policy governing mask reuse, temporal smoothing, and fail-closed privacy.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MaskPolicy {
    /// Maximum reuse age in ms for replacement backgrounds. Blur always uses the current frame.
    pub max_mask_age_ms: u64,
    /// Replacement background temporal EMA factor in `0.0..=1.0` (`0.0` = no smoothing, `0.7` = strong smoothing).
    pub temporal_smoothing: f32,
    /// When `true`, if segmentation fails while background hiding is active,
    /// output a solid privacy frame instead of revealing the raw background.
    pub fail_closed: bool,
}

impl Default for MaskPolicy {
    fn default() -> Self {
        Self {
            max_mask_age_ms: 100,
            temporal_smoothing: 0.25,
            fail_closed: false,
        }
    }
}

/// Complete, validated video effects configuration.
#[derive(Debug, Clone, PartialEq)]
pub struct VideoEffectsConfig {
    pub background: BackgroundMode,
    pub color: ColorAdjustments,
    /// Soft-focus / skin-smoothing strength in `0.0..=1.0`.
    pub soft_focus: f32,
    pub auto_framing: bool,
    pub mirror: bool,
    pub mask_policy: MaskPolicy,
}

impl Default for VideoEffectsConfig {
    fn default() -> Self {
        Self {
            background: BackgroundMode::None,
            color: ColorAdjustments::default(),
            soft_focus: 0.0,
            auto_framing: false,
            mirror: false,
            mask_policy: MaskPolicy::default(),
        }
    }
}

impl VideoEffectsConfig {
    /// Returns `true` when all video effects are disabled.
    pub fn is_bypass(&self) -> bool {
        matches!(
            self.background,
            BackgroundMode::None | BackgroundMode::Blur(BlurIntensity::Off)
        ) && self.color.is_neutral()
            && self.soft_focus <= 1e-4
            && !self.auto_framing
            && !self.mirror
    }

    /// Returns `true` when person segmentation is required.
    pub fn requires_segmentation(&self) -> bool {
        !matches!(
            self.background,
            BackgroundMode::None | BackgroundMode::Blur(BlurIntensity::Off)
        ) || self.auto_framing
    }

    pub fn validate(&self) -> Result<(), EffectsError> {
        self.color.validate()?;
        if !(0.0..=1.0).contains(&self.soft_focus) || !self.soft_focus.is_finite() {
            return Err(EffectsError::InvalidConfiguration(
                "soft_focus must be finite and within 0.0..=1.0".to_owned(),
            ));
        }
        if !(0.0..=1.0).contains(&self.mask_policy.temporal_smoothing)
            || !self.mask_policy.temporal_smoothing.is_finite()
        {
            return Err(EffectsError::InvalidConfiguration(
                "temporal_smoothing must be finite and within 0.0..=1.0".to_owned(),
            ));
        }
        if let BackgroundMode::ImageRgba {
            width,
            height,
            rgba,
        } = &self.background
        {
            let expected = (*width as usize)
                .checked_mul(*height as usize)
                .and_then(|px| px.checked_mul(4))
                .ok_or_else(|| {
                    EffectsError::InvalidConfiguration(
                        "background ImageRgba dimensions overflow".to_owned(),
                    )
                })?;
            if *width == 0 || *height == 0 || rgba.len() != expected {
                return Err(EffectsError::InvalidConfiguration(
                    "background ImageRgba buffer length does not match width * height * 4"
                        .to_owned(),
                ));
            }
        }
        Ok(())
    }
}
