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
                    self.leave_meeting_optimistically(cx);
                }
            }
            MeetingViewAction::Live(MeetingLiveAction::EndForAll) => {
                if self.general_settings.confirm_leave_meeting {
                    self.confirm_end_meeting_for_all(cx);
                } else {
                    self.end_meeting_for_all_optimistically(cx);
                }
            }
            MeetingViewAction::Live(MeetingLiveAction::ToggleMicrophone(enabled)) => {
                Pin::new(&mut self.backend).set_meeting_microphone_enabled(enabled)
            }
            MeetingViewAction::Live(MeetingLiveAction::ToggleCamera(enabled)) => {
                Pin::new(&mut self.backend).set_meeting_camera_enabled(enabled)
            }
            MeetingViewAction::Live(MeetingLiveAction::SetVideoFocus(participant_id)) => {
                if let Some(command) = self
                    .backend
                    .rust()
                    .meeting_call_commands
                    .lock()
                    .ok()
                    .and_then(|slot| slot.as_ref().cloned())
                {
                    let _ = command.send(
                        crate::application::meeting_call::MeetingCallCommand::SetVideoFocus(
                            participant_id,
                        ),
                    );
                }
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
            MeetingViewAction::Live(MeetingLiveAction::SetHand(raised)) => {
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
                        crate::application::meeting_call::MeetingCallCommand::SetHand(
                            raised, skin_tone,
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
                let runtime = crate::app_backend::runtime_handle().clone();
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
                    let result = super::await_tokio_task(runtime.spawn(async move {
                        crate::infrastructure::remote::teams::StartupData::new(auth)
                            .search_directory_people(&query_for_search)
                            .await
                            .map_err(|_| String::from("directory_search_failed"))
                    }))
                    .await
                    .unwrap_or_else(|_| Err(String::from("directory_search_failed")));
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
            MeetingViewAction::Live(MeetingLiveAction::AdmitAll) => {
                let command = self
                    .backend
                    .rust()
                    .meeting_call_commands
                    .lock()
                    .ok()
                    .and_then(|slot| slot.as_ref().cloned());
                let Some(command) = command else {
                    self.service_notice = Some(
                        tr(
                            self.locale,
                            "meeting.admitAllFailed",
                            "Não foi possível admitir todos os participantes aguardando.",
                        )
                        .to_string(),
                    );
                    return;
                };
                let (reply, response) = tokio::sync::oneshot::channel();
                if command
                    .send(crate::application::meeting_call::MeetingCallCommand::AdmitAll(reply))
                    .is_err()
                {
                    self.service_notice = Some(
                        tr(
                            self.locale,
                            "meeting.admitAllFailed",
                            "Não foi possível admitir todos os participantes aguardando.",
                        )
                        .to_string(),
                    );
                    return;
                }
                cx.spawn(
                    async move |root: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                        if !response.await.is_ok_and(|result| result.is_ok()) {
                            let _ = root.update(cx, |root, cx| {
                                root.service_notice = Some(
                                tr(
                                    root.locale,
                                    "meeting.admitAllFailed",
                                    "Não foi possível admitir todos os participantes aguardando.",
                                )
                                .to_string(),
                            );
                                cx.notify();
                            });
                        }
                    },
                )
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
            MeetingViewAction::Live(MeetingLiveAction::MuteParticipant(participant_id)) => {
                let command = self
                    .backend
                    .rust()
                    .meeting_call_commands
                    .lock()
                    .ok()
                    .and_then(|slot| slot.as_ref().cloned());
                let Some(command) = command else {
                    self.service_notice = Some(
                        tr(
                            self.locale,
                            "meeting.organizerActionFailed",
                            "Não foi possível executar o controle de participantes.",
                        )
                        .to_string(),
                    );
                    return;
                };
                let (reply, response) = tokio::sync::oneshot::channel();
                if command
                    .send(
                        crate::application::meeting_call::MeetingCallCommand::MuteParticipant(
                            participant_id,
                            reply,
                        ),
                    )
                    .is_err()
                {
                    self.service_notice = Some(
                        tr(
                            self.locale,
                            "meeting.organizerActionFailed",
                            "Não foi possível executar o controle de participantes.",
                        )
                        .to_string(),
                    );
                    return;
                }
                cx.spawn(
                    async move |root: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                        if !response.await.is_ok_and(|result| result.is_ok()) {
                            let _ = root.update(cx, |root, cx| {
                                root.service_notice = Some(
                                    tr(
                                        root.locale,
                                        "meeting.organizerActionFailed",
                                        "Não foi possível executar o controle de participantes.",
                                    )
                                    .to_string(),
                                );
                                cx.notify();
                            });
                        }
                    },
                )
                .detach();
            }
            MeetingViewAction::Live(MeetingLiveAction::MuteAll) => {
                let command = self
                    .backend
                    .rust()
                    .meeting_call_commands
                    .lock()
                    .ok()
                    .and_then(|slot| slot.as_ref().cloned());
                let Some(command) = command else {
                    self.service_notice = Some(
                        tr(
                            self.locale,
                            "meeting.organizerActionFailed",
                            "Não foi possível executar o controle de participantes.",
                        )
                        .to_string(),
                    );
                    return;
                };
                let (reply, response) = tokio::sync::oneshot::channel();
                if command
                    .send(crate::application::meeting_call::MeetingCallCommand::MuteAll(reply))
                    .is_err()
                {
                    self.service_notice = Some(
                        tr(
                            self.locale,
                            "meeting.organizerActionFailed",
                            "Não foi possível executar o controle de participantes.",
                        )
                        .to_string(),
                    );
                    return;
                }
                cx.spawn(
                    async move |root: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                        if !response.await.is_ok_and(|result| result.is_ok()) {
                            let _ = root.update(cx, |root, cx| {
                                root.service_notice = Some(
                                    tr(
                                        root.locale,
                                        "meeting.organizerActionFailed",
                                        "Não foi possível executar o controle de participantes.",
                                    )
                                    .to_string(),
                                );
                                cx.notify();
                            });
                        }
                    },
                )
                .detach();
            }
            MeetingViewAction::Live(MeetingLiveAction::LowerAllHands) => {
                let command = self
                    .backend
                    .rust()
                    .meeting_call_commands
                    .lock()
                    .ok()
                    .and_then(|slot| slot.as_ref().cloned());
                let Some(command) = command else {
                    self.service_notice = Some(
                        tr(
                            self.locale,
                            "meeting.organizerActionFailed",
                            "Não foi possível executar o controle de participantes.",
                        )
                        .to_string(),
                    );
                    return;
                };
                let (reply, response) = tokio::sync::oneshot::channel();
                if command
                    .send(
                        crate::application::meeting_call::MeetingCallCommand::LowerAllHands(reply),
                    )
                    .is_err()
                {
                    self.service_notice = Some(
                        tr(
                            self.locale,
                            "meeting.organizerActionFailed",
                            "Não foi possível executar o controle de participantes.",
                        )
                        .to_string(),
                    );
                    return;
                }
                cx.spawn(
                    async move |root: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                        if !response.await.is_ok_and(|result| result.is_ok()) {
                            let _ = root.update(cx, |root, cx| {
                                root.service_notice = Some(
                                    tr(
                                        root.locale,
                                        "meeting.organizerActionFailed",
                                        "Não foi possível executar o controle de participantes.",
                                    )
                                    .to_string(),
                                );
                                cx.notify();
                            });
                        }
                    },
                )
                .detach();
            }
            MeetingViewAction::Live(MeetingLiveAction::LowerParticipantHand(participant_id)) => {
                self.submit_meeting_organizer_action(
                    move |reply| {
                        crate::application::meeting_call::MeetingCallCommand::LowerParticipantHand(
                            participant_id,
                            reply,
                        )
                    },
                    None,
                    cx,
                );
            }
            MeetingViewAction::Live(MeetingLiveAction::SpotlightParticipant {
                participant_id,
                enabled,
            }) => {
                self.submit_meeting_organizer_action(
                    move |reply| {
                        crate::application::meeting_call::MeetingCallCommand::SpotlightParticipant {
                            participant_id,
                            enabled,
                            reply,
                        }
                    },
                    None,
                    cx,
                );
            }
            MeetingViewAction::Live(MeetingLiveAction::SetParticipantRole {
                participant_id,
                role,
            }) => {
                self.submit_meeting_organizer_action(
                    move |reply| {
                        crate::application::meeting_call::MeetingCallCommand::SetParticipantRole {
                            participant_id,
                            role,
                            reply,
                        }
                    },
                    None,
                    cx,
                );
            }
            MeetingViewAction::Live(MeetingLiveAction::SetParticipantRestriction {
                participant_id,
                media,
                restricted,
            }) => {
                self.submit_meeting_organizer_action(
                    move |reply| {
                        crate::application::meeting_call::MeetingCallCommand::SetParticipantRestriction {
                            participant_id,
                            media,
                            restricted,
                            reply,
                        }
                    },
                    None,
                    cx,
                );
            }
            MeetingViewAction::Live(MeetingLiveAction::SetMeetingLock(locked)) => {
                self.submit_meeting_organizer_action(
                    move |reply| {
                        crate::application::meeting_call::MeetingCallCommand::SetMeetingLock(
                            locked, reply,
                        )
                    },
                    Some(locked),
                    cx,
                );
            }
            MeetingViewAction::Live(MeetingLiveAction::OpenMeetingOptions) => {
                self.submit_meeting_options(None, cx);
            }
            MeetingViewAction::Live(MeetingLiveAction::SaveMeetingOptions(options)) => {
                self.submit_meeting_options(Some(options), cx);
            }
            MeetingViewAction::Live(MeetingLiveAction::SetCaptions(enabled)) => {
                if enabled {
                    self.send_meeting_media_command(
                        crate::application::meeting_call::MeetingCallCommand::SetCaptionLanguage(
                            self.device_settings.live_captions_language.clone(),
                        ),
                        cx,
                    );
                }
                self.send_meeting_media_command(
                    crate::application::meeting_call::MeetingCallCommand::SetCaptions(enabled),
                    cx,
                );
            }
            MeetingViewAction::Live(MeetingLiveAction::SetCaptionLanguage(language)) => {
                let mut settings = self.device_settings.clone();
                settings.live_captions_language = language.clone();
                self.device_settings = settings.clone();
                self.persist_device_preferences(settings, cx);
                self.send_meeting_media_command(
                    crate::application::meeting_call::MeetingCallCommand::SetCaptionLanguage(
                        language,
                    ),
                    cx,
                );
            }
            MeetingViewAction::Live(MeetingLiveAction::SetCaptionSize(size)) => {
                let mut settings = self.device_settings.clone();
                settings.live_captions_size = match size {
                    crate::ui::meeting::CaptionSize::Small => "small",
                    crate::ui::meeting::CaptionSize::Medium => "medium",
                    crate::ui::meeting::CaptionSize::Large => "large",
                }
                .to_owned();
                self.device_settings = settings.clone();
                self.persist_device_preferences(settings, cx);
            }
            MeetingViewAction::Live(MeetingLiveAction::SetCaptionPosition(position)) => {
                let mut settings = self.device_settings.clone();
                settings.live_captions_position = match position {
                    crate::ui::meeting::CaptionPosition::Top => "top",
                    crate::ui::meeting::CaptionPosition::Bottom => "bottom",
                }
                .to_owned();
                self.device_settings = settings.clone();
                self.persist_device_preferences(settings, cx);
            }
            MeetingViewAction::Live(MeetingLiveAction::SetRecording(command)) => {
                self.submit_meeting_recording(command, cx);
            }
            MeetingViewAction::Live(MeetingLiveAction::ConsentToRecording) => {
                self.submit_recording_consent(cx);
            }
            MeetingViewAction::Live(MeetingLiveAction::RemoveParticipant(participant_id)) => {
                self.confirm_remove_meeting_participant(participant_id, cx);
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
                if let Some(attempt) = self.meeting_join_controller.cancel() {
                    crate::application::meeting_join::trace(
                        "meeting_join_cancelled",
                        attempt,
                        "phase=cancelled source=companion_window_close",
                    );
                }
                if self.pending_meeting_join.take().is_some() {
                    Pin::new(&mut self.backend).leave_meeting();
                }
                self.meeting_camera_lease = None;
                self.meeting.update(cx, |view, cx| {
                    view.set_companion_join_status(cx, false, String::new());
                });
                self.close_meeting_prejoin_window(cx);
            }
        }
    }

    fn submit_meeting_organizer_action(
        &mut self,
        build: impl FnOnce(
            tokio::sync::oneshot::Sender<Result<(), crate::errors::AppError>>,
        ) -> crate::application::meeting_call::MeetingCallCommand,
        locked_after: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        let command = self
            .backend
            .rust()
            .meeting_call_commands
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().cloned());
        let Some(command) = command else {
            self.service_notice = Some(
                tr(
                    self.locale,
                    "meeting.organizerActionFailed",
                    "Não foi possível executar o controle de participantes.",
                )
                .to_string(),
            );
            cx.notify();
            return;
        };
        let (reply, response) = tokio::sync::oneshot::channel();
        if command.send(build(reply)).is_err() {
            self.service_notice = Some(
                tr(
                    self.locale,
                    "meeting.organizerActionFailed",
                    "Não foi possível executar o controle de participantes.",
                )
                .to_string(),
            );
            cx.notify();
            return;
        }
        let root = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let succeeded = response.await.is_ok_and(|result| result.is_ok());
            let _ = root.update(cx, |root, cx| {
                if succeeded {
                    if let Some(locked) = locked_after {
                        root.meeting.update(cx, |view, cx| {
                            view.set_live_meeting_locked(cx, locked);
                        });
                    }
                } else {
                    root.service_notice = Some(
                        tr(
                            root.locale,
                            "meeting.organizerActionFailed",
                            "Não foi possível executar o controle de participantes.",
                        )
                        .to_string(),
                    );
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn submit_meeting_options(
        &mut self,
        options: Option<crate::domain::meeting::MeetingOptions>,
        cx: &mut Context<Self>,
    ) {
        let is_save = options.is_some();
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
            let error = "A chamada ativa não está disponível.".to_owned();
            let _ = live.update(cx, |view, cx| {
                if is_save {
                    view.set_meeting_options_save_result(Err(error), cx);
                } else {
                    view.set_meeting_options_result(Err(error), cx);
                }
            });
            return;
        };
        let (reply, response) = tokio::sync::oneshot::channel();
        let request = match options {
            Some(options) => {
                crate::application::meeting_call::MeetingCallCommand::SaveMeetingOptions {
                    options,
                    reply,
                }
            }
            None => crate::application::meeting_call::MeetingCallCommand::GetMeetingOptions(reply),
        };
        if command.send(request).is_err() {
            let error = "A chamada foi encerrada antes de responder às opções.".to_owned();
            let _ = live.update(cx, |view, cx| {
                if is_save {
                    view.set_meeting_options_save_result(Err(error), cx);
                } else {
                    view.set_meeting_options_result(Err(error), cx);
                }
            });
            return;
        }
        cx.spawn(async move |_, cx| {
            let result = response
                .await
                .unwrap_or_else(|_| {
                    Err(crate::errors::AppError::new(
                        "meeting_options_response",
                        "A chamada não respondeu às opções.",
                    ))
                })
                .map_err(|error| error.message);
            let _ = live.update(cx, |view, cx| {
                if is_save {
                    view.set_meeting_options_save_result(result, cx);
                } else {
                    view.set_meeting_options_result(result, cx);
                }
            });
        })
        .detach();
    }

    fn send_meeting_media_command(
        &mut self,
        request: crate::application::meeting_call::MeetingCallCommand,
        cx: &mut Context<Self>,
    ) {
        let command = self
            .backend
            .rust()
            .meeting_call_commands
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().cloned());
        let Some(command) = command else {
            self.service_notice = Some(
                tr(
                    self.locale,
                    "meeting.mediaCommandUnavailable",
                    "O controle de gravação e legendas não está disponível nesta chamada.",
                )
                .to_string(),
            );
            cx.notify();
            return;
        };
        if command.send(request).is_err() {
            self.service_notice = Some(
                tr(
                    self.locale,
                    "meeting.mediaCommandUnavailable",
                    "O controle de gravação e legendas não está disponível nesta chamada.",
                )
                .to_string(),
            );
            cx.notify();
        }
    }

    fn submit_meeting_recording(
        &mut self,
        action: crate::domain::meeting::MeetingRecordingCommand,
        cx: &mut Context<Self>,
    ) {
        if matches!(
            action,
            crate::domain::meeting::MeetingRecordingCommand::Start(_)
        ) {
            self.send_meeting_media_command(
                crate::application::meeting_call::MeetingCallCommand::SetRecording(action),
                cx,
            );
            return;
        }
        let Some(handle) = self.live_meeting_window else {
            return;
        };
        let locale = self.locale;
        let scope = match action {
            crate::domain::meeting::MeetingRecordingCommand::Stop(scope) => scope,
            crate::domain::meeting::MeetingRecordingCommand::Start(_) => unreachable!(),
        };
        let description = match scope {
            crate::domain::meeting::RecordingStopScope::RecordingOnly => tr(
                locale,
                "meeting.stopRecordingConfirmBody",
                "A gravação será encerrada para todos na reunião.",
            ),
            crate::domain::meeting::RecordingStopScope::TranscriptionOnly => tr(
                locale,
                "meeting.stopTranscriptionConfirmBody",
                "A transcrição ao vivo será encerrada para todos na reunião.",
            ),
            crate::domain::meeting::RecordingStopScope::Both => tr(
                locale,
                "meeting.stopBothConfirmBody",
                "A gravação e a transcrição serão encerradas para todos na reunião.",
            ),
        };
        let prompt = handle.update(cx, |_, window, cx| {
            window.prompt(
                gpui::PromptLevel::Warning,
                &tr(
                    locale,
                    "meeting.stopRecordingConfirmTitle",
                    "Parar gravação ou transcrição?",
                ),
                Some(&description),
                &[
                    gpui::PromptButton::cancel(tr(locale, "common.cancel", "Cancelar")),
                    gpui::PromptButton::ok(tr(locale, "common.stop", "Parar")),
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
                    root.send_meeting_media_command(
                        crate::application::meeting_call::MeetingCallCommand::SetRecording(action),
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    fn submit_recording_consent(&mut self, cx: &mut Context<Self>) {
        let command = self
            .backend
            .rust()
            .meeting_call_commands
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().cloned());
        let Some(command) = command else {
            return;
        };
        let (reply, response) = tokio::sync::oneshot::channel();
        if command
            .send(crate::application::meeting_call::MeetingCallCommand::ConsentToRecording(reply))
            .is_err()
        {
            return;
        }
        let root = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let result = response.await;
            if !result.is_ok_and(|result| result.is_ok()) {
                let _ = root.update(cx, |root, cx| {
                    root.service_notice = Some(
                        tr(
                            root.locale,
                            "meeting.recordingConsentFailed",
                            "Não foi possível registrar seu consentimento para a gravação.",
                        )
                        .to_string(),
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn persist_device_preferences(
        &mut self,
        settings: crate::domain::device_settings::DeviceSettings,
        cx: &mut Context<Self>,
    ) {
        let locale = self.locale;
        self.settings.update(cx, |view, cx| {
            view.set_device_settings(settings.clone(), cx);
        });
        let root = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { super::preferences::save_device_settings(&settings, locale) })
                .await;
            if let Err(error) = result {
                let _ = root.update(cx, |root, cx| {
                    eprintln!("[meeting] could not persist caption preferences: {error}");
                    root.service_notice = Some(
                        tr(
                            root.locale,
                            "settings.errors.savePreferences",
                            "Não foi possível salvar as preferências.",
                        )
                        .to_string(),
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn confirm_remove_meeting_participant(
        &mut self,
        participant_id: String,
        cx: &mut Context<Self>,
    ) {
        let Some(handle) = self.live_meeting_window else {
            return;
        };
        let participant_name =
            self.meeting
                .read_with(cx, |view, _| view.live())
                .read_with(cx, |live, _| {
                    live.participants
                        .iter()
                        .find(|participant| participant.id == participant_id)
                        .map(|participant| participant.name.clone())
                        .unwrap_or_else(|| participant_id.clone())
                });
        let prompt = handle.update(cx, |_, window, cx| {
            window.prompt(
                gpui::PromptLevel::Warning,
                &tr(
                    self.locale,
                    "meeting.removeParticipantConfirmTitle",
                    "Remover participante da reunião?",
                ),
                Some(&tr_args(
                    self.locale,
                    "meeting.removeParticipantConfirmBody",
                    "{name} será removido da reunião.",
                    [("name", participant_name.as_str())],
                )),
                &[
                    gpui::PromptButton::cancel(tr(self.locale, "common.cancel", "Cancelar")),
                    gpui::PromptButton::ok(tr(
                        self.locale,
                        "meeting.removeParticipant",
                        "Remover da reunião",
                    )),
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
                    root.submit_meeting_organizer_action(
                        move |reply| {
                            crate::application::meeting_call::MeetingCallCommand::RemoveParticipant(
                                participant_id,
                                reply,
                            )
                        },
                        None,
                        cx,
                    );
                });
            }
        })
        .detach();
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
                    root.leave_meeting_optimistically(cx);
                });
            }
        })
        .detach();
    }

    fn leave_meeting_optimistically(&mut self, cx: &mut Context<Self>) {
        self.meeting_leave_window_closed_optimistically = true;
        if self.notifications.preferences.sound && !self.meeting_end_sound_played {
            self.meeting_end_sound_played = true;
            crate::infrastructure::local::sound_cues::play(
                crate::infrastructure::local::sound_cues::SoundCue::CallLeft,
                self.device_settings.speaker_id.clone(),
            );
        }
        Pin::new(&mut self.backend).leave_meeting();
        self.close_live_meeting_window_for_leave(cx);
    }

    fn confirm_end_meeting_for_all(&mut self, cx: &mut Context<Self>) {
        let Some(handle) = self.live_meeting_window else {
            self.end_meeting_for_all_optimistically(cx);
            return;
        };
        let prompt = handle.update(cx, |_, window, cx| {
            window.prompt(
                gpui::PromptLevel::Warning,
                &tr(
                    self.locale,
                    "meeting.endMeetingConfirmTitle",
                    "Encerrar a reunião para todos?",
                ),
                Some(&tr(
                    self.locale,
                    "meeting.endMeetingConfirmBody",
                    "Isso desconectará todos os participantes da reunião.",
                )),
                &[
                    gpui::PromptButton::cancel(tr(self.locale, "common.cancel", "Cancelar")),
                    gpui::PromptButton::ok(tr(
                        self.locale,
                        "meeting.endMeeting",
                        "Encerrar para todos",
                    )),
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
                    root.end_meeting_for_all_optimistically(cx);
                });
            }
        })
        .detach();
    }

    fn end_meeting_for_all_optimistically(&mut self, _cx: &mut Context<Self>) {
        Pin::new(&mut self.backend).end_meeting_for_all();
    }

    fn close_live_meeting_window_for_leave(&mut self, cx: &mut Context<Self>) {
        self.cancel_window_open(WindowRole::LiveMeeting);
        let window = self.live_meeting_window.take();
        let main_window = self.main_window;
        cx.defer(move |cx| {
            if let Some(window) = window {
                let _ = window.update(cx, |_, window, _| {
                    WindowRole::release_native_window(window);
                    window.remove_window();
                });
            }
            if let Some(main_window) = main_window {
                let _ = main_window.update(cx, |_, window, _| window.activate_window());
            }
        });
    }

    fn save_completed_call_report(&mut self, test_call: bool, cx: &mut Context<Self>) {
        let Some(generated_at) = self.call_report_started_at.take() else {
            return;
        };
        let duration_ms = self
            .call_report_started_clock
            .take()
            .map(|started| started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64)
            .unwrap_or_default();
        let connected = self.call_report_last_state.as_deref() == Some("connected")
            || self.settings_test_call_bot_connected;
        let terminal_state = self.call_report_last_state.as_deref();
        let end_reason = match terminal_state {
            Some("failed") => "transport_failed",
            Some("ended") => "connection_closed",
            Some("idle") => "session_reset",
            _ => "terminal_reason_unavailable",
        };
        let report = crate::application::call_report::CallReport {
            generated_at,
            duration_ms,
            outcome: match terminal_state {
                Some("failed") => "call_failed",
                Some("ended") if test_call && self.settings_test_call_bot_connected => {
                    "echo_bot_call_completed"
                }
                Some("ended") | Some("idle") if connected => "call_completed",
                _ if connected => "call_ended_without_terminal_state",
                _ => "call_ended_before_connection",
            }
            .into(),
            end_reason: end_reason.into(),
            devices: crate::application::call_report::CallReportDevices {
                microphone: self.settings_test_call_microphone.clone(),
                speaker: self.settings_test_call_speaker.clone(),
            },
            sdp: crate::application::call_report::CallReportSdpSummary {
                offer_created: self.call_report_offer_created,
                answer_received: self.call_report_answer_received,
                audio_media_negotiated: self.call_report_audio_negotiated,
                video_media_negotiated: self.call_report_video_negotiated,
            },
            features: crate::application::call_report::CallReportFeatures {
                echo_bot_connected: test_call && self.settings_test_call_bot_connected,
                microphone_capture: if self.call_report_microphone_capture_observed {
                    "audio_packets_captured"
                } else {
                    "audio_capture_not_observed"
                },
                playback: if self.call_report_remote_audio_received {
                    "incoming_audio_received_hearing_unverified"
                } else {
                    "incoming_audio_not_observed"
                },
                camera_enabled: self.call_report_camera_used,
                screen_sharing_used: self.call_report_screen_sharing_used,
            },
            timeline: std::mem::take(&mut self.call_report_timeline),
            network_samples: std::mem::take(&mut self.call_report_network_samples),
            network_summary: Default::default(),
            notices: vec![
                "Human confirmation of the replay cannot be inferred from device telemetry.".into(),
                "RTT and bitrate are included only when the peer statistics report those values."
                    .into(),
            ],
        }
        .with_summary();
        self.call_report_last_state = None;
        self.call_report_last_network = None;
        self.call_report_offer_created = false;
        self.call_report_answer_received = false;
        self.call_report_audio_negotiated = false;
        self.call_report_video_negotiated = false;
        self.call_report_camera_used = false;
        self.call_report_screen_sharing_used = false;
        self.call_report_microphone_capture_observed = false;
        self.call_report_remote_audio_received = false;
        if !self.device_settings.save_call_reports {
            return;
        }
        let Some(directory) = crate::infrastructure::local::app_dirs()
            .map(|dirs| dirs.data_dir().join("call-reports"))
        else {
            return;
        };
        let weak_root = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    crate::application::call_report::write_report(&directory, &report)
                })
                .await;
            let _ = weak_root.update(cx, |root, cx| {
                match result {
                    Ok(_) => {
                        root.settings.update(cx, |view, cx| {
                            view.set_device_call_report_available(true, cx);
                            if test_call {
                                let feedback = tr(
                                    view.locale,
                                    "settings.devices.reportSaved",
                                    "Relatório local da chamada salvo em call-reports.",
                                )
                                .to_string();
                                view.set_device_test_call_feedback(false, feedback, cx);
                            }
                        });
                    }
                    Err(error) => {
                        eprintln!("[call-report] could not save report: {error}");
                        if test_call {
                            root.settings.update(cx, |view, cx| {
                                let feedback = tr(
                                    view.locale,
                                    "settings.devices.reportSaveFailed",
                                    "A chamada terminou, mas não foi possível salvar o relatório local.",
                                )
                                .to_string();
                                view.set_device_test_call_feedback(false, feedback, cx);
                            });
                        }
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn complete_meeting_with_feedback(&mut self, cx: &mut Context<Self>) {
        self.meeting_leave_window_closed_optimistically = false;
        let test_call = self.settings_test_call_active;
        self.save_completed_call_report(test_call, cx);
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
        if self.backend.rust().auth_state == AUTHENTICATED {
            Pin::new(&mut self.backend).load_call_history();
        }
    }

    fn join_companion_meeting(&mut self, transfer_other_devices: bool, cx: &mut Context<Self>) {
        let _profile =
            crate::dev_profiling::profile_scope("ui.app.root.meeting.join_companion_meeting");
        let prejoin = self.meeting.read_with(cx, |view, _| view.prejoin());
        let (
            meeting_title,
            background_choice,
            account_display_name,
            camera_id,
            microphone_id,
            speaker_id,
        ) = prejoin.read_with(cx, |view, _| {
            let selected = |devices: &[MediaDevice], index: usize| {
                devices
                    .get(index)
                    .map(|device| device.id.clone())
                    .and_then(|id| crate::application::meeting_join::normalize_device_id(Some(id)))
            };
            (
                view.meeting_title.clone(),
                view.background_choice.clone(),
                view.authenticated_user_name.clone(),
                selected(&view.camera_devices, view.selected_camera)
                    .or_else(|| self.device_settings.camera_id.clone()),
                selected(&view.microphone_devices, view.selected_microphone)
                    .or_else(|| self.device_settings.microphone_id.clone()),
                selected(&view.speaker_devices, view.selected_speaker)
                    .or_else(|| self.device_settings.speaker_id.clone()),
            )
        });
        let enabled_camera_id = crate::application::meeting_join::normalize_device_id(
            transfer_other_devices.then_some(camera_id).flatten(),
        );
        let enabled_microphone_id = crate::application::meeting_join::normalize_device_id(
            transfer_other_devices.then_some(microphone_id).flatten(),
        );
        let enabled_speaker_id = transfer_other_devices.then_some(speaker_id).flatten();
        let config = crate::application::meeting_join::JoinConfiguration {
            target: crate::application::meeting_join::JoinTarget::Existing,
            meeting_title,
            join_url: self.meeting_join_url.clone(),
            meeting_data_json: self.meeting_data_json.clone(),
            camera_enabled: transfer_other_devices && self.meeting_camera_enabled,
            camera_device_id: enabled_camera_id,
            microphone_enabled: transfer_other_devices && self.meeting_microphone_enabled,
            microphone_device_id: enabled_microphone_id,
            speaker_device_id: enabled_speaker_id,
            audio_mode: if transfer_other_devices {
                crate::application::meeting_join::JoinAudioMode::Computer
            } else {
                crate::application::meeting_join::JoinAudioMode::None
            },
            transfer_other_devices,
            background_choice,
            invite_on_join: false,
            account_display_name,
        };
        if !self.begin_meeting_join_with_config(config, false, cx) {
            let issue = tr(
                self.locale,
                "meeting.callFailed",
                "Não foi possível conectar à reunião.",
            )
            .to_string();
            self.meeting.update(cx, |view, cx| {
                view.set_companion_join_status(cx, false, issue);
            });
        }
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
                    transfer_other_devices: false,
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
    ) -> bool {
        if self.pending_meeting_join.is_some() || self.pending_meeting_action.is_some() {
            return false;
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
            return false;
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
            return false;
        }
        true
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
                    config.transfer_other_devices,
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
            window_min_size: Some(size(px(350.), px(420.))),
            focus: true,
            show: true,
            is_movable: true,
            is_resizable: true,
            is_minimizable: true,
            ..Default::default()
        };
        options.app_owns_titlebar_drag = cfg!(target_os = "macos") || cfg!(target_os = "linux");
        WindowRole::MeetingPrejoin.configure_options(&mut options);
        policy.configure_window_options(&mut options);
        #[cfg(target_os = "linux")]
        configure_linux_meeting_window_options(&mut options);
        if let Some(titlebar) = options.titlebar.as_mut() {
            titlebar.title = Some(SharedString::from(title.clone()));
        }
        let close_sender = self.intent_sender.clone();
        self.open_tracked_window(
            WindowOpenKey::Role(WindowRole::MeetingPrejoin),
            options,
            move |window, cx| {
                WindowRole::MeetingPrejoin.configure_native(window, None, cx);
                #[cfg(target_os = "linux")]
                configure_effective_linux_meeting_background(window);
                #[cfg(target_os = "macos")]
                crate::ui::windowing::position_meeting_titlebar_traffic_lights(window);
                window.set_window_title(&title);
                window.on_window_should_close(cx, move |_, _| {
                    let _ = close_sender.send(AppIntent::Meeting(MeetingViewAction::Prejoin(
                        MeetingPrejoinAction::Cancel,
                    )));
                    // Root dispatch ends the preview after its cancel intent.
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
            window_min_size: Some(size(px(350.), px(420.))),
            focus: true,
            show: true,
            is_movable: true,
            is_resizable: true,
            is_minimizable: true,
            ..Default::default()
        };
        options.app_owns_titlebar_drag = cfg!(target_os = "macos") || cfg!(target_os = "linux");
        WindowRole::MeetingPrejoin.configure_options(&mut options);
        policy.configure_window_options(&mut options);
        #[cfg(target_os = "linux")]
        configure_linux_meeting_window_options(&mut options);
        if let Some(titlebar) = options.titlebar.as_mut() {
            titlebar.title = Some(SharedString::from(window_title.clone()));
        }
        let close_sender = self.intent_sender.clone();
        self.open_tracked_window(
            WindowOpenKey::Role(WindowRole::MeetingPrejoin),
            options,
            move |window, cx| {
                WindowRole::MeetingPrejoin.configure_native(window, None, cx);
                #[cfg(target_os = "linux")]
                configure_effective_linux_meeting_background(window);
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
        // Open the call window after the prejoin surface has left the GPUI
        // update cycle. It is a top-level window with no owner, so this
        // transition must not activate, raise or minimize the main window.
        let root = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = root.update(cx, |root, cx| root.open_live_meeting_window(cx));
        });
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
                    let _ = WindowRole::set_native_visible(window, true);
                    window.activate_window();
                })
                .is_ok()
            {
                return;
            }
            self.live_meeting_window = None;
        }

        let display_id = self.main_window_display_id;
        let bounds =
            WindowBounds::Windowed(Bounds::centered(display_id, size(px(1180.), px(780.)), cx));
        let mut policy = WindowChromePolicy::current();
        // The visible title is set from the meeting title below.
        policy.window_title = "Superior Teams";
        let mut options = WindowOptions {
            display_id,
            window_bounds: Some(bounds),
            window_min_size: Some(size(px(350.), px(320.))),
            focus: true,
            show: true,
            is_movable: true,
            is_resizable: true,
            is_minimizable: true,
            ..Default::default()
        };
        WindowRole::LiveMeeting.configure_options(&mut options);
        policy.configure_window_options(&mut options);
        #[cfg(target_os = "linux")]
        configure_linux_meeting_window_options(&mut options);
        if let Some(titlebar) = options.titlebar.as_mut() {
            titlebar.title = Some(SharedString::from(title.clone()));
        }
        let close_sender = self.intent_sender.clone();
        self.open_tracked_window(
            WindowOpenKey::Role(WindowRole::LiveMeeting),
            options,
            move |window, cx| {
                WindowRole::LiveMeeting.configure_native(window, None, cx);
                #[cfg(target_os = "linux")]
                configure_effective_linux_meeting_background(window);
                window.set_window_title(&title);
                #[cfg(target_os = "macos")]
                crate::ui::windowing::position_titlebar_traffic_lights_for_height(
                    window,
                    crate::ui::theme::meeting_layout::TITLEBAR_HEIGHT_POINTS,
                );
                window.on_window_should_close(cx, move |_, _| {
                    let _ = close_sender.send(AppIntent::Meeting(MeetingViewAction::Live(
                        MeetingLiveAction::Leave,
                    )));
                    // Let AppRoot apply the leave-confirmation preference;
                    // an accepted leave removes the window immediately while
                    // media and signaling teardown continue in the backend.
                    false
                });
                view
            },
            |root, handle, _| {
                root.live_meeting_window = handle;
                crate::startup_trace::meeting_event(
                    "live_meeting_window",
                    crate::startup_trace::generation(),
                    "meeting-ui",
                    &format!("opened={}", handle.is_some()),
                );
            },
            cx,
        );
    }
}

#[cfg(target_os = "linux")]
fn configure_linux_meeting_window_options(options: &mut gpui::WindowOptions) {
    // Set transparency before GPUI creates the native surface. Changing the
    // background after opening leaves an opaque square beneath the rounded
    // client frame and its shadow.
    options.window_background = gpui::WindowBackgroundAppearance::Transparent;
}

#[cfg(target_os = "linux")]
fn configure_effective_linux_meeting_background(window: &mut gpui::Window) {
    let appearance = if matches!(
        window.window_decorations(),
        gpui::Decorations::Client { .. }
    ) {
        gpui::WindowBackgroundAppearance::Transparent
    } else {
        gpui::WindowBackgroundAppearance::Opaque
    };
    window.set_background_appearance(appearance);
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
