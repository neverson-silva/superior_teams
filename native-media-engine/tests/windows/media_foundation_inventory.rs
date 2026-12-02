#![cfg(target_os = "windows")]

use superiorteams_media_core::capability::{EvidenceLevel, ResourceKind};
use superiorteams_media_platform::collect_host_report;

#[test]
fn media_foundation_inventory_is_native_passive_and_reports_mft_results() {
    let report = collect_host_report();
    assert_eq!(report.platform, "windows");

    let camera_inventory = report
        .records_for(ResourceKind::Camera)
        .find(|record| record.backend == "media-foundation-camera-inventory")
        .expect("Media Foundation camera inventory record");
    assert_eq!(camera_inventory.evidence, EvidenceLevel::Probed);
    assert_eq!(
        camera_inventory.facts.get("activation_created").unwrap(),
        "false"
    );
    assert_eq!(
        camera_inventory.facts.get("stream_started").unwrap(),
        "false"
    );

    for (resource, backend) in [
        (ResourceKind::VideoEncoder, "media-foundation-video-encoder"),
        (ResourceKind::VideoDecoder, "media-foundation-video-decoder"),
    ] {
        for codec in ["h264", "hevc"] {
            let probe = report
                .records_for(resource)
                .find(|record| {
                    record.backend == backend
                        && record
                            .facts
                            .get("codec")
                            .is_some_and(|value| value == codec)
                        && record.facts.contains_key("transform_count")
                })
                .unwrap_or_else(|| panic!("{backend} probe for {codec}"));
            assert_eq!(probe.evidence, EvidenceLevel::Probed);
            assert_eq!(probe.facts.get("activation_created").unwrap(), "false");
        }
    }

    assert!(
        !report.capabilities.iter().any(|record| {
            matches!(
                record.resource,
                ResourceKind::Camera | ResourceKind::VideoEncoder | ResourceKind::VideoDecoder
            ) && record.evidence == EvidenceLevel::Failed
        }),
        "Media Foundation initialization or an inventory probe failed: {:#?}",
        report.capabilities
    );
}
