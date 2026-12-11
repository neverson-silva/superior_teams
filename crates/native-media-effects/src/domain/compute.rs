//! Hardware capability, compute preference, and backend status domain models.

/// User or application preference for hardware acceleration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ComputePreference {
    #[default]
    Adaptive,
    PreferNpu,
    PreferGpu,
    PreferCpu,
    CpuOnly,
    Require(HardwareBackend),
}

/// Power/thermal profile influencing adaptive quality and backend selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PowerProfile {
    PowerSaving,
    #[default]
    Balanced,
    HighPerformance,
}

/// Quality profile for video segmentation and compositing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum QualityProfile {
    Low,
    Medium,
    High,
    Ultra,
    #[default]
    Auto,
}

/// Concrete hardware / execution backend category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HardwareBackend {
    AppleNeuralEngine,
    AppleVision,
    Metal,
    DirectMl,
    OpenVinoNpu,
    OpenVinoGpu,
    QualcommQnn,
    Cuda,
    Wgpu,
    CpuSimd,
    CpuScalar,
    Bypass,
}

/// Operational state of an effect or backend.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum EffectStatus {
    #[default]
    Disabled,
    Initializing,
    Active {
        backend: HardwareBackend,
    },
    Degraded {
        backend: HardwareBackend,
        reason: String,
    },
    Fallback {
        from: HardwareBackend,
        to: HardwareBackend,
        reason: String,
    },
    Unavailable {
        reason: String,
    },
}

/// Operating system detected at compile/runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetOs {
    MacOs,
    Windows,
    Linux,
    Other,
}

/// CPU SIMD instruction set availability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SimdCapabilities {
    pub neon: bool,
    pub sse4_2: bool,
    pub avx2: bool,
    pub avx512: bool,
}

/// Detailed hardware capability report differentiating detected vs eligible vs
/// verified backends (never conflating driver presence with active NPU execution).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityReport {
    pub os: TargetOs,
    pub arch: String,
    pub simd: SimdCapabilities,
    pub detected_backends: Vec<HardwareBackend>,
    pub eligible_backends: Vec<HardwareBackend>,
    pub compiled_features: Vec<&'static str>,
    pub headless: bool,
}
