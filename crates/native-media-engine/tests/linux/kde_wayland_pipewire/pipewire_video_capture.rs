#![cfg(target_os = "linux")]

use std::{sync::Arc, time::Duration};

use superiorteams_media_core::frame::PixelFormat;
use superiorteams_media_engine::{
    LinuxVideoCodecBackend, LinuxVideoDecoderRequest, LinuxVideoEncoderRequest,
    LinuxVulkanDmaBufImporter, LinuxVulkanVideoProcessRequest, MediaEngine,
    core::codec::{HardwareAccelerationPolicy, VideoCodec, VideoCodecProfile, VideoEncoderConfig},
};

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

#[test]
#[ignore = "requires a PipeWire Video/Source that negotiates DMA-BUF plus a compatible Vulkan adapter; set SUPERIORTEAMS_PIPEWIRE_VIDEO_TARGET"]
fn pipewire_dma_buf_camera_frames_round_trip_through_vulkan_and_h264() {
    let target = std::env::var("SUPERIORTEAMS_PIPEWIRE_VIDEO_TARGET")
        .expect("set SUPERIORTEAMS_PIPEWIRE_VIDEO_TARGET to a Video/Source target");
    let capture = capture_pipewire_video(Duration::from_secs(2), &target)
        .expect("PipeWire camera should deliver retained native DMA-BUF frames");
    assert!(capture.metrics.frames_received > 0);
    assert!(capture.metrics.buffer_data.dma_buf > 0);
    assert_eq!(capture.metrics.cpu_copy_bytes, 0);

    let frames: Vec<_> = capture
        .frames
        .iter()
        .filter(|frame| frame.metadata().format.pixel_format == PixelFormat::Yuyv)
        .take(3)
        .collect();
    assert!(!frames.is_empty(), "PipeWire source did not negotiate YUYV");
    for frame in &frames {
        let resource = frame
            .native_resource()
            .and_then(|resource| {
                resource
                    .as_any()
                    .downcast_ref::<LinuxPipeWireNativeVideoFrame>()
            })
            .expect("PipeWire frame must retain its source buffer");
        assert!(resource.dma_buf_plane(0).is_some());
    }

    let engine = MediaEngine::for_host();
    let importer = LinuxVulkanDmaBufImporter::default();
    let upload_processor = engine
        .video()
        .open_processor()
        .expect("explicit upload Vulkan processor should initialize for parity");
    let first_format = &frames[0].metadata().format;
    let config = VideoEncoderConfig::new(
        VideoCodec::H264,
        VideoCodecProfile::H264Baseline,
        first_format.width,
        first_format.height,
        10,
        1,
        2_000_000,
        10,
        HardwareAccelerationPolicy::PreferHardware,
    )
    .expect("PipeWire camera mode should form a valid H.264 configuration");
    let mut encoder = engine
        .video()
        .open_encoder(LinuxVideoEncoderRequest {
            config,
            packet_queue_capacity: 8,
            max_packet_bytes: 4 * 1024 * 1024,
        })
        .expect("hardware H.264 or its explicit software fallback should open");

    let mut direct_input_bytes = 0_u64;
    let mut output_readback_bytes = 0_u64;
    let mut direct_adapter = None;
    for (index, frame) in frames.iter().enumerate() {
        let direct = engine
            .video()
            .submit_native_processing(&importer, frame)
            .expect("PipeWire DMA-BUF frame should process directly through Vulkan");
        assert_eq!(
            direct.frame.metadata().format.pixel_format,
            PixelFormat::Nv12
        );
        assert_eq!(direct.metrics.source_bytes_read, 0);
        assert!(direct.metrics.dma_buf_source_bytes_read > 0);
        assert_eq!(direct.metrics.row_pack_bytes_copied, 0);
        assert_eq!(direct.metrics.upload_bytes, 0);
        assert!(
            direct.metrics.native_output,
            "Vulkan output should remain a DMA-BUF surface: {:?}",
            direct.metrics.output_export_fallback_reason
        );
        assert_eq!(direct.metrics.readback_bytes, 0);
        direct_input_bytes =
            direct_input_bytes.saturating_add(direct.metrics.dma_buf_source_bytes_read);
        output_readback_bytes = output_readback_bytes.saturating_add(direct.metrics.readback_bytes);
        direct_adapter.get_or_insert_with(|| direct.metrics.adapter_name.clone());

        if index == 0 {
            let uploaded = engine
                .video()
                .submit_processing(
                    &upload_processor,
                    LinuxVulkanVideoProcessRequest {
                        frame: (**frame).clone(),
                    },
                )
                .expect("upload fallback should process the same PipeWire source frame");
            let direct_readback = importer
                .readback_nv12_frame(&direct.frame)
                .expect("explicit parity check should read back the native NV12 surface");
            assert_eq!(
                direct_readback.cpu_bytes(),
                uploaded.frame.cpu_bytes(),
                "PipeWire DMA-BUF Vulkan output must match the explicit upload path"
            );
        }
        engine
            .video()
            .submit_encoder_frame(&mut encoder, &direct.frame)
            .expect("Vulkan output should be accepted by H.264 encoder");
    }
    engine.video().finish_encoder(&mut encoder).unwrap();
    let packets: Vec<_> =
        std::iter::from_fn(|| engine.video().try_next_encoded_packet(&encoder)).collect();
    assert_eq!(packets.len(), frames.len());
    let stream_config = encoder
        .stream_config()
        .expect("H.264 encoder should publish stream parameters");
    let encoder_backend = encoder.backend();
    assert!(matches!(
        encoder_backend,
        LinuxVideoCodecBackend::OpenH264Software
            | LinuxVideoCodecBackend::FfmpegNvenc
            | LinuxVideoCodecBackend::FfmpegVulkanVideo
            | LinuxVideoCodecBackend::FfmpegVaapi
    ));

    let mut decoder = engine
        .video()
        .open_decoder(LinuxVideoDecoderRequest {
            stream_config: Arc::clone(&stream_config),
            acceleration: HardwareAccelerationPolicy::PreferHardware,
            frame_queue_capacity: 8,
        })
        .expect("hardware H.264 or its explicit software fallback should decode");
    for packet in &packets {
        engine
            .video()
            .submit_decoder_packet(&mut decoder, packet)
            .unwrap();
    }
    engine.video().finish_decoder(&mut decoder).unwrap();
    let decoded: Vec<_> =
        std::iter::from_fn(|| engine.video().try_next_decoded_frame(&decoder)).collect();
    assert_eq!(decoded.len(), frames.len());
    assert!(decoded.iter().all(|frame| {
        frame.metadata().format.pixel_format == PixelFormat::Nv12
            && frame.metadata().format.width == first_format.width
            && frame.metadata().format.height == first_format.height
    }));
    println!(
        "PipeWire DMA-BUF→Vulkan→H.264 roundtrip: source={} frames={} adapter={} shader_input_bytes={} cpu_source_read=0 row_pack=0 upload=0 processing_readback_bytes={} encoder_readback_bytes={} parity_checked_frames=1 encoder={encoder_backend:?} decoder={:?}",
        capture.metrics.stream_node_id,
        decoded.len(),
        direct_adapter.expect("at least one direct Vulkan frame should be processed"),
        direct_input_bytes,
        output_readback_bytes,
        encoder.metrics().gpu_readback_bytes,
        decoder.backend(),
    );
}
