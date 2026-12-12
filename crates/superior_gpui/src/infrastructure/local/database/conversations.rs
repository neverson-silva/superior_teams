use super::*;

const ACTIVITY_FEED_SNAPSHOT_KEY: &str = "activity_feed_snapshot_v1";

impl Database {
    pub async fn unread_non_muted_chat_count(&self) -> Result<usize, AppError> {
        self.run_named("unread_non_muted_chat_count", |connection| {
            let count = connection.query_row(
                "SELECT COUNT(*)
                 FROM conversations c
                 WHERE c.id <> '48:notifications'
                   AND c.is_hidden=0
                   AND c.is_hidden_by_provider=0
                   AND c.chat_type NOT IN ('channel','pending')
                   AND COALESCE(c.is_unread,0) != 0
                   AND COALESCE(
                         (SELECT preference.is_muted
                          FROM conversation_preferences preference
                          WHERE preference.chat_id=c.id),
                         0
                       ) = 0",
                (),
                |row| row.get::<_, i64>(0),
            )?;
            Ok(count.max(0) as usize)
        })
        .await
    }

    pub async fn cached_activity_feed_snapshot(
        &self,
    ) -> Result<crate::application::activity_badge::ActivityFeedSnapshot, AppError> {
        self.run_named("cached_activity_feed_snapshot", |connection| {
            let raw: Option<String> = connection
                .query_row(
                    "SELECT value FROM app_metadata WHERE key=?1",
                    [ACTIVITY_FEED_SNAPSHOT_KEY],
                    |row| row.get(0),
                )
                .optional()?;
            Ok(raw
                .and_then(|value| serde_json::from_str(&value).ok())
                .unwrap_or_default())
        })
        .await
    }

    pub async fn save_activity_feed_snapshot(
        &self,
        snapshot: crate::application::activity_badge::ActivityFeedSnapshot,
    ) -> Result<(), AppError> {
        let encoded = serde_json::to_string(&snapshot)
            .map_err(|error| AppError::new("activity_cache_encode", error.to_string()))?;
        self.run_named("save_activity_feed_snapshot", move |connection| {
            connection.execute(
                "INSERT INTO app_metadata(key,value) VALUES(?1,?2)
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [ACTIVITY_FEED_SNAPSHOT_KEY, encoded.as_str()],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn set_conversation_muted(
        &self,
        chat_id: String,
        muted: bool,
    ) -> Result<(), AppError> {
        if chat_id.trim().is_empty() || chat_id.len() > 512 || chat_id.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "chat_mute_invalid",
                "O identificador da conversa está inválido.",
            ));
        }
        self.run(move |connection| {
            connection.execute(
                "INSERT INTO conversation_preferences(chat_id,is_muted) VALUES(?1,?2)
                 ON CONFLICT(chat_id) DO UPDATE SET is_muted=excluded.is_muted",
                params![chat_id, i64::from(muted)],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn count_visible_conversations(&self) -> Result<usize, AppError> {
        self.run(|connection| {
            let count = connection.query_row(
                "SELECT COUNT(*) FROM conversations
                 WHERE is_hidden=0 AND is_hidden_by_provider=0 AND chat_type NOT IN ('channel','pending')",
                (),
                |row| row.get::<_, i64>(0),
            )?;
            Ok(count.max(0) as usize)
        })
        .await
    }

    /// Aggregate-only startup diagnostics; no chat identifiers or content leave SQLite.
    pub async fn conversation_inventory_counts(
        &self,
    ) -> Result<(usize, usize, usize, usize, usize), AppError> {
        self.run(|connection| {
            connection.query_row(
                "SELECT COUNT(*),
                        SUM(CASE WHEN is_hidden=0 AND is_hidden_by_provider=0 AND chat_type NOT IN ('channel','pending') THEN 1 ELSE 0 END),
                        SUM(CASE WHEN is_hidden!=0 OR is_hidden_by_provider!=0 THEN 1 ELSE 0 END),
                        SUM(CASE WHEN lower(trim(chat_type))='meeting' AND lower(substr(id,1,11))='19:meeting_' THEN 1 ELSE 0 END),
                        SUM(CASE WHEN lower(trim(chat_type))='meeting' AND lower(substr(id,1,11))!='19:meeting_' THEN 1 ELSE 0 END)
                 FROM conversations",
                (),
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?.max(0) as usize,
                        row.get::<_, i64>(1)?.max(0) as usize,
                        row.get::<_, i64>(2)?.max(0) as usize,
                        row.get::<_, i64>(3)?.max(0) as usize,
                        row.get::<_, i64>(4)?.max(0) as usize,
                    ))
                },
            )
            .map_err(Into::into)
        })
        .await
    }

    pub async fn list_conversations_page(
        &self,
        offset: usize,
        limit: usize,
    ) -> Result<ConversationPage, AppError> {
        self.run_named("list_conversations_page", move |connection| {
            let limit = limit.clamp(1, 100) as i64;
            let offset = offset.min(i64::MAX as usize) as i64;
            let sql = conversation_select_sql(
                "WHERE c.is_hidden=0 AND c.is_hidden_by_provider=0 AND c.chat_type NOT IN ('channel','pending')
                 ORDER BY (c.sidebar_activity_at IS NULL),c.sidebar_activity_at DESC,
                          (c.catalog_order IS NULL),c.catalog_order,c.id
                 LIMIT ?1 OFFSET ?2",
            );
            let mut statement = connection.prepare(&sql)?;
            let mut rows = statement
                .query_map(params![limit + 1, offset], conversation_from_row)?
                .collect::<Result<Vec<_>, _>>()?;
            let has_more = rows.len() as i64 > limit;
            if has_more {
                rows.pop();
            }
            for conversation in &mut rows {
                merge_conversation_preview(connection, conversation)?;
            }
            Ok(ConversationPage {
                items: rows,
                has_more,
            })
        })
        .await
    }

    pub async fn list_cached_meeting_conversations_page(
        &self,
        offset: usize,
        limit: usize,
    ) -> Result<ConversationPage, AppError> {
        self.run(move |connection| {
            let limit = limit.clamp(1, 100) as i64;
            let offset = offset.min(i64::MAX as usize) as i64;
            let sql = conversation_select_sql(
                "WHERE c.is_hidden=0 AND c.is_hidden_by_provider=0 AND c.chat_type='meeting'
                 ORDER BY (c.sidebar_activity_at IS NULL),c.sidebar_activity_at DESC,
                          (c.catalog_order IS NULL),c.catalog_order,c.id
                 LIMIT ?1 OFFSET ?2",
            );
            let mut statement = connection.prepare(&sql)?;
            let mut rows = statement
                .query_map(params![limit + 1, offset], conversation_from_row)?
                .collect::<Result<Vec<_>, _>>()?;
            let has_more = rows.len() as i64 > limit;
            if has_more {
                rows.pop();
            }
            for conversation in &mut rows {
                merge_conversation_preview(connection, conversation)?;
            }
            Ok(ConversationPage {
                items: rows,
                has_more,
            })
        })
        .await
    }

    pub async fn list_reconciled_conversations(&self) -> Result<Vec<Conversation>, AppError> {
        self.run_named("list_reconciled_conversations", |connection| {
            // The first catalog page moves older ranks above this threshold.
            let sql = conversation_select_sql(
                "WHERE c.is_hidden=0 AND c.is_hidden_by_provider=0
                   AND c.chat_type NOT IN ('channel','pending') AND c.catalog_order < 1000000
                 ORDER BY c.sidebar_activity_at DESC,c.catalog_order,c.id",
            );
            let mut statement = connection.prepare(&sql)?;
            let rows = statement.query_map((), conversation_from_row)?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .await
    }

    /// Returns only the next small reconciliation batch. The background
    /// sweep rotates by id, so it does not need to materialize every chat id
    /// just to choose a handful of rows.
    pub async fn cached_chat_id_batch(
        &self,
        after_id: Option<String>,
        priority_id: Option<String>,
        limit: usize,
    ) -> Result<(Vec<String>, bool), AppError> {
        self.run(move |connection| {
            const CHAT_FILTER: &str = "is_hidden=0 AND is_hidden_by_provider=0 AND chat_type NOT IN ('channel','pending') AND id != '48:notes'";
            let limit = limit.clamp(1, 32);
            let mut ids = Vec::with_capacity(limit + 1);
            if let Some(priority) = priority_id.as_deref().filter(|id| !id.is_empty()) {
                let sql = format!("SELECT id FROM conversations WHERE {CHAT_FILTER} AND id=?1 LIMIT 1");
                if let Some(id) = connection.query_row(&sql, [priority], |row| row.get::<_, String>(0)).optional()? {
                    ids.push(id);
                }
            }

            let remaining = limit.saturating_add(1).saturating_sub(ids.len());
            if remaining > 0 {
                let cursor = after_id.as_deref().unwrap_or("");
                let mut statement = connection.prepare(&format!(
                    "SELECT id FROM conversations WHERE {CHAT_FILTER} AND id > ?1 AND (?3 IS NULL OR id <> ?3) ORDER BY id LIMIT ?2"
                ))?;
                for row in statement.query_map(params![cursor, remaining as i64, priority_id.as_deref()], |row| row.get::<_, String>(0))? {
                    let id = row?;
                    if !ids.contains(&id) { ids.push(id); }
                }
            }

            if ids.len() < limit.saturating_add(1) {
                let remaining = limit.saturating_add(1) - ids.len();
                let cursor = after_id.as_deref().unwrap_or("");
                let mut statement = connection.prepare(&format!(
                    "SELECT id FROM conversations WHERE {CHAT_FILTER} AND id <= ?1 AND (?3 IS NULL OR id <> ?3) ORDER BY id LIMIT ?2"
                ))?;
                for row in statement.query_map(params![cursor, remaining as i64, priority_id.as_deref()], |row| row.get::<_, String>(0))? {
                    let id = row?;
                    if !ids.contains(&id) { ids.push(id); }
                }
            }

            let total: i64 = connection.query_row(
                &format!("SELECT COUNT(*) FROM conversations WHERE {CHAT_FILTER}"),
                (),
                |row| row.get(0),
            )?;
            let has_more = total as usize > ids.len().min(limit);
            ids.truncate(limit);
            Ok((ids, has_more))
        }).await
    }

    pub async fn chat_sync_is_recent(
        &self,
        chat_id: String,
        max_age_seconds: i64,
    ) -> Result<bool, AppError> {
        self.run(move |connection| {
            let last_sync: Option<String> = connection
                .query_row(
                    "SELECT last_sync_at FROM conversation_sync WHERE chat_id=?1",
                    [chat_id],
                    |row| row.get(0),
                )
                .optional()?
                .flatten();
            let Some(last_sync) = last_sync else {
                return Ok(false);
            };
            let Ok(last_sync) = chrono::DateTime::parse_from_rfc3339(&last_sync) else {
                return Ok(false);
            };
            Ok(
                (chrono::Utc::now() - last_sync.with_timezone(&chrono::Utc)).num_seconds()
                    < max_age_seconds,
            )
        })
        .await
    }

    pub async fn save_incremental_chat_messages(
        &self,
        chat_id: String,
        messages: Vec<Message>,
    ) -> Result<(), AppError> {
        self.run_named("save_incremental_chat_messages", move |connection| {
            let transaction = connection.transaction()?;
            ensure_conversation_parent(&transaction, &chat_id)?;
            advance_sidebar_activity(&transaction, &chat_id, &messages)?;
            for mut message in messages {
                message.chat_id.clone_from(&chat_id);
                insert_graph_message(&transaction, &message)?;
            }
            let latest_message = transaction
                .query_row(
                    "SELECT id,chat_id,sender_id,sender_name,body,created_at,is_mine,delivery_state,reactions_json,content_json,modified_at,is_important,is_urgent
                     FROM messages WHERE chat_id=?1 ORDER BY created_at DESC,id DESC LIMIT 1",
                    [chat_id.as_str()],
                    map_message,
                )
                .optional()?;
            if let Some(message) = latest_message {
                let preview = message_preview_for_chat(&transaction, &chat_id, &message)?;
                let search_preview = normalize_search_text(&preview);
                transaction.execute(
                    "UPDATE conversations SET preview=?2,search_preview=?4,last_message_at=?3
                     WHERE id=?1 AND (
                         chat_type!='meeting' OR last_message_at IS NULL
                         OR julianday(last_message_at) <= julianday(?3)
                     )",
                    params![chat_id, preview, message.created_at, search_preview],
                )?;
            }
            transaction.commit()?;
            Ok(())
        }).await
    }

    /// Persist a bounded newest-page read and its older-history cursor.
    /// The page is also the background sync checkpoint: history edits outside
    /// this page are reconciled only when that history page is loaded again.
    pub async fn save_recent_chat_message_page(
        &self,
        chat_id: String,
        messages: Vec<Message>,
        older_next_link: Option<String>,
    ) -> Result<(), AppError> {
        // CPU (normalização/serialização) fora do lock; inserts em lotes
        // curtos para não bloquear leituras; metadados derivados por último.
        let prepared: Vec<_> = messages
            .into_iter()
            .map(|mut message| {
                message.chat_id.clone_from(&chat_id);
                prepare_message_insert(message)
            })
            .collect();
        let sidebar_messages: Vec<Message> =
            prepared.iter().map(|row| row.message.clone()).collect();
        insert_prepared_chunks(self, "save_recent_chat_message_page", prepared).await?;
        let preserve_cursor = sidebar_messages.is_empty() && older_next_link.is_none();
        self.run_named("save_recent_chat_message_page", move |connection| {
            let transaction = connection.transaction()?;
            ensure_conversation_parent(&transaction, &chat_id)?;
            advance_sidebar_activity(&transaction, &chat_id, &sidebar_messages)?;
            let latest_message = transaction
                .query_row(
                    "SELECT id,chat_id,sender_id,sender_name,body,created_at,is_mine,delivery_state,reactions_json,content_json,modified_at,is_important,is_urgent
                     FROM messages WHERE chat_id=?1 ORDER BY created_at DESC,id DESC LIMIT 1",
                    [chat_id.as_str()],
                    map_message,
                )
                .optional()?;
            if let Some(message) = latest_message {
                let preview = message_preview_for_chat(&transaction, &chat_id, &message)?;
                let search_preview = normalize_search_text(&preview);
                transaction.execute(
                    "UPDATE conversations SET preview=?2,search_preview=?4,last_message_at=?3
                     WHERE id=?1 AND (
                         chat_type!='meeting' OR last_message_at IS NULL
                         OR julianday(last_message_at) <= julianday(?3)
                     )",
                    params![chat_id, preview, message.created_at, search_preview],
                )?;
            }
            let now = chrono::Utc::now().to_rfc3339();
            transaction.execute(
                "INSERT INTO conversation_sync(chat_id,older_next_link,last_sync_at,delta_next_link,older_pagination_initialized)
                 VALUES(?1,?2,?3,NULL,1)
                 ON CONFLICT(chat_id) DO UPDATE SET
                    older_next_link=CASE WHEN ?4 THEN conversation_sync.older_next_link ELSE excluded.older_next_link END,
                    last_sync_at=excluded.last_sync_at,
                    delta_next_link=NULL,
                    older_pagination_initialized=1",
                params![chat_id, older_next_link, now, preserve_cursor],
            )?;
            transaction.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn conversation_by_id(
        &self,
        chat_id: String,
    ) -> Result<Option<Conversation>, AppError> {
        self.run(move |connection| {
            let sql = conversation_select_sql(
                "WHERE c.id=?1 AND c.chat_type NOT IN ('channel','pending')",
            );
            let mut conversation = connection
                .query_row(&sql, [chat_id], conversation_from_row)
                .optional()
                .map_err(AppError::from)?;
            if let Some(conversation) = &mut conversation {
                super::recover_direct_application_title(connection, conversation)?;
            }
            Ok(conversation)
        })
        .await
    }

    pub async fn conversation_is_hidden(&self, chat_id: String) -> Result<bool, AppError> {
        self.run(move |connection| {
            connection
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM conversations WHERE id=?1 AND (is_hidden=1 OR is_hidden_by_provider=1))",
                    [chat_id],
                    |row| row.get::<_, bool>(0),
                )
                .map_err(AppError::from)
        })
        .await
    }

    pub async fn set_conversation_hidden(
        &self,
        chat_id: String,
        hidden: bool,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            if hidden {
                connection.execute(
                    "INSERT INTO conversations(id,title,chat_type,is_hidden)
                     VALUES(?1,'Conversa em sincronização','pending',1)
                     ON CONFLICT(id) DO UPDATE SET is_hidden=1 WHERE chat_type!='channel'",
                    [chat_id],
                )?;
            } else {
                connection.execute(
                    "UPDATE conversations SET is_hidden=0 WHERE id=?1",
                    [chat_id],
                )?;
            }
            Ok(())
        })
        .await
    }

    pub async fn hidden_chat_ids(&self) -> Result<HashSet<String>, AppError> {
        self.run_named("hidden_chat_ids", |connection| {
            let mut statement = connection.prepare(
                "SELECT id FROM conversations WHERE is_hidden=1 OR is_hidden_by_provider=1",
            )?;
            let rows = statement.query_map((), |row| row.get(0))?;
            Ok(rows.collect::<Result<HashSet<_>, _>>()?)
        })
        .await
    }

    pub async fn clear_account_data(&self) -> Result<(), AppError> {
        let account_id = self
            .run_named("clear_account_data", |connection| {
                let transaction = connection.transaction()?;
                let account_id: Option<String> = transaction
                    .query_row(
                        "SELECT value FROM app_metadata WHERE key='current_user_id'",
                        (),
                        |row| row.get(0),
                    )
                    .optional()?;
                transaction.execute("DELETE FROM conversations", ())?;
                transaction.execute("DELETE FROM conversation_preferences", ())?;
                transaction.execute("DELETE FROM media_resources", ())?;
                transaction.execute("DELETE FROM media_blobs", ())?;
                transaction.execute("DELETE FROM calendar_search_entries", ())?;
                transaction.execute("DELETE FROM calendar_range_cache", ())?;
                transaction.execute("DELETE FROM calendar_delta_events", ())?;
                transaction.execute("DELETE FROM calendar_delta_state", ())?;
                transaction.execute("DELETE FROM global_search_history", ())?;
                transaction.execute("DELETE FROM notification_receipts", ())?;
                transaction.execute(
                    "DELETE FROM app_metadata WHERE key IN ('current_user_id','last_selected_chat_id','chat_sections_snapshot','current_user_profile','media_scan_v1','media_scan_v2','media_scan_v4','media_reply_scan_v3','media_epoch','locally_cleared_chat_histories','profile_photo_splash_hydration_account','activity_feed_snapshot_v1')",
                    (),
                )?;
                transaction.execute("DELETE FROM profile_photos", ())?;
                transaction.execute("DELETE FROM presence_snapshots", ())?;
                transaction.commit()?;
                Ok(account_id)
            })
            .await?;
        if let Some(id) = account_id {
            crate::infrastructure::local::avatar_cache::clear_account_disk_caches(&id);
        }
        Ok(())
    }

    pub async fn remove_conversation(&self, chat_id: String) -> Result<(), AppError> {
        self.run(move |connection| {
            connection.execute("DELETE FROM conversations WHERE id=?1", [chat_id])?;
            Ok(())
        })
        .await
    }

    pub async fn clear_chat_history_locally(
        &self,
        chat_id: String,
        cleared_until_ms: i64,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            let current: Option<String> = transaction
                .query_row(
                    "SELECT value FROM app_metadata WHERE key=?1",
                    [LOCALLY_CLEARED_CHAT_HISTORIES_KEY],
                    |row| row.get(0),
                )
                .optional()?;
            let mut cleared: HashMap<String, i64> = current
                .and_then(|value| serde_json::from_str(&value).ok())
                .unwrap_or_default();
            cleared.insert(chat_id.clone(), cleared_until_ms);
            let snapshot = serde_json::to_string(&cleared)
                .map_err(|error| AppError::new("chat_history_cache_encode", error.to_string()))?;
            transaction.execute(
                "INSERT INTO app_metadata(key,value) VALUES(?1,?2)
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [LOCALLY_CLEARED_CHAT_HISTORIES_KEY, snapshot.as_str()],
            )?;
            transaction.execute("DELETE FROM conversations WHERE id=?1", [chat_id])?;
            transaction.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn save_conversations(
        &self,
        conversations: Vec<Conversation>,
    ) -> Result<(), AppError> {
        // Mapa de históricos limpos lido uma vez; as escritas abaixo acontecem
        // em lotes curtos para não bloquear leituras interativas no mutex.
        let current_cleared: Option<String> = self
            .run_named("save_conversations", move |connection| {
                connection
                    .query_row(
                        "SELECT value FROM app_metadata WHERE key=?1",
                        [LOCALLY_CLEARED_CHAT_HISTORIES_KEY],
                        |row| row.get(0),
                    )
                    .optional()
                    .map_err(AppError::from)
            })
            .await?;
        let mut cleared_histories: HashMap<String, i64> = current_cleared
            .and_then(|value| serde_json::from_str(&value).ok())
            .unwrap_or_default();
        let mut cleared_histories_changed = false;
        for chunk in conversations.chunks(super::CONVERSATION_SAVE_CHUNK_SIZE) {
            let chunk = chunk.to_vec();
            let (chunk_changed, chunk_cleared) = self
                .run_named("save_conversations", move |connection| {
                    let transaction = connection.transaction()?;
                    let mut cleared_histories = cleared_histories;
                    let mut cleared_histories_changed = false;
                    for mut conversation in chunk {
                        if Self::save_one_conversation(
                            &transaction,
                            &mut conversation,
                            &mut cleared_histories,
                        )? {
                            cleared_histories_changed = true;
                        }
                    }
                    transaction.commit()?;
                    Ok((cleared_histories_changed, cleared_histories))
                })
                .await?;
            cleared_histories = chunk_cleared;
            cleared_histories_changed |= chunk_changed;
        }
        if cleared_histories_changed {
            let snapshot = serde_json::to_string(&cleared_histories)
                .map_err(|error| AppError::new("chat_history_cache_encode", error.to_string()))?;
            self.run_named("save_conversations", move |connection| {
                connection.execute(
                    "INSERT INTO app_metadata(key,value) VALUES(?1,?2)
                     ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                    [LOCALLY_CLEARED_CHAT_HISTORIES_KEY, snapshot.as_str()],
                )?;
                Ok(())
            })
            .await?;
        }
        Ok(())
    }
    /// Persiste uma conversa do catálogo. Retorna se o mapa de históricos
    /// limpos foi alterado. Chamado dentro de transações curtas (lotes) para
    /// não bloquear leituras interativas no mutex global do banco.
    fn save_one_conversation(
        transaction: &Transaction<'_>,
        conversation: &mut Conversation,
        cleared_histories: &mut HashMap<String, i64>,
    ) -> Result<bool, AppError> {
        let mut cleared_changed = false;
        if let Some(cleared_until_ms) = cleared_histories.get(&conversation.id).copied() {
            let newest_message_ms = conversation
                .last_message_at
                .as_deref()
                .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
                .map(|value| value.timestamp_millis());
            if newest_message_ms.is_none_or(|value| value <= cleared_until_ms) {
                transaction.execute(
                    "DELETE FROM conversations WHERE id=?1",
                    [conversation.id.as_str()],
                )?;
                return Ok(false);
            }
            cleared_histories.remove(&conversation.id);
            cleared_changed = true;
        }
        if conversation.chat_type == "meeting"
            && conversation.last_message_at.is_none()
            && conversation.preview.trim().is_empty()
        {
            transaction.execute(
                "UPDATE conversations
             SET preview='',last_message_at=NULL
             WHERE id=?1
               AND NOT EXISTS (SELECT 1 FROM messages WHERE messages.chat_id=conversations.id)",
                [conversation.id.as_str()],
            )?;
        }
        let previous_last_message_at: Option<String> = transaction
            .query_row(
                "SELECT last_message_at FROM conversations WHERE id=?1",
                [conversation.id.as_str()],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        merge_conversation_preview(transaction, conversation)?;
        let has_newer_activity = match (
            conversation.last_message_at.as_deref(),
            previous_last_message_at.as_deref(),
        ) {
            (Some(current), Some(previous)) => {
                compare_message_times(current, previous) == Ordering::Greater
            }
            (Some(_), None) => true,
            _ => false,
        };
        // CPU (normalização/serialização) fora do caminho crítico de leitura:
        // estes valores são derivados apenas da linha já mesclada acima.
        let search_title = normalize_search_text(&conversation.title);
        let search_preview = normalize_search_text(&conversation.preview);
        let avatar_members_json =
            serde_json::to_string(&conversation.avatar_members).unwrap_or_else(|_| "[]".into());
        let sidebar_activity_at = conversation
            .effective_activity_at
            .as_deref()
            .and_then(sidebar_activity_timestamp);
        if conversation.avatar_photo_metadata_known || conversation.avatar_photo_ref.is_some() {
            transaction.execute(
                "DELETE FROM profile_photos WHERE user_id=?1 AND EXISTS(
                SELECT 1 FROM conversations
                WHERE id=?2 AND avatar_photo_ref IS NOT NULL AND avatar_photo_ref IS NOT ?3
            )",
                params![
                    format!("chat-avatar:{}", conversation.id.to_ascii_lowercase()),
                    conversation.id,
                    conversation.avatar_photo_ref.as_deref(),
                ],
            )?;
        }
        transaction.execute(
        "INSERT INTO conversations(id,title,search_title,preview,search_preview,last_message_at,chat_type,is_unread,avatar_members_json,has_custom_avatar,avatar_photo_ref,catalog_order,sidebar_activity_at,avatar_photo_metadata_known,is_hidden_by_provider)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,COALESCE(?16,0))
         ON CONFLICT(id) DO UPDATE SET
         is_hidden_by_provider=COALESCE(?16,conversations.is_hidden_by_provider),
         title=CASE WHEN excluded.title='Chat individual' AND (excluded.avatar_members_json='[]' OR conversations.avatar_members_json=excluded.avatar_members_json)
             THEN conversations.title ELSE excluded.title END,
         search_title=CASE WHEN excluded.title='Chat individual' AND (excluded.avatar_members_json='[]' OR conversations.avatar_members_json=excluded.avatar_members_json)
             THEN conversations.search_title ELSE excluded.search_title END,
         preview=excluded.preview,
         search_preview=excluded.search_preview,
         last_message_at=excluded.last_message_at, chat_type=excluded.chat_type,
         is_unread=CASE
             WHEN conversations.is_unread_override=0 AND ?15=1
             THEN excluded.is_unread
             WHEN conversations.is_unread_override IS NOT NULL
                 AND (excluded.is_unread IS NULL
                      OR conversations.is_unread_override != excluded.is_unread)
             THEN conversations.is_unread_override
             ELSE COALESCE(excluded.is_unread, conversations.is_unread) END,
         is_unread_override=CASE
             WHEN conversations.is_unread_override=0 AND ?15=1
             THEN NULL
             WHEN excluded.is_unread IS NOT NULL
                 AND conversations.is_unread_override=excluded.is_unread
             THEN NULL ELSE conversations.is_unread_override END,
         avatar_members_json=CASE WHEN excluded.avatar_members_json='[]' THEN conversations.avatar_members_json ELSE excluded.avatar_members_json END,
         has_custom_avatar=CASE WHEN excluded.avatar_photo_metadata_known=1 THEN excluded.has_custom_avatar
             WHEN excluded.has_custom_avatar=1 THEN 1 ELSE conversations.has_custom_avatar END,
         avatar_photo_ref=CASE WHEN excluded.avatar_photo_metadata_known=1 THEN excluded.avatar_photo_ref
             ELSE COALESCE(excluded.avatar_photo_ref,conversations.avatar_photo_ref) END,
         avatar_photo_metadata_known=CASE WHEN excluded.avatar_photo_metadata_known=1 THEN 1 ELSE conversations.avatar_photo_metadata_known END,
         catalog_order=COALESCE(excluded.catalog_order,conversations.catalog_order),
         sidebar_activity_at=CASE
             WHEN conversations.sidebar_activity_at IS NULL OR excluded.sidebar_activity_at > conversations.sidebar_activity_at
             THEN excluded.sidebar_activity_at ELSE conversations.sidebar_activity_at END",
        params![
            conversation.id,
            conversation.title,
            search_title,
            conversation.preview,
            search_preview,
            conversation.last_message_at,
            conversation.chat_type,
            conversation.is_unread.map(i64::from),
            avatar_members_json,
            i64::from(conversation.has_custom_avatar),
            conversation.avatar_photo_ref,
            conversation.catalog_order,
            sidebar_activity_at,
            i64::from(conversation.avatar_photo_metadata_known),
            i64::from(has_newer_activity),
            conversation.provider_hidden.map(i64::from),
        ],
    )?;
        Ok(cleared_changed)
    }

    /// Persist the provider's array order for one bounded catalog page. A new
    /// first page moves prior ranks behind the current snapshot until older
    /// pages are reconciled, preserving local-first visibility without guessing
    /// ordering from message timestamps.
    pub async fn set_catalog_page_order(
        &self,
        ids: Vec<String>,
        reset_snapshot: bool,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            if reset_snapshot {
                transaction.execute(
                    "UPDATE conversations SET catalog_order=catalog_order+1000000 WHERE catalog_order IS NOT NULL",
                    (),
                )?;
            }
            let mut next = if reset_snapshot {
                0
            } else {
                transaction.query_row(
                    "SELECT COALESCE(MAX(catalog_order)+1,0) FROM conversations WHERE catalog_order < 1000000",
                    (),
                    |row| row.get::<_, i64>(0),
                )?
            };
            for id in ids {
                if reset_snapshot {
                    transaction.execute(
                        "UPDATE conversations SET catalog_order=?2 WHERE id=?1",
                        params![id, next],
                    )?;
                } else {
                    transaction.execute(
                        "UPDATE conversations SET catalog_order=CASE WHEN catalog_order IS NULL OR catalog_order >= 1000000 THEN ?2 ELSE catalog_order END WHERE id=?1",
                        params![id, next],
                    )?;
                }
                next += 1;
            }
            transaction.commit()?;
            Ok(())
        }).await
    }

    /// Reloads a bounded set of catalog rows and projects their previews.
    /// The persisted ordering timestamp is independent of this history read.
    pub async fn conversations_for_ids(
        &self,
        ids: Vec<String>,
    ) -> Result<Vec<Conversation>, AppError> {
        self.run_named("conversations_for_ids", move |connection| {
            let mut conversations = Vec::with_capacity(ids.len());
            for id in ids {
                let sql = conversation_select_sql(
                    "WHERE c.id=?1 AND c.is_hidden=0 AND c.is_hidden_by_provider=0 AND c.chat_type NOT IN ('channel','pending')",
                );
                let conversation = connection
                    .query_row(&sql, [id.as_str()], conversation_from_row)
                    .optional()?;
                if let Some(mut conversation) = conversation {
                    merge_conversation_preview(connection, &mut conversation)?;
                    conversations.push(conversation);
                }
            }
            Ok(conversations)
        })
        .await
    }

    pub async fn save_conversation_if_missing(
        &self,
        conversation: Conversation,
    ) -> Result<(), AppError> {
        self.run_named("save_conversation_if_missing", move |connection| {
            connection.execute(
                "INSERT OR IGNORE INTO conversations(id,title,preview,last_message_at,chat_type,is_unread,avatar_members_json,has_custom_avatar,avatar_photo_ref)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                params![
                    conversation.id,
                    conversation.title,
                    conversation.preview,
                    conversation.last_message_at,
                    conversation.chat_type,
                    conversation.is_unread.map(i64::from),
                    serde_json::to_string(&conversation.avatar_members).unwrap_or_else(|_| "[]".into()),
                    i64::from(conversation.has_custom_avatar),
                    conversation.avatar_photo_ref,
                ],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn save_channel_conversations(
        &self,
        conversations: Vec<Conversation>,
    ) -> Result<(), AppError> {
        self.run_named("save_channel_conversations", move |connection| {
            let transaction = connection.transaction()?;
            for conversation in conversations {
                transaction.execute(
                    "INSERT INTO conversations(id,title,search_title,preview,search_preview,last_message_at,chat_type)
                     VALUES(?1,?2,?3,'','',NULL,'channel')
                     ON CONFLICT(id) DO UPDATE SET title=excluded.title,search_title=excluded.search_title,chat_type='channel'",
                    params![conversation.id, conversation.title, normalize_search_text(&conversation.title)],
                )?;
            }
            transaction.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn update_conversation_preview(
        &self,
        chat_id: String,
        preview: String,
        created_at: String,
    ) -> Result<(), AppError> {
        self.run_named("update_conversation_preview", move |connection| {
            let effective_preview = connection
                .query_row(
                    "SELECT id,chat_id,sender_id,sender_name,body,created_at,is_mine,delivery_state,reactions_json,content_json,modified_at,is_important,is_urgent
                     FROM messages WHERE chat_id=?1 AND created_at=?2 ORDER BY id DESC LIMIT 1",
                    params![chat_id, created_at],
                    map_message,
                )
                .optional()?
                .map(|message| message_preview_for_chat(connection, &chat_id, &message))
                .transpose()?
                .unwrap_or(preview);
            connection.execute(
                "UPDATE conversations SET preview=?2,search_preview=?4,last_message_at=?3
                 WHERE id=?1 AND (last_message_at IS NULL OR ?3 >= last_message_at OR (last_message_at=?3 AND trim(preview)=''))",
                params![chat_id, effective_preview, created_at, normalize_search_text(&effective_preview)],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn clear_local_read_overrides(&self) -> Result<(), AppError> {
        self.run_named("clear_local_read_overrides", |connection| {
            // Retain the cached marker until the server supplies its current state.
            connection.execute(
                "UPDATE conversations SET is_unread_override=NULL WHERE is_unread_override=0",
                (),
            )?;
            Ok(())
        })
        .await
    }

    pub async fn mark_conversation_read(&self, chat_id: String) -> Result<(), AppError> {
        self.run_named("mark_conversation_read", move |connection| {
            connection.execute(
                "UPDATE conversations SET is_unread=0,is_unread_override=0 WHERE id=?1",
                params![chat_id],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn mark_conversation_unread(&self, chat_id: String) -> Result<(), AppError> {
        self.run_named("mark_conversation_unread", move |connection| {
            connection.execute(
                "UPDATE conversations SET is_unread=1,is_unread_override=1 WHERE id=?1",
                params![chat_id],
            )?;
            Ok(())
        })
        .await
    }
}
