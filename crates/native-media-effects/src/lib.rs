//! `native-media-effects`: Hexagonal, hardware-accelerated real-time audio
//! and video effects SDK for Superior Teams.

pub mod adapters;
pub mod application;
pub mod bootstrap;
pub mod domain;

pub use adapters::inbound::native_media_engine::{
    AudioEffectsProcessor, AudioRenderReferenceBridge, VideoEffectsProcessor,
};
pub use adapters::inbound::sdk::{
    AudioEffectsHandle, ComputeHandle, NativeMediaEffects, NativeMediaEffectsBuilder,
    VideoEffectsHandle,
};
pub use application::orchestration::EffectsMetricsSnapshot;
pub use application::pipelines::video::VideoMetricsSnapshot;
pub use application::ports::inbound::{AudioControlPort, ComputeControlPort, VideoControlPort};
pub use domain::audio::{
    AudioEffectsConfig, AudioMetricsSnapshot, AutomaticGainConfig, EchoCancellationConfig,
    NoiseGateConfig, NoiseSuppressionLevel,
};
pub use domain::compute::{
    CapabilityReport, ComputePreference, EffectStatus, HardwareBackend, PowerProfile,
    QualityProfile, SimdCapabilities, TargetOs,
};
pub use domain::errors::EffectsError;
pub use domain::video::{
    BackgroundMode, BlurIntensity, ColorAdjustments, MaskPolicy, VideoEffectsConfig,
};
