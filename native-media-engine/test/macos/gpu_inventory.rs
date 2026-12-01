#![cfg(target_os = "macos")]

use superiorteams_media_core::capability::{EvidenceLevel, ResourceKind};
use superiorteams_media_platform::collect_host_report;

#[test]
fn macos_probe_enumerates_metal_devices_without_marking_them_active() {
    let report = collect_host_report();

    assert_eq!(report.platform, "macos");
    assert!(report.records_for(ResourceKind::Gpu).next().is_some());
    assert!(
        report
            .records_for(ResourceKind::Gpu)
            .all(|record| { record.evidence != EvidenceLevel::Active })
    );
    assert!(
        report
            .records_for(ResourceKind::VideoEncoder)
            .all(|record| { record.evidence != EvidenceLevel::Active })
    );
}
