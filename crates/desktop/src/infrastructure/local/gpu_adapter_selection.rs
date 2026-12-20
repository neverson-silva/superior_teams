//! Select GPUI's preferred Linux adapter through its published override.

use gpui_renderer_wgpu::wgpu::{self, DeviceType};
use std::{os::unix::process::CommandExt, process::Command};

const GPUI_DEVICE_ID: &str = "GPUI_DEVICE_ID";

pub(crate) fn configure_gpui_gpu_preference() {
    // Keep an explicit user or launcher choice authoritative.
    if std::env::var_os(GPUI_DEVICE_ID).is_some() {
        return;
    }

    // Use the same instance backends as GPUI's Linux renderer, so the selected
    // PCI device ID is known to the renderer that will create the window.
    let instance = gpui_renderer_wgpu::WgpuContext::instance(None);
    let adapters =
        gpui::block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN | wgpu::Backends::GL));
    if adapters.len() < 2 {
        return;
    }

    let adapter_infos = adapters
        .iter()
        .map(wgpu::Adapter::get_info)
        .collect::<Vec<_>>();
    let selected = adapter_infos
        .iter()
        .filter(|info| info.device != 0 && info.device <= u16::MAX as u32)
        .min_by_key(|info| device_type_priority(info.device_type));

    let Some((device_id, vendor_id, device_type, name)) = selected.map(|info| {
        (
            info.device,
            info.vendor,
            info.device_type,
            info.name.clone(),
        )
    }) else {
        return;
    };

    // GPUI's public override contains only the PCI device ID. Do not set it if
    // more than one adapter has that ID, since it could not target one safely.
    let matching_adapters = adapter_infos
        .iter()
        .filter(|info| info.device == device_id)
        .count();
    if matching_adapters != 1 {
        eprintln!(
            "[gpu-selection] automatic preference skipped: PCI device ID {device_id:04x} matches {matching_adapters} adapters"
        );
        return;
    }

    // Leave CPU adapters to GPUI's normal last-resort behavior. For hardware,
    // prefer Discrete > Integrated > Other > Virtual. GPUI validates the
    // selected device against the actual window surface and then tries its
    // upstream fallbacks.
    if device_type == DeviceType::Cpu {
        return;
    }

    let device_id = format!("{device_id:04x}");
    drop(adapter_infos);
    drop(adapters);
    drop(instance);

    eprintln!(
        "[gpu-selection] requesting GPUI_DEVICE_ID={device_id}; preferred adapter={name} type={device_type:?} vendor={vendor_id:04x}"
    );

    // Rust 2024 makes mutating process environment unsafe because other
    // threads may read it concurrently. Re-exec this same process image with
    // the official GPUI override in its inherited environment instead. The
    // first image has not initialized GPUI or application workers yet, and
    // exec replaces it without creating a second concurrent app instance.
    let executable = match std::env::current_exe() {
        Ok(executable) => executable,
        Err(error) => {
            eprintln!(
                "[gpu-selection] could not locate executable for preference restart: {error}; using GPUI default"
            );
            return;
        }
    };
    let mut command = Command::new(executable);
    command
        .args(std::env::args_os().skip(1))
        .env(GPUI_DEVICE_ID, device_id);
    let error = command.exec();
    eprintln!("[gpu-selection] could not re-exec with GPUI_DEVICE_ID: {error}; using GPUI default");
}

fn device_type_priority(device_type: DeviceType) -> u8 {
    match device_type {
        DeviceType::DiscreteGpu => 0,
        DeviceType::IntegratedGpu => 1,
        DeviceType::Other => 2,
        DeviceType::VirtualGpu => 3,
        DeviceType::Cpu => 4,
    }
}
