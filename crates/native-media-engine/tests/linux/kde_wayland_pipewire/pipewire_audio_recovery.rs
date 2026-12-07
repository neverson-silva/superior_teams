#![cfg(target_os = "linux")]

use std::time::{Duration, Instant};
use superiorteams_media_platform::LinuxPipeWireAudioCapture;
use superiorteams_media_platform::linux_model::{
    MAX_PIPEWIRE_AUDIO_RECOVERIES, PipeWireAudioRecoveryAction, choose_pipewire_audio_recovery,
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
