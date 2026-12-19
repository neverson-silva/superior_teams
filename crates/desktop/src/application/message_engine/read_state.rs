use super::*;

impl<R: MessageRemote> MessageEngine<R> {
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn mark_chat_read(&self, chat_id: String) -> Result<(), AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        // Respect read-receipt privacy: opening or locally marking a chat read
        // must not send a remote read horizon to other participants.
        self.database.mark_conversation_read(chat_id).await
    }

    /// Update only the local unread marker from a received message event.
    /// This deliberately does not call Graph or advance a remote read horizon.
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn mark_chat_unread_local(&self, chat_id: String) -> Result<(), AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        self.database.mark_conversation_unread(chat_id).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn claim_notification_event(&self, event_key: String) -> Result<bool, AppError> {
        self.database.claim_notification_event(event_key).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn mark_chat_unread(&self, chat_id: String) -> Result<(), AppError> {
        self.mark_chat_unread_from(chat_id, None).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn mark_chat_unread_from(
        &self,
        chat_id: String,
        last_message_read_date_time: Option<String>,
    ) -> Result<(), AppError> {
        let _read_state = self.read_state_sync.lock().await;
        validate_chat_message_action_id(&chat_id, "chat")?;
        let last_message_read_date_time = last_message_read_date_time
            .map(|timestamp| {
                chrono::DateTime::parse_from_rfc3339(&timestamp)
                    .map(|date| {
                        date.with_timezone(&chrono::Utc)
                            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
                    })
                    .map_err(|_| {
                        AppError::new(
                            "invalid_message_timestamp",
                            "O horário da mensagem não é válido.",
                        )
                    })
            })
            .transpose()?;
        if self
            .database
            .conversation_by_id(chat_id.clone())
            .await?
            .is_none()
        {
            return Err(AppError::new(
                "chat_not_found",
                "A conversa não está disponível.",
            ));
        }
        let current_user_id = self.validate_current_user().await?;
        let local_read_marker = last_message_read_date_time.clone();
        self.remote
            .mark_chat_unread(
                chat_id.clone(),
                current_user_id,
                last_message_read_date_time,
            )
            .await?;
        let db = self.database.clone();
        tokio::spawn(async move {
            if let Err(error) = db
                .mark_conversation_unread_at(chat_id, local_read_marker)
                .await
            {
                eprintln!("[chat-unread] async local cache update failed: {error}");
            }
        });
        Ok(())
    }
}
