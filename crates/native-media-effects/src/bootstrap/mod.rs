//! Composition root wiring domain policies, application orchestrators, and
//! OS-appropriate platform/DSP/GPU outbound adapters automatically by `target_os`.

use std::sync::Arc;

use crate::adapters::outbound::audio::sonora_adapter::SonoraAudioDspAdapter;
use crate::adapters::outbound::platform::detection::HostHardwareProbe;
use crate::adapters::outbound::video::cpu_compositor::CpuVideoCompositor;
use crate::adapters::outbound::video::cpu_segmentation::CpuHeuristicSegmenter;
use crate::adapters::outbound::video::neural_segmentation::TractNeuralSegmenter;
use crate::adapters::outbound::video::wgpu_compositor::WgpuVideoCompositor;
use crate::application::orchestration::EffectsCoordinator;
use crate::application::ports::outbound::{
    AudioDspPort, PersonSegmentationPort, VideoCompositorPort,
};
use crate::domain::compute::{
    CapabilityReport, ComputePreference, HardwareBackend, QualityProfile,
};
use crate::domain::errors::EffectsError;
use crate::domain::policies::{WorkloadKind, select_backend_candidates};

pub fn build_coordinator() -> Arc<EffectsCoordinator> {
    Arc::new(EffectsCoordinator::new(Arc::new(HostHardwareProbe)))
}

pub fn build_audio_dsp() -> Box<dyn AudioDspPort> {
    Box::new(SonoraAudioDspAdapter::new())
}

pub fn build_segmenter(caps: &CapabilityReport) -> Box<dyn PersonSegmentationPort> {
    build_segmenter_with_policy(
        caps,
        ComputePreference::Adaptive,
        QualityProfile::Auto,
        true,
    )
    .unwrap_or_else(|_| Box::new(CpuHeuristicSegmenter))
}

/// Selects and initializes the person segmenter according to domain compute
/// policy (`WorkloadKind::VideoAiSegmentation`), using the unified pure-Rust
/// `TractNeuralSegmenter` identically across macOS, Windows, and Linux by default.
pub fn build_segmenter_with_policy(
    caps: &CapabilityReport,
    preference: ComputePreference,
    quality: QualityProfile,
    fallback_enabled: bool,
) -> Result<Box<dyn PersonSegmentationPort>, EffectsError> {
    let candidates = select_backend_candidates(WorkloadKind::VideoAiSegmentation, preference, caps);

    for backend in candidates {
        match backend {
            #[cfg(target_os = "macos")]
            HardwareBackend::AppleVision => {
                if let Ok(vision) =
                    crate::adapters::outbound::platform::macos::AppleVisionSegmenter::new()
                {
                    let mut seg = vision;
                    seg.set_quality(quality);
                    return Ok(Box::new(seg));
                }
            }
            HardwareBackend::CpuSimd | HardwareBackend::CpuScalar => {
                if let Ok(neural) = TractNeuralSegmenter::with_quality(quality) {
                    return Ok(Box::new(neural));
                }
            }
            _ => {}
        }
    }

    if let ComputePreference::Require(required) = preference
        && !fallback_enabled
    {
        return Err(EffectsError::BackendUnavailable(format!(
            "requested segmentation backend {required:?} is unavailable on this host"
        )));
    }

    if let Ok(neural) = TractNeuralSegmenter::with_quality(quality) {
        return Ok(Box::new(neural));
    }

    if fallback_enabled {
        Ok(Box::new(CpuHeuristicSegmenter))
    } else {
        Err(EffectsError::BackendUnavailable(
            "no eligible neural person segmentation backend available".to_owned(),
        ))
    }
}

pub fn build_compositor(caps: &CapabilityReport) -> Box<dyn VideoCompositorPort> {
    build_compositor_with_policy(caps, ComputePreference::Adaptive, true)
        .unwrap_or_else(|_| Box::new(CpuVideoCompositor::new()))
}

/// Selects and initializes the video compositor according to domain compute
/// policy (`WorkloadKind::VideoCompositing`).
pub fn build_compositor_with_policy(
    caps: &CapabilityReport,
    preference: ComputePreference,
    fallback_enabled: bool,
) -> Result<Box<dyn VideoCompositorPort>, EffectsError> {
    let candidates = select_backend_candidates(WorkloadKind::VideoCompositing, preference, caps);

    for backend in candidates {
        match backend {
            HardwareBackend::Metal | HardwareBackend::Wgpu => {
                let comp = WgpuVideoCompositor::new();
                if matches!(
                    comp.backend(),
                    HardwareBackend::Metal | HardwareBackend::Wgpu
                ) {
                    return Ok(Box::new(comp));
                }
            }
            HardwareBackend::CpuSimd | HardwareBackend::CpuScalar => {
                return Ok(Box::new(CpuVideoCompositor::new()));
            }
            _ => {}
        }
    }

    if let ComputePreference::Require(required) = preference
        && !fallback_enabled
    {
        return Err(EffectsError::BackendUnavailable(format!(
            "requested compositor backend {required:?} is unavailable on this host"
        )));
    }

    if fallback_enabled {
        Ok(Box::new(WgpuVideoCompositor::new()))
    } else {
        Err(EffectsError::BackendUnavailable(
            "no eligible video compositor backend available".to_owned(),
        ))
    }
}
