#![cfg(target_os = "linux")]

use std::time::Duration;

use superiorteams_media_platform::{
    LinuxPipeWireAudioCapture, capture_pipewire_audio, capture_pipewire_system_audio,
    resolve_pipewire_audio_timestamp,
};

#[test]
fn uses_pipewire_pts_and_falls_back_for_missing_or_negative_timestamps() {
    assert_eq!(
        resolve_pipewire_audio_timestamp(Some(42_000), 99),
        (42_000, false)
    );
    assert_eq!(resolve_pipewire_audio_timestamp(None, 99), (99, true));
    assert_eq!(resolve_pipewire_audio_timestamp(Some(-1), 99), (99, true));
}

#[test]
fn rejects_zero_duration_before_connecting_to_pipewire() {
    assert_eq!(
        capture_pipewire_audio(Duration::ZERO, "61").unwrap_err(),
        "audio capture duration must be greater than zero"
    );
}

#[test]
fn rejects_an_empty_target_before_connecting_to_pipewire() {
    assert_eq!(
        capture_pipewire_audio(Duration::from_secs(1), " \t").unwrap_err(),
        "PipeWire audio target must be a node id or node name"
    );
}

#[test]
fn rejects_invalid_system_audio_requests_before_connecting_to_pipewire() {
    assert_eq!(
        capture_pipewire_system_audio(Duration::ZERO, "62").unwrap_err(),
        "audio capture duration must be greater than zero"
    );
    assert_eq!(
        capture_pipewire_system_audio(Duration::from_secs(1), "  ").unwrap_err(),
        "PipeWire audio target must be a node id or node name"
    );
}

#[test]
#[ignore = "captures microphone data through PipeWire; set SUPERIORTEAMS_PIPEWIRE_AUDIO_TARGET to an Audio/Source id or name"]
fn selected_pipewire_microphone_stream_delivers_real_audio_blocks() {
    let target = std::env::var("SUPERIORTEAMS_PIPEWIRE_AUDIO_TARGET")
        .expect("set SUPERIORTEAMS_PIPEWIRE_AUDIO_TARGET to an Audio/Source id or name");
    let metrics = capture_pipewire_audio(Duration::from_secs(2), &target)
        .expect("PipeWire should deliver microphone blocks");

    assert_ne!(metrics.stream_node_id, u32::MAX);
    assert!(metrics.sample_rate_hz > 0);
    assert!(metrics.channels > 0);
    assert!(metrics.blocks_received > 0);
    assert!(metrics.frames_per_channel > 0);
    assert_eq!(metrics.queue_overflows, 0);
    assert_eq!(metrics.buffer_pool_starvations, 0);
    assert!(metrics.native_buffers_held > 0);
    assert_eq!(metrics.native_buffers_held, metrics.native_buffers_released);
    assert_eq!(metrics.release_queue_overflows, 0);
}

#[test]
#[ignore = "opens a persistent microphone stream through PipeWire; set SUPERIORTEAMS_PIPEWIRE_AUDIO_TARGET to an Audio/Source id or name"]
fn persistent_pipewire_session_delivers_and_recycles_audio_blocks() {
    let target = std::env::var("SUPERIORTEAMS_PIPEWIRE_AUDIO_TARGET")
        .expect("set SUPERIORTEAMS_PIPEWIRE_AUDIO_TARGET to an Audio/Source id or name");
    let mut capture = LinuxPipeWireAudioCapture::start(&target)
        .expect("PipeWire should start a microphone capture session");
    assert_ne!(capture.metrics().stream_node_id, u32::MAX);
    let mut blocks_received = 0;
    while blocks_received < 32 {
        let block = capture
            .next_block(Duration::from_secs(2))
            .expect("PipeWire session should remain active")
            .expect("PipeWire session should deliver audio blocks");
        assert!(!block.samples().is_empty());
        assert!(block.metadata().frames_per_channel > 0);
        blocks_received += 1;
        drop(block);
    }
    let retained_block = capture
        .next_block(Duration::from_secs(2))
        .expect("PipeWire session should remain active")
        .expect("PipeWire session should deliver a block to retain across stop");
    let pending_stop = capture
        .stop()
        .expect_err("stop must wait instead of invalidating an externally retained buffer");
    assert!(pending_stop.contains("retained native buffer"));
    assert!(!retained_block.samples().is_empty());
    drop(retained_block);
    capture
        .stop()
        .expect("PipeWire should stop after the retained block is released");
    capture
        .stop()
        .expect("stopping PipeWire twice should be safe");
    while let Some(block) = capture.try_next_block() {
        drop(block);
    }
    assert!(
        capture
            .next_block(Duration::from_secs(1))
            .expect("stopped PipeWire sessions should stay closed")
            .is_none()
    );
    let metrics = capture.metrics();
    assert!(metrics.blocks_received >= 32);
    assert_eq!(metrics.queue_overflows, 0);
    assert_eq!(metrics.buffer_pool_starvations, 0);
    assert!(metrics.native_buffers_held >= 32);
    assert_eq!(metrics.native_buffers_held, metrics.native_buffers_released);
    assert_eq!(metrics.release_queue_overflows, 0);
}

#[test]
#[ignore = "captures PipeWire sink monitor audio; set SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK to an Audio/Sink id or name and play audio during capture"]
fn selected_pipewire_sink_monitor_delivers_system_audio_blocks() {
    let target = std::env::var("SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK")
        .expect("set SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK to an Audio/Sink id or name");
    let metrics = capture_pipewire_system_audio(Duration::from_secs(4), &target)
        .expect("PipeWire should deliver sink monitor blocks");

    assert!(metrics.captures_sink_monitor);
    assert_ne!(metrics.stream_node_id, u32::MAX);
    assert!(metrics.sample_rate_hz > 0);
    assert!(metrics.channels > 0);
    assert!(metrics.blocks_received > 0);
    assert!(metrics.frames_per_channel > 0);
    assert!(metrics.peak() > 0.0, "monitor received only silent samples");
    assert_eq!(metrics.queue_overflows, 0);
    assert_eq!(metrics.buffer_pool_starvations, 0);
    assert!(metrics.native_buffers_held > 0);
    assert_eq!(metrics.native_buffers_held, metrics.native_buffers_released);
    assert_eq!(metrics.release_queue_overflows, 0);
}
