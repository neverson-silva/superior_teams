use super::*;
use crate::ui::meeting::MeetingCompanionAction;

impl AppRoot {
    pub(super) fn handle_meeting(&mut self, action: MeetingViewAction, cx: &mut Context<Self>) {
        let _profile = crate::dev_profiling::profile_scope("ui.app.root.meeting.handle_meeting");
        match action {
            MeetingViewAction::Prejoin(MeetingPrejoinAction::SetWindowTopmost(enabled)) => {
                if let Some(handle) = self.meeting_prejoin_window {
                    let _ = handle.update(cx, |_, window, cx| {
                        WindowRole::MeetingPrejoin.set_topmost(window, enabled, cx);
                    });
                }
            }
            MeetingViewAction::Prejoin(MeetingPrejoinAction::Join {
                camera_enabled,
                microphone_enabled,
                audio_mode,
            }) => {
                self.begin_meeting_join(camera_enabled, microphone_enabled, audio_mode, cx);
            }
            MeetingViewAction::Prejoin(MeetingPrejoinAction::RetryCreate) => {
                self.retry_prejoin_meeting("prejoin_retry_button", cx);
            }
            MeetingViewAction::Prejoin(MeetingPrejoinAction::Cancel) => {
                let cancelled_attempt = self.meeting_join_controller.cancel();
                if let Some(attempt) = cancelled_attempt {
                    crate::application::meeting_join::trace(
                        "meeting_join_cancelled",
                        attempt,
                        "phase=cancelled source=window_close_or_cancel",
                    );
                }
                if matches!(
                    self.pending_meeting_action,
                    Some(
                        PendingMeetingAction::Prejoin
                            | PendingMeetingAction::JoinAfterCreate { .. }
                    )
                ) {
                    Pin::new(&mut self.backend).cancel_meeting_request();
                }
                if self.pending_meeting_join.take().is_some() {
                    Pin::new(&mut self.backend).leave_meeting();
                }
                self.meeting_camera_lease = None;
                self.meeting_audio_test_generation
                    .fetch_add(1, Ordering::AcqRel);
                Pin::new(&mut self.backend).stop_meeting_camera_preview();
                Pin::new(&mut self.backend).reset_meeting_video_effects();
                self.meeting.update(cx, |view, cx| {
                    view.set_prejoin_join_status(cx, false, String::new());
                    view.set_invite_on_join(false);
                    view.reset_effects(cx);
                });
                self.close_meeting_prejoin_window(cx);
            }
            MeetingViewAction::Prejoin(MeetingPrejoinAction::ToggleCamera(enabled)) => {
                self.meeting_camera_enabled = enabled;
                save_meeting_media_preferences(
                    self.meeting_camera_enabled,
                    self.meeting_microphone_enabled,
                );
                if enabled {
                    let prejoin = self.meeting.read_with(cx, |view, _| view.prejoin());
                    let camera_id = prejoin.read_with(cx, |view, _| {
                        view.camera_devices
                            .get(view.selected_camera)
                            .map(|device| device.id.clone())
                    });
                    let waiting_for_devices =
                        camera_id.as_deref().is_none_or(|id| id == "default-camera");
                    let camera_id = camera_id.filter(|id| id != "default-camera");
                    if waiting_for_devices {
                        self.refresh_prejoin_devices(cx);
                    }
                    Pin::new(&mut self.backend).start_meeting_camera_preview(camera_id);
                } else {
                    Pin::new(&mut self.backend).stop_meeting_camera_preview();
                }
            }
            MeetingViewAction::Prejoin(MeetingPrejoinAction::ToggleMicrophone(enabled)) => {
                self.meeting_microphone_enabled = enabled;
                save_meeting_media_preferences(
                    self.meeting_camera_enabled,
                    self.meeting_microphone_enabled,
                );
            }
            MeetingViewAction::Prejoin(MeetingPrejoinAction::SelectCamera(camera_id)) => {
                let prejoin = self.meeting.read_with(cx, |view, _| view.prejoin());
                let camera_on = prejoin.read_with(cx, |view, _| view.camera_on);
                if camera_on {
                    let camera_id = (camera_id != "default-camera").then_some(camera_id);
                    Pin::new(&mut self.backend).start_meeting_camera_preview(camera_id);
                }
            }
            MeetingViewAction::Prejoin(MeetingPrejoinAction::RefreshDevices) => {
                self.refresh_prejoin_devices(cx);
            }
            MeetingViewAction::Prejoin(MeetingPrejoinAction::RetryCamera) => {
                self.refresh_prejoin_devices(cx);
                let prejoin = self.meeting.read_with(cx, |view, _| view.prejoin());
                let (camera_on, camera_id) = prejoin.read_with(cx, |view, _| {
                    (
                        view.camera_on,
                        view.camera_devices
                            .get(view.selected_camera)
                            .map(|device| device.id.clone()),
                    )
                });
                if camera_on {
                    Pin::new(&mut self.backend).start_meeting_camera_preview(
                        camera_id.filter(|id| id != "default-camera"),
                    );
                }
            }
            MeetingViewAction::Prejoin(MeetingPrejoinAction::TestAudio(active)) => {
                let generation = self.meeting_audio_test_generation.clone();
                if !active {
                    generation.fetch_add(1, Ordering::AcqRel);
                } else {
                    let expected = generation.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
                    let prejoin = self.meeting.read_with(cx, |view, _| view.prejoin());
                    let (microphone_id, speaker_id) = prejoin.read_with(cx, |view, _| {
                        let microphone = view
                            .microphone_devices
                            .get(view.selected_microphone)
                            .map(|device| device.id.clone());
                        let speaker = view
                            .speaker_devices
                            .get(view.selected_speaker)
                            .map(|device| device.id.clone());
                        (microphone, speaker)
                    });
                    cx.spawn(
                        async move |root: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                            let task_generation = generation.clone();
                            let result = cx
                                .background_executor()
                                .spawn(async move {
                                    crate::infrastructure::local::media_devices::check_audio_devices(
                                        microphone_id.as_deref(),
                                        speaker_id.as_deref(),
                                        || task_generation.load(Ordering::Acquire) != expected,
                                    )
                                })
                                .await
                            .map_err(|error| error.to_string())
                            ;
                            if generation.load(Ordering::Acquire) != expected {
                                return;
                            }
                            let _ = root.update(&mut *cx, |root, cx| {
                                let prejoin = root.meeting.read_with(cx, |view, _| view.prejoin());
                                prejoin.update(cx, |view, cx| {
                                    view.audio_test_active = false;
                                    cx.notify();
                                });
                                if let Err(issue) = result {
                                    root.service_notice = Some(issue);
                                }
                            });
                        },
                    )
                    .detach();
                }
            }
            MeetingViewAction::Prejoin(MeetingPrejoinAction::SelectBackground(choice)) => {
                Pin::new(&mut self.backend).set_meeting_video_background(choice);
            }
            MeetingViewAction::Prejoin(MeetingPrejoinAction::LoadCustomBackground)
            | MeetingViewAction::Live(MeetingLiveAction::LoadCustomBackground) => {
                let paths_rx = cx.prompt_for_paths(gpui::PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some(tr(
                        self.locale,
                        "meeting.selectBackground",
                        "Select a background",
                    )),
                });
                cx.spawn(
                    async move |root: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                        if let Ok(Ok(Some(paths))) = paths_rx.await
                            && let Some(path) = paths.into_iter().next()
                        {
                            let _ = root.update(&mut *cx, |root, _| {
                                Pin::new(&mut root.backend)
                                    .set_meeting_custom_background_path(path);
                            });
                        }
                    },
                )
                .detach();
            }
            MeetingViewAction::Prejoin(MeetingPrejoinAction::SetCameraAdjustment {
                name,
                enabled,
            })
            | MeetingViewAction::Live(MeetingLiveAction::SetCameraAdjustment { name, enabled }) => {
                Pin::new(&mut self.backend).set_meeting_camera_adjustment(name, enabled);
            }
            MeetingViewAction::Prejoin(MeetingPrejoinAction::SetSoftFocusStrength(strength))
            | MeetingViewAction::Live(MeetingLiveAction::SetSoftFocusStrength(strength)) => {
                Pin::new(&mut self.backend).set_meeting_soft_focus_strength(strength);
            }
            MeetingViewAction::Prejoin(_) => {}
            MeetingViewAction::Live(MeetingLiveAction::Leave) => {
                if self.general_settings.confirm_leave_meeting {
                    self.confirm_leave_meeting(cx);
                } else {
                    Pin::new(&mut self.backend).leave_meeting();
                }
            }
            MeetingViewAction::Live(MeetingLiveAction::ToggleMicrophone(enabled)) => {
                Pin::new(&mut self.backend).set_meeting_microphone_enabled(enabled)
            }
            MeetingViewAction::Live(MeetingLiveAction::ToggleCamera(enabled)) => {
                Pin::new(&mut self.backend).set_meeting_camera_enabled(enabled)
            }
            MeetingViewAction::Live(MeetingLiveAction::SelectReaction(kind)) => {
                let skin_tone = match self.appearance_settings.emoji_skin_tone.catalog_index() {
                    1..=5 => Some(self.appearance_settings.emoji_skin_tone.catalog_index()),
                    _ => None,
                };
                if let Some(command) = self
                    .backend
                    .rust()
                    .meeting_call_commands
                    .lock()
                    .ok()
                    .and_then(|slot| slot.as_ref().cloned())
                {
                    let _ = command.send(
                        crate::application::meeting_call::MeetingCallCommand::SendReaction(
                            kind, skin_tone,
                        ),
                    );
                }
            }
            MeetingViewAction::Live(MeetingLiveAction::ShareScreen) => {
                let live = self.meeting.read_with(cx, |view, _| view.live());
                live.update(cx, |view, cx| {
                    view.begin_screen_source_picker();
                    cx.notify();
                });
                let live = live.downgrade();
                cx.spawn(async move |_, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move {
                            crate::application::meeting_call::discover_screen_share_sources()
                        })
                        .await;
                    let _ = live.update(cx, |view, cx| {
                        view.set_screen_source_picker_result(result);
                        cx.notify();
                    });
                })
                .detach();
            }
            MeetingViewAction::Live(MeetingLiveAction::StopScreenShare) => {
                Pin::new(&mut self.backend).stop_meeting_screen_share()
            }
            MeetingViewAction::Live(MeetingLiveAction::SearchInvitePeople(query)) => {
                let auth = self.backend.rust().auth.clone();
                let live = self
                    .meeting
                    .read_with(cx, |view, _| view.live())
                    .downgrade();
                cx.spawn(async move |_, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(250))
                        .await;
                    let query_is_current = live
                        .update(cx, |view, _| view.invite_search_is_current(&query))
                        .unwrap_or(false);
                    if !query_is_current {
                        return;
                    }
                    let query_for_search = query.clone();
                    let result = cx
                        .background_executor()
                        .spawn(async move {
                            crate::infrastructure::remote::teams::StartupData::new(auth)
                                .search_directory_people(&query_for_search)
                                .await
                                .map_err(|_| String::from("directory_search_failed"))
                        })
                        .await;
                    let _ = live.update(cx, |view, cx| {
                        view.set_invite_search_result(&query, result, cx);
                    });
                })
                .detach();
            }
            MeetingViewAction::Live(MeetingLiveAction::InviteParticipants(people)) => {
                let live = self
                    .meeting
                    .read_with(cx, |view, _| view.live())
                    .downgrade();
                let command = self
                    .backend
                    .rust()
                    .meeting_call_commands
                    .lock()
                    .ok()
                    .and_then(|slot| slot.as_ref().cloned());
                let Some(command) = command else {
                    let _ = live.update(cx, |view, cx| {
                        view.set_invite_submission_result(false, cx);
                    });
                    return;
                };
                let (reply, response) = tokio::sync::oneshot::channel();
                if command
                    .send(
                        crate::application::meeting_call::MeetingCallCommand::InviteParticipants(
                            people, reply,
                        ),
                    )
                    .is_err()
                {
                    let _ = live.update(cx, |view, cx| {
                        view.set_invite_submission_result(false, cx);
                    });
                    return;
                }
                let _ = live.update(cx, |view, cx| view.set_invite_submission_pending(cx));
                cx.spawn(async move |_, cx| {
                    let success = response.await.is_ok_and(|result| result.is_ok());
                    let _ = live.update(cx, |view, cx| {
                        view.set_invite_submission_result(success, cx);
                    });
                })
                .detach();
            }
            MeetingViewAction::Live(MeetingLiveAction::AdmitParticipant(participant_id)) => {
                let live = self
                    .meeting
                    .read_with(cx, |view, _| view.live())
                    .downgrade();
                let command = self
                    .backend
                    .rust()
                    .meeting_call_commands
                    .lock()
                    .ok()
                    .and_then(|slot| slot.as_ref().cloned());
                let Some(command) = command else {
                    let _ = live.update(cx, |view, cx| {
                        view.set_admission_submission_result(&participant_id, false, cx);
                    });
                    return;
                };
                let (reply, response) = tokio::sync::oneshot::channel();
                if command
                    .send(
                        crate::application::meeting_call::MeetingCallCommand::AdmitParticipant(
                            participant_id.clone(),
                            reply,
                        ),
                    )
                    .is_err()
                {
                    let _ = live.update(cx, |view, cx| {
                        view.set_admission_submission_result(&participant_id, false, cx);
                    });
                    return;
                }
                cx.spawn(async move |_, cx| {
                    let success = response.await.is_ok_and(|result| result.is_ok());
                    let _ = live.update(cx, |view, cx| {
                        view.set_admission_submission_result(&participant_id, success, cx);
                    });
                    if success {
                        cx.background_executor()
                            .timer(std::time::Duration::from_secs(15))
                            .await;
                        let _ = live.update(cx, |view, cx| {
                            view.expire_admission_submission(&participant_id, cx);
                        });
                    }
                })
                .detach();
            }
            MeetingViewAction::Live(MeetingLiveAction::DenyParticipant(participant_id)) => {
                let live = self
                    .meeting
                    .read_with(cx, |view, _| view.live())
                    .downgrade();
                let command = self
                    .backend
                    .rust()
                    .meeting_call_commands
                    .lock()
                    .ok()
                    .and_then(|slot| slot.as_ref().cloned());
                let Some(command) = command else {
                    let _ = live.update(cx, |view, cx| {
                        view.set_denial_submission_result(&participant_id, false, cx);
                    });
                    return;
                };
                let (reply, response) = tokio::sync::oneshot::channel();
                if command
                    .send(
                        crate::application::meeting_call::MeetingCallCommand::DenyParticipant(
                            participant_id.clone(),
                            reply,
                        ),
                    )
                    .is_err()
                {
                    let _ = live.update(cx, |view, cx| {
                        view.set_denial_submission_result(&participant_id, false, cx);
                    });
                    return;
                }
                cx.spawn(async move |_, cx| {
                    let success = response.await.is_ok_and(|result| result.is_ok());
                    let _ = live.update(cx, |view, cx| {
                        view.set_denial_submission_result(&participant_id, success, cx);
                    });
                    if success {
                        cx.background_executor()
                            .timer(std::time::Duration::from_secs(15))
                            .await;
                        let _ = live.update(cx, |view, cx| {
                            view.expire_denial_submission(&participant_id, cx);
                        });
                    }
                })
                .detach();
            }
            MeetingViewAction::Live(MeetingLiveAction::SelectScreenShareSource { id, kind }) => {
                Pin::new(&mut self.backend).start_meeting_screen_share(
                    crate::domain::media::ScreenShareSelection { id, kind },
                );
            }
            MeetingViewAction::Live(MeetingLiveAction::SetBackground(choice)) => {
                Pin::new(&mut self.backend).set_meeting_video_background(choice);
            }
            MeetingViewAction::Live(_) => {}
            MeetingViewAction::Companion(MeetingCompanionAction::SelectAddDevice) => {
                self.join_companion_meeting(false, cx);
            }
            MeetingViewAction::Companion(MeetingCompanionAction::SelectTransferDevice) => {
                self.join_companion_meeting(true, cx);
            }
            MeetingViewAction::Companion(MeetingCompanionAction::Cancel) => {
                if self.pending_meeting_join.take().is_some() {
                    Pin::new(&mut self.backend).leave_meeting();
                }
                self.meeting.update(cx, |view, cx| {
                    view.set_companion_join_status(cx, false, String::new());
                });
                self.close_meeting_prejoin_window(cx);
            }
        }
    }

    fn confirm_leave_meeting(&mut self, cx: &mut Context<Self>) {
        let Some(handle) = self.live_meeting_window else {
            return;
        };
        let prompt = handle.update(cx, |_, window, cx| {
            window.prompt(
                gpui::PromptLevel::Warning,
                &tr(
                    self.locale,
                    "meeting.leaveConfirmTitle",
                    "Leave this meeting?",
                ),
                Some(&tr(
                    self.locale,
                    "meeting.leaveConfirmBody",
                    "You can stay in the meeting or leave now.",
                )),
                &[
                    gpui::PromptButton::cancel(tr(
                        self.locale,
                        "meeting.continueInMeeting",
                        "Stay in meeting",
                    )),
                    gpui::PromptButton::ok(tr(self.locale, "meeting.leave", "Leave meeting")),
                ],
                cx,
            )
        });
        let Ok(answer) = prompt else {
            return;
        };
        let root = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            if answer.await == Ok(1) {
                let _ = root.update(cx, |root, cx| {
                    Pin::new(&mut root.backend).leave_meeting();
                });
            }
        })
        .detach();
    }

    pub(super) fn complete_meeting_with_feedback(&mut self, cx: &mut Context<Self>) {
        let test_call = self.settings_test_call_active;
        self.meeting_call_was_connected = false;
        self.meeting_join_controller.finish();
        self.meeting_camera_lease = None;
        Pin::new(&mut self.backend).reset_meeting_video_effects();
        if let Err(error) =
            super::settings::apply_device_media_effects(&self.backend, &self.device_settings)
        {
            eprintln!("[settings] could not restore device effects after call: {error}");
        }
        self.meeting.update(cx, |view, cx| {
            view.reset_effects(cx);
            view.show_prejoin(cx);
        });
        self.cancel_window_open(WindowRole::LiveMeeting);
        if let Some(window) = self.live_meeting_window.take() {
            // The meeting window owns AppRoot; updating it inline here can
            // re-lease the root while backend synchronization is still
            // updating it. Defer native teardown until this effect cycle ends.
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, _| {
                    WindowRole::release_native_window(window);
                    window.remove_window();
                });
            });
        }
        if test_call {
            self.settings_test_call_active = false;
            let feedback = if self.settings_test_call_bot_connected {
                tr_args(
                    self.locale,
                    "settings.devices.reportSuccess",
                    "Chamada com Test Call Bot concluída. Microfone: {microphone}; alto-falante: {speaker}. A chamada usou o pipeline nativo de áudio; confirme se ouviu a reprodução. Câmera: não incluída neste teste.",
                    [
                        ("microphone", self.settings_test_call_microphone.as_str()),
                        ("speaker", self.settings_test_call_speaker.as_str()),
                    ],
                )
                .to_string()
            } else {
                tr_args(
                    self.locale,
                    "settings.devices.reportIncomplete",
                    "A chamada terminou antes de confirmar a conexão do bot. Microfone: {microphone}; alto-falante: {speaker}. Gravação e reprodução não confirmadas.",
                    [
                        ("microphone", self.settings_test_call_microphone.as_str()),
                        ("speaker", self.settings_test_call_speaker.as_str()),
                    ],
                )
                .to_string()
            };
            self.settings_test_call_bot_connected = false;
            self.settings.update(cx, |view, cx| {
                view.set_device_test_call_feedback(false, feedback, cx);
            });
        } else {
            self.open_meeting_feedback_window(cx);
        }
    }

    fn join_companion_meeting(&mut self, transfer_other_devices: bool, cx: &mut Context<Self>) {
        let _profile =
            crate::dev_profiling::profile_scope("ui.app.root.meeting.join_companion_meeting");
        if self.pending_meeting_join.is_some() {
            return;
        }
        let (mode, camera_enabled, microphone_enabled) = if transfer_other_devices {
            (
                "computer",
                self.meeting_camera_enabled,
                self.meeting_microphone_enabled,
            )
        } else {
            ("none", false, false)
        };
        let prejoin = self.meeting.read_with(cx, |view, _| view.prejoin());
        let (camera_id, microphone_id, speaker_id) = if transfer_other_devices {
            prejoin.read_with(cx, |view, _| {
                let camera = view
                    .camera_devices
                    .get(view.selected_camera)
                    .map(|device| device.id.clone());
                let microphone = view
                    .microphone_devices
                    .get(view.selected_microphone)
                    .map(|device| device.id.clone());
                let speaker = view
                    .speaker_devices
                    .get(view.selected_speaker)
                    .map(|device| device.id.clone());
                (camera, microphone, speaker)
            })
        } else {
            (None, None, None)
        };
        self.meeting.update(cx, |view, cx| {
            view.set_companion_join_status(cx, true, String::new());
        });
        let request_id = uuid::Uuid::new_v4().to_string();
        self.pending_meeting_join = Some(request_id.clone());
        Pin::new(&mut self.backend).join_meeting(
            self.meeting_join_url.clone(),
            self.meeting_data_json.clone(),
            mode.into(),
            camera_enabled,
            camera_id,
            microphone_enabled,
            microphone_id,
            speaker_id,
            transfer_other_devices,
            request_id,
        );
    }

    fn begin_meeting_join(
        &mut self,
        camera_enabled: bool,
        microphone_enabled: bool,
        audio_mode: AudioMode,
        cx: &mut Context<Self>,
    ) {
        if self.pending_meeting_join.is_some() || self.pending_meeting_action.is_some() {
            return;
        }

        let (config, invite_on_join) = self.meeting.read_with(cx, |view, cx| {
            let prejoin = view.prejoin();
            let invite_on_join = view.invite_on_join();
            let config = prejoin.read_with(cx, |prejoin, _| {
                let target = if prejoin.create_on_join && prejoin.join_url.trim().is_empty() {
                    crate::application::meeting_join::JoinTarget::CreateInstant
                } else {
                    crate::application::meeting_join::JoinTarget::Existing
                };
                crate::application::meeting_join::JoinConfiguration {
                    target,
                    meeting_title: prejoin.meeting_title.clone(),
                    join_url: prejoin.join_url.clone(),
                    meeting_data_json: self.meeting_data_json.clone(),
                    camera_enabled,
                    camera_device_id: crate::application::meeting_join::normalize_device_id(
                        prejoin
                            .camera_devices
                            .get(prejoin.selected_camera)
                            .map(|device| device.id.clone())
                            .or_else(|| self.device_settings.camera_id.clone()),
                    ),
                    microphone_enabled,
                    microphone_device_id: crate::application::meeting_join::normalize_device_id(
                        prejoin
                            .microphone_devices
                            .get(prejoin.selected_microphone)
                            .map(|device| device.id.clone())
                            .or_else(|| self.device_settings.microphone_id.clone()),
                    ),
                    speaker_device_id: crate::application::meeting_join::normalize_device_id(
                        prejoin
                            .speaker_devices
                            .get(prejoin.selected_speaker)
                            .map(|device| device.id.clone())
                            .or_else(|| self.device_settings.speaker_id.clone()),
                    ),
                    audio_mode: match audio_mode {
                        AudioMode::Computer => {
                            crate::application::meeting_join::JoinAudioMode::Computer
                        }
                        AudioMode::None => crate::application::meeting_join::JoinAudioMode::None,
                        AudioMode::Phone => crate::application::meeting_join::JoinAudioMode::Phone,
                    },
                    background_choice: prejoin.background_choice.clone(),
                    invite_on_join: invite_on_join
                        || target == crate::application::meeting_join::JoinTarget::CreateInstant,
                    account_display_name: prejoin.authenticated_user_name.clone(),
                }
            });
            (config, invite_on_join)
        });
        self.begin_meeting_join_with_config(config, invite_on_join, cx);
    }

    pub(super) fn begin_meeting_join_with_config(
        &mut self,
        config: crate::application::meeting_join::JoinConfiguration,
        invite_on_join: bool,
        cx: &mut Context<Self>,
    ) {
        if self.pending_meeting_join.is_some() || self.pending_meeting_action.is_some() {
            return;
        }
        let clicked_at = std::time::Instant::now();
        let attempt = crate::application::meeting_join::next_attempt_id();
        let camera_enabled = config.camera_enabled;
        let microphone_enabled = config.microphone_enabled;
        let title = config.meeting_title.clone();
        let camera_id = config.camera_device_id.clone();
        let invite_on_join = config.invite_on_join || invite_on_join;
        if self
            .meeting_join_controller
            .begin(attempt, clicked_at, config)
            .is_err()
        {
            return;
        }
        self.meeting_camera_lease = if camera_enabled {
            crate::infrastructure::local::camera_capture_hub::hold(camera_id.as_deref())
        } else {
            None
        };
        self.meeting_audio_test_generation
            .fetch_add(1, Ordering::AcqRel);
        self.meeting.update(cx, |view, cx| {
            view.set_invite_on_join(invite_on_join);
            view.show_connecting(cx);
        });
        Pin::new(&mut self.backend).stop_meeting_camera_preview();
        let titlebar = self.meeting_prejoin_title(&title);
        crate::application::meeting_join::trace(
            "meeting_join_connecting_entered",
            attempt,
            &format!(
                "phase=connecting_entered camera_enabled={} microphone_enabled={}",
                camera_enabled, microphone_enabled
            ),
        );

        let weak_root = cx.weak_entity();
        let scheduled = self.meeting_prejoin_window.is_some_and(|window| {
            window
                .update(cx, move |_, window, _| {
                    window.set_window_title(&titlebar);
                    // GPUI drains frame callbacks before drawing. Invalidate
                    // in the first callback and release the attempt on the
                    // following frame, after the Connecting scene was submitted.
                    window.on_next_frame(move |window, _| {
                        window.refresh();
                        window.on_next_frame(move |_, app| {
                            let _ = weak_root.update(app, |root, cx| {
                                root.start_join_after_connecting_frame(attempt, cx);
                            });
                        });
                    });
                })
                .is_ok()
        });
        if !scheduled {
            self.fail_meeting_join(attempt, crate::errors::ui_issue_json("meeting_request"), cx);
        }
    }

    fn start_join_after_connecting_frame(
        &mut self,
        attempt: crate::application::meeting_join::JoinAttemptId,
        cx: &mut Context<Self>,
    ) {
        let Some(step) = self.meeting_join_controller.frame_presented(attempt) else {
            return;
        };
        let elapsed_us = self.join_elapsed_us(attempt);
        crate::application::meeting_join::trace(
            "meeting_join_connecting_frame_presented",
            attempt,
            &format!("phase=first_frame_presented elapsed_us={elapsed_us}"),
        );
        self.dispatch_join_step(attempt, step, cx);
    }

    pub(super) fn dispatch_join_step(
        &mut self,
        attempt: crate::application::meeting_join::JoinAttemptId,
        step: crate::application::meeting_join::JoinStep,
        _cx: &mut Context<Self>,
    ) {
        use crate::application::meeting_join::JoinStep;

        if !self.meeting_join_controller.is_current(attempt) {
            return;
        }
        match step {
            JoinStep::CreateMeeting { title } => {
                let request_id = uuid::Uuid::new_v4().to_string();
                let operation = format!(
                    "meeting-create-{}",
                    crate::startup_trace::short_hash(&request_id)
                );
                crate::application::meeting_join::trace(
                    "meeting_join_remote_dispatched",
                    attempt,
                    &format!(
                        "phase=create dispatched_after_frame_us={}",
                        self.join_elapsed_us(attempt)
                    ),
                );
                crate::startup_trace::meeting_event(
                    "prejoin_flow",
                    attempt,
                    &operation,
                    "phase=connecting_frame_presented outcome=creating_instant_meeting",
                );
                self.pending_meeting_action =
                    Some(PendingMeetingAction::JoinAfterCreate { attempt });
                Pin::new(&mut self.backend).create_instant_meeting(title, request_id);
            }
            JoinStep::JoinMeeting {
                join_url,
                meeting_data_json,
            } => {
                let Some(config) = self
                    .meeting_join_controller
                    .active()
                    .filter(|session| session.attempt == attempt)
                    .map(|session| session.config().as_ref().clone())
                else {
                    return;
                };
                let request_id = uuid::Uuid::new_v4().to_string();
                if !self
                    .meeting_join_controller
                    .join_dispatched(attempt, request_id.clone())
                {
                    return;
                }
                crate::application::meeting_join::trace(
                    "meeting_join_remote_dispatched",
                    attempt,
                    &format!(
                        "phase=join dispatched_after_frame_us={}",
                        self.join_elapsed_us(attempt)
                    ),
                );
                self.pending_meeting_join = Some(request_id.clone());
                Pin::new(&mut self.backend).join_meeting(
                    join_url,
                    meeting_data_json,
                    config.audio_mode.backend_mode().into(),
                    config.camera_enabled,
                    config.camera_device_id,
                    config.microphone_enabled,
                    config.microphone_device_id,
                    config.speaker_device_id,
                    false,
                    request_id,
                );
            }
        }
    }

    pub(super) fn fail_meeting_join(
        &mut self,
        attempt: crate::application::meeting_join::JoinAttemptId,
        issue: String,
        cx: &mut Context<Self>,
    ) {
        if !self.meeting_join_controller.fail(attempt) {
            return;
        }
        if self.settings_test_call_active {
            self.settings_test_call_active = false;
            let feedback = tr(
                self.locale,
                "settings.devices.callFailed",
                "A chamada de teste não chegou a conectar ao Test Call Bot. Nenhuma gravação ou reprodução foi confirmada.",
            )
            .to_string();
            self.settings.update(cx, |view, cx| {
                view.set_device_test_call_feedback(false, feedback, cx);
            });
        }
        if matches!(
            self.pending_meeting_action,
            Some(PendingMeetingAction::JoinAfterCreate { attempt: pending }) if pending == attempt
        ) {
            self.pending_meeting_action = None;
        }
        self.pending_meeting_join = None;
        self.meeting_camera_lease = None;
        crate::application::meeting_join::trace(
            "meeting_join_failed",
            attempt,
            &format!("phase=failed elapsed_us={}", self.join_elapsed_us(attempt)),
        );
        self.meeting.update(cx, |view, cx| {
            view.set_prejoin_join_status(cx, false, issue);
            view.show_prejoin(cx);
        });
        self.resume_prejoin_camera(cx);
    }

    fn join_elapsed_us(&self, attempt: crate::application::meeting_join::JoinAttemptId) -> u128 {
        self.meeting_join_controller
            .active()
            .filter(|session| session.attempt == attempt)
            .and_then(|session| {
                session
                    .timeline()
                    .at(crate::application::meeting_join::Milestone::ButtonClicked)
            })
            .map(|clicked| {
                std::time::Instant::now()
                    .saturating_duration_since(clicked)
                    .as_micros()
            })
            .unwrap_or_default()
    }

    pub(super) fn refresh_prejoin_devices(&mut self, cx: &mut Context<Self>) {
        let _profile =
            crate::dev_profiling::profile_scope("ui.app.root.meeting.refresh_prejoin_devices");
        self.prejoin_devices_generation = self.prejoin_devices_generation.wrapping_add(1);
        let expected = self.prejoin_devices_generation;
        cx.spawn(
            async move |root: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                let devices = cx
                    .background_executor()
                    .spawn(async move {
                        let mut camera_devices =
                            crate::infrastructure::local::media_devices::discover_cameras()
                                .unwrap_or_default();
                        camera_devices.sort_by_key(|device| !device.is_default);
                        let cameras = camera_devices
                            .into_iter()
                            .map(|device| MediaDevice {
                                id: device.id,
                                description: device.name,
                            })
                            .collect::<Vec<_>>();
                        let (mut microphone_devices, mut speaker_devices) =
                            crate::infrastructure::local::media_devices::discover_audio_devices()
                                .unwrap_or_default();
                        microphone_devices.sort_by_key(|device| !device.is_default);
                        speaker_devices.sort_by_key(|device| !device.is_default);
                        let microphones = microphone_devices
                            .into_iter()
                            .map(|device| MediaDevice {
                                id: device.id,
                                description: device.name,
                            })
                            .collect::<Vec<_>>();
                        let speakers = speaker_devices
                            .into_iter()
                            .map(|device| MediaDevice {
                                id: device.id,
                                description: device.name,
                            })
                            .collect::<Vec<_>>();
                        (cameras, microphones, speakers)
                    })
                    .await;
                let _ = root.update(&mut *cx, |root, cx| {
                    if root.prejoin_devices_generation != expected {
                        return;
                    }
                    let (cameras, microphones, speakers) = devices;
                    let preferred = root.device_settings.clone();
                    root.meeting.update(cx, |view, cx| {
                        view.set_prejoin_devices(cx, cameras, microphones, speakers);
                        view.set_prejoin_device_preferences(
                            cx,
                            preferred.camera_id,
                            preferred.microphone_id,
                            preferred.speaker_id,
                        );
                    });
                });
            },
        )
        .detach();
    }

    pub(super) fn meeting_prejoin_title(&self, meeting_title: &str) -> String {
        format!(
            "{} | {}",
            tr(self.locale, "meeting.windowTitle", "Ingresso na reunião"),
            meeting_title
        )
    }

    pub(super) fn restore_meeting_prejoin(&mut self, cx: &mut Context<Self>) -> bool {
        let _profile =
            crate::dev_profiling::profile_scope("ui.app.root.meeting.restore_meeting_prejoin");
        if let Some(window) = self.meeting_prejoin_window {
            if window
                .update(cx, |_, window, _| {
                    if !matches!(WindowRole::set_native_visible(window, true), Ok(true)) {
                        window.activate_window();
                    }
                })
                .is_ok()
            {
                return true;
            }
            self.meeting_prejoin_window = None;
        }
        self.is_opening_window(WindowRole::MeetingPrejoin)
    }

    pub(super) fn open_meeting_prejoin_window(&mut self, cx: &mut Context<Self>) {
        let _profile =
            crate::dev_profiling::profile_scope("ui.app.root.meeting.open_meeting_prejoin_window");
        let prejoin = self.meeting.read_with(cx, |view, _| view.prejoin());
        let title = prejoin.read_with(cx, |view, _| {
            self.meeting_prejoin_title(&view.meeting_title)
        });
        self.refresh_prejoin_devices(cx);
        self.meeting.update(cx, |view, cx| view.show_prejoin(cx));
        let view = self.meeting.clone();

        let display_id = self.main_window_display_id;
        let restore_bounds = Bounds::centered(display_id, size(px(1120.), px(728.)), cx);
        let is_builtin_display =
            crate::ui::windowing::is_builtin_display(display_id).unwrap_or(false);
        let window_bounds = prejoin_window_bounds(is_builtin_display, restore_bounds);
        let mut policy = WindowChromePolicy::current();
        // The visible title is set from the localized meeting title below.
        policy.window_title = "Superior Teams";
        let mut options = WindowOptions {
            display_id,
            window_bounds: Some(window_bounds),
            window_min_size: Some(size(px(820.), px(620.))),
            is_movable: true,
            is_resizable: true,
            is_minimizable: true,
            ..Default::default()
        };
        options.app_owns_titlebar_drag = cfg!(target_os = "macos") || cfg!(target_os = "linux");
        WindowRole::MeetingPrejoin.configure_options(&mut options);
        policy.configure_window_options(&mut options);
        if let Some(titlebar) = options.titlebar.as_mut() {
            titlebar.title = Some(SharedString::from(title.clone()));
        }
        let close_sender = self.intent_sender.clone();
        let owner = self.main_window.map(Into::into);
        self.open_tracked_window(
            WindowOpenKey::Role(WindowRole::MeetingPrejoin),
            options,
            move |window, cx| {
                WindowRole::MeetingPrejoin.configure_native(window, owner, cx);
                #[cfg(target_os = "macos")]
                crate::ui::windowing::position_meeting_titlebar_traffic_lights(window);
                window.set_window_title(&title);
                window.on_window_should_close(cx, move |_, _| {
                    let _ = close_sender.send(AppIntent::Meeting(MeetingViewAction::Prejoin(
                        MeetingPrejoinAction::Cancel,
                    )));
                    // Root dispatch removes the dialog after its cancel intent,
                    // then restores every native window blocked by modality.
                    false
                });
                view
            },
            |root, handle, _| root.meeting_prejoin_window = handle,
            cx,
        );
        let (camera_on, camera_id) = prejoin.read_with(cx, |view, _| {
            (
                view.camera_on,
                view.camera_devices
                    .get(view.selected_camera)
                    .map(|device| device.id.clone())
                    .filter(|id| id != "default-camera"),
            )
        });
        if camera_on {
            Pin::new(&mut self.backend).start_meeting_camera_preview(camera_id);
        }
    }

    pub(super) fn open_companion_selection_window(
        &mut self,
        call: &crate::application::other_device_call::OtherDeviceCall,
        cx: &mut Context<Self>,
    ) {
        let join_url = crate::application::other_device_call::join_url_for_other_device_call(call)
            .unwrap_or_default();
        let meeting_data_json =
            crate::application::other_device_call::meeting_data_json_for_other_device_call(call);
        let display_title = if call.title.trim().is_empty() {
            tr(self.locale, "meeting.teamsMeetingTitle", "Reunião do Teams").to_string()
        } else {
            call.title.trim().to_owned()
        };
        self.meeting_join_url = join_url.clone();
        self.meeting_data_json = meeting_data_json;
        self.meeting.update(cx, |view, cx| {
            view.set_prejoin_data(cx, display_title.clone(), join_url.clone());
            view.set_prejoin_create_on_join(cx, false);
            view.set_companion_data(cx, display_title.clone(), call.is_meeting);
            view.show_companion_selection(cx);
        });
        let window_title = self.meeting_prejoin_title(&display_title);
        let view = self.meeting.clone();

        let display_id = self.main_window_display_id;
        let restore_bounds = Bounds::centered(display_id, size(px(1120.), px(728.)), cx);
        let is_builtin_display =
            crate::ui::windowing::is_builtin_display(display_id).unwrap_or(false);
        let window_bounds = prejoin_window_bounds(is_builtin_display, restore_bounds);
        let mut policy = WindowChromePolicy::current();
        // The visible title is set from the localized meeting title below.
        policy.window_title = "Superior Teams";
        let mut options = WindowOptions {
            display_id,
            window_bounds: Some(window_bounds),
            window_min_size: Some(size(px(820.), px(620.))),
            is_movable: true,
            is_resizable: true,
            is_minimizable: true,
            ..Default::default()
        };
        options.app_owns_titlebar_drag = cfg!(target_os = "macos") || cfg!(target_os = "linux");
        WindowRole::MeetingPrejoin.configure_options(&mut options);
        policy.configure_window_options(&mut options);
        if let Some(titlebar) = options.titlebar.as_mut() {
            titlebar.title = Some(SharedString::from(window_title.clone()));
        }
        let close_sender = self.intent_sender.clone();
        let owner = self.main_window.map(Into::into);
        self.open_tracked_window(
            WindowOpenKey::Role(WindowRole::MeetingPrejoin),
            options,
            move |window, cx| {
                WindowRole::MeetingPrejoin.configure_native(window, owner, cx);
                #[cfg(target_os = "macos")]
                crate::ui::windowing::position_meeting_titlebar_traffic_lights(window);
                window.set_window_title(&window_title);
                window.on_window_should_close(cx, move |_, _| {
                    let _ = close_sender.send(AppIntent::Meeting(MeetingViewAction::Companion(
                        MeetingCompanionAction::Cancel,
                    )));
                    false
                });
                view
            },
            |root, handle, _| root.meeting_prejoin_window = handle,
            cx,
        );
    }

    pub(super) fn close_meeting_prejoin_window(&mut self, cx: &mut Context<Self>) {
        if matches!(
            self.pending_meeting_action,
            Some(PendingMeetingAction::Prejoin | PendingMeetingAction::JoinAfterCreate { .. })
        ) {
            self.pending_meeting_action = None;
        }
        self.cancel_window_open(WindowRole::MeetingPrejoin);
        if let Some(window) = self.meeting_prejoin_window.take() {
            let _ = window.update(cx, |_, window, _| {
                WindowRole::release_native_window(window);
                window.remove_window();
            });
        }
    }

    pub(super) fn finish_meeting_prejoin(&mut self, cx: &mut Context<Self>) {
        // Releasing the warm capture lease is safe now: the active meeting
        // video worker has attached its own subscriber before reporting
        // `connected`.
        self.meeting_camera_lease = None;
        self.close_meeting_prejoin_window(cx);
        if let Some(main_window) = self.main_window {
            // Close the modal prejoin before opening live so the new window
            // cannot inherit the disposed dialog as its parent on Linux.
            cx.defer(move |cx| {
                let _ = main_window.update(cx, |root, window, cx| {
                    window.activate_window();
                    root.open_live_meeting_window(cx);
                });
            });
        } else {
            self.open_live_meeting_window(cx);
        }
    }

    pub(super) fn resume_prejoin_camera(&mut self, cx: &mut Context<Self>) {
        let prejoin = self.meeting.read_with(cx, |view, _| view.prejoin());
        let (enabled, device) = prejoin.read_with(cx, |view, _| {
            (
                view.camera_on,
                view.camera_devices
                    .get(view.selected_camera)
                    .map(|device| device.id.clone())
                    .filter(|id| id != "default-camera"),
            )
        });
        if enabled {
            Pin::new(&mut self.backend).start_meeting_camera_preview(device);
        }
    }

    pub(super) fn open_live_meeting_window(&mut self, cx: &mut Context<Self>) {
        let _profile =
            crate::dev_profiling::profile_scope("ui.app.root.meeting.open_live_meeting_window");
        let live = self.meeting.read_with(cx, |view, _| view.live());
        let title = live.read_with(cx, |view, _| view.meeting_title.clone());
        let view = self.meeting.clone();
        if let Some(window) = self.live_meeting_window {
            if window
                .update(cx, |_, window, _| {
                    window.set_window_title(&title);
                    window.activate_window();
                })
                .is_ok()
            {
                return;
            }
            self.live_meeting_window = None;
        }

        let bounds = WindowBounds::Windowed(Bounds::centered(None, size(px(1180.), px(780.)), cx));
        let mut policy = WindowChromePolicy::current();
        // The visible title is set from the meeting title below.
        policy.window_title = "Superior Teams";
        let mut options = WindowOptions {
            window_bounds: Some(bounds),
            window_min_size: Some(size(px(860.), px(620.))),
            ..Default::default()
        };
        WindowRole::LiveMeeting.configure_options(&mut options);
        policy.configure_window_options(&mut options);
        if let Some(titlebar) = options.titlebar.as_mut() {
            titlebar.title = Some(SharedString::from(title.clone()));
        }
        let close_sender = self.intent_sender.clone();
        let owner = self.main_window.map(Into::into);
        self.open_tracked_window(
            WindowOpenKey::Role(WindowRole::LiveMeeting),
            options,
            move |window, cx| {
                WindowRole::LiveMeeting.configure_native(window, owner, cx);
                window.set_window_title(&title);
                #[cfg(target_os = "macos")]
                crate::ui::windowing::position_meeting_titlebar_traffic_lights(window);
                window.on_window_should_close(cx, move |_, _| {
                    let _ = close_sender.send(AppIntent::Meeting(MeetingViewAction::Live(
                        MeetingLiveAction::Leave,
                    )));
                    // Keep the call window and its native relationship alive
                    // while the backend tears down the media and signaling
                    // session. The terminal call state removes it afterward.
                    false
                });
                view
            },
            |root, handle, _| root.live_meeting_window = handle,
            cx,
        );
    }
}

fn prejoin_window_bounds(
    is_builtin_display: bool,
    restored_bounds: Bounds<gpui::Pixels>,
) -> WindowBounds {
    if is_builtin_display {
        WindowBounds::Maximized(restored_bounds)
    } else {
        WindowBounds::Windowed(restored_bounds)
    }
}

#[cfg(test)]
mod tests {
    use super::prejoin_window_bounds;
    use gpui::{Bounds, WindowBounds, point, px, size};

    #[test]
    fn prejoin_maximizes_on_built_in_display_and_restores_on_external() {
        let restored = Bounds::new(point(px(0.), px(0.)), size(px(1120.), px(728.)));

        assert!(matches!(
            prejoin_window_bounds(true, restored),
            WindowBounds::Maximized(_)
        ));
        assert!(matches!(
            prejoin_window_bounds(false, restored),
            WindowBounds::Windowed(_)
        ));
    }
}
