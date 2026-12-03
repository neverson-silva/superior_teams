#![cfg(target_os = "linux")]

use std::{
    thread,
    time::{Duration, Instant},
};

use superiorteams_media_engine::{LinuxPipeWireAudioCaptureRequest, MediaEngine};
use superiorteams_media_platform::PipeWireAudioPlaybackSubmitError;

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
    assert!(captured_blocks > 0);
    assert!(peak > 0.01, "sink monitor received only silent samples");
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
