#![cfg(target_os = "linux")]

use std::{
    thread,
    time::{Duration, Instant},
};

use superiorteams_media_engine::{LinuxPipeWireAudioCaptureRequest, MediaEngine};
use superiorteams_media_platform::{PipeWireAudioPlaybackSubmitError, capture_pipewire_audio};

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
    assert!(
        playback_metrics.callback_silence_frames < playback_metrics.frames_requested / 5,
        "PipeWire emitted silence for at least 20% of requested playback frames"
    );
    assert_eq!(playback_metrics.output_buffer_failures, 0);
    assert_eq!(playback_metrics.staging_copy_bytes, 0);
    assert_eq!(playback_metrics.output_copy_bytes, 0);
    assert!(captured_blocks > 0);
    assert!(peak > 0.01, "sink monitor received only silent samples");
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
    assert_eq!(playback_metrics.callback_underflows, 0);
    assert_eq!(playback_metrics.queue_overflows, 0);
    assert_eq!(playback_metrics.staging_copy_bytes, 0);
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
    let metrics = playback.metrics();
    assert!(metrics.frames_submitted > 0);
    assert!(metrics.frames_played > 0);
    assert_eq!(metrics.staging_copy_bytes, 0);
    assert_eq!(metrics.output_copy_bytes, 0);
    assert!(peak > 0.01, "sink monitor received only silent samples");
    playback
        .stop()
        .expect("PipeWire playback should stop cleanly");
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
