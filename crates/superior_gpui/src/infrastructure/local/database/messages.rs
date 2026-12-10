use super::*;

impl Database {
    pub async fn cached_pinned_chat_message_ids(
        &self,
        chat_id: String,
    ) -> Result<Vec<String>, AppError> {
        self.run(move |connection| {
            let mut statement = connection.prepare(
                "SELECT message_id FROM pinned_chat_messages WHERE chat_id=?1 ORDER BY updated_at, rowid",
            )?;
            let ids = statement
                .query_map([chat_id], |row| row.get(0))?
                .collect::<Result<Vec<String>, _>>()?;
            Ok(ids)
        })
        .await
    }

    pub async fn replace_cached_pinned_chat_message_ids(
        &self,
        chat_id: String,
        message_ids: Vec<String>,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            transaction.execute(
                "DELETE FROM pinned_chat_messages WHERE chat_id=?1",
                [chat_id.as_str()],
            )?;
            let now = chrono::Utc::now().to_rfc3339();
            for message_id in message_ids {
                transaction.execute(
                    "INSERT OR IGNORE INTO pinned_chat_messages(chat_id,message_id,updated_at) VALUES(?1,?2,?3)",
                    params![chat_id, message_id, now],
                )?;
            }
            transaction.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn set_cached_chat_message_pinned(
        &self,
        chat_id: String,
        message_id: String,
        pinned: bool,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            if pinned {
                connection.execute(
                    "INSERT OR REPLACE INTO pinned_chat_messages(chat_id,message_id,updated_at) VALUES(?1,?2,?3)",
                    params![chat_id, message_id, chrono::Utc::now().to_rfc3339()],
                )?;
            } else {
                connection.execute(
                    "DELETE FROM pinned_chat_messages WHERE chat_id=?1 AND message_id=?2",
                    params![chat_id, message_id],
                )?;
            }
            Ok(())
        })
        .await
    }

    pub async fn save_graph_messages(&self, messages: Vec<Message>) -> Result<(), AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            for message in messages {
                ensure_conversation_parent(&transaction, &message.chat_id)?;
                insert_graph_message(&transaction, &message)?;
            }
            transaction.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn save_chat_message_page(
        &self,
        chat_id: String,
        messages: Vec<Message>,
        next_link: Option<String>,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            ensure_conversation_parent(&transaction, &chat_id)?;
            for mut message in messages {
                // The requested conversation owns the page. Keep the foreign key
                // aligned with that key even if a provider omits its conversation ID.
                message.chat_id.clone_from(&chat_id);
                insert_graph_message(&transaction, &message)?;
            }
            transaction.execute(
                "INSERT INTO conversation_sync(chat_id,older_next_link,last_sync_at,older_pagination_initialized)
                 VALUES(?1,?2,?3,1)
                 ON CONFLICT(chat_id) DO UPDATE SET older_next_link=excluded.older_next_link,
                 last_sync_at=excluded.last_sync_at,older_pagination_initialized=1",
                params![chat_id, next_link, chrono::Utc::now().to_rfc3339()],
            )?;
            transaction.commit()?;
            Ok(())
        }).await
    }

    pub async fn save_older_chat_message_page(
        &self,
        chat_id: String,
        messages: Vec<Message>,
        next_link: Option<String>,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            ensure_conversation_parent(&transaction, &chat_id)?;
            for mut message in messages {
                message.chat_id.clone_from(&chat_id);
                insert_graph_message(&transaction, &message)?;
            }
            transaction.execute(
                "INSERT INTO conversation_sync(chat_id,older_next_link,older_pagination_initialized)
                 VALUES(?1,?2,1)
                 ON CONFLICT(chat_id) DO UPDATE SET
                    older_next_link=excluded.older_next_link,
                    older_pagination_initialized=1",
                params![chat_id, next_link],
            )?;
            transaction.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn save_channel_replies(
        &self,
        channel_history_id: String,
        parent_message_id: String,
        replies: Vec<ChannelReply>,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            ensure_channel_thread_parent(&transaction, &channel_history_id, &parent_message_id)?;
            for reply in replies {
                let reactions_json =
                    serde_json::to_string(&reply.reactions).unwrap_or_else(|_| "[]".to_string());
                transaction.execute(
                    "INSERT INTO channel_replies(channel_history_id,parent_message_id,id,sender_id,sender_name,body,created_at,is_mine,delivery_state,reactions_json,is_important,is_urgent,content_json)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
                     ON CONFLICT(channel_history_id,parent_message_id,id) DO UPDATE SET
                     sender_id=excluded.sender_id,sender_name=excluded.sender_name,body=excluded.body,
                     created_at=excluded.created_at,is_mine=excluded.is_mine,delivery_state=excluded.delivery_state,
                     reactions_json=excluded.reactions_json,is_important=excluded.is_important,is_urgent=excluded.is_urgent,content_json=excluded.content_json",
                    params![channel_history_id, parent_message_id, reply.id, reply.sender_id,
                        reply.sender_name, reply.body, reply.created_at, reply.is_mine, reply.delivery_state, reactions_json, reply.is_important, reply.is_urgent, serde_json::to_string(&reply.content).unwrap_or_else(|_| "{}".to_string())],
                )?;
            }
            transaction.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn get_channel_reply(
        &self,
        channel_history_id: String,
        parent_message_id: String,
        reply_id: String,
    ) -> Result<Option<ChannelReply>, AppError> {
        self.run(move |connection| {
            Ok(connection
                .query_row(
                    "SELECT id,sender_id,sender_name,body,created_at,is_mine,delivery_state,reactions_json,is_important,is_urgent,content_json
                     FROM channel_replies
                     WHERE channel_history_id=?1 AND parent_message_id=?2 AND id=?3",
                    params![channel_history_id, parent_message_id, reply_id],
                    |row| map_channel_reply(row, &channel_history_id, &parent_message_id),
                )
                .optional()?)
        })
        .await
    }

    pub async fn latest_channel_replies(
        &self,
        channel_history_id: String,
        parent_message_id: String,
        limit: usize,
    ) -> Result<ChannelReplyPage, AppError> {
        self.run(move |connection| {
            let limit = limit.clamp(1, 100) as i64;
            let mut statement = connection.prepare(
                "SELECT id,sender_id,sender_name,body,created_at,is_mine,delivery_state,reactions_json,is_important,is_urgent,content_json
                 FROM channel_replies WHERE channel_history_id=?1 AND parent_message_id=?2
                 ORDER BY created_at DESC,id DESC LIMIT ?3",
            )?;
            let mut replies = statement
                .query_map(params![channel_history_id, parent_message_id, limit + 1], |row| {
                    map_channel_reply(row, &channel_history_id, &parent_message_id)
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let has_local_older = replies.len() as i64 > limit;
            if has_local_older {
                replies.pop();
            }
            replies.reverse();
            let has_remote_older: bool = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM channel_thread_sync
                 WHERE channel_history_id=?1 AND parent_message_id=?2 AND older_next_link IS NOT NULL)",
                params![channel_history_id, parent_message_id],
                |row| row.get(0),
            )?;
            Ok(ChannelReplyPage {
                items: replies,
                has_more_older: has_local_older || has_remote_older,
            })
        })
        .await
    }

    pub async fn channel_replies_before(
        &self,
        channel_history_id: String,
        parent_message_id: String,
        before_created_at: String,
        before_id: String,
        limit: usize,
    ) -> Result<ChannelReplyPage, AppError> {
        self.run(move |connection| {
            let limit = limit.clamp(1, 100) as i64;
            let mut statement = connection.prepare(
                "SELECT id,sender_id,sender_name,body,created_at,is_mine,delivery_state,reactions_json,is_important,is_urgent,content_json
                 FROM channel_replies WHERE channel_history_id=?1 AND parent_message_id=?2
                 AND (created_at < ?3 OR (created_at = ?3 AND id < ?4))
                 ORDER BY created_at DESC,id DESC LIMIT ?5",
            )?;
            let mut replies = statement
                .query_map(
                    params![channel_history_id, parent_message_id, before_created_at, before_id, limit + 1],
                    |row| map_channel_reply(row, &channel_history_id, &parent_message_id),
                )?
                .collect::<Result<Vec<_>, _>>()?;
            let has_local_older = replies.len() as i64 > limit;
            if has_local_older {
                replies.pop();
            }
            replies.reverse();
            let has_remote_older: bool = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM channel_thread_sync
                 WHERE channel_history_id=?1 AND parent_message_id=?2 AND older_next_link IS NOT NULL)",
                params![channel_history_id, parent_message_id],
                |row| row.get(0),
            )?;
            Ok(ChannelReplyPage {
                items: replies,
                has_more_older: has_local_older || has_remote_older,
            })
        })
        .await
    }

    pub async fn channel_thread_pagination_initialized(
        &self,
        channel_history_id: String,
        parent_message_id: String,
    ) -> Result<bool, AppError> {
        self.run(move |connection| {
            connection
                .query_row(
                    "SELECT older_pagination_initialized FROM channel_thread_sync
                     WHERE channel_history_id=?1 AND parent_message_id=?2",
                    params![channel_history_id, parent_message_id],
                    |row| row.get(0),
                )
                .optional()
                .map(|initialized| initialized.unwrap_or(false))
                .map_err(AppError::from)
        })
        .await
    }

    pub async fn channel_thread_next_link(
        &self,
        channel_history_id: String,
        parent_message_id: String,
    ) -> Result<Option<String>, AppError> {
        self.run(move |connection| {
            connection
                .query_row(
                    "SELECT older_next_link FROM channel_thread_sync
                     WHERE channel_history_id=?1 AND parent_message_id=?2",
                    params![channel_history_id, parent_message_id],
                    |row| row.get(0),
                )
                .optional()
                .map(Option::flatten)
                .map_err(AppError::from)
        })
        .await
    }

    pub async fn save_channel_thread_next_link(
        &self,
        channel_history_id: String,
        parent_message_id: String,
        next_link: Option<String>,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            ensure_channel_thread_parent(&transaction, &channel_history_id, &parent_message_id)?;
            transaction.execute(
                "INSERT INTO channel_thread_sync(channel_history_id,parent_message_id,older_next_link,older_pagination_initialized)
                 VALUES(?1,?2,?3,1)
                 ON CONFLICT(channel_history_id,parent_message_id) DO UPDATE SET
                 older_next_link=excluded.older_next_link,older_pagination_initialized=1",
                params![channel_history_id, parent_message_id, next_link],
            )?;
            transaction.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn get_message(
        &self,
        chat_id: String,
        id: String,
    ) -> Result<Option<Message>, AppError> {
        self.run(move |connection| {
            Ok(connection
                .query_row(
                    "SELECT id,chat_id,sender_id,sender_name,body,created_at,is_mine,delivery_state,reactions_json,content_json,modified_at,is_important,is_urgent
                 FROM messages WHERE chat_id=?1 AND id=?2",
                    params![chat_id, id],
                    map_message,
                )
                .optional()?)
        })
        .await
    }

    pub async fn messages_by_ids(
        &self,
        chat_id: String,
        ids: Vec<String>,
    ) -> Result<Vec<Message>, AppError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        self.run(move |connection| {
            let placeholders = std::iter::repeat_n("?", ids.len())
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!(
                    "SELECT id,chat_id,sender_id,sender_name,body,created_at,is_mine,delivery_state,reactions_json,content_json,modified_at,is_important,is_urgent
                 FROM messages WHERE chat_id=? AND id IN ({placeholders})"
            );
            let mut values = Vec::with_capacity(ids.len() + 1);
            values.push(Value::Text(chat_id));
            values.extend(ids.into_iter().map(Value::Text));
            let mut statement = connection.prepare(&sql)?;
            let messages = statement
                .query_map(params_from_iter(values), map_message)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(messages)
        })
        .await
    }

    pub async fn apply_message_change(&self, message: Message) -> Result<(), AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            if !insert_graph_message(&transaction, &message)? {
                return Ok(());
            }
            let preview = message_preview_for_chat(&transaction, &message.chat_id, &message)?;
            let search_preview = normalize_search_text(&preview);
            transaction.execute(
                "UPDATE conversations SET preview=?2,search_preview=?5 WHERE id=?1 AND last_message_at=?3
                 AND ?4=(SELECT id FROM messages WHERE chat_id=?1 ORDER BY created_at DESC,id DESC LIMIT 1)",
                params![
                    message.chat_id,
                    preview,
                    message.created_at,
                    message.id,
                    search_preview,
                ],
            )?;
            transaction.commit()?;
            Ok(())
        }).await
    }

    pub async fn latest_messages(
        &self,
        chat_id: String,
        limit: usize,
    ) -> Result<MessagePage, AppError> {
        self.run(move |connection| {
            let limit = limit.clamp(1, 100) as i64;
            let sql = format!(
                "SELECT m.id,m.chat_id,m.sender_id,m.sender_name,m.body,m.created_at,m.is_mine,m.delivery_state,m.reactions_json,m.content_json,m.modified_at,m.is_important,m.is_urgent
                 FROM messages AS m WHERE m.chat_id=?1 AND {CHAT_TIMELINE_EVENT_VISIBILITY_FILTER}
                 ORDER BY m.created_at DESC,m.id DESC LIMIT ?2"
            );
            let mut statement = connection.prepare(&sql)?;
            let mut messages = statement.query_map(params![chat_id, limit + 1], map_message)?
                .collect::<Result<Vec<_>, _>>()?;
            let has_local_older = messages.len() as i64 > limit;
            if has_local_older { messages.pop(); }
            messages.reverse();
            let has_remote_older: bool = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM conversation_sync WHERE chat_id=?1 AND older_next_link IS NOT NULL)",
                [chat_id.as_str()], |row| row.get(0),
            )?;
            Ok(MessagePage { items: messages, has_more_older: has_local_older || has_remote_older })
        }).await
    }

    pub async fn message_count(&self, chat_id: String) -> Result<u64, AppError> {
        self.run(move |connection| {
            let count: i64 = connection.query_row(
                "SELECT COUNT(*) FROM messages WHERE chat_id=?1",
                [chat_id],
                |row| row.get(0),
            )?;
            Ok(count.max(0) as u64)
        })
        .await
    }

    pub async fn oldest_message_cursor(
        &self,
        chat_id: String,
    ) -> Result<Option<MessageWindowCursor>, AppError> {
        self.run(move |connection| {
            connection.query_row(
                "SELECT id, created_at FROM messages WHERE chat_id=?1 ORDER BY created_at ASC, id ASC LIMIT 1",
                [chat_id.as_str()],
                |row| Ok(MessageWindowCursor { id: row.get(0)?, created_at: row.get(1)? }),
            ).optional().map_err(AppError::from)
        }).await
    }

    pub async fn messages_before(
        &self,
        chat_id: String,
        before_created_at: String,
        before_id: String,
        limit: usize,
    ) -> Result<MessagePage, AppError> {
        self.run(move |connection| {
            let limit = limit.clamp(1, 100) as i64;
            let sql = format!(
                "SELECT m.id,m.chat_id,m.sender_id,m.sender_name,m.body,m.created_at,m.is_mine,m.delivery_state,m.reactions_json,m.content_json,m.modified_at,m.is_important,m.is_urgent
                 FROM messages AS m WHERE m.chat_id=?1 AND {CHAT_TIMELINE_EVENT_VISIBILITY_FILTER}
                   AND (m.created_at < ?2 OR (m.created_at = ?2 AND m.id < ?3))
                 ORDER BY m.created_at DESC,m.id DESC LIMIT ?4"
            );
            let mut statement = connection.prepare(&sql)?;
            let mut messages = statement.query_map(params![chat_id, before_created_at, before_id, limit + 1], map_message)?
                .collect::<Result<Vec<_>, _>>()?;
            let has_local_older = messages.len() as i64 > limit;
            if has_local_older { messages.pop(); }
            messages.reverse();
            let has_remote_older: bool = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM conversation_sync WHERE chat_id=?1 AND older_next_link IS NOT NULL)",
                [chat_id.as_str()], |row| row.get(0),
            )?;
            Ok(MessagePage { items: messages, has_more_older: has_local_older || has_remote_older })
        }).await
    }

    pub async fn messages_after(
        &self,
        chat_id: String,
        after_created_at: String,
        after_id: String,
        limit: usize,
    ) -> Result<(Vec<Message>, bool), AppError> {
        self.run(move |connection| {
            let limit = limit.clamp(1, 100) as i64;
            let sql = format!(
                "SELECT m.id,m.chat_id,m.sender_id,m.sender_name,m.body,m.created_at,m.is_mine,m.delivery_state,m.reactions_json,m.content_json,m.modified_at,m.is_important,m.is_urgent
                 FROM messages AS m WHERE m.chat_id=?1 AND {CHAT_TIMELINE_EVENT_VISIBILITY_FILTER}
                   AND (m.created_at > ?2 OR (m.created_at = ?2 AND m.id > ?3))
                 ORDER BY m.created_at,m.id LIMIT ?4"
            );
            let mut statement = connection.prepare(&sql)?;
            let mut messages = statement
                .query_map(params![chat_id, after_created_at, after_id, limit + 1], map_message)?
                .collect::<Result<Vec<_>, _>>()?;
            let has_more_newer = messages.len() as i64 > limit;
            if has_more_newer { messages.pop(); }
            Ok((messages, has_more_newer))
        }).await
    }

    pub async fn get_older_next_link(&self, chat_id: String) -> Result<Option<String>, AppError> {
        self.run(move |connection| {
            connection
                .query_row(
                    "SELECT older_next_link FROM conversation_sync WHERE chat_id=?1",
                    [chat_id.as_str()],
                    |row| row.get(0),
                )
                .optional()
                .map(Option::flatten)
                .map_err(AppError::from)
        })
        .await
    }

    pub async fn older_pagination_initialized(&self, chat_id: String) -> Result<bool, AppError> {
        self.run(move |connection| {
            connection
                .query_row(
                    "SELECT older_pagination_initialized FROM conversation_sync WHERE chat_id=?1",
                    [chat_id.as_str()],
                    |row| row.get(0),
                )
                .optional()
                .map(|initialized| initialized.unwrap_or(false))
                .map_err(AppError::from)
        })
        .await
    }

    pub async fn save_older_next_link(
        &self,
        chat_id: String,
        next_link: Option<String>,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            ensure_conversation_parent(&transaction, &chat_id)?;
            transaction.execute(
                "INSERT INTO conversation_sync(chat_id,older_next_link,last_sync_at,older_pagination_initialized)
                 VALUES(?1,?2,?3,1)
                 ON CONFLICT(chat_id) DO UPDATE SET older_next_link=excluded.older_next_link,
                 last_sync_at=excluded.last_sync_at,older_pagination_initialized=1",
                params![chat_id, next_link, chrono::Utc::now().to_rfc3339()],
            )?;
            transaction.commit()?;
            Ok(())
        }).await
    }

    pub async fn insert_pending_message(&self, message: Message) -> Result<(), AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            ensure_conversation_parent(&transaction, &message.chat_id)?;
            insert_graph_message(&transaction, &message)?;
            transaction.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn reconcile_sent_message(
        &self,
        local_id: String,
        sent: Message,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            ensure_conversation_parent(&transaction, &sent.chat_id)?;
            transaction.execute(
                "DELETE FROM messages WHERE chat_id=?1 AND id=?2",
                params![sent.chat_id, local_id],
            )?;
            insert_graph_message(&transaction, &sent)?;
            advance_sidebar_activity(&transaction, &sent.chat_id, std::slice::from_ref(&sent))?;
            transaction.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn mark_message_failed(&self, chat_id: String, id: String) -> Result<(), AppError> {
        self.run(move |connection| {
            connection.execute(
                "UPDATE messages SET delivery_state='failed' WHERE chat_id=?1 AND id=?2",
                params![chat_id, id],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn claim_notification_event(&self, event_key: String) -> Result<bool, AppError> {
        if event_key.is_empty() || event_key.len() > 1100 || event_key.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "notification_event_invalid",
                "O evento de notificação é inválido.",
            ));
        }
        self.run(move |connection| {
            let now = chrono::Utc::now().timestamp_millis();
            let inserted = connection.execute(
                "INSERT OR IGNORE INTO notification_receipts(event_key, claimed_at) VALUES(?1, ?2)",
                params![event_key, now],
            )?;
            connection.execute(
                "DELETE FROM notification_receipts WHERE event_key IN (
                    SELECT event_key FROM notification_receipts ORDER BY claimed_at DESC LIMIT -1 OFFSET 2000
                )",
                (),
            )?;
            Ok(inserted == 1)
        }).await
    }
}
