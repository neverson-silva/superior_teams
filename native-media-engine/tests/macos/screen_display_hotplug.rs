#![cfg(target_os = "macos")]

use std::time::{Duration, Instant};

use superiorteams_media_platform::{
    MacScreenCapture, MacScreenCaptureConfig, discover_screen_displays,
    screen_capture_access_granted,
};

const DISPLAY_REMOVAL_TIMEOUT: Duration = Duration::from_secs(120);
const SOURCE_LOSS_SETTLE: Duration = Duration::from_secs(2);

#[test]
#[ignore = "requires Screen Recording permission and manually disconnecting the selected external monitor"]
fn active_display_capture_observes_external_monitor_removal_and_cleans_up() {
    assert!(
        screen_capture_access_granted(),
        "Screen Recording permission must already be granted"
    );
    let displays =
        discover_screen_displays().expect("ScreenCaptureKit display inventory should succeed");
    assert!(
        displays.len() >= 2,
        "connect at least two shareable displays before testing display hotplug"
    );
    let (display_index, target) = displays
        .iter()
        .enumerate()
        .max_by_key(|(_, display)| display.width_pixels)
        .map(|(index, display)| (index, display.clone()))
        .expect("display inventory is non-empty");

    let mut capture = MacScreenCapture::start_display(
        display_index,
        MacScreenCaptureConfig::default().with_cursor_visible(true),
    )
    .expect("selected external display should start a ScreenCaptureKit stream");
    let first_frame_deadline = Instant::now() + Duration::from_secs(10);
    let first_frame = loop {
        if let Some(frame) = capture.try_next_frame() {
            break frame;
        }
        assert!(
            Instant::now() < first_frame_deadline,
            "selected display did not produce its first frame"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(
        (
            first_frame.metadata().format.width,
            first_frame.metadata().format.height
        ),
        (target.width_pixels as u32, target.height_pixels as u32)
    );
    drop(first_frame);
    assert!(capture.metrics().shows_cursor);
    eprintln!(
        "SCREEN_DISPLAY_HOTPLUG_READY display_id={} resolution={}x{}; disconnect this monitor now",
        target.display_id, target.width_pixels, target.height_pixels
    );

    let deadline = Instant::now() + DISPLAY_REMOVAL_TIMEOUT;
    let mut last_inventory_check = Instant::now() - Duration::from_secs(1);
    let mut removed = false;
    while Instant::now() < deadline {
        while capture.try_next_frame().is_some() {}
        if Instant::now().duration_since(last_inventory_check) >= Duration::from_millis(500) {
            last_inventory_check = Instant::now();
            let current = discover_screen_displays()
                .expect("ScreenCaptureKit display inventory should remain queryable");
            if !current
                .iter()
                .any(|display| display.display_id == target.display_id)
            {
                removed = true;
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(
        removed,
        "display {} remained in ScreenCaptureKit inventory for {:?}",
        target.display_id, DISPLAY_REMOVAL_TIMEOUT
    );
    let metrics_at_removal = capture.metrics();
    eprintln!(
        "SCREEN_DISPLAY_REMOVED display_id={} frames_complete={} stream_failures={}",
        target.display_id, metrics_at_removal.frames_complete, metrics_at_removal.stream_failures
    );

    let settle_deadline = Instant::now() + SOURCE_LOSS_SETTLE;
    while Instant::now() < settle_deadline {
        while capture.try_next_frame().is_some() {}
        std::thread::sleep(Duration::from_millis(50));
    }
    let metrics_after_loss = capture.metrics();
    let completed_after_removal = metrics_after_loss
        .frames_complete
        .saturating_sub(metrics_at_removal.frames_complete);
    assert!(
        metrics_after_loss.stream_failures > 0 || completed_after_removal <= 1,
        "removed display continued producing complete frames: before={}, after={}, stream_failures={}",
        metrics_at_removal.frames_complete,
        metrics_after_loss.frames_complete,
        metrics_after_loss.stream_failures
    );
    capture.stop().expect(
        "ScreenCaptureKit stream and native callback resources should clean up after display loss",
    );
    let stopped = capture.metrics();
    assert!(!stopped.is_capturing);
    assert_eq!(stopped.frames_rejected, 0);
    eprintln!(
        "SCREEN_DISPLAY_HOTPLUG_OK display_id={} complete_after_removal={} stream_failures={} last_stream_error={:?} stop=clean",
        target.display_id,
        completed_after_removal,
        stopped.stream_failures,
        stopped.last_stream_error
    );
}
