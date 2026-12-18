#![cfg(target_os = "linux")]

use std::process::Command;
use std::time::{Duration, Instant};
use superiorteams_media_engine::AudioFormat;
use superiorteams_media_platform::linux_model::{
    MAX_PIPEWIRE_AUDIO_RECOVERIES, PipeWireAudioRecoveryAction, choose_pipewire_audio_recovery,
};
use superiorteams_media_platform::{
    LinuxPipeWireAudioCapture, LinuxPipeWireAudioPlayback, LinuxPipeWireAudioPlaybackConfig,
    PipeWireAudioPlaybackSubmitError,
};

#[test]
fn interrupted_active_audio_stream_reconnects_once() {
    assert_eq!(MAX_PIPEWIRE_AUDIO_RECOVERIES, 1);
    assert_eq!(
        choose_pipewire_audio_recovery(true, 0),
        PipeWireAudioRecoveryAction::ReconnectStream
    );
    assert_eq!(
        choose_pipewire_audio_recovery(true, 1),
        PipeWireAudioRecoveryAction::Stop
    );
}

#[test]
fn setup_or_initial_negotiation_failure_does_not_retry() {
    assert_eq!(
        choose_pipewire_audio_recovery(false, 0),
        PipeWireAudioRecoveryAction::Stop
    );
}

#[test]
fn excessive_recovery_count_stops_without_wrapping() {
    assert_eq!(
        choose_pipewire_audio_recovery(true, u8::MAX),
        PipeWireAudioRecoveryAction::Stop
    );
}

#[test]
#[ignore = "requires restarting the active PipeWire user service during capture; set SUPERIORTEAMS_PIPEWIRE_AUDIO_TARGET"]
fn active_pipewire_audio_capture_reconnects_after_server_restart() {
    let target = std::env::var("SUPERIORTEAMS_PIPEWIRE_AUDIO_TARGET")
        .expect("set SUPERIORTEAMS_PIPEWIRE_AUDIO_TARGET to an Audio/Source id or name");
    let mut capture = LinuxPipeWireAudioCapture::start(&target)
        .expect("PipeWire should start a microphone capture session");
    eprintln!("PIPEWIRE_AUDIO_RECOVERY_CAPTURE_READY");
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        match capture.next_block(Duration::from_millis(250)) {
            Ok(Some(block)) => drop(block),
            Ok(None) => {}
            Err(error) => panic!(
                "capture worker failed before recovery completed: {error}; metrics={:?}",
                capture.metrics()
            ),
        }
    }
    capture
        .stop()
        .expect("capture worker should stop after its recovery window");
    let metrics = capture.metrics();

    assert!(metrics.blocks_received > 0, "metrics={metrics:?}");
    assert!(metrics.recovery_attempts > 0, "metrics={metrics:?}");
    assert_eq!(metrics.queue_overflows, 0);
    assert_eq!(metrics.buffer_pool_starvations, 0);
    assert!(metrics.native_buffers_held > 0, "metrics={metrics:?}");
    assert_eq!(
        metrics.native_buffers_held, metrics.native_buffers_released,
        "metrics={metrics:?}"
    );
    assert_eq!(metrics.release_queue_overflows, 0);
}

#[test]
#[ignore = "restarts the user PipeWire service and needs sink monitor access; set SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK"]
fn active_pipewire_audio_playback_reconnects_after_server_restart() {
    let sink = std::env::var("SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK")
        .expect("set SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK to an Audio/Sink name or id");
    let service_active = Command::new("systemctl")
        .args(["--user", "is-active", "--quiet", "pipewire.service"])
        .status()
        .expect("systemctl --user should be available for this opt-in test");
    assert!(
        service_active.success(),
        "user pipewire.service must be active"
    );

    let format = AudioFormat::new(48_000, 2).expect("stereo F32 format should be valid");
    let mut monitor = LinuxPipeWireAudioCapture::start_sink_monitor(&sink)
        .expect("the selected PipeWire sink monitor should start");
    let mut playback = LinuxPipeWireAudioPlayback::start_with_format(Some(&sink), format)
        .expect("PipeWire playback should start with the requested format");
    let node_before_restart = playback.metrics().stream_node_id;
    let mut phase = 0.0_f32;

    let baseline_deadline = Instant::now() + Duration::from_secs(1);
    let mut baseline_peak = 0.0_f32;
    while Instant::now() < baseline_deadline {
        match submit_tone_block(&playback, format, &mut phase) {
            Ok(_) | Err(PipeWireAudioPlaybackSubmitError::BufferPoolEmpty) => {}
            Err(error) => panic!(
                "baseline playback failed: {error}; metrics={:?}",
                playback.metrics()
            ),
        }
        if let Some(block) = monitor
            .next_block(Duration::from_millis(20))
            .expect("sink monitor should be active before the service restart")
        {
            baseline_peak = sample_peak(block.samples(), baseline_peak);
        }
    }
    assert!(
        baseline_peak > 0.01,
        "sink monitor received no baseline tone"
    );

    let restart = Command::new("systemctl")
        .args(["--user", "restart", "pipewire.service"])
        .status()
        .expect("systemctl --user should restart pipewire.service");
    assert!(
        restart.success(),
        "systemctl --user restart pipewire.service failed"
    );

    let recovery_deadline = Instant::now() + Duration::from_secs(20);
    let mut submitted_after_recovery = 0_u64;
    let mut post_restart_peak = 0.0_f32;
    let mut post_restart_blocks = 0_u64;
    while Instant::now() < recovery_deadline {
        let playback_metrics = playback.metrics();
        if playback_metrics.recovery_successes > 0 {
            match submit_tone_block(&playback, format, &mut phase) {
                Ok(frames) => submitted_after_recovery += frames as u64,
                Err(PipeWireAudioPlaybackSubmitError::BufferPoolEmpty) => {}
                Err(error) => panic!(
                    "playback failed after its reconnect: {error}; metrics={playback_metrics:?}"
                ),
            }
        }
        if let Some(block) = monitor
            .next_block(Duration::from_millis(20))
            .expect("sink monitor should recover with the restarted PipeWire service")
        {
            if playback.metrics().recovery_successes > 0
                && monitor.metrics().recovery_attempts > 0
                && submitted_after_recovery > 0
            {
                post_restart_blocks += 1;
                post_restart_peak = sample_peak(block.samples(), post_restart_peak);
            }
        }
        let playback_metrics = playback.metrics();
        if playback_metrics.recovery_successes == 1
            && monitor.metrics().recovery_attempts > 0
            && post_restart_blocks >= 4
            && post_restart_peak > 0.01
        {
            break;
        }
    }

    let after_recovery = playback.metrics();
    assert_eq!(after_recovery.recovery_attempts, 1, "{after_recovery:?}");
    assert_eq!(after_recovery.recovery_successes, 1, "{after_recovery:?}");
    assert!(after_recovery.stream_node_id > 0);
    assert_eq!(after_recovery.sample_rate_hz, format.sample_rate_hz());
    assert_eq!(after_recovery.channels, format.channels());
    assert!(after_recovery.frames_played > 0, "{after_recovery:?}");
    assert!(submitted_after_recovery > 0, "{after_recovery:?}");
    assert!(post_restart_blocks >= 4, "{after_recovery:?}");
    assert!(
        post_restart_peak > 0.01,
        "sink monitor received no post-restart tone: {after_recovery:?}; peak={post_restart_peak}"
    );
    assert!(
        after_recovery.output_buffer_failures == 0,
        "{after_recovery:?}"
    );

    playback.finish_input();
    let drain_deadline = Instant::now() + Duration::from_secs(2);
    while playback.metrics().frames_played < playback.metrics().frames_submitted
        && Instant::now() < drain_deadline
    {
        let _ = monitor
            .next_block(Duration::from_millis(20))
            .expect("sink monitor should stay active while playback drains");
    }
    let final_playback_metrics = playback.metrics();
    let maximum_staging_bytes = final_playback_metrics.frames_submitted
        * u64::from(format.channels())
        * std::mem::size_of::<f32>() as u64;
    assert!(final_playback_metrics.staging_copy_bytes > 0);
    assert!(final_playback_metrics.staging_copy_bytes <= maximum_staging_bytes);
    assert_eq!(final_playback_metrics.output_copy_bytes, 0);
    playback
        .stop()
        .expect("reconnected PipeWire playback should stop cleanly");
    let stopped_playback_metrics = playback.metrics();
    assert_eq!(
        stopped_playback_metrics.frames_submitted,
        stopped_playback_metrics.frames_played + stopped_playback_metrics.discarded_frames,
        "all accepted audio should be played or accounted as discarded: {stopped_playback_metrics:?}"
    );
    assert!(
        stopped_playback_metrics.native_buffer_slots_created > 0,
        "{stopped_playback_metrics:?}"
    );
    assert_eq!(
        stopped_playback_metrics.native_buffer_slots_created,
        stopped_playback_metrics.native_buffer_slots_released,
        "recovered playback must release all old and new native buffer slots: {stopped_playback_metrics:?}"
    );
    monitor
        .stop()
        .expect("reconnected PipeWire sink monitor should stop cleanly");

    let capture_metrics = monitor.metrics();
    assert!(capture_metrics.blocks_received > 0, "{capture_metrics:?}");
    assert!(capture_metrics.recovery_attempts > 0, "{capture_metrics:?}");
    assert_eq!(
        capture_metrics.native_buffers_held, capture_metrics.native_buffers_released,
        "{capture_metrics:?}"
    );
    assert_eq!(capture_metrics.release_queue_overflows, 0);
    assert_ne!(node_before_restart, 0);
    println!(
        "PipeWire playback recovery: before_node={node_before_restart}; playback={stopped_playback_metrics:?}; monitor={capture_metrics:?}; baseline_peak={baseline_peak}; post_restart_peak={post_restart_peak}"
    );
}

#[test]
#[ignore = "requires a selected PipeWire sink monitor; set SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK and SUPERIORTEAMS_PIPEWIRE_PLAYBACK_TEST_INTERRUPT_AFTER_ACTIVE=1"]
fn active_playback_fault_reconnects_to_the_same_selected_sink() {
    let sink = std::env::var("SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK")
        .expect("set SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK to an Audio/Sink id or name");
    assert_eq!(
        std::env::var("SUPERIORTEAMS_PIPEWIRE_PLAYBACK_TEST_INTERRUPT_AFTER_ACTIVE").as_deref(),
        Ok("1"),
        "run with the feature-gated one-time active-stream interruption enabled"
    );

    let target = sink.trim();
    assert!(!target.is_empty(), "selected sink target must not be empty");
    let format = AudioFormat::new(48_000, 2).expect("stereo F32 format should be valid");
    let config = LinuxPipeWireAudioPlaybackConfig::new(Some(target.to_owned()), format)
        .expect("explicit selected sink and format should be valid");
    assert_eq!(config.target_object(), Some(target));

    let mut monitor = LinuxPipeWireAudioCapture::start_sink_monitor(target)
        .expect("the explicitly selected PipeWire sink monitor should start");
    let mut playback = LinuxPipeWireAudioPlayback::start_with_config(config)
        .expect("PipeWire playback should start on the explicitly selected sink");
    let initial_node = playback.metrics().stream_node_id;
    assert_ne!(initial_node, 0);

    let mut phase = 0.0_f32;
    let first_recovery_deadline = Instant::now() + Duration::from_secs(10);
    let mut initial_sink_peak = 0.0_f32;
    while playback.metrics().recovery_attempts == 0 && Instant::now() < first_recovery_deadline {
        match submit_tone_block(&playback, format, &mut phase) {
            Ok(_) | Err(PipeWireAudioPlaybackSubmitError::BufferPoolEmpty) => {}
            Err(PipeWireAudioPlaybackSubmitError::Stopped)
                if playback.metrics().recovery_attempts == 0 =>
            {
                // The injected stream failure can be visible to the producer
                // just before the worker publishes its single recovery attempt.
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => panic!(
                "selected-sink playback failed before the injected interruption: {error}; metrics={:?}",
                playback.metrics()
            ),
        }
        if let Some(block) = monitor
            .next_block(Duration::from_millis(20))
            .expect("selected sink monitor should remain active before interruption")
        {
            initial_sink_peak = sample_peak(block.samples(), initial_sink_peak);
        }
    }
    let interrupted = playback.metrics();
    assert_eq!(interrupted.recovery_attempts, 1, "{interrupted:?}");
    assert!(interrupted.frames_played > 0, "{interrupted:?}");
    assert!(
        initial_sink_peak > 0.01,
        "the selected sink monitor should receive the first stream's tone; metrics={interrupted:?}; peak={initial_sink_peak}"
    );

    let recovery_deadline = Instant::now() + Duration::from_secs(15);
    let mut frames_played_at_reconnect = None;
    let mut submitted_after_reconnect = 0_u64;
    let mut selected_sink_peak_after_reconnect = 0.0_f32;
    while Instant::now() < recovery_deadline {
        let before_submit = playback.metrics();
        if before_submit.recovery_successes > 0 {
            let baseline = *frames_played_at_reconnect.get_or_insert(before_submit.frames_played);
            match submit_tone_block(&playback, format, &mut phase) {
                Ok(frames) => submitted_after_reconnect += frames as u64,
                Err(PipeWireAudioPlaybackSubmitError::BufferPoolEmpty) => {}
                Err(error) => panic!(
                    "selected-sink playback failed after reconnect: {error}; metrics={before_submit:?}"
                ),
            }
            if let Some(block) = monitor
                .next_block(Duration::from_millis(20))
                .expect("selected sink monitor should remain active after reconnect")
            {
                let after_submit = playback.metrics();
                if submitted_after_reconnect > 0 && after_submit.frames_played > baseline {
                    selected_sink_peak_after_reconnect =
                        sample_peak(block.samples(), selected_sink_peak_after_reconnect);
                }
            }
            let after_submit = playback.metrics();
            if after_submit.recovery_successes == 1
                && submitted_after_reconnect > 0
                && after_submit.frames_played > baseline
                && selected_sink_peak_after_reconnect > 0.01
            {
                break;
            }
        } else if let Some(block) = monitor
            .next_block(Duration::from_millis(20))
            .expect("selected sink monitor should stay alive during reconnect backoff")
        {
            let _ = sample_peak(block.samples(), 0.0);
        }
    }

    let recovered = playback.metrics();
    assert_eq!(recovered.recovery_attempts, 1, "{recovered:?}");
    assert_eq!(recovered.recovery_successes, 1, "{recovered:?}");
    assert_ne!(recovered.stream_node_id, 0, "{recovered:?}");
    assert_eq!(recovered.sample_rate_hz, format.sample_rate_hz());
    assert_eq!(recovered.channels, format.channels());
    assert!(submitted_after_reconnect > 0, "{recovered:?}");
    assert!(
        selected_sink_peak_after_reconnect > 0.01,
        "the same explicit sink monitor should receive tone after reconnect: {recovered:?}; peak={selected_sink_peak_after_reconnect}"
    );

    playback.finish_input();
    playback
        .stop()
        .expect("fault-recovered selected-sink playback should stop cleanly");
    let stopped = playback.metrics();
    assert_eq!(
        stopped.frames_submitted,
        stopped.frames_played + stopped.discarded_frames,
        "accepted audio should be played or accounted as discarded: {stopped:?}"
    );
    assert_eq!(
        stopped.native_buffer_slots_created, stopped.native_buffer_slots_released,
        "recovery should release native slots from the old and new streams: {stopped:?}"
    );
    monitor
        .stop()
        .expect("selected sink monitor should stop cleanly");
    let monitor_metrics = monitor.metrics();
    assert!(monitor_metrics.blocks_received > 0, "{monitor_metrics:?}");
    assert_eq!(
        monitor_metrics.native_buffers_held, monitor_metrics.native_buffers_released,
        "selected sink monitor should release all buffers: {monitor_metrics:?}"
    );
}

fn submit_tone_block(
    playback: &LinuxPipeWireAudioPlayback,
    format: AudioFormat,
    phase: &mut f32,
) -> Result<usize, PipeWireAudioPlaybackSubmitError> {
    let mut buffer = playback.try_acquire_buffer()?;
    let frames = buffer.maximum_frames_per_channel().min(480);
    if frames == 0 {
        return Err(PipeWireAudioPlaybackSubmitError::BufferPoolEmpty);
    }
    let samples = buffer.samples_mut();
    let channels = usize::from(format.channels());
    let expected_samples = frames * channels;
    if samples.len() < expected_samples {
        return Err(PipeWireAudioPlaybackSubmitError::BlockTooLarge);
    }
    let step = std::f32::consts::TAU * 440.0 / format.sample_rate_hz() as f32;
    for frame in 0..frames {
        let sample = phase.sin() * 0.12;
        for channel in 0..channels {
            samples[frame * channels + channel] = sample;
        }
        *phase = (*phase + step).rem_euclid(std::f32::consts::TAU);
    }
    buffer.submit(frames)?;
    Ok(frames)
}

fn sample_peak(samples: &[f32], current_peak: f32) -> f32 {
    samples
        .iter()
        .copied()
        .filter(|sample| sample.is_finite())
        .fold(current_peak, |peak, sample| peak.max(sample.abs()))
}
