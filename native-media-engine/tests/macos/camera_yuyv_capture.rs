#![cfg(target_os = "macos")]

use std::time::Duration;

use objc2_core_video::CVPixelBufferGetPixelFormatType;
use superiorteams_media_core::frame::{ColorRange, NativeResourceKind, PixelFormat};
use superiorteams_media_platform::{
    MacCameraCapture, MacCameraCaptureError, MacCameraDeviceInfo, MacCameraFormatInfo,
    MacCameraFormatRequest, MacCoreVideoPixelBuffer, MacMetalCompositionRect,
    MacMetalCompositionTile, MacMetalFrameImporter, MacMetalVideoProcessor, MacMetalYuvConversion,
    discover_cameras,
};
#[path = "support.rs"]
mod support;

const CAMERA_NAME: &str = "HD Pro Webcam C920";
const TEST_CHILD_MARKER: &str = "SUPERIORTEAMS_CAMERA_YUYV_TEST_CHILD";
const YUVS_FOURCC: u32 = u32::from_be_bytes(*b"yuvs");
const COMPOSITION_WARMUP_SAMPLES: usize = 5;
const COMPOSITION_MEASURED_SAMPLES: usize = 100;

#[test]
#[ignore = "requires the authorized HD Pro Webcam C920 with an AVFoundation yuvs format"]
fn selected_yuvs_mode_composes_native_yuyv_frames_and_restores_previous_mode() {
    if support::is_supervised_test_child(TEST_CHILD_MARKER) {
        run_yuyv_capture_assertions();
    } else {
        support::run_ignored_hardware_test(
            "selected_yuvs_mode_composes_native_yuyv_frames_and_restores_previous_mode",
            TEST_CHILD_MARKER,
        );
    }
}

fn run_yuyv_capture_assertions() {
    let (camera, baseline, request) = support::retry_device(
        "C920 AVFoundation yuvs format",
        || {
            let camera = discover_cameras()
                .map_err(|error| error.to_string())?
                .into_iter()
                .find(|camera| camera.name == CAMERA_NAME)
                .ok_or_else(|| format!("{CAMERA_NAME} is not currently available"))?;
            let baseline = camera.active_format.clone().ok_or_else(|| {
                "AVFoundation did not identify the active camera format".to_owned()
            })?;
            let request = choose_alternate_yuvs_format(&camera, &baseline)
                .ok_or_else(|| "C920 has no alternate advertised yuvs format".to_owned())?;
            Ok((camera, baseline, request))
        },
        |_: &String| true,
    )
    .expect("connect or enable the authorized C920; format discovery retries for five seconds");

    let requested_format = camera
        .formats
        .iter()
        .find(|format| format_matches_request(format, request))
        .expect("the requested yuvs mode came from this camera inventory")
        .clone();

    let (mut capture, frame) = support::retry_device_until_signal(
        "AVFoundation yuvs camera first frame",
        support::SignalRetryPolicy::for_device(Duration::from_secs(1)),
        || {
            MacCameraCapture::start_with_unique_id_and_format(camera.unique_id.clone(), request, 3)
        },
        |capture, timeout| {
            let deadline = std::time::Instant::now() + timeout;
            loop {
                if let Some(frame) = capture.try_next_frame() {
                    return Some(frame);
                }
                if std::time::Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        },
        MacCameraCapture::stop,
        |error| {
            !matches!(
                error,
                MacCameraCaptureError::Queue(_)
                    | MacCameraCaptureError::CameraPermission(_)
                    | MacCameraCaptureError::EmptyDeviceId
                    | MacCameraCaptureError::UnsupportedCameraFormat { .. }
            )
        },
    )
    .expect("grant camera access and reconnect the C920; startup and first-frame retries are bounded to five seconds");

    let metadata = &frame.metadata().format;
    assert_eq!(
        (metadata.width, metadata.height),
        (request.width, request.height)
    );
    assert_eq!(metadata.pixel_format, PixelFormat::Yuyv);
    assert_eq!(metadata.bit_depth, 8);
    assert_eq!(metadata.colorimetry.range, ColorRange::Limited);
    assert_eq!(
        frame.native_resource_kind(),
        Some(NativeResourceKind::GpuSurface)
    );
    let actual_fourcc = frame
        .native_resource()
        .and_then(|resource| resource.as_any().downcast_ref::<MacCoreVideoPixelBuffer>())
        .expect("the adapter must retain the native Core Video frame")
        .with_pixel_buffer(|pixel_buffer| CVPixelBufferGetPixelFormatType(pixel_buffer));
    assert_eq!(actual_fourcc, request.media_subtype);
    assert_eq!(actual_fourcc, YUVS_FOURCC);
    assert_eq!(
        frame
            .native_resource()
            .and_then(|resource| resource.device_identity()),
        Some(camera.unique_id.as_str())
    );

    let importer = MacMetalFrameImporter::new().expect("Metal texture cache should initialize");
    let processor = MacMetalVideoProcessor::new().expect("Metal compute should initialize");
    let mut gpu_timings_ms = Vec::with_capacity(COMPOSITION_MEASURED_SAMPLES);
    let mut last_sequence = frame.metadata().sequence;
    let mut last_timestamp_ns = frame.metadata().timestamp_ns;
    for sample_index in 0..COMPOSITION_WARMUP_SAMPLES + COMPOSITION_MEASURED_SAMPLES {
        // Pull two newly delivered camera frames for every composition. This
        // measures the live capture-to-composition cadence rather than
        // repeatedly importing the same retained CVPixelBuffers.
        let first_frame = next_yuyv_frame(&capture, Duration::from_secs(8));
        let second_frame = next_yuyv_frame(&capture, Duration::from_secs(8));
        for fresh_frame in [&first_frame, &second_frame] {
            let metadata = fresh_frame.metadata();
            assert_eq!(metadata.format.pixel_format, PixelFormat::Yuyv);
            assert_eq!(
                (metadata.format.width, metadata.format.height),
                (request.width, request.height)
            );
            assert!(metadata.sequence > last_sequence);
            assert!(metadata.timestamp_ns > last_timestamp_ns);
            last_sequence = metadata.sequence;
            last_timestamp_ns = metadata.timestamp_ns;
        }
        let conversion =
            MacMetalYuvConversion::resolve_colorimetry(first_frame.metadata().format.colorimetry)
                .conversion;
        let second_conversion =
            MacMetalYuvConversion::resolve_colorimetry(second_frame.metadata().format.colorimetry)
                .conversion;
        let first_imported = importer
            .import_frame(&first_frame)
            .expect("fresh first YUYV frame should import for composition");
        let second_imported = importer
            .import_frame(&second_frame)
            .expect("fresh second YUYV frame should import for composition");
        let (output, timing) = processor
            .submit_video_composition(
                640,
                360,
                vec![
                    MacMetalCompositionTile {
                        frame: first_imported,
                        destination: MacMetalCompositionRect {
                            x: 0,
                            y: 0,
                            width: 320,
                            height: 360,
                        },
                        conversion,
                    },
                    MacMetalCompositionTile {
                        frame: second_imported,
                        destination: MacMetalCompositionRect {
                            x: 320,
                            y: 0,
                            width: 320,
                            height: 360,
                        },
                        conversion: second_conversion,
                    },
                ],
            )
            .expect("two native YUYV textures should submit to Metal composition")
            .wait_with_timing()
            .expect("Metal should finish composing both native YUYV frames");
        assert_eq!((output.width(), output.height()), (640, 360));
        if sample_index >= COMPOSITION_WARMUP_SAMPLES {
            gpu_timings_ms.push(
                timing
                    .execution_seconds
                    .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
                    .expect("completed composition should expose valid GPU timing")
                    * 1_000.0,
            );
        }
    }
    assert_eq!(gpu_timings_ms.len(), COMPOSITION_MEASURED_SAMPLES);
    let (p50_ms, p95_ms, max_ms) = summarize_gpu_timings(&gpu_timings_ms);
    assert_eq!(
        processor.metrics().compute_dispatches_encoded,
        ((COMPOSITION_WARMUP_SAMPLES + COMPOSITION_MEASURED_SAMPLES) * 3) as u64
    );
    assert_eq!(
        processor.composition_metrics(),
        superiorteams_media_platform::MacMetalCompositionMetrics {
            compositions_submitted: (COMPOSITION_WARMUP_SAMPLES + COMPOSITION_MEASURED_SAMPLES)
                as u64,
            tiles_submitted: ((COMPOSITION_WARMUP_SAMPLES + COMPOSITION_MEASURED_SAMPLES) * 2)
                as u64,
            compute_dispatches_submitted: ((COMPOSITION_WARMUP_SAMPLES
                + COMPOSITION_MEASURED_SAMPLES)
                * 3) as u64,
            gpu_blits_submitted: 0,
        }
    );
    assert_eq!(processor.metrics().frames_in_flight, 0);
    let capture_metrics = capture.metrics();
    println!(
        "Metal YUYV composition over {COMPOSITION_MEASURED_SAMPLES} fresh-frame two-tile samples (after {COMPOSITION_WARMUP_SAMPLES} warmups): p50={p50_ms:.4} ms, p95={p95_ms:.4} ms, max={max_ms:.4} ms; camera_frames={}, queue_drops={}, rejected={}",
        capture_metrics.frames_received,
        capture_metrics.queue.dropped_oldest,
        capture_metrics.frames_rejected,
    );

    capture
        .stop()
        .expect("capture must stop and restore the camera's previous active format");
    let restored = support::retry_resource_with_policy(
        "previous AVFoundation active camera format",
        Duration::from_secs(5),
        Duration::from_millis(250),
        || {
            let current = discover_cameras()
                .map_err(|error| error.to_string())?
                .into_iter()
                .find(|current| current.unique_id == camera.unique_id)
                .ok_or_else(|| "selected C920 disappeared after capture".to_owned())?;
            let active = current.active_format.ok_or_else(|| {
                "AVFoundation did not report the restored active format".to_owned()
            })?;
            if same_format(&active, &baseline) {
                Ok(active)
            } else {
                Err(format!(
                    "active mode is still {}x{} {} instead of {}x{} {}",
                    active.width,
                    active.height,
                    active.pixel_format_fourcc,
                    baseline.width,
                    baseline.height,
                    baseline.pixel_format_fourcc
                ))
            }
        },
        |_| true,
    )
    .expect("AVFoundation should restore the baseline mode within five seconds");
    assert!(same_format(&restored, &baseline));

    eprintln!(
        "selected and composed two {}x{} {} frames; restored previous {}x{} {}",
        requested_format.width,
        requested_format.height,
        requested_format.pixel_format_fourcc,
        baseline.width,
        baseline.height,
        baseline.pixel_format_fourcc
    );
}

fn summarize_gpu_timings(samples_ms: &[f64]) -> (f64, f64, f64) {
    assert!(!samples_ms.is_empty());
    let mut sorted = samples_ms.to_vec();
    sorted.sort_by(f64::total_cmp);
    let percentile = |quantile: f64| {
        let index = ((sorted.len() as f64 * quantile).ceil() as usize)
            .saturating_sub(1)
            .min(sorted.len() - 1);
        sorted[index]
    };
    (
        percentile(0.50),
        percentile(0.95),
        sorted.last().copied().unwrap_or_default(),
    )
}

fn next_yuyv_frame(
    capture: &MacCameraCapture,
    timeout: Duration,
) -> superiorteams_media_core::frame::VideoFrame {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        if let Some(frame) = capture.try_next_frame() {
            return frame;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "AVFoundation produced no fresh YUYV frame within {timeout:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn choose_alternate_yuvs_format(
    camera: &MacCameraDeviceInfo,
    baseline: &MacCameraFormatInfo,
) -> Option<MacCameraFormatRequest> {
    let candidates = camera
        .formats
        .iter()
        .filter(|format| format.media_subtype == YUVS_FOURCC)
        .filter(|format| !same_format(format, baseline));
    candidates
        .clone()
        .find(|format| format.width == 640 && format.height == 480)
        .or_else(|| candidates.into_iter().next())
        .map(|format| MacCameraFormatRequest {
            width: format.width,
            height: format.height,
            media_subtype: format.media_subtype,
            frame_rate_fps: None,
        })
}

fn format_matches_request(format: &MacCameraFormatInfo, request: MacCameraFormatRequest) -> bool {
    format.width == request.width
        && format.height == request.height
        && format.media_subtype == request.media_subtype
}

fn same_format(left: &MacCameraFormatInfo, right: &MacCameraFormatInfo) -> bool {
    left.width == right.width
        && left.height == right.height
        && left.media_subtype == right.media_subtype
        && left.frame_rate_ranges == right.frame_rate_ranges
}
