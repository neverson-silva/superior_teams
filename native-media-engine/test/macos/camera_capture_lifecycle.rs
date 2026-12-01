#![cfg(target_os = "macos")]

use superiorteams_media_core::video_queue::VideoFrameQueueError;
use superiorteams_media_platform::{
    MacCameraCapture, MacCameraCaptureError, request_camera_access,
};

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
    let mut capture = MacCameraCapture::start(0, 3)
        .expect("grant camera access in System Settings and connect a camera first");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    let mut received = 0;

    while std::time::Instant::now() < deadline {
        if let Some(frame) = capture.try_next_frame() {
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
                    .is::<superiorteams_media_platform::MacCameraPixelBuffer>()
            );
            received += 1;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    capture.stop().expect("capture worker should stop cleanly");
    assert!(
        received > 0,
        "camera produced no frames before the deadline"
    );
    assert!(capture.metrics().frames_received > 0);
}
