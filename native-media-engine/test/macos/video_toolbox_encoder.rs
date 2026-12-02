#![cfg(target_os = "macos")]

use std::time::{Duration, Instant};

use std::sync::Arc;
use superiorteams_media_core::codec::{
    HardwareAccelerationPolicy, VideoCodec, VideoCodecProfile, VideoEncoderConfig,
};
use superiorteams_media_core::frame::VideoFrame;
use superiorteams_media_platform::{
    MacCameraCapture, MacMetalFrameImporter, MacVideoDecoder, MacVideoEncoder,
};

#[test]
#[ignore = "requires an authorized camera and H.264/HEVC support from VideoToolbox"]
fn avfoundation_frames_round_trip_through_h264_and_hevc_videotoolbox() {
    let mut capture = MacCameraCapture::start(0, 3)
        .expect("grant camera access in System Settings and connect a camera first");
    let metal_importer =
        MacMetalFrameImporter::new().expect("Metal should be available on this Mac");
    for (codec, profile) in [
        (VideoCodec::H264, VideoCodecProfile::H264Main),
        (VideoCodec::Hevc, VideoCodecProfile::HevcMain),
    ] {
        let first_frame = next_frame(&capture, Duration::from_secs(8));
        let format = &first_frame.metadata().format;
        let config = VideoEncoderConfig::new(
            codec,
            profile,
            format.width,
            format.height,
            30,
            1,
            4_000_000,
            60,
            HardwareAccelerationPolicy::PreferHardware,
        )
        .unwrap();
        let mut encoder =
            MacVideoEncoder::new(config, 8, 8 * 1024 * 1024).unwrap_or_else(|error| {
                panic!("VideoToolbox should create a bounded {codec:?} session: {error}")
            });
        encoder.encode(&first_frame).unwrap();

        let deadline = Instant::now() + Duration::from_secs(8);
        let mut submitted = 1;
        let first_packet = loop {
            if let Some(packet) = encoder.try_next_packet() {
                break packet;
            }
            assert!(
                Instant::now() < deadline,
                "VideoToolbox emitted no {codec:?} packets"
            );
            if let Some(frame) = capture.try_next_frame() {
                encoder.encode(&frame).unwrap();
                submitted += 1;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let stream_config = encoder
            .stream_config()
            .expect("the first encoded sample should carry a CoreMedia format description");
        let encoder_hardware = encoder.hardware_accelerated();
        encoder
            .finish()
            .expect("VideoToolbox should flush pending frames");
        while encoder.try_next_packet().is_some() {}

        let mut decoder = MacVideoDecoder::new(
            Arc::clone(&stream_config),
            HardwareAccelerationPolicy::PreferHardware,
            3,
        )
        .unwrap_or_else(|error| panic!("VideoToolbox should create a {codec:?} decoder: {error}"));
        decoder.decode(&first_packet).unwrap_or_else(|error| {
            panic!("VideoToolbox should decode the first {codec:?} packet: {error}")
        });
        let decoded_frame = decoder
            .try_next_frame()
            .expect("synchronous decoding should return a native frame");
        assert_eq!(decoded_frame.metadata().format.width, format.width);
        assert_eq!(decoded_frame.metadata().format.height, format.height);
        let imported = metal_importer
            .import_frame(&decoded_frame)
            .expect("decoded CoreVideo buffers should import into native Metal textures");
        assert!(
            !imported.planes().is_empty(),
            "decoded frame should expose one or more Metal planes"
        );
        decoder.finish();

        let encoder_metrics = encoder.metrics();
        assert_eq!(encoder_metrics.frames_submitted, submitted);
        assert!(encoder_metrics.frames_encoded > 0);
        assert_eq!(encoder_metrics.callback_errors, 0);
        assert_eq!(encoder_metrics.last_callback_status, None);
        assert!(encoder_metrics.bytes_copied_from_core_media > 0);
        let decoder_metrics = decoder.metrics();
        let decoder_hardware = decoder.hardware_accelerated();
        assert_eq!(decoder_metrics.packets_submitted, 1);
        assert_eq!(decoder_metrics.frames_decoded, 1);
        assert_eq!(decoder_metrics.callback_errors, 0);
        assert!(decoder_metrics.bytes_copied_into_core_media > 0);
        assert_eq!(decoded_frame.metadata().format.width, stream_config.width());
        eprintln!("{codec:?} encoder hardware: {encoder_hardware:?}; metrics: {encoder_metrics:?}");
        eprintln!("{codec:?} decoder hardware: {decoder_hardware:?}; metrics: {decoder_metrics:?}");
    }
    capture.stop().expect("camera capture should stop cleanly");
}

fn next_frame(capture: &MacCameraCapture, timeout: Duration) -> VideoFrame {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(frame) = capture.try_next_frame() {
            return frame;
        }
        assert!(Instant::now() < deadline, "AVFoundation produced no frames");
        std::thread::sleep(Duration::from_millis(10));
    }
}
