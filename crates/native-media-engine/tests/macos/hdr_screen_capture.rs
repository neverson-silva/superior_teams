#![cfg(target_os = "macos")]

use std::{thread, time::Duration};

use objc2_core_graphics::CGMainDisplayID;
use superiorteams_media_core::frame::{
    ColorPrimaries, ColorRange, MatrixCoefficients, PixelFormat, TransferFunction,
};
use superiorteams_media_engine::{
    MacScreenCaptureConfig, MacScreenCaptureDynamicRange, MacScreenCaptureRequest, MediaEngine,
};
use superiorteams_media_platform::{
    MacMetalOutputStorage, discover_screen_displays, screen_capture_access_granted,
    screen_capture_hdr_is_supported,
};

#[test]
#[ignore = "requires granted Screen Recording permission and an Apple Silicon Mac with an HDR display"]
fn screencapturekit_hdr_modes_preserve_metadata_and_tone_map_on_metal() {
    assert!(
        screen_capture_access_granted(),
        "grant Screen Recording access to the test binary in System Settings"
    );
    assert!(
        screen_capture_hdr_is_supported(),
        "HDR capture requires Apple Silicon and macOS 15 or later"
    );

    let displays = discover_screen_displays().expect("discover ScreenCaptureKit displays");
    let main_display_id = CGMainDisplayID();
    let display_index = displays
        .iter()
        .position(|display| display.display_id == main_display_id)
        .expect("the main display should be available to ScreenCaptureKit");
    let display = &displays[display_index];
    assert!(display.width_pixels > 0 && display.height_pixels > 0);

    let engine = MediaEngine::for_host();
    let importer = engine
        .video()
        .open_frame_importer()
        .expect("Metal texture cache should initialize");
    let processor = engine
        .video()
        .open_processor()
        .expect("Metal compute should initialize");
    for (dynamic_range, expected_transfer) in [
        (
            MacScreenCaptureDynamicRange::HdrCanonicalDisplay,
            TransferFunction::Pq,
        ),
        (
            MacScreenCaptureDynamicRange::HdrLocalDisplay,
            TransferFunction::Pq,
        ),
    ] {
        let config = MacScreenCaptureConfig::new(3, 24)
            .expect("bounded HDR screen-capture config")
            .with_dynamic_range(dynamic_range);
        let mut capture = engine
            .screen_sharing()
            .start_capture(
                "hdr-main-display",
                MacScreenCaptureRequest::Display(display_index, config),
            )
            .expect("ScreenCaptureKit HDR stream should start");

        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        let frame = loop {
            if let Some(frame) = capture
                .try_next_screen_frame()
                .expect("poll ScreenCaptureKit HDR frame")
            {
                break Some(frame);
            }
            if std::time::Instant::now() >= deadline {
                break None;
            }
            thread::sleep(Duration::from_millis(10));
        };
        let capture_metrics = capture.metrics();
        capture.stop().expect("stop HDR capture cleanly");
        let frame = frame.unwrap_or_else(|| {
            panic!(
                "ScreenCaptureKit did not produce an HDR frame within 15 s; metrics={capture_metrics:?}"
            )
        });

        let metadata = frame.metadata().clone();
        eprintln!(
            "ScreenCaptureKit {dynamic_range:?}: display={}x{}, source_id={}, pixel_format={:?}, bits={}, colorimetry={:?}, metrics={:?}",
            display.width_pixels,
            display.height_pixels,
            display.display_id,
            metadata.format.pixel_format,
            metadata.format.bit_depth,
            metadata.format.colorimetry,
            capture_metrics
        );
        assert_eq!(metadata.format.pixel_format, PixelFormat::P010);
        assert_eq!(metadata.format.bit_depth, 10);
        assert_eq!(metadata.format.colorimetry.range, ColorRange::Full);
        assert_eq!(
            metadata.format.colorimetry.primaries,
            ColorPrimaries::DisplayP3
        );
        assert_eq!(
            metadata.format.colorimetry.matrix,
            MatrixCoefficients::Bt709
        );
        assert_eq!(metadata.format.colorimetry.transfer, expected_transfer);
        assert!(capture_metrics.frames_received > 0);
        assert_eq!(capture_metrics.frames_rejected, 0);
        assert_eq!(capture_metrics.frames_missing_status, 0);
        assert_eq!(capture_metrics.frames_unknown_status, 0);

        let imported = importer
            .import_frame(&frame)
            .expect("ScreenCaptureKit P010 IOSurface should import into Metal");
        let output = processor
            .submit_imported_p010_to_sdr_bgra_with_colorimetry(
                imported,
                metadata.format.colorimetry,
                MacMetalOutputStorage::SharedForDiagnostics,
            )
            .expect("captured PQ/HLG metadata should select the Metal HDR tone-map path")
            .wait()
            .expect("Metal should finish ScreenCaptureKit HDR-to-SDR conversion");

        assert_eq!(output.width(), display.width_pixels as u32);
        assert_eq!(output.height(), display.height_pixels as u32);
        assert_eq!(processor.metrics().frames_in_flight, 0);
    }
    assert_eq!(processor.metrics().compute_dispatches_encoded, 2);
}
