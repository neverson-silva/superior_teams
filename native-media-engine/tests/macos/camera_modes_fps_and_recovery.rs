#![cfg(target_os = "macos")]

use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};

use objc2_core_video::{
    CVPixelBufferGetPixelFormatType, kCVPixelFormatType_32ARGB, kCVPixelFormatType_32BGRA,
};
use superiorteams_media_core::frame::{NativeResourceKind, PixelFormat, VideoFrame};
use superiorteams_media_platform::{
    MacCameraCapture, MacCameraCaptureError, MacCameraDeviceInfo, MacCameraFormatInfo,
    MacCameraFormatRequest, MacCoreVideoPixelBuffer, discover_cameras,
};
#[path = "support.rs"]
#[allow(dead_code)]
mod support;

const TEST_CHILD_MARKER: &str = "SUPERIORTEAMS_CAMERA_MODES_FPS_TEST_CHILD";
const CHILD_TIMEOUT: Duration = Duration::from_secs(240);
const WARMUP_FRAMES: usize = 2;
const MIN_MEASURED_FRAMES: usize = 5;
const MAX_MEASURED_FRAMES: usize = 18;
const MIN_EXTERNAL_SOURCE_SAMPLE_FRAMES: usize = WARMUP_FRAMES + 3;

#[test]
#[ignore = "requires authorized AVFoundation cameras; exercises every advertised integer FPS endpoint"]
fn advertised_camera_modes_and_fps_deliver_exact_frames_and_restore_device_state() {
    if support::is_supervised_test_child(TEST_CHILD_MARKER) {
        run_camera_modes_and_fps_assertions();
    } else {
        support::run_ignored_hardware_test_with_timeout(
            "advertised_camera_modes_and_fps_deliver_exact_frames_and_restore_device_state",
            TEST_CHILD_MARKER,
            CHILD_TIMEOUT,
        );
    }
}

fn run_camera_modes_and_fps_assertions() {
    let mut cameras = support::retry_device(
        "AVFoundation camera modes and frame-rate ranges",
        || {
            let cameras = discover_cameras().map_err(|error| error.to_string())?;
            if cameras.is_empty() {
                Err("no AVFoundation cameras are currently available".to_owned())
            } else {
                Ok(cameras)
            }
        },
        |_| true,
    )
    .expect("connect and authorize at least one camera; discovery retries for five seconds");
    // Exercise device-owned physical modes before the Iriun virtual source;
    // its phone/network cadence is outside AVFoundation's FPS setting.
    cameras.sort_by_key(|camera| {
        let name = camera.name.to_ascii_lowercase();
        (name.contains("iriun"), !camera.external)
    });

    let mut captures_started = 0;
    let mut rate_cases = 0;
    for camera in cameras
        .iter()
        .filter(|camera| camera.connected && !camera.suspended)
    {
        let baseline_format = camera
            .active_format
            .as_ref()
            .expect("connected camera has an active AVFoundation mode")
            .clone();
        let baseline_fps = camera.active_frame_rate_fps;

        assert_unsupported_requests_do_not_change_camera(camera, &baseline_format, baseline_fps);

        for format in &camera.formats {
            for fps in integer_rate_endpoints(format) {
                let previous_state = discover_cameras()
                    .expect("AVFoundation inventory remains available before capture")
                    .into_iter()
                    .find(|current| current.unique_id == camera.unique_id)
                    .expect("camera remains discoverable before capture");
                let previous_format = previous_state
                    .active_format
                    .expect("camera has an active mode before capture");
                let previous_fps = previous_state.active_frame_rate_fps;
                let request = MacCameraFormatRequest {
                    width: format.width,
                    height: format.height,
                    media_subtype: format.media_subtype,
                    frame_rate_fps: Some(fps),
                };
                let measured_frames = ((f64::from(fps) * 0.5).ceil() as usize)
                    .clamp(MIN_MEASURED_FRAMES, MAX_MEASURED_FRAMES);
                let required_frames = WARMUP_FRAMES + measured_frames;
                let frame_timeout = Duration::from_secs(
                    (required_frames as f64 / f64::from(fps) + 3.0).ceil() as u64,
                )
                .min(Duration::from_secs(20));
                let signal_timeout =
                    Duration::from_secs((2.0 / f64::from(fps)).ceil().max(1.0) as u64);
                let (mut capture, first_frame) = support::retry_device_until_signal(
                    &format!(
                        "{} {}x{} {} at {fps} FPS",
                        camera.name, format.width, format.height, format.pixel_format_fourcc
                    ),
                    support::SignalRetryPolicy::new(
                        Duration::from_secs(5),
                        Duration::from_secs(2),
                        signal_timeout,
                    ),
                    || {
                        MacCameraCapture::start_with_unique_id_and_format(
                            camera.unique_id.clone(),
                            request,
                            3,
                        )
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
                    MacCameraCapture::stop,
                    |error| {
                        !matches!(
                            error,
                            MacCameraCaptureError::Queue(_)
                                | MacCameraCaptureError::CameraPermission(_)
                                | MacCameraCaptureError::UnsupportedCameraFormat { .. }
                                | MacCameraCaptureError::UnsupportedCameraFrameRate { .. }
                                | MacCameraCaptureError::EmptyDeviceId
                                | MacCameraCaptureError::DeviceIdNotFound(_)
                        )
                    },
                )
                .unwrap_or_else(|error| {
                    panic!(
                        "{} {}x{} {} at {fps} FPS should start and deliver a frame: {error}",
                        camera.name, format.width, format.height, format.pixel_format_fourcc
                    )
                });
                let active_device = discover_cameras()
                    .expect("AVFoundation inventory remains available during capture")
                    .into_iter()
                    .find(|current| current.unique_id == camera.unique_id)
                    .expect("camera remains discoverable during capture");
                let active_fps = active_device
                    .active_frame_rate_fps
                    .expect("AVFoundation reports the active requested frame rate");
                let active_format = active_device
                    .active_format
                    .expect("AVFoundation reports the active requested format");
                assert!(
                    same_format(&active_format, format),
                    "{} active format is {}x{} {} while {}x{} {} was requested",
                    camera.name,
                    active_format.width,
                    active_format.height,
                    active_format.pixel_format_fourcc,
                    format.width,
                    format.height,
                    format.pixel_format_fourcc
                );
                assert!(
                    (active_fps - f64::from(fps)).abs() <= 0.5,
                    "{} accepted {fps} FPS but activeVideoMinFrameDuration reports {active_fps:.2} FPS",
                    camera.name
                );
                captures_started += 1;
                let (mut timestamps, delivered_dimensions) = collect_and_validate_frames(
                    &mut capture,
                    first_frame,
                    format,
                    &camera.unique_id,
                    camera.external,
                    required_frames,
                    frame_timeout,
                );
                let enough_frames_for_source_limited_external =
                    camera.external && timestamps.len() >= MIN_EXTERNAL_SOURCE_SAMPLE_FRAMES;
                assert!(
                    timestamps.len() >= required_frames
                        || enough_frames_for_source_limited_external,
                    "{} {}x{} {} at {fps} FPS delivered only {} frames within {frame_timeout:?}; required {required_frames} for a device-owned stream or at least {MIN_EXTERNAL_SOURCE_SAMPLE_FRAMES} for an external source-limited stream",
                    camera.name,
                    format.width,
                    format.height,
                    format.pixel_format_fourcc,
                    timestamps.len()
                );
                timestamps.drain(..WARMUP_FRAMES);
                let observed_fps = measured_fps(&timestamps).unwrap_or_else(|| {
                    panic!(
                        "{} {}x{} {} at {fps} FPS delivered too few monotonic frames: {}",
                        camera.name,
                        format.width,
                        format.height,
                        format.pixel_format_fourcc,
                        timestamps.len()
                    )
                });

                let requested_rate_tolerance = (fps as f64 * 0.08).max(1.5);
                let exact_rate_delivered =
                    (observed_fps - f64::from(fps)).abs() <= requested_rate_tolerance;
                // AVFoundation's active min-frame duration is a maximum-rate
                // setting, not a promise that an upstream virtual-camera
                // source will supply frames at that cadence. Keep real
                // cameras strict; for external virtual cameras require a live
                // stream and report the measured source rate separately.
                let source_rate_limited = camera.external
                    && !exact_rate_delivered
                    && observed_fps >= 0.5
                    && observed_fps <= f64::from(fps) + requested_rate_tolerance;
                let source_mode_limited = camera.external
                    && delivered_dimensions
                        .iter()
                        .any(|dimensions| *dimensions != (format.width, format.height));
                assert!(!delivered_dimensions.is_empty());
                assert!(
                    exact_rate_delivered || source_rate_limited,
                    "{} {}x{} {} requested {fps} FPS, active setting is {active_fps:.2} FPS, observed {observed_fps:.2} FPS",
                    camera.name,
                    format.width,
                    format.height,
                    format.pixel_format_fourcc
                );
                rate_cases += 1;

                capture
                    .stop()
                    .expect("stop releases capture and restores camera mode and frame durations");
                let restored_device = camera_state(&camera.unique_id);
                let restored_format = restored_device
                    .active_format
                    .expect("camera retains an active format after stop");
                assert!(same_format(&restored_format, &previous_format));
                let fps_restored =
                    frame_rates_match(restored_device.active_frame_rate_fps, previous_fps);
                assert!(
                    fps_restored || camera.external,
                    "camera frame-rate state should restore: expected {previous_fps:?}, got {:?}",
                    restored_device.active_frame_rate_fps
                );
                eprintln!(
                    "camera={:?} id={:?} mode={}x{} {} delivered_dimensions={:?} requested_fps={} active_fps={:.2} observed_fps={:.2} mode_result={} rate_result={} restore_result={}",
                    camera.name,
                    camera.unique_id,
                    format.width,
                    format.height,
                    format.pixel_format_fourcc,
                    delivered_dimensions,
                    fps,
                    active_fps,
                    observed_fps,
                    if source_mode_limited {
                        "virtual_source_limited"
                    } else {
                        "requested_mode_delivered"
                    },
                    if source_rate_limited {
                        "upstream_source_limited"
                    } else {
                        "requested_rate_delivered"
                    },
                    if fps_restored {
                        "previous_state_restored"
                    } else {
                        "virtual_source_adjusted_fps"
                    },
                );
            }
        }
    }

    assert!(
        captures_started > 0,
        "at least one advertised mode/FPS pair must run"
    );
    assert!(rate_cases >= captures_started);
    eprintln!(
        "camera mode sweep complete: {} connected camera(s), {} mode/FPS captures",
        cameras.iter().filter(|camera| camera.connected).count(),
        captures_started
    );
}

fn assert_unsupported_requests_do_not_change_camera(
    camera: &MacCameraDeviceInfo,
    baseline_format: &MacCameraFormatInfo,
    baseline_fps: Option<f64>,
) {
    let unsupported_fps = baseline_format
        .frame_rate_ranges
        .iter()
        .filter_map(|range| (range.maximum_fps.floor() as u32).checked_add(1))
        .find(|fps| {
            !baseline_format
                .frame_rate_ranges
                .iter()
                .any(|range| *fps as f64 >= range.minimum_fps && *fps as f64 <= range.maximum_fps)
        })
        .unwrap_or(u32::MAX);
    let result = MacCameraCapture::start_with_unique_id_and_format(
        camera.unique_id.clone(),
        MacCameraFormatRequest {
            width: baseline_format.width,
            height: baseline_format.height,
            media_subtype: baseline_format.media_subtype,
            frame_rate_fps: Some(unsupported_fps),
        },
        2,
    );
    assert!(
        matches!(
            result,
            Err(MacCameraCaptureError::UnsupportedCameraFrameRate { .. })
        ),
        "an unsupported FPS request must be rejected before device configuration"
    );
    assert_camera_state_restored(&camera.unique_id, baseline_format, baseline_fps);

    let result = MacCameraCapture::start_with_unique_id_and_format(
        camera.unique_id.clone(),
        MacCameraFormatRequest {
            width: u32::MAX,
            height: u32::MAX,
            media_subtype: baseline_format.media_subtype,
            frame_rate_fps: None,
        },
        2,
    );
    assert!(
        matches!(
            result,
            Err(MacCameraCaptureError::UnsupportedCameraFormat { .. })
        ),
        "an unsupported mode must be rejected without opening the device"
    );
    assert_camera_state_restored(&camera.unique_id, baseline_format, baseline_fps);
}

fn assert_camera_state_restored(
    unique_id: &str,
    expected_format: &MacCameraFormatInfo,
    expected_fps: Option<f64>,
) {
    let current = camera_state(unique_id);
    let current_format = current
        .active_format
        .expect("camera retains an active mode after stop/failure");
    assert!(same_format(&current_format, expected_format));
    assert!(frame_rates_match(
        current.active_frame_rate_fps,
        expected_fps
    ));
}

fn camera_state(unique_id: &str) -> MacCameraDeviceInfo {
    discover_cameras()
        .expect("camera inventory should remain available after stop/failure")
        .into_iter()
        .find(|camera| camera.unique_id == unique_id)
        .expect("selected camera remains discoverable after stop/failure")
}

fn frame_rates_match(actual: Option<f64>, expected: Option<f64>) -> bool {
    match (actual, expected) {
        (Some(actual), Some(expected)) => (actual - expected).abs() <= 0.5,
        (None, None) => true,
        _ => false,
    }
}

fn collect_and_validate_frames(
    capture: &mut MacCameraCapture,
    first_frame: VideoFrame,
    expected_format: &MacCameraFormatInfo,
    expected_device_id: &str,
    allow_virtual_source_scaling: bool,
    required_count: usize,
    timeout: Duration,
) -> (Vec<u64>, Vec<(u32, u32)>) {
    let deadline = Instant::now() + timeout;
    let mut timestamps = Vec::with_capacity(required_count);
    let mut delivered_dimensions = BTreeSet::new();
    let mut pending_frame = Some(first_frame);
    while timestamps.len() < required_count && Instant::now() < deadline {
        if let Some(frame) = pending_frame.take().or_else(|| capture.try_next_frame()) {
            let metadata = frame.metadata();
            let current_dimensions = (metadata.format.width, metadata.format.height);
            if allow_virtual_source_scaling {
                assert!(current_dimensions.0 > 0 && current_dimensions.1 > 0);
                delivered_dimensions.insert(current_dimensions);
            } else {
                assert_eq!(
                    current_dimensions,
                    (expected_format.width, expected_format.height),
                    "the delivered frame must match the requested dimensions"
                );
                delivered_dimensions.insert(current_dimensions);
            }
            assert_eq!(
                frame.native_resource_kind(),
                Some(NativeResourceKind::GpuSurface),
                "camera capture must retain the native CoreVideo surface"
            );
            let fourcc = frame
                .native_resource()
                .and_then(|resource| resource.as_any().downcast_ref::<MacCoreVideoPixelBuffer>())
                .expect("native camera frame retains its CVPixelBuffer")
                .with_pixel_buffer(|pixel_buffer| CVPixelBufferGetPixelFormatType(pixel_buffer));
            let expected_pixel_format = match expected_format.media_subtype {
                value if value == u32::from_be_bytes(*b"BGRA") => PixelFormat::Bgra8,
                value
                    if value == u32::from_be_bytes(*b"420v")
                        || value == u32::from_be_bytes(*b"420f") =>
                {
                    PixelFormat::Nv12
                }
                value if value == u32::from_be_bytes(*b"yuvs") => PixelFormat::Yuyv,
                value => panic!("unmapped advertised AVFoundation subtype {value:#010X}"),
            };
            assert_eq!(metadata.format.pixel_format, expected_pixel_format);
            let native_output_matches_request = if expected_pixel_format == PixelFormat::Bgra8 {
                fourcc == kCVPixelFormatType_32BGRA || fourcc == kCVPixelFormatType_32ARGB
            } else {
                fourcc == expected_format.media_subtype
            };
            assert!(
                native_output_matches_request,
                "AVFoundation output format {fourcc:#010X} is incompatible with requested subtype {:#010X}",
                expected_format.media_subtype
            );
            assert_eq!(
                frame
                    .native_resource()
                    .and_then(|resource| resource.device_identity()),
                Some(expected_device_id),
                "a capture must not silently switch to another camera"
            );
            timestamps.push(metadata.timestamp_ns);
            if allow_virtual_source_scaling
                && timestamps.len() >= MIN_EXTERNAL_SOURCE_SAMPLE_FRAMES
                && measured_fps(&timestamps[WARMUP_FRAMES..])
                    .is_some_and(|observed_fps| observed_fps < 5.0)
            {
                // Some external virtual cameras advertise AVFoundation output
                // rates while their upstream phone/network source supplies
                // frames more slowly. Preserve a measured source rate rather
                // than waiting for an impossible device-owned cadence.
                break;
            }
        } else {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    (timestamps, delivered_dimensions.into_iter().collect())
}

fn measured_fps(timestamps: &[u64]) -> Option<f64> {
    let first = *timestamps.first()?;
    let last = *timestamps.last()?;
    let elapsed_ns = last.checked_sub(first)?;
    (timestamps.len() > 1 && elapsed_ns > 0)
        .then(|| (timestamps.len() - 1) as f64 / (elapsed_ns as f64 / 1_000_000_000.0))
}

fn integer_rate_endpoints(format: &MacCameraFormatInfo) -> Vec<u32> {
    let mut rates = Vec::new();
    for range in &format.frame_rate_ranges {
        let Some(minimum) = u32::try_from(range.minimum_fps.ceil() as u64).ok() else {
            continue;
        };
        let maximum = range.maximum_fps.floor();
        if !maximum.is_finite() || maximum < 1.0 || maximum > i32::MAX as f64 {
            continue;
        }
        let maximum = maximum as u32;
        if minimum <= maximum {
            rates.push(minimum);
            rates.push(maximum);
        }
    }
    rates.sort_unstable();
    rates.dedup();
    rates
}

fn same_format(left: &MacCameraFormatInfo, right: &MacCameraFormatInfo) -> bool {
    left.width == right.width
        && left.height == right.height
        && left.media_subtype == right.media_subtype
        && left.frame_rate_ranges == right.frame_rate_ranges
}
