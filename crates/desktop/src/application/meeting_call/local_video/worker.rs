//! Worker for local video.
use super::*;

impl LocalVideoWorker {
    pub(in crate::application::meeting_call) fn start(
        kind: LocalVideoKind,
        generation: u64,
        current_camera_generation: Option<Arc<AtomicU64>>,
        source: VideoSourceId,
        events: mpsc::Sender<LocalVideoEvent>,
        failures: mpsc::UnboundedSender<LocalVideoFailure>,
        media_effects: Option<Arc<native_media_effects::NativeMediaEffects>>,
    ) -> Result<Self, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = stop.clone();
        let force_keyframe = Arc::new(AtomicBool::new(false));
        let worker_force_keyframe = force_keyframe.clone();
        let max_bitrate_bps = Arc::new(AtomicU64::new(0));
        let worker_max_bitrate_bps = max_bitrate_bps.clone();
        let max_fs = Arc::new(AtomicU32::new(0));
        let worker_max_fs = max_fs.clone();
        let (ready_tx, ready_rx) = sync_channel(1);
        let worker = thread::Builder::new()
            .name(match kind {
                LocalVideoKind::Camera => "superior-media-camera".into(),
                LocalVideoKind::Screen => "superior-media-screen".into(),
            })
            .spawn(move || {
                let is_current = || {
                    !worker_stop.load(Ordering::Acquire)
                        && current_camera_generation.as_ref().is_none_or(|current| {
                            current.load(Ordering::Acquire) == generation
                        })
                };
                let effects_config = local_video_effects_config(kind, media_effects.as_ref());
                let mut effects_identity = effects_config
                    .as_ref()
                    .map(local_video_effects_identity);
                let mut encoder_effects_enabled =
                    local_video_effects_enabled(effects_config.as_ref());
                let setup = open_local_video_pipeline(
                    kind,
                    generation,
                    source,
                    encoder_effects_enabled,
                    &is_current,
                );
                let (mut capture, first_frame, first_frame_captured_at, mut encoder) = match setup {
                    Ok(pipeline) => pipeline,
                    Err(error) => {
                        let _ = ready_tx.send(Err(error));
                        return;
                    }
                };
                let mut encoder_format = local_video_format_signature(&first_frame);
                // The initial pipeline is opened with the default bitrate and
                // no Teams max-fs constraint. Track its actual dimensions/rate.
                let mut encoder_dimensions = (
                    first_frame.metadata().format.width,
                    first_frame.metadata().format.height,
                );
                let mut encoder_target_bitrate_bps = local_video_target_bitrate_bps(
                    encoder_dimensions.0,
                    encoder_dimensions.1,
                    None,
                );
                let mut encoder_parameter_sets = Bytes::new();
                let mut effects_route = LocalVideoEffectsRoute::Bypass;
                match configure_local_video_effects(
                    encoder.as_mut(),
                    effects_config.as_ref(),
                    media_effects.as_ref(),
                    effects_route,
                ) {
                    Ok(route) => effects_route = route,
                    Err(detail) => {
                        effects_route = LocalVideoEffectsRoute::Bypass;
                        trace_video_effect_configuration_failure(kind, generation, &detail);
                    }
                }
                let video_io = NativeMediaEngine::for_host().realtime_video_io();
                if !is_current() {
                    drop(first_frame);
                    let _ = capture.stop();
                    let _ = encoder.finish();
                    let _ = ready_tx.send(Err("video capture was cancelled".into()));
                    return;
                }
                if ready_tx.send(Ok(())).is_err() {
                    drop(first_frame);
                    let _ = capture.stop();
                    let _ = encoder.finish();
                    return;
                }

                let mut frame = Some((first_frame, first_frame_captured_at));
                let mut last_camera_preview_at = None;
                let mut captured_frames = 0_u64;
                let mut encoded_frames = 0_u64;
                let mut queued_packets = 0_u64;
                let mut encode_time = Duration::ZERO;
                let mut max_encode_time = Duration::ZERO;
                let mut queue_wait = Duration::ZERO;
                let mut last_video_report_at = StdInstant::now();
                #[cfg(feature = "dev-profiling")]
                let trace_video_latency = crate::startup_trace::meeting_enabled();
                #[cfg(feature = "dev-profiling")]
                let mut capture_to_encode_samples = VideoLatencySamples::default();
                #[cfg(feature = "dev-profiling")]
                let mut encode_samples = VideoLatencySamples::default();
                #[cfg(feature = "dev-profiling")]
                let mut packetization_samples = VideoLatencySamples::default();
                #[cfg(feature = "dev-profiling")]
                let mut event_queue_wait_samples = VideoLatencySamples::default();
                let mut first_keyframe_reported = false;
                let mut submissions = super::submissions::EncoderSubmissions::default();
                let mut output_waiting_for_idr = false;
                let mut last_output_recovery_request = None::<StdInstant>;
                let mut captured_preview = None;
                let mut event_queue_drops = 0_u64;
                #[cfg(feature = "dev-profiling")]
                let mut capture_to_output_samples = VideoLatencySamples::default();
                while is_current() {
                    // Hardware encoders can publish asynchronously between
                    // captures. Drain before checking for a new raw frame.
                    while let Some(packet) = encoder.try_next_packet() {
                        let submission = submissions.take(packet.metadata.sequence);
                        if submission.is_none_or(|(_, skipped)| skipped > 0) {
                            if !output_waiting_for_idr {
                                worker_force_keyframe.store(true, Ordering::Release);
                            }
                            output_waiting_for_idr = true;
                            #[cfg(feature = "dev-profiling")]
                            if trace_video_latency {
                                crate::startup_trace::meeting_event(
                                    "meeting_video_encoder_gap", generation, "meeting-call",
                                    &format!("sequence={} missing_outputs={} action=wait_for_idr",
                                        packet.metadata.sequence,
                                        submission.map_or_else(|| "unknown".to_owned(), |(_, n)| n.to_string())),
                                );
                            }
                        }
                        let Some((packet_captured_at, _)) = submission else { continue; };
                        #[cfg(feature = "dev-profiling")]
                        if trace_video_latency {
                            capture_to_output_samples.record(packet_captured_at.elapsed());
                        }
                        #[cfg(feature = "dev-profiling")]
                        let packetization_started_at = StdInstant::now();
                        let mut payload = bytes::BytesMut::with_capacity(packet.payload_len());
                        for segment in packet.segments() {
                            payload.extend_from_slice(segment);
                        }
                        let Some(stream_config) = encoder.stream_config() else {
                            let _ = failures.send(LocalVideoFailure {
                                kind,
                                generation,
                                stage: "encoder_stream_config",
                                detail: String::from(
                                    "video encoder did not publish its H.264 stream configuration",
                                ),
                            });
                            worker_stop.store(true, Ordering::Release);
                            break;
                        };
                        let payload = match length_prefixed_h264_to_annex_b(
                            &payload,
                            stream_config.nal_unit_length_bytes(),
                        ) {
                            Ok(payload) => payload,
                            Err(detail) => {
                                let _ = failures.send(LocalVideoFailure {
                                    kind,
                                    generation,
                                    stage: "packet_format",
                                    detail,
                                });
                                worker_stop.store(true, Ordering::Release);
                                break;
                            }
                        };
                        if encoder_parameter_sets.is_empty() {
                            encoder_parameter_sets = h264_stream_config_parameter_sets(&stream_config);
                        }
                        // Recovery requires an actual IDR, not merely an intra-frame hint.
                        let keyframe = annex_b_contains_nal_type(&payload, 5);
                        if output_waiting_for_idr && !keyframe {
                            continue;
                        }
                        let payload = if keyframe && !encoder_parameter_sets.is_empty() {
                            Bytes::from(with_h264_parameter_sets(
                                &payload,
                                &encoder_parameter_sets,
                            ))
                        } else {
                            payload
                        };
                        if keyframe && !first_keyframe_reported {
                            first_keyframe_reported = true;
                            let sps_hex = encoder_parameter_sets
                                .iter()
                                .take(12)
                                .map(|b| format!("{b:02x}"))
                                .collect::<String>();
                            crate::startup_trace::meeting_event(
                                "meeting_video_encoder_output",
                                generation,
                                "meeting-call",
                                &format!(
                                    "kind={} width={} height={} bytes={} keyframe={} idr={} sps={} pps={} parameter_sets={} sps_hex={}",
                                    if kind == LocalVideoKind::Camera {
                                        "camera"
                                    } else {
                                        "screen"
                                    },
                                    encoder_dimensions.0,
                                    encoder_dimensions.1,
                                    payload.len(),
                                    keyframe,
                                    annex_b_contains_nal_type(&payload, 5),
                                    annex_b_contains_nal_type(&payload, 7),
                                    annex_b_contains_nal_type(&payload, 8),
                                    !encoder_parameter_sets.is_empty(),
                                    sps_hex,
                                ),
                            );
                        }
                        let duration = Duration::from_nanos(packet.metadata.duration_ns.max(1));
                        let (preview, preview_timestamp_ms) = captured_preview
                            .take()
                            .map_or((None, 0), |(preview, timestamp_ms)| (Some(preview), timestamp_ms));
                        let event = LocalVideoEvent::Packet {
                            kind,
                            generation,
                            data: payload,
                            duration,
                            preview,
                            timestamp_ms: preview_timestamp_ms,
                            captured_at: packet_captured_at,
                            keyframe,
                        };
                        #[cfg(feature = "dev-profiling")]
                        if trace_video_latency {
                            packetization_samples.record(packetization_started_at.elapsed());
                        }
                        let queue_started_at = StdInstant::now();
                        if kind == LocalVideoKind::Camera {
                            match events.try_send(event) {
                                Ok(()) => {
                                    queued_packets = queued_packets.saturating_add(1);
                                    if keyframe {
                                        output_waiting_for_idr = false;
                                    }
                                }
                                Err(mpsc::error::TrySendError::Full(_)) => {
                                    if !output_waiting_for_idr {
                                        worker_force_keyframe.store(true, Ordering::Release);
                                    }
                                    output_waiting_for_idr = true;
                                    event_queue_drops += 1;
                                }
                                Err(mpsc::error::TrySendError::Closed(_)) => {
                                    worker_stop.store(true, Ordering::Release);
                                }
                            }
                        } else if events.blocking_send(event).is_ok() {
                            queued_packets = queued_packets.saturating_add(1);
                            if keyframe {
                                output_waiting_for_idr = false;
                            }
                        } else {
                            worker_stop.store(true, Ordering::Release);
                        }
                        let queue_waited = queue_started_at.elapsed();
                        queue_wait = queue_wait.saturating_add(queue_waited);
                        #[cfg(feature = "dev-profiling")]
                        if trace_video_latency {
                            event_queue_wait_samples.record(queue_waited);
                        }
                        if last_video_report_at.elapsed() >= Duration::from_secs(5) {
                            crate::startup_trace::meeting_event(
                                "meeting_media_flow",
                                generation,
                                "meeting-call",
                                &format!(
                                    "kind={} stage=capture_to_queue captured_frames={} encoded_frames={} queued_access_units={} capture_fps={:.1} encode_avg_ms={:.2} encode_max_ms={:.2} queue_wait_ms={} event_queue_drops={event_queue_drops} capture_to_encode=[{}] encode=[{}] capture_to_encoded_output=[{}] packetization=[{}] event_queue_wait=[{}]",
                                    if kind == LocalVideoKind::Camera { "camera" } else { "screen" },
                                    captured_frames,
                                    encoded_frames,
                                    queued_packets,
                                    captured_frames as f64 / last_video_report_at.elapsed().as_secs_f64().max(0.001),
                                    encode_time.as_secs_f64() * 1000.0 / encoded_frames.max(1) as f64,
                                    max_encode_time.as_secs_f64() * 1000.0,
                                    queue_wait.as_millis(),
                                    {
                                        #[cfg(feature = "dev-profiling")]
                                        { if trace_video_latency { capture_to_encode_samples.summary() } else { String::from("disabled") } }
                                        #[cfg(not(feature = "dev-profiling"))]
                                        { String::from("disabled") }
                                    },
                                    {
                                        #[cfg(feature = "dev-profiling")]
                                        { if trace_video_latency { encode_samples.summary() } else { String::from("disabled") } }
                                        #[cfg(not(feature = "dev-profiling"))]
                                        { String::from("disabled") }
                                    },
                                    {
                                        #[cfg(feature = "dev-profiling")]
                                        { if trace_video_latency { capture_to_output_samples.summary() } else { String::from("disabled") } }
                                        #[cfg(not(feature = "dev-profiling"))]
                                        { String::from("disabled") }
                                    },
                                    {
                                        #[cfg(feature = "dev-profiling")]
                                        { if trace_video_latency { packetization_samples.summary() } else { String::from("disabled") } }
                                        #[cfg(not(feature = "dev-profiling"))]
                                        { String::from("disabled") }
                                    },
                                    {
                                        #[cfg(feature = "dev-profiling")]
                                        { if trace_video_latency { event_queue_wait_samples.summary() } else { String::from("disabled") } }
                                        #[cfg(not(feature = "dev-profiling"))]
                                        { String::from("disabled") }
                                    },
                                ),
                            );
                            captured_frames = 0;
                            encoded_frames = 0;
                            queued_packets = 0;
                            encode_time = Duration::ZERO;
                            max_encode_time = Duration::ZERO;
                            queue_wait = Duration::ZERO;
                            event_queue_drops = 0;
                            last_video_report_at = StdInstant::now();
                        }
                        if !is_current() {
                            break;
                        }
                    }
                    if !is_current() {
                        break;
                    }
                    let (next, captured_at) = if let Some(next) = frame.take() {
                        next
                    } else {
                        match capture.try_next_frame() {
                            Ok(Some(next)) => (next, StdInstant::now()),
                            Ok(None) => {
                                thread::sleep(Duration::from_millis(2));
                                continue;
                            }
                            Err(error) => {
                                let _ = failures.send(LocalVideoFailure {
                                    kind,
                                    generation,
                                    stage: "capture_read",
                                    detail: error.to_string(),
                                });
                                break;
                            }
                        }
                    };

                    captured_frames = captured_frames.saturating_add(1);
                    let next_format = local_video_format_signature(&next);
                    let next_effects_config =
                        local_video_effects_config(kind, media_effects.as_ref());
                    let next_effects_identity = next_effects_config
                        .as_ref()
                        .map(local_video_effects_identity);
                    let next_effects_enabled =
                        local_video_effects_enabled(next_effects_config.as_ref());
                    let effects_configuration_changed =
                        next_effects_identity != effects_identity;
                    let retry_output_recovery = output_waiting_for_idr
                        && last_output_recovery_request.is_none_or(|at| at.elapsed() >= Duration::from_secs(1));
                    let keyframe_requested = worker_force_keyframe.swap(false, Ordering::AcqRel)
                        || retry_output_recovery;
                    if keyframe_requested {
                        last_output_recovery_request = Some(StdInstant::now());
                    }
                    let next_max_bitrate_bps = worker_max_bitrate_bps.load(Ordering::Acquire);
                    let next_max_fs = worker_max_fs.load(Ordering::Acquire);
                    let next_dimensions = scaled_video_dimensions(
                        next_format.0,
                        next_format.1,
                        (next_max_fs > 0).then_some(next_max_fs),
                    );
                    let next_target_bitrate_bps = local_video_target_bitrate_bps(
                        next_dimensions.0,
                        next_dimensions.1,
                        (next_max_bitrate_bps > 0).then_some(next_max_bitrate_bps),
                    );
                    let input_format_changed = next_format != encoder_format;
                    let effects_changed = next_effects_enabled != encoder_effects_enabled;
                    let encoded_dimensions_changed = next_dimensions != encoder_dimensions;
                    let mut reconfigure_cause = if input_format_changed {
                        Some("input_format")
                    } else if effects_changed {
                        Some("effects")
                    } else if encoded_dimensions_changed {
                        Some("max_fs_dimensions")
                    } else {
                        None
                    };

                    if reconfigure_cause.is_none()
                        && next_target_bitrate_bps != encoder_target_bitrate_bps
                    {
                        match encoder.set_target_bitrate(next_target_bitrate_bps) {
                            Ok(()) => {
                                encoder_target_bitrate_bps = next_target_bitrate_bps;
                                crate::startup_trace::meeting_event(
                                    "meeting_media_stage",
                                    generation,
                                    "meeting-call",
                                    &format!(
                                        "kind={} stage=encoder_rate_control_update outcome=accepted bitrate_bps={next_target_bitrate_bps}",
                                        if kind == LocalVideoKind::Camera { "camera" } else { "screen" },
                                    ),
                                );
                            }
                            Err(_) => {
                                #[cfg(target_os = "linux")]
                                {
                                    // Avoid tearing down and re-probing the Linux encoder on every
                                    // small Teams max-br adjustment; keep sending smoothly.
                                    encoder_target_bitrate_bps = next_target_bitrate_bps;
                                    crate::startup_trace::meeting_event(
                                        "meeting_media_stage",
                                        generation,
                                        "meeting-call",
                                        &format!(
                                            "kind={} stage=encoder_rate_control_update outcome=unsupported_kept_encoder bitrate_bps={next_target_bitrate_bps}",
                                            if kind == LocalVideoKind::Camera { "camera" } else { "screen" },
                                        ),
                                    );
                                }
                                #[cfg(not(target_os = "linux"))]
                                {
                                    reconfigure_cause = Some("rate_control_unsupported");
                                }
                            }
                        }
                    }

                    if reconfigure_cause.is_none() && keyframe_requested {
                        match encoder.request_keyframe() {
                            Ok(()) => crate::startup_trace::meeting_event(
                                "meeting_media_stage",
                                generation,
                                "meeting-call",
                                &format!(
                                    "kind={} stage=encoder_keyframe_request outcome=accepted",
                                    if kind == LocalVideoKind::Camera { "camera" } else { "screen" },
                                ),
                            ),
                            Err(_) => reconfigure_cause = Some("keyframe_unsupported"),
                        }
                    }

                    if let Some(reconfigure_cause) = reconfigure_cause {
                        let old_format = encoder_format;
                        let old_dimensions = encoder_dimensions;
                        let old_effects_enabled = encoder_effects_enabled;
                        // AVFoundation can renegotiate a camera's output size
                        // after capture starts. Recreate the encoder around
                        // the new native format instead of turning video off.
                        // Keep unprocessed macOS video in native NV12; switch
                        // to BGRA only while a video effect needs that input.
                        let _ = encoder.finish();
                        let mut replacement =
                            match open_local_video_encoder(
                                kind,
                                generation,
                                &next,
                                next_effects_enabled,
                                (next_max_bitrate_bps > 0).then_some(next_max_bitrate_bps),
                                (next_max_fs > 0).then_some(next_max_fs),
                            ) {
                                Ok(encoder) => encoder,
                                Err(error) => {
                                    let _ = failures.send(LocalVideoFailure {
                                        kind,
                                        generation,
                                        stage: "encoder_reconfigure",
                                        detail: error,
                                    });
                                    break;
                                }
                            };
                        encoder_parameter_sets = Bytes::new();
                        effects_route = LocalVideoEffectsRoute::Bypass;
                        match configure_local_video_effects(
                            replacement.as_mut(),
                            next_effects_config.as_ref(),
                            media_effects.as_ref(),
                            effects_route,
                        ) {
                            Ok(route) => effects_route = route,
                            Err(detail) => {
                                effects_route = LocalVideoEffectsRoute::Bypass;
                                trace_video_effect_configuration_failure(kind, generation, &detail);
                            }
                        }
                        encoder = replacement;
                        submissions = super::submissions::EncoderSubmissions::default();
                        output_waiting_for_idr = true;
                        encoder_format = next_format;
                        encoder_dimensions = next_dimensions;
                        encoder_target_bitrate_bps = next_target_bitrate_bps;
                        first_keyframe_reported = false;
                        crate::startup_trace::meeting_event(
                            "meeting_media_stage",
                            generation,
                            "meeting-call",
                            &format!(
                                "kind={} stage=encoder_reconfigure cause={} old={}x{}:{:?} new={}x{}:{:?} old_dim={}x{} new_dim={}x{} effects_enabled={}->{}",
                                if kind == LocalVideoKind::Camera {
                                    "camera"
                                } else {
                                    "screen"
                                },
                                reconfigure_cause,
                                old_format.0,
                                old_format.1,
                                old_format.2,
                                next_format.0,
                                next_format.1,
                                next_format.2,
                                old_dimensions.0,
                                old_dimensions.1,
                                next_dimensions.0,
                                next_dimensions.1,
                                old_effects_enabled,
                                next_effects_enabled,
                            ),
                        );
                    } else if effects_configuration_changed {
                        match configure_local_video_effects(
                            encoder.as_mut(),
                            next_effects_config.as_ref(),
                            media_effects.as_ref(),
                            effects_route,
                        ) {
                            Ok(route) => effects_route = route,
                            Err(detail) => {
                                effects_route = LocalVideoEffectsRoute::Bypass;
                                trace_video_effect_configuration_failure(kind, generation, &detail);
                            }
                        }
                    }
                    encoder_effects_enabled = next_effects_enabled;
                    effects_identity = next_effects_identity;

                    let encode_started = StdInstant::now();
                    #[cfg(feature = "dev-profiling")]
                    if trace_video_latency {
                        capture_to_encode_samples.record(encode_started.duration_since(captured_at));
                    }
                    submissions.push(next.metadata().sequence, captured_at);
                    let encode_result = encoder.encode(&next);
                    let frame_encode_time = encode_started.elapsed();
                    #[cfg(feature = "dev-profiling")]
                    if trace_video_latency {
                        encode_samples.record(frame_encode_time);
                    }
                    encode_time = encode_time.saturating_add(frame_encode_time);
                    max_encode_time = max_encode_time.max(frame_encode_time);
                    if let Err(error) = encode_result {
                        let _ = failures.send(LocalVideoFailure {
                            kind,
                            generation,
                            stage: "encoder_encode",
                            detail: error.to_string(),
                        });
                        break;
                    }
                    if kind == LocalVideoKind::Camera
                        && should_publish_participant_preview(
                            &mut last_camera_preview_at,
                            StdInstant::now(),
                        )
                    {
                        // Linux applies external effects inside encode(). Preview the same
                        // submission, never the unprocessed input when effects are enabled.
                        #[cfg(target_os = "linux")]
                        let processed = encoder.latest_processed_frame();
                        #[cfg(target_os = "linux")]
                        let source = if next_effects_enabled {
                            processed.as_ref().filter(|frame| {
                                effects_route == LocalVideoEffectsRoute::External
                                    && frame.metadata().sequence == next.metadata().sequence
                            })
                        } else {
                            Some(&next)
                        };
                        #[cfg(not(target_os = "linux"))]
                        let source = Some(&next);
                        captured_preview = source.and_then(|source| video_io
                            .copy_for_preview(source)
                            .ok()
                            .map(|preview| (preview, source.metadata().timestamp_ns / 1_000_000)));
                    }
                    encoded_frames = encoded_frames.saturating_add(1);
                }

                drop(frame);
                if kind == LocalVideoKind::Camera {
                    let _ = capture.stop();
                }
                let _ = encoder.finish();
                if kind == LocalVideoKind::Screen {
                    let _ = capture.stop();
                }
            })
            .map_err(|error| error.to_string())?;

        match ready_rx.recv_timeout(Duration::from_secs(8)) {
            Ok(Ok(())) => Ok(Self {
                stop,
                force_keyframe,
                max_bitrate_bps,
                max_fs,
                thread: Some(worker),
            }),
            Ok(Err(error)) => {
                let _ = worker.join();
                Err(error)
            }
            Err(error) => {
                stop.store(true, Ordering::Release);
                let _ = worker.join();
                Err(format!("video capture startup did not complete: {error}"))
            }
        }
    }

    pub(in crate::application::meeting_call) fn request_keyframe(&self) {
        self.force_keyframe.store(true, Ordering::Release);
    }

    pub(in crate::application::meeting_call) fn set_max_bitrate_bps(&self, bitrate_bps: u64) {
        self.max_bitrate_bps.store(bitrate_bps, Ordering::Release);
    }

    pub(in crate::application::meeting_call) fn set_max_fs(&self, max_fs: u32) {
        self.max_fs.store(max_fs, Ordering::Release);
    }

    pub(in crate::application::meeting_call) async fn stop(mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.thread.take() {
            let _ = tokio::task::spawn_blocking(move || worker.join()).await;
        }
    }
}

pub(in crate::application::meeting_call) fn meeting_media_error_class(
    detail: &str,
) -> &'static str {
    let detail = detail.to_ascii_lowercase();
    if detail.contains("permission")
        || detail.contains("authorization")
        || detail.contains("denied")
        || detail.contains("restricted")
    {
        "permission"
    } else if detail.contains("unavailable for this meeting") {
        "audio_mode_none"
    } else if detail.contains("timeout")
        || detail.contains("timed out")
        || detail.contains("in time")
    {
        "timeout"
    } else if detail.contains("device")
        || detail.contains("source")
        || detail.contains("no default")
    {
        "device_unavailable"
    } else if detail.contains("encoder") || detail.contains("h.264") {
        "encoder"
    } else if detail.contains("format") || detail.contains("sample rate") {
        "format"
    } else {
        "capture_backend"
    }
}

pub(in crate::application::meeting_call) fn meeting_media_trace_detail(detail: &str) -> String {
    detail
        .chars()
        .take(180)
        .map(|character| {
            if character.is_whitespace() || character.is_control() {
                '_'
            } else {
                character
            }
        })
        .collect()
}

pub(in crate::application::meeting_call) fn local_video_format_signature(
    frame: &superiorteams_media_engine::core::frame::VideoFrame,
) -> (
    u32,
    u32,
    superiorteams_media_engine::core::frame::PixelFormat,
) {
    let format = &frame.metadata().format;
    (format.width, format.height, format.pixel_format)
}
