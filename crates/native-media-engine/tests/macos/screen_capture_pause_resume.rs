#![cfg(target_os = "macos")]

use std::time::{Duration, Instant};

use superiorteams_media_core::session::SessionState;
use superiorteams_media_engine::{
    MacScreenCaptureConfig, MacScreenCaptureRequest, MediaEngine, host::MacScreenCapture,
};
use superiorteams_media_platform::{discover_screen_displays, screen_capture_access_granted};

#[path = "support.rs"]
#[allow(dead_code)]
mod support;

#[test]
#[ignore = "requires existing Screen Recording authorization and one shareable display; does not request permission or open a diagnostic window"]
fn screen_capture_pauses_and_resumes_the_native_stream() {
    const CHILD_MARKER: &str = "SUPERIORTEAMS_SCREEN_PAUSE_RESUME_TEST_CHILD";
    if support::is_supervised_test_child(CHILD_MARKER) {
        run_pause_resume_assertions();
    } else {
        support::run_ignored_hardware_test_with_timeout(
            "screen_capture_pauses_and_resumes_the_native_stream",
            CHILD_MARKER,
            Duration::from_secs(90),
        );
    }
}

fn run_pause_resume_assertions() {
    assert!(
        screen_capture_access_granted(),
        "grant Screen Recording access to media-engine-lab before running this opt-in test"
    );
    let displays = support::retry_device(
        "ScreenCaptureKit display inventory",
        || {
            let displays = discover_screen_displays().map_err(|error| error.to_string())?;
            if displays.is_empty() {
                Err("ScreenCaptureKit returned no shareable display".to_owned())
            } else {
                Ok(displays)
            }
        },
        |_| true,
    )
    .expect("connect or enable a shareable display; inventory retries for five seconds");
    let display = &displays[0];
    let display_id = display.display_id;
    let display_width = display.width_pixels;
    let display_height = display.height_pixels;
    let engine = MediaEngine::for_host();
    let request = MacScreenCaptureRequest::Display(0, MacScreenCaptureConfig::default());
    let mut last_error = String::from("capture did not start");
    let mut started_capture = None;
    for attempt in 1..=3 {
        match engine
            .screen_sharing()
            .start_capture("screen-pause-resume-test", request)
        {
            Ok(mut capture) => {
                match wait_for_frame(&mut capture, Duration::from_secs(5)) {
                    Ok(Some(frame)) => {
                        started_capture = Some((capture, frame));
                        break;
                    }
                    Ok(None) => {
                        last_error = format!("display {display_id} produced no frame within 5 s");
                        capture.stop().unwrap_or_else(|error| {
                        panic!("display {display_id} cleanup after retryable no-frame failed: {error}")
                    });
                    }
                    Err(error) => {
                        last_error = format!("display {display_id} frame poll failed: {error}");
                        capture.stop().unwrap_or_else(|stop_error| {
                        panic!("display {display_id} cleanup after frame error failed: {stop_error}")
                    });
                    }
                }
            }
            Err(error) => last_error = error.to_string(),
        }
        if attempt < 3 {
            std::thread::sleep(Duration::from_secs(2));
        }
    }
    let (mut capture, first_frame) = started_capture.unwrap_or_else(|| {
        panic!("display {display_id} remained unavailable after bounded retries: {last_error}")
    });
    let first_timestamp_ns = first_frame.metadata().timestamp_ns;
    let first_sequence = first_frame.metadata().sequence;
    drop(first_frame);
    assert_eq!(capture.state(), SessionState::Running);
    assert!(capture.metrics().is_capturing);

    capture
        .pause()
        .expect("ScreenCaptureKit pause should stop the native stream");
    assert_eq!(capture.state(), SessionState::Paused);
    assert!(!capture.metrics().is_capturing);
    assert!(
        capture
            .try_next_screen_frame()
            .expect("paused capture poll should succeed")
            .is_none()
    );
    let paused_complete_frames = capture.metrics().frames_complete;
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        capture
            .try_next_screen_frame()
            .expect("paused capture poll should remain valid")
            .is_none()
    );
    assert_eq!(
        capture.metrics().frames_complete,
        paused_complete_frames,
        "native ScreenCaptureKit stream must stop producing complete frames while paused"
    );
    capture.pause().expect("pause should be idempotent");

    let mut last_resume_error = String::from("resume was not attempted");
    let mut resumed = false;
    for attempt in 1..=3 {
        match capture.resume() {
            Ok(()) => {
                resumed = true;
                break;
            }
            Err(error) => {
                last_resume_error = error.to_string();
                if attempt < 3 {
                    std::thread::sleep(Duration::from_secs(2));
                }
            }
        }
    }
    assert!(
        resumed,
        "ScreenCaptureKit resume failed after bounded retries: {last_resume_error}"
    );
    assert_eq!(capture.state(), SessionState::Running);
    assert!(capture.metrics().is_capturing);

    let resumed_frame = wait_for_frame(&mut capture, Duration::from_secs(5))
        .expect("resumed stream frame polling should succeed")
        .expect("resumed ScreenCaptureKit stream should deliver a frame");
    assert!(resumed_frame.metadata().sequence > first_sequence);
    assert!(resumed_frame.metadata().timestamp_ns > first_timestamp_ns);
    drop(resumed_frame);

    capture
        .stop()
        .expect("resumed ScreenCaptureKit stream should stop cleanly");
    assert_eq!(capture.state(), SessionState::Stopped);
    assert!(!capture.metrics().is_capturing);
    assert_eq!(capture.metrics().frames_rejected, 0);
    assert_eq!(capture.metrics().stream_failures, 0);
    eprintln!(
        "screen capture pause/resume validated: display_id={display_id}, size={display_width}x{display_height}, paused_complete_frames={paused_complete_frames}, final_complete_frames={}",
        capture.metrics().frames_complete
    );
}

fn wait_for_frame(
    capture: &mut superiorteams_media_engine::ManagedScreenCapture<MacScreenCapture>,
    timeout: Duration,
) -> Result<
    Option<superiorteams_media_core::frame::VideoFrame>,
    superiorteams_media_platform::MacScreenCaptureError,
> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(frame) = capture.try_next_screen_frame()? {
            return Ok(Some(frame));
        }
        if Instant::now() >= deadline {
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}
