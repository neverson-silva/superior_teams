//! Inbound ports for controlling audio, video, and compute preferences.

use crate::domain::audio::{AudioEffectsConfig, AudioMetricsSnapshot, NoiseSuppressionLevel};
use crate::domain::compute::{
    CapabilityReport, ComputePreference, EffectStatus, PowerProfile, QualityProfile,
};
use crate::domain::errors::EffectsError;
use crate::domain::video::{BackgroundMode, BlurIntensity, ColorAdjustments, VideoEffectsConfig};

/// Inbound control port for audio effects.
pub trait AudioControlPort: Send + Sync {
    fn set_noise_suppression(&self, level: NoiseSuppressionLevel) -> Result<(), EffectsError>;
    fn set_echo_cancellation(&self, enabled: bool) -> Result<(), EffectsError>;
    fn set_automatic_gain(&self, enabled: bool) -> Result<(), EffectsError>;
    fn set_high_pass_filter(&self, enabled: bool) -> Result<(), EffectsError>;
    fn set_voice_isolation(&self, enabled: bool) -> Result<(), EffectsError>;
    fn set_music_mode(&self, enabled: bool) -> Result<(), EffectsError>;
    fn apply_config(&self, config: AudioEffectsConfig) -> Result<(), EffectsError>;
    fn config(&self) -> AudioEffectsConfig;
    fn status(&self) -> EffectStatus;
    fn metrics(&self) -> AudioMetricsSnapshot;
}

/// Inbound control port for video effects.
pub trait VideoControlPort: Send + Sync {
    fn set_background_blur(&self, intensity: BlurIntensity) -> Result<(), EffectsError>;
    fn set_virtual_background(&self, mode: BackgroundMode) -> Result<(), EffectsError>;
    fn set_color_adjustments(&self, adjustments: ColorAdjustments) -> Result<(), EffectsError>;
    fn set_soft_focus(&self, strength: f32) -> Result<(), EffectsError>;
    fn set_auto_framing(&self, enabled: bool) -> Result<(), EffectsError>;
    fn set_mirror(&self, enabled: bool) -> Result<(), EffectsError>;
    fn apply_config(&self, config: VideoEffectsConfig) -> Result<(), EffectsError>;
    fn config(&self) -> VideoEffectsConfig;
    fn status(&self) -> EffectStatus;
}

/// Inbound control port for compute backend selection and hardware metrics.
pub trait ComputeControlPort: Send + Sync {
    fn set_preference(&self, preference: ComputePreference) -> Result<(), EffectsError>;
    fn set_fallback_enabled(&self, enabled: bool) -> Result<(), EffectsError>;
    fn set_power_profile(&self, profile: PowerProfile) -> Result<(), EffectsError>;
    fn set_quality_profile(&self, profile: QualityProfile) -> Result<(), EffectsError>;
    fn capabilities(&self) -> CapabilityReport;
}
