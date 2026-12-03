#![cfg(target_os = "macos")]

use std::time::{Duration, Instant};

use superiorteams_media_platform::{MacCameraCapture, MacCameraCaptureError, discover_cameras};
#[path = "support.rs"]
#[allow(dead_code)]
mod support;

const TEST_CHILD_MARKER: &str = "SUPERIORTEAMS_CAMERA_HOTPLUG_TEST_CHILD";
const CHANGE_TIMEOUT: Duration = Duration::from_secs(60);

#[test]
#[ignore = "requires an authorized external/virtual camera; disconnect and reconnect it during the test"]
fn camera_disconnect_stops_capture_and_reconnect_restores_discovery() {
    if support::is_supervised_test_child(TEST_CHILD_MARKER) {
        run_disconnect_and_reconnect_assertions();
    } else {
        support::run_ignored_hardware_test_with_timeout(
            "camera_disconnect_stops_capture_and_reconnect_restores_discovery",
            TEST_CHILD_MARKER,
            Duration::from_secs(150),
        );
    }
}

fn run_disconnect_and_reconnect_assertions() {
    let camera = discover_cameras()
        .expect("AVFoundation camera inventory should succeed")
        .into_iter()
        .find(|camera| {
            camera.connected
                && !camera.suspended
                && camera.external
                && !camera.name.to_ascii_lowercase().contains("iriun")
        })
        .expect(
            "connect and authorize a removable physical camera; the Iriun virtual device remains registered when its phone source disconnects",
        );
    assert!(
        !camera.in_use_by_another_application,
        "close other applications using the external camera before this test"
    );
    let mut capture = MacCameraCapture::start_with_unique_id(camera.unique_id.clone(), 3)
        .unwrap_or_else(|error| panic!("could not start external camera: {error}"));
    let first_frame_deadline = Instant::now() + Duration::from_secs(5);
    while capture.try_next_frame().is_none() {
        assert!(
            Instant::now() < first_frame_deadline,
            "external camera did not deliver a frame before the disconnect test"
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    eprintln!(
        "physical camera {:?} is streaming; unplug it now, then reconnect it when prompted (wait up to {:?})",
        camera.name, CHANGE_TIMEOUT
    );
    wait_for_presence(&camera.unique_id, false);
    let stop_result = capture.stop();
    assert!(
        matches!(
            stop_result,
            Err(MacCameraCaptureError::DeviceDisconnected(_))
        ),
        "disconnecting the selected camera must stop its worker with DeviceDisconnected; got {stop_result:?}"
    );

    eprintln!(
        "camera disconnected and capture cleaned up; reconnect {:?} now",
        camera.name
    );
    wait_for_presence(&camera.unique_id, true);

    let mut capture = MacCameraCapture::start_with_unique_id(camera.unique_id.clone(), 3)
        .expect("reconnected camera must be selectable again");
    let deadline = Instant::now() + Duration::from_secs(5);
    while capture.try_next_frame().is_none() {
        assert!(
            Instant::now() < deadline,
            "reconnected camera did not resume frame delivery"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    capture
        .stop()
        .expect("reconnected camera must stop cleanly");
}

fn wait_for_presence(unique_id: &str, expected: bool) {
    let deadline = Instant::now() + CHANGE_TIMEOUT;
    loop {
        let present = discover_cameras()
            .expect("AVFoundation inventory should remain available during hotplug")
            .iter()
            .any(|camera| camera.connected && camera.unique_id == unique_id);
        if present == expected {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "camera unique ID {unique_id:?} did not become {expected} within {CHANGE_TIMEOUT:?}"
        );
        std::thread::sleep(Duration::from_millis(250));
    }
}
