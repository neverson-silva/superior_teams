#![cfg(target_os = "macos")]

use superiorteams_media_platform::{
    MacAudioCapture, MacAudioCaptureConfig, MacAudioCaptureConfigError, MacAudioCaptureError,
};
#[path = "support.rs"]
mod support;

#[test]
fn audio_capture_config_bounds_memory_and_callback_work() {
    assert_eq!(
        MacAudioCaptureConfig::new(0, 256),
        Err(MacAudioCaptureConfigError::ZeroQueueCapacity)
    );
    assert!(matches!(
        MacAudioCaptureConfig::new(65, 256),
        Err(MacAudioCaptureConfigError::QueueCapacityTooLarge { .. })
    ));
    assert_eq!(
        MacAudioCaptureConfig::new(2, 0),
        Err(MacAudioCaptureConfigError::ZeroFrameLimit)
    );
    assert!(matches!(
        MacAudioCaptureConfig::new(2, 32_769),
        Err(MacAudioCaptureConfigError::FrameLimitTooLarge { .. })
    ));
}

#[test]
fn default_audio_capture_config_is_bounded_and_nonzero() {
    let config = MacAudioCaptureConfig::default();
    assert!(config.queue_capacity() > 0);
    assert!(config.queue_capacity() <= 64);
    assert!(config.maximum_frames_per_callback() > 0);
    assert!(config.maximum_frames_per_callback() <= 32_768);
}

#[test]
#[ignore = "requires microphone authorization granted by media-engine-lab audio-capture; retries input availability"]
fn authorized_microphone_delivers_bounded_blocks_and_stops() {
    const CHILD_MARKER: &str = "SUPERIORTEAMS_MICROPHONE_TEST_CHILD";
    if support::is_supervised_test_child(CHILD_MARKER) {
        run_microphone_assertions();
    } else {
        support::run_ignored_hardware_test(
            "authorized_microphone_delivers_bounded_blocks_and_stops",
            CHILD_MARKER,
        );
    }
}

#[test]
#[ignore = "requires an authorized physical microphone; injects the runtime permission gate and verifies AudioUnit stop/queue cleanup"]
fn revoked_microphone_gate_stops_capture_and_discards_pending_blocks() {
    let mut capture = MacAudioCapture::start_default(MacAudioCaptureConfig::default())
        .expect("grant microphone permission and connect an input device");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let first_block = loop {
        if let Some(block) = capture.try_next_block() {
            break block;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "authorized microphone did not deliver an initial block"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    drop(first_block);

    capture.revoke_microphone_permission_for_test();
    assert!(capture.try_next_block().is_none());
    let stopped_metrics = capture.metrics();
    assert!(stopped_metrics.permission_revoked);
    assert_eq!(stopped_metrics.queued_blocks, 0);
    assert_eq!(
        stopped_metrics.available_buffers,
        stopped_metrics.buffer_capacity
    );

    std::thread::sleep(std::time::Duration::from_millis(200));
    let final_metrics = capture.metrics();
    assert_eq!(final_metrics.callbacks, stopped_metrics.callbacks);
    assert_eq!(
        final_metrics.frames_rendered,
        stopped_metrics.frames_rendered
    );
    capture
        .stop()
        .expect("revoked microphone AudioUnit should remain safely stoppable");
}

fn run_microphone_assertions() {
    let (mut capture, block) = support::retry_device_until_signal(
        "CoreAudio default microphone input",
        support::SignalRetryPolicy::for_device(std::time::Duration::from_secs(1)),
        || MacAudioCapture::start_default(MacAudioCaptureConfig::default()),
        |capture, timeout| {
            let deadline = std::time::Instant::now() + timeout;
            loop {
                if let Some(block) = capture.try_next_block() {
                    return Some(block);
                }
                if std::time::Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        },
        MacAudioCapture::stop,
        |error| {
            matches!(
                error,
                MacAudioCaptureError::NoDefaultInputDevice | MacAudioCaptureError::AudioUnit(_)
            )
        },
    )
    .expect("grant microphone permission and connect an input device; startup and first-block acquisition retry for five seconds");

    capture
        .stop()
        .expect("CoreAudio Audio Unit should stop cleanly");
    assert!(block.metadata().sequence > 0);
    assert!(block.metadata().timestamp_ns > 0);
    assert!(block.metadata().frames_per_channel > 0);
    assert_eq!(
        block.samples().len(),
        block.metadata().frames_per_channel * usize::from(block.metadata().format.channels())
    );
    assert!(capture.metrics().frames_rendered > 0);
}
