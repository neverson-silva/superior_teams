#![cfg(target_os = "linux")]

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use superiorteams_media_core::{
    clock::TimestampClockDomain,
    frame::{PixelFormat, VideoFrame, VideoFrameError, VideoFrameMetadata},
};
use superiorteams_media_engine::{VideoCaptureRequest, VideoSourceId, video_io};
use superiorteams_media_platform::{
    LinuxV4l2Capture, LinuxV4l2CaptureError, preferred_linux_v4l2_fourcc,
    v4l2_test_support::normalize_raw_frame,
};

#[test]
fn negotiates_planar_virtual_camera_formats_and_keeps_native_preferences() {
    for code in [*b"YU12", *b"YV12", *b"NV21", *b"UYVY", *b"RGB3", *b"XR24"] {
        assert_eq!(preferred_linux_v4l2_fourcc(code, &[code]), Some(code));
    }
    assert_eq!(
        preferred_linux_v4l2_fourcc(*b"MJPG", &[*b"YU12", *b"NV12"]),
        Some(*b"NV12")
    );
    assert_eq!(
        preferred_linux_v4l2_fourcc(*b"MJPG", &[*b"YU12"]),
        Some(*b"YU12")
    );
}

#[test]
fn planar420_normalization_keeps_luma_and_chroma_order_and_discards_padding() {
    // 4x3 image: 6-byte luma rows, 3-byte chroma rows, two chroma rows.
    let y = [
        16, 32, 64, 80, 255, 255, 96, 112, 128, 144, 255, 255, 160, 192, 224, 235, 255, 255,
    ];
    let u = [20, 40, 255, 60, 80, 255];
    let v = [200, 180, 255, 160, 140, 255];
    for (code, first, second) in [(*b"YU12", u, v), (*b"YV12", v, u)] {
        let source = [y.as_slice(), first.as_slice(), second.as_slice()].concat();
        let mut pixels = Vec::new();
        let format = normalize_raw_frame(code, 4, 3, 6, &source, &mut pixels).unwrap();
        assert_eq!(format.pixel_format, PixelFormat::Nv12);
        assert_eq!(format.planes[0].row_stride, 4);
        assert_eq!(format.planes[1].offset, Some(12));
        assert_eq!(format.planes[1].rows, 2);
        assert_eq!(
            pixels,
            [
                16, 32, 64, 80, 96, 112, 128, 144, 160, 192, 224, 235, 20, 200, 40, 180, 60, 160,
                80, 140
            ]
        );
    }
}

#[test]
fn nv21_and_packed422_channel_orders_are_normalized_without_resampling() {
    let mut pixels = Vec::new();
    normalize_raw_frame(
        *b"NV21",
        4,
        2,
        6,
        &[
            16, 32, 64, 80, 0, 0, 96, 112, 128, 144, 0, 0, 200, 20, 180, 40, 0, 0,
        ],
        &mut pixels,
    )
    .unwrap();
    assert_eq!(
        pixels,
        [16, 32, 64, 80, 96, 112, 128, 144, 20, 200, 40, 180]
    );
    for (code, source) in [
        (*b"UYVY", [20, 16, 200, 32, 40, 64, 180, 80, 0, 0]),
        (*b"YVYU", [16, 200, 32, 20, 64, 180, 80, 40, 0, 0]),
        (*b"VYUY", [200, 16, 20, 32, 180, 64, 40, 80, 0, 0]),
    ] {
        let format = normalize_raw_frame(code, 4, 1, 10, &source, &mut pixels).unwrap();
        assert_eq!(format.pixel_format, PixelFormat::Yuyv);
        assert_eq!(pixels, [16, 20, 32, 200, 64, 40, 80, 180]);
    }
}

#[test]
fn rgb_camera_byte_orders_and_padding_alpha_are_explicit() {
    for (code, source, expected_alpha) in [
        (*b"RGB3", vec![30, 20, 10, 0], 255),
        (*b"BGR3", vec![10, 20, 30, 0], 255),
        (*b"AR24", vec![10, 20, 30, 77], 77),
        (*b"XR24", vec![10, 20, 30, 0], 255),
        (*b"AB24", vec![30, 20, 10, 77], 77),
        (*b"XB24", vec![30, 20, 10, 0], 255),
        (*b"RA24", vec![77, 10, 20, 30], 77),
        (*b"RX24", vec![0, 10, 20, 30], 255),
        (*b"BA24", vec![77, 30, 20, 10], 77),
        (*b"BX24", vec![0, 30, 20, 10], 255),
        (*b"BGR4", vec![10, 20, 30, 0], 255),
        (*b"RGB4", vec![0, 30, 20, 10], 255),
    ] {
        let mut pixels = Vec::new();
        let format = normalize_raw_frame(code, 1, 1, 4, &source, &mut pixels).unwrap();
        assert_eq!(format.pixel_format, PixelFormat::Bgra8);
        assert_eq!(pixels, [10, 20, 30, expected_alpha], "FourCC {code:?}");
    }
}

#[test]
fn conversion_rejects_truncated_and_malformed_frames_and_reuses_storage() {
    let mut pixels = Vec::new();
    assert!(matches!(
        normalize_raw_frame(*b"YU12", 4, 2, 4, &[0; 11], &mut pixels),
        Err(LinuxV4l2CaptureError::FrameBufferTruncated {
            required: 12,
            actual: 11
        })
    ));
    assert!(matches!(
        normalize_raw_frame(*b"RGB3", 4, 2, 8, &[0; 24], &mut pixels),
        Err(LinuxV4l2CaptureError::InvalidFrameFormat(
            VideoFrameError::RowStrideTooSmall { .. }
        ))
    ));
    assert!(normalize_raw_frame(*b"YU12", 4, 2, 5, &[0; 16], &mut pixels).is_err());
    assert!(normalize_raw_frame(*b"YU12", 3, 2, 4, &[0; 12], &mut pixels).is_err());
    assert!(normalize_raw_frame(*b"RGB3", 0, 2, 0, &[], &mut pixels).is_err());
    normalize_raw_frame(*b"YU12", 4, 2, 4, &[16; 12], &mut pixels).unwrap();
    let allocation = pixels.as_ptr();
    normalize_raw_frame(*b"YU12", 4, 2, 4, &[235; 12], &mut pixels).unwrap();
    assert_eq!(allocation, pixels.as_ptr());
    assert_eq!(pixels, [235; 12]);
}

#[test]
fn normalized_virtual_camera_frame_uses_the_public_preview_path() {
    let source = [16, 235, 16, 235, 16, 235, 16, 235, 128, 128, 128, 128];
    let mut pixels = Vec::new();
    let format = normalize_raw_frame(*b"YU12", 4, 2, 4, &source, &mut pixels).unwrap();
    let frame = VideoFrame::from_cpu(
        VideoFrameMetadata {
            sequence: 42,
            timestamp_ns: 1234,
            clock_domain: TimestampClockDomain::Unknown,
            format,
        },
        Arc::from(pixels),
    )
    .unwrap();
    let preview = video_io().copy_for_preview(&frame).unwrap();
    assert_eq!((preview.width, preview.height), (4, 2));
    assert_eq!(preview.pixels, [0, 0, 0, 255, 255, 255, 255, 255].repeat(4));
    assert_eq!(frame.metadata().timestamp_ns, 1234);
}

#[test]
#[ignore = "opens the local camera selected by SUPERIORTEAMS_V4L2_TEST_DEVICE"]
fn live_normalized_camera_keeps_leases_preview_and_copy_metrics_valid() {
    let path = std::env::var("SUPERIORTEAMS_V4L2_TEST_DEVICE").expect("select a camera explicitly");
    let mut capture = LinuxV4l2Capture::start(&path, 1).unwrap();
    let mode = capture.mode();
    let start = Instant::now();
    let mut retained = None;
    let mut count = 0;
    while start.elapsed() < Duration::from_secs(3) {
        if let Some(frame) = capture.try_next_frame() {
            let preview = video_io().copy_for_preview(&frame).unwrap();
            assert_eq!(
                preview.pixels.len(),
                (preview.width * preview.height * 4) as usize
            );
            count += 1;
            if retained.is_none() {
                retained = Some((frame, preview.pixels));
            }
        } else {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    let (frame, pixels) = retained.expect("camera must deliver normalized frames");
    let clone = frame.clone();
    capture.stop().unwrap();
    capture.stop().unwrap();
    drop(frame);
    assert!(
        video_io().copy_for_preview(&clone).unwrap().pixels == pixels,
        "retained pixels changed after capture/stop"
    );
    let metrics = capture.metrics();
    if mode.pixel_format == *b"YU12" {
        assert_eq!(clone.metadata().format.pixel_format, PixelFormat::Nv12);
        assert!(metrics.owned_cpu_copy_bytes > 0);
        assert!(clone.cpu_bytes().is_some());
        assert!(clone.native_resource().is_none());
    }
    assert_eq!(metrics.frames_rejected, 0);
    assert!(count > 1);
    println!(
        "device={path} source={mode:?} output={:?} consumed={count} elapsed_ms={} metrics={metrics:?}",
        clone.metadata().format,
        start.elapsed().as_millis()
    );
}

#[test]
#[ignore = "opens the local camera selected by SUPERIORTEAMS_V4L2_TEST_DEVICE"]
fn live_camera_delivers_preview_through_the_desktop_capture_contract() {
    let path = std::env::var("SUPERIORTEAMS_V4L2_TEST_DEVICE").expect("select a camera explicitly");
    let io = video_io();
    let mut session = io
        .start_capture(VideoCaptureRequest {
            source: VideoSourceId::Camera(path.clone()),
            frames_per_second: 30,
            queue_capacity: 1,
        })
        .unwrap();
    let start = Instant::now();
    let mut count = 0;
    let mut dimensions = (0, 0);
    while start.elapsed() < Duration::from_secs(3) {
        if let Some(frame) = session.try_next_frame().unwrap() {
            let preview = io.copy_for_preview(&frame).unwrap();
            dimensions = (preview.width, preview.height);
            assert_eq!(
                preview.pixels.len(),
                (preview.width * preview.height * 4) as usize
            );
            count += 1;
        } else {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    session.stop().unwrap();
    session.stop().unwrap();
    assert!(
        count > 10,
        "30-FPS preview delivered only {count} frames in three seconds; check frame-rate fraction"
    );
    println!(
        "desktop_capture device={path} dimensions={dimensions:?} frames={count} elapsed_ms={}",
        start.elapsed().as_millis()
    );
}

#[test]
#[ignore = "opens the selected camera through the installed FFmpeg decoder"]
fn live_compatibility_decoder_delivers_bgra_and_stops_cleanly() {
    let path = std::env::var("SUPERIORTEAMS_V4L2_TEST_DEVICE").expect("select a camera explicitly");
    let mut capture =
        superiorteams_media_platform::linux_video_io_test_support::start_compatibility_camera(
            &path,
        )
        .unwrap();
    let start = Instant::now();
    let mut count = 0;
    while start.elapsed() < Duration::from_secs(3) {
        if let Some(frame) = capture.try_next_frame().unwrap() {
            assert_eq!(frame.metadata().format.pixel_format, PixelFormat::Bgra8);
            let preview = video_io().copy_for_preview(&frame).unwrap();
            assert_eq!(
                preview.pixels.len(),
                (preview.width * preview.height * 4) as usize
            );
            count += 1;
        } else {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    capture.stop().unwrap();
    capture.stop().unwrap();
    assert!(count > 1);
    println!(
        "compatibility_decoder device={path} frames={count} elapsed_ms={}",
        start.elapsed().as_millis()
    );
}

#[test]
#[ignore = "compares generated raw fixtures with an installed FFmpeg, without camera access"]
fn packing_conversions_match_ffmpeg_reference() {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let mut cases = vec![
        (
            *b"YU12",
            "yuv420p",
            "nv12",
            vec![16, 32, 64, 80, 96, 112, 128, 144, 20, 40, 200, 180],
        ),
        (
            *b"YV12",
            "yuv420p",
            "nv12",
            vec![16, 32, 64, 80, 96, 112, 128, 144, 200, 180, 20, 40],
        ),
        (
            *b"NV21",
            "nv21",
            "nv12",
            vec![16, 32, 64, 80, 96, 112, 128, 144, 200, 20, 180, 40],
        ),
        (
            *b"UYVY",
            "uyvy422",
            "yuyv422",
            vec![20, 16, 200, 32].repeat(4),
        ),
        (
            *b"YVYU",
            "yvyu422",
            "yuyv422",
            vec![16, 200, 32, 20].repeat(4),
        ),
    ];
    for (code, pixel_format, sample) in [
        (*b"RGB3", "rgb24", vec![30, 20, 10]),
        (*b"BGR3", "bgr24", vec![10, 20, 30]),
        (*b"AR24", "bgra", vec![10, 20, 30, 77]),
        (*b"XR24", "bgr0", vec![10, 20, 30, 0]),
        (*b"AB24", "rgba", vec![30, 20, 10, 77]),
        (*b"XB24", "rgb0", vec![30, 20, 10, 0]),
        (*b"RA24", "abgr", vec![77, 10, 20, 30]),
        (*b"RX24", "0bgr", vec![0, 10, 20, 30]),
        (*b"BA24", "argb", vec![77, 30, 20, 10]),
        (*b"BX24", "0rgb", vec![0, 30, 20, 10]),
    ] {
        cases.push((code, pixel_format, "bgra", sample.repeat(8)));
    }
    for (code, input_format, output_format, source) in cases {
        let mut normalized = Vec::new();
        normalize_raw_frame(code, 4, 2, 0, &source, &mut normalized).unwrap();
        let mut reference_source = source;
        // FFmpeg has no separate YV12 AVPixelFormat; exchange its U/V planes
        // to supply the identical picture to the yuv420p reference decoder.
        if code == *b"YV12" {
            reference_source.swap(8, 10);
            reference_source.swap(9, 11);
        }
        let mut child = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "rawvideo",
                "-pixel_format",
                input_format,
                "-video_size",
                "4x2",
                "-i",
                "pipe:0",
                "-frames:v",
                "1",
                "-threads",
                "1",
                "-pix_fmt",
                output_format,
                "-f",
                "rawvideo",
                "pipe:1",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&reference_source)
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "FFmpeg {code:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(normalized, output.stdout, "FourCC {code:?}");
    }
}
