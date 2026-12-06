#![cfg(target_os = "windows")]

use std::sync::Arc;

use superiorteams_media_core::frame::{
    Colorimetry, PixelFormat, VideoFormat, VideoFrame, VideoFrameMetadata, VideoPlaneLayout,
};
use superiorteams_media_engine::MediaEngine;
use superiorteams_media_platform::{
    MediaFoundationCodecConfig, MediaFoundationCodecDirection, MediaFoundationCodecOutput,
    MediaFoundationCodecPolicy, MediaFoundationCodecSession, MediaFoundationCodecType,
    MediaFoundationEncodedPacket,
};

#[test]
fn synchronous_software_h264_mft_encodes_and_decodes_nv12_samples() {
    const WIDTH: u32 = 64;
    const HEIGHT: u32 = 64;
    const FRAME_COUNT: u64 = 6;

    let mut encoder_config = MediaFoundationCodecConfig::new(
        MediaFoundationCodecType::H264,
        MediaFoundationCodecDirection::Encode,
        WIDTH,
        HEIGHT,
    );
    encoder_config.policy = MediaFoundationCodecPolicy::SoftwareOnly;
    encoder_config.average_bitrate = 250_000;
    encoder_config.output_queue_capacity = 16;
    let mut encoder = MediaEngine::for_host()
        .video()
        .open_encoder((encoder_config, None))
        .expect("activate H.264 MFT");
    assert!(!encoder.selection().hardware);
    assert!(!encoder.selection().asynchronous);

    for sequence in 0..FRAME_COUNT {
        let frame = nv12_frame(sequence);
        assert!(
            encoder
                .submit_video_frame(&frame)
                .expect("submit synthetic NV12 frame")
        );
    }
    encoder.finish().expect("drain H.264 encoder");
    let encoded = collect_encoded(&mut encoder);
    assert!(encoder.metrics().drained);
    assert_eq!(encoder.metrics().input_samples, FRAME_COUNT);
    assert!(!encoded.is_empty(), "H.264 MFT returned no encoded samples");
    assert!(encoded.iter().all(|packet| !packet.data.is_empty()));

    let mut decoder_config = MediaFoundationCodecConfig::new(
        MediaFoundationCodecType::H264,
        MediaFoundationCodecDirection::Decode,
        WIDTH,
        HEIGHT,
    );
    decoder_config.policy = MediaFoundationCodecPolicy::SoftwareOnly;
    decoder_config.output_queue_capacity = 16;
    let mut decoder = MediaEngine::for_host()
        .video()
        .open_decoder((decoder_config, None))
        .expect("activate H.264 decoder");
    assert!(!decoder.selection().hardware);
    assert!(!decoder.selection().asynchronous);

    for packet in &encoded {
        decoder
            .submit_encoded_packet(packet)
            .expect("submit encoded H.264 packet");
    }
    decoder.finish().expect("drain H.264 decoder");
    let decoded = collect_decoded(&mut decoder);
    assert!(decoder.metrics().drained);
    assert_eq!(
        decoded.len(),
        FRAME_COUNT as usize,
        "H.264 MFT did not return one decoded frame per input frame"
    );
    assert_eq!(decoder.metrics().output_samples, FRAME_COUNT);
    assert!(decoded.iter().all(|frame| {
        frame.metadata().format.width == WIDTH
            && frame.metadata().format.height == HEIGHT
            && frame.metadata().format.pixel_format == PixelFormat::Nv12
    }));
}

fn nv12_frame(sequence: u64) -> VideoFrame {
    let width = 64_usize;
    let height = 64_usize;
    let luma_len = width * height;
    let mut bytes = vec![72_u8.saturating_add((sequence * 11) as u8); luma_len];
    bytes.resize(luma_len + luma_len / 2, 128);
    let metadata = VideoFrameMetadata {
        sequence,
        timestamp_ns: sequence * 33_333_333,
        clock_domain: superiorteams_media_core::clock::TimestampClockDomain::Unknown,
        format: VideoFormat {
            pixel_format: PixelFormat::Nv12,
            width: width as u32,
            height: height as u32,
            planes: vec![
                VideoPlaneLayout {
                    offset: Some(0),
                    row_stride: width,
                    rows: height,
                },
                VideoPlaneLayout {
                    offset: Some(luma_len),
                    row_stride: width,
                    rows: height / 2,
                },
            ],
            colorimetry: Colorimetry::default(),
            bit_depth: 8,
        },
    };
    VideoFrame::from_cpu(metadata, Arc::from(bytes.into_boxed_slice()))
        .expect("valid synthetic NV12 frame")
}

fn collect_encoded(session: &mut MediaFoundationCodecSession) -> Vec<MediaFoundationEncodedPacket> {
    let mut packets = Vec::new();
    while let Some(output) = session.try_next_output().expect("poll encoder output") {
        if let MediaFoundationCodecOutput::Encoded(packet) = output {
            packets.push(packet);
        }
    }
    packets
}

fn collect_decoded(session: &mut MediaFoundationCodecSession) -> Vec<VideoFrame> {
    let mut frames = Vec::new();
    while let Some(output) = session.try_next_output().expect("poll decoder output") {
        if let MediaFoundationCodecOutput::Decoded(frame) = output {
            frames.push(frame);
        }
    }
    frames
}
