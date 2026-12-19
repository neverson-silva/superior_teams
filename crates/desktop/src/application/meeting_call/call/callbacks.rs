//! Callbacks operations for a live meeting.
use super::*;

impl MeetingCall {
    pub(super) async fn handle_callback(
        &mut self,
        callback: MeetingCallback,
        updates: &MeetingCallUpdateSender,
        media_control_tx: &mpsc::UnboundedSender<MeetingMediaControlResult>,
    ) -> Result<(), AppError> {
        let Some((scope, event)) = callback_kind(&callback.path) else {
            crate::startup_trace::meeting_event(
                "meeting_callback_dispatch",
                crate::startup_trace::generation(),
                "meeting-call",
                "kind=unmatched_path",
            );
            return Ok(());
        };
        if (scope, event) == ("conversation", "rosterUpdate") {
            let parsed = meeting_protocol::parse_roster_update(&callback.body);
            let (shape, entries) = parsed.as_ref().map_or(("unsupported", 0), |roster| {
                (roster.shape, roster.participants.len())
            });
            crate::startup_trace::meeting_event(
                "meeting_callback_dispatch",
                crate::startup_trace::generation(),
                "meeting-call",
                &format!("kind=roster_update shape={shape} entries={entries}"),
            );
        }
        let media_status_before = self.media_status.clone();
        crate::infrastructure::remote::teams::update_recording_status(
            &mut self.media_status,
            &callback.body,
        );
        if self.media_status != media_status_before {
            self.publish_media_status(updates);
        }
        match (scope, event) {
            ("call", "acceptance") => {
                let acceptance = &callback.body["callAcceptance"];
                let sdp = acceptance["mediaContent"]["blob"]
                    .as_str()
                    .unwrap_or_default();
                self.update_call_leg(acceptance);
                if !sdp.is_empty() {
                    self.apply_answer(sdp).await?;
                    let _ = updates.send(MeetingCallUpdate {
                        kind: "network".into(),
                        data: json!({
                            "connectionState": "connecting",
                            "offerCreated": self.offer.is_some(),
                            "answerReceived": true,
                            "audioMediaNegotiated": true,
                            "videoMediaNegotiated": self.camera_enabled,
                        }),
                    });
                    let _ = updates.send(MeetingCallUpdate {
                        kind: "state".into(),
                        data: json!({"value":"connecting"}),
                    });
                }
                if let Some(acknowledgement) =
                    meeting_protocol::acceptance_acknowledgement_link(acceptance)
                {
                    let acknowledgement_body =
                        meeting_protocol::call_acceptance_acknowledgement_body(&self.callbacks);
                    let response = timeout(
                        END_CALL_TIMEOUT,
                        TeamsSignalingClient::new(self.auth.clone())
                            .post_json(&acknowledgement, acknowledgement_body),
                    )
                    .await
                    .map_err(|_| {
                        AppError::new(
                            "meeting_acceptance_ack",
                            "Teams não confirmou a resposta de mídia da reunião.",
                        )
                    })??;
                    self.update_call_leg(&response);
                    crate::startup_trace::meeting_event(
                        "meeting_call_acceptance_ack",
                        crate::startup_trace::generation(),
                        "meeting-call",
                        &format!(
                            "outcome=accepted update_media_link={} apply_channel_link={}",
                            self.update_media_descriptions.is_some(),
                            self.apply_channel_parameters.is_some(),
                        ),
                    );
                } else {
                    crate::startup_trace::meeting_event(
                        "meeting_call_acceptance_ack",
                        crate::startup_trace::generation(),
                        "meeting-call",
                        "outcome=missing_acknowledgement_link",
                    );
                }
                if self.conversation.links.contains_key("updateEndpointState") {
                    let enabled = self.microphone_enabled;
                    match self.microphone_state_request(enabled) {
                        Ok((url, body, sequence)) => spawn_microphone_state_request(
                            0,
                            enabled,
                            sequence,
                            self.auth.clone(),
                            url,
                            body,
                            media_control_tx.clone(),
                        ),
                        Err(error) => crate::startup_trace::meeting_event(
                            "meeting_microphone_state",
                            crate::startup_trace::generation(),
                            "meeting-call",
                            &format!(
                                "outcome=initial_sync_error error_code={} detail_hash={}",
                                error.code,
                                crate::startup_trace::short_hash(&error.message),
                            ),
                        ),
                    }
                }
                let _ = updates.send(MeetingCallUpdate {
                    kind: "acceptance".into(),
                    data: json!({"inLobby":acceptance["callState"].as_str() == Some("inLobby")}),
                });
            }
            ("call", "mediaAnswer") => {
                let answer = &callback.body["mediaAnswer"];
                let sdp = answer["mediaContent"]["blob"].as_str().unwrap_or_default();
                if !sdp.is_empty() {
                    self.apply_answer(sdp).await?;
                    let _ = updates.send(MeetingCallUpdate {
                        kind: "network".into(),
                        data: json!({
                            "connectionState": "connecting",
                            "offerCreated": self.offer.is_some(),
                            "answerReceived": true,
                            "audioMediaNegotiated": true,
                            "videoMediaNegotiated": self.camera_enabled,
                        }),
                    });
                }
                self.update_call_leg(answer);
            }
            ("call", "rejection") => {
                let code = callback
                    .body
                    .pointer("/callEnd/code")
                    .and_then(Value::as_i64)
                    .unwrap_or_default();
                let phrase = callback
                    .body
                    .pointer("/callEnd/phrase")
                    .and_then(Value::as_str)
                    .unwrap_or("Teams recusou a chamada.");
                return Err(AppError::new(
                    "meeting_rejected",
                    format!("{phrase} (código {code})."),
                ));
            }
            ("call", "end") | ("conversation", "conversationEnd") => {
                self.ended = true;
                let _ = updates.send(MeetingCallUpdate {
                    kind: "state".into(),
                    data: json!({"value":"ended"}),
                });
            }
            ("conversation", "rosterUpdate")
            | ("conversation", "conversationUpdate")
            | ("conversation", "localParticipantUpdate") => {
                self.update_media_links(&callback.body);
                let callback_name = callback_kind(&callback.path)
                    .map(|(_, event)| event)
                    .unwrap_or("unknown");
                self.merge_roster(&callback.body, callback_name);
                self.refresh_media_status_from_roster(updates);
                if let Some(disabled) = meeting_protocol::reactions_disabled(&callback.body) {
                    self.reactions_disabled = disabled;
                }
                let _ = updates.send(MeetingCallUpdate {
                    kind: "roster".into(),
                    data: self.roster.clone(),
                });
            }
            ("conversation", "addParticipantFailure") => {
                self.recorder_bot_add_pending = false;
                self.recorder_bot_add_requested = false;
                let reason = "O serviço de gravação não conseguiu entrar na reunião.".to_owned();
                if self.captions_wanted {
                    self.captions_wanted = false;
                    self.media_status.captions_starting = false;
                    self.media_status.captions_error = Some(reason.clone());
                }
                if self.recording_command.is_some() {
                    self.recording_command = None;
                    self.recording_command_pending = false;
                    self.recording_command_sent = false;
                    self.media_status.recording_pending = false;
                    self.media_status.transcription_pending = false;
                    self.media_status.recording_error = Some(reason);
                }
                self.publish_media_status(updates);
            }
            ("conversation", "receiveMessage") => {
                let mut changed = false;
                for incoming in meeting_protocol::parse_incoming_reactions(&callback.body) {
                    let Some(participant_id) = self.resolve_reaction_participant(&incoming) else {
                        continue;
                    };
                    changed |= self.reaction_feed.push(
                        incoming.reaction_id,
                        participant_id,
                        incoming.kind,
                        incoming.skin_tone,
                        incoming.count,
                        StdInstant::now(),
                    );
                }
                if changed {
                    self.publish_reactions(updates);
                }
            }
            ("conversation", "sendMessageStatus") => {}
            ("call", "controlVideoStreaming") => {
                let control = callback
                    .body
                    .get("controlVideoStreaming")
                    .unwrap_or(&callback.body);
                let infos: Vec<&Value> = match control.get("controlInfo") {
                    Some(Value::Array(items)) => items.iter().collect(),
                    Some(info @ Value::Object(_)) => vec![info],
                    _ => Vec::new(),
                };
                if infos.is_empty() {
                    let top_keys: Vec<&str> = control
                        .as_object()
                        .map(|map| map.keys().map(String::as_str).collect())
                        .unwrap_or_default();
                    crate::startup_trace::meeting_event(
                        "meeting_video_control",
                        crate::startup_trace::generation(),
                        "meeting-call",
                        &format!("outcome=received count=0 top_keys=[{}]", top_keys.join(",")),
                    );
                }
                for info in infos {
                    let source_id = info.get("sourceId").and_then(Value::as_i64);
                    let stream_msid = info.get("streamMsid").and_then(|value| match value {
                        Value::String(text) => Some(text.clone()),
                        Value::Number(num) => Some(num.to_string()),
                        _ => None,
                    });
                    let control_op = info.get("control").and_then(Value::as_str).unwrap_or("-");
                    let fmt_summary = summarize_video_control_fmt_params(info);
                    if let Some(max_bitrate_bps) = fmt_summary.max_bitrate_bps {
                        self.camera_max_bitrate_bps
                            .store(max_bitrate_bps, Ordering::Release);
                    }
                    if let Some(max_fs) = fmt_summary.max_fs {
                        self.camera_max_fs.store(max_fs, Ordering::Release);
                    }
                    if fmt_summary.keyframe || control_op.eq_ignore_ascii_case("start") {
                        self.camera_keyframe_requested
                            .store(true, Ordering::Release);
                    }
                    crate::startup_trace::meeting_event(
                        "meeting_video_control",
                        crate::startup_trace::generation(),
                        "meeting-call",
                        &format!(
                            "outcome=received control={control_op} source_id={source_id:?} stream_msid={} has_fmt_params={} keyframe={} fmt={}",
                            stream_msid.as_deref().unwrap_or("-"),
                            fmt_summary.has_params,
                            fmt_summary.keyframe,
                            fmt_summary.detail,
                        ),
                    );
                }
            }
            _ => {}
        }
        Ok(())
    }
}
