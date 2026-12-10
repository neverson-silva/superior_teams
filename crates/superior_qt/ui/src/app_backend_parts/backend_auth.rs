use super::*;

pub(super) fn initialize(mut this: Pin<&mut qobject::AppBackend>) {
    if this.rust().initialized {
        return;
    }
    this.as_mut().rust_mut().initialized = true;
    this.as_mut().set_startup_ready(false);
    this.as_mut().set_startup_stage(0);
    this.as_mut().set_current_user_photo(QString::from(""));
    this.as_mut().set_chat_sections_saving(false);
    this.as_mut().set_chat_sections_issue(QString::from(""));
    let auth = this.rust().auth.clone();
    let database_slot = this.rust().database.clone();
    let engine_slot = this.rust().message_engine.clone();
    let user_id_slot = this.rust().current_user_id.clone();
    let selected_chat_id_state = this.rust().selected_chat_id_state.clone();
    let selection_generation = this.rust().selection_generation.clone();
    let background_sync_abort = this.rust().background_chat_sync_abort.clone();
    let realtime_stop = this.rust().realtime_stop.clone();
    let startup_generation = this.rust().startup_generation.clone();
    let calendar_generation = this.rust().calendar_generation.clone();
    let expected_generation = startup_generation
        .fetch_add(1, Ordering::AcqRel)
        .wrapping_add(1);
    let startup_data = StartupData::new(auth.clone());
    let qt_thread = this.qt_thread();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        eprintln!("[startup] Tokio runtime unavailable during session restoration");
        this.as_mut().set_busy(false);
        this.as_mut()
            .set_startup_error(QString::from(crate::errors::ui_issue_json(
                "auth_exchange_unavailable",
            )));
        this.as_mut().set_auth_state(AUTH_ERROR);
        this.set_auth_error_code(1);
        return;
    };
    runtime.spawn(async move {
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
        let result = match auth.restore_session().await {
            Ok(true) => {
                let stage_thread = qt_thread.clone();
                let _ = stage_thread.queue(|mut object| object.as_mut().set_startup_stage(1));
                prepare_local_startup(&startup_data, &database_slot, &engine_slot, &user_id_slot)
                    .await
                    .map(Some)
            }
            Ok(false) => Ok(None),
            Err(error) => Err(error),
        };
        let refresh_engine = engine_slot.lock().await.clone();
        let calendar_database = database_slot.lock().await.clone();
        let refresh_thread = qt_thread.clone();
        let _ = qt_thread.queue(move |mut object| {
            object.as_mut().set_busy(false);
            match result {
                Ok(Some(bootstrap)) => {
                    object.as_mut().set_selected_chat_id(QString::from(
                        bootstrap.selected_chat_id.as_deref().unwrap_or_default(),
                    ));
                    object
                        .as_mut()
                        .set_conversations_json(QString::from(conversations_json(
                            &bootstrap.conversations,
                        )));
                    object.as_mut().set_chat_profiles_json(QString::from(
                        crate::startup_data::chat_profiles_json(
                            &bootstrap.conversations,
                            &std::collections::HashMap::new(),
                        ),
                    ));
                    object
                        .as_mut()
                        .set_messages_json(QString::from(messages_json(
                            &bootstrap.initial_messages,
                        )));
                    object
                        .as_mut()
                        .set_has_more_older_messages(bootstrap.initial_messages_has_more_older);
                    object.as_mut().set_profile_json(QString::from(
                        serde_json::to_string(&bootstrap.profile).unwrap_or_else(|_| "{}".into()),
                    ));
                    object.as_mut().set_startup_error(QString::from(""));
                    object.as_mut().set_sync_ready(true);
                    object.as_mut().set_has_more_chats(false);
                    object.as_mut().set_startup_stage(2);
                    object.as_mut().set_startup_ready(false);
                    object.as_mut().set_auth_state(AUTHENTICATED);
                    object.as_mut().set_auth_error_code(0);
                }
                Ok(None) => {
                    object.as_mut().set_sync_ready(false);
                    object.as_mut().set_startup_ready(false);
                    object.as_mut().set_auth_state(AUTH_ANONYMOUS);
                    object.as_mut().set_auth_error_code(0);
                }
                Err(error) => {
                    eprintln!("[startup] authenticated session data bootstrap failed: {error}");
                    object
                        .as_mut()
                        .set_startup_error(QString::from(error.ui_issue_json()));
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
        if let Some(engine) = refresh_engine {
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
            )
            .await;
        }
    });
}

pub(super) fn retry_startup(mut this: Pin<&mut qobject::AppBackend>) {
    if *this.busy() {
        return;
    }
    this.as_mut().rust_mut().initialized = false;
    this.as_mut().set_busy(true);
    this.as_mut().set_startup_error(QString::from(""));
    this.as_mut().set_auth_error_code(0);
    this.as_mut().initialize();
}

pub(super) fn sign_in(mut this: Pin<&mut qobject::AppBackend>) {
    if *this.busy() {
        return;
    }
    this.as_mut().set_busy(true);
    this.as_mut().set_auth_error_code(0);
    this.as_mut().set_startup_error(QString::from(""));
    this.as_mut().set_current_user_photo(QString::from(""));
    let auth = this.rust().auth.clone();
    let teams_media_token_cache = this.rust().teams_media_token_cache.clone();
    let qt_thread = this.qt_thread();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut().set_busy(false);
        eprintln!("[auth] Tokio runtime unavailable when starting sign-in");
        this.as_mut()
            .set_startup_error(QString::from(crate::errors::ui_issue_json(
                "auth_exchange_unavailable",
            )));
        this.set_auth_error_code(1);
        return;
    };
    runtime.spawn(async move {
        teams_media_token_cache.clear().await;
        let result = auth.begin_sign_in().await;
        let _ = qt_thread.queue(move |mut object| {
            object.as_mut().set_busy(false);
            match result {
                Ok(login) => {
                    object
                        .as_mut()
                        .set_auth_url(QString::from(login.authorize_url));
                    object.as_mut().set_auth_error_code(0);
                    object.as_mut().set_startup_error(QString::from(""));
                }
                Err(error) => {
                    eprintln!("[auth] could not begin Microsoft sign-in: {error}");
                    object.as_mut().set_auth_url(QString::from(""));
                    object
                        .as_mut()
                        .set_startup_error(QString::from(error.ui_issue_json()));
                    object.as_mut().set_auth_error_code(auth_error_code(&error));
                }
            }
        });
    });
}

pub(super) fn complete_sign_in(mut this: Pin<&mut qobject::AppBackend>, callback: QString) {
    if *this.busy() {
        return;
    }
    this.rust()
        .calendar_attendees_generation
        .fetch_add(1, Ordering::AcqRel);
    let callback = callback.to_string();
    this.as_mut().set_busy(true);
    this.as_mut().set_startup_stage(1);
    this.as_mut().set_auth_url(QString::from(""));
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
    let startup_generation = this.rust().startup_generation.clone();
    let calendar_generation = this.rust().calendar_generation.clone();
    let expected_generation = startup_generation
        .fetch_add(1, Ordering::AcqRel)
        .wrapping_add(1);
    let startup_data =
        StartupData::with_media_token_cache(auth.clone(), teams_media_token_cache.clone());
    let qt_thread = this.qt_thread();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut().set_busy(false);
        eprintln!("[auth] Tokio runtime unavailable when completing sign-in");
        this.as_mut()
            .set_startup_error(QString::from(crate::errors::ui_issue_json(
                "auth_exchange_unavailable",
            )));
        this.set_auth_error_code(1);
        return;
    };
    runtime.spawn(async move {
        teams_media_token_cache.clear().await;
        let result = match auth.complete_sign_in(&callback).await {
            Ok(()) => match auth.restore_session().await {
                Ok(true) => prepare_local_startup(
                    &startup_data,
                    &database_slot,
                    &engine_slot,
                    &user_id_slot,
                )
                .await
                .map(Some),
                Ok(false) => Ok(None),
                Err(error) => Err(error),
            },
            Err(error) => Err(error),
        };
        let refresh_engine = engine_slot.lock().await.clone();
        let calendar_database = database_slot.lock().await.clone();
        let refresh_thread = qt_thread.clone();
        let _ = qt_thread.queue(move |mut object| {
            object.as_mut().set_busy(false);
            object.as_mut().set_auth_url(QString::from(""));
            match result {
                Ok(Some(bootstrap)) => {
                    object.as_mut().set_selected_chat_id(QString::from(
                        bootstrap.selected_chat_id.as_deref().unwrap_or_default(),
                    ));
                    object
                        .as_mut()
                        .set_conversations_json(QString::from(conversations_json(
                            &bootstrap.conversations,
                        )));
                    object.as_mut().set_chat_profiles_json(QString::from(
                        crate::startup_data::chat_profiles_json(
                            &bootstrap.conversations,
                            &std::collections::HashMap::new(),
                        ),
                    ));
                    object
                        .as_mut()
                        .set_chat_presence_updates_json(QString::from("{}"));
                    object
                        .as_mut()
                        .set_messages_json(QString::from(messages_json(
                            &bootstrap.initial_messages,
                        )));
                    object
                        .as_mut()
                        .set_has_more_older_messages(bootstrap.initial_messages_has_more_older);
                    object.as_mut().set_profile_json(QString::from(
                        serde_json::to_string(&bootstrap.profile).unwrap_or_else(|_| "{}".into()),
                    ));
                    object.as_mut().set_startup_error(QString::from(""));
                    object.as_mut().set_sync_ready(true);
                    object.as_mut().set_has_more_chats(false);
                    object.as_mut().set_startup_stage(2);
                    object.as_mut().set_startup_ready(false);
                    object.as_mut().set_auth_state(AUTHENTICATED);
                    object.as_mut().set_auth_error_code(0);
                }
                Ok(None) => {
                    object.as_mut().set_startup_ready(false);
                    object.as_mut().set_auth_state(AUTH_ANONYMOUS);
                    object.as_mut().set_auth_error_code(0);
                }
                Err(error) => {
                    eprintln!("[startup] sign-in flow failed: {error}");
                    object
                        .as_mut()
                        .set_startup_error(QString::from(error.ui_issue_json()));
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
        if let Some(engine) = refresh_engine {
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
            )
            .await;
        }
    });
}

pub(super) fn cancel_sign_in(mut this: Pin<&mut qobject::AppBackend>) {
    this.as_mut().set_auth_url(QString::from(""));
    let auth = this.rust().auth.clone();
    if let Some(runtime) = TOKIO_HANDLE.get().cloned() {
        runtime.spawn(async move {
            auth.cancel_sign_in().await;
        });
    }
}

pub(super) fn sign_out(mut this: Pin<&mut qobject::AppBackend>) {
    if *this.busy() {
        return;
    }
    this.rust()
        .calendar_attendees_generation
        .fetch_add(1, Ordering::AcqRel);
    this.as_mut().set_busy(true);
    this.as_mut().set_chat_sections_saving(false);
    this.as_mut().set_chat_sections_issue(QString::from(""));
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
    this.rust()
        .selection_generation
        .fetch_add(1, Ordering::AcqRel);
    this.rust()
        .members_generation
        .fetch_add(1, Ordering::AcqRel);
    this.rust()
        .calendar_generation
        .fetch_add(1, Ordering::AcqRel);
    let qt_thread = this.qt_thread();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut().set_busy(false);
        this.set_auth_error_code(1);
        return;
    };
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
            message_media_urls.lock().await.clear();
            message_media_pending.lock().await.clear();
            teams_media_token_cache.clear().await;
            *selected_chat_id_state
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = String::new();
        } else if let Some(engine) = engine_slot.lock().await.clone() {
            let presence_user_ids = engine
                .list_cached_chats()
                .await
                .map(|page| crate::startup_data::chat_avatar_ids(&page.items))
                .unwrap_or_default();
            start_realtime_listener(
                auth.clone(),
                engine.clone(),
                qt_thread.clone(),
                startup_generation.clone(),
                expected_generation,
                selected_chat_id_state.clone(),
                selection_generation.clone(),
                presence_user_ids,
                realtime_stop.clone(),
            )
            .await;
            let task = start_background_chat_sync(
                engine,
                qt_thread.clone(),
                startup_generation.clone(),
                expected_generation,
                selected_chat_id_state.clone(),
                selection_generation.clone(),
            );
            *background_sync_abort
                .lock()
                .expect("background chat sync abort lock") = Some(task.abort_handle());
        }
        let _ = qt_thread.queue(move |mut object| {
            object.as_mut().set_busy(false);
            match result {
                Ok(()) => {
                    object.as_mut().set_conversations_json(QString::from("[]"));
                    object
                        .as_mut()
                        .set_chat_sync_updates_json(QString::from("[]"));
                    object.as_mut().set_chat_profiles_json(QString::from("{}"));
                    object.as_mut().set_current_user_photo(QString::from(""));
                    object
                        .as_mut()
                        .set_chat_presence_updates_json(QString::from("{}"));
                    object.as_mut().set_selected_chat_id(QString::from(""));
                    object.as_mut().set_messages_json(QString::from("[]"));
                    object.as_mut().set_message_media_json(QString::from("{}"));
                    object.as_mut().set_older_messages_json(QString::from("[]"));
                    object.as_mut().set_has_more_older_messages(false);
                    object.as_mut().set_loading_older_messages(false);
                    object.as_mut().set_chat_members_json(QString::from("[]"));
                    object.as_mut().set_profile_json(QString::from("{}"));
                    object
                        .as_mut()
                        .set_calendar_events_json(QString::from("[]"));
                    object.as_mut().set_calendar_today_key(QString::from(""));
                    object.as_mut().set_calendar_now(QString::from(""));
                    object
                        .as_mut()
                        .set_calendar_attendees_json(QString::from("[]"));
                    object
                        .as_mut()
                        .set_calendar_categories_json(QString::from("[]"));
                    object
                        .as_mut()
                        .set_calendar_activity_json(QString::from("{}"));
                    object.as_mut().set_calendar_issue(QString::from(""));
                    object.as_mut().set_calendar_busy(false);
                    object.as_mut().set_startup_error(QString::from(""));
                    object.as_mut().set_message_sending(false);
                    object.as_mut().set_message_issue(QString::from(""));
                    object.as_mut().set_sync_ready(false);
                    object.as_mut().set_startup_ready(false);
                    object.as_mut().set_startup_stage(0);
                    object.as_mut().set_has_more_chats(false);
                    object.as_mut().set_auth_state(AUTH_ANONYMOUS);
                    object.as_mut().set_auth_error_code(0);
                    object.as_mut().set_auth_url(QString::from(""));
                }
                Err(error) => {
                    object.as_mut().set_auth_error_code(auth_error_code(&error));
                }
            }
        });
    });
}
