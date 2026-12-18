#![cfg(target_os = "macos")]

use std::collections::HashSet;

use superiorteams_media_core::capability::{EvidenceLevel, ResourceKind};
use superiorteams_media_engine::{CameraAccess, MediaEngine};
#[path = "support.rs"]
#[allow(dead_code)]
mod support;

#[test]
fn macos_probe_uses_avfoundation_inventory_without_starting_capture_or_prompting() {
    let report = MediaEngine::for_host()
        .diagnostics()
        .discover_capabilities();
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
    let report = MediaEngine::for_host()
        .diagnostics()
        .discover_capabilities();
    let summary = report
        .records_for(ResourceKind::Camera)
        .find(|record| record.facts.contains_key("device_count"))
        .expect("AVFoundation must report the inventory result");

    assert!(matches!(
        summary.facts.get("authorization").map(String::as_str),
        Some("not_determined" | "restricted" | "denied" | "authorized" | "unknown")
    ));
}

#[test]
#[ignore = "requires a connected camera; passively reads AVFoundation's supported video formats"]
fn macos_camera_inventory_reports_supported_native_formats_without_starting_capture() {
    const CHILD_MARKER: &str = "SUPERIORTEAMS_CAMERA_FORMAT_INVENTORY_TEST_CHILD";
    if support::is_supervised_test_child(CHILD_MARKER) {
        run_camera_format_inventory_assertions();
    } else {
        support::run_ignored_hardware_test(
            "macos_camera_inventory_reports_supported_native_formats_without_starting_capture",
            CHILD_MARKER,
        );
    }
}

fn run_camera_format_inventory_assertions() {
    let devices = support::retry_device(
        "AVFoundation camera format inventory",
        || {
            let devices = MediaEngine::for_host()
                .devices()
                .discover_devices(CameraAccess)
                .map_err(|error| error.to_string())?;
            if devices.iter().any(|device| !device.formats.is_empty()) {
                Ok(devices)
            } else {
                Err("no camera with supported video formats is currently available".to_owned())
            }
        },
        |_| true,
    )
    .expect("connect or enable a camera; supported-format discovery retries for five seconds");
    let camera = devices
        .iter()
        .find(|device| !device.formats.is_empty())
        .expect("retry should return a camera with advertised video formats");
    let active_format = camera
        .active_format
        .as_ref()
        .expect("AVFoundation should identify the currently active format");
    assert!(camera.formats.iter().any(|format| {
        format.width == active_format.width
            && format.height == active_format.height
            && format.media_subtype == active_format.media_subtype
            && format.frame_rate_ranges == active_format.frame_rate_ranges
    }));
    assert!(camera.formats.iter().all(|format| {
        format.width > 0
            && format.height > 0
            && format.media_subtype != 0
            && !format.pixel_format_fourcc.is_empty()
            && !format.frame_rate_ranges.is_empty()
            && format.frame_rate_ranges.iter().all(|range| {
                range.minimum_fps.is_finite()
                    && range.maximum_fps.is_finite()
                    && range.minimum_fps > 0.0
                    && range.maximum_fps >= range.minimum_fps
            })
    }));

    let report = MediaEngine::for_host()
        .diagnostics()
        .discover_capabilities();
    let inventory_record = report
        .records_for(ResourceKind::Camera)
        .find(|record| record.facts.get("unique_id") == Some(&camera.unique_id))
        .expect("host capability report should include the selected camera");
    assert_eq!(
        inventory_record
            .facts
            .get("supported_format_count")
            .and_then(|count| count.parse::<usize>().ok()),
        Some(camera.formats.len())
    );
    assert_eq!(
        inventory_record
            .facts
            .get("capture_started")
            .map(String::as_str),
        Some("false")
    );
    assert_eq!(
        inventory_record
            .facts
            .get("permission_requested")
            .map(String::as_str),
        Some("false")
    );
    let format = camera
        .formats
        .first()
        .expect("camera must advertise at least one video format");
    let format_key = format.format_index;
    assert_eq!(
        inventory_record
            .facts
            .get(&format!("format.{format_key}.width"))
            .and_then(|width| width.parse::<u32>().ok()),
        Some(format.width)
    );
    assert_eq!(
        inventory_record
            .facts
            .get(&format!("format.{format_key}.height"))
            .and_then(|height| height.parse::<u32>().ok()),
        Some(format.height)
    );
    assert_eq!(
        inventory_record
            .facts
            .get(&format!("format.{format_key}.pixel_format_fourcc")),
        Some(&format.pixel_format_fourcc)
    );
}
