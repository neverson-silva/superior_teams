//! Compile-time and runtime hardware capability detection.

use crate::application::ports::outbound::HardwareProbePort;
use crate::domain::compute::{CapabilityReport, HardwareBackend, SimdCapabilities, TargetOs};

/// Host hardware capability probe implementing [`HardwareProbePort`].
pub struct HostHardwareProbe;

impl HardwareProbePort for HostHardwareProbe {
    fn probe(&self) -> CapabilityReport {
        probe_host_capabilities()
    }
}

/// Probes host OS, architecture, SIMD features, and eligible backends.
pub fn probe_host_capabilities() -> CapabilityReport {
    let os = if cfg!(target_os = "macos") {
        TargetOs::MacOs
    } else if cfg!(target_os = "windows") {
        TargetOs::Windows
    } else if cfg!(target_os = "linux") {
        TargetOs::Linux
    } else {
        TargetOs::Other
    };

    let simd = detect_simd();
    let mut detected = Vec::new();
    let mut eligible = Vec::new();

    if simd.neon || simd.sse4_2 || simd.avx2 {
        detected.push(HardwareBackend::CpuSimd);
        eligible.push(HardwareBackend::CpuSimd);
    }
    detected.push(HardwareBackend::CpuScalar);
    eligible.push(HardwareBackend::CpuScalar);

    let headless = match os {
        TargetOs::MacOs => crate::adapters::outbound::platform::macos::collect_backends(
            &mut detected,
            &mut eligible,
        ),
        TargetOs::Windows => crate::adapters::outbound::platform::windows::collect_backends(
            &mut detected,
            &mut eligible,
        ),
        TargetOs::Linux => crate::adapters::outbound::platform::linux::collect_backends(
            &mut detected,
            &mut eligible,
        ),
        TargetOs::Other => false,
    };

    let mut compiled_features = vec![
        "audio",
        "video",
        "cpu",
        "gpu",
        "sonora",
        "tract-onnx",
        "neural-segmentation",
        "telemetry",
    ];
    if cfg!(target_os = "macos") {
        compiled_features.push("macos-vision-metal");
    } else if cfg!(target_os = "windows") {
        compiled_features.push("windows-dx12");
    } else if cfg!(target_os = "linux") {
        compiled_features.push("linux-vulkan");
        if cfg!(all(target_arch = "x86_64", feature = "linux-cuda-matting")) {
            compiled_features.push("linux-cuda-matting");
        }
        if cfg!(feature = "linux-openvino") {
            compiled_features.push("linux-openvino-npu");
        }
        if cfg!(feature = "linux-wgpu-inference") {
            compiled_features.push("linux-wgpu-onnx");
            compiled_features.push("linux-gpu-onnx");
        }
    }

    CapabilityReport {
        os,
        arch: std::env::consts::ARCH.to_owned(),
        simd,
        detected_backends: detected,
        eligible_backends: eligible,
        compiled_features,
        headless,
    }
}

fn detect_simd() -> SimdCapabilities {
    #[cfg(target_arch = "aarch64")]
    {
        SimdCapabilities {
            neon: true,
            sse4_2: false,
            avx2: false,
            avx512: false,
        }
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        SimdCapabilities {
            neon: false,
            sse4_2: std::is_x86_feature_detected!("sse4.2"),
            avx2: std::is_x86_feature_detected!("avx2"),
            avx512: std::is_x86_feature_detected!("avx512f"),
        }
    }
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86", target_arch = "x86_64")))]
    {
        SimdCapabilities::default()
    }
}
