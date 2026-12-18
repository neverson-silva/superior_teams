use super::*;

pub const CONVERSATION_SEARCH_PAGE_SIZE: usize = 20;
pub const GLOBAL_SEARCH_PAGE_SIZE: usize = 25;
const GLOBAL_LOCAL_RESULT_LIMIT: usize = 10_000;

fn validate_graph_search_query(query: &str, offset: usize) -> Result<(), AppError> {
    let query = query.trim();
    if !(1..=256).contains(&query.chars().count()) || query.chars().any(char::is_control) {
        return Err(AppError::new(
            "search_query_invalid",
            "A pesquisa está vazia ou contém caracteres inválidos.",
        ));
    }
    if offset > 10_000 {
        return Err(AppError::new(
            "search_offset_invalid",
            "A busca chegou ao limite de páginas disponíveis.",
        ));
    }
    Ok(())
}

#[derive(Clone, Debug)]
pub struct ConversationMessageSearchOutcome {
    pub page: ConversationMessageSearchPage,
    pub refreshed_chat: Option<Conversation>,
}

impl<R: MessageRemote> MessageEngine<R> {
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn search_people(
        &self,
        query: String,
        offset: usize,
    ) -> Result<
        crate::domain::search::GraphSearchPage<crate::domain::search::GraphPersonSearchResult>,
        AppError,
    > {
        validate_graph_search_query(&query, offset)?;
        self.remote
            .search_people(query.trim().to_owned(), offset)
            .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn search_files(
        &self,
        query: String,
        offset: usize,
    ) -> Result<
        crate::domain::search::GraphSearchPage<crate::domain::search::GraphFileSearchResult>,
        AppError,
    > {
        validate_graph_search_query(&query, offset)?;
        self.remote
            .search_files(query.trim().to_owned(), offset)
            .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn commander_suggestions(
        &self,
        query: String,
        session_id: String,
    ) -> Result<crate::domain::search::CommanderSuggestions, AppError> {
        let query = query.trim().to_owned();
        if query.chars().count() > 256 || query.chars().any(char::is_control) {
            return Err(AppError::new(
                "search_query_invalid",
                "A pesquisa contém caracteres inválidos.",
            ));
        }
        if uuid::Uuid::parse_str(&session_id).is_err() {
            return Err(AppError::new(
                "search_session_invalid",
                "A sessão de pesquisa é inválida.",
            ));
        }
        self.remote.commander_suggestions(query, session_id).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn search_cached_conversation_messages(
        &self,
        chat_id: String,
        query: String,
        offset: usize,
        filters: ConversationMessageSearchFilters,
    ) -> Result<ConversationMessageSearchPage, AppError> {
        let mut items = self
            .database
            .search_messages_in_chat(
                chat_id,
                query,
                CONVERSATION_SEARCH_PAGE_SIZE + 1,
                offset,
                filters,
            )
            .await?;
        let has_more = items.len() > CONVERSATION_SEARCH_PAGE_SIZE;
        items.truncate(CONVERSATION_SEARCH_PAGE_SIZE);
        Ok(ConversationMessageSearchPage {
            items,
            next_offset: has_more.then_some(offset.saturating_add(CONVERSATION_SEARCH_PAGE_SIZE)),
            has_more_history: false,
        })
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn search_cached_global_messages(
        &self,
        query: String,
        offset: usize,
        filters: ConversationMessageSearchFilters,
    ) -> Result<
        (
            Vec<crate::domain::search::GlobalSearchMessageResult>,
            Option<usize>,
        ),
        AppError,
    > {
        let mut rows = self
            .database
            .search_global_cached_messages(
                query,
                "messages".into(),
                offset,
                GLOBAL_SEARCH_PAGE_SIZE + 1,
                filters.sender,
                filters.after,
                filters.before,
                None,
            )
            .await?;
        let next_offset = (rows.len() > GLOBAL_SEARCH_PAGE_SIZE)
            .then_some(offset.saturating_add(GLOBAL_SEARCH_PAGE_SIZE))
            .filter(|offset| *offset <= 10_000);
        rows.truncate(GLOBAL_SEARCH_PAGE_SIZE);
        Ok((rows, next_offset))
    }

    /// Searches the local index first, then continues through Graph Search
    /// once the locally indexed result set is exhausted. The UI offset counts
    /// local results first, followed by Graph's raw `from` cursor.
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn search_global_messages(
        &self,
        query: String,
        offset: usize,
        filters: ConversationMessageSearchFilters,
    ) -> Result<
        (
            Vec<crate::domain::search::GlobalSearchMessageResult>,
            Option<usize>,
        ),
        AppError,
    > {
        let query = query.trim().to_owned();
        let query_length = query.chars().count();
        if !(1..=256).contains(&query_length) || query.chars().any(char::is_control) {
            return Err(AppError::new(
                "search_query_invalid",
                "A pesquisa está vazia ou contém caracteres inválidos.",
            ));
        }
        if offset > GLOBAL_LOCAL_RESULT_LIMIT.saturating_add(10_000) {
            return Err(AppError::new(
                "search_offset_invalid",
                "A busca chegou ao limite de páginas disponíveis.",
            ));
        }

        let local_total = self
            .database
            .count_global_cached_messages(
                query.clone(),
                "messages".into(),
                filters.sender.clone(),
                filters.after.clone(),
                filters.before.clone(),
            )
            .await?
            .min(GLOBAL_LOCAL_RESULT_LIMIT);

        if offset < local_total {
            let (items, _) = self
                .search_cached_global_messages(query, offset, filters)
                .await?;
            let next = if offset.saturating_add(items.len()) < local_total {
                Some(offset.saturating_add(GLOBAL_SEARCH_PAGE_SIZE))
            } else {
                // The next page starts the remote fallback at Graph `from=0`.
                Some(local_total)
            };
            return Ok((items, next));
        }

        let remote_offset = offset.saturating_sub(local_total);
        let page = self
            .search_chat_messages(query.clone(), remote_offset)
            .await
            .map_err(|error| AppError::new("remote_message_search_failed", error.message))?;
        let keys = page
            .items
            .iter()
            .map(|item| (item.chat_id.clone(), item.message_id.clone()))
            .collect::<Vec<_>>();
        let chat_ids = page
            .items
            .iter()
            .map(|item| item.chat_id.clone())
            .collect::<Vec<_>>();
        let (cached_keys, conversations) = self
            .database
            .global_search_remote_cache_projection(
                keys,
                chat_ids,
                query,
                filters.sender.clone(),
                filters.after.clone(),
                filters.before.clone(),
            )
            .await?;
        let cached_keys = cached_keys.into_iter().collect::<HashSet<_>>();
        let sender_filter = filters
            .sender
            .as_deref()
            .map(|sender| sender.trim().to_lowercase())
            .filter(|sender| !sender.is_empty());
        let after = filters
            .after
            .as_deref()
            .and_then(|date| chrono::DateTime::parse_from_rfc3339(date).ok());
        let before = filters
            .before
            .as_deref()
            .and_then(|date| chrono::DateTime::parse_from_rfc3339(date).ok());
        let items = page
            .items
            .into_iter()
            .filter_map(|hit| {
                if cached_keys.contains(&(hit.chat_id.clone(), hit.message_id.clone())) {
                    return None;
                }
                if sender_filter
                    .as_ref()
                    .is_some_and(|sender| !hit.sender_name.to_lowercase().contains(sender))
                {
                    return None;
                }
                if (after.is_some() || before.is_some()) && hit.created_at.is_none() {
                    return None;
                }
                let created_at = hit.created_at.unwrap_or_default();
                let timestamp = chrono::DateTime::parse_from_rfc3339(&created_at).ok();
                if after.is_some_and(|after| timestamp.is_none_or(|time| time < after))
                    || before.is_some_and(|before| timestamp.is_none_or(|time| time >= before))
                {
                    return None;
                }
                let metadata = conversations.get(&hit.chat_id);
                if metadata.is_some_and(|(_, _, hidden)| *hidden) {
                    return None;
                }
                Some(crate::domain::search::GlobalSearchMessageResult {
                    message_id: hit.message_id,
                    chat_id: hit.chat_id.clone(),
                    chat_title: metadata
                        .map(|(title, _, _)| title.clone())
                        .unwrap_or_else(|| hit.chat_id.clone()),
                    chat_type: metadata
                        .map(|(_, chat_type, _)| chat_type.clone())
                        .unwrap_or_else(|| "group".to_owned()),
                    summary: hit.summary,
                    sender_name: hit.sender_name,
                    created_at,
                    is_mine: false,
                    has_files: false,
                    has_images: false,
                })
            })
            .collect::<Vec<_>>();
        let next_offset = page
            .next_offset
            .map(|next| local_total.saturating_add(next));
        Ok((items, next_offset))
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn search_chat_messages(
        &self,
        query: String,
        offset: usize,
    ) -> Result<ChatMessageSearchPage, AppError> {
        let query = query.trim();
        let length = query.chars().count();
        if !(1..=256).contains(&length) {
            return Err(AppError::new(
                "search_query_invalid",
                "Digite entre 1 e 256 caracteres para buscar mensagens.",
            ));
        }
        if offset > 10_000 {
            return Err(AppError::new(
                "search_offset_invalid",
                "A busca chegou ao limite de páginas disponíveis.",
            ));
        }
        self.remote
            .search_chat_messages(query.to_owned(), offset)
            .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn search_conversation_messages(
        &self,
        chat_id: String,
        query: String,
        offset: usize,
        filters: ConversationMessageSearchFilters,
    ) -> Result<ConversationMessageSearchOutcome, AppError> {
        let chat_id = chat_id.trim().to_owned();
        let query = query.trim().to_owned();
        let length = query.chars().count();
        if chat_id.is_empty() || chat_id.len() > 512 || chat_id.chars().any(char::is_control) {
            return Err(AppError::new(
                "search_chat_invalid",
                "A conversa selecionada é inválida.",
            ));
        }
        if !(1..=256).contains(&length) {
            return Err(AppError::new(
                "search_query_invalid",
                "Digite entre 1 e 256 caracteres para buscar mensagens.",
            ));
        }
        if offset > 100_000 {
            return Err(AppError::new(
                "search_offset_invalid",
                "A busca chegou ao limite de páginas disponíveis.",
            ));
        }

        const RESULT_PAGE_SIZE: usize = CONVERSATION_SEARCH_PAGE_SIZE;
        const MAX_OLDER_PAGES_PER_SEARCH: usize = 12;
        // Ask the local database for the requested result page plus one sentinel. OFFSET
        // keeps result pagination independent from the bounded older-history
        // scan performed below; limiting the entire match set to 250 made
        // later pages repeat forever and hid older matches.
        let wanted = RESULT_PAGE_SIZE + 1;
        let mut matches = self
            .database
            .search_messages_in_chat(
                chat_id.clone(),
                query.clone(),
                wanted,
                offset,
                filters.clone(),
            )
            .await?;
        // Legacy/partially hydrated accounts can have local messages without a
        // provider cursor. Establish a bounded remote newest page before
        // deciding that the local result set is the complete conversation.
        let mut refreshed_chat = false;
        if matches.len() < wanted
            && !self
                .database
                .older_pagination_initialized(chat_id.clone())
                .await?
        {
            match self.sync_chat(chat_id.clone()).await {
                Ok(_) => {
                    refreshed_chat = true;
                    matches = self
                        .database
                        .search_messages_in_chat(
                            chat_id.clone(),
                            query.clone(),
                            wanted,
                            offset,
                            filters.clone(),
                        )
                        .await?;
                }
                Err(error) if matches.is_empty() => return Err(error),
                Err(_) => {}
            }
        }
        let mut cursor = self.database.oldest_message_cursor(chat_id.clone()).await?;
        let mut has_more_history = self
            .database
            .get_older_next_link(chat_id.clone())
            .await?
            .is_some();

        for _ in 0..MAX_OLDER_PAGES_PER_SEARCH {
            if matches.len() >= wanted || !has_more_history {
                break;
            }
            let Some(oldest) = cursor.take() else {
                // A saved remote cursor without a local anchor cannot be
                // advanced safely. Stop advertising another page instead of
                // returning an endlessly clickable continuation.
                has_more_history = false;
                break;
            };
            let page = match self
                .load_older(chat_id.clone(), oldest.created_at, oldest.id)
                .await
            {
                Ok(page) => page,
                Err(error) if matches.is_empty() => return Err(error),
                // A remote outage must not erase results already found in
                // The local database. Keep the remote continuation available for retry.
                Err(_) => break,
            };
            has_more_history = page.has_more_older;
            if let Some(next_oldest) = page.items.first() {
                cursor = Some(MessageWindowCursor {
                    id: next_oldest.id.clone(),
                    created_at: next_oldest.created_at.clone(),
                });
            }
            if page.items.is_empty() {
                has_more_history = false;
                break;
            }
            matches = self
                .database
                .search_messages_in_chat(
                    chat_id.clone(),
                    query.clone(),
                    wanted,
                    offset,
                    filters.clone(),
                )
                .await?;
        }

        let has_scanned_more_results = matches.len() > RESULT_PAGE_SIZE;
        let items = matches
            .into_iter()
            .take(RESULT_PAGE_SIZE)
            .collect::<Vec<_>>();
        // The next offset counts results already shown. If the bounded remote
        // scan ended before finding a full page, keep the offset at the number
        // actually delivered so a subsequent scan cannot skip unseen hits.
        let next_offset = if has_scanned_more_results {
            Some(offset + RESULT_PAGE_SIZE)
        } else if has_more_history {
            Some(offset + items.len())
        } else {
            None
        };
        let refreshed_chat = if refreshed_chat {
            self.database.conversation_by_id(chat_id).await?
        } else {
            None
        };
        Ok(ConversationMessageSearchOutcome {
            page: ConversationMessageSearchPage {
                items,
                next_offset,
                has_more_history,
            },
            refreshed_chat,
        })
    }

    /// Load a bounded window around one search hit from the local database. Search has
    /// already materialized any remote pages it inspected, so navigation does
    /// not perform a second, unbounded history scan.
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn load_message_context(
        &self,
        chat_id: String,
        message_id: String,
    ) -> Result<ConversationMessageContext, AppError> {
        let chat_id = chat_id.trim().to_owned();
        let message_id = message_id.trim().to_owned();
        if chat_id.is_empty()
            || chat_id.len() > 512
            || chat_id.chars().any(char::is_control)
            || message_id.is_empty()
            || message_id.len() > 512
            || message_id.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "message_context_invalid",
                "A mensagem selecionada é inválida.",
            ));
        }
        const CONTEXT_PAGE: usize = 30;
        let target = match self
            .database
            .get_message(chat_id.clone(), message_id.clone())
            .await?
        {
            Some(message) => message,
            None => {
                // Global Graph search can find messages older than the local
                // conversation window. Fetch a bounded provider window around
                // the selected ID, persist it through the same local-store path,
                // then build the usual context from the index.
                let current_user_id = self.display_user().await?;
                let messages = self
                    .remote
                    .search_message_context(chat_id.clone(), message_id.clone(), current_user_id)
                    .await?;
                if !messages.iter().any(|message| message.id == message_id) {
                    return Err(AppError::new(
                        "message_context_missing",
                        "A mensagem encontrada não está mais disponível no histórico desta conversa.",
                    ));
                }
                self.database.save_graph_messages(messages).await?;
                self.database
                    .get_message(chat_id.clone(), message_id.clone())
                    .await?
                    .ok_or_else(|| {
                        AppError::new(
                            "message_context_missing",
                            "A mensagem encontrada não foi salva no histórico local.",
                        )
                    })?
            }
        };
        let before = self
            .database
            .messages_before(
                chat_id.clone(),
                target.created_at.clone(),
                target.id.clone(),
                CONTEXT_PAGE,
            )
            .await?;
        let (after, has_more_newer) = self
            .database
            .messages_after(
                chat_id.clone(),
                target.created_at.clone(),
                target.id.clone(),
                CONTEXT_PAGE,
            )
            .await?;
        let mut items = Vec::with_capacity(before.items.len() + 1 + after.len());
        items.extend(before.items);
        items.push(target);
        items.extend(after);
        let mut page = MessagePage {
            items,
            has_more_older: before.has_more_older,
        };
        classify_messages(&mut page, &self.display_user().await?);
        self.cache_messages(&page.items);
        Ok(ConversationMessageContext {
            chat_id,
            target_message_id: message_id,
            items: page.items,
            has_more_older: page.has_more_older,
            has_more_newer,
        })
    }
}
