use super::*;

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum DurableOutgoingPayload {
    Text {
        body: String,
    },
    Rich {
        blocks: Vec<crate::domain::message_content::OutgoingBlock>,
        is_important: bool,
    },
}

impl<R: MessageRemote> MessageEngine<R> {
    // Bootstrap binds this engine to an authenticated per-account database.
    // Sending must not wait for Graph /me or the remote history sync mutex.
    async fn require_outgoing_account(&self) -> Result<(), AppError> {
        if !self.display_user().await?.is_empty() {
            return Ok(());
        }
        Err(AppError::new(
            "account_identity_missing",
            "A identidade da sessão local ainda não foi confirmada.",
        ))
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn discard_uncertain_outgoing_message(
        &self,
        chat_id: String,
        local_message_id: String,
    ) -> Result<(), AppError> {
        self.database
            .discard_uncertain_outgoing_message(chat_id.clone(), local_message_id.clone())
            .await?;
        self.message_cache.remove(&chat_id, &local_message_id);
        Ok(())
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn list_saved_messages(&self) -> Result<Vec<SavedMessage>, AppError> {
        self.remote.list_saved_messages().await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn allow_priority_messages(&self) -> Result<bool, AppError> {
        self.validate_current_user().await?;
        self.remote.allow_priority_messages().await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn set_saved_message(
        &self,
        conversation_id: String,
        root_id: String,
        message_id: String,
        saved: bool,
    ) -> Result<(), AppError> {
        let invalid = |value: &str| {
            value.is_empty() || value.len() > 512 || value.chars().any(char::is_control)
        };
        if invalid(&conversation_id) || invalid(&root_id) || invalid(&message_id) {
            return Err(AppError::new(
                "saved_message_target_invalid",
                "A conversa ou mensagem para salvar está inválida.",
            ));
        }
        if message_id.parse::<u64>().is_err() {
            return Err(AppError::new(
                "saved_message_id_invalid",
                "Esta mensagem não pode ser salva pela sessão Teams atual.",
            ));
        }
        self.remote
            .set_saved_message(conversation_id, root_id, message_id, saved)
            .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn send_message(
        &self,
        chat_id: String,
        body: String,
        client_message_id: String,
    ) -> Result<Message, AppError> {
        let body = normalize_message_body(body)?;

        let raw_id = client_message_id.strip_prefix("local:").ok_or_else(|| {
            AppError::new(
                "invalid_message_id",
                "O identificador local da mensagem é inválido.",
            )
        })?;
        uuid::Uuid::parse_str(raw_id).map_err(|_| {
            AppError::new(
                "invalid_message_id",
                "O identificador local da mensagem é inválido.",
            )
        })?;
        self.require_outgoing_account().await?;
        let local_id = client_message_id;
        let pending = Message::pending(
            local_id.clone(),
            chat_id.clone(),
            "⟪i18n:chat-preview.you⟫".to_string(),
            body.clone(),
        );
        match self
            .remote
            .send_message(chat_id.clone(), body.clone())
            .await
        {
            Ok(message) => {
                self.message_cache.remove(&chat_id, &local_id);
                self.message_cache.insert(message.clone());
                let db = self.database.clone();
                let sent_message = message.clone();
                tokio::spawn(async move {
                    if let Err(error) = db.reconcile_sent_message(local_id, sent_message).await {
                        eprintln!(
                            "[message-outbox] reconcile sent message failed: {}",
                            error.code
                        );
                    }
                });
                Ok(message)
            }
            Err(error) => {
                if let Ok(payload) =
                    serde_json::to_string(&DurableOutgoingPayload::Text { body: body.clone() })
                {
                    let _ = self
                        .database
                        .enqueue_outgoing_message(pending, payload)
                        .await;
                    let _ = self
                        .database
                        .mark_message_uncertain(chat_id, local_id)
                        .await;
                }
                Err(error)
            }
        }
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn send_rich_message(
        &self,
        chat_id: String,
        blocks: Vec<crate::domain::message_content::OutgoingBlock>,
        client_message_id: String,
        is_important: bool,
    ) -> Result<Message, AppError> {
        self.send_rich_message_with_progress(
            chat_id,
            blocks,
            client_message_id,
            is_important,
            None,
            None,
        )
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn send_rich_message_with_progress(
        &self,
        chat_id: String,
        blocks: Vec<crate::domain::message_content::OutgoingBlock>,
        client_message_id: String,
        is_important: bool,
        upload_progress: Option<crate::application::message_remote::MessageUploadProgress>,
        upload_cancel: Option<tokio::sync::watch::Receiver<bool>>,
    ) -> Result<Message, AppError> {
        use crate::domain::message_content::OutgoingBlock;
        use base64::Engine as _;
        let blocks = blocks
            .into_iter()
            .map(|block| match block {
                OutgoingBlock::Code { language, code } => {
                    let (language, code) =
                        crate::domain::message_content::normalize_automatic_code_block(
                            &language, &code,
                        );
                    OutgoingBlock::Code { language, code }
                }
                block => block,
            })
            .collect::<Vec<_>>();
        if blocks.is_empty() || blocks.len() > 64 {
            return Err(AppError::new(
                "message_content_invalid",
                "A mensagem não contém conteúdo ou excede o limite de blocos.",
            ));
        }
        let mut body_parts = Vec::new();
        let mut persisted = Vec::new();
        let mut total = 0usize;
        for block in &blocks {
            match block {
                OutgoingBlock::Text {
                    text,
                    mentions,
                    format_markdown,
                    ..
                } => {
                    total = total.saturating_add(text.len());
                    if !text.chars().any(|ch| !ch.is_whitespace()) {
                        continue;
                    }
                    body_parts.push(text.clone());
                    if mentions.is_empty() {
                        if *format_markdown {
                            persisted.extend(
                                crate::domain::message_content::compose_markdown_blocks(text),
                            );
                        } else {
                            persisted
                                .extend(crate::domain::message_content::compose_plain_blocks(text));
                        }
                    } else {
                        persisted.push(MessageBlock::Text { text: text.clone() });
                    }
                }
                OutgoingBlock::Code { language, code } => {
                    total = total.saturating_add(code.len());
                    let language = language.trim();
                    if language.is_empty()
                        || language.len() > 32
                        || !language
                            .chars()
                            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '+' | '-'))
                    {
                        return Err(AppError::new(
                            "message_language_invalid",
                            "A linguagem do bloco de código é inválida.",
                        ));
                    }
                    if code.is_empty() {
                        continue;
                    }
                    body_parts.push("⟪i18n:chat-preview.codeBlock⟫".to_string());
                    persisted.push(MessageBlock::Code {
                        language: language.to_ascii_lowercase(),
                        code: code.clone(),
                    });
                }
                OutgoingBlock::Image { base64, .. } => {
                    let bytes = base64::engine::general_purpose::STANDARD
                        .decode(base64.as_bytes())
                        .map_err(|_| {
                            AppError::new("message_image_invalid", "Uma imagem não pôde ser lida.")
                        })?;
                    total = total.saturating_add(bytes.len());
                    if bytes.is_empty() || bytes.len() > MAX_MESSAGE_IMAGE_BYTES {
                        return Err(AppError::new(
                            "message_image_size",
                            "Cada imagem pode ter no máximo 8 MB.",
                        ));
                    }
                    body_parts.push("⟪i18n:chat-screen.imageLabel⟫".into());
                    persisted.push(MessageBlock::Image {
                        source: ImageSource::Unavailable,
                        alt: String::new(),
                        width: None,
                        height: None,
                        inline_emoji: false,
                        custom_emoji: None,
                    });
                }
                OutgoingBlock::File { path, name } => {
                    if path.trim().is_empty()
                        || path.len() > 4096
                        || path.chars().any(char::is_control)
                        || name.trim().is_empty()
                        || name.len() > 255
                        || name.chars().any(char::is_control)
                    {
                        return Err(AppError::new(
                            "chat_file_invalid",
                            "O arquivo selecionado é inválido.",
                        ));
                    }
                    body_parts.push(format!("📎 {}", name.trim()));
                    persisted.push(MessageBlock::Text {
                        text: format!("📎 {}", name.trim()),
                    });
                }
                OutgoingBlock::Quote {
                    message_id,
                    sender_name,
                    time,
                    preview,
                } => {
                    if message_id.trim().is_empty()
                        || message_id.len() > 512
                        || message_id.chars().any(char::is_control)
                        || sender_name.len() > 255
                        || sender_name.chars().any(char::is_control)
                        || time.len() > 64
                        || time.chars().any(char::is_control)
                        || preview.len() > 16_384
                    {
                        return Err(AppError::new(
                            "message_quote_invalid",
                            "A citação da mensagem é inválida.",
                        ));
                    }
                    total = total.saturating_add(
                        message_id.len() + sender_name.len() + time.len() + preview.len(),
                    );
                    body_parts.push(format!("{}: {}", sender_name, preview));
                    persisted.push(MessageBlock::Quote {
                        message_id: message_id.clone(),
                        sender_name: Some(sender_name.clone()),
                        time: Some(time.clone()),
                        preview: preview.clone(),
                        media: Vec::new(),
                    });
                }
            }
        }
        if persisted.is_empty() || total > 8 * 1024 * 1024 {
            return Err(AppError::new(
                "message_content_invalid",
                "A mensagem está vazia ou excede 8 MB.",
            ));
        }
        let raw_id = client_message_id.strip_prefix("local:").ok_or_else(|| {
            AppError::new(
                "invalid_message_id",
                "O identificador local da mensagem é inválido.",
            )
        })?;
        uuid::Uuid::parse_str(raw_id).map_err(|_| {
            AppError::new(
                "invalid_message_id",
                "O identificador local da mensagem é inválido.",
            )
        })?;
        self.require_outgoing_account().await?;
        let body = body_parts.join("\n");
        let mut pending = Message::pending(
            client_message_id.clone(),
            chat_id.clone(),
            "⟪i18n:chat-preview.you⟫".into(),
            body.clone(),
        );
        pending.is_important = is_important;
        pending.content.blocks = persisted;
        let fallback_payload = serde_json::to_string(&serde_json::json!({
            "kind": "rich",
            "blocks": &blocks,
            "is_important": is_important,
        }))
        .ok();
        let send_result = match (upload_progress, upload_cancel) {
            (Some(progress), Some(cancel)) => {
                self.remote
                    .send_rich_message_with_upload_progress(
                        chat_id.clone(),
                        blocks,
                        is_important,
                        progress,
                        cancel,
                    )
                    .await
            }
            _ => {
                self.remote
                    .send_rich_message(chat_id.clone(), blocks, is_important)
                    .await
            }
        };
        match send_result {
            Ok(message) => {
                self.message_cache.remove(&chat_id, &client_message_id);
                self.message_cache.insert(message.clone());
                let db = self.database.clone();
                let sent_message = message.clone();
                tokio::spawn(async move {
                    if let Err(error) = db
                        .reconcile_sent_message(client_message_id, sent_message)
                        .await
                    {
                        eprintln!(
                            "[message-outbox] reconcile sent message failed: {}",
                            error.code
                        );
                    }
                });
                Ok(message)
            }
            Err(error) => {
                if let Some(payload) = fallback_payload {
                    let _ = self
                        .database
                        .enqueue_outgoing_message(pending, payload)
                        .await;
                    let _ = self
                        .database
                        .mark_message_uncertain(chat_id, client_message_id)
                        .await;
                }
                Err(error)
            }
        }
    }

    /// Retries only durable outbox rows that never entered a remote request.
    /// Ambiguous requests remain visible as uncertain and are not replayed, since
    /// the current Graph send contract has no idempotency key.
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn resume_safe_outgoing_messages(
        &self,
    ) -> Result<Vec<(String, Option<Message>)>, AppError> {
        let mut reconciled = Vec::new();
        while let Some(outgoing) = self.database.claim_next_safe_outgoing_message().await? {
            let payload = match serde_json::from_str::<DurableOutgoingPayload>(
                &outgoing.payload_json,
            ) {
                Ok(payload) => payload,
                Err(error) => {
                    eprintln!(
                        "[message-outbox] invalid durable payload chat={} local_id={} error={error}",
                        outgoing.chat_id, outgoing.local_message_id
                    );
                    self.database
                        .mark_message_uncertain(
                            outgoing.chat_id.clone(),
                            outgoing.local_message_id.clone(),
                        )
                        .await?;
                    reconciled.push((outgoing.chat_id, None));
                    continue;
                }
            };
            let result = match payload {
                DurableOutgoingPayload::Text { body } => {
                    self.remote
                        .send_message(outgoing.chat_id.clone(), body)
                        .await
                }
                DurableOutgoingPayload::Rich {
                    blocks,
                    is_important,
                } => {
                    self.remote
                        .send_rich_message(outgoing.chat_id.clone(), blocks, is_important)
                        .await
                }
            };
            match result {
                Ok(message) => {
                    self.database
                        .reconcile_sent_message(outgoing.local_message_id, message.clone())
                        .await?;
                    self.database
                        .update_conversation_preview(
                            outgoing.chat_id.clone(),
                            message.sidebar_preview(),
                            message.created_at.clone(),
                        )
                        .await?;
                    self.message_cache.insert(message.clone());
                    reconciled.push((outgoing.chat_id, Some(message)));
                }
                Err(error) => {
                    eprintln!(
                        "[message-outbox] automatic send stopped in uncertain state chat={} code={}",
                        outgoing.chat_id, error.code
                    );
                    self.database
                        .mark_message_uncertain(
                            outgoing.chat_id.clone(),
                            outgoing.local_message_id.clone(),
                        )
                        .await?;
                    reconciled.push((outgoing.chat_id, None));
                }
            }
        }
        Ok(reconciled)
    }
}
