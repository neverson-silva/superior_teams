#![cfg(target_os = "linux")]

use std::sync::Arc;

use superiorteams_media_engine::{
    LinuxVideoCodecBackend, LinuxVideoDecoderRequest, LinuxVideoEncoderRequest, NativeMediaEngine,
    core::codec::{HardwareAccelerationPolicy, VideoCodec, VideoCodecProfile, VideoEncoderConfig},
    core::frame::{
        Colorimetry, PixelFormat, VideoFormat, VideoFrame, VideoFrameMetadata, VideoPlaneLayout,
    },
};

fn nv12_frame(sequence: u64, width: u32, height: u32) -> VideoFrame {
    let y_len = width as usize * height as usize;
    let uv_len = y_len / 2;
    let mut bytes = vec![0; y_len + uv_len];
    for row in 0..height as usize {
        for column in 0..width as usize {
            bytes[row * width as usize + column] =
                ((row * 3 + column * 2 + sequence as usize * 7) % 220 + 16) as u8;
        }
    }
    bytes[y_len..].fill(128);
    let format = VideoFormat {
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
                offset: Some(y_len),
                row_stride: width as usize,
                rows: height as usize / 2,
            },
        ],
        colorimetry: Colorimetry::default(),
        bit_depth: 8,
    };
    VideoFrame::from_cpu(
        VideoFrameMetadata {
            sequence,
            timestamp_ns: sequence * 33_333_333,
            clock_domain: superiorteams_media_core::clock::TimestampClockDomain::Unknown,
            format,
        },
        Arc::<[u8]>::from(bytes),
    )
    .unwrap()
}

fn yuyv_frame(sequence: u64, width: u32, height: u32) -> VideoFrame {
    let mut bytes = vec![0; width as usize * height as usize * 2];
    for row in 0..height as usize {
        for column in 0..width as usize / 2 {
            let offset = row * width as usize * 2 + column * 4;
            bytes[offset] = ((row * 3 + column * 4 + sequence as usize * 9) % 220 + 16) as u8;
            bytes[offset + 1] = 96 + (column % 64) as u8;
            bytes[offset + 2] = ((row * 5 + column * 2 + sequence as usize * 11) % 220 + 16) as u8;
            bytes[offset + 3] = 160 - (column % 64) as u8;
        }
    }
    cpu_frame(
        sequence,
        width,
        height,
        PixelFormat::Yuyv,
        vec![VideoPlaneLayout {
            offset: Some(0),
            row_stride: width as usize * 2,
            rows: height as usize,
        }],
        bytes,
    )
}

fn bgra_frame(sequence: u64, width: u32, height: u32) -> VideoFrame {
    let mut bytes = vec![0; width as usize * height as usize * 4];
    for row in 0..height as usize {
        for column in 0..width as usize {
            let offset = row * width as usize * 4 + column * 4;
            bytes[offset] = (column * 3 % 256) as u8;
            bytes[offset + 1] = (row * 4 % 256) as u8;
            bytes[offset + 2] = ((row + column + sequence as usize * 17) % 256) as u8;
            bytes[offset + 3] = 255;
        }
    }
    cpu_frame(
        sequence,
        width,
        height,
        PixelFormat::Bgra8,
        vec![VideoPlaneLayout {
            offset: Some(0),
            row_stride: width as usize * 4,
            rows: height as usize,
        }],
        bytes,
    )
}

fn cpu_frame(
    sequence: u64,
    width: u32,
    height: u32,
    pixel_format: PixelFormat,
    planes: Vec<VideoPlaneLayout>,
    bytes: Vec<u8>,
) -> VideoFrame {
    VideoFrame::from_cpu(
        VideoFrameMetadata {
            sequence,
            timestamp_ns: sequence * 33_333_333,
            clock_domain: superiorteams_media_core::clock::TimestampClockDomain::Unknown,
            format: VideoFormat {
                pixel_format,
                width,
                height,
                planes,
                colorimetry: Colorimetry::default(),
                bit_depth: 8,
            },
        },
        Arc::<[u8]>::from(bytes),
    )
    .unwrap()
}

#[test]
fn public_video_service_encodes_and_decodes_h264_with_hardware_or_explicit_fallback() {
    let engine = NativeMediaEngine::for_host();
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
        .unwrap();
    let encoder_backend = encoder.backend();
    assert!(matches!(
        encoder_backend,
        LinuxVideoCodecBackend::OpenH264Software
            | LinuxVideoCodecBackend::FfmpegNvenc
            | LinuxVideoCodecBackend::FfmpegQsv
            | LinuxVideoCodecBackend::FfmpegVulkanVideo
            | LinuxVideoCodecBackend::FfmpegVaapi
    ));

    let input = [
        nv12_frame(0, 64, 48),
        yuyv_frame(1, 64, 48),
        bgra_frame(2, 64, 48),
    ];
    for frame in &input {
        engine
            .video()
            .submit_encoder_frame(&mut encoder, frame)
            .unwrap();
    }
    // Hardware encoders emit packets on a reader thread; finish drains the
    // process and publishes its final access unit before collecting packets.
    engine.video().finish_encoder(&mut encoder).unwrap();
    let packets: Vec<_> =
        std::iter::from_fn(|| engine.video().try_next_encoded_packet(&encoder)).collect();
    let encoder_metrics = encoder.metrics();
    assert_eq!(packets.len(), 3);
    assert_eq!(encoder_metrics.frames_submitted, 3);
    assert_eq!(encoder_metrics.frames_output, packets.len() as u64);
    assert_eq!(
        encoder_metrics.frames_submitted,
        encoder_metrics.frames_output
            + encoder_metrics.frames_skipped
            + encoder_metrics.frames_dropped,
        "each source frame must be emitted, skipped by rate control, or dropped by the bounded queue"
    );
    let stream_config = encoder
        .stream_config()
        .expect("SPS/PPS should be published");
    assert_eq!(stream_config.codec(), VideoCodec::H264);
    assert!(stream_config.parameter_set_count() >= 2);

    let mut decoder = engine
        .video()
        .open_decoder(LinuxVideoDecoderRequest {
            stream_config: Arc::clone(&stream_config),
            acceleration: HardwareAccelerationPolicy::PreferHardware,
            frame_queue_capacity: 8,
        })
        .unwrap();
    let decoder_backend = decoder.backend();

    let required_decoder = engine.video().open_decoder(LinuxVideoDecoderRequest {
        stream_config,
        acceleration: HardwareAccelerationPolicy::RequireHardware,
        frame_queue_capacity: 1,
    });
    match required_decoder {
        Ok(mut decoder) => {
            assert!(matches!(
                decoder.backend(),
                LinuxVideoCodecBackend::FfmpegNvdec
                    | LinuxVideoCodecBackend::FfmpegQsv
                    | LinuxVideoCodecBackend::FfmpegVulkanVideo
                    | LinuxVideoCodecBackend::FfmpegVaapi
            ));
            engine.video().finish_decoder(&mut decoder).unwrap();
        }
        Err(error) => assert!(
            error
                .to_string()
                .contains("no usable Linux H.264 hardware decoder")
        ),
    }
    for packet in &packets {
        engine
            .video()
            .submit_decoder_packet(&mut decoder, packet)
            .unwrap();
    }
    engine.video().finish_decoder(&mut decoder).unwrap();
    let frames: Vec<_> =
        std::iter::from_fn(|| engine.video().try_next_decoded_frame(&decoder)).collect();
    assert_eq!(frames.len(), 3);
    assert!(frames.iter().all(|frame| {
        frame.metadata().format.pixel_format == PixelFormat::Nv12
            && frame.metadata().format.width == 64
            && frame.metadata().format.height == 48
    }));
    match decoder_backend {
        LinuxVideoCodecBackend::OpenH264Software => assert!(
            decoder
                .hardware_fallback_reason()
                .is_some_and(|reason| reason.contains("hardware decoder"))
        ),
        LinuxVideoCodecBackend::FfmpegNvdec
        | LinuxVideoCodecBackend::FfmpegQsv
        | LinuxVideoCodecBackend::FfmpegVulkanVideo
        | LinuxVideoCodecBackend::FfmpegVaapi => {
            assert!(decoder.hardware_fallback_reason().is_none());
            assert!(decoder.metrics().hardware_input_bytes_written > 0);
        }
        LinuxVideoCodecBackend::FfmpegNvenc => panic!("NVENC is not a decoder backend"),
        LinuxVideoCodecBackend::FfmpegHevcSoftware => {
            panic!("HEVC software backend is not used for an H.264 stream")
        }
    }
    let decoder_metrics = decoder.metrics();
    assert_eq!(decoder_metrics.frames_output, 3);
    assert_eq!(decoder_metrics.frames_dropped, 0);

    engine.video().finish_encoder(&mut encoder).unwrap();
    engine.video().finish_decoder(&mut decoder).unwrap();
    let metrics = encoder.metrics();
    assert_eq!(metrics.frames_submitted, 3);
    assert_eq!(metrics.frames_output, 3);
    assert_eq!(metrics.frames_dropped, 0);
    assert!(metrics.source_bytes_read > 0);
    assert!(metrics.conversion_bytes_written > 0);
    assert!(metrics.encoded_packet_bytes_copied > 0);
    match encoder_backend {
        LinuxVideoCodecBackend::OpenH264Software => assert!(
            metrics
                .hardware_fallback_reason
                .as_deref()
                .is_some_and(|reason| reason.contains("hardware encoder"))
        ),
        LinuxVideoCodecBackend::FfmpegNvenc
        | LinuxVideoCodecBackend::FfmpegQsv
        | LinuxVideoCodecBackend::FfmpegVulkanVideo
        | LinuxVideoCodecBackend::FfmpegVaapi => {
            assert!(metrics.hardware_fallback_reason.is_none());
            assert!(metrics.hardware_input_bytes_written > 0);
        }
        LinuxVideoCodecBackend::FfmpegNvdec => panic!("NVDEC is not an encoder backend"),
        LinuxVideoCodecBackend::FfmpegHevcSoftware => {
            panic!("HEVC software backend is not used for an H.264 stream")
        }
    }
}

#[test]
fn linux_h264_encoder_fails_closed_when_hardware_is_required() {
    let engine = NativeMediaEngine::for_host();
    let config = VideoEncoderConfig::new(
        VideoCodec::H264,
        VideoCodecProfile::H264Baseline,
        64,
        48,
        30,
        1,
        250_000,
        10,
        HardwareAccelerationPolicy::RequireHardware,
    )
    .unwrap();
    let result = engine.video().open_encoder(LinuxVideoEncoderRequest {
        config,
        packet_queue_capacity: 4,
        max_packet_bytes: 1024 * 1024,
    });
    match result {
        Ok(mut encoder) => {
            assert!(matches!(
                encoder.backend(),
                LinuxVideoCodecBackend::FfmpegNvenc
                    | LinuxVideoCodecBackend::FfmpegQsv
                    | LinuxVideoCodecBackend::FfmpegVulkanVideo
                    | LinuxVideoCodecBackend::FfmpegVaapi
            ));
            engine.video().finish_encoder(&mut encoder).unwrap();
        }
        Err(error) => {
            let detail = error.to_string();
            assert!(detail.contains("hardware H.264 is required but unavailable"));
            assert!(detail.contains("no usable Linux H.264 hardware encoder"));
        }
    }
}
