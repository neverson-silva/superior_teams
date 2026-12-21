//! Media state operations for a live meeting.
use super::*;

impl MeetingCall {
    pub(super) fn publish_local_media_state(
        &self,
        local_camera_enabled: bool,
        updates: &MeetingCallUpdateSender,
    ) {
        let _ = updates.send(MeetingCallUpdate {
            kind: "mediaState".into(),
            data: json!({
                "microphoneEnabled": self.microphone_enabled,
                "cameraEnabled": local_camera_enabled,
                "cameraRequested": self.camera_enabled,
            }),
        });
    }

    pub(super) fn activate_local_microphone(
        &mut self,
        revision: u64,
        local_camera_enabled: bool,
        microphone_rtp_gate: &AtomicBool,
        microphone_rtp_revision: &AtomicU64,
        updates: &MeetingCallUpdateSender,
        muted_speech_detector: &mut MutedSpeechDetector,
        media_control_tx: &mpsc::UnboundedSender<MeetingMediaControlResult>,
    ) {
        microphone_rtp_revision.store(revision, Ordering::Release);
        microphone_rtp_gate.store(true, Ordering::Release);
        self.microphone_enabled = true;
        if muted_speech_detector.clear() {
            self.set_local_muted_speaking(false, updates);
        }
        self.set_local_participant_muted(false, updates);
        self.publish_local_media_state(local_camera_enabled, updates);
        match self.microphone_state_request(true) {
            Ok((url, body, sequence)) => spawn_microphone_state_request(
                revision,
                true,
                sequence,
                self.auth.clone(),
                url,
                body,
                media_control_tx.clone(),
            ),
            Err(error) => {
                microphone_rtp_gate.store(false, Ordering::Release);
                self.microphone_enabled = false;
                self.set_local_participant_muted(true, updates);
                self.publish_local_media_state(local_camera_enabled, updates);
                let _ = updates.send(MeetingCallUpdate {
                    kind: "issue".into(),
                    data: json!({"code":error.code,"detail":error.message}),
                });
            }
        }
    }

    pub(super) fn microphone_state_request(
        &mut self,
        enabled: bool,
    ) -> Result<(String, Value, u32), AppError> {
        let url = self
            .conversation
            .links
            .get("updateEndpointState")
            .ok_or_else(|| {
                AppError::new(
                    "meeting_mute",
                    "Teams não forneceu o endpoint de estado do participante.",
                )
            })?
            .clone();
        self.endpoint_state_sequence = self.endpoint_state_sequence.wrapping_add(1).max(1);
        let sequence = self.endpoint_state_sequence;
        let body = json!({
            "from": self.participant.wire(),
            "endpointState": {
                "endpointStateSequenceNumber": sequence,
                "state": {"isMuted": !enabled},
            },
        });
        Ok((url, body, sequence))
    }

    pub(super) async fn apply_answer(&mut self, sdp: &str) -> Result<(), AppError> {
        crate::startup_trace::meeting_event(
            "meeting_rtc_sdp",
            crate::startup_trace::generation(),
            "meeting-call",
            &format!(
                "phase=teams_answer media_shape={}",
                meeting_sdp::media_shape_summary(sdp),
            ),
        );
        self.remote_h264_parameter_sets = h264_parameter_sets(sdp);
        let audio_level_extension_id = meeting_sdp::audio_level_extension_id(sdp);
        self.audio_level_extension_id = audio_level_extension_id;
        let Some(offer) = self.offer.as_ref() else {
            return Ok(());
        };
        let video_receive_plan = meeting_sdp::remote_video_slots_from_answer(sdp, offer)
            .map_err(|error| AppError::new("meeting_video_plan", error.to_string()))?;
        let answer = to_browser_answer(sdp, offer, &self.browser_offer)
            .map_err(|error| AppError::new("meeting_answer", error.to_string()))?;
        let audio_mid = offer
            .lines
            .iter()
            .find(|line| line.role == meeting_sdp::LineRole::MainAudio)
            .and_then(|line| line.browser_mids.first())
            .cloned();
        let camera_mid = offer
            .lines
            .iter()
            .find(|line| line.role == meeting_sdp::LineRole::MainVideo)
            .and_then(|line| line.browser_mids.first())
            .cloned();
        let screen_mid = offer
            .lines
            .iter()
            .find(|line| line.role == meeting_sdp::LineRole::ScreenShare)
            .and_then(|line| line.browser_mids.first())
            .cloned();
        let audio_answer_pt = audio_mid
            .as_deref()
            .and_then(|mid| meeting_sdp::send_payload_type(&answer, mid, "opus"));
        let camera_answer_pt = camera_mid
            .as_deref()
            .and_then(|mid| meeting_sdp::send_payload_type(&answer, mid, "h264"));
        let screen_answer_pt = screen_mid
            .as_deref()
            .and_then(|mid| meeting_sdp::send_payload_type(&answer, mid, "h264"));
        let peer = self.peer.as_mut().expect("live RTC peer");
        peer.set_audio_level_extension_id(audio_level_extension_id);
        peer.set_remote_answer(answer)
            .await
            .map_err(|error| AppError::new("meeting_answer", error.to_string()))?;
        for (mid, codec, answer_pt, track) in [
            (
                audio_mid.as_deref(),
                "opus",
                audio_answer_pt,
                &self.audio_track,
            ),
            (
                camera_mid.as_deref(),
                "h264",
                camera_answer_pt,
                &self.camera_track,
            ),
            (
                screen_mid.as_deref(),
                "h264",
                screen_answer_pt,
                &self.screen_track,
            ),
        ] {
            let Some(mid) = mid else { continue };
            track.set_mid(mid.to_owned());
            let rtc_pt = peer.sender_codec_payload_type(mid, codec).await;
            let effective_pt = rtc_pt.or(answer_pt);
            if let Some(payload) = effective_pt {
                track.set_payload_type(payload);
            }
            crate::startup_trace::meeting_event(
                "meeting_rtp_payload",
                crate::startup_trace::generation(),
                "meeting-call",
                &format!(
                    "mid={mid} codec={codec} answer_pt={answer_pt:?} rtc_pt={rtc_pt:?} effective_pt={effective_pt:?} mismatch={}",
                    answer_pt.zip(rtc_pt).is_some_and(|(a, r)| a != r),
                ),
            );
        }
        self.video_receive_plan = video_receive_plan;
        self.offer = None;
        Ok(())
    }

    pub(super) async fn set_camera_direction(&mut self, enabled: bool) -> Result<(), AppError> {
        let (url, body, mid, request_id) = self.camera_direction_request(enabled)?;
        let response = timeout(
            END_CALL_TIMEOUT,
            TeamsSignalingClient::new(self.auth.clone()).post_json(&url, body),
        )
        .await
        .map_err(|_| {
            AppError::new(
                "meeting_camera_negotiation",
                "O servidor de mídia não respondeu à alteração da câmera.",
            )
        })??;
        self.update_call_leg(&response);
        crate::startup_trace::meeting_event(
            "meeting_media_stage",
            crate::startup_trace::generation(),
            "meeting-call",
            &format!(
                "kind=camera stage=update_media_descriptions outcome=accepted enabled={enabled} request_id={request_id}",
            ),
        );

        if enabled && let Some(url) = self.apply_channel_parameters.clone() {
            spawn_camera_send_capabilities(self.auth.clone(), url, mid, request_id);
        }
        Ok(())
    }

    pub(super) fn request_camera_direction_update(
        &mut self,
        revision: u64,
        generation: u64,
        enabled: bool,
        results: &mpsc::UnboundedSender<MeetingMediaControlResult>,
    ) {
        match self.camera_direction_request(enabled) {
            Ok((url, body, mid, request_id)) => spawn_camera_direction_request(
                revision,
                generation,
                enabled,
                request_id,
                mid,
                self.auth.clone(),
                url,
                body,
                results.clone(),
            ),
            Err(error) => {
                let _ = results.send(MeetingMediaControlResult::CameraDirection {
                    revision,
                    generation,
                    enabled,
                    request_id: 0,
                    mid: String::new(),
                    result: Err(error),
                });
            }
        }
    }

    pub(super) fn camera_direction_request(
        &mut self,
        enabled: bool,
    ) -> Result<(String, Value, String, u32), AppError> {
        let url = self.update_media_descriptions.clone().ok_or_else(|| {
            AppError::new(
                "meeting_camera_negotiation",
                "Teams não forneceu o controle de vídeo desta reunião.",
            )
        })?;
        let mid = self.main_video_mid.clone().ok_or_else(|| {
            AppError::new(
                "meeting_camera_negotiation",
                "A oferta de mídia não contém uma faixa de câmera.",
            )
        })?;
        self.media_description_request_id =
            self.media_description_request_id.wrapping_add(1).max(2);
        let mut description = json!({
            "mid": mid,
            "direction": if enabled { "sendrecv" } else { "recvonly" },
        });
        if enabled {
            description["label"] = json!("main-video");
        }
        let request_id = self.media_description_request_id;
        let body = json!({
            "UpdateMediaDescriptions": {
                "mediaDescriptions": {
                    "descriptions": [description],
                    "requestId": request_id,
                }
            }
        });
        Ok((url, body, mid, request_id))
    }

    pub(super) fn update_media_links(&mut self, body: &Value) {
        self.conversation
            .links
            .extend(meeting_protocol::signaling_links_from(body));
        if let Some(url) = meeting_protocol::media_control_link(body) {
            self.apply_channel_parameters = Some(url);
        }
        if let Some(url) = meeting_protocol::update_media_descriptions_link(body) {
            self.update_media_descriptions = Some(url);
        }
    }

    pub(super) fn update_call_leg(&mut self, body: &Value) {
        self.update_media_links(body);
        let links = body.get("links").and_then(Value::as_object);
        let call_leg = links.and_then(|links| {
            links
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case("callLeg"))
                .and_then(|(_, value)| value.as_str())
                .map(str::to_owned)
        });
        if let Some(call_leg) = call_leg {
            self.call_leg = Some(call_leg);
        }
        let seconds = body
            .get("callKeepAliveInterval")
            .and_then(Value::as_u64)
            .unwrap_or(2700)
            .clamp(60, 24 * 3600);
        self.keep_alive_period = Duration::from_secs(seconds).mul_f64(0.9);
        self.keep_alive_deadline = self
            .call_leg
            .as_ref()
            .map(|_| Instant::now() + self.keep_alive_period);
    }
}
