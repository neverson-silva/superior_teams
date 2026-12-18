#![cfg(target_os = "macos")]

use superiorteams_media_platform::{
    MacAudioPlayback, MacAudioPlaybackBufferUnavailable, MacAudioPlaybackConfig,
    MacAudioPlaybackConfigError, MacAudioPlaybackError, MacAudioPlaybackSubmitError,
};
#[path = "support.rs"]
mod support;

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
#[ignore = "requires a default macOS output device; plays a low-amplitude diagnostic tone"]
fn default_output_renders_queued_tone_and_stops_cleanly() {
    const CHILD_MARKER: &str = "SUPERIORTEAMS_SPEAKER_TEST_CHILD";
    if support::is_supervised_test_child(CHILD_MARKER) {
        run_output_assertions();
    } else {
        support::run_ignored_hardware_test(
            "default_output_renders_queued_tone_and_stops_cleanly",
            CHILD_MARKER,
        );
    }
}

fn run_output_assertions() {
    let (mut playback, _) = support::retry_device_until_signal(
        "CoreAudio default output",
        support::SignalRetryPolicy::for_device(std::time::Duration::from_secs(1)),
        || MacAudioPlayback::start_default(MacAudioPlaybackConfig::default()),
        |playback, timeout| {
            let deadline = std::time::Instant::now() + timeout;
            loop {
                let callbacks = playback.metrics().callbacks;
                if callbacks > 0 {
                    return Some(callbacks);
                }
                if std::time::Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        },
        MacAudioPlayback::stop,
        |error| {
            matches!(
                error,
                MacAudioPlaybackError::NoDefaultOutputDevice
                    | MacAudioPlaybackError::AudioUnit(_)
                    | MacAudioPlaybackError::AudioQueue { .. }
            )
        },
    )
    .expect("connect or enable a CoreAudio output device; startup and first render callback retry for five seconds");
    let format = playback.format();
    assert!(format.sample_rate_hz() > 0);
    assert!(format.channels() > 0);

    let target_frames = (format.sample_rate_hz() / 4).max(1) as u64;
    let frames_per_buffer = playback.maximum_frames_per_buffer().min(1024);
    let channels = usize::from(format.channels());
    let mut submitted_frames = 0_u64;
    let producer_deadline = std::time::Instant::now() + support::DEVICE_RETRY_TIMEOUT;
    while submitted_frames < target_frames {
        assert!(
            std::time::Instant::now() < producer_deadline,
            "CoreAudio output did not make room for diagnostic buffers before the deadline"
        );
        let mut buffer = match playback.try_acquire_buffer() {
            Ok(buffer) => buffer,
            Err(MacAudioPlaybackBufferUnavailable::PoolEmpty) => {
                std::thread::sleep(std::time::Duration::from_millis(25));
                continue;
            }
            Err(MacAudioPlaybackBufferUnavailable::Stopped) => {
                panic!("CoreAudio output stopped while queuing the diagnostic tone");
            }
        };
        let frames = (target_frames - submitted_frames).min(frames_per_buffer as u64) as usize;
        let samples = buffer.samples_mut();
        for frame_offset in 0..frames {
            let frame = submitted_frames + frame_offset as u64;
            let phase =
                std::f64::consts::TAU * 440.0 * frame as f64 / f64::from(format.sample_rate_hz());
            let sample = (phase.sin() as f32) * 0.03;
            let start = frame_offset * channels;
            samples[start..start + channels].fill(sample);
        }

        match buffer.submit(frames) {
            Ok(_) => submitted_frames += frames as u64,
            Err(MacAudioPlaybackSubmitError::QueueFull) => {
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(error) => panic!("could not submit the diagnostic tone: {error}"),
        }
    }

    let deadline = std::time::Instant::now() + support::DEVICE_RETRY_TIMEOUT;
    while std::time::Instant::now() < deadline {
        let metrics = playback.metrics();
        if metrics.frames_from_queue >= target_frames && metrics.queue_underflows > 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let metrics = playback.metrics();
    assert!(metrics.callbacks > 0);
    assert!(metrics.blocks_submitted > 0);
    assert!(metrics.blocks_rendered > 0);
    assert!(metrics.frames_from_queue >= target_frames);
    assert!(metrics.frames_silenced > 0);
    assert!(metrics.queue_underflows > 0);
    assert_eq!(metrics.invalid_output_buffers, 0);
    assert_eq!(metrics.oversized_callbacks, 0);
    assert_eq!(metrics.concurrent_callbacks, 0);
    assert_eq!(metrics.last_render_status, 0);
    assert_eq!(
        metrics.queue_capacity,
        MacAudioPlaybackConfig::default().queue_capacity()
    );
    assert_eq!(
        metrics.buffer_capacity,
        MacAudioPlaybackConfig::default().queue_capacity() + 2
    );

    let pending = playback
        .try_acquire_buffer()
        .expect("a producer buffer should remain available before stop");
    playback
        .stop()
        .expect("the output AudioQueue should stop cleanly");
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
