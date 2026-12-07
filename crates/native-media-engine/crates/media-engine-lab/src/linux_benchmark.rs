use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};
use superiorteams_media_engine::{
    LinuxCameraCaptureRequest, LinuxVideoDecoder, LinuxVideoDecoderRequest, LinuxVideoEncoder,
    LinuxVideoEncoderRequest, LinuxVulkanDmaBufImporter, LinuxVulkanVideoProcessRequest,
    LinuxVulkanVideoProcessor, ManagedMediaSession, MediaEngine,
    core::{
        capability::{EvidenceLevel, ResourceKind},
        clock::TimestampClockDomain,
        codec::{HardwareAccelerationPolicy, VideoCodec, VideoCodecProfile, VideoEncoderConfig},
        frame::{PixelFormat, VideoFrame},
    },
    host::LinuxV4l2Capture,
};

const CAMERA_QUEUE_CAPACITY: usize = 6;
const PACKET_QUEUE_CAPACITY: usize = 8;
const MAX_PACKET_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_BENCHMARK_RETAINED_SAMPLES: usize = 4096;
pub const MAX_BENCHMARK_NATIVE_FORMATS: usize = 16;
pub const MAX_BENCHMARK_NATIVE_FORMAT_LABEL_BYTES: usize = 128;
const RESERVOIR_RANDOM_MULTIPLIER: u64 = 2_685_821_657_736_338_717;

type ManagedLinuxCameraCapture = ManagedMediaSession<LinuxV4l2Capture>;

#[derive(Default)]
struct PhaseMetrics {
    frames: u64,
    vulkan_frames: u64,
    vulkan_fallbacks: u64,
    source_bytes_read: u64,
    row_pack_bytes_copied: u64,
    upload_bytes: u64,
    readback_bytes: u64,
    compute_dispatches: u64,
    dma_buf_direct_frames: u64,
    dma_buf_direct_refusals: u64,
    dma_buf_source_bytes_read: u64,
    dma_buf_direct_readback_bytes: u64,
    dma_buf_direct_adapter: Option<String>,
    dma_buf_direct_driver: Option<String>,
    dma_buf_direct_refusal_reason: Option<String>,
    vulkan_fallback_reason: Option<String>,
    packets: u64,
    decoded_frames: u64,
    frame_intervals_ms: BoundedMetricSamples,
    compute_submit_ms: BoundedMetricSamples,
    dma_buf_compute_submit_ms: BoundedMetricSamples,
    frame_submit_ms: BoundedMetricSamples,
    last_timestamp: Option<u64>,
    invalid_timestamps: u64,
    non_monotonic_timestamps: u64,
    unknown_clock_frames: u64,
    last_format: Option<(u32, u32, PixelFormat, u8)>,
    native_format_changes: u64,
    native_formats: BoundedNativeFormats,
}

struct ProcessUsage {
    user_seconds: f64,
    system_seconds: f64,
    high_water_rss_bytes: u64,
}

struct LinuxCameraPipeline<'a> {
    engine: &'a MediaEngine,
    processor: Option<LinuxVulkanVideoProcessor>,
    dma_buf_processor: Option<LinuxVulkanDmaBufImporter>,
    require_vulkan: bool,
    frame_rate: (u32, u32),
    encoder: Option<LinuxVideoEncoder>,
    decoder: Option<LinuxVideoDecoder>,
}

pub fn run_camera_benchmark(
    device_index: usize,
    device_id: Option<&str>,
    warmup_seconds: u64,
    measurement_seconds: u64,
    output_path: Option<&str>,
    require_vulkan: bool,
    prefer_dma_buf: bool,
) -> Result<(), String> {
    if device_id.is_some() {
        return Err("--device-id is currently supported only for macOS cameras".into());
    }
    if warmup_seconds == 0 || measurement_seconds == 0 {
        return Err("benchmark warmup and measurement durations must be greater than zero".into());
    }

    let engine = MediaEngine::for_host();
    let report = engine.diagnostics().discover_capabilities();
    let camera_paths: Vec<_> = report
        .records_for(ResourceKind::Camera)
        .filter(|record| {
            record.backend == "v4l2/pipewire" && record.evidence == EvidenceLevel::Probed
        })
        .filter_map(|record| record.facts.get("path").cloned())
        .collect();
    let path = camera_paths.get(device_index).ok_or_else(|| {
        if camera_paths.is_empty() {
            "no V4L2 camera could be opened; inspect `capabilities` for permission and device errors".to_owned()
        } else {
            format!(
                "camera index {device_index} is out of range ({} usable V4L2 cameras)",
                camera_paths.len()
            )
        }
    })?;
    let device_path = PathBuf::from(path);
    let mut capture = engine
        .camera()
        .start_capture(
            "lab-linux-camera-benchmark",
            LinuxCameraCaptureRequest {
                device_path: device_path.clone(),
                queue_capacity: CAMERA_QUEUE_CAPACITY,
                mode: None,
            },
        )
        .map_err(|error| format!("could not start {}: {error}", device_path.display()))?;

    let (processor, processor_open_error) = match engine.video().open_processor() {
        Ok(processor) => (Some(processor), None),
        Err(error) => (None, Some(error)),
    };
    if require_vulkan && processor.is_none() && !prefer_dma_buf {
        let _ = capture.stop();
        return Err(format!(
            "Vulkan processing was required but could not be opened: {}",
            processor_open_error
                .as_deref()
                .unwrap_or("no compatible adapter")
        ));
    }
    let negotiated_mode = capture.native().mode();
    let (frame_rate_numerator, frame_rate_denominator) = match (
        negotiated_mode.frame_interval_numerator,
        negotiated_mode.frame_interval_denominator,
    ) {
        (Some(interval_numerator), Some(interval_denominator))
            if interval_numerator > 0 && interval_denominator > 0 =>
        {
            (interval_denominator, interval_numerator)
        }
        _ => (30, 1),
    };

    let mut pipeline = LinuxCameraPipeline {
        engine: &engine,
        processor,
        dma_buf_processor: prefer_dma_buf.then(LinuxVulkanDmaBufImporter::default),
        require_vulkan,
        frame_rate: (frame_rate_numerator, frame_rate_denominator),
        encoder: None,
        decoder: None,
    };
    let mut warmup = PhaseMetrics::default();
    pipeline.run_phase(
        &mut capture,
        Duration::from_secs(warmup_seconds),
        &mut warmup,
    )?;
    if warmup.frames == 0 {
        let _ = capture.stop();
        return Err(format!(
            "camera delivered no frames during the {warmup_seconds}s warmup"
        ));
    }
    let mut warmup_queue_discarded = 0_u64;
    while capture.try_next_frame().is_some() {
        warmup_queue_discarded = warmup_queue_discarded.saturating_add(1);
    }

    let camera_metrics_start = capture.metrics();
    let encoder_metrics_start = pipeline.encoder.as_ref().map(LinuxVideoEncoder::metrics);
    let decoder_metrics_start = pipeline.decoder.as_ref().map(LinuxVideoDecoder::metrics);
    let process_usage_start = read_process_usage()?;
    let mut measured = PhaseMetrics::default();
    let measurement_start = Instant::now();
    pipeline.run_phase(
        &mut capture,
        Duration::from_secs(measurement_seconds),
        &mut measured,
    )?;
    if measured.frames == 0 {
        return Err(format!(
            "camera delivered no frames during the {measurement_seconds}s measurement"
        ));
    }
    let measurement_elapsed = measurement_start.elapsed();
    let process_usage_end = read_process_usage()?;
    let camera_metrics_end = capture.metrics();
    let queued_frames_discarded = camera_metrics_end.queue.queued as u64;
    capture
        .stop()
        .map_err(|error| format!("camera stop failed: {error}"))?;

    pipeline.finish(&mut measured)?;

    let negotiated = capture.negotiated_camera_format();
    let camera_metrics = capture.metrics();
    let encoder_metrics_end = pipeline.encoder.as_ref().map(LinuxVideoEncoder::metrics);
    let decoder_metrics_end = pipeline.decoder.as_ref().map(LinuxVideoDecoder::metrics);
    let elapsed_seconds = measurement_elapsed.as_secs_f64();
    let process_cpu_seconds = (process_usage_end.user_seconds + process_usage_end.system_seconds)
        - (process_usage_start.user_seconds + process_usage_start.system_seconds);
    let result = json!({
        "schema": "superiorteams.native-media-engine.linux-camera-benchmark.v1",
        "recorded_at_unix_seconds": SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| format!("system clock is before the Unix epoch: {error}"))?
            .as_secs(),
        "host": {
            "os": report.os_version,
            "architecture": report.architecture,
            "camera_path": device_path,
            "vulkan_adapter": pipeline.processor.as_ref().map(LinuxVulkanVideoProcessor::adapter_name),
            "vulkan_driver": pipeline.processor.as_ref().map(LinuxVulkanVideoProcessor::adapter_driver),
            "vulkan_backend": pipeline.processor.as_ref().map(LinuxVulkanVideoProcessor::adapter_backend),
            "vulkan_upload_processor_open_error": processor_open_error,
            "dma_buf_vulkan_adapter": measured.dma_buf_direct_adapter,
            "dma_buf_vulkan_driver": measured.dma_buf_direct_driver,
        },
        "configuration": {
            "warmup_seconds": warmup_seconds,
            "measurement_seconds_requested": measurement_seconds,
            "measurement_seconds_actual": elapsed_seconds,
            "camera_queue_capacity": CAMERA_QUEUE_CAPACITY,
            "negotiated_frame_interval": {
                "numerator": negotiated_mode.frame_interval_numerator,
                "denominator": negotiated_mode.frame_interval_denominator,
            },
            "encoder": "H.264 Baseline, PreferHardware, 2 Mbps",
            "encoder_frame_rate": {
                "numerator": frame_rate_numerator,
                "denominator": frame_rate_denominator,
            },
            "dma_buf_import": if prefer_dma_buf {
                "preferred; unsupported frames use the measured upload/CPU fallback"
            } else {
                "not attempted; Vulkan compute uses the mapped CPU frame path"
            },
        },
        "capture": {
            "width": negotiated.as_ref().map(|format| format.width),
            "height": negotiated.as_ref().map(|format| format.height),
            "pixel_format": negotiated
                .as_ref()
                .map(|format| format!("{:?}", format.pixel_format)),
            "bit_depth": negotiated.as_ref().map(|format| format.bit_depth),
            "frames_received_during_measurement": camera_metrics_end.frames_received.saturating_sub(camera_metrics_start.frames_received),
            "frames_rejected_during_measurement": camera_metrics_end.frames_rejected.saturating_sub(camera_metrics_start.frames_rejected),
            "queue_drops_during_measurement": camera_metrics_end.queue.dropped_oldest.saturating_sub(camera_metrics_start.queue.dropped_oldest),
            "queued_frames_discarded_after_measurement": queued_frames_discarded,
            "native_format_changes": measured.native_format_changes,
            "native_formats_observed": measured.native_formats.retained_formats(),
            "native_format_observations_not_retained": measured
                .native_formats
                .unretained_observations(),
            "native_format_labels_truncated": measured
                .native_formats
                .truncated_labels_retained(),
            "owned_cpu_copy_bytes_total": camera_metrics.owned_cpu_copy_bytes,
            "driver_monotonic_timestamps_total": camera_metrics.driver_monotonic_timestamps,
            "fallback_timestamps_total": camera_metrics.fallback_timestamps,
            "invalid_or_non_monotonic_timestamps": measured.invalid_timestamps + measured.non_monotonic_timestamps,
            "unknown_clock_frames": measured.unknown_clock_frames,
            "timestamp_interval_ms": measured.frame_intervals_ms.summary(),
        },
        "video_processing": {
            "path": if prefer_dma_buf {
                "prefer native DMA-BUF Vulkan compute; measured upload/CPU fallback"
            } else if pipeline.processor.is_some() {
                "Vulkan compute YUYV to NV12 from mapped CPU frame"
            } else {
                "CPU codec fallback"
            },
            "frames_processed": measured.vulkan_frames,
            "processor_fallbacks": measured.vulkan_fallbacks,
            "dma_buf_direct_frames": measured.dma_buf_direct_frames,
            "dma_buf_direct_refusals": measured.dma_buf_direct_refusals,
            "dma_buf_direct_refusal_reason": measured.dma_buf_direct_refusal_reason,
            "dma_buf_source_bytes_read_by_shader": measured.dma_buf_source_bytes_read,
            "dma_buf_direct_readback_bytes": measured.dma_buf_direct_readback_bytes,
            "fallback_reason": if prefer_dma_buf {
                measured.dma_buf_direct_refusal_reason.clone()
            } else if pipeline.processor.is_some() {
                measured.vulkan_fallback_reason.clone()
            } else {
                processor_open_error.clone()
            },
            "compute_dispatches": measured.compute_dispatches,
            "compute_submit_wall_ms": measured.compute_submit_ms.summary(),
            "dma_buf_direct_compute_wall_ms": measured.dma_buf_compute_submit_ms.summary(),
            "source_bytes_read": measured.source_bytes_read,
            "row_pack_bytes_copied": measured.row_pack_bytes_copied,
            "upload_bytes": measured.upload_bytes,
            "readback_bytes": measured.readback_bytes,
        },
        "codec": {
            "encoder_backend": pipeline.encoder.as_ref().map(|encoder| format!("{:?}", encoder.backend())),
            "encoder_frames_submitted": metric_delta(
                encoder_metrics_start.as_ref().map(|metrics| metrics.frames_submitted),
                encoder_metrics_end.as_ref().map(|metrics| metrics.frames_submitted),
            ),
            "encoder_frames_output": metric_delta(
                encoder_metrics_start.as_ref().map(|metrics| metrics.frames_output),
                encoder_metrics_end.as_ref().map(|metrics| metrics.frames_output),
            ),
            "encoder_frames_dropped": metric_delta(
                encoder_metrics_start.as_ref().map(|metrics| metrics.frames_dropped),
                encoder_metrics_end.as_ref().map(|metrics| metrics.frames_dropped),
            ),
            "encoder_source_bytes_read": metric_delta(
                encoder_metrics_start.as_ref().map(|metrics| metrics.source_bytes_read),
                encoder_metrics_end.as_ref().map(|metrics| metrics.source_bytes_read),
            ),
            "encoder_conversion_bytes_written": metric_delta(
                encoder_metrics_start.as_ref().map(|metrics| metrics.conversion_bytes_written),
                encoder_metrics_end.as_ref().map(|metrics| metrics.conversion_bytes_written),
            ),
            "encoded_packet_bytes_copied": metric_delta(
                encoder_metrics_start.as_ref().map(|metrics| metrics.encoded_packet_bytes_copied),
                encoder_metrics_end.as_ref().map(|metrics| metrics.encoded_packet_bytes_copied),
            ),
            "encoder_hardware_fallback_reason": pipeline.encoder.as_ref().and_then(|encoder| encoder.metrics().hardware_fallback_reason),
            "encoder_packet_count": measured.packets,
            "decoder_backend": pipeline.decoder.as_ref().map(|decoder| format!("{:?}", decoder.backend())),
            "decoder_output_frames": metric_delta(
                decoder_metrics_start.as_ref().map(|metrics| metrics.frames_output),
                decoder_metrics_end.as_ref().map(|metrics| metrics.frames_output),
            ),
            "decoder_frames_dropped": metric_delta(
                decoder_metrics_start.as_ref().map(|metrics| metrics.frames_dropped),
                decoder_metrics_end.as_ref().map(|metrics| metrics.frames_dropped),
            ),
            "decoder_hardware_fallback_reason": pipeline.decoder.as_ref().and_then(|decoder| decoder.hardware_fallback_reason().map(str::to_owned)),
            "decoded_frames_observed": measured.decoded_frames,
        },
        "performance": {
            "input_frames": measured.frames,
            "throughput_fps": if elapsed_seconds > 0.0 { measured.frames as f64 / elapsed_seconds } else { 0.0 },
            "process_cpu_seconds": process_cpu_seconds,
            "process_cpu_percent_of_one_core": if elapsed_seconds > 0.0 { process_cpu_seconds / elapsed_seconds * 100.0 } else { 0.0 },
            "process_max_rss_bytes": process_usage_end.high_water_rss_bytes,
            "process_max_rss_delta_bytes": process_usage_end.high_water_rss_bytes.saturating_sub(process_usage_start.high_water_rss_bytes),
            "per_frame_submit_wall_ms": measured.frame_submit_ms.summary(),
        },
        "warmup": {
            "frames": warmup.frames,
            "queued_frames_discarded_before_measurement": warmup_queue_discarded,
            "vulkan_frames": warmup.vulkan_frames,
            "dma_buf_direct_frames": warmup.dma_buf_direct_frames,
            "dma_buf_direct_refusals": warmup.dma_buf_direct_refusals,
            "encoded_packets": warmup.packets,
            "decoded_frames": warmup.decoded_frames,
        },
        "profile_status": "measurement only; no approved Linux performance threshold",
    });

    print_summary(&result);
    if let Some(path) = output_path {
        write_report(Path::new(path), &result)?;
    }
    Ok(())
}

impl LinuxCameraPipeline<'_> {
    fn run_phase(
        &mut self,
        capture: &mut ManagedLinuxCameraCapture,
        duration: Duration,
        phase: &mut PhaseMetrics,
    ) -> Result<(), String> {
        let deadline = Instant::now() + duration;
        while Instant::now() < deadline {
            let Some(frame) = capture.try_next_frame() else {
                thread::sleep(Duration::from_millis(2));
                continue;
            };
            self.process_frame(frame, phase)?;
            while Instant::now() < deadline {
                let Some(frame) = capture.try_next_frame() else {
                    break;
                };
                self.process_frame(frame, phase)?;
            }
        }
        Ok(())
    }

    fn process_frame(&mut self, frame: VideoFrame, phase: &mut PhaseMetrics) -> Result<(), String> {
        let frame_started = Instant::now();
        if matches!(
            frame.metadata().clock_domain,
            TimestampClockDomain::SystemMonotonic
        ) {
            if let Some(previous) = phase.last_timestamp {
                let current = frame.metadata().timestamp_ns;
                if current > previous {
                    phase
                        .frame_intervals_ms
                        .observe((current - previous) as f64 / 1_000_000.0);
                } else {
                    phase.non_monotonic_timestamps =
                        phase.non_monotonic_timestamps.saturating_add(1);
                }
            }
            phase.last_timestamp = Some(frame.metadata().timestamp_ns);
        } else {
            phase.unknown_clock_frames = phase.unknown_clock_frames.saturating_add(1);
            if frame.metadata().timestamp_ns == 0 {
                phase.invalid_timestamps = phase.invalid_timestamps.saturating_add(1);
            }
        }

        let metadata = frame.metadata();
        let native_format = (
            metadata.format.width,
            metadata.format.height,
            metadata.format.pixel_format,
            metadata.format.bit_depth,
        );
        if phase
            .last_format
            .is_some_and(|previous| previous != native_format)
        {
            phase.native_format_changes = phase.native_format_changes.saturating_add(1);
        }
        phase.last_format = Some(native_format);
        phase.native_formats.observe(format!(
            "{}x{} {:?} {}-bit",
            native_format.0, native_format.1, native_format.2, native_format.3
        ));

        let direct_processed = if let Some(processor) = self.dma_buf_processor.as_ref() {
            let compute_started = Instant::now();
            match self
                .engine
                .video()
                .submit_native_processing(processor, &frame)
            {
                Ok(submission) => {
                    let compute_ms = compute_started.elapsed().as_secs_f64() * 1_000.0;
                    phase.compute_submit_ms.observe(compute_ms);
                    phase.dma_buf_compute_submit_ms.observe(compute_ms);
                    phase.vulkan_frames = phase
                        .vulkan_frames
                        .saturating_add(submission.metrics.frames_processed);
                    phase.dma_buf_direct_frames = phase
                        .dma_buf_direct_frames
                        .saturating_add(submission.metrics.frames_processed);
                    phase.dma_buf_source_bytes_read = phase
                        .dma_buf_source_bytes_read
                        .saturating_add(submission.metrics.dma_buf_source_bytes_read);
                    phase.dma_buf_direct_readback_bytes = phase
                        .dma_buf_direct_readback_bytes
                        .saturating_add(submission.metrics.readback_bytes);
                    phase.readback_bytes = phase
                        .readback_bytes
                        .saturating_add(submission.metrics.readback_bytes);
                    phase.compute_dispatches = phase
                        .compute_dispatches
                        .saturating_add(submission.metrics.compute_dispatches);
                    phase
                        .dma_buf_direct_adapter
                        .get_or_insert_with(|| submission.metrics.adapter_name.clone());
                    phase
                        .dma_buf_direct_driver
                        .get_or_insert_with(|| submission.metrics.adapter_driver.clone());
                    Some(submission.frame)
                }
                Err(error) => {
                    phase.dma_buf_direct_refusals = phase.dma_buf_direct_refusals.saturating_add(1);
                    if phase.dma_buf_direct_refusal_reason.is_none() {
                        eprintln!("direct DMA-BUF processing fallback: {error}");
                        phase.dma_buf_direct_refusal_reason = Some(error);
                    }
                    None
                }
            }
        } else {
            None
        };

        let processed = if let Some(frame) = direct_processed {
            frame
        } else if let Some(processor) = self.processor.as_ref() {
            let compute_started = Instant::now();
            match self.engine.video().submit_processing(
                processor,
                LinuxVulkanVideoProcessRequest {
                    frame: frame.clone(),
                },
            ) {
                Ok(submission) => {
                    phase
                        .compute_submit_ms
                        .observe(compute_started.elapsed().as_secs_f64() * 1_000.0);
                    phase.vulkan_frames = phase
                        .vulkan_frames
                        .saturating_add(submission.metrics.frames_processed);
                    phase.source_bytes_read = phase
                        .source_bytes_read
                        .saturating_add(submission.metrics.source_bytes_read);
                    phase.row_pack_bytes_copied = phase
                        .row_pack_bytes_copied
                        .saturating_add(submission.metrics.row_pack_bytes_copied);
                    phase.upload_bytes = phase
                        .upload_bytes
                        .saturating_add(submission.metrics.upload_bytes);
                    phase.readback_bytes = phase
                        .readback_bytes
                        .saturating_add(submission.metrics.readback_bytes);
                    phase.compute_dispatches = phase
                        .compute_dispatches
                        .saturating_add(submission.metrics.compute_dispatches);
                    submission.frame
                }
                Err(error) => {
                    if self.require_vulkan {
                        return Err(format!("required Vulkan processing failed: {error}"));
                    }
                    phase.vulkan_fallbacks = phase.vulkan_fallbacks.saturating_add(1);
                    if phase.vulkan_fallback_reason.is_none() {
                        eprintln!("Vulkan processing fallback: {error}");
                        phase.vulkan_fallback_reason = Some(error);
                    }
                    frame
                }
            }
        } else {
            if self.require_vulkan {
                return Err(format!(
                    "required Vulkan processing is unavailable after direct DMA-BUF refusal: {}",
                    phase
                        .dma_buf_direct_refusal_reason
                        .as_deref()
                        .unwrap_or("no Vulkan processor")
                ));
            }
            phase.vulkan_fallbacks = phase.vulkan_fallbacks.saturating_add(1);
            frame
        };

        if self.encoder.is_none() {
            let format = &processed.metadata().format;
            if format.width % 2 != 0 || format.height % 2 != 0 {
                return Err(format!(
                    "camera negotiated an odd frame size {}x{}, unsupported by H.264 I420",
                    format.width, format.height
                ));
            }
            let config = VideoEncoderConfig::new(
                VideoCodec::H264,
                VideoCodecProfile::H264Baseline,
                format.width,
                format.height,
                self.frame_rate.0,
                self.frame_rate.1,
                2_000_000,
                30,
                HardwareAccelerationPolicy::PreferHardware,
            )
            .map_err(|error| error.to_string())?;
            self.encoder = Some(
                self.engine
                    .video()
                    .open_encoder(LinuxVideoEncoderRequest {
                        config,
                        packet_queue_capacity: PACKET_QUEUE_CAPACITY,
                        max_packet_bytes: MAX_PACKET_BYTES,
                    })
                    .map_err(|error| error.to_string())?,
            );
        }
        let encoder = self
            .encoder
            .as_mut()
            .ok_or_else(|| "H.264 encoder did not open".to_owned())?;
        self.engine
            .video()
            .submit_encoder_frame(encoder, &processed)
            .map_err(|error| format!("H.264 encode failed: {error}"))?;
        drain_encoded_packets(
            self.engine,
            encoder,
            &mut self.decoder,
            &mut phase.packets,
            &mut phase.decoded_frames,
        )?;
        phase.frames = phase.frames.saturating_add(1);
        phase
            .frame_submit_ms
            .observe(frame_started.elapsed().as_secs_f64() * 1_000.0);
        Ok(())
    }

    fn finish(&mut self, phase: &mut PhaseMetrics) -> Result<(), String> {
        if let Some(encoder) = self.encoder.as_mut() {
            self.engine
                .video()
                .finish_encoder(encoder)
                .map_err(|error| format!("H.264 encoder flush failed: {error}"))?;
            drain_encoded_packets(
                self.engine,
                encoder,
                &mut self.decoder,
                &mut phase.packets,
                &mut phase.decoded_frames,
            )?;
        }
        if let Some(decoder) = self.decoder.as_mut() {
            self.engine
                .video()
                .finish_decoder(decoder)
                .map_err(|error| format!("H.264 decoder flush failed: {error}"))?;
            while self
                .engine
                .video()
                .try_next_decoded_frame(decoder)
                .is_some()
            {
                phase.decoded_frames = phase.decoded_frames.saturating_add(1);
            }
        }
        Ok(())
    }
}

fn drain_encoded_packets(
    engine: &MediaEngine,
    encoder: &LinuxVideoEncoder,
    decoder: &mut Option<LinuxVideoDecoder>,
    packet_count: &mut u64,
    decoded_count: &mut u64,
) -> Result<(), String> {
    while let Some(packet) = engine.video().try_next_encoded_packet(encoder) {
        if decoder.is_none() {
            let stream_config = encoder
                .stream_config()
                .ok_or_else(|| "H.264 output arrived before stream configuration".to_owned())?;
            *decoder = Some(
                engine
                    .video()
                    .open_decoder(LinuxVideoDecoderRequest {
                        stream_config,
                        acceleration: HardwareAccelerationPolicy::PreferHardware,
                        frame_queue_capacity: PACKET_QUEUE_CAPACITY,
                    })
                    .map_err(|error| error.to_string())?,
            );
        }
        let decoder = decoder
            .as_mut()
            .ok_or_else(|| "H.264 decoder did not open".to_owned())?;
        engine
            .video()
            .submit_decoder_packet(decoder, &packet)
            .map_err(|error| format!("H.264 decode failed: {error}"))?;
        *packet_count = packet_count.saturating_add(1);
        while engine.video().try_next_decoded_frame(decoder).is_some() {
            *decoded_count = decoded_count.saturating_add(1);
        }
    }
    Ok(())
}

fn read_process_usage() -> Result<ProcessUsage, String> {
    let stat = fs::read_to_string("/proc/self/stat")
        .map_err(|error| format!("could not read process CPU time: {error}"))?;
    let fields = stat
        .rsplit_once(')')
        .ok_or_else(|| "unexpected format in /proc/self/stat".to_owned())?
        .1
        .split_whitespace()
        .collect::<Vec<_>>();
    let user_ticks = fields
        .get(11)
        .ok_or_else(|| "process user time is missing from /proc/self/stat".to_owned())?
        .parse::<u64>()
        .map_err(|error| format!("invalid process user time: {error}"))?;
    let system_ticks = fields
        .get(12)
        .ok_or_else(|| "process system time is missing from /proc/self/stat".to_owned())?
        .parse::<u64>()
        .map_err(|error| format!("invalid process system time: {error}"))?;
    let ticks_per_second = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if ticks_per_second <= 0 {
        return Err("could not determine Linux process clock tick rate".into());
    }
    let status = fs::read_to_string("/proc/self/status")
        .map_err(|error| format!("could not read process RSS high-water: {error}"))?;
    let high_water_kib = status
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:")?.split_whitespace().next())
        .ok_or_else(|| "VmHWM is missing from /proc/self/status".to_owned())?
        .parse::<u64>()
        .map_err(|error| format!("invalid process VmHWM: {error}"))?;
    Ok(ProcessUsage {
        user_seconds: user_ticks as f64 / ticks_per_second as f64,
        system_seconds: system_ticks as f64 / ticks_per_second as f64,
        high_water_rss_bytes: high_water_kib.saturating_mul(1024),
    })
}

/// Bounded online latency statistics. Percentiles use deterministic reservoir
/// sampling after the fixed sample capacity is reached; count, mean, minimum,
/// and maximum continue to cover every finite observation.
#[derive(Clone, Debug)]
pub struct BoundedMetricSamples {
    reservoir: Vec<f64>,
    observations: u64,
    invalid_observations: u64,
    minimum: Option<f64>,
    maximum: Option<f64>,
    mean: f64,
    random_state: u64,
}

/// Keeps the benchmark's human-readable format inventory finite even if a
/// broken source reports a new mode for every frame.
#[derive(Clone, Debug, Default)]
pub struct BoundedNativeFormats {
    formats: BTreeSet<String>,
    unretained_observations: u64,
    truncated_labels_retained: u64,
}

impl BoundedNativeFormats {
    pub fn observe(&mut self, mut format: String) {
        let truncated = format.len() > MAX_BENCHMARK_NATIVE_FORMAT_LABEL_BYTES;
        if truncated {
            let retained_bytes = MAX_BENCHMARK_NATIVE_FORMAT_LABEL_BYTES - 3;
            let mut boundary = retained_bytes;
            while !format.is_char_boundary(boundary) {
                boundary -= 1;
            }
            format.truncate(boundary);
            format.push_str("...");
        }
        if self.formats.contains(&format) {
            return;
        }
        if self.formats.len() < MAX_BENCHMARK_NATIVE_FORMATS {
            if truncated {
                self.truncated_labels_retained = self.truncated_labels_retained.saturating_add(1);
            }
            self.formats.insert(format);
        } else {
            self.unretained_observations = self.unretained_observations.saturating_add(1);
        }
    }

    pub fn retained_formats(&self) -> Vec<&str> {
        self.formats.iter().map(String::as_str).collect()
    }

    pub fn unretained_observations(&self) -> u64 {
        self.unretained_observations
    }

    pub fn truncated_labels_retained(&self) -> u64 {
        self.truncated_labels_retained
    }
}

impl Default for BoundedMetricSamples {
    fn default() -> Self {
        Self {
            reservoir: Vec::with_capacity(MAX_BENCHMARK_RETAINED_SAMPLES),
            observations: 0,
            invalid_observations: 0,
            minimum: None,
            maximum: None,
            mean: 0.0,
            random_state: 0x9e37_79b9_7f4a_7c15,
        }
    }
}

impl BoundedMetricSamples {
    pub fn observe(&mut self, value: f64) {
        if !value.is_finite() {
            self.invalid_observations = self.invalid_observations.saturating_add(1);
            return;
        }

        let next_observation = self.observations.saturating_add(1);
        self.observations = next_observation;
        self.minimum = Some(self.minimum.map_or(value, |minimum| minimum.min(value)));
        self.maximum = Some(self.maximum.map_or(value, |maximum| maximum.max(value)));
        let observation_count = next_observation as f64;
        if next_observation == 1 {
            self.mean = value;
        } else {
            let previous_weight = (next_observation - 1) as f64 / observation_count;
            self.mean = self.mean * previous_weight + value / observation_count;
        }

        if self.reservoir.len() < MAX_BENCHMARK_RETAINED_SAMPLES {
            self.reservoir.push(value);
            return;
        }

        let replacement = self.next_random() % next_observation;
        if replacement < MAX_BENCHMARK_RETAINED_SAMPLES as u64 {
            self.reservoir[replacement as usize] = value;
        }
    }

    pub fn retained_sample_count(&self) -> usize {
        self.reservoir.len()
    }

    pub fn summary(&self) -> Value {
        let mut sorted = self.reservoir.clone();
        sorted.sort_by(f64::total_cmp);
        let has_samples = !sorted.is_empty();
        json!({
            "count": self.observations,
            "sample_count": sorted.len(),
            "percentiles_estimated": self.observations > sorted.len() as u64,
            "invalid_observations": self.invalid_observations,
            "p50": has_samples.then(|| percentile(&sorted, 0.50)),
            "p95": has_samples.then(|| percentile(&sorted, 0.95)),
            "minimum": self.minimum,
            "mean": (self.observations > 0).then_some(self.mean),
            "max": self.maximum,
        })
    }

    fn next_random(&mut self) -> u64 {
        self.random_state ^= self.random_state >> 12;
        self.random_state ^= self.random_state << 25;
        self.random_state ^= self.random_state >> 27;
        self.random_state.wrapping_mul(RESERVOIR_RANDOM_MULTIPLIER)
    }
}

pub fn distribution(samples: &[f64]) -> Value {
    let mut distribution = BoundedMetricSamples::default();
    for sample in samples {
        distribution.observe(*sample);
    }
    distribution.summary()
}

pub fn percentile(sorted: &[f64], percentile: f64) -> f64 {
    let rank = (sorted.len() as f64 * percentile).ceil() as usize;
    sorted[rank.saturating_sub(1).min(sorted.len() - 1)]
}

fn metric_delta(start: Option<u64>, end: Option<u64>) -> Option<u64> {
    Some(end?.saturating_sub(start?))
}

fn print_summary(report: &Value) {
    let encoder = report["codec"]["encoder_backend"]
        .as_str()
        .unwrap_or("unavailable");
    let decoder = report["codec"]["decoder_backend"]
        .as_str()
        .unwrap_or("unavailable");
    println!(
        "Linux camera benchmark: {}",
        report["configuration"]["measurement_seconds_actual"]
    );
    println!("Input frames: {}", report["performance"]["input_frames"]);
    println!(
        "Throughput: {} FPS",
        report["performance"]["throughput_fps"]
    );
    println!(
        "Vulkan compute frames/fallbacks: {}/{}",
        report["video_processing"]["frames_processed"],
        report["video_processing"]["processor_fallbacks"]
    );
    if report["video_processing"]["dma_buf_direct_frames"]
        .as_u64()
        .unwrap_or_default()
        > 0
        || report["video_processing"]["dma_buf_direct_refusals"]
            .as_u64()
            .unwrap_or_default()
            > 0
    {
        let direct_compute = &report["video_processing"]["dma_buf_direct_compute_wall_ms"];
        let percentile_method = if direct_compute["percentiles_estimated"]
            .as_bool()
            .unwrap_or(false)
        {
            "estimated"
        } else {
            "exact"
        };
        println!(
            "Direct DMA-BUF frames/refusals: {}/{}; shader input: {} bytes; direct compute p50/p95: {}/{} ms ({percentile_method}, {}/{} samples)",
            report["video_processing"]["dma_buf_direct_frames"],
            report["video_processing"]["dma_buf_direct_refusals"],
            report["video_processing"]["dma_buf_source_bytes_read_by_shader"],
            direct_compute["p50"],
            direct_compute["p95"],
            direct_compute["sample_count"],
            direct_compute["count"]
        );
    }
    println!(
        "H.264 encoder/decoder: {encoder}/{decoder}; decoded frames: {}",
        report["codec"]["decoded_frames_observed"]
    );
    println!(
        "CPU: {}% of one core; RSS high-water: {} bytes",
        report["performance"]["process_cpu_percent_of_one_core"],
        report["performance"]["process_max_rss_bytes"]
    );
}

fn write_report(path: &Path, report: &Value) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(report)
        .map_err(|error| format!("could not serialize benchmark report: {error}"))?;
    fs::write(path, bytes).map_err(|error| {
        format!(
            "could not write benchmark report to {}: {error}",
            path.display()
        )
    })
}
