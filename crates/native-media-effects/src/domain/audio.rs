//! Domain models and validation rules for real-time audio effects.

use crate::domain::errors::EffectsError;

/// Noise suppression intensity level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NoiseSuppressionLevel {
    #[default]
    Off,
    Low,
    Moderate,
    High,
    VeryHigh,
}

/// Acoustic echo cancellation configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EchoCancellationConfig {
    pub enabled: bool,
    /// Estimated acoustic delay between render and capture in milliseconds.
    pub stream_delay_ms: u16,
}

/// Automatic gain control (AGC2) configuration.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AutomaticGainConfig {
    pub enabled: bool,
    /// Target output level in dBFS (typically -3.0 to 0.0).
    pub target_level_dbfs: f32,
    /// Maximum digital gain in dB (0.0 to 50.0).
    pub max_gain_db: f32,
}

impl Default for AutomaticGainConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            target_level_dbfs: -3.0,
            max_gain_db: 30.0,
        }
    }
}

/// Noise gate configuration for silencing low-level floor noise.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoiseGateConfig {
    pub enabled: bool,
    /// RMS threshold in dBFS below which audio is attenuated (e.g. -55.0).
    pub threshold_dbfs: f32,
}

impl Default for NoiseGateConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            threshold_dbfs: -55.0,
        }
    }
}

/// Complete, validated audio effects configuration.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioEffectsConfig {
    pub echo_cancellation: EchoCancellationConfig,
    pub noise_suppression: NoiseSuppressionLevel,
    pub automatic_gain: AutomaticGainConfig,
    pub high_pass_filter: bool,
    pub voice_isolation: bool,
    pub music_mode: bool,
    pub limiter: bool,
    pub noise_gate: NoiseGateConfig,
}

impl Default for AudioEffectsConfig {
    fn default() -> Self {
        Self {
            echo_cancellation: EchoCancellationConfig::default(),
            noise_suppression: NoiseSuppressionLevel::Off,
            automatic_gain: AutomaticGainConfig::default(),
            high_pass_filter: false,
            voice_isolation: false,
            music_mode: false,
            limiter: true,
            noise_gate: NoiseGateConfig::default(),
        }
    }
}

impl AudioEffectsConfig {
    /// Returns `true` when every active audio effect is disabled (allowing zero-overhead bypass).
    pub fn is_bypass(&self) -> bool {
        !self.echo_cancellation.enabled
            && self.noise_suppression == NoiseSuppressionLevel::Off
            && !self.automatic_gain.enabled
            && !self.high_pass_filter
            && !self.voice_isolation
            && !self.noise_gate.enabled
    }

    /// Validates parameter ranges and compatibility rules.
    pub fn validate(&self) -> Result<(), EffectsError> {
        if self.echo_cancellation.stream_delay_ms > 500 {
            return Err(EffectsError::InvalidConfiguration(
                "AEC stream_delay_ms must be <= 500 ms".to_owned(),
            ));
        }
        if !(-30.0..=0.0).contains(&self.automatic_gain.target_level_dbfs)
            || !self.automatic_gain.target_level_dbfs.is_finite()
        {
            return Err(EffectsError::InvalidConfiguration(
                "AGC target_level_dbfs must be finite and within -30.0..=0.0".to_owned(),
            ));
        }
        if !(0.0..=50.0).contains(&self.automatic_gain.max_gain_db)
            || !self.automatic_gain.max_gain_db.is_finite()
        {
            return Err(EffectsError::InvalidConfiguration(
                "AGC max_gain_db must be finite and within 0.0..=50.0".to_owned(),
            ));
        }
        if !(-90.0..=0.0).contains(&self.noise_gate.threshold_dbfs)
            || !self.noise_gate.threshold_dbfs.is_finite()
        {
            return Err(EffectsError::InvalidConfiguration(
                "noise gate threshold_dbfs must be finite and within -90.0..=0.0".to_owned(),
            ));
        }
        if self.music_mode
            && (self.noise_suppression != NoiseSuppressionLevel::Off || self.voice_isolation)
        {
            return Err(EffectsError::InvalidConfiguration(
                "music_mode cannot be combined with speech noise suppression or voice isolation"
                    .to_owned(),
            ));
        }
        Ok(())
    }
}

/// Real-time audio telemetry / VAD output observed for the most recent block.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AudioMetricsSnapshot {
    pub blocks_processed: u64,
    pub render_blocks_received: u64,
    pub rms_level: f32,
    pub voice_detected: bool,
    pub echo_return_loss_enhancement_db: Option<f32>,
    pub last_process_us: u64,
    pub underruns: u64,
    pub overruns: u64,
}
