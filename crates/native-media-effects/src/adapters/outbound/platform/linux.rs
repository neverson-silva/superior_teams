//! Linux platform capability detection (Vulkan, OpenVINO NPU/GPU, CUDA, headless).
//!
//! Differentiates between device nodes / libraries present on the system
//! (`detected_backends`) and backends compiled & eligible for execution
//! (`eligible_backends`), explicitly handling Wayland, X11, and headless servers.

use std::path::Path;

use crate::domain::compute::HardwareBackend;

/// Runtime devices and session properties inspected on Linux hosts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LinuxRuntimeProbe {
    pub has_dri_render_node: bool,
    pub has_nvidia_device: bool,
    pub has_intel_npu_accel: bool,
    pub has_wayland: bool,
    pub has_x11: bool,
    pub headless: bool,
}

/// Probes Linux DRM/Vulkan, NVIDIA, Intel NPU (`/dev/accel`), and display server state.
pub fn probe_linux_runtimes() -> LinuxRuntimeProbe {
    let has_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    let has_x11 = std::env::var_os("DISPLAY").is_some();
    let headless = !has_wayland && !has_x11;

    let has_dri_render_node =
        Path::new("/dev/dri/renderD128").exists() || Path::new("/dev/dri").exists();
    let has_nvidia_device = Path::new("/dev/nvidia0").exists();
    let has_intel_npu_accel = Path::new("/dev/accel/accel0").exists();

    LinuxRuntimeProbe {
        has_dri_render_node,
        has_nvidia_device,
        has_intel_npu_accel,
        has_wayland,
        has_x11,
        headless,
    }
}

pub fn collect_backends(
    detected: &mut Vec<HardwareBackend>,
    eligible: &mut Vec<HardwareBackend>,
) -> bool {
    if cfg!(target_os = "linux") {
        let probe = probe_linux_runtimes();

        if probe.has_dri_render_node {
            detected.push(HardwareBackend::Wgpu);
            // wgpu compute shaders can run on Vulkan DRM render nodes even
            // in headless environments when a Vulkan ICD is present.
            eligible.push(HardwareBackend::Wgpu);
        }
        if probe.has_nvidia_device {
            detected.push(HardwareBackend::Cuda);
        }
        if probe.has_intel_npu_accel {
            detected.push(HardwareBackend::OpenVinoNpu);
        }
        return probe.headless;
    }
    false
}
