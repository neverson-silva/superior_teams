//! User command dispatch for the active call session.
use super::*;

impl MeetingCall {
    pub(super) async fn handle_command(
        &mut self,
        command: Option<MeetingCallCommand>,
        context: CallCommandContext<'_>,
        updates: MeetingCallUpdateSender,
        media_effects: Option<Arc<native_media_effects::NativeMediaEffects>>,
    ) -> CallLoopAction {
        let CallCommandContext {
            camera_capture_pending,
            camera_revision,
            camera_rtp_gate,
            camera_rtp_generation,
            camera_worker,
            focused_video_participant,
            hand_request_generation,
            hand_request_pending,
            hand_results_tx,
            local_camera_enabled,
            local_camera_generation,
            local_camera_rtp_enabled,
            local_participant_id,
            local_screen_active,
            local_screen_generation,
            media_control_tx,
            microphone_revision,
            microphone_rtp_gate,
            microphone_rtp_revision,
            microphone_unmute_pending_revision,
            muted_speech_detector,
            reaction_results_tx,
            recorder_results_tx,
            rtc_connected,
            screen_decoders,
            screen_worker,
            speaking_activity,
            video_events_tx,
            video_failures_tx,
            voice_worker,
        } = context;
        match command {
            Some(MeetingCallCommand::Leave) | None => return CallLoopAction::LeaveLoop,
            Some(MeetingCallCommand::EndForAll(reply)) => {
                if !self.current_user_is_meeting_organizer() {
                    let _ = reply.send(Err(AppError::new(
                        "meeting_organizer_required",
                        "Apenas o organizador pode encerrar a reunião para todos.",
                    )));
                    return CallLoopAction::ContinueLoop;
                }
                let controller = self.conversation.controller.trim().to_owned();
                if controller.is_empty() {
                    let _ = reply.send(Err(AppError::new(
                        "meeting_end_for_all_unavailable",
                        "O controle da reunião não está disponível para encerrar para todos.",
                    )));
                    return CallLoopAction::ContinueLoop;
                }
                let client = TeamsSignalingClient::new(self.auth.clone());
                let end_body = json!({
                    "participants": { "from": self.participant.wire() },
                    "conversationTransactionEnd": {
                        "reason": "noError",
                        "code": 0,
                        "phrase": "ConversationEndForAllInitiated",
                    },
                    "callTransactionEnd": {
                        "code": 0,
                        "phrase": "CallEndReasonLocalUserInitiated",
                    },
                });
                match timeout(END_CALL_TIMEOUT, client.delete_json(&controller, end_body)).await {
                    Ok(Ok(_)) => {
                        crate::startup_trace::meeting_event(
                            "meeting_end_for_all_request",
                            crate::startup_trace::generation(),
                            "meeting-call",
                            "outcome=accepted",
                        );
                        self.end_for_all_requested = true;
                        self.ended = true;
                        let _ = reply.send(Ok(()));
                        return CallLoopAction::LeaveLoop;
                    }
                    Ok(Err(error)) => {
                        crate::startup_trace::meeting_event(
                            "meeting_end_for_all_request",
                            crate::startup_trace::generation(),
                            "meeting-call",
                            &format!(
                                "outcome=error error_code={} detail_hash={}",
                                error.code,
                                crate::startup_trace::short_hash(&error.message)
                            ),
                        );
                        let _ = reply.send(Err(error));
                        return CallLoopAction::ContinueLoop;
                    }
                    Err(_) => {
                        crate::startup_trace::meeting_event(
                            "meeting_end_for_all_request",
                            crate::startup_trace::generation(),
                            "meeting-call",
                            "outcome=timeout",
                        );
                        let _ = reply.send(Err(AppError::new(
                            "meeting_end_for_all_timeout",
                            "Tempo esgotado ao tentar encerrar a reunião para todos.",
                        )));
                        return CallLoopAction::ContinueLoop;
                    }
                }
            }
            Some(MeetingCallCommand::AdmitParticipant(participant_id, reply)) => {
                match self.admit_participant_request(&participant_id) {
                    Ok((url, body)) => {
                        let client = TeamsSignalingClient::new(self.auth.clone());
                        tokio::spawn(async move {
                            let result = client.post_json(&url, body).await.map(|_| ());
                            let _ = reply.send(result);
                        });
                    }
                    Err(error) => {
                        let _ = reply.send(Err(error));
                    }
                }
            }
            Some(MeetingCallCommand::AdmitAll(reply)) => match self.admit_all_requests() {
                Ok(requests) => {
                    let client = TeamsSignalingClient::new(self.auth.clone());
                    tokio::spawn(async move {
                        let result = async {
                            for (url, body) in requests {
                                client.post_json(&url, body).await?;
                            }
                            Ok::<(), AppError>(())
                        }
                        .await;
                        let _ = reply.send(result);
                    });
                }
                Err(error) => {
                    let _ = reply.send(Err(error));
                }
            },
            Some(MeetingCallCommand::RemoveParticipant(participant_id, reply)) => {
                match self.remove_participant_request(&participant_id) {
                    Ok((url, body)) => {
                        let client = TeamsSignalingClient::new(self.auth.clone());
                        tokio::spawn(async move {
                            let result = client.post_json(&url, body).await.map(|_| ());
                            let _ = reply.send(result);
                        });
                    }
                    Err(error) => {
                        let _ = reply.send(Err(error));
                    }
                }
            }
            Some(MeetingCallCommand::DenyParticipant(participant_id, reply)) => {
                match self.deny_lobby_participant_request(&participant_id) {
                    Ok((url, body)) => {
                        let client = TeamsSignalingClient::new(self.auth.clone());
                        tokio::spawn(async move {
                            let result = client.post_json(&url, body).await.map(|_| ());
                            let _ = reply.send(result);
                        });
                    }
                    Err(error) => {
                        let _ = reply.send(Err(error));
                    }
                }
            }
            Some(MeetingCallCommand::MuteParticipant(participant_id, reply)) => {
                match self.mute_participants_request(Some(std::slice::from_ref(&participant_id))) {
                    Ok((url, body)) => {
                        let client = TeamsSignalingClient::new(self.auth.clone());
                        tokio::spawn(async move {
                            let result = client.post_json(&url, body).await.map(|_| ());
                            let _ = reply.send(result);
                        });
                    }
                    Err(error) => {
                        let _ = reply.send(Err(error));
                    }
                }
            }
            Some(MeetingCallCommand::MuteAll(reply)) => {
                match self.mute_participants_request(None) {
                    Ok((url, body)) => {
                        let client = TeamsSignalingClient::new(self.auth.clone());
                        tokio::spawn(async move {
                            let result = client.post_json(&url, body).await.map(|_| ());
                            let _ = reply.send(result);
                        });
                    }
                    Err(error) => {
                        let _ = reply.send(Err(error));
                    }
                }
            }
            Some(MeetingCallCommand::LowerAllHands(reply)) => {
                match self.lower_all_hands_request() {
                    Ok((url, body)) => {
                        let client = TeamsSignalingClient::new(self.auth.clone());
                        tokio::spawn(async move {
                            let result = client.post_json(&url, body).await.map(|_| ());
                            let _ = reply.send(result);
                        });
                    }
                    Err(error) => {
                        let _ = reply.send(Err(error));
                    }
                }
            }
            Some(MeetingCallCommand::LowerParticipantHand(participant_id, reply)) => {
                match self.lower_participant_hand_request(&participant_id) {
                    Ok(Some((url, body))) => {
                        let client = TeamsSignalingClient::new(self.auth.clone());
                        tokio::spawn(async move {
                            let result = client.post_json(&url, body).await.map(|_| ());
                            let _ = reply.send(result);
                        });
                    }
                    Ok(None) => {
                        let _ = reply.send(Ok(()));
                    }
                    Err(error) => {
                        let _ = reply.send(Err(error));
                    }
                }
            }
            Some(MeetingCallCommand::SpotlightParticipant {
                participant_id,
                enabled,
                reply,
            }) => match self.spotlight_participant_request(&participant_id, enabled) {
                Ok(Some((url, body))) => {
                    let client = TeamsSignalingClient::new(self.auth.clone());
                    tokio::spawn(async move {
                        let result = client.post_json(&url, body).await.map(|_| ());
                        let _ = reply.send(result);
                    });
                }
                Ok(None) => {
                    let _ = reply.send(Ok(()));
                }
                Err(error) => {
                    let _ = reply.send(Err(error));
                }
            },
            Some(MeetingCallCommand::SetParticipantRole {
                participant_id,
                role,
                reply,
            }) => match self.set_participant_role_request(&participant_id, role) {
                Ok((url, body)) => {
                    let client = TeamsSignalingClient::new(self.auth.clone());
                    tokio::spawn(async move {
                        let result = client.post_json(&url, body).await.map(|_| ());
                        let _ = reply.send(result);
                    });
                }
                Err(error) => {
                    let _ = reply.send(Err(error));
                }
            },
            Some(MeetingCallCommand::SetMeetingLock(locked, reply)) => {
                match self.set_meeting_lock_request(locked) {
                    Ok((url, body)) => {
                        let client = TeamsSignalingClient::new(self.auth.clone());
                        tokio::spawn(async move {
                            let result = client.put_json(&url, body).await.map(|_| ());
                            let _ = reply.send(result);
                        });
                    }
                    Err(error) => {
                        let _ = reply.send(Err(error));
                    }
                }
            }
            Some(MeetingCallCommand::SetParticipantRestriction {
                participant_id,
                media,
                restricted,
                reply,
            }) => {
                match self.set_participant_restriction_request(&participant_id, media, restricted) {
                    Ok(Some((url, body))) => {
                        let client = TeamsSignalingClient::new(self.auth.clone());
                        tokio::spawn(async move {
                            let result = client.post_json(&url, body).await.map(|_| ());
                            let _ = reply.send(result);
                        });
                    }
                    Ok(None) => {
                        let _ = reply.send(Ok(()));
                    }
                    Err(error) => {
                        let _ = reply.send(Err(error));
                    }
                }
            }
            Some(MeetingCallCommand::GetMeetingOptions(reply)) => {
                if !self.current_user_is_meeting_organizer() {
                    let _ = reply.send(Err(AppError::new(
                        "meeting_organizer_required",
                        "Somente o organizador pode consultar as opções da reunião.",
                    )));
                } else {
                    let auth = self.auth.clone();
                    let authz_cache = self.authz_cache.clone();
                    let target = self.target.clone();
                    tokio::spawn(async move {
                        let result =
                            crate::infrastructure::remote::teams::MeetingOptionsService::fetch(
                                &auth,
                                &authz_cache,
                                &target,
                            )
                            .await;
                        let _ = reply.send(result);
                    });
                }
            }
            Some(MeetingCallCommand::SaveMeetingOptions { options, reply }) => {
                if !self.current_user_is_meeting_organizer() {
                    let _ = reply.send(Err(AppError::new(
                        "meeting_organizer_required",
                        "Somente o organizador pode alterar as opções da reunião.",
                    )));
                } else {
                    let auth = self.auth.clone();
                    let authz_cache = self.authz_cache.clone();
                    let target = self.target.clone();
                    tokio::spawn(async move {
                        let result =
                            crate::infrastructure::remote::teams::MeetingOptionsService::save(
                                &auth,
                                &authz_cache,
                                &target,
                                options,
                            )
                            .await;
                        let _ = reply.send(result);
                    });
                }
            }
            Some(MeetingCallCommand::SetCaptions(enabled)) => {
                if enabled {
                    self.captions_wanted = true;
                    self.captions_stop_requested = false;
                    self.captions_command_sent = false;
                    self.media_status.captions_starting = true;
                    self.media_status.captions_error = None;
                } else {
                    self.captions_wanted = false;
                    self.captions_stop_requested =
                        self.captions_command_sent || self.media_status.captions_enabled;
                    self.media_status.captions_starting = false;
                    self.media_status.captions_enabled = false;
                }
                self.advance_recorder_flows(&recorder_results_tx, &updates);
            }
            Some(MeetingCallCommand::SetCaptionLanguage(language)) => {
                const LANGUAGES: &[&str] = &[
                    "en-US", "en-GB", "de-DE", "fr-FR", "es-ES", "it-IT", "nl-NL", "pt-BR",
                    "ja-JP", "zh-CN", "sv-SE", "pl-PL",
                ];
                if !LANGUAGES.contains(&language.as_str()) {
                    self.media_status.captions_error =
                        Some("O idioma escolhido não é compatível.".to_owned());
                    self.publish_media_status(&updates);
                    return CallLoopAction::ContinueLoop;
                }
                self.captions_language = language.clone();
                let bot = crate::infrastructure::remote::teams::recorder_bot(&self.roster);
                if let Some(url) = bot.and_then(|bot| bot.command_url) {
                    let body = crate::infrastructure::remote::teams::caption_command_body(
                        "setLanguage",
                        &self.participant,
                        Some(&language),
                        &chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                    );
                    let auth = self.auth.clone();
                    let authz_cache = self.authz_cache.clone();
                    let result_tx = (*recorder_results_tx).clone();
                    tokio::spawn(async move {
                        let result = TeamsSignalingClient::new(auth)
                            .post_recorder_json(&url, body, &authz_cache)
                            .await;
                        let _ = result_tx.send(RecorderTaskResult::CaptionLanguage(result));
                    });
                }
            }
            Some(MeetingCallCommand::SetRecording(command)) => {
                if !self.current_user_is_meeting_organizer() {
                    self.media_status.recording_error =
                        Some("Somente o organizador pode controlar a gravação.".to_owned());
                    self.publish_media_status(&updates);
                    return CallLoopAction::ContinueLoop;
                }
                self.recording_command = Some(command);
                self.recording_command_pending = false;
                self.recording_command_sent = false;
                self.media_status.recording_error = None;
                self.media_status.recording_pending = matches!(
                    command,
                    MeetingRecordingCommand::Start(RecordingKind::Video | RecordingKind::AudioOnly)
                );
                self.media_status.transcription_pending = matches!(
                    command,
                    MeetingRecordingCommand::Start(
                        RecordingKind::Video
                            | RecordingKind::AudioOnly
                            | RecordingKind::TranscriptOnly
                    )
                );
                self.advance_recorder_flows(&recorder_results_tx, &updates);
            }
            Some(MeetingCallCommand::ConsentToRecording(reply)) => {
                if !self.media_status.consent_required {
                    let _ = reply.send(Ok(()));
                    return CallLoopAction::ContinueLoop;
                }
                self.published_state_sequence =
                    self.published_state_sequence.wrapping_add(1).max(1);
                let request = self
                    .conversation
                    .link("publishState")
                    .map(str::to_owned)
                    .map_err(protocol_error)
                    .map(|url| {
                        let body = crate::infrastructure::remote::teams::consent_body(
                            &self.participant,
                            self.published_state_sequence,
                        );
                        (url, body)
                    });
                match request {
                    Ok((url, body)) => {
                        let auth = self.auth.clone();
                        let result_tx = (*recorder_results_tx).clone();
                        tokio::spawn(async move {
                            let result = TeamsSignalingClient::new(auth)
                                .post_json(&url, body)
                                .await
                                .map(|_| 200);
                            let _ = result_tx.send(RecorderTaskResult::Consent { result, reply });
                        });
                    }
                    Err(error) => {
                        let _ = reply.send(Err(error));
                    }
                }
            }
            Some(MeetingCallCommand::InviteParticipants(people, reply)) => {
                match self.invite_participant_request(people) {
                    Ok((url, body)) => {
                        let client = TeamsSignalingClient::new(self.auth.clone());
                        tokio::spawn(async move {
                            let result = client.post_json(&url, body).await.map(|_| ());
                            let _ = reply.send(result);
                        });
                    }
                    Err(error) => {
                        let _ = reply.send(Err(error));
                    }
                }
            }
            Some(MeetingCallCommand::SetMicrophone(enabled)) => {
                if enabled && self.media_status.consent_required {
                    let _ = updates.send(MeetingCallUpdate {
                        kind: "issue".into(),
                        data: json!({"code":"meeting_recording_consent"}),
                    });
                    return CallLoopAction::ContinueLoop;
                }
                *microphone_revision = microphone_revision.wrapping_add(1).max(1);
                let revision = *microphone_revision;
                microphone_rtp_revision.store(revision, Ordering::Release);
                *microphone_unmute_pending_revision = None;
                if !enabled {
                    microphone_rtp_gate.store(false, Ordering::Release);
                    self.microphone_enabled = false;
                    if muted_speech_detector.clear() {
                        self.set_local_muted_speaking(false, &updates);
                    }
                    self.set_local_participant_muted(true, &updates);
                    if speaking_activity.clear(&local_participant_id) {
                        self.set_participant_speaking(&local_participant_id, false, &updates);
                    }
                    let _ = updates.send(MeetingCallUpdate {
                        kind: "mediaState".into(),
                        data: json!({
                            "microphoneEnabled": false,
                            "cameraEnabled": local_camera_enabled,
                        }),
                    });
                }
                if enabled && voice_worker.is_none() {
                    crate::startup_trace::meeting_event(
                        "meeting_media_stage",
                        crate::startup_trace::generation(),
                        "meeting-call",
                        "kind=microphone stage=voice_worker outcome=starting playback_enabled=false join_audio_mode=none",
                    );
                    *voice_worker = Some(VoiceIoWorker::start(
                        self.microphone_device_id.clone(),
                        self.speaker_device_id.clone(),
                        media_effects.clone(),
                        false,
                    ));
                }
                crate::startup_trace::meeting_event(
                    "meeting_media_command_received",
                    crate::startup_trace::generation(),
                    "meeting-call",
                    &format!(
                        "kind=microphone enabled={} audio_mode={} worker_available={}",
                        enabled,
                        if self.computer_audio {
                            "computer"
                        } else {
                            "none"
                        },
                        voice_worker.is_some()
                    ),
                );
                if enabled {
                    let Some(worker) = voice_worker.as_ref() else {
                        let _ = updates.send(MeetingCallUpdate {
                                    kind: "issue".into(),
                                    data: json!({"code":"meeting_microphone","detail":"computer audio is unavailable for this meeting"}),
                                });
                        return CallLoopAction::ContinueLoop;
                    };
                    spawn_microphone_capture(
                        revision,
                        false,
                        true,
                        worker.commands.clone(),
                        (*media_control_tx).clone(),
                    );
                } else {
                    match self.microphone_state_request(false) {
                        Ok((url, body, sequence)) => spawn_microphone_state_request(
                            revision,
                            false,
                            sequence,
                            self.auth.clone(),
                            url,
                            body,
                            (*media_control_tx).clone(),
                        ),
                        Err(error) => {
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "issue".into(),
                                data: json!({"code":error.code,"detail":error.message}),
                            });
                        }
                    }
                }
            }
            Some(MeetingCallCommand::SetCamera(enabled)) => {
                if enabled && self.media_status.consent_required {
                    let _ = updates.send(MeetingCallUpdate {
                        kind: "issue".into(),
                        data: json!({"code":"meeting_recording_consent"}),
                    });
                    return CallLoopAction::ContinueLoop;
                }
                // A duplicate enable while the native device is still
                // opening should adopt the in-flight request instead
                // of invalidating its revision and stranding it.
                if enabled && camera_capture_pending.is_some() {
                    return CallLoopAction::ContinueLoop;
                }
                crate::startup_trace::meeting_event(
                    "meeting_media_command_received",
                    crate::startup_trace::generation(),
                    "meeting-call",
                    &format!(
                        "kind=camera enabled={} local_camera_before={}",
                        enabled, local_camera_enabled
                    ),
                );
                let was_requested = self.camera_enabled;
                *camera_revision = camera_revision.wrapping_add(1).max(1);
                let revision = *camera_revision;
                if enabled {
                    camera_rtp_gate.store(false, Ordering::Release);
                    self.camera_enabled = true;
                    *local_camera_rtp_enabled = false;
                    if rtc_connected && !*local_camera_enabled {
                        if let Some((_, generation)) = *camera_capture_pending {
                            *camera_capture_pending = Some((revision, generation));
                        } else {
                            *local_camera_generation = local_camera_generation.wrapping_add(1);
                            let generation = *local_camera_generation;
                            *camera_capture_pending = Some((revision, generation));
                            spawn_camera_capture(
                                revision,
                                generation,
                                self.camera_device_id.clone(),
                                (*video_events_tx).clone(),
                                (*video_failures_tx).clone(),
                                media_effects.clone(),
                                (*media_control_tx).clone(),
                            );
                            // Start signaling negotiation in parallel with opening the
                            // local camera device so we don't pay capture + HTTP RTT serially.
                            match self.camera_direction_request(true) {
                                Ok((url, body, mid, request_id)) => spawn_camera_direction_request(
                                    revision,
                                    generation,
                                    true,
                                    request_id,
                                    mid,
                                    self.auth.clone(),
                                    url,
                                    body,
                                    (*media_control_tx).clone(),
                                ),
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
                    } else if *local_camera_enabled {
                        match self.camera_direction_request(true) {
                            Ok((url, body, mid, request_id)) => spawn_camera_direction_request(
                                revision,
                                *local_camera_generation,
                                true,
                                request_id,
                                mid,
                                self.auth.clone(),
                                url,
                                body,
                                (*media_control_tx).clone(),
                            ),
                            Err(error) => {
                                let _ = media_control_tx.send(
                                    MeetingMediaControlResult::CameraDirection {
                                        revision,
                                        generation: *local_camera_generation,
                                        enabled: true,
                                        request_id: 0,
                                        mid: String::new(),
                                        result: Err(error),
                                    },
                                );
                            }
                        }
                    }
                } else {
                    camera_rtp_gate.store(false, Ordering::Release);
                    self.camera_enabled = false;
                    *local_camera_rtp_enabled = false;
                    let had_capture_pending = camera_capture_pending.is_some();
                    *camera_capture_pending = None;
                    *local_camera_generation = local_camera_generation.wrapping_add(1);
                    camera_rtp_generation.store(*local_camera_generation, Ordering::Release);
                    if *local_camera_enabled {
                        if let Some(worker) = camera_worker.take() {
                            spawn_camera_worker_stop(worker);
                        }
                        *local_camera_enabled = false;
                    }
                    if rtc_connected && (was_requested || had_capture_pending) {
                        match self.camera_direction_request(false) {
                            Ok((url, body, mid, request_id)) => spawn_camera_direction_request(
                                revision,
                                *local_camera_generation,
                                false,
                                request_id,
                                mid,
                                self.auth.clone(),
                                url,
                                body,
                                (*media_control_tx).clone(),
                            ),
                            Err(error) => {
                                let _ = media_control_tx.send(
                                    MeetingMediaControlResult::CameraDirection {
                                        revision,
                                        generation: *local_camera_generation,
                                        enabled: false,
                                        request_id: 0,
                                        mid: String::new(),
                                        result: Err(error),
                                    },
                                );
                            }
                        }
                    }
                }
                self.set_local_camera_enabled(*local_camera_enabled, &updates);
                if !*local_camera_enabled {
                    updates.remove_participant_video_frame(&local_participant_id);
                }
                let _ = updates.send(MeetingCallUpdate {
                    kind: "mediaState".into(),
                    data: json!({
                        "microphoneEnabled": self.microphone_enabled,
                        "cameraEnabled": local_camera_enabled,
                    }),
                });
            }
            Some(MeetingCallCommand::SendReaction(kind, skin_tone)) => {
                match self.send_reaction_request(kind, skin_tone) {
                    Ok((id, url, body)) => {
                        let sender = meeting_protocol::IncomingMeetingReaction {
                            reaction_id: Some(id.clone()),
                            participant_id: self.participant.mri.clone(),
                            endpoint_participant_id: Some(self.participant.endpoint_id.clone()),
                            kind,
                            skin_tone: None,
                            count: 1,
                        };
                        let participant_id = self
                            .resolve_reaction_participant(&sender)
                            .unwrap_or_else(|| self.participant.mri.clone());
                        if self.reaction_feed.push(
                            Some(id),
                            participant_id,
                            kind,
                            None,
                            1,
                            StdInstant::now(),
                        ) {
                            // Match the call UI's optimistic feedback: animate
                            // immediately, while the signaling request proceeds.
                            self.publish_reactions(&updates);
                        }
                        let client = TeamsSignalingClient::new(self.auth.clone());
                        let results = (*reaction_results_tx).clone();
                        tokio::spawn(async move {
                            let result = client.post_json(&url, body).await.map(|_| ());
                            let _ = results.send(ReactionSendResult { result }).await;
                        });
                    }
                    Err(error) => {
                        let _ = updates.send(MeetingCallUpdate {
                            kind: "issue".into(),
                            data: json!({"code": error.code}),
                        });
                    }
                }
            }
            Some(MeetingCallCommand::SetVideoFocus(participant_id)) => {
                if focused_video_participant.as_ref() != participant_id.as_ref() {
                    *focused_video_participant = participant_id;
                    crate::startup_trace::meeting_event(
                        "meeting_video_focus",
                        crate::startup_trace::generation(),
                        "meeting-call",
                        &format!(
                            "participant_hash={}",
                            focused_video_participant
                                .as_deref()
                                .map(crate::startup_trace::short_hash)
                                .unwrap_or_else(|| "none".to_owned()),
                        ),
                    );
                }
            }
            Some(MeetingCallCommand::SetHand(raised, skin_tone)) => {
                if *hand_request_pending {
                    return CallLoopAction::ContinueLoop;
                }
                let current_state_id = self
                    .own_hand_state_id
                    .clone()
                    .or_else(|| self.local_hand_state_id());
                if raised == current_state_id.is_some() {
                    return CallLoopAction::ContinueLoop;
                }
                match self.hand_request(raised, skin_tone) {
                    Ok(Some((url, body))) => {
                        *hand_request_generation = hand_request_generation.wrapping_add(1).max(1);
                        let generation = *hand_request_generation;
                        *hand_request_pending = true;
                        let results = (*hand_results_tx).clone();
                        let client = TeamsSignalingClient::new(self.auth.clone());
                        tokio::spawn(async move {
                            let result = client.post_json(&url, body).await;
                            let _ = results
                                .send(HandActionResult {
                                    generation,
                                    raised,
                                    result,
                                })
                                .await;
                        });
                    }
                    Ok(None) => self.set_local_hand_state(false, None, None, &updates),
                    Err(error) => {
                        let _ = updates.send(MeetingCallUpdate {
                            kind: "hand".into(),
                            data: json!({"raised": current_state_id.is_some()}),
                        });
                        let _ = updates.send(MeetingCallUpdate {
                            kind: "issue".into(),
                            data: json!({"code": error.code}),
                        });
                    }
                }
            }
            Some(MeetingCallCommand::StopScreenShare) => {
                *local_screen_generation = local_screen_generation.wrapping_add(1);
                if let Some(worker) = screen_worker.take() {
                    worker.stop().await;
                }
                *local_screen_active = false;
                let _ = updates.send(MeetingCallUpdate {
                    kind: "screenShare".into(),
                    data: json!({"active": !screen_decoders.is_empty()}),
                });
            }
            Some(MeetingCallCommand::StartScreenShare(source)) => {
                *local_screen_generation = local_screen_generation.wrapping_add(1);
                if let Some(worker) = screen_worker.take() {
                    worker.stop().await;
                }
                *local_screen_active = false;
                let result = start_local_video_worker(
                    LocalVideoKind::Screen,
                    *local_screen_generation,
                    source,
                    (*video_events_tx).clone(),
                    (*video_failures_tx).clone(),
                    None,
                )
                .await
                .map(|worker| {
                    *screen_worker = Some(worker);
                    *local_screen_active = true;
                });
                if let Err(detail) = result {
                    let _ = updates.send(MeetingCallUpdate {
                        kind: "issue".into(),
                        data: json!({"code":"meeting_screen_share","detail":detail}),
                    });
                }
                let _ = updates.send(MeetingCallUpdate {
                    kind: "screenShare".into(),
                    data: json!({"active": *local_screen_active || !screen_decoders.is_empty()}),
                });
            }
        }
        CallLoopAction::Handled
    }
}
