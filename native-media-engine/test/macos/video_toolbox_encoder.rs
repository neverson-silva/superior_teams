#![cfg(target_os = "macos")]

use std::time::{Duration, Instant};

use std::sync::Arc;
use superiorteams_media_core::codec::{
    HardwareAccelerationPolicy, VideoCodec, VideoCodecProfile, VideoEncoderConfig,
};
use superiorteams_media_core::frame::VideoFrame;
use superiorteams_media_platform::{
    MacCameraCapture, MacCameraCaptureError, MacMetalFrameImporter, MacVideoDecoder,
    MacVideoEncoder,
};
#[path = "support.rs"]
mod support;

#[test]
#[ignore = "requires an authorized camera and H.264/HEVC support from VideoToolbox"]
fn avfoundation_frames_round_trip_through_h264_and_hevc_videotoolbox() {
    const CHILD_MARKER: &str = "SUPERIORTEAMS_CAMERA_VIDEOTOOLBOX_TEST_CHILD";
    if support::is_supervised_test_child(CHILD_MARKER) {
        run_camera_videotoolbox_assertions();
    } else {
        support::run_ignored_hardware_test(
            "avfoundation_frames_round_trip_through_h264_and_hevc_videotoolbox",
            CHILD_MARKER,
        );
    }
}

fn run_camera_videotoolbox_assertions() {
    let (mut capture, first_frame) = support::retry_device_until_signal(
        "AVFoundation camera frame",
        support::SignalRetryPolicy::for_device(std::time::Duration::from_secs(1)),
        || MacCameraCapture::start(0, 3),
        |capture, timeout| {
            let deadline = Instant::now() + timeout;
            loop {
                if let Some(frame) = capture.try_next_frame() {
                    return Some(frame);
                }
                if Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        },
        MacCameraCapture::stop,
        |error| {
            !matches!(
                error,
                MacCameraCaptureError::Queue(_)
                    | MacCameraCaptureError::CameraPermission(_)
                    | MacCameraCaptureError::EmptyDeviceId
            )
        },
    )
    .expect("grant camera permission and connect a camera; startup and first-frame acquisition retry for five seconds");
    let metal_importer =
        MacMetalFrameImporter::new().expect("Metal should be available on this Mac");
    let mut initial_frame = Some(first_frame);
    for (codec, profile) in [
        (VideoCodec::H264, VideoCodecProfile::H264Main),
        (VideoCodec::Hevc, VideoCodecProfile::HevcMain),
    ] {
        let first_frame = if codec == VideoCodec::H264 {
            initial_frame
                .take()
                .expect("the first camera frame should be used for H.264")
        } else {
            next_frame(&capture, Duration::from_secs(8))
        };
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
