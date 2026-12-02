#![cfg(target_os = "macos")]

use superiorteams_media_core::video_queue::VideoFrameQueueError;
use superiorteams_media_platform::{
    MacCameraCapture, MacCameraCaptureError, discover_cameras, request_camera_access,
};
#[path = "support.rs"]
mod support;

#[test]
fn zero_capacity_is_rejected_without_permission_or_device_access() {
    let result = MacCameraCapture::start(0, 0);

    assert!(matches!(
        result,
        Err(MacCameraCaptureError::Queue(
            VideoFrameQueueError::ZeroCapacity
        ))
    ));
}

#[test]
fn empty_camera_unique_id_is_rejected_without_permission_or_device_access() {
    assert!(matches!(
        MacCameraCapture::start_with_unique_id("  ", 3),
        Err(MacCameraCaptureError::EmptyDeviceId)
    ));
}

#[test]
#[ignore = "may show the macOS camera authorization prompt if access is undetermined"]
fn camera_permission_request_resolves_to_the_system_decision() {
    let granted = request_camera_access()
        .expect("AVFoundation permission request should start")
        .recv_timeout(std::time::Duration::from_secs(120))
        .expect("macOS should resolve the permission request");

    assert!(granted, "camera access was not authorized");
}

#[test]
#[ignore = "requires a connected camera and camera authorization already granted in macOS"]
fn authorized_camera_delivers_native_frames_and_stops() {
    const CHILD_MARKER: &str = "SUPERIORTEAMS_CAMERA_CAPTURE_TEST_CHILD";
    if support::is_supervised_test_child(CHILD_MARKER) {
        run_camera_capture_assertions();
    } else {
        support::run_ignored_hardware_test(
            "authorized_camera_delivers_native_frames_and_stops",
            CHILD_MARKER,
        );
    }
}

fn run_camera_capture_assertions() {
    let device = support::retry_device(
        "AVFoundation camera inventory",
        || {
            discover_cameras()
                .map_err(|error| error.to_string())?
                .into_iter()
                .next()
                .ok_or_else(|| "no camera is currently available".to_owned())
        },
        |_| true,
    )
    .expect("connect or enable a camera; device discovery retries for five seconds");
    let unique_id = device.unique_id.clone();
    let (mut capture, frame) = support::retry_device_until_signal(
        "AVFoundation camera frame",
        support::SignalRetryPolicy::for_device(std::time::Duration::from_secs(1)),
        || MacCameraCapture::start_with_unique_id(unique_id.clone(), 3),
        |capture, timeout| {
            let deadline = std::time::Instant::now() + timeout;
            loop {
                if let Some(frame) = capture.try_next_frame() {
                    return Some(frame);
                }
                if std::time::Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        },
        MacCameraCapture::stop,
        |error| {
            !matches!(
                error,
                MacCameraCaptureError::Queue(_)
                    | MacCameraCaptureError::CameraPermission(_)
                    | MacCameraCaptureError::EmptyDeviceId
            )
        },
    )
    .expect("grant camera permission and reconnect the selected camera; startup and first-frame acquisition retry for five seconds");

    assert!(frame.metadata().sequence > 0);
    assert!(frame.metadata().format.width > 0);
    assert!(frame.metadata().format.height > 0);
    assert_eq!(
        frame.storage_kind(),
        Some(superiorteams_media_core::frame::NativeStorageKind::CoreVideoPixelBuffer)
    );
    assert!(
        frame
            .native_resource()
            .expect("camera frame has a retained native resource")
            .as_any()
            .is::<superiorteams_media_platform::MacCoreVideoPixelBuffer>()
    );
    assert_eq!(
        frame
            .native_resource()
            .and_then(|resource| resource.device_identity()),
        Some(device.unique_id.as_str()),
        "capture must remain bound to the AVFoundation unique ID that was selected"
    );

    capture.stop().expect("capture worker should stop cleanly");
    assert!(capture.metrics().frames_received > 0);
}

#[test]
#[ignore = "requires camera authorization and at least one connected camera; does not start capture"]
fn stale_camera_unique_id_fails_without_selecting_a_different_device() {
    support::retry_device(
        "AVFoundation camera inventory",
        || {
            let has_camera = !discover_cameras()
                .map_err(|error| error.to_string())?
                .is_empty();
            if !has_camera {
                Err("no camera is currently available".to_owned())
            } else {
                Ok(())
            }
        },
        |_| true,
    )
    .expect("connect or enable a camera; device discovery retries for five seconds");

    let result = MacCameraCapture::start_with_unique_id(
        "superiorteams-test-device-id-that-does-not-exist",
        3,
    );
    assert!(matches!(
        result,
        Err(MacCameraCaptureError::DeviceIdNotFound(_))
    ));
}
