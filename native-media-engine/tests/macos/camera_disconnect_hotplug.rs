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
    let camera = support::retry_device(
        "authorized removable AVFoundation camera for hotplug validation",
        || {
            discover_cameras()
                .map_err(|error| error.to_string())?
                .into_iter()
                .find(|camera| {
                    camera.connected
                        && !camera.suspended
                        && camera.external
                        && !camera.name.to_ascii_lowercase().contains("iriun")
                })
                .ok_or_else(|| {
                    "no removable physical camera is currently available; Iriun remains registered when its phone source disconnects".to_owned()
                })
        },
        |_| true,
    )
    .expect("connect an authorized removable physical camera; discovery retries for five seconds");
    assert!(
        !camera.in_use_by_another_application,
        "close other applications using the external camera before this test"
    );
    let (mut capture, _) = support::retry_device_until_signal(
        "external AVFoundation camera before hotplug",
        support::SignalRetryPolicy::for_device(Duration::from_secs(1)),
        || MacCameraCapture::start_with_unique_id(camera.unique_id.clone(), 3),
        |capture, timeout| {
            let deadline = Instant::now() + timeout;
            loop {
                if let Some(frame) = capture.try_next_frame() {
                    return Some(frame);
                }
                if Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        },
        MacCameraCapture::stop,
        |error| {
            !matches!(
                error,
                MacCameraCaptureError::CameraPermission(_)
                    | MacCameraCaptureError::DeviceIdNotFound(_)
            )
        },
    )
    .expect("camera startup and first-frame delivery retry for five seconds");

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

    let (mut capture, _) = support::retry_device_until_signal(
        "reconnected AVFoundation camera first frame",
        support::SignalRetryPolicy::for_device(Duration::from_secs(1)),
        || MacCameraCapture::start_with_unique_id(camera.unique_id.clone(), 3),
        |capture, timeout| {
            let deadline = Instant::now() + timeout;
            loop {
                if let Some(frame) = capture.try_next_frame() {
                    return Some(frame);
                }
                if Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        },
        MacCameraCapture::stop,
        |error| {
            !matches!(
                error,
                MacCameraCaptureError::CameraPermission(_)
                    | MacCameraCaptureError::DeviceIdNotFound(_)
            )
        },
    )
    .expect("camera startup and first-frame delivery retry for five seconds after reconnect");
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
