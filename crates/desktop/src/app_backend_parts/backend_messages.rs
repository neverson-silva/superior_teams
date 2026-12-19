use super::*;

fn message_send_result_json(
    client_message_id: &str,
    message: Option<&crate::domain::message::Message>,
) -> String {
    let row = message.and_then(|message| {
        let rows = messages_json(std::slice::from_ref(message));
        serde_json::from_str::<serde_json::Value>(&rows)
            .ok()?
            .as_array()?
            .first()
            .cloned()
    });
    serde_json::json!({
        "clientMessageId": client_message_id,
        "message": row,
        "failed": message.is_none(),
    })
    .to_string()
}

fn message_reaction_result_json(
    chat_id: &str,
    message_id: &str,
    reaction_type: &str,
    revision: u64,
    result: Result<crate::domain::message::Message, AppError>,
) -> String {
    let (message, issue) = match result {
        Ok(message) => {
            let rows = messages_json(std::slice::from_ref(&message));
            let row = serde_json::from_str::<serde_json::Value>(&rows)
                .ok()
                .and_then(|rows| rows.as_array()?.first().cloned());
            (row, String::new())
        }
        Err(error) => (None, error.ui_issue_json()),
    };
    serde_json::json!({
        "chatId": chat_id,
        "messageId": message_id,
        "reactionType": reaction_type,
        "revision": revision,
        "message": message,
        "issue": issue,
    })
    .to_string()
}

async fn cached_chat_sync_update<R: crate::application::message_remote::MessageRemote>(
    engine: &MessageEngine<R>,
    chat_id: &str,
) -> Option<String> {
    engine
        .cached_chat(chat_id.to_owned())
        .await
        .ok()
        .flatten()
        .map(|conversation| {
            crate::startup_data::conversations_json(std::slice::from_ref(&conversation))
        })
}

pub(super) fn change_message_reaction(
    mut this: Pin<&mut backend_model::AppBackend>,
    chat_id: String,
    message_id: String,
    reaction_type: String,
    remove: bool,
    revision: u64,
) {
    let engine_slot = this.rust().message_engine.clone();
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        let payload = message_reaction_result_json(
            &chat_id,
            &message_id,
            &reaction_type,
            revision,
            Err(AppError::new(
                "chat_list_busy",
                crate::errors::ui_issue_json("chat_list_busy"),
            )),
        );
        this.as_mut().queue_message_reaction_updates(payload);
        return;
    };

    runtime.spawn(async move {
        let engine = engine_slot.lock().await.clone();
        let result = match engine {
            Some(engine) => match engine
                .change_message_reaction(
                    chat_id.clone(),
                    message_id.clone(),
                    reaction_type.clone(),
                    remove,
                )
                .await
            {
                Ok(message) => Ok(message),
                Err(error)
                    if matches!(
                        error.code.as_str(),
                        "message_cache_update_failed"
                            | "write_interrupted"
                            | "connection_lost"
                            | "browser_protocol"
                    ) =>
                {
                    engine
                        .refresh_chat_message_from_server(chat_id.clone(), message_id.clone())
                        .await
                }
                Err(error) => Err(error),
            },
            None => Err(AppError::new(
                "chat_engine_unavailable",
                crate::errors::ui_issue_json("chat_list_busy"),
            )),
        };
        let payload =
            message_reaction_result_json(&chat_id, &message_id, &reaction_type, revision, result);
        let _ = ui_dispatcher.queue(move |mut object| {
            object.as_mut().queue_message_reaction_updates(payload);
        });
    });
}

pub(super) fn send_message(
    mut this: Pin<&mut backend_model::AppBackend>,
    chat_id: String,
    body: String,
    mentions_json: String,
    important: bool,
    client_message_id: String,
) {
    let chat_id = chat_id.to_string();
    let body = body.to_string();
    let client_message_id = client_message_id.to_string();
    let mentions = match serde_json::from_str::<Vec<crate::domain::message_content::OutgoingMention>>(
        &mentions_json.to_string(),
    ) {
        Ok(mentions) => mentions,
        Err(_) => {
            this.as_mut()
                .set_message_issue(String::from(crate::errors::ui_issue_json("generic")));
            this.as_mut()
                .set_message_send_result_json(String::from(message_send_result_json(
                    &client_message_id,
                    None,
                )));
            return;
        }
    };
    if chat_id.trim().is_empty() || body.trim().is_empty() {
        this.as_mut()
            .set_message_issue(String::from(crate::errors::ui_issue_json("empty_message")));
        this.as_mut()
            .set_message_send_result_json(String::from(message_send_result_json(
                &client_message_id,
                None,
            )));
        return;
    }
    this.as_mut().set_message_sending(true);
    this.as_mut().set_message_issue(String::from(""));
    this.as_mut().set_message_send_result_json(String::from(""));
    let engine_slot = this.rust().message_engine.clone();
    let account_generation = this.rust().startup_generation.clone();
    let expected_account_generation = account_generation.load(Ordering::Acquire);
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut().set_message_sending(false);
        this.as_mut()
            .set_message_issue(String::from(crate::errors::ui_issue_json("chat_list_busy")));
        this.as_mut()
            .set_message_send_result_json(String::from(message_send_result_json(
                &client_message_id,
                None,
            )));
        return;
    };
    runtime.spawn(async move {
        let engine = engine_slot.lock().await.clone();
        let result = match engine {
            Some(engine) => {
                let result = engine
                    .send_rich_message(
                        chat_id.clone(),
                        vec![crate::domain::message_content::OutgoingBlock::Text {
                            text: body,
                            mentions,
                            custom_emojis: Vec::new(),
                            format_markdown: true,
                        }],
                        client_message_id.clone(),
                        important,
                    )
                    .await;
                result
            }
            None => Err(AppError::new(
                "chat_engine_unavailable",
                crate::errors::ui_issue_json("chat_list_busy"),
            )),
        };
        let succeeded = result.is_ok();
        let send_result_json = message_send_result_json(&client_message_id, result.as_ref().ok());
        let issue = result
            .err()
            .map(|error| error.ui_issue_json())
            .unwrap_or_default();
        let account_generation = account_generation.clone();
        let _ = ui_dispatcher.queue(move |mut object| {
            if account_generation.load(Ordering::Acquire) != expected_account_generation {
                return;
            }
            object.as_mut().set_message_sending(false);
            object.as_mut().set_message_issue(String::from(issue));
            object
                .as_mut()
                .set_message_send_result_json(String::from(send_result_json));
            if succeeded {
                let revision = *object.message_send_success_revision();
                object
                    .as_mut()
                    .set_message_send_success_revision(revision.wrapping_add(1));
            }
        });
    });
}

pub(super) fn send_rich_message(
    mut this: Pin<&mut backend_model::AppBackend>,
    chat_id: String,
    blocks_json: String,
    important: bool,
    client_message_id: String,
) {
    send_rich_message_with_progress(
        this,
        chat_id,
        blocks_json,
        important,
        client_message_id,
        None,
        None,
        None,
    );
}

pub(super) fn send_rich_message_with_progress(
    mut this: Pin<&mut backend_model::AppBackend>,
    chat_id: String,
    blocks_json: String,
    important: bool,
    client_message_id: String,
    upload_progress: Option<crate::application::message_remote::MessageUploadProgress>,
    upload_cancel: Option<tokio::sync::watch::Receiver<bool>>,
    cancellation_store: Option<
        Arc<std::sync::Mutex<HashMap<String, tokio::sync::watch::Sender<bool>>>>,
    >,
) {
    let blocks = match serde_json::from_str::<Vec<crate::domain::message_content::OutgoingBlock>>(
        &blocks_json,
    ) {
        Ok(blocks) => blocks,
        Err(_) => {
            remove_message_upload_cancellation(cancellation_store.as_ref(), &client_message_id);
            this.as_mut()
                .set_message_issue(String::from(crate::errors::ui_issue_json("generic")));
            this.as_mut()
                .set_message_send_result_json(String::from(message_send_result_json(
                    &client_message_id,
                    None,
                )));
            return;
        }
    };
    if chat_id.trim().is_empty() || blocks.is_empty() {
        remove_message_upload_cancellation(cancellation_store.as_ref(), &client_message_id);
        this.as_mut()
            .set_message_issue(String::from(crate::errors::ui_issue_json("empty_message")));
        this.as_mut()
            .set_message_send_result_json(String::from(message_send_result_json(
                &client_message_id,
                None,
            )));
        return;
    }
    this.as_mut().set_message_sending(true);
    this.as_mut().set_message_issue(String::from(""));
    this.as_mut().set_message_send_result_json(String::from(""));
    let engine_slot = this.rust().message_engine.clone();
    let account_generation = this.rust().startup_generation.clone();
    let expected_account_generation = account_generation.load(Ordering::Acquire);
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        remove_message_upload_cancellation(cancellation_store.as_ref(), &client_message_id);
        this.as_mut().set_message_sending(false);
        this.as_mut()
            .set_message_issue(String::from(crate::errors::ui_issue_json("chat_list_busy")));
        this.as_mut()
            .set_message_send_result_json(String::from(message_send_result_json(
                &client_message_id,
                None,
            )));
        return;
    };
    let completion_upload_progress = upload_progress.clone();
    let completion_cancellation_store = cancellation_store.clone();
    runtime.spawn(async move {
        let engine = engine_slot.lock().await.clone();
        let result = match engine {
            Some(engine) => {
                let result = engine
                    .send_rich_message_with_progress(
                        chat_id.clone(),
                        blocks,
                        client_message_id.clone(),
                        important,
                        upload_progress,
                        upload_cancel,
                    )
                    .await;
                result
            }
            None => Err(AppError::new(
                "chat_engine_unavailable",
                crate::errors::ui_issue_json("chat_list_busy"),
            )),
        };
        remove_message_upload_cancellation(
            completion_cancellation_store.as_ref(),
            &client_message_id,
        );
        if let Some(progress) = completion_upload_progress {
            progress(usize::MAX, 0, 0);
        }
        let succeeded = result.is_ok();
        let send_result_json = message_send_result_json(&client_message_id, result.as_ref().ok());
        let issue = result
            .err()
            .map(|error| error.ui_issue_json())
            .unwrap_or_default();
        let account_generation = account_generation.clone();
        let _ = ui_dispatcher.queue(move |mut object| {
            if account_generation.load(Ordering::Acquire) != expected_account_generation {
                return;
            }
            object.as_mut().set_message_sending(false);
            object.as_mut().set_message_issue(String::from(issue));
            object
                .as_mut()
                .set_message_send_result_json(String::from(send_result_json));
            if succeeded {
                let revision = *object.message_send_success_revision();
                object
                    .as_mut()
                    .set_message_send_success_revision(revision.wrapping_add(1));
            }
        });
    });
}

fn remove_message_upload_cancellation(
    store: Option<&Arc<std::sync::Mutex<HashMap<String, tokio::sync::watch::Sender<bool>>>>>,
    client_message_id: &str,
) {
    if let Some(store) = store
        && let Ok(mut store) = store.lock()
    {
        store.remove(client_message_id);
    }
}

pub(super) fn change_message(
    mut this: Pin<&mut backend_model::AppBackend>,
    chat_id: String,
    message_id: String,
    body: Option<String>,
) {
    let engine_slot = this.rust().message_engine.clone();
    let selection_generation = this.rust().selection_generation.clone();
    let generation = selection_generation.load(Ordering::Acquire);
    let account_generation = this.rust().startup_generation.clone();
    let expected_account_generation = account_generation.load(Ordering::Acquire);
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut()
            .set_message_issue(String::from(crate::errors::ui_issue_json("chat_list_busy")));
        return;
    };
    runtime.spawn(async move {
        let engine = engine_slot.lock().await.clone();
        let (result, rows, chat_update) = match engine {
            Some(engine) => {
                let result = engine
                    .change_message(chat_id.clone(), message_id, body)
                    .await;
                let rows = engine.latest_messages(chat_id.clone()).await.ok();
                let chat_update = cached_chat_sync_update(&engine, &chat_id).await;
                (result, rows, chat_update)
            }
            None => (
                Err(AppError::new(
                    "chat_engine_unavailable",
                    crate::errors::ui_issue_json("chat_list_busy"),
                )),
                None,
                None,
            ),
        };
        let issue = result
            .err()
            .map(|error| error.ui_issue_json())
            .unwrap_or_default();
        let account_generation = account_generation.clone();
        let serialized = rows.as_ref().map(|page| messages_json(&page.items));
        let has_more_older = rows.map(|page| page.has_more_older);
        let _ = ui_dispatcher.queue(move |mut object| {
            object.as_mut().set_message_issue(String::from(issue));
            if account_generation.load(Ordering::Acquire) == expected_account_generation
                && let Some(chat_update) = chat_update
            {
                object.as_mut().set_chat_sync_updates_json(chat_update);
            }
            if selection_generation.load(Ordering::Acquire) == generation {
                if let Some(serialized) = serialized {
                    object.as_mut().set_messages_json(String::from(serialized));
                }
                if let Some(has_more_older) = has_more_older {
                    object.as_mut().set_has_more_older_messages(has_more_older);
                }
            }
        });
    });
}

pub(super) fn send_image_message(
    mut this: Pin<&mut backend_model::AppBackend>,
    chat_id: String,
    body: String,
    image_file_url: String,
    important: bool,
    client_message_id: String,
    quote: Option<crate::domain::message_content::OutgoingBlock>,
) {
    let chat_id = chat_id.to_string();
    let body = body.to_string();
    let image_file_url = image_file_url.to_string();
    let client_message_id = client_message_id.to_string();
    if chat_id.trim().is_empty() {
        this.as_mut()
            .set_message_issue(String::from(crate::errors::ui_issue_json("chat_not_found")));
        this.as_mut()
            .set_message_send_result_json(String::from(message_send_result_json(
                &client_message_id,
                None,
            )));
        return;
    }
    let image_path = match url::Url::parse(&image_file_url)
        .ok()
        .filter(|url| url.scheme() == "file")
        .and_then(|url| url.to_file_path().ok())
    {
        Some(path) => path,
        None => {
            this.as_mut()
                .set_message_issue(String::from(crate::errors::ui_issue_json("generic")));
            this.as_mut()
                .set_message_send_result_json(String::from(message_send_result_json(
                    &client_message_id,
                    None,
                )));
            return;
        }
    };
    let image_name = image_path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "image".into());

    this.as_mut().set_message_sending(true);
    this.as_mut().set_message_issue(String::from(""));
    this.as_mut().set_message_send_result_json(String::from(""));
    let engine_slot = this.rust().message_engine.clone();
    let selection_generation = this.rust().selection_generation.clone();
    let generation = selection_generation.load(Ordering::Acquire);
    let account_generation = this.rust().startup_generation.clone();
    let expected_account_generation = account_generation.load(Ordering::Acquire);
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut().set_message_sending(false);
        this.as_mut()
            .set_message_issue(String::from(crate::errors::ui_issue_json("chat_list_busy")));
        this.as_mut()
            .set_message_send_result_json(String::from(message_send_result_json(
                &client_message_id,
                None,
            )));
        return;
    };

    runtime.spawn(async move {
        let bytes = tokio::task::spawn_blocking(move || {
            let metadata = std::fs::metadata(&image_path).map_err(|_| {
                AppError::new(
                    "message_image_read",
                    "Não foi possível ler a imagem selecionada.",
                )
            })?;
            if !metadata.is_file() || metadata.len() > 8 * 1024 * 1024 {
                return Err(AppError::new(
                    "message_image_size",
                    "A imagem deve ser um arquivo de até 8 MB.",
                ));
            }
            std::fs::read(image_path).map_err(|_| {
                AppError::new(
                    "message_image_read",
                    "Não foi possível ler a imagem selecionada.",
                )
            })
        })
        .await
        .map_err(|_| {
            AppError::new(
                "message_image_read",
                "A leitura da imagem foi interrompida.",
            )
        })
        .and_then(|result| result);

        let image_block = bytes.and_then(|bytes| {
            let mime_type =
                crate::startup_data::outgoing_image_content_type(&bytes).ok_or_else(|| {
                    AppError::new(
                        "message_image_type",
                        "Use uma imagem PNG, JPEG, GIF ou WebP.",
                    )
                })?;
            use base64::Engine as _;
            Ok(crate::domain::message_content::OutgoingBlock::Image {
                name: image_name,
                base64: base64::engine::general_purpose::STANDARD.encode(bytes),
                mime_type: mime_type.into(),
            })
        });

        let engine = engine_slot.lock().await.clone();
        let (result, rows, chat_update) = match (engine, image_block) {
            (Some(engine), Ok(image_block)) => {
                let mut blocks = Vec::with_capacity(3);
                if let Some(quote) = quote {
                    blocks.push(quote);
                }
                if !body.trim().is_empty() {
                    blocks.push(crate::domain::message_content::OutgoingBlock::Text {
                        text: body,
                        mentions: Vec::new(),
                        custom_emojis: Vec::new(),
                        format_markdown: true,
                    });
                }
                blocks.push(image_block);
                let result = engine
                    .send_rich_message(
                        chat_id.clone(),
                        blocks,
                        client_message_id.clone(),
                        important,
                    )
                    .await;
                let rows = engine.latest_messages(chat_id.clone()).await.ok();
                let chat_update = cached_chat_sync_update(&engine, &chat_id).await;
                (result, rows, chat_update)
            }
            (Some(engine), Err(error)) => {
                let rows = engine.latest_messages(chat_id.clone()).await.ok();
                let chat_update = cached_chat_sync_update(&engine, &chat_id).await;
                (Err(error), rows, chat_update)
            }
            (None, _) => (
                Err(AppError::new(
                    "chat_engine_unavailable",
                    crate::errors::ui_issue_json("chat_list_busy"),
                )),
                None,
                None,
            ),
        };
        let serialized = rows.as_ref().map(|page| messages_json(&page.items));
        let has_more_older = rows.map(|page| page.has_more_older);
        let succeeded = result.is_ok();
        let send_result_json = message_send_result_json(&client_message_id, result.as_ref().ok());
        let issue = result
            .err()
            .map(|error| error.ui_issue_json())
            .unwrap_or_default();
        let account_generation = account_generation.clone();
        let _ = ui_dispatcher.queue(move |mut object| {
            if account_generation.load(Ordering::Acquire) != expected_account_generation {
                return;
            }
            object.as_mut().set_message_sending(false);
            object.as_mut().set_message_issue(String::from(issue));
            object
                .as_mut()
                .set_message_send_result_json(String::from(send_result_json));
            if succeeded {
                let revision = *object.message_send_success_revision();
                object
                    .as_mut()
                    .set_message_send_success_revision(revision.wrapping_add(1));
            }
            if account_generation.load(Ordering::Acquire) == expected_account_generation
                && let Some(chat_update) = chat_update
            {
                object.as_mut().set_chat_sync_updates_json(chat_update);
            }
            if selection_generation.load(Ordering::Acquire) == generation {
                if let Some(serialized) = serialized {
                    object.as_mut().set_messages_json(String::from(serialized));
                }
                if let Some(has_more_older) = has_more_older {
                    object.as_mut().set_has_more_older_messages(has_more_older);
                }
            }
        });
    });
}

pub(super) fn send_file_message(
    mut this: Pin<&mut backend_model::AppBackend>,
    chat_id: String,
    body: String,
    file_url: String,
    important: bool,
    client_message_id: String,
) {
    let chat_id = chat_id.to_string();
    let body = body.to_string();
    let file_url = file_url.to_string();
    let client_message_id = client_message_id.to_string();
    if chat_id.trim().is_empty() {
        this.as_mut()
            .set_message_issue(String::from(crate::errors::ui_issue_json("chat_not_found")));
        this.as_mut()
            .set_message_send_result_json(String::from(message_send_result_json(
                &client_message_id,
                None,
            )));
        return;
    }
    let file_path = match url::Url::parse(&file_url)
        .ok()
        .filter(|url| url.scheme() == "file")
        .and_then(|url| url.to_file_path().ok())
    {
        Some(path) => path,
        None => {
            this.as_mut()
                .set_message_issue(String::from(crate::errors::ui_issue_json("generic")));
            this.as_mut()
                .set_message_send_result_json(String::from(message_send_result_json(
                    &client_message_id,
                    None,
                )));
            return;
        }
    };
    let file_name = file_path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "file".into());
    let file_path = file_path.to_string_lossy().into_owned();
    this.as_mut().set_message_sending(true);
    this.as_mut().set_message_issue(String::from(""));
    this.as_mut().set_message_send_result_json(String::from(""));
    let engine_slot = this.rust().message_engine.clone();
    let selection_generation = this.rust().selection_generation.clone();
    let generation = selection_generation.load(Ordering::Acquire);
    let account_generation = this.rust().startup_generation.clone();
    let expected_account_generation = account_generation.load(Ordering::Acquire);
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut().set_message_sending(false);
        this.as_mut()
            .set_message_issue(String::from(crate::errors::ui_issue_json("chat_list_busy")));
        this.as_mut()
            .set_message_send_result_json(String::from(message_send_result_json(
                &client_message_id,
                None,
            )));
        return;
    };
    runtime.spawn(async move {
        let engine = engine_slot.lock().await.clone();
        let (result, rows, chat_update) = match engine {
            Some(engine) => {
                let mut blocks = Vec::with_capacity(2);
                if !body.trim().is_empty() {
                    blocks.push(crate::domain::message_content::OutgoingBlock::Text {
                        text: body,
                        mentions: Vec::new(),
                        custom_emojis: Vec::new(),
                        format_markdown: true,
                    });
                }
                blocks.push(crate::domain::message_content::OutgoingBlock::File {
                    path: file_path,
                    name: file_name,
                });
                let result = engine
                    .send_rich_message(
                        chat_id.clone(),
                        blocks,
                        client_message_id.clone(),
                        important,
                    )
                    .await;
                let rows = engine.latest_messages(chat_id.clone()).await.ok();
                let chat_update = cached_chat_sync_update(&engine, &chat_id).await;
                (result, rows, chat_update)
            }
            None => (
                Err(AppError::new(
                    "chat_engine_unavailable",
                    crate::errors::ui_issue_json("chat_list_busy"),
                )),
                None,
                None,
            ),
        };
        let serialized = rows.as_ref().map(|page| messages_json(&page.items));
        let has_more_older = rows.map(|page| page.has_more_older);
        let succeeded = result.is_ok();
        let send_result_json = message_send_result_json(&client_message_id, result.as_ref().ok());
        let issue = result
            .err()
            .map(|error| error.ui_issue_json())
            .unwrap_or_default();
        let account_generation = account_generation.clone();
        let _ = ui_dispatcher.queue(move |mut object| {
            if account_generation.load(Ordering::Acquire) != expected_account_generation {
                return;
            }
            object.as_mut().set_message_sending(false);
            object.as_mut().set_message_issue(String::from(issue));
            object
                .as_mut()
                .set_message_send_result_json(String::from(send_result_json));
            if succeeded {
                let revision = *object.message_send_success_revision();
                object
                    .as_mut()
                    .set_message_send_success_revision(revision.wrapping_add(1));
            }
            if account_generation.load(Ordering::Acquire) == expected_account_generation
                && let Some(chat_update) = chat_update
            {
                object.as_mut().set_chat_sync_updates_json(chat_update);
            }
            if selection_generation.load(Ordering::Acquire) == generation {
                if let Some(serialized) = serialized {
                    object.as_mut().set_messages_json(String::from(serialized));
                }
                if let Some(has_more_older) = has_more_older {
                    object.as_mut().set_has_more_older_messages(has_more_older);
                }
            }
        });
    });
}
