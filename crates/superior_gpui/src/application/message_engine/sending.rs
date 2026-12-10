use super::*;

impl<R: MessageRemote> MessageEngine<R> {
    pub async fn list_saved_messages(&self) -> Result<Vec<SavedMessage>, AppError> {
        self.remote.list_saved_messages().await
    }

    pub async fn allow_priority_messages(&self) -> Result<bool, AppError> {
        self.validate_current_user().await?;
        self.remote.allow_priority_messages().await
    }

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
        self.validate_current_user().await?;
        let local_id = client_message_id;
        let pending = Message::pending(
            local_id.clone(),
            chat_id.clone(),
            "⟪i18n:chat-preview.you⟫".to_string(),
            body.clone(),
        );
        self.database
            .insert_pending_message(pending.clone())
            .await?;
        self.database
            .update_conversation_preview(
                chat_id.clone(),
                pending.sidebar_preview(),
                pending.created_at.clone(),
            )
            .await?;
        match self
            .remote
            .send_message(chat_id.clone(), body.clone())
            .await
        {
            Ok(message) => {
                self.database
                    .reconcile_sent_message(local_id, message.clone())
                    .await?;
                self.database
                    .update_conversation_preview(
                        chat_id,
                        message.sidebar_preview(),
                        message.created_at.clone(),
                    )
                    .await?;
                self.message_cache.insert(message.clone());
                Ok(message)
            }
            Err(error) => {
                let _ = self.database.mark_message_failed(chat_id, local_id).await;
                Err(error)
            }
        }
    }

    pub async fn send_rich_message(
        &self,
        chat_id: String,
        blocks: Vec<crate::domain::message_content::OutgoingBlock>,
        client_message_id: String,
        is_important: bool,
    ) -> Result<Message, AppError> {
        use crate::domain::message_content::OutgoingBlock;
        use base64::Engine as _;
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
                OutgoingBlock::Text { text, .. } => {
                    total = total.saturating_add(text.len());
                    if !text.chars().any(|ch| !ch.is_whitespace()) {
                        continue;
                    }
                    body_parts.push(text.clone());
                    persisted.push(MessageBlock::Text { text: text.clone() });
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
        self.validate_current_user().await?;
        let body = body_parts.join("\n");
        let mut pending = Message::pending(
            client_message_id.clone(),
            chat_id.clone(),
            "⟪i18n:chat-preview.you⟫".into(),
            body.clone(),
        );
        pending.is_important = is_important;
        pending.content.blocks = persisted;
        self.database
            .insert_pending_message(pending.clone())
            .await?;
        self.database
            .update_conversation_preview(
                chat_id.clone(),
                pending.sidebar_preview(),
                pending.created_at.clone(),
            )
            .await?;
        match self
            .remote
            .send_rich_message(chat_id.clone(), blocks, is_important)
            .await
        {
            Ok(message) => {
                self.database
                    .reconcile_sent_message(client_message_id, message.clone())
                    .await?;
                self.database
                    .update_conversation_preview(
                        chat_id,
                        message.sidebar_preview(),
                        message.created_at.clone(),
                    )
                    .await?;
                self.message_cache.insert(message.clone());
                Ok(message)
            }
            Err(error) => {
                let _ = self
                    .database
                    .mark_message_failed(chat_id, client_message_id)
                    .await;
                Err(error)
            }
        }
    }
}
