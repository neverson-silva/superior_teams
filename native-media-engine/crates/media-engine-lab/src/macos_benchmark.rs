use std::{
    collections::VecDeque,
    env, fs,
    process::Command,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};
use superiorteams_media_engine::core::frame::{PixelFormat, VideoFormat, VideoFrame};
use superiorteams_media_engine::host::{
    MacCameraCapture, MacCameraCaptureError, MacCameraDeviceInfo, MacCameraFormatRequest,
    MacMetalFrameImporter, MacMetalVideoProcessor, MacMetalVideoSubmission, MacMetalYuvConversion,
    discover_cameras,
};

const CAMERA_QUEUE_CAPACITY: usize = 4;
const MAX_CAMERA_ATTEMPTS: usize = 3;
const RETRY_INTERVAL: Duration = Duration::from_secs(2);
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_IDLE_SLEEP: Duration = Duration::from_millis(2);

struct CameraStart {
    capture: MacCameraCapture,
    first_frame: VideoFrame,
    device: MacCameraDeviceInfo,
    requested_index: usize,
    attempts: usize,
}

#[derive(Default)]
struct PipelineSamples {
    frames_consumed: u64,
    frames_imported: u64,
    commands_submitted: u64,
    commands_completed: u64,
    commands_without_gpu_timing: u64,
    backpressure: u64,
    max_frames_in_flight: usize,
    max_pending_submissions: usize,
    format_changes: u64,
    plane_layout_changes: u64,
    last_format: Option<VideoFormat>,
    last_presentation_timestamp_ns: Option<u64>,
    presentation_intervals_seconds: Vec<f64>,
    invalid_presentation_timestamps: u64,
    gpu_execution_seconds: Vec<f64>,
}

pub(super) struct ProcessUsage {
    pub(super) user_seconds: f64,
    pub(super) system_seconds: f64,
    pub(super) max_rss_bytes: u64,
}

pub fn run_camera_benchmark(
    device_index: usize,
    device_id: Option<&str>,
    format_request: Option<MacCameraFormatRequest>,
    warmup_seconds: u64,
    measurement_seconds: u64,
    output_path: Option<&str>,
) -> Result<(), String> {
    let camera = start_camera_with_retry(device_index, device_id, format_request)?;
    let importer = MacMetalFrameImporter::new()
        .map_err(|error| format!("could not initialize Metal import: {error}"))?;
    let processor = MacMetalVideoProcessor::new()
        .map_err(|error| format!("could not initialize Metal compute: {error}"))?;
    let mut capture = camera.capture;
    let mut first_frame = Some(camera.first_frame);
    let mut pending = VecDeque::with_capacity(3);

    let mut warmup = PipelineSamples::default();
    let mut warmup_gpu_allocation_peak = 0_u64;
    run_phase(
        &capture,
        &importer,
        &processor,
        &mut pending,
        &mut first_frame,
        Duration::from_secs(warmup_seconds),
        &mut warmup,
        false,
        &mut warmup_gpu_allocation_peak,
    )?;
    retire_submissions(&mut pending, &mut warmup, true, false)?;

    let camera_metrics_start = capture.metrics();
    let processor_metrics_start = processor.metrics();
    let metal_allocation_start = processor.device().current_allocated_size();
    let mut metal_allocation_peak = metal_allocation_start;
    let recommended_working_set_bytes = processor.device().recommended_max_working_set_size();
    let process_usage_start = read_process_usage()?;
    let mut measured = PipelineSamples::default();
    let measurement_start = Instant::now();
    run_phase(
        &capture,
        &importer,
        &processor,
        &mut pending,
        &mut first_frame,
        Duration::from_secs(measurement_seconds),
        &mut measured,
        true,
        &mut metal_allocation_peak,
    )?;
    let measurement_end = Instant::now();
    let measurement_elapsed_seconds = measurement_end
        .duration_since(measurement_start)
        .as_secs_f64();
    let process_usage_end = read_process_usage()?;
    let camera_metrics_end = capture.metrics();
    capture
        .stop()
        .map_err(|error| format!("camera stop failed: {error}"))?;

    // Frames still waiting in the bounded capture queue arrived near the end
    // of the measurement window. Release their leases without extending the
    // measured processing interval.
    let queued_frames_at_measurement_end = camera_metrics_end.queue.queued;
    while capture.try_next_frame().is_some() {}
    retire_submissions(&mut pending, &mut measured, true, true)?;
    metal_allocation_peak = metal_allocation_peak.max(processor.device().current_allocated_size());
    let metal_allocation_end = processor.device().current_allocated_size();
    let processor_metrics_end = processor.metrics();

    if measured.frames_consumed == 0 || measured.commands_submitted == 0 {
        return Err(format!(
            "the measured window received {} camera frames and submitted {} Metal commands; check camera permission and device availability",
            measured.frames_consumed, measured.commands_submitted
        ));
    }

    let frame_format = measured
        .last_format
        .as_ref()
        .expect("a consumed frame records its format");
    let estimated_output_texture_bytes = u64::from(frame_format.width)
        .checked_mul(u64::from(frame_format.height))
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| "output texture byte estimate overflowed".to_owned())?;
    let callback_count = camera_metrics_end
        .frames_received
        .saturating_sub(camera_metrics_start.frames_received);
    let camera_rejected = camera_metrics_end
        .frames_rejected
        .saturating_sub(camera_metrics_start.frames_rejected);
    let camera_queue_drops = camera_metrics_end
        .queue
        .dropped_oldest
        .saturating_sub(camera_metrics_start.queue.dropped_oldest);
    let deferred_release_overflows = camera_metrics_end
        .deferred_release_overflows
        .saturating_sub(camera_metrics_start.deferred_release_overflows);
    let process_user_seconds =
        (process_usage_end.user_seconds - process_usage_start.user_seconds).max(0.0);
    let process_system_seconds =
        (process_usage_end.system_seconds - process_usage_start.system_seconds).max(0.0);
    let process_cpu_seconds = process_user_seconds + process_system_seconds;
    let process_cpu_one_core_percent =
        (process_cpu_seconds / measurement_elapsed_seconds.max(f64::EPSILON)) * 100.0;
    let gpu_timing = summarize_seconds_as_milliseconds(&measured.gpu_execution_seconds);
    let presentation_interval =
        summarize_seconds_as_milliseconds(&measured.presentation_intervals_seconds);
    let presentation_fps = estimated_fps(&measured.presentation_intervals_seconds);
    let host = host_metadata(processor.device().name(), recommended_working_set_bytes);
    let mut not_measured = vec![
        "energy consumption and thermal throttling".to_owned(),
        "Instruments GPU pipeline stalls or per-stage GPU counters".to_owned(),
        "camera capture-to-present latency; this headless scenario has no presentation stage"
            .to_owned(),
        "other camera formats, codecs and resolutions".to_owned(),
    ];
    if measurement_seconds < 1_800 {
        not_measured.push("long-duration soak behavior (at least 30 minutes)".to_owned());
    }
    let interpretation = if measurement_seconds >= 1_800 {
        "one 30-minute hardware run provides reliability evidence for this camera and pipeline; it is not a broad performance baseline, so use matching repeated release samples before comparing implementations"
    } else {
        "one hardware run is exploratory evidence, not a performance baseline; use matching settings and repeated runs before comparing implementations"
    };
    let report = json!({
        "schema": "superiorteams.native-media-engine.camera-benchmark.v1",
        "captured_at_unix_seconds": SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
        "git": git_metadata(),
        "host": host,
        "camera": {
            "name": camera.device.name,
            "unique_id": camera.device.unique_id,
            "requested_index": camera.requested_index,
            "startup_attempts": camera.attempts,
            "requested_format": format_request.map(|format| json!({
                "width": format.width,
                "height": format.height,
                "pixel_format_fourcc": String::from_utf8_lossy(&format.media_subtype.to_be_bytes()),
                "frame_rate_fps": format.frame_rate_fps,
            })),
            "previous_active_format": camera.device.active_format.as_ref().map(|format| json!({
                "width": format.width,
                "height": format.height,
                "pixel_format_fourcc": format.pixel_format_fourcc,
            })),
            "permission_policy": "uses existing AVFoundation permission; does not request or reset TCC",
            "input_width_pixels": frame_format.width,
            "input_height_pixels": frame_format.height,
            "pixel_format": format!("{:?}", frame_format.pixel_format),
            "bit_depth": frame_format.bit_depth,
            "colorimetry": format!("{:?}", frame_format.colorimetry),
        },
        "scenario": {
            "build_profile": if cfg!(debug_assertions) { "debug" } else { "release" },
            "pipeline": format!(
                "AVFoundation CVPixelBuffer {:?} -> CVMetalTextureCache import -> Metal compute -> private BGRA texture",
                frame_format.pixel_format
            ),
            "warmup_seconds": warmup_seconds,
            "requested_measurement_seconds": measurement_seconds,
            "actual_measurement_seconds": measurement_elapsed_seconds,
            "warmup_frames_consumed": warmup.frames_consumed,
            "measured_frames": measured.frames_consumed,
            "native_format_changes_during_measurement": measured.format_changes,
            "plane_layout_changes_during_measurement": measured.plane_layout_changes,
        },
        "capture": {
            "frames_received_callbacks": callback_count,
            "frames_consumed": measured.frames_consumed,
            "callback_fps": callback_count as f64 / measurement_elapsed_seconds,
            "consumed_fps": measured.frames_consumed as f64 / measurement_elapsed_seconds,
            "frames_rejected_by_adapter": camera_rejected,
            "queue_dropped_oldest": camera_queue_drops,
            "deferred_release_overflows": deferred_release_overflows,
            "queued_frames_at_measurement_end": queued_frames_at_measurement_end,
            "presentation_timestamps": {
                "inter_frame_interval": presentation_interval,
                "estimated_fps_from_presentation_timestamps": presentation_fps,
                "invalid_or_non_monotonic": measured.invalid_presentation_timestamps,
            },
        },
        "metal": {
            "device": processor.device().name(),
            "frames_imported": measured.frames_imported,
            "commands_submitted": measured.commands_submitted,
            "commands_completed": measured.commands_completed,
            "commands_without_gpu_timing": measured.commands_without_gpu_timing,
            "gpu_backpressure": measured.backpressure,
            "max_frames_in_flight_observed": measured.max_frames_in_flight,
            "max_pending_submissions_observed": measured.max_pending_submissions,
            "compute_dispatches_encoded": processor_metrics_end
                .compute_dispatches_encoded
                .saturating_sub(processor_metrics_start.compute_dispatches_encoded),
            "gpu_execution_time": gpu_timing,
            "output_texture_bytes_estimate_for_last_format": estimated_output_texture_bytes,
            "reported_device_allocation_bytes": {
                "measurement_start": metal_allocation_start,
                "sampled_peak": metal_allocation_peak,
                "after_gpu_drain": metal_allocation_end,
                "recommended_max_working_set": recommended_working_set_bytes,
                "scope": "Metal device-wide allocation; may include allocations outside this engine process"
            },
        },
        "process": {
            "user_cpu_seconds": process_user_seconds,
            "system_cpu_seconds": process_system_seconds,
            "total_cpu_seconds": process_cpu_seconds,
            "percent_of_one_cpu_core": process_cpu_one_core_percent,
            "rss_high_water_bytes_before": process_usage_start.max_rss_bytes,
            "rss_high_water_bytes_after": process_usage_end.max_rss_bytes,
            "rss_high_water_delta_bytes": process_usage_end
                .max_rss_bytes
                .saturating_sub(process_usage_start.max_rss_bytes),
            "rss_scope": "process high-water mark, not interval peak working set"
        },
        "not_measured": not_measured,
        "interpretation": interpretation
    });
    let serialized = serde_json::to_string_pretty(&report)
        .map_err(|error| format!("could not serialize benchmark report: {error}"))?;
    if let Some(path) = output_path {
        fs::write(path, &serialized)
            .map_err(|error| format!("could not write benchmark report to {path}: {error}"))?;
        eprintln!("JSON report written to {path}");
    }
    println!("{serialized}");
    Ok(())
}

fn start_camera_with_retry(
    device_index: usize,
    device_id: Option<&str>,
    format_request: Option<MacCameraFormatRequest>,
) -> Result<CameraStart, String> {
    let mut last_failure = String::from("camera did not become available");
    for attempt in 1..=MAX_CAMERA_ATTEMPTS {
        let cameras = match discover_cameras() {
            Ok(cameras) => cameras,
            Err(error) => {
                last_failure = format!("camera discovery failed: {error}");
                if attempt < MAX_CAMERA_ATTEMPTS {
                    eprintln!("{last_failure}; retrying in {}s", RETRY_INTERVAL.as_secs());
                    thread::sleep(RETRY_INTERVAL);
                    continue;
                }
                break;
            }
        };
        if cameras.is_empty() {
            last_failure = "AVFoundation reported no available camera".into();
            if attempt < MAX_CAMERA_ATTEMPTS {
                eprintln!("{last_failure}; retrying in {}s", RETRY_INTERVAL.as_secs());
                thread::sleep(RETRY_INTERVAL);
                continue;
            }
            break;
        }
        let selected = match device_id {
            Some(unique_id) => cameras
                .iter()
                .find(|camera| camera.unique_id == unique_id)
                .cloned()
                .ok_or_else(|| {
                    format!(
                        "camera unique ID {unique_id:?} is no longer present; no fallback camera was selected"
                    )
                })?,
            None => cameras.get(device_index).cloned().ok_or_else(|| {
                format!(
                    "camera index {device_index} is outside the {} discovered camera(s)",
                    cameras.len()
                )
            })?,
        };
        if let Some(request) = format_request {
            let available = selected.formats.iter().any(|format| {
                format.width == request.width
                    && format.height == request.height
                    && format.media_subtype == request.media_subtype
            });
            if !available {
                return Err(format!(
                    "camera {:?} does not advertise the requested {}x{} {} format",
                    selected.name,
                    request.width,
                    request.height,
                    fourcc_string(request.media_subtype)
                ));
            }
        }
        let start_result = match format_request {
            Some(request) => MacCameraCapture::start_with_unique_id_and_format(
                selected.unique_id.clone(),
                request,
                CAMERA_QUEUE_CAPACITY,
            ),
            None => MacCameraCapture::start_with_unique_id(
                selected.unique_id.clone(),
                CAMERA_QUEUE_CAPACITY,
            ),
        };
        let mut capture = match start_result {
            Ok(capture) => capture,
            Err(error) if !is_retryable_start_error(&error) => {
                return Err(format!(
                    "could not start camera {:?}: {error}; this command uses existing camera permission and does not open a permission UI",
                    selected.name
                ));
            }
            Err(error) => {
                last_failure = format!("camera start failed: {error}");
                if attempt < MAX_CAMERA_ATTEMPTS {
                    eprintln!("{last_failure}; retrying in {}s", RETRY_INTERVAL.as_secs());
                    thread::sleep(RETRY_INTERVAL);
                    continue;
                }
                break;
            }
        };
        let first_frame_deadline = Instant::now() + FIRST_FRAME_TIMEOUT;
        while Instant::now() < first_frame_deadline {
            if let Some(first_frame) = capture.try_next_frame() {
                return Ok(CameraStart {
                    capture,
                    first_frame,
                    device: selected,
                    requested_index: device_index,
                    attempts: attempt,
                });
            }
            thread::sleep(Duration::from_millis(10));
        }
        last_failure = format!(
            "camera {:?} opened but produced no frame within {}s",
            selected.name,
            FIRST_FRAME_TIMEOUT.as_secs()
        );
        capture
            .stop()
            .map_err(|error| format!("{last_failure}; camera cleanup failed: {error}"))?;
        if attempt < MAX_CAMERA_ATTEMPTS {
            eprintln!("{last_failure}; retrying in {}s", RETRY_INTERVAL.as_secs());
            thread::sleep(RETRY_INTERVAL);
        }
    }
    Err(format!(
        "camera was not ready after {MAX_CAMERA_ATTEMPTS} bounded attempts: {last_failure}"
    ))
}

fn is_retryable_start_error(error: &MacCameraCaptureError) -> bool {
    matches!(
        error,
        MacCameraCaptureError::NoCamera
            | MacCameraCaptureError::DeviceInput(_)
            | MacCameraCaptureError::SessionDidNotStart
            | MacCameraCaptureError::WorkerStart(_)
            | MacCameraCaptureError::WorkerDisconnected
    )
}

#[allow(clippy::too_many_arguments)]
fn run_phase(
    capture: &MacCameraCapture,
    importer: &MacMetalFrameImporter,
    processor: &MacMetalVideoProcessor,
    pending: &mut VecDeque<MacMetalVideoSubmission>,
    first_frame: &mut Option<VideoFrame>,
    duration: Duration,
    samples: &mut PipelineSamples,
    collect_gpu_timing: bool,
    metal_allocation_peak: &mut u64,
) -> Result<(), String> {
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        retire_submissions(pending, samples, false, collect_gpu_timing)?;
        let mut consumed_any = false;
        if let Some(frame) = first_frame.take() {
            process_frame(frame, importer, processor, pending, samples)?;
            consumed_any = true;
        }
        while let Some(frame) = capture.try_next_frame() {
            process_frame(frame, importer, processor, pending, samples)?;
            consumed_any = true;
        }
        retire_submissions(pending, samples, false, collect_gpu_timing)?;
        *metal_allocation_peak =
            (*metal_allocation_peak).max(processor.device().current_allocated_size());
        samples.max_frames_in_flight = samples
            .max_frames_in_flight
            .max(processor.metrics().frames_in_flight);
        if !consumed_any {
            thread::sleep(MAX_IDLE_SLEEP);
        }
    }
    Ok(())
}

fn process_frame(
    frame: VideoFrame,
    importer: &MacMetalFrameImporter,
    processor: &MacMetalVideoProcessor,
    pending: &mut VecDeque<MacMetalVideoSubmission>,
    samples: &mut PipelineSamples,
) -> Result<(), String> {
    samples.frames_consumed += 1;
    let metadata = frame.metadata();
    let format = metadata.format.clone();
    if let Some(previous_format) = samples.last_format.as_ref() {
        if previous_format.pixel_format != format.pixel_format
            || previous_format.width != format.width
            || previous_format.height != format.height
            || previous_format.colorimetry != format.colorimetry
            || previous_format.bit_depth != format.bit_depth
        {
            samples.format_changes += 1;
        }
        if previous_format.planes != format.planes {
            samples.plane_layout_changes += 1;
        }
    }
    samples.last_format = Some(format.clone());
    match samples.last_presentation_timestamp_ns {
        Some(previous) if metadata.timestamp_ns > previous => {
            let interval = (metadata.timestamp_ns - previous) as f64 / 1_000_000_000.0;
            if interval.is_finite() && interval > 0.0 {
                samples.presentation_intervals_seconds.push(interval);
            } else {
                samples.invalid_presentation_timestamps += 1;
            }
        }
        Some(_) => samples.invalid_presentation_timestamps += 1,
        None => {}
    }
    samples.last_presentation_timestamp_ns = Some(metadata.timestamp_ns);
    let conversion = MacMetalYuvConversion::resolve_colorimetry(format.colorimetry).conversion;
    let imported = importer
        .import_frame(&frame)
        .map_err(|error| format!("Metal frame import failed: {error}"))?;
    samples.frames_imported += 1;
    let submission = match format.pixel_format {
        PixelFormat::Nv12 => processor.submit_imported_nv12_to_bgra(imported, conversion),
        PixelFormat::P010 => processor.submit_imported_p010_to_bgra(imported, conversion),
        PixelFormat::Yuyv => processor.submit_imported_yuyv_to_bgra(imported, conversion),
        unsupported => {
            return Err(format!(
                "camera benchmark does not support {:?} input frames",
                unsupported
            ));
        }
    };
    match submission {
        Ok(submission) => {
            pending.push_back(submission);
            samples.commands_submitted += 1;
            samples.max_pending_submissions = samples.max_pending_submissions.max(pending.len());
            samples.max_frames_in_flight = samples
                .max_frames_in_flight
                .max(processor.metrics().frames_in_flight);
            Ok(())
        }
        Err(
            superiorteams_media_engine::host::MacMetalVideoProcessError::FrameInFlightLimitReached,
        ) => {
            samples.backpressure += 1;
            Ok(())
        }
        Err(error) => Err(format!("Metal compute submission failed: {error}")),
    }
}

fn fourcc_string(value: u32) -> String {
    let bytes = value.to_be_bytes();
    if bytes.iter().all(|byte| (0x20..=0x7e).contains(byte)) {
        String::from_utf8_lossy(&bytes).into_owned()
    } else {
        format!("0x{value:08x}")
    }
}

pub fn camera_format_request(args: &[String]) -> Result<Option<MacCameraFormatRequest>, String> {
    let pixel_format = option_string(args, "--pixel-format")?;
    let width = option_u32(args, "--width")?;
    let height = option_u32(args, "--height")?;
    let frame_rate_fps = option_u32(args, "--fps")?;
    match (pixel_format, width, height, frame_rate_fps) {
        (None, None, None, None) => Ok(None),
        (Some(pixel_format), Some(width), Some(height), frame_rate_fps) => {
            if width == 0 || height == 0 {
                return Err("--width and --height must be greater than zero".into());
            }
            let bytes = pixel_format.as_bytes();
            if bytes.len() != 4 || !bytes.iter().all(u8::is_ascii) {
                return Err("--pixel-format must be a four-character ASCII FOURCC".into());
            }
            let media_subtype =
                u32::from_be_bytes(bytes.try_into().expect("FOURCC length checked"));
            Ok(Some(MacCameraFormatRequest {
                width,
                height,
                media_subtype,
                frame_rate_fps,
            }))
        }
        _ => Err("--pixel-format, --width, and --height must be supplied together; --fps is optional but requires all three".into()),
    }
}

fn option_string(args: &[String], name: &str) -> Result<Option<String>, String> {
    let Some(index) = args.iter().position(|arg| arg == name) else {
        return Ok(None);
    };
    let value = args
        .get(index + 1)
        .ok_or_else(|| format!("{name} requires a value"))?;
    if value.trim().is_empty() {
        return Err(format!("{name} must not be empty"));
    }
    Ok(Some(value.clone()))
}

fn option_u32(args: &[String], name: &str) -> Result<Option<u32>, String> {
    let Some(index) = args.iter().position(|arg| arg == name) else {
        return Ok(None);
    };
    let value = args
        .get(index + 1)
        .ok_or_else(|| format!("{name} requires a value"))?;
    value
        .parse()
        .map(Some)
        .map_err(|_| format!("invalid value for {name}: {value}"))
}

fn retire_submissions(
    pending: &mut VecDeque<MacMetalVideoSubmission>,
    samples: &mut PipelineSamples,
    wait_for_all: bool,
    collect_timing: bool,
) -> Result<(), String> {
    loop {
        let Some(front) = pending.front() else {
            return Ok(());
        };
        if !wait_for_all && !front.is_complete() {
            return Ok(());
        }
        let submission = pending.pop_front().expect("front was present");
        let (output, timing) = if collect_timing {
            submission
                .wait_with_timing()
                .map_err(|error| format!("Metal command buffer failed: {error}"))?
        } else {
            (
                submission
                    .wait()
                    .map_err(|error| format!("Metal command buffer failed: {error}"))?,
                superiorteams_media_engine::host::MacMetalGpuTiming {
                    execution_seconds: None,
                },
            )
        };
        drop(output);
        samples.commands_completed += 1;
        match timing.execution_seconds {
            Some(seconds) if seconds.is_finite() && seconds > 0.0 => {
                samples.gpu_execution_seconds.push(seconds);
            }
            _ if collect_timing => samples.commands_without_gpu_timing += 1,
            _ => {}
        }
    }
}

fn summarize_seconds_as_milliseconds(samples_seconds: &[f64]) -> Value {
    if samples_seconds.is_empty() {
        return json!({
            "sample_count": 0,
            "sum_milliseconds": null,
            "mean_milliseconds": null,
            "p50_milliseconds": null,
            "p95_milliseconds": null,
            "max_milliseconds": null,
        });
    }
    let mut sorted = samples_seconds.to_vec();
    sorted.sort_by(f64::total_cmp);
    let mean_ms = sorted.iter().sum::<f64>() * 1_000.0 / sorted.len() as f64;
    let percentile = |quantile: f64| {
        let index = ((sorted.len() as f64 * quantile).ceil() as usize)
            .saturating_sub(1)
            .min(sorted.len() - 1);
        sorted[index] * 1_000.0
    };
    json!({
        "sample_count": sorted.len(),
        "sum_milliseconds": sorted.iter().sum::<f64>() * 1_000.0,
        "mean_milliseconds": mean_ms,
        "p50_milliseconds": percentile(0.50),
        "p95_milliseconds": percentile(0.95),
        "max_milliseconds": sorted.last().copied().unwrap_or_default() * 1_000.0,
    })
}

fn estimated_fps(intervals_seconds: &[f64]) -> Option<f64> {
    if intervals_seconds.is_empty() {
        return None;
    }
    let mean_interval = intervals_seconds.iter().sum::<f64>() / intervals_seconds.len() as f64;
    (mean_interval.is_finite() && mean_interval > 0.0).then_some(1.0 / mean_interval)
}

pub(super) fn read_process_usage() -> Result<ProcessUsage, String> {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: getrusage writes one initialized `rusage` structure when called
    // with RUSAGE_SELF and a valid writable pointer.
    let result = unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) };
    if result != 0 {
        return Err(format!(
            "getrusage failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    // SAFETY: the successful getrusage call initialized the whole structure.
    let usage = unsafe { usage.assume_init() };
    let timeval_seconds =
        |value: libc::timeval| value.tv_sec as f64 + (value.tv_usec as f64 / 1_000_000.0);
    Ok(ProcessUsage {
        user_seconds: timeval_seconds(usage.ru_utime),
        system_seconds: timeval_seconds(usage.ru_stime),
        max_rss_bytes: usage.ru_maxrss.max(0) as u64,
    })
}

pub(super) fn host_metadata(metal_device: &str, recommended_working_set_bytes: u64) -> Value {
    let physical_memory_bytes = sysctl("hw.memsize").and_then(|value| value.parse::<u64>().ok());
    let cpu = sysctl("machdep.cpu.brand_string").or_else(|| sysctl("hw.perflevel0.name"));
    json!({
        "operating_system": "macOS",
        "macos_version": command_output("sw_vers", &["-productVersion"]),
        "architecture": env::consts::ARCH,
        "model": sysctl("hw.model"),
        "cpu": cpu,
        "physical_memory_bytes": physical_memory_bytes,
        "metal_device": metal_device,
        "metal_recommended_max_working_set_bytes": recommended_working_set_bytes,
    })
}

pub(super) fn git_metadata() -> Value {
    let commit = command_output("git", &["rev-parse", "--short", "HEAD"]);
    let dirty = command_output("git", &["status", "--porcelain"]).map(|status| !status.is_empty());
    json!({ "commit": commit, "dirty": dirty })
}

fn sysctl(name: &str) -> Option<String> {
    command_output("sysctl", &["-n", name])
}

fn command_output(program: &str, arguments: &[&str]) -> Option<String> {
    let output = Command::new(program).args(arguments).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let value = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (!value.is_empty()).then_some(value)
}
