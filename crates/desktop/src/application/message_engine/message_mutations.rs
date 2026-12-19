use super::*;

impl<R: MessageRemote> MessageEngine<R> {
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn change_message_reaction(
        &self,
        chat_id: String,
        message_id: String,
        reaction_type: String,
        remove: bool,
    ) -> Result<Message, AppError> {
        let reaction_type = normalize_reaction_type(reaction_type)?;
        let current_user_id = self.display_user().await?;
        if current_user_id.trim().is_empty() {
            return Err(AppError::new(
                "account_identity_missing",
                "Atualize a lista de conversas para identificar sua conta antes de reagir.",
            ));
        }
        let mut message = match self.message_cache.get(&chat_id, &message_id) {
            Some(cached) if cached.delivery_state == "sent" => cached,
            _ => self
                .database
                .get_message(chat_id.clone(), message_id.clone())
                .await?
                .filter(|message| message.delivery_state == "sent")
                .ok_or_else(|| {
                    AppError::new(
                        "message_not_reactable",
                        "Esta mensagem não está disponível para receber uma reação.",
                    )
                })?,
        };

        self.remote
            .change_message_reaction(chat_id, message_id, reaction_type.clone(), remove)
            .await?;
        message.apply_confirmed_reaction(&current_user_id, &reaction_type, remove);
        // Keep the bounded process cache aligned with the already-confirmed
        // Graph write even if the subsequent local transaction fails.
        self.message_cache.insert(message.clone());
        let db = self.database.clone();
        let persisted = message.clone();
        tokio::spawn(async move {
            if let Err(error) = db.save_graph_messages(vec![persisted]).await {
                eprintln!(
                    "[message-reaction] async cache update failed: {}",
                    error.code
                );
            }
        });
        Ok(message)
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn change_message(
        &self,
        chat_id: String,
        message_id: String,
        new_body: Option<String>,
    ) -> Result<Message, AppError> {
        let new_body = new_body.map(normalize_message_body).transpose()?;
        let user_id = self.validate_current_user().await?;
        let mut message = match self.message_cache.get(&chat_id, &message_id) {
            Some(cached)
                if cached
                    .sender_id
                    .as_deref()
                    .is_some_and(|id| same_user(id, &user_id))
                    && cached.delivery_state == "sent" =>
            {
                cached
            }
            _ => self
                .database
                .get_message(chat_id, message_id)
                .await?
                .filter(|message| {
                    message
                        .sender_id
                        .as_deref()
                        .is_some_and(|id| same_user(id, &user_id))
                        && message.delivery_state == "sent"
                })
                .ok_or_else(|| {
                    AppError::new(
                        "message_not_editable",
                        "Só é possível alterar suas próprias mensagens enviadas.",
                    )
                })?,
        };
        if let Some(body) = new_body {
            self.remote.edit_message(&message, body.clone()).await?;
            message.body.clone_from(&body);
            message.content.blocks = crate::domain::message_content::compose_markdown_blocks(&body);
            message.content.mentions.clear();
        } else {
            self.remote
                .delete_message(user_id, message.chat_id.clone(), message.id.clone())
                .await?;
            message.body = DELETED_MESSAGE_LABEL.to_string();
            message.delivery_state = "deleted".to_string();
            message.content = crate::domain::message_content::MessageContent::default();
            message.reactions.clear();
        }
        self.message_cache.insert(message.clone());
        let db = self.database.clone();
        let persisted = message.clone();
        tokio::spawn(async move {
            if let Err(error) = db.apply_message_change(persisted).await {
                eprintln!("[message-change] async cache update failed: {}", error.code);
            }
        });
        Ok(message)
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn set_message_important(
        &self,
        chat_id: String,
        message_id: String,
        important: bool,
    ) -> Result<Message, AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        validate_chat_message_action_id(&message_id, "message")?;
        let user_id = self.validate_current_user().await?;
        let _sync = self.history_sync.lock().await;
        let message = self
            .database
            .get_message(chat_id, message_id)
            .await?
            .filter(|message| {
                message.delivery_state == "sent"
                    && message
                        .sender_id
                        .as_deref()
                        .is_some_and(|id| same_user(id, &user_id))
            })
            .ok_or_else(|| {
                AppError::new(
                    "message_not_editable",
                    "Só é possível alterar a importância de uma mensagem própria enviada.",
                )
            })?;
        if message.is_urgent {
            return Err(AppError::new(
                "urgent_message_importance_locked",
                "Mensagens urgentes não podem ser alteradas por esta ação.",
            ));
        }
        if message.is_important == important {
            return Ok(message);
        }

        let updated = self
            .remote
            .set_message_important(message, important)
            .await?;
        self.database
            .apply_message_change(updated.clone())
            .await
            .map_err(|_| {
                AppError::new(
                    "message_cache_update_failed",
                    "O Graph confirmou a alteração, mas o histórico local não foi atualizado. Reabra a conversa para sincronizar.",
                )
            })?;
        self.message_cache.insert(updated.clone());
        Ok(updated)
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn restore_message(
        &self,
        chat_id: String,
        message_id: String,
    ) -> Result<Message, AppError> {
        let user_id = self.validate_current_user().await?;
        let _sync = self.history_sync.lock().await;
        let _message = self
            .database
            .get_message(chat_id.clone(), message_id.clone())
            .await?
            .filter(|message| {
                message.delivery_state == "deleted"
                    && message
                        .sender_id
                        .as_deref()
                        .is_some_and(|id| same_user(id, &user_id))
            })
            .ok_or_else(|| {
                AppError::new(
                    "message_not_restorable",
                    "Só o autor pode desfazer a exclusão desta mensagem.",
                )
            })?;
        let restored = self
            .remote
            .restore_message(user_id, chat_id, message_id)
            .await?;
        self.database.apply_message_change(restored.clone()).await.map_err(|_| AppError::new(
            "message_cache_update_failed",
            "O Teams restaurou a mensagem, mas o histórico local não foi atualizado. Sincronize a conversa.",
        ))?;
        self.message_cache.insert(restored.clone());
        Ok(restored)
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(super) async fn validate_current_user(&self) -> Result<String, AppError> {
        if let Some(id) = self
            .display_user_id
            .read()
            .await
            .clone()
            .filter(|id| !id.is_empty())
        {
            return Ok(id);
        }
        let current_user = self.remote.current_user().await?;
        let _history = self.history_sync.lock().await;
        let cached_id = self.database.current_user_id().await?;
        if cached_id.as_deref() != Some(current_user.id.as_str()) {
            self.database.clear_account_data().await?;
            self.database
                .save_current_user_id(current_user.id.clone())
                .await?;
        }
        *self.display_user_id.write().await = Some(current_user.id.clone());
        Ok(current_user.id)
    }
}
