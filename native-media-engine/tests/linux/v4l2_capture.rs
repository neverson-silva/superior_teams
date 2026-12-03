#![cfg(target_os = "linux")]

use std::{
    io,
    time::{Duration, Instant},
};

use superiorteams_media_core::{
    frame::{PixelFormat, VideoFrameError},
    video_queue::VideoFrameQueueError,
};
use superiorteams_media_engine::{LinuxCameraCaptureRequest, MediaEngine};
use superiorteams_media_platform::{
    LinuxV4l2Capture, LinuxV4l2CaptureError, LinuxV4l2FailureClass, classify_linux_v4l2_failure,
    linux_v4l2_video_format, preferred_linux_v4l2_fourcc,
};

#[path = "../common/support/managed_session.rs"]
mod managed_session;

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
fn v4l2_camera_stream_delivers_owned_frames_and_stops() {
    let device = std::env::var("SUPERIORTEAMS_V4L2_TEST_DEVICE")
        .unwrap_or_else(|_| "/dev/video0".to_owned());
    let mut capture = MediaEngine::for_host()
        .camera()
        .start_capture(
            "test-v4l2",
            LinuxCameraCaptureRequest {
                device_path: device.into(),
                queue_capacity: 4,
            },
        )
        .expect("selected V4L2 device should open and negotiate a supported raw stream");
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut frames = Vec::new();
    while Instant::now() < deadline {
        while let Some(frame) = capture.try_next_frame() {
            assert!(frame.cpu_bytes().is_some());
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
    assert!(metrics.owned_cpu_copy_bytes > 0);
    assert!(metrics.frames_rejected <= metrics.frames_received + 1);
}
