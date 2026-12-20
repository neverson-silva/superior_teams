//! Per-operation hardware capability resolution domain model.
//!
//! Each device is evaluated independently per operation rather than picking a
//! single global GPU for the entire media pipeline.

use std::collections::{BTreeMap, BTreeSet};

/// Individual media / compute operation resolved independently across devices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HardwareOperation {
    Encoding,
    Decoding,
    Compute,
    OnnxInference,
    Segmentation,
    BackgroundBlur,
    BackgroundReplacement,
    Compositing,
    FormatConversion,
    Scaling,
}

impl HardwareOperation {
    pub const ALL: [Self; 10] = [
        Self::Encoding,
        Self::Decoding,
        Self::Compute,
        Self::OnnxInference,
        Self::Segmentation,
        Self::BackgroundBlur,
        Self::BackgroundReplacement,
        Self::Compositing,
        Self::FormatConversion,
        Self::Scaling,
    ];

    /// Preference order for a given operation:
    /// - Inference / segmentation: NPU -> Discrete GPU -> Integrated GPU -> Virtual/Other -> CPU.
    /// - All other operations: Discrete GPU -> Integrated GPU -> Virtual/Other -> CPU.
    pub fn kind_priority(self, kind: HardwareDeviceKind) -> u8 {
        match self {
            Self::OnnxInference | Self::Segmentation => match kind {
                HardwareDeviceKind::Npu => 0,
                HardwareDeviceKind::DiscreteGpu => 1,
                HardwareDeviceKind::IntegratedGpu => 2,
                HardwareDeviceKind::VirtualOrOther => 3,
                HardwareDeviceKind::Cpu => 4,
            },
            _ => match kind {
                HardwareDeviceKind::DiscreteGpu => 0,
                HardwareDeviceKind::IntegratedGpu => 1,
                HardwareDeviceKind::Npu => 2,
                HardwareDeviceKind::VirtualOrOther => 3,
                HardwareDeviceKind::Cpu => 4,
            },
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Encoding => "Encoding",
            Self::Decoding => "Decoding",
            Self::Compute => "Compute",
            Self::OnnxInference => "ONNX Inference",
            Self::Segmentation => "Segmentation",
            Self::BackgroundBlur => "Background Blur",
            Self::BackgroundReplacement => "Background Replacement",
            Self::Compositing => "Compositing",
            Self::FormatConversion => "Format Conversion",
            Self::Scaling => "Scaling",
        }
    }
}

/// Physical category of an enumerated execution device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HardwareDeviceKind {
    Npu,
    DiscreteGpu,
    IntegratedGpu,
    VirtualOrOther,
    Cpu,
}

impl HardwareDeviceKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Npu => "NPU",
            Self::DiscreteGpu => "Discrete GPU",
            Self::IntegratedGpu => "Integrated GPU",
            Self::VirtualOrOther => "Other/Virtual GPU",
            Self::Cpu => "CPU",
        }
    }
}

/// Runtime validation status for a single `(device, operation)` pair.
#[derive(Debug, Clone, PartialEq)]
pub enum OperationValidationState {
    Unavailable {
        reason: String,
    },
    Detected {
        backend: String,
    },
    RuntimeValidated {
        backend: String,
        init_ms: f64,
        sample_ms: f64,
    },
}

impl OperationValidationState {
    pub fn is_usable(&self) -> bool {
        !matches!(self, Self::Unavailable { .. })
    }

    fn validation_rank(&self) -> u8 {
        match self {
            Self::RuntimeValidated { .. } => 0,
            Self::Detected { .. } => 1,
            Self::Unavailable { .. } => 2,
        }
    }

    pub fn backend(&self) -> Option<&str> {
        match self {
            Self::RuntimeValidated { backend, .. } | Self::Detected { backend } => {
                Some(backend.as_str())
            }
            Self::Unavailable { .. } => None,
        }
    }
}

/// Enumerated hardware device and its per-operation capabilities.
#[derive(Debug, Clone, PartialEq)]
pub struct HardwareDeviceInfo {
    pub id: String,
    pub name: String,
    pub kind: HardwareDeviceKind,
    pub vendor_id: u32,
    pub device_id: u32,
    pub driver: String,
    pub supports_dma_buf: bool,
    pub capabilities: BTreeMap<HardwareOperation, OperationValidationState>,
}

/// Chosen execution device for one operation.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedOperationPlan {
    pub operation: HardwareOperation,
    pub device_id: String,
    pub device_name: String,
    pub device_kind: HardwareDeviceKind,
    pub backend: String,
    pub validated: bool,
    pub sample_ms: Option<f64>,
    pub reason: String,
}

/// Complete per-operation plan across all enumerated devices.
#[derive(Debug, Clone, PartialEq)]
pub struct HardwareCapabilityPlan {
    pub devices: Vec<HardwareDeviceInfo>,
    pub assignments: BTreeMap<HardwareOperation, ResolvedOperationPlan>,
    pub hybrid_pipeline: bool,
    pub distinct_active_devices: Vec<String>,
    pub zero_copy_video_pipeline: bool,
    pub estimated_copies_per_frame: u32,
}

/// Resolves the best device independently for each [`HardwareOperation`].
pub fn resolve_capability_plan(devices: Vec<HardwareDeviceInfo>) -> HardwareCapabilityPlan {
    let mut assignments = BTreeMap::new();
    for operation in HardwareOperation::ALL {
        let best = devices
            .iter()
            .filter_map(|device| {
                let state = device.capabilities.get(&operation)?;
                if !state.is_usable() {
                    return None;
                }
                Some((device, state))
            })
            .min_by(|(dev_a, state_a), (dev_b, state_b)| {
                let rank_a = state_a.validation_rank();
                let rank_b = state_b.validation_rank();
                let prio_a = operation.kind_priority(dev_a.kind);
                let prio_b = operation.kind_priority(dev_b.kind);
                let time_a = match state_a {
                    OperationValidationState::RuntimeValidated { sample_ms, .. } => *sample_ms,
                    _ => f64::INFINITY,
                };
                let time_b = match state_b {
                    OperationValidationState::RuntimeValidated { sample_ms, .. } => *sample_ms,
                    _ => f64::INFINITY,
                };
                rank_a
                    .cmp(&rank_b)
                    .then_with(|| prio_a.cmp(&prio_b))
                    .then_with(|| time_a.total_cmp(&time_b))
            });

        if let Some((device, state)) = best {
            let (validated, sample_ms, backend, reason) = match state {
                OperationValidationState::RuntimeValidated {
                    backend,
                    init_ms,
                    sample_ms,
                } => (
                    true,
                    Some(*sample_ms),
                    backend.clone(),
                    format!("runtime validated (init={init_ms:.1}ms, sample={sample_ms:.2}ms)"),
                ),
                OperationValidationState::Detected { backend } => (
                    false,
                    None,
                    backend.clone(),
                    "detected (not runtime validated)".to_owned(),
                ),
                OperationValidationState::Unavailable { .. } => unreachable!(),
            };
            assignments.insert(
                operation,
                ResolvedOperationPlan {
                    operation,
                    device_id: device.id.clone(),
                    device_name: device.name.clone(),
                    device_kind: device.kind,
                    backend,
                    validated,
                    sample_ms,
                    reason,
                },
            );
        }
    }

    let video_ops = [
        HardwareOperation::Segmentation,
        HardwareOperation::BackgroundBlur,
        HardwareOperation::Compositing,
        HardwareOperation::Encoding,
        HardwareOperation::Decoding,
    ];
    let mut distinct = BTreeSet::new();
    for op in video_ops {
        if let Some(plan) = assignments.get(&op) {
            distinct.insert(plan.device_id.clone());
        }
    }
    let distinct_active_devices: Vec<String> = distinct.into_iter().collect();
    let hybrid_pipeline = distinct_active_devices.len() > 1;

    // Current Linux pipeline boundary uses CPU frames between camera/effects
    // (wgpu staging buffer readback) and the FFmpeg VA-API pipe encoder.
    let zero_copy_video_pipeline = false;
    let estimated_copies_per_frame = if hybrid_pipeline {
        // 1: capture->effects upload, 2: effects staging readback,
        // 3: CPU->NV12/I420 conversion, 4: pipe write to encoder, 5: encoder hwupload
        5
    } else if assignments
        .get(&HardwareOperation::Compositing)
        .is_some_and(|p| p.device_kind != HardwareDeviceKind::Cpu)
    {
        // Same GPU still crosses CPU today because wgpu readback -> FFmpeg pipe.
        4
    } else {
        // CPU effects -> OpenH264 software (capture + format conversion).
        2
    };

    HardwareCapabilityPlan {
        devices,
        assignments,
        hybrid_pipeline,
        distinct_active_devices,
        zero_copy_video_pipeline,
        estimated_copies_per_frame,
    }
}
