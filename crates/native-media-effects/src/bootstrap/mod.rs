//! Composition root wiring domain policies, application orchestrators, and
//! OS-appropriate platform/DSP/GPU outbound adapters automatically by `target_os`.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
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

type SegmenterFactory =
    Box<dyn FnMut() -> Result<Box<dyn PersonSegmentationPort>, EffectsError> + Send>;

/// Keeps the active inference backend and lazily constructs the next tier only
/// if the current adapter errors during a real frame. This avoids booting an
/// unused GPU when the NPU is healthy while still making runtime fallback
/// immediate and deterministic.
struct RuntimeFallbackSegmenter {
    active: Box<dyn PersonSegmentationPort>,
    fallbacks: VecDeque<SegmenterFactory>,
    quality: QualityProfile,
}

impl RuntimeFallbackSegmenter {
    fn new(
        active: Box<dyn PersonSegmentationPort>,
        fallbacks: VecDeque<SegmenterFactory>,
        quality: QualityProfile,
    ) -> Self {
        Self {
            active,
            fallbacks,
            quality,
        }
    }

    fn process_with_fallbacks(
        &mut self,
        frame: &superiorteams_media_core::frame::VideoFrame,
    ) -> Result<crate::application::ports::outbound::SegmentationMask, EffectsError> {
        let mut failure_reason = None;
        let mut try_active = true;
        loop {
            if try_active {
                let active_backend = self.active.backend();
                let result = catch_unwind(AssertUnwindSafe(|| self.active.segment(frame)))
                    .unwrap_or_else(|_| {
                        Err(EffectsError::InferenceFailed(format!(
                            "{active_backend:?} segmenter panicked during inference"
                        )))
                    });
                match result {
                    Ok(mask) => return Ok(mask),
                    Err(error) => {
                        failure_reason = Some(error.to_string());
                        tracing::warn!(
                            backend = ?active_backend,
                            error = %error,
                            "person segmentation backend failed; trying the next configured tier"
                        );
                    }
                }
            }
            try_active = false;

            let Some(mut create_fallback) = self.fallbacks.pop_front() else {
                return Err(EffectsError::InferenceFailed(format!(
                    "all configured segmentation backends failed; last error: {}",
                    failure_reason.unwrap_or_else(|| "unknown error".to_owned())
                )));
            };
            match catch_unwind(AssertUnwindSafe(|| create_fallback())) {
                Ok(Ok(mut fallback)) => {
                    fallback.set_quality(self.quality);
                    self.active = fallback;
                    try_active = true;
                }
                Ok(Err(error)) => {
                    failure_reason = Some(error.to_string());
                    tracing::warn!(error = %error, "could not initialize the next segmentation backend");
                }
                Err(_) => {
                    failure_reason = Some("fallback segmenter initialization panicked".to_owned());
                    tracing::warn!("fallback segmenter initialization panicked");
                }
            }
        }
    }
}

impl PersonSegmentationPort for RuntimeFallbackSegmenter {
    fn backend(&self) -> HardwareBackend {
        self.active.backend()
    }

    fn set_quality(&mut self, quality: QualityProfile) {
        self.quality = quality;
        self.active.set_quality(quality);
    }

    fn segment(
        &mut self,
        frame: &superiorteams_media_core::frame::VideoFrame,
    ) -> Result<crate::application::ports::outbound::SegmentationMask, EffectsError> {
        self.process_with_fallbacks(frame)
    }

    fn reset(&mut self) {
        self.active.reset();
    }
}

pub fn build_coordinator() -> Arc<EffectsCoordinator> {
    Arc::new(EffectsCoordinator::new(Arc::new(HostHardwareProbe)))
}

/// Resolves per-operation hardware capabilities across all available devices.
#[cfg(target_os = "linux")]
pub fn resolve_hardware_capabilities() -> crate::domain::capabilities::HardwareCapabilityPlan {
    crate::adapters::outbound::platform::linux_resolver::resolve_linux_hardware_capabilities()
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
/// policy (`WorkloadKind::VideoAiSegmentation`), including Linux's OpenVINO NPU
/// -> CUDA/WGPU GPU -> Tract CPU fallback chain.
pub fn build_segmenter_with_policy(
    caps: &CapabilityReport,
    preference: ComputePreference,
    quality: QualityProfile,
    fallback_enabled: bool,
) -> Result<Box<dyn PersonSegmentationPort>, EffectsError> {
    let candidates = select_backend_candidates(WorkloadKind::VideoAiSegmentation, preference, caps);

    #[cfg(target_os = "linux")]
    if caps.os == crate::domain::compute::TargetOs::Linux {
        return build_linux_segmenter_with_policy(
            &candidates,
            preference,
            quality,
            fallback_enabled,
        );
    }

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

#[cfg(target_os = "linux")]
fn build_linux_segmenter_with_policy(
    candidates: &[HardwareBackend],
    preference: ComputePreference,
    quality: QualityProfile,
    fallback_enabled: bool,
) -> Result<Box<dyn PersonSegmentationPort>, EffectsError> {
    let candidates = candidates
        .iter()
        .copied()
        .filter(|backend| {
            *backend != HardwareBackend::Cuda
                || (std::env::var_os("SUPERIOR_PP_MATTING_MODEL").is_some()
                    && std::env::var_os("ORT_DYLIB_PATH").is_some())
        })
        .collect::<Vec<_>>();
    if let ComputePreference::Require(required) = preference {
        if !candidates.contains(&required) {
            return Err(EffectsError::BackendUnavailable(format!(
                "required Linux segmentation backend {required:?} is not a detected candidate"
            )));
        }
        // `Require` stays strict even when general fallback is enabled.
        return build_linux_segmenter(required, quality);
    }

    let mut active = None;
    let mut active_index = None;
    let mut last_error = None;

    for (index, backend) in candidates.iter().enumerate() {
        match build_linux_segmenter(*backend, quality) {
            Ok(segmenter) => {
                active = Some(segmenter);
                active_index = Some(index);
                break;
            }
            Err(error) => {
                tracing::debug!(backend = ?backend, error = %error, "Linux segmentation backend could not initialize");
                last_error = Some(error);
                if !fallback_enabled {
                    return Err(last_error.expect("just assigned"));
                }
            }
        }
    }

    let active = match active {
        Some(active) => active,
        None if fallback_enabled => Box::new(TractNeuralSegmenter::with_quality(quality)?),
        None => {
            if let ComputePreference::Require(required) = preference {
                return Err(EffectsError::BackendUnavailable(format!(
                    "required Linux segmentation backend {required:?} could not be initialized: {}",
                    last_error
                        .map(|error| error.to_string())
                        .unwrap_or_else(|| "no matching backend candidate".to_owned())
                )));
            }
            return Err(last_error.unwrap_or_else(|| {
                EffectsError::BackendUnavailable(
                    "no eligible Linux segmentation backend available".to_owned(),
                )
            }));
        }
    };

    if !fallback_enabled {
        return Ok(active);
    }

    let mut factories: VecDeque<SegmenterFactory> = VecDeque::new();
    if let Some(index) = active_index {
        let mut queued = Vec::new();
        let mut has_cpu = matches!(
            active.backend(),
            HardwareBackend::CpuSimd | HardwareBackend::CpuScalar
        );
        for backend in candidates.iter().skip(index + 1) {
            if matches!(
                backend,
                HardwareBackend::CpuSimd | HardwareBackend::CpuScalar
            ) {
                if has_cpu {
                    continue;
                }
                has_cpu = true;
            }
            if queued.contains(backend) {
                continue;
            }
            queued.push(*backend);
            let backend = *backend;
            factories.push_back(Box::new(move || build_linux_segmenter(backend, quality)));
        }
        if !has_cpu
            && !matches!(
                active.backend(),
                HardwareBackend::CpuSimd | HardwareBackend::CpuScalar
            )
        {
            factories.push_back(Box::new(move || {
                TractNeuralSegmenter::with_quality(quality)
                    .map(|segmenter| Box::new(segmenter) as Box<dyn PersonSegmentationPort>)
            }));
        }
    }

    Ok(Box::new(RuntimeFallbackSegmenter::new(
        active, factories, quality,
    )))
}

#[cfg(target_os = "linux")]
fn build_linux_segmenter(
    backend: HardwareBackend,
    quality: QualityProfile,
) -> Result<Box<dyn PersonSegmentationPort>, EffectsError> {
    catch_unwind(AssertUnwindSafe(|| {
        build_linux_segmenter_inner(backend, quality)
    }))
    .unwrap_or_else(|_| {
        Err(EffectsError::BackendInitializationFailed(format!(
            "Linux {backend:?} segmenter initialization panicked"
        )))
    })
}

#[cfg(target_os = "linux")]
fn build_linux_segmenter_inner(
    backend: HardwareBackend,
    quality: QualityProfile,
) -> Result<Box<dyn PersonSegmentationPort>, EffectsError> {
    match backend {
        #[cfg(feature = "linux-openvino")]
        HardwareBackend::OpenVinoNpu => {
            crate::adapters::outbound::video::openvino_segmentation::OpenVinoNpuSegmenter::try_new()
                .map(|segmenter| Box::new(segmenter) as Box<dyn PersonSegmentationPort>)
        }
        #[cfg(all(target_arch = "x86_64", feature = "linux-cuda-matting"))]
        HardwareBackend::Cuda => {
            crate::adapters::outbound::video::cuda_matting::CudaPortraitMatting::try_new()
                .map(|segmenter| Box::new(segmenter) as Box<dyn PersonSegmentationPort>)
        }
        #[cfg(feature = "linux-wgpu-inference")]
        HardwareBackend::Wgpu => {
            crate::adapters::outbound::video::wgpu_segmentation::WgpuOnnxSegmenter::try_new()
                .map(|segmenter| Box::new(segmenter) as Box<dyn PersonSegmentationPort>)
        }
        HardwareBackend::CpuSimd | HardwareBackend::CpuScalar => {
            TractNeuralSegmenter::with_quality(quality)
                .map(|segmenter| Box::new(segmenter) as Box<dyn PersonSegmentationPort>)
        }
        other => Err(EffectsError::BackendUnavailable(format!(
            "Linux person segmentation adapter for {other:?} is not compiled"
        ))),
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
                let Ok(comp) =
                    catch_unwind(|| WgpuVideoCompositor::with_device_fallback(fallback_enabled))
                else {
                    if !fallback_enabled {
                        return Err(EffectsError::BackendInitializationFailed(
                            "GPU compositor initialization failed".into(),
                        ));
                    }
                    continue;
                };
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
        Ok(Box::new(CpuVideoCompositor::new()))
    } else {
        Err(EffectsError::BackendUnavailable(
            "no eligible video compositor backend available".to_owned(),
        ))
    }
}
