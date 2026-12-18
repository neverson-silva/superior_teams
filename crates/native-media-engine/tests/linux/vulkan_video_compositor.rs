#![cfg(target_os = "linux")]

use std::sync::Arc;

use superiorteams_media_core::codec::{
    HardwareAccelerationPolicy, VideoCodec, VideoCodecProfile, VideoEncoderConfig,
};
use superiorteams_media_engine::{
    LinuxVideoCodecBackend, LinuxVideoDecoderRequest, LinuxVideoEncoderRequest,
    LinuxVulkanCompositionRect, LinuxVulkanCompositionTile, LinuxVulkanDmaBufImporter,
    LinuxVulkanVideoProcessRequest, MediaEngine,
    core::frame::{
        ColorPrimaries, ColorRange, Colorimetry, MatrixCoefficients, PixelFormat, TransferFunction,
        VideoFormat, VideoFrame, VideoFrameMetadata, VideoPlaneLayout,
    },
};

fn nv12_solid_frame_with_transfer(
    sequence: u64,
    timestamp_ns: u64,
    y_value: u8,
    transfer: TransferFunction,
) -> VideoFrame {
    nv12_solid_frame_with_colorimetry(
        sequence,
        timestamp_ns,
        [y_value, y_value, y_value, y_value, 128, 128],
        Colorimetry {
            primaries: ColorPrimaries::Bt709,
            transfer,
            matrix: MatrixCoefficients::Bt709,
            range: ColorRange::Limited,
        },
    )
}

fn nv12_solid_frame_with_colorimetry(
    sequence: u64,
    timestamp_ns: u64,
    pixels: [u8; 6],
    colorimetry: Colorimetry,
) -> VideoFrame {
    VideoFrame::from_cpu(
        VideoFrameMetadata {
            sequence,
            timestamp_ns,
            clock_domain: superiorteams_media_core::clock::TimestampClockDomain::SystemMonotonic,
            format: VideoFormat {
                pixel_format: PixelFormat::Nv12,
                width: 2,
                height: 2,
                planes: vec![
                    VideoPlaneLayout {
                        offset: Some(0),
                        row_stride: 2,
                        rows: 2,
                    },
                    VideoPlaneLayout {
                        offset: Some(4),
                        row_stride: 2,
                        rows: 1,
                    },
                ],
                colorimetry,
                bit_depth: 8,
            },
        },
        Arc::<[u8]>::from(pixels),
    )
    .expect("synthetic NV12 frame should be valid")
}

fn nv12_solid_frame(sequence: u64, timestamp_ns: u64, y_value: u8) -> VideoFrame {
    nv12_solid_frame_with_transfer(sequence, timestamp_ns, y_value, TransferFunction::Bt709)
}

fn yuyv_solid_frame(sequence: u64, timestamp_ns: u64, y_value: u8) -> VideoFrame {
    let mut pixels = Vec::with_capacity(16);
    for _ in 0..4 {
        pixels.extend_from_slice(&[y_value, 128, y_value, 128]);
    }
    VideoFrame::from_cpu(
        VideoFrameMetadata {
            sequence,
            timestamp_ns,
            clock_domain: superiorteams_media_core::clock::TimestampClockDomain::SystemMonotonic,
            format: VideoFormat {
                pixel_format: PixelFormat::Yuyv,
                width: 4,
                height: 2,
                planes: vec![VideoPlaneLayout {
                    offset: Some(0),
                    row_stride: 8,
                    rows: 2,
                }],
                colorimetry: Colorimetry {
                    primaries: ColorPrimaries::Bt709,
                    transfer: TransferFunction::Bt709,
                    matrix: MatrixCoefficients::Bt709,
                    range: ColorRange::Limited,
                },
                bit_depth: 8,
            },
        },
        Arc::<[u8]>::from(pixels),
    )
    .expect("synthetic YUYV frame should be valid")
}

fn yuyv_solid_frame_sized(
    sequence: u64,
    timestamp_ns: u64,
    width: u32,
    height: u32,
    y_value: u8,
) -> VideoFrame {
    assert!(width.is_multiple_of(4) && height.is_multiple_of(2));
    let mut pixels = vec![0; width as usize * height as usize * 2];
    for packed_pair in pixels.chunks_exact_mut(4) {
        packed_pair.copy_from_slice(&[y_value, 128, y_value, 128]);
    }
    VideoFrame::from_cpu(
        VideoFrameMetadata {
            sequence,
            timestamp_ns,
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
                colorimetry: Colorimetry {
                    primaries: ColorPrimaries::Bt709,
                    transfer: TransferFunction::Bt709,
                    matrix: MatrixCoefficients::Bt709,
                    range: ColorRange::Limited,
                },
                bit_depth: 8,
            },
        },
        Arc::<[u8]>::from(pixels),
    )
    .expect("synthetic YUYV frame should be valid")
}

#[test]
#[ignore = "requires an interactive Linux host with a hardware Vulkan adapter"]
fn vulkan_composes_timestamp_aligned_nv12_sources_and_counts_copies() {
    let engine = MediaEngine::for_host();
    let processor = engine
        .video()
        .open_processor()
        .expect("hardware Vulkan video processor should initialize");
    let tiles = vec![
        LinuxVulkanCompositionTile {
            frame: nv12_solid_frame(10, 1_000, 16),
            destination: LinuxVulkanCompositionRect {
                x: 0,
                y: 0,
                width: 2,
                height: 2,
            },
        },
        LinuxVulkanCompositionTile {
            frame: nv12_solid_frame(11, 2_000, 235),
            destination: LinuxVulkanCompositionRect {
                x: 2,
                y: 0,
                width: 2,
                height: 2,
            },
        },
    ];
    let submission = engine
        .video()
        .compose(&processor, 4, 2, tiles)
        .expect("Vulkan composition should return one BGRA frame");

    assert_eq!(submission.frame.metadata().sequence, 11);
    assert_eq!(submission.frame.metadata().timestamp_ns, 2_000);
    assert_eq!(
        submission.frame.metadata().format.pixel_format,
        PixelFormat::Bgra8
    );
    assert_eq!(submission.frame.metadata().format.width, 4);
    assert_eq!(submission.frame.metadata().format.height, 2);
    let pixels = submission
        .frame
        .cpu_bytes()
        .expect("composition output should expose the explicit readback");
    for row in 0..2 {
        let row = &pixels[row * 16..(row + 1) * 16];
        assert_eq!(&row[..8], &[0, 0, 0, 255, 0, 0, 0, 255]);
        assert_eq!(&row[8..], &[255, 255, 255, 255, 255, 255, 255, 255]);
    }

    assert_eq!(submission.metrics.tiles_composed, 2);
    assert_eq!(submission.metrics.timestamp_skew_ns, 1_000);
    assert_eq!(submission.metrics.source_bytes_read, 12);
    assert_eq!(submission.metrics.row_pack_bytes_copied, 12);
    assert_eq!(submission.metrics.upload_bytes, 16);
    assert_eq!(submission.metrics.readback_bytes, 32);
    assert_eq!(submission.metrics.compute_dispatches, 1);
    assert_eq!(
        submission.metrics.source_tiles_retained_through_completion,
        2
    );
    assert!(!submission.metrics.adapter_name.is_empty());

    let stale_tiles = vec![
        LinuxVulkanCompositionTile {
            frame: nv12_solid_frame(12, 0, 16),
            destination: LinuxVulkanCompositionRect {
                x: 0,
                y: 0,
                width: 2,
                height: 2,
            },
        },
        LinuxVulkanCompositionTile {
            frame: nv12_solid_frame(13, 100_000_000, 235),
            destination: LinuxVulkanCompositionRect {
                x: 2,
                y: 0,
                width: 2,
                height: 2,
            },
        },
    ];
    let error = match processor.compose_video_with_max_timestamp_skew(4, 2, stale_tiles, 10_000_000)
    {
        Ok(_) => panic!("out-of-sync source frames should not be silently combined"),
        Err(error) => error,
    };
    assert!(error.contains("timestamp"));
}

#[test]
#[ignore = "requires a hardware Vulkan adapter with DMA-BUF import/export"]
fn vulkan_composes_native_nv12_surfaces_without_cpu_source_transfers() {
    let engine = MediaEngine::for_host();
    let processor = engine
        .video()
        .open_processor()
        .expect("hardware Vulkan video processor should initialize");
    let black = engine
        .video()
        .submit_processing(
            &processor,
            LinuxVulkanVideoProcessRequest {
                frame: yuyv_solid_frame(20, 10_000, 16),
            },
        )
        .expect("Ash should produce a native black NV12 surface");
    let white = engine
        .video()
        .submit_processing(
            &processor,
            LinuxVulkanVideoProcessRequest {
                frame: yuyv_solid_frame(21, 10_000, 235),
            },
        )
        .expect("Ash should produce a native white NV12 surface");
    assert!(black.metrics.native_output);
    assert!(white.metrics.native_output);

    let submission = engine
        .video()
        .compose(
            &processor,
            8,
            2,
            vec![
                LinuxVulkanCompositionTile {
                    frame: black.frame,
                    destination: LinuxVulkanCompositionRect {
                        x: 0,
                        y: 0,
                        width: 4,
                        height: 2,
                    },
                },
                LinuxVulkanCompositionTile {
                    frame: white.frame,
                    destination: LinuxVulkanCompositionRect {
                        x: 4,
                        y: 0,
                        width: 4,
                        height: 2,
                    },
                },
            ],
        )
        .expect("Vulkan should compose imported NV12 DMA-BUFs");

    assert_eq!(
        submission.frame.metadata().format.pixel_format,
        PixelFormat::Bgra8
    );
    assert_eq!(submission.frame.cpu_bytes(), None);
    assert!(submission.metrics.native_output);
    assert_eq!(submission.metrics.readback_bytes, 0);
    let importer = LinuxVulkanDmaBufImporter::default();
    let readback = importer
        .readback_video_frame(&submission.frame)
        .expect("test explicitly reads the GPU-resident composition for pixel validation");
    let pixels = readback
        .cpu_bytes()
        .expect("explicit BGRA validation readback should be CPU-backed");
    for row in 0..2 {
        let row = &pixels[row * 32..(row + 1) * 32];
        assert_eq!(
            &row[..16],
            &[0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255]
        );
        assert_eq!(
            &row[16..],
            &[
                255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255
            ]
        );
    }
    assert_eq!(submission.metrics.tiles_composed, 2);
    assert_eq!(submission.metrics.source_bytes_read, 0);
    assert_eq!(submission.metrics.native_source_bytes_read, 24);
    assert_eq!(submission.metrics.native_source_imports, 0);
    assert_eq!(submission.metrics.row_pack_bytes_copied, 0);
    assert_eq!(submission.metrics.upload_bytes, 0);
    assert_eq!(submission.metrics.readback_bytes, 0);
    assert_eq!(submission.metrics.compute_dispatches, 1);

    let converted = engine
        .video()
        .submit_native_processing(&importer, &submission.frame)
        .expect("the native composition should feed Vulkan conversion without CPU mapping");
    assert_eq!(
        converted.frame.metadata().format.pixel_format,
        PixelFormat::Nv12
    );
    assert_eq!(converted.metrics.source_bytes_read, 0);
    assert!(converted.metrics.dma_buf_source_bytes_read > 0);
    assert_eq!(converted.metrics.row_pack_bytes_copied, 0);
    assert_eq!(converted.metrics.upload_bytes, 0);
    assert_eq!(converted.metrics.readback_bytes, 0);
    assert!(converted.metrics.native_output);
    let converted_readback = importer
        .readback_nv12_frame(&converted.frame)
        .expect("test explicitly reads the native NV12 result for pixel validation");
    let converted_pixels = converted_readback
        .cpu_bytes()
        .expect("explicit NV12 validation readback should be CPU-backed");
    assert_eq!(
        &converted_pixels[..8],
        &[16, 16, 16, 16, 235, 235, 235, 235]
    );
    assert_eq!(
        &converted_pixels[8..16],
        &[16, 16, 16, 16, 235, 235, 235, 235]
    );
    assert!(
        converted_pixels[16..]
            .iter()
            .all(|sample| sample.abs_diff(128) <= 1)
    );
}

#[test]
#[ignore = "requires a hardware Vulkan adapter with DMA-BUF import/export and OpenH264"]
fn native_vulkan_composition_reaches_h264_encode_and_decode() {
    let engine = MediaEngine::for_host();
    let processor = engine
        .video()
        .open_processor()
        .expect("Vulkan video processor should initialize");
    let importer = LinuxVulkanDmaBufImporter::default();
    let black = engine
        .video()
        .submit_processing(
            &processor,
            LinuxVulkanVideoProcessRequest {
                frame: yuyv_solid_frame_sized(30, 1_000_000, 32, 32, 16),
            },
        )
        .expect("Vulkan should convert black YUYV to native NV12");
    let white = engine
        .video()
        .submit_processing(
            &processor,
            LinuxVulkanVideoProcessRequest {
                frame: yuyv_solid_frame_sized(31, 2_000_000, 32, 32, 235),
            },
        )
        .expect("Vulkan should convert white YUYV to native NV12");
    assert!(black.metrics.native_output);
    assert!(white.metrics.native_output);

    let composition = engine
        .video()
        .compose(
            &processor,
            64,
            32,
            vec![
                LinuxVulkanCompositionTile {
                    frame: black.frame,
                    destination: LinuxVulkanCompositionRect {
                        x: 0,
                        y: 0,
                        width: 32,
                        height: 32,
                    },
                },
                LinuxVulkanCompositionTile {
                    frame: white.frame,
                    destination: LinuxVulkanCompositionRect {
                        x: 32,
                        y: 0,
                        width: 32,
                        height: 32,
                    },
                },
            ],
        )
        .expect("Vulkan should compose the native NV12 inputs");
    assert!(composition.metrics.native_output);
    assert_eq!(composition.metrics.readback_bytes, 0);
    assert_eq!(composition.metrics.source_bytes_read, 0);
    assert_eq!(composition.metrics.row_pack_bytes_copied, 0);
    assert_eq!(composition.metrics.upload_bytes, 0);

    let encoded_input = engine
        .video()
        .submit_native_processing(&importer, &composition.frame)
        .expect("native BGRA composition should convert to NV12 without CPU mapping");
    assert_eq!(
        encoded_input.frame.metadata().format.pixel_format,
        PixelFormat::Nv12
    );
    assert!(encoded_input.metrics.native_output);
    assert_eq!(encoded_input.metrics.source_bytes_read, 0);
    assert!(encoded_input.metrics.dma_buf_source_bytes_read > 0);
    assert_eq!(encoded_input.metrics.upload_bytes, 0);
    assert_eq!(encoded_input.metrics.readback_bytes, 0);

    let config = VideoEncoderConfig::new(
        VideoCodec::H264,
        VideoCodecProfile::H264Baseline,
        64,
        32,
        30,
        1,
        1_000_000,
        30,
        HardwareAccelerationPolicy::PreferHardware,
    )
    .expect("64x32 should form a valid H.264 configuration");
    let mut encoder = engine
        .video()
        .open_encoder(LinuxVideoEncoderRequest {
            config,
            packet_queue_capacity: 16,
            max_packet_bytes: 1024 * 1024,
        })
        .expect("hardware H.264 or explicit OpenH264 fallback should open");
    engine
        .video()
        .submit_encoder_frame(&mut encoder, &encoded_input.frame)
        .expect("native-composed NV12 should enter the encoder");
    engine.video().finish_encoder(&mut encoder).unwrap();
    let packets: Vec<_> =
        std::iter::from_fn(|| engine.video().try_next_encoded_packet(&encoder)).collect();
    assert!(!packets.is_empty());
    let encoder_backend = encoder.backend();
    let encoder_metrics = encoder.metrics();
    assert_eq!(encoder_metrics.frames_dropped, 0);
    assert_eq!(encoder_metrics.frames_output, packets.len() as u64);
    if encoder_backend == LinuxVideoCodecBackend::OpenH264Software {
        assert!(encoder_metrics.gpu_readback_bytes > 0);
        assert!(encoder_metrics.source_bytes_read > 0);
    }

    let stream_config = encoder
        .stream_config()
        .expect("H.264 encoder should publish stream configuration");
    let mut decoder = engine
        .video()
        .open_decoder(LinuxVideoDecoderRequest {
            stream_config,
            acceleration: HardwareAccelerationPolicy::PreferHardware,
            frame_queue_capacity: 16,
        })
        .expect("hardware H.264 decoder or explicit software fallback should open");
    for packet in &packets {
        engine
            .video()
            .submit_decoder_packet(&mut decoder, packet)
            .unwrap();
    }
    engine.video().finish_decoder(&mut decoder).unwrap();
    let decoded: Vec<_> =
        std::iter::from_fn(|| engine.video().try_next_decoded_frame(&decoder)).collect();
    assert_eq!(decoded.len(), packets.len());
    assert_eq!(decoder.metrics().frames_dropped, 0);
    assert_eq!(decoded[0].metadata().format.width, 64);
    assert_eq!(decoded[0].metadata().format.height, 32);

    println!(
        "native_composition=NV12_DMA_BUF->BGRA_DMA_BUF->NV12_DMA_BUF encoder={encoder_backend:?} packets={} decoded={} codec_readback_bytes={} adapter={}",
        packets.len(),
        decoded.len(),
        encoder_metrics.gpu_readback_bytes,
        composition.metrics.adapter_name,
    );
}

#[test]
#[ignore = "requires an interactive Linux host with a hardware Vulkan adapter"]
fn vulkan_composition_normalizes_srgb_and_bt709_transfers() {
    let engine = MediaEngine::for_host();
    let processor = engine
        .video()
        .open_processor()
        .expect("hardware Vulkan video processor should initialize");
    let submission = engine
        .video()
        .compose(
            &processor,
            4,
            2,
            vec![
                LinuxVulkanCompositionTile {
                    frame: nv12_solid_frame_with_transfer(1, 1_000, 128, TransferFunction::Srgb),
                    destination: LinuxVulkanCompositionRect {
                        x: 0,
                        y: 0,
                        width: 2,
                        height: 2,
                    },
                },
                LinuxVulkanCompositionTile {
                    frame: nv12_solid_frame_with_transfer(2, 1_000, 117, TransferFunction::Bt709),
                    destination: LinuxVulkanCompositionRect {
                        x: 2,
                        y: 0,
                        width: 2,
                        height: 2,
                    },
                },
            ],
        )
        .expect("composition should normalize SDR transfer functions");

    let pixels = submission
        .frame
        .cpu_bytes()
        .expect("composition output should expose the explicit readback");
    let left = &pixels[..4];
    let right = &pixels[8..12];
    assert!(
        left[0].abs_diff(right[0]) <= 3,
        "left={left:?} right={right:?}"
    );
    assert!(
        left[1].abs_diff(right[1]) <= 3,
        "left={left:?} right={right:?}"
    );
    assert!(
        left[2].abs_diff(right[2]) <= 3,
        "left={left:?} right={right:?}"
    );
    assert_eq!(
        submission.frame.metadata().format.colorimetry,
        Colorimetry {
            primaries: ColorPrimaries::Bt709,
            transfer: TransferFunction::Srgb,
            matrix: MatrixCoefficients::Identity,
            range: ColorRange::Full,
        }
    );
}

#[test]
#[ignore = "requires an interactive Linux host with a hardware Vulkan adapter"]
fn vulkan_composition_converts_smpte_c_primaries_to_bt709() {
    let engine = MediaEngine::for_host();
    let processor = engine
        .video()
        .open_processor()
        .expect("hardware Vulkan video processor should initialize");
    let source_colorimetry = |primaries| Colorimetry {
        primaries,
        transfer: TransferFunction::Bt709,
        matrix: MatrixCoefficients::Bt709,
        range: ColorRange::Limited,
    };
    let submission = engine
        .video()
        .compose(
            &processor,
            4,
            2,
            vec![
                LinuxVulkanCompositionTile {
                    frame: nv12_solid_frame_with_colorimetry(
                        1,
                        1_000,
                        [63, 63, 63, 63, 128, 240],
                        source_colorimetry(ColorPrimaries::SmpteC),
                    ),
                    destination: LinuxVulkanCompositionRect {
                        x: 0,
                        y: 0,
                        width: 2,
                        height: 2,
                    },
                },
                LinuxVulkanCompositionTile {
                    frame: nv12_solid_frame_with_colorimetry(
                        2,
                        1_000,
                        [63, 63, 63, 63, 128, 240],
                        source_colorimetry(ColorPrimaries::Bt709),
                    ),
                    destination: LinuxVulkanCompositionRect {
                        x: 2,
                        y: 0,
                        width: 2,
                        height: 2,
                    },
                },
            ],
        )
        .expect("composition should convert supported source primaries to BT.709");
    let pixels = submission
        .frame
        .cpu_bytes()
        .expect("composition output should expose the explicit readback");
    let smpte_c_red = &pixels[..4];
    let bt709_red = &pixels[8..12];
    assert!(
        smpte_c_red[1] > bt709_red[1] + 25,
        "SMPTE-C red should acquire BT.709 green contribution: SMPTE-C={smpte_c_red:?}, BT.709={bt709_red:?}"
    );
    assert!(
        smpte_c_red[2] < bt709_red[2],
        "SMPTE-C red should be less saturated after primary conversion: SMPTE-C={smpte_c_red:?}, BT.709={bt709_red:?}"
    );
}

#[test]
#[ignore = "requires an interactive Linux host with a hardware Vulkan adapter"]
fn vulkan_composition_adapts_dci_p3_white_to_bt709_d65() {
    let engine = MediaEngine::for_host();
    let processor = engine
        .video()
        .open_processor()
        .expect("hardware Vulkan video processor should initialize");
    let submission = engine
        .video()
        .compose(
            &processor,
            2,
            2,
            vec![LinuxVulkanCompositionTile {
                frame: nv12_solid_frame_with_colorimetry(
                    1,
                    1_000,
                    [235, 235, 235, 235, 128, 128],
                    Colorimetry {
                        primaries: ColorPrimaries::DciP3,
                        transfer: TransferFunction::Bt709,
                        matrix: MatrixCoefficients::Bt709,
                        range: ColorRange::Limited,
                    },
                ),
                destination: LinuxVulkanCompositionRect {
                    x: 0,
                    y: 0,
                    width: 2,
                    height: 2,
                },
            }],
        )
        .expect("composition should adapt the DCI-P3 reference white to D65");
    let pixels = submission
        .frame
        .cpu_bytes()
        .expect("composition output should expose the explicit readback");
    assert_eq!(&pixels[..4], &[255, 255, 255, 255]);
}
