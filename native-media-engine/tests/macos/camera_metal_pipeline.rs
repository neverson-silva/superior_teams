#![cfg(target_os = "macos")]

use superiorteams_media_core::frame::PixelFormat;
use superiorteams_media_platform::{
    MacCameraCapture, MacMetalFrameImporter, MacMetalVideoProcessError, MacMetalVideoProcessor,
    MacMetalVideoSubmission, MacMetalYuvConversion,
};
#[path = "support.rs"]
mod support;

#[test]
#[ignore = "requires a connected camera with macOS camera authorization already granted"]
fn authorized_camera_nv12_frames_run_through_bounded_metal_compute() {
    const CHILD_MARKER: &str = "SUPERIORTEAMS_CAMERA_METAL_TEST_CHILD";
    if support::is_supervised_test_child(CHILD_MARKER) {
        run_camera_metal_assertions();
    } else {
        support::run_ignored_hardware_test(
            "authorized_camera_nv12_frames_run_through_bounded_metal_compute",
            CHILD_MARKER,
        );
    }
}

fn run_camera_metal_assertions() {
    let (mut capture, first_frame) = support::retry_device_until_signal(
        "AVFoundation camera frame",
        support::SignalRetryPolicy::for_device(std::time::Duration::from_secs(1)),
        || MacCameraCapture::start(0, 3),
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
                superiorteams_media_platform::MacCameraCaptureError::Queue(_)
                    | superiorteams_media_platform::MacCameraCaptureError::CameraPermission(_)
                    | superiorteams_media_platform::MacCameraCaptureError::EmptyDeviceId
            )
        },
    )
    .expect("grant camera permission and connect a camera; startup and first-frame acquisition retry for five seconds");
    let importer = MacMetalFrameImporter::new().expect("Metal import should initialize");
    let processor = MacMetalVideoProcessor::new().expect("Metal compute should initialize");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    let mut submissions: Vec<MacMetalVideoSubmission> = Vec::with_capacity(3);
    let mut expected_size = None;
    let mut backpressure_observed = false;
    let mut pending_frame = Some(first_frame);

    while std::time::Instant::now() < deadline && !backpressure_observed {
        if let Some(frame) = pending_frame.take().or_else(|| capture.try_next_frame()) {
            let format = &frame.metadata().format;
            assert_eq!(
                format.pixel_format,
                PixelFormat::Nv12,
                "this integration case requires an NV12 camera mode"
            );
            expected_size = Some((format.width, format.height));
            let conversion =
                MacMetalYuvConversion::resolve_colorimetry(format.colorimetry).conversion;
            let imported = importer
                .import_frame(&frame)
                .expect("AVFoundation CVPixelBuffer planes should import into Metal");
            match processor.submit_imported_nv12_to_bgra(imported, conversion) {
                Ok(submission) => {
                    submissions.push(submission);
                    assert_eq!(processor.metrics().frames_in_flight, submissions.len());
                }
                Err(MacMetalVideoProcessError::FrameInFlightLimitReached) => {
                    assert_eq!(submissions.len(), 3);
                    backpressure_observed = true;
                }
                Err(error) => panic!("Metal should process the imported camera frame: {error}"),
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    capture.stop().expect("camera capture should stop cleanly");
    assert_eq!(
        submissions.len(),
        3,
        "three camera frames should be submitted"
    );
    assert!(
        backpressure_observed,
        "the fourth in-flight frame should be rejected by the bounded GPU queue"
    );
    for submission in submissions {
        let output = submission
            .wait()
            .expect("Metal should complete conversion of each live camera frame");
        assert_eq!(
            (output.width(), output.height()),
            expected_size.expect("camera frame dimensions should be recorded")
        );
    }
    let metrics = processor.metrics();
    assert_eq!(metrics.compute_dispatches_encoded, 3);
    assert_eq!(metrics.frames_in_flight, 0);
    assert_eq!(metrics.frames_retired, 3);
}
