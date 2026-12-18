use std::sync::Arc;

use superiorteams_media_engine::core::codec::{
    HardwareAccelerationPolicy, VideoCodec, VideoCodecProfile, VideoEncoderConfig,
};
use superiorteams_media_engine::core::frame::{
    ColorRange, Colorimetry, MatrixCoefficients, PixelFormat, TransferFunction, VideoFormat,
    VideoFrame, VideoFrameMetadata, VideoPlaneLayout,
};
use superiorteams_media_engine::{
    LinuxVideoCodecBackend, LinuxVideoDecoderRequest, LinuxVideoEncoderRequest,
    LinuxVulkanVideoProcessRequest, MediaEngine,
};
use superiorteams_media_platform::{LinuxVulkanDmaBufImporter, screencast_test_support};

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
    let expected_output = [16, 32, 48, 64, 80, 96, 112, 128, 110, 140, 125, 145];
    let output_frame = if submission.metrics.native_output {
        LinuxVulkanDmaBufImporter::default()
            .readback_nv12_frame(&submission.frame)
            .expect("the test should explicitly read back Vulkan output for pixel checks")
    } else {
        submission.frame.clone()
    };
    let output = output_frame;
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
    assert_eq!(output.cpu_bytes(), Some(&expected_output[..]));
    assert_eq!(submission.metrics.frames_processed, 1);
    assert_eq!(submission.metrics.source_bytes_read, 16);
    assert_eq!(submission.metrics.row_pack_bytes_copied, 16);
    assert_eq!(submission.metrics.upload_bytes, 16);
    if submission.metrics.native_output {
        assert_eq!(submission.metrics.readback_bytes, 0);
        assert_eq!(submission.metrics.output_export_fallback_reason, None);
    } else {
        assert_eq!(submission.metrics.readback_bytes, 12);
        assert!(submission.metrics.output_export_fallback_reason.is_some());
    }
    assert_eq!(submission.metrics.input_processing_fallback_reason, None);
    assert_eq!(submission.metrics.compute_dispatches, 1);
    assert!(
        submission
            .metrics
            .adapter_backend
            .starts_with("Vulkan host upload")
    );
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
    let mut native_frames = 0_u64;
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
        assert!(
            processed
                .metrics
                .adapter_backend
                .starts_with("Vulkan host upload")
        );
        assert_eq!(processed.metrics.input_processing_fallback_reason, None);
        if vulkan_adapter_name.is_none() {
            vulkan_adapter_name = Some(processed.metrics.adapter_name.clone());
        }
        vulkan_frames_processed += processed.metrics.frames_processed;
        vulkan_upload_bytes += processed.metrics.upload_bytes;
        vulkan_readback_bytes += processed.metrics.readback_bytes;
        native_frames += u64::from(processed.metrics.native_output);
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
    assert_eq!(vulkan_readback_bytes, 0);
    assert_eq!(native_frames, 3);
    assert_eq!(encoder.metrics().gpu_readback_bytes, 3 * 64 * 48 * 3 / 2);
    assert_eq!(encoder.metrics().frames_output, 3);
    assert_eq!(decoder.metrics().frames_output, 3);
}

#[test]
#[ignore = "requires an interactive Linux host with a hardware Vulkan adapter; uses synthetic BGRA frames"]
fn vulkan_bgra_screen_frames_convert_to_nv12_and_complete_h264_roundtrip() {
    let engine = MediaEngine::for_host();
    let processor = engine
        .video()
        .open_processor()
        .expect("hardware Vulkan video processor should initialize");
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

    let mut total_upload_bytes = 0_u64;
    let mut total_readback_bytes = 0_u64;
    let mut native_frames = 0_u64;
    for sequence in 0..3_u64 {
        let source = synthetic_bgra_screen_frame(sequence, 64, 48);
        let processed = engine
            .video()
            .submit_processing(&processor, LinuxVulkanVideoProcessRequest { frame: source })
            .expect("Vulkan should convert BGRA screen pixels to NV12");
        assert_eq!(
            processed.frame.metadata().format.pixel_format,
            PixelFormat::Nv12
        );
        assert_eq!(
            processed.frame.metadata().format.colorimetry,
            superiorteams_media_engine::core::frame::Colorimetry {
                primaries: superiorteams_media_engine::core::frame::ColorPrimaries::Bt709,
                transfer: TransferFunction::Srgb,
                matrix: MatrixCoefficients::Bt709,
                range: ColorRange::Limited,
            }
        );
        if sequence == 0 {
            let output_frame = if processed.metrics.native_output {
                LinuxVulkanDmaBufImporter::default()
                    .readback_nv12_frame(&processed.frame)
                    .expect("pixel parity checks should explicitly read back Vulkan output")
            } else {
                processed.frame.clone()
            };
            let output = output_frame.cpu_bytes().unwrap();
            assert_eq!(&output[..8], &[16, 63, 172, 32, 16, 63, 172, 32]);
            assert_eq!(&output[64 * 48..64 * 48 + 4], &[115, 184, 141, 72]);
            assert_eq!(processed.metrics.source_bytes_read, 64 * 48 * 4);
            assert_eq!(processed.metrics.row_pack_bytes_copied, 64 * 48 * 4);
            assert_eq!(processed.metrics.upload_bytes, 64 * 48 * 4);
            assert_eq!(processed.metrics.input_processing_fallback_reason, None);
            assert_eq!(processed.metrics.compute_dispatches, 1);
            assert!(
                processed
                    .metrics
                    .adapter_backend
                    .starts_with("Vulkan host upload")
            );
            if processed.metrics.native_output {
                assert_eq!(processed.metrics.readback_bytes, 0);
            } else {
                assert_eq!(processed.metrics.readback_bytes, 64 * 48 * 3 / 2);
            }
        }
        total_upload_bytes += processed.metrics.upload_bytes;
        total_readback_bytes += processed.metrics.readback_bytes;
        native_frames += u64::from(processed.metrics.native_output);
        engine
            .video()
            .submit_encoder_frame(&mut encoder, &processed.frame)
            .expect("Vulkan-produced NV12 should be accepted by the H.264 encoder");
    }

    engine.video().finish_encoder(&mut encoder).unwrap();
    let packets: Vec<_> =
        std::iter::from_fn(|| engine.video().try_next_encoded_packet(&encoder)).collect();
    assert_eq!(packets.len(), 3);
    let stream_config = encoder
        .stream_config()
        .expect("encoder should publish H.264 parameter sets");
    let mut decoder = engine
        .video()
        .open_decoder(LinuxVideoDecoderRequest {
            stream_config,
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
    assert_eq!(encoder.metrics().frames_output, 3);
    assert_eq!(decoder.metrics().frames_output, 3);
    assert_eq!(total_upload_bytes, 64 * 48 * 4 * 3);
    assert_eq!(total_readback_bytes, 0);
    assert_eq!(native_frames, 3);
    assert_eq!(encoder.metrics().gpu_readback_bytes, 3 * 64 * 48 * 3 / 2);

    eprintln!(
        "BGRA Vulkan adapter={} upload_bytes={} readback_bytes={} encoder={:?} decoder={:?}",
        processor.adapter_name(),
        total_upload_bytes,
        total_readback_bytes,
        encoder.backend(),
        decoder.backend()
    );
}

#[test]
#[ignore = "requires hardware Vulkan; uses a synthetic Portal-native mapped BGRA plane"]
fn vulkan_processes_a_mapped_portal_native_bgra_plane() {
    let engine = MediaEngine::for_host();
    let processor = engine
        .video()
        .open_processor()
        .expect("hardware Vulkan video processor should initialize");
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
    .expect("synthetic Portal H.264 configuration should be valid");
    let mut encoder = engine
        .video()
        .open_encoder(LinuxVideoEncoderRequest {
            config,
            packet_queue_capacity: 8,
            max_packet_bytes: 1024 * 1024,
        })
        .expect("hardware H.264 or its explicit software fallback should open");

    for sequence in 0..3_u64 {
        let cpu_frame = synthetic_bgra_screen_frame(sequence, 64, 48);
        let mapped_portal_frame = screencast_test_support::mapped_bgra_portal_frame(
            cpu_frame.metadata().clone(),
            Arc::from(
                cpu_frame
                    .cpu_bytes()
                    .expect("synthetic frame is CPU-backed"),
            ),
        )
        .expect("synthetic mapped Portal frame should be valid");
        assert!(mapped_portal_frame.cpu_bytes().is_none());
        assert_eq!(
            mapped_portal_frame.native_resource_kind(),
            Some(superiorteams_media_engine::core::frame::NativeResourceKind::Opaque)
        );

        let processed = engine
            .video()
            .submit_processing(
                &processor,
                LinuxVulkanVideoProcessRequest {
                    frame: mapped_portal_frame,
                },
            )
            .expect("Vulkan should process the mapped Portal-native BGRA plane");
        assert_eq!(
            processed.frame.metadata().format.pixel_format,
            PixelFormat::Nv12
        );
        assert_eq!(processed.metrics.frames_processed, 1);
        assert_eq!(processed.metrics.source_bytes_read, 64 * 48 * 4);
        assert_eq!(processed.metrics.row_pack_bytes_copied, 64 * 48 * 4);
        assert_eq!(processed.metrics.upload_bytes, 64 * 48 * 4);
        assert_eq!(processed.metrics.input_processing_fallback_reason, None);
        assert_eq!(processed.metrics.compute_dispatches, 1);
        assert!(
            processed
                .metrics
                .adapter_backend
                .starts_with("Vulkan host upload")
        );
        eprintln!(
            "synthetic Portal-native sequence={sequence} backend={} source_bytes={} upload_bytes={} readback_bytes={} native_output={} fallback={:?}",
            processed.metrics.adapter_backend,
            processed.metrics.source_bytes_read,
            processed.metrics.upload_bytes,
            processed.metrics.readback_bytes,
            processed.metrics.native_output,
            processed.metrics.input_processing_fallback_reason
        );
        if processed.metrics.native_output {
            assert_eq!(processed.metrics.readback_bytes, 0);
        } else {
            assert_eq!(processed.metrics.readback_bytes, 64 * 48 * 3 / 2);
        }

        if sequence == 0 {
            let output_frame = if processed.metrics.native_output {
                LinuxVulkanDmaBufImporter::default()
                    .readback_nv12_frame(&processed.frame)
                    .expect("pixel parity checks should read back Vulkan output")
            } else {
                processed.frame.clone()
            };
            assert_eq!(
                &output_frame.cpu_bytes().unwrap()[..8],
                &[16, 63, 172, 32, 16, 63, 172, 32]
            );
        }
        engine
            .video()
            .submit_encoder_frame(&mut encoder, &processed.frame)
            .expect("Vulkan-produced NV12 should reach the H.264 encoder");
    }

    engine.video().finish_encoder(&mut encoder).unwrap();
    let packets: Vec<_> =
        std::iter::from_fn(|| engine.video().try_next_encoded_packet(&encoder)).collect();
    assert_eq!(packets.len(), 3);
    let stream_config = encoder
        .stream_config()
        .expect("H.264 encoder should publish its stream configuration");
    let mut decoder = engine
        .video()
        .open_decoder(LinuxVideoDecoderRequest {
            stream_config,
            acceleration: HardwareAccelerationPolicy::PreferHardware,
            frame_queue_capacity: 8,
        })
        .expect("H.264 decoder or its explicit software fallback should open");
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
    assert_eq!(encoder.metrics().frames_output, 3);
    assert_eq!(decoder.metrics().frames_output, 3);
    assert_eq!(encoder.metrics().gpu_readback_bytes, 3 * 64 * 48 * 3 / 2);
    eprintln!(
        "synthetic Portal-native roundtrip adapter={} encoder={:?} decoder={:?} packets={} decoded_frames={} encoder_readback_bytes={}",
        processor.adapter_name(),
        encoder.backend(),
        decoder.backend(),
        packets.len(),
        decoded.len(),
        encoder.metrics().gpu_readback_bytes
    );
}

#[test]
#[ignore = "requires a hardware Vulkan adapter; imports page-aligned synthetic Portal memory when supported"]
fn vulkan_imports_a_page_aligned_portal_host_allocation_before_upload() {
    let engine = MediaEngine::for_host();
    let processor = engine
        .video()
        .open_processor()
        .expect("hardware Vulkan video processor should initialize");
    let expected_cpu_frame = synthetic_bgra_screen_frame(41, 64, 48);
    let source_bytes = Arc::<[u8]>::from(
        expected_cpu_frame
            .cpu_bytes()
            .expect("synthetic frame is CPU-backed"),
    );
    let mapped_frame = screencast_test_support::mapped_bgra_portal_frame_page_aligned(
        expected_cpu_frame.metadata().clone(),
        &source_bytes,
    )
    .expect("page-aligned synthetic Portal mapping should be valid");
    let imported = engine
        .video()
        .submit_processing(
            &processor,
            LinuxVulkanVideoProcessRequest {
                frame: mapped_frame.clone(),
            },
        )
        .expect("Ash Vulkan should process the page-aligned Portal source");

    assert_eq!(imported.metrics.frames_processed, 1);
    assert_eq!(imported.metrics.compute_dispatches, 1);
    if imported.metrics.native_output {
        assert_eq!(imported.metrics.readback_bytes, 0);
    } else {
        assert_eq!(imported.metrics.readback_bytes, 64 * 48 * 3 / 2);
    }
    if imported.metrics.host_pointer_source_bytes_read > 0 {
        assert_eq!(imported.metrics.host_pointer_source_bytes_read, 64 * 48 * 4);
        assert_eq!(imported.metrics.source_bytes_read, 0);
        assert_eq!(imported.metrics.upload_bytes, 0);
        assert_eq!(imported.metrics.row_pack_bytes_copied, 0);
        assert_eq!(imported.metrics.host_pointer_import_fallback_reason, None);
        assert!(imported.metrics.adapter_backend.contains("host allocation"));
        assert!(!imported.metrics.host_pointer_import_cache_hit);
    } else {
        assert_eq!(imported.metrics.host_pointer_source_bytes_read, 0);
        assert_eq!(imported.metrics.upload_bytes, 64 * 48 * 4);
        assert!(
            imported
                .metrics
                .host_pointer_import_fallback_reason
                .is_some()
        );
    }

    let cached_import = engine
        .video()
        .submit_processing(
            &processor,
            LinuxVulkanVideoProcessRequest {
                frame: mapped_frame,
            },
        )
        .expect("reprocessing one Portal slot should reuse its Vulkan memory import");
    if imported.metrics.host_pointer_source_bytes_read > 0 {
        assert_eq!(
            cached_import.metrics.host_pointer_source_bytes_read,
            64 * 48 * 4
        );
        assert!(cached_import.metrics.host_pointer_import_cache_hit);
    }

    let upload_source = screencast_test_support::mapped_bgra_portal_frame(
        expected_cpu_frame.metadata().clone(),
        Arc::clone(&source_bytes),
    )
    .expect("unaligned synthetic Portal plane should use the explicit upload path");
    let uploaded = engine
        .video()
        .submit_processing(
            &processor,
            LinuxVulkanVideoProcessRequest {
                frame: upload_source,
            },
        )
        .expect("measured host-upload path should process the same pixels");
    assert_eq!(uploaded.metrics.upload_bytes, 64 * 48 * 4);

    let importer = LinuxVulkanDmaBufImporter::default();
    let readback = |frame: &VideoFrame, native_output: bool| {
        if native_output {
            importer
                .readback_nv12_frame(frame)
                .expect("parity validation should read back Vulkan output")
        } else {
            frame.clone()
        }
    };
    let imported_readback = readback(&imported.frame, imported.metrics.native_output);
    let uploaded_readback = readback(&uploaded.frame, uploaded.metrics.native_output);
    assert_eq!(
        imported_readback.cpu_bytes(),
        uploaded_readback.cpu_bytes(),
        "host-pointer import and upload must produce identical NV12"
    );
    eprintln!(
        "Portal host-memory path adapter={} backend={} host_pointer_source_bytes={} upload_bytes={} cache_hit={} fallback={:?}",
        imported.metrics.adapter_name,
        imported.metrics.adapter_backend,
        imported.metrics.host_pointer_source_bytes_read,
        imported.metrics.upload_bytes,
        imported.metrics.host_pointer_import_cache_hit,
        imported.metrics.host_pointer_import_fallback_reason,
    );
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

fn synthetic_bgra_screen_frame(sequence: u64, width: u32, height: u32) -> VideoFrame {
    let row_stride = width as usize * 4 + 16;
    let mut bytes = vec![0xa5_u8; row_stride * height as usize];
    let colors = [
        [0_u8, 0, 0, 255], // black, stored as BGRA
        [0, 0, 255, 255],  // red
        [0, 255, 0, 255],  // green
        [255, 0, 0, 255],  // blue
    ];
    for row in 0..height as usize {
        for column in 0..width as usize {
            let offset = row * row_stride + column * 4;
            bytes[offset..offset + 4].copy_from_slice(&colors[column % colors.len()]);
        }
    }
    VideoFrame::from_cpu(
        VideoFrameMetadata {
            sequence,
            timestamp_ns: sequence * 33_333_333,
            clock_domain: superiorteams_media_core::clock::TimestampClockDomain::SystemMonotonic,
            format: VideoFormat {
                pixel_format: PixelFormat::Bgra8,
                width,
                height,
                planes: vec![VideoPlaneLayout {
                    offset: Some(0),
                    row_stride,
                    rows: height as usize,
                }],
                colorimetry: Colorimetry::default(),
                bit_depth: 8,
            },
        },
        Arc::<[u8]>::from(bytes),
    )
    .expect("synthetic BGRA screen frame should be valid")
}
