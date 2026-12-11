use super::*;

impl Database {
    pub async fn count_global_cached_messages(
        &self,
        query: String,
        category: String,
        sender: Option<String>,
        after: Option<String>,
        before: Option<String>,
    ) -> Result<usize, AppError> {
        let query = query.trim().to_owned();
        if query.is_empty() || query.chars().count() > 256 || query.chars().any(char::is_control) {
            return Err(AppError::new(
                "search_query_invalid",
                "A pesquisa está vazia ou contém caracteres inválidos.",
            ));
        }
        let sender = sender
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        if sender
            .as_ref()
            .is_some_and(|value| value.chars().count() > 100 || value.chars().any(char::is_control))
        {
            return Err(AppError::new(
                "search_filter_invalid",
                "O filtro de remetente é inválido.",
            ));
        }
        for boundary in [after.as_deref(), before.as_deref()].into_iter().flatten() {
            if boundary.chars().count() > 40 || boundary.chars().any(char::is_control) {
                return Err(AppError::new(
                    "search_filter_invalid",
                    "O filtro de data é inválido.",
                ));
            }
            chrono::DateTime::parse_from_rfc3339(boundary).map_err(|_| {
                AppError::new("search_filter_invalid", "O filtro de data é inválido.")
            })?;
        }
        let normalized_sender = sender.as_deref().map(normalize_search_text);
        let Some(fts_query) = global_fts_query(&query) else {
            return Ok(0);
        };
        let filter = match category.as_str() {
            "files" => {
                "(CASE WHEN json_valid(m.content_json) THEN json_array_length(COALESCE(json_extract(m.content_json,'$.attachments'),'[]')) ELSE 0 END > 0 OR EXISTS(SELECT 1 FROM json_each(CASE WHEN json_valid(m.content_json) THEN m.content_json ELSE '{}' END,'$.blocks') b WHERE json_extract(b.value,'$.kind')='image' AND COALESCE(json_extract(b.value,'$.inlineEmoji'),0)<>1))"
            }
            "images" => {
                "(EXISTS(SELECT 1 FROM json_each(CASE WHEN json_valid(m.content_json) THEN m.content_json ELSE '{}' END,'$.blocks') b WHERE json_extract(b.value,'$.kind')='image' AND COALESCE(json_extract(b.value,'$.inlineEmoji'),0)<>1) OR EXISTS(SELECT 1 FROM json_each(CASE WHEN json_valid(m.content_json) THEN m.content_json ELSE '{}' END,'$.attachments') a WHERE lower(COALESCE(json_extract(a.value,'$.contentType'),json_extract(a.value,'$.mimeType'),'')) LIKE 'image/%'))"
            }
            "messages" | "all" => "1=1",
            _ => {
                return Err(AppError::new(
                    "search_category_invalid",
                    "A categoria de pesquisa não é válida.",
                ));
            }
        };
        self.run(move |connection| {
            let has_account: bool = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM app_metadata WHERE key='current_user_id' AND trim(value)<>'')",
                (),
                |row| row.get(0),
            )?;
            if !has_account {
                return Ok(0);
            }
            let count: i64 = connection.query_row(
                &format!(
                    "SELECT COUNT(*) FROM messages m
                     JOIN conversations c ON c.id=m.chat_id
                     WHERE c.is_hidden=0 AND c.is_hidden_by_provider=0 AND fts_match(m.search_sender_name,m.search_body,m.search_content_json,?1)
                       AND {filter} AND m.delivery_state='sent'
                       AND {CHAT_TIMELINE_EVENT_VISIBILITY_FILTER}
                       AND (?2 IS NULL OR instr(m.search_sender_name,?2)>0)
                       AND (?3 IS NULL OR m.created_at>=?3)
                       AND (?4 IS NULL OR m.created_at<?4)"
                ),
                params![fts_query, normalized_sender, after, before],
                |row| row.get(0),
            )?;
            usize::try_from(count).map_err(|_| {
                AppError::new("search_count_invalid", "A contagem local da pesquisa é inválida.")
            })
        })
        .await
    }

    /// Returns remote hit IDs that already match the local query plus the
    /// local title/type/hidden projection for their conversations. A cached
    /// hit is deduplicated only if it would have appeared in the local result
    /// set; this preserves remote hits whose full payload was not indexed yet.
    pub async fn global_search_remote_cache_projection(
        &self,
        message_keys: Vec<(String, String)>,
        chat_ids: Vec<String>,
        query: String,
        sender: Option<String>,
        after: Option<String>,
        before: Option<String>,
    ) -> Result<
        (
            Vec<(String, String)>,
            HashMap<String, (String, String, bool)>,
        ),
        AppError,
    > {
        let query = query.trim().to_owned();
        let fts_query = global_fts_query(&query);
        let sender = sender
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        let normalized_sender = sender.as_deref().map(normalize_search_text);
        self.run(move |connection| {
            let cached_keys = match fts_query {
                Some(fts_query) if !message_keys.is_empty() => {
                let predicate = std::iter::repeat_n("(m.chat_id=? AND m.id=?)", message_keys.len())
                    .collect::<Vec<_>>()
                    .join(" OR ");
                let mut values = Vec::with_capacity(message_keys.len() * 2 + 4);
                values.push(Value::Text(fts_query));
                for (chat_id, message_id) in message_keys {
                    values.push(Value::Text(chat_id));
                    values.push(Value::Text(message_id));
                }
                let sender_param = values.len() + 1;
                values.push(normalized_sender.map(Value::Text).unwrap_or(Value::Null));
                let after_param = values.len() + 1;
                values.push(after.map(Value::Text).unwrap_or(Value::Null));
                let before_param = values.len() + 1;
                values.push(before.map(Value::Text).unwrap_or(Value::Null));
                let mut statement = connection.prepare(&format!(
                    "SELECT m.chat_id,m.id FROM messages m
                     JOIN conversations c ON c.id=m.chat_id
                     WHERE ({predicate}) AND c.is_hidden=0 AND c.is_hidden_by_provider=0
                       AND fts_match(m.search_sender_name,m.search_body,m.search_content_json,?1)
                       AND m.delivery_state='sent' AND {CHAT_TIMELINE_EVENT_VISIBILITY_FILTER}
                       AND (?{sender_param} IS NULL OR instr(m.search_sender_name,?{sender_param})>0)
                       AND (?{after_param} IS NULL OR m.created_at>=?{after_param})
                       AND (?{before_param} IS NULL OR m.created_at<?{before_param})"
                ))?;
                statement
                    .query_map(params_from_iter(values), |row| {
                        Ok((row.get(0)?, row.get(1)?))
                    })?
                    .collect::<Result<Vec<_>, _>>()?
                }
                _ => Vec::new(),
            };

            let chat_ids = chat_ids
                .into_iter()
                .filter(|id| !id.trim().is_empty())
                .collect::<std::collections::HashSet<_>>()
                .into_iter()
                .collect::<Vec<_>>();
            let conversations = if chat_ids.is_empty() {
                HashMap::new()
            } else {
                let placeholders = std::iter::repeat_n("?", chat_ids.len())
                    .collect::<Vec<_>>()
                    .join(",");
                let values = chat_ids.into_iter().map(Value::Text).collect::<Vec<_>>();
                let mut statement = connection.prepare(&format!(
                    "SELECT id,title,chat_type,(is_hidden OR is_hidden_by_provider) FROM conversations WHERE id IN ({placeholders})"
                ))?;
                statement
                    .query_map(params_from_iter(values), |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, i64>(3)? != 0,
                        ))
                    })?
                    .map(|row| row.map(|(id, title, chat_type, hidden)| (id, (title, chat_type, hidden))))
                    .collect::<Result<HashMap<_, _>, _>>()?
            };
            Ok((cached_keys, conversations))
        })
        .await
    }

    pub async fn search_messages_in_chat(
        &self,
        chat_id: String,
        query: String,
        limit: usize,
        offset: usize,
        filters: ConversationMessageSearchFilters,
    ) -> Result<Vec<ConversationMessageSearchResult>, AppError> {
        self.run(move |connection| {
            let limit = limit.clamp(1, 250) as i64;
            let offset = offset.min(i64::MAX as usize) as i64;
            let normalized_query = normalize_search_text(&query);
            let normalized_sender = filters.sender.as_deref().map(normalize_search_text).unwrap_or_default();
            // Limit and offset follow the sender/date/filter parameters (?3–?7).
            let sql = format!("SELECT m.id, m.chat_id, m.sender_name, substr(m.body, 1, 500), m.created_at, m.is_mine
                 FROM messages AS m
                 WHERE m.chat_id=?1 AND {CHAT_TIMELINE_EVENT_VISIBILITY_FILTER}
                   AND EXISTS (SELECT 1 FROM conversations c WHERE c.id=m.chat_id AND c.is_hidden=0 AND c.is_hidden_by_provider=0)
                   AND (instr(m.search_body, ?2) > 0 OR instr(m.search_content_json, ?2) > 0 OR instr(m.search_sender_name, ?2) > 0)
                   AND (?3='' OR instr(m.search_sender_name, ?3) > 0)
                   AND (?4='' OR m.created_at >= ?4) AND (?5='' OR m.created_at < ?5)
                   AND (?6=0 OR (
                     CASE WHEN json_valid(m.content_json) THEN json_array_length(COALESCE(json_extract(m.content_json,'$.attachments'),'[]')) ELSE 0 END > 0
                     OR EXISTS (
                       SELECT 1 FROM json_each(CASE WHEN json_valid(m.content_json) THEN m.content_json ELSE '{{}}' END, '$.blocks') AS block
                       WHERE json_extract(block.value, '$.kind') = 'image'
                     )
                   ))
                   AND (?7=0 OR CASE WHEN json_valid(m.content_json) THEN json_array_length(COALESCE(json_extract(m.content_json,'$.mentions'),'[]')) ELSE 0 END > 0)
                 ORDER BY m.created_at DESC, m.id DESC LIMIT ?8 OFFSET ?9");
            let mut statement = connection.prepare(&sql)?;
            let rows = statement.query_map(params![chat_id, normalized_query, normalized_sender, filters.after.unwrap_or_default(), filters.before.unwrap_or_default(), filters.attachments_only, filters.mentions_only, limit, offset], |row| {
                let body: String = row.get(3)?;
                Ok(ConversationMessageSearchResult {
                    message_id: row.get(0)?,
                    chat_id: row.get(1)?,
                    sender_name: row.get(2)?,
                    summary: if body.trim().is_empty() { "⟪i18n:chat-preview.messageContent⟫".to_owned() } else { body },
                    created_at: row.get(4)?,
                    is_mine: row.get(5)?,
                })
            })?.collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        }).await
    }

    pub async fn global_search_bootstrap(&self) -> Result<GlobalSearchBootstrap, AppError> {
        self.run(|connection| {
            let account_id = connection.query_row(
                "SELECT value FROM app_metadata WHERE key='current_user_id'",
                (),
                |row| row.get::<_, String>(0),
            ).optional()?;
            let Some(account_id) = account_id.filter(|id| !id.trim().is_empty()) else {
                return Ok(GlobalSearchBootstrap::default());
            };

            let recent_searches = {
                let mut statement = connection.prepare(
                    "SELECT query FROM global_search_history WHERE account_id=?1
                     ORDER BY searched_at DESC LIMIT 6",
                )?;
                statement.query_map([account_id.as_str()], |row| row.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()?
            };
            let recent_conversations = {
                let mut statement = connection.prepare(
                    "SELECT id,title,chat_type,preview,last_message_at FROM conversations
                     WHERE chat_type IN ('oneOnOne','group','meeting')
                     ORDER BY COALESCE(sidebar_activity_at,last_message_at,'') DESC,title COLLATE NOCASE
                     LIMIT 3",
                )?;
                statement.query_map((), |row| Ok(GlobalSearchConversationResult {
                    id: row.get(0)?, title: row.get(1)?, chat_type: row.get(2)?,
                    preview: row.get(3)?, last_message_at: row.get(4)?,
                }))?.collect::<Result<Vec<_>, _>>()?
            };
            let people = {
                let mut statement = connection.prepare(
                    "SELECT user_id, display_name FROM (
                       SELECT trim(json_extract(member.value,'$.userId')) AS user_id,
                              trim(COALESCE(json_extract(member.value,'$.displayName'),'')) AS display_name,
                              max(COALESCE(c.sidebar_activity_at,c.last_message_at,'')) AS recent_at
                       FROM conversations c,
                            json_each(CASE WHEN json_valid(c.avatar_members_json) THEN c.avatar_members_json ELSE '[]' END) member
                       WHERE c.chat_type IN ('oneOnOne','group','meeting')
                         AND trim(COALESCE(json_extract(member.value,'$.userId'),''))<>''
                         AND trim(COALESCE(json_extract(member.value,'$.displayName'),''))<>''
                         AND lower(replace(trim(json_extract(member.value,'$.userId')),'8:orgid:',''))<>
                             lower(replace(?1,'8:orgid:',''))
                       GROUP BY lower(replace(trim(json_extract(member.value,'$.userId')),'8:orgid:',''))
                     ) ORDER BY recent_at DESC LIMIT 7",
                )?;
                statement.query_map([account_id.as_str()], |row| Ok(GlobalSearchPerson {
                    id: row.get(0)?,
                    display_name: row.get(1)?,
                }))?.collect::<Result<Vec<_>, _>>()?
            };
            Ok(GlobalSearchBootstrap { people, recent_searches, recent_conversations })
        }).await
    }

    pub async fn record_global_search(&self, query: String) -> Result<(), AppError> {
        let query = query.trim().to_owned();
        let length = query.chars().count();
        if !(1..=256).contains(&length) || query.chars().any(char::is_control) {
            return Err(AppError::new(
                "search_query_invalid",
                "A pesquisa precisa ter entre 1 e 256 caracteres.",
            ));
        }
        self.run(move |connection| {
            let Some(account_id) = connection.query_row(
                "SELECT value FROM app_metadata WHERE key='current_user_id'",
                (),
                |row| row.get::<_, String>(0),
            ).optional()? else {
                return Ok(());
            };
            let query_key = query.to_lowercase();
            connection.execute(
                "INSERT INTO global_search_history(account_id,query_key,query,searched_at)
                 VALUES(?1,?2,?3,?4)
                 ON CONFLICT(account_id,query_key) DO UPDATE SET query=excluded.query,searched_at=excluded.searched_at",
                params![account_id, query_key, query, chrono::Utc::now().timestamp()],
            )?;
            connection.execute(
                "DELETE FROM global_search_history WHERE account_id=?1 AND query_key NOT IN (
                   SELECT query_key FROM global_search_history WHERE account_id=?1 ORDER BY searched_at DESC LIMIT 20
                 )",
                [account_id.as_str()],
            )?;
            Ok(())
        }).await
    }

    pub async fn remove_global_search_history(&self, query: String) -> Result<(), AppError> {
        let query_key = query.trim().to_lowercase();
        self.run(move |connection| {
            let account_id = connection
                .query_row(
                    "SELECT value FROM app_metadata WHERE key='current_user_id'",
                    (),
                    |row| row.get::<_, String>(0),
                )
                .optional()?;
            let Some(account_id) = account_id.filter(|id| !id.trim().is_empty()) else {
                return Ok(());
            };
            connection.execute(
                "DELETE FROM global_search_history WHERE account_id=?1 AND query_key=?2",
                params![account_id, query_key],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn clear_global_search_history(&self) -> Result<(), AppError> {
        self.run(|connection| {
            if let Some(account_id) = connection
                .query_row(
                    "SELECT value FROM app_metadata WHERE key='current_user_id'",
                    (),
                    |row| row.get::<_, String>(0),
                )
                .optional()?
            {
                connection.execute(
                    "DELETE FROM global_search_history WHERE account_id=?1",
                    [account_id],
                )?;
            }
            Ok(())
        })
        .await
    }

    pub async fn search_global_cached_messages(
        &self,
        query: String,
        category: String,
        offset: usize,
        limit: usize,
        sender: Option<String>,
        after: Option<String>,
        before: Option<String>,
        chat_id: Option<String>,
    ) -> Result<Vec<GlobalSearchMessageResult>, AppError> {
        let query = query.trim().to_owned();
        if query.is_empty() || query.chars().count() > 256 || query.chars().any(char::is_control) {
            return Err(AppError::new(
                "search_query_invalid",
                "A pesquisa está vazia ou contém caracteres inválidos.",
            ));
        }
        let sender = sender
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        if sender
            .as_ref()
            .is_some_and(|value| value.chars().count() > 100 || value.chars().any(char::is_control))
        {
            return Err(AppError::new(
                "search_filter_invalid",
                "O filtro de remetente é inválido.",
            ));
        }
        for boundary in [after.as_deref(), before.as_deref()].into_iter().flatten() {
            if boundary.chars().count() > 40 || boundary.chars().any(char::is_control) {
                return Err(AppError::new(
                    "search_filter_invalid",
                    "O filtro de data é inválido.",
                ));
            }
            chrono::DateTime::parse_from_rfc3339(boundary).map_err(|_| {
                AppError::new("search_filter_invalid", "O filtro de data é inválido.")
            })?;
        }
        let chat_id = chat_id
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        if chat_id
            .as_ref()
            .is_some_and(|value| value.chars().count() > 512 || value.chars().any(char::is_control))
        {
            return Err(AppError::new(
                "search_filter_invalid",
                "O filtro de conversa é inválido.",
            ));
        }
        let Some(fts_query) = global_fts_query(&query) else {
            return Ok(Vec::new());
        };
        let normalized_sender = sender.as_deref().map(normalize_search_text);
        let filter = match category.as_str() {
            "files" => {
                "(CASE WHEN json_valid(m.content_json) THEN json_array_length(COALESCE(json_extract(m.content_json,'$.attachments'),'[]')) ELSE 0 END > 0 OR EXISTS(SELECT 1 FROM json_each(CASE WHEN json_valid(m.content_json) THEN m.content_json ELSE '{}' END,'$.blocks') b WHERE json_extract(b.value,'$.kind')='image' AND COALESCE(json_extract(b.value,'$.inlineEmoji'),0)<>1))"
            }
            "images" => {
                "(EXISTS(SELECT 1 FROM json_each(CASE WHEN json_valid(m.content_json) THEN m.content_json ELSE '{}' END,'$.blocks') b WHERE json_extract(b.value,'$.kind')='image' AND COALESCE(json_extract(b.value,'$.inlineEmoji'),0)<>1) OR EXISTS(SELECT 1 FROM json_each(CASE WHEN json_valid(m.content_json) THEN m.content_json ELSE '{}' END,'$.attachments') a WHERE lower(COALESCE(json_extract(a.value,'$.contentType'),json_extract(a.value,'$.mimeType'),'')) LIKE 'image/%'))"
            }
            "messages" | "all" => "1=1",
            _ => {
                return Err(AppError::new(
                    "search_category_invalid",
                    "A categoria de pesquisa não é válida.",
                ));
            }
        };
        self.run(move |connection| {
            let has_account: bool = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM app_metadata WHERE key='current_user_id' AND trim(value)<>'')",
                (),
                |row| row.get(0),
            )?;
            if !has_account { return Ok(Vec::new()); }
            let limit = limit.clamp(1, 50) as i64;
            let offset = offset.min(10_000) as i64;
            let sql = format!(
                "SELECT m.id,m.chat_id,c.title,c.chat_type,substr(m.body,1,500),m.sender_name,m.created_at,m.is_mine,
                        (CASE WHEN json_valid(m.content_json) THEN json_array_length(COALESCE(json_extract(m.content_json,'$.attachments'),'[]')) ELSE 0 END > 0 OR EXISTS(SELECT 1 FROM json_each(CASE WHEN json_valid(m.content_json) THEN m.content_json ELSE '{{}}' END,'$.blocks') b WHERE json_extract(b.value,'$.kind')='image' AND COALESCE(json_extract(b.value,'$.inlineEmoji'),0)<>1)),
                        (EXISTS(SELECT 1 FROM json_each(CASE WHEN json_valid(m.content_json) THEN m.content_json ELSE '{{}}' END,'$.blocks') b WHERE json_extract(b.value,'$.kind')='image' AND COALESCE(json_extract(b.value,'$.inlineEmoji'),0)<>1) OR EXISTS(SELECT 1 FROM json_each(CASE WHEN json_valid(m.content_json) THEN m.content_json ELSE '{{}}' END,'$.attachments') a WHERE lower(COALESCE(json_extract(a.value,'$.contentType'),json_extract(a.value,'$.mimeType'),'')) LIKE 'image/%'))
                 FROM messages m
                 JOIN conversations c ON c.id=m.chat_id
                 WHERE c.is_hidden=0 AND c.is_hidden_by_provider=0 AND fts_match(m.search_sender_name,m.search_body,m.search_content_json,?1) AND {filter}
                   AND m.delivery_state='sent' AND {CHAT_TIMELINE_EVENT_VISIBILITY_FILTER}
                   AND (?4 IS NULL OR instr(m.search_sender_name,?4)>0)
                   AND (?5 IS NULL OR m.created_at>=?5)
                   AND (?6 IS NULL OR m.created_at<?6)
                   AND (?7 IS NULL OR m.chat_id=?7)
                 ORDER BY fts_score(m.search_sender_name,m.search_body,m.search_content_json,?1) DESC,
                          m.created_at DESC,m.id DESC,m.chat_id LIMIT ?2 OFFSET ?3"
            );
            let mut statement = connection.prepare(&sql)?;
            statement.query_map(params![fts_query, limit, offset, normalized_sender, after, before, chat_id], |row| {
                let mut summary: String = row.get(4)?;
                if summary.trim().is_empty() { summary = "⟪i18n:chat-preview.messageContent⟫".into(); }
                Ok(GlobalSearchMessageResult {
                    message_id: row.get(0)?, chat_id: row.get(1)?, chat_title: row.get(2)?, chat_type: row.get(3)?,
                    summary, sender_name: row.get(5)?, created_at: row.get(6)?, is_mine: row.get(7)?,
                    has_files: row.get(8)?, has_images: row.get(9)?,
                })
            })?.collect::<Result<Vec<_>, _>>().map_err(AppError::from)
        }).await
    }

    pub async fn search_global_cached_conversations(
        &self,
        query: String,
        category: String,
        limit: usize,
    ) -> Result<Vec<GlobalSearchConversationResult>, AppError> {
        let query = query.trim().to_owned();
        if query.is_empty() || query.chars().count() > 256 || query.chars().any(char::is_control) {
            return Err(AppError::new(
                "search_query_invalid",
                "A pesquisa está vazia ou contém caracteres inválidos.",
            ));
        }
        let filter = match category.as_str() {
            "all" | "chats" => "c.chat_type IN ('oneOnOne','group')",
            "groups" => "c.chat_type='group'",
            "channels" => "c.chat_type='channel'",
            "meetings" => "c.chat_type='meeting'",
            _ => {
                return Err(AppError::new(
                    "search_category_invalid",
                    "A categoria de pesquisa não é válida.",
                ));
            }
        };
        let normalized_query = normalize_search_text(&query);
        self.run(move |connection| {
            let has_account: bool = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM app_metadata WHERE key='current_user_id' AND trim(value)<>'')",
                (),
                |row| row.get(0),
            )?;
            if !has_account { return Ok(Vec::new()); }
            let limit = limit.clamp(1, 50) as i64;
            let sql = format!(
                "SELECT id,title,chat_type,preview,last_message_at FROM conversations c
                 WHERE {filter} AND (instr(c.search_title,?1)>0 OR instr(c.search_preview,?1)>0)
                 ORDER BY COALESCE(c.sidebar_activity_at,c.last_message_at,'') DESC,c.title COLLATE NOCASE LIMIT ?2"
            );
            let mut statement = connection.prepare(&sql)?;
            statement.query_map(params![normalized_query, limit], |row| Ok(GlobalSearchConversationResult {
                id: row.get(0)?, title: row.get(1)?, chat_type: row.get(2)?, preview: row.get(3)?, last_message_at: row.get(4)?,
            }))?.collect::<Result<Vec<_>, _>>().map_err(AppError::from)
        }).await
    }

    pub async fn search_global_cached_calendar(
        &self,
        query: String,
        limit: usize,
    ) -> Result<Vec<GlobalSearchCalendarResult>, AppError> {
        let query = query.trim().to_owned();
        if query.is_empty() || query.chars().count() > 256 || query.chars().any(char::is_control) {
            return Err(AppError::new(
                "search_query_invalid",
                "A pesquisa está vazia ou contém caracteres inválidos.",
            ));
        }
        let normalized_query = normalize_search_text(&query);
        self.run(move |connection| {
            let Some(account_id) = connection
                .query_row(
                    "SELECT value FROM app_metadata WHERE key='current_user_id'",
                    (),
                    |row| row.get::<_, String>(0),
                )
                .optional()?
            else {
                return Ok(Vec::new());
            };
            let mut statement = connection.prepare(
                "SELECT entry.event_id,entry.title,entry.starts_at,entry.ends_at,entry.location,
                     COALESCE((
                         SELECT json_extract(event.value,'$.allDay')
                         FROM calendar_range_cache AS cache,
                              json_each(CASE WHEN json_valid(cache.data_json) THEN cache.data_json ELSE '{}' END,'$.events') AS event
                         WHERE cache.account_id=?1 AND cache.starts_at=entry.range_start
                           AND cache.ends_at=entry.range_end AND json_extract(event.value,'$.id')=entry.event_id
                         LIMIT 1
                     ),0)
                 FROM (
                     SELECT event_id,title,starts_at,ends_at,location,range_start,range_end
                     FROM calendar_search_entries WHERE account_id=?1 AND instr(search_text,?2)>0
                     GROUP BY event_id,title,starts_at,ends_at,location
                     ORDER BY starts_at DESC LIMIT ?3
                 ) AS entry
                 ORDER BY entry.starts_at DESC",
            )?;
            statement
                .query_map(
                    params![account_id, normalized_query, limit.clamp(1, 50) as i64],
                    |row| {
                        Ok(GlobalSearchCalendarResult {
                            id: row.get(0)?,
                            title: row.get(1)?,
                            starts_at: row.get(2)?,
                            ends_at: row.get(3)?,
                            location: row.get(4)?,
                            all_day: row.get::<_, i64>(5)? != 0,
                        })
                    },
                )?
                .collect::<Result<Vec<_>, _>>()
                .map_err(AppError::from)
        })
        .await
    }
}
