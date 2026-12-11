//! Windows platform capability detection (DirectX 12, DirectML, OpenVINO, QNN, CUDA).
//!
//! Differentiates between hardware/runtime libraries present on the system
//! (`detected_backends`) and backends compiled & eligible for execution
//! (`eligible_backends`). Never claims NPU execution merely because a DLL exists.

use std::path::Path;

use crate::domain::compute::HardwareBackend;

/// Runtime libraries inspected on Windows hosts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WindowsRuntimeProbe {
    pub directml_present: bool,
    pub cuda_present: bool,
    pub openvino_present: bool,
    pub qnn_present: bool,
    pub dx12_present: bool,
}

/// Probes installed Windows GPU/NPU runtime libraries without panicking or
/// requiring elevated privileges.
pub fn probe_windows_runtimes() -> WindowsRuntimeProbe {
    let sys32 = std::env::var_os("SystemRoot")
        .map(|root| Path::new(&root).join("System32"))
        .unwrap_or_else(|| Path::new(r"C:\Windows\System32").to_path_buf());

    let dx12_present = sys32.join("d3d12.dll").exists();
    let directml_present = sys32.join("DirectML.dll").exists();
    let cuda_present = sys32.join("nvcuda.dll").exists();
    let qnn_present = sys32.join("QnnHtp.dll").exists() || sys32.join("QnnSystem.dll").exists();
    let openvino_present =
        std::env::var_os("INTEL_OPENVINO_DIR").is_some() || sys32.join("openvino.dll").exists();

    WindowsRuntimeProbe {
        directml_present,
        cuda_present,
        openvino_present,
        qnn_present,
        dx12_present,
    }
}

pub fn collect_backends(
    detected: &mut Vec<HardwareBackend>,
    eligible: &mut Vec<HardwareBackend>,
) -> bool {
    if cfg!(target_os = "windows") {
        let probe = probe_windows_runtimes();

        if probe.dx12_present {
            detected.push(HardwareBackend::Wgpu);
            eligible.push(HardwareBackend::Wgpu);
        }
        if probe.directml_present {
            detected.push(HardwareBackend::DirectMl);
            if cfg!(feature = "bgmatte") {
                eligible.push(HardwareBackend::DirectMl);
            }
        }
        if probe.openvino_present {
            detected.push(HardwareBackend::OpenVinoNpu);
            detected.push(HardwareBackend::OpenVinoGpu);
        }
        if probe.qnn_present {
            detected.push(HardwareBackend::QualcommQnn);
        }
        if probe.cuda_present {
            detected.push(HardwareBackend::Cuda);
        }
    }
    false
}
