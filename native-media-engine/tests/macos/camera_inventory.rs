#![cfg(target_os = "macos")]

use std::collections::HashSet;

use superiorteams_media_core::capability::{EvidenceLevel, ResourceKind};
use superiorteams_media_platform::collect_host_report;

#[test]
fn macos_probe_uses_avfoundation_inventory_without_starting_capture_or_prompting() {
    let report = collect_host_report();
    let cameras: Vec<_> = report.records_for(ResourceKind::Camera).collect();

    assert!(
        !cameras.is_empty(),
        "camera inventory result must be reported"
    );
    assert!(
        cameras
            .iter()
            .all(|record| record.backend == "avfoundation")
    );
    assert!(
        cameras
            .iter()
            .all(|record| record.evidence != EvidenceLevel::Active)
    );
    assert!(cameras.iter().any(|record| {
        record.facts.get("capture_started").map(String::as_str) == Some("false")
            && record.facts.get("permission_requested").map(String::as_str) == Some("false")
    }));
    let mut unique_ids = HashSet::new();
    for record in cameras
        .iter()
        .filter(|record| record.facts.contains_key("index"))
    {
        let unique_id = record
            .facts
            .get("unique_id")
            .filter(|unique_id| !unique_id.is_empty())
            .expect("every discovered camera has an AVFoundation unique ID");
        assert!(
            unique_ids.insert(unique_id),
            "AVFoundation unique IDs must distinguish cameras"
        );
    }
}

#[test]
fn macos_camera_inventory_preserves_existing_authorization_state() {
    let report = collect_host_report();
    let summary = report
        .records_for(ResourceKind::Camera)
        .find(|record| record.facts.contains_key("device_count"))
        .expect("AVFoundation must report the inventory result");

    assert!(matches!(
        summary.facts.get("authorization").map(String::as_str),
        Some("not_determined" | "restricted" | "denied" | "authorized" | "unknown")
    ));
}
