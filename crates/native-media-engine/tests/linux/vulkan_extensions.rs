use superiorteams_media_core::capability::{EvidenceLevel, ResourceKind};
use superiorteams_media_platform::linux_model::{
    GpuProbe, LinuxRuntimeSnapshot, Probe, VK_EXT_EXTERNAL_MEMORY_DMA_BUF,
    VK_EXT_IMAGE_DRM_FORMAT_MODIFIER, VK_KHR_EXTERNAL_MEMORY_FD, VK_KHR_VIDEO_DECODE_H264,
    VK_KHR_VIDEO_DECODE_QUEUE, VK_KHR_VIDEO_ENCODE_H264, VK_KHR_VIDEO_ENCODE_QUEUE,
    VK_KHR_VIDEO_QUEUE, build_report, vulkan_dmabuf_image_import_extensions_advertised,
};

fn required_extensions() -> Vec<String> {
    [
        VK_KHR_EXTERNAL_MEMORY_FD,
        VK_EXT_EXTERNAL_MEMORY_DMA_BUF,
        VK_EXT_IMAGE_DRM_FORMAT_MODIFIER,
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

#[test]
fn dma_buf_image_import_is_advertised_only_when_all_required_extensions_exist() {
    assert!(vulkan_dmabuf_image_import_extensions_advertised(
        &required_extensions()
    ));
}

#[test]
fn every_missing_required_extension_keeps_the_import_path_unadvertised() {
    for missing in [
        VK_KHR_EXTERNAL_MEMORY_FD,
        VK_EXT_EXTERNAL_MEMORY_DMA_BUF,
        VK_EXT_IMAGE_DRM_FORMAT_MODIFIER,
    ] {
        let extensions: Vec<_> = required_extensions()
            .into_iter()
            .filter(|extension| extension != missing)
            .collect();
        assert!(
            !vulkan_dmabuf_image_import_extensions_advertised(&extensions),
            "missing {missing}"
        );
    }
}

#[test]
fn advertised_vulkan_extensions_do_not_claim_a_dma_buf_import_was_tested() {
    let extensions = required_extensions();
    let snapshot = LinuxRuntimeSnapshot {
        gpus: vec![GpuProbe {
            vendor: "AMD".into(),
            device: "GPU 0".into(),
            device_type: "discrete".into(),
            driver_version_raw: Some(17),
            api_version: Some("1.3.0".into()),
            vulkan_loader: Probe::Connected(()),
            physical_device: Probe::Connected(()),
            vulkan_device_extensions: Probe::Connected(extensions),
            logical_device_created: false,
            logical_device_creation: Probe::NotAttempted,
            vaapi: Vec::new(),
            nvenc: Vec::new(),
            nvdec: Vec::new(),
            active_in_pipeline: false,
        }],
        ..LinuxRuntimeSnapshot::default()
    };

    let report = build_report(&snapshot, "x86_64");
    let gpu = report.records_for(ResourceKind::Gpu).next().unwrap();
    assert_eq!(gpu.evidence, EvidenceLevel::Probed);
    assert_eq!(
        gpu.facts["dmabuf_image_import_extensions_advertised"],
        "true"
    );
    assert_eq!(gpu.facts["device_extension_count"], "3");
    assert_eq!(gpu.facts["vulkan_video_queue_advertised"], "false");
    assert_eq!(gpu.facts["vulkan_video_encode_queue_advertised"], "false");
    assert_eq!(gpu.facts["vulkan_video_decode_queue_advertised"], "false");

    let shared_frame = report
        .records_for(ResourceKind::SharedFrame)
        .next()
        .unwrap();
    assert_eq!(shared_frame.evidence, EvidenceLevel::Unknown);
    assert_eq!(
        shared_frame.reason.as_deref(),
        Some("no DMA-BUF import probe was supplied")
    );
}

#[test]
fn reports_vulkan_video_queue_and_h264_extensions_without_claiming_an_active_codec() {
    let extensions = [
        VK_KHR_VIDEO_QUEUE,
        VK_KHR_VIDEO_ENCODE_QUEUE,
        VK_KHR_VIDEO_DECODE_QUEUE,
        VK_KHR_VIDEO_ENCODE_H264,
        VK_KHR_VIDEO_DECODE_H264,
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    let snapshot = LinuxRuntimeSnapshot {
        gpus: vec![GpuProbe {
            vendor: "NVIDIA".into(),
            device: "GPU with advertised Vulkan Video".into(),
            device_type: "discrete".into(),
            driver_version_raw: Some(1),
            api_version: Some("1.4.0".into()),
            vulkan_loader: Probe::Connected(()),
            physical_device: Probe::Connected(()),
            vulkan_device_extensions: Probe::Connected(extensions),
            logical_device_created: false,
            logical_device_creation: Probe::NotAttempted,
            vaapi: Vec::new(),
            nvenc: Vec::new(),
            nvdec: Vec::new(),
            active_in_pipeline: false,
        }],
        ..LinuxRuntimeSnapshot::default()
    };

    let report = build_report(&snapshot, "x86_64");
    let gpu = report.records_for(ResourceKind::Gpu).next().unwrap();
    assert_eq!(gpu.facts["vulkan_video_queue_advertised"], "true");
    assert_eq!(gpu.facts["vulkan_video_encode_queue_advertised"], "true");
    assert_eq!(gpu.facts["vulkan_video_decode_queue_advertised"], "true");
    assert_eq!(gpu.facts["vulkan_video_h264_encode_advertised"], "true");
    assert_eq!(gpu.facts["vulkan_video_h264_decode_advertised"], "true");
    assert_eq!(gpu.evidence, EvidenceLevel::Probed);
}

#[test]
fn logical_device_probe_is_reported_without_claiming_active_gpu_use() {
    let snapshot = LinuxRuntimeSnapshot {
        gpus: vec![GpuProbe {
            vendor: "Mesa".into(),
            device: "llvmpipe".into(),
            device_type: "cpu".into(),
            driver_version_raw: Some(1),
            api_version: Some("1.3.0".into()),
            vulkan_loader: Probe::Connected(()),
            physical_device: Probe::Connected(()),
            vulkan_device_extensions: Probe::Connected(Vec::new()),
            logical_device_created: true,
            logical_device_creation: Probe::Connected(()),
            vaapi: Vec::new(),
            nvenc: Vec::new(),
            nvdec: Vec::new(),
            active_in_pipeline: false,
        }],
        ..LinuxRuntimeSnapshot::default()
    };

    let report = build_report(&snapshot, "aarch64");
    let gpu = report.records_for(ResourceKind::Gpu).next().unwrap();
    assert_eq!(gpu.evidence, EvidenceLevel::Probed);
    assert_eq!(gpu.facts["logical_device_probe"], "present");
    assert_eq!(gpu.facts["device_type"], "cpu");
}

#[test]
fn logical_device_failure_preserves_the_driver_error_in_the_report() {
    let snapshot = LinuxRuntimeSnapshot {
        gpus: vec![GpuProbe {
            vendor: "AMD".into(),
            device: "GPU 0".into(),
            device_type: "discrete".into(),
            driver_version_raw: None,
            api_version: None,
            vulkan_loader: Probe::Connected(()),
            physical_device: Probe::Connected(()),
            vulkan_device_extensions: Probe::Connected(Vec::new()),
            logical_device_created: false,
            logical_device_creation: Probe::Failed(
                "Vulkan logical-device creation failed: ERROR_DEVICE_LOST".into(),
            ),
            vaapi: Vec::new(),
            nvenc: Vec::new(),
            nvdec: Vec::new(),
            active_in_pipeline: false,
        }],
        ..LinuxRuntimeSnapshot::default()
    };

    let report = build_report(&snapshot, "x86_64");
    let gpu = report.records_for(ResourceKind::Gpu).next().unwrap();
    assert_eq!(gpu.evidence, EvidenceLevel::Failed);
    assert_eq!(
        gpu.reason.as_deref(),
        Some("Vulkan logical-device creation failed: ERROR_DEVICE_LOST")
    );
}
