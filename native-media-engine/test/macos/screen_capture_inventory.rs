#![cfg(target_os = "macos")]

use superiorteams_media_core::capability::{EvidenceLevel, ResourceKind};
use superiorteams_media_platform::{
    MacScreenCaptureConfig, MacScreenCaptureConfigError, collect_host_report,
    discover_screen_displays, screen_capture_access_granted,
};

#[test]
fn screen_capture_inventory_never_starts_stream_or_requests_permission() {
    let report = collect_host_report();
    let records: Vec<_> = report.records_for(ResourceKind::ScreenCapture).collect();
    assert!(!records.is_empty(), "ScreenCaptureKit inventory is missing");
    assert!(
        records
            .iter()
            .all(|record| record.backend == "screen-capture-kit")
    );
    assert!(
        records
            .iter()
            .all(|record| record.evidence != EvidenceLevel::Active)
    );
    assert!(records.iter().all(|record| {
        record.facts.get("permission_requested").map(String::as_str) == Some("false")
            && record.facts.get("capture_started").map(String::as_str) == Some("false")
    }));
}

#[test]
fn screen_capture_display_inventory_matches_the_read_only_permission_state() {
    match (screen_capture_access_granted(), discover_screen_displays()) {
        (false, Err(_)) => {}
        (true, Ok(displays)) => {
            assert!(!displays.is_empty());
            assert!(displays.iter().all(|display| display.display_id != 0));
            assert!(
                displays
                    .iter()
                    .all(|display| display.width_pixels > 0 && display.height_pixels > 0)
            );
        }
        (granted, result) => panic!(
            "display discovery result {result:?} disagrees with preflight authorization {granted}"
        ),
    }
}

#[test]
fn screen_capture_configuration_bounds_queue_memory_and_frame_rate() {
    assert_eq!(
        MacScreenCaptureConfig::new(0, 30),
        Err(MacScreenCaptureConfigError::ZeroQueueCapacity)
    );
    assert!(matches!(
        MacScreenCaptureConfig::new(9, 30),
        Err(MacScreenCaptureConfigError::QueueCapacityTooLarge { .. })
    ));
    assert_eq!(
        MacScreenCaptureConfig::new(3, 0),
        Err(MacScreenCaptureConfigError::ZeroFrameRate)
    );
    assert!(matches!(
        MacScreenCaptureConfig::new(3, 61),
        Err(MacScreenCaptureConfigError::FrameRateTooHigh { .. })
    ));
}
