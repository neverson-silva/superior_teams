//! Domain policies: per-effect backend selection, fallback, and hysteresis-based
//! adaptive quality control.

use crate::domain::compute::{
    CapabilityReport, ComputePreference, HardwareBackend, QualityProfile,
};

/// Effect workload class used to select the optimal hardware backend per effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkloadKind {
    /// Neural person segmentation / eye contact / video AI.
    VideoAiSegmentation,
    /// Blur, background composition, color adjustments.
    VideoCompositing,
    /// Conventional audio DSP (AEC3, NS, AGC2, HPF).
    AudioDsp,
    /// Neural audio enhancement / voice isolation.
    AudioAi,
}

/// Selects the ordered candidate list of backends for a specific workload and
/// compute preference, respecting the rule that audio DSP prefers CPU SIMD
/// while video segmentation prefers NPU -> GPU -> CPU.
pub fn select_backend_candidates(
    workload: WorkloadKind,
    preference: ComputePreference,
    capabilities: &CapabilityReport,
) -> Vec<HardwareBackend> {
    if let ComputePreference::Require(backend) = preference {
        return if capabilities.eligible_backends.contains(&backend)
            || backend == HardwareBackend::Bypass
        {
            vec![backend]
        } else {
            Vec::new()
        };
    }

    if preference == ComputePreference::CpuOnly {
        return filter_eligible(
            &[HardwareBackend::CpuSimd, HardwareBackend::CpuScalar],
            capabilities,
        );
    }

    let order: Vec<HardwareBackend> = match (workload, preference) {
        (WorkloadKind::AudioDsp, _) => vec![
            HardwareBackend::CpuSimd,
            HardwareBackend::CpuScalar,
            HardwareBackend::Bypass,
        ],
        (WorkloadKind::AudioAi, ComputePreference::PreferNpu) => vec![
            HardwareBackend::AppleNeuralEngine,
            HardwareBackend::OpenVinoNpu,
            HardwareBackend::QualcommQnn,
            HardwareBackend::CpuSimd,
            HardwareBackend::CpuScalar,
        ],
        (WorkloadKind::AudioAi, _) => vec![
            HardwareBackend::CpuSimd,
            HardwareBackend::AppleNeuralEngine,
            HardwareBackend::OpenVinoNpu,
            HardwareBackend::CpuScalar,
        ],
        (WorkloadKind::VideoCompositing, ComputePreference::PreferCpu) => vec![
            HardwareBackend::CpuSimd,
            HardwareBackend::CpuScalar,
            HardwareBackend::Wgpu,
            HardwareBackend::Metal,
        ],
        (WorkloadKind::VideoCompositing, _) => vec![
            HardwareBackend::Metal,
            HardwareBackend::Wgpu,
            HardwareBackend::CpuSimd,
            HardwareBackend::CpuScalar,
        ],
        (WorkloadKind::VideoAiSegmentation, ComputePreference::PreferNpu) => vec![
            HardwareBackend::AppleVision,
            HardwareBackend::AppleNeuralEngine,
            HardwareBackend::OpenVinoNpu,
            HardwareBackend::QualcommQnn,
            HardwareBackend::CpuSimd,
            HardwareBackend::CpuScalar,
        ],
        (WorkloadKind::VideoAiSegmentation, ComputePreference::PreferCpu) => vec![
            HardwareBackend::CpuSimd,
            HardwareBackend::CpuScalar,
            HardwareBackend::AppleVision,
            HardwareBackend::Wgpu,
        ],
        (WorkloadKind::VideoAiSegmentation, ComputePreference::PreferGpu) => vec![
            HardwareBackend::Metal,
            HardwareBackend::Wgpu,
            HardwareBackend::DirectMl,
            HardwareBackend::Cuda,
            HardwareBackend::OpenVinoGpu,
            HardwareBackend::AppleVision,
            HardwareBackend::CpuSimd,
            HardwareBackend::CpuScalar,
        ],
        // Adaptive selects hardware/OS-native segmentation (Apple Vision / ANE / NPU)
        // first, seamlessly falling back to the cross-platform pure-Rust SIMD neural
        // segmenter on Windows/Linux or whenever NPU/Vision is unavailable.
        (WorkloadKind::VideoAiSegmentation, _) => vec![
            HardwareBackend::AppleVision,
            HardwareBackend::AppleNeuralEngine,
            HardwareBackend::OpenVinoNpu,
            HardwareBackend::QualcommQnn,
            HardwareBackend::CpuSimd,
            HardwareBackend::CpuScalar,
            HardwareBackend::DirectMl,
            HardwareBackend::Cuda,
            HardwareBackend::OpenVinoGpu,
            HardwareBackend::Metal,
            HardwareBackend::Wgpu,
        ],
    };

    filter_eligible(&order, capabilities)
}

fn filter_eligible(
    order: &[HardwareBackend],
    capabilities: &CapabilityReport,
) -> Vec<HardwareBackend> {
    let mut out = Vec::with_capacity(order.len());
    for backend in order {
        if capabilities.eligible_backends.contains(backend) || *backend == HardwareBackend::Bypass {
            out.push(*backend);
        }
    }
    out
}

/// Hysteresis-based adaptive quality controller preventing oscillation from
/// single-frame latency spikes.
#[derive(Debug, Clone)]
pub struct AdaptiveQualityController {
    current: QualityProfile,
    target_budget_us: u64,
    consecutive_slow: u32,
    consecutive_fast: u32,
    downgrade_threshold: u32,
    upgrade_threshold: u32,
}

impl AdaptiveQualityController {
    pub fn new(initial: QualityProfile, target_budget_us: u64) -> Self {
        let current = if initial == QualityProfile::Auto {
            QualityProfile::High
        } else {
            initial
        };
        Self {
            current,
            target_budget_us: target_budget_us.max(1_000),
            consecutive_slow: 0,
            consecutive_fast: 0,
            downgrade_threshold: 5,
            upgrade_threshold: 30,
        }
    }

    pub fn current_quality(&self) -> QualityProfile {
        self.current
    }

    /// Observes one frame's processing duration and returns `Some(new_quality)`
    /// if a hysteresis-guarded transition occurred.
    pub fn observe_frame_us(&mut self, duration_us: u64) -> Option<QualityProfile> {
        if duration_us > self.target_budget_us {
            self.consecutive_slow += 1;
            self.consecutive_fast = 0;
            if self.consecutive_slow >= self.downgrade_threshold {
                self.consecutive_slow = 0;
                let next = match self.current {
                    QualityProfile::Ultra => QualityProfile::High,
                    QualityProfile::High => QualityProfile::Medium,
                    QualityProfile::Medium => QualityProfile::Low,
                    QualityProfile::Low | QualityProfile::Auto => QualityProfile::Low,
                };
                if next != self.current {
                    self.current = next;
                    return Some(next);
                }
            }
        } else if duration_us < self.target_budget_us / 2 {
            self.consecutive_fast += 1;
            self.consecutive_slow = 0;
            if self.consecutive_fast >= self.upgrade_threshold {
                self.consecutive_fast = 0;
                let next = match self.current {
                    QualityProfile::Low => QualityProfile::Medium,
                    QualityProfile::Medium => QualityProfile::High,
                    QualityProfile::High => QualityProfile::Ultra,
                    QualityProfile::Ultra | QualityProfile::Auto => QualityProfile::Ultra,
                };
                if next != self.current {
                    self.current = next;
                    return Some(next);
                }
            }
        } else {
            self.consecutive_slow = 0;
            self.consecutive_fast = 0;
        }
        None
    }
}
