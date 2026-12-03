#![cfg(target_os = "macos")]

use std::time::Duration;

use superiorteams_media_platform::{MacCameraCapture, MacCameraDeviceInfo, discover_cameras};
#[path = "support.rs"]
#[allow(dead_code)]
mod support;

const TEST_CHILD_MARKER: &str = "SUPERIORTEAMS_CAMERA_DEVICE_SWITCH_TEST_CHILD";

#[test]
#[ignore = "requires two authorized, connected cameras to validate an actual device switch"]
fn capture_releases_each_camera_before_switching_to_another_device() {
    if support::is_supervised_test_child(TEST_CHILD_MARKER) {
        run_camera_switch_assertions();
    } else {
        support::run_ignored_hardware_test_with_timeout(
            "capture_releases_each_camera_before_switching_to_another_device",
            TEST_CHILD_MARKER,
            Duration::from_secs(45),
        );
    }
}

fn run_camera_switch_assertions() {
    let mut cameras = discover_cameras()
        .expect("AVFoundation camera inventory should succeed")
        .into_iter()
        .filter(|camera| camera.connected && !camera.suspended)
        .collect::<Vec<_>>();
    cameras.sort_by_key(|camera| !camera.external);
    assert!(
        cameras.len() >= 2,
        "connect and authorize at least two cameras; found {}",
        cameras.len()
    );

    for camera in &cameras {
        capture_and_verify_device(camera);
    }
    for camera in cameras.iter().rev() {
        capture_and_verify_device(camera);
    }
}

fn capture_and_verify_device(camera: &MacCameraDeviceInfo) {
    assert!(
        !camera.in_use_by_another_application,
        "close other applications using camera {:?} before the switch test",
        camera.name
    );
    let (mut capture, frame) = support::retry_device_until_signal(
        &format!("AVFoundation camera {:?}", camera.name),
        support::SignalRetryPolicy::for_device(Duration::from_secs(1)),
        || MacCameraCapture::start_with_unique_id(camera.unique_id.clone(), 3),
        |capture, timeout| {
            let deadline = std::time::Instant::now() + timeout;
            loop {
                if let Some(frame) = capture.try_next_frame() {
                    return Some(frame);
                }
                if std::time::Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        },
        MacCameraCapture::stop,
        |error| {
            !matches!(
                error,
                superiorteams_media_platform::MacCameraCaptureError::Queue(_)
                    | superiorteams_media_platform::MacCameraCaptureError::CameraPermission(_)
                    | superiorteams_media_platform::MacCameraCaptureError::EmptyDeviceId
            )
        },
    )
    .unwrap_or_else(|error| panic!("could not capture camera {:?}: {error}", camera.name));
    assert_eq!(
        frame
            .native_resource()
            .and_then(|resource| resource.device_identity()),
        Some(camera.unique_id.as_str()),
        "the selected unique ID must determine which camera supplies frames"
    );
    capture
        .stop()
        .expect("stop must release the selected camera");
    eprintln!(
        "camera switch validated: {:?} ({:?})",
        camera.name, camera.unique_id
    );
}
