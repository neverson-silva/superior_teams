use super::*;

const MAX_REMOTE_OLDER_PAGES_PER_LOAD: usize = 3;

#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
async fn older_page_cancelled(cancelled: &mut Option<tokio::sync::oneshot::Receiver<()>>) {
    if let Some(cancelled) = cancelled {
        let _ = cancelled.await;
    } else {
        std::future::pending::<()>().await;
    }
}

fn older_page_cancelled_error() -> AppError {
    AppError::new(
        "message_page_cancelled",
        "O carregamento do histórico foi cancelado.",
    )
}

async fn trace_chat_sync_write<T, F>(
    chat_id: &str,
    operation_id: &str,
    write_name: &'static str,
    write: F,
) -> Result<T, AppError>
where
    F: std::future::Future<Output = Result<T, AppError>>,
{
    let result = write.await;
    if let Err(error) = &result
        && error.code == "local_store_write_too_large"
        && crate::startup_trace::enabled()
    {
        let fields = format!(
            "chat_id={chat_id:?} write={write_name} code={} {}",
            error.code, error.message
        );
        eprintln!("[chat-sync-write-limit] op={operation_id} {fields}");
        crate::startup_trace::event(
            "chat_sync_write_limit_exceeded",
            crate::startup_trace::generation(),
            operation_id,
            &fields,
        );
    }
    result
}

impl<R: MessageRemote> MessageEngine<R> {
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn maintain_message_cache(&self) -> Result<usize, AppError> {
        self.database.maintain_message_cache().await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn chat_sync_gate(&self, chat_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        Self::chat_operation_gate(&self.chat_sync_locks, chat_id).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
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

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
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
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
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

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn sync_chat_if_due(&self, chat_id: String) -> Result<bool, AppError> {
        self.sync_chat_with_policy(chat_id, false, &|| true)
            .await
            .map(|(_, changed)| changed)
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn sync_chat_if_due_while<F>(
        &self,
        chat_id: String,
        keep_going: F,
    ) -> Result<bool, AppError>
    where
        F: Fn() -> bool + Send + Sync,
    {
        self.sync_chat_with_policy(chat_id, false, &keep_going)
            .await
            .map(|(_, changed)| changed)
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn replay_pending_realtime_message_invalidations(
        &self,
        priority_chat_id: Option<String>,
        keep_going: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<HashSet<String>, AppError> {
        const BATCH_SIZE: usize = 32;
        let replay_started_at = chrono::Utc::now().timestamp_millis();
        let mut changed_chats = HashSet::new();
        while keep_going() {
            let events = self
                .database
                .pending_realtime_message_invalidations(
                    priority_chat_id.clone(),
                    BATCH_SIZE,
                    replay_started_at,
                )
                .await?;
            if events.is_empty() {
                break;
            }
            for event in events {
                if !keep_going() {
                    return Ok(changed_chats);
                }
                let resource = event
                    .inline_resource
                    .as_deref()
                    .and_then(|payload| serde_json::from_str(payload).ok());
                // Older databases also journaled activity-feed notifications.
                // Their separate read model is refreshed by the transport.
                if event.chat_id
                    != crate::application::activity_badge::ACTIVITY_FEED_CONVERSATION_ID
                    && crate::application::realtime_chat_sync::is_chat_message_event(&event.kind)
                {
                    let applied = crate::application::realtime_chat_sync::apply_realtime_event_inline_with_message_id(
                        self,
                        event.chat_id.clone(),
                        &event.kind,
                        event.message_id.as_deref(),
                        resource.as_ref(),
                    )
                    .await;
                    if let Err(error) = applied {
                        if error.code == "section_chat_unavailable" {
                            tracing::warn!(
                                target: "superior_teams::realtime",
                                event = "inbox_replay_dropped",
                                kind = %event.kind,
                                code = %error.code,
                                detail = %error.message,
                                "[teams-realtime] inbox replay dropped kind={} code={} detail={}",
                                event.kind,
                                error.code,
                                error.message,
                            );
                            eprintln!(
                                "[teams-realtime] inbox replay dropped kind={} code={} detail={}",
                                event.kind, error.code, error.message,
                            );
                            self.database
                                .complete_realtime_message_invalidation(
                                    event.chat_id,
                                    event.message_id,
                                    event.kind,
                                    event.received_at,
                                )
                                .await?;
                            continue;
                        }
                        tracing::warn!(
                            target: "superior_teams::realtime",
                            event = "inbox_replay_failed",
                            kind = %event.kind,
                            code = %error.code,
                            detail = %error.message,
                            "[teams-realtime] inbox replay failed kind={} code={} detail={}",
                            event.kind,
                            error.code,
                            error.message,
                        );
                        eprintln!(
                            "[teams-realtime] inbox replay failed kind={} code={} detail={}",
                            event.kind, error.code, error.message,
                        );
                        self.database
                            .defer_realtime_message_invalidation(
                                event.chat_id,
                                event.message_id,
                                event.kind,
                                event.received_at,
                            )
                            .await?;
                        continue;
                    }
                    changed_chats.insert(event.chat_id.clone());
                }
                self.database
                    .complete_realtime_message_invalidation(
                        event.chat_id,
                        event.message_id,
                        event.kind,
                        event.received_at,
                    )
                    .await?;
            }
        }
        Ok(changed_chats)
    }

    /// Upserts a complete message decoded inline from a Trouter push frame
    /// directly into the local database and refreshes the cached latest page with ZERO
    /// extra HTTP requests.
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn apply_inline_message(
        &self,
        mut message: Message,
    ) -> Result<MessagePage, AppError> {
        let chat_id = message.chat_id.clone();
        let current_user_id = self.display_user().await.unwrap_or_default();
        if !current_user_id.is_empty() && message.delivery_state != "system" {
            message.is_mine = message
                .sender_id
                .as_deref()
                .is_some_and(|sender| same_user(sender, &current_user_id));
        }
        let preview = message_preview(&message);
        let is_membership_change = message.is_membership_change_event();
        let activity_at = message.created_at.clone();
        self.database.save_graph_messages(vec![message]).await?;
        if (!preview.is_empty() || is_membership_change)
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

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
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
        let background_permit = if force {
            None
        } else {
            Some(self.background_sync_permits.acquire().await.map_err(|_| {
                AppError::new("message_sync_stopped", "A sincronização foi encerrada.")
            })?)
        };
        let chat_sync_gate = self.chat_sync_gate(&chat_id).await;
        let _chat_sync = if force {
            chat_sync_gate.lock().await
        } else {
            match chat_sync_gate.try_lock() {
                Ok(guard) => guard,
                Err(_) => {
                    self.duplicate_sync_skips.fetch_add(1, Ordering::Relaxed);
                    drop(background_permit);
                    return Ok((self.local_latest_page(chat_id).await?, false));
                }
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
        let trace_operation = crate::startup_trace::next_operation("chat-sync-write");
        let result = async {
            let current_user_id = self.display_user().await?;
            let mut changed = false;
            let previous_latest = self
                .database
                .latest_messages_for_projection(chat_id.clone(), 1)
                .await?
                .items
                .pop();
            let saved_catchup = self
                .database
                .recent_message_catchup_checkpoint(chat_id.clone())
                .await?;

            // Keep warmup and scroll pagination on the same bounded ChatSvc
            // history contract, with one cursor format and no Graph fallback.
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
            trace_chat_sync_write(
                &chat_id,
                &trace_operation,
                "save_recent_chat_message_page",
                self.database.save_recent_chat_message_page(
                    chat_id.clone(),
                    messages.clone(),
                    next_link.clone(),
                ),
            )
            .await?;
            let mut reached_previous = page_reaches_message(&messages, previous_latest.as_ref());
            let mut catchup_target = saved_catchup
                .as_ref()
                .map(|checkpoint| checkpoint.target.clone())
                .or_else(|| {
                    previous_latest.as_ref().map(|message| MessageWindowCursor {
                        id: message.id.clone(),
                        created_at: message.created_at.clone(),
                    })
                });
            let mut reached_catchup_target = catchup_target
                .as_ref()
                .is_none_or(|target| page_reaches_cursor(&messages, target));
            if reached_catchup_target {
                if saved_catchup.is_some() {
                    trace_chat_sync_write(
                        &chat_id,
                        &trace_operation,
                        "clear_recent_message_catchup_checkpoint",
                        self.database
                            .save_recent_message_catchup_checkpoint(chat_id.clone(), None),
                    )
                    .await?;
                }
                catchup_target = None;
            } else if let Some(checkpoint) = saved_catchup.as_ref() {
                next_link = Some(checkpoint.next_link.clone());
            }
            if let (Some(target), Some(cursor)) = (catchup_target.as_ref(), next_link.as_ref()) {
                trace_chat_sync_write(
                    &chat_id,
                    &trace_operation,
                    "save_recent_message_catchup_checkpoint",
                    self.database.save_recent_message_catchup_checkpoint(
                        chat_id.clone(),
                        Some(RecentMessageCatchupCheckpoint {
                            next_link: cursor.clone(),
                            target: target.clone(),
                        }),
                    ),
                )
                .await?;
            }

            // Follow older cursors until the newest visible window is full and
            // the previous local row is reconciled. If a bounded pass ends
            // earlier, persist its cursor so a later pass resumes this catch-up.
            for _ in 0..MAX_RECENT_CATCHUP_PAGES {
                if !keep_going() {
                    break;
                }
                if next_link.is_none()
                    || (reached_previous
                        && recent_message_count >= PAGE_SIZE
                        && reached_catchup_target)
                {
                    break;
                }
                let Some(cursor) = next_link.take() else {
                    break;
                };
                let request_cursor = cursor.clone();
                self.remote_page_requests.fetch_add(1, Ordering::Relaxed);
                let mut older = self
                    .remote
                    .older_messages(cursor, chat_id.clone(), current_user_id.clone())
                    .await?;
                let older_messages = older.messages;
                next_link = older.next_link.take();
                if older_messages.is_empty() {
                    if let (Some(target), Some(cursor)) =
                        (catchup_target.as_ref(), next_link.as_ref())
                    {
                        trace_chat_sync_write(
                            &chat_id,
                            &trace_operation,
                            "save_recent_message_catchup_checkpoint_after_empty_page",
                            self.database.save_recent_message_catchup_checkpoint(
                                chat_id.clone(),
                                Some(RecentMessageCatchupCheckpoint {
                                    next_link: cursor.clone(),
                                    target: target.clone(),
                                }),
                            ),
                        )
                        .await?;
                    } else if catchup_target.is_some() {
                        trace_chat_sync_write(
                            &chat_id,
                            &trace_operation,
                            "clear_recent_message_catchup_checkpoint_after_empty_page",
                            self.database
                                .save_recent_message_catchup_checkpoint(chat_id.clone(), None),
                        )
                        .await?;
                    }
                    break;
                }
                let page_reaches_previous =
                    page_reaches_message(&older_messages, previous_latest.as_ref());
                let page_reaches_catchup_target = catchup_target
                    .as_ref()
                    .is_some_and(|target| page_reaches_cursor(&older_messages, target));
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
                trace_chat_sync_write(
                    &chat_id,
                    &trace_operation,
                    "save_older_chat_message_page",
                    self.database.save_older_chat_message_page(
                        chat_id.clone(),
                        request_cursor,
                        older_messages,
                        next_link.clone(),
                    ),
                )
                .await?;
                reached_previous |= page_reaches_previous;
                if page_reaches_catchup_target {
                    trace_chat_sync_write(
                        &chat_id,
                        &trace_operation,
                        "clear_recent_message_catchup_checkpoint_after_older_page",
                        self.database
                            .save_recent_message_catchup_checkpoint(chat_id.clone(), None),
                    )
                    .await?;
                    catchup_target = None;
                    reached_catchup_target = true;
                } else if let (Some(target), Some(cursor)) =
                    (catchup_target.as_ref(), next_link.as_ref())
                {
                    trace_chat_sync_write(
                        &chat_id,
                        &trace_operation,
                        "save_recent_message_catchup_checkpoint_after_older_page",
                        self.database.save_recent_message_catchup_checkpoint(
                            chat_id.clone(),
                            Some(RecentMessageCatchupCheckpoint {
                                next_link: cursor.clone(),
                                target: target.clone(),
                            }),
                        ),
                    )
                    .await?;
                } else if catchup_target.is_some() {
                    trace_chat_sync_write(
                        &chat_id,
                        &trace_operation,
                        "clear_recent_message_catchup_checkpoint_after_catchup",
                        self.database
                            .save_recent_message_catchup_checkpoint(chat_id.clone(), None),
                    )
                    .await?;
                    catchup_target = None;
                    reached_catchup_target = true;
                }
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
                    &trace_operation,
                )
                .await?;
            if let Some(message) = latest.items.last() {
                let preview = message_preview(message);
                if !preview.trim().is_empty() || message.is_membership_change_event() {
                    trace_chat_sync_write(
                        &chat_id,
                        &trace_operation,
                        "update_conversation_preview",
                        self.database.update_conversation_preview(
                            chat_id.clone(),
                            preview,
                            message.created_at.clone(),
                        ),
                    )
                    .await?;
                }
            }
            Ok((latest, changed))
        }
        .await;
        result
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    async fn reconcile_direct_chat_identity(
        &self,
        chat_id: &str,
        current_user_id: &str,
        messages: &[Message],
        trace_operation: &str,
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

        let placeholder_title = conversation
            .title
            .trim()
            .eq_ignore_ascii_case("Chat individual")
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
            trace_chat_sync_write(
                chat_id,
                trace_operation,
                "save_conversations_direct_chat_identity",
                self.database.save_conversations(vec![conversation]),
            )
            .await?;
        }
        Ok(changed)
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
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

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(super) async fn local_latest_page(&self, chat_id: String) -> Result<MessagePage, AppError> {
        let mut latest = self.database.latest_messages(chat_id, PAGE_SIZE).await?;
        classify_messages(&mut latest, &self.display_user().await?);
        self.cache_messages(&latest.items);
        Ok(latest)
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn sync_chat_message_ids(&self, chat_id: String) -> Result<MessageIdPage, AppError> {
        Ok(id_page(self.sync_chat(chat_id).await?))
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn load_older(
        &self,
        chat_id: String,
        before_created_at: String,
        before_id: String,
    ) -> Result<MessagePage, AppError> {
        self.load_older_with_policy(chat_id, before_created_at, before_id, None)
            .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn load_older_for_timeline(
        &self,
        chat_id: String,
        before_created_at: String,
        before_id: String,
        cancelled: tokio::sync::oneshot::Receiver<()>,
    ) -> Result<MessagePage, AppError> {
        self.load_older_with_policy(chat_id, before_created_at, before_id, Some(cancelled))
            .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    async fn load_older_with_policy(
        &self,
        chat_id: String,
        before_created_at: String,
        before_id: String,
        mut cancelled: Option<tokio::sync::oneshot::Receiver<()>>,
    ) -> Result<MessagePage, AppError> {
        let started = std::time::Instant::now();
        let interactive = cancelled.is_some();
        // Local history must not queue behind a network catch-up or realtime write.
        // Check eviction boundaries before exposing a cached page, so its cursor
        // cannot skip an interval that still needs remote refill.
        if interactive {
            let mut local = tokio::select! {
                biased;
                _ = older_page_cancelled(&mut cancelled) => return Err(older_page_cancelled_error()),
                page = self.database.messages_before_for_projection(
                    chat_id.clone(), before_created_at.clone(), before_id.clone(), PAGE_SIZE,
                ) => page?,
            };
            if let Some(gap) = self
                .database
                .evicted_message_page_between(
                    chat_id.clone(),
                    before_created_at.clone(),
                    before_id.clone(),
                )
                .await?
            {
                local.items.retain(|message| gap.is_before(message));
            }
            if crate::startup_trace::enabled() {
                crate::startup_trace::event(
                    "history.local_page_checked",
                    crate::startup_trace::generation(),
                    "message-timeline",
                    &format!(
                        "rows={} has_more={} elapsed_us={}",
                        local.items.len(),
                        local.has_more_older,
                        started.elapsed().as_micros(),
                    ),
                );
            }
            if !local.items.is_empty() || !local.has_more_older {
                classify_messages(&mut local, &self.display_user().await?);
                self.cache_messages(&local.items);
                return Ok(local);
            }
        }
        // Serialize remote cursor advancement and commits. Re-read after the
        // lock because another sync may have filled this interval while waiting.
        let sync_lock_wait_started = std::time::Instant::now();
        if interactive && crate::startup_trace::enabled() {
            crate::startup_trace::event(
                "history.remote_sync_lock_wait",
                crate::startup_trace::generation(),
                "message-timeline",
                "waiting=true",
            );
        }
        let _sync = tokio::select! {
            biased;
            _ = older_page_cancelled(&mut cancelled) => return Err(older_page_cancelled_error()),
            guard = self.history_sync.lock() => guard,
        };
        if interactive && crate::startup_trace::enabled() {
            crate::startup_trace::event(
                "history.remote_sync_lock_acquired",
                crate::startup_trace::generation(),
                "message-timeline",
                &format!("wait_us={}", sync_lock_wait_started.elapsed().as_micros()),
            );
        }
        let mut page = self
            .database
            .messages_before(
                chat_id.clone(),
                before_created_at.clone(),
                before_id.clone(),
                PAGE_SIZE,
            )
            .await?;
        let current_user_id = self.display_user().await?;
        let mut remote_permit = None;
        // A stale provider cursor can initially return a page that does not
        // overlap the timeline anchor. Keep advancing, within a strict bound,
        // until the viewport gets older rows or the provider is exhausted.
        let remote_page_limit = MAX_REMOTE_OLDER_PAGES_PER_LOAD;
        for attempt in 0..=remote_page_limit {
            if !page.has_more_older || (!interactive && page.items.len() >= PAGE_SIZE) {
                break;
            }
            let evicted = self
                .database
                .evicted_message_page_between(
                    chat_id.clone(),
                    before_created_at.clone(),
                    before_id.clone(),
                )
                .await?;
            if interactive {
                // Keep the contiguous cached portion nearest the viewport.
                // Returning rows past an eviction would move the UI's cursor
                // below the gap and leave those messages unreachable.
                if let Some(gap) = &evicted {
                    page.items.retain(|message| gap.is_before(message));
                }
                if !page.items.is_empty() {
                    break;
                }
            }
            if attempt == remote_page_limit {
                break;
            }
            // History requests already run one at a time under history_sync.
            // Give the timeline that slot even during a head/catch-up sync.
            if !interactive && remote_permit.is_none() {
                remote_permit = Some(self.sync_permits.acquire().await.map_err(|_| {
                    AppError::new("message_sync_stopped", "A sincronização foi encerrada.")
                })?);
            }
            let request_cursor = if let Some(evicted) = &evicted {
                evicted.request_cursor.clone()
            } else {
                let Some(cursor) = self.database.get_older_next_link(chat_id.clone()).await? else {
                    if interactive && crate::startup_trace::enabled() {
                        crate::startup_trace::event(
                            "history.remote_cursor_missing",
                            crate::startup_trace::generation(),
                            "message-timeline",
                            "cursor_available=false",
                        );
                    }
                    break;
                };
                Some(cursor)
            };
            let request_head = evicted
                .as_ref()
                .is_some_and(|page| page.page_kind == "head");
            let request = match request_cursor.as_ref() {
                Some(cursor) if !request_head => self.remote.older_messages(
                    cursor.clone(),
                    chat_id.clone(),
                    current_user_id.clone(),
                ),
                _ => self
                    .remote
                    .latest_messages(chat_id.clone(), current_user_id.clone()),
            };
            let remote_started = std::time::Instant::now();
            if interactive && crate::startup_trace::enabled() {
                crate::startup_trace::event(
                    "history.remote_request_started",
                    crate::startup_trace::generation(),
                    "message-timeline",
                    &format!("route={}", if request_head { "latest" } else { "older" }),
                );
            }
            // Finish committing a fetched page even if the user switches chats.
            // Only the network wait is interrupted so cache writes stay consistent.
            let remote = tokio::select! {
                biased;
                _ = older_page_cancelled(&mut cancelled) => return Err(older_page_cancelled_error()),
                result = crate::dev_profiling::in_span("history.remote_page", request) => result?,
            };
            let fetched = remote.messages.len();
            let next_link = remote
                .next_link
                .filter(|next| Some(next) != request_cursor.as_ref());
            if interactive && crate::startup_trace::enabled() {
                crate::startup_trace::event(
                    "history.remote_response_received",
                    crate::startup_trace::generation(),
                    "message-timeline",
                    &format!(
                        "rows={} has_next={} elapsed_us={}",
                        fetched,
                        next_link.is_some(),
                        remote_started.elapsed().as_micros(),
                    ),
                );
            }
            if let Some(evicted) = evicted {
                self.database
                    .save_refilled_chat_message_page(
                        chat_id.clone(),
                        request_cursor,
                        evicted.page_kind,
                        remote.messages,
                        next_link,
                    )
                    .await?;
            } else if let Some(request_cursor) = request_cursor {
                self.database
                    .save_older_chat_message_page(
                        chat_id.clone(),
                        request_cursor,
                        remote.messages,
                        next_link,
                    )
                    .await?;
            }
            page = self
                .database
                .messages_before(
                    chat_id.clone(),
                    before_created_at.clone(),
                    before_id.clone(),
                    PAGE_SIZE,
                )
                .await?;
            if fetched == 0 && !interactive {
                break;
            }
        }
        classify_messages(&mut page, &current_user_id);
        self.cache_messages(&page.items);
        Ok(page)
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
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

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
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

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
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
