#![cfg(target_os = "macos")]

use std::time::{Duration, Instant};

use superiorteams_media_platform::{
    MacScreenCapture, MacScreenCaptureConfig, MacScreenCaptureError, discover_screen_displays,
};
#[path = "support.rs"]
mod support;

const CHILD_MARKER: &str = "SUPERIORTEAMS_SCREEN_PARTIAL_FAILURE_TEST_CHILD";
const FAILURE_INJECTION: &str = "SUPERIORTEAMS_TEST_SCREEN_FAIL_AFTER_STREAM_START";

#[test]
#[ignore = "requires Screen Recording authorization and a shareable display; injects failure after native stream start"]
fn startup_failure_after_screen_stream_start_stops_and_reopens() {
    if support::is_supervised_test_child(CHILD_MARKER) {
        run_assertions();
    } else {
        support::run_ignored_hardware_test_with_timeout(
            "startup_failure_after_screen_stream_start_stops_and_reopens",
            CHILD_MARKER,
            Duration::from_secs(60),
        );
    }
}

fn run_assertions() {
    assert!(
        std::env::var_os(FAILURE_INJECTION).is_some(),
        "run this opt-in test with {FAILURE_INJECTION}=1"
    );
    let displays = support::retry_device(
        "ScreenCaptureKit display inventory for partial-startup cleanup",
        || {
            discover_screen_displays()
                .map_err(|error| error.to_string())
                .and_then(|displays| {
                    if displays.is_empty() {
                        Err("no shareable display".to_owned())
                    } else {
                        Ok(displays)
                    }
                })
        },
        |_| true,
    )
    .expect("ScreenCaptureKit should return an authorized shareable display");

    let failure = MacScreenCapture::start_display(0, MacScreenCaptureConfig::default());
    assert!(matches!(
        failure,
        Err(MacScreenCaptureError::StreamStart(message))
            if message.contains("injected startup failure after native stream start")
    ));

    let (mut capture, first_frame) = support::retry_device_until_signal(
        "screen first frame after partial-startup cleanup",
        support::SignalRetryPolicy::for_device(Duration::from_secs(5)),
        || MacScreenCapture::start_display(0, MacScreenCaptureConfig::default()),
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
        MacScreenCapture::stop,
        |_| true,
    )
    .expect("ScreenCaptureKit should release the failed stream and deliver frames after retry");

    assert!(first_frame.metadata().sequence > 0);
    capture
        .stop()
        .expect("reopened screen capture should stop cleanly");
    eprintln!(
        "SCREEN_PARTIAL_STARTUP_OK display_id={} resolution={}x{} injected=after_native_start reopened=true frames_complete={} stop=clean",
        displays[0].display_id,
        displays[0].width_pixels,
        displays[0].height_pixels,
        capture.metrics().frames_complete
    );
}
