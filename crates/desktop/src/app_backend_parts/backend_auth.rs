use super::*;

fn take_startup_plan(
    result: &mut Result<Option<PreparedLocalStartup>, AuthError>,
    ui_snapshot_applied: Arc<crate::application::bootstrap::StartupUiReadinessBarrier>,
) -> Option<StartupPlan> {
    let bootstrap = &mut result.as_mut().ok()?.as_mut()?.bootstrap;
    let presence_watch_ids = crate::startup_data::chat_presence_ids_with_current_user(
        &bootstrap.conversations,
        Some(&bootstrap.profile.id),
    );
    Some(StartupPlan {
        initial_presence_ids: std::mem::take(&mut bootstrap.initial_presence_refresh_ids),
        presence_watch_ids,
        user_id: bootstrap.profile.id.clone(),
        ui_snapshot_applied: Some(ui_snapshot_applied),
    })
}

fn decode_startup_avatars_in_background(
    sources: Vec<String>,
    dispatcher: backend_model::UiDispatcher,
    startup_generation: Arc<AtomicU64>,
    expected_generation: u64,
) {
    if sources.is_empty() {
        return;
    }
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        return;
    };
    let avatar_predecode_future = async move {
        let images =
            crate::app_backend::predecode_startup_avatar_images(sources, expected_generation).await;
        if images.is_empty() {
            return;
        }
        let _ = dispatcher.queue(move |mut object| {
            if startup_generation.load(Ordering::Acquire) == expected_generation {
                object.as_mut().set_startup_avatar_images(images);
            }
        });
    };
    runtime.spawn(crate::dev_profiling::in_span(
        "startup.avatar_predecode",
        avatar_predecode_future,
    ));
}

pub(super) fn initialize(mut this: Pin<&mut backend_model::AppBackend>) {
    if this.rust().initialized {
        return;
    }
    this.as_mut().rust_mut().initialized = true;
    this.as_mut().set_busy(true);
    this.as_mut().rust_mut().startup_avatar_images = Arc::new(Vec::new());
    this.as_mut().set_startup_ready(false);
    this.as_mut().set_current_user_photo(String::from(""));
    this.as_mut().set_chat_sections_saving(false);
    this.as_mut().set_chat_sections_issue(String::from(""));
    let auth = this.rust().auth.clone();
    let database_slot = this.rust().database.clone();
    let engine_slot = this.rust().message_engine.clone();
    let user_id_slot = this.rust().current_user_id.clone();
    let selected_chat_id_state = this.rust().selected_chat_id_state.clone();
    let selection_generation = this.rust().selection_generation.clone();
    let background_sync_abort = this.rust().background_chat_sync_abort.clone();
    let realtime_stop = this.rust().realtime_stop.clone();
    let authz_cache = this.rust().authz_cache.clone();
    let realtime_hub = this.rust().realtime_hub.clone();
    let presence_manager = this.rust().presence_manager.clone();
    let active_incoming_ring = this.rust().active_incoming_ring.clone();
    let calendar_reminder_notify = this.rust().calendar_reminder_notify.clone();
    let calendar_sync_coordinator = this.rust().calendar_sync_coordinator.clone();
    let activity_feed_snapshot = this.rust().activity_feed_snapshot.clone();
    let other_device_call_tracker = this.rust().other_device_call_tracker.clone();
    let startup_generation = this.rust().startup_generation.clone();
    let ui_snapshot_applied = this.rust().startup_ui_readiness.clone();
    let calendar_generation = this.rust().calendar_generation.clone();
    let expected_generation = startup_generation
        .fetch_add(1, Ordering::AcqRel)
        .wrapping_add(1);
    crate::startup_trace::set_generation(expected_generation);
    let startup_operation = crate::startup_trace::next_operation("session-restore");
    crate::startup_trace::event(
        "startup_initialization_started",
        expected_generation,
        &startup_operation,
        "",
    );
    let startup_data = StartupData::with_caches(
        auth.clone(),
        this.rust().teams_media_token_cache.clone(),
        authz_cache.clone(),
    );
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        eprintln!("[startup] Tokio runtime unavailable during session restoration");
        this.as_mut().set_busy(false);
        this.as_mut()
            .set_startup_error(String::from(crate::errors::ui_issue_json(
                "auth_exchange_unavailable",
            )));
        this.as_mut().set_auth_state(AUTH_ERROR);
        this.set_auth_error_code(1);
        return;
    };
    if !this.rust().reauth_watcher_started {
        this.as_mut().rust_mut().reauth_watcher_started = true;
        let mut reauth_rx = auth.subscribe_reauth();
        let reauth_dispatcher = ui_dispatcher.clone();
        runtime.spawn(async move {
            let initial = *reauth_rx.borrow_and_update();
            if initial {
                let _ = reauth_dispatcher.queue(move |mut object| {
                    object.as_mut().set_reauth_required(true);
                });
            }
            while reauth_rx.changed().await.is_ok() {
                let required = *reauth_rx.borrow_and_update();
                let _ = reauth_dispatcher.queue(move |mut object| {
                    object.as_mut().set_reauth_required(required);
                });
            }
        });
    }
    let startup_future = async move {
        crate::startup_trace::event(
            "session_restore_started",
            expected_generation,
            &startup_operation,
            "",
        );
        if let Some(previous) = realtime_stop
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            let _ = previous.send(true);
        }
        if let Some(previous) = background_sync_abort
            .lock()
            .expect("background chat sync abort lock")
            .take()
        {
            previous.abort();
        }
        *engine_slot.lock().await = None;
        *database_slot.lock().await = None;
        *user_id_slot.lock().await = None;
        let (session, bound_account_id) =
            tokio::join!(auth.restore_session(), auth.cached_account_id());
        let mut result = match session {
            Ok(true) => {
                crate::startup_trace::event(
                    "session_restored",
                    expected_generation,
                    &startup_operation,
                    "authenticated=true",
                );
                // Keep the shell in its startup state until the account-bound
                // local snapshot is ready. Marking the session authenticated
                // here starts session warmup with an empty chat catalog and
                // exposes an empty frame before bootstrap_local publishes it.
                match bound_account_id {
                    Ok(account_id) => prepare_local_startup(
                        &auth,
                        account_id,
                        &startup_data,
                        &database_slot,
                        &engine_slot,
                        &user_id_slot,
                        expected_generation,
                    )
                    .await
                    .map(Some),
                    Err(error) => Err(error),
                }
            }
            Ok(false) => {
                crate::startup_trace::event(
                    "session_restored",
                    expected_generation,
                    &startup_operation,
                    "authenticated=false",
                );
                Ok(None)
            }
            Err(error) => Err(error),
        };
        if startup_generation.load(Ordering::Acquire) != expected_generation {
            return;
        }
        let startup_plan = take_startup_plan(&mut result, ui_snapshot_applied);
        let startup_avatar_sources = match result.as_mut() {
            Ok(Some(prepared)) => std::mem::take(&mut prepared.startup_avatar_sources),
            _ => Vec::new(),
        };
        let refresh_engine = engine_slot.lock().await.clone();
        let calendar_database = database_slot.lock().await.clone();
        if let Ok(Some(prepared)) = result.as_ref() {
            *activity_feed_snapshot.lock().await =
                prepared.bootstrap.activity_feed_snapshot.clone();
        }
        let refresh_thread = ui_dispatcher.clone();
        let _ = ui_dispatcher.queue(move |mut object| {
            if object
                .rust()
                .startup_generation
                .load(Ordering::Acquire)
                != expected_generation
            {
                return;
            }
            object.as_mut().set_busy(false);
            match result {
                Ok(Some(prepared)) => {
                    let PreparedLocalStartup {
                        bootstrap,
                        conversation_rows,
                        section_rows,
                        message_rows,
                        ..
                    } = prepared;
                    let bootstrap_activity_unread = bootstrap.activity_feed_snapshot.bell_count();
                    let bootstrap_chat_unread = bootstrap.chat_unread_count;
                    let local_snapshot_ready = bootstrap.local_snapshot_ready;
                    let startup_conversation_count = bootstrap.conversations.len();
                    let startup_message_count = bootstrap.initial_messages.len();
                    object.as_mut().set_hidden_chat_ids(bootstrap.hidden_chat_ids);
                    object.as_mut().set_selected_chat_id(String::from(
                        bootstrap.selected_chat_id.as_deref().unwrap_or_default(),
                    ));
                    crate::startup_trace::row_update(
                        "state_updated",
                        expected_generation,
                        &startup_operation,
                        "local_bootstrap",
                        object.conversations_json(),
                        &conversation_rows,
                    );
                    crate::startup_trace::sample(
                        "state_hydration_completed",
                        expected_generation,
                        &startup_operation,
                        &format!(
                            "source=local_bootstrap conversation_count={} message_count={} has_more_older={}",
                            bootstrap.conversations.len(),
                            bootstrap.initial_messages.len(),
                            bootstrap.initial_messages_has_more_older
                        ),
                    );
                    object
                        .as_mut()
                        .set_conversations_json(conversation_rows);
                    object
                        .as_mut()
                        .set_chat_sections_json(section_rows);
                    object
                        .as_mut()
                        .queue_chat_profile_updates(String::from(bootstrap.profiles_json));
                    object
                        .as_mut()
                        .queue_chat_custom_avatar_updates(String::from(bootstrap.custom_avatars_json));
                    object
                        .as_mut()
                        .queue_chat_presence_updates(bootstrap.presence_updates_json);
                    object.as_mut().clear_typing_snapshot();
                    object
                        .as_mut()
                        .set_current_user_photo(String::from(bootstrap.current_user_photo));
                    object
                        .as_mut()
                        .set_messages_json(message_rows);
                    object
                        .as_mut()
                        .set_has_more_older_messages(bootstrap.initial_messages_has_more_older);
                    object.as_mut().set_profile_json(String::from(
                        serde_json::to_string(&bootstrap.profile).unwrap_or_else(|_| "{}".into()),
                    ));
                    object
                        .as_mut()
                        .set_rail_unread_counts(bootstrap_chat_unread, bootstrap_activity_unread);
                    object.as_mut().set_startup_error(String::from(""));
                    object.as_mut().set_sync_ready(true);
                    object.as_mut().set_has_more_chats(false);
                    object.as_mut().set_auth_state(AUTHENTICATED);
                    object.as_mut().set_auth_error_code(0);
                    object.as_mut().set_startup_ready(local_snapshot_ready);
                    crate::startup_trace::sample(
                        "startup_ready",
                        expected_generation,
                        &startup_operation,
                        &format!(
                            "source=local_snapshot conversation_count={} selected_chat_messages={}",
                            startup_conversation_count,
                            startup_message_count,
                        ),
                    );
                }
                Ok(None) => {
                    object.as_mut().set_rail_unread_counts(0, 0);
                    object.as_mut().set_sync_ready(false);
                    object.as_mut().set_startup_ready(false);
                    object.as_mut().set_auth_state(AUTH_ANONYMOUS);
                    object.as_mut().set_auth_error_code(0);
                }
                Err(error) => {
                    eprintln!("[startup] authenticated session data bootstrap failed: {error}");
                    object
                        .as_mut()
                        .set_startup_error(String::from(error.ui_issue_json()));
                    object.as_mut().set_startup_ready(false);
                    object
                        .as_mut()
                        .set_auth_state(startup_failure_auth_state(&error));
                    object
                        .as_mut()
                        .set_auth_error_code(startup_failure_error_code(&error));
                }
            }
        });
        decode_startup_avatars_in_background(
            startup_avatar_sources,
            ui_dispatcher.clone(),
            startup_generation.clone(),
            expected_generation,
        );
        if let (Some(engine), Some(startup_plan)) = (refresh_engine, startup_plan) {
            let realtime_ctx = RealtimeRuntimeContext {
                authz_cache,
                realtime_hub,
                presence_manager,
                active_incoming_ring,
                startup_data: startup_data.clone(),
                database: calendar_database.clone(),
                reminder_notify: calendar_reminder_notify,
                calendar_sync_coordinator,
                activity_feed_snapshot,
                other_device_call_tracker,
                live_meeting_monitor: Arc::new(tokio::sync::Mutex::new(
                    crate::application::live_meeting_monitor::LiveMeetingMonitor::new(),
                )),
            };
            refresh_catalog_in_background(
                auth.clone(),
                engine,
                startup_data.clone(),
                calendar_database,
                refresh_thread,
                startup_generation,
                expected_generation,
                calendar_generation,
                selected_chat_id_state,
                selection_generation,
                background_sync_abort,
                realtime_stop,
                realtime_ctx,
                startup_plan,
            )
            .await;
        }
    };
    runtime.spawn(crate::dev_profiling::in_span(
        "app.session_restore_startup",
        startup_future,
    ));
}

pub(super) fn retry_startup(mut this: Pin<&mut backend_model::AppBackend>) {
    if *this.busy() {
        return;
    }
    this.as_mut().rust_mut().initialized = false;
    this.as_mut().set_busy(true);
    this.as_mut().set_startup_error(String::from(""));
    this.as_mut().set_auth_error_code(0);
    this.as_mut().initialize();
}

pub(super) fn sign_in(this: Pin<&mut backend_model::AppBackend>) {
    start_sign_in(this, false);
}

pub(super) fn restart_sign_in(this: Pin<&mut backend_model::AppBackend>) {
    start_sign_in(this, true);
}

fn start_sign_in(mut this: Pin<&mut backend_model::AppBackend>, restart: bool) {
    if *this.busy() {
        return;
    }
    this.as_mut().set_busy(true);
    this.as_mut().set_auth_error_code(0);
    this.as_mut().set_startup_error(String::from(""));
    this.as_mut().set_current_user_photo(String::from(""));
    this.as_mut().rust_mut().startup_avatar_images = Arc::new(Vec::new());
    this.as_mut().set_auth_url(String::from(""));
    this.as_mut().set_auth_user_code(String::from(""));
    this.as_mut().set_auth_verification_uri(String::from(""));
    let auth = this.rust().auth.clone();
    let teams_media_token_cache = this.rust().teams_media_token_cache.clone();
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut().set_busy(false);
        eprintln!("[auth] Tokio runtime unavailable when starting sign-in");
        this.as_mut()
            .set_startup_error(String::from(crate::errors::ui_issue_json(
                "auth_exchange_unavailable",
            )));
        this.set_auth_error_code(1);
        return;
    };
    let sign_in_future = async move {
        teams_media_token_cache.clear().await;
        let result = if restart {
            auth.restart_sign_in().await
        } else {
            auth.begin_sign_in().await
        };
        let _ = ui_dispatcher.queue(move |mut object| {
            object.as_mut().set_busy(false);
            match result {
                Ok(login) => {
                    object.as_mut().set_auth_url(login.browser_url);
                    object.as_mut().set_auth_user_code(login.user_code);
                    object
                        .as_mut()
                        .set_auth_verification_uri(login.verification_uri);
                    object.as_mut().set_auth_error_code(0);
                    object.as_mut().set_startup_error(String::from(""));
                    object.as_mut().complete_sign_in();
                }
                Err(error) if error.code == "auth_cancelled" => return,
                Err(error) => {
                    let action = if restart { "restart" } else { "begin" };
                    eprintln!("[auth] could not {action} Microsoft sign-in: {error}");
                    object.as_mut().set_incoming_call_json(String::new());
                    object.as_mut().set_other_device_call_json(String::new());
                    object.as_mut().set_live_meetings_json(String::from("[]"));
                    object.as_mut().set_auth_url(String::from(""));
                    object.as_mut().set_auth_user_code(String::from(""));
                    object.as_mut().set_auth_verification_uri(String::from(""));
                    object
                        .as_mut()
                        .set_startup_error(String::from(error.ui_issue_json()));
                    object.as_mut().set_auth_error_code(auth_error_code(&error));
                }
            }
        });
    };
    runtime.spawn(crate::dev_profiling::in_span(
        "auth.begin_interactive_login",
        sign_in_future,
    ));
}

/// Retry the existing session silently before opening any authentication UI.
pub(super) fn reauthenticate(mut this: Pin<&mut backend_model::AppBackend>) {
    if *this.busy() || *this.reauth_in_progress() || this.rust().auth_state != AUTHENTICATED {
        return;
    }
    this.as_mut().set_reauth_in_progress(true);
    this.as_mut().set_auth_error_code(0);
    this.as_mut().set_startup_error(String::new());
    this.as_mut().set_auth_url(String::new());
    this.as_mut().set_auth_user_code(String::new());
    this.as_mut().set_auth_verification_uri(String::new());
    complete_in_session_reauth(this, true);
}

/// Forces the running Teams realtime transport to reconnect immediately.
/// When no hub is available, fall back to the existing silent session recovery.
pub(super) fn reconnect_teams(mut this: Pin<&mut backend_model::AppBackend>) {
    if this.rust().auth_state != AUTHENTICATED || *this.teams_reconnect_in_progress() {
        return;
    }
    let hub = this
        .rust()
        .realtime_hub
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    if hub.is_some_and(|hub| hub.reconnect_now()) {
        this.as_mut().set_teams_reconnect_in_progress(true);
        return;
    }
    this.as_mut().set_teams_reconnect_in_progress(false);
    reauthenticate(this);
}

fn begin_interactive_reauthentication(mut this: Pin<&mut backend_model::AppBackend>) {
    this.as_mut().set_reauth_in_progress(true);
    this.as_mut().set_auth_error_code(0);
    this.as_mut().set_startup_error(String::new());
    this.as_mut().set_auth_url(String::from(""));
    this.as_mut().set_auth_user_code(String::from(""));
    this.as_mut().set_auth_verification_uri(String::from(""));
    let auth = this.rust().auth.clone();
    let teams_media_token_cache = this.rust().teams_media_token_cache.clone();
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut().set_reauth_in_progress(false);
        return;
    };
    runtime.spawn(async move {
        teams_media_token_cache.clear().await;
        let result = auth.begin_reauthenticate().await;
        let _ = ui_dispatcher.queue(move |mut object| match result {
            Ok(login) => {
                object.as_mut().set_auth_url(login.browser_url);
                object.as_mut().set_auth_user_code(login.user_code);
                object
                    .as_mut()
                    .set_auth_verification_uri(login.verification_uri);
                object.as_mut().complete_sign_in();
            }
            Err(error) if error.code == "auth_cancelled" => {
                object.as_mut().set_reauth_in_progress(false);
            }
            Err(error) => {
                eprintln!("[auth] could not begin Microsoft reauthentication: {error}");
                object.as_mut().set_reauth_in_progress(false);
                object.as_mut().set_auth_error_code(auth_error_code(&error));
                object
                    .as_mut()
                    .set_startup_error(String::from(error.ui_issue_json()));
                object.as_mut().set_auth_url(String::from(""));
                object.as_mut().set_auth_user_code(String::from(""));
                object.as_mut().set_auth_verification_uri(String::from(""));
            }
        });
    });
}

pub(super) fn complete_sign_in(mut this: Pin<&mut backend_model::AppBackend>) {
    if *this.busy() {
        return;
    }
    let is_in_session_reauth =
        this.rust().auth_state == AUTHENTICATED && *this.reauth_in_progress();
    if is_in_session_reauth {
        complete_in_session_reauth(this, false);
        return;
    }
    this.rust()
        .calendar_attendees_generation
        .fetch_add(1, Ordering::AcqRel);
    let meeting_prejoin_roster_generation = this.rust().meeting_prejoin_roster_generation.clone();
    meeting_prejoin_roster_generation.fetch_add(1, Ordering::AcqRel);
    this.as_mut().set_busy(true);
    this.as_mut().set_auth_error_code(0);
    let auth = this.rust().auth.clone();
    let teams_media_token_cache = this.rust().teams_media_token_cache.clone();
    let database_slot = this.rust().database.clone();
    let engine_slot = this.rust().message_engine.clone();
    let user_id_slot = this.rust().current_user_id.clone();
    let selected_chat_id_state = this.rust().selected_chat_id_state.clone();
    let selection_generation = this.rust().selection_generation.clone();
    let background_sync_abort = this.rust().background_chat_sync_abort.clone();
    let realtime_stop = this.rust().realtime_stop.clone();
    let authz_cache = this.rust().authz_cache.clone();
    let realtime_hub = this.rust().realtime_hub.clone();
    let presence_manager = this.rust().presence_manager.clone();
    let active_incoming_ring = this.rust().active_incoming_ring.clone();
    let calendar_reminder_notify = this.rust().calendar_reminder_notify.clone();
    let calendar_sync_coordinator = this.rust().calendar_sync_coordinator.clone();
    let activity_feed_snapshot = this.rust().activity_feed_snapshot.clone();
    let other_device_call_tracker = this.rust().other_device_call_tracker.clone();
    let startup_generation = this.rust().startup_generation.clone();
    let ui_snapshot_applied = this.rust().startup_ui_readiness.clone();
    let calendar_generation = this.rust().calendar_generation.clone();
    let expected_generation = startup_generation
        .fetch_add(1, Ordering::AcqRel)
        .wrapping_add(1);
    crate::startup_trace::set_generation(expected_generation);
    let startup_operation = crate::startup_trace::next_operation("first-login");
    crate::startup_trace::event(
        "first_login_started",
        expected_generation,
        &startup_operation,
        "",
    );
    let startup_data = StartupData::with_caches(
        auth.clone(),
        teams_media_token_cache.clone(),
        authz_cache.clone(),
    );
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut().set_busy(false);
        eprintln!("[auth] Tokio runtime unavailable when completing sign-in");
        this.as_mut()
            .set_startup_error(String::from(crate::errors::ui_issue_json(
                "auth_exchange_unavailable",
            )));
        this.set_auth_error_code(1);
        return;
    };
    let first_login_future = async move {
        crate::startup_trace::event(
            "sign_in_exchange_started",
            expected_generation,
            &startup_operation,
            "",
        );
        teams_media_token_cache.clear().await;
        let mut result = match auth.complete_sign_in().await {
            Ok(()) => {
                crate::startup_trace::event(
                    "sign_in_exchange_completed",
                    expected_generation,
                    &startup_operation,
                    "",
                );
                // The exchange stored the new credential. Keep the startup
                // shell until the account's local snapshot is ready.
                prepare_local_startup(
                    &auth,
                    None,
                    &startup_data,
                    &database_slot,
                    &engine_slot,
                    &user_id_slot,
                    expected_generation,
                )
                .await
                .map(Some)
            }
            Err(error) => Err(error),
        };
        if result
            .as_ref()
            .is_err_and(|error| error.code == "auth_cancelled")
        {
            return;
        }
        if startup_generation.load(Ordering::Acquire) != expected_generation {
            return;
        }
        let startup_plan = take_startup_plan(&mut result, ui_snapshot_applied);
        let startup_avatar_sources = match result.as_mut() {
            Ok(Some(prepared)) => std::mem::take(&mut prepared.startup_avatar_sources),
            _ => Vec::new(),
        };
        let refresh_engine = engine_slot.lock().await.clone();
        let calendar_database = database_slot.lock().await.clone();
        if let Ok(Some(prepared)) = result.as_ref() {
            *activity_feed_snapshot.lock().await =
                prepared.bootstrap.activity_feed_snapshot.clone();
        }
        let refresh_thread = ui_dispatcher.clone();
        let _ = ui_dispatcher.queue(move |mut object| {
            if object
                .rust()
                .startup_generation
                .load(Ordering::Acquire)
                != expected_generation
            {
                return;
            }
            object.as_mut().set_busy(false);
            object.as_mut().set_auth_url(String::from(""));
            object.as_mut().set_auth_user_code(String::from(""));
            object
                .as_mut()
                .set_auth_verification_uri(String::from(""));
            match result {
                Ok(Some(prepared)) => {
                    let PreparedLocalStartup {
                        bootstrap,
                        conversation_rows,
                        section_rows,
                        message_rows,
                        ..
                    } = prepared;
                    let bootstrap_activity_unread = bootstrap.activity_feed_snapshot.bell_count();
                    let bootstrap_chat_unread = bootstrap.chat_unread_count;
                    let local_snapshot_ready = bootstrap.local_snapshot_ready;
                    let startup_conversation_count = bootstrap.conversations.len();
                    let startup_message_count = bootstrap.initial_messages.len();
                    crate::startup_trace::sample(
                        "state_hydration_completed",
                        expected_generation,
                        &startup_operation,
                        &format!(
                            "source=first_login conversation_count={} message_count={} has_more_older={}",
                            bootstrap.conversations.len(),
                            bootstrap.initial_messages.len(),
                            bootstrap.initial_messages_has_more_older,
                        ),
                    );
                    object
                        .as_mut()
                        .set_hidden_chat_ids(bootstrap.hidden_chat_ids);
                    object.as_mut().set_selected_chat_id(String::from(
                        bootstrap.selected_chat_id.as_deref().unwrap_or_default(),
                    ));
                    object
                        .as_mut()
                        .set_conversations_json(conversation_rows);
                    object
                        .as_mut()
                        .set_chat_sections_json(section_rows);
                    object
                        .as_mut()
                        .queue_chat_profile_updates(bootstrap.profiles_json);
                    object
                        .as_mut()
                        .queue_chat_custom_avatar_updates(bootstrap.custom_avatars_json);
                    object
                        .as_mut()
                        .set_current_user_photo(bootstrap.current_user_photo);
                    object.as_mut().clear_chat_presence_updates();
                    object.as_mut().clear_typing_snapshot();
                    object
                        .as_mut()
                        .queue_chat_presence_updates(bootstrap.presence_updates_json);
                    object
                        .as_mut()
                        .set_messages_json(message_rows);
                    object
                        .as_mut()
                        .set_has_more_older_messages(bootstrap.initial_messages_has_more_older);
                    object.as_mut().set_profile_json(String::from(
                        serde_json::to_string(&bootstrap.profile).unwrap_or_else(|_| "{}".into()),
                    ));
                    object
                        .as_mut()
                        .set_rail_unread_counts(bootstrap_chat_unread, bootstrap_activity_unread);
                    object.as_mut().set_startup_error(String::from(""));
                    object.as_mut().set_sync_ready(true);
                    object.as_mut().set_has_more_chats(false);
                    object.as_mut().set_auth_state(AUTHENTICATED);
                    object.as_mut().set_auth_error_code(0);
                    object.as_mut().set_startup_ready(local_snapshot_ready);
                    crate::startup_trace::sample(
                        "startup_ready",
                        expected_generation,
                        &startup_operation,
                        &format!(
                            "source=local_snapshot conversation_count={} selected_chat_messages={}",
                            startup_conversation_count,
                            startup_message_count,
                        ),
                    );
                }
                Ok(None) => {
                    object.as_mut().set_rail_unread_counts(0, 0);
                    object.as_mut().set_startup_ready(false);
                    object.as_mut().set_auth_state(AUTH_ANONYMOUS);
                    object.as_mut().set_auth_error_code(0);
                }
                Err(error) => {
                    eprintln!("[startup] sign-in flow failed: {error}");
                    object
                        .as_mut()
                        .set_startup_error(String::from(error.ui_issue_json()));
                    object.as_mut().set_startup_ready(false);
                    object
                        .as_mut()
                        .set_auth_state(startup_failure_auth_state(&error));
                    object
                        .as_mut()
                        .set_auth_error_code(startup_failure_error_code(&error));
                }
            }
        });
        decode_startup_avatars_in_background(
            startup_avatar_sources,
            ui_dispatcher.clone(),
            startup_generation.clone(),
            expected_generation,
        );
        if let (Some(engine), Some(startup_plan)) = (refresh_engine, startup_plan) {
            let realtime_ctx = RealtimeRuntimeContext {
                authz_cache,
                realtime_hub,
                presence_manager,
                active_incoming_ring,
                startup_data: startup_data.clone(),
                database: calendar_database.clone(),
                reminder_notify: calendar_reminder_notify,
                calendar_sync_coordinator,
                activity_feed_snapshot,
                other_device_call_tracker,
                live_meeting_monitor: Arc::new(tokio::sync::Mutex::new(
                    crate::application::live_meeting_monitor::LiveMeetingMonitor::new(),
                )),
            };
            refresh_catalog_in_background(
                auth.clone(),
                engine,
                startup_data.clone(),
                calendar_database,
                refresh_thread,
                startup_generation,
                expected_generation,
                calendar_generation,
                selected_chat_id_state,
                selection_generation,
                background_sync_abort,
                realtime_stop,
                realtime_ctx,
                startup_plan,
            )
            .await;
        }
    };
    runtime.spawn(crate::dev_profiling::in_span(
        "auth.first_login",
        first_login_future,
    ));
}

pub(super) fn submit_sign_in_callback(this: Pin<&mut backend_model::AppBackend>, callback: String) {
    let auth = this.rust().auth.clone();
    if let Some(runtime) = TOKIO_HANDLE.get().cloned() {
        runtime.spawn(async move {
            if let Err(error) = auth.submit_sign_in_callback(callback).await {
                // Never log callback URLs, authorization codes or tokens.
                eprintln!("[auth] callback_delivery_failed code={}", error.code);
            }
        });
    }
}

pub(super) fn fail_sign_in_browser(mut this: Pin<&mut backend_model::AppBackend>) {
    cancel_sign_in(this.as_mut());
    this.as_mut().set_auth_error_code(7);
    this.as_mut()
        .set_startup_error(String::from(crate::errors::ui_issue_json(
            "auth_browser_unavailable",
        )));
}

pub(super) fn cancel_sign_in(mut this: Pin<&mut backend_model::AppBackend>) {
    this.as_mut().set_auth_url(String::from(""));
    this.as_mut().set_auth_user_code(String::from(""));
    this.as_mut().set_auth_verification_uri(String::from(""));
    this.as_mut().set_reauth_in_progress(false);
    this.as_mut().set_busy(false);
    let auth = this.rust().auth.clone();
    if let Some(runtime) = TOKIO_HANDLE.get().cloned() {
        runtime.spawn(async move {
            auth.cancel_sign_in().await;
        });
    }
}

fn complete_in_session_reauth(mut this: Pin<&mut backend_model::AppBackend>, silent: bool) {
    let auth = this.rust().auth.clone();
    let teams_media_token_cache = this.rust().teams_media_token_cache.clone();
    let database_slot = this.rust().database.clone();
    let engine_slot = this.rust().message_engine.clone();
    let user_id_slot = this.rust().current_user_id.clone();
    let selected_chat_id_state = this.rust().selected_chat_id_state.clone();
    let selection_generation = this.rust().selection_generation.clone();
    let background_sync_abort = this.rust().background_chat_sync_abort.clone();
    let realtime_stop = this.rust().realtime_stop.clone();
    let authz_cache = this.rust().authz_cache.clone();
    let realtime_hub = this.rust().realtime_hub.clone();
    let presence_manager = this.rust().presence_manager.clone();
    let active_incoming_ring = this.rust().active_incoming_ring.clone();
    let calendar_reminder_notify = this.rust().calendar_reminder_notify.clone();
    let calendar_sync_coordinator = this.rust().calendar_sync_coordinator.clone();
    let activity_feed_snapshot = this.rust().activity_feed_snapshot.clone();
    let other_device_call_tracker = this.rust().other_device_call_tracker.clone();
    let startup_generation = this.rust().startup_generation.clone();
    let calendar_generation = this.rust().calendar_generation.clone();
    let expected_generation = startup_generation.load(Ordering::Acquire);
    let startup_data = StartupData::with_caches(
        auth.clone(),
        teams_media_token_cache.clone(),
        authz_cache.clone(),
    );
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut().set_reauth_in_progress(false);
        return;
    };
    runtime.spawn(async move {
        teams_media_token_cache.clear().await;
        authz_cache.clear().await;
        let result = if silent {
            auth.recover_session_silently().await
        } else {
            auth.complete_sign_in().await
        };
        if startup_generation.load(Ordering::Acquire) != expected_generation {
            return;
        }
        // Only an OAuth result that requires user interaction should open the
        // full sign-in window. Conditional Access network blocks (for example,
        // an unavailable VPN) keep the session and can be retried after access
        // is restored; prompting for credentials cannot resolve that policy.
        if silent
            && result
                .as_ref()
                .is_err_and(|error| error.code == "auth_required")
        {
            eprintln!(
                "[auth] silent_session_recovery outcome=interactive_reauthentication_required"
            );
            let _ = ui_dispatcher.queue(move |mut object| {
                if object.rust().auth_state == AUTHENTICATED
                    && object.rust().startup_generation.load(Ordering::Acquire)
                        == expected_generation
                {
                    begin_interactive_reauthentication(object.as_mut());
                }
            });
            return;
        }
        match result {
            Ok(()) => {
                if let Some(previous) = realtime_stop
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .take()
                {
                    let _ = previous.send(true);
                }
                if let Some(previous) = background_sync_abort
                    .lock()
                    .expect("background chat sync abort lock")
                    .take()
                {
                    previous.abort();
                }
                let engine = engine_slot.lock().await.clone();
                let database = database_slot.lock().await.clone();
                let user_id = user_id_slot.lock().await.clone().unwrap_or_default();
                let _ = ui_dispatcher.queue(move |mut object| {
                    object.as_mut().set_reauth_in_progress(false);
                    object.as_mut().set_reauth_required(false);
                    object.as_mut().set_auth_url(String::from(""));
                    object.as_mut().set_auth_user_code(String::from(""));
                    object.as_mut().set_auth_verification_uri(String::from(""));
                    object.as_mut().set_auth_error_code(0);
                    object.as_mut().set_startup_error(String::from(""));
                });
                if let Some(engine) = engine {
                    let presence_watch_ids = engine
                        .list_cached_chats()
                        .await
                        .map(|page| {
                            crate::startup_data::chat_presence_ids_with_current_user(
                                &page.items,
                                Some(&user_id),
                            )
                        })
                        .unwrap_or_default();
                    let realtime_ctx = RealtimeRuntimeContext {
                        authz_cache,
                        realtime_hub,
                        presence_manager,
                        active_incoming_ring,
                        startup_data: startup_data.clone(),
                        database: database.clone(),
                        reminder_notify: calendar_reminder_notify,
                        calendar_sync_coordinator,
                        activity_feed_snapshot,
                        other_device_call_tracker,
                        live_meeting_monitor: Arc::new(tokio::sync::Mutex::new(
                            crate::application::live_meeting_monitor::LiveMeetingMonitor::new(),
                        )),
                    };
                    refresh_catalog_in_background(
                        auth,
                        engine,
                        startup_data,
                        database,
                        ui_dispatcher,
                        startup_generation,
                        expected_generation,
                        calendar_generation,
                        selected_chat_id_state,
                        selection_generation,
                        background_sync_abort,
                        realtime_stop,
                        realtime_ctx,
                        StartupPlan {
                            initial_presence_ids: presence_watch_ids.clone(),
                            presence_watch_ids,
                            user_id,
                            ui_snapshot_applied: None,
                        },
                    )
                    .await;
                }
            }
            Err(error) if error.code == "auth_cancelled" => {
                let _ = ui_dispatcher.queue(move |mut object| {
                    object.as_mut().set_reauth_in_progress(false);
                });
                return;
            }
            Err(error) => {
                eprintln!("[auth] in-session reauthentication failed: {error}");
                let _ = ui_dispatcher.queue(move |mut object| {
                    object.as_mut().set_reauth_in_progress(false);
                    object.as_mut().set_auth_error_code(auth_error_code(&error));
                    object
                        .as_mut()
                        .set_startup_error(String::from(error.ui_issue_json()));
                    object.as_mut().set_auth_url(String::from(""));
                    object.as_mut().set_auth_user_code(String::from(""));
                    object.as_mut().set_auth_verification_uri(String::from(""));
                });
            }
        }
    });
}

pub(super) fn sign_out(mut this: Pin<&mut backend_model::AppBackend>) {
    if *this.busy() {
        return;
    }
    this.rust()
        .calendar_attendees_generation
        .fetch_add(1, Ordering::AcqRel);
    this.as_mut().set_busy(true);
    this.as_mut().set_chat_sections_saving(false);
    this.as_mut().set_chat_sections_issue(String::from(""));
    if let Some(task) = this
        .rust()
        .visible_chat_sync_abort
        .lock()
        .expect("visible chat sync abort lock")
        .take()
    {
        task.abort();
    }
    if let Some(task) = this
        .rust()
        .background_chat_sync_abort
        .lock()
        .expect("background chat sync abort lock")
        .take()
    {
        task.abort();
    }
    this.rust()
        .visible_chat_sync_in_flight
        .store(false, Ordering::Release);
    let auth = this.rust().auth.clone();
    let database_slot = this.rust().database.clone();
    let engine_slot = this.rust().message_engine.clone();
    let message_media_urls = this.rust().message_media_urls.clone();
    let message_media_pending = this.rust().message_media_pending.clone();
    let teams_media_token_cache = this.rust().teams_media_token_cache.clone();
    let user_id_slot = this.rust().current_user_id.clone();
    let engine = this.rust().message_engine.clone();
    let startup_generation = this.rust().startup_generation.clone();
    let expected_generation = startup_generation
        .fetch_add(1, Ordering::AcqRel)
        .wrapping_add(1);
    let selected_chat_id_state = this.rust().selected_chat_id_state.clone();
    let selection_generation = this.rust().selection_generation.clone();
    let background_sync_abort = this.rust().background_chat_sync_abort.clone();
    let realtime_stop = this.rust().realtime_stop.clone();
    let authz_cache = this.rust().authz_cache.clone();
    let realtime_hub = this.rust().realtime_hub.clone();
    let presence_manager = this.rust().presence_manager.clone();
    let active_incoming_ring = this.rust().active_incoming_ring.clone();
    let calendar_reminder_notify = this.rust().calendar_reminder_notify.clone();
    let calendar_sync_coordinator = this.rust().calendar_sync_coordinator.clone();
    let activity_feed_snapshot = this.rust().activity_feed_snapshot.clone();
    let other_device_call_tracker = this.rust().other_device_call_tracker.clone();
    this.rust()
        .selection_generation
        .fetch_add(1, Ordering::AcqRel);
    this.as_mut().rust_mut().older_page_cancel = None;
    this.as_mut().set_loading_older_messages(false);
    this.rust()
        .members_generation
        .fetch_add(1, Ordering::AcqRel);
    this.rust()
        .calendar_generation
        .fetch_add(1, Ordering::AcqRel);
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut().set_busy(false);
        this.set_auth_error_code(1);
        return;
    };
    let pending_chat_selection_save = this.as_mut().rust_mut().pending_chat_selection_save.take();
    runtime.spawn(async move {
        if let Some(stop) = realtime_stop
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            let _ = stop.send(true);
        }
        let engine = engine.lock().await.clone();
        let result = tokio::time::timeout(SIGN_OUT_DEADLINE, async {
            if let Some(pending) = pending_chat_selection_save {
                let _ = pending.await;
            }
            if let Some(engine) = engine {
                engine
                    .clear_local_account_data()
                    .await
                    .map_err(|error| AuthError {
                        code: "local_account_clear",
                        message: error.message,
                    })?;
            }
            auth.sign_out().await
        })
        .await
        .unwrap_or_else(|_| {
            Err(AuthError {
                code: "sign_out_timeout",
                message: "A saída e a limpeza local demoraram demais. Tente novamente.".into(),
            })
        });
        if result.is_ok() {
            *database_slot.lock().await = None;
            *engine_slot.lock().await = None;
            *user_id_slot.lock().await = None;
            realtime_hub
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
            *presence_manager
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                crate::application::presence_manager::PresenceManager::new();
            active_incoming_ring.lock().await.clear();
            *other_device_call_tracker.lock().await =
                crate::application::other_device_call::OtherDeviceCallTracker::new();
            *activity_feed_snapshot.lock().await =
                crate::application::activity_badge::ActivityFeedSnapshot::default();
            authz_cache.clear().await;
            message_media_urls.lock().await.clear();
            message_media_pending.lock().await.clear();
            teams_media_token_cache.clear().await;
            *selected_chat_id_state
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = String::new();
        } else if let Some(engine) = engine_slot.lock().await.clone() {
            let current_user_id = user_id_slot.lock().await.clone();
            let presence_user_ids = engine
                .list_cached_chats()
                .await
                .map(|page| {
                    crate::startup_data::chat_presence_ids_with_current_user(
                        &page.items,
                        current_user_id.as_deref(),
                    )
                })
                .unwrap_or_default();
            let database = database_slot.lock().await.clone();
            let realtime_ctx = RealtimeRuntimeContext {
                authz_cache: authz_cache.clone(),
                realtime_hub,
                presence_manager,
                active_incoming_ring,
                startup_data: StartupData::with_caches(
                    auth.clone(),
                    teams_media_token_cache.clone(),
                    authz_cache,
                ),
                database,
                reminder_notify: calendar_reminder_notify,
                calendar_sync_coordinator,
                activity_feed_snapshot,
                other_device_call_tracker,
                live_meeting_monitor: Arc::new(tokio::sync::Mutex::new(
                    crate::application::live_meeting_monitor::LiveMeetingMonitor::new(),
                )),
            };
            start_realtime_listener(
                auth.clone(),
                engine.clone(),
                ui_dispatcher.clone(),
                startup_generation.clone(),
                expected_generation,
                selected_chat_id_state.clone(),
                selection_generation.clone(),
                presence_user_ids,
                realtime_stop.clone(),
                realtime_ctx,
            )
            .await;
            let task = start_chat_warmup_and_projection(
                engine,
                ui_dispatcher.clone(),
                startup_generation.clone(),
                expected_generation,
                selected_chat_id_state.clone(),
                selection_generation.clone(),
            );
            *background_sync_abort
                .lock()
                .expect("background chat sync abort lock") = Some(task.abort_handle());
        }
        let _ = ui_dispatcher.queue(move |mut object| {
            object.as_mut().set_busy(false);
            object.as_mut().set_account_action_busy(false);
            match result {
                Ok(()) => {
                    object.as_mut().set_conversations_json(String::from("[]"));
                    object
                        .as_mut()
                        .set_chat_sync_updates_json(String::from("[]"));
                    object.as_mut().set_current_user_photo(String::from(""));
                    object.as_mut().clear_chat_presence_updates();
                    object.as_mut().clear_typing_snapshot();
                    object
                        .as_mut()
                        .set_account_presence_json(String::from("{}"));
                    object.as_mut().set_account_action_issue(String::from(""));
                    object.as_mut().set_selected_chat_id(String::from(""));
                    object.as_mut().set_messages_json(String::from("[]"));
                    object.as_mut().set_message_media_json(String::from("{}"));
                    object.as_mut().set_older_messages_json(String::from("[]"));
                    object.as_mut().set_has_more_older_messages(false);
                    object.as_mut().set_loading_older_messages(false);
                    object.as_mut().set_chat_members_json(String::from("[]"));
                    object.as_mut().set_profile_json(String::from("{}"));
                    object.as_mut().set_calendar_events_json(String::from("[]"));
                    object.as_mut().set_calendar_today_key(String::from(""));
                    object.as_mut().set_calendar_now(String::from(""));
                    object
                        .as_mut()
                        .set_calendar_attendees_json(String::from("[]"));
                    object
                        .as_mut()
                        .set_meeting_prejoin_roster_json(String::new());
                    object
                        .as_mut()
                        .set_calendar_categories_json(String::from("[]"));
                    object
                        .as_mut()
                        .set_calendar_activity_json(String::from("{}"));
                    object.as_mut().set_calendar_issue(String::from(""));
                    object.as_mut().set_calendar_busy(false);
                    object.as_mut().set_rail_unread_counts(0, 0);
                    object.as_mut().set_startup_error(String::from(""));
                    object.as_mut().set_message_sending(false);
                    object.as_mut().set_message_issue(String::from(""));
                    object.as_mut().set_sync_ready(false);
                    object.as_mut().set_startup_ready(false);
                    object.as_mut().set_has_more_chats(false);
                    object.as_mut().set_auth_state(AUTH_ANONYMOUS);
                    object.as_mut().set_auth_error_code(0);
                    object.as_mut().set_incoming_call_json(String::new());
                    object.as_mut().set_other_device_call_json(String::new());
                    object.as_mut().set_live_meetings_json(String::from("[]"));
                    object.as_mut().set_auth_url(String::from(""));
                    object.as_mut().set_auth_user_code(String::from(""));
                    object.as_mut().set_auth_verification_uri(String::from(""));
                    object.as_mut().set_reauth_required(false);
                    object.as_mut().set_reauth_in_progress(false);
                }
                Err(error) => {
                    object.as_mut().set_auth_error_code(auth_error_code(&error));
                }
            }
        });
    });
}
