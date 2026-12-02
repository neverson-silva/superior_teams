#![cfg(target_os = "linux")]

use std::time::Duration;

use superiorteams_media_platform::{capture_pipewire_video, resolve_pipewire_timestamp};

#[test]
fn video_frames_use_pipewire_pts_or_monotonic_fallback() {
    assert_eq!(
        resolve_pipewire_timestamp(Some(42_000), 99),
        (42_000, false)
    );
    assert_eq!(resolve_pipewire_timestamp(None, 99), (99, true));
    assert_eq!(resolve_pipewire_timestamp(Some(-1), 99), (99, true));
}

#[test]
fn rejects_zero_duration_before_connecting_to_pipewire() {
    assert_eq!(
        capture_pipewire_video(Duration::ZERO, "video-source")
            .err()
            .unwrap(),
        "PipeWire video capture duration must be greater than zero"
    );
}

#[test]
fn rejects_an_empty_target_before_connecting_to_pipewire() {
    assert_eq!(
        capture_pipewire_video(Duration::from_secs(1), " \t")
            .err()
            .unwrap(),
        "PipeWire video target must be a node id, object serial, or node name"
    );
}

#[test]
#[ignore = "requires an active PipeWire Video/Source node; set SUPERIORTEAMS_PIPEWIRE_VIDEO_TARGET to its node name, serial, or id"]
fn captures_bounded_frames_from_the_selected_pipewire_source() {
    let target = std::env::var("SUPERIORTEAMS_PIPEWIRE_VIDEO_TARGET")
        .expect("set SUPERIORTEAMS_PIPEWIRE_VIDEO_TARGET to a Video/Source target");
    let result = capture_pipewire_video(Duration::from_secs(2), &target)
        .expect("PipeWire should deliver mapped video frames");

    assert_ne!(result.metrics.stream_node_id, u32::MAX);
    assert!(result.metrics.frames_received > 0);
    assert!(result.metrics.cpu_frames_copied > 0);
    assert!(result.metrics.payload_bytes_received > 0);
    assert!(result.metrics.cpu_copy_bytes > 0);
    assert_eq!(result.metrics.frame_copy_failures, 0);
    assert_eq!(result.metrics.malformed_buffers, 0);
    assert!(result.metrics.timestamp_metadata_buffers <= result.metrics.frames_received);
    assert!(result.metrics.timestamp_fallbacks <= result.metrics.frames_received);
    assert!(result.frames.len() <= 4);
    assert!(!result.frames.is_empty());
    assert!(
        result
            .frames
            .iter()
            .all(|frame| frame.cpu_bytes().is_some())
    );
}
