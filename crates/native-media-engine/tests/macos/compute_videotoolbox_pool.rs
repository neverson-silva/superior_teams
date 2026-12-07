#![cfg(target_os = "macos")]

use std::{
    rc::Rc,
    time::{Duration, Instant},
};

use superiorteams_media_core::{
    codec::{HardwareAccelerationPolicy, VideoCodec, VideoCodecProfile, VideoEncoderConfig},
    frame::{NativeResourceKind, PixelFormat},
};
use superiorteams_media_engine::{
    CameraAccess, MacVideoEncoderInputRoute, NativeMediaEngine,
    host::{
        MacCameraCaptureRequest, MacMetalCoreVideoOutputRequest, MacMetalYuvConversion,
        MacVideoEncoderRequest,
    },
};
#[path = "support.rs"]
mod support;

const FRAME_COUNT: usize = 6;
const CHILD_MARKER: &str = "SUPERIORTEAMS_COMPUTE_VIDEOTOOLBOX_POOL_CHILD";
const DIRECT_CHILD_MARKER: &str = "SUPERIORTEAMS_DIRECT_VIDEOTOOLBOX_CHILD";

#[test]
#[ignore = "requires an authorized NV12 camera and a hardware H.264 VideoToolbox encoder"]
fn camera_nv12_frames_encode_directly_without_pixel_conversion() {
    if support::is_supervised_test_child(DIRECT_CHILD_MARKER) {
        run_direct_encode_assertions();
    } else {
        support::run_ignored_hardware_test_with_timeout(
            "camera_nv12_frames_encode_directly_without_pixel_conversion",
            DIRECT_CHILD_MARKER,
            Duration::from_secs(30),
        );
    }
}

fn run_direct_encode_assertions() {
    let engine = NativeMediaEngine::for_host();
    let camera = support::retry_device(
        "AVFoundation camera inventory",
        || {
            let mut cameras = engine
                .devices()
                .discover_devices(CameraAccess)
                .map_err(|error| error.to_string())?;
            cameras.sort_by_key(|camera| {
                (
                    camera.name.to_ascii_lowercase().contains("iriun"),
                    !camera.external,
                )
            });
            cameras
                .into_iter()
                .find(|camera| {
                    camera.connected
                        && !camera.suspended
                        && !camera.name.to_ascii_lowercase().contains("iriun")
                })
                .ok_or_else(|| "no connected camera is currently available".to_owned())
        },
        |_| true,
    )
    .expect("connect or enable a camera; inventory retries for five seconds");
    eprintln!(
        "selected camera for direct VideoToolbox path: name={:?}; external={}",
        camera.name, camera.external
    );
    let camera_id = camera.unique_id;

    let (mut capture, first_frame) = support::retry_device_until_signal(
        "AVFoundation NV12 camera frame",
        support::SignalRetryPolicy::for_device(Duration::from_secs(1)),
        || {
            engine
                .camera()
                .start_capture(
                    "direct-nv12-to-videotoolbox",
                    MacCameraCaptureRequest::by_unique_id(camera_id.clone(), 4),
                )
                .map_err(|error| error.to_string())
        },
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
        |capture| capture.stop().map_err(|error| error.to_string()),
        |_| true,
    )
    .expect("authorize camera access and provide a connected NV12 camera");

    let metadata = first_frame.metadata();
    assert_eq!(metadata.format.pixel_format, PixelFormat::Nv12);
    assert_eq!(first_frame.cpu_bytes(), None);
    assert_eq!(
        first_frame.native_resource_kind(),
        Some(NativeResourceKind::GpuSurface)
    );
    let (width, height) = (metadata.format.width, metadata.format.height);
    let source_colorimetry = metadata.format.colorimetry;

    let config = VideoEncoderConfig::new(
        VideoCodec::H264,
        VideoCodecProfile::H264Main,
        width,
        height,
        30,
        1,
        4_000_000,
        60,
        HardwareAccelerationPolicy::RequireHardware,
    )
    .expect("camera dimensions should be valid for an H.264 session");
    let (request, route) = MacVideoEncoderRequest {
        config,
        packet_queue_capacity: 16,
        max_packet_bytes: 8 * 1024 * 1024,
    }
    .negotiate_native_input(&first_frame)
    .expect("the native NV12 frame should negotiate direct encoding");
    assert_eq!(route, MacVideoEncoderInputRoute::Direct);
    let mut pending_frame = Some(first_frame);
    let mut encoder = engine
        .video()
        .open_encoder(request)
        .expect("VideoToolbox should create a hardware H.264 encoder");
    assert_eq!(encoder.hardware_accelerated(), Some(true));

    let deadline = Instant::now() + Duration::from_secs(20);
    let mut submitted = 0;
    let mut encoded_packets = 0;
    let mut encoded_payload_bytes = 0_u64;
    while submitted < FRAME_COUNT {
        let frame = loop {
            if let Some(frame) = pending_frame.take().or_else(|| capture.try_next_frame()) {
                break frame;
            }
            assert!(
                Instant::now() < deadline,
                "camera did not produce {FRAME_COUNT} NV12 frames before the deadline"
            );
            std::thread::sleep(Duration::from_millis(8));
        };
        assert_eq!(frame.metadata().format.pixel_format, PixelFormat::Nv12);
        assert_eq!(frame.cpu_bytes(), None);
        assert_eq!(
            frame.native_resource_kind(),
            Some(NativeResourceKind::GpuSurface)
        );
        assert_eq!(
            (
                frame.metadata().format.width,
                frame.metadata().format.height
            ),
            (width, height)
        );
        engine
            .video()
            .submit_encoder_frame(&mut encoder, &frame)
            .expect("VideoToolbox should encode the retained camera CVPixelBuffer directly");
        submitted += 1;
        while let Some(packet) = engine.video().try_next_encoded_packet(&encoder) {
            assert!(packet.payload_len() > 0);
            assert!(packet.native_payload().is_some());
            encoded_payload_bytes = encoded_payload_bytes
                .saturating_add(u64::try_from(packet.payload_len()).unwrap_or(u64::MAX));
            encoded_packets += 1;
        }
    }

    capture.stop().expect("camera capture should stop cleanly");
    engine
        .video()
        .finish_encoder(&mut encoder)
        .expect("VideoToolbox should finish and emit pending samples");
    while let Some(packet) = engine.video().try_next_encoded_packet(&encoder) {
        assert!(packet.payload_len() > 0);
        assert!(packet.native_payload().is_some());
        encoded_payload_bytes = encoded_payload_bytes
            .saturating_add(u64::try_from(packet.payload_len()).unwrap_or(u64::MAX));
        encoded_packets += 1;
    }

    let metrics = encoder.metrics();
    assert_eq!(metrics.frames_submitted, FRAME_COUNT as u64);
    assert_eq!(metrics.frames_encoded, FRAME_COUNT as u64);
    assert_eq!(metrics.frames_dropped, 0);
    assert_eq!(metrics.callback_errors, 0);
    assert_eq!(metrics.native_packet_bytes_wrapped, encoded_payload_bytes);
    assert!(metrics.native_packet_bytes_wrapped > 0);
    assert_eq!(encoded_packets, FRAME_COUNT);
    eprintln!(
        "Mac direct camera→VideoToolbox evidence: input=NV12 {width}x{height}; frames={FRAME_COUNT}; hardware={:?}; native packets={encoded_packets}; native packet bytes wrapped={}; source-colorimetry={source_colorimetry:?}",
        encoder.hardware_accelerated(),
        metrics.native_packet_bytes_wrapped,
    );
}

#[test]
#[ignore = "requires an authorized camera and a hardware H.264 VideoToolbox encoder"]
fn camera_frames_compute_into_videotoolbox_pool_and_encode_without_cpu_readback() {
    if support::is_supervised_test_child(CHILD_MARKER) {
        run_native_pipeline_assertions();
    } else {
        support::run_ignored_hardware_test_with_timeout(
            "camera_frames_compute_into_videotoolbox_pool_and_encode_without_cpu_readback",
            CHILD_MARKER,
            Duration::from_secs(30),
        );
    }
}

fn run_native_pipeline_assertions() {
    // Compose through the public engine facade and application services. The
    // test reaches into the host namespace only for macOS-native request types.
    let engine = NativeMediaEngine::for_host();
    let camera = support::retry_device(
        "AVFoundation camera inventory",
        || {
            let mut cameras = engine
                .devices()
                .discover_devices(CameraAccess)
                .map_err(|error| error.to_string())?;
            cameras.sort_by_key(|camera| {
                (
                    camera.name.to_ascii_lowercase().contains("iriun"),
                    !camera.external,
                )
            });
            cameras
                .into_iter()
                .find(|camera| {
                    camera.connected
                        && !camera.suspended
                        && !camera.name.to_ascii_lowercase().contains("iriun")
                })
                .ok_or_else(|| "no connected camera is currently available".to_owned())
        },
        |_| true,
    )
    .expect("connect or enable a camera; inventory retries for five seconds");
    eprintln!(
        "selected camera for Metal→VideoToolbox pool path: name={:?}; external={}",
        camera.name, camera.external
    );
    let camera_id = camera.unique_id;

    let (mut capture, first_frame) = support::retry_device_until_signal(
        "AVFoundation camera frame",
        support::SignalRetryPolicy::for_device(Duration::from_secs(1)),
        || {
            engine
                .camera()
                .start_capture(
                    "metal-to-videotoolbox-zero-readback",
                    MacCameraCaptureRequest::by_unique_id(camera_id.clone(), 4),
                )
                .map_err(|error| error.to_string())
        },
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
        |capture| capture.stop().map_err(|error| error.to_string()),
        |_| true,
    )
    .expect("authorize camera access and provide a connected camera");

    let format = &first_frame.metadata().format;
    assert!(
        matches!(
            format.pixel_format,
            PixelFormat::Nv12 | PixelFormat::P010 | PixelFormat::Yuyv
        ),
        "the direct Metal-to-CoreVideo path currently accepts NV12, P010, or YUYV; got {:?}",
        format.pixel_format
    );
    let (width, height) = (format.width, format.height);
    let source_pixel_format = format.pixel_format;
    let source_colorimetry = format.colorimetry;

    let config = VideoEncoderConfig::new(
        VideoCodec::H264,
        VideoCodecProfile::H264Main,
        width,
        height,
        30,
        1,
        4_000_000,
        60,
        HardwareAccelerationPolicy::RequireHardware,
    )
    .expect("camera dimensions should be valid for an H.264 session")
    .with_input_pixel_format(PixelFormat::Bgra8);
    let (request, route) = MacVideoEncoderRequest {
        config,
        packet_queue_capacity: 16,
        max_packet_bytes: 8 * 1024 * 1024,
    }
    .negotiate_native_input(&first_frame)
    .expect("a requested BGRA input should negotiate Metal conversion");
    assert_eq!(route, MacVideoEncoderInputRoute::MetalBgraRequested);
    let mut encoder = engine
        .video()
        .open_encoder(request)
        .expect("VideoToolbox should create a hardware H.264 encoder");
    assert_eq!(encoder.hardware_accelerated(), Some(true));

    // This is the encoder session's own source pool: Metal writes the compute
    // result into the exact IOSurface-backed buffer handed to VideoToolbox.
    let output_pool = Rc::new(
        engine
            .video()
            .create_encoder_frame_pool(&encoder, 8)
            .expect("VideoToolbox should expose its prepared Core Video source pool"),
    );
    let importer = engine
        .video()
        .open_frame_importer()
        .expect("Metal importer should initialize");
    let processor = engine
        .video()
        .open_processor()
        .expect("Metal compute processor should initialize");

    let mut pending_frame = Some(first_frame);
    let mut submitted = 0;
    let mut encoded_packets = 0;
    let mut encoded_payload_bytes = 0_u64;
    let deadline = Instant::now() + Duration::from_secs(20);
    while submitted < FRAME_COUNT {
        let frame = loop {
            if let Some(frame) = pending_frame.take().or_else(|| capture.try_next_frame()) {
                break frame;
            }
            assert!(
                Instant::now() < deadline,
                "camera did not produce {FRAME_COUNT} frames before the deadline"
            );
            std::thread::sleep(Duration::from_millis(8));
        };

        assert_eq!(
            frame.native_resource_kind(),
            Some(NativeResourceKind::GpuSurface)
        );
        let conversion = MacMetalYuvConversion::resolve_colorimetry(source_colorimetry).conversion;
        let imported = engine
            .video()
            .import_native_frame(&importer, &frame)
            .expect("camera IOSurface should import into Metal without CPU mapping");
        let submission = engine
            .video()
            .submit_processing(
                &processor,
                MacMetalCoreVideoOutputRequest {
                    frame: imported,
                    conversion,
                    output_pool: Rc::clone(&output_pool),
                },
            )
            .expect("Metal compute should target the VideoToolbox source pool");
        let gpu_output = submission
            .wait()
            .expect("Metal command buffer should complete successfully");
        let encoded_input = gpu_output
            .into_video_frame()
            .expect("compute output should retain its native Core Video frame");
        assert_eq!(
            encoded_input.cpu_bytes(),
            None,
            "pipeline must not read pixels back to CPU"
        );
        assert_eq!(
            encoded_input.native_resource_kind(),
            Some(NativeResourceKind::GpuSurface),
            "VideoToolbox input should remain a native GPU surface"
        );
        assert_eq!(
            encoded_input.metadata().format.pixel_format,
            PixelFormat::Bgra8
        );
        assert_eq!(
            (
                encoded_input.metadata().format.width,
                encoded_input.metadata().format.height
            ),
            (width, height)
        );
        engine
            .video()
            .submit_encoder_frame(&mut encoder, &encoded_input)
            .expect("VideoToolbox should accept the GPU-written IOSurface directly");
        submitted += 1;
        while let Some(packet) = engine.video().try_next_encoded_packet(&encoder) {
            assert!(packet.payload_len() > 0);
            assert!(packet.native_payload().is_some());
            encoded_payload_bytes = encoded_payload_bytes
                .saturating_add(u64::try_from(packet.payload_len()).unwrap_or(u64::MAX));
            encoded_packets += 1;
        }
    }

    capture.stop().expect("camera capture should stop cleanly");
    engine
        .video()
        .finish_encoder(&mut encoder)
        .expect("VideoToolbox should finish and emit all pending samples");

    while let Some(packet) = engine.video().try_next_encoded_packet(&encoder) {
        assert!(packet.payload_len() > 0);
        assert!(packet.native_payload().is_some());
        encoded_payload_bytes = encoded_payload_bytes
            .saturating_add(u64::try_from(packet.payload_len()).unwrap_or(u64::MAX));
        encoded_packets += 1;
    }
    let encoder_metrics = encoder.metrics();
    let processor_metrics = processor.metrics();
    assert_eq!(encoder_metrics.frames_submitted, FRAME_COUNT as u64);
    assert_eq!(encoder_metrics.frames_encoded, FRAME_COUNT as u64);
    assert_eq!(encoder_metrics.frames_dropped, 0);
    assert_eq!(encoder_metrics.callback_errors, 0);
    assert_eq!(
        encoder_metrics.native_packet_bytes_wrapped,
        encoded_payload_bytes
    );
    assert!(encoder_metrics.native_packet_bytes_wrapped > 0);
    assert_eq!(encoded_packets, FRAME_COUNT);
    assert_eq!(
        processor_metrics.compute_dispatches_encoded,
        FRAME_COUNT as u64
    );
    assert_eq!(processor_metrics.frames_in_flight, 0);
    assert_eq!(processor_metrics.frames_retired, FRAME_COUNT as u64);
    eprintln!(
        "Mac GPU→VideoToolbox evidence: input={:?} {width}x{height}; frames={FRAME_COUNT}; hardware={:?}; encoded native packets={encoded_packets}; native packet bytes wrapped={}; Metal metrics={processor_metrics:?}",
        source_pixel_format,
        encoder.hardware_accelerated(),
        encoder_metrics.native_packet_bytes_wrapped,
    );
}
