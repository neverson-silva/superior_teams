use std::collections::BTreeMap;

use superiorteams_media_core::capability::{EvidenceLevel, ResourceKind};
use superiorteams_media_platform::linux_model::{LinuxRuntimeSnapshot, Probe, build_report};

#[test]
fn x11_extension_inventory_keeps_present_and_absent_distinct() {
    let snapshot = LinuxRuntimeSnapshot {
        x11_extensions: BTreeMap::from([
            ("Composite".to_owned(), Probe::Connected(true)),
            ("MIT-SHM".to_owned(), Probe::Connected(false)),
        ]),
        ..Default::default()
    };
    let report = build_report(&snapshot, "x86_64");
    let session = report.records_for(ResourceKind::Session).next().unwrap();

    assert_eq!(session.facts["x11_extension_Composite"], "present");
    assert_eq!(session.facts["x11_extension_MIT-SHM"], "absent");
    assert_eq!(session.evidence, EvidenceLevel::Unknown);
}

#[test]
fn failed_extension_query_preserves_its_error_without_claiming_absence() {
    let snapshot = LinuxRuntimeSnapshot {
        x11_extensions: BTreeMap::from([(
            "DAMAGE".to_owned(),
            Probe::Failed("X11 request failed".to_owned()),
        )]),
        ..Default::default()
    };
    let report = build_report(&snapshot, "x86_64");
    let session = report.records_for(ResourceKind::Session).next().unwrap();

    assert_eq!(
        session.facts["x11_extension_DAMAGE"],
        "failed:X11 request failed"
    );
}

#[test]
fn extension_queries_are_not_treated_as_active_screen_capture() {
    let snapshot = LinuxRuntimeSnapshot {
        x11_extensions: BTreeMap::from([("Composite".to_owned(), Probe::Connected(true))]),
        ..Default::default()
    };
    let report = build_report(&snapshot, "x86_64");

    assert!(
        report
            .records_for(ResourceKind::ScreenCapture)
            .all(|record| record.evidence != EvidenceLevel::Active)
    );
}
