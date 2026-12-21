use super::*;

fn meeting_roster_avatar_ids(roster: &serde_json::Value, current_user_id: &str) -> Vec<String> {
    let Some(participants) = roster
        .get("participants")
        .or_else(|| roster.pointer("/roster/participants"))
        .and_then(serde_json::Value::as_object)
    else {
        return Vec::new();
    };
    let current_user_key = crate::infrastructure::remote::teams::profile_photo_key(current_user_id);
    let mut ids = std::collections::HashSet::new();
    for (roster_id, row) in participants {
        let user_id = row
            .get("userId")
            .or_else(|| row.pointer("/details/userId"))
            .or_else(|| row.get("id"))
            .or_else(|| row.pointer("/details/id"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or(roster_id)
            .trim();
        if user_id.is_empty() {
            continue;
        }
        let photo_key = crate::infrastructure::remote::teams::profile_photo_key(user_id);
        if !photo_key.is_empty() && photo_key != current_user_key {
            ids.insert(photo_key);
        }
    }
    let mut ids = ids.into_iter().collect::<Vec<_>>();
    ids.sort_unstable();
    ids
}

fn trace_camera_preview_failure(generation: u64, stage: &'static str, detail: &str) {
    let normalized = detail.to_ascii_lowercase();
    let error_class = if normalized.contains("permission")
        || normalized.contains("authorization")
        || normalized.contains("denied")
        || normalized.contains("restricted")
    {
        "permission_denied"
    } else if normalized.contains("busy")
        || normalized.contains("in use")
        || normalized.contains("occupied")
        || normalized.contains("sharing violation")
        || normalized.contains("0x800700aa")
        || normalized.contains("0x80070020")
    {
        "device_busy"
    } else if normalized.contains("not found")
        || normalized.contains("unavailable")
        || normalized.contains("no camera")
        || normalized.contains("disconnected")
    {
        "device_unavailable"
    } else if normalized.contains("timeout") || normalized.contains("timed out") {
        "timeout"
    } else {
        "capture_failed"
    };

    tracing::warn!(
        target: "superior_teams::camera_preview",
        generation,
        stage,
        os = std::env::consts::OS,
        error_class,
        error = %detail,
        "camera preview failed"
    );
    crate::startup_trace::meeting_event(
        "meeting_camera_preview_error",
        generation,
        "prejoin-camera",
        &format!(
            "stage={stage} os={} error_class={error_class} detail_hash={}",
            std::env::consts::OS,
            crate::startup_trace::short_hash(detail)
        ),
    );
}

#[cfg(test)]
mod meeting_roster_avatar_tests {
    use super::meeting_roster_avatar_ids;

    #[test]
    fn roster_avatar_ids_are_normalized_deduplicated_and_exclude_local_user() {
        let roster = serde_json::json!({
            "participants": {
                "endpoint-a": {"details": {"userId": "8:orgid:USER-A"}},
                "endpoint-b": {"userId": "user-a"},
                "endpoint-local": {"id": "8:orgid:LOCAL-USER"},
                "user-b": {}
            }
        });

        assert_eq!(
            meeting_roster_avatar_ids(&roster, "8:orgid:local-user"),
            vec![String::from("user-a"), String::from("user-b"),]
        );
    }
}

async fn publish_meeting_presence_snapshot(
    snapshot: crate::infrastructure::local::database::CachedPresence,
    message_engine: Arc<tokio::sync::Mutex<Option<MessageEngine<StartupData>>>>,
    dispatcher: backend_model::UiDispatcher,
    call_generation: Arc<AtomicU64>,
    expected_call_generation: u64,
    startup_generation: Arc<AtomicU64>,
    expected_startup_generation: u64,
) {
    if call_generation.load(Ordering::Acquire) != expected_call_generation
        || startup_generation.load(Ordering::Acquire) != expected_startup_generation
    {
        return;
    }
    let availability = snapshot.availability.clone();
    let activity = snapshot.activity.clone();
    let out_of_office = snapshot.out_of_office;
    let updates = crate::startup_data::presence_updates_json(std::slice::from_ref(&snapshot));
    let ui_call_generation = call_generation.clone();
    let ui_startup_generation = startup_generation.clone();
    let _ = dispatcher.queue(move |mut object| {
        if ui_call_generation.load(Ordering::Acquire) == expected_call_generation
            && ui_startup_generation.load(Ordering::Acquire) == expected_startup_generation
        {
            object.as_mut().queue_chat_presence_updates(updates);
            let mut current: serde_json::Value =
                serde_json::from_str(object.account_presence_json())
                    .unwrap_or_else(|_| serde_json::json!({}));
            if let Some(map) = current.as_object_mut() {
                map.insert(
                    "availability".into(),
                    serde_json::Value::String(availability),
                );
                if let Some(act) = activity {
                    map.insert("activity".into(), serde_json::Value::String(act));
                }
                map.insert("outOfOffice".into(), serde_json::Value::Bool(out_of_office));
            }
            object
                .as_mut()
                .set_account_presence_json(current.to_string());
        }
    });
    if let Some(engine) = message_engine.lock().await.clone()
        && call_generation.load(Ordering::Acquire) == expected_call_generation
        && startup_generation.load(Ordering::Acquire) == expected_startup_generation
        && let Err(error) = engine.save_interactive_presence(vec![snapshot]).await
    {
        eprintln!(
            "[teams-presence] call status cache write failed: {}",
            error.code
        );
    }
}

async fn manage_meeting_presence(
    auth: AuthService,
    user_id: String,
    mut call_state: tokio::sync::watch::Receiver<String>,
    message_engine: Arc<tokio::sync::Mutex<Option<MessageEngine<StartupData>>>>,
    dispatcher: backend_model::UiDispatcher,
    call_generation: Arc<AtomicU64>,
    expected_call_generation: u64,
    startup_generation: Arc<AtomicU64>,
    expected_startup_generation: u64,
    operation: String,
    appear_offline: bool,
) {
    if appear_offline {
        return;
    }
    let mut presence_active = false;
    let mut renew_at = tokio::time::Instant::now() + std::time::Duration::from_secs(3 * 60 * 60);
    let mut retry_at = tokio::time::Instant::now();
    loop {
        if call_generation.load(Ordering::Acquire) != expected_call_generation {
            break;
        }
        let state = call_state.borrow_and_update().clone();
        if matches!(state.as_str(), "ended" | "failed" | "idle") {
            break;
        }
        if state == "connected" && !presence_active {
            let set_result =
                match crate::infrastructure::remote::teams_presence::set_call_endpoint_presence(
                    &auth, "Busy", "InACall",
                )
                .await
                {
                    Ok(()) => Ok(()),
                    Err(_) => {
                        crate::infrastructure::remote::graph_presence_write::set_call_presence(
                            &auth, &user_id,
                        )
                        .await
                    }
                };
            match set_result {
                Ok(()) => {
                    presence_active = true;
                    renew_at =
                        tokio::time::Instant::now() + std::time::Duration::from_secs(3 * 60 * 60);
                    crate::startup_trace::meeting_event(
                        "meeting_presence",
                        expected_call_generation,
                        &operation,
                        "phase=set outcome=ok state=busy_in_a_call",
                    );
                    let optimistic = crate::infrastructure::local::database::CachedPresence {
                        user_id: user_id.clone(),
                        availability: "Busy".to_owned(),
                        activity: Some("InACall".to_owned()),
                        out_of_office: false,
                        observed_at: chrono::Utc::now().timestamp_millis().max(0) as u64,
                        last_seen_at: None,
                    };
                    publish_meeting_presence_snapshot(
                        optimistic,
                        message_engine.clone(),
                        dispatcher.clone(),
                        call_generation.clone(),
                        expected_call_generation,
                        startup_generation.clone(),
                        expected_startup_generation,
                    )
                    .await;
                    if let Ok(snapshots) = crate::infrastructure::remote::teams_presence::lookup(
                        &auth,
                        std::slice::from_ref(&user_id),
                    )
                    .await
                        && let Some(snapshot) = snapshots.into_iter().next()
                    {
                        publish_meeting_presence_snapshot(
                            snapshot,
                            message_engine.clone(),
                            dispatcher.clone(),
                            call_generation.clone(),
                            expected_call_generation,
                            startup_generation.clone(),
                            expected_startup_generation,
                        )
                        .await;
                    }
                }
                Err(error) => {
                    retry_at = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
                    crate::startup_trace::meeting_event(
                        "meeting_presence",
                        expected_call_generation,
                        &operation,
                        &format!(
                            "phase=set outcome=error error_hash={}",
                            crate::startup_trace::short_hash(&error)
                        ),
                    );
                    eprintln!("[teams-presence] call status update failed: {error}");
                }
            }
        }

        if presence_active {
            tokio::select! {
                changed = call_state.changed() => {
                    if changed.is_err() {
                        break;
                    }
                }
                _ = tokio::time::sleep_until(renew_at) => {
                    if call_generation.load(Ordering::Acquire) != expected_call_generation {
                        break;
                    }
                    renew_at = tokio::time::Instant::now()
                        + std::time::Duration::from_secs(3 * 60 * 60);
                    let renew_result = match crate::infrastructure::remote::teams_presence::set_call_endpoint_presence(
                        &auth,
                        "Busy",
                        "InACall",
                    )
                    .await
                    {
                        Ok(()) => Ok(()),
                        Err(_) => {
                            crate::infrastructure::remote::graph_presence_write::set_call_presence(
                                &auth, &user_id,
                            )
                            .await
                        }
                    };
                    if let Err(error) = renew_result {
                        eprintln!("[teams-presence] call status renewal failed: {error}");
                    }
                }
            }
        } else if state == "connected" {
            tokio::select! {
                changed = call_state.changed() => {
                    if changed.is_err() {
                        break;
                    }
                }
                _ = tokio::time::sleep_until(retry_at) => {}
            }
        } else if call_state.changed().await.is_err() {
            break;
        }
    }

    if call_generation.load(Ordering::Acquire) != expected_call_generation {
        return;
    }
    if presence_active {
        let reset_result =
            match crate::infrastructure::remote::teams_presence::set_call_endpoint_presence(
                &auth,
                "Available",
                "Available",
            )
            .await
            {
                Ok(()) => Ok(true),
                Err(_) => {
                    crate::infrastructure::remote::graph_presence_write::clear_call_presence(
                        &auth, &user_id,
                    )
                    .await
                }
            };
        match reset_result {
            Ok(true) => {
                let refreshed = match crate::infrastructure::remote::teams_presence::lookup(
                    &auth,
                    std::slice::from_ref(&user_id),
                )
                .await
                {
                    Ok(snapshots) if !snapshots.is_empty() => snapshots.into_iter().next(),
                    _ => {
                        crate::infrastructure::remote::teams_presence::graph_current_user_presence(
                            &auth, &user_id,
                        )
                        .await
                        .ok()
                    }
                };
                if let Some(snapshot) = refreshed {
                    publish_meeting_presence_snapshot(
                        snapshot,
                        message_engine,
                        dispatcher,
                        call_generation,
                        expected_call_generation,
                        startup_generation,
                        expected_startup_generation,
                    )
                    .await;
                }
            }
            Ok(false) => {}
            Err(error) => eprintln!("[teams-presence] call status reset failed: {error}"),
        }
    }
}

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
    let startup_generation = this.rust().startup_generation.clone();
    let calendar_sync_coordinator = this.rust().calendar_sync_coordinator.clone();
    let expected = generation.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
    let expected_startup_generation = startup_generation.load(Ordering::Acquire);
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
        if !force_refresh {
            let read_revision = calendar_sync_coordinator.revision();
            if let Ok(Some(delta_range)) = database
                .delta_calendar_range(starts_at.clone(), ends_at.clone())
                .await
            {
                let result_revision = calendar_sync_coordinator.revision();
                if result_revision == read_revision {
                    let json = calendar_events_ui_json(&delta_range, zone);
                    let cached_generation = generation.clone();
                    let cached_sync = calendar_sync_coordinator.clone();
                    let _ = ui_dispatcher.queue(move |mut object| {
                        if cached_generation.load(Ordering::Acquire) == expected {
                            if cached_sync.revision() == result_revision {
                                object.as_mut().set_calendar_events_json(String::from(json));
                            }
                            object.as_mut().set_calendar_busy(false);
                        }
                    });
                    return;
                }
            }
        }
        let cache_read_revision = calendar_sync_coordinator.revision();
        let cached = database
            .cached_calendar_range(starts_at.clone(), ends_at.clone())
            .await;
        let cache_result_revision = calendar_sync_coordinator.revision();
        if cache_result_revision == cache_read_revision
            && let Ok(Some(snapshot)) = &cached
        {
            let json = calendar_events_ui_json(&snapshot.range, zone);
            let fresh = snapshot.fresh;
            let cached_generation = generation.clone();
            let cached_sync = calendar_sync_coordinator.clone();
            let _ = ui_dispatcher.queue(move |mut object| {
                if cached_generation.load(Ordering::Acquire) == expected {
                    if cached_sync.revision() == cache_result_revision {
                        object.as_mut().set_calendar_events_json(String::from(json));
                    }
                    if fresh && !force_refresh {
                        object.as_mut().set_calendar_busy(false);
                    }
                }
            });
            if fresh && !force_refresh {
                return;
            }
        }
        let observed_calendar_revision = calendar_sync_coordinator.revision();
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
                let _calendar_sync_guard = calendar_sync_coordinator.lock().await;
                let still_current = startup_generation.load(Ordering::Acquire)
                    == expected_startup_generation
                    && generation.load(Ordering::Acquire) == expected
                    && calendar_sync_coordinator.revision() == observed_calendar_revision;
                if !still_current {
                    eprintln!("[calendar-cache] range result skipped after newer calendar state");
                    Ok(None)
                } else {
                    if let Err(error) = database
                        .save_calendar_range(starts_at, ends_at, range.clone())
                        .await
                    {
                        tracing::warn!(
                            target: "superior_teams::calendar",
                            event = "calendar_cache_persist_failed",
                            code = %error.code,
                            detail = %error.message,
                            "[calendar-cache] persist-failed code={} detail={}",
                            error.code,
                            error.message,
                        );
                        eprintln!(
                            "[calendar-cache] persist-failed code={} detail={}",
                            error.code, error.message
                        );
                    }
                    Ok(Some(calendar_events_ui_json(&range, zone)))
                }
            }
            Err(error) => Err(error),
        };
        let _ = ui_dispatcher.queue(move |mut object| {
            if generation.load(Ordering::Acquire) != expected {
                return;
            }
            object.as_mut().set_calendar_busy(false);
            match result {
                Ok(Some(json)) => {
                    object.as_mut().set_calendar_events_json(String::from(json));
                    object.as_mut().set_calendar_issue(String::from(""));
                }
                Ok(None) => {}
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

pub(super) fn load_calendar_attendees(this: Pin<&mut backend_model::AppBackend>, event_id: String) {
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

pub(super) fn load_meeting_prejoin_roster(
    this: Pin<&mut backend_model::AppBackend>,
    event_id: String,
    join_url: String,
) {
    let event_id = event_id.to_string();
    let join_url = join_url.to_string();
    let auth = this.rust().auth.clone();
    let authz_cache = this.rust().authz_cache.clone();
    let generation = this.rust().meeting_prejoin_roster_generation.clone();
    let expected = generation.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
    let startup_generation = this.rust().startup_generation.clone();
    let expected_startup = startup_generation.load(Ordering::Acquire);
    let realtime_hub = this
        .rust()
        .realtime_hub
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let cached_identity =
        crate::application::meeting_call::identity_from_profile_json(this.profile_json());
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        return;
    };
    let operation = format!(
        "meeting-prejoin-roster-{}",
        crate::startup_trace::short_hash(&event_id)
    );
    runtime.spawn(async move {
        let result = crate::application::meeting_call::load_prejoin_roster_with_hub(
            auth,
            authz_cache,
            realtime_hub,
            cached_identity,
            expected,
            &operation,
            &join_url,
        )
        .await;
        let value = match result {
            Ok((participants, count)) => serde_json::json!({
                "eventId": event_id,
                "joinUrl": join_url,
                "participants": participants,
                "count": count,
                "issue": "",
            }),
            Err(error) => serde_json::json!({
                "eventId": event_id,
                "joinUrl": join_url,
                "participants": [],
                "count": null,
                "issue": error.ui_issue_json(),
            }),
        };
        let _ = ui_dispatcher.queue(move |mut object| {
            if generation.load(Ordering::Acquire) == expected
                && startup_generation.load(Ordering::Acquire) == expected_startup
            {
                object.as_mut().set_meeting_prejoin_roster_json(
                    serde_json::to_string(&value).unwrap_or_else(|_| "{}".into()),
                );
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
    // A new request must produce a state transition even when Graph returns
    // the same free/busy rows as the previous date's request.
    this.as_mut()
        .set_calendar_availability_json(String::from("{}"));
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

pub(super) fn search_calendar_cache(this: Pin<&mut backend_model::AppBackend>, query: String) {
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

pub(super) fn load_calendar_categories(this: Pin<&mut backend_model::AppBackend>) {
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

pub(super) fn load_calendar_working_hours(this: Pin<&mut backend_model::AppBackend>) {
    let auth = this.rust().auth.clone();
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        return;
    };
    runtime.spawn(async move {
        let result = StartupData::new(auth).calendar_working_hours().await;
        let hours = match result {
            Ok(hours) => hours,
            Err(error) => {
                tracing::debug!(error = %error, "calendar working hours unavailable; using Monday-Friday fallback");
                return;
            }
        };
        let value = serde_json::to_string(&hours).unwrap_or_else(|_| "{}".into());
        let _ = ui_dispatcher.queue(move |mut object| {
            object.as_mut().set_calendar_working_hours_json(value);
        });
    });
}

pub(super) fn load_calendar_activity(
    this: Pin<&mut backend_model::AppBackend>,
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

pub(super) fn prepare_instant_meeting_authorization(this: Pin<&mut backend_model::AppBackend>) {
    let Some(runtime) = TOKIO_HANDLE.get() else {
        return;
    };
    let auth = this.rust().auth.clone();
    let cache = this.rust().authz_cache.clone();
    let generation = this.rust().startup_generation.clone();
    let expected = generation.load(Ordering::Acquire);
    runtime.spawn(async move {
        if generation.load(Ordering::Acquire) != expected {
            return;
        }
        let started = std::time::Instant::now();
        let outcome = if cache.get(&auth).await.is_ok() {
            "ready"
        } else {
            "unavailable"
        };
        if generation.load(Ordering::Acquire) == expected {
            crate::startup_trace::meeting_event(
                "meeting_phase",
                expected,
                "meet-now-warmup",
                &format!(
                    "phase=authorization_warmup elapsed_us={} outcome={outcome}",
                    started.elapsed().as_micros(),
                ),
            );
        }
    });
}

pub(super) fn create_instant_meeting(
    mut this: Pin<&mut backend_model::AppBackend>,
    title: String,
    request_id: String,
) {
    let title = title.to_string();
    let request_id = request_id.to_string();
    let operation = format!(
        "meeting-create-{}",
        crate::startup_trace::short_hash(&request_id)
    );
    let operation_started = std::time::Instant::now();
    let generation = this.rust().meeting_generation.clone();
    let expected = generation.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
    crate::startup_trace::meeting_event(
        "meeting_flow",
        expected,
        &operation,
        &format!(
            "phase=backend_started title_chars={}",
            title.chars().count()
        ),
    );
    this.as_mut()
        .set_meeting_request_id(String::from(request_id.clone()));
    this.as_mut().set_meeting_result_json(String::from(""));
    this.as_mut().set_meeting_issue(String::from(""));
    this.as_mut().set_meeting_busy(true);

    let auth = this.rust().auth.clone();
    let authz_cache = this.rust().authz_cache.clone();
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut().set_meeting_busy(false);
        this.as_mut()
            .set_meeting_issue(String::from(crate::errors::ui_issue_json(
                "meeting_request",
            )));
        crate::startup_trace::meeting_event(
            "meeting_flow",
            expected,
            &operation,
            "phase=backend_runtime outcome=error error_code=meeting_runtime_unavailable",
        );
        return;
    };
    runtime.spawn(async move {
        let result = StartupData::new(auth)
            .with_authz_cache(authz_cache)
            .create_instant_meeting_traced(&title, expected, &operation)
            .await;
        match &result {
            Ok(_) => crate::startup_trace::meeting_event(
                "meeting_flow",
                expected,
                &operation,
                &format!(
                    "phase=remote_result elapsed_us={} outcome=ok",
                    operation_started.elapsed().as_micros()
                ),
            ),
            Err(error) => crate::startup_trace::meeting_event(
                "meeting_flow",
                expected,
                &operation,
                &format!(
                    "phase=remote_result elapsed_us={} outcome=error error_code={}",
                    operation_started.elapsed().as_micros(),
                    error.code
                ),
            ),
        }
        let _ = ui_dispatcher.queue(move |mut object| {
            if generation.load(Ordering::Acquire) != expected {
                crate::startup_trace::meeting_event(
                    "meeting_flow",
                    expected,
                    &operation,
                    "phase=backend_publish outcome=discarded reason=stale_generation",
                );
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
                    crate::startup_trace::meeting_event(
                        "meeting_flow",
                        expected,
                        &operation,
                        "phase=backend_publish outcome=ok join_url_present=true",
                    );
                }
                Err(error) => {
                    object.as_mut().set_meeting_result_json(String::from(""));
                    let issue_json = if matches!(
                        error.code.as_str(),
                        "meeting_authorization_failed" | "meeting_authorization_invalid"
                    ) {
                        crate::errors::ui_issue_json_retryable(&error.code)
                    } else {
                        error.ui_issue_json()
                    };
                    let issue_key = serde_json::from_str::<serde_json::Value>(&issue_json)
                        .ok()
                        .and_then(|value| {
                            value
                                .get("key")
                                .and_then(serde_json::Value::as_str)
                                .map(str::to_owned)
                        })
                        .unwrap_or_else(|| "errors.meeting_request".to_owned());
                    object.as_mut().set_meeting_issue(String::from(issue_json));
                    crate::startup_trace::meeting_event(
                        "meeting_flow",
                        expected,
                        &operation,
                        &format!(
                            "phase=backend_publish outcome=error error_code={} issue_key={}",
                            error.code, issue_key
                        ),
                    );
                }
            }
        });
    });
}

/// Invalidates an outstanding instant-meeting creation request. The remote
/// request may already be in flight, but its response cannot publish state or
/// trigger a join after the user cancels the pre-join flow.
pub(super) fn cancel_meeting_request(mut this: Pin<&mut backend_model::AppBackend>) {
    this.rust()
        .meeting_generation
        .fetch_add(1, Ordering::AcqRel);
    this.as_mut().set_meeting_busy(false);
    this.as_mut().set_meeting_issue(String::new());
    this.as_mut().set_meeting_result_json(String::new());
    this.as_mut().set_meeting_request_id(String::new());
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
    transfer_other_devices: bool,
    request_id: String,
) {
    let join_url = join_url.to_string();
    let meeting_data_text = meeting_data_json.to_string();
    let audio_mode = audio_mode.to_string();
    let camera_device_id = camera_device_id.clone();
    let microphone_device_id = microphone_device_id.clone();
    let speaker_device_id = speaker_device_id.clone();
    let request_id = request_id.to_string();
    let operation = format!(
        "meeting-join-{}",
        crate::startup_trace::short_hash(&request_id)
    );
    this.as_mut().set_meeting_call_request_id(request_id);
    let operation_started = std::time::Instant::now();
    crate::startup_trace::meeting_event(
        "meeting_started",
        crate::startup_trace::generation(),
        &operation,
        &format!(
            "phase=join_request audio_mode={} camera_enabled={} microphone_enabled={}",
            audio_mode, camera_enabled, microphone_enabled
        ),
    );
    let meeting_data = if meeting_data_text.trim().is_empty() {
        None
    } else {
        match serde_json::from_str::<serde_json::Value>(&meeting_data_text) {
            Ok(value) if value.is_object() => Some(value),
            _ => {
                crate::startup_trace::meeting_event(
                    "meeting_phase",
                    crate::startup_trace::generation(),
                    &operation,
                    "phase=meeting_data_parse outcome=error error_code=meeting_request",
                );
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
    crate::startup_trace::meeting_event(
        "meeting_join_generation",
        expected,
        &operation,
        "phase=join_request",
    );
    let commands = this.rust().meeting_call_commands.clone();
    if let Some(previous) = commands.lock().ok().and_then(|mut slot| slot.take()) {
        let _ = previous.send(MeetingCallCommand::Leave);
    }
    let (command_tx, command_rx) = tokio::sync::mpsc::unbounded_channel();
    if let Ok(mut slot) = commands.lock() {
        *slot = Some(command_tx);
    }
    this.as_mut()
        .set_meeting_call_state(String::from("starting"));
    this.as_mut().set_meeting_call_issue(String::from(""));
    this.as_mut().set_meeting_call_microphone_enabled(false);
    this.as_mut().set_meeting_call_camera_state(false, false);
    this.as_mut()
        .set_meeting_call_roster_json(String::from("{\"participants\":{}}"));
    this.as_mut().set_meeting_call_media_status_json(String::from(
        "{\"recording\":false,\"transcribing\":false,\"recordingAudioOnly\":false,\"recordingPending\":false,\"recordingError\":null,\"consentRequired\":false,\"captionsEnabled\":false,\"captionsStarting\":false,\"captionsError\":null,\"captions\":[]}",
    ));
    this.as_mut().set_meeting_call_screen_share_active(false);
    this.as_mut().set_meeting_call_video_frame(None);
    this.as_mut().set_meeting_call_busy(true);

    let incoming_registry = this.rust().active_incoming_ring.clone();
    let incoming_call_id = meeting_data
        .as_ref()
        .and_then(|data| data.get("_incomingCallId"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    let auth = this.rust().auth.clone();
    let authz_cache = this.rust().authz_cache.clone();
    let realtime_hub = this
        .rust()
        .realtime_hub
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let cached_identity =
        crate::application::meeting_call::identity_from_profile_json(this.profile_json());
    let other_device_tracker = this.rust().other_device_call_tracker.clone();
    let startup_generation = this.rust().startup_generation.clone();
    let expected_startup = startup_generation.load(Ordering::Acquire);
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
        crate::startup_trace::meeting_event(
            "meeting_phase",
            expected,
            &operation,
            "phase=join_request outcome=error error_code=meeting_runtime_unavailable",
        );
        return;
    };
    let active_thread_override = meeting_data
        .as_ref()
        .and_then(|d| d.get("_threadId"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    {
        let tracker = other_device_tracker.clone();
        let active_url = join_url.clone();
        let active_thread = active_thread_override.clone();
        let dispatcher = ui_dispatcher.clone();
        let start_gen = startup_generation.clone();
        runtime.spawn(async move {
            let mut guard = tracker.lock().await;
            if guard.set_local_active(Some(&active_url), active_thread.as_deref()) {
                let next = guard.current_banner_call();
                drop(guard);
                super::publish_other_device_banner_snapshot(
                    next,
                    &dispatcher,
                    &start_gen,
                    expected_startup,
                );
            }
        });
    }

    let media_effects = this.rust().media_effects.clone();
    let avatar_startup_data = StartupData::new(auth.clone());
    let avatar_message_engine = this.rust().message_engine.clone();
    let current_user_id = serde_json::from_str::<serde_json::Value>(this.profile_json())
        .ok()
        .and_then(|profile| {
            profile
                .get("id")
                .or_else(|| profile.get("userId"))
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_default();
    let appear_offline = serde_json::from_str::<serde_json::Value>(this.account_presence_json())
        .ok()
        .and_then(|presence| {
            presence
                .get("availability")
                .and_then(serde_json::Value::as_str)
                .map(|value| {
                    matches!(
                        value.trim().to_ascii_lowercase().as_str(),
                        "offline" | "appearoffline"
                    )
                })
        })
        .unwrap_or(false);
    let dispatcher_runtime = runtime.clone();
    let dispatcher_operation = operation.clone();
    runtime.spawn(async move {
        let (updates_tx, mut updates_rx) =
            crate::application::meeting_call::meeting_call_update_channel(64);
        let (presence_state_tx, presence_state_rx) =
            tokio::sync::watch::channel(String::from("starting"));
        let presence_task = dispatcher_runtime.spawn(manage_meeting_presence(
            auth.clone(),
            current_user_id.clone(),
            presence_state_rx,
            avatar_message_engine.clone(),
            ui_dispatcher.clone(),
            generation.clone(),
            expected,
            startup_generation.clone(),
            expected_startup,
            operation.clone(),
            appear_offline,
        ));
        let update_generation = generation.clone();
        let update_thread = ui_dispatcher.clone();
        let mut video_frames = updates_rx.subscribe_video_frames();
        let mut participant_video_frames = updates_rx.subscribe_participant_video_frames();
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
        let participant_frame_generation = generation.clone();
        let participant_frame_thread = ui_dispatcher.clone();
        let participant_frame_dispatcher = dispatcher_runtime.spawn(async move {
            // Keep allocation identity alive without retaining the raw pixels.
            // A naked address can be reused for another frame after conversion.
            let mut cached_frames: HashMap<
                String,
                (std::sync::Weak<crate::application::meeting_call::MeetingVideoFrame>, Arc<gpui::RenderImage>),
            > = HashMap::new();
            #[cfg(feature = "dev-profiling")]
            let trace_video_latency = crate::startup_trace::meeting_enabled();
            #[cfg(feature = "dev-profiling")]
            let mut publish_to_conversion_samples =
                crate::application::meeting_call::VideoLatencySamples::default();
            #[cfg(feature = "dev-profiling")]
            let mut conversion_samples =
                crate::application::meeting_call::VideoLatencySamples::default();
            #[cfg(feature = "dev-profiling")]
            let mut ui_apply_samples =
                crate::application::meeting_call::VideoLatencySamples::default();
            #[cfg(feature = "dev-profiling")]
            let mut latency_window_started_at = std::time::Instant::now();
            #[cfg(feature = "dev-profiling")]
            let mut converted_frames = 0_u64;
            while participant_video_frames.changed().await.is_ok() {
                let frames = participant_video_frames.borrow_and_update().clone();
                let mut rendered = HashMap::with_capacity(frames.len());
                let mut next_cache = HashMap::with_capacity(frames.len());
                for (participant_id, frame) in frames {
                    let frame_identity = Arc::downgrade(&frame);
                    #[cfg(feature = "dev-profiling")]
                    let frame_published_at = frame.received_at;
                    let image = cached_frames
                        .get(&participant_id)
                        .filter(|(cached_identity, _)| cached_identity.ptr_eq(&frame_identity))
                        .map(|(_, image)| image.clone());
                    let image = match image {
                        Some(image) => Some(image),
                        None => {
                            #[cfg(feature = "dev-profiling")]
                            if trace_video_latency {
                                publish_to_conversion_samples
                                    .record(frame_published_at.elapsed());
                            }
                            #[cfg(feature = "dev-profiling")]
                            let conversion_started_at = std::time::Instant::now();
                            let image = tokio::task::spawn_blocking(move || {
                                crate::ui::app::meeting_video_to_render_image(frame)
                            })
                            .await
                            .ok()
                            .flatten();
                            #[cfg(feature = "dev-profiling")]
                            if trace_video_latency {
                                conversion_samples.record(conversion_started_at.elapsed());
                            }
                            #[cfg(feature = "dev-profiling")]
                            {
                                converted_frames = converted_frames.saturating_add(1);
                            }
                            image
                        }
                    };
                    if let Some(image) = image {
                        #[cfg(feature = "dev-profiling")]
                        crate::dev_profiling::video_image_converted(
                            expected, &participant_id, image.id.0, frame_published_at,
                        );
                        rendered.insert(participant_id.clone(), image.clone());
                        next_cache.insert(participant_id, (frame_identity, image));
                    }
                }
                cached_frames = next_cache;
                let generation = participant_frame_generation.clone();
                let (applied_tx, applied_rx) = tokio::sync::oneshot::channel();
                #[cfg(feature = "dev-profiling")]
                let ui_apply_started_at = std::time::Instant::now();
                let _ = participant_frame_thread.queue(move |mut object| {
                    if generation.load(Ordering::Acquire) == expected {
                        object
                            .as_mut()
                            .set_meeting_call_participant_video_frames(rendered);
                    }
                    let _ = applied_tx.send(());
                });
                let _ = applied_rx.await;
                #[cfg(feature = "dev-profiling")]
                if trace_video_latency {
                    ui_apply_samples.record(ui_apply_started_at.elapsed());
                    if latency_window_started_at.elapsed() >= std::time::Duration::from_secs(5) {
                        crate::startup_trace::meeting_event(
                            "meeting_video_ui_window",
                            expected,
                            "participant-video",
                            &format!(
                                "converted_frames={converted_frames} publish_to_conversion=[{}] conversion=[{}] ui_queue_apply=[{}]",
                                publish_to_conversion_samples.summary(),
                                conversion_samples.summary(),
                                ui_apply_samples.summary(),
                            ),
                        );
                        converted_frames = 0;
                        latency_window_started_at = std::time::Instant::now();
                    }
                }
            }
        });
        let avatar_startup_data = avatar_startup_data.clone();
        let avatar_message_engine = avatar_message_engine.clone();
        let avatar_call_generation = generation.clone();
        let avatar_startup_generation = startup_generation.clone();
        let avatar_update_thread = update_thread.clone();
        let avatar_runtime = dispatcher_runtime.clone();
        let current_user_id = current_user_id.clone();
        let dispatcher_presence_state_tx = presence_state_tx.clone();
        let requested_avatar_ids = Arc::new(tokio::sync::Mutex::new(HashSet::new()));
        let dispatcher = dispatcher_runtime.spawn(async move {
            while let Some(update) = updates_rx.recv().await {
                if update.kind == "state"
                    && let Some(state) = update.data.get("value").and_then(serde_json::Value::as_str)
                {
                    dispatcher_presence_state_tx.send_replace(state.to_owned());
                }
                // Only updates consumed by AppBackend need to cross onto the
                // GPUI thread. RTC packet telemetry and track notifications
                // have no UI consumer; queueing a no-op entity update for each
                // packet can starve roster and media-state updates during a call.
                if !matches!(
                    update.kind.as_str(),
                    "state"
                        | "roster"
                        | "network"
                        | "reactions"
                        | "mediaState"
                        | "screenShare"
                        | "issue"
                ) {
                    continue;
                }
                if update.kind == "roster" {
                    let avatar_ids = {
                        let mut requested = requested_avatar_ids.lock().await;
                        meeting_roster_avatar_ids(&update.data, &current_user_id)
                            .into_iter()
                            .filter(|id| requested.insert(id.clone()))
                            .collect::<Vec<_>>()
                    };
                    for avatar_batch in avatar_ids.chunks(64).map(<[String]>::to_vec) {
                        let startup_data = avatar_startup_data.clone();
                        let message_engine = avatar_message_engine.clone();
                        let requested_avatar_ids = requested_avatar_ids.clone();
                        let call_generation = avatar_call_generation.clone();
                        let startup_generation = avatar_startup_generation.clone();
                        let ui_dispatcher = avatar_update_thread.clone();
                        avatar_runtime.spawn(async move {
                            let Some(engine) = message_engine.lock().await.clone() else {
                                let mut requested = requested_avatar_ids.lock().await;
                                for id in &avatar_batch {
                                    requested.remove(id);
                                }
                                return;
                            };
                            let cached = match engine
                                .cached_profile_photos(avatar_batch.clone())
                                .await
                            {
                                Ok(cached) => cached,
                                Err(error) => {
                                    eprintln!(
                                        "[meeting-avatar] participant photo cache lookup failed code={}",
                                        error.code
                                    );
                                    let mut requested = requested_avatar_ids.lock().await;
                                    for id in &avatar_batch {
                                        requested.remove(id);
                                    }
                                    return;
                                }
                            };
                            let missing = avatar_batch
                                .iter()
                                .into_iter()
                                .filter(|id| !cached.contains_key(*id))
                                .cloned()
                                .collect::<Vec<_>>();
                            let mut photos = cached;
                            let mut retry_ids = Vec::new();
                            if !missing.is_empty() {
                                match startup_data.chat_avatar_photos(missing.clone()).await {
                                    Ok(fetched) => {
                                        if let Err(error) =
                                            engine.save_profile_photos(fetched.clone()).await
                                        {
                                            eprintln!(
                                                "[meeting-avatar] participant photo cache failed code={}",
                                                error.code
                                            );
                                        }
                                        photos.extend(fetched);
                                    }
                                    Err(error) => {
                                        eprintln!(
                                            "[meeting-avatar] participant photo lookup failed code={}",
                                            error.code
                                        );
                                        retry_ids.extend(missing);
                                    }
                                }
                            }
                            if !retry_ids.is_empty() {
                                let mut requested = requested_avatar_ids.lock().await;
                                for id in retry_ids {
                                    requested.remove(&id);
                                }
                            }
                            if call_generation.load(Ordering::Acquire) != expected
                                || startup_generation.load(Ordering::Acquire) != expected_startup
                            {
                                return;
                            }
                            let profile_updates =
                                crate::infrastructure::remote::teams::chat_profile_photo_updates_json(
                                    &photos,
                                );
                            if profile_updates == "{}" {
                                return;
                            }
                            let call_generation = call_generation.clone();
                            let startup_generation = startup_generation.clone();
                            let _ = ui_dispatcher.queue(move |mut object| {
                                if call_generation.load(Ordering::Acquire) == expected
                                    && startup_generation.load(Ordering::Acquire)
                                        == expected_startup
                                {
                                    object
                                        .as_mut()
                                        .queue_chat_profile_updates(profile_updates);
                                }
                            });
                        });
                    }
                }
                match update.kind.as_str() {
                    "state" => crate::startup_trace::meeting_event(
                        "meeting_state",
                        expected,
                        &dispatcher_operation,
                        &format!(
                            "state={} since_request_us={}",
                            update.data["value"].as_str().unwrap_or("unknown"),
                            operation_started.elapsed().as_micros()
                        ),
                    ),
                    "issue" => crate::startup_trace::meeting_event(
                        "meeting_issue",
                        expected,
                        &dispatcher_operation,
                        &format!(
                            "error_code={} since_request_us={}",
                            update.data["code"].as_str().unwrap_or("meeting_request"),
                            operation_started.elapsed().as_micros()
                        ),
                    ),
                    _ => {}
                }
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
                                    object.as_mut().set_meeting_call_camera_state(false, false);
                                    object.as_mut().set_meeting_call_video_frame(None);
                                    object.as_mut().set_meeting_call_reactions_json("[]".into());
                                    object.as_mut().set_meeting_call_media_status_json(String::from(
                                        "{\"recording\":false,\"transcribing\":false,\"recordingAudioOnly\":false,\"recordingPending\":false,\"recordingError\":null,\"consentRequired\":false,\"captionsEnabled\":false,\"captionsStarting\":false,\"captionsError\":null,\"captions\":[]}",
                                    ));
                                } else if state == "starting" {
                                    object.as_mut().set_meeting_call_reactions_json("[]".into());
                                    object.as_mut().set_meeting_call_media_status_json(String::from(
                                        "{\"recording\":false,\"transcribing\":false,\"recordingAudioOnly\":false,\"recordingPending\":false,\"recordingError\":null,\"consentRequired\":false,\"captionsEnabled\":false,\"captionsStarting\":false,\"captionsError\":null,\"captions\":[]}",
                                    ));
                                }
                            }
                            "roster" => {
                                if let Some(participants) = update
                                    .data
                                    .get("participants")
                                    .and_then(serde_json::Value::as_object)
                                {
                                    let ids: Vec<String> = participants
                                        .values()
                                        .filter_map(|p| {
                                            p.get("userId")
                                                .or_else(|| p.get("id"))
                                                .and_then(serde_json::Value::as_str)
                                                .map(str::to_owned)
                                        })
                                        .collect();
                                    if !ids.is_empty() {
                                        object.as_mut().watch_presence_users(ids);
                                    }
                                }
                                object.as_mut().set_meeting_call_roster_json(String::from(
                                    serde_json::to_string(&update.data)
                                        .unwrap_or_else(|_| "{\"participants\":{}}".into()),
                                ))
                            }
                            "network" => {
                                object.as_mut().set_meeting_call_network_json(String::from(
                                    serde_json::to_string(&update.data)
                                        .unwrap_or_else(|_| "{}".into()),
                                ))
                            }
                            "mediaStatus" => {
                                object.as_mut().set_meeting_call_media_status_json(String::from(
                                    serde_json::to_string(&update.data)
                                        .unwrap_or_else(|_| "{}".into()),
                                ))
                            }
                            "reactions" => {
                                let reactions = if update.data.is_array() {
                                    serde_json::to_string(&update.data)
                                        .unwrap_or_else(|_| "[]".into())
                                } else {
                                    String::from("[]")
                                };
                                object.as_mut().set_meeting_call_reactions_json(reactions);
                            }
                            "mediaState" => {
                                object.as_mut().set_meeting_call_microphone_enabled(
                                    update.data["microphoneEnabled"].as_bool().unwrap_or(false),
                                );
                                object.as_mut().set_meeting_call_camera_state(
                                    update.data["cameraEnabled"].as_bool().unwrap_or(false),
                                    update.data["cameraRequested"].as_bool().unwrap_or(false),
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

        let setup_started = std::time::Instant::now();
        let incoming = if let Some(call_id) = incoming_call_id {
            super::backend_incoming::claim_for_answer(&incoming_registry,&call_id,&ui_dispatcher,&startup_generation,expected_startup).await.map(Some)
        } else { Ok(None) };
        let joined = match incoming {
            Ok(incoming) => MeetingCall::join_traced(
                auth,
                authz_cache,
                realtime_hub,
                cached_identity,
                expected,
                &operation,
                &join_url,
                meeting_data,
                &audio_mode,
                camera_enabled,
                camera_device_id,
                microphone_enabled,
                microphone_device_id,
                speaker_device_id,
                transfer_other_devices,
                incoming,
            )
            .await,
            Err(error) => Err(error),
        };
        let result = match joined {
            Ok(call) => {
                crate::startup_trace::meeting_event(
                    "meeting_phase",
                    expected,
                    &operation,
                    &format!(
                        "phase=join_setup elapsed_us={} outcome=ok",
                        setup_started.elapsed().as_micros()
                    ),
                );
                let run_started = std::time::Instant::now();
                let result = call.run(command_rx, updates_tx, Some(media_effects)).await;
                match &result {
                    Ok(()) => crate::startup_trace::meeting_event(
                        "meeting_phase",
                        expected,
                        &operation,
                        &format!(
                            "phase=call_run elapsed_us={} outcome=ok",
                            run_started.elapsed().as_micros()
                        ),
                    ),
                    Err(error) => crate::startup_trace::meeting_event(
                        "meeting_phase",
                        expected,
                        &operation,
                        &format!(
                            "phase=call_run elapsed_us={} outcome=error error_code={}",
                            run_started.elapsed().as_micros(),
                            error.code
                        ),
                    ),
                }
                result
            }
            Err(error) => {
                crate::startup_trace::meeting_event(
                    "meeting_phase",
                    expected,
                    &operation,
                    &format!(
                        "phase=join_setup elapsed_us={} outcome=error error_code={}",
                        setup_started.elapsed().as_micros(),
                        error.code
                    ),
                );
                drop(updates_tx);
                Err(error)
            }
        };
        presence_state_tx.send_replace(if result.is_ok() {
            String::from("ended")
        } else {
            String::from("failed")
        });
        let _ = dispatcher.await;
        let _ = frame_dispatcher.await;
        let _ = participant_frame_dispatcher.await;
        {
            let mut guard = other_device_tracker.lock().await;
            if guard.set_local_active(None, None) {
                let next = guard.current_banner_call();
                drop(guard);
                super::publish_other_device_banner_snapshot(
                    next,
                    &ui_dispatcher,
                    &startup_generation,
                    expected_startup,
                );
            }
        }
        match &result {
            Ok(()) => crate::startup_trace::meeting_event(
                "meeting_complete",
                expected,
                &operation,
                &format!(
                    "outcome=ok since_request_us={}",
                    operation_started.elapsed().as_micros()
                ),
            ),
            Err(error) => crate::startup_trace::meeting_event(
                "meeting_complete",
                expected,
                &operation,
                &format!(
                    "outcome=error error_code={} since_request_us={}",
                    error.code,
                    operation_started.elapsed().as_micros()
                ),
            ),
        }
        let _ = ui_dispatcher.queue(move |mut object| {
            if generation.load(Ordering::Acquire) != expected {
                return;
            }
            if let Ok(mut slot) = commands.lock() {
                slot.take();
            }
            object.as_mut().set_meeting_call_busy(false);
            object.as_mut().set_meeting_call_camera_state(false, false);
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
        drop(presence_task);
    });
}

pub(super) fn leave_meeting(this: Pin<&mut backend_model::AppBackend>) {
    teardown_meeting(this, MeetingCallCommand::Leave);
}

pub(super) fn end_meeting_for_all(mut this: Pin<&mut backend_model::AppBackend>) {
    if this.meeting_call_state() == "leaving" {
        return;
    }
    let commands = this.rust().meeting_call_commands.clone();
    let command = commands.lock().ok().and_then(|slot| slot.as_ref().cloned());
    let Some(command) = command else {
        this.as_mut().set_meeting_call_busy(false);
        this.as_mut().set_meeting_call_state(String::from("ended"));
        return;
    };
    let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
    if command
        .send(MeetingCallCommand::EndForAll(reply_tx))
        .is_err()
    {
        this.as_mut().set_meeting_call_busy(false);
        this.as_mut().set_meeting_call_state(String::from("ended"));
        return;
    }
    let dispatcher = this.ui_dispatcher();
    let tracker = this.rust().other_device_call_tracker.clone();
    let start_gen = this.rust().startup_generation.clone();
    let expected = start_gen.load(Ordering::Acquire);
    let camera_gen = this.rust().meeting_call_camera_access_generation.clone();
    let mic_gen = this
        .rust()
        .meeting_call_microphone_access_generation
        .clone();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        return;
    };
    runtime.spawn(async move {
        match reply_rx.await {
            Ok(Ok(())) => {
                camera_gen.fetch_add(1, Ordering::AcqRel);
                mic_gen.fetch_add(1, Ordering::AcqRel);
                let ui_start_gen = start_gen.clone();
                let _ = dispatcher.queue(move |mut object| {
                    if ui_start_gen.load(Ordering::Acquire) != expected {
                        return;
                    }
                    object
                        .as_mut()
                        .set_meeting_call_state(String::from("leaving"));
                });
                let mut guard = tracker.lock().await;
                if guard.set_local_active(None, None) {
                    let next = guard.current_banner_call();
                    drop(guard);
                    super::publish_other_device_banner_snapshot(
                        next,
                        &dispatcher,
                        &start_gen,
                        expected,
                    );
                }
            }
            Ok(Err(error)) => {
                let issue = error.message;
                let _ = dispatcher.queue(move |mut object| {
                    if start_gen.load(Ordering::Acquire) != expected {
                        return;
                    }
                    object.as_mut().set_meeting_issue(issue);
                });
            }
            Err(_) => {
                let _ = dispatcher.queue(move |mut object| {
                    if start_gen.load(Ordering::Acquire) != expected {
                        return;
                    }
                    object.as_mut().set_meeting_issue(String::from(
                        "Não foi possível encerrar a reunião para todos.",
                    ));
                });
            }
        }
    });
}

fn teardown_meeting(
    mut this: Pin<&mut backend_model::AppBackend>,
    command_kind: MeetingCallCommand,
) {
    // A second Leave (for example, the window-close event arriving after the
    // toolbar action) must not enqueue another teardown or invalidate pending
    // local media permission work while the first teardown is in flight.
    if this.meeting_call_state() == "leaving" {
        return;
    }
    this.rust()
        .meeting_call_camera_access_generation
        .fetch_add(1, Ordering::AcqRel);
    this.rust()
        .meeting_call_microphone_access_generation
        .fetch_add(1, Ordering::AcqRel);
    let commands = this.rust().meeting_call_commands.clone();
    // Keep the sender registered until the call worker finishes closing media
    // and signaling so an unconfirmed leave can still be retried.
    let command = commands.lock().ok().and_then(|slot| slot.as_ref().cloned());
    if let Some(command) = command {
        let _ = command.send(command_kind);
        this.as_mut()
            .set_meeting_call_state(String::from("leaving"));
    } else {
        this.as_mut().set_meeting_call_busy(false);
        this.as_mut().set_meeting_call_state(String::from("ended"));
    }
    let tracker = this.rust().other_device_call_tracker.clone();
    let dispatcher = this.ui_dispatcher();
    let start_gen = this.rust().startup_generation.clone();
    let expected = start_gen.load(Ordering::Acquire);
    if let Some(runtime) = TOKIO_HANDLE.get().cloned() {
        runtime.spawn(async move {
            let mut guard = tracker.lock().await;
            if guard.set_local_active(None, None) {
                let next = guard.current_banner_call();
                drop(guard);
                super::publish_other_device_banner_snapshot(
                    next,
                    &dispatcher,
                    &start_gen,
                    expected,
                );
            }
        });
    }
}

pub(super) fn set_meeting_microphone_enabled(
    mut this: Pin<&mut backend_model::AppBackend>,
    enabled: bool,
) {
    let commands = this.rust().meeting_call_commands.clone();
    let command = commands.lock().ok().and_then(|slot| slot.as_ref().cloned());
    let Some(command) = command else {
        crate::startup_trace::meeting_event(
            "meeting_media_command",
            crate::startup_trace::generation(),
            "meeting-backend",
            "kind=microphone outcome=ignored reason=no_active_call_command",
        );
        return;
    };

    crate::startup_trace::meeting_event(
        "meeting_media_command",
        crate::startup_trace::generation(),
        "meeting-backend",
        &format!("kind=microphone outcome=requested enabled={enabled}"),
    );

    let access_generation = this
        .rust()
        .meeting_call_microphone_access_generation
        .clone();
    if !enabled {
        access_generation.fetch_add(1, Ordering::AcqRel);
    }

    #[cfg(target_os = "macos")]
    if enabled {
        let call_generation = this.rust().meeting_call_generation.clone();
        let expected_call = call_generation.load(Ordering::Acquire);
        let expected_access = access_generation
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        let ui_dispatcher = this.ui_dispatcher();
        this.as_mut().set_meeting_call_issue(String::from(""));
        let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
            this.as_mut()
                .set_meeting_call_issue(String::from(crate::errors::ui_issue_json(
                    "meeting_microphone",
                )));
            return;
        };

        runtime.spawn(async move {
            let request_call_generation = call_generation.clone();
            let request_access_generation = access_generation.clone();
            let result = tokio::task::spawn_blocking(move || {
                crate::infrastructure::local::media_devices::request_meeting_microphone_access(
                    || {
                        request_call_generation.load(Ordering::Acquire) == expected_call
                            && request_access_generation.load(Ordering::Acquire) == expected_access
                    },
                )
            })
            .await;

            let permission_outcome = match &result {
                Ok(Ok(true)) => String::from("granted"),
                Ok(Ok(false)) => String::from("cancelled"),
                Ok(Err(code)) => format!("error error_code={code}"),
                Err(_) => String::from("worker_error"),
            };
            crate::startup_trace::meeting_event(
                "meeting_media_permission",
                expected_call,
                "meeting-backend",
                &format!("kind=microphone outcome={permission_outcome}"),
            );

            if call_generation.load(Ordering::Acquire) != expected_call
                || access_generation.load(Ordering::Acquire) != expected_access
            {
                return;
            }

            match result {
                Ok(Ok(true)) => {
                    let send_failed = command
                        .send(MeetingCallCommand::SetMicrophone(true))
                        .is_err();
                    crate::startup_trace::meeting_event(
                        "meeting_media_command",
                        expected_call,
                        "meeting-backend",
                        &format!(
                            "kind=microphone stage=queue outcome={}",
                            if send_failed { "closed" } else { "queued" }
                        ),
                    );
                    if send_failed {
                        let issue_generation = call_generation.clone();
                        let _ = ui_dispatcher.queue(move |mut object| {
                            if issue_generation.load(Ordering::Acquire) == expected_call {
                                object.as_mut().set_meeting_call_issue(String::from(
                                    crate::errors::ui_issue_json("meeting_microphone"),
                                ));
                            }
                        });
                    }
                }
                Ok(Ok(false)) => {}
                _ => {
                    let issue_generation = call_generation.clone();
                    let _ = ui_dispatcher.queue(move |mut object| {
                        if issue_generation.load(Ordering::Acquire) == expected_call {
                            object.as_mut().set_meeting_call_issue(String::from(
                                crate::errors::ui_issue_json("meeting_microphone"),
                            ));
                        }
                    });
                }
            }
        });
        return;
    }

    if enabled {
        this.as_mut().set_meeting_call_issue(String::from(""));
    }
    if command
        .send(MeetingCallCommand::SetMicrophone(enabled))
        .is_err()
    {
        this.as_mut()
            .set_meeting_call_issue(String::from(crate::errors::ui_issue_json(
                "meeting_microphone",
            )));
    }
}

pub(super) fn set_meeting_camera_enabled(
    mut this: Pin<&mut backend_model::AppBackend>,
    enabled: bool,
) {
    let commands = this.rust().meeting_call_commands.clone();
    let command = commands.lock().ok().and_then(|slot| slot.as_ref().cloned());
    let Some(command) = command else {
        crate::startup_trace::meeting_event(
            "meeting_media_command",
            crate::startup_trace::generation(),
            "meeting-backend",
            "kind=camera outcome=ignored reason=no_active_call_command",
        );
        return;
    };

    crate::startup_trace::meeting_event(
        "meeting_media_command",
        crate::startup_trace::generation(),
        "meeting-backend",
        &format!("kind=camera outcome=requested enabled={enabled}"),
    );

    let access_generation = this.rust().meeting_call_camera_access_generation.clone();
    if !enabled {
        access_generation.fetch_add(1, Ordering::AcqRel);
    }

    #[cfg(target_os = "macos")]
    if enabled {
        let call_generation = this.rust().meeting_call_generation.clone();
        let expected_call = call_generation.load(Ordering::Acquire);
        let expected_access = access_generation
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        let ui_dispatcher = this.ui_dispatcher();
        this.as_mut().set_meeting_call_issue(String::from(""));
        let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
            this.as_mut()
                .set_meeting_call_issue(String::from(crate::errors::ui_issue_json(
                    "meeting_camera_open",
                )));
            return;
        };

        runtime.spawn(async move {
            let request_call_generation = call_generation.clone();
            let request_access_generation = access_generation.clone();
            let result = tokio::task::spawn_blocking(move || {
                crate::infrastructure::local::media_devices::request_meeting_camera_access(|| {
                    request_call_generation.load(Ordering::Acquire) == expected_call
                        && request_access_generation.load(Ordering::Acquire) == expected_access
                })
            })
            .await;

            let permission_outcome = match &result {
                Ok(Ok(true)) => String::from("granted"),
                Ok(Ok(false)) => String::from("cancelled"),
                Ok(Err(code)) => format!("error error_code={code}"),
                Err(_) => String::from("worker_error"),
            };
            crate::startup_trace::meeting_event(
                "meeting_media_permission",
                expected_call,
                "meeting-backend",
                &format!("kind=camera outcome={permission_outcome}"),
            );

            if call_generation.load(Ordering::Acquire) != expected_call
                || access_generation.load(Ordering::Acquire) != expected_access
            {
                return;
            }

            match result {
                Ok(Ok(true)) => {
                    let send_failed = command.send(MeetingCallCommand::SetCamera(true)).is_err();
                    crate::startup_trace::meeting_event(
                        "meeting_media_command",
                        expected_call,
                        "meeting-backend",
                        &format!(
                            "kind=camera stage=queue outcome={}",
                            if send_failed { "closed" } else { "queued" }
                        ),
                    );
                    if send_failed {
                        let issue_generation = call_generation.clone();
                        let _ = ui_dispatcher.queue(move |mut object| {
                            if issue_generation.load(Ordering::Acquire) == expected_call {
                                object.as_mut().set_meeting_call_issue(String::from(
                                    crate::errors::ui_issue_json("meeting_camera_start"),
                                ));
                            }
                        });
                    }
                }
                Ok(Ok(false)) => {}
                _ => {
                    let issue_generation = call_generation.clone();
                    let _ = ui_dispatcher.queue(move |mut object| {
                        if issue_generation.load(Ordering::Acquire) == expected_call {
                            object.as_mut().set_meeting_call_issue(String::from(
                                crate::errors::ui_issue_json("meeting_camera_open"),
                            ));
                        }
                    });
                }
            }
        });
        return;
    }

    if enabled {
        this.as_mut().set_meeting_call_issue(String::from(""));
    }
    if command
        .send(MeetingCallCommand::SetCamera(enabled))
        .is_err()
    {
        this.as_mut()
            .set_meeting_call_issue(String::from(crate::errors::ui_issue_json(
                "meeting_camera_start",
            )));
    }
}

pub(super) fn start_meeting_screen_share(
    this: Pin<&mut backend_model::AppBackend>,
    selection: crate::domain::media::ScreenShareSelection,
) {
    let Some(source) = crate::application::meeting_call::resolve_screen_share_source(selection)
    else {
        return;
    };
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
        trace_camera_preview_failure(
            expected,
            "runtime",
            "camera preview async runtime is unavailable",
        );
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
            let started = std::time::Instant::now();
            #[cfg(target_os = "macos")]
            match crate::infrastructure::local::media_devices::request_meeting_camera_access(|| {
                capture_generation.load(Ordering::Acquire) == expected
            }) {
                Ok(true) => {}
                Ok(false) => return,
                Err(issue) => {
                    trace_camera_preview_failure(expected, "permission", &issue);
                    let _ = frame_sender.blocking_send(CameraPreviewUpdate {
                        image: None,
                        state: String::from("error"),
                        issue,
                        finished: true,
                    });
                    return;
                }
            }
            if capture_generation.load(Ordering::Acquire) != expected {
                return;
            }
            let mut capture =
                match crate::infrastructure::local::media_devices::CameraPreviewCapture::open(
                    camera_id.as_deref(),
                    Some(media_effects),
                ) {
                    Ok(capture) => capture,
                    Err(error) => {
                        trace_camera_preview_failure(expected, "capture_open", &error);
                        let _ = frame_sender.blocking_send(CameraPreviewUpdate {
                            image: None,
                            state: String::from("error"),
                            issue: error.to_string(),
                            finished: true,
                        });
                        return;
                    }
                };
            if capture_generation.load(Ordering::Acquire) != expected {
                let _ = capture.stop();
                return;
            }
            let frame_interval = std::time::Duration::from_millis(33);
            let mut first_frame_sent = false;
            let mut last_frame_at = std::time::Instant::now();
            let mut reported_gap = false;
            while capture_generation.load(Ordering::Acquire) == expected {
                let frame_started = std::time::Instant::now();
                match capture.next_preview_frame() {
                    Ok(Some(frame)) => {
                        let gap = last_frame_at.elapsed();
                        last_frame_at = std::time::Instant::now();
                        if !first_frame_sent || reported_gap || gap.as_millis() >= 500 {
                            crate::startup_trace::meeting_event(
                                "meeting_camera_preview",
                                expected,
                                "prejoin-camera",
                                &format!(
                                    "phase={} elapsed_us={} frame_gap_us={}",
                                    if first_frame_sent {
                                        "frame_resumed"
                                    } else {
                                        "first_frame"
                                    },
                                    started.elapsed().as_micros(),
                                    gap.as_micros()
                                ),
                            );
                            reported_gap = false;
                        }
                        let frame =
                            crate::application::meeting_call::video_preview_frame_data(frame);
                        let update = crate::ui::app::media_video_preview_to_render_image(frame);
                        let update = match update {
                            Some(image) => CameraPreviewUpdate {
                                image: Some(image),
                                state: String::from("ready"),
                                issue: String::new(),
                                finished: false,
                            },
                            None => {
                                let issue =
                                    String::from("camera returned an invalid preview frame");
                                trace_camera_preview_failure(
                                    expected,
                                    "preview_frame_validation",
                                    &issue,
                                );
                                CameraPreviewUpdate {
                                    image: None,
                                    state: String::from("error"),
                                    issue,
                                    finished: true,
                                }
                            }
                        };
                        if update.finished {
                            let _ = frame_sender.blocking_send(update);
                            break;
                        }
                        first_frame_sent = true;
                        // Keep capture and shutdown independent of GPUI paint
                        // when the bounded preview queue is already full.
                        if matches!(
                            frame_sender.try_send(update),
                            Err(tokio::sync::mpsc::error::TrySendError::Closed(_))
                        ) {
                            break;
                        }
                    }
                    Ok(None) => {
                        let gap = last_frame_at.elapsed();
                        if !reported_gap && gap.as_millis() >= 500 {
                            reported_gap = true;
                            crate::startup_trace::meeting_event(
                                "meeting_camera_preview",
                                expected,
                                "prejoin-camera",
                                &format!(
                                    "phase=waiting_for_frames frame_gap_us={}",
                                    gap.as_micros()
                                ),
                            );
                        }
                        // The native capture API is non-blocking. On Linux the
                        // camera delivers at 30 fps, so an 8 ms wait keeps the
                        // queue responsive while avoiding 250–1000 empty polls
                        // per second when the next frame is not ready.
                        let poll_wait = if cfg!(target_os = "linux") {
                            8
                        } else if first_frame_sent {
                            4
                        } else {
                            1
                        };
                        std::thread::sleep(std::time::Duration::from_millis(poll_wait));
                        continue;
                    }
                    Err(error) => {
                        trace_camera_preview_failure(expected, "capture_frame", &error);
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
            crate::startup_trace::meeting_event(
                "meeting_camera_preview",
                expected,
                "prejoin-camera",
                &format!("phase=stopped elapsed_us={}", started.elapsed().as_micros()),
            );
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
        "blur_portrait" => {
            let _ = effects.video().set_background_blur(BlurIntensity::Medium);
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
                                rgba: trgba.into(),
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
                                rgba: rgba.into(),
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
                let _ = effects
                    .video()
                    .set_virtual_background(BackgroundMode::ImageRgba {
                        width,
                        height,
                        rgba: rgba.into(),
                    });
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
        "auto_framing" | "AutoFraming" | "autoFraming" => {
            let _ = effects.video().set_auto_framing(enabled);
        }
        "brightness" | "AdjustBrightness" => {
            let mut color = effects.video().config().color;
            if enabled {
                color.brightness = 0.08;
                color.contrast = 1.06;
                color.saturation = 1.06;
                color.gamma = 1.32;
            } else {
                color = ColorAdjustments::default();
            }
            let _ = effects.video().set_color_adjustments(color);
        }
        "soft_focus" | "SoftFocus" | "softFocus" => {
            let strength = if enabled { 0.50 } else { 0.0 };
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
