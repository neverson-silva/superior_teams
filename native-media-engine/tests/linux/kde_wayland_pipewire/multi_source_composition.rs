#![cfg(target_os = "linux")]

use std::{
    thread,
    time::{Duration, Instant},
};

use superiorteams_media_core::codec::{
    HardwareAccelerationPolicy, VideoCodec, VideoCodecProfile, VideoEncoderConfig,
};
use superiorteams_media_engine::{
    LinuxPortalScreenCaptureRequest, LinuxPortalSourceSelection, LinuxVideoCodecBackend,
    LinuxVideoDecoderRequest, LinuxVideoEncoderRequest, LinuxVulkanCompositionRect,
    LinuxVulkanCompositionTile, LinuxVulkanVideoProcessRequest, MediaEngine,
    core::{clock::TimestampClockDomain, frame::PixelFormat},
    start_portal_screen_capture,
};
use superiorteams_media_platform::{LinuxV4l2Capture, LinuxVulkanDmaBufImporter};

const MAX_LIVE_COMPOSITION_SKEW_NS: u64 = 200_000_000;

#[test]
#[ignore = "requires KDE ScreenCast selection, PipeWire, a V4L2 camera, and a hardware Vulkan adapter"]
fn vulkan_composes_a_live_portal_window_and_v4l2_camera_frame() {
    let device = std::env::var("SUPERIORTEAMS_V4L2_TEST_DEVICE")
        .unwrap_or_else(|_| "/dev/video0".to_owned());
    let mut screen = start_portal_screen_capture(LinuxPortalScreenCaptureRequest {
        selection: LinuxPortalSourceSelection::Window,
    })
    .expect("select a moving Firefox window in the KDE ScreenCast picker");
    let mut camera = LinuxV4l2Capture::start(&device, 8)
        .unwrap_or_else(|error| panic!("could not start V4L2 camera {device}: {error}"));
    let mut latest_camera_frame: Option<superiorteams_media_engine::core::frame::VideoFrame> = None;
    let mut latest_screen_frame: Option<superiorteams_media_engine::core::frame::VideoFrame> = None;
    let capture_started = Instant::now();
    let capture_deadline = capture_started + Duration::from_secs(5);
    while Instant::now() < capture_deadline {
        drain_camera_frames(&camera, &mut latest_camera_frame);
        loop {
            let frame = screen
                .try_next_screen_frame()
                .expect("active Portal session should remain readable");
            let Some(frame) = frame else { break };
            if latest_screen_frame.as_ref().is_none_or(|current| {
                frame.metadata().timestamp_ns > current.metadata().timestamp_ns
            }) {
                latest_screen_frame = Some(frame);
            }
        }
        if capture_started.elapsed() >= Duration::from_millis(500)
            && let (Some(camera_frame), Some(screen_frame)) =
                (&latest_camera_frame, &latest_screen_frame)
            && camera_frame
                .metadata()
                .timestamp_ns
                .abs_diff(screen_frame.metadata().timestamp_ns)
                <= MAX_LIVE_COMPOSITION_SKEW_NS
        {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    drain_camera_frames(&camera, &mut latest_camera_frame);
    let screen_metrics = screen.metrics();
    assert!(screen_metrics.frames_received > 0);
    let screen_frame = latest_screen_frame.expect("Portal should deliver a window frame");
    let camera_frame = latest_camera_frame.expect("V4L2 should deliver a camera frame");

    assert_eq!(
        screen_frame.metadata().format.pixel_format,
        PixelFormat::Bgra8
    );
    assert_eq!(
        camera_frame.metadata().format.pixel_format,
        PixelFormat::Yuyv
    );
    assert_eq!(
        screen_frame.metadata().clock_domain,
        TimestampClockDomain::SystemMonotonic
    );
    assert_eq!(
        camera_frame.metadata().clock_domain,
        TimestampClockDomain::SystemMonotonic
    );
    println!(
        "source_colorimetry portal={:?} camera={:?}",
        screen_frame.metadata().format.colorimetry,
        camera_frame.metadata().format.colorimetry,
    );
    println!(
        "source_clocks portal_timestamp_ns={} portal_frames={} portal_graph_clock_frames={} portal_host_fallback_frames={} camera_timestamp_ns={} camera_sequence={} camera_metrics={:?}",
        screen_frame.metadata().timestamp_ns,
        screen_metrics.frames_received,
        screen_metrics.timestamp_pipewire_clock_buffers,
        screen_metrics.timestamp_host_monotonic_fallback_buffers,
        camera_frame.metadata().timestamp_ns,
        camera_frame.metadata().sequence,
        camera.metrics(),
    );

    let engine = MediaEngine::for_host();
    let importer = LinuxVulkanDmaBufImporter::default();
    let processor = engine
        .video()
        .open_processor()
        .expect("Vulkan video processor should initialize");
    let camera_nv12 = engine
        .video()
        .submit_native_processing(&importer, &camera_frame)
        .expect("camera DMA-BUF should convert to NV12 through Vulkan");
    assert_eq!(
        camera_nv12.frame.metadata().format.pixel_format,
        PixelFormat::Nv12
    );
    assert_eq!(camera_nv12.metrics.source_bytes_read, 0);
    assert_eq!(camera_nv12.metrics.row_pack_bytes_copied, 0);
    assert_eq!(camera_nv12.metrics.upload_bytes, 0);
    assert!(camera_nv12.metrics.dma_buf_source_bytes_read > 0);
    assert!(camera_nv12.metrics.native_output);
    assert_eq!(camera_nv12.metrics.readback_bytes, 0);
    let screen_nv12 = engine
        .video()
        .submit_processing(
            &processor,
            LinuxVulkanVideoProcessRequest {
                frame: screen_frame,
            },
        )
        .expect("Portal BGRA window frame should convert to NV12 through Vulkan");
    assert_eq!(
        screen_nv12.frame.metadata().format.pixel_format,
        PixelFormat::Nv12
    );
    if screen_nv12.metrics.host_pointer_source_bytes_read > 0 {
        assert_eq!(screen_nv12.metrics.upload_bytes, 0);
        assert_eq!(screen_nv12.metrics.readback_bytes, 0);
    } else {
        assert!(
            screen_nv12.metrics.upload_bytes > 0 || screen_nv12.metrics.readback_bytes > 0,
            "BGRA source must use host-pointer import, measured upload, or a measured fallback readback"
        );
    }
    if screen_nv12.metrics.native_output {
        assert_eq!(screen_nv12.metrics.readback_bytes, 0);
    } else {
        assert!(screen_nv12.metrics.readback_bytes > 0);
    }
    let native_composition_expected =
        camera_nv12.metrics.native_output && screen_nv12.metrics.native_output;

    let skew_ns = camera_nv12
        .frame
        .metadata()
        .timestamp_ns
        .abs_diff(screen_nv12.frame.metadata().timestamp_ns);
    let composition = processor
        .compose_video_with_max_timestamp_skew(
            640,
            360,
            vec![
                LinuxVulkanCompositionTile {
                    frame: camera_nv12.frame.clone(),
                    destination: LinuxVulkanCompositionRect {
                        x: 0,
                        y: 0,
                        width: 320,
                        height: 360,
                    },
                },
                LinuxVulkanCompositionTile {
                    frame: screen_nv12.frame.clone(),
                    destination: LinuxVulkanCompositionRect {
                        x: 320,
                        y: 0,
                        width: 320,
                        height: 360,
                    },
                },
            ],
            MAX_LIVE_COMPOSITION_SKEW_NS,
        )
        .unwrap_or_else(|error| {
            panic!("Vulkan should compose the two live sources (skew={skew_ns} ns): {error}")
        });

    assert_eq!(composition.metrics.tiles_composed, 2);
    assert_eq!(composition.metrics.timestamp_skew_ns, skew_ns);
    assert!(composition.metrics.timestamp_skew_ns <= MAX_LIVE_COMPOSITION_SKEW_NS);
    if native_composition_expected {
        assert_eq!(composition.metrics.source_bytes_read, 0);
        assert_eq!(composition.metrics.row_pack_bytes_copied, 0);
        assert_eq!(composition.metrics.upload_bytes, 0);
        assert!(composition.metrics.native_source_bytes_read > 0);
        assert!(composition.metrics.native_output);
        assert_eq!(composition.metrics.readback_bytes, 0);
    } else {
        assert!(
            composition.metrics.upload_bytes > 0 || composition.metrics.readback_bytes > 0,
            "the WGPU composition fallback must report its transfers"
        );
        assert!(!composition.metrics.native_output);
    }
    assert_eq!(
        composition.frame.metadata().format.pixel_format,
        PixelFormat::Bgra8
    );
    let validation_readback = composition.metrics.native_output.then(|| {
        importer
            .readback_video_frame(&composition.frame)
            .expect("test explicitly reads the GPU composition for pixel validation")
    });
    let pixels = validation_readback
        .as_ref()
        .and_then(|frame| frame.cpu_bytes())
        .or_else(|| composition.frame.cpu_bytes())
        .expect("composition output should be CPU-backed or explicitly read back for validation");
    assert_eq!(pixels.len(), 640 * 360 * 4);
    assert_eq!(pixels[3], 255);
    assert_eq!(pixels[(320 * 4) + 3], 255);

    let encoded_input = if composition.frame.native_resource().is_some() {
        engine
            .video()
            .submit_native_processing(&importer, &composition.frame)
            .expect("native composition should convert to NV12 through Vulkan")
    } else {
        engine
            .video()
            .submit_processing(
                &processor,
                LinuxVulkanVideoProcessRequest {
                    frame: composition.frame.clone(),
                },
            )
            .expect("CPU fallback composition should upload and convert through Vulkan")
    };
    assert_eq!(
        encoded_input.frame.metadata().format.pixel_format,
        PixelFormat::Nv12
    );
    if native_composition_expected {
        assert_eq!(encoded_input.metrics.source_bytes_read, 0);
        assert!(encoded_input.metrics.dma_buf_source_bytes_read > 0);
        assert_eq!(encoded_input.metrics.row_pack_bytes_copied, 0);
        assert_eq!(encoded_input.metrics.upload_bytes, 0);
        assert_eq!(encoded_input.metrics.readback_bytes, 0);
        assert!(encoded_input.metrics.native_output);
    }
    let config = VideoEncoderConfig::new(
        VideoCodec::H264,
        VideoCodecProfile::H264Baseline,
        640,
        360,
        30,
        1,
        2_500_000,
        30,
        HardwareAccelerationPolicy::PreferHardware,
    )
    .expect("640x360 should form a valid H.264 configuration");
    let mut encoder = engine
        .video()
        .open_encoder(LinuxVideoEncoderRequest {
            config,
            packet_queue_capacity: 64,
            max_packet_bytes: 4 * 1024 * 1024,
        })
        .expect("hardware H.264 or explicit software fallback should open");
    engine
        .video()
        .submit_encoder_frame(&mut encoder, &encoded_input.frame)
        .expect("composed frame should enter the H.264 encoder");
    engine.video().finish_encoder(&mut encoder).unwrap();
    let packets: Vec<_> =
        std::iter::from_fn(|| engine.video().try_next_encoded_packet(&encoder)).collect();
    assert!(!packets.is_empty(), "H.264 encoder should emit a packet");
    let encoder_backend = encoder.backend();
    let encoder_metrics = encoder.metrics();
    assert_eq!(encoder_metrics.frames_output, packets.len() as u64);
    assert_eq!(encoder_metrics.frames_dropped, 0);
    let stream_config = encoder
        .stream_config()
        .expect("H.264 encoder should publish its stream configuration");
    if encoder_backend == LinuxVideoCodecBackend::OpenH264Software {
        assert_eq!(
            encoder_metrics.frames_output + encoder_metrics.frames_skipped,
            1
        );
    }
    let mut decoder = engine
        .video()
        .open_decoder(LinuxVideoDecoderRequest {
            stream_config,
            acceleration: HardwareAccelerationPolicy::PreferHardware,
            frame_queue_capacity: 64,
        })
        .expect("hardware decoder or explicit software fallback should open");
    for packet in &packets {
        engine
            .video()
            .submit_decoder_packet(&mut decoder, packet)
            .expect("decoder should accept the composed H.264 packet");
    }
    engine.video().finish_decoder(&mut decoder).unwrap();
    let decoded: Vec<_> =
        std::iter::from_fn(|| engine.video().try_next_decoded_frame(&decoder)).collect();
    assert_eq!(decoded.len(), packets.len());
    assert_eq!(decoder.metrics().frames_dropped, 0);

    println!(
        "live_sources=PortalWindow+V4L2 camera={} portal_frames={} camera_frames={} skew_ns={} camera_dma_buf_read={} camera_processor_upload={} portal_upload={} portal_readback={} native_composition_expected={} composition_native_source_bytes_read={} composition_native_source_imports={} composition_source_bytes_read={} composition_row_pack={} composition_upload={} composition_readback={} composition_native_output={} composition_validation_readback={} post_composition_source_read={} post_composition_dma_buf_read={} post_composition_upload={} post_composition_readback={} encoder={encoder_backend:?} encoded_packets={} decoded_frames={} adapter={}",
        camera.path().display(),
        screen_metrics.frames_received,
        camera.metrics().frames_received,
        composition.metrics.timestamp_skew_ns,
        camera_nv12.metrics.dma_buf_source_bytes_read,
        camera_nv12.metrics.upload_bytes,
        screen_nv12.metrics.upload_bytes,
        screen_nv12.metrics.readback_bytes,
        native_composition_expected,
        composition.metrics.native_source_bytes_read,
        composition.metrics.native_source_imports,
        composition.metrics.source_bytes_read,
        composition.metrics.row_pack_bytes_copied,
        composition.metrics.upload_bytes,
        composition.metrics.readback_bytes,
        composition.metrics.native_output,
        validation_readback
            .as_ref()
            .and_then(|frame| frame.cpu_bytes())
            .map_or(0, |bytes| bytes.len()),
        encoded_input.metrics.source_bytes_read,
        encoded_input.metrics.dma_buf_source_bytes_read,
        encoded_input.metrics.upload_bytes,
        encoded_input.metrics.readback_bytes,
        packets.len(),
        decoded.len(),
        composition.metrics.adapter_name,
    );
    camera
        .stop()
        .expect("V4L2 camera should stop after composition");
    screen
        .stop()
        .expect("Portal session should stop after composition");
}

fn drain_camera_frames(
    camera: &LinuxV4l2Capture,
    latest: &mut Option<superiorteams_media_engine::core::frame::VideoFrame>,
) {
    while let Some(frame) = camera.try_next_frame() {
        if latest
            .as_ref()
            .is_none_or(|current| frame.metadata().timestamp_ns > current.metadata().timestamp_ns)
        {
            *latest = Some(frame);
        }
    }
}
