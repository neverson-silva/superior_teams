//! Local voice capture, playback, and acoustic echo cancellation lifecycle.
use super::*;

fn meeting_audio_effect_status(status: &native_media_effects::EffectStatus) -> &'static str {
    match status {
        native_media_effects::EffectStatus::Disabled => "disabled",
        native_media_effects::EffectStatus::Initializing => "initializing",
        native_media_effects::EffectStatus::Active { .. } => "active",
        native_media_effects::EffectStatus::Degraded { .. } => "degraded",
        native_media_effects::EffectStatus::Fallback { .. } => "fallback",
        native_media_effects::EffectStatus::Unavailable { .. } => "unavailable",
    }
}

impl MeetingAecLease {
    pub(super) fn enable(audio: AudioEffectsHandle) -> Result<Self, String> {
        let mut config = audio.config();
        let previous = config.echo_cancellation;
        if previous.enabled {
            return Ok(Self {
                audio,
                previous,
                configured: previous,
                restore_on_drop: false,
            });
        }

        config.echo_cancellation.enabled = true;
        if config.echo_cancellation.stream_delay_ms == 0 {
            config.echo_cancellation.stream_delay_ms = MEETING_AEC_DEFAULT_STREAM_DELAY_MS;
        }
        let configured = config.echo_cancellation;
        audio
            .apply_config(config)
            .map_err(|error| error.to_string())?;

        Ok(Self {
            audio,
            previous,
            configured,
            restore_on_drop: true,
        })
    }
}

impl Drop for MeetingAecLease {
    fn drop(&mut self) {
        if !self.restore_on_drop {
            return;
        }

        // Preserve concurrent changes to noise suppression, gain, and other
        // effects. If AEC itself was changed while the call was active, leave
        // the user's new AEC setting intact as well.
        let mut current = self.audio.config();
        if current.echo_cancellation != self.configured {
            return;
        }
        current.echo_cancellation = self.previous;
        let _ = self.audio.apply_config(current);
    }
}

impl VoiceIoWorker {
    pub(super) fn start(
        microphone_id: Option<String>,
        speaker_id: Option<String>,
        media_effects: Option<Arc<native_media_effects::NativeMediaEffects>>,
        playback_enabled: bool,
    ) -> Self {
        let (command_tx, command_rx) = std::sync::mpsc::sync_channel(16);
        let (event_tx, event_rx) = mpsc::channel(8);
        let worker = thread::Builder::new()
            .name("superior-media-voice".into())
            .spawn(move || {
                let engine = NativeMediaEngine::for_host();
                // A Bluetooth headset may replace its A2DP endpoints when the
                // HFP/HSP microphone profile becomes active. Prepare the pair
                // before either stream opens, then keep the route lease alive
                // until playback and capture have both been dropped.
                let route_lease = match engine
                    .audio()
                    .prepare_voice_call_route(microphone_id.as_deref(), speaker_id.as_deref())
                {
                    Ok(route) => route,
                    Err(error) => {
                        let _ = event_tx
                            .try_send(VoiceIoEvent::PlaybackIssue(error.to_string()));
                        None
                    }
                };
                let microphone_id = route_lease
                    .as_ref()
                    .and_then(|route| route.input_id())
                    .map(str::to_owned)
                    .or(microphone_id);
                let speaker_id = route_lease
                    .as_ref()
                    .and_then(|route| route.output_id())
                    .map(str::to_owned)
                    .or(speaker_id);
                let mut microphone: Option<Box<dyn VoiceCapture>> = None;
                let trace_generation = crate::startup_trace::generation();
                let mut playback: Option<Box<dyn VoicePlayback>> = if playback_enabled {
                    match engine.audio().open_voice_playback(speaker_id.as_deref()) {
                        Ok(playback) => Some(playback),
                        Err(error) => {
                            let _ = event_tx
                                .try_send(VoiceIoEvent::PlaybackIssue(error.to_string()));
                            None
                        }
                    }
                } else {
                    None
                };
                let render_reference_available = if let (Some(effects), Some(playback)) =
                    (media_effects.as_ref(), playback.as_mut())
                {
                    match playback
                        .set_render_reference_sink(Some(effects.audio_render_reference_sink()))
                    {
                        Ok(()) => true,
                        Err(_error) => {
                            crate::startup_trace::meeting_event(
                                "meeting_audio_aec",
                                trace_generation,
                                "meeting-audio",
                                "stage=render_reference outcome=error",
                            );
                            false
                        }
                    }
                } else {
                    false
                };
                let aec_setup = if render_reference_available {
                    media_effects
                        .as_ref()
                        .map(|effects| MeetingAecLease::enable(effects.audio()))
                } else {
                    None
                };
                let (_aec_lease, aec_enabled) = match aec_setup {
                    Some(Ok(lease)) => (Some(lease), true),
                    Some(Err(_error)) => {
                        crate::startup_trace::meeting_event(
                            "meeting_audio_aec",
                            trace_generation,
                            "meeting-audio",
                            "stage=configure outcome=error",
                        );
                        (None, false)
                    }
                    None => (None, false),
                };
                let audio_effects = media_effects.as_ref().map(|effects| effects.audio());
                let initial_audio_metrics = audio_effects.as_ref().map(AudioControlPort::metrics);
                let configured_delay_ms = audio_effects
                    .as_ref()
                    .map(AudioControlPort::config)
                    .map(|config| config.echo_cancellation.stream_delay_ms)
                    .unwrap_or(0);
                crate::startup_trace::meeting_event(
                    "meeting_audio_aec",
                    trace_generation,
                    "meeting-audio",
                    &format!(
                        "stage=worker_setup playback_enabled={} render_reference_available={} aec_enabled={} stream_delay_ms={}",
                        playback_enabled,
                        render_reference_available,
                        aec_enabled,
                        configured_delay_ms
                    ),
                );
                let mut last_audio_metrics_report = Instant::now();

                if media_effects.is_none() {
                    crate::startup_trace::meeting_event(
                        "meeting_audio_aec",
                        trace_generation,
                        "meeting-audio",
                        "stage=processor outcome=unavailable reason=effects_engine_missing",
                    );
                }

                loop {
                    match command_rx.recv_timeout(Duration::from_millis(5)) {
                        Ok(VoiceIoCommand::Stop) => break,
                        Ok(VoiceIoCommand::EnsureMicrophoneCapture(reply)) => {
                            let result = if microphone.is_some() {
                                Ok(())
                            } else {
                                // Build the DSP first: neural model initialization can be
                                // expensive, and the device stream should not be left running
                                // without its configured processor while the model loads.
                                let processor = media_effects.as_ref().and_then(|effects| {
                                    match effects.create_audio_pipeline() {
                                        Ok(processor) => Some(processor),
                                        Err(_error) => {
                                            crate::startup_trace::meeting_event(
                                                "meeting_audio_aec",
                                                trace_generation,
                                                "meeting-audio",
                                                "stage=processor_create outcome=error",
                                            );
                                            None
                                        }
                                    }
                                });
                                engine
                                    .audio()
                                    .open_voice_capture(microphone_id.as_deref())
                                    .map(|mut capture| {
                                        if let (Some(effects), Some(processor)) =
                                            (media_effects.as_ref(), processor)
                                        {
                                            match capture.set_audio_processor(Some(Box::new(
                                                processor,
                                            ))) {
                                                Ok(()) => {
                                                    let effect_status = meeting_audio_effect_status(
                                                        &effects.audio().status(),
                                                    );
                                                    crate::startup_trace::meeting_event(
                                                        "meeting_audio_aec",
                                                        trace_generation,
                                                        "meeting-audio",
                                                        &format!(
                                                            "stage=processor outcome=attached aec_enabled={} render_reference_available={} effect_status={}",
                                                            effects.audio().config().echo_cancellation.enabled,
                                                            render_reference_available,
                                                            effect_status
                                                        ),
                                                    );
                                                }
                                                Err(_error) => {
                                                    crate::startup_trace::meeting_event(
                                                        "meeting_audio_aec",
                                                        trace_generation,
                                                        "meeting-audio",
                                                        "stage=processor outcome=error",
                                                    );
                                                }
                                            }
                                        }
                                        microphone = Some(capture);
                                    })
                                    .map_err(|error| error.to_string())
                            };
                            let _ = reply.send(result);
                        }
                        Ok(VoiceIoCommand::PlayOpus(packet)) => {
                            if let Some(playback) = playback.as_mut()
                                && let Err(error) = playback.play_opus(&packet)
                            {
                                let _ = event_tx
                                    .try_send(VoiceIoEvent::PlaybackIssue(error.to_string()));
                            }
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    }

                    if let Some(capture) = microphone.as_mut() {
                        match capture.next_opus() {
                            Ok(Some(packet)) => {
                                let _ = event_tx.try_send(VoiceIoEvent::Captured(packet));
                            }
                            Ok(None) => {}
                            Err(error) => {
                                microphone.take();
                                let _ = event_tx
                                    .try_send(VoiceIoEvent::CaptureIssue(error.to_string()));
                            }
                        }
                    }

                    if crate::startup_trace::meeting_enabled()
                        && aec_enabled
                        && last_audio_metrics_report.elapsed() >= Duration::from_secs(5)
                    {
                        if let Some(audio_effects) = audio_effects.as_ref() {
                            let metrics = audio_effects.metrics();
                            let baseline = initial_audio_metrics.unwrap_or_default();
                            let erle_db = metrics
                                .echo_return_loss_enhancement_db
                                .map(|value| format!("{value:.1}"))
                                .unwrap_or_else(|| "unknown".to_owned());
                            let effect_status = meeting_audio_effect_status(&audio_effects.status());
                            crate::startup_trace::meeting_event(
                                "meeting_audio_aec_metrics",
                                trace_generation,
                                "meeting-audio",
                                &format!(
                                    "capture_blocks={} render_reference_blocks={} erle_db={} effect_status={}",
                                    metrics.blocks_processed.saturating_sub(baseline.blocks_processed),
                                    metrics
                                        .render_blocks_received
                                        .saturating_sub(baseline.render_blocks_received),
                                    erle_db,
                                    effect_status
                                ),
                            );
                        }
                        last_audio_metrics_report = Instant::now();
                    }
                }
                microphone.take();
                playback.take();
            });
        Self {
            commands: command_tx,
            events: event_rx,
            thread: worker.ok(),
        }
    }

    pub(super) fn play_opus(&self, packet: Vec<u8>) {
        let _ = self.commands.try_send(VoiceIoCommand::PlayOpus(packet));
    }

    pub(super) async fn stop(mut self) {
        let _ = self.commands.send(VoiceIoCommand::Stop);
        if let Some(worker) = self.thread.take() {
            let _ = tokio::task::spawn_blocking(move || worker.join()).await;
        }
    }
}

impl Drop for VoiceIoWorker {
    fn drop(&mut self) {
        let _ = self.commands.try_send(VoiceIoCommand::Stop);
    }
}
