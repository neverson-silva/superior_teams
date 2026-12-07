#![cfg(target_os = "macos")]

use superiorteams_media_platform::{MacScreenCapture, MacScreenCaptureConfig};

#[test]
#[ignore = "requires Screen Recording authorization already granted and a shareable display; does not request permission"]
fn authorized_screen_capture_delivers_native_frames_and_stops() {
    let mut capture = MacScreenCapture::start_display(0, MacScreenCaptureConfig::default())
        .expect("grant Screen Recording access to media-engine-lab in System Settings first");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    let mut first_frame = None;
    while std::time::Instant::now() < deadline {
        if let Some(frame) = capture.try_next_frame() {
            first_frame = Some(frame);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let metrics = capture.metrics();
    let (display_width, display_height) = capture
        .display()
        .map(|display| (display.width_pixels, display.height_pixels))
        .expect("capture target should be a display");
    capture
        .stop()
        .expect("ScreenCaptureKit stream should stop cleanly");

    let frame = first_frame.expect("screen stream should deliver a frame before the deadline");
    let format = &frame.metadata().format;
    assert_eq!(format.width as usize, display_width);
    assert_eq!(format.height as usize, display_height);
    assert_eq!(
        format.pixel_format,
        superiorteams_media_core::frame::PixelFormat::Nv12
    );
    assert_eq!(frame.metadata().sequence, 1);
    assert!(metrics.frames_received > 0);
    assert!(
        metrics.shows_cursor,
        "native screen stream includes the cursor"
    );
    assert!(metrics.frames_non_complete <= metrics.frames_received);
    assert_eq!(metrics.frames_missing_status, 0);
    assert_eq!(metrics.frames_unknown_status, 0);
    assert_eq!(metrics.frames_rejected, 0);
    assert!(metrics.synchronization_clock_available);
    assert_eq!(metrics.timestamp_fallbacks, 0);
}
