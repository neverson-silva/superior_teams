#![cfg(target_os = "macos")]

use superiorteams_media_core::capability::{EvidenceLevel, ResourceKind};
use superiorteams_media_engine::{AudioDirection, AudioEndpoints, MediaEngine};
use superiorteams_media_platform::collect_host_report;

#[test]
fn core_audio_inventory_reports_input_and_output_without_starting_streams() {
    let report = collect_host_report();

    for resource in [ResourceKind::Microphone, ResourceKind::AudioPlayback] {
        let records: Vec<_> = report.records_for(resource).collect();
        assert!(
            !records.is_empty(),
            "missing CoreAudio inventory for {resource:?}"
        );
        assert!(records.iter().all(|record| record.backend == "core-audio"));
        assert!(
            records
                .iter()
                .all(|record| record.evidence != EvidenceLevel::Active)
        );
        let summary = records
            .iter()
            .find(|record| record.facts.contains_key("device_count"))
            .expect("CoreAudio must include a discovery summary");
        assert_eq!(
            summary.facts.get("stream_started").map(String::as_str),
            Some("false")
        );
        assert_eq!(
            summary
                .facts
                .get("permission_requested")
                .map(String::as_str),
            Some("false")
        );
    }
}

#[test]
fn core_audio_device_list_marks_defaults_and_directions() {
    let devices = MediaEngine::for_host()
        .devices()
        .discover_devices(AudioEndpoints)
        .expect("CoreAudio inventory should complete through the public facade");
    assert!(devices.iter().all(|device| matches!(
        device.direction,
        AudioDirection::Input | AudioDirection::Output
    )));
    assert!(devices.iter().all(|device| !device.name.trim().is_empty()));
    assert!(devices.iter().all(|device| {
        device
            .id
            .strip_prefix("coreaudio:")
            .and_then(|id| id.parse::<u32>().ok())
            .is_some_and(|id| id != 0)
    }));
    assert!(
        devices
            .iter()
            .filter(|device| device.direction == AudioDirection::Input && device.is_default)
            .count()
            <= 1
    );
    assert!(
        devices
            .iter()
            .filter(|device| device.direction == AudioDirection::Output && device.is_default)
            .count()
            <= 1
    );
}

#[test]
fn microphone_permission_status_is_reported_without_requesting_access() {
    let report = collect_host_report();
    let summary = report
        .records_for(ResourceKind::Microphone)
        .find(|record| record.facts.contains_key("device_count"))
        .expect("CoreAudio microphone summary must exist");

    assert!(matches!(
        summary.facts.get("authorization").map(String::as_str),
        Some("not_determined" | "restricted" | "denied" | "authorized" | "unknown")
    ));
    assert_eq!(
        summary
            .facts
            .get("permission_requested")
            .map(String::as_str),
        Some("false")
    );
}
