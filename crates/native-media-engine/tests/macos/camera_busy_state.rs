#![cfg(target_os = "macos")]

use std::time::{Duration, Instant};

use superiorteams_media_platform::{MacCameraCapture, MacCameraCaptureError, discover_cameras};
#[path = "support.rs"]
#[allow(dead_code)]
mod support;

const TEST_CHILD_MARKER: &str = "SUPERIORTEAMS_CAMERA_BUSY_TEST_CHILD";

#[test]
#[ignore = "open a separate app with a live camera preview before running this test"]
fn another_application_camera_use_is_reported_or_concurrent_capture_is_proven() {
    if support::is_supervised_test_child(TEST_CHILD_MARKER) {
        run_busy_camera_assertions();
    } else {
        support::run_ignored_hardware_test_with_timeout(
            "another_application_camera_use_is_reported_or_concurrent_capture_is_proven",
            TEST_CHILD_MARKER,
            Duration::from_secs(20),
        );
    }
}

fn run_busy_camera_assertions() {
    let requested_unique_id = std::env::var("SUPERIORTEAMS_TEST_BUSY_CAMERA_ID").ok();
    let camera = support::retry_device(
        "authorized AVFoundation camera for busy-state validation",
        || {
            let mut cameras = discover_cameras()
                .map_err(|error| error.to_string())?
                .into_iter()
                .filter(|camera| camera.connected && !camera.suspended)
                .collect::<Vec<_>>();
            cameras.sort_by_key(|camera| {
                let name = camera.name.to_ascii_lowercase();
                (name.contains("iriun"), !camera.external)
            });
            cameras
                .into_iter()
                .find(|camera| {
                    requested_unique_id
                        .as_deref()
                        .is_none_or(|unique_id| camera.unique_id == unique_id)
                })
                .ok_or_else(|| {
                    requested_unique_id.as_ref().map_or_else(
                        || "no connected AVFoundation camera is currently available".to_owned(),
                        |unique_id| format!("camera {unique_id:?} is not currently available"),
                    )
                })
        },
        |_| true,
    )
    .expect("connect an authorized camera; discovery retries for five seconds");

    let result = MacCameraCapture::start_with_unique_id(camera.unique_id.clone(), 3);
    if camera.in_use_by_another_application {
        assert!(
            matches!(result, Err(MacCameraCaptureError::DeviceBusy(_))),
            "a camera reported busy by AVFoundation must fail with DeviceBusy"
        );
        eprintln!(
            "AVFoundation reported camera {:?} busy and the engine rejected open",
            camera.name
        );
        return;
    }

    let mut capture = result.unwrap_or_else(|error| {
        panic!(
            "AVFoundation reported the camera available, but opening it alongside another app failed: {error}"
        )
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    let frame = loop {
        if let Some(frame) = capture.try_next_frame() {
            break frame;
        }
        assert!(
            Instant::now() < deadline,
            "concurrent camera produced no frame"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(
        frame
            .native_resource()
            .and_then(|resource| resource.device_identity()),
        Some(camera.unique_id.as_str())
    );
    capture
        .stop()
        .expect("concurrent camera capture must release cleanly");
    eprintln!(
        "while another app had a live preview, AVFoundation reported in_use_by_another_application=false and concurrent capture delivered a frame"
    );
}
