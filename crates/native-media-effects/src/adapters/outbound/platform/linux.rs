//! Linux platform capability detection (Vulkan, OpenVINO NPU/GPU, CUDA, headless).
//!
//! Differentiates between device nodes / libraries present on the system
//! (`detected_backends`) and backends compiled & eligible for execution
//! (`eligible_backends`), explicitly handling Wayland, X11, and headless servers.

use std::path::Path;
use std::sync::OnceLock;

use crate::domain::compute::HardwareBackend;

/// Runtime devices and session properties inspected on Linux hosts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LinuxRuntimeProbe {
    pub has_dri_render_node: bool,
    pub has_hardware_vulkan_adapter: bool,
    pub has_nvidia_device: bool,
    pub has_intel_npu_accel: bool,
    pub has_wayland: bool,
    pub has_x11: bool,
    pub headless: bool,
}

/// Probes Linux DRM devices, an actual hardware Vulkan adapter, NVIDIA, Intel
/// NPU (`/dev/accel`), and display-server environment state.
pub fn probe_linux_runtimes() -> LinuxRuntimeProbe {
    let has_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    let has_x11 = std::env::var_os("DISPLAY").is_some();
    let headless = !has_wayland && !has_x11;

    let has_dri_render_node = Path::new("/dev/dri")
        .read_dir()
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .any(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with("renderD"))
        });
    let has_hardware_vulkan_adapter = hardware_vulkan_adapter_available();
    let has_nvidia_device = Path::new("/dev/nvidia0").exists();
    let has_intel_npu_accel = Path::new("/dev/accel/accel0").exists();

    LinuxRuntimeProbe {
        has_dri_render_node,
        has_hardware_vulkan_adapter,
        has_nvidia_device,
        has_intel_npu_accel,
        has_wayland,
        has_x11,
        headless,
    }
}

fn hardware_vulkan_adapter_available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = wgpu::Backends::VULKAN;
        let instance = wgpu::Instance::new(descriptor);
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }));
        adapter.is_ok_and(|adapter| {
            matches!(
                adapter.get_info().device_type,
                wgpu::DeviceType::DiscreteGpu | wgpu::DeviceType::IntegratedGpu
            )
        })
    })
}

pub fn collect_backends(
    detected: &mut Vec<HardwareBackend>,
    _eligible: &mut Vec<HardwareBackend>,
) -> bool {
    if cfg!(target_os = "linux") {
        let probe = probe_linux_runtimes();

        if probe.has_hardware_vulkan_adapter {
            detected.push(HardwareBackend::Wgpu);
        }
        if probe.has_nvidia_device {
            detected.push(HardwareBackend::Cuda);
        }
        let has_openvino_npu = {
            #[cfg(all(target_os = "linux", feature = "linux-openvino"))]
            {
                crate::adapters::outbound::video::openvino_segmentation::OpenVinoNpuSegmenter::runtime_exposes_npu()
            }
            #[cfg(not(all(target_os = "linux", feature = "linux-openvino")))]
            {
                false
            }
        };
        if probe.has_intel_npu_accel || has_openvino_npu {
            detected.push(HardwareBackend::OpenVinoNpu);
        }
        return probe.headless;
    }
    false
}
