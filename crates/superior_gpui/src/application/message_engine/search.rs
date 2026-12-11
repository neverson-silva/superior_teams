use super::*;

pub const CONVERSATION_SEARCH_PAGE_SIZE: usize = 20;
pub const GLOBAL_SEARCH_PAGE_SIZE: usize = 25;

impl<R: MessageRemote> MessageEngine<R> {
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

    pub async fn search_chat_messages(
        &self,
        query: String,
        offset: usize,
    ) -> Result<ChatMessageSearchPage, AppError> {
        let query = query.trim();
        let length = query.chars().count();
        if !(2..=256).contains(&length) {
            return Err(AppError::new(
                "search_query_invalid",
                "Digite entre 2 e 256 caracteres para buscar mensagens.",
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

    pub async fn search_conversation_messages(
        &self,
        chat_id: String,
        query: String,
        offset: usize,
        filters: ConversationMessageSearchFilters,
    ) -> Result<ConversationMessageSearchPage, AppError> {
        let chat_id = chat_id.trim().to_owned();
        let query = query.trim().to_owned();
        let length = query.chars().count();
        if chat_id.is_empty() || chat_id.len() > 512 || chat_id.chars().any(char::is_control) {
            return Err(AppError::new(
                "search_chat_invalid",
                "A conversa selecionada é inválida.",
            ));
        }
        if !(2..=256).contains(&length) {
            return Err(AppError::new(
                "search_query_invalid",
                "Digite entre 2 e 256 caracteres para buscar mensagens.",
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
            let page = self
                .load_older(chat_id.clone(), oldest.created_at, oldest.id)
                .await?;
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
        Ok(ConversationMessageSearchPage {
            items,
            next_offset,
            has_more_history,
        })
    }

    /// Load a bounded window around one search hit from the local database. Search has
    /// already materialized any remote pages it inspected, so navigation does
    /// not perform a second, unbounded history scan.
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
