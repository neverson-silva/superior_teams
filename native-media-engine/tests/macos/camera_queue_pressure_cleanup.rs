#![cfg(target_os = "macos")]

use std::time::{Duration, Instant};

use superiorteams_media_platform::{
    MacCameraCapture, MacCameraDeviceInfo, MacCameraFormatRequest, discover_cameras,
};
#[path = "support.rs"]
#[allow(dead_code)]
mod support;

const TEST_CHILD_MARKER: &str = "SUPERIORTEAMS_CAMERA_QUEUE_PRESSURE_TEST_CHILD";
const CHILD_TIMEOUT: Duration = Duration::from_secs(30);

#[test]
#[ignore = "requires camera authorization; intentionally lets a bounded frame queue overflow"]
fn queue_overflow_releases_frames_and_restores_camera_configuration() {
    if support::is_supervised_test_child(TEST_CHILD_MARKER) {
        run_queue_overflow_cleanup_assertions();
    } else {
        support::run_ignored_hardware_test_with_timeout(
            "queue_overflow_releases_frames_and_restores_camera_configuration",
            TEST_CHILD_MARKER,
            CHILD_TIMEOUT,
        );
    }
}

fn run_queue_overflow_cleanup_assertions() {
    let mut cameras = discover_cameras().expect("AVFoundation camera inventory should succeed");
    // Prefer a removable physical camera so this cleanup proof covers USB
    // device configuration leases when one is attached. Keep the built-in
    // camera as a deterministic fallback, and never treat a phone-fed virtual
    // camera as hardware evidence.
    cameras.sort_by_key(|camera| {
        (
            camera.name.to_ascii_lowercase().contains("iriun"),
            !camera.external,
        )
    });
    let camera = cameras
        .into_iter()
        .find(|camera| {
            camera.connected
                && !camera.suspended
                && !camera.name.to_ascii_lowercase().contains("iriun")
                && camera.formats.len() > 1
        })
        .expect("a connected physical camera with alternate modes is required");
    let baseline_format = camera
        .active_format
        .clone()
        .expect("the camera must report its active mode");
    let baseline_fps = camera.active_frame_rate_fps;
    let requested_format = camera
        .formats
        .iter()
        .find(|format| !same_format(format, &baseline_format))
        .expect("the camera must advertise a mode different from the active one");
    let requested_fps = requested_format
        .frame_rate_ranges
        .iter()
        .map(|range| range.minimum_fps.ceil() as u32)
        .find(|fps| {
            requested_format.frame_rate_ranges.iter().any(|range| {
                f64::from(*fps) >= range.minimum_fps && f64::from(*fps) <= range.maximum_fps
            })
        });
    let request = MacCameraFormatRequest {
        width: requested_format.width,
        height: requested_format.height,
        media_subtype: requested_format.media_subtype,
        frame_rate_fps: requested_fps,
    };

    let mut capture =
        MacCameraCapture::start_with_unique_id_and_format(camera.unique_id.clone(), request, 1)
            .unwrap_or_else(|error| panic!("could not start selected camera mode: {error}"));
    let deadline = Instant::now() + Duration::from_secs(8);
    while capture.metrics().frames_received < 8 {
        assert!(
            Instant::now() < deadline,
            "camera did not deliver enough frames to exercise bounded queue cleanup"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(300));

    capture
        .stop()
        .expect("capture should stop and release its format lease");
    let metrics = capture.metrics();
    assert!(
        metrics.queue.dropped_oldest > 0,
        "the one-frame queue should replace frames while the consumer is paused"
    );
    assert_eq!(
        metrics.deferred_release_overflows, 0,
        "the session worker must release evicted native frames outside the AVFoundation callback"
    );
    let restored = camera_state(&camera.unique_id);
    assert!(
        same_format(
            &restored
                .active_format
                .expect("camera should still report its active mode"),
            &baseline_format
        ),
        "the previous native camera mode should be restored after queue pressure"
    );
    assert!(
        frame_rates_match(restored.active_frame_rate_fps, baseline_fps),
        "the previous camera rate should be restored after queue pressure"
    );

    let mut retry = MacCameraCapture::start_with_unique_id(camera.unique_id.clone(), 2)
        .unwrap_or_else(|error| panic!("camera did not reopen after queue pressure: {error}"));
    let frame_deadline = Instant::now() + Duration::from_secs(5);
    while retry.try_next_frame().is_none() {
        assert!(
            Instant::now() < frame_deadline,
            "camera did not deliver a frame after cleanup"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    retry
        .stop()
        .expect("camera should release cleanly after recovery capture");
    eprintln!(
        "camera={:?} mode={}x{} fourcc={} requested_fps={requested_fps:?} queued_drops={} deferred_release_overflows={} restored_format_and_fps=true reopened=true",
        camera.name,
        request.width,
        request.height,
        requested_format.pixel_format_fourcc,
        metrics.queue.dropped_oldest,
        metrics.deferred_release_overflows,
    );
}

fn camera_state(unique_id: &str) -> MacCameraDeviceInfo {
    discover_cameras()
        .expect("AVFoundation camera inventory should remain available")
        .into_iter()
        .find(|camera| camera.unique_id == unique_id)
        .expect("selected camera should remain discoverable after capture")
}

fn same_format(
    left: &superiorteams_media_platform::MacCameraFormatInfo,
    right: &superiorteams_media_platform::MacCameraFormatInfo,
) -> bool {
    left.width == right.width
        && left.height == right.height
        && left.media_subtype == right.media_subtype
        && left.frame_rate_ranges == right.frame_rate_ranges
}

fn frame_rates_match(left: Option<f64>, right: Option<f64>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => (left - right).abs() <= 0.5,
        (None, None) => true,
        _ => false,
    }
}
