//! Runtime operations for a live meeting.
use super::*;

const CAMERA_REOPEN_STABLE_PERIOD: Duration = Duration::from_secs(30);

#[cfg(feature = "dev-profiling")]
struct SlowCallPumpStep {
    branch: &'static str,
    started_at: StdInstant,
}

#[cfg(feature = "dev-profiling")]
impl SlowCallPumpStep {
    fn begin(branch: &'static str) -> Self {
        Self {
            branch,
            started_at: StdInstant::now(),
        }
    }
}

#[cfg(feature = "dev-profiling")]
impl Drop for SlowCallPumpStep {
    fn drop(&mut self) {
        let elapsed = self.started_at.elapsed();
        if elapsed < Duration::from_millis(100) || !crate::startup_trace::meeting_enabled() {
            return;
        }
        crate::startup_trace::meeting_event(
            "meeting_video_call_pump_slow_step",
            crate::startup_trace::generation(),
            "meeting-call",
            &format!("branch={} elapsed_us={}", self.branch, elapsed.as_micros()),
        );
    }
}

impl MeetingCall {
    /// Owns the live event pump until Teams ends the call or the user leaves.
    pub async fn run(
        mut self,
        mut commands: mpsc::UnboundedReceiver<MeetingCallCommand>,
        updates: MeetingCallUpdateSender,
        media_effects: Option<Arc<native_media_effects::NativeMediaEffects>>,
    ) -> Result<(), AppError> {
        // A prejoin cancellation drops the command sender while signaling is
        // still being prepared. Release the remote leg before starting capture.
        if commands.is_closed() {
            let _ = self.close(false).await;
            return Ok(());
        }
        let _ = updates.send(MeetingCallUpdate {
            kind: "state".into(),
            data: json!({"value":"connecting"}),
        });
        let _ = updates.send(MeetingCallUpdate {
            kind: "network".into(),
            data: json!({
                "connectionState": "connecting",
                "rttMs": null,
                "packetLoss": null,
                "bitrateKbps": null,
                "offerCreated": self.offer.is_some(),
                "answerReceived": false,
                "audioMediaNegotiated": false,
                "videoMediaNegotiated": false,
            }),
        });
        self.refresh_media_status_from_roster(&updates);
        if self.media_status.consent_required {
            self.microphone_enabled = false;
            self.camera_enabled = false;
        }
        self.publish_media_status(&updates);
        let initial_microphone_enabled = self.microphone_enabled;
        // Keep the visible/local state muted while startup capture is pending.
        self.microphone_enabled = false;
        self.set_local_participant_muted(true, &updates);
        if let Some(roster) = self.initial_roster() {
            let _ = updates.send(MeetingCallUpdate {
                kind: "roster".into(),
                data: roster,
            });
        }
        let mut screen_decoders: HashMap<u32, ScreenDecoderWorker> = HashMap::new();
        let mut screen_track_sources: HashMap<String, u32> = HashMap::new();
        let mut screen_tracks: HashSet<String> = HashSet::new();
        let mut camera_decoders: HashMap<u32, ScreenDecoderWorker> = HashMap::new();
        let mut camera_track_sources: HashMap<String, u32> = HashMap::new();
        updates.clear_participant_video_frames();
        let (video_events_tx, mut video_events) = mpsc::channel(4);
        let (video_failures_tx, mut video_failures) = mpsc::unbounded_channel();
        let (reaction_results_tx, mut reaction_results_rx) = mpsc::channel::<ReactionSendResult>(8);
        let (hand_results_tx, mut hand_results_rx) = mpsc::channel::<HandActionResult>(4);
        let (recorder_results_tx, mut recorder_results_rx) =
            mpsc::unbounded_channel::<RecorderTaskResult>();
        let mut hand_request_generation = 0_u64;
        let mut hand_request_pending = false;
        let (media_control_tx, mut media_control_rx) =
            mpsc::unbounded_channel::<MeetingMediaControlResult>();
        // Keep packet writes off the call-control event pump. A short bounded
        // queue absorbs routine scheduling jitter, while the atomic gate
        // drops queued audio immediately after mute or a newer toggle.
        let (audio_write_tx, mut audio_write_rx) = mpsc::channel::<OutboundAudioSample>(8);
        let microphone_rtp_gate = Arc::new(AtomicBool::new(false));
        let microphone_rtp_revision = Arc::new(AtomicU64::new(0));
        let sent_audio_packet_count = Arc::new(AtomicU64::new(0));
        let audio_track = self.audio_track.clone();
        let writer_gate = microphone_rtp_gate.clone();
        let writer_revision = microphone_rtp_revision.clone();
        let writer_sent_count = sent_audio_packet_count.clone();
        let writer_results = media_control_tx.clone();
        let audio_writer = tokio::spawn(async move {
            while let Some(sample) = audio_write_rx.recv().await {
                if !writer_gate.load(Ordering::Acquire)
                    || writer_revision.load(Ordering::Acquire) != sample.revision
                {
                    continue;
                }
                match audio_track
                    .write_sample(sample.data, sample.timestamp.into(), sample.duration)
                    .await
                {
                    Ok(()) => {
                        writer_sent_count.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(error) => {
                        if writer_revision.load(Ordering::Acquire) == sample.revision {
                            writer_gate.store(false, Ordering::Release);
                            let _ = writer_results.send(
                                MeetingMediaControlResult::MicrophoneWriteFailed {
                                    revision: sample.revision,
                                    detail: error.to_string(),
                                },
                            );
                        }
                    }
                }
            }
        });
        // Keep a single encoded sample pending. If the writer cannot keep up,
        // the event pump drops new dependent frames until the encoder returns
        // an IDR, while raw capture continues with latest-frame-wins semantics.
        let (camera_write_tx, mut camera_write_rx) = mpsc::channel::<OutboundCameraSample>(1);
        let camera_rtp_gate = Arc::new(AtomicBool::new(false));
        let camera_rtp_generation = Arc::new(AtomicU64::new(0));
        let sent_camera_packet_count = Arc::new(AtomicU64::new(0));
        #[cfg(feature = "dev-profiling")]
        let camera_write_queue_drop_count = Arc::new(AtomicU64::new(0));
        let camera_track = self.camera_track.clone();
        let camera_writer_gate = camera_rtp_gate.clone();
        let camera_writer_generation = camera_rtp_generation.clone();
        let camera_writer_sent_count = sent_camera_packet_count.clone();
        #[cfg(feature = "dev-profiling")]
        let camera_writer_queue_drop_count = camera_write_queue_drop_count.clone();
        let camera_writer_results = media_control_tx.clone();
        let camera_writer_needs_keyframe = Arc::new(AtomicU64::new(0));
        let writer_needs_keyframe = camera_writer_needs_keyframe.clone();
        let camera_writer = tokio::spawn(async move {
            #[cfg(feature = "dev-profiling")]
            let trace_video_latency = crate::startup_trace::meeting_enabled();
            #[cfg(feature = "dev-profiling")]
            let mut capture_to_write_samples = VideoLatencySamples::default();
            #[cfg(feature = "dev-profiling")]
            let mut track_write_samples = VideoLatencySamples::default();
            let mut latency_window_started_at = StdInstant::now();
            let mut waiting_for_idr_generation = None;
            let mut expired_samples = 0_u64;
            while let Some(sample) = camera_write_rx.recv().await {
                if !camera_writer_gate.load(Ordering::Acquire)
                    || camera_writer_generation.load(Ordering::Acquire) != sample.generation
                {
                    continue;
                }
                let age = sample.timestamp.elapsed();
                #[cfg(target_os = "linux")]
                let sample_expired = !sample.keyframe && age > OUTBOUND_CAMERA_DEADLINE;
                #[cfg(not(target_os = "linux"))]
                let sample_expired = age > OUTBOUND_CAMERA_DEADLINE;
                let mut report_latency_window =
                    |expired_samples: &mut u64,
                     #[cfg(feature = "dev-profiling")] capture_to_write_samples: &mut VideoLatencySamples,
                     #[cfg(feature = "dev-profiling")] track_write_samples: &mut VideoLatencySamples| {
                        if latency_window_started_at.elapsed() >= Duration::from_secs(5) {
                            #[cfg(feature = "dev-profiling")]
                            if trace_video_latency {
                                let queue_drops =
                                    camera_writer_queue_drop_count.swap(0, Ordering::Relaxed);
                                crate::startup_trace::meeting_event(
                                    "meeting_video_latency_window",
                                    crate::startup_trace::generation(),
                                    "outgoing-camera",
                                    &format!(
                                        "stage=capture_to_track_write capture_to_write=[{}] track_write=[{}] queue_full_drops={queue_drops} expired_samples={}",
                                        capture_to_write_samples.summary(),
                                        track_write_samples.summary(),
                                        *expired_samples,
                                    ),
                                );
                            }
                            *expired_samples = 0;
                            latency_window_started_at = StdInstant::now();
                        }
                    };
                if sample_expired {
                    expired_samples = expired_samples.saturating_add(1);
                    waiting_for_idr_generation = Some(sample.generation);
                    writer_needs_keyframe.store(sample.generation, Ordering::Release);
                    report_latency_window(
                        &mut expired_samples,
                        #[cfg(feature = "dev-profiling")]
                        &mut capture_to_write_samples,
                        #[cfg(feature = "dev-profiling")]
                        &mut track_write_samples,
                    );
                    continue;
                }
                if waiting_for_idr_generation == Some(sample.generation) && !sample.keyframe {
                    writer_needs_keyframe.store(sample.generation, Ordering::Release);
                    report_latency_window(
                        &mut expired_samples,
                        #[cfg(feature = "dev-profiling")]
                        &mut capture_to_write_samples,
                        #[cfg(feature = "dev-profiling")]
                        &mut track_write_samples,
                    );
                    continue;
                }
                if sample.keyframe {
                    waiting_for_idr_generation = None;
                }
                #[cfg(feature = "dev-profiling")]
                if trace_video_latency {
                    capture_to_write_samples.record(age);
                }
                #[cfg(feature = "dev-profiling")]
                let track_write_started_at = StdInstant::now();
                let result = camera_track
                    .write_sample(sample.data, sample.timestamp, sample.duration)
                    .await;
                #[cfg(feature = "dev-profiling")]
                if trace_video_latency {
                    track_write_samples.record(track_write_started_at.elapsed());
                }
                match result {
                    Ok(()) => {
                        camera_writer_sent_count.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(error) => {
                        if camera_writer_generation.load(Ordering::Acquire) == sample.generation {
                            camera_writer_gate.store(false, Ordering::Release);
                            let _ = camera_writer_results.send(
                                MeetingMediaControlResult::CameraWriteFailed {
                                    generation: sample.generation,
                                    detail: error.to_string(),
                                },
                            );
                        }
                    }
                }
                report_latency_window(
                    &mut expired_samples,
                    #[cfg(feature = "dev-profiling")]
                    &mut capture_to_write_samples,
                    #[cfg(feature = "dev-profiling")]
                    &mut track_write_samples,
                );
            }
        });
        let mut camera_worker: Option<LocalVideoWorker> = None;
        let mut screen_worker: Option<LocalVideoWorker> = None;
        let mut local_camera_generation = 0_u64;
        let mut local_screen_generation = 0_u64;
        let mut local_camera_enabled = false;
        let mut local_camera_rtp_enabled = false;
        let mut camera_send_waiting_for_idr = true;
        let mut last_camera_keyframe_request_at = None;
        let mut local_screen_active = false;
        let mut microphone_revision = 0_u64;
        let mut microphone_capture_has_data = false;
        let mut microphone_unmute_pending_revision: Option<u64> = None;
        let mut camera_revision = 0_u64;
        let mut camera_capture_pending: Option<(u64, u64)> = None;
        let mut last_camera_reopen: Option<(u64, StdInstant)> = None;
        let mut voice_worker = self.computer_audio.then(|| {
            VoiceIoWorker::start(
                self.microphone_device_id.clone(),
                self.speaker_device_id.clone(),
                media_effects.clone(),
                true,
            )
        });
        // Keep the RTP gate closed until the worker has opened capture and
        // delivered its first local sample. Startup no longer waits here.
        if self.computer_audio {
            crate::startup_trace::meeting_event(
                "meeting_media_stage",
                crate::startup_trace::generation(),
                "meeting-call",
                &format!(
                    "kind=microphone stage=local_capture outcome=starting initial_enabled={initial_microphone_enabled}",
                ),
            );
            let worker = voice_worker.as_ref().expect("computer audio worker");
            spawn_microphone_capture(
                0,
                true,
                initial_microphone_enabled,
                worker.commands.clone(),
                media_control_tx.clone(),
            );
        }
        // The selected camera state is a request. Do not publish frames until
        // the mixer accepts the matching UpdateMediaDescriptions direction.
        if self.camera_enabled {
            crate::startup_trace::meeting_event(
                "meeting_media_stage",
                crate::startup_trace::generation(),
                "meeting-call",
                "kind=camera stage=publish_wait outcome=pending",
            );
        }
        self.set_local_camera_enabled(false, &updates);
        self.set_local_participant_muted(!self.microphone_enabled, &updates);
        self.publish_local_media_state(local_camera_enabled, &updates);
        let local_participant_id = self.participant.mri.clone();
        let mut rtc_connected = false;
        let mut muted_speech_detector = MutedSpeechDetector::default();
        let loop_result = async {
            let mut screen_source_ids: HashSet<u32>;
            let mut video_source_participants = video_sources_from_roster(&self.roster);
            let mut audio_source_participants = audio_sources_from_roster(&self.roster);
            let mut video_slots = RemoteVideoSlots::default();
            let (video_control_tx, mut video_control_rx) = mpsc::unbounded_channel();
            let mut video_control_inflight: Option<VideoControlRequest> = None;
            let mut video_control_sequence = 0u32;
            let mut focused_video_participant: Option<String> = None;
            let mut traced_video_mapping_states = HashSet::new();
            let mut remote_video_ingress_windows: HashMap<u32, RemoteVideoIngressWindow> =
                HashMap::new();
            crate::startup_trace::meeting_event(
                "meeting_video_roster_sources",
                crate::startup_trace::generation(),
                "meeting-video",
                &format!("source_count={}", video_source_participants.len()),
            );
            let mut speaking_activity = SpeakingActivityTracker::default();
            let mut captured_audio_packets = 0_u64;
            let mut last_media_flow_report_at = StdInstant::now();
            let mut remote_audio_source_hits = 0_u64;
            let mut remote_audio_source_misses = 0_u64;
            let mut remote_audio_level_packets = 0_u64;
            let mut remote_audio_voice_bit_hits = 0_u64;
            let mut remote_audio_level_fallback_hits = 0_u64;
            let mut last_remote_audio_report_at = StdInstant::now();
            let mut speaking_expiry = tokio::time::interval(Duration::from_millis(100));
            speaking_expiry.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut video_expiry = tokio::time::interval(Duration::from_millis(500));
            video_expiry.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut network_quality_poll =
                tokio::time::interval(NETWORK_QUALITY_POLL_INTERVAL);
            network_quality_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut last_transport_trace_at = StdInstant::now();
            let stats_handle = self.peer.as_ref().expect("live RTC peer").stats_handle();
            let (stats_request_tx, mut stats_request_rx) = mpsc::channel::<bool>(1);
            let (stats_result_tx, mut stats_result_rx) = mpsc::channel::<(
                bool,
                Result<
                    crate::infrastructure::remote::meeting_rtc::StreamQualitySnapshot,
                    crate::infrastructure::remote::meeting_rtc::RtcStatsQueryError,
                >,
            )>(1);
            // Keep keepalive HTTP outside the shared media/control event pump.
            // A slow signaling response must not make queued RTP frames stale.
            let mut keep_alive_tasks = tokio::task::JoinSet::new();
            let mut keep_alive_in_flight = false;
            tokio::spawn(async move {
                while let Some(trace_transport) = stats_request_rx.recv().await {
                    let result = stats_handle
                        .stream_quality_snapshot(trace_transport)
                        .await;
                    if stats_result_tx
                        .send((trace_transport, result))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
            });
            let mut stats_query_pending = false;
            let mut stats_worker_available = true;
            let mut previous_traffic_sample: Option<(StdInstant, u64, u64)> = None;
            loop {
            video_slots.sync(&self.video_receive_plan);
            let preferred_video_sources = video_slots.preferred_sources();
            let remote_video_sources = remote_video_gallery_sources(
                &video_source_participants,
                &local_participant_id,
                &preferred_video_sources,
            );
            video_slots.reconcile(
                &remote_video_sources,
                focused_video_participant.as_deref(),
            );
            if video_control_inflight.is_none()
                && let Some(url) = self.apply_channel_parameters.clone()
                && let Some(request) = video_slots.next_pending()
            {
                video_control_sequence = video_control_sequence.wrapping_add(1).max(1);
                let body = video_source_request_body(
                    &request.mid,
                    request.stream_id,
                    request.source_id,
                    video_control_sequence,
                    request.detail,
                );
                crate::startup_trace::meeting_event(
                    "meeting_video_receive_request",
                    crate::startup_trace::generation(),
                    "meeting-call",
                    &format!(
                        "mid={} source_hash={} detail={} max_fs={}",
                        request.mid,
                        request
                            .source_id
                            .map(|source| crate::startup_trace::short_hash(&source.to_string()))
                            .unwrap_or_else(|| "none".to_owned()),
                        request.detail.as_str(),
                        request.detail.max_fs(),
                    ),
                );
                video_control_inflight = Some(request.clone());
                let client = TeamsSignalingClient::new(self.auth.clone());
                let result_tx = video_control_tx.clone();
                tokio::spawn(async move {
                    let succeeded = client.post_json(&url, body).await.is_ok();
                    let _ = result_tx.send((request, succeeded));
                });
            }
            let call_leg_due = self.keep_alive_deadline.unwrap_or_else(Instant::now);
            let join_due = self.join_deadline.unwrap_or_else(Instant::now);
            tokio::select! {
                command = commands.recv() => {
                    #[cfg(feature = "dev-profiling")]
                    let _pump_step = SlowCallPumpStep::begin("command");
                    let context = CallCommandContext {
                        camera_capture_pending: &mut camera_capture_pending,
                        camera_revision: &mut camera_revision,
                        camera_rtp_gate: &camera_rtp_gate,
                        camera_rtp_generation: &camera_rtp_generation,
                        camera_worker: &mut camera_worker,
                        focused_video_participant: &mut focused_video_participant,
                        hand_request_generation: &mut hand_request_generation,
                        hand_request_pending: &mut hand_request_pending,
                        hand_results_tx: &hand_results_tx,
                        local_camera_enabled: &mut local_camera_enabled,
                        local_camera_generation: &mut local_camera_generation,
                        local_camera_rtp_enabled: &mut local_camera_rtp_enabled,
                        local_participant_id: &local_participant_id,
                        local_screen_active: &mut local_screen_active,
                        local_screen_generation: &mut local_screen_generation,
                        media_control_tx: &media_control_tx,
                        microphone_revision: &mut microphone_revision,
                        microphone_rtp_gate: &microphone_rtp_gate,
                        microphone_rtp_revision: &microphone_rtp_revision,
                        microphone_unmute_pending_revision: &mut microphone_unmute_pending_revision,
                        muted_speech_detector: &mut muted_speech_detector,
                        reaction_results_tx: &reaction_results_tx,
                        recorder_results_tx: &recorder_results_tx,
                        rtc_connected,
                        screen_decoders: &screen_decoders,
                        screen_worker: &mut screen_worker,
                        speaking_activity: &mut speaking_activity,
                        video_events_tx: &video_events_tx,
                        video_failures_tx: &video_failures_tx,
                        voice_worker: &mut voice_worker,
                    };
                    match self
                        .handle_command(command, context, updates.clone(), media_effects.clone())
                        .await
                    {
                        CallLoopAction::LeaveLoop => break,
                        CallLoopAction::ContinueLoop => continue,
                        CallLoopAction::Handled => {}
                    }
                },
                media_result = media_control_rx.recv() => {
                    #[cfg(feature = "dev-profiling")]
                    let _pump_step = SlowCallPumpStep::begin("media_control_result");
                    let context = CallMediaContext {
                        camera_capture_pending: &mut camera_capture_pending,
                        camera_revision: &mut camera_revision,
                        camera_rtp_gate: &camera_rtp_gate,
                        camera_rtp_generation: &camera_rtp_generation,
                        camera_send_waiting_for_idr: &mut camera_send_waiting_for_idr,
                        camera_worker: &mut camera_worker,
                        last_camera_keyframe_request_at: &mut last_camera_keyframe_request_at,
                        local_camera_enabled: &mut local_camera_enabled,
                        local_camera_generation: &mut local_camera_generation,
                        local_camera_rtp_enabled: &mut local_camera_rtp_enabled,
                        local_participant_id: &local_participant_id,
                        media_control_tx: &media_control_tx,
                        microphone_capture_has_data,
                        microphone_revision,
                        microphone_rtp_gate: &microphone_rtp_gate,
                        microphone_rtp_revision: &microphone_rtp_revision,
                        microphone_unmute_pending_revision: &mut microphone_unmute_pending_revision,
                        muted_speech_detector: &mut muted_speech_detector,
                        rtc_connected,
                        speaking_activity: &mut speaking_activity,
                    };
                    match self.handle_media_control_result(media_result, context, updates.clone()) {
                        CallLoopAction::ContinueLoop => continue,
                        CallLoopAction::Handled => {}
                        CallLoopAction::LeaveLoop => break,
                    }
                },
                voice_event = async {
                    match voice_worker.as_mut() {
                        Some(worker) => worker.events.recv().await,
                        None => std::future::pending().await,
                    }
                } => {
                    #[cfg(feature = "dev-profiling")]
                    let _pump_step = SlowCallPumpStep::begin("voice_event");
                    match voice_event {
                        Some(VoiceIoEvent::Captured(packet)) => {
                            captured_audio_packets = captured_audio_packets.saturating_add(1);
                            microphone_capture_has_data = true;
                            if microphone_unmute_pending_revision == Some(microphone_revision) {
                                microphone_unmute_pending_revision = None;
                                self.activate_local_microphone(
                                    microphone_revision,
                                    local_camera_enabled,
                                    &microphone_rtp_gate,
                                    &microphone_rtp_revision,
                                    &updates,
                                    &mut muted_speech_detector,
                                    &media_control_tx,
                                );
                            }
                            let now = Instant::now();
                            let voice_detected = if self.microphone_enabled {
                                local_voice_activity_detected(
                                    self.microphone_enabled,
                                    packet.voice_detected,
                                    packet.microphone_rms,
                                )
                            } else {
                                captured_voice_activity_detected(
                                    packet.voice_detected,
                                    packet.microphone_rms,
                                )
                            };
                            if self.microphone_enabled {
                                muted_speech_detector.clear();
                                if let Some(is_speaking) = speaking_activity.observe(
                                    &local_participant_id,
                                    voice_detected,
                                    now,
                                ) {
                                    self.set_participant_speaking(
                                        &local_participant_id,
                                        is_speaking,
                                        &updates,
                                    );
                                }
                            } else {
                                let transition = muted_speech_detector.observe(voice_detected, now);
                                if transition == Some(true) || muted_speech_detector.warning_active {
                                    self.set_local_muted_speaking(true, &updates);
                                }
                            }
                            if self.microphone_enabled {
                                let sample = OutboundAudioSample {
                                    revision: microphone_revision,
                                    data: Bytes::from(packet.payload),
                                    timestamp: now,
                                    duration: Duration::from_millis(20),
                                };
                                if let Err(error) = audio_write_tx.try_send(sample) {
                                    if matches!(
                                        error,
                                        tokio::sync::mpsc::error::TrySendError::Closed(_)
                                    ) {
                                        microphone_rtp_gate.store(false, Ordering::Release);
                                        self.microphone_enabled = false;
                                        self.set_local_participant_muted(true, &updates);
                                        self.publish_local_media_state(local_camera_enabled, &updates);
                                        let _ = updates.send(MeetingCallUpdate {
                                            kind: "issue".into(),
                                            data: json!({"code":"meeting_transport","detail":"audio sender closed"}),
                                        });
                                    }
                                    // Full queues drop the newest sample instead
                                    // of making the call-control pump miss a mute.
                                }
                            }
                            if last_media_flow_report_at.elapsed() >= Duration::from_secs(5) {
                                let sent_audio_packets =
                                    sent_audio_packet_count.swap(0, Ordering::Relaxed);
                                let sent_camera_packets =
                                    sent_camera_packet_count.swap(0, Ordering::Relaxed);
                                crate::startup_trace::meeting_event(
                                    "meeting_media_flow",
                                    crate::startup_trace::generation(),
                                    "meeting-call",
                                    &format!(
                                        "kind=outbound stage=track_write audio_captured={} audio_sent={} microphone_enabled={} camera_sent={} camera_enabled={}",
                                        captured_audio_packets,
                                        sent_audio_packets,
                                        self.microphone_enabled,
                                        sent_camera_packets,
                                        local_camera_enabled,
                                    ),
                                );
                                captured_audio_packets = 0;
                                last_media_flow_report_at = StdInstant::now();
                            }
                        }
                        Some(VoiceIoEvent::CaptureIssue(error)) => {
                            microphone_capture_has_data = false;
                            microphone_unmute_pending_revision = None;
                            microphone_rtp_gate.store(false, Ordering::Release);
                            let was_enabled = self.microphone_enabled;
                            self.microphone_enabled = false;
                            if muted_speech_detector.clear() {
                                self.set_local_muted_speaking(false, &updates);
                            }
                            if speaking_activity.clear(&local_participant_id) {
                                self.set_participant_speaking(
                                    &local_participant_id,
                                    false,
                                    &updates,
                                );
                            }
                            self.set_local_participant_muted(true, &updates);
                            self.publish_local_media_state(local_camera_enabled, &updates);
                            if was_enabled
                                && let Ok((url, body, sequence)) = self.microphone_state_request(false)
                            {
                                spawn_microphone_state_request(
                                    microphone_revision,
                                    false,
                                    sequence,
                                    self.auth.clone(),
                                    url,
                                    body,
                                    media_control_tx.clone(),
                                );
                            }
                            #[cfg(target_os = "linux")]
                            let failure_detail = format!(
                                "kind=microphone stage=capture_runtime error_class={} detail={} detail_hash={}",
                                meeting_media_error_class(&error),
                                meeting_media_trace_detail(&error),
                                crate::startup_trace::short_hash(&error)
                            );
                            #[cfg(not(target_os = "linux"))]
                            let failure_detail = format!(
                                "kind=microphone stage=capture_runtime error_class={} detail_hash={}",
                                meeting_media_error_class(&error),
                                crate::startup_trace::short_hash(&error)
                            );
                            crate::startup_trace::meeting_event(
                                "meeting_media_failure",
                                crate::startup_trace::generation(),
                                "meeting-call",
                                &failure_detail,
                            );
                            #[cfg(target_os = "linux")]
                            let issue_code = if meeting_media_error_class(&error) == "permission" {
                                "meeting_microphone"
                            } else {
                                "meeting_microphone_device"
                            };
                            #[cfg(not(target_os = "linux"))]
                            let issue_code = "meeting_request";
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "issue".into(),
                                data: json!({"code":issue_code,"detail":error}),
                            });
                        }
                        Some(VoiceIoEvent::PlaybackIssue(error)) => {
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "issue".into(),
                                data: json!({"code":"meeting_request","detail":error}),
                            });
                        }
                        _ => {}
                    }
                },
                video_event = video_events.recv() => {
                    #[cfg(feature = "dev-profiling")]
                    let _pump_step = SlowCallPumpStep::begin("local_video_event");
                    match video_event {
                        Some(LocalVideoEvent::Packet { kind, generation, data, duration, preview, timestamp_ms, captured_at, keyframe }) => {
                            let generation_is_current = match kind {
                                LocalVideoKind::Camera => {
                                    generation == local_camera_generation && local_camera_enabled
                                }
                                LocalVideoKind::Screen => {
                                    generation == local_screen_generation && local_screen_active
                                }
                            };
                            if !generation_is_current {
                                continue;
                            }
                            if kind == LocalVideoKind::Camera {
                                if let Some(preview) = preview {
                                    updates.publish_participant_video_frame(
                                        &local_participant_id,
                                        preview,
                                        timestamp_ms,
                                    );
                                }
                                // Local preview can start as soon as capture is
                                // ready, but no camera RTP is written until the
                                // matching Teams media-description update wins.
                                if !local_camera_rtp_enabled {
                                    continue;
                                }
                                if camera_writer_needs_keyframe.swap(0, Ordering::AcqRel) == generation && !keyframe {
                                    camera_send_waiting_for_idr = true;
                                }
                                if camera_send_waiting_for_idr && !keyframe {
                                    // Retry if the first request was rate limited or its
                                    // output was lost; raw capture keeps running meanwhile.
                                    request_camera_keyframe_at_most_once_per_second(
                                        camera_worker.as_ref(),
                                        &mut last_camera_keyframe_request_at,
                                    );
                                    continue;
                                }
                                if keyframe {
                                    camera_send_waiting_for_idr = false;
                                }
                                let sample = OutboundCameraSample {
                                    generation,
                                    data,
                                    timestamp: captured_at,
                                    duration,
                                    keyframe,
                                };
                                match camera_write_tx.try_send(sample) {
                                    Ok(()) => {}
                                    Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {
                                        camera_send_waiting_for_idr = true;
                                        #[cfg(feature = "dev-profiling")]
                                        camera_write_queue_drop_count
                                            .fetch_add(1, Ordering::Relaxed);
                                        if let Some(worker) = camera_worker.as_ref() {
                                            request_camera_keyframe_at_most_once_per_second(
                                                Some(worker),
                                                &mut last_camera_keyframe_request_at,
                                            );
                                        }
                                    }
                                    Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {
                                        camera_rtp_gate.store(false, Ordering::Release);
                                        local_camera_rtp_enabled = false;
                                        let _ = updates.send(MeetingCallUpdate {
                                            kind: "issue".into(),
                                            data: json!({"code":"meeting_transport","detail":"camera sender closed"}),
                                        });
                                    }
                                }
                                continue;
                            }
                            match self.screen_track
                                .write_sample(data, captured_at, duration)
                                .await
                            {
                                Ok(()) => {}
                                Err(error) => {
                                    let detail = error.to_string();
                                    crate::startup_trace::meeting_event(
                                        "meeting_media_failure",
                                        generation,
                                        "meeting-call",
                                        &format!(
                                            "kind={} stage=video_track_write error_class={} detail_hash={}",
                                            if kind == LocalVideoKind::Camera { "camera" } else { "screen" },
                                            meeting_media_error_class(&detail),
                                            crate::startup_trace::short_hash(&detail)
                                        ),
                                    );
                                    if kind == LocalVideoKind::Camera
                                        && generation == local_camera_generation
                                    {
                                        self.camera_enabled = false;
                                        local_camera_rtp_enabled = false;
                                        camera_capture_pending = None;
                                        camera_revision = camera_revision.wrapping_add(1).max(1);
                                        local_camera_generation =
                                            local_camera_generation.wrapping_add(1);
                                        camera_rtp_generation
                                            .store(local_camera_generation, Ordering::Release);
                                        if let Some(worker) = camera_worker.take() {
                                            spawn_camera_worker_stop(worker);
                                        }
                                        local_camera_enabled = false;
                                        self.set_local_camera_enabled(false, &updates);
                                        updates.remove_participant_video_frame(&local_participant_id);
                                        self.publish_local_media_state(false, &updates);
                                        if rtc_connected {
                                            match self.camera_direction_request(false) {
                                                Ok((url, body, mid, request_id)) => {
                                                    spawn_camera_direction_request(
                                                        camera_revision,
                                                        local_camera_generation,
                                                        false,
                                                        request_id,
                                                        mid,
                                                        self.auth.clone(),
                                                        url,
                                                        body,
                                                        media_control_tx.clone(),
                                                    );
                                                }
                                                Err(direction_error) => {
                                                    let _ = updates.send(MeetingCallUpdate {
                                                        kind: "issue".into(),
                                                        data: json!({"code":direction_error.code,"detail":direction_error.message}),
                                                    });
                                                }
                                            }
                                        }
                                    }
                                    let _ = updates.send(MeetingCallUpdate {
                                        kind: "issue".into(),
                                        data: json!({"code":"meeting_transport","detail":detail}),
                                    });
                                }
                            }
                        }
                        None => {}
                    }
                },
                video_failure = video_failures.recv() => {
                    #[cfg(feature = "dev-profiling")]
                    let _pump_step = SlowCallPumpStep::begin("local_video_failure");
                    if let Some(LocalVideoFailure { kind, generation, stage, detail }) = video_failure {
                        let generation_is_current = match kind {
                            LocalVideoKind::Camera => generation == local_camera_generation,
                            LocalVideoKind::Screen => generation == local_screen_generation,
                        };
                        if !generation_is_current {
                            continue;
                        }
                        crate::startup_trace::meeting_event(
                            "meeting_media_failure",
                            generation,
                            "meeting-call",
                            &format!(
                                "kind={} stage={} error_class={} detail={} detail_hash={}",
                                if kind == LocalVideoKind::Camera { "camera" } else { "screen" },
                                stage,
                                meeting_media_error_class(&detail),
                                meeting_media_trace_detail(&detail),
                                crate::startup_trace::short_hash(&detail)
                            ),
                        );
                        match kind {
                            LocalVideoKind::Camera => {
                                let was_published = local_camera_rtp_enabled;
                                let was_requested = self.camera_enabled;
                                let reopen = cfg!(target_os = "linux")
                                    && stage == "capture_read"
                                    && was_requested
                                    && rtc_connected
                                    && last_camera_reopen.is_none_or(|(reopened_generation, at)| {
                                        reopened_generation != generation
                                            || at.elapsed() >= CAMERA_REOPEN_STABLE_PERIOD
                                    });
                                camera_rtp_gate.store(false, Ordering::Release);
                                camera_revision = camera_revision.wrapping_add(1).max(1);
                                camera_capture_pending = None;
                                local_camera_generation = local_camera_generation.wrapping_add(1);
                                camera_rtp_generation.store(local_camera_generation, Ordering::Release);
                                local_camera_rtp_enabled = reopen && was_published;
                                local_camera_enabled = false;
                                self.camera_enabled = reopen;
                                self.set_local_camera_enabled(false, &updates);
                                updates.remove_participant_video_frame(&local_participant_id);
                                self.publish_local_media_state(false, &updates);
                                if reopen {
                                    let generation = local_camera_generation;
                                    last_camera_reopen = Some((generation, StdInstant::now()));
                                    camera_capture_pending = Some((camera_revision, generation));
                                    last_camera_keyframe_request_at = None;
                                    crate::startup_trace::meeting_event(
                                        "meeting_media_stage",
                                        generation,
                                        "meeting-call",
                                        "kind=camera stage=capture_reopen outcome=starting",
                                    );
                                    spawn_camera_capture(
                                        camera_revision,
                                        generation,
                                        &camera_rtp_generation,
                                        camera_worker.take(),
                                        self.camera_device_id.clone(),
                                        video_events_tx.clone(),
                                        video_failures_tx.clone(),
                                        media_effects.clone(),
                                        media_control_tx.clone(),
                                    );
                                    if !was_published {
                                        self.request_camera_direction_update(
                                            camera_revision,
                                            generation,
                                            true,
                                            &media_control_tx,
                                        );
                                    }
                                    continue;
                                }
                                if let Some(worker) = camera_worker.take() {
                                    spawn_camera_worker_stop(worker);
                                }
                                if (was_requested || was_published)
                                    && rtc_connected
                                    && let Ok((url, body, mid, request_id)) =
                                        self.camera_direction_request(false)
                                {
                                    spawn_camera_direction_request(
                                        camera_revision,
                                        local_camera_generation,
                                        false,
                                        request_id,
                                        mid,
                                        self.auth.clone(),
                                        url,
                                        body,
                                        media_control_tx.clone(),
                                    );
                                }
                            }
                            LocalVideoKind::Screen => {
                                local_screen_generation = local_screen_generation.wrapping_add(1);
                                if let Some(worker) = screen_worker.take() {
                                    worker.stop().await;
                                }
                                local_screen_active = false;
                                let _ = updates.send(MeetingCallUpdate {
                                    kind: "screenShare".into(),
                                    data: json!({"active":!screen_decoders.is_empty()}),
                                });
                            }
                        }
                        let _ = updates.send(MeetingCallUpdate {
                            kind: "issue".into(),
                            data: json!({
                                "code": if kind == LocalVideoKind::Camera { "meeting_camera" } else { "meeting_screen_share" },
                                "detail": detail
                            }),
                        });
                    }
                },
                transport = async { self.peer.as_mut().expect("live RTC peer").next_event().await } => {
                    #[cfg(feature = "dev-profiling")]
                    let _pump_step = SlowCallPumpStep::begin("peer_event");
                    let transport = transport.map_err(|error| AppError::new("meeting_transport", error.to_string()))?;
                    match transport {
                        crate::infrastructure::remote::meeting_rtc::Event::Connection(state) => {
                            let (value, terminal) = match state {
                                ConnectionState::Connecting => ("connecting", false),
                                ConnectionState::Connected => ("connected", false),
                                ConnectionState::Disconnected => ("reconnecting", false),
                                ConnectionState::Failed => ("failed", true),
                                ConnectionState::Closed => ("ended", true),
                            };
                            if state == ConnectionState::Connected {
                                self.join_deadline = None;
                                rtc_connected = true;
                            }
                            if matches!(state, ConnectionState::Connected | ConnectionState::Failed)
                                && stats_worker_available
                                && !stats_query_pending
                                && stats_request_tx.try_send(true).is_ok()
                            {
                                stats_query_pending = true;
                                last_transport_trace_at = StdInstant::now();
                            }
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "state".into(),
                                data: json!({"value":value}),
                            });
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "network".into(),
                                // No quality metric is substituted until the
                                // Teams route exposes verified RTT/loss values.
                                data: json!({"connectionState":value,"rttMs":null,"packetLoss":null,"bitrateKbps":null}),
                            });
                            if state == ConnectionState::Connected
                                && self.camera_enabled
                                && !local_camera_enabled
                                && camera_capture_pending.is_none()
                            {
                                camera_revision = camera_revision.wrapping_add(1).max(1);
                                local_camera_generation = local_camera_generation.wrapping_add(1);
                                let revision = camera_revision;
                                let generation = local_camera_generation;
                                camera_capture_pending = Some((revision, generation));
                                spawn_camera_capture(
                                    revision,
                                    generation,
                                    &camera_rtp_generation,
                                    None,
                                    self.camera_device_id.clone(),
                                    video_events_tx.clone(),
                                    video_failures_tx.clone(),
                                    media_effects.clone(),
                                    media_control_tx.clone(),
                                );
                                // Linux can enter the call with the camera already
                                // selected. Starting capture alone leaves the RTP
                                // gate closed forever; negotiate the send direction
                                // at the same time as the initial capture.
                                #[cfg(target_os = "linux")]
                                match self.camera_direction_request(true) {
                                    Ok((url, body, mid, request_id)) => {
                                        crate::startup_trace::meeting_event(
                                            "meeting_media_stage",
                                            crate::startup_trace::generation(),
                                            "meeting-call",
                                            "kind=camera stage=initial_publish_request outcome=started",
                                        );
                                        spawn_camera_direction_request(
                                            revision,
                                            generation,
                                            true,
                                            request_id,
                                            mid,
                                            self.auth.clone(),
                                            url,
                                            body,
                                            media_control_tx.clone(),
                                        );
                                    }
                                    Err(error) => {
                                        let _ = media_control_tx.send(
                                            MeetingMediaControlResult::CameraDirection {
                                                revision,
                                                generation,
                                                enabled: true,
                                                request_id: 0,
                                                mid: String::new(),
                                                result: Err(error),
                                            },
                                        );
                                    }
                                }
                            }
                            if state == ConnectionState::Failed {
                                return Err(AppError::new("meeting_transport", "A conexão de mídia WebRTC falhou."));
                            }
                            if terminal { break; }
                        }
                        crate::infrastructure::remote::meeting_rtc::Event::VideoAccessUnit {
                            track_id,
                            mid,
                            screen_share,
                            source_id: rtp_ssrc,
                            timestamp,
                            annex_b,
                            received_at,
                            #[cfg(feature = "dev-profiling")]
                            peer_event_queue_depth,
                            frame_sequence,
                            damage_generation,
                            recovery,
                            recovery_notify,
                        } => {
                            #[cfg(feature = "dev-profiling")]
                            let peer_event_queue_wait = received_at.elapsed();
                            let is_screen = screen_share || screen_tracks.contains(&track_id);
                            if !is_screen {
                                let Some(source_id) = mid
                                    .as_deref()
                                    .and_then(|mid| video_slots.source_for_mid(mid))
                                else {
                                    continue;
                                };
                                let mapped_participant = video_source_participants
                                    .get(&source_id)
                                    .map(|participant_id| {
                                        crate::startup_trace::short_hash(participant_id)
                                    });
                                if traced_video_mapping_states.insert((
                                    source_id,
                                    mapped_participant.clone(),
                                )) {
                                    crate::startup_trace::meeting_event(
                                        "meeting_video_source_mapping",
                                        crate::startup_trace::generation(),
                                        "meeting-video",
                                        &format!(
                                            "source_hash={} rtp_hash={} mid={} mapped={} participant_hash={}",
                                            crate::startup_trace::short_hash(
                                                &source_id.to_string()
                                            ),
                                            crate::startup_trace::short_hash(
                                                &rtp_ssrc.to_string()
                                            ),
                                            mid.as_deref().unwrap_or("unknown"),
                                            mapped_participant.is_some(),
                                            mapped_participant.as_deref().unwrap_or("none")
                                        ),
                                    );
                                }
                                let Some(participant_id) =
                                    video_source_participants.get(&source_id).cloned()
                                else {
                                    continue;
                                };
                                camera_track_sources.insert(track_id, source_id);
                                if !camera_decoders.contains_key(&source_id)
                                    && camera_decoders.len() >= MAX_CAMERA_DECODERS
                                {
                                    continue;
                                }
                                if let std::collections::hash_map::Entry::Vacant(entry) =
                                    camera_decoders.entry(source_id)
                                {
                                    let (sender, receiver) =
                                        sync_channel(REMOTE_VIDEO_DECODER_QUEUE_DEPTH);
                                    let queued = Arc::new(AtomicUsize::new(0));
                                    let parameter_sets = self.remote_h264_parameter_sets.clone();
                                    let worker_updates = updates.clone();
                                    let worker_participant_id = participant_id.clone();
                                    let worker = match thread::Builder::new()
                                        .name(format!("teams-camera-decode-{source_id}"))
                                        .spawn(move || {
                                            screen_decoder_worker(
                                                receiver,
                                                parameter_sets,
                                                worker_updates,
                                                VideoFrameTarget::Participant(worker_participant_id),
                                            )
                                        })
                                    {
                                        Ok(thread) => ScreenDecoderWorker {
                                            sender,
                                            thread,
                                            queued,
                                        },
                                        Err(_) => continue,
                                    };
                                    entry.insert(worker);
                                }
                                let Some(worker) = camera_decoders.get(&source_id) else {
                                    continue;
                                };
                                let access_unit_bytes = annex_b.len() as u64;
                                let now = StdInstant::now();
                                let queued = worker.queued.clone();
                                let queue_depth = queued.fetch_add(1, Ordering::AcqRel) + 1;
                                let send_result = worker.sender.try_send(ScreenAccessUnit {
                                    annex_b,
                                    rtp_timestamp: timestamp,
                                    received_at, frame_sequence, damage_generation, recovery: recovery.clone(), source_id: rtp_ssrc,
                                    #[cfg(feature = "dev-profiling")]
                                    peer_event_queue_wait,
                                    #[cfg(feature = "dev-profiling")]
                                    peer_event_queue_depth,
                                    recovery_notify: recovery_notify.clone(),
                                    queued_at: now,
                                    queued: queued.clone(),
                                });
                                let window = remote_video_ingress_windows
                                    .entry(source_id)
                                    .or_insert_with(|| RemoteVideoIngressWindow {
                                        started_at: now,
                                        access_units: 0,
                                        bytes: 0,
                                        queue_drops: 0,
                                        queue_high_water: 0,
                                        near_instant_access_units: 0,
                                        current_access_unit_burst: 0,
                                        max_access_unit_burst: 0,
                                        last_received_at: None,
                                    });
                                window.access_units = window.access_units.saturating_add(1);
                                window.bytes = window.bytes.saturating_add(access_unit_bytes);
                                if let Some(previous) = window.last_received_at {
                                    if received_at.saturating_duration_since(previous)
                                        <= Duration::from_millis(2)
                                    {
                                        window.current_access_unit_burst = window
                                            .current_access_unit_burst
                                            .saturating_add(1);
                                        window.near_instant_access_units = window
                                            .near_instant_access_units
                                            .saturating_add(1);
                                    } else {
                                        window.max_access_unit_burst = window
                                            .max_access_unit_burst
                                            .max(window.current_access_unit_burst);
                                        window.current_access_unit_burst = 1;
                                    }
                                } else {
                                    window.current_access_unit_burst = 1;
                                }
                                window.last_received_at = Some(received_at);
                                match send_result {
                                    Ok(()) => {
                                        window.queue_high_water =
                                            window.queue_high_water.max(queue_depth);
                                    }
                                    Err(TrySendError::Full(_)) => {
                                        queued.fetch_sub(1, Ordering::AcqRel);
                                        window.queue_drops = window.queue_drops.saturating_add(1);
                                        recovery.store(true, Ordering::Release);
                                        recovery_notify.notify_one();
                                    }
                                    Err(TrySendError::Disconnected(_)) => {
                                        queued.fetch_sub(1, Ordering::AcqRel);
                                        camera_decoders.remove(&source_id);
                                    }
                                }
                                let elapsed = now.duration_since(window.started_at);
                                if elapsed >= Duration::from_secs(5) {
                                    let seconds = elapsed.as_secs_f64().max(0.001);
                                    crate::startup_trace::meeting_event(
                                        "meeting_video_receive_window",
                                        crate::startup_trace::generation(),
                                        "meeting-video",
                                        &format!(
                                            "source_hash={} participant_hash={} access_units={} fps={:.1} bitrate_kbps={:.0} decoder_queue_drops={} queue_high_water={} near_instant_access_units={} max_access_unit_burst={}",
                                            crate::startup_trace::short_hash(
                                                &source_id.to_string()
                                            ),
                                            crate::startup_trace::short_hash(&participant_id),
                                            window.access_units,
                                            window.access_units as f64 / seconds,
                                            window.bytes as f64 * 8.0 / seconds / 1000.0,
                                            window.queue_drops,
                                            window.queue_high_water,
                                            window.near_instant_access_units,
                                            window.max_access_unit_burst.max(window.current_access_unit_burst),
                                        ),
                                    );
                                    window.started_at = now;
                                    window.access_units = 0;
                                    window.bytes = 0;
                                    window.queue_drops = 0;
                                    window.queue_high_water = queued.load(Ordering::Acquire);
                                    window.near_instant_access_units = 0;
                                    window.current_access_unit_burst = 0;
                                    window.max_access_unit_burst = 0;
                                    window.last_received_at = None;
                                }
                                continue;
                            }
                            screen_track_sources.insert(track_id.clone(), rtp_ssrc);
                            if !screen_decoders.contains_key(&rtp_ssrc)
                                && screen_decoders.len() >= MAX_SCREEN_DECODERS
                            {
                                continue;
                            }
                            let worker = match screen_decoders.entry(rtp_ssrc) {
                                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                                std::collections::hash_map::Entry::Vacant(entry) => {
                                    let (sender, receiver) =
                                        sync_channel(REMOTE_VIDEO_DECODER_QUEUE_DEPTH);
                                    let queued = Arc::new(AtomicUsize::new(0));
                                    let parameter_sets = self.remote_h264_parameter_sets.clone();
                                    let worker_updates = updates.clone();
                                    let worker = match thread::Builder::new()
                                        .name(format!("teams-screen-decode-{rtp_ssrc}"))
                                        .spawn(move || screen_decoder_worker(receiver, parameter_sets, worker_updates, VideoFrameTarget::ScreenShare))
                                    {
                                        Ok(thread) => ScreenDecoderWorker {
                                            sender,
                                            thread,
                                            queued,
                                        },
                                        Err(_error) => {
                                            let _ = updates.send(MeetingCallUpdate { kind: "issue".into(), data: json!({"code":"meeting_request"}) });
                                            continue;
                                        }
                                    };
                                    entry.insert(worker)
                                }
                            };
                            let queued = worker.queued.clone();
                            queued.fetch_add(1, Ordering::AcqRel);
                            match worker.sender.try_send(ScreenAccessUnit {
                                annex_b,
                                rtp_timestamp: timestamp,
                                received_at,
                                #[cfg(feature = "dev-profiling")]
                                peer_event_queue_wait,
                                #[cfg(feature = "dev-profiling")]
                                peer_event_queue_depth,
                                frame_sequence,
                                damage_generation,
                                recovery: recovery.clone(),
                                recovery_notify: recovery_notify.clone(),
                                source_id: rtp_ssrc,
                                queued_at: StdInstant::now(),
                                queued: queued.clone(),
                            }) {
                                Ok(()) => {}
                                Err(TrySendError::Full(_)) => {
                                    queued.fetch_sub(1, Ordering::AcqRel);
                                    recovery.store(true, Ordering::Release);
                                    recovery_notify.notify_one();
                                }
                                Err(TrySendError::Disconnected(_)) => {
                                    queued.fetch_sub(1, Ordering::AcqRel);
                                    screen_decoders.remove(&rtp_ssrc);
                                }
                            }
                        }
                        crate::infrastructure::remote::meeting_rtc::Event::TrackOpened { track_id, codec, screen_share, mid } => {
                            if screen_share {
                                screen_tracks.insert(track_id.clone());
                            }
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "track".into(),
                                data: json!({"trackId":track_id,"codec":format!("{codec:?}"),"screenShareHint":screen_share,"mid":mid}),
                            });
                        }
                        crate::infrastructure::remote::meeting_rtc::Event::TrackClosed(track_id) => {
                            screen_tracks.remove(&track_id);
                            if let Some(source_id) = camera_track_sources.remove(&track_id)
                                && !camera_track_sources.values().any(|active| *active == source_id)
                            {
                                if let Some(worker) = camera_decoders.remove(&source_id) {
                                    let ScreenDecoderWorker { sender, thread, .. } = worker;
                                    drop(sender);
                                    let _ = tokio::task::spawn_blocking(move || thread.join()).await;
                                }
                                if let Some(participant_id) =
                                    video_source_participants.get(&source_id)
                                    && !camera_track_sources.values().any(|active_source| {
                                        video_source_participants.get(active_source)
                                            == Some(participant_id)
                                    })
                                {
                                    updates.remove_participant_video_frame(participant_id);
                                }
                            }
                            if let Some(source_id) = screen_track_sources.remove(&track_id) {
                                if !screen_track_sources.values().any(|active| *active == source_id) {
                                    if let Some(worker) = screen_decoders.remove(&source_id) {
                                        let ScreenDecoderWorker { sender, thread, .. } = worker;
                                        drop(sender);
                                        let _ = tokio::task::spawn_blocking(move || thread.join()).await;
                                    }
                                }
                                if screen_decoders.is_empty() {
                                    let _ = updates.send(MeetingCallUpdate {
                                        kind: "screenShare".into(),
                                        data: json!({"active":local_screen_active}),
                                    });
                                }
                            }
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "trackClosed".into(),
                                data: json!({"trackId":track_id}),
                            });
                        }
                        crate::infrastructure::remote::meeting_rtc::Event::Media { track_id: _, packet } => {
                            let level = packet.audio_level;
                            if level.is_some() {
                                remote_audio_level_packets = remote_audio_level_packets.saturating_add(1);
                            }
                            let now = Instant::now();
                            if !packet.contributing_sources.is_empty() {
                                // Mixed meeting audio lists active speakers in the RTP CSRC header
                                // while `packet.source_id` is the mixer SSRC.
                                let mut matched_any = false;
                                for csrc in &packet.contributing_sources {
                                    if let Some(source) = audio_source_participants.get(csrc) {
                                        matched_any = true;
                                        remote_audio_source_hits = remote_audio_source_hits.saturating_add(1);
                                        let voice_activity = source.microphone_muted != Some(true);
                                        if let Some(is_speaking) = speaking_activity.observe(
                                            &source.participant_id,
                                            voice_activity,
                                            now,
                                        ) {
                                            self.set_participant_speaking(
                                                &source.participant_id,
                                                is_speaking,
                                                &updates,
                                            );
                                        }
                                    }
                                }
                                if !matched_any {
                                    remote_audio_source_misses = remote_audio_source_misses.saturating_add(1);
                                }
                            } else if let Some(source) = audio_source_participants.get(&packet.source_id) {
                                remote_audio_source_hits = remote_audio_source_hits.saturating_add(1);
                                if level.is_some_and(|level| level.voice) {
                                    remote_audio_voice_bit_hits = remote_audio_voice_bit_hits.saturating_add(1);
                                }
                                let (voice_activity, used_level_fallback) = remote_voice_activity_from_level(
                                    source.microphone_muted,
                                    level,
                                );
                                if used_level_fallback {
                                    remote_audio_level_fallback_hits = remote_audio_level_fallback_hits.saturating_add(1);
                                }
                                if let Some(is_speaking) = speaking_activity.observe(
                                    &source.participant_id,
                                    voice_activity,
                                    now,
                                ) {
                                    self.set_participant_speaking(
                                        &source.participant_id,
                                        is_speaking,
                                        &updates,
                                    );
                                }
                            } else {
                                remote_audio_source_misses = remote_audio_source_misses.saturating_add(1);
                            }
                            if let Some(worker) = voice_worker.as_ref() {
                                worker.play_opus(packet.payload.to_vec());
                            }
                        }
                        crate::infrastructure::remote::meeting_rtc::Event::ChannelData { id, payload } => {
                            if id == crate::infrastructure::remote::teams::captions_data_id() {
                                self.ingest_caption_payload(&payload, &updates);
                            }
                        }
                        _ => {}
                    }
                },
                result = video_control_rx.recv() => {
                    #[cfg(feature = "dev-profiling")]
                    let _pump_step = SlowCallPumpStep::begin("video_control_result");
                    let Some((request, succeeded)) = result else {
                        return Err(AppError::new(
                            "meeting_video_control",
                            "O canal de controle de vídeo foi encerrado.",
                        ));
                    };
                    if video_control_inflight.as_ref() == Some(&request) {
                        video_slots.finish(&request, succeeded);
                        crate::startup_trace::meeting_event(
                            "meeting_video_receive_result",
                            crate::startup_trace::generation(),
                            "meeting-call",
                            &format!(
                                "mid={} source_hash={} detail={} outcome={}",
                                request.mid,
                                request
                                    .source_id
                                    .map(|source| crate::startup_trace::short_hash(&source.to_string()))
                                    .unwrap_or_else(|| "none".to_owned()),
                                request.detail.as_str(),
                                if succeeded { "accepted" } else { "failed" },
                            ),
                        );
                        video_control_inflight = None;
                    }
                }
                result = reaction_results_rx.recv() => {
                    #[cfg(feature = "dev-profiling")]
                    let _pump_step = SlowCallPumpStep::begin("reaction_result");
                    if let Some(result) = result {
                        match result.result {
                            Ok(()) => {}
                            Err(error) => {
                                let _ = updates.send(MeetingCallUpdate {
                                    kind: "issue".into(),
                                    data: json!({"code": error.code}),
                                });
                            }
                        }
                    }
                }
                recorder_result = recorder_results_rx.recv() => {
                    #[cfg(feature = "dev-profiling")]
                    let _pump_step = SlowCallPumpStep::begin("recorder_result");
                    if let Some(result) = recorder_result {
                        self.handle_recorder_task_result(
                            result,
                            &recorder_results_tx,
                            &updates,
                        );
                    }
                }
                result = hand_results_rx.recv() => {
                    #[cfg(feature = "dev-profiling")]
                    let _pump_step = SlowCallPumpStep::begin("hand_result");
                    let Some(result) = result else {
                        return Err(AppError::new(
                            "meeting_hand",
                            "O canal de controle de mão levantada foi encerrado.",
                        ));
                    };
                    if result.generation != hand_request_generation {
                        continue;
                    }
                    hand_request_pending = false;
                    match result.result {
                        Ok(body) if result.raised => {
                            let state_id = body
                                .pointer("/publishStateResponse/stateId")
                                .and_then(Value::as_str)
                                .filter(|value| !value.is_empty())
                                .map(str::to_owned);
                            if let Some(state_id) = state_id {
                                let rank = body
                                    .pointer("/publishStateResponse/typeRank")
                                    .and_then(Value::as_u64);
                                self.own_hand_state_id = Some(state_id.clone());
                                self.set_local_hand_state(true, Some(&state_id), rank, &updates);
                            } else {
                                let _ = updates.send(MeetingCallUpdate {
                                    kind: "hand".into(),
                                    data: json!({"raised": false}),
                                });
                                let _ = updates.send(MeetingCallUpdate {
                                    kind: "issue".into(),
                                    data: json!({"code": "meeting_hand"}),
                                });
                            }
                        }
                        Ok(_) => {
                            self.own_hand_state_id = None;
                            self.set_local_hand_state(false, None, None, &updates);
                        }
                        Err(error) => {
                            let current_state_id = self
                                .own_hand_state_id
                                .clone()
                                .or_else(|| self.local_hand_state_id());
                            self.set_local_hand_state(
                                current_state_id.is_some(),
                                current_state_id.as_deref(),
                                None,
                                &updates,
                            );
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "issue".into(),
                                data: json!({"code": error.code}),
                            });
                        }
                    }
                }
                _ = speaking_expiry.tick() => {
                    #[cfg(feature = "dev-profiling")]
                    let _pump_step = SlowCallPumpStep::begin("speaking_expiry");
                    let now = Instant::now();
                    for participant_id in speaking_activity.expire(now) {
                        self.set_participant_speaking(&participant_id, false, &updates);
                    }
                    if muted_speech_detector.expire(now) {
                        self.set_local_muted_speaking(false, &updates);
                    }
                    if last_remote_audio_report_at.elapsed() >= Duration::from_secs(5) {
                        crate::startup_trace::meeting_event(
                            "meeting_remote_audio_activity",
                            crate::startup_trace::generation(),
                            "meeting-call",
                            &format!(
                                "audio_level_extmap_id={:?} source_roster_hits={} source_roster_misses={} audio_level_packets={} voice_bit_hits={} level_fallback_hits={}",
                                self.audio_level_extension_id,
                                remote_audio_source_hits,
                                remote_audio_source_misses,
                                remote_audio_level_packets,
                                remote_audio_voice_bit_hits,
                                remote_audio_level_fallback_hits,
                            ),
                        );
                        remote_audio_source_hits = 0;
                        remote_audio_source_misses = 0;
                        remote_audio_level_packets = 0;
                        remote_audio_voice_bit_hits = 0;
                        remote_audio_level_fallback_hits = 0;
                        last_remote_audio_report_at = StdInstant::now();
                    }
                }
                _ = video_expiry.tick() => {
                    #[cfg(feature = "dev-profiling")]
                    let _pump_step = SlowCallPumpStep::begin("video_expiry");
                    updates.expire_participant_video_frames(StdInstant::now());
                    if self.reaction_feed.prune(StdInstant::now()) {
                        self.publish_reactions(&updates);
                    }
                }
                stats_result = stats_result_rx.recv(), if stats_worker_available => {
                    #[cfg(feature = "dev-profiling")]
                    let _pump_step = SlowCallPumpStep::begin("rtc_stats_result");
                    if let Some((trace_transport, result)) = stats_result {
                        stats_query_pending = false;
                        if trace_transport {
                            last_transport_trace_at = StdInstant::now();
                        }
                        if let Ok(qualities) = result {
                            let sampled_at = StdInstant::now();
                            let (send_bitrate_kbps, receive_bitrate_kbps) =
                                previous_traffic_sample
                                    .map(|(previous_at, previous_sent, previous_received)| {
                                        let elapsed = sampled_at.saturating_duration_since(previous_at);
                                        (
                                            measured_bitrate_kbps(
                                                qualities.bytes_sent,
                                                previous_sent,
                                                elapsed,
                                            ),
                                            measured_bitrate_kbps(
                                                qualities.bytes_received,
                                                previous_received,
                                                elapsed,
                                            ),
                                        )
                                    })
                                    .unwrap_or((None, None));
                            previous_traffic_sample = Some((
                                sampled_at,
                                qualities.bytes_sent,
                                qualities.bytes_received,
                            ));
                            let round_trip_ms = qualities
                                .round_trip_ms
                                .filter(|value| value.is_finite() && *value >= 0.0);
                            let jitter_ms = qualities
                                .inbound
                                .iter()
                                .filter_map(|quality| quality.jitter_ms)
                                .chain(qualities.outbound.iter().filter_map(|quality| quality.jitter_ms))
                                .filter(|value| value.is_finite())
                                .reduce(f32::max);
                            let packet_loss = qualities
                                .inbound
                                .iter()
                                .filter_map(|quality| quality.packet_loss_percent)
                                .chain(qualities.outbound.iter().filter_map(|quality| quality.packet_loss_percent))
                                .filter(|value| value.is_finite())
                                .reduce(f32::max);
                            let mut participant_levels: HashMap<String, u8> = HashMap::new();
                            for quality in qualities.inbound {
                                let participant_id = if quality.kind.eq_ignore_ascii_case("video") {
                                    video_slots
                                        .source_for_mid(&quality.mid)
                                        .and_then(|source_id| video_source_participants.get(&source_id))
                                } else if quality.kind.eq_ignore_ascii_case("audio") {
                                    audio_source_participants
                                        .get(&quality.source_id)
                                        .map(|source| &source.participant_id)
                                } else {
                                    None
                                };
                                let Some(participant_id) = participant_id else {
                                    continue;
                                };
                                let Some(level) = network_quality_level(
                                    quality.jitter_ms,
                                    quality.packet_loss_percent,
                                ) else {
                                    continue;
                                };
                                participant_levels
                                    .entry(participant_id.clone())
                                    .and_modify(|existing| *existing = (*existing).min(level))
                                    .or_insert(level);
                            }
                            participant_levels.remove(&local_participant_id);
                            if let Some(level) = aggregate_network_quality(qualities.outbound.iter().map(
                                |quality| (quality.jitter_ms, quality.packet_loss_percent),
                            )) {
                                participant_levels.insert(local_participant_id.clone(), level);
                            }
                            let participant_ids = self.roster
                                .get("participants")
                                .and_then(Value::as_object)
                                .map(|participants| participants.keys().cloned().collect::<Vec<_>>())
                                .unwrap_or_default();
                            for participant_id in participant_ids {
                                self.set_participant_connection_quality(
                                    &participant_id,
                                    participant_levels.get(&participant_id).copied(),
                                    &updates,
                                );
                            }
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "network".into(),
                                data: json!({
                                    "connectionState": if rtc_connected { "connected" } else { "connecting" },
                                    "rttMs": round_trip_ms,
                                    "packetLoss": packet_loss,
                                    "jitterMs": jitter_ms,
                                    "sendBitrateKbps": send_bitrate_kbps,
                                    "receiveBitrateKbps": receive_bitrate_kbps,
                                    "microphoneCaptureObserved": microphone_capture_has_data,
                                    "remoteAudioReceived": remote_audio_source_hits > 0,
                                }),
                            });
                        }
                    } else {
                        stats_worker_available = false;
                        stats_query_pending = false;
                    }
                }
                _ = network_quality_poll.tick() => {
                    #[cfg(feature = "dev-profiling")]
                    let _pump_step = SlowCallPumpStep::begin("network_quality_poll");
                    let trace_transport = crate::startup_trace::meeting_enabled()
                        && last_transport_trace_at.elapsed() >= Duration::from_secs(5);
                    if trace_transport {
                        let sent_audio_packets =
                            sent_audio_packet_count.swap(0, Ordering::Relaxed);
                        let sent_camera_packets =
                            sent_camera_packet_count.swap(0, Ordering::Relaxed);
                        crate::startup_trace::meeting_event(
                            "meeting_media_flow",
                            crate::startup_trace::generation(),
                            "meeting-call",
                            &format!(
                                "kind=outbound stage=track_write rtc_connected={} audio_captured={} audio_sent={} microphone_enabled={} mic_gate={} camera_sent={} camera_enabled={} camera_rtp_enabled={} camera_gate={}",
                                rtc_connected,
                                captured_audio_packets,
                                sent_audio_packets,
                                self.microphone_enabled,
                                microphone_rtp_gate.load(Ordering::Acquire),
                                sent_camera_packets,
                                local_camera_enabled,
                                local_camera_rtp_enabled,
                                camera_rtp_gate.load(Ordering::Acquire),
                            ),
                        );
                        captured_audio_packets = 0;
                        last_media_flow_report_at = StdInstant::now();
                    }
                    let request_started = stats_worker_available
                        && !stats_query_pending
                        && stats_request_tx.try_send(trace_transport).is_ok()
                    ;
                    if request_started {
                        stats_query_pending = true;
                    }
                    if trace_transport && request_started {
                        last_transport_trace_at = StdInstant::now();
                    }
                }
                callback = self.realtime.callbacks.recv() => {
                    #[cfg(feature = "dev-profiling")]
                    let _pump_step = SlowCallPumpStep::begin("signaling_callback");
                    let Some(callback) = callback else {
                        return Err(AppError::new("meeting_signaling_closed", "O canal de sinalização da chamada foi encerrado."));
                    };
                    let in_lobby = callback.body.pointer("/callAcceptance/callState").and_then(Value::as_str) == Some("inLobby");
                    let consent_was_required = self.media_status.consent_required;
                    self.handle_callback(callback, &updates, &media_control_tx).await?;
                    if !consent_was_required && self.media_status.consent_required {
                        microphone_revision = microphone_revision.wrapping_add(1).max(1);
                        microphone_rtp_revision.store(microphone_revision, Ordering::Release);
                        microphone_rtp_gate.store(false, Ordering::Release);
                        microphone_unmute_pending_revision = None;
                        self.microphone_enabled = false;
                        if let Some(worker) = voice_worker.take() {
                            worker.stop().await;
                        }
                        if muted_speech_detector.clear() {
                            self.set_local_muted_speaking(false, &updates);
                        }
                        self.set_local_participant_muted(true, &updates);
                        if let Ok((url, body, sequence)) = self.microphone_state_request(false) {
                            spawn_microphone_state_request(
                                microphone_revision,
                                false,
                                sequence,
                                self.auth.clone(),
                                url,
                                body,
                                media_control_tx.clone(),
                            );
                        }
                        camera_revision = camera_revision.wrapping_add(1).max(1);
                        camera_rtp_gate.store(false, Ordering::Release);
                        local_camera_rtp_enabled = false;
                        self.camera_enabled = false;
                        camera_capture_pending = None;
                        local_camera_generation = local_camera_generation.wrapping_add(1);
                        camera_rtp_generation.store(local_camera_generation, Ordering::Release);
                        if let Some(worker) = camera_worker.take() {
                            worker.stop().await;
                        }
                        local_camera_enabled = false;
                        self.set_local_camera_enabled(false, &updates);
                        updates.remove_participant_video_frame(&local_participant_id);
                        if rtc_connected
                            && let Ok((url, body, mid, request_id)) =
                                self.camera_direction_request(false)
                        {
                            spawn_camera_direction_request(
                                camera_revision,
                                local_camera_generation,
                                false,
                                request_id,
                                mid,
                                self.auth.clone(),
                                url,
                                body,
                                media_control_tx.clone(),
                            );
                        }
                        self.publish_local_media_state(false, &updates);
                    }
                    self.advance_recorder_flows(&recorder_results_tx, &updates);
                    let max_bitrate_bps = self.camera_max_bitrate_bps.load(Ordering::Acquire);
                    if max_bitrate_bps > 0
                        && let Some(worker) = camera_worker.as_ref()
                    {
                        worker.set_max_bitrate_bps(max_bitrate_bps);
                    }
                    let max_fs = self.camera_max_fs.load(Ordering::Acquire);
                    if max_fs > 0
                        && let Some(worker) = camera_worker.as_ref()
                    {
                        worker.set_max_fs(max_fs);
                    }
                    if self.camera_keyframe_requested.swap(false, Ordering::AcqRel) {
                        request_camera_keyframe_at_most_once_per_second(
                            camera_worker.as_ref(),
                            &mut last_camera_keyframe_request_at,
                        );
                    }
                    screen_source_ids = screen_sources_from_roster(&self.roster);
                    let next_video_source_participants = video_sources_from_roster(&self.roster);
                    let video_source_mapping_changed =
                        video_source_participants != next_video_source_participants;
                    let previous_video_source_participants = std::mem::replace(
                        &mut video_source_participants,
                        next_video_source_participants,
                    );
                    if video_source_mapping_changed {
                        crate::startup_trace::meeting_event(
                            "meeting_video_roster_sources",
                            crate::startup_trace::generation(),
                            "meeting-video",
                            &format!("source_count={}", video_source_participants.len()),
                        );
                    }
                    audio_source_participants = audio_sources_from_roster(&self.roster);
                    let mut available_speakers = audio_source_participants
                        .values()
                        .filter(|source| source.microphone_muted != Some(true))
                        .map(|source| source.participant_id.clone())
                        .collect::<HashSet<_>>();
                    if self.microphone_enabled {
                        available_speakers.insert(local_participant_id.clone());
                    }
                    for participant_id in speaking_activity.clear_unavailable(&available_speakers) {
                        self.set_participant_speaking(&participant_id, false, &updates);
                    }
                    let stale_camera_sources = camera_decoders
                        .keys()
                        .filter(|source_id| !video_source_participants.contains_key(source_id))
                        .copied()
                        .collect::<Vec<_>>();
                    for source_id in stale_camera_sources {
                        if let Some(participant_id) = previous_video_source_participants
                            .get(&source_id)
                            .filter(|participant_id| {
                                !video_source_participants
                                    .values()
                                    .any(|current| current == *participant_id)
                            })
                        {
                            updates.remove_participant_video_frame(participant_id);
                        }
                        camera_track_sources.retain(|_, active_source| *active_source != source_id);
                        if let Some(worker) = camera_decoders.remove(&source_id) {
                            let ScreenDecoderWorker { sender, thread, .. } = worker;
                            drop(sender);
                            let _ = tokio::task::spawn_blocking(move || thread.join()).await;
                        }
                    }
                    let stale_sources = screen_decoders
                        .keys()
                        // Teams can publish the SDP track before its roster
                        // mediaStreams entry arrives (and some roster updates
                        // omit that entry altogether). Once the SDP has
                        // identified an open applicationsharing-video track,
                        // keep its decoder alive until TrackClosed; otherwise
                        // an unrelated roster refresh tears down a valid share.
                        .filter(|source_id| {
                            !screen_source_ids.contains(source_id)
                                && !screen_track_sources
                                    .values()
                                    .any(|active_source| active_source == *source_id)
                        })
                        .copied()
                        .collect::<Vec<_>>();
                    for source_id in stale_sources {
                        if let Some(worker) = screen_decoders.remove(&source_id) {
                            let ScreenDecoderWorker { sender, thread, .. } = worker;
                            drop(sender);
                            let _ = tokio::task::spawn_blocking(move || thread.join()).await;
                        }
                        screen_track_sources.retain(|_, active_source| *active_source != source_id);
                    }
                    if screen_decoders.is_empty() {
                        let _ = updates.send(MeetingCallUpdate { kind: "screenShare".into(), data: json!({"active":local_screen_active}) });
                    }
                    if in_lobby {
                        self.join_deadline = None;
                    }
                    if self.ended { break; }
                },
                keep_alive_result = keep_alive_tasks.join_next(), if !keep_alive_tasks.is_empty() => {
                    #[cfg(feature = "dev-profiling")]
                    let _pump_step = SlowCallPumpStep::begin("keepalive_result");
                    keep_alive_in_flight = false;
                    let (outcome, elapsed_us) = match keep_alive_result {
                        Some(Ok(result)) => result,
                        Some(Err(_)) => ("task_failed", 0),
                        None => ("missing_result", 0),
                    };
                    crate::startup_trace::meeting_event(
                        "meeting_call_keepalive",
                        crate::startup_trace::generation(),
                        "meeting-call",
                        &format!("outcome={outcome} elapsed_us={elapsed_us}"),
                    );
                },
                _ = sleep_until(call_leg_due), if self.keep_alive_deadline.is_some() => {
                    #[cfg(feature = "dev-profiling")]
                    let _pump_step = SlowCallPumpStep::begin("keepalive_schedule");
                    if !keep_alive_in_flight
                        && let Some(url) = self.call_leg.clone()
                    {
                        keep_alive_in_flight = true;
                        let auth = self.auth.clone();
                        keep_alive_tasks.spawn(async move {
                            let started_at = StdInstant::now();
                            let outcome = match timeout(
                                KEEP_ALIVE_TIMEOUT,
                                TeamsSignalingClient::new(auth)
                                    .post_json(&url, json!({"callParticipantUpdate":{}})),
                            )
                            .await
                            {
                                Ok(Ok(_)) => "accepted",
                                Ok(Err(_)) => "failed",
                                Err(_) => "timeout",
                            };
                            (outcome, started_at.elapsed().as_micros())
                        });
                    }
                    self.keep_alive_deadline = Some(Instant::now() + self.keep_alive_period);
                },
                _ = sleep_until(join_due), if self.join_deadline.is_some() => {
                    #[cfg(feature = "dev-profiling")]
                    let _pump_step = SlowCallPumpStep::begin("join_timeout");
                    return Err(AppError::new("meeting_join_timeout", "Teams não confirmou a conexão da chamada em 60 segundos."));
                }
            }
            }
            Ok::<(), AppError>(())
        }.await;

        microphone_rtp_gate.store(false, Ordering::Release);
        microphone_rtp_revision.fetch_add(1, Ordering::AcqRel);
        audio_writer.abort();
        camera_rtp_gate.store(false, Ordering::Release);
        camera_rtp_generation.fetch_add(1, Ordering::AcqRel);
        camera_writer.abort();

        // Refuse late async completions once the event pump ends. A camera
        // worker produced after this point is stopped by its sender task;
        // also dispose of any capture result already queued for the pump.
        media_control_rx.close();
        while let Ok(result) = media_control_rx.try_recv() {
            if let MeetingMediaControlResult::CameraCapture {
                result: Ok(worker), ..
            } = result
            {
                spawn_camera_worker_stop(worker);
            }
        }

        let (outcome, error_code) = match &loop_result {
            Ok(()) => ("ok", "none"),
            Err(error) => ("error", error.code.as_str()),
        };
        crate::startup_trace::meeting_event(
            "meeting_call_loop_end",
            crate::startup_trace::generation(),
            "meeting-call",
            &format!(
                "outcome={outcome} error_code={error_code} remote_end={} camera_enabled={} microphone_enabled={}",
                self.ended, self.camera_enabled, self.microphone_enabled,
            ),
        );
        self.camera_enabled = false;
        self.publish_local_media_state(false, &updates);
        updates.remove_participant_video_frame(&local_participant_id);
        if let Some(worker) = camera_worker.take() {
            worker.stop().await;
        }

        // Dropping each sender lets the decoder drain its bounded queue and
        // exit; join the workers before tearing down the RTC session.
        for (_, worker) in screen_decoders.drain() {
            let ScreenDecoderWorker { sender, thread, .. } = worker;
            drop(sender);
            let _ = tokio::task::spawn_blocking(move || thread.join()).await;
        }
        for (_, worker) in camera_decoders.drain() {
            let ScreenDecoderWorker { sender, thread, .. } = worker;
            drop(sender);
            let _ = tokio::task::spawn_blocking(move || thread.join()).await;
        }
        updates.clear_participant_video_frames();
        if local_camera_enabled || local_camera_rtp_enabled {
            match self.set_camera_direction(false).await {
                Ok(()) => crate::startup_trace::meeting_event(
                    "meeting_media_stage",
                    crate::startup_trace::generation(),
                    "meeting-call",
                    "kind=camera stage=retire_publish outcome=accepted",
                ),
                Err(error) => crate::startup_trace::meeting_event(
                    "meeting_media_stage",
                    crate::startup_trace::generation(),
                    "meeting-call",
                    &format!(
                        "kind=camera stage=retire_publish outcome=error error_code={}",
                        error.code,
                    ),
                ),
            }
        }
        if let Some(worker) = screen_worker.take() {
            worker.stop().await;
        }
        if let Some(worker) = voice_worker.take() {
            worker.stop().await;
        }

        let _ = updates.send(MeetingCallUpdate {
            kind: "state".into(),
            data: json!({"value":"leaving"}),
        });
        if let Err(error) = &loop_result {
            let _ = updates.send(MeetingCallUpdate {
                kind: "issue".into(),
                data: json!({"code":error.code}),
            });
        }
        let leave_outcome = match self.close(true).await {
            Ok(outcome) => outcome,
            Err(call) => {
                // The bounded remote leave attempts failed. Keep the
                // signaling worker and meeting window available so the user
                // can retry and a late remote-end callback can reconcile it.
                let _ = updates.send(MeetingCallUpdate {
                    kind: "issue".into(),
                    data: json!({"code":"meeting_signaling"}),
                });
                let _ = updates.send(MeetingCallUpdate {
                    kind: "state".into(),
                    data: json!({"value":"failed"}),
                });
                call.wait_for_leave_confirmation(&mut commands, &updates)
                    .await
            }
        };
        let state = if leave_outcome == MeetingLeaveOutcome::RemoteEnded
            || (leave_outcome == MeetingLeaveOutcome::Confirmed && loop_result.is_ok())
        {
            "ended"
        } else {
            "failed"
        };
        if leave_outcome == MeetingLeaveOutcome::Unconfirmed {
            // The command sender was dropped while leave remained
            // unconfirmed; the app is shutting down, so release local state.
            crate::startup_trace::meeting_event(
                "meeting_leave_request",
                crate::startup_trace::generation(),
                "meeting-call",
                "outcome=unconfirmed_after_retries",
            );
        }
        let _ = updates.send(MeetingCallUpdate {
            kind: "state".into(),
            data: json!({"value":state}),
        });
        loop_result
    }
}
