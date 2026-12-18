#![cfg(target_os = "linux")]

use std::{
    thread,
    time::{Duration, Instant},
};

use superiorteams_media_engine::{
    AudioFormat, LinuxPipeWireAudioCaptureRequest, LinuxPipeWireAudioPlaybackConfig, MediaEngine,
};
use superiorteams_media_platform::{
    LinuxPipeWireAudioPlaybackConfigError, PipeWireAudioPlaybackSubmitError, capture_pipewire_audio,
};

#[test]
fn playback_format_controls_capacity_stride_and_interleaved_validation() {
    let stereo = LinuxPipeWireAudioPlaybackConfig::default();
    assert_eq!(stereo.format(), AudioFormat::new(48_000, 2).unwrap());
    assert_eq!(stereo.maximum_samples_per_block(), 8192);
    assert_eq!(stereo.maximum_outstanding_blocks(), 32);
    assert_eq!(stereo.bytes_per_frame(), 8);
    assert_eq!(stereo.maximum_frames_per_channel(), 4096);
    assert_eq!(stereo.sample_count_for_frames(4096), Ok(8192));
    assert_eq!(
        stereo.sample_count_for_frames(4097),
        Err(PipeWireAudioPlaybackSubmitError::BlockTooLarge)
    );
    assert_eq!(stereo.validate_interleaved_sample_count(8192), Ok(4096));
    assert_eq!(
        stereo.validate_interleaved_sample_count(3),
        Err(PipeWireAudioPlaybackSubmitError::IncompleteInterleavedFrame)
    );

    let mono_format = AudioFormat::new(44_100, 1).unwrap();
    let mono = LinuxPipeWireAudioPlaybackConfig::new(None, mono_format).unwrap();
    assert_eq!(mono.format(), mono_format);
    assert_eq!(mono.bytes_per_frame(), 4);
    assert_eq!(mono.maximum_frames_per_channel(), 8192);
    assert_eq!(mono.sample_count_for_frames(8192), Ok(8192));
    assert_eq!(mono.validate_interleaved_sample_count(441), Ok(441));

    let three_channel =
        LinuxPipeWireAudioPlaybackConfig::new(None, AudioFormat::new(48_000, 3).unwrap()).unwrap();
    assert_eq!(three_channel.bytes_per_frame(), 12);
    assert_eq!(three_channel.sample_count_for_frames(2730), Ok(8190));
    assert_eq!(
        three_channel.sample_count_for_frames(2731),
        Err(PipeWireAudioPlaybackSubmitError::BlockTooLarge)
    );
}

#[test]
fn playback_config_rejects_invalid_targets_and_unsupported_channel_layouts() {
    assert_eq!(
        LinuxPipeWireAudioPlaybackConfig::new(
            Some("  ".into()),
            AudioFormat::new(48_000, 2).unwrap(),
        ),
        Err(LinuxPipeWireAudioPlaybackConfigError::EmptyTarget)
    );
    assert_eq!(
        LinuxPipeWireAudioPlaybackConfig::new(None, AudioFormat::new(48_000, 9).unwrap(),),
        Err(
            LinuxPipeWireAudioPlaybackConfigError::UnsupportedChannelCount {
                requested: 9,
                maximum: 8,
            }
        )
    );
    assert_eq!(
        LinuxPipeWireAudioPlaybackConfigError::UnsupportedChannelCount {
            requested: 9,
            maximum: 8,
        }
        .to_string(),
        "PipeWire audio playback channel count 9 exceeds the maximum of 8"
    );
}

#[test]
fn rejects_invalid_playback_requests_before_connecting_to_pipewire() {
    assert_eq!(
        MediaEngine::for_host()
            .audio()
            .play_diagnostic_tone(Duration::ZERO, None)
            .unwrap_err(),
        "audio playback duration must be greater than zero"
    );
    assert_eq!(
        MediaEngine::for_host()
            .audio()
            .start_playback("bad-target", Some(" ".into()))
            .err()
            .unwrap()
            .to_string(),
        "audio playback adapter failed to start: PipeWire audio playback target must not be empty"
    );
}

#[test]
#[ignore = "requires PipeWire playback and monitor access; set SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK to an Audio/Sink id or name"]
fn pipewire_tone_playback_is_received_by_the_selected_sink_monitor() {
    let target = std::env::var("SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK")
        .expect("set SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK to an Audio/Sink id or name");
    let mut capture = MediaEngine::for_host()
        .audio()
        .start_system_audio_capture(
            "test-tone-monitor",
            LinuxPipeWireAudioCaptureRequest {
                target_object: target.clone(),
            },
        )
        .expect("PipeWire sink monitor should start");
    let playback_target = target.clone();
    let playback = thread::spawn(move || {
        MediaEngine::for_host()
            .audio()
            .play_diagnostic_tone(Duration::from_secs(3), Some(playback_target))
    });
    let timeout = Instant::now() + Duration::from_secs(6);
    let mut captured_blocks = 0_u64;
    let mut peak = 0.0_f32;
    while !playback.is_finished() && Instant::now() < timeout {
        if let Some(block) = capture
            .next_audio_block(Duration::from_millis(100))
            .expect("PipeWire monitor should remain active")
        {
            captured_blocks += 1;
            for sample in block.samples().iter().copied() {
                if sample.is_finite() {
                    peak = peak.max(sample.abs());
                }
            }
        }
    }
    let playback_metrics = playback
        .join()
        .expect("PipeWire playback worker should not panic")
        .expect("PipeWire should play the diagnostic tone");
    capture
        .stop()
        .expect("PipeWire monitor should stop cleanly");
    println!(
        "PipeWire playback metrics: {playback_metrics:?}; monitor_blocks={captured_blocks}; monitor_peak={peak}"
    );

    assert_eq!(playback_metrics.sample_rate_hz, 48_000);
    assert_eq!(playback_metrics.channels, 2);
    assert!(playback_metrics.frames_submitted > 0);
    assert!(playback_metrics.frames_played > 0);
    assert_eq!(
        playback_metrics.frames_played, playback_metrics.frames_submitted,
        "the playback queue must be drained before stop"
    );
    assert_eq!(playback_metrics.discarded_frames, 0, "{playback_metrics:?}");
    assert!(
        playback_metrics.native_buffer_slots_created > 0,
        "{playback_metrics:?}"
    );
    assert_eq!(
        playback_metrics.native_buffer_slots_created, playback_metrics.native_buffer_slots_released,
        "PipeWire playback native buffer slots must be released on stop: {playback_metrics:?}"
    );
    assert!(
        playback_metrics.callback_silence_frames < playback_metrics.frames_requested / 5,
        "PipeWire emitted silence for at least 20% of requested playback frames"
    );
    assert_eq!(playback_metrics.output_buffer_failures, 0);
    let expected_copy_bytes =
        playback_metrics.frames_submitted * 2 * std::mem::size_of::<f32>() as u64;
    assert_eq!(playback_metrics.staging_copy_bytes, expected_copy_bytes);
    assert_eq!(playback_metrics.output_copy_bytes, 0);
    assert!(captured_blocks > 0);
    assert!(peak > 0.01, "sink monitor received only silent samples");
}

#[test]
#[ignore = "requires PipeWire playback and monitor access; set SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK to an Audio/Sink id or name"]
fn pipewire_non_default_mono_format_reaches_the_selected_sink_monitor() {
    let target = std::env::var("SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK")
        .expect("set SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK to an Audio/Sink id or name");
    let engine = MediaEngine::for_host();
    let mut capture = engine
        .audio()
        .start_system_audio_capture(
            "test-mono-format-monitor",
            LinuxPipeWireAudioCaptureRequest {
                target_object: target.clone(),
            },
        )
        .expect("PipeWire sink monitor should start");
    let requested_format = AudioFormat::new(44_100, 1).unwrap();
    let mut playback = engine
        .audio()
        .start_playback_with_format("test-mono-format-playback", Some(target), requested_format)
        .expect("PipeWire should negotiate the requested mono client format");
    assert_eq!(playback.playback_format(), requested_format);
    assert_eq!(playback.maximum_frames_per_buffer(), 8192);

    let deadline = Instant::now() + Duration::from_secs(2);
    let mut next_submit = Instant::now();
    let mut phase = 0.0_f32;
    let phase_step = std::f32::consts::TAU * 440.0 / 44_100.0;
    let mut peak = 0.0_f32;
    while Instant::now() < deadline {
        if next_submit >= deadline {
            break;
        }
        if let Some(wait) = next_submit.checked_duration_since(Instant::now()) {
            thread::sleep(wait);
        }
        if Instant::now() >= deadline {
            break;
        }
        let acquire_deadline = Instant::now() + Duration::from_secs(2);
        let mut buffer = loop {
            match playback.try_acquire_buffer() {
                Ok(buffer) => break buffer,
                Err(PipeWireAudioPlaybackSubmitError::BufferPoolEmpty)
                    if Instant::now() < acquire_deadline =>
                {
                    thread::sleep(Duration::from_millis(2));
                }
                Err(error) => panic!(
                    "PipeWire mono playback buffer acquisition failed: {error}; metrics={:?}",
                    playback.metrics()
                ),
            }
        };
        let frames = 1102;
        let samples = buffer.samples_mut();
        assert!(samples.len() >= frames);
        for sample in &mut samples[..frames] {
            *sample = phase.sin() * 0.12;
            phase += phase_step;
            if phase >= std::f32::consts::TAU {
                phase -= std::f32::consts::TAU;
            }
        }
        buffer
            .submit(frames)
            .expect("PipeWire should accept a mono interleaved frame block");
        next_submit += Duration::from_millis(25);
        while let Some(block) = capture
            .next_audio_block(Duration::from_millis(5))
            .expect("PipeWire sink monitor should remain active")
        {
            peak = block
                .samples()
                .iter()
                .copied()
                .filter(|sample| sample.is_finite())
                .fold(peak, |peak, sample| peak.max(sample.abs()));
        }
    }
    playback.finish_input();
    let drain_deadline = Instant::now() + Duration::from_secs(1);
    while playback.metrics().frames_played < playback.metrics().frames_submitted
        && Instant::now() < drain_deadline
    {
        let _ = capture
            .next_audio_block(Duration::from_millis(20))
            .expect("PipeWire sink monitor should remain active while playback drains");
    }
    let metrics = playback.metrics();
    println!("Non-default PipeWire playback metrics: {metrics:?}; monitor_peak={peak}");
    assert_eq!(metrics.sample_rate_hz, 44_100);
    assert_eq!(metrics.channels, 1);
    assert!(metrics.frames_submitted > 0);
    assert_eq!(metrics.frames_played, metrics.frames_submitted);
    let expected_copy_bytes = metrics.frames_submitted * std::mem::size_of::<f32>() as u64;
    assert_eq!(metrics.staging_copy_bytes, expected_copy_bytes);
    assert_eq!(metrics.output_copy_bytes, 0);
    assert!(peak > 0.01, "sink monitor received only silent samples");
    playback
        .stop()
        .expect("PipeWire mono playback should stop cleanly");
    let stopped_metrics = playback.metrics();
    assert_eq!(stopped_metrics.discarded_frames, 0);
    assert!(
        stopped_metrics.native_buffer_slots_created > 0,
        "{stopped_metrics:?}"
    );
    assert_eq!(
        stopped_metrics.native_buffer_slots_created, stopped_metrics.native_buffer_slots_released,
        "PipeWire mono playback native buffer slots must be released on stop: {stopped_metrics:?}"
    );
    capture
        .stop()
        .expect("PipeWire sink monitor should stop cleanly");
}

#[test]
#[ignore = "captures a selected PipeWire microphone while playing through a selected sink; set SUPERIORTEAMS_PIPEWIRE_AUDIO_TARGET and SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK"]
fn pipewire_microphone_capture_and_playback_run_simultaneously() {
    let microphone = std::env::var("SUPERIORTEAMS_PIPEWIRE_AUDIO_TARGET")
        .expect("set SUPERIORTEAMS_PIPEWIRE_AUDIO_TARGET to an Audio/Source id or name");
    let sink = std::env::var("SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK")
        .expect("set SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK to an Audio/Sink id or name");
    let duration = Duration::from_secs(3);
    let (capture_result, playback_result) = thread::scope(|scope| {
        let capture = scope.spawn(|| capture_pipewire_audio(duration, &microphone));
        let playback = scope.spawn(|| {
            MediaEngine::for_host()
                .audio()
                .play_diagnostic_tone(duration, Some(sink))
        });
        (
            capture.join().expect("microphone worker must not panic"),
            playback.join().expect("playback worker must not panic"),
        )
    });
    let capture_metrics = capture_result.expect("PipeWire microphone should remain active");
    let playback_metrics = playback_result.expect("PipeWire playback should remain active");
    println!(
        "Simultaneous PipeWire metrics: microphone={capture_metrics:?}; playback={playback_metrics:?}"
    );

    assert!(capture_metrics.blocks_received > 0);
    assert!(
        capture_metrics.peak() > 0.001,
        "microphone delivered only silence"
    );
    assert_eq!(capture_metrics.queue_overflows, 0);
    assert_eq!(capture_metrics.buffer_pool_starvations, 0);
    assert_eq!(
        capture_metrics.native_buffers_held,
        capture_metrics.native_buffers_released
    );
    assert!(playback_metrics.frames_submitted > 0);
    assert_eq!(
        playback_metrics.frames_played,
        playback_metrics.frames_submitted
    );
    assert_eq!(playback_metrics.discarded_frames, 0, "{playback_metrics:?}");
    assert_eq!(playback_metrics.callback_underflows, 0);
    assert_eq!(playback_metrics.queue_overflows, 0);
    assert!(
        playback_metrics.native_buffer_slots_created > 0,
        "{playback_metrics:?}"
    );
    assert_eq!(
        playback_metrics.native_buffer_slots_created, playback_metrics.native_buffer_slots_released,
        "simultaneous playback native buffer slots must be released on stop: {playback_metrics:?}"
    );
    let expected_copy_bytes =
        playback_metrics.frames_submitted * 2 * std::mem::size_of::<f32>() as u64;
    assert_eq!(playback_metrics.staging_copy_bytes, expected_copy_bytes);
    assert_eq!(playback_metrics.output_copy_bytes, 0);
}

#[test]
#[ignore = "requires PipeWire playback and monitor access; set SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK to an Audio/Sink id or name"]
fn producer_buffer_lease_reaches_the_pipewire_sink_monitor() {
    let target = std::env::var("SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK")
        .expect("set SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK to an Audio/Sink id or name");
    let engine = MediaEngine::for_host();
    let mut capture = engine
        .audio()
        .start_system_audio_capture(
            "test-direct-buffer-monitor",
            LinuxPipeWireAudioCaptureRequest {
                target_object: target.clone(),
            },
        )
        .expect("PipeWire sink monitor should start");
    let mut playback = engine
        .audio()
        .start_playback("test-direct-buffer-playback", Some(target))
        .expect("PipeWire playback should start");
    let mut peak = 0.0_f32;
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut next_submit = Instant::now();
    let mut phase = 0.0_f32;
    let phase_step = std::f32::consts::TAU * 440.0 / 48_000.0;
    while Instant::now() < deadline {
        if let Some(wait) = next_submit.checked_duration_since(Instant::now()) {
            thread::sleep(wait);
        }
        let acquire_deadline = Instant::now() + Duration::from_secs(2);
        let mut buffer = loop {
            match playback.try_acquire_buffer() {
                Ok(buffer) => break buffer,
                Err(PipeWireAudioPlaybackSubmitError::BufferPoolEmpty)
                    if Instant::now() < acquire_deadline =>
                {
                    thread::sleep(Duration::from_millis(2));
                }
                Err(error) => panic!(
                    "producer should acquire a preallocated PipeWire playback buffer: {error}; metrics={:?}",
                    playback.metrics()
                ),
            }
        };
        let samples = buffer.samples_mut();
        for frame in 0..1200 {
            let sample = phase.sin() * 0.12;
            samples[frame * 2] = sample;
            samples[frame * 2 + 1] = sample;
            phase += phase_step;
            if phase >= std::f32::consts::TAU {
                phase -= std::f32::consts::TAU;
            }
        }
        buffer
            .submit(1200)
            .expect("PipeWire should accept the leased block");
        next_submit += Duration::from_millis(25);
        while let Some(block) = capture
            .next_audio_block(Duration::from_millis(5))
            .expect("PipeWire sink monitor should remain active")
        {
            peak = block
                .samples()
                .iter()
                .copied()
                .filter(|sample| sample.is_finite())
                .fold(peak, |peak, sample| peak.max(sample.abs()));
        }
    }
    playback.finish_input();
    let drain_deadline = Instant::now() + Duration::from_secs(1);
    while playback.metrics().frames_played < playback.metrics().frames_submitted
        && Instant::now() < drain_deadline
    {
        let _ = capture
            .next_audio_block(Duration::from_millis(20))
            .expect("PipeWire monitor should stay active while leased playback drains");
    }
    let metrics = playback.metrics();
    assert!(metrics.frames_submitted > 0);
    assert!(metrics.frames_played > 0);
    let expected_copy_bytes = metrics.frames_submitted * 2 * std::mem::size_of::<f32>() as u64;
    assert_eq!(metrics.staging_copy_bytes, expected_copy_bytes);
    assert_eq!(metrics.output_copy_bytes, 0);
    assert!(peak > 0.01, "sink monitor received only silent samples");
    playback
        .stop()
        .expect("PipeWire playback should stop cleanly");
    let stopped_metrics = playback.metrics();
    assert_eq!(stopped_metrics.discarded_frames, 0);
    assert!(
        stopped_metrics.native_buffer_slots_created > 0,
        "{stopped_metrics:?}"
    );
    assert_eq!(
        stopped_metrics.native_buffer_slots_created, stopped_metrics.native_buffer_slots_released,
        "producer-lease playback native buffer slots must be released on stop: {stopped_metrics:?}"
    );
    capture
        .stop()
        .expect("PipeWire monitor should stop cleanly");
}

#[test]
fn playback_submit_errors_are_stable_and_user_readable() {
    assert_eq!(
        PipeWireAudioPlaybackSubmitError::QueueFull.to_string(),
        "PipeWire audio playback queue is full"
    );
    assert_eq!(
        PipeWireAudioPlaybackSubmitError::IncompleteInterleavedFrame.to_string(),
        "audio playback block has an incomplete interleaved frame"
    );
}
