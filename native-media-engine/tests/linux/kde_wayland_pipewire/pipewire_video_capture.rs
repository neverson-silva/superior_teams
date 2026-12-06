#![cfg(target_os = "linux")]

use std::time::Duration;

use superiorteams_media_platform::{
    LinuxPipeWireNativeVideoFrame, MAX_PIPEWIRE_VIDEO_RECOVERIES, PipeWireGraphTime,
    PipeWireTimestampSource, capture_pipewire_video, resolve_pipewire_capture_timestamp,
    resolve_pipewire_timestamp, resolve_pipewire_timestamp_with_clock,
};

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
fn video_and_audio_can_share_pipewire_graph_clock_when_buffer_pts_is_absent() {
    assert_eq!(
        resolve_pipewire_timestamp_with_clock(Some(1_234), Some(9_999), 88),
        (1_234, PipeWireTimestampSource::BufferMetadata)
    );
    assert_eq!(
        resolve_pipewire_timestamp_with_clock(None, Some(9_999), 88),
        (9_999, PipeWireTimestampSource::GraphClock)
    );
    assert_eq!(
        resolve_pipewire_timestamp_with_clock(None, None, 88),
        (88, PipeWireTimestampSource::LocalFallback)
    );
    assert_eq!(
        resolve_pipewire_timestamp_with_clock(Some(-1), Some(-1), 88),
        (88, PipeWireTimestampSource::LocalFallback)
    );
}

#[test]
fn capture_timestamps_are_normalized_from_stream_delay_into_the_graph_clock() {
    let graph_time = PipeWireGraphTime {
        graph_now_ns: 2_000_000_000,
        host_now_ns: Some(2_000_000_010),
        delay_ticks: 48_000,
        rate_num: 1,
        rate_denom: 48_000,
    };
    assert_eq!(
        resolve_pipewire_capture_timestamp(Some(1234), Some(graph_time), 88),
        (1_000_000_000, PipeWireTimestampSource::GraphClock)
    );
}

#[test]
fn capture_timestamp_falls_back_to_stream_pts_only_if_graph_time_is_invalid() {
    let invalid_graph_time = PipeWireGraphTime {
        graph_now_ns: 2_000_000_000,
        host_now_ns: None,
        delay_ticks: 48_000,
        rate_num: 1,
        rate_denom: 0,
    };
    assert_eq!(
        resolve_pipewire_capture_timestamp(Some(1234), Some(invalid_graph_time), 88),
        (1234, PipeWireTimestampSource::BufferMetadata)
    );
    assert_eq!(
        resolve_pipewire_capture_timestamp(None, None, 88),
        (88, PipeWireTimestampSource::LocalFallback)
    );
}

#[test]
fn stale_pipewire_video_clock_falls_back_to_host_monotonic_and_keeps_capture_delay() {
    let stale_graph_time = PipeWireGraphTime {
        graph_now_ns: 2_000_000_000,
        host_now_ns: Some(32_000_000_000),
        delay_ticks: 48_000,
        rate_num: 1,
        rate_denom: 48_000,
    };
    assert_eq!(
        resolve_pipewire_capture_timestamp(Some(1234), Some(stale_graph_time), 88),
        (
            31_000_000_000,
            PipeWireTimestampSource::HostMonotonicFallback
        )
    );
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
    println!("PipeWire video capture metrics: {:?}", result.metrics);

    assert_ne!(result.metrics.stream_node_id, u32::MAX);
    assert!(
        result.metrics.recovery_attempts <= u64::from(MAX_PIPEWIRE_VIDEO_RECOVERIES),
        "recovery attempts must remain bounded: {:?}",
        result.metrics
    );
    assert!(result.metrics.frames_received > 0);
    assert_eq!(result.metrics.cpu_frames_copied, 0);
    assert!(result.metrics.payload_bytes_received > 0);
    assert_eq!(result.metrics.cpu_copy_bytes, 0);
    assert!(result.metrics.cpu_mapped_frames > 0 || result.metrics.buffer_data.dma_buf > 0);
    assert!(result.metrics.cpu_mapped_bytes > 0 || result.metrics.buffer_data.dma_buf > 0);
    assert!(result.metrics.native_buffers_held > 0);
    assert_eq!(result.metrics.frame_copy_failures, 0);
    assert_eq!(result.metrics.malformed_buffers, 0);
    assert!(result.metrics.timestamp_metadata_buffers <= result.metrics.frames_received);
    assert!(result.metrics.timestamp_fallbacks <= result.metrics.frames_received);
    assert!(result.frames.len() <= 4);
    assert!(!result.frames.is_empty());
    for frame in &result.frames {
        assert_eq!(
            frame.native_resource_kind(),
            Some(superiorteams_media_core::frame::NativeResourceKind::Opaque)
        );
        let resource = frame
            .native_resource()
            .and_then(|resource| {
                resource
                    .as_any()
                    .downcast_ref::<LinuxPipeWireNativeVideoFrame>()
            })
            .expect("captured frame should retain its PipeWire buffer resource");
        assert!(resource.plane_count() > 0);
        if let Some(plane) = resource.plane_bytes(0) {
            assert!(!plane.is_empty());
        } else {
            assert!(
                resource.dma_buf_plane(0).is_some(),
                "an unmapped plane must expose a retained DMA-BUF descriptor"
            );
        }
    }
}
