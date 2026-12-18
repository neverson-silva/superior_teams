#![cfg(target_os = "macos")]

use std::time::{Duration, Instant};

use superiorteams_media_core::frame::PixelFormat;
use superiorteams_media_engine::{MacScreenCaptureConfig, MacScreenCaptureRequest, MediaEngine};
use superiorteams_media_platform::{
    MacMetalYuvConversion, MacScreenCaptureTarget, discover_screen_displays,
    screen_capture_access_granted,
};

#[path = "support.rs"]
#[allow(dead_code)]
mod support;

#[test]
#[ignore = "requires Screen Recording authorization and at least two shareable displays; does not request permission"]
fn every_discovered_display_captures_and_processes_a_frame_on_metal() {
    const CHILD_MARKER: &str = "SUPERIORTEAMS_MULTI_DISPLAY_CAPTURE_TEST_CHILD";
    if support::is_supervised_test_child(CHILD_MARKER) {
        run_display_capture_assertions();
    } else {
        support::run_ignored_hardware_test_with_timeout(
            "every_discovered_display_captures_and_processes_a_frame_on_metal",
            CHILD_MARKER,
            Duration::from_secs(90),
        );
    }
}

fn run_display_capture_assertions() {
    assert!(
        screen_capture_access_granted(),
        "grant Screen Recording access to media-engine-lab in System Settings first"
    );
    let displays = support::retry_device(
        "ScreenCaptureKit display inventory",
        || {
            let displays = discover_screen_displays().map_err(|error| error.to_string())?;
            if displays.len() < 2 {
                Err(format!(
                    "expected at least two shareable displays, found {}",
                    displays.len()
                ))
            } else {
                Ok(displays)
            }
        },
        |_| true,
    )
    .expect("connect at least two displays; inventory retries for five seconds");

    let engine = MediaEngine::for_host();
    let importer = engine
        .video()
        .open_frame_importer()
        .expect("Metal texture cache should initialize");
    let processor = engine
        .video()
        .open_processor()
        .expect("Metal compute should initialize");

    for (display_index, display) in displays.iter().enumerate() {
        let mut captured = None;
        let mut last_attempt = String::from("capture did not start");
        for attempt in 1..=3 {
            let mut capture = match engine.screen_sharing().start_capture(
                format!("test-display-{}", display.display_id),
                MacScreenCaptureRequest::Display(display_index, MacScreenCaptureConfig::default()),
            ) {
                Ok(capture) => capture,
                Err(error) => {
                    last_attempt = format!("start attempt {attempt}: {error}");
                    if attempt < 3 {
                        std::thread::sleep(Duration::from_secs(2));
                    }
                    continue;
                }
            };

            let frame_deadline = Instant::now() + Duration::from_secs(2);
            let first_frame = loop {
                match capture.try_next_screen_frame() {
                    Ok(Some(frame)) => break Some(frame),
                    Ok(None) if Instant::now() < frame_deadline => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Ok(None) => break None,
                    Err(error) => {
                        last_attempt =
                            format!("display {} frame poll: {error}", display.display_id);
                        break None;
                    }
                }
            };

            if let Some(frame) = first_frame {
                captured = Some((capture, frame));
                break;
            }

            let metrics = capture.metrics();
            capture.stop().unwrap_or_else(|error| {
                panic!("display {} cleanup failed: {error}", display.display_id)
            });
            if last_attempt.starts_with("capture did not start") {
                last_attempt = format!(
                    "display {} produced no frame in 2 s; callbacks={}, rejected={}",
                    display.display_id, metrics.frames_received, metrics.frames_rejected
                );
            }
            if attempt < 3 {
                std::thread::sleep(Duration::from_secs(2));
            }
        }

        let (mut capture, frame) = captured.unwrap_or_else(|| {
            panic!(
                "display {} remained unavailable after bounded retries: {last_attempt}",
                display.display_id
            )
        });
        assert!(
            matches!(
                capture.screen_source(),
                MacScreenCaptureTarget::Display(source) if source.display_id == display.display_id
            ),
            "capture should remain bound to the selected display ID"
        );
        let metadata = frame.metadata().clone();
        assert_eq!(metadata.format.pixel_format, PixelFormat::Nv12);
        assert_eq!(metadata.format.width as usize, display.width_pixels);
        assert_eq!(metadata.format.height as usize, display.height_pixels);

        let conversion = MacMetalYuvConversion::resolve_colorimetry(metadata.format.colorimetry);
        let imported = engine
            .video()
            .import_native_frame(&importer, &frame)
            .expect("ScreenCaptureKit Core Video planes should import into Metal");
        assert_eq!(imported.planes().len(), 2);
        let output = engine
            .video()
            .submit_processing(&processor, (imported, conversion.conversion))
            .expect("Metal should accept the native ScreenCaptureKit frame")
            .wait()
            .expect("Metal should complete NV12-to-BGRA compute");
        assert_eq!(output.width(), metadata.format.width);
        assert_eq!(output.height(), metadata.format.height);

        let metrics = capture.metrics();
        assert!(metrics.frames_received > 0);
        assert!(
            metrics.shows_cursor,
            "native stream includes the system cursor"
        );
        assert_eq!(metrics.frames_missing_status, 0);
        assert_eq!(metrics.frames_unknown_status, 0);
        assert_eq!(metrics.frames_rejected, 0);
        capture
            .stop()
            .unwrap_or_else(|error| panic!("display {} stop failed: {error}", display.display_id));
        assert_eq!(processor.metrics().frames_in_flight, 0);
        eprintln!(
            "display capture validated through MediaEngine/Metal: id={}, index={}, size={}x{}, frames={}",
            display.display_id,
            display_index,
            metadata.format.width,
            metadata.format.height,
            metrics.frames_received
        );
    }
}
