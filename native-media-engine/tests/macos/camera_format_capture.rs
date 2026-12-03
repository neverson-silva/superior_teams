#![cfg(target_os = "macos")]

use std::time::Duration;

use objc2_core_video::CVPixelBufferGetPixelFormatType;
use superiorteams_media_core::frame::{NativeStorageKind, PixelFormat};
use superiorteams_media_platform::{
    MacCameraCapture, MacCameraCaptureError, MacCameraDeviceInfo, MacCameraFormatInfo,
    MacCameraFormatRequest, MacCoreVideoPixelBuffer, discover_cameras,
};
#[path = "support.rs"]
mod support;

const TEST_CHILD_MARKER: &str = "SUPERIORTEAMS_CAMERA_FORMAT_TEST_CHILD";

#[test]
#[ignore = "requires an authorized camera with an alternate advertised NV12 mode"]
fn selected_native_camera_format_reaches_frames_and_restores_previous_mode() {
    if support::is_supervised_test_child(TEST_CHILD_MARKER) {
        run_camera_format_assertions();
    } else {
        support::run_ignored_hardware_test(
            "selected_native_camera_format_reaches_frames_and_restores_previous_mode",
            TEST_CHILD_MARKER,
        );
    }
}

fn run_camera_format_assertions() {
    let (camera, baseline, request) = support::retry_device(
        "camera and alternate AVFoundation format",
        || {
            let camera = discover_cameras()
                .map_err(|error| error.to_string())?
                .into_iter()
                .find(|camera| !camera.formats.is_empty())
                .ok_or_else(|| {
                    "no camera with advertised formats is currently available".to_owned()
                })?;
            let baseline = camera.active_format.clone().ok_or_else(|| {
                "AVFoundation did not identify the active camera format".to_owned()
            })?;
            let request = choose_alternate_nv12_format(&camera, &baseline)
                .ok_or_else(|| "camera has no alternate advertised NV12 format".to_owned())?;
            Ok((camera, baseline, request))
        },
        |_: &String| true,
    )
    .expect("connect or enable an authorized camera; device discovery retries for five seconds");

    let desired_format = camera
        .formats
        .iter()
        .find(|format| format_matches_request(format, request))
        .expect("the requested format came from this camera's inventory")
        .clone();

    let (mut capture, frame) = support::retry_device_until_signal(
        "AVFoundation selected camera format first frame",
        support::SignalRetryPolicy::for_device(Duration::from_secs(1)),
        || {
            MacCameraCapture::start_with_unique_id_and_format(camera.unique_id.clone(), request, 3)
        },
        |capture, timeout| {
            let deadline = std::time::Instant::now() + timeout;
            loop {
                if let Some(frame) = capture.try_next_frame() {
                    return Some(frame);
                }
                if std::time::Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        },
        MacCameraCapture::stop,
        |error| {
            !matches!(
                error,
                MacCameraCaptureError::Queue(_)
                    | MacCameraCaptureError::CameraPermission(_)
                    | MacCameraCaptureError::EmptyDeviceId
                    | MacCameraCaptureError::UnsupportedCameraFormat { .. }
            )
        },
    )
    .expect("grant camera access and reconnect the camera; startup and first-frame acquisition retry for five seconds");

    let metadata = &frame.metadata().format;
    assert_eq!(
        (metadata.width, metadata.height),
        (request.width, request.height)
    );
    assert_eq!(metadata.pixel_format, PixelFormat::Nv12);
    assert_eq!(
        frame.storage_kind(),
        Some(NativeStorageKind::CoreVideoPixelBuffer)
    );
    let actual_fourcc = frame
        .native_resource()
        .and_then(|resource| resource.as_any().downcast_ref::<MacCoreVideoPixelBuffer>())
        .expect("capture must keep the native Core Video buffer")
        .with_pixel_buffer(|pixel_buffer| CVPixelBufferGetPixelFormatType(pixel_buffer));
    assert_eq!(
        actual_fourcc, request.media_subtype,
        "delivered Core Video FOURCC must match the exact requested AVFoundation mode"
    );
    assert_eq!(
        frame
            .native_resource()
            .and_then(|resource| resource.device_identity()),
        Some(camera.unique_id.as_str()),
        "capture must remain bound to the selected camera identity"
    );

    capture
        .stop()
        .expect("capture must stop and restore the camera's previous active mode");

    let restored = support::retry_resource_with_policy(
        "previous AVFoundation active camera format",
        Duration::from_secs(5),
        Duration::from_millis(250),
        || {
            let current = discover_cameras()
                .map_err(|error| error.to_string())?
                .into_iter()
                .find(|current| current.unique_id == camera.unique_id)
                .ok_or_else(|| "selected camera disappeared after capture".to_owned())?;
            let active = current.active_format.ok_or_else(|| {
                "AVFoundation did not report the restored active format".to_owned()
            })?;
            if same_format(&active, &baseline) {
                Ok(active)
            } else {
                Err(format!(
                    "active mode is still {}x{} {} instead of {}x{} {}",
                    active.width,
                    active.height,
                    active.pixel_format_fourcc,
                    baseline.width,
                    baseline.height,
                    baseline.pixel_format_fourcc
                ))
            }
        },
        |_| true,
    )
    .expect("AVFoundation should restore the baseline mode within five seconds");
    assert!(same_format(&restored, &baseline));

    eprintln!(
        "selected and delivered {}x{} {}; restored previous {}x{} {}",
        desired_format.width,
        desired_format.height,
        desired_format.pixel_format_fourcc,
        baseline.width,
        baseline.height,
        baseline.pixel_format_fourcc
    );
}

fn choose_alternate_nv12_format(
    camera: &MacCameraDeviceInfo,
    baseline: &MacCameraFormatInfo,
) -> Option<MacCameraFormatRequest> {
    let candidates = camera
        .formats
        .iter()
        .filter(|format| {
            format.media_subtype == u32::from_be_bytes(*b"420v")
                || format.media_subtype == u32::from_be_bytes(*b"420f")
        })
        .filter(|format| !same_format(format, baseline));
    candidates
        .clone()
        .find(|format| format.width == 640 && format.height == 480)
        .or_else(|| candidates.into_iter().next())
        .map(|format| MacCameraFormatRequest {
            width: format.width,
            height: format.height,
            media_subtype: format.media_subtype,
            frame_rate_fps: None,
        })
}

fn format_matches_request(format: &MacCameraFormatInfo, request: MacCameraFormatRequest) -> bool {
    format.width == request.width
        && format.height == request.height
        && format.media_subtype == request.media_subtype
}

fn same_format(left: &MacCameraFormatInfo, right: &MacCameraFormatInfo) -> bool {
    left.width == right.width
        && left.height == right.height
        && left.media_subtype == right.media_subtype
        && left.frame_rate_ranges == right.frame_rate_ranges
}
