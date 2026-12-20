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
pub use domain::capabilities::{
    HardwareCapabilityPlan, HardwareDeviceInfo, HardwareDeviceKind, HardwareOperation,
    OperationValidationState, ResolvedOperationPlan, resolve_capability_plan,
};
pub use domain::compute::{
    CapabilityReport, ComputePreference, EffectStatus, HardwareBackend, PowerProfile,
    QualityProfile, SimdCapabilities, TargetOs,
};
pub use domain::errors::EffectsError;
pub use domain::video::{
    BackgroundMode, BlurIntensity, ColorAdjustments, MaskPolicy, VideoEffectsConfig,
};

#[cfg(debug_assertions)]
pub(crate) fn blur_trace() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("SUPERIOR_BLUR_TRACE").as_deref() == Ok("1"))
}

#[inline]
pub(crate) fn blur_disable_joint_bilateral() -> bool {
    #[cfg(debug_assertions)]
    {
        static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ENABLED.get_or_init(|| {
            std::env::var("SUPERIOR_BLUR_DISABLE_JOINT_BILATERAL").as_deref() == Ok("1")
        })
    }
    #[cfg(not(debug_assertions))]
    {
        false
    }
}

#[inline]
pub(crate) fn blur_disable_temporal_mask() -> bool {
    #[cfg(debug_assertions)]
    {
        static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ENABLED.get_or_init(|| {
            std::env::var("SUPERIOR_BLUR_DISABLE_TEMPORAL_MASK").as_deref() == Ok("1")
        })
    }
    #[cfg(not(debug_assertions))]
    {
        false
    }
}
