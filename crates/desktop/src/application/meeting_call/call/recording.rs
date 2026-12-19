//! Recording operations for a live meeting.
use super::*;

impl MeetingCall {
    pub(super) fn publish_media_status(&self, updates: &MeetingCallUpdateSender) {
        let data = serde_json::to_value(&self.media_status).unwrap_or_else(|_| json!({}));
        let _ = updates.send(MeetingCallUpdate {
            kind: "mediaStatus".into(),
            data,
        });
    }

    pub(super) fn refresh_media_status_from_roster(&mut self, updates: &MeetingCallUpdateSender) {
        let before = self.media_status.clone();
        crate::infrastructure::remote::teams::update_recording_status(
            &mut self.media_status,
            &self.roster,
        );
        let bot = crate::infrastructure::remote::teams::recorder_bot(&self.roster);
        if let Some(bot) = bot {
            if bot.captions_active {
                self.media_status.captions_enabled = true;
                self.media_status.captions_starting = false;
                self.media_status.captions_error = None;
                self.captions_command_sent = true;
                self.captions_stop_requested = false;
            } else if !self.captions_wanted {
                self.media_status.captions_enabled = false;
            }
            if let Some(recording) = bot.recording_active {
                self.media_status.recording = recording;
                if recording {
                    self.media_status.recording_audio_only = bot.audio_only;
                    self.media_status.recording_pending = false;
                    self.media_status.recording_error = None;
                }
            }
            if let Some(transcribing) = bot.transcribing_active {
                self.media_status.transcribing = transcribing;
                if transcribing {
                    self.media_status.transcription_pending = false;
                    self.media_status.recording_error = None;
                }
            }
        }
        if self.media_status.recording {
            self.media_status.recording_pending = false;
        }
        if self.media_status.transcribing {
            self.media_status.transcription_pending = false;
        }
        let start_confirmed = match self.recording_command {
            Some(MeetingRecordingCommand::Start(RecordingKind::TranscriptOnly)) => {
                self.media_status.transcribing
            }
            Some(MeetingRecordingCommand::Start(_)) => self.media_status.recording,
            _ => false,
        };
        if start_confirmed {
            self.recording_command = None;
            self.recording_command_sent = false;
        } else if !self.recording_command_pending
            && self.recording_command_sent
            && match self.recording_command {
                Some(MeetingRecordingCommand::Stop(RecordingStopScope::RecordingOnly)) => {
                    !self.media_status.recording
                }
                Some(MeetingRecordingCommand::Stop(RecordingStopScope::TranscriptionOnly)) => {
                    !self.media_status.transcribing
                }
                Some(MeetingRecordingCommand::Stop(RecordingStopScope::Both)) => {
                    !self.media_status.recording && !self.media_status.transcribing
                }
                _ => false,
            }
        {
            self.recording_command = None;
            self.recording_command_sent = false;
        }
        if self.media_status != before {
            self.publish_media_status(updates);
        }
    }

    pub(super) fn ingest_caption_payload(
        &mut self,
        payload: &[u8],
        updates: &MeetingCallUpdateSender,
    ) {
        let elapsed = self.started_at.elapsed().as_secs();
        let incoming = crate::infrastructure::remote::teams::parse_caption_entries(
            payload,
            elapsed,
            &mut self.caption_sequence,
        );
        if incoming.is_empty() {
            return;
        }
        for mut caption in incoming {
            if caption.speaker.is_empty() {
                caption.speaker = participant_display_name(&self.roster, &caption.participant_id)
                    .unwrap_or_else(|| "Participante".to_owned());
            }
            if let Some(existing) = self
                .media_status
                .captions
                .iter_mut()
                .find(|existing| existing.id == caption.id)
            {
                existing.text = caption.text;
                existing.is_final = caption.is_final;
                existing.speaker = caption.speaker;
                existing.elapsed_seconds = elapsed;
            } else {
                self.media_status.captions.push(caption);
            }
        }
        if self.media_status.captions.len() > 500 {
            let remove = self.media_status.captions.len() - 500;
            self.media_status.captions.drain(..remove);
        }
        self.media_status.captions_enabled = true;
        self.media_status.captions_starting = false;
        self.media_status.captions_error = None;
        self.publish_media_status(updates);
    }

    pub(super) fn advance_recorder_flows(
        &mut self,
        results: &mpsc::UnboundedSender<RecorderTaskResult>,
        updates: &MeetingCallUpdateSender,
    ) {
        let bot = crate::infrastructure::remote::teams::recorder_bot(&self.roster);
        if let Some(bot) = bot.as_ref() {
            self.recorder_bot_add_pending = false;
            self.recorder_bot_add_requested = bot.command_url.is_none();
        }
        if bot.is_none()
            && matches!(
                self.recording_command,
                Some(MeetingRecordingCommand::Stop(_))
            )
        {
            self.recording_command = None;
            self.media_status.recording_pending = false;
            self.media_status.transcription_pending = false;
            self.media_status.recording_error =
                Some("Não há um gravador ativo nesta reunião.".to_owned());
            self.publish_media_status(updates);
            return;
        }
        let wants_recorder = self.captions_wanted
            || matches!(
                self.recording_command,
                Some(MeetingRecordingCommand::Start(_))
            );
        if wants_recorder && bot.is_none() {
            if !self.recorder_bot_add_pending && !self.recorder_bot_add_requested {
                let Some(thread_id) = self
                    .target
                    .thread_id
                    .as_deref()
                    .or(self.conversation.chat_thread.as_deref())
                else {
                    self.media_status.captions_starting = false;
                    self.media_status.recording_pending = false;
                    self.media_status.transcription_pending = false;
                    if self.captions_wanted {
                        self.media_status.captions_error = Some(
                            "Legendas e gravação exigem uma conversa de reunião ativa.".to_owned(),
                        );
                    }
                    if self.recording_command.is_some() {
                        self.media_status.recording_error = Some(
                            "Gravação indisponível: a conversa da reunião não foi identificada."
                                .to_owned(),
                        );
                    }
                    self.captions_wanted = false;
                    self.recording_command = None;
                    self.publish_media_status(updates);
                    return;
                };
                let link_name = if self.target.thread_id.is_some() {
                    "addParticipantAndModality"
                } else {
                    "addParticipant"
                };
                let add_url = self.conversation.link(link_name).map(str::to_owned);
                let add_url = match add_url {
                    Ok(url) => url,
                    Err(error) => {
                        self.media_status.captions_starting = false;
                        self.media_status.recording_pending = false;
                        self.media_status.transcription_pending = false;
                        self.media_status.captions_error = Some(error.to_string());
                        self.media_status.recording_error = Some(error.to_string());
                        self.captions_wanted = false;
                        self.recording_command = None;
                        self.publish_media_status(updates);
                        return;
                    }
                };
                let body = crate::infrastructure::remote::teams::add_bot_body(
                    &self.participant,
                    thread_id,
                    self.callbacks.call_id(),
                    &self.callbacks,
                );
                let auth = self.auth.clone();
                let authz_cache = self.authz_cache.clone();
                let result_tx = results.clone();
                self.recorder_bot_add_pending = true;
                tokio::spawn(async move {
                    let result = TeamsSignalingClient::new(auth)
                        .post_recorder_json(&add_url, body, &authz_cache)
                        .await;
                    let _ = result_tx.send(RecorderTaskResult::AddBot(result));
                });
            }
            return;
        }

        let Some(bot) = bot else { return };
        if bot.captions_active {
            self.media_status.captions_enabled = true;
            self.media_status.captions_starting = false;
            self.media_status.captions_error = None;
            self.captions_command_sent = true;
            self.captions_stop_requested = false;
        } else if !self.captions_wanted {
            self.media_status.captions_enabled = false;
            if self.captions_stop_requested && !self.captions_command_pending {
                self.captions_stop_requested = false;
                self.captions_command_sent = false;
            }
        }

        if let Some(recording) = bot.recording_active {
            self.media_status.recording = recording;
            if recording {
                self.media_status.recording_audio_only = bot.audio_only;
                self.media_status.recording_pending = false;
                self.media_status.recording_error = None;
            }
        }
        if let Some(transcribing) = bot.transcribing_active {
            self.media_status.transcribing = transcribing;
            if transcribing {
                self.media_status.transcription_pending = false;
                self.media_status.recording_error = None;
            }
        }
        let start_confirmed = match self.recording_command {
            Some(MeetingRecordingCommand::Start(RecordingKind::TranscriptOnly)) => {
                self.media_status.transcribing
            }
            Some(MeetingRecordingCommand::Start(_)) => self.media_status.recording,
            _ => false,
        };
        if start_confirmed {
            self.recording_command = None;
            self.recording_command_sent = false;
        } else if !self.recording_command_pending
            && self.recording_command_sent
            && match self.recording_command {
                Some(MeetingRecordingCommand::Stop(RecordingStopScope::RecordingOnly)) => {
                    !self.media_status.recording
                }
                Some(MeetingRecordingCommand::Stop(RecordingStopScope::TranscriptionOnly)) => {
                    !self.media_status.transcribing
                }
                Some(MeetingRecordingCommand::Stop(RecordingStopScope::Both)) => {
                    !self.media_status.recording && !self.media_status.transcribing
                }
                _ => false,
            }
        {
            self.recording_command = None;
            self.recording_command_sent = false;
        }

        let Some(command_url) = bot.command_url else {
            self.publish_media_status(updates);
            return;
        };

        if self.captions_wanted
            && !bot.captions_active
            && !self.captions_command_pending
            && !self.captions_command_sent
        {
            let timestamp = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            let body = crate::infrastructure::remote::teams::caption_command_body(
                "start",
                &self.participant,
                None,
                &timestamp,
            );
            let endpoint = self
                .conversation
                .link("updateEndpointMetadata")
                .ok()
                .map(str::to_owned);
            let endpoint_body =
                crate::infrastructure::remote::teams::captions_enabled_metadata(true);
            let auth = self.auth.clone();
            let authz_cache = self.authz_cache.clone();
            let result_tx = results.clone();
            let url = command_url.clone();
            self.captions_command_pending = true;
            self.media_status.captions_starting = true;
            tokio::spawn(async move {
                let client = TeamsSignalingClient::new(auth);
                let mut result = client.post_recorder_json(&url, body, &authz_cache).await;
                if result.is_ok()
                    && let Some(endpoint) = endpoint
                {
                    result = client.put_json(&endpoint, endpoint_body).await.map(|_| 200);
                }
                let _ = result_tx.send(RecorderTaskResult::CaptionCommand {
                    enabled: true,
                    result,
                });
            });
        } else if self.captions_stop_requested && !self.captions_command_pending {
            let timestamp = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            let body = crate::infrastructure::remote::teams::caption_command_body(
                "stop",
                &self.participant,
                None,
                &timestamp,
            );
            let endpoint = self
                .conversation
                .link("updateEndpointMetadata")
                .ok()
                .map(str::to_owned);
            let endpoint_body =
                crate::infrastructure::remote::teams::captions_enabled_metadata(false);
            let auth = self.auth.clone();
            let authz_cache = self.authz_cache.clone();
            let result_tx = results.clone();
            let url = command_url.clone();
            self.captions_command_pending = true;
            tokio::spawn(async move {
                let client = TeamsSignalingClient::new(auth);
                let mut result = client.post_recorder_json(&url, body, &authz_cache).await;
                if result.is_ok()
                    && let Some(endpoint) = endpoint
                {
                    result = client.put_json(&endpoint, endpoint_body).await.map(|_| 200);
                }
                let _ = result_tx.send(RecorderTaskResult::CaptionCommand {
                    enabled: false,
                    result,
                });
            });
        }

        if let Some(command) = self.recording_command
            && !self.recording_command_pending
            && !self.recording_command_sent
        {
            if !self.current_user_is_meeting_organizer() {
                self.recording_command = None;
                self.media_status.recording_pending = false;
                self.media_status.transcription_pending = false;
                self.media_status.recording_error =
                    Some("Somente o organizador pode controlar a gravação.".to_owned());
                self.publish_media_status(updates);
                return;
            }
            let timestamp = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            let meeting_title = self
                .target
                .meeting_data
                .as_ref()
                .and_then(|data| {
                    data.get("title")
                        .or_else(|| data.get("subject"))
                        .or_else(|| data.get("meetingTitle"))
                })
                .and_then(Value::as_str)
                .unwrap_or("Reunião");
            let body = crate::infrastructure::remote::teams::recording_command_body(
                command,
                &self.participant,
                meeting_title,
                &timestamp,
            );
            let auth = self.auth.clone();
            let authz_cache = self.authz_cache.clone();
            let result_tx = results.clone();
            let url = command_url;
            self.recording_command_pending = true;
            tokio::spawn(async move {
                let client = TeamsSignalingClient::new(auth);
                let mut result = client
                    .post_recorder_json(&url, body.clone(), &authz_cache)
                    .await;
                if matches!(command, MeetingRecordingCommand::Stop(_)) {
                    for _ in 0..6 {
                        let busy = result
                            .as_ref()
                            .is_err_and(|error| error.message.contains("HTTP 409"));
                        if !busy {
                            break;
                        }
                        sleep(Duration::from_secs(5)).await;
                        result = client
                            .post_recorder_json(&url, body.clone(), &authz_cache)
                            .await;
                    }
                }
                let _ = result_tx.send(RecorderTaskResult::RecordingCommand { command, result });
            });
        }
        self.publish_media_status(updates);
    }

    pub(super) fn handle_recorder_task_result(
        &mut self,
        result: RecorderTaskResult,
        task_tx: &mpsc::UnboundedSender<RecorderTaskResult>,
        updates: &MeetingCallUpdateSender,
    ) {
        match result {
            RecorderTaskResult::AddBot(result) => {
                self.recorder_bot_add_pending = false;
                match result {
                    Ok(_) => {
                        self.recorder_bot_add_requested = true;
                        let result_tx = task_tx.clone();
                        tokio::spawn(async move {
                            sleep(Duration::from_secs(25)).await;
                            let _ = result_tx.send(RecorderTaskResult::BotJoinTimeout);
                        });
                    }
                    Err(error) => {
                        self.recorder_bot_add_requested = false;
                        if self.captions_wanted {
                            self.captions_wanted = false;
                            self.media_status.captions_starting = false;
                            self.media_status.captions_error = Some(error.message.clone());
                        }
                        if self.recording_command.is_some() {
                            self.recording_command = None;
                            self.media_status.recording_pending = false;
                            self.media_status.transcription_pending = false;
                            self.media_status.recording_error = Some(error.message);
                        }
                    }
                }
            }
            RecorderTaskResult::BotJoinTimeout => {
                if self.recorder_bot_add_requested
                    && crate::infrastructure::remote::teams::recorder_bot(&self.roster)
                        .and_then(|bot| bot.command_url)
                        .is_none()
                {
                    self.recorder_bot_add_requested = false;
                    if self.captions_wanted {
                        self.captions_wanted = false;
                        self.media_status.captions_starting = false;
                        self.media_status.captions_error =
                            Some("O serviço de gravação não entrou na reunião a tempo.".to_owned());
                    }
                    if self.recording_command.is_some() {
                        self.recording_command = None;
                        self.recording_command_pending = false;
                        self.recording_command_sent = false;
                        self.media_status.recording_pending = false;
                        self.media_status.transcription_pending = false;
                        self.media_status.recording_error =
                            Some("O serviço de gravação não entrou na reunião a tempo.".to_owned());
                    }
                    self.publish_media_status(updates);
                }
            }
            RecorderTaskResult::CaptionCommand { enabled, result } => {
                self.captions_command_pending = false;
                match result {
                    Ok(_) if enabled => {
                        self.captions_command_sent = true;
                        self.media_status.captions_starting = true;
                        self.media_status.captions_error = None;
                        if self.captions_language != "en-US"
                            && let Some(url) =
                                crate::infrastructure::remote::teams::recorder_bot(&self.roster)
                                    .and_then(|bot| bot.command_url)
                        {
                            let body = crate::infrastructure::remote::teams::caption_command_body(
                                "setLanguage",
                                &self.participant,
                                Some(&self.captions_language),
                                &chrono::Utc::now()
                                    .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                            );
                            let auth = self.auth.clone();
                            let authz_cache = self.authz_cache.clone();
                            let result_tx = task_tx.clone();
                            tokio::spawn(async move {
                                let result = TeamsSignalingClient::new(auth)
                                    .post_recorder_json(&url, body, &authz_cache)
                                    .await;
                                let _ = result_tx.send(RecorderTaskResult::CaptionLanguage(result));
                            });
                        }
                    }
                    Ok(_) => {
                        self.captions_command_sent = false;
                        self.captions_stop_requested = false;
                        self.media_status.captions_enabled = false;
                        self.media_status.captions_starting = false;
                    }
                    Err(error) => {
                        self.captions_command_sent = false;
                        if enabled {
                            self.captions_wanted = false;
                            self.media_status.captions_starting = false;
                        } else {
                            self.captions_stop_requested = false;
                        }
                        self.media_status.captions_error = Some(error.message);
                    }
                }
            }
            RecorderTaskResult::RecordingCommand { command, result } => {
                self.recording_command_pending = false;
                match result {
                    Ok(_) => {
                        self.recording_command_sent = true;
                        self.media_status.recording_error = None;
                        if let MeetingRecordingCommand::Start(kind) = command {
                            self.media_status.recording_pending =
                                matches!(kind, RecordingKind::Video | RecordingKind::AudioOnly);
                            self.media_status.transcription_pending = true;
                        }
                    }
                    Err(error) => {
                        self.recording_command_sent = false;
                        self.recording_command = None;
                        self.media_status.recording_pending = false;
                        self.media_status.transcription_pending = false;
                        self.media_status.recording_error = Some(error.message);
                    }
                }
            }
            RecorderTaskResult::CaptionLanguage(result) => {
                if let Err(error) = result {
                    self.media_status.captions_error = Some(error.message);
                }
            }
            RecorderTaskResult::Consent { result, reply } => match result {
                Ok(_) => {
                    self.media_status.consent_required = false;
                    let _ = reply.send(Ok(()));
                }
                Err(error) => {
                    self.media_status.recording_error = Some(error.message.clone());
                    let _ = reply.send(Err(error));
                }
            },
        }
        self.advance_recorder_flows(task_tx, updates);
    }
}
