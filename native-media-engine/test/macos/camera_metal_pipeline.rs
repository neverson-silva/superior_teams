#![cfg(target_os = "macos")]

use superiorteams_media_core::frame::PixelFormat;
use superiorteams_media_platform::{
    MacCameraCapture, MacMetalFrameImporter, MacMetalVideoProcessError, MacMetalVideoProcessor,
    MacMetalVideoSubmission, MacMetalYuvConversion,
};

#[test]
#[ignore = "requires a connected camera with macOS camera authorization already granted"]
fn authorized_camera_nv12_frames_run_through_bounded_metal_compute() {
    let mut capture = MacCameraCapture::start(0, 3)
        .expect("grant camera access in System Settings and connect a camera first");
    let importer = MacMetalFrameImporter::new().expect("Metal import should initialize");
    let processor = MacMetalVideoProcessor::new().expect("Metal compute should initialize");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    let mut submissions: Vec<MacMetalVideoSubmission> = Vec::with_capacity(3);
    let mut expected_size = None;
    let mut backpressure_observed = false;

    while std::time::Instant::now() < deadline && !backpressure_observed {
        if let Some(frame) = capture.try_next_frame() {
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
