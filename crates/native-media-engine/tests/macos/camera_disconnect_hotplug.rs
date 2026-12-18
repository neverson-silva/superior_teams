#![cfg(target_os = "macos")]

use std::time::{Duration, Instant};

use superiorteams_media_platform::{
    MacCameraCapture, MacCameraCaptureError, MacCameraFormatRequest, discover_cameras,
};
#[path = "support.rs"]
#[allow(dead_code)]
mod support;

const TEST_CHILD_MARKER: &str = "SUPERIORTEAMS_CAMERA_HOTPLUG_TEST_CHILD";
const CHANGE_TIMEOUT: Duration = Duration::from_secs(180);

#[test]
#[ignore = "requires an authorized external/virtual camera; disconnect and reconnect it during the test"]
fn camera_disconnect_stops_capture_and_reconnect_restores_discovery() {
    if support::is_supervised_test_child(TEST_CHILD_MARKER) {
        run_disconnect_and_reconnect_assertions();
    } else {
        support::run_ignored_hardware_test_with_timeout(
            "camera_disconnect_stops_capture_and_reconnect_restores_discovery",
            TEST_CHILD_MARKER,
            Duration::from_secs(480),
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
    let baseline_format = camera
        .active_format
        .as_ref()
        .expect("connected removable camera reports its active format");
    let failure_format = camera
        .formats
        .iter()
        .find(|format| {
            format.width != baseline_format.width
                || format.height != baseline_format.height
                || format.media_subtype != baseline_format.media_subtype
        })
        .expect("removable camera must advertise a second mode to validate lease cleanup");
    let format_request = MacCameraFormatRequest {
        width: failure_format.width,
        height: failure_format.height,
        media_subtype: failure_format.media_subtype,
        frame_rate_fps: None,
    };
    let (mut capture, _) = support::retry_device_until_signal(
        "external AVFoundation camera with a temporary format lease before hotplug",
        support::SignalRetryPolicy::for_device(Duration::from_secs(1)),
        || {
            MacCameraCapture::start_with_unique_id_and_format(
                camera.unique_id.clone(),
                format_request,
                3,
            )
        },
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
    .expect("leased camera mode startup and first-frame delivery retry for five seconds");

    eprintln!(
        "physical camera {:?} is streaming in leased mode {}x{} {}; unplug it now, then reconnect it when prompted (wait up to {:?})",
        camera.name,
        format_request.width,
        format_request.height,
        failure_format.pixel_format_fourcc,
        CHANGE_TIMEOUT,
    );
    wait_for_capture_stall(&capture);
    let inventory_before_stop = discover_cameras()
        .expect("AVFoundation inventory should remain available during disconnect")
        .into_iter()
        .find(|candidate| candidate.unique_id == camera.unique_id);
    let inventory_before_stop = inventory_before_stop.map(|candidate| {
        (
            candidate.connected,
            candidate.in_use_by_another_application,
            candidate.suspended,
        )
    });
    eprintln!(
        "hotplug diagnostic before stop: camera={inventory_before_stop:?}, metrics={:?}",
        capture.metrics()
    );
    let stop_result = capture.stop();
    let inventory_after_stop = discover_cameras()
        .expect("AVFoundation inventory should refresh after stopping the session")
        .into_iter()
        .find(|candidate| candidate.unique_id == camera.unique_id);
    let inventory_after_stop = inventory_after_stop.map(|candidate| {
        (
            candidate.connected,
            candidate.in_use_by_another_application,
            candidate.suspended,
        )
    });
    eprintln!(
        "hotplug diagnostic after stop: result={stop_result:?}, camera={inventory_after_stop:?}"
    );
    let removed_while_unplugged =
        wait_for_presence(&camera.unique_id, false, Duration::from_secs(15));

    eprintln!(
        "camera unplug state after refresh: AVFoundation ID absent={removed_while_unplugged}; reconnect {:?} now",
        camera.name
    );
    assert!(
        wait_for_presence(&camera.unique_id, true, CHANGE_TIMEOUT),
        "camera unique ID {:?} was not rediscovered after reconnect",
        camera.unique_id
    );

    let (mut capture, _) = support::retry_device_until_signal(
        "reconnected AVFoundation camera first frame",
        support::SignalRetryPolicy::new(
            Duration::from_secs(90),
            Duration::from_secs(1),
            Duration::from_secs(60),
        ),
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
    .expect("camera startup and first-frame delivery retry for ninety seconds after reconnect");
    capture
        .stop()
        .expect("reconnected camera must stop cleanly");
    assert!(
        removed_while_unplugged,
        "AVFoundation still reported the C920 as connected while the USB camera was physically disconnected"
    );
    assert!(
        matches!(
            stop_result,
            Err(MacCameraCaptureError::DeviceDisconnected(_))
        ),
        "disconnecting the selected camera must stop its worker with DeviceDisconnected; got {stop_result:?}"
    );
}

fn wait_for_presence(unique_id: &str, expected: bool, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        let present = discover_cameras()
            .expect("AVFoundation inventory should remain available during hotplug")
            .iter()
            .any(|camera| camera.connected && camera.unique_id == unique_id);
        if present == expected {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn wait_for_capture_stall(capture: &superiorteams_media_platform::MacCameraCapture) {
    const STALL_INTERVAL: Duration = Duration::from_secs(2);
    let deadline = Instant::now() + CHANGE_TIMEOUT;
    let mut last_frame_count = capture.metrics().frames_received;
    let mut last_frame_at = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(250));
        let frame_count = capture.metrics().frames_received;
        if frame_count != last_frame_count {
            last_frame_count = frame_count;
            last_frame_at = Instant::now();
        } else if last_frame_at.elapsed() >= STALL_INTERVAL {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the camera stream kept producing frames after unplug for {CHANGE_TIMEOUT:?}; last observed frame count was {last_frame_count}"
        );
    }
}
