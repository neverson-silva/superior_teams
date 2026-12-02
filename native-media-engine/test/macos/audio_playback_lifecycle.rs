#![cfg(target_os = "macos")]

use superiorteams_media_platform::{
    MacAudioPlayback, MacAudioPlaybackBufferUnavailable, MacAudioPlaybackConfig,
    MacAudioPlaybackConfigError, MacAudioPlaybackSubmitError,
};

#[test]
fn playback_config_rejects_unbounded_or_empty_limits() {
    assert_eq!(
        MacAudioPlaybackConfig::new(0, 256),
        Err(MacAudioPlaybackConfigError::ZeroQueueCapacity)
    );
    assert_eq!(
        MacAudioPlaybackConfig::new(1, 0),
        Err(MacAudioPlaybackConfigError::ZeroFrameLimit)
    );
    assert!(matches!(
        MacAudioPlaybackConfig::new(65, 256),
        Err(MacAudioPlaybackConfigError::QueueCapacityTooLarge { .. })
    ));
    assert!(matches!(
        MacAudioPlaybackConfig::new(1, 32_769),
        Err(MacAudioPlaybackConfigError::FrameLimitTooLarge { .. })
    ));
}

#[test]
#[ignore = "requires a default macOS output device; submits silence only"]
fn default_output_renders_queued_silence_and_stops_cleanly() {
    let mut playback = MacAudioPlayback::start_default(MacAudioPlaybackConfig::default())
        .expect("the Mac must expose a default CoreAudio output device");
    let format = playback.format();
    assert!(format.sample_rate_hz() > 0);
    assert!(format.channels() > 0);

    for _ in 0..4 {
        let mut buffer = playback
            .try_acquire_buffer()
            .expect("the bounded producer pool should provide a buffer");
        buffer.samples_mut().fill(0.0);
        buffer
            .submit(1024)
            .expect("silence should enter the bounded playback queue");
    }

    std::thread::sleep(std::time::Duration::from_millis(400));
    let metrics = playback.metrics();
    assert!(metrics.callbacks > 0);
    assert_eq!(metrics.blocks_submitted, 4);
    assert!(metrics.blocks_rendered > 0);
    assert!(metrics.frames_from_queue > 0);
    assert!(metrics.frames_silenced > 0);
    assert!(metrics.queue_underflows > 0);
    assert_eq!(metrics.invalid_output_buffers, 0);
    assert_eq!(metrics.oversized_callbacks, 0);
    assert_eq!(metrics.concurrent_callbacks, 0);
    assert_eq!(metrics.last_render_status, 0);
    assert_eq!(metrics.queue_capacity, 8);
    assert_eq!(metrics.buffer_capacity, 10);

    let pending = playback
        .try_acquire_buffer()
        .expect("a producer buffer should remain available before stop");
    playback
        .stop()
        .expect("the output Audio Unit should stop cleanly");
    playback.stop().expect("stop should be idempotent");
    assert_eq!(
        pending.submit(1024),
        Err(MacAudioPlaybackSubmitError::Stopped)
    );
    assert!(matches!(
        playback.try_acquire_buffer(),
        Err(MacAudioPlaybackBufferUnavailable::Stopped)
    ));
}
