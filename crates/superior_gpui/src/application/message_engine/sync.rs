use super::*;

impl<R: MessageRemote> MessageEngine<R> {
    pub(super) async fn chat_sync_gate(&self, chat_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        Self::chat_operation_gate(&self.chat_sync_locks, chat_id).await
    }

    pub(super) async fn chat_operation_gate(
        locks: &ChatOperationLocks,
        chat_id: &str,
    ) -> Arc<tokio::sync::Mutex<()>> {
        let mut gates = locks.lock().await;
        gates.retain(|_, gate| gate.strong_count() > 0);
        if let Some(gate) = gates.get(chat_id).and_then(Weak::upgrade) {
            return gate;
        }
        let gate = Arc::new(tokio::sync::Mutex::new(()));
        gates.insert(chat_id.to_owned(), Arc::downgrade(&gate));
        gate
    }

    pub async fn sync_chat(&self, chat_id: String) -> Result<MessagePage, AppError> {
        self.sync_chat_with_policy(chat_id, true, &|| true)
            .await
            .map(|(page, _)| page)
    }

    /// Força a reconciliação como `sync_chat`, mas abandona as páginas
    /// restantes de catch-up assim que `keep_going` devolver `false`.
    /// Trocar rapidamente de conversa cancela o trabalho remoto e as escritas
    /// das conversas que já perderam a seleção, em vez de enfileirar dezenas
    /// de transações atrás da leitura interativa atual.
    pub async fn sync_chat_while<F>(
        &self,
        chat_id: String,
        keep_going: F,
    ) -> Result<MessagePage, AppError>
    where
        F: Fn() -> bool + Send + Sync,
    {
        self.sync_chat_with_policy(chat_id, true, &keep_going)
            .await
            .map(|(page, _)| page)
    }

    pub async fn sync_chat_if_due(&self, chat_id: String) -> Result<bool, AppError> {
        self.sync_chat_with_policy(chat_id, false, &|| true)
            .await
            .map(|(_, changed)| changed)
    }

    /// Upserts a complete message decoded inline from a Trouter push frame
    /// directly into Turso and refreshes the cached latest page with ZERO
    /// extra HTTP requests.
    pub async fn apply_inline_message(&self, mut message: Message) -> Result<MessagePage, AppError> {
        let chat_id = message.chat_id.clone();
        let current_user_id = self.display_user().await.unwrap_or_default();
        if !current_user_id.is_empty() && message.delivery_state != "system" {
            message.is_mine = message
                .sender_id
                .as_deref()
                .is_some_and(|sender| same_user(sender, &current_user_id));
        }
        let preview = message_preview(&message);
        let activity_at = message.created_at.clone();
        self.database.save_graph_messages(vec![message]).await?;
        if !preview.is_empty()
            && let Some(mut chat) = self.database.conversation_by_id(chat_id.clone()).await?
        {
            let should_advance = chat
                .last_message_at
                .as_deref()
                .is_none_or(|prev| activity_at.as_str() >= prev);
            if should_advance {
                chat.preview = preview;
                chat.last_message_at = Some(activity_at.clone());
                chat.effective_activity_at = Some(activity_at);
                let _ = self.database.save_conversations(vec![chat]).await;
            }
        }
        self.local_latest_page(chat_id).await
    }

    pub(super) async fn sync_chat_with_policy(
        &self,
        chat_id: String,
        force: bool,
        keep_going: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<(MessagePage, bool), AppError> {
        if !force
            && let Some(page) = self
                .fresh_local_page_without_generic_member_events(chat_id.clone())
                .await?
        {
            self.fresh_sync_skips.fetch_add(1, Ordering::Relaxed);
            return Ok((page, false));
        }
        let chat_sync_gate = self.chat_sync_gate(&chat_id).await;
        let _chat_sync = match chat_sync_gate.try_lock() {
            Ok(guard) => guard,
            Err(_) => {
                self.duplicate_sync_skips.fetch_add(1, Ordering::Relaxed);
                chat_sync_gate.lock().await
            }
        };
        if !force
            && let Some(page) = self
                .fresh_local_page_without_generic_member_events(chat_id.clone())
                .await?
        {
            self.fresh_sync_skips.fetch_add(1, Ordering::Relaxed);
            return Ok((page, false));
        }
        let _permit =
            self.sync_permits.acquire().await.map_err(|_| {
                AppError::new("message_sync_stopped", "A sincronização foi encerrada.")
            })?;
        let result = async {
            let current_user_id = self.display_user().await?;
            let mut changed = false;
            let previous_latest = self
                .database
                .latest_messages(chat_id.clone(), 1)
                .await?
                .items
                .pop();

            // Keep sync on the same bounded ChatSvc history contract used by
            // scroll pagination. Graph's Chat.Read is not required to open a
            // chat or keep its newest page current.
            self.remote_page_requests.fetch_add(1, Ordering::Relaxed);
            let mut page = self
                .remote
                .latest_messages(chat_id.clone(), current_user_id.clone())
                .await?;
            let mut next_link = page.next_link.take();
            let mut messages = page.messages;
            classify_message_records(&mut messages, &current_user_id);
            changed |= !messages.is_empty();
            // Some chats return a sparse newest page (for example, a single
            // deleted message) together with a valid backward cursor. Treat
            // that cursor as part of the recent-page load: opening the chat
            // must not leave a one-row history that cannot scroll to trigger
            // pagination.
            let mut recent_message_ids = messages
                .iter()
                .map(|message| message.id.clone())
                .collect::<HashSet<_>>();
            let mut recent_message_count = recent_message_ids.len();
            self.cache_messages(&messages);
            self.database
                .save_recent_chat_message_page(chat_id.clone(), messages.clone(), next_link.clone())
                .await?;
            let mut reached_previous = page_reaches_message(&messages, previous_latest.as_ref());

            // Follow older cursors until the newest visible window is full and
            // the locally known latest row is reconciled. Each page is
            // committed to the local database before the next request.
            for _ in 0..MAX_RECENT_CATCHUP_PAGES {
                if !keep_going() {
                    break;
                }
                if next_link.is_none() || (reached_previous && recent_message_count >= PAGE_SIZE) {
                    break;
                }
                let Some(cursor) = next_link.take() else {
                    break;
                };
                self.remote_page_requests.fetch_add(1, Ordering::Relaxed);
                let mut older = self
                    .remote
                    .older_messages(cursor, chat_id.clone(), current_user_id.clone())
                    .await?;
                let older_messages = older.messages;
                next_link = older.next_link.take();
                if older_messages.is_empty() {
                    break;
                }
                let page_reaches_previous =
                    page_reaches_message(&older_messages, previous_latest.as_ref());
                let mut older_messages = older_messages;
                classify_message_records(&mut older_messages, &current_user_id);
                changed |= !older_messages.is_empty();
                // Remote pages may overlap at their cursor boundary. Count
                // distinct IDs so duplicates cannot make a sparse local
                // history appear to have a complete recent window.
                recent_message_count = recent_message_count.saturating_add(
                    older_messages
                        .iter()
                        .filter(|message| recent_message_ids.insert(message.id.clone()))
                        .count(),
                );
                self.cache_messages(&older_messages);
                self.database
                    .save_older_chat_message_page(
                        chat_id.clone(),
                        older_messages,
                        next_link.clone(),
                    )
                    .await?;
                reached_previous |= page_reaches_previous;
            }
            let mut latest = self
                .database
                .latest_messages(chat_id.clone(), PAGE_SIZE)
                .await?;
            classify_messages(&mut latest, &current_user_id);
            self.cache_messages(&latest.items);
            changed |= self
                .reconcile_direct_chat_identity(
                    &chat_id,
                    &current_user_id,
                    &latest.items,
                )
                .await?;
            if let Some(message) = latest.items.last() {
                let preview = message_preview(message);
                if !preview.trim().is_empty() {
                    self.database
                        .update_conversation_preview(
                            chat_id.clone(),
                            preview,
                            message.created_at.clone(),
                        )
                        .await?;
                }
            }
            Ok((latest, changed))
        }
        .await;
        result
    }

    async fn reconcile_direct_chat_identity(
        &self,
        chat_id: &str,
        current_user_id: &str,
        messages: &[Message],
    ) -> Result<bool, AppError> {
        let Some(mut conversation) = self.database.conversation_by_id(chat_id.to_owned()).await?
        else {
            return Ok(false);
        };
        if conversation.chat_type != "oneOnOne" {
            return Ok(false);
        }
        let Some(message) = messages
            .iter()
            .filter(|message| {
                !message.is_mine
                    && !message
                        .sender_id
                        .as_deref()
                        .is_some_and(|sender| same_user(sender, current_user_id))
                    && !message.sender_name.trim().is_empty()
                    && !message.sender_name.eq_ignore_ascii_case("Microsoft Teams")
            })
            .max_by(|left, right| left.created_at.cmp(&right.created_at))
        else {
            return Ok(false);
        };

        let placeholder_title = conversation.title.trim().eq_ignore_ascii_case("Chat individual")
            || conversation.title.contains("⟪i18n:chat-list.directChat⟫");
        let mut changed = false;
        if placeholder_title {
            conversation.title.clone_from(&message.sender_name);
            changed = true;
        }
        if let Some(sender_id) = message
            .sender_id
            .as_deref()
            .filter(|sender| !same_user(sender, current_user_id))
        {
            if let Some(peer) = conversation.avatar_members.first_mut() {
                if same_user(&peer.user_id, sender_id) {
                    if peer.display_name.as_deref() != Some(message.sender_name.as_str()) {
                        peer.display_name = Some(message.sender_name.clone());
                        changed = true;
                    }
                } else if peer.display_name.as_deref().is_none_or(str::is_empty)
                    || placeholder_title
                {
                    peer.user_id = sender_id.to_owned();
                    peer.display_name = Some(message.sender_name.clone());
                    changed = true;
                }
            } else {
                conversation
                    .avatar_members
                    .push(crate::domain::message::ConversationParticipant {
                        user_id: sender_id.to_owned(),
                        display_name: Some(message.sender_name.clone()),
                    });
                changed = true;
            }
        }
        if changed {
            self.database.save_conversations(vec![conversation]).await?;
        }
        Ok(changed)
    }

    pub(super) async fn fresh_local_page_without_generic_member_events(
        &self,
        chat_id: String,
    ) -> Result<Option<MessagePage>, AppError> {
        if !self
            .database
            .chat_sync_is_recent(chat_id.clone(), 120)
            .await?
        {
            return Ok(None);
        }
        let page = self.local_latest_page(chat_id).await?;
        if page.items.iter().any(has_generic_member_event_target) {
            return Ok(None);
        }
        if page.items.iter().any(|message| {
            message
                .content
                .needs_card_attachment_recovery(&message.body)
        }) {
            return Ok(None);
        }
        Ok(Some(page))
    }

    pub(super) async fn local_latest_page(&self, chat_id: String) -> Result<MessagePage, AppError> {
        let mut latest = self.database.latest_messages(chat_id, PAGE_SIZE).await?;
        classify_messages(&mut latest, &self.display_user().await?);
        if let Some(message) = latest.items.last() {
            let preview = message_preview(message);
            if !preview.trim().is_empty() {
                self.database
                    .update_conversation_preview(
                        message.chat_id.clone(),
                        preview,
                        message.created_at.clone(),
                    )
                    .await?;
            }
        }
        self.cache_messages(&latest.items);
        Ok(latest)
    }

    pub async fn sync_chat_message_ids(&self, chat_id: String) -> Result<MessageIdPage, AppError> {
        Ok(id_page(self.sync_chat(chat_id).await?))
    }

    pub async fn load_older(
        &self,
        chat_id: String,
        before_created_at: String,
        before_id: String,
    ) -> Result<MessagePage, AppError> {
        let _sync = self.history_sync.lock().await;
        let mut page = self
            .database
            .messages_before(
                chat_id.clone(),
                before_created_at.clone(),
                before_id.clone(),
                PAGE_SIZE,
            )
            .await?;
        if page.items.len() < PAGE_SIZE {
            if self
                .database
                .get_older_next_link(chat_id.clone())
                .await?
                .is_some()
            {
                let current_user_id = self.display_user().await?;
                if let Some(next_link) = self.database.get_older_next_link(chat_id.clone()).await? {
                    let remote = self
                        .remote
                        .older_messages(next_link, chat_id.clone(), current_user_id)
                        .await?;
                    self.database
                        .save_older_chat_message_page(
                            chat_id.clone(),
                            remote.messages,
                            remote.next_link,
                        )
                        .await?;
                    page = self
                        .database
                        .messages_before(chat_id, before_created_at, before_id, PAGE_SIZE)
                        .await?;
                }
            }
        }
        classify_messages(&mut page, &self.display_user().await?);
        self.cache_messages(&page.items);
        Ok(page)
    }

    pub async fn load_newer(
        &self,
        chat_id: String,
        after_created_at: String,
        after_id: String,
    ) -> Result<(MessagePage, bool), AppError> {
        if after_created_at.is_empty() || after_id.is_empty() {
            return Err(AppError::new(
                "message_window_invalid",
                "O cursor das mensagens recentes é inválido.",
            ));
        }
        let (items, has_more_newer) = self
            .database
            .messages_after(chat_id, after_created_at, after_id, PAGE_SIZE)
            .await?;
        let mut page = MessagePage {
            items,
            has_more_older: false,
        };
        classify_messages(&mut page, &self.display_user().await?);
        self.cache_messages(&page.items);
        Ok((page, has_more_newer))
    }

    pub async fn load_older_message_ids(
        &self,
        chat_id: String,
        before_created_at: String,
        before_id: String,
    ) -> Result<MessageIdPage, AppError> {
        Ok(id_page(
            self.load_older(chat_id, before_created_at, before_id)
                .await?,
        ))
    }

    pub async fn load_newer_message_ids(
        &self,
        chat_id: String,
        after_created_at: String,
        after_id: String,
    ) -> Result<MessageIdPage, AppError> {
        if after_created_at.is_empty() || after_id.is_empty() {
            return Err(AppError::new(
                "message_window_invalid",
                "O cursor das mensagens recentes é inválido.",
            ));
        }
        let (items, has_more_newer) = self
            .database
            .messages_after(chat_id.clone(), after_created_at, after_id, PAGE_SIZE)
            .await?;
        let mut page = MessagePage {
            items,
            has_more_older: false,
        };
        classify_messages(&mut page, &self.display_user().await?);
        self.cache_messages(&page.items);
        Ok(MessageIdPage {
            items: page
                .items
                .into_iter()
                .map(|message| MessageWindowCursor {
                    id: message.id,
                    created_at: message.created_at,
                })
                .collect(),
            has_more_older: false,
            has_more_newer,
        })
    }
}
