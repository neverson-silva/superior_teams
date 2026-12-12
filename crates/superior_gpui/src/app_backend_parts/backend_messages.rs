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
    let selection_generation = this.rust().selection_generation.clone();
    let generation = selection_generation.load(Ordering::Acquire);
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
        let (result, rows) = match engine {
            Some(engine) => {
                let result = engine
                    .send_rich_message(
                        chat_id.clone(),
                        vec![crate::domain::message_content::OutgoingBlock::Text {
                            text: body,
                            mentions,
                        }],
                        client_message_id.clone(),
                        important,
                    )
                    .await;
                let rows = engine.latest_messages(chat_id).await.ok();
                (result, rows)
            }
            None => (
                Err(AppError::new(
                    "chat_engine_unavailable",
                    crate::errors::ui_issue_json("chat_list_busy"),
                )),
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
        let _ = ui_dispatcher.queue(move |mut object| {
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
        let (result, rows) = match (engine, image_block) {
            (Some(engine), Ok(image_block)) => {
                let mut blocks = Vec::with_capacity(2);
                if !body.trim().is_empty() {
                    blocks.push(crate::domain::message_content::OutgoingBlock::Text {
                        text: body,
                        mentions: Vec::new(),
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
                let rows = engine.latest_messages(chat_id).await.ok();
                (result, rows)
            }
            (Some(engine), Err(error)) => {
                let rows = engine.latest_messages(chat_id).await.ok();
                (Err(error), rows)
            }
            (None, _) => (
                Err(AppError::new(
                    "chat_engine_unavailable",
                    crate::errors::ui_issue_json("chat_list_busy"),
                )),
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
        let _ = ui_dispatcher.queue(move |mut object| {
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
        let (result, rows) = match engine {
            Some(engine) => {
                let mut blocks = Vec::with_capacity(2);
                if !body.trim().is_empty() {
                    blocks.push(crate::domain::message_content::OutgoingBlock::Text {
                        text: body,
                        mentions: Vec::new(),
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
                let rows = engine.latest_messages(chat_id).await.ok();
                (result, rows)
            }
            None => (
                Err(AppError::new(
                    "chat_engine_unavailable",
                    crate::errors::ui_issue_json("chat_list_busy"),
                )),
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
        let _ = ui_dispatcher.queue(move |mut object| {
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
