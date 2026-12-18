use super::*;

use std::collections::{HashMap, HashSet};

use crate::domain::{
    message::{
        ConversationMessageSearchFilters, ConversationMessageSearchResult, Message, same_user,
    },
    message_content::MessageBlock,
    search::{
        GlobalSearchBootstrap, GlobalSearchConversationResult, GlobalSearchMessageResult,
        GlobalSearchPerson,
    },
};
use unicode_normalization::UnicodeNormalization;

const SEARCH_PAGE_SIZE: usize = 256;
const GLOBAL_SEARCH_HISTORY_LIMIT: usize = 20;
const MAX_MESSAGE_SEARCH_GRAMS: usize = 4_096;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct SearchHistoryRecord {
    account_id: String,
    query_key: String,
    query: String,
    searched_at: i64,
}

#[derive(Clone)]
struct ScoredMessage {
    score: usize,
    result: GlobalSearchMessageResult,
}

impl RocksDatabase {
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn count_global_cached_messages(
        &self,
        query: String,
        category: String,
        sender: Option<String>,
        after: Option<String>,
        before: Option<String>,
    ) -> Result<usize, AppError> {
        let query = query.trim().to_owned();
        validate_search_query(&query, false)?;
        let sender = validate_sender(sender)?;
        validate_search_dates(after.as_deref(), before.as_deref())?;
        let category = SearchCategory::parse(&category)?;
        let terms = global_search_terms(&query);
        if terms.is_empty() {
            return Ok(0);
        }
        let normalized_sender = sender.as_deref().map(normalize_search_text);
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            if current_account_read(txn, store)?.is_none() {
                return Ok(0);
            }
            let gram = candidate_gram(&terms);
            let mut count = 0_usize;
            let mut seen = HashSet::new();
            let mut consider_candidate = |primary_key: &[u8]| {
                if !seen.insert(primary_key.to_vec()) {
                    return Ok(true);
                }
                let Some(message) = message_by_primary(txn, store, primary_key)? else {
                    return Ok(true);
                };
                if !message_matches_global_query(&message, &terms)
                    || !message_matches_common_filters(
                        txn,
                        store,
                        &message,
                        category,
                        normalized_sender.as_deref(),
                        after.as_deref(),
                        before.as_deref(),
                        None,
                    )?
                {
                    return Ok(true);
                }
                count = count.checked_add(1).ok_or_else(|| {
                    rejected(
                        "search_count_invalid",
                        "A contagem local da pesquisa é inválida.",
                    )
                })?;
                Ok(true)
            };
            visit_search_posting_candidates(txn, store, b'm', gram, &mut consider_candidate)?;
            visit_unindexed_message_candidates(txn, store, None, &mut consider_candidate)?;
            Ok(count)
        })
        .await
    }

    /// Only returns server hits whose local message record independently
    /// satisfies the same FTS, visibility, sender, and date constraints.
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn global_search_remote_cache_projection(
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
        let terms = global_search_terms(query.trim());
        let normalized_sender = sender
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
            .map(|value| normalize_search_text(&value));
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            let has_account = current_account_read(txn, store)?.is_some();
            let mut cached_keys = Vec::new();
            let mut seen = HashSet::new();
            if has_account && !terms.is_empty() {
                for (chat_id, message_id) in message_keys {
                    let pair = (chat_id.clone(), message_id.clone());
                    if !seen.insert(pair.clone()) {
                        continue;
                    }
                    let identity = message_row_identity(&chat_id, &message_id);
                    let Some(primary_key) =
                        identity_key_in_read(txn, store, "message_row", &identity)?
                    else {
                        continue;
                    };
                    let Some(message) = message_by_primary(txn, store, &primary_key)? else {
                        continue;
                    };
                    if message.chat_id == chat_id
                        && message.id == message_id
                        && message_matches_global_query(&message, &terms)
                        && message_matches_common_filters(
                            txn,
                            store,
                            &message,
                            SearchCategory::All,
                            normalized_sender.as_deref(),
                            after.as_deref(),
                            before.as_deref(),
                            None,
                        )?
                    {
                        cached_keys.push(pair);
                    }
                }
            }

            let mut conversations = HashMap::new();
            if has_account {
                let chat_ids = chat_ids
                    .into_iter()
                    .filter(|id| !id.trim().is_empty())
                    .collect::<HashSet<_>>();
                for chat_id in chat_ids {
                    if let Some(record) = conversation_by_id(txn, store, &chat_id)? {
                        conversations.insert(
                            chat_id,
                            (
                                record.conversation.title,
                                record.conversation.chat_type,
                                record.hidden || record.hidden_by_provider,
                            ),
                        );
                    }
                }
            }
            Ok((cached_keys, conversations))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn search_messages_in_chat(
        &self,
        chat_id: String,
        query: String,
        limit: usize,
        offset: usize,
        filters: ConversationMessageSearchFilters,
    ) -> Result<Vec<ConversationMessageSearchResult>, AppError> {
        let limit = limit.clamp(1, 250);
        let offset = offset.min(i64::MAX as usize);
        let normalized_query = normalize_search_text(&query);
        let normalized_sender = filters
            .sender
            .as_deref()
            .map(normalize_search_text)
            .unwrap_or_default();
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            if current_account_read(txn, store)?.is_none() {
                return Ok(Vec::new());
            }
            let Some(conversation) = conversation_by_id(txn, store, &chat_id)? else {
                return Ok(Vec::new());
            };
            if conversation.hidden || conversation.hidden_by_provider {
                return Ok(Vec::new());
            }
            let mut rows = Vec::new();
            let mut seen = HashSet::new();
            let mut consider_message = |primary_key: &[u8]| -> Result<(), StoreError> {
                if !seen.insert(primary_key.to_vec()) {
                    return Ok(());
                }
                let Some(message) = message_by_primary(txn, store, primary_key)? else {
                    return Ok(());
                };
                if message.chat_id != chat_id
                    || !message_matches_chat_query(&message, &normalized_query)
                    || (!normalized_sender.is_empty()
                        && !normalize_search_text(&message.sender_name)
                            .contains(&normalized_sender))
                    || filters
                        .after
                        .as_deref()
                        .is_some_and(|after| message.created_at.as_str() < after)
                    || filters
                        .before
                        .as_deref()
                        .is_some_and(|before| message.created_at.as_str() >= before)
                    || (filters.attachments_only && !message_has_attachment_or_image(&message))
                    || (filters.mentions_only && message.content.mentions.is_empty())
                    || !super::messages::timeline_message_visible_in_read(txn, store, &message)?
                {
                    return Ok(());
                }
                rows.push(ConversationMessageSearchResult {
                    message_id: message.id,
                    chat_id: message.chat_id,
                    sender_name: message.sender_name,
                    summary: summary(&message.body),
                    created_at: message.created_at,
                    is_mine: message.is_mine,
                });
                let retain = offset.saturating_add(limit);
                if rows.len() > retain.saturating_add(256).max(1024) {
                    sort_conversation_search_results(&mut rows);
                    rows.truncate(retain);
                }
                Ok(())
            };
            if normalized_query.is_empty() {
                visit_messages_in_chat_by_time(txn, store, &chat_id, |primary_key| {
                    consider_message(primary_key)?;
                    Ok(true)
                })?;
            } else {
                let Some(gram) = candidate_gram_for_substring(&normalized_query) else {
                    return Ok(Vec::new());
                };
                visit_search_posting_candidates(txn, store, b'm', gram, |primary_key| {
                    consider_message(primary_key)?;
                    Ok(true)
                })?;
                if let Some(chat_key) =
                    identity_key_in_read(txn, store, "chat", chat_id.as_bytes())?
                {
                    visit_unindexed_message_candidates(
                        txn,
                        store,
                        Some(&chat_key),
                        |primary_key| {
                            consider_message(primary_key)?;
                            Ok(true)
                        },
                    )?;
                }
            }
            sort_conversation_search_results(&mut rows);
            Ok(rows.into_iter().skip(offset).take(limit).collect())
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn global_search_bootstrap(&self) -> Result<GlobalSearchBootstrap, AppError> {
        self.read_named(|txn: &ReadTransaction<'_>, store: &LocalStore| {
            let Some(account_id) = current_account_read(txn, store)? else {
                return Ok(GlobalSearchBootstrap::default());
            };
            let account_key =
                identity_key_in_read(txn, store, "search_account", account_id.as_bytes())?;
            let mut recent_searches = Vec::new();
            if let Some(account_key) = account_key
                && let Some(history_end) = prefix_successor(&account_key)
            {
                for (_, primary_key) in store.range(
                    txn,
                    "global_search_history_by_recent",
                    &account_key,
                    &history_end,
                    6,
                )? {
                    if let Some(encoded) = store.get(txn, "global_search_history", &primary_key)? {
                        recent_searches.push(decode_record::<SearchHistoryRecord>(encoded)?.query);
                    }
                }
            }

            let mut recent_conversations = Vec::new();
            for (_, primary_key) in store.range(
                txn,
                "conversations_by_global_recent",
                &[],
                &[u8::MAX; 480],
                3,
            )? {
                let Some(encoded) = store.get(txn, "conversations", &primary_key)? else {
                    continue;
                };
                let record: StoredConversationRecord = decode_record(encoded)?;
                recent_conversations.push(GlobalSearchConversationResult {
                    id: record.conversation.id,
                    title: record.conversation.title,
                    chat_type: record.conversation.chat_type,
                    preview: record.conversation.preview,
                    last_message_at: record.conversation.last_message_at,
                });
            }

            let people = people_suggestions_read(txn, store, &account_id)?;
            Ok(GlobalSearchBootstrap {
                people,
                recent_searches,
                recent_conversations,
            })
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn record_global_search(&self, query: String) -> Result<(), AppError> {
        let query = query.trim().to_owned();
        validate_search_query(&query, true)?;
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let Some(account_id) = metadata_in_write(txn, store, CURRENT_USER_METADATA_KEY)? else {
                return Ok(((), false));
            };
            let account_key =
                identity_key_in_write(txn, store, "search_account", account_id.as_bytes(), true)?
                    .ok_or(StoreError::WriterClosed)?;
            let query_key = query.to_lowercase();
            let primary_key =
                search_history_key_in_write(txn, store, &account_id, &query_key, true)?
                    .ok_or(StoreError::WriterClosed)?;
            let previous = store
                .get_for_update(txn, "global_search_history", &primary_key)?
                .map(decode_record::<SearchHistoryRecord>)
                .transpose()?;
            if let Some(previous) = &previous {
                let old_order =
                    search_history_order_key(&account_key, previous.searched_at, &primary_key);
                store.delete(txn, "global_search_history_by_recent", &old_order)?;
            }
            let record = SearchHistoryRecord {
                account_id,
                query_key,
                query: query.clone(),
                searched_at: chrono::Utc::now().timestamp(),
            };
            store.put(
                txn,
                "global_search_history",
                &primary_key,
                &encode_record(&record)?,
            )?;
            let order_key =
                search_history_order_key(&account_key, record.searched_at, &primary_key);
            store.put(
                txn,
                "global_search_history_by_recent",
                &order_key,
                &primary_key,
            )?;
            prune_search_history(txn, store, &account_key)?;
            Ok(((), true))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn remove_global_search_history(&self, query: String) -> Result<(), AppError> {
        let query_key = query.trim().to_lowercase();
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let Some(account_id) = metadata_in_write(txn, store, CURRENT_USER_METADATA_KEY)?
                .filter(|id| !id.trim().is_empty())
            else {
                return Ok(((), false));
            };
            let Some(account_key) =
                identity_key_in_write(txn, store, "search_account", account_id.as_bytes(), false)?
            else {
                return Ok(((), false));
            };
            let Some(primary_key) =
                search_history_key_in_write(txn, store, &account_id, &query_key, false)?
            else {
                return Ok(((), false));
            };
            let Some(encoded) = store.get_for_update(txn, "global_search_history", &primary_key)?
            else {
                return Ok(((), false));
            };
            let record: SearchHistoryRecord = decode_record(encoded)?;
            let order_key =
                search_history_order_key(&account_key, record.searched_at, &primary_key);
            store.delete(txn, "global_search_history_by_recent", &order_key)?;
            store.delete(txn, "global_search_history", &primary_key)?;
            store.delete(txn, "identity_keys", &primary_key)?;
            Ok(((), true))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn clear_global_search_history(&self) -> Result<(), AppError> {
        self.write_named(|txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let Some(account_id) = metadata_in_write(txn, store, CURRENT_USER_METADATA_KEY)?
                .filter(|id| !id.trim().is_empty())
            else {
                return Ok(((), false));
            };
            let Some(account_key) =
                identity_key_in_write(txn, store, "search_account", account_id.as_bytes(), false)?
            else {
                return Ok(((), false));
            };
            let Some(end) = prefix_successor(&account_key) else {
                return Ok(((), false));
            };
            let mut changed = false;
            loop {
                let rows = store.range_for_update(
                    txn,
                    "global_search_history_by_recent",
                    &account_key,
                    &end,
                    SEARCH_PAGE_SIZE,
                )?;
                if rows.is_empty() {
                    break;
                }
                for (index_key, primary_key) in rows {
                    store.delete(txn, "global_search_history_by_recent", &index_key)?;
                    store.delete(txn, "global_search_history", &primary_key)?;
                    store.delete(txn, "identity_keys", &primary_key)?;
                    changed = true;
                }
            }
            Ok(((), changed))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn search_global_cached_messages(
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
        validate_search_query(&query, false)?;
        let sender = validate_sender(sender)?;
        validate_search_dates(after.as_deref(), before.as_deref())?;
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
        let category = SearchCategory::parse(&category)?;
        let terms = global_search_terms(&query);
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let normalized_sender = sender.as_deref().map(normalize_search_text);
        let max_results = offset.min(10_000).saturating_add(limit.clamp(1, 50));
        let offset = offset.min(10_000);
        let limit = limit.clamp(1, 50);
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            if current_account_read(txn, store)?.is_none() {
                return Ok(Vec::new());
            }
            let gram = candidate_gram(&terms);
            let mut hits = Vec::new();
            let mut seen = HashSet::new();
            let mut consider_candidate = |primary_key: &[u8]| {
                if !seen.insert(primary_key.to_vec()) {
                    return Ok(true);
                }
                let Some(message) = message_by_primary(txn, store, primary_key)? else {
                    return Ok(true);
                };
                if !message_matches_global_query(&message, &terms)
                    || !message_matches_common_filters(
                        txn,
                        store,
                        &message,
                        category,
                        normalized_sender.as_deref(),
                        after.as_deref(),
                        before.as_deref(),
                        chat_id.as_deref(),
                    )?
                {
                    return Ok(true);
                }
                let Some(conversation) = conversation_by_id(txn, store, &message.chat_id)? else {
                    return Ok(true);
                };
                let (has_files, has_images) = message_media_flags(&message);
                let score = message_search_score(&message, &terms);
                hits.push(ScoredMessage {
                    score,
                    result: GlobalSearchMessageResult {
                        message_id: message.id,
                        chat_id: message.chat_id,
                        chat_title: conversation.conversation.title,
                        chat_type: conversation.conversation.chat_type,
                        summary: summary(&message.body),
                        sender_name: message.sender_name,
                        created_at: message.created_at,
                        is_mine: message.is_mine,
                        has_files,
                        has_images,
                    },
                });
                if hits.len() > max_results.saturating_mul(4).max(1024) {
                    sort_message_hits(&mut hits);
                    hits.truncate(max_results);
                }
                Ok(true)
            };
            visit_search_posting_candidates(txn, store, b'm', gram, &mut consider_candidate)?;
            visit_unindexed_message_candidates(txn, store, None, &mut consider_candidate)?;
            sort_message_hits(&mut hits);
            Ok(hits
                .into_iter()
                .skip(offset)
                .take(limit)
                .map(|hit| hit.result)
                .collect())
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn search_global_cached_conversations(
        &self,
        query: String,
        category: String,
        limit: usize,
    ) -> Result<Vec<GlobalSearchConversationResult>, AppError> {
        let query = query.trim().to_owned();
        validate_search_query(&query, false)?;
        let category = ConversationCategory::parse(&category)?;
        let normalized_query = normalize_search_text(&query);
        let limit = limit.clamp(1, 50);
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            let Some(gram) = candidate_gram_for_substring(&normalized_query) else {
                return Ok(Vec::new());
            };
            if current_account_read(txn, store)?.is_none() {
                return Ok(Vec::new());
            }
            let mut results = Vec::new();
            visit_search_posting_candidates(txn, store, b'c', gram, |primary_key| {
                let Some(encoded) = store.get(txn, "conversations", primary_key)? else {
                    return Ok(true);
                };
                let record: StoredConversationRecord = decode_record(encoded)?;
                if !category.matches(&record.conversation.chat_type)
                    || (!record.search_title.contains(&normalized_query)
                        && !record.search_preview.contains(&normalized_query))
                {
                    return Ok(true);
                }
                results.push((
                    conversation_activity(&record.conversation),
                    record.conversation.title.to_ascii_lowercase(),
                    GlobalSearchConversationResult {
                        id: record.conversation.id,
                        title: record.conversation.title,
                        chat_type: record.conversation.chat_type,
                        preview: record.conversation.preview,
                        last_message_at: record.conversation.last_message_at,
                    },
                ));
                if results.len() > limit.saturating_mul(4).max(256) {
                    results.sort_by(|left, right| {
                        right.0.cmp(&left.0).then_with(|| left.1.cmp(&right.1))
                    });
                    results.truncate(limit);
                }
                Ok(true)
            })?;
            results.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| left.1.cmp(&right.1)));
            Ok(results
                .into_iter()
                .take(limit)
                .map(|(_, _, result)| result)
                .collect())
        })
        .await
    }
}

/// Called by the message write transaction. Search postings and their reverse
/// entries are updated atomically with each message insert, update, or delete.
pub(super) fn replace_message_search_indexes(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_key: &[u8],
    primary_key: &[u8],
    previous: Option<&Message>,
    next: Option<&Message>,
) -> Result<(), StoreError> {
    if let Some(previous) = previous {
        let terms = message_search_terms(previous)?;
        for gram in terms.grams {
            let mut index_key = vec![b'm'];
            push_string_component(&mut index_key, &gram);
            index_key.extend_from_slice(primary_key);
            store.delete(txn, "search_terms", &index_key)?;

            let mut reverse_key = primary_key.to_vec();
            reverse_key.push(b'm');
            push_string_component(&mut reverse_key, &gram);
            store.delete(txn, "search_terms_by_message", &reverse_key)?;
        }
        if terms.incomplete {
            store.delete(
                txn,
                "search_messages_unindexed_by_chat",
                &unindexed_message_key(chat_key, primary_key),
            )?;
        }
    }
    if let Some(next) = next {
        let terms = message_search_terms(next)?;
        for gram in terms.grams {
            let mut index_key = vec![b'm'];
            push_string_component(&mut index_key, &gram);
            index_key.extend_from_slice(primary_key);
            store.put(txn, "search_terms", &index_key, primary_key)?;

            let mut reverse_key = primary_key.to_vec();
            reverse_key.push(b'm');
            push_string_component(&mut reverse_key, &gram);
            store.put(txn, "search_terms_by_message", &reverse_key, primary_key)?;
        }
        if terms.incomplete {
            store.put(
                txn,
                "search_messages_unindexed_by_chat",
                &unindexed_message_key(chat_key, primary_key),
                primary_key,
            )?;
        }
    }
    Ok(())
}

fn unindexed_message_key(chat_key: &[u8], primary_key: &[u8]) -> Vec<u8> {
    let mut key = Vec::with_capacity(chat_key.len() + primary_key.len());
    key.extend_from_slice(chat_key);
    key.extend_from_slice(primary_key);
    key
}

struct MessageSearchTerms {
    grams: Vec<String>,
    incomplete: bool,
}

fn message_search_terms(message: &Message) -> Result<MessageSearchTerms, StoreError> {
    let content =
        serde_json::to_string(&message.content).map_err(|error| StoreError::Rejected {
            code: "message_search_encode".to_owned(),
            message: error.to_string(),
        })?;
    let mut searchable =
        String::with_capacity(message.sender_name.len() + message.body.len() + content.len() + 2);
    searchable.push_str(&message.sender_name);
    searchable.push(' ');
    searchable.push_str(&message.body);
    searchable.push(' ');
    searchable.push_str(&content);
    let (grams, incomplete) = bounded_search_grams(
        &normalize_search_text(&searchable),
        MAX_MESSAGE_SEARCH_GRAMS,
    );
    if incomplete && crate::startup_trace::enabled() {
        crate::startup_trace::event(
            "chat_message_search_index_bounded",
            crate::startup_trace::generation(),
            "message search index",
            &format!(
                "chat_id={:?} message_id={:?} indexed_grams={} maximum_grams={MAX_MESSAGE_SEARCH_GRAMS}",
                message.chat_id,
                message.id,
                grams.len()
            ),
        );
    }
    Ok(MessageSearchTerms { grams, incomplete })
}

fn search_grams(value: &str) -> Vec<String> {
    let chars = value.chars().collect::<Vec<_>>();
    let mut grams = HashSet::new();
    for width in 1..=3.min(chars.len()) {
        for start in 0..=chars.len() - width {
            grams.insert(chars[start..start + width].iter().collect::<String>());
        }
    }
    let mut grams = grams.into_iter().collect::<Vec<_>>();
    grams.sort_unstable();
    grams
}

fn bounded_search_grams(value: &str, limit: usize) -> (Vec<String>, bool) {
    let mut grams = HashSet::with_capacity(limit);
    let mut window = Vec::with_capacity(3);
    for character in value.chars() {
        window.push(character);
        if window.len() > 3 {
            window.remove(0);
        }
        for width in 1..=window.len() {
            let gram = window[window.len() - width..].iter().collect::<String>();
            if grams.contains(&gram) {
                continue;
            }
            if grams.len() >= limit {
                let mut grams = grams.into_iter().collect::<Vec<_>>();
                grams.sort_unstable();
                return (grams, true);
            }
            grams.insert(gram);
        }
    }
    let mut grams = grams.into_iter().collect::<Vec<_>>();
    grams.sort_unstable();
    (grams, false)
}

fn normalize_search_text(value: &str) -> String {
    value
        .nfd()
        .filter(|character| !unicode_normalization::char::is_combining_mark(*character))
        .flat_map(char::to_lowercase)
        .collect()
}

fn global_search_terms(query: &str) -> Vec<String> {
    let normalized = normalize_search_text(query);
    normalized
        .split(|character: char| !character.is_alphanumeric())
        .filter(|term| !term.is_empty())
        .map(str::to_owned)
        .collect()
}

fn candidate_gram(terms: &[String]) -> &str {
    let longest = terms
        .iter()
        .max_by_key(|term| term.chars().count())
        .map(String::as_str)
        .unwrap_or_default();
    take_chars(longest, 3)
}

fn candidate_gram_for_substring(query: &str) -> Option<&str> {
    if query.is_empty() {
        return None;
    }
    let chars = query.char_indices().collect::<Vec<_>>();
    if chars.len() <= 3 {
        return Some(query);
    }
    // Prefer a low-frequency-looking trigram while preserving a guaranteed
    // substring candidate; all candidates are verified against the full text.
    let mut best = (0_i32, 0_usize);
    for window in 0..=chars.len() - 3 {
        let start = chars[window].0;
        let end = chars[window + 3].0;
        let gram = &query[start..end];
        let score = gram.chars().map(character_rarity).sum();
        if score > best.0 {
            best = (score, start);
        }
    }
    let start = best.1;
    let end = query[start..]
        .char_indices()
        .nth(3)
        .map(|(offset, _)| start + offset)
        .unwrap_or(query.len());
    Some(&query[start..end])
}

fn character_rarity(character: char) -> i32 {
    match character {
        'e' | 't' | 'a' | 'o' | 'i' | 'n' | 's' | 'r' | 'h' | 'd' | 'l' | ' ' => 1,
        'u' | 'c' | 'm' | 'f' | 'y' | 'w' | 'g' | 'p' | 'b' => 2,
        'v' | 'k' | 'x' | 'j' | 'q' | 'z' => 4,
        value if value.is_ascii_punctuation() => 2,
        _ => 3,
    }
}

fn take_chars(value: &str, count: usize) -> &str {
    let end = value
        .char_indices()
        .nth(count)
        .map(|(offset, _)| offset)
        .unwrap_or(value.len());
    &value[..end]
}

fn visit_search_posting_candidates<F>(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    namespace: u8,
    gram: &str,
    mut visit: F,
) -> Result<(), StoreError>
where
    F: FnMut(&[u8]) -> Result<bool, StoreError>,
{
    let mut prefix = vec![namespace];
    push_string_component(&mut prefix, gram);
    let Some(end) = prefix_successor(&prefix) else {
        return Ok(());
    };
    let mut after: Option<Vec<u8>> = None;
    loop {
        let rows = match after.as_deref() {
            Some(cursor) => {
                store.range_after(txn, "search_terms", cursor, &end, SEARCH_PAGE_SIZE)?
            }
            None => store.range(txn, "search_terms", &prefix, &end, SEARCH_PAGE_SIZE)?,
        };
        if rows.is_empty() {
            break;
        }
        let count = rows.len();
        let mut stopped = false;
        for (key, value) in rows {
            after = Some(key);
            if !visit(&value)? {
                stopped = true;
                break;
            }
        }
        if stopped || count < SEARCH_PAGE_SIZE {
            break;
        }
    }
    Ok(())
}

fn visit_unindexed_message_candidates<F>(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    chat_key: Option<&[u8]>,
    mut visit: F,
) -> Result<(), StoreError>
where
    F: FnMut(&[u8]) -> Result<bool, StoreError>,
{
    let prefix = chat_key.unwrap_or_default();
    let end = chat_key
        .and_then(prefix_successor)
        .unwrap_or_else(|| vec![u8::MAX; 1024]);
    let mut after: Option<Vec<u8>> = None;
    loop {
        let rows = match after.as_deref() {
            Some(cursor) => store.range_after(
                txn,
                "search_messages_unindexed_by_chat",
                cursor,
                &end,
                SEARCH_PAGE_SIZE,
            )?,
            None => store.range(
                txn,
                "search_messages_unindexed_by_chat",
                prefix,
                &end,
                SEARCH_PAGE_SIZE,
            )?,
        };
        if rows.is_empty() {
            break;
        }
        let count = rows.len();
        let mut stopped = false;
        for (key, primary_key) in rows {
            after = Some(key);
            if !visit(&primary_key)? {
                stopped = true;
                break;
            }
        }
        if stopped || count < SEARCH_PAGE_SIZE {
            break;
        }
    }
    Ok(())
}

fn visit_messages_in_chat_by_time<F>(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
    mut visit: F,
) -> Result<(), StoreError>
where
    F: FnMut(&[u8]) -> Result<bool, StoreError>,
{
    let Some(chat_key) = identity_key_in_read(txn, store, "chat", chat_id.as_bytes())? else {
        return Ok(());
    };
    let Some(end) = prefix_successor(&chat_key) else {
        return Ok(());
    };
    let mut after: Option<Vec<u8>> = None;
    loop {
        let rows = match after.as_deref() {
            Some(cursor) => store.range_after(
                txn,
                "messages_by_chat_timestamp",
                cursor,
                &end,
                SEARCH_PAGE_SIZE,
            )?,
            None => store.range(
                txn,
                "messages_by_chat_timestamp",
                &chat_key,
                &end,
                SEARCH_PAGE_SIZE,
            )?,
        };
        if rows.is_empty() {
            break;
        }
        let count = rows.len();
        let mut stopped = false;
        for (index_key, primary_key) in rows {
            after = Some(index_key);
            if !visit(&primary_key)? {
                stopped = true;
                break;
            }
        }
        if stopped || count < SEARCH_PAGE_SIZE {
            break;
        }
    }
    Ok(())
}

fn message_by_primary(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    primary_key: &[u8],
) -> Result<Option<Message>, StoreError> {
    store
        .get(txn, "messages", primary_key)?
        .map(decode_record::<StoredMessageRecord>)
        .transpose()
        .map(|record| record.map(|record| record.message))
}

fn message_row_identity(chat_id: &str, message_id: &str) -> Vec<u8> {
    let mut identity = Vec::with_capacity(chat_id.len() + message_id.len() + 4);
    push_string_component(&mut identity, chat_id);
    push_string_component(&mut identity, message_id);
    identity
}

fn conversation_by_id(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
) -> Result<Option<StoredConversationRecord>, StoreError> {
    let mut id_key = Vec::new();
    push_string_component(&mut id_key, chat_id);
    let Some(primary_key) = store.get(txn, "conversations_by_id", &id_key)? else {
        return Ok(None);
    };
    store
        .get(txn, "conversations", primary_key)?
        .map(decode_record::<StoredConversationRecord>)
        .transpose()
}

fn current_account_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
) -> Result<Option<String>, StoreError> {
    Ok(metadata_in_read(txn, store, CURRENT_USER_METADATA_KEY)?
        .filter(|account_id| !account_id.trim().is_empty()))
}

fn message_matches_global_query(message: &Message, terms: &[String]) -> bool {
    if terms.is_empty() {
        return false;
    }
    let searchable = match message_search_text(message) {
        Ok(searchable) => searchable,
        Err(_) => return false,
    };
    let words = searchable
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>();
    terms.iter().enumerate().all(|(index, term)| {
        let prefix = index + 1 == terms.len() && term.chars().count() >= 2;
        words.iter().any(|word| {
            if prefix {
                word.starts_with(term.as_str())
            } else {
                *word == term.as_str()
            }
        })
    })
}

fn message_search_text(message: &Message) -> Result<String, StoreError> {
    let content =
        serde_json::to_string(&message.content).map_err(|error| StoreError::Rejected {
            code: "message_search_encode".to_owned(),
            message: error.to_string(),
        })?;
    Ok(normalize_search_text(&format!(
        "{} {} {}",
        message.sender_name, message.body, content
    )))
}

fn message_matches_chat_query(message: &Message, normalized_query: &str) -> bool {
    if normalized_query.is_empty() {
        return true;
    }
    let content = serde_json::to_string(&message.content).unwrap_or_default();
    normalize_search_text(&message.sender_name).contains(normalized_query)
        || normalize_search_text(&message.body).contains(normalized_query)
        || normalize_search_text(&content).contains(normalized_query)
}

fn message_matches_common_filters(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    message: &Message,
    category: SearchCategory,
    sender: Option<&str>,
    after: Option<&str>,
    before: Option<&str>,
    chat_id: Option<&str>,
) -> Result<bool, StoreError> {
    if message.delivery_state != "sent"
        || !super::messages::timeline_message_visible_in_read(txn, store, message)?
        || sender
            .is_some_and(|sender| !normalize_search_text(&message.sender_name).contains(sender))
        || after.is_some_and(|after| message.created_at.as_str() < after)
        || before.is_some_and(|before| message.created_at.as_str() >= before)
        || chat_id.is_some_and(|chat_id| message.chat_id != chat_id)
        || category == SearchCategory::Files && !message_has_global_files(message)
        || category == SearchCategory::Images && !message_has_global_images(message)
    {
        return Ok(false);
    }
    let Some(conversation) = conversation_by_id(txn, store, &message.chat_id)? else {
        return Ok(false);
    };
    Ok(!conversation.hidden && !conversation.hidden_by_provider)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SearchCategory {
    All,
    Files,
    Images,
}

impl SearchCategory {
    fn parse(value: &str) -> Result<Self, AppError> {
        match value {
            "files" => Ok(Self::Files),
            "images" => Ok(Self::Images),
            "messages" | "all" => Ok(Self::All),
            _ => Err(AppError::new(
                "search_category_invalid",
                "A categoria de pesquisa não é válida.",
            )),
        }
    }
}

#[derive(Clone, Copy)]
enum ConversationCategory {
    AllChats,
    Groups,
    Channels,
    Meetings,
}

impl ConversationCategory {
    fn parse(value: &str) -> Result<Self, AppError> {
        match value {
            "all" | "chats" => Ok(Self::AllChats),
            "groups" => Ok(Self::Groups),
            "channels" => Ok(Self::Channels),
            "meetings" => Ok(Self::Meetings),
            _ => Err(AppError::new(
                "search_category_invalid",
                "A categoria de pesquisa não é válida.",
            )),
        }
    }

    fn matches(self, chat_type: &str) -> bool {
        match self {
            Self::AllChats => matches!(chat_type, "oneOnOne" | "group"),
            Self::Groups => chat_type == "group",
            Self::Channels => chat_type == "channel",
            Self::Meetings => chat_type == "meeting",
        }
    }
}

fn message_has_global_files(message: &Message) -> bool {
    !message.content.attachments.is_empty()
        || message.content.blocks.iter().any(|block| {
            matches!(
                block,
                MessageBlock::Image {
                    inline_emoji: false,
                    ..
                }
            )
        })
}

fn message_has_global_images(message: &Message) -> bool {
    message.content.blocks.iter().any(|block| {
        matches!(
            block,
            MessageBlock::Image {
                inline_emoji: false,
                ..
            }
        )
    }) || message.content.attachments.iter().any(attachment_is_image)
}

fn message_has_attachment_or_image(message: &Message) -> bool {
    !message.content.attachments.is_empty()
        || message
            .content
            .blocks
            .iter()
            .any(|block| matches!(block, MessageBlock::Image { .. }))
}

fn attachment_is_image(attachment: &serde_json::Value) -> bool {
    attachment
        .get("contentType")
        .and_then(serde_json::Value::as_str)
        .or_else(|| {
            attachment
                .get("mimeType")
                .and_then(serde_json::Value::as_str)
        })
        .unwrap_or_default()
        .to_ascii_lowercase()
        .starts_with("image/")
}

fn message_media_flags(message: &Message) -> (bool, bool) {
    (
        message_has_global_files(message),
        message_has_global_images(message),
    )
}

fn message_search_score(message: &Message, terms: &[String]) -> usize {
    let sender = normalize_search_text(&message.sender_name);
    let body = normalize_search_text(&message.body);
    let content = serde_json::to_string(&message.content)
        .map(|value| normalize_search_text(&value))
        .unwrap_or_default();
    terms
        .iter()
        .enumerate()
        .fold(0_usize, |score, (index, term)| {
            let prefix = index + 1 == terms.len() && term.chars().count() >= 2;
            let count = |value: &str| {
                value
                    .split(|character: char| !character.is_alphanumeric())
                    .filter(|word| {
                        if prefix {
                            word.starts_with(term.as_str())
                        } else {
                            *word == term.as_str()
                        }
                    })
                    .count()
            };
            score
                .saturating_add(count(&sender).saturating_mul(3))
                .saturating_add(count(&body).saturating_mul(2))
                .saturating_add(count(&content))
        })
}

fn sort_message_hits(hits: &mut [ScoredMessage]) {
    hits.sort_by(|left, right| {
        right
            .score
            .cmp(&left.score)
            .then_with(|| right.result.created_at.cmp(&left.result.created_at))
            .then_with(|| right.result.message_id.cmp(&left.result.message_id))
            .then_with(|| left.result.chat_id.cmp(&right.result.chat_id))
    });
}

fn sort_conversation_search_results(results: &mut [ConversationMessageSearchResult]) {
    results.sort_by(|left, right| {
        right
            .created_at
            .cmp(&left.created_at)
            .then_with(|| right.message_id.cmp(&left.message_id))
    });
}

fn conversation_activity(conversation: &crate::domain::message::Conversation) -> String {
    conversation
        .effective_activity_at
        .as_deref()
        .or(conversation.last_message_at.as_deref())
        .unwrap_or_default()
        .to_owned()
}

fn summary(body: &str) -> String {
    let summary = body.chars().take(500).collect::<String>();
    if summary.trim().is_empty() {
        "⟪i18n:chat-preview.messageContent⟫".to_owned()
    } else {
        summary
    }
}

fn validate_search_query(query: &str, non_empty: bool) -> Result<(), AppError> {
    let len = query.chars().count();
    if query.chars().any(char::is_control)
        || len > 256
        || (non_empty && len == 0)
        || (!non_empty && query.trim().is_empty())
    {
        return Err(AppError::new(
            "search_query_invalid",
            if non_empty {
                "A pesquisa precisa ter entre 1 e 256 caracteres."
            } else {
                "A pesquisa está vazia ou contém caracteres inválidos."
            },
        ));
    }
    Ok(())
}

fn validate_sender(sender: Option<String>) -> Result<Option<String>, AppError> {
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
    Ok(sender)
}

fn validate_search_dates(after: Option<&str>, before: Option<&str>) -> Result<(), AppError> {
    for boundary in [after, before].into_iter().flatten() {
        if boundary.chars().count() > 40 || boundary.chars().any(char::is_control) {
            return Err(AppError::new(
                "search_filter_invalid",
                "O filtro de data é inválido.",
            ));
        }
        chrono::DateTime::parse_from_rfc3339(boundary)
            .map_err(|_| AppError::new("search_filter_invalid", "O filtro de data é inválido."))?;
    }
    Ok(())
}

fn search_history_key_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    account_id: &str,
    query_key: &str,
    create: bool,
) -> Result<Option<Vec<u8>>, StoreError> {
    let mut identity = Vec::with_capacity(account_id.len() + query_key.len() + 4);
    push_string_component(&mut identity, account_id);
    push_string_component(&mut identity, query_key);
    identity_key_in_write(txn, store, "search_history", &identity, create)
}

fn search_history_order_key(account_key: &[u8], searched_at: i64, primary_key: &[u8]) -> Vec<u8> {
    let mut key = Vec::with_capacity(account_key.len() + 8 + primary_key.len());
    key.extend_from_slice(account_key);
    key.extend_from_slice(&descending_i64(searched_at));
    key.extend_from_slice(primary_key);
    key
}

fn prune_search_history(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    account_key: &[u8],
) -> Result<(), StoreError> {
    let Some(end) = prefix_successor(account_key) else {
        return Ok(());
    };
    loop {
        let rows = store.range_for_update(
            txn,
            "global_search_history_by_recent",
            account_key,
            &end,
            GLOBAL_SEARCH_HISTORY_LIMIT + 1,
        )?;
        let Some((index_key, primary_key)) = rows.get(GLOBAL_SEARCH_HISTORY_LIMIT) else {
            break;
        };
        let primary_key = primary_key.clone();
        store.delete(txn, "global_search_history_by_recent", index_key)?;
        store.delete(txn, "global_search_history", &primary_key)?;
        store.delete(txn, "identity_keys", &primary_key)?;
    }
    Ok(())
}

fn people_suggestions_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    current_user_id: &str,
) -> Result<Vec<GlobalSearchPerson>, StoreError> {
    let mut suggestions = Vec::new();
    let mut seen = HashSet::new();
    let end = [u8::MAX; 480];
    let mut after: Option<Vec<u8>> = None;
    loop {
        let rows = match after.as_deref() {
            Some(cursor) => store.range_after(
                txn,
                "people_by_recent_activity",
                cursor,
                &end,
                SEARCH_PAGE_SIZE,
            )?,
            None => store.range(
                txn,
                "people_by_recent_activity",
                &[],
                &end,
                SEARCH_PAGE_SIZE,
            )?,
        };
        if rows.is_empty() {
            break;
        }
        let count = rows.len();
        for (key, encoded) in rows {
            after = Some(key);
            let (_, user_id, display_name): (Vec<u8>, String, Option<String>) =
                decode_record(&encoded)?;
            let normalized = normalize_person_id(&user_id);
            let Some(display_name) = display_name.filter(|name| !name.trim().is_empty()) else {
                continue;
            };
            if normalized.is_empty()
                || same_user(&user_id, current_user_id)
                || !seen.insert(normalized)
            {
                continue;
            }
            suggestions.push(GlobalSearchPerson {
                id: user_id,
                display_name,
            });
            if suggestions.len() == 7 {
                return Ok(suggestions);
            }
        }
        if count < SEARCH_PAGE_SIZE {
            break;
        }
    }
    Ok(suggestions)
}

fn normalize_person_id(user_id: &str) -> String {
    user_id
        .trim()
        .strip_prefix("8:orgid:")
        .unwrap_or(user_id.trim())
        .to_ascii_lowercase()
}

fn rejected(code: &str, message: impl Into<String>) -> StoreError {
    StoreError::Rejected {
        code: code.to_owned(),
        message: message.into(),
    }
}
