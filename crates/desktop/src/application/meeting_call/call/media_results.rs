//! Reconciliation of asynchronous local-media control results.
use super::*;

impl MeetingCall {
    pub(super) fn handle_media_control_result(
        &mut self,
        media_result: Option<MeetingMediaControlResult>,
        context: CallMediaContext<'_>,
        updates: MeetingCallUpdateSender,
    ) -> CallLoopAction {
        let CallMediaContext {
            camera_capture_pending: camera_capture_pending_ref,
            camera_revision: camera_revision_ref,
            camera_rtp_gate: camera_rtp_gate_ref,
            camera_rtp_generation: camera_rtp_generation_ref,
            camera_send_waiting_for_idr: camera_send_waiting_for_idr_ref,
            camera_worker: camera_worker_ref,
            last_camera_keyframe_request_at: last_camera_keyframe_request_at_ref,
            local_camera_enabled: local_camera_enabled_ref,
            local_camera_generation: local_camera_generation_ref,
            local_camera_rtp_enabled: local_camera_rtp_enabled_ref,
            local_participant_id: local_participant_id_ref,
            media_control_tx: media_control_tx_ref,
            microphone_capture_has_data,
            microphone_revision,
            microphone_rtp_gate: microphone_rtp_gate_ref,
            microphone_rtp_revision: microphone_rtp_revision_ref,
            microphone_unmute_pending_revision: microphone_unmute_pending_revision_ref,
            muted_speech_detector: muted_speech_detector_ref,
            rtc_connected: rtc_connected_ref,
            speaking_activity: speaking_activity_ref,
        } = context;

        let mut camera_capture_pending = *camera_capture_pending_ref;
        let mut camera_revision = *camera_revision_ref;
        let mut camera_send_waiting_for_idr = *camera_send_waiting_for_idr_ref;
        let mut last_camera_keyframe_request_at = *last_camera_keyframe_request_at_ref;
        let mut local_camera_enabled = *local_camera_enabled_ref;
        let mut local_camera_generation = *local_camera_generation_ref;
        let mut local_camera_rtp_enabled = *local_camera_rtp_enabled_ref;
        let mut microphone_unmute_pending_revision = *microphone_unmute_pending_revision_ref;
        let camera_rtp_gate = camera_rtp_gate_ref;
        let camera_rtp_generation = camera_rtp_generation_ref;
        let local_participant_id = local_participant_id_ref;
        let media_control_tx = media_control_tx_ref;
        let microphone_rtp_gate = microphone_rtp_gate_ref;
        let microphone_rtp_revision = microphone_rtp_revision_ref;
        let mut muted_speech_detector = muted_speech_detector_ref;
        let rtc_connected = rtc_connected_ref;
        let speaking_activity = speaking_activity_ref;
        let mut camera_worker = camera_worker_ref.take();

        let action = (|| {
            if let Some(media_result) = media_result {
                match media_result {
                    MeetingMediaControlResult::MicrophoneCapture {
                        revision,
                        initial,
                        enabled,
                        result,
                    } => {
                        if revision != microphone_revision || (initial && revision != 0) {
                            return CallLoopAction::ContinueLoop;
                        }
                        match result {
                            Ok(()) => {
                                crate::startup_trace::meeting_event(
                                    "meeting_media_stage",
                                    crate::startup_trace::generation(),
                                    "meeting-call",
                                    &format!(
                                        "kind=microphone stage=local_capture outcome=ready initial={initial} enabled={enabled}",
                                    ),
                                );
                                if enabled {
                                    if microphone_capture_has_data {
                                        self.activate_local_microphone(
                                            revision,
                                            local_camera_enabled,
                                            &microphone_rtp_gate,
                                            &microphone_rtp_revision,
                                            &updates,
                                            &mut muted_speech_detector,
                                            &media_control_tx,
                                        );
                                    } else {
                                        // Opening the device is not enough:
                                        // wait for the first local sample
                                        // before opening the RTP gate.
                                        microphone_unmute_pending_revision = Some(revision);
                                    }
                                }
                            }
                            Err(detail) => {
                                #[cfg(target_os = "linux")]
                                let stage_detail = format!(
                                    "kind=microphone stage=local_capture outcome=error initial={initial} enabled={enabled} error_class={} detail={} detail_hash={}",
                                    meeting_media_error_class(&detail),
                                    meeting_media_trace_detail(&detail),
                                    crate::startup_trace::short_hash(&detail)
                                );
                                #[cfg(not(target_os = "linux"))]
                                let stage_detail = format!(
                                    "kind=microphone stage=local_capture outcome=error initial={initial} enabled={enabled} error_class={} detail_hash={}",
                                    meeting_media_error_class(&detail),
                                    crate::startup_trace::short_hash(&detail)
                                );
                                crate::startup_trace::meeting_event(
                                    "meeting_media_stage",
                                    crate::startup_trace::generation(),
                                    "meeting-call",
                                    &stage_detail,
                                );
                                microphone_rtp_gate.store(false, Ordering::Release);
                                self.microphone_enabled = false;
                                microphone_unmute_pending_revision = None;
                                if muted_speech_detector.clear() {
                                    self.set_local_muted_speaking(false, &updates);
                                }
                                self.set_local_participant_muted(true, &updates);
                                if speaking_activity.clear(&local_participant_id) {
                                    self.set_participant_speaking(
                                        &local_participant_id,
                                        false,
                                        &updates,
                                    );
                                }
                                let _ = updates.send(MeetingCallUpdate {
                                    kind: "mediaState".into(),
                                    data: json!({
                                        "microphoneEnabled": false,
                                        "cameraEnabled": local_camera_enabled,
                                    }),
                                });
                                match self.microphone_state_request(false) {
                                    Ok((url, body, sequence)) => spawn_microphone_state_request(
                                        revision,
                                        false,
                                        sequence,
                                        self.auth.clone(),
                                        url,
                                        body,
                                        media_control_tx.clone(),
                                    ),
                                    Err(error) => {
                                        let _ = updates.send(MeetingCallUpdate {
                                            kind: "issue".into(),
                                            data: json!({"code":error.code,"detail":error.message}),
                                        });
                                    }
                                }
                                #[cfg(target_os = "linux")]
                                let issue_code =
                                    if meeting_media_error_class(&detail) == "permission" {
                                        "meeting_microphone"
                                    } else {
                                        "meeting_microphone_device"
                                    };
                                #[cfg(not(target_os = "linux"))]
                                let issue_code = "meeting_microphone";
                                let _ = updates.send(MeetingCallUpdate {
                                    kind: "issue".into(),
                                    data: json!({"code":issue_code,"detail":detail}),
                                });
                            }
                        }
                    }
                    MeetingMediaControlResult::MicrophoneState {
                        revision,
                        enabled,
                        sequence,
                        result,
                    } => {
                        if revision != microphone_revision {
                            return CallLoopAction::ContinueLoop;
                        }
                        match result {
                            Ok(response) => {
                                let response_muted =
                                    meeting_protocol::participant_microphone_muted(&response)
                                        .map(|muted| if muted { "muted" } else { "unmuted" })
                                        .unwrap_or("unknown");
                                crate::startup_trace::meeting_event(
                                    "meeting_microphone_state",
                                    crate::startup_trace::generation(),
                                    "meeting-call",
                                    &format!(
                                        "outcome=accepted sequence={sequence} requested_enabled={enabled} response_state={response_muted}",
                                    ),
                                );
                                crate::startup_trace::meeting_event(
                                    "meeting_media_stage",
                                    crate::startup_trace::generation(),
                                    "meeting-call",
                                    &format!(
                                        "kind=microphone stage=teams_endpoint_state outcome=ok enabled={enabled}"
                                    ),
                                );
                            }
                            Err(error) => {
                                crate::startup_trace::meeting_event(
                                    "meeting_media_stage",
                                    crate::startup_trace::generation(),
                                    "meeting-call",
                                    &format!(
                                        "kind=microphone stage=teams_endpoint_state outcome=error error_code={} detail_hash={}",
                                        error.code,
                                        crate::startup_trace::short_hash(&error.message)
                                    ),
                                );
                                if enabled {
                                    microphone_rtp_gate.store(false, Ordering::Release);
                                    self.microphone_enabled = false;
                                    self.set_local_participant_muted(true, &updates);
                                    if speaking_activity.clear(&local_participant_id) {
                                        self.set_participant_speaking(
                                            &local_participant_id,
                                            false,
                                            &updates,
                                        );
                                    }
                                    let _ = updates.send(MeetingCallUpdate {
                                        kind: "mediaState".into(),
                                        data: json!({
                                            "microphoneEnabled": false,
                                            "cameraEnabled": local_camera_enabled,
                                        }),
                                    });
                                    // The timeout may have happened after Teams
                                    // applied the unmute. Reconcile with a newer,
                                    // explicit mute while keeping the local gate closed.
                                    if let Ok((url, body, sequence)) =
                                        self.microphone_state_request(false)
                                    {
                                        spawn_microphone_state_request(
                                            revision,
                                            false,
                                            sequence,
                                            self.auth.clone(),
                                            url,
                                            body,
                                            media_control_tx.clone(),
                                        );
                                    }
                                }
                                let _ = updates.send(MeetingCallUpdate {
                                    kind: "issue".into(),
                                    data: json!({"code":error.code,"detail":error.message}),
                                });
                            }
                        }
                    }
                    MeetingMediaControlResult::MicrophoneWriteFailed { revision, detail } => {
                        if revision != microphone_revision || !self.microphone_enabled {
                            return CallLoopAction::ContinueLoop;
                        }
                        microphone_rtp_gate.store(false, Ordering::Release);
                        self.microphone_enabled = false;
                        microphone_unmute_pending_revision = None;
                        if speaking_activity.clear(&local_participant_id) {
                            self.set_participant_speaking(&local_participant_id, false, &updates);
                        }
                        self.set_local_participant_muted(true, &updates);
                        let _ = updates.send(MeetingCallUpdate {
                            kind: "mediaState".into(),
                            data: json!({
                                "microphoneEnabled": false,
                                "cameraEnabled": local_camera_enabled,
                            }),
                        });
                        if let Ok((url, body, sequence)) = self.microphone_state_request(false) {
                            spawn_microphone_state_request(
                                revision,
                                false,
                                sequence,
                                self.auth.clone(),
                                url,
                                body,
                                media_control_tx.clone(),
                            );
                        }
                        let _ = updates.send(MeetingCallUpdate {
                            kind: "issue".into(),
                            data: json!({"code":"meeting_transport","detail":detail}),
                        });
                    }
                    MeetingMediaControlResult::CameraWriteFailed { generation, detail } => {
                        if generation != local_camera_generation
                            || !local_camera_enabled
                            || !self.camera_enabled
                        {
                            return CallLoopAction::ContinueLoop;
                        }
                        camera_rtp_gate.store(false, Ordering::Release);
                        local_camera_rtp_enabled = false;
                        camera_send_waiting_for_idr = true;
                        self.camera_enabled = false;
                        camera_capture_pending = None;
                        camera_revision = camera_revision.wrapping_add(1).max(1);
                        local_camera_generation = local_camera_generation.wrapping_add(1);
                        camera_rtp_generation.store(local_camera_generation, Ordering::Release);
                        if let Some(worker) = camera_worker.take() {
                            spawn_camera_worker_stop(worker);
                        }
                        local_camera_enabled = false;
                        self.set_local_camera_enabled(false, &updates);
                        updates.remove_participant_video_frame(&local_participant_id);
                        let _ = updates.send(MeetingCallUpdate {
                            kind: "mediaState".into(),
                            data: json!({
                                "microphoneEnabled": self.microphone_enabled,
                                "cameraEnabled": false,
                            }),
                        });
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
                        crate::startup_trace::meeting_event(
                            "meeting_media_failure",
                            generation,
                            "meeting-call",
                            &format!(
                                "kind=camera stage=video_track_write error_class={} detail_hash={}",
                                meeting_media_error_class(&detail),
                                crate::startup_trace::short_hash(&detail)
                            ),
                        );
                        let _ = updates.send(MeetingCallUpdate {
                            kind: "issue".into(),
                            data: json!({"code":"meeting_transport","detail":detail}),
                        });
                    }
                    MeetingMediaControlResult::CameraCapture {
                        revision,
                        generation,
                        result,
                    } => {
                        let is_current = revision == camera_revision
                            && camera_capture_pending == Some((revision, generation))
                            && generation == local_camera_generation
                            && self.camera_enabled;
                        if !is_current {
                            if let Ok(worker) = result {
                                spawn_camera_worker_stop(worker);
                            }
                            return CallLoopAction::ContinueLoop;
                        }
                        camera_capture_pending = None;
                        match result {
                            Ok(worker) => {
                                let negotiated = local_camera_rtp_enabled
                                    && camera_rtp_generation.load(Ordering::Acquire) == generation;
                                crate::startup_trace::meeting_event(
                                    "meeting_media_stage",
                                    generation,
                                    "meeting-call",
                                    &format!(
                                        "kind=camera stage=local_capture outcome=ready publish={}",
                                        if negotiated {
                                            "ready"
                                        } else {
                                            "waiting_for_negotiation"
                                        }
                                    ),
                                );
                                camera_worker = Some(worker);
                                local_camera_enabled = true;
                                camera_rtp_generation.store(generation, Ordering::Release);
                                if negotiated {
                                    camera_send_waiting_for_idr = true;
                                    request_camera_keyframe_at_most_once_per_second(
                                        camera_worker.as_ref(),
                                        &mut last_camera_keyframe_request_at,
                                    );
                                    camera_rtp_gate.store(true, Ordering::Release);
                                } else {
                                    camera_rtp_gate.store(false, Ordering::Release);
                                }
                                self.set_local_camera_enabled(true, &updates);
                                let _ = updates.send(MeetingCallUpdate {
                                    kind: "mediaState".into(),
                                    data: json!({
                                        "microphoneEnabled": self.microphone_enabled,
                                        "cameraEnabled": true,
                                    }),
                                });
                            }
                            Err(detail) => {
                                #[cfg(target_os = "linux")]
                                let stage_detail = format!(
                                    "kind=camera stage=local_capture outcome=error error_class={} detail={} detail_hash={}",
                                    meeting_media_error_class(&detail),
                                    meeting_media_trace_detail(&detail),
                                    crate::startup_trace::short_hash(&detail)
                                );
                                #[cfg(not(target_os = "linux"))]
                                let stage_detail = format!(
                                    "kind=camera stage=local_capture outcome=error error_class={} detail_hash={}",
                                    meeting_media_error_class(&detail),
                                    crate::startup_trace::short_hash(&detail)
                                );
                                crate::startup_trace::meeting_event(
                                    "meeting_media_stage",
                                    generation,
                                    "meeting-call",
                                    &stage_detail,
                                );
                                self.camera_enabled = false;
                                local_camera_enabled = false;
                                local_camera_rtp_enabled = false;
                                camera_rtp_gate.store(false, Ordering::Release);
                                local_camera_generation = local_camera_generation.wrapping_add(1);
                                camera_rtp_generation
                                    .store(local_camera_generation, Ordering::Release);
                                self.set_local_camera_enabled(false, &updates);
                                updates.remove_participant_video_frame(&local_participant_id);
                                let _ = updates.send(MeetingCallUpdate {
                                    kind: "mediaState".into(),
                                    data: json!({
                                        "microphoneEnabled": self.microphone_enabled,
                                        "cameraEnabled": false,
                                    }),
                                });
                                let _ = updates.send(MeetingCallUpdate {
                                    kind: "issue".into(),
                                    data: json!({"code":"meeting_camera","detail":detail}),
                                });
                                camera_revision = camera_revision.wrapping_add(1).max(1);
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
                            }
                        }
                    }
                    MeetingMediaControlResult::CameraDirection {
                        revision,
                        generation,
                        enabled,
                        request_id,
                        mid,
                        result,
                    } => {
                        if revision != camera_revision
                            || generation != local_camera_generation
                            || (enabled
                                && (!self.camera_enabled
                                    || (!local_camera_enabled && camera_capture_pending.is_none())))
                        {
                            return CallLoopAction::ContinueLoop;
                        }
                        match result {
                            Ok(response) => {
                                self.update_call_leg(&response);
                                crate::startup_trace::meeting_event(
                                    "meeting_media_stage",
                                    generation,
                                    "meeting-call",
                                    &format!(
                                        "kind=camera stage=update_media_descriptions outcome=accepted enabled={enabled} request_id={request_id}",
                                    ),
                                );
                                if enabled {
                                    camera_send_waiting_for_idr = true;
                                    if let Some(worker) = camera_worker.as_ref() {
                                        // The initial keyframe encoded before negotiation
                                        // was dropped while camera_rtp_gate was closed.
                                        request_camera_keyframe_at_most_once_per_second(
                                            Some(worker),
                                            &mut last_camera_keyframe_request_at,
                                        );
                                    }
                                    local_camera_rtp_enabled = true;
                                    camera_rtp_generation.store(generation, Ordering::Release);
                                    if camera_worker.is_some() {
                                        camera_rtp_gate.store(true, Ordering::Release);
                                    }
                                    if let Some(url) = self.apply_channel_parameters.clone() {
                                        spawn_camera_send_capabilities(
                                            self.auth.clone(),
                                            url,
                                            mid,
                                            request_id,
                                        );
                                    }
                                } else {
                                    camera_send_waiting_for_idr = true;
                                    local_camera_rtp_enabled = false;
                                    camera_rtp_gate.store(false, Ordering::Release);
                                }
                            }
                            Err(error) => {
                                crate::startup_trace::meeting_event(
                                    "meeting_media_stage",
                                    generation,
                                    "meeting-call",
                                    &format!(
                                        "kind=camera stage=update_media_descriptions outcome=error enabled={enabled} error_code={} detail_hash={}",
                                        error.code,
                                        crate::startup_trace::short_hash(&error.message)
                                    ),
                                );
                                if enabled {
                                    self.camera_enabled = false;
                                    local_camera_rtp_enabled = false;
                                    camera_rtp_gate.store(false, Ordering::Release);
                                    camera_capture_pending = None;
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
                                    let _ = updates.send(MeetingCallUpdate {
                                        kind: "mediaState".into(),
                                        data: json!({
                                            "microphoneEnabled": self.microphone_enabled,
                                            "cameraEnabled": false,
                                        }),
                                    });
                                    camera_revision = camera_revision.wrapping_add(1).max(1);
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
                                }
                                let _ = updates.send(MeetingCallUpdate {
                                    kind: "issue".into(),
                                    data: json!({"code":error.code,"detail":error.message}),
                                });
                            }
                        }
                    }
                }
            }
            CallLoopAction::Handled
        })();

        *camera_capture_pending_ref = camera_capture_pending;
        *camera_revision_ref = camera_revision;
        *camera_send_waiting_for_idr_ref = camera_send_waiting_for_idr;
        *camera_worker_ref = camera_worker;
        *last_camera_keyframe_request_at_ref = last_camera_keyframe_request_at;
        *local_camera_enabled_ref = local_camera_enabled;
        *local_camera_generation_ref = local_camera_generation;
        *local_camera_rtp_enabled_ref = local_camera_rtp_enabled;
        *microphone_unmute_pending_revision_ref = microphone_unmute_pending_revision;
        action
    }
}
