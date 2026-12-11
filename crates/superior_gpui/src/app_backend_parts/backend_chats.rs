use super::*;

pub(super) fn load_chat_user_profile(
    mut this: Pin<&mut backend_model::AppBackend>,
    user_id: String,
) {
    let user_id = user_id.to_string();
    if this.rust().auth_state != AUTHENTICATED || user_id.trim().is_empty() {
        this.as_mut().set_chat_user_profile_json(String::from("{}"));
        this.as_mut()
            .set_chat_user_profile_issue(String::from(crate::errors::ui_issue_json(
                "auth_required",
            )));
        return;
    }
    this.as_mut().set_chat_user_profile_issue(String::from(""));
    let request_generation = this
        .rust()
        .chat_user_profile_generation
        .fetch_add(1, Ordering::AcqRel)
        .wrapping_add(1);
    let profile_generation = this.rust().chat_user_profile_generation.clone();
    let startup_generation = this.rust().startup_generation.clone();
    let expected_startup_generation = startup_generation.load(Ordering::Acquire);
    let auth = this.rust().auth.clone();
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut()
            .set_chat_user_profile_issue(String::from(crate::errors::ui_issue_json(
                "auth_exchange_unavailable",
            )));
        return;
    };

    runtime.spawn(async move {
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(8),
            StartupData::new(auth).chat_user_profile(&user_id),
        )
        .await;
        let _ = ui_dispatcher.queue(move |mut object| {
            if profile_generation.load(Ordering::Acquire) != request_generation
                || startup_generation.load(Ordering::Acquire) != expected_startup_generation
            {
                return;
            }
            match result {
                Ok(Ok(profile)) => {
                    let serialized =
                        serde_json::to_string(&profile).unwrap_or_else(|_| "{}".into());
                    object
                        .as_mut()
                        .set_chat_user_profile_json(String::from(serialized));
                    object
                        .as_mut()
                        .set_chat_user_profile_issue(String::from(""));
                }
                Ok(Err(error)) => {
                    object
                        .as_mut()
                        .set_chat_user_profile_json(String::from("{}"));
                    object
                        .as_mut()
                        .set_chat_user_profile_issue(String::from(error.ui_issue_json()));
                }
                Err(_) => {
                    object
                        .as_mut()
                        .set_chat_user_profile_json(String::from("{}"));
                    object.as_mut().set_chat_user_profile_issue(String::from(
                        crate::errors::ui_issue_json("microsoft_unavailable"),
                    ));
                }
            }
        });
    });
}

pub(super) fn select_chat(
    mut this: Pin<&mut backend_model::AppBackend>,
    chat_id: String,
    mark_read: bool,
) {
    this.as_mut()
        .set_selected_chat_id(String::from(chat_id.clone()));
    this.as_mut().invalidate_message_pages();
    let database_slot = this.rust().database.clone();
    let engine_slot = this.rust().message_engine.clone();
    let user_id_slot = this.rust().current_user_id.clone();
    let selection_generation = this.rust().selection_generation.clone();
    let generation = selection_generation
        .fetch_add(1, Ordering::AcqRel)
        .wrapping_add(1);
    let startup_data = StartupData::with_media_token_cache(
        this.rust().auth.clone(),
        this.rust().teams_media_token_cache.clone(),
    );
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        return;
    };
    let operation = crate::startup_trace::next_operation("conversation-open");
    let chat_tag = crate::startup_trace::short_hash(&chat_id);
    let startup_generation = this.rust().startup_generation.clone();
    let expected_startup = startup_generation.load(Ordering::Acquire);
    if mark_read {
        let previous_save = this.as_mut().rust_mut().pending_chat_selection_save.take();
        let selected = chat_id.clone();
        let database_slot = database_slot.clone();
        let startup_generation = startup_generation.clone();
        let selection_generation = selection_generation.clone();
        this.as_mut().rust_mut().pending_chat_selection_save = Some(runtime.spawn(async move {
            // Serialize writes so a slower save cannot replace a later click.
            if let Some(previous_save) = previous_save {
                let _ = previous_save.await;
            }
            let database = database_slot.lock().await.clone();
            if startup_generation.load(Ordering::Acquire) == expected_startup
                && selection_generation.load(Ordering::Acquire) == generation
                && let Some(database) = database
                && let Err(error) = database.set_last_selected_chat_id(selected).await
            {
                eprintln!("[chat-selection] persistence failed code={}", error.code);
            }
        }));
    }
    crate::startup_trace::event(
        "conversation.open_requested",
        expected_startup,
        &operation,
        &format!("chat={chat_tag}"),
    );
    runtime.spawn(async move {
        let phase = std::time::Instant::now();
        let mut last_phase = phase;
        let mut mark = |name: &str| {
            let now = std::time::Instant::now();
            crate::startup_trace::event(
                "conversation.phase",
                expected_startup,
                &operation,
                &format!(
                    "phase={name} us={}",
                    now.duration_since(last_phase).as_micros()
                ),
            );
            last_phase = now;
        };
        let database = database_slot.lock().await.clone();
        let user_id = user_id_slot.lock().await.clone();
        mark("locks");
        let messages: Option<(Vec<crate::domain::message::Message>, bool)> =
            match (database, user_id) {
                (Some(database), Some(user_id)) => {
                    let engine = engine_slot.lock().await.clone();
                    match engine {
                        Some(engine) => {
                            // Publique o histórico local antes da sincronização remota.
                            let cached = engine.latest_messages(chat_id.clone()).await.ok();
                            mark("latest_messages");
                            if let Some(cached) = cached {
                                let local_count = cached.items.len();
                                let serialized = messages_json(&cached.items);
                                let has_more_older = cached.has_more_older;
                                let cached_generation = selection_generation.clone();
                                let operation = operation.clone();
                                let chat_tag = chat_tag.clone();
                                let _ = ui_dispatcher.queue(move |mut object| {
                                    if cached_generation.load(Ordering::Relaxed) == generation {
                                        object.as_mut().set_messages_json(String::from(serialized));
                                        object.as_mut().set_has_more_older_messages(has_more_older);
                                        crate::startup_trace::event(
                                            "conversation.local_published",
                                            expected_startup,
                                            &operation,
                                            &format!("chat={chat_tag} message_count={local_count}"),
                                        );
                                    }
                                });
                            }
                            if mark_read {
                                if engine.mark_chat_read(chat_id.clone()).await.is_ok() {
                                    let unread_state = serde_json::json!([{
                                        "chatId": chat_id,
                                        "isUnread": false
                                    }]);
                                    let serialized = unread_state.to_string();
                                    let startup_generation = startup_generation.clone();
                                    let _ = ui_dispatcher.queue(move |mut object| {
                                        if startup_generation.load(Ordering::Acquire)
                                            == expected_startup
                                        {
                                            object.as_mut().set_chat_unread_states_json(serialized);
                                        }
                                    });
                                }
                                mark("mark_read");
                            }
                            let keep_selection = selection_generation.clone();
                            engine
                                .sync_chat_while(chat_id, move || {
                                    keep_selection.load(Ordering::Relaxed) == generation
                                })
                                .await
                                .ok()
                                .map(|page| (page.items, page.has_more_older))
                        }
                        None => {
                            startup_data
                                .hydrate_chat(&database, chat_id, user_id)
                                .await
                                .ok()
                                .map(|messages| (messages, false))
                        }
                    }
                }
                _ => None,
            };
        if let Some((messages, has_more_older)) = messages {
            let remote_count = messages.len();
            let serialized = messages_json(&messages);
            let _ = ui_dispatcher.queue(move |mut object| {
                if selection_generation.load(Ordering::Relaxed) != generation {
                    return;
                }
                object.as_mut().set_messages_json(String::from(serialized));
                object.as_mut().set_has_more_older_messages(has_more_older);
                crate::startup_trace::event(
                    "conversation.remote_published",
                    expected_startup,
                    &operation,
                    &format!("chat={chat_tag} message_count={remote_count}"),
                );
            });
        }
    });
}

pub(super) fn sync_visible_chat(this: Pin<&mut backend_model::AppBackend>, chat_id: String) {
    let chat_id = chat_id.to_string();
    if chat_id.is_empty()
        || *this.busy()
        || this.rust().auth_state != AUTHENTICATED
        || this.rust().selected_chat_id.to_string() != chat_id
    {
        return;
    }
    let sync_in_flight = this.rust().visible_chat_sync_in_flight.clone();
    if sync_in_flight
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }

    let engine_slot = this.rust().message_engine.clone();
    let selection_generation = this.rust().selection_generation.clone();
    let expected_generation = selection_generation.load(Ordering::Acquire);
    let startup_generation = this.rust().startup_generation.clone();
    let expected_startup_generation = startup_generation.load(Ordering::Acquire);
    let operation = crate::startup_trace::next_operation("visible-chat-sync");
    let abort_slot = this.rust().visible_chat_sync_abort.clone();
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        sync_in_flight.store(false, Ordering::Release);
        return;
    };

    let task = runtime.spawn(async move {
        let result = tokio::time::timeout(VISIBLE_CHAT_SYNC_DEADLINE, async {
            let engine = engine_slot.lock().await.clone().ok_or_else(|| {
                AppError::new(
                    "chat_engine_unavailable",
                    crate::errors::ui_issue_json("chat_list_busy"),
                )
            })?;
            let messages = engine.sync_chat(chat_id.clone()).await?;
            let conversation = engine.cached_chat(chat_id.clone()).await?;
            Ok::<_, AppError>((
                messages_json(&messages.items),
                messages.has_more_older,
                conversation,
            ))
        })
        .await
        .unwrap_or_else(|_| {
            Err(AppError::new(
                "timeout",
                "A sincronização desta conversa excedeu 75 segundos.",
            ))
        });

        sync_in_flight.store(false, Ordering::Release);
        let Ok((messages, has_more_older, conversation)) = result else {
            return;
        };
        let startup_generation = startup_generation.clone();
        let operation = operation.clone();
        let _ = ui_dispatcher.queue(move |mut object| {
            if selection_generation.load(Ordering::Acquire) != expected_generation
                || startup_generation.load(Ordering::Acquire) != expected_startup_generation
            {
                return;
            }
            object.as_mut().set_messages_json(String::from(messages));
            object.as_mut().set_has_more_older_messages(has_more_older);
            if let Some(conversation) = conversation {
                let row =
                    crate::startup_data::conversations_json(std::slice::from_ref(&conversation));
                crate::startup_trace::event(
                    "chat_list_delta_published",
                    expected_startup_generation,
                    &operation,
                    &format!(
                        "source=visible_chat_sync catalog_count={} delta_count=1",
                        crate::startup_trace::row_count(object.conversations_json())
                    ),
                );
                object.as_mut().set_chat_sync_updates_json(row);
            }
        });
    });
    *abort_slot.lock().expect("visible chat sync abort lock") = Some(task.abort_handle());
}

pub(super) fn load_message_image(
    this: Pin<&mut backend_model::AppBackend>,
    chat_id: String,
    message_id: String,
    source_kind: String,
    source_value: String,
) {
    load_message_image_inner(this, chat_id, message_id, source_kind, source_value, false);
}

pub(super) fn retry_message_image(
    this: Pin<&mut backend_model::AppBackend>,
    chat_id: String,
    message_id: String,
    source_kind: String,
    source_value: String,
) {
    load_message_image_inner(this, chat_id, message_id, source_kind, source_value, true);
}

fn load_message_image_inner(
    this: Pin<&mut backend_model::AppBackend>,
    chat_id: String,
    message_id: String,
    source_kind: String,
    source_value: String,
    retry: bool,
) {
    if this.rust().auth_state != AUTHENTICATED {
        return;
    }
    let chat_id = chat_id.to_string();
    let message_id = message_id.to_string();
    let source_kind = source_kind.to_string();
    let source_value = source_value.to_string();
    if chat_id.is_empty()
        || message_id.is_empty()
        || source_value.is_empty()
        || !matches!(source_kind.as_str(), "hosted" | "teams" | "public")
    {
        return;
    }
    let key = serde_json::to_string(&[
        chat_id.as_str(),
        message_id.as_str(),
        source_kind.as_str(),
        source_value.as_str(),
    ])
    .unwrap_or_default();
    if key.is_empty() {
        return;
    }
    let media_urls = this.rust().message_media_urls.clone();
    let media_pending = this.rust().message_media_pending.clone();
    let startup_generation = this.rust().startup_generation.clone();
    let expected_startup_generation = startup_generation.load(Ordering::Acquire);
    let ui_dispatcher = this.ui_dispatcher();
    let user_id_slot = this.rust().current_user_id.clone();
    let startup_data = StartupData::with_media_token_cache(
        this.rust().auth.clone(),
        this.rust().teams_media_token_cache.clone(),
    );
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        return;
    };
    runtime.spawn(async move {
        if retry {
            media_urls.lock().await.remove(&key);
        }
        if media_urls.lock().await.contains_key(&key) {
            return;
        }
        if !media_pending.lock().await.insert(key.clone()) {
            return;
        }
        let account_id = user_id_slot.lock().await.clone().unwrap_or_default();
        let result = if account_id.is_empty() {
            Err(AppError::new(
                "auth_required",
                "A conta Microsoft não está disponível para carregar esta imagem.",
            ))
        } else {
            startup_data
                .cached_message_image_url(
                    &account_id,
                    &chat_id,
                    &message_id,
                    &source_kind,
                    &source_value,
                )
                .await
        };
        if startup_generation.load(Ordering::Acquire) != expected_startup_generation {
            media_pending.lock().await.remove(&key);
            return;
        }
        let value = match result {
            Ok(file_url) => file_url,
            Err(error) => {
                eprintln!(
                    "[chat-media] image unavailable code={} chat={} message={}",
                    error.code, chat_id, message_id
                );
                "error".to_owned()
            }
        };
        let serialized = {
            let mut cache = media_urls.lock().await;
            cache.insert(key.clone(), value);
            while cache.len() > 96 {
                let Some(oldest_key) = cache.keys().next().cloned() else {
                    break;
                };
                cache.remove(&oldest_key);
            }
            media_pending.lock().await.remove(&key);
            serde_json::to_string(&*cache).unwrap_or_else(|_| "{}".into())
        };
        let generation = startup_generation.clone();
        let _ = ui_dispatcher.queue(move |mut object| {
            if generation.load(Ordering::Acquire) == expected_startup_generation {
                object
                    .as_mut()
                    .set_message_media_json(String::from(serialized));
            }
        });
    });
}

pub(super) fn load_older_messages(
    mut this: Pin<&mut backend_model::AppBackend>,
    chat_id: String,
    before_created_at: String,
    before_id: String,
) {
    let chat_id = chat_id.to_string();
    let before_created_at = before_created_at.to_string();
    let before_id = before_id.to_string();
    if chat_id.is_empty()
        || before_created_at.is_empty()
        || before_id.is_empty()
        || *this.loading_older_messages()
        || this.rust().auth_state != AUTHENTICATED
        || this.rust().selected_chat_id.to_string() != chat_id
    {
        return;
    }

    this.as_mut().set_loading_older_messages(true);
    let engine_slot = this.rust().message_engine.clone();
    let selected_chat_id_state = this.rust().selected_chat_id_state.clone();
    let selection_generation = this.rust().selection_generation.clone();
    let expected_generation = selection_generation.load(Ordering::Acquire);
    let page_generation = this.rust().message_page_generation.clone();
    let expected_page = page_generation.load(Ordering::Acquire);
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut().set_loading_older_messages(false);
        return;
    };

    runtime.spawn(async move {
        let engine = engine_slot.lock().await.clone();
        let result = match engine {
            Some(engine) => {
                engine
                    .load_older(chat_id.clone(), before_created_at, before_id)
                    .await
            }
            None => Err(AppError::new(
                "chat_engine_unavailable",
                crate::errors::ui_issue_json("chat_list_busy"),
            )),
        };

        match result {
            Ok(page) => {
                let older_messages = messages_json(&page.items);
                let has_more_older = page.has_more_older;
                let selected_chat_id_state = selected_chat_id_state.clone();
                let selection_generation = selection_generation.clone();
                let selected_chat_id = chat_id.clone();
                let _ = ui_dispatcher.queue(move |mut object| {
                    if page_generation.load(Ordering::Acquire) != expected_page
                        || selection_generation.load(Ordering::Acquire) != expected_generation
                        || !selected_chat_id_state
                            .read()
                            .is_ok_and(|selected| *selected == selected_chat_id)
                    {
                        return;
                    }
                    object
                        .as_mut()
                        .set_older_messages_json(String::from(older_messages));
                    object.as_mut().set_has_more_older_messages(has_more_older);
                    object.as_mut().set_message_issue(String::from(""));
                    object.as_mut().set_loading_older_messages(false);
                });
            }
            Err(error) => {
                let message = error.ui_issue_json();
                let selected_chat_id_state = selected_chat_id_state.clone();
                let selection_generation = selection_generation.clone();
                let selected_chat_id = chat_id.clone();
                let _ = ui_dispatcher.queue(move |mut object| {
                    if page_generation.load(Ordering::Acquire) != expected_page
                        || selection_generation.load(Ordering::Acquire) != expected_generation
                        || !selected_chat_id_state
                            .read()
                            .is_ok_and(|selected| *selected == selected_chat_id)
                    {
                        return;
                    }
                    object.as_mut().set_message_issue(String::from(message));
                    object.as_mut().set_loading_older_messages(false);
                });
            }
        }
    });
}

pub(super) fn load_newer_messages(
    mut this: Pin<&mut backend_model::AppBackend>,
    chat_id: String,
    after_created_at: String,
    after_id: String,
) {
    let chat_id = chat_id.to_string();
    let after_created_at = after_created_at.to_string();
    let after_id = after_id.to_string();
    if chat_id.is_empty()
        || after_created_at.is_empty()
        || after_id.is_empty()
        || *this.loading_newer_messages()
        || this.rust().auth_state != AUTHENTICATED
        || this.rust().selected_chat_id.to_string() != chat_id
    {
        return;
    }

    this.as_mut().set_loading_newer_messages(true);
    let engine_slot = this.rust().message_engine.clone();
    let selected_chat_id_state = this.rust().selected_chat_id_state.clone();
    let selection_generation = this.rust().selection_generation.clone();
    let expected_generation = selection_generation.load(Ordering::Acquire);
    let page_generation = this.rust().message_page_generation.clone();
    let expected_page = page_generation.load(Ordering::Acquire);
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut().set_loading_newer_messages(false);
        return;
    };

    runtime.spawn(async move {
        let engine = engine_slot.lock().await.clone();
        let result = match engine {
            Some(engine) => {
                engine
                    .load_newer(chat_id.clone(), after_created_at, after_id)
                    .await
            }
            None => Err(AppError::new(
                "chat_engine_unavailable",
                crate::errors::ui_issue_json("chat_list_busy"),
            )),
        };
        match result {
            Ok((page, has_more_newer)) => {
                let newer_messages = messages_json(&page.items);
                let selected_chat_id_state = selected_chat_id_state.clone();
                let selection_generation = selection_generation.clone();
                let selected_chat_id = chat_id.clone();
                let _ = ui_dispatcher.queue(move |mut object| {
                    if page_generation.load(Ordering::Acquire) != expected_page
                        || selection_generation.load(Ordering::Acquire) != expected_generation
                        || !selected_chat_id_state
                            .read()
                            .is_ok_and(|selected| *selected == selected_chat_id)
                    {
                        return;
                    }
                    object
                        .as_mut()
                        .set_newer_messages_json(String::from(newer_messages));
                    object.as_mut().set_has_more_newer_messages(has_more_newer);
                    object.as_mut().set_message_issue(String::from(""));
                    object.as_mut().set_loading_newer_messages(false);
                });
            }
            Err(error) => {
                let message = error.ui_issue_json();
                let selected_chat_id_state = selected_chat_id_state.clone();
                let selection_generation = selection_generation.clone();
                let selected_chat_id = chat_id.clone();
                let _ = ui_dispatcher.queue(move |mut object| {
                    if page_generation.load(Ordering::Acquire) != expected_page
                        || selection_generation.load(Ordering::Acquire) != expected_generation
                        || !selected_chat_id_state
                            .read()
                            .is_ok_and(|selected| *selected == selected_chat_id)
                    {
                        return;
                    }
                    object.as_mut().set_message_issue(String::from(message));
                    object.as_mut().set_loading_newer_messages(false);
                });
            }
        }
    });
}

pub(super) fn load_more_chats(mut this: Pin<&mut backend_model::AppBackend>) {
    if *this.loading_more_chats() || !*this.has_more_chats() {
        return;
    }
    this.as_mut().set_loading_more_chats(true);
    let engine_slot = this.rust().message_engine.clone();
    let startup_data = StartupData::new(this.rust().auth.clone());
    let startup_generation = this.rust().startup_generation.clone();
    let expected_generation = startup_generation.load(Ordering::Acquire);
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut().set_loading_more_chats(false);
        return;
    };
    runtime.spawn(async move {
        let engine = engine_slot.lock().await.clone();
        let result = match engine.as_ref() {
            Some(engine) => engine.load_more_chats().await,
            None => Err(crate::errors::AppError::new(
                "chat_engine_unavailable",
                "A lista de conversas ainda não está pronta.",
            )),
        };
        let (profiles_json, page_rows, missing_photo_ids) = match (&result, engine.as_ref()) {
            (Ok(page), Some(engine)) => {
                let ids = crate::startup_data::chat_avatar_ids(&page.items);
                let cached = engine
                    .cached_profile_photos(ids.clone())
                    .await
                    .unwrap_or_default();
                let missing = ids
                    .into_iter()
                    .filter(|id| !cached.contains_key(id))
                    .collect();
                (
                    crate::startup_data::chat_profiles_json(&page.items, &cached),
                    Some(conversations_json(&page.items)),
                    missing,
                )
            }
            _ => (String::new(), None, Vec::new()),
        };
        let refresh_engine = engine.clone();
        let refresh_thread = ui_dispatcher.clone();
        let refresh_startup_data = startup_data.clone();
        let refresh_generation = startup_generation.clone();
        let refresh_profiles = result.as_ref().ok().map(|page| page.items.clone());
        let _ = ui_dispatcher.queue(move |mut object| {
            if startup_generation.load(Ordering::Acquire) != expected_generation
                || object.rust().auth_state != AUTHENTICATED
            {
                return;
            }
            object.as_mut().set_loading_more_chats(false);
            match result {
                Ok(page) => {
                    object
                        .as_mut()
                        .set_next_conversations_json(String::from(page_rows.unwrap_or_default()));
                    object
                        .as_mut()
                        .set_chat_profiles_json(String::from(profiles_json));
                    object.as_mut().set_has_more_chats(page.has_more);
                }
                Err(error) => {
                    object
                        .as_mut()
                        .set_startup_error(String::from(error.ui_issue_json()));
                }
            }
        });
        if !missing_photo_ids.is_empty()
            && let (Some(engine), Some(conversations)) = (refresh_engine, refresh_profiles)
        {
            tokio::spawn(async move {
                let fetched = match refresh_startup_data
                    .chat_avatar_photos(missing_photo_ids)
                    .await
                {
                    Ok(photos) => photos,
                    Err(error) => {
                        eprintln!("[chat-avatar] photo refresh failed: {}", error.message);
                        return;
                    }
                };
                if fetched.is_empty()
                    || refresh_generation.load(Ordering::Acquire) != expected_generation
                    || engine.save_profile_photos(fetched).await.is_err()
                {
                    return;
                }
                let ids = crate::startup_data::chat_avatar_ids(&conversations);
                let photos = engine.cached_profile_photos(ids).await.unwrap_or_default();
                let profiles_json =
                    crate::startup_data::chat_profiles_json(&conversations, &photos);
                let _ = refresh_thread.queue(move |mut object| {
                    if refresh_generation.load(Ordering::Acquire) != expected_generation {
                        return;
                    }
                    object
                        .as_mut()
                        .set_chat_profiles_json(String::from(profiles_json));
                });
            });
        }
    });
}

pub(super) fn set_chat_muted(
    mut this: Pin<&mut backend_model::AppBackend>,
    chat_id: String,
    muted: bool,
) {
    if this.rust().auth_state != AUTHENTICATED || chat_id.trim().is_empty() {
        return;
    }
    let engine_slot = this.rust().message_engine.clone();
    let startup_generation = this.rust().startup_generation.clone();
    let expected_generation = startup_generation.load(Ordering::Acquire);
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut()
            .set_message_issue(String::from(crate::errors::ui_issue_json("chat_list_busy")));
        return;
    };
    runtime.spawn(async move {
        let result = async {
            let engine = engine_slot.lock().await.clone().ok_or_else(|| {
                AppError::new(
                    "chat_engine_unavailable",
                    "A lista de conversas ainda não está pronta.",
                )
            })?;
            engine.set_chat_muted(chat_id.clone(), muted).await?;
            engine.cached_chat(chat_id).await
        }
        .await;
        if let Err(error) = &result {
            eprintln!("[chat-mute] preference persistence failed: {error}");
        }
        let _ = ui_dispatcher.queue(move |mut object| {
            if startup_generation.load(Ordering::Acquire) != expected_generation {
                return;
            }
            match result {
                Ok(Some(conversation)) => {
                    if let Some(updated) =
                        super::replace_conversation_json(object.conversations_json(), &conversation)
                    {
                        object
                            .as_mut()
                            .set_conversations_json(String::from(updated));
                    }
                    let storage_issue = crate::errors::ui_issue_json("local_store");
                    if object.message_issue() == &storage_issue {
                        object.as_mut().set_message_issue(String::from(""));
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    object
                        .as_mut()
                        .set_message_issue(String::from(error.ui_issue_json()));
                }
            }
        });
    });
}

pub(super) fn change_chat_sections(
    mut this: Pin<&mut backend_model::AppBackend>,
    change_json: String,
) {
    if this.rust().auth_state != AUTHENTICATED || *this.chat_sections_saving() {
        return;
    }
    let change = match serde_json::from_str::<SectionChange>(&change_json.to_string()) {
        Ok(change) => change,
        Err(_) => {
            this.as_mut()
                .set_chat_sections_issue(String::from(crate::errors::ui_issue_json("generic")));
            return;
        }
    };
    this.as_mut().set_chat_sections_saving(true);
    this.as_mut().set_chat_sections_issue(String::from(""));
    let auth = this.rust().auth.clone();
    let engine_slot = this.rust().message_engine.clone();
    let write_lock = this.rust().chat_sections_write.clone();
    let startup_generation = this.rust().startup_generation.clone();
    let expected_generation = startup_generation.load(Ordering::Acquire);
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut().set_chat_sections_saving(false);
        this.as_mut()
            .set_chat_sections_issue(String::from(crate::errors::ui_issue_json("chat_list_busy")));
        return;
    };
    runtime.spawn(async move {
        let _operation = write_lock.lock().await;
        let result = async {
            let engine = engine_slot.lock().await.clone().ok_or_else(|| {
                AppError::new(
                    "chat_engine_unavailable",
                    "A lista de conversas ainda não está pronta.",
                )
            })?;
            let sections = StartupData::new(auth).change_chat_sections(change).await?;
            engine.save_chat_sections(sections.clone()).await?;
            Ok::<_, AppError>(sections)
        }
        .await;
        let section_json = result
            .as_ref()
            .ok()
            .and_then(|sections| serde_json::to_string(sections).ok())
            .unwrap_or_else(|| "[]".into());
        let _ = ui_dispatcher.queue(move |mut object| {
            if startup_generation.load(Ordering::Acquire) != expected_generation {
                return;
            }
            object.as_mut().set_chat_sections_saving(false);
            match result {
                Ok(_) => {
                    object
                        .as_mut()
                        .set_chat_sections_json(String::from(section_json));
                    object.as_mut().set_chat_sections_issue(String::from(""));
                }
                Err(error) => {
                    object
                        .as_mut()
                        .set_chat_sections_issue(String::from(error.ui_issue_json()));
                }
            }
        });
    });
}

pub(super) fn load_chat_members(this: Pin<&mut backend_model::AppBackend>, chat_id: String) {
    let chat_id = chat_id.to_string();
    if chat_id.trim().is_empty() {
        return;
    }
    let generation_slot = this.rust().members_generation.clone();
    let generation = generation_slot
        .fetch_add(1, Ordering::AcqRel)
        .wrapping_add(1);
    let engine_slot = this.rust().message_engine.clone();
    let user_id_slot = this.rust().current_user_id.clone();
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        return;
    };
    runtime.spawn(async move {
        let current_user_id = user_id_slot.lock().await.clone().unwrap_or_default();
        let result = match engine_slot.lock().await.clone() {
            Some(engine) => engine.chat_members(chat_id).await,
            None => Err(crate::errors::AppError::new(
                "chat_engine_unavailable",
                "A lista de participantes ainda não está pronta.",
            )),
        };
        if let Ok(members) = result {
            let serialized = chat_members_json(&members, &current_user_id);
            let generation_slot = generation_slot.clone();
            let _ = ui_dispatcher.queue(move |mut object| {
                if generation_slot.load(Ordering::Acquire) == generation {
                    object
                        .as_mut()
                        .set_chat_members_json(String::from(serialized));
                }
            });
        }
    });
}

pub(super) fn load_chat_avatar_members(this: Pin<&mut backend_model::AppBackend>, chat_id: String) {
    let chat_id = chat_id.to_string();
    if chat_id.trim().is_empty() || chat_id.len() > 512 || this.rust().auth_state != AUTHENTICATED {
        return;
    }
    let engine_slot = this.rust().message_engine.clone();
    let startup_generation = this.rust().startup_generation.clone();
    let expected_generation = startup_generation.load(Ordering::Acquire);
    let startup_data = StartupData::with_media_token_cache(
        this.rust().auth.clone(),
        this.rust().teams_media_token_cache.clone(),
    );
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        return;
    };
    runtime.spawn(async move {
        let Some(engine) = engine_slot.lock().await.clone() else {
            return;
        };
        if startup_generation.load(Ordering::Acquire) != expected_generation {
            return;
        }
        let mut cached_conversation = engine.cached_chat(chat_id.clone()).await.ok().flatten();
        // Graph's chat catalog omits the configured group picture. For rows
        // whose photo metadata is therefore unknown, resolve ChatSvc details
        // lazily when the avatar enters the viewport. This avoids guessing
        // that a group has no photo and rendering a participant mosaic in its
        // place. The request is bounded and does not block the first row.
        let avatar_detail_task = cached_conversation
            .as_ref()
            .filter(|chat| {
                chat.chat_type.eq_ignore_ascii_case("group") && !chat.avatar_photo_metadata_known
            })
            .map(|_| {
                let detail_engine = engine.clone();
                let detail_chat_id = chat_id.clone();
                tokio::spawn(async move {
                    let _permit = CHAT_AVATAR_DETAIL_REQUESTS.acquire().await.ok()?;
                    let refreshed = tokio::time::timeout(
                        std::time::Duration::from_secs(6),
                        detail_engine.refresh_chat_details(detail_chat_id.clone()),
                    )
                    .await
                    .ok()?;
                    refreshed.ok()?;
                    detail_engine
                        .cached_chat(detail_chat_id)
                        .await
                        .ok()
                        .flatten()
                })
            });
        let members = {
            let Ok(_permit) = CHAT_AVATAR_ROSTER_REQUESTS.acquire().await else {
                return;
            };
            match engine.chat_avatar_members(chat_id.clone()).await {
                Ok(members) => members,
                Err(error) => {
                    // The configured group photo is independent of the member
                    // roster. Keep loading it even if the roster endpoint is
                    // unavailable so the row can still show the chat avatar.
                    eprintln!(
                        "[chat-avatar] member roster fetch failed code={}",
                        error.code
                    );
                    Vec::new()
                }
            }
        };
        if startup_generation.load(Ordering::Acquire) != expected_generation {
            return;
        }

        // ConversationAvatar in the React client loads a configured group
        // image only when its row becomes visible. Mirror that behavior
        // here instead of depending on the bounded startup prefetch.
        if let Some(task) = avatar_detail_task
            && let Ok(Some(refreshed)) = task.await
        {
            let avatar_metadata_update = serde_json::json!([{
                "chatId": refreshed.id,
                "hasCustomAvatar": refreshed.has_custom_avatar,
                "avatarPhotoMetadataKnown": refreshed.avatar_photo_metadata_known,
            }])
            .to_string();
            let update_generation = startup_generation.clone();
            let update_dispatcher = ui_dispatcher.clone();
            let _ = update_dispatcher.queue(move |mut object| {
                if update_generation.load(Ordering::Acquire) == expected_generation {
                    object
                        .as_mut()
                        .set_chat_sync_updates_json(avatar_metadata_update);
                }
            });
            cached_conversation = Some(refreshed);
        }
        let mut custom_avatar_source = String::new();
        if let Some(conversation) = cached_conversation
            .as_ref()
            .filter(|conversation| conversation.has_custom_avatar)
        {
            let cache_key = format!("chat-avatar:{}", chat_id.to_ascii_lowercase());
            let cached = engine
                .cached_profile_photos(vec![cache_key.clone()])
                .await
                .unwrap_or_default();
            if let Some(Some(photo)) = cached.get(&cache_key) {
                custom_avatar_source = photo.clone();
            } else {
                match startup_data
                    .chat_custom_avatar_photos(std::slice::from_ref(&conversation))
                    .await
                {
                    Ok(fetched) => {
                        let cache = fetched
                            .into_iter()
                            .map(|(id, photo)| {
                                (format!("chat-avatar:{}", id.to_ascii_lowercase()), photo)
                            })
                            .collect::<std::collections::HashMap<_, _>>();
                        if engine.save_profile_photos(cache.clone()).await.is_ok() {
                            custom_avatar_source = cache
                                .get(&cache_key)
                                .and_then(|photo| photo.as_deref())
                                .unwrap_or_default()
                                .to_owned();
                        }
                    }
                    Err(error) => eprintln!(
                        "[chat-avatar] custom image fetch failed code={}",
                        error.code
                    ),
                }
            }
        }

        let ids = members
            .iter()
            .map(|member| {
                member
                    .user_id
                    .strip_prefix("8:orgid:")
                    .unwrap_or(&member.user_id)
                    .to_ascii_lowercase()
            })
            .collect::<Vec<_>>();
        let mut photos = engine
            .cached_profile_photos(ids.clone())
            .await
            .unwrap_or_default();
        let missing = ids
            .iter()
            .filter(|id| !photos.contains_key(*id))
            .cloned()
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            match startup_data.chat_avatar_photos(missing.clone()).await {
                Ok(fetched) => {
                    let _ = engine.save_profile_photos(fetched.clone()).await;
                    photos.extend(fetched);
                }
                Err(error) => eprintln!(
                    "[chat-avatar] photo fetch failed missing={} code={}",
                    missing.len(),
                    error.code
                ),
            }
        }
        let member_json = serde_json::json!({
            "chatId": chat_id,
            "members": &members,
            "customAvatarSource": custom_avatar_source,
        });
        let payload = member_json.to_string();
        let profiles = crate::startup_data::chat_profiles_for_members_json(&members, &photos);
        let _ = ui_dispatcher.queue(move |mut object| {
            if startup_generation.load(Ordering::Acquire) != expected_generation
                || object.rust().auth_state != AUTHENTICATED
            {
                return;
            }
            object
                .as_mut()
                .set_chat_avatar_members_json(String::from(payload));
            object
                .as_mut()
                .set_chat_profiles_json(String::from(profiles));
        });
    });
}

pub(super) fn load_chat_unread_states(
    mut this: Pin<&mut backend_model::AppBackend>,
    chat_ids_json: String,
) {
    let chat_ids = match serde_json::from_str::<Vec<String>>(&chat_ids_json.to_string()) {
        Ok(ids) if ids.len() <= 200 => ids,
        _ => {
            this.as_mut()
                .set_chat_unread_issue(String::from(crate::errors::ui_issue_json("generic")));
            return;
        }
    };
    if chat_ids.is_empty() {
        this.as_mut()
            .set_chat_unread_states_json(String::from("[]"));
        this.as_mut().set_chat_unread_issue(String::from(""));
        return;
    }
    let engine_slot = this.rust().message_engine.clone();
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut()
            .set_chat_unread_issue(String::from(crate::errors::ui_issue_json("chat_list_busy")));
        return;
    };
    runtime.spawn(async move {
        let result = match engine_slot.lock().await.clone() {
            Some(engine) => engine.chat_unread_states(chat_ids).await,
            None => Err(AppError::new(
                "chat_engine_unavailable",
                crate::errors::ui_issue_json("chat_list_busy"),
            )),
        };
        let _ = ui_dispatcher.queue(move |mut object| match result {
            Ok(states) => {
                object.as_mut().set_chat_unread_states_json(String::from(
                    serde_json::to_string(&states).unwrap_or_else(|_| "[]".into()),
                ));
                object.as_mut().set_chat_unread_issue(String::from(""));
            }
            Err(error) => {
                object
                    .as_mut()
                    .set_chat_unread_issue(String::from(error.ui_issue_json()));
            }
        });
    });
}
