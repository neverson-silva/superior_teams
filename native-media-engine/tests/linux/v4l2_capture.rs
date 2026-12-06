#![cfg(target_os = "linux")]

use std::{
    io,
    time::{Duration, Instant},
};

use superiorteams_media_core::{
    clock::TimestampClockDomain,
    frame::{NativeResourceKind, PixelFormat, VideoFrameError},
    video_queue::VideoFrameQueueError,
};
use superiorteams_media_engine::{CameraAccess, LinuxCameraCaptureRequest, MediaEngine};
use superiorteams_media_platform::{
    LinuxCameraDeviceAccess, LinuxV4l2Capture, LinuxV4l2CaptureError, LinuxV4l2CaptureModeRequest,
    LinuxV4l2FailureClass, LinuxV4l2NativeVideoFrame, LinuxVulkanDmaBufImporter,
    classify_linux_v4l2_failure, linux_v4l2_video_format, preferred_linux_v4l2_fourcc,
};

#[path = "../common/support/managed_session.rs"]
mod managed_session;

#[test]
fn camera_inventory_is_passive_and_keeps_access_failures_visible() {
    let devices = MediaEngine::for_host()
        .devices()
        .discover_devices(CameraAccess)
        .expect("V4L2 /dev inventory should be readable");

    for device in devices {
        assert!(
            device
                .path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_prefix("video"))
                .is_some_and(|index| {
                    !index.is_empty() && index.bytes().all(|byte| byte.is_ascii_digit())
                })
        );
        match device.access {
            LinuxCameraDeviceAccess::Available => {
                assert!(device.single_planar_capture || device.multi_planar_capture);
                assert!(device.label.is_some());
            }
            LinuxCameraDeviceAccess::PermissionDenied(_)
            | LinuxCameraDeviceAccess::Busy(_)
            | LinuxCameraDeviceAccess::Disconnected(_)
            | LinuxCameraDeviceAccess::Unsupported(_)
            | LinuxCameraDeviceAccess::Failed(_) => {}
        }
    }
}

#[test]
fn nv12_layout_uses_reported_stride_and_contiguous_chroma_offset() {
    let format = linux_v4l2_video_format(*b"NV12", 640, 480, 672).unwrap();

    assert_eq!(format.pixel_format, PixelFormat::Nv12);
    assert_eq!(format.width, 640);
    assert_eq!(format.height, 480);
    assert_eq!(format.planes.len(), 2);
    assert_eq!(format.planes[0].offset, Some(0));
    assert_eq!(format.planes[0].row_stride, 672);
    assert_eq!(format.planes[0].rows, 480);
    assert_eq!(format.planes[1].offset, Some(322_560));
    assert_eq!(format.planes[1].row_stride, 672);
    assert_eq!(format.planes[1].rows, 240);
}

#[test]
fn maps_yuyv_p010_and_greyscale_single_planar_layouts() {
    let yuyv = linux_v4l2_video_format(*b"YUYV", 640, 480, 1_280).unwrap();
    assert_eq!(yuyv.pixel_format, PixelFormat::Yuyv);
    assert_eq!(yuyv.planes[0].row_stride, 1_280);

    let p010 = linux_v4l2_video_format(*b"P010", 640, 480, 1_280).unwrap();
    assert_eq!(p010.pixel_format, PixelFormat::P010);
    assert_eq!(p010.bit_depth, 10);
    assert_eq!(p010.planes[1].offset, Some(614_400));

    let grey = linux_v4l2_video_format(*b"GREY", 640, 480, 0).unwrap();
    assert_eq!(grey.pixel_format, PixelFormat::Gray8);
    assert_eq!(grey.planes[0].row_stride, 640);
}

#[test]
fn rejects_unsupported_or_malformed_v4l2_formats() {
    assert!(matches!(
        linux_v4l2_video_format(*b"MJPG", 640, 480, 0),
        Err(LinuxV4l2CaptureError::UnsupportedPixelFormat(format)) if format == "MJPG"
    ));
    assert!(matches!(
        linux_v4l2_video_format(*b"NV12", 641, 480, 641),
        Err(LinuxV4l2CaptureError::InvalidFrameFormat(
            VideoFrameError::OddWidthForFormat { .. }
        ))
    ));
    assert!(matches!(
        linux_v4l2_video_format(*b"YUYV", 640, 480, 1_000),
        Err(LinuxV4l2CaptureError::InvalidFrameFormat(
            VideoFrameError::RowStrideTooSmall { .. }
        ))
    ));
    assert!(matches!(
        linux_v4l2_video_format(*b"NV12", 2, u32::MAX, u32::MAX),
        Err(LinuxV4l2CaptureError::InvalidFrameFormat(
            VideoFrameError::PlaneRangeOverflow { index: 1 }
        ))
    ));
}

#[test]
fn picks_current_raw_format_then_falls_back_in_fixed_order() {
    let supported = [*b"MJPG", *b"YUYV", *b"NV12"];
    assert_eq!(
        preferred_linux_v4l2_fourcc(*b"YUYV", &supported),
        Some(*b"YUYV")
    );
    assert_eq!(
        preferred_linux_v4l2_fourcc(*b"MJPG", &supported),
        Some(*b"NV12")
    );
    assert_eq!(
        preferred_linux_v4l2_fourcc(*b"MJPG", &[*b"GREY", *b"YUYV"]),
        Some(*b"YUYV")
    );
    assert_eq!(
        preferred_linux_v4l2_fourcc(*b"MJPG", &[*b"GREY", *b"P010"]),
        Some(*b"P010")
    );
    assert_eq!(preferred_linux_v4l2_fourcc(*b"MJPG", &[*b"MJPG"]), None);
}

#[test]
fn classifies_v4l2_permission_busy_disconnect_and_unsupported_errors() {
    assert_eq!(
        classify_linux_v4l2_failure(io::ErrorKind::PermissionDenied, None),
        LinuxV4l2FailureClass::PermissionDenied
    );
    for errno in [1, 13] {
        assert_eq!(
            classify_linux_v4l2_failure(io::ErrorKind::Other, Some(errno)),
            LinuxV4l2FailureClass::PermissionDenied
        );
    }
    assert_eq!(
        classify_linux_v4l2_failure(io::ErrorKind::Other, Some(16)),
        LinuxV4l2FailureClass::Busy
    );
    for kind in [io::ErrorKind::WouldBlock, io::ErrorKind::ResourceBusy] {
        assert_eq!(
            classify_linux_v4l2_failure(kind, None),
            LinuxV4l2FailureClass::Busy
        );
    }
    for errno in [2, 5, 6, 19] {
        assert_eq!(
            classify_linux_v4l2_failure(io::ErrorKind::Other, Some(errno)),
            LinuxV4l2FailureClass::Disconnected
        );
    }
    for errno in [22, 25, 38] {
        assert_eq!(
            classify_linux_v4l2_failure(io::ErrorKind::Other, Some(errno)),
            LinuxV4l2FailureClass::Unsupported
        );
    }
    for kind in [
        io::ErrorKind::BrokenPipe,
        io::ErrorKind::NotConnected,
        io::ErrorKind::NotFound,
    ] {
        assert_eq!(
            classify_linux_v4l2_failure(kind, None),
            LinuxV4l2FailureClass::Disconnected
        );
    }
    assert_eq!(
        classify_linux_v4l2_failure(io::ErrorKind::Other, None),
        LinuxV4l2FailureClass::Other
    );
}

#[test]
fn rejects_zero_capacity_before_opening_a_device() {
    assert!(matches!(
        LinuxV4l2Capture::start("/dev/video0", 0),
        Err(LinuxV4l2CaptureError::Queue(
            VideoFrameQueueError::ZeroCapacity
        ))
    ));
}

#[test]
fn validates_requested_v4l2_mode_before_opening_the_device() {
    let invalid_rate = LinuxV4l2CaptureModeRequest {
        width: 640,
        height: 480,
        pixel_format: *b"NV12",
        frame_rate_numerator: 0,
        frame_rate_denominator: 1,
    };
    assert!(matches!(
        LinuxV4l2Capture::start_with_mode("/dev/superiorteams-missing-video-node", 4, invalid_rate),
        Err(LinuxV4l2CaptureError::InvalidModeRequest)
    ));

    let unsupported_format = LinuxV4l2CaptureModeRequest {
        pixel_format: *b"MJPG",
        frame_rate_numerator: 30,
        ..invalid_rate
    };
    assert!(matches!(
        LinuxV4l2Capture::start_with_mode(
            "/dev/superiorteams-missing-video-node",
            4,
            unsupported_format
        ),
        Err(LinuxV4l2CaptureError::UnsupportedPixelFormat(format)) if format == "MJPG"
    ));

    let valid_mode = LinuxV4l2CaptureModeRequest {
        pixel_format: *b"YUYV",
        ..unsupported_format
    };
    assert!(matches!(
        LinuxV4l2Capture::start_with_mode("/dev/superiorteams-missing-video-node", 4, valid_mode),
        Err(LinuxV4l2CaptureError::DeviceOpen {
            class: LinuxV4l2FailureClass::Disconnected,
            ..
        })
    ));
}

#[test]
fn reports_a_missing_v4l2_node_as_disconnected() {
    let result = LinuxV4l2Capture::start("/dev/superiorteams-missing-video-node", 4);
    assert!(matches!(
        result,
        Err(LinuxV4l2CaptureError::DeviceOpen {
            class: LinuxV4l2FailureClass::Disconnected,
            ..
        })
    ));
}

#[test]
#[ignore = "requires a real streaming V4L2 camera connected to a Linux host"]
fn v4l2_camera_stream_delivers_retained_mmap_frames_and_stops() {
    let device = std::env::var("SUPERIORTEAMS_V4L2_TEST_DEVICE")
        .unwrap_or_else(|_| "/dev/video0".to_owned());
    let engine = MediaEngine::for_host();
    let mut capture = engine
        .camera()
        .start_capture(
            "test-v4l2",
            LinuxCameraCaptureRequest {
                device_path: device.into(),
                queue_capacity: 4,
                mode: None,
            },
        )
        .expect("selected V4L2 device should open and negotiate a supported raw stream");
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut frames = Vec::new();
    while Instant::now() < deadline {
        while let Some(frame) = capture.try_next_frame() {
            assert_eq!(frame.cpu_bytes(), None);
            assert_eq!(
                frame.native_resource_kind(),
                Some(NativeResourceKind::Opaque)
            );
            frames.push(frame);
        }
        if !frames.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    managed_session::assert_stops_idempotently(&mut capture);

    assert!(!frames.is_empty(), "camera did not deliver a frame in time");
    let metrics = capture.metrics();
    assert!(metrics.frames_received > 0);
    assert_eq!(metrics.owned_cpu_copy_bytes, 0);
    assert!(metrics.native_frames > 0);
    assert!(metrics.cpu_mapped_frames > 0);
    assert!(metrics.cpu_mapped_bytes > 0);
    println!("V4L2 DMA-BUF exports: {}", metrics.dmabuf_exported_buffers);
    println!(
        "V4L2 capture: frames={} native_frames={} format={:?} {}x{} mapped_bytes={} cpu_copy_bytes={}",
        metrics.frames_received,
        metrics.native_frames,
        frames[0].metadata().format.pixel_format,
        frames[0].metadata().format.width,
        frames[0].metadata().format.height,
        metrics.cpu_mapped_bytes,
        metrics.owned_cpu_copy_bytes,
    );
    assert!(metrics.dmabuf_exported_buffers <= metrics.mmap_buffer_count as u64);
    assert!(metrics.native_buffers_held > 0);
    assert!(metrics.frames_rejected <= metrics.frames_received + 1);
    let mut gpu_import_attempts = 0_u64;
    let mut gpu_import_failures = 0_u64;
    let mut gpu_import_failure_reason = None;
    let importer = LinuxVulkanDmaBufImporter::default();
    for frame in &frames {
        let resource = frame
            .native_resource()
            .and_then(|resource| {
                resource
                    .as_any()
                    .downcast_ref::<LinuxV4l2NativeVideoFrame>()
            })
            .expect("V4L2 frame should keep its MMAP resource alive after stop");
        assert!(resource.plane_count() > 0);
        assert!(
            resource
                .plane_bytes(0)
                .is_some_and(|plane| !plane.is_empty())
        );
        assert!(resource.plane_rows(0).is_some_and(|rows| rows > 0));
        let descriptors: Vec<_> = (0..frame.metadata().format.planes.len())
            .filter_map(|index| resource.dma_buf_plane(index))
            .collect();
        if gpu_import_attempts == 0 && descriptors.len() == frame.metadata().format.planes.len() {
            gpu_import_attempts += 1;
            match engine.video().import_native_frame(&importer, frame) {
                Ok(image) => {
                    assert_ne!(image.image_handle(), 0);
                    assert_ne!(image.device_handle(), 0);
                    assert_ne!(image.queue_handle(), 0);
                    println!(
                        "Vulkan DMA-BUF import active: device={} format={:?} {}x{}",
                        image.device_name(),
                        frame.metadata().format.pixel_format,
                        frame.metadata().format.width,
                        frame.metadata().format.height,
                    );
                }
                Err(reason) => {
                    gpu_import_failures += 1;
                    gpu_import_failure_reason = Some(reason);
                }
            }
        }
    }
    assert_eq!(
        gpu_import_attempts,
        u64::from(metrics.dmabuf_exported_buffers > 0)
    );
    if let Some(reason) = gpu_import_failure_reason {
        assert_eq!(gpu_import_failures, 1);
        let capability_refusal = reason
            .strip_prefix("all Vulkan devices refused DMA-BUF import: ")
            .is_some_and(|failures| {
                failures.split("; ").all(|failure| {
                    failure.contains("Vulkan device cannot import this DMA-BUF format/modifier")
                        || failure.contains(
                            "Vulkan device does not expose the source DRM format modifier",
                        )
                        || failure.starts_with("DMA-BUF exposes ")
                })
            });
        assert!(
            capability_refusal,
            "unexpected Vulkan DMA-BUF import failure: {reason}"
        );
        println!("Vulkan DMA-BUF import refused: {reason}");
        assert!(metrics.cpu_mapped_frames > 0);
        assert!(metrics.cpu_mapped_bytes > 0);
    }
}

#[test]
#[ignore = "requires a real streaming V4L2 camera connected to a Linux host"]
fn v4l2_camera_reopens_after_repeated_clean_stops() {
    let device = std::env::var("SUPERIORTEAMS_V4L2_TEST_DEVICE")
        .unwrap_or_else(|_| "/dev/video0".to_owned());
    let engine = MediaEngine::for_host();

    for cycle in 0..5 {
        let mut capture = engine
            .camera()
            .start_capture(
                format!("test-v4l2-reopen-{cycle}"),
                LinuxCameraCaptureRequest {
                    device_path: device.clone().into(),
                    queue_capacity: 4,
                    mode: None,
                },
            )
            .unwrap_or_else(|error| {
                panic!("V4L2 device failed to reopen on cycle {cycle}: {error}")
            });
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut received_frame = false;
        while Instant::now() < deadline {
            if let Some(frame) = capture.try_next_frame() {
                assert_eq!(frame.cpu_bytes(), None);
                assert_eq!(
                    frame.native_resource_kind(),
                    Some(NativeResourceKind::Opaque)
                );
                received_frame = true;
                drop(frame);
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            received_frame,
            "cycle {cycle} did not receive a camera frame"
        );

        capture
            .stop()
            .unwrap_or_else(|error| panic!("V4L2 stop failed on cycle {cycle}: {error}"));
        while let Some(frame) = capture.try_next_frame() {
            drop(frame);
        }
        let metrics = capture.metrics();
        assert!(metrics.frames_received > 0, "cycle {cycle}: {metrics:?}");
        assert_eq!(
            metrics.owned_cpu_copy_bytes, 0,
            "cycle {cycle}: {metrics:?}"
        );
        assert!(
            metrics.native_buffers_held > 0,
            "cycle {cycle}: {metrics:?}"
        );
        assert!(
            metrics.native_buffers_released <= metrics.native_buffers_held,
            "cycle {cycle}: {metrics:?}"
        );
        assert_eq!(metrics.mmap_buffer_count, 8);
        eprintln!("V4L2 reopen cycle {cycle}: {metrics:?}");
        drop(capture);
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
#[ignore = "requires a real V4L2 camera; opens the stream and changes the requested mode"]
fn v4l2_requested_mode_is_reported_and_previous_mode_is_restored() {
    let device = std::env::var("SUPERIORTEAMS_V4L2_TEST_DEVICE")
        .unwrap_or_else(|_| "/dev/video0".to_owned());
    let mut before = LinuxV4l2Capture::start(&device, 4)
        .expect("selected V4L2 camera should expose a supported raw stream");
    let original = before.mode();
    println!("V4L2 baseline mode: {original:?}");
    before
        .stop()
        .expect("baseline camera stream should stop cleanly");

    let request = LinuxV4l2CaptureModeRequest {
        width: std::env::var("SUPERIORTEAMS_V4L2_TEST_WIDTH")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(640),
        height: std::env::var("SUPERIORTEAMS_V4L2_TEST_HEIGHT")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(480),
        pixel_format: std::env::var("SUPERIORTEAMS_V4L2_TEST_FOURCC")
            .ok()
            .and_then(|value| value.as_bytes().try_into().ok())
            .unwrap_or(*b"YUYV"),
        frame_rate_numerator: std::env::var("SUPERIORTEAMS_V4L2_TEST_FPS")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(30),
        frame_rate_denominator: 1,
    };
    let mut requested = LinuxV4l2Capture::start_with_mode(&device, 4, request)
        .expect("camera should negotiate the requested raw mode");
    let negotiated = requested.mode();
    println!("V4L2 requested mode: {request:?}; negotiated: {negotiated:?}");
    assert!(negotiated.width > 0 && negotiated.height > 0);
    assert!(
        negotiated
            .frame_interval_numerator
            .zip(negotiated.frame_interval_denominator)
            .is_some_and(|(numerator, denominator)| numerator > 0 && denominator > 0),
        "camera did not report its negotiated frame interval: {negotiated:?}"
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut held_frame = None;
    while Instant::now() < deadline {
        if let Some(frame) = requested.try_next_frame() {
            assert_eq!(frame.metadata().format.width, negotiated.width);
            assert_eq!(frame.metadata().format.height, negotiated.height);
            println!(
                "V4L2 frame metadata: colorimetry={:?} clock={:?} transform={:?}",
                frame.metadata().format.colorimetry,
                frame.metadata().clock_domain,
                frame
                    .native_resource()
                    .and_then(|resource| resource.frame_transform())
            );
            assert_ne!(
                frame.metadata().format.colorimetry,
                superiorteams_media_core::frame::Colorimetry::default()
            );
            if requested.metrics().driver_monotonic_timestamps > 0 {
                assert_eq!(
                    frame.metadata().clock_domain,
                    TimestampClockDomain::SystemMonotonic
                );
            }
            held_frame = Some(frame);
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        held_frame.is_some(),
        "requested mode did not deliver a camera frame"
    );
    assert!(matches!(
        requested.stop(),
        Err(LinuxV4l2CaptureError::ModeRestorePending)
    ));
    drop(held_frame);
    requested
        .stop()
        .expect("mode restore should finish after the last frame lease is released");

    let mut after = LinuxV4l2Capture::start(&device, 4)
        .expect("camera should reopen after requested-mode restoration");
    println!("V4L2 mode after restore: {:?}", after.mode());
    assert_eq!(after.mode(), original);
    after
        .stop()
        .expect("restored camera stream should stop cleanly");
}

#[test]
#[ignore = "requires a real V4L2 camera and SUPERIORTEAMS_V4L2_TEST_DISCONNECT_AFTER_FRAMES=1"]
fn v4l2_camera_recovers_after_one_injected_disconnect_on_the_same_device() {
    assert_eq!(
        std::env::var("SUPERIORTEAMS_V4L2_TEST_DISCONNECT_AFTER_FRAMES")
            .ok()
            .as_deref(),
        Some("1"),
        "run this test with one-shot V4L2 disconnect fault injection enabled"
    );
    let device = std::env::var("SUPERIORTEAMS_V4L2_TEST_DEVICE")
        .unwrap_or_else(|_| "/dev/video0".to_owned());
    let mut capture = LinuxV4l2Capture::start(&device, 4)
        .expect("the selected V4L2 camera should start before the injected disconnect");
    let deadline = Instant::now() + Duration::from_secs(12);
    while Instant::now() < deadline {
        while let Some(frame) = capture.try_next_frame() {
            drop(frame);
        }
        let metrics = capture.metrics();
        if metrics.successful_recoveries == 1 && metrics.frames_received >= 2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    capture
        .stop()
        .expect("camera should stop cleanly after recovering");
    while let Some(frame) = capture.try_next_frame() {
        drop(frame);
    }
    let metrics = capture.metrics();
    eprintln!("V4L2 injected disconnect recovery: {metrics:?}");
    assert_eq!(metrics.recovery_attempts, 1, "metrics={metrics:?}");
    assert_eq!(metrics.successful_recoveries, 1, "metrics={metrics:?}");
    assert_eq!(metrics.recovery_failures, 0, "metrics={metrics:?}");
    assert!(metrics.frames_received >= 2, "metrics={metrics:?}");
    assert_eq!(metrics.owned_cpu_copy_bytes, 0, "metrics={metrics:?}");
}
