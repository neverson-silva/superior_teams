use super::*;

fn trace_catalog_write_failure(
    operation: &str,
    write_name: &'static str,
    chat_ids: &[String],
    error: &AppError,
) {
    if error.code != "local_store_write_too_large" || !crate::startup_trace::enabled() {
        return;
    }
    let fields = format!(
        "write={write_name} candidate_chat_ids={chat_ids:?} code={} {}",
        error.code, error.message
    );
    eprintln!("[chat-sync-write-limit] op={operation} {fields}");
    crate::startup_trace::event(
        "chat_sync_write_limit_exceeded",
        crate::startup_trace::generation(),
        operation,
        &fields,
    );
}

impl<R: MessageRemote> MessageEngine<R> {
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn startup_chats_with_missing_messages(
        &self,
    ) -> Result<Vec<String>, AppError> {
        self.database.startup_chats_with_missing_messages().await
    }

    pub fn seed_local_chat_offset(&self, offset: usize, has_more_local: bool) {
        self.local_chat_offset.store(offset, Ordering::Release);
        self.local_chat_pages_exhausted
            .store(!has_more_local, Ordering::Release);
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    async fn advance_local_chat_offset_to_cached_end(&self) {
        if !self.local_chat_pages_exhausted.load(Ordering::Acquire) {
            return;
        }
        if let Ok(count) = self.database.count_visible_conversations().await {
            self.local_chat_offset.fetch_max(count, Ordering::AcqRel);
        }
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn list_cached_chats(&self) -> Result<ConversationPage, AppError> {
        let mut page = self.database.list_conversations_page(0, PAGE_SIZE).await?;
        // Startup may read this cache while the catalog request is in flight.
        page.has_more |= self
            .chat_next_link
            .try_lock()
            .is_ok_and(|cursor| cursor.is_some());
        Ok(page)
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn list_all_cached_chats(&self) -> Result<Vec<Conversation>, AppError> {
        self.database.list_all_conversations().await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn list_cached_meeting_chats(
        &self,
        offset: usize,
        limit: usize,
    ) -> Result<ConversationPage, AppError> {
        self.database
            .list_cached_meeting_conversations_page(offset, limit)
            .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn list_reconciled_chats(&self) -> Result<Vec<Conversation>, AppError> {
        self.database.list_reconciled_conversations().await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn cached_chat_sections(
        &self,
    ) -> Result<Option<Vec<crate::domain::chat_section::ChatSection>>, AppError> {
        self.database.cached_chat_sections().await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn save_chat_sections(
        &self,
        sections: Vec<crate::domain::chat_section::ChatSection>,
    ) -> Result<(), AppError> {
        self.database.save_chat_sections(sections).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn cached_chat_id_batch(
        &self,
        after_id: Option<String>,
        priority_id: Option<String>,
        limit: usize,
    ) -> Result<(Vec<String>, bool), AppError> {
        self.database
            .cached_chat_id_batch(after_id, priority_id, limit)
            .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn cached_chat(&self, chat_id: String) -> Result<Option<Conversation>, AppError> {
        self.database.conversation_by_id(chat_id).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn chat_is_hidden(&self, chat_id: String) -> Result<bool, AppError> {
        self.database.conversation_is_hidden(chat_id).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn hidden_chat_ids(&self) -> Result<HashSet<String>, AppError> {
        self.database.hidden_chat_ids().await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn hide_chat_locally(&self, chat_id: String) -> Result<(), AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        self.database.set_conversation_hidden(chat_id, true).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn restore_chat_locally(&self, chat_id: String) -> Result<(), AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        if self
            .database
            .conversation_by_id(chat_id.clone())
            .await?
            .is_none()
        {
            return Err(AppError::new(
                "chat_not_found",
                "A conversa oculta não está disponível.",
            ));
        }
        self.database.set_conversation_hidden(chat_id, false).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn resolve_search_chat(&self, chat_id: String) -> Result<Conversation, AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        if let Some(conversation) = self.database.conversation_by_id(chat_id.clone()).await? {
            return Ok(conversation);
        }
        let current_user_id = self.display_user().await?;
        let conversation = tokio::time::timeout(
            std::time::Duration::from_secs(12),
            self.remote.chat_details(chat_id, current_user_id),
        )
        .await
        .map_err(|_| {
            AppError::new(
                "chat_search_resolve_timeout",
                "O Teams demorou para abrir a conversa encontrada.",
            )
        })??;
        self.database
            .save_conversations(vec![conversation.clone()])
            .await?;
        Ok(conversation)
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn refresh_chat_details(&self, chat_id: String) -> Result<Conversation, AppError> {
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
        let current_user_id = self.display_user().await?;
        let conversation = tokio::time::timeout(
            std::time::Duration::from_secs(12),
            self.remote.chat_details(chat_id, current_user_id),
        )
        .await
        .map_err(|_| {
            AppError::new(
                "chat_details_timeout",
                "O Teams demorou para confirmar os dados atualizados da conversa.",
            )
        })??;
        self.database
            .save_conversations(vec![conversation.clone()])
            .await?;
        Ok(conversation)
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn verify_startup_chat(
        &self,
        chat_id: String,
    ) -> Result<Option<Conversation>, AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        let current_user_id = self.display_user().await?;
        let mut conversation = self
            .remote
            .chat_details(chat_id.clone(), current_user_id)
            .await?;
        if conversation.provider_hidden.is_none() {
            return Ok(None);
        }
        // Details can confirm visibility, but only a list page establishes rank.
        conversation.catalog_order = None;
        self.database.save_conversations(vec![conversation]).await?;
        Ok(self
            .database
            .conversations_for_ids(vec![chat_id])
            .await?
            .pop())
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn chat_unread_states(
        &self,
        chat_ids: Vec<String>,
    ) -> Result<Vec<ChatUnreadState>, AppError> {
        if chat_ids.len() > MAX_UNREAD_CHAT_IDS
            || chat_ids
                .iter()
                .any(|id| id.is_empty() || id.len() > 512 || id.chars().any(char::is_control))
        {
            return Err(AppError::new(
                "invalid_chat_ids",
                "A lista de conversas para consultar o estado de leitura está inválida.",
            ));
        }
        if chat_ids.is_empty() {
            return Ok(Vec::new());
        }
        let current_user_id = self.database.current_user_id().await?.unwrap_or_default();
        self.remote
            .chat_unread_states(current_user_id, chat_ids)
            .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn synchronize_account(&self, user_id: String) -> Result<(), AppError> {
        if user_id.trim().is_empty() {
            return Err(AppError::new(
                "account_identity_missing",
                "O Microsoft Graph não retornou o identificador da conta.",
            ));
        }
        let _history = self.history_sync.lock().await;
        let mut cursor = self.chat_next_link.lock().await;
        let _catalog = self.background_chat_catalog_sync.lock().await;
        let previous = self.database.current_user_id().await?;
        if !previous
            .as_deref()
            .is_some_and(|id| same_user(id, &user_id))
        {
            let derived_identity = self.display_user_id.read().await;
            if previous.is_some()
                || !derived_identity
                    .as_deref()
                    .is_some_and(|id| same_user(id, &user_id))
            {
                self.database.clear_account_data().await?;
                *cursor = None;
                *self.background_chat_next_link.lock().await = None;
                self.background_chat_catalog_complete
                    .store(false, Ordering::Release);
                self.local_chat_offset.store(0, Ordering::Release);
                self.local_chat_pages_exhausted
                    .store(false, Ordering::Release);
            }
            drop(derived_identity);
            self.database.save_current_user_id(user_id).await?;
            self.message_cache.clear();
        }
        Ok(())
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn clear_local_account_data(&self) -> Result<(), AppError> {
        let _history = self.history_sync.lock().await;
        let mut cursor = self.chat_next_link.lock().await;
        let _catalog = self.background_chat_catalog_sync.lock().await;
        self.database.clear_account_data().await?;
        self.message_cache.clear();
        self.reset_display_user().await;
        *cursor = None;
        *self.background_chat_next_link.lock().await = None;
        self.background_chat_catalog_complete
            .store(false, Ordering::Release);
        self.local_chat_offset.store(0, Ordering::Release);
        self.local_chat_pages_exhausted
            .store(false, Ordering::Release);
        Ok(())
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn refresh_chats(&self) -> Result<ConversationPage, AppError> {
        self.refresh_first_chat_page(false).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn refresh_startup_chats(&self) -> Result<ConversationPage, AppError> {
        self.refresh_first_chat_page(true).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    async fn refresh_first_chat_page(&self, startup: bool) -> Result<ConversationPage, AppError> {
        // ChatSvc addresses the signed-in account as `ME`; listing conversations must
        // not be blocked by a separate Microsoft Graph `/me` permission.
        // Serialize refreshes with pagination: a page cursor is valid only for the
        // list snapshot that produced it. Keep the lock through the request and
        // cache write so a concurrent refresh cannot restore an older cursor.
        let mut cursor = self.chat_next_link.lock().await;
        let _catalog = self.background_chat_catalog_sync.lock().await;
        let current_user_id = self.database.current_user_id().await?.unwrap_or_default();
        self.chat_catalog_page_requests
            .fetch_add(1, Ordering::Relaxed);
        let page = if startup {
            self.remote.startup_chat_page(current_user_id).await?
        } else {
            self.remote.list_chats(current_user_id, None).await?
        };
        if let Some(id) = page.display_user_id {
            *self.display_user_id.write().await = Some(id);
        }
        let remote_items = page.conversations;
        let next_link = page.next_link;
        let ids = remote_items
            .iter()
            .map(|chat| chat.id.clone())
            .collect::<Vec<_>>();
        let cache_operation = crate::startup_trace::next_operation("refresh-chat-catalog-cache");
        let cache_chat_ids = ids.clone();
        let cached_items = async {
            if let Err(error) = self.database.save_conversations(remote_items.clone()).await {
                trace_catalog_write_failure(
                    &cache_operation,
                    "save_conversations",
                    &cache_chat_ids,
                    &error,
                );
                return Err(error);
            }
            if let Err(error) = self
                .database
                .set_catalog_page_order(ids.clone(), true)
                .await
            {
                trace_catalog_write_failure(
                    &cache_operation,
                    "set_catalog_page_order",
                    &cache_chat_ids,
                    &error,
                );
                return Err(error);
            }
            self.advance_local_chat_offset_to_cached_end().await;
            self.database.conversations_for_ids(ids).await
        }
        .await;
        *cursor = next_link.clone();
        *self.background_chat_next_link.lock().await = next_link.clone();
        self.background_chat_catalog_complete
            .store(next_link.is_none(), Ordering::Release);
        let has_more = next_link.is_some() || self.has_more_cached_chats().await;
        let items = match cached_items {
            Ok(items) => items,
            Err(error) => {
                // The remote catalog is still useful to the UI if a local
                // cache operation fails. Returning stale cached rows here can
                // attach a previous title/member projection to a live chat.
                eprintln!("[chat-catalog] first page cache failed code={}", error.code);
                remote_items
            }
        };
        Ok(ConversationPage { items, has_more })
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn has_more_cached_chats(&self) -> bool {
        if self.local_chat_pages_exhausted.load(Ordering::Acquire) {
            return false;
        }
        let offset = self.local_chat_offset.load(Ordering::Acquire);
        self.database
            .list_conversations_page(offset, 1)
            .await
            .is_ok_and(|page| page.has_more)
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn has_more_remote_chats(&self) -> bool {
        self.chat_next_link.lock().await.is_some()
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn load_more_chats(&self) -> Result<ConversationPage, AppError> {
        if !self.local_chat_pages_exhausted.load(Ordering::Acquire) {
            let offset = self.local_chat_offset.load(Ordering::Acquire);
            let mut page = self
                .database
                .list_conversations_page(offset, PAGE_SIZE)
                .await?;
            self.local_chat_offset
                .fetch_add(page.items.len(), Ordering::AcqRel);
            if !page.has_more {
                self.local_chat_pages_exhausted
                    .store(true, Ordering::Release);
            }
            let has_remote_page = self.chat_next_link.lock().await.is_some();
            page.has_more |= has_remote_page;
            if !page.items.is_empty() || !has_remote_page {
                return Ok(page);
            }
        }

        let mut cursor = self.chat_next_link.lock().await;
        let Some(next_link) = cursor.clone() else {
            let offset = self.local_chat_offset.load(Ordering::Acquire);
            let page = self
                .database
                .list_conversations_page(offset, PAGE_SIZE)
                .await?;
            self.local_chat_offset
                .fetch_add(page.items.len(), Ordering::AcqRel);
            if !page.has_more {
                self.local_chat_pages_exhausted
                    .store(true, Ordering::Release);
            }
            return Ok(page);
        };
        let current_user_id = self.display_user().await?;
        let _catalog = self.background_chat_catalog_sync.lock().await;
        self.chat_catalog_page_requests
            .fetch_add(1, Ordering::Relaxed);
        let remote = match self
            .remote
            .list_chats(current_user_id, Some(next_link))
            .await
        {
            Ok(remote) => remote,
            Err(error) if error.code == "teams_chat_cursor" => {
                // A stale private-service cursor must never strand the UI in an
                // error state. Restart from the first page using the live session.
                drop(_catalog);
                *cursor = None;
                drop(cursor);
                return self.refresh_chats().await;
            }
            Err(error) => return Err(error),
        };
        if let Some(id) = remote.display_user_id {
            *self.display_user_id.write().await = Some(id);
        }
        let remote_items = remote.conversations;
        let next_link = remote.next_link;
        let ids = remote_items
            .iter()
            .map(|chat| chat.id.clone())
            .collect::<Vec<_>>();
        let cache_operation = crate::startup_trace::next_operation("next-chat-catalog-cache");
        let cache_chat_ids = ids.clone();
        let cached_items = async {
            if let Err(error) = self.database.save_conversations(remote_items.clone()).await {
                trace_catalog_write_failure(
                    &cache_operation,
                    "save_conversations",
                    &cache_chat_ids,
                    &error,
                );
                return Err(error);
            }
            if let Err(error) = self
                .database
                .set_catalog_page_order(ids.clone(), false)
                .await
            {
                trace_catalog_write_failure(
                    &cache_operation,
                    "set_catalog_page_order",
                    &cache_chat_ids,
                    &error,
                );
                return Err(error);
            }
            self.advance_local_chat_offset_to_cached_end().await;
            self.database.conversations_for_ids(ids).await
        }
        .await;
        *cursor = next_link.clone();
        *self.background_chat_next_link.lock().await = next_link.clone();
        self.background_chat_catalog_complete
            .store(next_link.is_none(), Ordering::Release);
        let has_more = next_link.is_some() || self.has_more_cached_chats().await;
        let items = match cached_items {
            Ok(items) => items,
            Err(error) => {
                eprintln!("[chat-catalog] next page cache failed code={}", error.code);
                remote_items
            }
        };
        Ok(ConversationPage { items, has_more })
    }

    /// Follows the same conversation-list cursor as the UI, but persists each
    /// bounded page independently so background message sync can reach chats the
    /// user has not scrolled to yet. This never loads message history.
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn sync_background_chat_catalog_page(&self) -> Result<Option<bool>, AppError> {
        let mut foreground_cursor = self.chat_next_link.lock().await;
        let _catalog = self.background_chat_catalog_sync.lock().await;
        if self
            .background_chat_catalog_complete
            .load(Ordering::Acquire)
        {
            return Ok(None);
        }
        let mut cursor = self.background_chat_next_link.lock().await;
        let current_user_id = self.database.current_user_id().await?.unwrap_or_default();
        self.chat_catalog_page_requests
            .fetch_add(1, Ordering::Relaxed);
        let page = match self
            .remote
            .list_chats(current_user_id.clone(), cursor.clone())
            .await
        {
            Ok(page) => page,
            Err(error) if error.code == "teams_chat_cursor" && cursor.is_some() => {
                *cursor = None;
                self.chat_catalog_page_requests
                    .fetch_add(1, Ordering::Relaxed);
                self.remote.list_chats(current_user_id, None).await?
            }
            Err(error) => return Err(error),
        };
        if let Some(id) = page.display_user_id {
            *self.display_user_id.write().await = Some(id);
        }
        let first_page = cursor.is_none();
        let page_chat_ids = page
            .conversations
            .iter()
            .map(|chat| chat.id.clone())
            .collect::<Vec<_>>();
        let save_operation = crate::startup_trace::next_operation("startup-catalog-save");
        if let Err(error) = self
            .database
            .save_conversations(page.conversations.clone())
            .await
        {
            trace_catalog_write_failure(
                &save_operation,
                "save_conversations",
                &page_chat_ids,
                &error,
            );
            return Err(error);
        }
        let ordering_operation = crate::startup_trace::next_operation("startup-catalog-order");
        if let Err(error) = self
            .database
            .set_catalog_page_order(page_chat_ids.clone(), first_page)
            .await
        {
            trace_catalog_write_failure(
                &ordering_operation,
                "set_catalog_page_order",
                &page_chat_ids,
                &error,
            );
            return Err(error);
        }
        self.advance_local_chat_offset_to_cached_end().await;
        if first_page && foreground_cursor.is_none() {
            *foreground_cursor = page.next_link.clone();
        }
        *cursor = page.next_link;
        let has_more = cursor.is_some();
        self.background_chat_catalog_complete
            .store(!has_more, Ordering::Release);
        Ok(Some(has_more))
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn load_section_chats(
        &self,
        chat_ids: Vec<String>,
        allow_remote: bool,
    ) -> Result<crate::domain::chat_section::SectionChatLoadResult, AppError> {
        if chat_ids.len() > 6
            || chat_ids.iter().any(|id| {
                (!(id.starts_with("19:") && !id.ends_with("@thread.tacv2")) && id != "48:notes")
                    || id.len() > 512
                    || id.chars().any(char::is_control)
            })
        {
            return Err(AppError::new(
                "section_chat_ids_invalid",
                "As conversas da seção são inválidas.",
            ));
        }
        let mut user_id: Option<String> = None;
        let mut chats = Vec::new();
        let mut unresolved_chat_ids = Vec::new();
        for batch in chat_ids.chunks(2) {
            let mut requests = tokio::task::JoinSet::new();
            for id in batch {
                // Teams' self chat is intentionally injected from folder
                // membership by the React client and is not part of the normal
                // catalog. Keep the same rule here, even if an obsolete local
                // hidden-chat record exists for this synthetic row.
                if id == "48:notes" {
                    // This synthetic row has no catalog lastMessagePreview.
                    // Sync its bounded recent page when needed, then project
                    // the local latest message so the sidebar can show the
                    // same preview as an ordinary chat.
                    if allow_remote && let Err(error) = self.sync_chat_if_due(id.clone()).await {
                        eprintln!(
                            "[chat-sections] self-chat preview sync failed code={}",
                            error.code
                        );
                    }
                    let mut self_chat = Conversation {
                        id: id.clone(),
                        title: "⟪i18n:top-bar.microsoftAccount⟫".into(),
                        preview: String::new(),
                        last_message_at: None,
                        last_read_at: None,
                        effective_activity_at: None,
                        catalog_order: None,
                        is_active_meeting: None,
                        chat_type: "oneOnOne".into(),
                        is_unread: None,
                        is_mentioned: false,
                        muted: false,
                        muted_known: false,
                        avatar_members: Vec::new(),
                        has_custom_avatar: false,
                        avatar_photo_metadata_known: false,
                        avatar_photo_ref: None,
                        provider_hidden: None,
                        activity_moves_chat: None,
                        suppress_latest_activity_preview: false,
                    };
                    if let Ok(page) = self.local_latest_page(id.clone()).await
                        && let Some(message) = page.items.last()
                    {
                        self_chat.preview = message.sidebar_preview();
                        self_chat.last_message_at = Some(message.created_at.clone());
                        self_chat.effective_activity_at = Some(message.created_at.clone());
                    }
                    chats.push(self_chat);
                    continue;
                }
                // A section snapshot can reference chats outside the current
                // catalog page, including meetings pinned by the user.
                if self.database.conversation_is_hidden(id.clone()).await? {
                    continue;
                }
                if let Some(cached) = self.database.conversation_by_id(id.clone()).await? {
                    chats.push(cached);
                    continue;
                }
                if !allow_remote {
                    unresolved_chat_ids.push(id.clone());
                    continue;
                }
                let current_user_id = match user_id.as_ref() {
                    Some(user_id) => user_id.clone(),
                    None => {
                        let resolved = self.display_user().await?;
                        user_id = Some(resolved.clone());
                        resolved
                    }
                };
                let remote = self.remote.clone();
                let user_id = current_user_id;
                let id = id.clone();
                requests.spawn(async move {
                    let result = tokio::time::timeout(
                        std::time::Duration::from_secs(8),
                        remote.chat_details(id.clone(), user_id.clone()),
                    )
                    .await;
                    (id, user_id, result)
                });
            }
            while let Some(result) = requests.join_next().await {
                let Ok((id, request_user_id, result)) = result else {
                    continue;
                };
                match result {
                    Ok(Ok(chat)) => {
                        if self.database.conversation_is_hidden(id.clone()).await? {
                            continue;
                        }
                        self.database.save_conversations(vec![chat.clone()]).await?;
                        if chat.provider_hidden != Some(true) {
                            chats.push(chat);
                        }
                    }
                    Ok(Err(error))
                        if matches!(
                            error.code.as_str(),
                            "connection_lost"
                                | "graph_throttled"
                                | "teams_rate_limited"
                                | "timeout"
                        ) =>
                    {
                        tokio::time::sleep(std::time::Duration::from_millis(350)).await;
                        match tokio::time::timeout(
                            std::time::Duration::from_secs(8),
                            self.remote.chat_details(id.clone(), request_user_id),
                        )
                        .await
                        {
                            Ok(Ok(chat)) => {
                                if self.database.conversation_is_hidden(id.clone()).await? {
                                    continue;
                                }
                                self.database.save_conversations(vec![chat.clone()]).await?;
                                if chat.provider_hidden != Some(true) {
                                    chats.push(chat);
                                }
                            }
                            _ => unresolved_chat_ids.push(id),
                        }
                    }
                    Ok(Err(_)) | Err(_) => unresolved_chat_ids.push(id),
                }
            }
        }
        Ok(crate::domain::chat_section::SectionChatLoadResult {
            items: chats,
            unresolved_chat_ids,
        })
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn chat_members(&self, chat_id: String) -> Result<Vec<ChatMember>, AppError> {
        if chat_id.trim().is_empty() || chat_id.len() > 512 || chat_id.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "invalid_chat_id",
                "O identificador da conversa é inválido.",
            ));
        }
        let mut members = self.remote.chat_members(chat_id).await?;
        let current_user_id = self.display_user().await?;
        members.sort_by_key(|member| {
            member
                .user_id
                .as_deref()
                .is_some_and(|id| same_user(id, &current_user_id))
        });
        Ok(members)
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn chat_avatar_members(
        &self,
        chat_id: String,
    ) -> Result<Vec<ConversationParticipant>, AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        let current_user_id = self.display_user().await?;
        if current_user_id.trim().is_empty() {
            return Ok(Vec::new());
        }
        if let Some(cached) = self.database.conversation_by_id(chat_id.clone()).await?
            && !cached.avatar_members.is_empty()
        {
            return Ok(cached.avatar_members.into_iter().take(4).collect());
        }
        let members: Vec<_> = self
            .chat_members(chat_id.clone())
            .await?
            .into_iter()
            .filter_map(|member| {
                let user_id = member.user_id?;
                if same_user(&user_id, &current_user_id) {
                    return None;
                }
                Some(ConversationParticipant {
                    user_id,
                    display_name: member.display_name,
                })
            })
            .take(4)
            .collect();
        if let Some(mut cached) = self.database.conversation_by_id(chat_id).await? {
            if !members.is_empty() {
                cached.avatar_members = members.clone();
                self.database.save_conversations(vec![cached]).await?;
            }
        }
        Ok(members)
    }
}
