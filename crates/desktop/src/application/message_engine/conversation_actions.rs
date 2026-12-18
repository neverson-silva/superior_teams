use super::*;

impl<R: MessageRemote> MessageEngine<R> {
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn start_chat_call(&self, chat_id: String) -> Result<String, AppError> {
        self.start_chat_call_with_mode(chat_id, true).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn start_chat_call_with_mode(
        &self,
        chat_id: String,
        with_video: bool,
    ) -> Result<String, AppError> {
        if chat_id.trim().is_empty() || chat_id.len() > 512 || chat_id.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "invalid_chat_id",
                "O identificador da conversa é inválido.",
            ));
        }
        let current_user_id = self.validate_current_user().await?;
        let users = self
            .remote
            .chat_call_targets(chat_id, current_user_id)
            .await?;
        if users.is_empty() {
            return Err(AppError::new(
                "chat_call_no_targets",
                "O Graph não retornou o e-mail dos participantes. Não é possível iniciar uma chamada direta para este chat.",
            ));
        }
        teams_direct_call_url(&users, with_video)
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn chat_meeting_participant_ids(
        &self,
        chat_id: String,
    ) -> Result<Vec<String>, AppError> {
        if chat_id.trim().is_empty() || chat_id.len() > 512 || chat_id.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "invalid_chat_id",
                "O identificador da conversa é inválido.",
            ));
        }
        let current_user_id = self.validate_current_user().await?;
        let members = self.remote.chat_members(chat_id).await?;
        let mut seen = HashSet::new();
        Ok(members
            .into_iter()
            .filter_map(|member| member.user_id)
            .filter(|user_id| {
                !same_user(user_id, &current_user_id)
                    && !user_id.trim().is_empty()
                    && user_id.len() <= 512
                    && !user_id.chars().any(char::is_control)
                    && seen.insert(user_id.to_ascii_lowercase())
            })
            .collect())
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn create_chat(&self, input: CreateChatInput) -> Result<Conversation, AppError> {
        let current_user_id = self.validate_current_user().await?;
        let input = normalize_create_chat_input(input)?;
        let conversation = self.remote.create_chat(current_user_id, input).await?;
        self.database
            .save_conversation_if_missing(conversation.clone())
            .await?;
        Ok(conversation)
    }

    /// Creates a one-to-one conversation with Microsoft's official Echo Test
    /// Bot without adding it to the user's local chat catalog.
    pub async fn create_echo_test_bot_thread(&self) -> Result<String, AppError> {
        let current_user_id = self.validate_current_user().await?;
        self.remote
            .create_echo_test_bot_thread(current_user_id)
            .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn rename_group_chat(
        &self,
        chat_id: String,
        topic: String,
    ) -> Result<Conversation, AppError> {
        if chat_id.trim().is_empty() || chat_id.len() > 512 || chat_id.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "invalid_chat_id",
                "A conversa selecionada é inválida.",
            ));
        }
        let topic = topic.trim();
        if topic.is_empty()
            || topic.chars().count() > 250
            || topic.contains(':')
            || topic.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "invalid_chat_topic",
                "O nome do grupo deve ter de 1 a 250 caracteres e não pode conter dois-pontos.",
            ));
        }
        let mut conversation = self
            .database
            .conversation_by_id(chat_id.clone())
            .await?
            .ok_or_else(|| {
                AppError::new(
                    "chat_not_found",
                    "O grupo não está disponível na lista local de conversas.",
                )
            })?;
        if !conversation.chat_type.eq_ignore_ascii_case("group") {
            return Err(AppError::new(
                "chat_not_group",
                "Somente conversas em grupo podem ter o nome alterado.",
            ));
        }
        let confirmed_topic = self
            .remote
            .rename_group_chat(chat_id, topic.to_string())
            .await?;
        conversation.title = confirmed_topic;
        self.database
            .save_conversations(vec![conversation.clone()])
            .await
            .map_err(|_| {
                AppError::new(
                    "chat_topic_cache_update_failed",
                    "O Graph confirmou o novo nome, mas o cache local não foi atualizado.",
                )
            })?;
        Ok(conversation)
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn remove_group_chat_member(
        &self,
        chat_id: String,
        user_id: String,
    ) -> Result<(), AppError> {
        if chat_id.trim().is_empty() || chat_id.len() > 512 || chat_id.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "invalid_chat_id",
                "A conversa selecionada é inválida.",
            ));
        }
        if user_id.trim().is_empty() || user_id.len() > 512 || user_id.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "invalid_chat_member",
                "O participante selecionado é inválido.",
            ));
        }
        let conversation = self
            .database
            .conversation_by_id(chat_id.clone())
            .await?
            .ok_or_else(|| {
                AppError::new(
                    "chat_not_found",
                    "O grupo não está disponível na lista local de conversas.",
                )
            })?;
        if !conversation.chat_type.eq_ignore_ascii_case("group") {
            return Err(AppError::new(
                "chat_not_group",
                "Somente conversas em grupo permitem remover participantes.",
            ));
        }
        let current_user_id = self.display_user().await?;
        if same_user(&user_id, &current_user_id) {
            return Err(AppError::new(
                "chat_member_self_remove",
                "Esta ação não pode remover sua própria conta.",
            ));
        }
        self.remote.remove_group_chat_member(chat_id, user_id).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn add_group_chat_member(
        &self,
        chat_id: String,
        user_id: String,
        share_history: bool,
        add_as_guest: bool,
    ) -> Result<(), AppError> {
        if chat_id.trim().is_empty() || chat_id.len() > 512 || chat_id.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "invalid_chat_id",
                "A conversa selecionada é inválida.",
            ));
        }
        if user_id.trim().is_empty() || user_id.len() > 512 || user_id.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "invalid_chat_member",
                "O participante selecionado é inválido.",
            ));
        }
        let conversation = self
            .database
            .conversation_by_id(chat_id.clone())
            .await?
            .ok_or_else(|| {
                AppError::new(
                    "chat_not_found",
                    "O grupo não está disponível na lista local de conversas.",
                )
            })?;
        if !conversation.chat_type.eq_ignore_ascii_case("group") {
            return Err(AppError::new(
                "chat_not_group",
                "Somente conversas em grupo permitem adicionar participantes.",
            ));
        }
        let current_user_id = self.display_user().await?;
        if same_user(&user_id, &current_user_id) {
            return Err(AppError::new(
                "chat_member_self_add",
                "Sua conta já participa desta conversa.",
            ));
        }
        self.remote
            .add_group_chat_member(chat_id, user_id, share_history, add_as_guest)
            .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn set_chat_hidden(&self, chat_id: String, hidden: bool) -> Result<(), AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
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
        // Keep the sidebar state across app restarts and catalog refreshes. The
        // optimistic local write makes the item disappear immediately; restore
        // the prior state if the Microsoft operation fails.
        self.database
            .set_conversation_hidden(chat_id.clone(), hidden)
            .await?;
        if let Err(error) = self
            .remote
            .set_chat_hidden(chat_id.clone(), current_user_id, hidden)
            .await
        {
            let _ = self
                .database
                .set_conversation_hidden(chat_id, !hidden)
                .await;
            return Err(error);
        }
        Ok(())
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn leave_chat(&self, chat_id: String) -> Result<(), AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        let conversation = self
            .database
            .conversation_by_id(chat_id.clone())
            .await?
            .ok_or_else(|| AppError::new("chat_not_found", "A conversa não está disponível."))?;
        if !conversation.chat_type.eq_ignore_ascii_case("group") {
            return Err(AppError::new(
                "chat_not_group",
                "Somente conversas em grupo podem ser encerradas.",
            ));
        }
        let current_user_id = self.validate_current_user().await?;
        self.remote
            .remove_group_chat_member(chat_id.clone(), current_user_id)
            .await?;
        self.database.remove_conversation(chat_id.clone()).await?;
        Ok(())
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn remove_chat_history(&self, chat_id: String) -> Result<(), AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        let conversation = self
            .database
            .conversation_by_id(chat_id.clone())
            .await?
            .ok_or_else(|| AppError::new("chat_not_found", "A conversa não está disponível."))?;
        self.validate_current_user().await?;
        let cleared_until_ms = conversation
            .last_message_at
            .as_deref()
            .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
            .map(|value| value.timestamp_millis().saturating_add(1))
            .unwrap_or_else(|| chrono::Utc::now().timestamp_millis());
        self.remote
            .clear_chat_history(chat_id.clone(), cleared_until_ms)
            .await?;
        self.database
            .clear_chat_history_locally(chat_id.clone(), cleared_until_ms)
            .await?;
        self.message_cache.remove_chat(&chat_id);
        Ok(())
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn unread_non_muted_chat_count(&self) -> Result<usize, AppError> {
        self.database.unread_non_muted_chat_count().await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn set_chat_muted(&self, chat_id: String, muted: bool) -> Result<(), AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        let conversation = self
            .database
            .conversation_by_id(chat_id.clone())
            .await?
            .ok_or_else(|| AppError::new("chat_not_found", "A conversa não está disponível."))?;
        self.validate_current_user().await?;

        let previous_muted = conversation.muted;
        self.database
            .set_conversation_muted(chat_id.clone(), muted)
            .await?;
        if let Err(error) = self.remote.set_chat_muted(chat_id.clone(), muted).await {
            if let Err(rollback_error) = self
                .database
                .set_conversation_muted(chat_id, previous_muted)
                .await
            {
                eprintln!("[chat-mute] local rollback failed: {rollback_error}");
            }
            return Err(error);
        }
        Ok(())
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn set_chat_history_offline(
        &self,
        chat_id: String,
        keep_offline: bool,
    ) -> Result<(), AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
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
        self.database
            .set_keep_chat_history_offline(chat_id, keep_offline)
            .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn chat_muted(&self, chat_id: String) -> Result<bool, AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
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
        self.validate_current_user().await?;
        self.remote.chat_muted(chat_id).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn pinned_chat_message_ids(&self, chat_id: String) -> Result<Vec<String>, AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        let account = self.database.current_user_id().await?;
        let gate = Self::chat_operation_gate(&self.chat_pin_locks, &chat_id).await;
        let _pin = gate.lock().await;
        self.require_pin_cache_account(account.as_deref()).await?;
        let conversation = self
            .database
            .conversation_by_id(chat_id.clone())
            .await?
            .ok_or_else(|| AppError::new("chat_not_found", "A conversa não está disponível."))?;
        if !matches!(
            conversation.chat_type.as_str(),
            "oneOnOne" | "group" | "meeting"
        ) {
            return Err(AppError::new(
                "chat_type_unsupported",
                "Mensagens fixadas estão disponíveis somente em chats.",
            ));
        }
        let ids = tokio::time::timeout(
            CHAT_PIN_REMOTE_TIMEOUT,
            self.remote.pinned_chat_message_ids(chat_id.clone()),
        )
        .await
        .map_err(|_| {
            AppError::new(
                "pinned_messages_timeout",
                "O Graph demorou para responder sobre as mensagens fixadas.",
            )
        })??;
        let _account = self.history_sync.lock().await;
        self.require_pin_cache_account(account.as_deref()).await?;
        self.database
            .replace_cached_pinned_chat_message_ids(chat_id, ids.clone())
            .await?;
        Ok(ids)
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn cached_pinned_chat_message_ids(
        &self,
        chat_id: String,
    ) -> Result<Vec<String>, AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        self.database
            .conversation_by_id(chat_id.clone())
            .await?
            .ok_or_else(|| AppError::new("chat_not_found", "A conversa não está disponível."))?;
        self.database.cached_pinned_chat_message_ids(chat_id).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn chat_tabs(
        &self,
        chat_id: String,
    ) -> Result<Vec<crate::domain::message::ChatTab>, AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        let conversation = self
            .database
            .conversation_by_id(chat_id.clone())
            .await?
            .ok_or_else(|| AppError::new("chat_not_found", "A conversa não está disponível."))?;
        if !matches!(
            conversation.chat_type.as_str(),
            "oneOnOne" | "group" | "meeting"
        ) {
            return Err(AppError::new(
                "chat_type_unsupported",
                "Apps e guias estão disponíveis somente em chats e reuniões.",
            ));
        }
        self.remote.chat_tabs(chat_id).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn delete_chat_tab(&self, chat_id: String, tab_id: String) -> Result<(), AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        validate_chat_message_action_id(&tab_id, "guia")?;
        let conversation = self
            .database
            .conversation_by_id(chat_id.clone())
            .await?
            .ok_or_else(|| AppError::new("chat_not_found", "A conversa não está disponível."))?;
        if !matches!(
            conversation.chat_type.as_str(),
            "oneOnOne" | "group" | "meeting"
        ) {
            return Err(AppError::new(
                "chat_type_unsupported",
                "Apps e guias estão disponíveis somente em chats e reuniões.",
            ));
        }
        self.remote.delete_chat_tab(chat_id, tab_id).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn add_chat_website_tab(
        &self,
        chat_id: String,
        display_name: String,
        website_url: String,
    ) -> Result<crate::domain::message::ChatTab, AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        let display_name = display_name.trim();
        if display_name.is_empty()
            || display_name.chars().count() > 50
            || display_name.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "chat_tab_name",
                "O nome da guia deve ter de 1 a 50 caracteres sem controles.",
            ));
        }
        let website_url = website_url.trim();
        if website_url.len() > 2048 {
            return Err(AppError::new(
                "chat_tab_url",
                "O endereço do site é muito longo.",
            ));
        }
        let parsed_url = Url::parse(website_url)
            .map_err(|_| AppError::new("chat_tab_url", "Informe um endereço HTTPS válido."))?;
        if parsed_url.scheme() != "https"
            || parsed_url.host_str().is_none()
            || !parsed_url.username().is_empty()
            || parsed_url.password().is_some()
            || parsed_url.fragment().is_some()
        {
            return Err(AppError::new(
                "chat_tab_url",
                "A guia de site precisa usar HTTPS, sem credenciais ou fragmento.",
            ));
        }
        let conversation = self
            .database
            .conversation_by_id(chat_id.clone())
            .await?
            .ok_or_else(|| AppError::new("chat_not_found", "A conversa não está disponível."))?;
        if !matches!(
            conversation.chat_type.as_str(),
            "oneOnOne" | "group" | "meeting"
        ) {
            return Err(AppError::new(
                "chat_type_unsupported",
                "Apps e guias estão disponíveis somente em chats e reuniões.",
            ));
        }
        self.remote
            .add_chat_website_tab(chat_id, display_name.to_owned(), parsed_url.to_string())
            .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn set_chat_message_pinned(
        &self,
        chat_id: String,
        message_id: String,
        pinned: bool,
    ) -> Result<(), AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        validate_chat_message_action_id(&message_id, "message")?;
        let account = self.database.current_user_id().await?;
        let gate = Self::chat_operation_gate(&self.chat_pin_locks, &chat_id).await;
        let _pin = gate.lock().await;
        self.require_pin_cache_account(account.as_deref()).await?;
        let message = self
            .database
            .get_message(chat_id.clone(), message_id.clone())
            .await?
            .filter(|message| message.delivery_state == "sent")
            .ok_or_else(|| {
                AppError::new(
                    "message_not_available",
                    "Sincronize a mensagem antes de alterar se ela está fixada.",
                )
            })?;
        if message.chat_id != chat_id {
            return Err(AppError::new(
                "message_chat_mismatch",
                "A mensagem não pertence a este chat.",
            ));
        }
        tokio::time::timeout(
            CHAT_PIN_REMOTE_TIMEOUT,
            self.remote
                .set_chat_message_pinned(chat_id.clone(), message_id.clone(), pinned),
        )
        .await
        .map_err(|_| {
            AppError::new(
                "pinned_message_timeout",
                "O Graph demorou para confirmar a alteração da fixação.",
            )
        })??;
        let _account = self.history_sync.lock().await;
        self.require_pin_cache_account(account.as_deref()).await?;
        self.database
            .set_cached_chat_message_pinned(chat_id, message_id, pinned)
            .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(super) async fn require_pin_cache_account(
        &self,
        account: Option<&str>,
    ) -> Result<(), AppError> {
        if account.is_some() && self.database.current_user_id().await?.as_deref() == account {
            return Ok(());
        }
        Err(AppError::new(
            "auth_required",
            "A conta ativa mudou durante a ação de mensagem fixada.",
        ))
    }
}
