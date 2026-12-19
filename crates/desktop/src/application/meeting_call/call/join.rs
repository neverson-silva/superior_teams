//! Join operations for a live meeting.
use super::*;

impl MeetingCall {
    #[allow(clippy::too_many_arguments)]
    pub async fn join(
        auth: AuthService,
        join_url: &str,
        meeting_data: Option<Value>,
        audio_mode: &str,
        camera_enabled: bool,
        camera_device_id: Option<String>,
        microphone_enabled: bool,
        microphone_device_id: Option<String>,
        speaker_device_id: Option<String>,
    ) -> Result<Self, AppError> {
        let operation = crate::startup_trace::next_operation("meeting-join");
        Self::join_traced(
            auth,
            crate::infrastructure::remote::teams::AuthzRegionCache::new(),
            None,
            None,
            crate::startup_trace::generation(),
            &operation,
            join_url,
            meeting_data,
            audio_mode,
            camera_enabled,
            camera_device_id,
            microphone_enabled,
            microphone_device_id,
            speaker_device_id,
            false,
            None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn join_traced(
        auth: AuthService,
        authz_cache: crate::infrastructure::remote::teams::AuthzRegionCache,
        realtime_hub: Option<crate::infrastructure::remote::teams_realtime::RealtimeHubHandle>,
        cached_identity: Option<GraphIdentity>,
        generation: u64,
        operation: &str,
        join_url: &str,
        meeting_data: Option<Value>,
        audio_mode: &str,
        camera_enabled: bool,
        camera_device_id: Option<String>,
        microphone_enabled: bool,
        microphone_device_id: Option<String>,
        speaker_device_id: Option<String>,
        transfer_other_devices: bool,
        incoming: Option<crate::infrastructure::remote::teams::incoming_call::IncomingMediaSession>,
    ) -> Result<Self, AppError> {
        let incoming_generation = incoming
            .as_ref()
            .map(|session| (session.generation.clone(), session.expected_generation));
        let is_incoming = incoming.is_some();
        if audio_mode != "computer" && audio_mode != "none" {
            return Err(AppError::new(
                "meeting_audio_mode_unavailable",
                "O modo de áudio selecionado não está disponível.",
            ));
        }
        if !is_incoming && join_url.trim().is_empty() {
            return Err(AppError::new(
                "meeting_url",
                "O link da reunião não está disponível.",
            ));
        }
        let direct_controller = meeting_data
            .as_ref()
            .and_then(|data| data.get("_conversationController"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let mut target = if let Some(incoming) = incoming.as_ref() {
            MeetingTarget {
                thread_id: incoming.notification.thread_id.clone(),
                message_id: None,
                tenant_id: None,
                organizer_id: None,
                reply_chain_message_id: None,
                meeting_data: None,
                direct_callee: None,
            }
        } else {
            resolve_target(meeting_data.as_ref(), join_url)?
        };
        let call_authz_cache = authz_cache.clone();
        let (mut realtime, participant, incoming_callbacks, incoming_attachment, mut peer) =
            if let Some(incoming) = incoming {
                let peer = open_rtc_peer(&auth, generation, operation).await?;
                (
                    incoming.realtime,
                    incoming.participant,
                    Some(incoming.callbacks),
                    Some(incoming.attachment),
                    peer,
                )
            } else {
                let call_id = uuid::Uuid::new_v4().to_string();
                let route_prefix = format!("callAgent/{call_id}/");
                let realtime_fut = trace_meeting_phase(
                    generation,
                    operation,
                    "realtime_connect",
                    MeetingRealtime::open_multiplexed_or_dedicated(
                        auth.clone(),
                        authz_cache,
                        realtime_hub,
                        route_prefix,
                    ),
                );
                let identity_fut = async {
                    if let Some(identity) = cached_identity {
                        crate::startup_trace::meeting_event(
                            "meeting_phase",
                            generation,
                            operation,
                            "phase=identity_lookup elapsed_us=0 outcome=ok source=cache",
                        );
                        return Ok(identity);
                    }
                    let graph_client = reqwest::Client::builder()
                        .timeout(Duration::from_secs(25))
                        .build()
                        .map_err(|error| AppError::new("meeting_http", error.to_string()))?;
                    trace_meeting_phase(
                        generation,
                        operation,
                        "identity_lookup",
                        load_identity(&auth, &graph_client),
                    )
                    .await
                };
                let peer_fut = open_rtc_peer(&auth, generation, operation);
                let (realtime, identity, peer) =
                    tokio::try_join!(realtime_fut, identity_fut, peer_fut)?;
                let participant = MeetingParticipant {
                    mri: format!("8:orgid:{}", identity.id),
                    display_name: identity.display_name,
                    endpoint_id: realtime.endpoint_id.clone(),
                    participant_id: uuid::Uuid::new_v4().to_string(),
                    language_id: "en-gb".into(),
                };
                let callbacks = CallbackLinks::new(&realtime.surl, &call_id);
                (realtime, participant, Some(callbacks), None, peer)
            };
        let callbacks = incoming_callbacks.expect("call callbacks initialized");
        let client =
            TeamsSignalingClient::with_trace(auth.clone(), generation, operation.to_owned());
        let mut subscribed: Option<Conversation> = None;
        let mut participant_tombstones = HashMap::new();
        // The preliminary conversation subscription uses endpoint sequence 2.
        // Advance the joined call's initial state so its mute value cannot be
        // ignored as a duplicate by the signaling service.
        let mut endpoint_state_sequence = 2_u32;
        // Prepare media before creating remote state. Both join modes keep the
        // same participant, callbacks and signaling chain until teardown.
        let setup = async {
            let audio_track =
                trace_meeting_phase(generation, operation, "audio_track_setup", async {
                    peer.add_track("main-audio", "audio", Codec::Opus, None)
                        .await
                        .map_err(|error| AppError::new("meeting_audio_track", error.to_string()))
                })
                .await?;
            let camera_track =
                trace_meeting_phase(generation, operation, "camera_track_setup", async {
                    peer.add_track("main-video", "camera", Codec::H264, Some("1"))
                        .await
                        .map_err(|error| AppError::new("meeting_camera_track", error.to_string()))
                })
                .await?;
            trace_meeting_phase(generation, operation, "video_receiver_setup", async {
                for _ in 2..=10 {
                    peer.add_video_receiver().await.map_err(|error| {
                        AppError::new("meeting_video_receiver", error.to_string())
                    })?;
                }
                Ok(())
            })
            .await?;
            let screen_track =
                trace_meeting_phase(generation, operation, "screen_track_setup", async {
                    peer.add_track(
                        "applicationsharing-video",
                        "screen",
                        Codec::H264,
                        None,
                    )
                        .await
                        .map_err(|error| AppError::new("meeting_share_track", error.to_string()))
                })
                .await?;
            trace_meeting_phase(generation, operation, "data_channel_setup", async {
                peer.create_channel("main-channel")
                    .await
                    .map_err(|error| AppError::new("meeting_data_channel", error.to_string()))
            })
            .await?;

            if let Some(attachment) = incoming_attachment.as_ref() {
                let remote_sdp = attachment.offer_sdp.as_deref().ok_or_else(||AppError::new("incoming_offer", "O serviço não forneceu a oferta de mídia da chamada."))?;
                let remote = meeting_sdp::from_teams_offer(remote_sdp).map_err(|error|AppError::new("incoming_offer",error.to_string()))?;
                let browser_answer = peer.create_incoming_answer(remote.browser_sdp.clone(),camera_enabled).await.map_err(|error|AppError::new("incoming_answer",error.to_string()))?;
                let answer = meeting_sdp::to_teams_answer(&browser_answer,&remote,&mut ||(uuid::Uuid::new_v4().as_u128()>>96) as u32).map_err(|error|AppError::new("incoming_answer",error.to_string()))?;
                while let Ok(callback) = realtime.callbacks.try_recv() {
                    if callback.path.trim_end_matches('/').ends_with("/call/end") { return Err(AppError::new("incoming_ended","A chamada foi encerrada antes do atendimento.")); }
                }
                let url = attachment.links.acceptance_url.as_deref().ok_or_else(||AppError::new("incoming_acceptance", "O serviço não forneceu uma ação para atender a chamada."))?;
                let media_leg = uuid::Uuid::new_v4().to_string();
                let modalities = if camera_enabled { vec!["Audio","Video"] } else { vec!["Audio"] };
                let body = meeting_protocol::incoming_acceptance_body(&participant,&callbacks,&answer.sdp,&media_leg,&modalities);
                let mut conversation = attachment.conversation.clone().ok_or_else(||AppError::new("incoming_conversation","O serviço não forneceu o contexto da chamada recebida."))?;
                if incoming_generation.as_ref().is_some_and(|(generation,expected)|generation.load(Ordering::Acquire)!=*expected){return Err(AppError::new("incoming_session_changed","A sessão da conta mudou."));}
                let response = crate::infrastructure::remote::teams::incoming_call::post(&auth,url,body).await?;
                if let Some(links) = response.pointer("/callAcceptanceAcknowledgement/links").and_then(Value::as_object) {
                    conversation.links.extend(links.iter().filter_map(|(key,value)|Some((key.clone(),value.as_str()?.to_owned()))));
                }
                for (role,codec,track) in [(meeting_sdp::LineRole::MainAudio,"opus",&audio_track),(meeting_sdp::LineRole::MainVideo,"h264",&camera_track),(meeting_sdp::LineRole::ScreenShare,"h264",&screen_track)] {
                    if let Some(mid)=remote.lines.iter().find(|line|line.role==role).and_then(|line|line.browser_mids.first()) {
                        track.set_mid(mid.clone());
                        if let Some(payload)=peer.sender_codec_payload_type(mid,codec).await {track.set_payload_type(payload);}
                    }
                }
                let control=meeting_protocol::media_control_link(&response);
                let descriptions=meeting_protocol::update_media_descriptions_link(&response);
                return Ok((audio_track,camera_track,screen_track,browser_answer,answer,conversation,target,control,descriptions,None));
            }
            let browser_offer =
                trace_meeting_phase(generation, operation, "offer_creation", async {
                    peer.create_offer()
                        .await
                        .map_err(|error| AppError::new("meeting_offer", error.to_string()))
                })
                .await?;
            let screen_mid = peer
                .track_mid(&screen_track)
                .await
                .unwrap_or_else(|| "11".to_owned());
            let plan = OfferPlan {
                screen_share_mids: vec![screen_mid.clone()],
                // Keep one receive-only MID per gallery slot. Teams routes
                // each roster source into a slot with applyChannelParameters.
                ..Default::default()
            };
            let offer = to_teams_offer(&browser_offer, &plan, &mut || {
                (uuid::Uuid::new_v4().as_u128() >> 96) as u32
            })
            .map_err(|error| AppError::new("meeting_offer", error.to_string()))?;
            crate::startup_trace::meeting_event(
                "meeting_rtc_sdp",
                generation,
                operation,
                &format!(
                    "phase=teams_offer media_shape={}",
                    meeting_sdp::media_shape_summary(&offer.sdp),
                ),
            );
            let media_leg = uuid::Uuid::new_v4().to_string();
            if target.thread_id.is_some()
                && direct_controller.is_none()
                && target.direct_callee.is_none()
            {
                let response = trace_meeting_phase(
                    generation,
                    operation,
                    "subscribe_conversation",
                    client.post_json(
                        EP_CONV,
                        meeting_protocol::subscribe_body(&participant, &callbacks, &target),
                    ),
                )
                .await?;
                subscribed =
                    Some(meeting_protocol::conversation_from(&response).map_err(protocol_error)?);
                endpoint_state_sequence = endpoint_state_sequence.wrapping_add(1).max(1);
                meeting_protocol::apply_resolution(&mut target, &response)
                    .map_err(protocol_error)?;
            }
            // teams-linux-rs sends a public /meet/ invitation with the media offer
            // directly to epconv. Thread invitations join their resolved controller,
            // while companion/transfer calls with an existing controller post directly to it.
            let endpoint = direct_controller
                .as_deref()
                .or_else(|| {
                    subscribed
                        .as_ref()
                        .map(|conversation| conversation.controller.as_str())
                })
                .unwrap_or(EP_CONV);
            // The SDP reserves camera and gallery lines, but the mixer starts
            // video only after UpdateMediaDescriptions accepts the direction.
            let mut modalities = vec!["Audio".to_owned()];
            if camera_enabled {
                modalities.push("Video".to_owned());
            }
            // Join muted and open the RTP gate only after local capture has
            // produced its first sample. This keeps the server roster, local
            // hardware, and first transmitted packet in the same order.
            let join_muted = true;
            crate::startup_trace::meeting_event(
                "meeting_microphone_state",
                generation,
                operation,
                &format!(
                    "outcome=join_requested sequence={endpoint_state_sequence} requested_enabled={}",
                    !join_muted,
                ),
            );
            let join_body = meeting_protocol::join_body(
                &participant,
                &callbacks,
                &target,
                &offer.sdp,
                &media_leg,
                &modalities,
                endpoint_state_sequence,
                join_muted,
            );
            let join_response = trace_meeting_phase(
                generation,
                operation,
                "teams_join_request",
                client.post_json(endpoint, join_body),
            )
            .await?;
            let conversation = match meeting_protocol::conversation_from(&join_response) {
                Ok(joined) => {
                    let mut conversation = subscribed.clone().unwrap_or_else(|| joined.clone());
                    conversation.controller = joined.controller;
                    conversation.links.extend(joined.links);
                    conversation.chat_thread = joined.chat_thread.or(conversation.chat_thread);
                    if let Some(joined_roster) = joined.roster.as_ref() {
                        if let Some(roster) = conversation.roster.as_mut() {
                            // The join response can be a delta. Reduce it over
                            // the conversation subscription snapshot instead
                            // of dropping participants that were already
                            // present before this endpoint joined.
                            let _ = merge_roster_value(
                                roster,
                                joined_roster,
                                &participant.mri,
                                &mut participant_tombstones,
                            );
                        } else {
                            conversation.roster =
                                Some(meeting_protocol::canonicalize_roster(joined_roster));
                        }
                    }
                    conversation
                }
                Err(_) if subscribed.is_some() && join_response.is_null() => {
                    subscribed.clone().expect("subscribed conversation")
                }
                Err(error) => return Err(protocol_error(error)),
            };
            if target.direct_callee.is_some() {
                let url = meeting_protocol::echo_test_bot_add_url(&conversation.controller)
                    .map_err(protocol_error)?;
                let body = meeting_protocol::echo_test_bot_invitation_body(
                    &participant,
                    &callbacks,
                    target.thread_id.as_deref().ok_or_else(|| {
                        AppError::new("meeting_target", "A conversa do bot não foi encontrada.")
                    })?,
                );
                trace_meeting_phase(
                    generation,
                    operation,
                    "echo_test_bot_invitation",
                    client.post_json(&url, body),
                )
                .await?;
            }
            let apply_channel_parameters = meeting_protocol::media_control_link(&join_response)
                .or_else(|| {
                    conversation
                        .links
                        .iter()
                        .find(|(name, _)| {
                            name.eq_ignore_ascii_case("applyChannelParameters")
                                || name.eq_ignore_ascii_case("controlVideoStreaming")
                        })
                        .map(|(_, url)| url.clone())
                });
            if transfer_other_devices
                && let Ok(remove_url) = conversation.link("removeParticipant")
            {
                let remove_url = remove_url.to_owned();
                let remove_body =
                    meeting_protocol::remove_other_endpoints_body(&participant, &callbacks);
                let _ = trace_meeting_phase(
                    generation,
                    operation,
                    "transfer_remove_other_endpoints",
                    async {
                        if let Err(err) = client.post_json(&remove_url, remove_body).await {
                            eprintln!(
                                "[meeting-transfer] removeParticipant (other endpoints) warning: {err}"
                            );
                        }
                        Ok(())
                    },
                )
                .await;
            }
            Ok::<_, AppError>((
                audio_track,
                camera_track,
                screen_track,
                browser_offer,
                offer,
                conversation,
                target,
                apply_channel_parameters,
                meeting_protocol::update_media_descriptions_link(&join_response),
                meeting_protocol::reactions_disabled(&join_response),
            ))
        }
        .await;
        let (
            audio_track,
            camera_track,
            screen_track,
            browser_offer,
            offer,
            conversation,
            target,
            apply_channel_parameters,
            update_media_descriptions,
            join_reactions_disabled,
        ) = match setup {
            Ok(prepared) => prepared,
            Err(error) => {
                let _ = peer.close().await;
                if let Some(conversation) = subscribed
                    && let Ok(url) = conversation.link("leave")
                {
                    let leave = json!({
                        "participants": {"from": participant.wire()},
                        "conversationTransactionEnd": {"reason":"noError","code":0,"phrase":"ConversationEndNoModalityConnected"},
                        "callTransactionEnd": {"code":487,"subCode":0,"phrase":"CallEndReasonLocalUserInitiated"},
                    });
                    let _ = timeout(END_CALL_TIMEOUT, client.post_json(url, leave)).await;
                }
                return Err(error);
            }
        };

        // Media capture and playback use the native media engine. The video
        // tracks are reserved for the camera and screen-share capture ports.
        let computer_audio = audio_mode == "computer";
        let microphone_enabled = microphone_enabled && computer_audio;
        let roster = conversation
            .roster
            .as_ref()
            .map(meeting_protocol::canonicalize_roster)
            .unwrap_or_else(|| json!({"participants": {}}));
        let reactions_disabled = join_reactions_disabled
            .or_else(|| meeting_protocol::reactions_disabled(&roster))
            .or_else(|| {
                target
                    .meeting_data
                    .as_ref()
                    .and_then(meeting_protocol::reactions_disabled)
            })
            .unwrap_or(false);
        let main_video_mid = offer
            .lines
            .iter()
            .find(|line| line.role == meeting_sdp::LineRole::MainVideo)
            .and_then(|line| line.browser_mids.first())
            .cloned();

        let mut call = Self {
            auth,
            authz_cache: call_authz_cache,
            realtime,
            participant,
            callbacks,
            conversation,
            target,
            roster,
            media_status: MeetingMediaStatus::default(),
            captions_wanted: false,
            captions_command_sent: false,
            captions_command_pending: false,
            captions_stop_requested: false,
            captions_language: "en-US".to_owned(),
            recording_command: None,
            recording_command_pending: false,
            recording_command_sent: false,
            recorder_bot_add_pending: false,
            recorder_bot_add_requested: false,
            caption_sequence: 0,
            started_at: StdInstant::now(),
            participant_tombstones,
            reaction_feed: MeetingReactionFeed::default(),
            published_state_sequence: 0,
            own_hand_state_id: None,
            reactions_disabled,
            video_receive_plan: Vec::new(),
            audio_level_extension_id: None,
            apply_channel_parameters,
            update_media_descriptions,
            main_video_mid,
            media_description_request_id: 1,
            peer: Some(peer),
            offer: Some(offer),
            browser_offer,
            remote_h264_parameter_sets: Vec::new(),
            call_leg: None,
            keep_alive_deadline: None,
            keep_alive_period: Duration::from_secs(2700),
            join_deadline: Some(Instant::now() + JOIN_TIMEOUT),
            microphone_enabled,
            camera_enabled,
            computer_audio,
            camera_device_id,
            microphone_device_id,
            speaker_device_id,
            audio_track,
            camera_track,
            screen_track,
            camera_keyframe_requested: Arc::new(AtomicBool::new(false)),
            camera_max_bitrate_bps: Arc::new(AtomicU64::new(0)),
            camera_max_fs: Arc::new(AtomicU32::new(0)),
            endpoint_state_sequence,
            ended: false,
            end_for_all_requested: false,
        };
        if let Some(attachment) = incoming_attachment {
            let remote_sdp = attachment.offer_sdp.as_deref().unwrap_or_default();
            if let Some(offer) = call.offer.as_ref() {
                call.video_receive_plan =
                    meeting_sdp::remote_video_slots_from_answer(remote_sdp, offer)
                        .unwrap_or_default();
            }
            call.offer = None;
            call.remote_h264_parameter_sets = h264_parameter_sets(remote_sdp);
            call.audio_level_extension_id = meeting_sdp::audio_level_extension_id(remote_sdp);
            if let Some(peer) = call.peer.as_mut() {
                peer.set_audio_level_extension_id(call.audio_level_extension_id);
            }
            call.call_leg = attachment.links.call_leg_url;
            if call.call_leg.is_some() {
                call.keep_alive_deadline = Some(Instant::now() + call.keep_alive_period);
            }
        }
        call.ensure_roster_organizer();
        Ok(call)
    }
}
