#![cfg(target_os = "macos")]

use superiorteams_media_platform::{
    MacAudioCapture, MacAudioCaptureConfig, MacAudioCaptureConfigError,
};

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
#[ignore = "requires an input device and microphone authorization already granted in macOS; does not request permission"]
fn authorized_microphone_delivers_bounded_blocks_and_stops() {
    let mut capture = MacAudioCapture::start_default(MacAudioCaptureConfig::default())
        .expect("grant microphone access to the standalone lab and connect an input device first");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    let mut first = None;

    while std::time::Instant::now() < deadline {
        if let Some(block) = capture.try_next_block() {
            first = Some(block);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    capture
        .stop()
        .expect("CoreAudio Audio Unit should stop cleanly");
    let block = first.expect("microphone should produce an audio block before the deadline");
    assert!(block.metadata().sequence > 0);
    assert!(block.metadata().timestamp_ns > 0);
    assert!(block.metadata().frames_per_channel > 0);
    assert_eq!(
        block.samples().len(),
        block.metadata().frames_per_channel * usize::from(block.metadata().format.channels())
    );
    assert!(capture.metrics().frames_rendered > 0);
}
