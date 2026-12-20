//! High-level ergonomic SDK for Rust applications.

use std::sync::Arc;

use crate::adapters::inbound::native_media_engine::{
    AudioEffectsProcessor, AudioRenderReferenceBridge, VideoEffectsProcessor,
};
use crate::application::orchestration::{EffectsCoordinator, EffectsMetricsSnapshot};
use crate::application::pipelines::audio::AudioPipelineOrchestrator;
use crate::application::pipelines::video::{VideoMetricsSnapshot, VideoPipelineOrchestrator};
use crate::application::ports::inbound::{AudioControlPort, ComputeControlPort, VideoControlPort};
use crate::bootstrap;
use crate::domain::audio::{AudioEffectsConfig, AudioMetricsSnapshot, NoiseSuppressionLevel};
use crate::domain::compute::{
    CapabilityReport, ComputePreference, EffectStatus, PowerProfile, QualityProfile,
};
use crate::domain::errors::EffectsError;
use crate::domain::video::{
    BackgroundMode, BlurIntensity, ColorAdjustments, MaskPolicy, VideoEffectsConfig,
};

/// Builder for [`NativeMediaEffects`].
#[derive(Debug, Clone, Default)]
pub struct NativeMediaEffectsBuilder {
    compute_preference: ComputePreference,
    power_profile: PowerProfile,
    quality_profile: QualityProfile,
    fallback_enabled: bool,
}

impl NativeMediaEffectsBuilder {
    pub fn new() -> Self {
        Self {
            compute_preference: ComputePreference::Adaptive,
            power_profile: PowerProfile::Balanced,
            quality_profile: QualityProfile::Auto,
            fallback_enabled: true,
        }
    }

    pub fn compute_preference(mut self, preference: ComputePreference) -> Self {
        self.compute_preference = preference;
        self
    }

    pub fn power_profile(mut self, profile: PowerProfile) -> Self {
        self.power_profile = profile;
        self
    }

    pub fn quality(mut self, quality: QualityProfile) -> Self {
        self.quality_profile = quality;
        self
    }

    pub fn fallback_enabled(mut self, enabled: bool) -> Self {
        self.fallback_enabled = enabled;
        self
    }

    pub fn build(self) -> Result<NativeMediaEffects, EffectsError> {
        let coordinator = bootstrap::build_coordinator();
        coordinator.set_preference(self.compute_preference)?;
        coordinator.set_power_profile(self.power_profile)?;
        coordinator.set_quality_profile(self.quality_profile)?;
        coordinator.set_fallback_enabled(self.fallback_enabled)?;
        Ok(NativeMediaEffects {
            coordinator,
            render_bridge: Arc::new(AudioRenderReferenceBridge::new()),
        })
    }
}

/// Top-level entry point for `native-media-effects`.
pub struct NativeMediaEffects {
    coordinator: Arc<EffectsCoordinator>,
    render_bridge: Arc<AudioRenderReferenceBridge>,
}

impl NativeMediaEffects {
    pub fn builder() -> NativeMediaEffectsBuilder {
        NativeMediaEffectsBuilder::new()
    }

    pub fn new() -> Result<Self, EffectsError> {
        Self::builder().build()
    }

    pub fn audio(&self) -> AudioEffectsHandle {
        AudioEffectsHandle {
            coordinator: self.coordinator.clone(),
        }
    }

    pub fn video(&self) -> VideoEffectsHandle {
        VideoEffectsHandle {
            coordinator: self.coordinator.clone(),
        }
    }

    pub fn compute(&self) -> ComputeHandle {
        ComputeHandle {
            coordinator: self.coordinator.clone(),
        }
    }

    /// Creates a real-time audio processor implementing `native-media-engine`'s
    /// `AudioProcessor` trait.
    pub fn create_audio_pipeline(&self) -> Result<AudioEffectsProcessor, EffectsError> {
        let dsp = bootstrap::build_audio_dsp();
        let orchestrator =
            AudioPipelineOrchestrator::new(dsp, self.coordinator.audio_state.clone());
        Ok(AudioEffectsProcessor::new(
            orchestrator,
            self.render_bridge.clone(),
        ))
    }

    /// Returns the shared render-reference sink to attach to `VoicePlayback`
    /// for Acoustic Echo Cancellation.
    pub fn audio_render_reference_sink(&self) -> Arc<AudioRenderReferenceBridge> {
        self.render_bridge.clone()
    }

    /// Creates a real-time video processor implementing `native-media-engine`'s
    /// `VideoProcessor` trait.
    pub fn create_video_pipeline(&self) -> Result<VideoEffectsProcessor, EffectsError> {
        let caps = self.coordinator.capabilities();
        let preference = self.coordinator.preference();
        let quality = self.coordinator.quality_profile();
        let fallback_enabled = self.coordinator.fallback_enabled();
        let segmenter =
            bootstrap::build_segmenter_with_policy(&caps, preference, quality, fallback_enabled)?;
        // A strict inference device (including NPU) need not support composition.
        // CpuOnly remains an explicit opt-out for the entire pipeline.
        let composition = if cfg!(target_os = "linux") && preference != ComputePreference::CpuOnly {
            ComputePreference::Adaptive
        } else {
            preference
        };
        let compositor =
            bootstrap::build_compositor_with_policy(&caps, composition, fallback_enabled)?;
        let orchestrator = VideoPipelineOrchestrator::new(
            segmenter,
            compositor,
            self.coordinator.video_state.clone(),
        );
        Ok(VideoEffectsProcessor::new(orchestrator))
    }
}

/// Control handle for real-time audio effects.
pub struct AudioEffectsHandle {
    coordinator: Arc<EffectsCoordinator>,
}

impl AudioEffectsHandle {
    pub fn set_echo_cancellation_delay_ms(&self, delay_ms: u16) -> Result<(), EffectsError> {
        let mut cfg = self.config();
        cfg.echo_cancellation.stream_delay_ms = delay_ms;
        self.apply_config(cfg)
    }

    pub fn set_noise_gate(&self, enabled: bool, threshold_dbfs: f32) -> Result<(), EffectsError> {
        let mut cfg = self.config();
        cfg.noise_gate.enabled = enabled;
        cfg.noise_gate.threshold_dbfs = threshold_dbfs;
        self.apply_config(cfg)
    }
}

impl AudioControlPort for AudioEffectsHandle {
    fn set_noise_suppression(&self, level: NoiseSuppressionLevel) -> Result<(), EffectsError> {
        let mut cfg = self.config();
        cfg.noise_suppression = level;
        self.apply_config(cfg)
    }

    fn set_echo_cancellation(&self, enabled: bool) -> Result<(), EffectsError> {
        let mut cfg = self.config();
        cfg.echo_cancellation.enabled = enabled;
        self.apply_config(cfg)
    }

    fn set_automatic_gain(&self, enabled: bool) -> Result<(), EffectsError> {
        let mut cfg = self.config();
        cfg.automatic_gain.enabled = enabled;
        self.apply_config(cfg)
    }

    fn set_high_pass_filter(&self, enabled: bool) -> Result<(), EffectsError> {
        let mut cfg = self.config();
        cfg.high_pass_filter = enabled;
        self.apply_config(cfg)
    }

    fn set_voice_isolation(&self, enabled: bool) -> Result<(), EffectsError> {
        if enabled {
            return Err(EffectsError::UnsupportedEffect(
                "speaker-specific voice isolation requires a dedicated neural model; use set_noise_suppression instead"
                    .to_owned(),
            ));
        }
        let mut cfg = self.config();
        cfg.voice_isolation = false;
        self.apply_config(cfg)
    }

    fn set_music_mode(&self, enabled: bool) -> Result<(), EffectsError> {
        let mut cfg = self.config();
        cfg.music_mode = enabled;
        if enabled {
            cfg.noise_suppression = NoiseSuppressionLevel::Off;
            cfg.voice_isolation = false;
        }
        self.apply_config(cfg)
    }

    fn apply_config(&self, config: AudioEffectsConfig) -> Result<(), EffectsError> {
        config.validate()?;
        if let Ok(mut guard) = self.coordinator.audio_state.config.lock() {
            *guard = config;
        }
        Ok(())
    }

    fn config(&self) -> AudioEffectsConfig {
        self.coordinator
            .audio_state
            .config
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    fn status(&self) -> EffectStatus {
        self.coordinator
            .audio_state
            .status
            .lock()
            .map(|g| g.clone())
            .unwrap_or(EffectStatus::Disabled)
    }

    fn metrics(&self) -> AudioMetricsSnapshot {
        self.coordinator
            .audio_state
            .metrics
            .lock()
            .map(|g| *g)
            .unwrap_or_default()
    }
}

/// Control handle for real-time video effects.
pub struct VideoEffectsHandle {
    coordinator: Arc<EffectsCoordinator>,
}

impl VideoEffectsHandle {
    pub fn set_fail_closed(&self, fail_closed: bool) -> Result<(), EffectsError> {
        let mut cfg = self.config();
        cfg.mask_policy.fail_closed = fail_closed;
        self.apply_config(cfg)
    }

    pub fn set_mask_policy(&self, policy: MaskPolicy) -> Result<(), EffectsError> {
        let mut cfg = self.config();
        cfg.mask_policy = policy;
        self.apply_config(cfg)
    }

    pub fn metrics(&self) -> VideoMetricsSnapshot {
        self.coordinator
            .video_state
            .metrics
            .lock()
            .map(|g| *g)
            .unwrap_or_default()
    }
}

impl VideoControlPort for VideoEffectsHandle {
    fn set_background_blur(&self, intensity: BlurIntensity) -> Result<(), EffectsError> {
        let mut cfg = self.config();
        cfg.background = if intensity == BlurIntensity::Off {
            BackgroundMode::None
        } else {
            BackgroundMode::Blur(intensity)
        };
        self.apply_config(cfg)
    }

    fn set_virtual_background(&self, mode: BackgroundMode) -> Result<(), EffectsError> {
        let mut cfg = self.config();
        cfg.background = mode;
        self.apply_config(cfg)
    }

    fn set_color_adjustments(&self, adjustments: ColorAdjustments) -> Result<(), EffectsError> {
        let mut cfg = self.config();
        cfg.color = adjustments;
        self.apply_config(cfg)
    }

    fn set_soft_focus(&self, strength: f32) -> Result<(), EffectsError> {
        let mut cfg = self.config();
        cfg.soft_focus = strength;
        self.apply_config(cfg)
    }

    fn set_auto_framing(&self, enabled: bool) -> Result<(), EffectsError> {
        let mut cfg = self.config();
        cfg.auto_framing = enabled;
        self.apply_config(cfg)
    }

    fn set_mirror(&self, enabled: bool) -> Result<(), EffectsError> {
        let mut cfg = self.config();
        cfg.mirror = enabled;
        self.apply_config(cfg)
    }

    fn apply_config(&self, config: VideoEffectsConfig) -> Result<(), EffectsError> {
        config.validate()?;
        if let Ok(mut guard) = self.coordinator.video_state.config.lock() {
            *guard = config;
        }
        Ok(())
    }

    fn config(&self) -> VideoEffectsConfig {
        self.coordinator
            .video_state
            .config
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    fn status(&self) -> EffectStatus {
        self.coordinator
            .video_state
            .status
            .lock()
            .map(|g| g.clone())
            .unwrap_or(EffectStatus::Disabled)
    }
}

/// Control handle for compute preferences, hardware capabilities, and metrics.
pub struct ComputeHandle {
    coordinator: Arc<EffectsCoordinator>,
}

impl ComputeHandle {
    pub fn metrics(&self) -> EffectsMetricsSnapshot {
        self.coordinator.metrics_snapshot()
    }
}

impl ComputeControlPort for ComputeHandle {
    fn set_preference(&self, preference: ComputePreference) -> Result<(), EffectsError> {
        self.coordinator.set_preference(preference)
    }

    fn set_fallback_enabled(&self, enabled: bool) -> Result<(), EffectsError> {
        self.coordinator.set_fallback_enabled(enabled)
    }

    fn set_power_profile(&self, profile: PowerProfile) -> Result<(), EffectsError> {
        self.coordinator.set_power_profile(profile)
    }

    fn set_quality_profile(&self, profile: QualityProfile) -> Result<(), EffectsError> {
        self.coordinator.set_quality_profile(profile)
    }

    fn capabilities(&self) -> CapabilityReport {
        self.coordinator.capabilities()
    }
}
