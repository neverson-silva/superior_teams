//! Runtime per-operation Linux hardware capability resolver.
//!
//! Enumerates every available NPU, Vulkan GPU adapter, DRM VA-API render node,
//! NVIDIA video codec node, and CPU fallback, validating each `(device, op)`
//! pair through real initialization and execution instead of selecting one
//! global GPU for the entire pipeline.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Instant;

use superiorteams_media_core::frame::{
    ColorRange, MatrixCoefficients, PixelFormat, VideoFormat, VideoFrame, VideoFrameMetadata,
    VideoPlaneLayout,
};

use crate::adapters::outbound::video::cpu_compositor::CpuVideoCompositor;
use crate::adapters::outbound::video::neural_segmentation::TractNeuralSegmenter;
use crate::adapters::outbound::video::wgpu_compositor::{WgpuAdapterSelector, WgpuVideoCompositor};
use crate::application::ports::outbound::{
    PersonSegmentationPort, SegmentationMask, VideoCompositorPort,
};
use crate::domain::capabilities::{
    HardwareCapabilityPlan, HardwareDeviceInfo, HardwareDeviceKind, HardwareOperation,
    OperationValidationState, resolve_capability_plan,
};
use crate::domain::compute::QualityProfile;
use crate::domain::video::{BackgroundMode, BlurIntensity, VideoEffectsConfig};

/// Enumerates and validates all Linux hardware devices independently per
/// [`HardwareOperation`].
pub fn resolve_linux_hardware_capabilities() -> HardwareCapabilityPlan {
    let mut devices = Vec::new();

    if let Some(npu) = probe_npu_device() {
        devices.push(npu);
    }

    devices.extend(probe_vulkan_gpu_devices());
    devices.extend(probe_nvidia_video_codec_devices());
    devices.extend(probe_vaapi_render_node_devices());
    devices.push(probe_cpu_device());

    resolve_capability_plan(devices)
}

fn synthetic_rgba_frame(width: u32, height: u32, sequence: u64) -> VideoFrame {
    let stride = (width as usize) * 4;
    let pixels = vec![128_u8; stride * (height as usize)];
    let metadata = VideoFrameMetadata {
        sequence,
        timestamp_ns: sequence * 33_333_333,
        clock_domain: superiorteams_media_core::clock::TimestampClockDomain::Unknown,
        format: VideoFormat {
            width,
            height,
            pixel_format: PixelFormat::Rgba8,
            bit_depth: 8,
            colorimetry: superiorteams_media_core::frame::Colorimetry {
                range: ColorRange::Full,
                matrix: MatrixCoefficients::Bt709,
                ..Default::default()
            },
            planes: vec![VideoPlaneLayout {
                row_stride: stride,
                rows: height as usize,
                offset: Some(0),
            }],
        },
    };
    VideoFrame::from_cpu(metadata, Arc::from(pixels)).expect("valid synthetic RGBA frame")
}

fn synthetic_mask(width: u32, height: u32) -> SegmentationMask {
    SegmentationMask {
        width,
        height,
        timestamp_ns: 0,
        data: vec![200_u8; (width as usize) * (height as usize)],
        probabilities: None,
        is_alpha_matte: false,
    }
}

fn probe_npu_device() -> Option<HardwareDeviceInfo> {
    let has_accel = Path::new("/dev/accel/accel0").exists();
    #[cfg(feature = "linux-openvino")]
    let runtime_exposes =
        crate::adapters::outbound::video::openvino_segmentation::OpenVinoNpuSegmenter::runtime_exposes_npu();
    #[cfg(not(feature = "linux-openvino"))]
    let runtime_exposes = false;

    if !has_accel && !runtime_exposes {
        return None;
    }

    let mut capabilities = BTreeMap::new();
    #[cfg(feature = "linux-openvino")]
    {
        let init_started = Instant::now();
        match crate::adapters::outbound::video::openvino_segmentation::OpenVinoNpuSegmenter::try_new(
        ) {
            Ok(mut segmenter) => {
                let init_ms = init_started.elapsed().as_secs_f64() * 1000.0;
                let frame = synthetic_rgba_frame(320, 180, 1);
                let run_started = Instant::now();
                let res = segmenter.segment(&frame);
                let sample_ms = run_started.elapsed().as_secs_f64() * 1000.0;
                let state = match res {
                    Ok(_) => OperationValidationState::RuntimeValidated {
                        backend: "openvino-npu".to_owned(),
                        init_ms,
                        sample_ms,
                    },
                    Err(error) => OperationValidationState::Unavailable {
                        reason: error.to_string(),
                    },
                };
                capabilities.insert(HardwareOperation::OnnxInference, state.clone());
                capabilities.insert(HardwareOperation::Segmentation, state);
            }
            Err(error) => {
                let reason = error.to_string();
                capabilities.insert(
                    HardwareOperation::OnnxInference,
                    OperationValidationState::Unavailable {
                        reason: reason.clone(),
                    },
                );
                capabilities.insert(
                    HardwareOperation::Segmentation,
                    OperationValidationState::Unavailable { reason },
                );
            }
        }
    }
    #[cfg(not(feature = "linux-openvino"))]
    {
        let reason = "feature linux-openvino not compiled".to_owned();
        capabilities.insert(
            HardwareOperation::OnnxInference,
            OperationValidationState::Unavailable {
                reason: reason.clone(),
            },
        );
        capabilities.insert(
            HardwareOperation::Segmentation,
            OperationValidationState::Unavailable { reason },
        );
    }

    Some(HardwareDeviceInfo {
        id: "npu:/dev/accel/accel0".to_owned(),
        name: "Intel NPU (OpenVINO)".to_owned(),
        kind: HardwareDeviceKind::Npu,
        vendor_id: 0x8086,
        device_id: 0,
        driver: "openvino".to_owned(),
        supports_dma_buf: false,
        capabilities,
    })
}

fn probe_vulkan_gpu_devices() -> Vec<HardwareDeviceInfo> {
    let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
    descriptor.backends = wgpu::Backends::VULKAN;
    let instance = wgpu::Instance::new(descriptor);
    let adapters = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN));
    let mut devices = Vec::new();
    let sample_frame = synthetic_rgba_frame(640, 360, 1);
    let sample_mask = synthetic_mask(256, 256);

    for (index, adapter) in adapters.into_iter().enumerate() {
        let info = adapter.get_info();
        let kind = match info.device_type {
            wgpu::DeviceType::DiscreteGpu => HardwareDeviceKind::DiscreteGpu,
            wgpu::DeviceType::IntegratedGpu => HardwareDeviceKind::IntegratedGpu,
            wgpu::DeviceType::Cpu => continue,
            _ => HardwareDeviceKind::VirtualOrOther,
        };
        let selector = WgpuAdapterSelector::VendorDevice {
            vendor_id: info.vendor,
            device_id: info.device,
        };
        let mut capabilities = BTreeMap::new();

        // 1. Compute / Compositing / Blur / Background Replacement / FormatConversion / Scaling
        let init_started = Instant::now();
        let mut compositor = WgpuVideoCompositor::with_adapter_selector(false, selector);
        let init_ms = init_started.elapsed().as_secs_f64() * 1000.0;
        if compositor.is_hardware_gpu() {
            let mut blur_cfg = VideoEffectsConfig::default();
            blur_cfg.background = BackgroundMode::Blur(BlurIntensity::Medium);
            let run_started = Instant::now();
            let blur_ok = compositor
                .compose(sample_frame.clone(), Some(&sample_mask), &blur_cfg)
                .is_ok();
            let blur_ms = run_started.elapsed().as_secs_f64() * 1000.0;

            let mut repl_cfg = VideoEffectsConfig::default();
            repl_cfg.background = BackgroundMode::SolidColor {
                r: 24,
                g: 48,
                b: 96,
            };
            let repl_started = Instant::now();
            let repl_ok = compositor
                .compose(sample_frame.clone(), Some(&sample_mask), &repl_cfg)
                .is_ok();
            let repl_ms = repl_started.elapsed().as_secs_f64() * 1000.0;

            if blur_ok {
                capabilities.insert(
                    HardwareOperation::Compute,
                    OperationValidationState::RuntimeValidated {
                        backend: "wgpu-vulkan".to_owned(),
                        init_ms,
                        sample_ms: blur_ms,
                    },
                );
                capabilities.insert(
                    HardwareOperation::BackgroundBlur,
                    OperationValidationState::RuntimeValidated {
                        backend: "wgpu-vulkan".to_owned(),
                        init_ms,
                        sample_ms: blur_ms,
                    },
                );
                capabilities.insert(
                    HardwareOperation::Compositing,
                    OperationValidationState::RuntimeValidated {
                        backend: "wgpu-vulkan".to_owned(),
                        init_ms,
                        sample_ms: blur_ms,
                    },
                );
                capabilities.insert(
                    HardwareOperation::FormatConversion,
                    OperationValidationState::Detected {
                        backend: "wgpu-vulkan-compute".to_owned(),
                    },
                );
                capabilities.insert(
                    HardwareOperation::Scaling,
                    OperationValidationState::Detected {
                        backend: "wgpu-vulkan-compute".to_owned(),
                    },
                );
            } else {
                let reason = "wgpu blur validation failed".to_owned();
                capabilities.insert(
                    HardwareOperation::BackgroundBlur,
                    OperationValidationState::Unavailable {
                        reason: reason.clone(),
                    },
                );
                capabilities.insert(
                    HardwareOperation::Compositing,
                    OperationValidationState::Unavailable { reason },
                );
            }
            if repl_ok {
                capabilities.insert(
                    HardwareOperation::BackgroundReplacement,
                    OperationValidationState::RuntimeValidated {
                        backend: "wgpu-vulkan".to_owned(),
                        init_ms,
                        sample_ms: repl_ms,
                    },
                );
            } else {
                capabilities.insert(
                    HardwareOperation::BackgroundReplacement,
                    OperationValidationState::Unavailable {
                        reason: "wgpu background replacement validation failed".to_owned(),
                    },
                );
            }
        } else {
            let reason = "wgpu device initialization failed".to_owned();
            for op in [
                HardwareOperation::Compute,
                HardwareOperation::BackgroundBlur,
                HardwareOperation::BackgroundReplacement,
                HardwareOperation::Compositing,
            ] {
                capabilities.insert(
                    op,
                    OperationValidationState::Unavailable {
                        reason: reason.clone(),
                    },
                );
            }
        }

        // 2. ONNX Inference / Segmentation via WGPU compute
        #[cfg(feature = "linux-wgpu-inference")]
        {
            let seg_init_started = Instant::now();
            match crate::adapters::outbound::video::wgpu_segmentation::WgpuOnnxSegmenter::try_new_with_selector(selector) {
                Ok(mut seg) => {
                    let seg_init_ms = seg_init_started.elapsed().as_secs_f64() * 1000.0;
                    let seg_run_started = Instant::now();
                    let seg_res = seg.segment(&sample_frame);
                    let seg_ms = seg_run_started.elapsed().as_secs_f64() * 1000.0;
                    let state = match seg_res {
                        Ok(_) => OperationValidationState::RuntimeValidated {
                            backend: "wgpu-onnx-vulkan".to_owned(),
                            init_ms: seg_init_ms,
                            sample_ms: seg_ms,
                        },
                        Err(error) => OperationValidationState::Unavailable {
                            reason: error.to_string(),
                        },
                    };
                    capabilities.insert(HardwareOperation::OnnxInference, state.clone());
                    capabilities.insert(HardwareOperation::Segmentation, state);
                }
                Err(error) => {
                    let reason = error.to_string();
                    capabilities.insert(
                        HardwareOperation::OnnxInference,
                        OperationValidationState::Unavailable {
                            reason: reason.clone(),
                        },
                    );
                    capabilities.insert(
                        HardwareOperation::Segmentation,
                        OperationValidationState::Unavailable { reason },
                    );
                }
            }
        }

        // 3. Video Encode / Decode for this physical GPU is evaluated separately
        //    so lack of NVENC/NVDEC never disables compute/effects on the GPU.
        if info.vendor == 0x10de {
            capabilities.insert(HardwareOperation::Encoding, probe_nvenc_encode());
            capabilities.insert(HardwareOperation::Decoding, probe_nvdec_decode());
        } else if let Some(render_node) = matching_drm_render_node(info.vendor, info.device) {
            capabilities.insert(
                HardwareOperation::Encoding,
                probe_vaapi_encode(&render_node),
            );
            capabilities.insert(
                HardwareOperation::Decoding,
                probe_vaapi_decode(&render_node),
            );
        }

        devices.push(HardwareDeviceInfo {
            id: format!("vulkan:{:04x}:{:04x}:{index}", info.vendor, info.device),
            name: info.name,
            kind,
            vendor_id: info.vendor,
            device_id: info.device,
            driver: format!("{} {}", info.driver, info.driver_info)
                .trim()
                .to_owned(),
            supports_dma_buf: Path::new("/dev/dri").exists(),
            capabilities,
        });
    }

    devices
}

fn probe_nvidia_video_codec_devices() -> Vec<HardwareDeviceInfo> {
    // Already merged into the Vulkan NVIDIA adapter entry when enumerated.
    Vec::new()
}

fn probe_vaapi_render_node_devices() -> Vec<HardwareDeviceInfo> {
    // Already merged into the Vulkan adapter entry when vendor/device match.
    Vec::new()
}

fn matching_drm_render_node(vendor_id: u32, device_id: u32) -> Option<PathBuf> {
    let entries = std::fs::read_dir("/sys/class/drm").ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !name_str.starts_with("renderD") {
            continue;
        }
        let dev_dir = entry.path().join("device");
        let v = std::fs::read_to_string(dev_dir.join("vendor")).ok()?;
        let d = std::fs::read_to_string(dev_dir.join("device")).ok()?;
        let v_id = u32::from_str_radix(v.trim().trim_start_matches("0x"), 16).ok()?;
        let d_id = u32::from_str_radix(d.trim().trim_start_matches("0x"), 16).ok()?;
        if v_id == vendor_id && d_id == device_id {
            return Some(PathBuf::from("/dev/dri").join(name_str));
        }
    }
    None
}

fn probe_nvenc_encode() -> OperationValidationState {
    let started = Instant::now();
    let ok = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=640x360:d=0.1:r=30",
            "-c:v",
            "h264_nvenc",
            "-frames:v",
            "1",
            "-f",
            "null",
            "-",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    if ok {
        OperationValidationState::RuntimeValidated {
            backend: "h264_nvenc".to_owned(),
            init_ms: ms,
            sample_ms: ms,
        }
    } else {
        OperationValidationState::Unavailable {
            reason: "h264_nvenc unsupported or unavailable on this GPU".to_owned(),
        }
    }
}

fn probe_nvdec_decode() -> OperationValidationState {
    let started = Instant::now();
    let ok = Command::new("sh")
        .arg("-c")
        .arg("ffmpeg -hide_banner -loglevel error -f lavfi -i color=c=black:s=640x360:d=0.1:r=30 -c:v libx264 -frames:v 1 -f h264 - 2>/dev/null | ffmpeg -hide_banner -loglevel error -hwaccel cuda -hwaccel_device 0 -f h264 -i pipe:0 -frames:v 1 -f null - >/dev/null 2>&1")
        .status()
        .is_ok_and(|s| s.success());
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    if ok {
        OperationValidationState::RuntimeValidated {
            backend: "nvdec-cuda".to_owned(),
            init_ms: ms,
            sample_ms: ms,
        }
    } else {
        OperationValidationState::Unavailable {
            reason: "nvdec/cuda H.264 decode unavailable or unsupported".to_owned(),
        }
    }
}

fn probe_vaapi_encode(render_node: &Path) -> OperationValidationState {
    let node = render_node.display().to_string();
    let started = Instant::now();
    let ok = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=640x360:d=0.1:r=30",
            "-vaapi_device",
            &node,
            "-vf",
            "format=nv12,hwupload",
            "-c:v",
            "h264_vaapi",
            "-frames:v",
            "1",
            "-f",
            "null",
            "-",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    if ok {
        OperationValidationState::RuntimeValidated {
            backend: format!("h264_vaapi ({node})"),
            init_ms: ms,
            sample_ms: ms,
        }
    } else {
        OperationValidationState::Unavailable {
            reason: format!("h264_vaapi failed on {node}"),
        }
    }
}

fn probe_vaapi_decode(render_node: &Path) -> OperationValidationState {
    let node = render_node.display().to_string();
    let cmd = format!(
        "ffmpeg -hide_banner -loglevel error -f lavfi -i color=c=black:s=640x360:d=0.1:r=30 -vaapi_device {node} -vf format=nv12,hwupload -c:v h264_vaapi -frames:v 1 -f h264 - 2>/dev/null | ffmpeg -hide_banner -loglevel error -hwaccel vaapi -hwaccel_device {node} -f h264 -i pipe:0 -frames:v 1 -f null - >/dev/null 2>&1"
    );
    let started = Instant::now();
    let ok = Command::new("sh")
        .args(["-c", &cmd])
        .status()
        .is_ok_and(|s| s.success());
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    if ok {
        OperationValidationState::RuntimeValidated {
            backend: format!("vaapi-decode ({node})"),
            init_ms: ms,
            sample_ms: ms,
        }
    } else {
        OperationValidationState::Unavailable {
            reason: format!("vaapi decode failed on {node}"),
        }
    }
}

fn probe_cpu_device() -> HardwareDeviceInfo {
    let mut capabilities = BTreeMap::new();
    let sample_frame = synthetic_rgba_frame(640, 360, 1);
    let sample_mask = synthetic_mask(256, 256);

    let mut comp = CpuVideoCompositor::new();
    let mut blur_cfg = VideoEffectsConfig::default();
    blur_cfg.background = BackgroundMode::Blur(BlurIntensity::Medium);
    let blur_started = Instant::now();
    let blur_ok = comp
        .compose(sample_frame.clone(), Some(&sample_mask), &blur_cfg)
        .is_ok();
    let blur_ms = blur_started.elapsed().as_secs_f64() * 1000.0;

    let mut repl_cfg = VideoEffectsConfig::default();
    repl_cfg.background = BackgroundMode::SolidColor {
        r: 24,
        g: 48,
        b: 96,
    };
    let repl_started = Instant::now();
    let repl_ok = comp
        .compose(sample_frame.clone(), Some(&sample_mask), &repl_cfg)
        .is_ok();
    let repl_ms = repl_started.elapsed().as_secs_f64() * 1000.0;

    if blur_ok {
        capabilities.insert(
            HardwareOperation::Compute,
            OperationValidationState::RuntimeValidated {
                backend: "cpu-simd".to_owned(),
                init_ms: 0.0,
                sample_ms: blur_ms,
            },
        );
        capabilities.insert(
            HardwareOperation::BackgroundBlur,
            OperationValidationState::RuntimeValidated {
                backend: "cpu-simd".to_owned(),
                init_ms: 0.0,
                sample_ms: blur_ms,
            },
        );
        capabilities.insert(
            HardwareOperation::Compositing,
            OperationValidationState::RuntimeValidated {
                backend: "cpu-simd".to_owned(),
                init_ms: 0.0,
                sample_ms: blur_ms,
            },
        );
    }
    if repl_ok {
        capabilities.insert(
            HardwareOperation::BackgroundReplacement,
            OperationValidationState::RuntimeValidated {
                backend: "cpu-simd".to_owned(),
                init_ms: 0.0,
                sample_ms: repl_ms,
            },
        );
    }
    capabilities.insert(
        HardwareOperation::FormatConversion,
        OperationValidationState::Detected {
            backend: "cpu-fixed-point".to_owned(),
        },
    );
    capabilities.insert(
        HardwareOperation::Scaling,
        OperationValidationState::Detected {
            backend: "cpu-bilinear".to_owned(),
        },
    );

    let seg_init_started = Instant::now();
    if let Ok(mut seg) = TractNeuralSegmenter::with_quality(QualityProfile::Auto) {
        let init_ms = seg_init_started.elapsed().as_secs_f64() * 1000.0;
        let run_started = Instant::now();
        let res = seg.segment(&sample_frame);
        let sample_ms = run_started.elapsed().as_secs_f64() * 1000.0;
        if res.is_ok() {
            let state = OperationValidationState::RuntimeValidated {
                backend: format!("tract-onnx ({:?})", seg.backend()),
                init_ms,
                sample_ms,
            };
            capabilities.insert(HardwareOperation::OnnxInference, state.clone());
            capabilities.insert(HardwareOperation::Segmentation, state);
        }
    }
    capabilities.insert(
        HardwareOperation::Encoding,
        OperationValidationState::Detected {
            backend: "openh264-software".to_owned(),
        },
    );
    capabilities.insert(
        HardwareOperation::Decoding,
        OperationValidationState::Detected {
            backend: "openh264-software".to_owned(),
        },
    );

    HardwareDeviceInfo {
        id: "cpu:host".to_owned(),
        name: "Host CPU".to_owned(),
        kind: HardwareDeviceKind::Cpu,
        vendor_id: 0,
        device_id: 0,
        driver: std::env::consts::ARCH.to_owned(),
        supports_dma_buf: false,
        capabilities,
    }
}
