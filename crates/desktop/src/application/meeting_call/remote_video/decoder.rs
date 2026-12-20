//! Decoder for remote video.
use super::*;

pub(in crate::application::meeting_call) fn h264_parameter_sets(sdp: &str) -> Vec<u8> {
    let Ok(description) = crate::infrastructure::remote::meeting_sdp::parse(sdp) else {
        return Vec::new();
    };
    let mut result = Vec::new();
    for media in description
        .media
        .iter()
        .filter(|media| media.kind == "video")
    {
        let Some(encoded_sets) = media.values("fmtp").find_map(|value| {
            let (_, parameters) = value.split_once(' ')?;
            parameters
                .split(';')
                .find_map(|parameter| parameter.trim().strip_prefix("sprop-parameter-sets="))
        }) else {
            continue;
        };
        for encoded in encoded_sets.split(',') {
            if let Ok(nal) = BASE64.decode(encoded.trim()) {
                if nal.first().is_some_and(|byte| matches!(byte & 0x1f, 7 | 8)) {
                    result.extend_from_slice(&[0, 0, 0, 1]);
                    result.extend_from_slice(&nal);
                }
            }
        }
        if !result.is_empty() {
            break;
        }
    }
    result
}

pub(in crate::application::meeting_call) fn with_h264_parameter_sets(
    access_unit: &[u8],
    parameter_sets: &[u8],
) -> Vec<u8> {
    let access_units = annex_b_units(access_unit);
    let config_units = annex_b_units(parameter_sets);
    let mut missing = Vec::new();
    for nal_type in [7, 8] {
        if !access_units
            .iter()
            .any(|nal| nal.first().is_some_and(|header| header & 0x1f == nal_type))
        {
            missing.extend(
                config_units
                    .iter()
                    .filter(|nal| nal.first().is_some_and(|header| header & 0x1f == nal_type)),
            );
        }
    }
    if missing.is_empty() {
        return access_unit.to_vec();
    }
    let mut combined = Vec::with_capacity(access_unit.len() + parameter_sets.len());
    for nal in missing {
        combined.extend_from_slice(&[0, 0, 0, 1]);
        combined.extend_from_slice(nal);
    }
    combined.extend_from_slice(access_unit);
    combined
}

pub(in crate::application::meeting_call) fn h264_stream_config_parameter_sets(
    config: &EncodedVideoStreamConfig,
) -> Bytes {
    let capacity = config
        .parameter_sets()
        .filter(|nal| {
            nal.first()
                .is_some_and(|header| matches!(header & 0x1f, 7 | 8))
        })
        .map(|nal| nal.len() + 4)
        .sum();
    let mut parameter_sets = bytes::BytesMut::with_capacity(capacity);
    for nal in config.parameter_sets().filter(|nal| {
        nal.first()
            .is_some_and(|header| matches!(header & 0x1f, 7 | 8))
    }) {
        parameter_sets.extend_from_slice(&[0, 0, 0, 1]);
        parameter_sets.extend_from_slice(nal);
    }
    parameter_sets.freeze()
}

pub(in crate::application::meeting_call) fn annex_b_contains_nal_type(
    access_unit: &[u8],
    expected: u8,
) -> bool {
    let mut cursor = 0;
    while cursor + 3 < access_unit.len() {
        let prefix_len = if access_unit[cursor..].starts_with(&[0, 0, 0, 1]) {
            4
        } else if access_unit[cursor..].starts_with(&[0, 0, 1]) {
            3
        } else {
            cursor += 1;
            continue;
        };
        let header_index = cursor + prefix_len;
        if let Some(header) = access_unit.get(header_index)
            && header & 0x1f == expected
        {
            return true;
        }
        cursor = header_index.saturating_add(1);
    }
    false
}

pub(in crate::application::meeting_call) fn request_remote_video_recovery(
    access_unit: &ScreenAccessUnit,
) {
    access_unit.recovery.store(true, Ordering::Release);
    access_unit.recovery_notify.notify_one();
}

pub(in crate::application::meeting_call) fn screen_decoder_worker(
    packets: std::sync::mpsc::Receiver<ScreenAccessUnit>,
    parameter_sets: Vec<u8>,
    updates: MeetingCallUpdateSender,
    target: VideoFrameTarget,
) {
    const MAX_ACCESS_UNIT_BYTES: usize = 8 * 1024 * 1024;
    let video_io = NativeMediaEngine::for_host().realtime_video_io();
    let mut latest_parameter_sets = parameter_sets_from_annex_b(&parameter_sets);
    let mut configured_parameter_sets = Vec::new();
    let mut decoder: Option<Box<dyn RealtimeVideoDecoder>> = None;
    let mut last_rtp_timestamp = None;
    let mut extended_rtp_timestamp = 0_u64;
    let mut last_packet_timestamp_ns: Option<u64> = None;
    let mut sequence = 0_u64;
    let mut announced = false;
    let mut traced_decoder_config_failure = false;
    let mut traced_decoder_decode_failure = false;
    let mut last_participant_frame_dimensions = None;
    let mut traced_participant_dimension_transitions = 0_u8;

    let mut previous_frame = None;
    let mut waiting_for_idr = true;
    let mut diagnostics_started = StdInstant::now();
    let mut decoded_frames = 0_u64;
    let mut decode_us = 0_u128;
    let mut conversion_us = 0_u128;
    let mut published_frames = 0_u64;
    let mut dependency_drops = 0_u64;
    #[cfg(feature = "dev-profiling")]
    let trace_video_latency = crate::startup_trace::meeting_enabled();
    #[cfg(feature = "dev-profiling")]
    let mut recovery_started_at = None;
    #[cfg(feature = "dev-profiling")]
    let mut ingress_to_decode_samples = VideoLatencySamples::default();
    #[cfg(feature = "dev-profiling")]
    let mut queue_wait_samples = VideoLatencySamples::default();
    #[cfg(feature = "dev-profiling")]
    let mut peer_event_queue_wait_samples = VideoLatencySamples::default();
    #[cfg(feature = "dev-profiling")]
    let mut peer_event_queue_depth_high_water = 0_usize;
    #[cfg(feature = "dev-profiling")]
    let mut decode_samples = VideoLatencySamples::default();
    #[cfg(feature = "dev-profiling")]
    let mut conversion_samples = VideoLatencySamples::default();
    while let Ok(access_unit) = packets.recv() {
        #[cfg(feature = "dev-profiling")]
        let queue_wait = access_unit.queued_at.elapsed();
        #[cfg(feature = "dev-profiling")]
        let peer_event_queue_wait = access_unit.peer_event_queue_wait;
        access_unit.queued.fetch_sub(1, Ordering::AcqRel);
        let ingress_to_decode = access_unit.received_at.elapsed();
        #[cfg(feature = "dev-profiling")]
        if trace_video_latency {
            ingress_to_decode_samples.record(ingress_to_decode);
            queue_wait_samples.record(queue_wait);
            peer_event_queue_wait_samples.record(peer_event_queue_wait);
            peer_event_queue_depth_high_water =
                peer_event_queue_depth_high_water.max(access_unit.peer_event_queue_depth);
        }
        if diagnostics_started.elapsed() >= Duration::from_secs(5) {
            let seconds = diagnostics_started.elapsed().as_secs_f64();
            crate::startup_trace::meeting_event(
                "meeting_video_decode_window",
                crate::startup_trace::generation(),
                "video-decoder",
                &format!(
                    "source_hash={} decoded_frames={decoded_frames} decoded_fps={:.1} published_frames={published_frames} dependency_drops={dependency_drops} decode_us={decode_us} conversion_us={conversion_us} ingress_to_decode=[{}] peer_event_queue_wait=[{}] peer_event_queue_depth_high_water={} decoder_queue_wait=[{}] decode=[{}] conversion=[{}] waiting_for_idr={}",
                    crate::startup_trace::short_hash(&access_unit.source_id.to_string()),
                    decoded_frames as f64 / seconds,
                    {
                        #[cfg(feature = "dev-profiling")]
                        {
                            if trace_video_latency {
                                ingress_to_decode_samples.summary()
                            } else {
                                String::from("disabled")
                            }
                        }
                        #[cfg(not(feature = "dev-profiling"))]
                        {
                            String::from("disabled")
                        }
                    },
                    {
                        #[cfg(feature = "dev-profiling")]
                        {
                            if trace_video_latency {
                                peer_event_queue_wait_samples.summary()
                            } else {
                                String::from("disabled")
                            }
                        }
                        #[cfg(not(feature = "dev-profiling"))]
                        {
                            String::from("disabled")
                        }
                    },
                    {
                        #[cfg(feature = "dev-profiling")]
                        {
                            if trace_video_latency {
                                peer_event_queue_depth_high_water
                            } else {
                                0
                            }
                        }
                        #[cfg(not(feature = "dev-profiling"))]
                        {
                            0
                        }
                    },
                    {
                        #[cfg(feature = "dev-profiling")]
                        {
                            if trace_video_latency {
                                queue_wait_samples.summary()
                            } else {
                                String::from("disabled")
                            }
                        }
                        #[cfg(not(feature = "dev-profiling"))]
                        {
                            String::from("disabled")
                        }
                    },
                    {
                        #[cfg(feature = "dev-profiling")]
                        {
                            if trace_video_latency {
                                decode_samples.summary()
                            } else {
                                String::from("disabled")
                            }
                        }
                        #[cfg(not(feature = "dev-profiling"))]
                        {
                            String::from("disabled")
                        }
                    },
                    {
                        #[cfg(feature = "dev-profiling")]
                        {
                            if trace_video_latency {
                                conversion_samples.summary()
                            } else {
                                String::from("disabled")
                            }
                        }
                        #[cfg(not(feature = "dev-profiling"))]
                        {
                            String::from("disabled")
                        }
                    },
                    waiting_for_idr,
                ),
            );
            diagnostics_started = StdInstant::now();
            decoded_frames = 0;
            published_frames = 0;
            dependency_drops = 0;
            decode_us = 0;
            conversion_us = 0;
            #[cfg(feature = "dev-profiling")]
            {
                peer_event_queue_depth_high_water = 0;
            }
        }
        if ingress_to_decode > REMOTE_VIDEO_APP_DEADLINE {
            #[cfg(feature = "dev-profiling")]
            if trace_video_latency {
                recovery_started_at.get_or_insert_with(StdInstant::now);
            }
            waiting_for_idr = true;
            request_remote_video_recovery(&access_unit);
            dependency_drops += 1;
            continue;
        }
        let identity = (access_unit.source_id, access_unit.damage_generation);
        if previous_frame.is_some_and(|(previous_identity, previous_sequence)| {
            previous_identity != identity || previous_sequence + 1 != access_unit.frame_sequence
        }) {
            #[cfg(feature = "dev-profiling")]
            if trace_video_latency {
                recovery_started_at.get_or_insert_with(StdInstant::now);
            }
            waiting_for_idr = true;
            request_remote_video_recovery(&access_unit);
        }
        previous_frame = Some((identity, access_unit.frame_sequence));
        let idr = annex_b_contains_nal_type(&access_unit.annex_b, 5);
        if let Some(previous) = last_rtp_timestamp {
            let forward = access_unit.rtp_timestamp.wrapping_sub(previous);
            if forward < (1_u32 << 31) {
                extended_rtp_timestamp = extended_rtp_timestamp.saturating_add(u64::from(forward));
            }
        } else {
            extended_rtp_timestamp = u64::from(access_unit.rtp_timestamp);
        }
        last_rtp_timestamp = Some(access_unit.rtp_timestamp);
        let incoming_timestamp_ns = extended_rtp_timestamp.saturating_mul(1_000_000_000) / 90_000;
        let timestamp_ns = last_packet_timestamp_ns.map_or(incoming_timestamp_ns, |previous| {
            incoming_timestamp_ns.max(previous.saturating_add(1))
        });
        last_packet_timestamp_ns = Some(timestamp_ns);

        let parameter_sets_annex_b = parameter_sets_as_annex_b(&latest_parameter_sets);
        let decode_input = with_h264_parameter_sets(&access_unit.annex_b, &parameter_sets_annex_b);
        for nal in parameter_sets_from_annex_b(&decode_input) {
            let Some(nal_type) = nal.first().map(|header| header & 0x1f) else {
                continue;
            };
            if let Some(existing) = latest_parameter_sets.iter_mut().find(|existing| {
                existing
                    .first()
                    .is_some_and(|header| header & 0x1f == nal_type)
            }) {
                *existing = nal;
            } else {
                latest_parameter_sets.push(nal);
            }
        }

        if waiting_for_idr && !idr {
            dependency_drops += 1;
            continue;
        }
        if waiting_for_idr {
            // On Linux, an H.264 IDR already resets inter-frame prediction.
            // Keeping the decoder avoids reopening FFmpeg/OpenH264 after each
            // packet gap; the Linux profile showed decoder setup taking several
            // seconds and repeatedly starving the bounded ingress queue.
            #[cfg(not(target_os = "linux"))]
            {
                let finish_started = StdInstant::now();
                if let Some(mut old) = decoder.take() {
                    let _ = old.finish();
                }
                let previous_decoder_finish_us = finish_started.elapsed().as_micros();
                configured_parameter_sets.clear();

                if previous_decoder_finish_us > 0 {
                    crate::startup_trace::meeting_event(
                        "meeting_video_decoder_finish",
                        crate::startup_trace::generation(),
                        "video-decoder",
                        &format!(
                            "source_hash={} reason=id_refresh elapsed_us={previous_decoder_finish_us}",
                            crate::startup_trace::short_hash(&access_unit.source_id.to_string()),
                        ),
                    );
                }
            }
            waiting_for_idr = false;
        }

        if decoder.is_some() && configured_parameter_sets != latest_parameter_sets && !idr {
            waiting_for_idr = true;
            request_remote_video_recovery(&access_unit);
            continue;
        }
        if decoder.is_none() || configured_parameter_sets != latest_parameter_sets {
            let reconfigure_started = StdInstant::now();
            let stream_config = EncodedVideoStreamConfig::from_h264_parameter_sets(
                4,
                latest_parameter_sets.clone(),
            );
            let decoder_dimensions = stream_config
                .as_ref()
                .ok()
                .map(|config| (config.width(), config.height()));
            decoder = match stream_config
                .map_err(|error| error.to_string())
                .and_then(|config| {
                    if video_preview_pixels(config.width(), config.height()).is_none() {
                        return Err(format!(
                            "meeting video stream {}x{} exceeds the {MAX_VIDEO_PREVIEW_PIXELS} pixel preview limit",
                            config.width(),
                            config.height()
                        ));
                    }
                    Ok(Arc::new(config))
                })
                .and_then(|config| {
                    video_io
                        .open_decoder(config, {
                            #[cfg(feature = "dev-profiling")]
                            { if std::env::var("SUPERIOR_REMOTE_VIDEO_DECODER").as_deref() == Ok("software") {
                                HardwareAccelerationPolicy::SoftwareOnly
                            } else { HardwareAccelerationPolicy::PreferHardware } }
                            #[cfg(not(feature = "dev-profiling"))]
                            { HardwareAccelerationPolicy::PreferHardware }
                        }, 1)
                        .map_err(|error| error.to_string())
                }) {
                Ok(decoder) => {
                    configured_parameter_sets = latest_parameter_sets.clone();
                    let (width, height) = decoder_dimensions.unwrap_or_default();
                    let target = match &target {
                        VideoFrameTarget::ScreenShare => "screen-share".to_owned(),
                        VideoFrameTarget::Participant(participant_id) => format!(
                            "participant:{}",
                            crate::startup_trace::short_hash(participant_id)
                        ),
                    };
                    let parameter_set_bytes =
                        latest_parameter_sets.iter().map(Vec::len).sum::<usize>();
                    crate::startup_trace::meeting_event(
                        "meeting_video_decoder_configured",
                        crate::startup_trace::generation(),
                        "video-decoder",
                        &format!(
                            "target={target} width={width} height={height} parameter_sets={} parameter_set_bytes={parameter_set_bytes} setup_us={}",
                            latest_parameter_sets.len(),
                            reconfigure_started.elapsed().as_micros(),
                        ),
                    );
                    Some(decoder)
                }
                Err(_) => {
                    waiting_for_idr = true;
                    request_remote_video_recovery(&access_unit);
                    if !traced_decoder_config_failure {
                        traced_decoder_config_failure = true;
                        let target = match &target {
                            VideoFrameTarget::ScreenShare => "screen-share".to_owned(),
                            VideoFrameTarget::Participant(participant_id) => format!(
                                "participant:{}",
                                crate::startup_trace::short_hash(participant_id)
                            ),
                        };
                        crate::startup_trace::meeting_event(
                            "meeting_video_decoder_config_failed",
                            crate::startup_trace::generation(),
                            "video-decoder",
                            &format!(
                                "target={target} has_parameter_sets={} setup_us={}",
                                !latest_parameter_sets.is_empty(),
                                reconfigure_started.elapsed().as_micros(),
                            ),
                        );
                    }
                    if let Some(mut active_decoder) = decoder.take() {
                        let _ = active_decoder.finish();
                    }
                    configured_parameter_sets.clear();
                    // A meeting camera can deliver an initial access unit
                    // before its SPS/PPS. The decoder retries on the next
                    // frame; surfacing this as a meeting request failure
                    // creates a false red toast during normal startup.
                    continue;
                }
            };
        }

        let length_prefixed = match annex_b_to_length_prefixed(&decode_input, MAX_ACCESS_UNIT_BYTES)
        {
            Ok(packet) => packet,
            Err(_) => {
                waiting_for_idr = true;
                request_remote_video_recovery(&access_unit);
                dependency_drops = dependency_drops.saturating_add(1);
                continue;
            }
        };
        sequence = sequence.saturating_add(1);
        let keyframe = annex_b_units(&decode_input)
            .iter()
            .any(|nal| nal.first().is_some_and(|header| header & 0x1f == 5));
        let packet = match EncodedVideoPacket::new(
            EncodedVideoPacketMetadata {
                sequence,
                timestamp_ns,
                duration_ns: 1_000_000_000 / 30,
                keyframe: Some(keyframe),
            },
            length_prefixed,
        ) {
            Ok(packet) => packet,
            Err(_) => {
                waiting_for_idr = true;
                request_remote_video_recovery(&access_unit);
                dependency_drops = dependency_drops.saturating_add(1);
                continue;
            }
        };
        let Some(active_decoder) = decoder.as_mut() else {
            continue;
        };
        let decode_started = StdInstant::now();
        if active_decoder.decode(&packet).is_err() {
            let decode_elapsed = decode_started.elapsed();
            waiting_for_idr = true;
            request_remote_video_recovery(&access_unit);
            if !traced_decoder_decode_failure {
                traced_decoder_decode_failure = true;
                let target = match &target {
                    VideoFrameTarget::ScreenShare => "screen-share".to_owned(),
                    VideoFrameTarget::Participant(participant_id) => format!(
                        "participant:{}",
                        crate::startup_trace::short_hash(participant_id)
                    ),
                };
                crate::startup_trace::meeting_event(
                    "meeting_video_decoder_decode_failed",
                    crate::startup_trace::generation(),
                    "video-decoder",
                    &format!("target={target} decode_us={}", decode_elapsed.as_micros()),
                );
            }
            let _ = updates.send(MeetingCallUpdate {
                kind: "issue".into(),
                data: json!({"code":"meeting_request"}),
            });
            let finish_started = StdInstant::now();
            let _ = active_decoder.finish();
            crate::startup_trace::meeting_event(
                "meeting_video_decoder_finish",
                crate::startup_trace::generation(),
                "video-decoder",
                &format!(
                    "source_hash={} reason=decode_error elapsed_us={}",
                    crate::startup_trace::short_hash(&access_unit.source_id.to_string()),
                    finish_started.elapsed().as_micros(),
                ),
            );
            decoder = None;
            configured_parameter_sets.clear();
            continue;
        }
        let decode_elapsed = decode_started.elapsed();
        decode_us += decode_elapsed.as_micros();
        #[cfg(feature = "dev-profiling")]
        if trace_video_latency {
            decode_samples.record(decode_elapsed);
        }
        while let Some(frame) = active_decoder.try_next_frame() {
            decoded_frames += 1;
            #[cfg(feature = "dev-profiling")]
            {
                let stream = crate::startup_trace::short_hash(&access_unit.source_id.to_string());
                if crate::dev_profiling::video_snapshot_requested("decoded", &stream)
                    && let Ok(preview) = video_io.copy_for_preview(&frame)
                    && preview.format == VideoPreviewPixelFormat::Bgra8
                {
                    crate::dev_profiling::video_snapshot_bgra(
                        "decoded",
                        &stream,
                        preview.width,
                        preview.height,
                        &preview.pixels,
                    );
                }
            }

            if idr {
                access_unit.recovery.store(false, Ordering::Release);
            }
            let timestamp_ms = frame.metadata().timestamp_ns / 1_000_000;
            let conversion_started = StdInstant::now();
            let preview_result = video_io.copy_for_preview(&frame);
            let conversion_elapsed = conversion_started.elapsed();
            conversion_us += conversion_elapsed.as_micros();
            #[cfg(feature = "dev-profiling")]
            if trace_video_latency {
                conversion_samples.record(conversion_elapsed);
            }
            #[cfg(feature = "dev-profiling")]
            if let Ok(preview) = &preview_result
                && preview.format == VideoPreviewPixelFormat::Bgra8
            {
                let stream = crate::startup_trace::short_hash(&access_unit.source_id.to_string());
                crate::dev_profiling::video_snapshot_bgra(
                    "converted",
                    &stream,
                    preview.width,
                    preview.height,
                    &preview.pixels,
                );
            }

            #[cfg(feature = "dev-profiling")]
            if idr
                && preview_result.is_ok()
                && let Some(started) = recovery_started_at.take()
            {
                crate::startup_trace::meeting_event(
                    "meeting_video_recovered_frame_ready",
                    crate::startup_trace::generation(),
                    "video-decoder",
                    &format!(
                        "source_hash={} recovery_to_preview_us={}",
                        crate::startup_trace::short_hash(&access_unit.source_id.to_string()),
                        started.elapsed().as_micros(),
                    ),
                );
            }
            published_frames += u64::from(preview_result.is_ok());
            match preview_result {
                Ok(preview) => match &target {
                    VideoFrameTarget::ScreenShare => {
                        updates.publish_video_frame(preview, timestamp_ms);
                        if !announced {
                            announced = true;
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "screenShare".into(),
                                data: json!({"active":true}),
                            });
                        }
                    }
                    VideoFrameTarget::Participant(participant_id) => {
                        let dimensions = (preview.width, preview.height);
                        if last_participant_frame_dimensions != Some(dimensions) {
                            last_participant_frame_dimensions = Some(dimensions);
                            if traced_participant_dimension_transitions < 16 {
                                traced_participant_dimension_transitions += 1;
                                crate::startup_trace::meeting_event(
                                    "meeting_video_frame_published",
                                    crate::startup_trace::generation(),
                                    "video-decoder",
                                    &format!(
                                        "participant_hash={} width={} height={} format={:?} timestamp_ms={timestamp_ms}",
                                        crate::startup_trace::short_hash(participant_id),
                                        preview.width,
                                        preview.height,
                                        preview.format,
                                    ),
                                );
                            }
                        }
                        updates.publish_participant_video_frame(
                            participant_id,
                            preview,
                            timestamp_ms,
                        );
                    }
                },
                Err(_) => {
                    let _ = updates.send(MeetingCallUpdate {
                        kind: "issue".into(),
                        data: json!({"code":"meeting_request"}),
                    });
                }
            }
        }
    }
    if let Some(mut decoder) = decoder {
        let _ = decoder.finish();
    }
}

pub(in crate::application::meeting_call) fn annex_b_to_length_prefixed(
    bytes: &[u8],
    maximum: usize,
) -> Result<Vec<u8>, String> {
    let units = annex_b_units(bytes);
    if units.is_empty() {
        return Err("H.264 access unit contained no NAL units".into());
    }
    let total_size = units
        .iter()
        .try_fold(0_usize, |total, nal| {
            total.checked_add(4)?.checked_add(nal.len())
        })
        .ok_or_else(|| "H.264 packet size overflowed".to_owned())?;
    if total_size > maximum {
        return Err("H.264 access unit exceeds the configured size limit".into());
    }
    let mut output = Vec::with_capacity(total_size);
    for nal in units {
        let length = u32::try_from(nal.len())
            .map_err(|_| "H.264 NAL unit exceeds the native packet limit".to_owned())?;
        output.extend_from_slice(&length.to_be_bytes());
        output.extend_from_slice(nal);
    }
    Ok(output)
}

pub(in crate::application::meeting_call) fn annex_b_units(bytes: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut index = 0;
    while index + 3 <= bytes.len() {
        let prefix = if bytes[index..].starts_with(&[0, 0, 0, 1]) {
            Some(4)
        } else if bytes[index..].starts_with(&[0, 0, 1]) {
            Some(3)
        } else {
            None
        };
        if let Some(prefix) = prefix {
            starts.push((index, index + prefix));
            index += prefix;
        } else {
            index += 1;
        }
    }
    let mut units = Vec::with_capacity(starts.len());
    for (ordinal, (_, start)) in starts.iter().copied().enumerate() {
        let mut end = starts
            .get(ordinal + 1)
            .map_or(bytes.len(), |(next_start, _)| *next_start);
        while end > start && bytes[end - 1] == 0 {
            end -= 1;
        }
        if end > start {
            units.push(&bytes[start..end]);
        }
    }
    units
}

pub(in crate::application::meeting_call) fn parameter_sets_as_annex_b(
    parameter_sets: &[Vec<u8>],
) -> Vec<u8> {
    let mut result = Vec::new();
    for nal in parameter_sets {
        result.extend_from_slice(&[0, 0, 0, 1]);
        result.extend_from_slice(nal);
    }
    result
}

pub(in crate::application::meeting_call) fn parameter_sets_from_annex_b(
    bytes: &[u8],
) -> Vec<Vec<u8>> {
    annex_b_units(bytes)
        .into_iter()
        .filter(|nal| {
            nal.first()
                .is_some_and(|header| matches!(header & 0x1f, 7 | 8))
        })
        .map(<[u8]>::to_vec)
        .collect()
}
