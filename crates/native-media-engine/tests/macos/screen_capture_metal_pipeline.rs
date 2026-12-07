#![cfg(target_os = "macos")]

use superiorteams_media_core::frame::PixelFormat;
use superiorteams_media_engine::{
    MacScreenCaptureConfig, MacScreenCaptureRequest, MediaEngine, NativeFrameImportPort,
    VideoProcessingPort,
};
use superiorteams_media_platform::{MacMetalYuvConversion, screen_capture_access_granted};

#[path = "../common/support/managed_session.rs"]
mod managed_session;

#[test]
#[ignore = "requires Screen Recording authorization already granted and a shareable display; does not request permission"]
fn screencapturekit_frame_imports_and_runs_through_metal_compute() {
    assert!(
        screen_capture_access_granted(),
        "grant Screen Recording access to media-engine-lab in System Settings first"
    );
    let engine = MediaEngine::for_host();
    let importer = engine
        .video()
        .open_frame_importer()
        .expect("Metal texture cache should initialize");
    let processor = engine
        .video()
        .open_processor()
        .expect("Metal compute should initialize");
    let mut capture = engine
        .screen_sharing()
        .start_capture(
            "test-display",
            MacScreenCaptureRequest::Display(0, MacScreenCaptureConfig::default()),
        )
        .expect("authorized ScreenCaptureKit display should start");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    let frame = loop {
        if let Some(frame) = capture
            .try_next_screen_frame()
            .expect("poll native screen frames")
        {
            break frame;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "ScreenCaptureKit did not deliver a frame before the deadline"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    };

    let metadata = frame.metadata().clone();
    assert_eq!(metadata.format.pixel_format, PixelFormat::Nv12);
    let conversion = MacMetalYuvConversion::resolve_colorimetry(metadata.format.colorimetry);
    let imported = importer
        .import_native_frame(&frame)
        .expect("ScreenCaptureKit Core Video planes should import into Metal");
    assert_eq!(imported.planes().len(), 2);
    let submission = processor
        .submit_video_processing((imported, conversion.conversion))
        .expect("Metal should accept the native ScreenCaptureKit NV12 frame");
    let output = submission
        .wait()
        .expect("Metal should complete NV12-to-BGRA compute");

    assert_eq!(output.width(), metadata.format.width);
    assert_eq!(output.height(), metadata.format.height);
    assert_eq!(processor.metrics().compute_dispatches_encoded, 1);
    assert_eq!(processor.metrics().frames_in_flight, 0);
    assert_eq!(processor.metrics().frames_retired, 1);
    let capture_metrics = capture.metrics();
    assert!(capture_metrics.frames_received > 0);
    assert_eq!(capture_metrics.frames_missing_status, 0);
    assert_eq!(capture_metrics.frames_unknown_status, 0);
    assert_eq!(capture_metrics.frames_rejected, 0);
    managed_session::assert_stops_idempotently(&mut capture);
}
