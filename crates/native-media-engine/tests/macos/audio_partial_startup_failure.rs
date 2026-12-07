#![cfg(target_os = "macos")]

use std::time::{Duration, Instant};

use superiorteams_media_platform::{MacAudioCapture, MacAudioCaptureConfig, MacAudioCaptureError};
#[path = "support.rs"]
mod support;

const CHILD_MARKER: &str = "SUPERIORTEAMS_AUDIO_PARTIAL_FAILURE_TEST_CHILD";
const FAILURE_INJECTION: &str = "SUPERIORTEAMS_TEST_AUDIO_FAIL_AFTER_INITIALIZE";

#[test]
#[ignore = "requires microphone permission; injects failure after native AudioUnit initialization"]
fn startup_failure_after_audio_unit_initialize_releases_input_and_reopens() {
    if support::is_supervised_test_child(CHILD_MARKER) {
        run_assertions();
    } else {
        support::run_ignored_hardware_test_with_timeout(
            "startup_failure_after_audio_unit_initialize_releases_input_and_reopens",
            CHILD_MARKER,
            Duration::from_secs(45),
        );
    }
}

fn run_assertions() {
    assert!(
        std::env::var_os(FAILURE_INJECTION).is_some(),
        "run this opt-in test with {FAILURE_INJECTION}=1"
    );
    let injected = MacAudioCapture::start_default(MacAudioCaptureConfig::default());
    assert!(matches!(
        injected,
        Err(MacAudioCaptureError::AudioUnit(message))
            if message.contains("injected startup failure after AudioUnit initialization")
    ));

    let (mut capture, first_block) = support::retry_device_until_signal(
        "microphone first block after partial-startup cleanup",
        support::SignalRetryPolicy::for_device(Duration::from_secs(5)),
        || MacAudioCapture::start_default(MacAudioCaptureConfig::default()),
        |capture, timeout| {
            let deadline = Instant::now() + timeout;
            loop {
                if let Some(block) = capture.try_next_block() {
                    return Some(block);
                }
                if Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        },
        MacAudioCapture::stop,
        |error| matches!(error, MacAudioCaptureError::NoDefaultInputDevice),
    )
    .expect("AudioUnit should release its initialized input and deliver audio after retry");

    assert!(first_block.metadata().sequence > 0);
    assert!(first_block.metadata().frames_per_channel > 0);
    capture
        .stop()
        .expect("reopened microphone should stop cleanly");
    let metrics = capture.metrics();
    eprintln!(
        "AUDIO_PARTIAL_STARTUP_OK injected=after_initialize reopened=true frames_rendered={} render_failures={} stop=clean",
        metrics.frames_rendered, metrics.render_failures
    );
}
