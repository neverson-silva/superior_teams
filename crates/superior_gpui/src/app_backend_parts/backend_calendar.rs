use super::*;

pub(super) fn load_calendar_range(
    mut this: Pin<&mut backend_model::AppBackend>,
    starts_at: String,
    ends_at: String,
    force_refresh: bool,
) {
    let starts_at = starts_at.to_string();
    let ends_at = ends_at.to_string();
    this.as_mut().set_calendar_busy(true);
    this.as_mut().set_calendar_issue(String::from(""));
    let auth = this.rust().auth.clone();
    let database_slot = this.rust().database.clone();
    let generation = this.rust().calendar_generation.clone();
    let expected = generation.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut().set_calendar_busy(false);
        this.as_mut()
            .set_calendar_issue(String::from(crate::errors::ui_issue_json("graph_request")));
        return;
    };
    runtime.spawn(async move {
        let database = database_slot.lock().await.clone();
        let Some(database) = database else {
            let generation = generation.clone();
            let _ =
                ui_dispatcher.queue(move |mut object| {
                    if generation.load(Ordering::Acquire) == expected {
                        object.as_mut().set_calendar_busy(false);
                        object.as_mut().set_calendar_issue(String::from(
                            crate::errors::ui_issue_json("auth_required"),
                        ));
                    }
                });
            return;
        };
        let data = StartupData::new(auth.clone());
        let zone = account_calendar_time_zone(&data, &database).await;
        let now = chrono::Utc::now().with_timezone(&zone);
        let today_key = now.format("%Y-%m-%d").to_string();
        let now_wall = now.format("%Y-%m-%dT%H:%M:%S").to_string();
        let calendar_date_generation = generation.clone();
        let _ = ui_dispatcher.queue(move |mut object| {
            if calendar_date_generation.load(Ordering::Acquire) == expected {
                object
                    .as_mut()
                    .set_calendar_today_key(String::from(today_key));
                object.as_mut().set_calendar_now(String::from(now_wall));
            }
        });
        let (starts_at, ends_at) = match (
            parse_account_time(&starts_at, zone),
            parse_account_time(&ends_at, zone),
        ) {
            (Some(start), Some(end)) if start < end => (start.to_rfc3339(), end.to_rfc3339()),
            _ => {
                let _ = ui_dispatcher.queue(move |mut object| {
                    if generation.load(Ordering::Acquire) == expected {
                        object.as_mut().set_calendar_busy(false);
                        object.as_mut().set_calendar_issue(String::from(
                            crate::errors::ui_issue_json("generic"),
                        ));
                    }
                });
                return;
            }
        };
        let cached = database
            .cached_calendar_range(starts_at.clone(), ends_at.clone())
            .await;
        if let Ok(Some(snapshot)) = &cached {
            let json = calendar_events_ui_json(&snapshot.range, zone);
            let fresh = snapshot.fresh;
            let cached_generation = generation.clone();
            let _ = ui_dispatcher.queue(move |mut object| {
                if cached_generation.load(Ordering::Acquire) == expected {
                    object.as_mut().set_calendar_events_json(String::from(json));
                    if fresh && !force_refresh {
                        object.as_mut().set_calendar_busy(false);
                    }
                }
            });
            if fresh && !force_refresh {
                return;
            }
        }
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(135),
            data.calendar_range(&starts_at, &ends_at),
        )
        .await
        .map_err(|_| {
            AppError::new(
                "calendar_timeout",
                "A agenda demorou para responder. Tente atualizar novamente.",
            )
        })
        .and_then(|result| result);
        let result = match result {
            Ok(range) => {
                let save = database
                    .save_calendar_range(starts_at, ends_at, range.clone())
                    .await;
                if let Err(error) = save {
                    eprintln!("[calendar-cache] persist-failed code={}", error.code);
                }
                Ok(calendar_events_ui_json(&range, zone))
            }
            Err(error) => Err(error),
        };
        let _ = ui_dispatcher.queue(move |mut object| {
            if generation.load(Ordering::Acquire) != expected {
                return;
            }
            object.as_mut().set_calendar_busy(false);
            match result {
                Ok(json) => {
                    object.as_mut().set_calendar_events_json(String::from(json));
                    object.as_mut().set_calendar_issue(String::from(""));
                }
                Err(error) => {
                    object
                        .as_mut()
                        .set_calendar_issue(String::from(error.ui_issue_json()));
                }
            }
        });
    });
}

pub(super) fn mutate_calendar(
    mut this: Pin<&mut backend_model::AppBackend>,
    action: String,
    event_id: String,
    payload_json: String,
) {
    this.as_mut().set_calendar_busy(true);
    this.as_mut().set_calendar_issue(String::from(""));
    let auth = this.rust().auth.clone();
    let action = action.to_string();
    let event_id = event_id.to_string();
    let payload = serde_json::from_str::<serde_json::Value>(&payload_json.to_string())
        .unwrap_or(serde_json::Value::Null);
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut().set_calendar_busy(false);
        this.as_mut()
            .set_calendar_issue(String::from(crate::errors::ui_issue_json("graph_request")));
        return;
    };
    runtime.spawn(async move {
        let data = StartupData::new(auth);
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(45),
            data.mutate_calendar(&action, &event_id, payload),
        )
        .await
        .map_err(|_| {
            AppError::new(
                "calendar_timeout",
                "A alteração do calendário demorou demais.",
            )
        })
        .and_then(|result| result);
        let _ = ui_dispatcher.queue(move |mut object| {
            object.as_mut().set_calendar_busy(false);
            match result {
                Ok(()) => {
                    object.as_mut().set_calendar_issue(String::from(""));
                    let revision = *object.calendar_action_revision();
                    object
                        .as_mut()
                        .set_calendar_action_revision(revision.wrapping_add(1));
                }
                Err(error) => object
                    .as_mut()
                    .set_calendar_issue(String::from(error.ui_issue_json())),
            }
        });
    });
}

pub(super) fn save_calendar_file(
    mut this: Pin<&mut backend_model::AppBackend>,
    file_url: String,
    contents: String,
) {
    let result = url::Url::parse(&file_url.to_string())
        .ok()
        .and_then(|url| url.to_file_path().ok())
        .filter(|path| path.is_absolute())
        .ok_or_else(|| "generic".to_owned())
        .and_then(|path| {
            std::fs::write(path, contents.to_string().as_bytes()).map_err(|_| "generic".to_owned())
        });
    let issue = result
        .err()
        .map(|code| crate::errors::ui_issue_json(&code))
        .unwrap_or_default();
    this.as_mut().set_calendar_issue(String::from(issue));
}

pub(super) fn load_calendar_attendees(
    mut this: Pin<&mut backend_model::AppBackend>,
    event_id: String,
) {
    let auth = this.rust().auth.clone();
    let event_id = event_id.to_string();
    let generation = this.rust().calendar_attendees_generation.clone();
    let expected = generation.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        return;
    };
    runtime.spawn(async move {
        let data = StartupData::new(auth);
        let result = data.calendar_attendees(&event_id).await;
        let _ = ui_dispatcher.queue(move |mut object| {
            if generation.load(Ordering::Acquire) != expected {
                return;
            }
            match result {
                Ok(rows) => {
                    let mut value =
                        serde_json::to_value(rows).unwrap_or_else(|_| serde_json::json!({}));
                    if let Some(fields) = value.as_object_mut() {
                        fields.insert("eventId".into(), serde_json::json!(event_id));
                    }
                    object.as_mut().set_calendar_attendees_json(String::from(
                        serde_json::to_string(&value).unwrap_or_else(|_| "{}".into()),
                    ));
                }
                Err(error) => {
                    let value = serde_json::json!({
                        "eventId": event_id,
                        "attendees": [],
                        "issue": error.ui_issue_json(),
                    });
                    object.as_mut().set_calendar_attendees_json(String::from(
                        serde_json::to_string(&value).unwrap_or_else(|_| "{}".into()),
                    ));
                }
            }
        });
    });
}

pub(super) fn load_calendar_availability(
    mut this: Pin<&mut backend_model::AppBackend>,
    addresses_json: String,
    starts_at: String,
    ends_at: String,
) {
    this.as_mut().set_calendar_issue(String::from(""));
    let addresses =
        serde_json::from_str::<Vec<String>>(&addresses_json.to_string()).unwrap_or_default();
    let start = starts_at.to_string();
    let end = ends_at.to_string();
    let auth = this.rust().auth.clone();
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        return;
    };
    runtime.spawn(async move {
        let result = StartupData::new(auth)
            .calendar_availability(addresses, &start, &end)
            .await;
        let _ = ui_dispatcher.queue(move |mut object| match result {
            Ok(value) => object.as_mut().set_calendar_availability_json(String::from(
                serde_json::to_string(&value).unwrap_or_else(|_| "{}".into()),
            )),
            Err(error) => object
                .as_mut()
                .set_calendar_issue(String::from(error.ui_issue_json())),
        });
    });
}

pub(super) fn search_calendar_cache(mut this: Pin<&mut backend_model::AppBackend>, query: String) {
    let query = query.to_string();
    let database = this.rust().database.clone();
    let auth = this.rust().auth.clone();
    let generation = this.rust().calendar_search_generation.clone();
    let expected = generation.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        return;
    };
    runtime.spawn(async move {
        let database = database.lock().await.clone();
        let data = StartupData::new(auth);
        let (result, zone) = match database {
            Some(database) if !query.trim().is_empty() => {
                let zone = account_calendar_time_zone(&data, &database).await;
                (
                    database.search_global_cached_calendar(query, 30).await,
                    zone,
                )
            }
            _ => (Ok(Vec::new()), device_time_zone()),
        };
        let _ = ui_dispatcher.queue(move |mut object| {
            if generation.load(Ordering::Acquire) != expected {
                return;
            }
            match result {
                Ok(rows) => object
                    .as_mut()
                    .set_calendar_search_json(String::from(calendar_search_ui_json(&rows, zone))),
                Err(error) => object
                    .as_mut()
                    .set_calendar_issue(String::from(error.ui_issue_json())),
            }
        });
    });
}

pub(super) fn load_calendar_categories(mut this: Pin<&mut backend_model::AppBackend>) {
    let auth = this.rust().auth.clone();
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        return;
    };
    runtime.spawn(async move {
        let result = StartupData::new(auth).calendar_categories().await;
        let _ = ui_dispatcher.queue(move |mut object| match result {
            Ok(rows) => object.as_mut().set_calendar_categories_json(String::from(
                serde_json::to_string(&rows).unwrap_or_else(|_| "[]".into()),
            )),
            Err(error) => object
                .as_mut()
                .set_calendar_issue(String::from(error.ui_issue_json())),
        });
    });
}

pub(super) fn load_calendar_activity(
    mut this: Pin<&mut backend_model::AppBackend>,
    action: String,
    join_url: String,
    record_id: String,
) {
    let auth = this.rust().auth.clone();
    let action = action.to_string();
    let join_url = join_url.to_string();
    let record_id = record_id.to_string();
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        return;
    };
    runtime.spawn(async move {
        let result = StartupData::new(auth)
            .calendar_activity(&action, &join_url, &record_id)
            .await;
        let _ = ui_dispatcher.queue(move |mut object| match result {
            Ok(value) => {
                let response = serde_json::json!({
                    "action": action,
                    "joinUrl": join_url,
                    "recordId": record_id,
                    "result": value,
                });
                object.as_mut().set_calendar_activity_json(String::from(
                    serde_json::to_string(&response).unwrap_or_else(|_| "{}".into()),
                ));
            }
            Err(error) => object
                .as_mut()
                .set_calendar_issue(String::from(error.ui_issue_json())),
        });
    });
}

pub(super) fn create_instant_meeting(
    mut this: Pin<&mut backend_model::AppBackend>,
    title: String,
    request_id: String,
) {
    let title = title.to_string();
    let request_id = request_id.to_string();
    let generation = this.rust().meeting_generation.clone();
    let expected = generation.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
    this.as_mut()
        .set_meeting_request_id(String::from(request_id.clone()));
    this.as_mut().set_meeting_result_json(String::from(""));
    this.as_mut().set_meeting_issue(String::from(""));
    this.as_mut().set_meeting_busy(true);

    let auth = this.rust().auth.clone();
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut().set_meeting_busy(false);
        this.as_mut()
            .set_meeting_issue(String::from(crate::errors::ui_issue_json(
                "meeting_request",
            )));
        return;
    };
    runtime.spawn(async move {
        let result = StartupData::new(auth).create_instant_meeting(&title).await;
        let _ = ui_dispatcher.queue(move |mut object| {
            if generation.load(Ordering::Acquire) != expected {
                return;
            }
            object
                .as_mut()
                .set_meeting_request_id(String::from(request_id));
            object.as_mut().set_meeting_busy(false);
            match result {
                Ok(meeting) => {
                    object.as_mut().set_meeting_issue(String::from(""));
                    object.as_mut().set_meeting_result_json(String::from(
                        serde_json::to_string(&meeting).unwrap_or_else(|_| "{}".into()),
                    ));
                }
                Err(error) => {
                    object.as_mut().set_meeting_result_json(String::from(""));
                    object
                        .as_mut()
                        .set_meeting_issue(String::from(error.ui_issue_json()));
                }
            }
        });
    });
}

pub(super) fn join_meeting(
    mut this: Pin<&mut backend_model::AppBackend>,
    join_url: String,
    meeting_data_json: String,
    audio_mode: String,
    camera_enabled: bool,
    camera_device_id: Option<String>,
    microphone_enabled: bool,
    microphone_device_id: Option<String>,
    speaker_device_id: Option<String>,
    request_id: String,
) {
    let join_url = join_url.to_string();
    let meeting_data_text = meeting_data_json.to_string();
    let audio_mode = audio_mode.to_string();
    let camera_device_id = camera_device_id.clone();
    let microphone_device_id = microphone_device_id.clone();
    let speaker_device_id = speaker_device_id.clone();
    let request_id = request_id.to_string();
    let meeting_data = if meeting_data_text.trim().is_empty() {
        None
    } else {
        match serde_json::from_str::<serde_json::Value>(&meeting_data_text) {
            Ok(value) if value.is_object() => Some(value),
            _ => {
                this.as_mut().set_meeting_call_busy(false);
                this.as_mut().set_meeting_call_state(String::from("failed"));
                this.as_mut()
                    .set_meeting_call_issue(String::from(crate::errors::ui_issue_json(
                        "meeting_request",
                    )));
                return;
            }
        }
    };

    let generation = this.rust().meeting_call_generation.clone();
    let expected = generation.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
    let commands = this.rust().meeting_call_commands.clone();
    if let Some(previous) = commands.lock().ok().and_then(|mut slot| slot.take()) {
        let _ = previous.send(MeetingCallCommand::Leave);
    }
    let (command_tx, command_rx) = tokio::sync::mpsc::unbounded_channel();
    if let Ok(mut slot) = commands.lock() {
        *slot = Some(command_tx);
    }
    this.as_mut()
        .set_meeting_call_request_id(String::from(request_id));
    this.as_mut()
        .set_meeting_call_state(String::from("starting"));
    this.as_mut().set_meeting_call_issue(String::from(""));
    this.as_mut()
        .set_meeting_call_microphone_enabled(microphone_enabled && audio_mode == "computer");
    this.as_mut()
        .set_meeting_call_camera_enabled(camera_enabled);
    this.as_mut()
        .set_meeting_call_roster_json(String::from("{\"participants\":{}}"));
    this.as_mut().set_meeting_call_screen_share_active(false);
    this.as_mut().set_meeting_call_video_frame(None);
    this.as_mut().set_meeting_call_busy(true);

    let auth = this.rust().auth.clone();
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        if let Ok(mut slot) = commands.lock() {
            slot.take();
        }
        this.as_mut().set_meeting_call_busy(false);
        this.as_mut().set_meeting_call_state(String::from("failed"));
        this.as_mut()
            .set_meeting_call_issue(String::from(crate::errors::ui_issue_json(
                "meeting_request",
            )));
        return;
    };

    let media_effects = this.rust().media_effects.clone();
    let dispatcher_runtime = runtime.clone();
    runtime.spawn(async move {
        let (updates_tx, mut updates_rx) =
            crate::application::meeting_call::meeting_call_update_channel(64);
        let update_generation = generation.clone();
        let update_thread = ui_dispatcher.clone();
        let mut video_frames = updates_rx.subscribe_video_frames();
        let frame_generation = generation.clone();
        let frame_thread = ui_dispatcher.clone();
        let frame_dispatcher = dispatcher_runtime.spawn(async move {
            while video_frames.changed().await.is_ok() {
                let Some(frame) = video_frames.borrow_and_update().clone() else {
                    continue;
                };
                let image = tokio::task::spawn_blocking(move || {
                    crate::ui::app::meeting_video_to_render_image(frame)
                })
                .await
                .ok()
                .flatten();
                let Some(image) = image else {
                    continue;
                };
                let generation = frame_generation.clone();
                let (applied_tx, applied_rx) = tokio::sync::oneshot::channel();
                let _ = frame_thread.queue(move |mut object| {
                    if generation.load(Ordering::Acquire) == expected
                        && *object.as_ref().meeting_call_screen_share_active()
                    {
                        object.as_mut().set_meeting_call_video_frame(Some(image));
                    }
                    let _ = applied_tx.send(());
                });
                let _ = applied_rx.await;
            }
        });
        let dispatcher = dispatcher_runtime.spawn(async move {
            while let Some(update) = updates_rx.recv().await {
                let expected = expected;
                let generation = update_generation.clone();
                let (applied_tx, applied_rx) = tokio::sync::oneshot::channel();
                let _ = update_thread.queue(move |mut object| {
                    if generation.load(Ordering::Acquire) == expected {
                        match update.kind.as_str() {
                            "state" => {
                                let state = update.data["value"].as_str().unwrap_or("unknown");
                                object.as_mut().set_meeting_call_state(String::from(state));
                                object.as_mut().set_meeting_call_busy(matches!(
                                    state,
                                    "starting" | "connecting" | "reconnecting" | "connected"
                                ));
                                if matches!(state, "ended" | "failed" | "idle") {
                                    object.as_mut().set_meeting_call_screen_share_active(false);
                                    object.as_mut().set_meeting_call_camera_enabled(false);
                                    object.as_mut().set_meeting_call_video_frame(None);
                                }
                            }
                            "roster" => object.as_mut().set_meeting_call_roster_json(String::from(
                                serde_json::to_string(&update.data)
                                    .unwrap_or_else(|_| "{\"participants\":{}}".into()),
                            )),
                            "network" => {
                                object.as_mut().set_meeting_call_network_json(String::from(
                                    serde_json::to_string(&update.data)
                                        .unwrap_or_else(|_| "{}".into()),
                                ))
                            }
                            "mediaState" => {
                                object.as_mut().set_meeting_call_microphone_enabled(
                                    update.data["microphoneEnabled"].as_bool().unwrap_or(false),
                                );
                                object.as_mut().set_meeting_call_camera_enabled(
                                    update.data["cameraEnabled"].as_bool().unwrap_or(false),
                                );
                            }
                            "screenShare" => {
                                let active = update.data["active"].as_bool().unwrap_or(false);
                                object.as_mut().set_meeting_call_screen_share_active(active);
                                if !active {
                                    object.as_mut().set_meeting_call_video_frame(None);
                                }
                            }
                            "issue" => object.as_mut().set_meeting_call_issue(String::from(
                                crate::errors::ui_issue_json(
                                    update.data["code"].as_str().unwrap_or("meeting_request"),
                                ),
                            )),
                            _ => {}
                        }
                    }
                    let _ = applied_tx.send(());
                });
                // Keep at most one GPUI update queued by this dispatcher. If the
                // UI thread stalls, the bounded channel coalesces snapshots.
                let _ = applied_rx.await;
            }
        });

        let joined = MeetingCall::join(
            auth,
            &join_url,
            meeting_data,
            &audio_mode,
            camera_enabled,
            camera_device_id,
            microphone_enabled,
            microphone_device_id,
            speaker_device_id,
        )
        .await;
        let result = match joined {
            Ok(call) => call.run(command_rx, updates_tx, Some(media_effects)).await,
            Err(error) => {
                drop(updates_tx);
                Err(error)
            }
        };
        let _ = dispatcher.await;
        let _ = frame_dispatcher.await;
        let _ = ui_dispatcher.queue(move |mut object| {
            if generation.load(Ordering::Acquire) != expected {
                return;
            }
            if let Ok(mut slot) = commands.lock() {
                slot.take();
            }
            object.as_mut().set_meeting_call_busy(false);
            object.as_mut().set_meeting_call_camera_enabled(false);
            object.as_mut().set_meeting_call_screen_share_active(false);
            object.as_mut().set_meeting_call_video_frame(None);
            match result {
                Ok(()) => {
                    object
                        .as_mut()
                        .set_meeting_call_state(String::from("ended"));
                    object.as_mut().set_meeting_call_issue(String::from(""));
                }
                Err(error) => {
                    object
                        .as_mut()
                        .set_meeting_call_state(String::from("failed"));
                    object
                        .as_mut()
                        .set_meeting_call_issue(String::from(error.ui_issue_json()));
                }
            }
        });
    });
}

pub(super) fn leave_meeting(mut this: Pin<&mut backend_model::AppBackend>) {
    let commands = this.rust().meeting_call_commands.clone();
    let command = commands.lock().ok().and_then(|slot| slot.as_ref().cloned());
    if let Some(command) = command {
        let _ = command.send(MeetingCallCommand::Leave);
        this.as_mut()
            .set_meeting_call_state(String::from("leaving"));
    } else {
        this.as_mut().set_meeting_call_busy(false);
        this.as_mut().set_meeting_call_state(String::from("ended"));
    }
}

pub(super) fn set_meeting_microphone_enabled(
    this: Pin<&mut backend_model::AppBackend>,
    enabled: bool,
) {
    let commands = this.rust().meeting_call_commands.clone();
    let command = commands.lock().ok().and_then(|slot| slot.as_ref().cloned());
    if let Some(command) = command {
        let _ = command.send(MeetingCallCommand::SetMicrophone(enabled));
    }
}

pub(super) fn set_meeting_camera_enabled(this: Pin<&mut backend_model::AppBackend>, enabled: bool) {
    let commands = this.rust().meeting_call_commands.clone();
    let command = commands.lock().ok().and_then(|slot| slot.as_ref().cloned());
    if let Some(command) = command {
        let _ = command.send(MeetingCallCommand::SetCamera(enabled));
    }
}

pub(super) fn start_meeting_screen_share(
    this: Pin<&mut backend_model::AppBackend>,
    source: superiorteams_media_engine::VideoSourceId,
) {
    let commands = this.rust().meeting_call_commands.clone();
    let command = commands.lock().ok().and_then(|slot| slot.as_ref().cloned());
    if let Some(command) = command {
        let _ = command.send(MeetingCallCommand::StartScreenShare(source));
    }
}

pub(super) fn stop_meeting_screen_share(this: Pin<&mut backend_model::AppBackend>) {
    let commands = this.rust().meeting_call_commands.clone();
    let command = commands.lock().ok().and_then(|slot| slot.as_ref().cloned());
    if let Some(command) = command {
        let _ = command.send(MeetingCallCommand::StopScreenShare);
    }
}

pub(super) fn start_meeting_camera_preview(
    mut this: Pin<&mut backend_model::AppBackend>,
    camera_id: Option<String>,
) {
    let generation = this.rust().meeting_camera_preview_generation.clone();
    let media_effects = this.rust().media_effects.clone();
    let expected = generation.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
    this.as_mut()
        .set_meeting_camera_preview_state(String::from("requesting"));
    this.as_mut()
        .set_meeting_camera_preview_issue(String::from(""));
    this.as_mut().set_meeting_camera_preview_image(None);
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut()
            .set_meeting_camera_preview_state(String::from("error"));
        this.as_mut().set_meeting_camera_preview_issue(String::from(
            "Não foi possível iniciar o acesso à câmera.",
        ));
        return;
    };

    runtime.spawn(async move {
        struct CameraPreviewUpdate {
            image: Option<Arc<gpui::RenderImage>>,
            state: String,
            issue: String,
            finished: bool,
        }

        let (frame_sender, mut frame_receiver) =
            tokio::sync::mpsc::channel::<CameraPreviewUpdate>(1);
        let capture_generation = generation.clone();
        let capture = tokio::task::spawn_blocking(move || {
            let mut capture =
                match crate::infrastructure::local::media_devices::CameraPreviewCapture::open(
                    camera_id.as_deref(),
                    Some(media_effects),
                ) {
                    Ok(capture) => capture,
                    Err(error) => {
                        let _ = frame_sender.blocking_send(CameraPreviewUpdate {
                            image: None,
                            state: String::from("error"),
                            issue: error.to_string(),
                            finished: true,
                        });
                        return;
                    }
                };
            let frame_interval = std::time::Duration::from_millis(33);
            while capture_generation.load(Ordering::Acquire) == expected {
                let frame_started = std::time::Instant::now();
                match capture.next_preview_frame() {
                    Ok(Some(frame)) => {
                        let update = crate::ui::app::native_video_preview_to_render_image(frame);
                        let update = match update {
                            Some(image) => CameraPreviewUpdate {
                                image: Some(image),
                                state: String::from("ready"),
                                issue: String::new(),
                                finished: false,
                            },
                            None => CameraPreviewUpdate {
                                image: None,
                                state: String::from("error"),
                                issue: String::from("A câmera retornou um quadro inválido."),
                                finished: true,
                            },
                        };
                        let finished = update.finished;
                        if frame_sender.blocking_send(update).is_err() || finished {
                            break;
                        }
                    }
                    Ok(None) => {}
                    Err(error) => {
                        let _ = frame_sender.blocking_send(CameraPreviewUpdate {
                            image: None,
                            state: String::from("error"),
                            issue: error,
                            finished: true,
                        });
                        break;
                    }
                }
                // The engine session is polled without blocking. Keep the UI
                // preview bounded to roughly 30 updates per second.
                let elapsed = frame_started.elapsed();
                if elapsed < frame_interval {
                    std::thread::sleep(frame_interval - elapsed);
                }
            }
            let _ = capture.stop();
        });

        while let Some(update) = frame_receiver.recv().await {
            let finished = update.finished;
            let generation = generation.clone();
            let (applied_tx, applied_rx) = tokio::sync::oneshot::channel();
            let _ = ui_dispatcher.queue(move |mut object| {
                if generation.load(Ordering::Acquire) == expected {
                    object
                        .as_mut()
                        .set_meeting_camera_preview_state(update.state);
                    object
                        .as_mut()
                        .set_meeting_camera_preview_issue(update.issue);
                    object
                        .as_mut()
                        .set_meeting_camera_preview_image(update.image);
                }
                let _ = applied_tx.send(());
            });
            let _ = applied_rx.await;
            if finished {
                break;
            }
        }
        let _ = capture.await;
    });
}

pub(super) fn stop_meeting_camera_preview(mut this: Pin<&mut backend_model::AppBackend>) {
    this.rust()
        .meeting_camera_preview_generation
        .fetch_add(1, Ordering::AcqRel);
    this.as_mut()
        .set_meeting_camera_preview_state(String::from("off"));
    this.as_mut()
        .set_meeting_camera_preview_issue(String::from(""));
    this.as_mut().set_meeting_camera_preview_image(None);
}

static BACKGROUND_SELECT_GENERATION: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

pub(super) fn set_meeting_video_background(
    this: Pin<&mut backend_model::AppBackend>,
    choice: String,
) {
    use native_media_effects::{BackgroundMode, BlurIntensity, VideoControlPort};
    let expected = BACKGROUND_SELECT_GENERATION
        .fetch_add(1, Ordering::AcqRel)
        .wrapping_add(1);
    let effects = this.rust().media_effects.clone();
    match choice.as_str() {
        "" | "none" => {
            let _ = effects.video().set_virtual_background(BackgroundMode::None);
        }
        "blur" => {
            let _ = effects.video().set_background_blur(BlurIntensity::High);
        }
        "custom" => {
            // Custom file selection is applied via `set_meeting_custom_background_path`.
        }
        bg_id => {
            let bg_id = bg_id.to_owned();
            if let Some(runtime) = TOKIO_HANDLE.get().cloned() {
                runtime.spawn(async move {
                    // Instant preview from cached thumbnail while full-resolution image loads.
                    let thumb_id = bg_id.clone();
                    if let Ok(Some((tw, th, trgba))) = tokio::task::spawn_blocking(move || {
                        let option =
                            crate::infrastructure::local::meeting_backgrounds::load_cached_catalog()
                                .into_iter()
                                .find(|item| item.id == thumb_id)?;
                        let thumb_path = option.thumbnail_path?;
                        crate::infrastructure::local::meeting_backgrounds::load_custom_background_rgba(
                            &thumb_path,
                        )
                        .ok()
                    })
                    .await
                        && BACKGROUND_SELECT_GENERATION.load(Ordering::Acquire) == expected
                    {
                        let _ = effects.video().set_virtual_background(
                            BackgroundMode::ImageRgba {
                                width: tw,
                                height: th,
                                rgba: trgba,
                            },
                        );
                    }

                    let loaded = tokio::task::spawn_blocking(move || {
                        crate::infrastructure::local::meeting_backgrounds::load_full_background_rgba_blocking(
                            &bg_id,
                        )
                    })
                    .await;
                    if BACKGROUND_SELECT_GENERATION.load(Ordering::Acquire) == expected
                        && let Ok(Ok((width, height, rgba))) = loaded
                    {
                        let _ = effects.video().set_virtual_background(
                            BackgroundMode::ImageRgba {
                                width,
                                height,
                                rgba,
                            },
                        );
                    }
                });
            }
        }
    }
}

pub(super) fn set_meeting_custom_background_path(
    this: Pin<&mut backend_model::AppBackend>,
    path: std::path::PathBuf,
) {
    use native_media_effects::{BackgroundMode, VideoControlPort};
    let expected = BACKGROUND_SELECT_GENERATION
        .fetch_add(1, Ordering::AcqRel)
        .wrapping_add(1);
    let effects = this.rust().media_effects.clone();
    if let Some(runtime) = TOKIO_HANDLE.get().cloned() {
        runtime.spawn(async move {
            let loaded = tokio::task::spawn_blocking(move || {
                crate::infrastructure::local::meeting_backgrounds::load_custom_background_rgba(
                    &path,
                )
            })
            .await;
            if BACKGROUND_SELECT_GENERATION.load(Ordering::Acquire) == expected
                && let Ok(Ok((width, height, rgba))) = loaded
            {
                let _ = effects.video().set_virtual_background(
                    BackgroundMode::ImageRgba {
                        width,
                        height,
                        rgba,
                    },
                );
            }
        });
    }
}

pub(super) fn set_meeting_camera_adjustment(
    this: Pin<&mut backend_model::AppBackend>,
    name: String,
    enabled: bool,
) {
    use native_media_effects::{ColorAdjustments, VideoControlPort};
    let effects = this.rust().media_effects.clone();
    match name.as_str() {
        "auto_framing" | "AutoFraming" => {
            let _ = effects.video().set_auto_framing(enabled);
        }
        "brightness" | "AdjustBrightness" => {
            let mut color = effects.video().config().color;
            if enabled {
                color.brightness = 0.14;
                color.contrast = 1.05;
                color.gamma = 1.12;
            } else {
                color = ColorAdjustments::default();
            }
            let _ = effects.video().set_color_adjustments(color);
        }
        "soft_focus" | "SoftFocus" => {
            let strength = if enabled { 0.35 } else { 0.0 };
            let _ = effects.video().set_soft_focus(strength);
        }
        _ => {}
    }
}

pub(super) fn set_meeting_soft_focus_strength(
    this: Pin<&mut backend_model::AppBackend>,
    strength: u8,
) {
    use native_media_effects::VideoControlPort;
    let normalized = (f32::from(strength.min(100)) / 100.0).clamp(0.0, 1.0);
    let _ = this.rust().media_effects.video().set_soft_focus(normalized);
}

pub(super) fn reset_meeting_video_effects(this: Pin<&mut backend_model::AppBackend>) {
    use native_media_effects::{VideoControlPort, VideoEffectsConfig};
    let _ = this
        .rust()
        .media_effects
        .video()
        .apply_config(VideoEffectsConfig::default());
}
