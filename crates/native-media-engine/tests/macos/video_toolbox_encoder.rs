#![cfg(target_os = "macos")]

use std::time::{Duration, Instant};

use std::sync::Arc;
use superiorteams_media_core::codec::{
    HardwareAccelerationPolicy, VideoCodec, VideoCodecProfile, VideoEncoderConfig,
};
use superiorteams_media_core::frame::VideoFrame;
use superiorteams_media_platform::{
    MacCameraCapture, MacCameraCaptureError, MacCoreVideoPixelBuffer, MacMetalFrameImporter,
    MacVideoDecoder, MacVideoEncoder, discover_cameras,
};
#[path = "support.rs"]
mod support;

#[derive(Default)]
struct DecodedSequence {
    decoder: Option<MacVideoDecoder>,
    frames: u64,
    imported_to_metal: bool,
}

#[test]
#[ignore = "requires an authorized camera and H.264/HEVC support from VideoToolbox"]
fn avfoundation_frames_round_trip_through_h264_and_hevc_videotoolbox() {
    const CHILD_MARKER: &str = "SUPERIORTEAMS_CAMERA_VIDEOTOOLBOX_TEST_CHILD";
    if support::is_supervised_test_child(CHILD_MARKER) {
        run_camera_videotoolbox_assertions();
    } else {
        support::run_ignored_hardware_test_with_timeout(
            "avfoundation_frames_round_trip_through_h264_and_hevc_videotoolbox",
            CHILD_MARKER,
            Duration::from_secs(45),
        );
    }
}

fn run_camera_videotoolbox_assertions() {
    let camera = support::retry_device(
        "connected external AVFoundation camera",
        || {
            let mut cameras = discover_cameras()
                .map_err(|error| error.to_string())?
                .into_iter()
                .filter(|camera| {
                    camera.connected
                        && !camera.suspended
                        && !camera.in_use_by_another_application
                        && camera.external
                })
                .collect::<Vec<_>>();
            cameras.sort_by_key(|camera| camera.name.to_ascii_lowercase().contains("iriun"));
            cameras
                .into_iter()
                .next()
                .ok_or_else(|| "no free, connected external camera is available".to_owned())
        },
        |_| true,
    )
    .expect("connect and authorize an external camera; discovery retries for five seconds");
    eprintln!(
        "VideoToolbox roundtrip camera: {:?} ({:?})",
        camera.name, camera.unique_id
    );
    let (mut capture, first_frame) = support::retry_device_until_signal(
        "AVFoundation camera frame",
        support::SignalRetryPolicy::for_device(std::time::Duration::from_secs(1)),
        || MacCameraCapture::start_with_unique_id(camera.unique_id.clone(), 3),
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
    assert_eq!(
        first_frame
            .native_resource()
            .and_then(|resource| resource.device_identity()),
        Some(camera.unique_id.as_str()),
        "the VideoToolbox source frame must come from the selected external camera"
    );
    let metal_importer =
        MacMetalFrameImporter::new().expect("Metal should be available on this Mac");
    let camera_storage = first_frame
        .native_resource()
        .and_then(|resource| resource.as_any().downcast_ref::<MacCoreVideoPixelBuffer>())
        .expect("AVFoundation frame should retain Core Video storage");
    assert!(camera_storage.is_iosurface_backed());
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
        let width = first_frame.metadata().format.width;
        let height = first_frame.metadata().format.height;
        let config = VideoEncoderConfig::new(
            codec,
            profile,
            width,
            height,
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
        const FRAMES_PER_CODEC: usize = 24;
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut pending_frame = Some(first_frame);
        let mut submitted = 0;
        let mut decoded = DecodedSequence::default();
        while submitted < FRAMES_PER_CODEC {
            let frame = pending_frame.take().or_else(|| capture.try_next_frame());
            if let Some(frame) = frame {
                encoder.encode(&frame).unwrap_or_else(|error| {
                    panic!("VideoToolbox should encode {codec:?} frame {submitted}: {error}")
                });
                submitted += 1;
            } else {
                assert!(
                    Instant::now() < deadline,
                    "AVFoundation stopped producing frames during the {codec:?} sequence"
                );
                drain_encoded_packets(
                    &encoder,
                    &mut decoded,
                    &metal_importer,
                    width,
                    height,
                    codec,
                );
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
            drain_encoded_packets(
                &encoder,
                &mut decoded,
                &metal_importer,
                width,
                height,
                codec,
            );
        }
        let encoder_hardware = encoder.hardware_accelerated();
        encoder
            .finish()
            .expect("VideoToolbox should flush pending frames");
        drain_encoded_packets(
            &encoder,
            &mut decoded,
            &metal_importer,
            width,
            height,
            codec,
        );
        let mut decoder = decoded
            .decoder
            .take()
            .expect("VideoToolbox should emit a decodable packet");
        decoder.finish();

        let encoder_metrics = encoder.metrics();
        assert_eq!(encoder_metrics.frames_submitted, submitted as u64);
        assert_eq!(submitted, FRAMES_PER_CODEC);
        assert_eq!(encoder_metrics.frames_encoded, submitted as u64);
        assert_eq!(encoder_metrics.frames_dropped, 0);
        assert_eq!(encoder_metrics.callback_errors, 0);
        assert_eq!(encoder_metrics.last_callback_status, None);
        assert_eq!(
            encoder_metrics.queue.accepted,
            encoder_metrics.frames_encoded
        );
        assert_eq!(encoder_metrics.queue.full, 0);
        assert_eq!(encoder_metrics.queue.oversized, 0);
        assert!(encoder_metrics.native_packet_bytes_wrapped > 0);
        let decoder_metrics = decoder.metrics();
        let decoder_hardware = decoder.hardware_accelerated();
        assert_eq!(
            decoder_metrics.packets_submitted,
            encoder_metrics.frames_encoded
        );
        assert_eq!(decoder_metrics.frames_decoded, decoded.frames);
        assert_eq!(decoded.frames, encoder_metrics.frames_encoded);
        assert_eq!(decoder_metrics.frames_dropped, 0);
        assert_eq!(decoder_metrics.frames.dropped_oldest, 0);
        assert_eq!(decoder_metrics.callback_errors, 0);
        assert!(decoder_metrics.input_packet_bytes_wrapped > 0);
        assert!(
            decoded.imported_to_metal,
            "decoded frames should import into Metal"
        );
        eprintln!("{codec:?} encoder hardware: {encoder_hardware:?}; metrics: {encoder_metrics:?}");
        eprintln!("{codec:?} decoder hardware: {decoder_hardware:?}; metrics: {decoder_metrics:?}");
    }
    capture.stop().expect("camera capture should stop cleanly");
}

fn drain_encoded_packets(
    encoder: &MacVideoEncoder,
    decoded: &mut DecodedSequence,
    metal_importer: &MacMetalFrameImporter,
    width: u32,
    height: u32,
    codec: VideoCodec,
) {
    while let Some(packet) = encoder.try_next_packet() {
        assert!(packet.payload_len() > 0);
        assert!(packet.native_payload().is_some());
        if decoded.decoder.is_none() {
            let stream_config = encoder
                .stream_config()
                .expect("the first encoded sample should carry a CoreMedia format description");
            decoded.decoder = Some(
                MacVideoDecoder::new(
                    Arc::clone(&stream_config),
                    HardwareAccelerationPolicy::PreferHardware,
                    3,
                )
                .unwrap_or_else(|error| {
                    panic!("VideoToolbox should create a {codec:?} decoder: {error}")
                }),
            );
        }
        let decoder = decoded
            .decoder
            .as_mut()
            .expect("decoder was initialized above");
        decoder
            .decode(&packet)
            .unwrap_or_else(|error| panic!("VideoToolbox should decode {codec:?} packet: {error}"));
        while let Some(frame) = decoder.try_next_frame() {
            assert_eq!(frame.metadata().format.width, width);
            assert_eq!(frame.metadata().format.height, height);
            if !decoded.imported_to_metal {
                let imported = metal_importer
                    .import_frame(&frame)
                    .expect("decoded CoreVideo buffers should import into native Metal textures");
                assert!(
                    !imported.planes().is_empty(),
                    "decoded frame should expose one or more Metal planes"
                );
                decoded.imported_to_metal = true;
            }
            decoded.frames += 1;
        }
    }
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
