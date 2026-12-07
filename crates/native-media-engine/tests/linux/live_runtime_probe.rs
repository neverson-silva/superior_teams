#![cfg(target_os = "linux")]

use superiorteams_media_core::capability::{EvidenceLevel, ResourceKind};
use superiorteams_media_platform::collect_host_report;

#[test]
fn live_probe_is_non_interactive_and_reports_linux_host() {
    let report = collect_host_report();

    assert_eq!(report.platform, "linux");
    assert!(report.os_version.is_some());
    assert!(report.records_for(ResourceKind::Session).next().is_some());
    assert!(
        report
            .records_for(ResourceKind::MediaServer)
            .next()
            .is_some()
    );
    assert!(
        report
            .records_for(ResourceKind::Compositor)
            .next()
            .is_some()
    );
    assert!(report.records_for(ResourceKind::Gpu).next().is_some());
    assert!(
        report
            .records_for(ResourceKind::ScreenCapture)
            .all(|record| { record.evidence != EvidenceLevel::Active })
    );
    assert!(
        report
            .records_for(ResourceKind::Camera)
            .all(|record| { record.evidence != EvidenceLevel::Active })
    );
    assert!(
        report
            .records_for(ResourceKind::Gpu)
            .all(|record| { record.evidence != EvidenceLevel::Active })
    );
    for resource in [ResourceKind::Microphone, ResourceKind::AudioPlayback] {
        assert!(report.records_for(resource).next().is_some());
        assert!(
            report
                .records_for(resource)
                .all(|record| { record.evidence != EvidenceLevel::Active })
        );
    }

    let session = report
        .records_for(ResourceKind::Session)
        .next()
        .unwrap()
        .facts
        .get("session")
        .unwrap();
    assert!(matches!(
        session.as_str(),
        "Wayland" | "X11" | "XWayland" | "Mixed" | "Headless" | "Unknown"
    ));
}
