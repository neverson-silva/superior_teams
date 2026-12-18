#![cfg(target_os = "linux")]

use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use superiorteams_media_engine::{
    LinuxVideoCodecBackend, LinuxVideoDecoderRequest, LinuxVideoEncoderRequest, NativeMediaEngine,
    core::{
        codec::{
            EncodedVideoStreamConfig, HardwareAccelerationPolicy, VideoCodec, VideoCodecProfile,
            VideoEncoderConfig,
        },
        frame::{
            Colorimetry, PixelFormat, VideoFormat, VideoFrame, VideoFrameMetadata, VideoPlaneLayout,
        },
    },
    discover_v4l2_cameras,
    host::LinuxV4l2Capture,
};

const WIDTH: u32 = 64;
const HEIGHT: u32 = 48;

fn nv12_frame(sequence: u64, width: u32, height: u32) -> VideoFrame {
    let luma_len = width as usize * height as usize;
    let mut bytes = vec![0_u8; luma_len + luma_len / 2];
    for row in 0..height as usize {
        for column in 0..width as usize {
            bytes[row * width as usize + column] =
                ((16 + sequence as usize * 9 + row * 2 + column) % 220) as u8;
        }
    }
    bytes[luma_len..].fill(128);
    VideoFrame::from_cpu(
        VideoFrameMetadata {
            sequence,
            timestamp_ns: sequence * 33_333_333,
            clock_domain: superiorteams_media_engine::core::clock::TimestampClockDomain::Unknown,
            format: VideoFormat {
                pixel_format: PixelFormat::Nv12,
                width,
                height,
                planes: vec![
                    VideoPlaneLayout {
                        offset: Some(0),
                        row_stride: width as usize,
                        rows: height as usize,
                    },
                    VideoPlaneLayout {
                        offset: Some(luma_len),
                        row_stride: width as usize,
                        rows: height as usize / 2,
                    },
                ],
                colorimetry: Colorimetry::default(),
                bit_depth: 8,
            },
        },
        Arc::<[u8]>::from(bytes),
    )
    .unwrap()
}

fn p010_frame(sequence: u64, width: u32, height: u32) -> VideoFrame {
    let row_bytes = width as usize * 2;
    let row_stride = row_bytes + 8;
    let luma_len = row_stride * height as usize;
    let chroma_len = row_stride * (height as usize / 2);
    let mut bytes = vec![0xee; luma_len + chroma_len];
    for row in 0..height as usize {
        for column in 0..width as usize {
            let sample = (64 + ((sequence as usize * 5 + row + column) % 876)) as u16;
            let offset = row * row_stride + column * 2;
            bytes[offset..offset + 2].copy_from_slice(&(sample << 6).to_le_bytes());
        }
    }
    for row in 0..height as usize / 2 {
        for column in 0..width as usize / 2 {
            let u = (384 + ((sequence as usize + row + column) % 128)) as u16;
            let v = (512 + ((sequence as usize + row * 2 + column) % 128)) as u16;
            let offset = luma_len + row * row_stride + column * 4;
            bytes[offset..offset + 2].copy_from_slice(&(u << 6).to_le_bytes());
            bytes[offset + 2..offset + 4].copy_from_slice(&(v << 6).to_le_bytes());
        }
    }
    assert_eq!(bytes.len(), luma_len + chroma_len);
    VideoFrame::from_cpu(
        VideoFrameMetadata {
            sequence,
            timestamp_ns: sequence * 33_333_333,
            clock_domain: superiorteams_media_engine::core::clock::TimestampClockDomain::Unknown,
            format: VideoFormat {
                pixel_format: PixelFormat::P010,
                width,
                height,
                planes: vec![
                    VideoPlaneLayout {
                        offset: Some(0),
                        row_stride,
                        rows: height as usize,
                    },
                    VideoPlaneLayout {
                        offset: Some(luma_len),
                        row_stride,
                        rows: height as usize / 2,
                    },
                ],
                colorimetry: Colorimetry::default(),
                bit_depth: 10,
            },
        },
        Arc::<[u8]>::from(bytes),
    )
    .unwrap()
}

fn hevc_config(
    width: u32,
    height: u32,
    acceleration: HardwareAccelerationPolicy,
) -> VideoEncoderConfig {
    VideoEncoderConfig::new(
        VideoCodec::Hevc,
        VideoCodecProfile::HevcMain,
        width,
        height,
        30,
        1,
        500_000,
        30,
        acceleration,
    )
    .unwrap()
}

fn hevc_main10_config(
    width: u32,
    height: u32,
    acceleration: HardwareAccelerationPolicy,
) -> VideoEncoderConfig {
    VideoEncoderConfig::new(
        VideoCodec::Hevc,
        VideoCodecProfile::HevcMain10,
        width,
        height,
        30,
        1,
        1_000_000,
        30,
        acceleration,
    )
    .unwrap()
    .with_input_pixel_format(PixelFormat::P010)
}

fn is_hevc_hardware_backend(backend: LinuxVideoCodecBackend) -> bool {
    matches!(
        backend,
        LinuxVideoCodecBackend::FfmpegNvenc
            | LinuxVideoCodecBackend::FfmpegNvdec
            | LinuxVideoCodecBackend::FfmpegQsv
            | LinuxVideoCodecBackend::FfmpegVaapi
            | LinuxVideoCodecBackend::FfmpegVulkanVideo
    )
}

#[test]
fn public_video_service_roundtrips_hevc_main_with_probed_backend_or_explicit_fallback() {
    let engine = NativeMediaEngine::for_host();
    let video = engine.video();
    let mut encoder = video
        .open_encoder(LinuxVideoEncoderRequest {
            config: hevc_config(WIDTH, HEIGHT, HardwareAccelerationPolicy::PreferHardware),
            packet_queue_capacity: 8,
            max_packet_bytes: 4 * 1024 * 1024,
        })
        .expect("FFmpeg libx265 should open for HEVC Main software encoding");
    let encoder_backend = encoder.backend();
    if encoder_backend == LinuxVideoCodecBackend::FfmpegHevcSoftware {
        assert!(
            encoder
                .metrics()
                .hardware_fallback_reason
                .as_deref()
                .is_some_and(|reason| reason.contains("no usable Linux HEVC Main hardware encoder"))
        );
    } else {
        assert!(is_hevc_hardware_backend(encoder_backend));
        assert!(encoder.metrics().hardware_fallback_reason.is_none());
    }

    for sequence in 1..=3 {
        video
            .submit_encoder_frame(&mut encoder, &nv12_frame(sequence, WIDTH, HEIGHT))
            .expect("HEVC Main software encoder should accept an 8-bit NV12 frame");
    }
    video
        .finish_encoder(&mut encoder)
        .expect("libx265 should flush the final access unit");
    let packets: Vec<_> = std::iter::from_fn(|| video.try_next_encoded_packet(&encoder)).collect();
    assert_eq!(packets.len(), 3);
    let stream_config = encoder
        .stream_config()
        .expect("encoder must publish VPS/SPS/PPS");
    assert_eq!(stream_config.codec(), VideoCodec::Hevc);
    assert_eq!(
        (stream_config.width(), stream_config.height()),
        (WIDTH, HEIGHT)
    );
    assert_eq!(stream_config.nal_unit_length_bytes(), 4);
    assert_eq!(stream_config.parameter_set_count(), 3);
    let required_decoder = video.open_decoder(LinuxVideoDecoderRequest {
        stream_config: Arc::clone(&stream_config),
        acceleration: HardwareAccelerationPolicy::RequireHardware,
        frame_queue_capacity: 8,
    });
    match required_decoder {
        Err(error) => assert!(
            error
                .to_string()
                .contains("hardware HEVC is required but unavailable")
        ),
        Ok(mut decoder) => {
            assert!(is_hevc_hardware_backend(decoder.backend()));
            video.finish_decoder(&mut decoder).unwrap();
        }
    }
    let encoder_metrics = encoder.metrics();
    assert_eq!(encoder_metrics.frames_submitted, 3);
    assert_eq!(encoder_metrics.frames_output, 3);
    assert_eq!(encoder_metrics.frames_dropped, 0);
    if encoder_backend == LinuxVideoCodecBackend::FfmpegHevcSoftware {
        assert_eq!(encoder_metrics.hardware_input_bytes_written, 0);
        assert!(encoder_metrics.software_process_input_bytes_written > 0);
    } else {
        assert!(encoder_metrics.hardware_input_bytes_written > 0);
        assert_eq!(encoder_metrics.software_process_input_bytes_written, 0);
    }
    assert!(encoder_metrics.encoded_packet_bytes_copied > 0);

    let mut decoder = video
        .open_decoder(LinuxVideoDecoderRequest {
            stream_config,
            acceleration: HardwareAccelerationPolicy::PreferHardware,
            frame_queue_capacity: 8,
        })
        .expect("FFmpeg hevc software decoder should open");
    let decoder_backend = decoder.backend();
    if decoder_backend == LinuxVideoCodecBackend::FfmpegHevcSoftware {
        assert!(
            decoder
                .hardware_fallback_reason()
                .is_some_and(|reason| reason.contains("no usable Linux HEVC Main hardware decoder"))
        );
    } else {
        assert!(is_hevc_hardware_backend(decoder_backend));
        assert!(decoder.hardware_fallback_reason().is_none());
    }
    for packet in &packets {
        video
            .submit_decoder_packet(&mut decoder, packet)
            .expect("software HEVC decoder should accept each length-prefixed access unit");
    }
    video
        .finish_decoder(&mut decoder)
        .expect("software HEVC decoder should flush all submitted frames");
    let frames: Vec<_> = std::iter::from_fn(|| video.try_next_decoded_frame(&decoder)).collect();
    assert_eq!(frames.len(), 3);
    assert!(frames.iter().all(|frame| {
        frame.metadata().format.pixel_format == PixelFormat::Nv12
            && frame.metadata().format.bit_depth == 8
            && (
                frame.metadata().format.width,
                frame.metadata().format.height,
            ) == (WIDTH, HEIGHT)
    }));
    let decoder_metrics = decoder.metrics();
    assert_eq!(decoder_metrics.frames_output, 3);
    assert_eq!(decoder_metrics.frames_dropped, 0);
    if decoder_backend == LinuxVideoCodecBackend::FfmpegHevcSoftware {
        assert!(decoder_metrics.software_process_input_bytes_written > 0);
        assert!(decoder_metrics.software_output_bytes_copied > 0);
    } else {
        assert!(decoder_metrics.hardware_input_bytes_written > 0);
        assert!(decoder_metrics.hardware_output_bytes_copied > 0);
        assert_eq!(decoder_metrics.software_process_input_bytes_written, 0);
        assert_eq!(decoder_metrics.software_output_bytes_copied, 0);
    }

    video.finish_encoder(&mut encoder).unwrap();
    video.finish_decoder(&mut decoder).unwrap();
}

#[test]
fn hevc_software_only_selects_libx265_and_hardware_required_fails_closed() {
    let engine = NativeMediaEngine::for_host();
    let mut encoder = engine
        .video()
        .open_encoder(LinuxVideoEncoderRequest {
            config: hevc_config(WIDTH, HEIGHT, HardwareAccelerationPolicy::SoftwareOnly),
            packet_queue_capacity: 2,
            max_packet_bytes: 1024 * 1024,
        })
        .expect("FFmpeg libx265 should be available on this test host");
    assert_eq!(
        encoder.backend(),
        LinuxVideoCodecBackend::FfmpegHevcSoftware
    );
    assert!(encoder.metrics().hardware_fallback_reason.is_none());
    engine.video().finish_encoder(&mut encoder).unwrap();

    let required = engine.video().open_encoder(LinuxVideoEncoderRequest {
        config: hevc_config(WIDTH, HEIGHT, HardwareAccelerationPolicy::RequireHardware),
        packet_queue_capacity: 2,
        max_packet_bytes: 1024 * 1024,
    });
    match required {
        Err(required) => assert!(
            required
                .to_string()
                .contains("hardware HEVC is required but unavailable")
        ),
        Ok(mut encoder) => {
            assert!(is_hevc_hardware_backend(encoder.backend()));
            assert!(encoder.metrics().hardware_fallback_reason.is_none());
            engine.video().finish_encoder(&mut encoder).unwrap();
        }
    }
}

#[test]
fn hevc_main10_requires_p010_and_main8_rejects_it() {
    let engine = NativeMediaEngine::for_host();
    let main10 = VideoEncoderConfig::new(
        VideoCodec::Hevc,
        VideoCodecProfile::HevcMain10,
        WIDTH,
        HEIGHT,
        30,
        1,
        500_000,
        30,
        HardwareAccelerationPolicy::SoftwareOnly,
    )
    .unwrap();
    let result = engine.video().open_encoder(LinuxVideoEncoderRequest {
        config: main10,
        packet_queue_capacity: 2,
        max_packet_bytes: 1024 * 1024,
    });
    let Err(main10_error) = result else {
        panic!("Main10 must explicitly declare its P010 input format");
    };
    assert!(
        main10_error
            .to_string()
            .contains("requires an explicit P010 input format")
    );

    let p010 = hevc_config(WIDTH, HEIGHT, HardwareAccelerationPolicy::SoftwareOnly)
        .with_input_pixel_format(PixelFormat::P010);
    let result = engine.video().open_encoder(LinuxVideoEncoderRequest {
        config: p010,
        packet_queue_capacity: 2,
        max_packet_bytes: 1024 * 1024,
    });
    let Err(p010_error) = result else {
        panic!("Main 8-bit must reject a P010 frame request");
    };
    assert!(
        p010_error
            .to_string()
            .contains("does not accept P010 input; request Main10")
    );
}

#[test]
fn public_video_service_roundtrips_hevc_main10_p010_with_software_fallback() {
    let engine = NativeMediaEngine::for_host();
    let video = engine.video();
    let mut encoder = video
        .open_encoder(LinuxVideoEncoderRequest {
            config: hevc_main10_config(WIDTH, HEIGHT, HardwareAccelerationPolicy::PreferHardware),
            packet_queue_capacity: 8,
            max_packet_bytes: 4 * 1024 * 1024,
        })
        .expect("libx265 should open for HEVC Main10 software encoding");
    assert_eq!(
        encoder.backend(),
        LinuxVideoCodecBackend::FfmpegHevcSoftware
    );
    assert!(
        encoder
            .metrics()
            .hardware_fallback_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("Main 8-bit only"))
    );

    for sequence in 1..=3 {
        video
            .submit_encoder_frame(&mut encoder, &p010_frame(sequence, WIDTH, HEIGHT))
            .expect("libx265 Main10 should accept P010 input frames");
    }
    video
        .finish_encoder(&mut encoder)
        .expect("libx265 Main10 should flush all access units");
    let packets: Vec<_> = std::iter::from_fn(|| video.try_next_encoded_packet(&encoder)).collect();
    assert_eq!(packets.len(), 3);
    let stream_config = encoder
        .stream_config()
        .expect("Main10 encoder must publish VPS/SPS/PPS");
    assert_eq!(stream_config.codec(), VideoCodec::Hevc);
    assert_eq!(
        (stream_config.width(), stream_config.height()),
        (WIDTH, HEIGHT)
    );
    assert!(encoder.metrics().software_process_input_bytes_written > 0);

    let mut decoder = video
        .open_decoder(LinuxVideoDecoderRequest {
            stream_config,
            acceleration: HardwareAccelerationPolicy::PreferHardware,
            frame_queue_capacity: 8,
        })
        .expect("FFmpeg software decoder should accept a Main10 SPS");
    assert_eq!(
        decoder.backend(),
        LinuxVideoCodecBackend::FfmpegHevcSoftware
    );
    assert!(
        decoder
            .metrics()
            .hardware_fallback_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("Main 8-bit"))
    );
    for packet in &packets {
        video
            .submit_decoder_packet(&mut decoder, packet)
            .expect("FFmpeg decoder should accept Main10 packets");
    }
    video
        .finish_decoder(&mut decoder)
        .expect("FFmpeg software Main10 decoder should finish cleanly");
    let decoded: Vec<_> = std::iter::from_fn(|| video.try_next_decoded_frame(&decoder)).collect();
    assert_eq!(decoded.len(), 3);
    for frame in decoded {
        let format = &frame.metadata().format;
        assert_eq!((format.width, format.height), (WIDTH, HEIGHT));
        assert_eq!(format.pixel_format, PixelFormat::P010);
        assert_eq!(format.bit_depth, 10);
        assert_eq!(format.planes[0].row_stride, WIDTH as usize * 2);
        assert_eq!(format.planes[1].row_stride, WIDTH as usize * 2);
        let bytes = frame
            .cpu_bytes()
            .expect("decoded P010 output is CPU-backed");
        assert_eq!(bytes.len(), WIDTH as usize * HEIGHT as usize * 3);
        assert!(
            bytes
                .chunks_exact(2)
                .all(|sample| { u16::from_le_bytes([sample[0], sample[1]]) & 0x003f == 0 })
        );
    }
}

#[test]
fn oversized_hevc_dimensions_are_rejected_before_hardware_probes() {
    let engine = NativeMediaEngine::for_host();
    let dimensions = 32_768;
    let config = hevc_config(
        dimensions,
        dimensions,
        HardwareAccelerationPolicy::RequireHardware,
    );
    let encoder = engine.video().open_encoder(LinuxVideoEncoderRequest {
        config,
        packet_queue_capacity: 2,
        max_packet_bytes: 1024 * 1024,
    });
    let Err(encoder_error) = encoder else {
        panic!("oversized HEVC encoder dimensions must be rejected");
    };
    assert!(encoder_error.to_string().contains("256 MiB software limit"));

    let stream_config = Arc::new(
        EncodedVideoStreamConfig::new(
            VideoCodec::Hevc,
            dimensions,
            dimensions,
            4,
            vec![vec![0x40, 0x01], vec![0x42, 0x01], vec![0x44, 0x01]],
        )
        .expect("the core stream contract accepts parameter-set headers"),
    );
    let decoder = engine.video().open_decoder(LinuxVideoDecoderRequest {
        stream_config,
        acceleration: HardwareAccelerationPolicy::RequireHardware,
        frame_queue_capacity: 2,
    });
    let Err(decoder_error) = decoder else {
        panic!("oversized HEVC decoder dimensions must be rejected");
    };
    assert!(
        decoder_error.to_string().contains("256 MiB software limit"),
        "unexpected decoder error: {decoder_error}"
    );
}

#[test]
#[ignore = "requires the authorized HD Pro Webcam C920 to be connected and accessible"]
fn c920_public_api_hevc_main_encode_decode_roundtrip() {
    let camera = discover_v4l2_cameras()
        .expect("V4L2 camera inventory should be available")
        .into_iter()
        .find(|camera| {
            camera
                .label
                .as_deref()
                .is_some_and(|label| label.to_ascii_lowercase().contains("c920"))
        })
        .expect("connect the HD Pro Webcam C920");
    let capture = LinuxV4l2Capture::start(&camera.path, 4)
        .expect("C920 should start through the existing public V4L2 capture API");
    let deadline = Instant::now() + Duration::from_secs(6);
    let mut captured = Vec::with_capacity(3);
    while captured.len() < 3 && Instant::now() < deadline {
        if let Some(frame) = capture.try_next_frame() {
            captured.push(frame);
        } else {
            thread::sleep(Duration::from_millis(10));
        }
    }
    assert_eq!(captured.len(), 3, "C920 should deliver three camera frames");
    let width = captured[0].metadata().format.width;
    let height = captured[0].metadata().format.height;
    assert!(captured.iter().all(|frame| {
        frame.metadata().format.width == width && frame.metadata().format.height == height
    }));

    let engine = NativeMediaEngine::for_host();
    let video = engine.video();
    let mut encoder = video
        .open_encoder(LinuxVideoEncoderRequest {
            config: hevc_config(width, height, HardwareAccelerationPolicy::SoftwareOnly),
            packet_queue_capacity: 8,
            max_packet_bytes: 32 * 1024 * 1024,
        })
        .expect("public Linux adapter should open libx265 for the C920 dimensions");
    for frame in &captured {
        video
            .submit_encoder_frame(&mut encoder, frame)
            .expect("libx265 should accept a C920 frame in the negotiated 8-bit format");
    }
    video.finish_encoder(&mut encoder).unwrap();
    let packets: Vec<_> = std::iter::from_fn(|| video.try_next_encoded_packet(&encoder)).collect();
    assert_eq!(packets.len(), captured.len());
    let config = encoder.stream_config().expect("C920 HEVC VPS/SPS/PPS");
    assert_eq!(config.codec(), VideoCodec::Hevc);
    assert_eq!((config.width(), config.height()), (width, height));
    assert_eq!(
        encoder.backend(),
        LinuxVideoCodecBackend::FfmpegHevcSoftware
    );
    assert!(encoder.metrics().software_process_input_bytes_written > 0);

    let mut decoder = video
        .open_decoder(LinuxVideoDecoderRequest {
            stream_config: config,
            acceleration: HardwareAccelerationPolicy::SoftwareOnly,
            frame_queue_capacity: 8,
        })
        .unwrap();
    for packet in &packets {
        video.submit_decoder_packet(&mut decoder, packet).unwrap();
    }
    video.finish_decoder(&mut decoder).unwrap();
    let decoded: Vec<_> = std::iter::from_fn(|| video.try_next_decoded_frame(&decoder)).collect();
    assert_eq!(decoded.len(), captured.len());
    assert!(decoded.iter().all(|frame| {
        (
            frame.metadata().format.width,
            frame.metadata().format.height,
        ) == (width, height)
            && frame.metadata().format.pixel_format == PixelFormat::Nv12
            && frame.metadata().format.bit_depth == 8
    }));
    assert_eq!(
        decoder.backend(),
        LinuxVideoCodecBackend::FfmpegHevcSoftware
    );
}
