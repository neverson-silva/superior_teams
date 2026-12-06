use superiorteams_media_engine::core::codec::EncodedVideoPacket;

use std::{
    collections::BTreeSet,
    fs,
    rc::Rc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use superiorteams_media_engine::{
    MacCameraCaptureRequest, MacVideoEncoderInputRoute, MacVideoEncoderRequest, NativeMediaEngine,
    core::{
        codec::{HardwareAccelerationPolicy, VideoCodec, VideoCodecProfile, VideoEncoderConfig},
        frame::PixelFormat,
    },
    host::{MacMetalCoreVideoOutputRequest, MacMetalYuvConversion},
};

use super::macos_benchmark::{git_metadata, host_metadata, read_process_usage};

const POOL_CAPACITY: usize = 8;
const PACKET_QUEUE_CAPACITY: usize = 16;
const TARGET_BITRATE: u32 = 4_000_000;
const KEYFRAME_INTERVAL: u32 = 60;
const POLL_INTERVAL: Duration = Duration::from_millis(1);

pub(super) fn run(
    request: MacCameraCaptureRequest,
    route: &str,
    fps: u32,
    warmup_seconds: u64,
    seconds: u64,
    output_path: Option<&str>,
) -> Result<(), String> {
    if !matches!(route, "auto" | "direct" | "metal") {
        return Err(format!("invalid encode route: {route}"));
    }
    if fps == 0 {
        return Err("encode FPS must be positive".into());
    }
    if let Some(camera_fps) = request.format.and_then(|format| format.frame_rate_fps)
        && camera_fps != fps
    {
        return Err(format!(
            "camera requested {camera_fps} FPS but encoder requested {fps} FPS"
        ));
    }
    let engine = NativeMediaEngine::for_host();
    let video = engine.video();
    let mut capture = engine
        .camera()
        .start_capture("camera-encode-benchmark", request.clone())
        .map_err(|e| e.to_string())?;
    let first_frame_deadline = Instant::now() + Duration::from_secs(5);
    let first = loop {
        if let Some(frame) = capture.try_next_frame() {
            break frame;
        }
        if Instant::now() >= first_frame_deadline {
            return Err("camera did not deliver its first frame within 5 s".into());
        }
        thread::sleep(POLL_INTERVAL);
    };
    let format = first.metadata().format.clone();
    let mut config = VideoEncoderConfig::new(
        VideoCodec::H264,
        VideoCodecProfile::H264Main,
        format.width,
        format.height,
        fps,
        1,
        TARGET_BITRATE,
        KEYFRAME_INTERVAL,
        HardwareAccelerationPolicy::RequireHardware,
    )
    .map_err(|e| e.to_string())?;
    config.input_pixel_format = match route {
        "direct" => Some(format.pixel_format),
        "metal" => Some(PixelFormat::Bgra8),
        _ => None,
    };
    let (encode_request, selected) = MacVideoEncoderRequest {
        config,
        packet_queue_capacity: PACKET_QUEUE_CAPACITY,
        max_packet_bytes: 8 * 1024 * 1024,
    }
    .negotiate_native_input(&first)
    .map_err(|e| e.to_string())?;
    let (convert, reason) = match selected {
        MacVideoEncoderInputRoute::Direct => (false, "native encoder input matches source"),
        MacVideoEncoderInputRoute::MetalBgraRequested => (true, "BGRA requested explicitly"),
    };
    let input_format = if convert {
        PixelFormat::Bgra8
    } else {
        format.pixel_format
    };
    let mut encoder = video
        .open_encoder(encode_request)
        .map_err(|e| e.to_string())?;
    let gpu = if convert {
        let importer = video.open_frame_importer().map_err(|e| e.to_string())?;
        let processor = video.open_processor().map_err(|e| e.to_string())?;
        let pool = video
            .create_encoder_frame_pool(&encoder, POOL_CAPACITY)
            .map_err(|e| e.to_string())?;
        // Probe the negotiated source planes and an actual destination lease
        // before starting the measured loop. Stride may vary across buffers.
        video
            .import_native_frame(&importer, &first)
            .map_err(|e| e.to_string())?;
        let probe = pool
            .create_frame(0, first.metadata().timestamp_ns)
            .map_err(|e| e.to_string())?;
        video
            .import_native_frame(&importer, &probe)
            .map_err(|e| e.to_string())?;
        Some((importer, processor, Rc::new(pool)))
    } else {
        None
    };
    drop(first);

    let mut capture_to_dequeue = Vec::new();
    let mut capture_to_submit = Vec::new();
    let mut capture_to_packet = Vec::new();
    let mut gpu_times = Vec::new();
    let mut prepare_times = Vec::new();
    let mut submit_times = Vec::new();
    let mut waiting = BTreeSet::new();
    let mut packet_bytes = 0;
    let mut peak_waiting = 0;
    let mut peak_capture = 0;
    let mut peak_packets = 0;
    let mut measured_frames = 0;
    let mut drain =
        |encoder: &_, waiting: &mut BTreeSet<u64>, peak_packets: &mut usize, queued: usize| {
            *peak_packets = (*peak_packets).max(queued);
            let next = || -> Option<EncodedVideoPacket> { video.try_next_encoded_packet(encoder) };
            while let Some(packet) = next() {
                if waiting.remove(&packet.metadata.sequence) {
                    packet_bytes += packet.payload_len();
                    if let Some(ms) = age_ms(packet.metadata.timestamp_ns) {
                        capture_to_packet.push(ms);
                    }
                }
            }
        };

    let mut measurements = None;
    for (is_measured, duration) in [(false, warmup_seconds), (true, seconds)] {
        let start_metrics = capture.metrics();
        let start_encoder_metrics = encoder.metrics();
        let start_usage = read_process_usage()?;
        let start = Instant::now();
        let deadline = start + Duration::from_secs(duration);
        while Instant::now() < deadline {
            drain(
                &encoder,
                &mut waiting,
                &mut peak_packets,
                encoder.metrics().queue.queued,
            );
            if is_measured {
                peak_capture = peak_capture.max(capture.metrics().queue.queued);
            }
            let Some(frame) = capture.try_next_frame() else {
                thread::sleep(POLL_INTERVAL);
                continue;
            };
            let meta = frame.metadata();
            if meta.format.width != format.width
                || meta.format.height != format.height
                || meta.format.pixel_format != format.pixel_format
                || meta.format.bit_depth != format.bit_depth
                || (!convert && meta.format.colorimetry.range != format.colorimetry.range)
            {
                return Err(
                    "camera changed format; stop and reopen the negotiated encoder pipeline".into(),
                );
            }
            let timestamp = meta.timestamp_ns;
            if is_measured {
                if let Some(ms) = age_ms(timestamp) {
                    capture_to_dequeue.push(ms);
                }
                waiting.insert(meta.sequence);
                peak_waiting = peak_waiting.max(waiting.len());
                if waiting.len() > PACKET_QUEUE_CAPACITY {
                    return Err("encoder stopped keeping up with the measured input".into());
                }
                measured_frames += 1;
            }
            let prepare_start = Instant::now();
            let frame = if let Some((importer, processor, pool)) = &gpu {
                let conversion =
                    MacMetalYuvConversion::resolve_colorimetry(meta.format.colorimetry).conversion;
                let imported = video
                    .import_native_frame(importer, &frame)
                    .map_err(|e| e.to_string())?;
                let (output, timing) = video
                    .submit_processing(
                        processor,
                        MacMetalCoreVideoOutputRequest {
                            frame: imported,
                            conversion,
                            output_pool: Rc::clone(pool),
                        },
                    )
                    .map_err(|e| e.to_string())?
                    .wait_with_timing()
                    .map_err(|e| e.to_string())?;
                if is_measured {
                    if let Some(value) = timing.execution_seconds {
                        gpu_times.push(value * 1_000.0);
                    }
                }
                output.into_video_frame().map_err(|e| e.to_string())?
            } else {
                frame
            };
            if frame.cpu_bytes().is_some() {
                return Err("encoder path exposed CPU pixels".into());
            }
            if is_measured {
                prepare_times.push(prepare_start.elapsed().as_secs_f64() * 1_000.0);
                if let Some(ms) = age_ms(timestamp) {
                    capture_to_submit.push(ms);
                }
            }
            let submit_start = Instant::now();
            video
                .submit_encoder_frame(&mut encoder, &frame)
                .map_err(|e| e.to_string())?;
            if is_measured {
                submit_times.push(submit_start.elapsed().as_secs_f64() * 1_000.0);
            }
        }
        let elapsed = start.elapsed().as_secs_f64();
        if is_measured {
            measurements = Some((
                start_metrics,
                start_encoder_metrics,
                start_usage,
                read_process_usage()?,
                elapsed,
            ));
        }
    }

    let (camera_start, encoder_start, usage_start, usage_end, elapsed) =
        measurements.ok_or("missing measurement")?;
    let camera_end = capture.metrics();
    let packet_drain_deadline = Instant::now() + Duration::from_secs(3);
    while !waiting.is_empty() && Instant::now() < packet_drain_deadline {
        drain(
            &encoder,
            &mut waiting,
            &mut peak_packets,
            encoder.metrics().queue.queued,
        );
        if !waiting.is_empty() {
            thread::sleep(POLL_INTERVAL);
        }
    }
    let realtime_packets = measured_frames - waiting.len();
    capture.stop().map_err(|e| e.to_string())?;
    video
        .finish_encoder(&mut encoder)
        .map_err(|e| e.to_string())?;
    drain(
        &encoder,
        &mut waiting,
        &mut peak_packets,
        encoder.metrics().queue.queued,
    );
    let encoder_end = encoder.metrics();
    let cpu_seconds = usage_end.user_seconds + usage_end.system_seconds
        - usage_start.user_seconds
        - usage_start.system_seconds;
    let report = json!({
        "schema": "superiorteams.native-media-engine.camera-encode.v1",
        "host": host_metadata("system default", 0), "revision": git_metadata(),
        "configuration": {
            "device_id": request.device_id, "device_index": request.device_index,
            "requested_camera_mode": format!("{:?}", request.format),
            "width": format.width, "height": format.height,
            "source_format": format!("{:?}", format.pixel_format),
            "source_plane_layout": format!("{:?}", format.planes),
            "source_colorimetry": format!("{:?}", format.colorimetry),
            "source_fourcc": camera_end.last_pixel_format_fourcc.map(|code| String::from_utf8_lossy(&code.to_be_bytes()).into_owned()),
            "route": if convert { "metal" } else { "direct" },
            "requested_route": route, "route_reason": reason, "encoder_input": format!("{input_format:?}"),
            "codec": "H.264 Main", "hardware": true, "encoder_fps": fps,
            "bitrate_bps": TARGET_BITRATE, "keyframe_interval": KEYFRAME_INTERVAL,
            "warmup_seconds": warmup_seconds, "target_seconds": seconds, "measurement_seconds": elapsed,
            "capture_queue_capacity": camera_end.queue.capacity,
            "packet_queue_capacity": encoder_end.queue.capacity,
            "pool_allocation_threshold": convert.then_some(POOL_CAPACITY),
        },
        "frames": {
            "submitted": measured_frames, "packets_realtime": realtime_packets,
            "packets_including_flush": measured_frames - waiting.len(),
            "delivered_fps": realtime_packets as f64 / elapsed, "encoded_bytes": packet_bytes,
            "camera_dropped_oldest": camera_end.queue.dropped_oldest - camera_start.queue.dropped_oldest,
            "camera_rejected": camera_end.frames_rejected - camera_start.frames_rejected,
            "camera_timestamp_fallbacks": camera_end.timestamp_fallbacks - camera_start.timestamp_fallbacks,
            "encoder_dropped": encoder_end.frames_dropped - encoder_start.frames_dropped,
            "encoder_callback_errors": encoder_end.callback_errors - encoder_start.callback_errors,
            "packet_queue_full": encoder_end.queue.full - encoder_start.queue.full,
        },
        "latency_ms": {
            "capture_pts_to_dequeue": distribution(capture_to_dequeue),
            "capture_pts_to_encoder_call": distribution(capture_to_submit),
            "capture_pts_to_packet_observed": distribution(capture_to_packet),
            "dequeue_processing_wall": distribution(prepare_times),
            "encoder_call_wall": distribution(submit_times),
            "metal_compute_gpu_only": distribution(gpu_times),
        },
        "memory_and_cpu": {
            "rss_peak_bytes": usage_end.max_rss_bytes, "cpu_percent_one_core": 100.0 * cpu_seconds / elapsed,
            "capture_queue_peak_sampled": peak_capture, "packet_queue_peak_sampled": peak_packets,
            "encoder_outstanding_peak_sampled": peak_waiting,
        },
        "explicit_pixel_transfers": {
            "cpu_copy_bytes": 0, "cpu_readback_bytes": 0,
            "gpu_conversions": if convert { measured_frames } else { 0 },
            "gpu_destination_logical_bytes": if convert { measured_frames as u64 * u64::from(format.width) * u64::from(format.height) * 4 } else { 0 },
            "pool_acquisitions": if convert { measured_frames } else { 0 },
        },
    });
    let contents = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    if let Some(path) = output_path {
        fs::write(path, format!("{contents}\n")).map_err(|e| format!("{path}: {e}"))?;
    } else {
        println!("{contents}");
    }
    if measured_frames == 0 || !waiting.is_empty() {
        return Err("measurement did not deliver all submitted packets".into());
    }
    Ok(())
}

fn age_ms(timestamp_ns: u64) -> Option<f64> {
    // CoreMedia host time and CLOCK_UPTIME_RAW use macOS uptime, excluding sleep.
    // SAFETY: CLOCK_UPTIME_RAW is a supported Darwin clock identifier.
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    if unsafe { libc::clock_gettime(libc::CLOCK_UPTIME_RAW, &mut time) } != 0 {
        return None;
    }
    let now = u64::try_from(time.tv_sec)
        .ok()?
        .checked_mul(1_000_000_000)?
        .checked_add(u64::try_from(time.tv_nsec).ok()?)?;
    Some(now.checked_sub(timestamp_ns)? as f64 / 1_000_000.0)
}

fn distribution(mut samples: Vec<f64>) -> Value {
    samples.sort_unstable_by(f64::total_cmp);
    let percentile = |p: usize| samples.get((samples.len() * p).div_ceil(100).saturating_sub(1));
    json!({ "samples": samples.len(), "p50": percentile(50), "p95": percentile(95), "p99": percentile(99) })
}
