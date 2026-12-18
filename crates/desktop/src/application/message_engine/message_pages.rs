use super::*;

impl<R: MessageRemote> MessageEngine<R> {
    pub(crate) fn subscribe_local_changes(&self) -> tokio::sync::watch::Receiver<u64> {
        self.database.subscribe_changes()
    }

    /// Returns the current local timeline for UI projection without modifying
    /// cache recency or issuing a remote request.
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn local_latest_messages_for_projection(
        &self,
        chat_id: String,
    ) -> Result<MessagePage, AppError> {
        let mut page = self
            .database
            .latest_messages_for_projection(chat_id, CHAT_OPEN_PROJECTION_PAGE_SIZE)
            .await?;
        classify_messages(&mut page, &self.display_user().await?);
        Ok(page)
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn latest_messages(&self, chat_id: String) -> Result<MessagePage, AppError> {
        let mut page = self.database.latest_messages(chat_id, PAGE_SIZE).await?;
        classify_messages(&mut page, &self.display_user().await?);
        if let Some(message) = page.items.last() {
            let preview = message_preview(message);
            if !preview.trim().is_empty() || message.is_membership_change_event() {
                self.database
                    .update_conversation_preview(
                        message.chat_id.clone(),
                        preview,
                        message.created_at.clone(),
                    )
                    .await?;
            }
        }
        self.cache_messages(&page.items);
        Ok(page)
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn latest_message_ids(&self, chat_id: String) -> Result<MessageIdPage, AppError> {
        let page = self.latest_messages(chat_id).await?;
        Ok(id_page(page))
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn messages_by_ids(
        &self,
        chat_id: String,
        ids: Vec<String>,
    ) -> Result<Vec<Message>, AppError> {
        if ids.len() > 40
            || ids
                .iter()
                .any(|id| id.is_empty() || id.len() > 512 || id.chars().any(char::is_control))
        {
            return Err(AppError::new(
                "message_window_invalid",
                "A janela visível de mensagens é inválida.",
            ));
        }
        let mut found = std::collections::HashMap::with_capacity(ids.len());
        let mut missing = Vec::new();
        for id in &ids {
            if let Some(message) = self.message_cache.get(&chat_id, id) {
                found.insert(id.clone(), message);
            } else {
                missing.push(id.clone());
            }
        }
        if !missing.is_empty() {
            let messages = self.database.messages_by_ids(chat_id, missing).await?;
            for message in messages {
                self.message_cache.insert(message.clone());
                found.insert(message.id.clone(), message);
            }
        }
        Ok(ids.into_iter().filter_map(|id| found.remove(&id)).collect())
    }

    pub fn message_cache_stats(&self) -> MessageCacheStats {
        self.message_cache.stats()
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn message_count(&self, chat_id: String) -> Result<u64, AppError> {
        self.database.message_count(chat_id).await
    }

    pub(super) fn cache_messages(&self, messages: &[Message]) {
        for message in messages {
            self.message_cache.insert(message.clone());
        }
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn chat_message_by_id(
        &self,
        chat_id: String,
        message_id: String,
    ) -> Result<Message, AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        validate_chat_message_action_id(&message_id, "message")?;
        let account = self.database.current_user_id().await?;
        self.database
            .conversation_by_id(chat_id.clone())
            .await?
            .ok_or_else(|| AppError::new("chat_not_found", "A conversa não está disponível."))?;
        if let Some(message) = self
            .database
            .get_message(chat_id.clone(), message_id.clone())
            .await?
            .filter(|message| message.delivery_state == "sent")
        {
            self.message_cache.insert(message.clone());
            return Ok(message);
        }
        let current_user_id = self.display_user().await?;
        let message = tokio::time::timeout(
            CHAT_PIN_READ_TIMEOUT,
            self.remote
                .chat_message_by_id(chat_id.clone(), message_id.clone(), current_user_id),
        )
        .await
        .map_err(|_| {
            AppError::new(
                "pinned_message_timeout",
                "O Graph demorou para carregar esta mensagem fixada.",
            )
        })??;
        if message.chat_id != chat_id || message.id != message_id {
            return Err(AppError::new(
                "message_chat_mismatch",
                "A mensagem fixada não corresponde à conversa solicitada.",
            ));
        }
        let _account = self.history_sync.lock().await;
        self.require_pin_cache_account(account.as_deref()).await?;
        self.database.apply_message_change(message.clone()).await?;
        self.message_cache.insert(message.clone());
        Ok(message)
    }

    /// Fetches a fresh message after a write whose transport result
    /// was interrupted. Unlike `chat_message_by_id`, this deliberately skips
    /// the local-first shortcut so reaction state can be reconciled with the
    /// server's current record.
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn refresh_chat_message_from_server(
        &self,
        chat_id: String,
        message_id: String,
    ) -> Result<Message, AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        validate_chat_message_action_id(&message_id, "message")?;
        self.database
            .conversation_by_id(chat_id.clone())
            .await?
            .ok_or_else(|| AppError::new("chat_not_found", "A conversa não está disponível."))?;
        let current_user_id = self.display_user().await?;
        let message = tokio::time::timeout(
            CHAT_MESSAGE_RECONCILIATION_TIMEOUT,
            self.remote
                .chat_message_by_id(chat_id.clone(), message_id.clone(), current_user_id),
        )
        .await
        .map_err(|_| {
            AppError::new(
                "message_reconciliation_timeout",
                "O Teams demorou para confirmar o estado atual da mensagem.",
            )
        })??;
        if message.chat_id != chat_id || message.id != message_id {
            return Err(AppError::new(
                "message_chat_mismatch",
                "A mensagem retornada não corresponde à conversa solicitada.",
            ));
        }
        self.database.apply_message_change(message.clone()).await?;
        self.message_cache.insert(message.clone());
        Ok(message)
    }
}
