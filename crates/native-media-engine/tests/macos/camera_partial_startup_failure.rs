#![cfg(target_os = "macos")]

use std::time::{Duration, Instant};

use superiorteams_media_platform::{
    MacCameraCapture, MacCameraCaptureError, MacCameraDeviceInfo, MacCameraFormatInfo,
    MacCameraFormatRequest, discover_cameras,
};
#[path = "support.rs"]
#[allow(dead_code)]
mod support;

const TEST_CHILD_MARKER: &str = "SUPERIORTEAMS_CAMERA_PARTIAL_FAILURE_TEST_CHILD";
const FAILURE_INJECTION: &str = "SUPERIORTEAMS_TEST_CAMERA_FAIL_AFTER_FORMAT_LEASE";

#[test]
#[ignore = "requires camera authorization; injects startup failure after a native format lease"]
fn startup_failure_after_format_lease_restores_mode_and_reopens_camera() {
    if support::is_supervised_test_child(TEST_CHILD_MARKER) {
        run_partial_startup_failure_assertions();
    } else {
        support::run_ignored_hardware_test_with_timeout(
            "startup_failure_after_format_lease_restores_mode_and_reopens_camera",
            TEST_CHILD_MARKER,
            Duration::from_secs(45),
        );
    }
}

fn run_partial_startup_failure_assertions() {
    assert!(
        std::env::var_os(FAILURE_INJECTION).is_some(),
        "run this opt-in test with {FAILURE_INJECTION}=1"
    );

    let camera = support::retry_device(
        "authorized physical AVFoundation camera for lease failure cleanup",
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
                .ok_or_else(|| "no removable physical camera is currently available".to_owned())
        },
        |_| true,
    )
    .expect("connect and authorize a physical camera; retry discovery for five seconds");

    let original_format = camera
        .active_format
        .as_ref()
        .expect("camera has an active format")
        .clone();
    let original_fps = camera.active_frame_rate_fps;
    let alternate = camera
        .formats
        .iter()
        .find(|format| !same_format(format, &original_format))
        .expect("camera advertises at least one alternate mode");
    let request = MacCameraFormatRequest {
        width: alternate.width,
        height: alternate.height,
        media_subtype: alternate.media_subtype,
        frame_rate_fps: None,
    };

    let failure =
        MacCameraCapture::start_with_unique_id_and_format(camera.unique_id.clone(), request, 3);
    assert!(
        matches!(failure, Err(MacCameraCaptureError::SessionDidNotStart)),
        "injected failure after applying the format lease should be returned as SessionDidNotStart"
    );

    let restored = camera_state(&camera.unique_id);
    assert!(
        same_format(
            restored
                .active_format
                .as_ref()
                .expect("camera reports its restored active format"),
            &original_format
        ),
        "partial startup failure restores the original camera format"
    );
    assert!(
        frame_rates_match(restored.active_frame_rate_fps, original_fps),
        "partial startup failure restores the original frame rate"
    );

    let (mut reopened, frame) = support::retry_device_until_signal(
        "camera first frame after partial-startup cleanup",
        support::SignalRetryPolicy::new(
            Duration::from_secs(5),
            Duration::from_secs(1),
            Duration::from_secs(5),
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
    .expect("camera should reopen and deliver a frame after the injected partial failure");
    assert_eq!(
        frame
            .native_resource()
            .and_then(|resource| resource.device_identity()),
        Some(camera.unique_id.as_str()),
        "recovery remains bound to the original camera ID"
    );
    reopened
        .stop()
        .expect("reopened camera must release cleanly after partial failure");
    eprintln!(
        "camera={:?} injected_error=SessionDidNotStart requested_mode={}x{} {} previous_mode_restored=true previous_fps_restored=true reopened_with_native_frame=true reopened_frames={} identity_matched=true",
        camera.name,
        request.width,
        request.height,
        fourcc(request.media_subtype),
        reopened.metrics().frames_received,
    );
}

fn camera_state(unique_id: &str) -> MacCameraDeviceInfo {
    discover_cameras()
        .expect("AVFoundation inventory remains available")
        .into_iter()
        .find(|camera| camera.unique_id == unique_id)
        .expect("physical camera remains discoverable after startup failure")
}

fn same_format(left: &MacCameraFormatInfo, right: &MacCameraFormatInfo) -> bool {
    left.width == right.width
        && left.height == right.height
        && left.media_subtype == right.media_subtype
}

fn frame_rates_match(left: Option<f64>, right: Option<f64>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => (left - right).abs() <= 0.5,
        (None, None) => true,
        _ => false,
    }
}

fn fourcc(value: u32) -> String {
    let bytes = value.to_be_bytes();
    if bytes.iter().all(|byte| (0x20..=0x7e).contains(byte)) {
        String::from_utf8_lossy(&bytes).into_owned()
    } else {
        format!("0x{value:08x}")
    }
}
