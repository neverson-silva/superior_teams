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

pub(super) fn load_profile_hover_details(
    this: Pin<&mut backend_model::AppBackend>,
    user_id: String,
) {
    let user_id = user_id.trim().to_owned();
    if this.rust().auth_state != AUTHENTICATED || user_id.is_empty() {
        return;
    }
    let request_generation = this
        .rust()
        .profile_hover_details_generation
        .fetch_add(1, Ordering::AcqRel)
        .wrapping_add(1);
    let profile_generation = this.rust().profile_hover_details_generation.clone();
    let startup_generation = this.rust().startup_generation.clone();
    let expected_startup_generation = startup_generation.load(Ordering::Acquire);
    let auth = this.rust().auth.clone();
    let engine_slot = this.rust().message_engine.clone();
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        return;
    };

    runtime.spawn(async move {
        let engine = engine_slot.lock().await.clone();
        if let Some(engine) = engine.as_ref()
            && let Ok(Some(cached)) = engine.cached_profile_card(user_id.clone()).await
            && serde_json::from_str::<serde_json::Value>(&cached)
                .ok()
                .and_then(|value| {
                    value
                        .get("id")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned)
                })
                .is_some_and(|cached_id| {
                    crate::infrastructure::remote::teams_presence::normalize_id(&cached_id)
                        == crate::infrastructure::remote::teams_presence::normalize_id(&user_id)
                })
        {
            let cache_profile_generation = profile_generation.clone();
            let cache_startup_generation = startup_generation.clone();
            let _ = ui_dispatcher.queue(move |mut object| {
                if cache_profile_generation.load(Ordering::Acquire) == request_generation
                    && cache_startup_generation.load(Ordering::Acquire)
                        == expected_startup_generation
                {
                    object.as_mut().set_profile_hover_details_json(cached);
                }
            });
        }
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            StartupData::new(auth).chat_profile_hover_details(&user_id),
        )
        .await;
        let successful_json = match &result {
            Ok(Ok(details)) => serde_json::to_string(details).ok(),
            _ => None,
        };
        if let (Some(engine), Some(details_json)) = (engine.as_ref(), successful_json.as_ref()) {
            if let Err(error) = engine
                .save_profile_card(user_id.clone(), details_json.clone())
                .await
            {
                eprintln!("[profile-card] local cache write failed: {}", error.code);
            }
        }
        let serialized = match result {
            Ok(Ok(details)) => serde_json::to_string(&details).unwrap_or_else(|_| "{}".into()),
            Ok(Err(error)) => serde_json::json!({
                "id": user_id,
                "issue": error.ui_issue_json(),
                "retrievedAt": chrono::Utc::now().timestamp_millis().max(0) as u64
            })
            .to_string(),
            Err(_) => serde_json::json!({
                "id": user_id,
                "issue": crate::errors::ui_issue_json("microsoft_unavailable"),
                "retrievedAt": chrono::Utc::now().timestamp_millis().max(0) as u64
            })
            .to_string(),
        };
        let _ = ui_dispatcher.queue(move |mut object| {
            if profile_generation.load(Ordering::Acquire) == request_generation
                && startup_generation.load(Ordering::Acquire) == expected_startup_generation
            {
                object.as_mut().set_profile_hover_details_json(serialized);
            }
        });
    });
}

pub(super) fn translate_chat_message(
    this: Pin<&mut backend_model::AppBackend>,
    chat_id: String,
    message_id: String,
    target_language: String,
) {
    if this.rust().auth_state != AUTHENTICATED {
        return;
    }
    let auth = this.rust().auth.clone();
    let media_token_cache = this.rust().teams_media_token_cache.clone();
    let authz_cache = this.rust().authz_cache.clone();
    let generation = this.rust().startup_generation.clone();
    let expected_generation = generation.load(Ordering::Acquire);
    let dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        return;
    };
    runtime.spawn(async move {
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(20),
            StartupData::with_caches(auth, media_token_cache, authz_cache)
                .translate_message_for_display(&chat_id, &message_id, None, &target_language),
        )
        .await;
        let update = match result {
            Ok(Ok(translated)) => serde_json::json!({
                "kind": "translation",
                "chatId": chat_id,
                "messageId": translated.message_id,
                "contentJson": translated.content_json,
            }),
            Ok(Err(error)) => serde_json::json!({
                "kind": "translation",
                "chatId": chat_id,
                "messageId": message_id,
                "issue": error.code,
            }),
            Err(_) => serde_json::json!({
                "kind": "translation",
                "chatId": chat_id,
                "messageId": message_id,
                "issue": "timeout",
            }),
        }
        .to_string();
        let _ = dispatcher.queue(move |mut backend| {
            if generation.load(Ordering::Acquire) == expected_generation {
                backend.as_mut().queue_chat_feature_update(update);
            }
        });
    });
}

pub(super) fn ask_chat_assistant(
    this: Pin<&mut backend_model::AppBackend>,
    chat_id: String,
    prompt: String,
    locale: String,
) {
    if this.rust().auth_state != AUTHENTICATED {
        return;
    }
    let auth = this.rust().auth.clone();
    let user_id = this.rust().current_user_id.clone();
    let generation = this.rust().startup_generation.clone();
    let expected_generation = generation.load(Ordering::Acquire);
    let dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        return;
    };
    runtime.spawn(async move {
        let user_id = user_id.lock().await.clone().unwrap_or_default();
        let offset = chrono::Local::now()
            .offset()
            .local_minus_utc()
            .div_euclid(3600);
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(60),
            StartupData::new(auth)
                .request_chat_assistant_answer(&user_id, &chat_id, &prompt, &locale, offset),
        )
        .await;
        let update = match result {
            Ok(Ok(answer)) => serde_json::json!({
                "kind": "assistant",
                "chatId": chat_id,
                "prompt": prompt,
                "answer": answer,
            }),
            Ok(Err(error)) => serde_json::json!({
                "kind": "assistant",
                "chatId": chat_id,
                "prompt": prompt,
                "issue": error.code,
            }),
            Err(_) => serde_json::json!({
                "kind": "assistant",
                "chatId": chat_id,
                "prompt": prompt,
                "issue": "timeout",
            }),
        }
        .to_string();
        let _ = dispatcher.queue(move |mut backend| {
            if generation.load(Ordering::Acquire) == expected_generation {
                backend.as_mut().queue_chat_feature_update(update);
            }
        });
    });
}

pub(super) fn load_chat_pins(this: Pin<&mut backend_model::AppBackend>, chat_id: String) {
    if this.rust().auth_state != AUTHENTICATED {
        return;
    }
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        return;
    };
    let engines = this.rust().message_engine.clone();
    let dispatcher = this.ui_dispatcher();
    let selection = this.rust().selection_generation.clone();
    let expected_selection = selection.load(Ordering::Acquire);
    let startup = this.rust().startup_generation.clone();
    let expected_startup = startup.load(Ordering::Acquire);
    runtime.spawn(async move {
        let Some(engine) = engines.lock().await.clone() else { return; };
        // The persisted pin IDs are visible before any network request finishes.
        if let Ok(ids) = engine.cached_pinned_chat_message_ids(chat_id.clone()).await {
            let update = serde_json::json!({"kind":"pins", "chatId":chat_id, "ids":ids}).to_string();
            let selection = selection.clone();
            let startup = startup.clone();
            let _ = dispatcher.queue(move |mut backend| {
                if selection.load(Ordering::Acquire) == expected_selection
                    && startup.load(Ordering::Acquire) == expected_startup
                {
                    backend.as_mut().queue_chat_feature_update(update);
                }
            });
        }
        if selection.load(Ordering::Acquire) != expected_selection
            || startup.load(Ordering::Acquire) != expected_startup { return; }
        match engine.pinned_chat_message_ids(chat_id.clone()).await {
            Ok(ids) => {
                let preview = if let Some(id) = ids.first() {
                    engine.chat_message_by_id(chat_id.clone(), id.clone()).await.ok().map(|message| {
                        serde_json::json!({
                            "id":message.id, "author":message.sender_name,
                            "body":message.content.preview().chars().take(240).collect::<String>(),
                            "date":message.created_at
                        })
                    })
                } else { None };
                let update = serde_json::json!({"kind":"pins", "chatId":chat_id, "ids":ids, "preview":preview}).to_string();
                let _ = dispatcher.queue(move |mut backend| {
                    if selection.load(Ordering::Acquire) == expected_selection
                        && startup.load(Ordering::Acquire) == expected_startup
                    {
                        backend.as_mut().queue_chat_feature_update(update);
                    }
                });
            }
            Err(error) => eprintln!("[chat-pins] refresh failed code={}", error.code),
        }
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
    let selection_generation = this.rust().selection_generation.clone();
    let generation = selection_generation
        .fetch_add(1, Ordering::AcqRel)
        .wrapping_add(1);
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
        let started = std::time::Instant::now();
        let database = database_slot.lock().await.clone();
        let engine = engine_slot.lock().await.clone();
        let page = match (engine.as_ref(), database.as_ref()) {
            (Some(engine), _) => engine
                .local_latest_messages_for_projection(chat_id.clone())
                .await
                .ok(),
            (None, Some(database)) => database
                .latest_messages_for_projection(
                    chat_id.clone(),
                    crate::application::message_engine::CHAT_OPEN_PROJECTION_PAGE_SIZE,
                )
                .await
                .ok(),
            (None, None) => None,
        };
        crate::startup_trace::event(
            "conversation.phase",
            expected_startup,
            &operation,
            &format!("phase=local_messages us={}", started.elapsed().as_micros()),
        );
        if selection_generation.load(Ordering::Acquire) != generation
            || startup_generation.load(Ordering::Acquire) != expected_startup
        {
            return;
        }
        let (serialized, has_more_older, local_count) = page.map_or_else(
            || ("[]".to_owned(), false, 0),
            |page| {
                let count = page.items.len();
                (messages_json(&page.items), page.has_more_older, count)
            },
        );
        let cached_generation = selection_generation.clone();
        let account_generation = startup_generation.clone();
        let operation_for_publish = operation.clone();
        let chat_tag_for_publish = chat_tag.clone();
        let _ = ui_dispatcher.queue(move |mut object| {
            if cached_generation.load(Ordering::Acquire) == generation
                && account_generation.load(Ordering::Acquire) == expected_startup
            {
                object.as_mut().set_messages_json(serialized);
                object.as_mut().set_has_more_older_messages(has_more_older);
                crate::startup_trace::event(
                    "conversation.local_published",
                    expected_startup,
                    &operation_for_publish,
                    &format!("chat={chat_tag_for_publish} message_count={local_count}"),
                );
            }
        });

        if mark_read && let Some(engine) = engine {
            // The read receipt is independent of loading or syncing message history.
            let chat_id = chat_id.clone();
            let startup_generation = startup_generation.clone();
            let ui_dispatcher = ui_dispatcher.clone();
            let operation = operation.clone();
            tokio::spawn(async move {
                let started = std::time::Instant::now();
                if engine.mark_chat_read(chat_id.clone()).await.is_ok() {
                    let unread_state = serde_json::json!([{
                        "chatId": chat_id,
                        "isUnread": false
                    }]);
                    let serialized = unread_state.to_string();
                    let unread_count = engine.unread_non_muted_chat_count().await.ok();
                    let chat_update = engine
                        .cached_chat(chat_id.clone())
                        .await
                        .ok()
                        .flatten()
                        .map(|conversation| {
                            crate::startup_data::conversations_json(&[conversation])
                        });
                    let startup_generation = startup_generation.clone();
                    let _ = ui_dispatcher.queue(move |mut object| {
                        if startup_generation.load(Ordering::Acquire) == expected_startup {
                            object.as_mut().set_chat_unread_states_json(serialized);
                            if let Some(count) = unread_count {
                                object.as_mut().set_chat_unread_count(count);
                            }
                            if let Some(chat_update) = chat_update {
                                object.as_mut().set_chat_sync_updates_json(chat_update);
                            }
                        }
                    });
                }
                crate::startup_trace::event(
                    "conversation.phase",
                    expected_startup,
                    &operation,
                    &format!("phase=mark_read us={}", started.elapsed().as_micros()),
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

pub(super) fn sync_projected_chatlist_rows(
    this: Pin<&mut backend_model::AppBackend>,
    chat_ids: Vec<String>,
) {
    if chat_ids.is_empty() || this.rust().auth_state != AUTHENTICATED {
        return;
    }
    let mut unique = HashSet::new();
    let chat_ids = chat_ids
        .into_iter()
        .filter(|chat_id| {
            !chat_id.is_empty()
                && !chat_id.starts_with("local:")
                && !chat_id.starts_with("team-channel:")
                && unique.insert(chat_id.clone())
        })
        .collect::<Vec<_>>();
    if chat_ids.is_empty() {
        return;
    }

    let engine_slot = this.rust().message_engine.clone();
    let startup_generation = this.rust().startup_generation.clone();
    let expected_generation = startup_generation.load(Ordering::Acquire);
    let selected_chat_id_state = this.rust().selected_chat_id_state.clone();
    let selection_generation = this.rust().selection_generation.clone();
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        return;
    };

    runtime.spawn(async move {
        if startup_generation.load(Ordering::Acquire) != expected_generation {
            return;
        }
        let engine = engine_slot.lock().await.clone();
        let Some(engine) = engine else {
            return;
        };
        let selected = selected_chat_id_state
            .read()
            .map(|selected| selected.clone())
            .unwrap_or_default();
        let priority = (!selected.is_empty()).then_some(selected.as_str());
        let keep_going = || startup_generation.load(Ordering::Acquire) == expected_generation;
        let outcome = sync_projected_chat_ids(&engine, chat_ids, priority, &keep_going).await;
        if keep_going() {
            publish_chat_sync_outcome(
                &engine,
                &ui_dispatcher,
                &startup_generation,
                expected_generation,
                &selected_chat_id_state,
                &selection_generation,
                "projected Chatlist warmup",
                outcome,
            )
            .await;
        }
    });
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
    let (cancel_page, cancelled) = tokio::sync::oneshot::channel();
    this.as_mut().rust_mut().older_page_cancel = Some(cancel_page);

    runtime.spawn(async move {
        let started = std::time::Instant::now();
        if crate::startup_trace::enabled() {
            crate::startup_trace::event(
                "conversation.older_page_started",
                crate::startup_trace::generation(),
                "message-timeline",
                "source=scroll",
            );
        }
        let engine = engine_slot.lock().await.clone();
        let result = match engine {
            Some(engine) => {
                engine
                    .load_older_for_timeline(
                        chat_id.clone(),
                        before_created_at,
                        before_id,
                        cancelled,
                    )
                    .await
            }
            None => Err(AppError::new(
                "chat_engine_unavailable",
                crate::errors::ui_issue_json("chat_list_busy"),
            )),
        };

        match result {
            Ok(page) => {
                if crate::startup_trace::enabled() {
                    crate::startup_trace::event(
                        "conversation.older_page_ready",
                        crate::startup_trace::generation(),
                        "message-timeline",
                        &format!(
                            "rows={} has_more={} elapsed_us={}",
                            page.items.len(),
                            page.has_more_older,
                            started.elapsed().as_micros(),
                        ),
                    );
                }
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
                if crate::startup_trace::enabled() {
                    crate::startup_trace::event(
                        "conversation.older_page_failed",
                        crate::startup_trace::generation(),
                        "message-timeline",
                        &format!(
                            "code={} elapsed_us={}",
                            error.code,
                            started.elapsed().as_micros(),
                        ),
                    );
                }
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

pub(super) fn hide_chat(this: Pin<&mut backend_model::AppBackend>, chat_id: String) {
    if this.rust().auth_state != AUTHENTICATED || chat_id.starts_with("local:") {
        return;
    }
    let engine_slot = this.rust().message_engine.clone();
    let startup_generation = this.rust().startup_generation.clone();
    let expected_generation = startup_generation.load(Ordering::Acquire);
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get() else {
        return;
    };
    runtime.spawn(async move {
        if startup_generation.load(Ordering::Acquire) != expected_generation {
            return;
        }
        let Some(engine) = engine_slot.lock().await.clone() else {
            return;
        };
        let result = async {
            engine.hide_chat_locally(chat_id).await?;
            let ids = engine.hidden_chat_ids().await?;
            let unread_count = engine.unread_non_muted_chat_count().await.ok();
            Ok::<_, AppError>((ids, unread_count))
        }
        .await;
        let _ = ui_dispatcher.queue(move |mut object| {
            if startup_generation.load(Ordering::Acquire) != expected_generation {
                return;
            }
            match result {
                Ok((ids, unread_count)) => {
                    object.as_mut().set_hidden_chat_ids(ids);
                    if let Some(count) = unread_count {
                        object.as_mut().set_chat_unread_count(count);
                    }
                }
                Err(error) => object.as_mut().set_message_issue(error.ui_issue_json()),
            }
        });
    });
}

pub(super) fn start_chat_conversation(
    mut this: Pin<&mut backend_model::AppBackend>,
    recipients_json: String,
    topic: Option<String>,
    select_created_chat: bool,
) {
    if this.rust().auth_state != AUTHENTICATED {
        this.as_mut()
            .set_message_issue(String::from(crate::errors::ui_issue_json("auth_required")));
        return;
    }
    let recipients = match serde_json::from_str::<Vec<String>>(&recipients_json) {
        Ok(recipients) => recipients,
        Err(_) => {
            this.as_mut().set_message_issue(
                AppError::new(
                    "invalid_chat_recipients",
                    "A lista de participantes é inválida.",
                )
                .ui_issue_json(),
            );
            return;
        }
    };
    if recipients.is_empty() {
        this.as_mut().set_message_issue(
            AppError::new(
                "missing_chat_recipient",
                "Adicione ao menos um participante para iniciar a conversa.",
            )
            .ui_issue_json(),
        );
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
    this.as_mut().set_message_issue(String::from(""));
    runtime.spawn(async move {
        let result = async {
            let engine = engine_slot.lock().await.clone().ok_or_else(|| {
                AppError::new(
                    "chat_engine_unavailable",
                    "A lista de conversas ainda não está pronta.",
                )
            })?;
            let conversation = engine
                .create_chat(crate::domain::message::CreateChatInput {
                    recipients,
                    guest_recipients: Vec::new(),
                    topic,
                })
                .await?;
            let hidden_chat_ids = engine.hidden_chat_ids().await.ok();
            let unread_count = engine.unread_non_muted_chat_count().await.ok();
            Ok::<_, AppError>((conversation, hidden_chat_ids, unread_count))
        }
        .await;
        let _ = ui_dispatcher.queue(move |mut object| {
            if startup_generation.load(Ordering::Acquire) != expected_generation
                || object.rust().auth_state != AUTHENTICATED
            {
                return;
            }
            match result {
                Ok((conversation, hidden_chat_ids, unread_count)) => {
                    let chat_id = conversation.id.clone();
                    object
                        .as_mut()
                        .set_chat_sync_updates_json(conversations_json(&[conversation]));
                    if let Some(hidden_chat_ids) = hidden_chat_ids {
                        object.as_mut().set_hidden_chat_ids(hidden_chat_ids);
                    }
                    if let Some(unread_count) = unread_count {
                        object.as_mut().set_chat_unread_count(unread_count);
                    }
                    object.as_mut().set_message_issue(String::from(""));
                    if select_created_chat {
                        select_chat(object.as_mut(), chat_id, false);
                    }
                }
                Err(error) => object
                    .as_mut()
                    .set_message_issue(String::from(error.ui_issue_json())),
            }
        });
    });
}

pub(super) fn mark_chat_unread_for_list(
    mut this: Pin<&mut backend_model::AppBackend>,
    chat_id: String,
) {
    if this.rust().auth_state != AUTHENTICATED {
        return;
    }
    let chat_id = chat_id.trim().to_owned();
    if chat_id.is_empty() {
        return;
    }
    let engine_slot = this.rust().message_engine.clone();
    let startup_generation = this.rust().startup_generation.clone();
    let expected_generation = startup_generation.load(Ordering::Acquire);
    let selection_generation = this.rust().selection_generation.clone();
    let expected_selection_generation = selection_generation.load(Ordering::Acquire);
    let was_selected_chat = this.selected_chat_id() == &chat_id;
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut()
            .set_message_issue(String::from(crate::errors::ui_issue_json("chat_list_busy")));
        return;
    };
    runtime.spawn(async move {
        let Some(engine) = engine_slot.lock().await.clone() else {
            let _ = ui_dispatcher.queue(move |mut object| {
                if startup_generation.load(Ordering::Acquire) == expected_generation {
                    object.as_mut().set_message_issue(String::from(
                        AppError::new(
                            "chat_engine_unavailable",
                            "A lista de conversas ainda não está pronta.",
                        )
                        .ui_issue_json(),
                    ));
                }
            });
            return;
        };
        let result = async {
            if engine.cached_chat(chat_id.clone()).await?.is_none() {
                return Err(AppError::new(
                    "chat_not_found",
                    "A conversa não está disponível.",
                ));
            }
            engine.mark_chat_unread_local(chat_id.clone()).await?;
            let conversation = engine.cached_chat(chat_id.clone()).await.ok().flatten();
            let unread_count = engine.unread_non_muted_chat_count().await.ok();
            Ok::<_, AppError>((conversation, unread_count))
        }
        .await;
        match result {
            Ok((conversation, unread_count)) => {
                let unread_chat_id = chat_id.clone();
                let local_startup_generation = startup_generation.clone();
                let local_dispatcher = ui_dispatcher.clone();
                let _ = local_dispatcher.queue(move |mut object| {
                    if local_startup_generation.load(Ordering::Acquire) != expected_generation {
                        return;
                    }
                    if let Some(conversation) = conversation {
                        object
                            .as_mut()
                            .set_chat_sync_updates_json(conversations_json(&[conversation]));
                    }
                    object.as_mut().set_chat_unread_states_json(
                        serde_json::json!([{"chatId": unread_chat_id, "isUnread": true}])
                            .to_string(),
                    );
                    if let Some(unread_count) = unread_count {
                        object.as_mut().set_chat_unread_count(unread_count);
                    }
                    object.as_mut().set_message_issue(String::from(""));
                });

                // Publish the local unread marker before waiting on the
                // provider. The remote operation can be slow or unavailable.
                tokio::spawn(async move {
                    let remote_result = engine.mark_chat_unread(chat_id.clone()).await;
                    if let Err(error) = &remote_result {
                        eprintln!(
                            "[chat-unread] remote mark failed; retained local state: {error}"
                        );
                    }
                    let switched = selection_generation.load(Ordering::Acquire)
                        != expected_selection_generation
                        && was_selected_chat;
                    if switched && let Err(error) = engine.mark_chat_read(chat_id.clone()).await {
                        eprintln!("[chat-unread] clear after switching failed: {error}");
                    }
                    let conversation = engine.cached_chat(chat_id.clone()).await.ok().flatten();
                    let unread_count = engine.unread_non_muted_chat_count().await.ok();
                    let _ = ui_dispatcher.queue(move |mut object| {
                        if startup_generation.load(Ordering::Acquire) != expected_generation {
                            return;
                        }
                        if let Some(conversation) = conversation {
                            object
                                .as_mut()
                                .set_chat_sync_updates_json(conversations_json(&[conversation]));
                        }
                        object.as_mut().set_chat_unread_states_json(
                            serde_json::json!([{"chatId": chat_id, "isUnread": !switched}])
                                .to_string(),
                        );
                        if let Some(unread_count) = unread_count {
                            object.as_mut().set_chat_unread_count(unread_count);
                        }
                    });
                });
            }
            Err(error) => {
                let _ = ui_dispatcher.queue(move |mut object| {
                    if startup_generation.load(Ordering::Acquire) == expected_generation {
                        object
                            .as_mut()
                            .set_message_issue(String::from(error.ui_issue_json()));
                    }
                });
            }
        }
    });
}

pub(super) fn mark_chat_read_from_list(
    mut this: Pin<&mut backend_model::AppBackend>,
    chat_id: String,
) {
    if this.rust().auth_state != AUTHENTICATED {
        return;
    }
    let chat_id = chat_id.trim().to_owned();
    if chat_id.is_empty() {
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
            if engine.cached_chat(chat_id.clone()).await?.is_none() {
                return Err(AppError::new(
                    "chat_not_found",
                    "A conversa não está disponível.",
                ));
            }
            engine.mark_chat_read(chat_id.clone()).await?;
            let conversation = engine.cached_chat(chat_id.clone()).await.ok().flatten();
            let unread_count = engine.unread_non_muted_chat_count().await.ok();
            Ok::<_, AppError>((conversation, unread_count))
        }
        .await;
        let _ = ui_dispatcher.queue(move |mut object| {
            if startup_generation.load(Ordering::Acquire) != expected_generation {
                return;
            }
            match result {
                Ok((conversation, unread_count)) => {
                    if let Some(conversation) = conversation {
                        object
                            .as_mut()
                            .set_chat_sync_updates_json(conversations_json(&[conversation]));
                    }
                    object.as_mut().set_chat_unread_states_json(
                        serde_json::json!([{"chatId": chat_id, "isUnread": false}]).to_string(),
                    );
                    if let Some(unread_count) = unread_count {
                        object.as_mut().set_chat_unread_count(unread_count);
                    }
                    object.as_mut().set_message_issue(String::from(""));
                }
                Err(error) => object
                    .as_mut()
                    .set_message_issue(String::from(error.ui_issue_json())),
            }
        });
    });
}

pub(super) fn restore_chat_from_hidden(
    mut this: Pin<&mut backend_model::AppBackend>,
    chat_id: String,
) {
    if this.rust().auth_state != AUTHENTICATED {
        return;
    }
    let chat_id = chat_id.trim().to_owned();
    if chat_id.is_empty() {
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
            engine.restore_chat_locally(chat_id.clone()).await?;
            let hidden_chat_ids = engine.hidden_chat_ids().await?;
            let conversation = engine.cached_chat(chat_id).await?;
            let unread_count = engine.unread_non_muted_chat_count().await.ok();
            Ok::<_, AppError>((hidden_chat_ids, conversation, unread_count))
        }
        .await;
        let _ = ui_dispatcher.queue(move |mut object| {
            if startup_generation.load(Ordering::Acquire) != expected_generation {
                return;
            }
            match result {
                Ok((hidden_chat_ids, conversation, unread_count)) => {
                    object.as_mut().set_hidden_chat_ids(hidden_chat_ids);
                    if let Some(conversation) = conversation {
                        object
                            .as_mut()
                            .set_chat_sync_updates_json(conversations_json(&[conversation]));
                    }
                    if let Some(unread_count) = unread_count {
                        object.as_mut().set_chat_unread_count(unread_count);
                    }
                    object.as_mut().set_message_issue(String::from(""));
                }
                Err(error) => object
                    .as_mut()
                    .set_message_issue(String::from(error.ui_issue_json())),
            }
        });
    });
}

pub(super) fn leave_group_from_list(
    mut this: Pin<&mut backend_model::AppBackend>,
    chat_id: String,
) {
    if this.rust().auth_state != AUTHENTICATED {
        return;
    }
    let chat_id = chat_id.trim().to_owned();
    if chat_id.is_empty() {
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
            engine.leave_chat(chat_id.clone()).await?;
            let hidden_chat_ids = engine.hidden_chat_ids().await.ok();
            let unread_count = engine.unread_non_muted_chat_count().await.ok();
            let page = engine.list_cached_chats().await.ok();
            Ok::<_, AppError>((hidden_chat_ids, unread_count, page))
        }
        .await;
        let _ = ui_dispatcher.queue(move |mut object| {
            if startup_generation.load(Ordering::Acquire) != expected_generation {
                return;
            }
            match result {
                Ok((hidden_chat_ids, unread_count, page)) => {
                    object.as_mut().set_chat_sync_updates_json(
                        serde_json::json!([{"chatId": chat_id.clone(), "removed": true}])
                            .to_string(),
                    );
                    if let Some(hidden_chat_ids) = hidden_chat_ids {
                        object.as_mut().set_hidden_chat_ids(hidden_chat_ids);
                    }
                    if let Some(unread_count) = unread_count {
                        object.as_mut().set_chat_unread_count(unread_count);
                    }
                    if let Some(page) = page {
                        object
                            .as_mut()
                            .set_conversations_json(conversations_json(&page.items));
                        object.as_mut().set_has_more_chats(page.has_more);
                    }
                    if object.selected_chat_id() == &chat_id {
                        object.as_mut().set_selected_chat_id(String::from(""));
                        object.as_mut().invalidate_message_pages();
                    }
                    object.as_mut().set_message_issue(String::from(""));
                }
                Err(error) => object
                    .as_mut()
                    .set_message_issue(String::from(error.ui_issue_json())),
            }
        });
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
        let (hidden_chat_ids, unread_count) = match (&result, engine.as_ref()) {
            (Ok(_), Some(engine)) => (
                engine.hidden_chat_ids().await.ok(),
                engine.unread_non_muted_chat_count().await.ok(),
            ),
            _ => (None, None),
        };
        let _ = ui_dispatcher.queue(move |mut object| {
            if startup_generation.load(Ordering::Acquire) != expected_generation
                || object.rust().auth_state != AUTHENTICATED
            {
                return;
            }
            object.as_mut().set_loading_more_chats(false);
            match result {
                Ok(page) => {
                    let new_presence_ids = crate::startup_data::chat_presence_ids(&page.items);
                    if !new_presence_ids.is_empty() {
                        object.as_mut().watch_presence_users(new_presence_ids);
                    }
                    if let Some(ids) = hidden_chat_ids {
                        object.as_mut().set_hidden_chat_ids(ids);
                    }
                    if let Some(count) = unread_count {
                        object.as_mut().set_chat_unread_count(count);
                    }
                    object
                        .as_mut()
                        .set_next_conversations_json(String::from(page_rows.unwrap_or_default()));
                    object
                        .as_mut()
                        .queue_chat_profile_updates(String::from(profiles_json));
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
                        .queue_chat_profile_updates(String::from(profiles_json));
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
            let previous_chat = engine.cached_chat(chat_id.clone()).await?;
            let mutation = engine.set_chat_muted(chat_id.clone(), muted).await;
            let chat = if mutation.is_err() {
                previous_chat
            } else {
                engine.cached_chat(chat_id).await?
            };
            let unread_count = engine.unread_non_muted_chat_count().await.ok();
            Ok::<_, AppError>((chat, unread_count, mutation))
        }
        .await;
        if let Err(error) = &result {
            eprintln!("[chat-mute] preference persistence failed: {error}");
        } else if let Ok((_, _, Err(error))) = &result {
            eprintln!("[chat-mute] remote preference update failed: {error}");
        }
        let _ = ui_dispatcher.queue(move |mut object| {
            if startup_generation.load(Ordering::Acquire) != expected_generation {
                return;
            }
            match result {
                Ok((chat, unread_count, mutation)) => {
                    if let Some(conversation) = chat {
                        if let Some(updated) = super::replace_conversation_json(
                            object.conversations_json(),
                            &conversation,
                        ) {
                            object
                                .as_mut()
                                .set_conversations_json(String::from(updated));
                        }
                    }
                    if let Some(count) = unread_count {
                        object.as_mut().set_chat_unread_count(count);
                    }
                    match mutation {
                        Ok(()) => {
                            let storage_issue = crate::errors::ui_issue_json("local_store");
                            if object.message_issue() == &storage_issue {
                                object.as_mut().set_message_issue(String::from(""));
                            }
                        }
                        Err(error) => {
                            object
                                .as_mut()
                                .set_message_issue(String::from(error.ui_issue_json()));
                        }
                    }
                }
                Err(error) => {
                    object
                        .as_mut()
                        .set_message_issue(String::from(error.ui_issue_json()));
                }
            }
        });
    });
}

pub(super) fn set_chat_history_offline(
    mut this: Pin<&mut backend_model::AppBackend>,
    chat_id: String,
    keep_offline: bool,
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
            engine.set_chat_history_offline(chat_id, keep_offline).await
        }
        .await;
        if let Err(error) = &result {
            eprintln!("[message-cache] offline history preference failed: {error}");
        }
        let _ = ui_dispatcher.queue(move |mut object| {
            if startup_generation.load(Ordering::Acquire) != expected_generation {
                return;
            }
            match result {
                Ok(()) => {
                    let storage_issue = crate::errors::ui_issue_json("local_store");
                    if object.message_issue() == &storage_issue {
                        object.as_mut().set_message_issue(String::from(""));
                    }
                }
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
    if this.rust().auth_state != AUTHENTICATED {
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
            let member_presence_ids: Vec<String> = members
                .iter()
                .filter_map(|member| member.user_id.clone())
                .filter(|id| !id.trim().is_empty())
                .collect();
            let serialized = chat_members_json(&members, &current_user_id);
            let generation_slot = generation_slot.clone();
            let _ = ui_dispatcher.queue(move |mut object| {
                if generation_slot.load(Ordering::Acquire) == generation {
                    if !member_presence_ids.is_empty() {
                        object.as_mut().watch_presence_users(member_presence_ids);
                    }
                    object
                        .as_mut()
                        .set_chat_members_json(String::from(serialized));
                }
            });
        }
    });
}

pub(super) fn load_chat_avatar_members(this: Pin<&mut backend_model::AppBackend>, chat_id: String) {
    static IN_FLIGHT_AVATAR_ROSTERS: std::sync::OnceLock<tokio::sync::Mutex<HashSet<String>>> =
        std::sync::OnceLock::new();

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
        let in_flight =
            IN_FLIGHT_AVATAR_ROSTERS.get_or_init(|| tokio::sync::Mutex::new(HashSet::new()));
        if !in_flight.lock().await.insert(chat_id.clone()) {
            return;
        }
        struct InFlightGuard(&'static tokio::sync::Mutex<HashSet<String>>, String);
        impl Drop for InFlightGuard {
            fn drop(&mut self) {
                if let Ok(mut guard) = self.0.try_lock() {
                    guard.remove(&self.1);
                } else if let Ok(handle) = tokio::runtime::Handle::try_current() {
                    let slot = self.0;
                    let key = std::mem::take(&mut self.1);
                    handle.spawn(async move {
                        slot.lock().await.remove(&key);
                    });
                }
            }
        }
        let _guard = InFlightGuard(in_flight, chat_id.clone());

        let Some(engine) = engine_slot.lock().await.clone() else {
            return;
        };
        if startup_generation.load(Ordering::Acquire) != expected_generation {
            return;
        }
        // The configured photo and the member mosaic can become ready
        // independently. Publish each as soon as its local or remote data arrives.
        let configured_photo = async {
            let Some(mut chat) = engine.cached_chat(chat_id.clone()).await.ok().flatten() else {
                return;
            };
            let mut refreshed_row = None;
            if !chat.avatar_photo_metadata_known {
                let Ok(_permit) = CHAT_AVATAR_DETAIL_REQUESTS.acquire().await else {
                    return;
                };
                if let Ok(Ok(_)) = tokio::time::timeout(
                    std::time::Duration::from_secs(6),
                    engine.refresh_chat_details(chat_id.clone()),
                )
                .await
                    && let Ok(Some(refreshed)) = engine.cached_chat(chat_id.clone()).await
                {
                    refreshed_row = Some(refreshed.clone());
                    chat = refreshed;
                }
            }
            let asset_key = format!("chat-avatar:{}", chat_id.to_ascii_lowercase());
            let cached = if chat.has_custom_avatar {
                engine
                    .cached_profile_photos(vec![asset_key.clone()])
                    .await
                    .unwrap_or_default()
            } else {
                HashMap::new()
            };
            let cached_source = cached.get(&asset_key).and_then(Option::as_deref);
            let metadata = serde_json::json!({
                "chatId": chat_id,
                "hasCustomAvatar": chat.has_custom_avatar,
                "avatarPhotoMetadataKnown": chat.avatar_photo_metadata_known,
                "customAvatarSource": cached_source,
            })
            .to_string();
            let generation = startup_generation.clone();
            let _ = ui_dispatcher.queue(move |mut object| {
                if generation.load(Ordering::Acquire) == expected_generation {
                    if let Some(refreshed) = refreshed_row {
                        object.as_mut().set_chat_sync_updates_json(
                            crate::startup_data::conversations_json(&[refreshed]),
                        );
                    }
                    object.as_mut().queue_chat_avatar_roster_updates(metadata);
                }
            });
            if !chat.has_custom_avatar
                || cached_source.is_some()
                || startup_generation.load(Ordering::Acquire) != expected_generation
            {
                return;
            }
            let account_id = engine.current_display_user_id().await.ok();
            let fetched_res = match account_id.as_deref().filter(|id| !id.trim().is_empty()) {
                Some(acct) => {
                    startup_data
                        .chat_custom_avatar_photos_to_disk(acct, std::slice::from_ref(&chat))
                        .await
                }
                None => {
                    startup_data
                        .chat_custom_avatar_photos(std::slice::from_ref(&chat))
                        .await
                }
            };
            let Ok(fetched) = fetched_res else {
                return;
            };
            if startup_generation.load(Ordering::Acquire) != expected_generation {
                return;
            }
            let Some(source) = fetched.get(&chat_id).and_then(Option::as_ref) else {
                return;
            };
            let source_by_chat = serde_json::json!({(chat_id.as_str()): source}).to_string();
            let _ = engine
                .save_profile_photos(HashMap::from([(asset_key, Some(source.clone()))]))
                .await;
            let generation = startup_generation.clone();
            let _ = ui_dispatcher.queue(move |mut object| {
                if generation.load(Ordering::Acquire) == expected_generation {
                    object
                        .as_mut()
                        .queue_chat_custom_avatar_updates(source_by_chat);
                }
            });
        };

        let roster = async {
            let members = {
                let Ok(_permit) = CHAT_AVATAR_ROSTER_REQUESTS.acquire().await else {
                    return;
                };
                if startup_generation.load(Ordering::Acquire) != expected_generation {
                    return;
                }
                match engine.chat_avatar_members(chat_id.clone()).await {
                    Ok(members) => members,
                    Err(error) => {
                        eprintln!(
                            "[chat-avatar] member roster fetch failed code={}",
                            error.code
                        );
                        return;
                    }
                }
            };
            if members.is_empty()
                || startup_generation.load(Ordering::Acquire) != expected_generation
            {
                return;
            }
            let ids = members
                .iter()
                .map(|member| {
                    crate::infrastructure::remote::teams::profile_photo_key(&member.user_id)
                })
                .collect::<Vec<_>>();
            let photos = engine
                .cached_profile_photos(ids.clone())
                .await
                .unwrap_or_default();
            let payload = serde_json::json!({"chatId": chat_id, "members": &members}).to_string();
            let profiles = crate::startup_data::chat_profiles_for_members_json(&members, &photos);
            let generation = startup_generation.clone();
            let _ = ui_dispatcher.queue(move |mut object| {
                if generation.load(Ordering::Acquire) == expected_generation {
                    object.as_mut().queue_chat_avatar_roster_updates(payload);
                    object.as_mut().queue_chat_profile_updates(profiles);
                }
            });
            let missing = ids
                .into_iter()
                .filter(|id| !photos.contains_key(id))
                .collect::<Vec<_>>();
            if missing.is_empty() {
                return;
            }
            let fetched = match startup_data.chat_avatar_photos(missing).await {
                Ok(fetched) => fetched,
                Err(error) => {
                    eprintln!(
                        "[chat-avatar] participant photo fetch failed code={}",
                        error.code
                    );
                    return;
                }
            };
            if startup_generation.load(Ordering::Acquire) != expected_generation
                || fetched.is_empty()
            {
                return;
            }
            let profiles = crate::startup_data::chat_profiles_for_members_json(&members, &fetched);
            let _ = engine.save_profile_photos(fetched).await;
            let generation = startup_generation.clone();
            let _ = ui_dispatcher.queue(move |mut object| {
                if generation.load(Ordering::Acquire) == expected_generation {
                    object.as_mut().queue_chat_profile_updates(profiles);
                }
            });
        };
        tokio::join!(configured_photo, roster);
    });
}

pub(super) fn load_message_sender_profiles(
    this: Pin<&mut backend_model::AppBackend>,
    chat_id: String,
    members: Vec<(String, String)>,
) {
    if this.rust().auth_state != AUTHENTICATED
        || chat_id.trim().is_empty()
        || chat_id.len() > 512
        || members.is_empty()
        || members.len() > 64
    {
        return;
    }
    let auth = this.rust().auth.clone();
    let startup_data = StartupData::with_media_token_cache(
        auth.clone(),
        this.rust().teams_media_token_cache.clone(),
    );
    let engine_slot = this.rust().message_engine.clone();
    let startup_generation = this.rust().startup_generation.clone();
    let expected_generation = startup_generation.load(Ordering::Acquire);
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
        let mut seen_ids = HashSet::new();
        let members = members
            .into_iter()
            .filter_map(|(user_id, display_name)| {
                let user_id = crate::infrastructure::remote::teams::profile_photo_key(&user_id);
                let is_supported_id =
                    uuid::Uuid::parse_str(&user_id).is_ok() || user_id.starts_with("28:");
                (is_supported_id && seen_ids.insert(user_id.clone())).then_some(
                    crate::domain::message::ConversationParticipant {
                        user_id,
                        display_name: Some(display_name),
                    },
                )
            })
            .collect::<Vec<_>>();
        if members.is_empty() {
            return;
        }
        let ids = members
            .iter()
            .map(|member| member.user_id.clone())
            .collect::<Vec<_>>();
        let presence_ids = ids
            .iter()
            .filter(|id| uuid::Uuid::parse_str(id).is_ok())
            .cloned()
            .collect::<Vec<_>>();

        if !presence_ids.is_empty() {
            let generation = startup_generation.clone();
            let watched = presence_ids.clone();
            let _ = ui_dispatcher.queue(move |mut object| {
                if generation.load(Ordering::Acquire) == expected_generation {
                    object.as_mut().watch_presence_users(watched);
                }
            });

            let presence_engine = engine.clone();
            let presence_auth = auth.clone();
            let presence_dispatcher = ui_dispatcher.clone();
            let presence_generation = startup_generation.clone();
            tokio::spawn(async move {
                let cached = presence_engine
                    .cached_presence(presence_ids.clone())
                    .await
                    .unwrap_or_default();
                if !cached.is_empty() {
                    let updates = crate::startup_data::presence_updates_json(&cached);
                    let generation = presence_generation.clone();
                    let _ = presence_dispatcher.queue(move |mut object| {
                        if generation.load(Ordering::Acquire) == expected_generation {
                            object.as_mut().queue_chat_presence_updates(updates);
                        }
                    });
                }
                if presence_generation.load(Ordering::Acquire) != expected_generation {
                    return;
                }
                match crate::infrastructure::remote::teams_presence::lookup(
                    &presence_auth,
                    &presence_ids,
                )
                .await
                {
                    Ok(snapshots) if !snapshots.is_empty() => {
                        if presence_generation.load(Ordering::Acquire) != expected_generation {
                            return;
                        }
                        if let Err(error) = presence_engine.save_presence(snapshots.clone()).await {
                            eprintln!("[teams-presence] sender cache write failed: {}", error.code);
                        }
                        let updates = crate::startup_data::presence_updates_json(&snapshots);
                        let generation = presence_generation.clone();
                        let _ = presence_dispatcher.queue(move |mut object| {
                            if generation.load(Ordering::Acquire) == expected_generation {
                                object.as_mut().queue_chat_presence_updates(updates);
                            }
                        });
                    }
                    Ok(_) => {}
                    Err(error) => eprintln!("[teams-presence] sender lookup failed: {error}"),
                }
            });
        }

        let mut photos = engine
            .cached_profile_photos(ids.clone())
            .await
            .unwrap_or_default();
        let missing = ids
            .iter()
            .filter(|id| {
                !photos
                    .get(*id)
                    .and_then(Option::as_deref)
                    .is_some_and(|source| !source.trim().is_empty())
            })
            .cloned()
            .collect::<Vec<_>>();
        let mut fetched = HashMap::new();
        for chunk in missing.chunks(64) {
            if startup_generation.load(Ordering::Acquire) != expected_generation {
                return;
            }
            match startup_data.chat_avatar_photos(chunk.to_vec()).await {
                Ok(batch) => fetched.extend(batch),
                Err(error) => {
                    eprintln!(
                        "[chat-avatar] sender photo fetch failed code={}",
                        error.code
                    );
                    break;
                }
            }
        }
        if !fetched.is_empty() {
            if let Err(error) = engine.save_profile_photos(fetched.clone()).await {
                eprintln!(
                    "[chat-avatar] sender photo cache write failed code={}",
                    error.code
                );
            }
            photos.extend(fetched);
        }
        if startup_generation.load(Ordering::Acquire) != expected_generation {
            return;
        }
        let profiles = crate::startup_data::chat_profiles_for_members_json(&members, &photos);
        let generation = startup_generation.clone();
        let _ = ui_dispatcher.queue(move |mut object| {
            if generation.load(Ordering::Acquire) == expected_generation {
                object.as_mut().queue_chat_profile_updates(profiles);
            }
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
