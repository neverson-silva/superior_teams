use superiorteams_media_core::{
    capability::{EvidenceLevel, ResourceKind},
    linux::{
        GpuProbe, LinuxRuntimeSnapshot, Probe, VK_EXT_EXTERNAL_MEMORY_DMA_BUF,
        VK_EXT_IMAGE_DRM_FORMAT_MODIFIER, VK_KHR_EXTERNAL_MEMORY_FD, build_report,
        vulkan_dmabuf_image_import_extensions_advertised,
    },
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
