use std::sync::Arc;

use superiorteams_media_engine::core::codec::{
    HardwareAccelerationPolicy, VideoCodec, VideoCodecProfile, VideoEncoderConfig,
};
use superiorteams_media_engine::core::frame::{
    Colorimetry, PixelFormat, VideoFormat, VideoFrame, VideoFrameMetadata, VideoPlaneLayout,
};
use superiorteams_media_engine::{
    LinuxVideoCodecBackend, LinuxVideoDecoderRequest, LinuxVideoEncoderRequest,
    LinuxVulkanVideoProcessRequest, MediaEngine,
};

#[test]
#[ignore = "requires an interactive Linux host with a hardware Vulkan adapter"]
fn vulkan_compute_converts_yuyv_to_nv12_and_counts_transfer_bytes() {
    let engine = MediaEngine::for_host();
    let processor = engine
        .video()
        .open_processor()
        .expect("hardware Vulkan video processor should initialize");
    let source = VideoFrame::from_cpu(
        VideoFrameMetadata {
            sequence: 7,
            timestamp_ns: 123_456,
            clock_domain: superiorteams_media_core::clock::TimestampClockDomain::Unknown,
            format: VideoFormat {
                pixel_format: PixelFormat::Yuyv,
                width: 4,
                height: 2,
                planes: vec![VideoPlaneLayout {
                    offset: Some(0),
                    row_stride: 8,
                    rows: 2,
                }],
                colorimetry: Colorimetry::default(),
                bit_depth: 8,
            },
        },
        vec![
            16_u8, 100, 32, 150, 48, 110, 64, 140, 80, 120, 96, 130, 112, 140, 128, 150,
        ]
        .into(),
    )
    .expect("synthetic YUYV source frame should be valid");

    let submission = engine
        .video()
        .submit_processing(&processor, LinuxVulkanVideoProcessRequest { frame: source })
        .expect("Vulkan compute should produce NV12");
    let output = submission.frame;
    assert_eq!(output.metadata().sequence, 7);
    assert_eq!(output.metadata().timestamp_ns, 123_456);
    assert_eq!(output.metadata().format.pixel_format, PixelFormat::Nv12);
    assert_eq!(
        (
            output.metadata().format.width,
            output.metadata().format.height
        ),
        (4, 2)
    );
    assert_eq!(
        output.cpu_bytes(),
        Some(&[16, 32, 48, 64, 80, 96, 112, 128, 110, 140, 125, 145][..])
    );
    assert_eq!(submission.metrics.frames_processed, 1);
    assert_eq!(submission.metrics.source_bytes_read, 16);
    assert_eq!(submission.metrics.row_pack_bytes_copied, 16);
    assert_eq!(submission.metrics.upload_bytes, 16);
    assert_eq!(submission.metrics.readback_bytes, 12);
    assert_eq!(submission.metrics.compute_dispatches, 1);
    assert_eq!(submission.metrics.adapter_backend, "Vulkan");
    assert!(!submission.metrics.adapter_name.is_empty());
}

#[test]
#[ignore = "requires a live Vulkan adapter; uses synthetic frames and no camera permission"]
fn vulkan_processed_frames_complete_h264_encode_decode_with_explicit_fallback() {
    let engine = MediaEngine::for_host();
    let processor = engine
        .video()
        .open_processor()
        .expect("Vulkan video processor should initialize");
    let config = VideoEncoderConfig::new(
        VideoCodec::H264,
        VideoCodecProfile::H264Baseline,
        64,
        48,
        30,
        1,
        250_000,
        10,
        HardwareAccelerationPolicy::PreferHardware,
    )
    .unwrap();
    let mut encoder = engine
        .video()
        .open_encoder(LinuxVideoEncoderRequest {
            config,
            packet_queue_capacity: 8,
            max_packet_bytes: 1024 * 1024,
        })
        .expect("hardware H.264 or its explicit software fallback should open");

    let mut vulkan_adapter_name = None;
    let mut vulkan_frames_processed = 0_u64;
    let mut vulkan_upload_bytes = 0_u64;
    let mut vulkan_readback_bytes = 0_u64;
    for sequence in 0..3_u64 {
        let source = synthetic_yuyv_frame(sequence, 64, 48);
        let processed = engine
            .video()
            .submit_processing(&processor, LinuxVulkanVideoProcessRequest { frame: source })
            .expect("Vulkan should convert the synthetic YUYV frame to NV12");
        assert_eq!(
            processed.frame.metadata().format.pixel_format,
            PixelFormat::Nv12
        );
        assert_eq!(processed.metrics.adapter_backend, "Vulkan");
        if vulkan_adapter_name.is_none() {
            vulkan_adapter_name = Some(processed.metrics.adapter_name.clone());
        }
        vulkan_frames_processed += processed.metrics.frames_processed;
        vulkan_upload_bytes += processed.metrics.upload_bytes;
        vulkan_readback_bytes += processed.metrics.readback_bytes;
        engine
            .video()
            .submit_encoder_frame(&mut encoder, &processed.frame)
            .expect("the processed NV12 frame should be accepted by the H.264 encoder");
    }

    engine.video().finish_encoder(&mut encoder).unwrap();
    let packets: Vec<_> =
        std::iter::from_fn(|| engine.video().try_next_encoded_packet(&encoder)).collect();
    assert_eq!(packets.len(), 3);
    let stream_config = encoder
        .stream_config()
        .expect("encoder should publish H.264 parameter sets");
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
        .expect("hardware H.264 or its explicit software fallback should open");
    for packet in &packets {
        engine
            .video()
            .submit_decoder_packet(&mut decoder, packet)
            .unwrap();
    }
    engine.video().finish_decoder(&mut decoder).unwrap();
    let decoded: Vec<_> =
        std::iter::from_fn(|| engine.video().try_next_decoded_frame(&decoder)).collect();
    assert_eq!(decoded.len(), 3);
    assert!(decoded.iter().all(|frame| {
        frame.metadata().format.pixel_format == PixelFormat::Nv12
            && frame.metadata().format.width == 64
            && frame.metadata().format.height == 48
    }));

    eprintln!(
        "Vulkan adapter={} processed={} upload_bytes={} readback_bytes={} encoder={encoder_backend:?} decoder={:?}",
        vulkan_adapter_name.expect("Vulkan should report the active adapter"),
        vulkan_frames_processed,
        vulkan_upload_bytes,
        vulkan_readback_bytes,
        decoder.backend()
    );
    assert_eq!(vulkan_frames_processed, 3);
    assert!(vulkan_upload_bytes > 0);
    assert!(vulkan_readback_bytes > 0);
    assert_eq!(encoder.metrics().frames_output, 3);
    assert_eq!(decoder.metrics().frames_output, 3);
}

fn synthetic_yuyv_frame(sequence: u64, width: u32, height: u32) -> VideoFrame {
    let mut bytes = vec![0_u8; width as usize * height as usize * 2];
    for row in 0..height as usize {
        for pair in 0..width as usize / 2 {
            let offset = row * width as usize * 2 + pair * 4;
            bytes[offset] = ((row * 3 + pair * 4 + sequence as usize * 9) % 220 + 16) as u8;
            bytes[offset + 1] = 96 + (pair % 64) as u8;
            bytes[offset + 2] = ((row * 5 + pair * 2 + sequence as usize * 11) % 220 + 16) as u8;
            bytes[offset + 3] = 160 - (pair % 64) as u8;
        }
    }
    VideoFrame::from_cpu(
        VideoFrameMetadata {
            sequence,
            timestamp_ns: sequence * 33_333_333,
            clock_domain: superiorteams_media_core::clock::TimestampClockDomain::SystemMonotonic,
            format: VideoFormat {
                pixel_format: PixelFormat::Yuyv,
                width,
                height,
                planes: vec![VideoPlaneLayout {
                    offset: Some(0),
                    row_stride: width as usize * 2,
                    rows: height as usize,
                }],
                colorimetry: Colorimetry::default(),
                bit_depth: 8,
            },
        },
        Arc::<[u8]>::from(bytes),
    )
    .expect("synthetic YUYV frame should be valid")
}
