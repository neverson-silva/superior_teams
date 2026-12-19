use super::*;

use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
};

use crate::{
    application::activity_badge::ActivityFeedSnapshot,
    domain::message::{Conversation, ConversationPage, Message, same_user},
    errors::AppError,
};
use chrono::{DateTime, SecondsFormat, Utc};
use unicode_normalization::UnicodeNormalization;

use super::messages::StoredConversationSyncRecord;

const ACTIVITY_FEED_SNAPSHOT_KEY: &str = "activity_feed_snapshot_v1";
const LOCALLY_CLEARED_CHAT_HISTORIES_KEY: &str = "locally_cleared_chat_histories";
const CONVERSATION_PAGE_SIZE: usize = 256;
const CONVERSATION_SAVE_CHUNK_SIZE: usize = 32;
const CONVERSATION_SAVE_CHUNK_BYTES: usize = 6 << 20;
const CONVERSATION_SAVE_MAX_ROW_BYTES: usize = 12 << 20;
const TIMELINE_MESSAGE_LIMIT: usize = 12;
const ACCOUNT_CLEAR_BATCH: usize = 512;

pub(super) enum AccountClearStep {
    Continue,
    ClearAvatarCache(Option<String>),
    Complete,
}

impl RocksDatabase {
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn local_startup_snapshot(
        &self,
        expected_account_id: String,
    ) -> Result<LocalStartupSnapshot, AppError> {
        let snapshot = self
            .read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
                let stored_account_id = metadata_in_read(txn, store, CURRENT_USER_METADATA_KEY)?;
                match stored_account_id {
                    Some(stored_id) if same_user(&stored_id, &expected_account_id) => {}
                    Some(_) => {
                        return Err(rejected(
                            "local_store_account_mismatch",
                            "O banco local não corresponde à conta autenticada.",
                        ));
                    }
                    None => {
                        return Err(rejected(
                            "local_store_account_unverified",
                            "A identidade do banco local não foi confirmada antes da leitura.",
                        ));
                    }
                }

                let chat_sections = read_chat_sections(txn, store)?;
                // Publish the complete local catalog once. The UI virtualizes
                // the rows, and subsequent pages belong to remote sync.
                let (mut conversations, _) =
                    activity_page_read(txn, store, "conversations_by_activity", 0, usize::MAX)?;
                let base_conversation_count = conversations.len();
                let mut ids: HashSet<String> = conversations
                    .iter()
                    .map(|conversation| conversation.id.clone())
                    .collect();

                let mut section_ids = Vec::new();
                let mut seen_section_ids = HashSet::new();
                for section in &chat_sections {
                    if section.kind == crate::domain::chat_section::SectionKind::Conversations {
                        continue;
                    }
                    for chat_id in &section.chat_ids {
                        if chat_id != "48:notes" && seen_section_ids.insert(chat_id.clone()) {
                            section_ids.push(chat_id.clone());
                        }
                    }
                }
                for chat_id in section_ids {
                    if ids.contains(&chat_id) {
                        continue;
                    }
                    if let Some(conversation) = conversation_by_id_read(txn, store, &chat_id)?
                        && conversation_is_visible(&conversation)
                    {
                        ids.insert(chat_id);
                        conversations.push(project_conversation_read(txn, store, conversation)?);
                    }
                }

                let hidden_chat_ids = hidden_chat_ids_read(txn, store)?;
                let saved_chat_id = metadata_in_read(txn, store, "last_selected_chat_id")?
                    .filter(|id| !hidden_chat_ids.contains(id));
                if let Some(saved_id) = saved_chat_id.as_deref()
                    && !ids.contains(saved_id)
                    && let Some(conversation) = conversation_by_id_read(txn, store, saved_id)?
                    && conversation_is_visible(&conversation)
                {
                    ids.insert(conversation.conversation.id.clone());
                    conversations.push(project_conversation_read(txn, store, conversation)?);
                }

                let saved_self_chat = saved_chat_id.as_deref() == Some("48:notes")
                    && chat_sections.iter().any(|section| {
                        section.chat_ids.iter().any(|chat_id| chat_id == "48:notes")
                    });
                let selected_chat_id = if saved_self_chat {
                    saved_chat_id
                } else {
                    saved_chat_id
                        .filter(|saved| ids.contains(saved))
                        .or_else(|| conversations.first().map(|chat| chat.id.clone()))
                };
                let (initial_messages, initial_messages_has_more_older) =
                    if let Some(chat_id) = selected_chat_id.as_deref() {
                        let mut messages = super::messages::latest_visible_messages_in_read(
                            txn,
                            store,
                            chat_id,
                            TIMELINE_MESSAGE_LIMIT + 1,
                        )?;
                        let has_local_older = messages.len() > TIMELINE_MESSAGE_LIMIT;
                        if has_local_older {
                            messages.remove(0);
                        }
                        let has_remote_older =
                            super::messages::conversation_sync_in_read(txn, store, chat_id)?
                                .is_some_and(|sync| sync.older_next_link.is_some());
                        (messages, has_local_older || has_remote_older)
                    } else {
                        (Vec::new(), false)
                    };
                let chat_unread_count = index_count(txn, store, "conversations_by_badge")?;
                let activity_feed_snapshot =
                    metadata_in_read(txn, store, ACTIVITY_FEED_SNAPSHOT_KEY)?
                        .and_then(|raw| serde_json::from_str(&raw).ok())
                        .unwrap_or_default();
                Ok(LocalStartupSnapshot {
                    base_conversation_count,
                    conversations,
                    chat_sections,
                    hidden_chat_ids,
                    selected_chat_id,
                    initial_messages,
                    initial_messages_has_more_older,
                    chat_unread_count,
                    activity_feed_snapshot,
                })
            })
            .await?;

        if let Some(chat_id) = snapshot.selected_chat_id.clone()
            && !snapshot.initial_messages.is_empty()
        {
            // Cache retention is bookkeeping. The initial snapshot is usable
            // even while this account's writer is busy.
            let database = self.clone();
            let messages = snapshot.initial_messages.clone();
            self.runtime.spawn(async move {
                if let Err(error) = database
                    .write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                        super::messages::touch_cached_message_pages_in_write(
                            txn, store, &chat_id, &messages,
                        )?;
                        Ok(((), false))
                    })
                    .await
                {
                    eprintln!(
                        "[message-cache] startup page touch failed code={}",
                        error.code
                    );
                }
            });
        }
        Ok(snapshot)
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn unread_non_muted_chat_count(&self) -> Result<usize, AppError> {
        self.read_named(|txn: &ReadTransaction<'_>, store: &LocalStore| {
            index_count(txn, store, "conversations_by_badge")
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn cached_activity_feed_snapshot(
        &self,
    ) -> Result<ActivityFeedSnapshot, AppError> {
        self.cached_metadata(ACTIVITY_FEED_SNAPSHOT_KEY.to_owned())
            .await
            .map(|raw| {
                raw.and_then(|value| serde_json::from_str(&value).ok())
                    .unwrap_or_default()
            })
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn save_activity_feed_snapshot(
        &self,
        snapshot: ActivityFeedSnapshot,
    ) -> Result<(), AppError> {
        let value = serde_json::to_string(&snapshot)
            .map_err(|error| AppError::new("activity_cache_encode", error.to_string()))?;
        self.save_metadata(ACTIVITY_FEED_SNAPSHOT_KEY.to_owned(), value)
            .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn set_conversation_muted(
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
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let preference_key =
                identity_key_in_write(txn, store, "conversation", chat_id.as_bytes(), true)?
                    .ok_or(StoreError::WriterClosed)?;
            let encoded = encode_record(&muted)?;
            let previous =
                store.get_for_update(txn, "conversation_preferences", &preference_key)?;
            let changed = previous.is_none_or(|value| value != encoded.as_slice());
            if changed {
                store.put(txn, "conversation_preferences", &preference_key, &encoded)?;
                if let Some(mut record) =
                    conversation_record_by_primary_write(txn, store, &preference_key)?
                {
                    let old = record.clone();
                    record.conversation.muted = muted;
                    record.conversation.muted_known = true;
                    update_conversation_record(txn, store, &record.conversation.id, &old, &record)?;
                }
            }
            Ok(((), changed))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn count_visible_conversations(&self) -> Result<usize, AppError> {
        self.read_named(|txn: &ReadTransaction<'_>, store: &LocalStore| {
            index_count(txn, store, "conversations_by_activity")
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn conversation_inventory_counts(
        &self,
    ) -> Result<(usize, usize, usize, usize, usize), AppError> {
        self.read_named(|txn: &ReadTransaction<'_>, store: &LocalStore| {
            let mut counts = (0, 0, 0, 0, 0);
            scan_conversations_read(txn, store, |record| {
                counts.0 += 1;
                if conversation_is_visible(record) {
                    counts.1 += 1;
                }
                if record.hidden || record.hidden_by_provider {
                    counts.2 += 1;
                }
                if record
                    .conversation
                    .chat_type
                    .trim()
                    .eq_ignore_ascii_case("meeting")
                {
                    if record
                        .conversation
                        .id
                        .get(..11)
                        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("19:meeting_"))
                    {
                        counts.3 += 1;
                    } else {
                        counts.4 += 1;
                    }
                }
                Ok(())
            })?;
            Ok(counts)
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn list_conversations_page(
        &self,
        offset: usize,
        limit: usize,
    ) -> Result<ConversationPage, AppError> {
        let limit = limit.clamp(1, 100);
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            let (mut items, has_more) =
                activity_page_read(txn, store, "conversations_by_activity", offset, limit)?;
            items.truncate(limit);
            Ok(ConversationPage { items, has_more })
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn list_all_conversations(&self) -> Result<Vec<Conversation>, AppError> {
        self.read_named(|txn: &ReadTransaction<'_>, store: &LocalStore| {
            let (mut items, _) =
                activity_page_read(txn, store, "conversations_by_activity", 0, usize::MAX)?;
            // The normal activity index covers every visible conversation,
            // including meetings. Older caches can still have a section
            // membership whose conversation record was never indexed, so
            // include resolvable section members in the chat-list snapshot too.
            let mut seen = items
                .iter()
                .map(|conversation| conversation.id.clone())
                .collect::<HashSet<_>>();
            for section in read_chat_sections(txn, store)? {
                for chat_id in section.chat_ids {
                    if chat_id == "48:notes" || !seen.insert(chat_id.clone()) {
                        continue;
                    }
                    if let Some(record) = conversation_by_id_read(txn, store, &chat_id)?
                        && conversation_is_visible(&record)
                    {
                        items.push(project_conversation_read(txn, store, record)?);
                    }
                }
            }
            Ok(items)
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn list_cached_meeting_conversations_page(
        &self,
        offset: usize,
        limit: usize,
    ) -> Result<ConversationPage, AppError> {
        let limit = limit.clamp(1, 100);
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            let (mut items, has_more) = activity_page_read(
                txn,
                store,
                "conversations_by_meeting_activity",
                offset,
                limit,
            )?;
            items.truncate(limit);
            Ok(ConversationPage { items, has_more })
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn list_reconciled_conversations(
        &self,
    ) -> Result<Vec<Conversation>, AppError> {
        self.read_named(|txn: &ReadTransaction<'_>, store: &LocalStore| {
            let (items, _) =
                activity_page_read(txn, store, "conversations_by_reconciliation", 0, usize::MAX)?;
            Ok(items)
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn cached_chat_id_batch(
        &self,
        after_id: Option<String>,
        priority_id: Option<String>,
        limit: usize,
    ) -> Result<(Vec<String>, bool), AppError> {
        let limit = limit.clamp(1, 32);
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            let mut ids = Vec::with_capacity(limit + 1);
            if let Some(priority) = priority_id.as_deref().filter(|id| !id.is_empty())
                && priority != "48:notes"
                && conversation_by_id_read(txn, store, priority)?
                    .as_ref()
                    .is_some_and(conversation_is_visible)
            {
                ids.push(priority.to_owned());
            }
            let remaining = limit + 1 - ids.len();
            if remaining > 0 {
                read_id_rotation(
                    txn,
                    store,
                    after_id.as_deref().unwrap_or(""),
                    priority_id.as_deref(),
                    remaining,
                    true,
                    &mut ids,
                )?;
            }
            if ids.len() < limit + 1 {
                let remaining = limit + 1 - ids.len();
                read_id_rotation(
                    txn,
                    store,
                    after_id.as_deref().unwrap_or(""),
                    priority_id.as_deref(),
                    remaining,
                    false,
                    &mut ids,
                )?;
            }
            let has_more = ids.len() > limit;
            ids.truncate(limit);
            Ok((ids, has_more))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn startup_chats_with_missing_messages(
        &self,
    ) -> Result<Vec<String>, AppError> {
        self.read_named(|txn: &ReadTransaction<'_>, store: &LocalStore| {
            let mut rows = Vec::new();
            let (mut chats, _) =
                activity_page_read(txn, store, "conversations_by_activity", 0, usize::MAX)?;
            let mut seen = chats
                .iter()
                .map(|conversation| conversation.id.clone())
                .collect::<HashSet<_>>();
            for section in read_chat_sections(txn, store)? {
                for chat_id in section.chat_ids {
                    if chat_id == "48:notes" || !seen.insert(chat_id.clone()) {
                        continue;
                    }
                    if let Some(record) = conversation_by_id_read(txn, store, &chat_id)?
                        && conversation_is_visible(&record)
                    {
                        chats.push(project_conversation_read(txn, store, record)?);
                    }
                }
            }
            for conversation in chats {
                let Some(last_message_at) = conversation.last_message_at.as_deref() else {
                    continue;
                };
                let latest =
                    latest_matching_message_read(txn, store, &conversation.id, |message| {
                        matches!(
                            message.delivery_state.as_str(),
                            "sent" | "deleted" | "system"
                        )
                    })?
                    .map(|message| message.created_at);
                let evicted = super::messages::max_evicted_message_page_timestamp_in_read(
                    txn,
                    store,
                    &conversation.id,
                )?;
                let known = [latest.as_deref(), evicted.as_deref()]
                    .into_iter()
                    .flatten()
                    .max_by(|left, right| compare_times(left, right));
                if known
                    .is_none_or(|known| compare_times(last_message_at, known) == Ordering::Greater)
                {
                    rows.push((last_message_at.to_owned(), conversation.id));
                }
            }
            rows.sort_by(|left, right| {
                compare_times(&right.0, &left.0).then_with(|| left.1.cmp(&right.1))
            });
            Ok(rows.into_iter().map(|(_, id)| id).collect())
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn chat_sync_is_recent(
        &self,
        chat_id: String,
        max_age_seconds: i64,
    ) -> Result<bool, AppError> {
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            let Some(sync) = super::messages::conversation_sync_in_read(txn, store, &chat_id)?
            else {
                return Ok(false);
            };
            let Some(last_sync) = sync.last_sync_at else {
                return Ok(false);
            };
            let Ok(last_sync) = DateTime::parse_from_rfc3339(&last_sync) else {
                return Ok(false);
            };
            Ok((Utc::now() - last_sync.with_timezone(&Utc)).num_seconds() < max_age_seconds)
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn save_incremental_chat_messages(
        &self,
        chat_id: String,
        messages: Vec<Message>,
    ) -> Result<(), AppError> {
        let _batch = self.begin_change_batch();
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            ensure_conversation_parent_in_write(txn, store, &chat_id)?;
            let mut changed = false;
            for mut message in messages.iter().cloned() {
                message.chat_id.clone_from(&chat_id);
                changed |= super::messages::insert_message_in_write(txn, store, &message)?;
                super::messages::append_live_cached_message_in_write(txn, store, &message)?;
            }
            advance_sidebar_activity_in_write(txn, store, &chat_id, &messages)?;
            let preview_changed = refresh_conversation_preview_in_write(txn, store, &chat_id)?;
            Ok(((), changed || preview_changed))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn save_recent_chat_message_page(
        &self,
        chat_id: String,
        messages: Vec<Message>,
        older_next_link: Option<String>,
    ) -> Result<(), AppError> {
        let _batch = self.begin_change_batch();
        if super::messages::should_stage_message_page(&messages)? {
            return self
                .persist_staged_recent_chat_message_page(chat_id, messages, older_next_link)
                .await;
        }
        let preserve_cursor = messages.is_empty() && older_next_link.is_none();
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let chat_key = ensure_conversation_parent_in_write(txn, store, &chat_id)?;
            let previous_head_cursor =
                super::messages::head_message_page_next_cursor_in_write(txn, store, &chat_id)?;
            let previous_sync = super::messages::conversation_sync_in_write(txn, store, &chat_key)?;
            // Match the SQL upsert: once history pagination has advanced past
            // the cursor recorded on the cached head page, a fresh head read
            // must keep that farther cursor. Compare the previous sync row to
            // the previous head cursor, not to the incoming head cursor.
            let preserve_existing_cursor = preserve_cursor
                || (previous_head_cursor.is_some()
                    && previous_sync.as_ref().is_some_and(|sync| {
                        sync.older_next_link.as_deref()
                            != previous_head_cursor.as_ref().and_then(Option::as_deref)
                    }));
            let mut changed = false;
            let mut stored_messages = Vec::with_capacity(messages.len());
            for mut message in messages.iter().cloned() {
                message.chat_id.clone_from(&chat_id);
                changed |= super::messages::insert_message_in_write(txn, store, &message)?;
                stored_messages.push(message);
            }
            super::messages::record_cached_message_page_in_write(
                txn,
                store,
                &chat_id,
                "head",
                None,
                older_next_link.as_deref(),
                &stored_messages,
            )?;
            advance_sidebar_activity_in_write(txn, store, &chat_id, &stored_messages)?;
            let preview_changed = refresh_conversation_preview_in_write(txn, store, &chat_id)?;
            let mut sync = previous_sync.unwrap_or_else(empty_conversation_sync_record);
            if !preserve_existing_cursor {
                sync.older_next_link = older_next_link.clone();
            }
            sync.last_sync_at = Some(Utc::now().to_rfc3339());
            sync.delta_next_link = None;
            sync.older_pagination_initialized = true;
            store.put(txn, "conversation_sync", &chat_key, &encode_record(&sync)?)?;
            let evicted = super::messages::evict_message_cache_pages_in_write(txn, store)?;
            let _ = (changed, preview_changed, evicted);
            Ok(((), true))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn conversation_by_id(
        &self,
        chat_id: String,
    ) -> Result<Option<Conversation>, AppError> {
        let conversation = self
            .read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
                let Some(record) = conversation_by_id_read(txn, store, &chat_id)? else {
                    return Ok(None);
                };
                if matches!(
                    record.conversation.chat_type.as_str(),
                    "channel" | "pending"
                ) {
                    return Ok(None);
                }
                let mut conversation = project_conversation_read(txn, store, record)?;
                recover_direct_application_title_read(txn, store, &mut conversation)?;
                Ok(Some(conversation))
            })
            .await?;
        Ok(conversation)
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn conversation_is_hidden(&self, chat_id: String) -> Result<bool, AppError> {
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            Ok(conversation_by_id_read(txn, store, &chat_id)?
                .is_some_and(|record| record.hidden || record.hidden_by_provider))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn set_conversation_hidden(
        &self,
        chat_id: String,
        hidden: bool,
    ) -> Result<(), AppError> {
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let mut record = conversation_by_id_write(txn, store, &chat_id)?;
            if hidden {
                if let Some(current) = record.as_mut() {
                    if current.conversation.chat_type == "channel" {
                        return Ok(((), false));
                    }
                    let old = current.clone();
                    current.hidden = true;
                    update_conversation_record(txn, store, &chat_id, &old, current)?;
                    return Ok(((), true));
                }
                let mut new = pending_conversation_record(chat_id.clone());
                new.hidden = true;
                store_conversation_record(txn, store, new)?;
                return Ok(((), true));
            }
            if let Some(current) = record.as_mut() {
                let old = current.clone();
                current.hidden = false;
                update_conversation_record(txn, store, &chat_id, &old, current)?;
                return Ok(((), true));
            }
            Ok(((), false))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn hidden_chat_ids(&self) -> Result<HashSet<String>, AppError> {
        self.read_named(|txn: &ReadTransaction<'_>, store: &LocalStore| {
            hidden_chat_ids_read(txn, store)
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn remove_conversation(&self, chat_id: String) -> Result<(), AppError> {
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let changed = delete_conversation_in_write(txn, store, &chat_id)?;
            Ok(((), changed))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn clear_chat_history_locally(
        &self,
        chat_id: String,
        cleared_until_ms: i64,
    ) -> Result<(), AppError> {
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let current = metadata_in_write(txn, store, LOCALLY_CLEARED_CHAT_HISTORIES_KEY)?;
            let mut cleared: HashMap<String, i64> = current
                .and_then(|value| serde_json::from_str(&value).ok())
                .unwrap_or_default();
            cleared
                .entry(chat_id.clone())
                .and_modify(|previous| *previous = (*previous).max(cleared_until_ms))
                .or_insert(cleared_until_ms);
            let snapshot = serde_json::to_string(&cleared)
                .map_err(|error| rejected("chat_history_cache_encode", error.to_string()))?;
            let metadata_changed =
                put_metadata(txn, store, LOCALLY_CLEARED_CHAT_HISTORIES_KEY, &snapshot)?;
            let conversation_changed = delete_conversation_in_write(txn, store, &chat_id)?;
            Ok(((), metadata_changed || conversation_changed))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn clear_account_data(&self) -> Result<(), AppError> {
        self.start_account_data_clear().await?;
        self.resume_account_data_clear().await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(super) async fn resume_account_data_clear(&self) -> Result<(), AppError> {
        loop {
            match self.advance_account_data_clear().await? {
                AccountClearStep::Continue => {}
                AccountClearStep::Complete => return Ok(()),
                AccountClearStep::ClearAvatarCache(account_id) => {
                    if let Some(account_id) = account_id {
                        let _ = self
                            .runtime
                            .spawn_blocking(move || {
                                crate::infrastructure::local::avatar_cache::clear_account_disk_caches(
                                    &account_id,
                                );
                            })
                            .await;
                    }
                    self.write_named(|txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                        let removed =
                            store.delete(txn, "metadata", super::ACCOUNT_CLEAR_PROGRESS_KEY)?;
                        Ok(((), removed))
                    })
                    .await?;
                    return Ok(());
                }
            }
        }
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(super) async fn start_account_data_clear(&self) -> Result<(), AppError> {
        self.write_named(|txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            if store
                .get_for_update(txn, "metadata", super::ACCOUNT_CLEAR_PROGRESS_KEY)?
                .is_some()
            {
                return Ok(((), false));
            }
            let remaining_databases = superior_local_persistence::DATABASE_NAMES
                .iter()
                .copied()
                .filter(|database| *database != "metadata" && *database != "identity_keys")
                .map(str::to_owned)
                .collect();
            let progress = super::AccountClearProgress {
                account_id: metadata_in_write(txn, store, CURRENT_USER_METADATA_KEY)?,
                phase: super::AccountClearPhase::Databases,
                remaining_databases,
            };
            store.put(
                txn,
                "metadata",
                super::ACCOUNT_CLEAR_PROGRESS_KEY,
                &encode_record(&progress)?,
            )?;
            Ok(((), true))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(super) async fn advance_account_data_clear(&self) -> Result<AccountClearStep, AppError> {
        self.write_named(|txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let Some(encoded) =
                store.get_for_update(txn, "metadata", super::ACCOUNT_CLEAR_PROGRESS_KEY)?
            else {
                return Ok((AccountClearStep::Complete, false));
            };
            let mut progress: super::AccountClearProgress = decode_record(encoded)?;
            let step = match progress.phase {
                super::AccountClearPhase::Databases => {
                    let Some(database_name) = progress.remaining_databases.first().cloned() else {
                        progress.phase = super::AccountClearPhase::ProfileCards;
                        return put_account_clear_progress(
                            txn,
                            store,
                            progress,
                            AccountClearStep::Continue,
                        );
                    };
                    if let Some(database) = superior_local_persistence::DATABASE_NAMES
                        .iter()
                        .copied()
                        .find(|candidate| *candidate == database_name)
                    {
                        let complete = clear_database_in_write(txn, store, database)?;
                        if complete {
                            progress.remaining_databases.remove(0);
                        }
                    } else {
                        // A database removed in a newer schema must not leave
                        // a permanent clear marker from an older binary.
                        progress.remaining_databases.remove(0);
                    }
                    AccountClearStep::Continue
                }
                super::AccountClearPhase::ProfileCards => {
                    if clear_metadata_prefix_chunk_in_write(txn, store, b"profile_card:")? {
                        progress.phase = super::AccountClearPhase::CalendarCounts;
                    }
                    AccountClearStep::Continue
                }
                super::AccountClearPhase::CalendarCounts => {
                    if clear_metadata_prefix_chunk_in_write(txn, store, b"calendar_gram_count\0")? {
                        progress.phase = super::AccountClearPhase::MetadataKeys;
                    }
                    AccountClearStep::Continue
                }
                super::AccountClearPhase::MetadataKeys => {
                    clear_metadata_account_keys_in_write(txn, store)?;
                    progress.phase = super::AccountClearPhase::IdentityKeys;
                    AccountClearStep::Continue
                }
                super::AccountClearPhase::IdentityKeys => {
                    if clear_database_in_write(txn, store, "identity_keys")? {
                        progress.phase = super::AccountClearPhase::AvatarFiles;
                    }
                    AccountClearStep::Continue
                }
                super::AccountClearPhase::AvatarFiles => {
                    return Ok((
                        AccountClearStep::ClearAvatarCache(progress.account_id),
                        false,
                    ));
                }
            };
            put_account_clear_progress(txn, store, progress, step)
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn save_conversations(
        &self,
        conversations: Vec<Conversation>,
    ) -> Result<(), AppError> {
        if conversations.is_empty() {
            return Ok(());
        }
        let mut remaining = conversations.into_iter();
        let mut pending = None;
        loop {
            let mut conversation_chunk = Vec::with_capacity(CONVERSATION_SAVE_CHUNK_SIZE);
            let mut estimated_bytes = 0usize;
            while conversation_chunk.len() < CONVERSATION_SAVE_CHUNK_SIZE {
                let Some(conversation) = pending.take().or_else(|| remaining.next()) else {
                    break;
                };
                let row_bytes = estimate_conversation_write_bytes(&conversation)?;
                if !conversation_chunk.is_empty()
                    && estimated_bytes.saturating_add(row_bytes) > CONVERSATION_SAVE_CHUNK_BYTES
                {
                    pending = Some(conversation);
                    break;
                }
                estimated_bytes = estimated_bytes.saturating_add(row_bytes);
                conversation_chunk.push(conversation);
                if estimated_bytes >= CONVERSATION_SAVE_CHUNK_BYTES {
                    break;
                }
            }
            if conversation_chunk.is_empty() {
                break;
            }
            let trace_context = crate::startup_trace::enabled().then(|| {
                (
                    conversation_chunk
                        .iter()
                        .map(|conversation| conversation.id.clone())
                        .collect::<Vec<_>>(),
                    estimated_bytes,
                    crate::startup_trace::next_operation("save-conversation-chunk"),
                )
            });
            let prepared = self
                .read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
                    let mut prepared = Vec::with_capacity(conversation_chunk.len());
                    for mut conversation in conversation_chunk {
                        recover_direct_application_title_read(txn, store, &mut conversation)?;
                        let latest =
                            latest_timeline_messages_read(txn, store, &conversation.id, 1)?
                                .into_iter()
                                .next();
                        prepared.push((conversation, latest));
                    }
                    Ok(prepared)
                })
                .await?;
            let row_trace_operation = trace_context
                .as_ref()
                .map(|(_, _, operation)| operation.clone());
            let write_result = self
                .write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                    // Read and update the clear-history tombstones in the same
                    // write transaction as the catalog rows. A remote catalog
                    // response prepared before a local clear must not restore
                    // stale history after that clear commits.
                    let current_cleared =
                        metadata_in_write(txn, store, LOCALLY_CLEARED_CHAT_HISTORIES_KEY)?;
                    let mut working_cleared: HashMap<String, i64> = current_cleared
                        .and_then(|value| serde_json::from_str(&value).ok())
                        .unwrap_or_default();
                    let mut changed = false;
                    let mut cleared_changed = false;
                    for (mut conversation, latest_message) in prepared.iter().cloned() {
                        let chat_id = conversation.id.clone();
                        let row_result = (|| {
                            if let Some(cleared_until) =
                                working_cleared.get(&conversation.id).copied()
                            {
                                let newest_ms = conversation
                                    .last_message_at
                                    .as_deref()
                                    .and_then(datetime_millis);
                                if newest_ms.is_none_or(|timestamp| timestamp <= cleared_until) {
                                    return delete_conversation_in_write(
                                        txn,
                                        store,
                                        &conversation.id,
                                    );
                                }
                                working_cleared.remove(&conversation.id);
                                cleared_changed = true;
                            }
                            let primary = identity_key_in_write(
                                txn,
                                store,
                                "conversation",
                                conversation.id.as_bytes(),
                                true,
                            )?
                            .ok_or(StoreError::WriterClosed)?;
                            let previous =
                                conversation_record_by_primary_write(txn, store, &primary)?;
                            merge_conversation_projection(
                                &mut conversation,
                                previous.as_ref(),
                                latest_message.as_ref(),
                            );
                            let record = build_conversation_record(conversation, previous.as_ref());
                            match previous.as_ref() {
                                Some(old) => update_conversation_record(
                                    txn,
                                    store,
                                    &record.conversation.id,
                                    old,
                                    &record,
                                ),
                                None => {
                                    store_conversation_record(txn, store, record)?;
                                    Ok(true)
                                }
                            }
                        })();
                        match row_result {
                            Ok(row_changed) => changed |= row_changed,
                            Err(error) => {
                                if matches!(&error, StoreError::WriteTooLarge { .. })
                                    && let Some(operation) = row_trace_operation.as_deref()
                                {
                                    trace_conversation_store_write_limit(
                                        operation,
                                        "save_conversations",
                                        Some(&chat_id),
                                        "conversation_record",
                                        &error,
                                    );
                                }
                                return Err(error);
                            }
                        }
                    }
                    if cleared_changed {
                        let snapshot =
                            serde_json::to_string(&working_cleared).map_err(|error| {
                                rejected("chat_history_cache_encode", error.to_string())
                            })?;
                        put_metadata(txn, store, LOCALLY_CLEARED_CHAT_HISTORIES_KEY, &snapshot)?;
                    }
                    Ok(((changed, cleared_changed), changed || cleared_changed))
                })
                .await;
            if let Err(error) = &write_result
                && error.code == "local_store_write_too_large"
                && let Some((candidate_chat_ids, estimated_bytes, operation)) =
                    trace_context.as_ref()
            {
                let fields = format!(
                    "write=save_conversations candidate_chat_ids={candidate_chat_ids:?} estimated_chunk_bytes={estimated_bytes} code={} {}",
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
            write_result?;
        }
        Ok(())
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn set_catalog_page_order(
        &self,
        ids: Vec<String>,
        reset_snapshot: bool,
    ) -> Result<(), AppError> {
        let trace_operation = crate::startup_trace::enabled()
            .then(|| crate::startup_trace::next_operation("set-catalog-page-order"));
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let mut changed = false;
            if reset_snapshot {
                let mut cursor: Option<Vec<u8>> = None;
                loop {
                    let rows = read_conversation_page_for_update(
                        txn,
                        store,
                        cursor.as_deref(),
                        CONVERSATION_PAGE_SIZE,
                    )?;
                    if rows.is_empty() {
                        break;
                    }
                    let count = rows.len();
                    for (primary, mut record) in rows {
                        cursor = Some(primary.clone());
                        if let Some(order) = record.conversation.catalog_order {
                            let old = record.clone();
                            record.conversation.catalog_order =
                                Some(order.saturating_add(1_000_000));
                            if let Err(error) = update_conversation_record(
                                txn,
                                store,
                                &record.conversation.id,
                                &old,
                                &record,
                            ) {
                                if let Some(operation) = trace_operation.as_deref() {
                                    trace_conversation_store_write_limit(
                                        operation,
                                        "set_catalog_page_order",
                                        Some(&record.conversation.id),
                                        "shift_existing_catalog_order",
                                        &error,
                                    );
                                }
                                return Err(error);
                            }
                            changed = true;
                        }
                    }
                    if count < CONVERSATION_PAGE_SIZE {
                        break;
                    }
                }
            }
            let mut next = if reset_snapshot {
                0
            } else {
                max_catalog_order_read_write(txn, store)?.map_or(0, |order| order.saturating_add(1))
            };
            for id in ids.iter().cloned() {
                let Some(mut record) = conversation_by_id_write(txn, store, &id)? else {
                    next = next.saturating_add(1);
                    continue;
                };
                if reset_snapshot
                    || record
                        .conversation
                        .catalog_order
                        .is_none_or(|order| order >= 1_000_000)
                {
                    let old = record.clone();
                    record.conversation.catalog_order = Some(next);
                    if let Err(error) = update_conversation_record(txn, store, &id, &old, &record) {
                        if let Some(operation) = trace_operation.as_deref() {
                            trace_conversation_store_write_limit(
                                operation,
                                "set_catalog_page_order",
                                Some(&id),
                                "assign_catalog_order",
                                &error,
                            );
                        }
                        return Err(error);
                    }
                    changed = true;
                }
                next = next.saturating_add(1);
            }
            Ok(((), changed))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn conversations_for_ids(
        &self,
        ids: Vec<String>,
    ) -> Result<Vec<Conversation>, AppError> {
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            let mut conversations = Vec::with_capacity(ids.len());
            for id in &ids {
                if let Some(record) = conversation_by_id_read(txn, store, id)?
                    && conversation_is_visible(&record)
                {
                    conversations.push(project_conversation_read(txn, store, record)?);
                }
            }
            Ok(conversations)
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn save_conversation_if_missing(
        &self,
        conversation: Conversation,
    ) -> Result<(), AppError> {
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            if conversation_by_id_write(txn, store, &conversation.id)?.is_some() {
                return Ok(((), false));
            }
            let record = build_conversation_record(conversation.clone(), None);
            store_conversation_record(txn, store, record)?;
            Ok(((), true))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn save_channel_conversations(
        &self,
        conversations: Vec<Conversation>,
    ) -> Result<(), AppError> {
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let mut changed = false;
            for conversation in conversations.iter().cloned() {
                let old = conversation_by_id_write(txn, store, &conversation.id)?;
                if let Some(old) = old.as_ref() {
                    let mut record = old.clone();
                    record.conversation.title = conversation.title;
                    record.conversation.chat_type = "channel".to_owned();
                    record.search_title = normalize_search(&record.conversation.title);
                    changed |= update_conversation_record(
                        txn,
                        store,
                        &record.conversation.id,
                        old,
                        &record,
                    )?;
                } else {
                    let mut record = pending_conversation_record(conversation.id);
                    record.conversation.title = conversation.title;
                    record.conversation.chat_type = "channel".to_owned();
                    record.search_title = normalize_search(&record.conversation.title);
                    record.search_preview.clear();
                    store_conversation_record(txn, store, record)?;
                    changed = true;
                }
            }
            Ok(((), changed))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn update_conversation_preview(
        &self,
        chat_id: String,
        preview: String,
        created_at: String,
    ) -> Result<(), AppError> {
        let message = self
            .read_named({
                let lookup_chat_id = chat_id.clone();
                let lookup_created_at = created_at.clone();
                move |txn: &ReadTransaction<'_>, store: &LocalStore| {
                    latest_matching_message_read(txn, store, &lookup_chat_id, |message| {
                        message.created_at.as_str() == lookup_created_at.as_str()
                    })
                }
            })
            .await?;
        let fallback_sender = if let Some(message) = message.as_ref() {
            self.read_named({
                let chat_id = chat_id.clone();
                let sender_id = message.sender_id.clone();
                move |txn: &ReadTransaction<'_>, store: &LocalStore| {
                    let Some(sender_id) = sender_id else {
                        return Ok(None);
                    };
                    let Some(record) = conversation_by_id_read(txn, store, &chat_id)? else {
                        return Ok(None);
                    };
                    Ok(record
                        .conversation
                        .avatar_members
                        .iter()
                        .find(|member| same_user(&member.user_id, &sender_id))
                        .and_then(|member| member.display_name.clone()))
                }
            })
            .await?
        } else {
            None
        };
        let is_group = self
            .read_named({
                let chat_id = chat_id.clone();
                move |txn: &ReadTransaction<'_>, store: &LocalStore| {
                    Ok(
                        conversation_by_id_read(txn, store, &chat_id)?.is_none_or(|record| {
                            !record
                                .conversation
                                .chat_type
                                .eq_ignore_ascii_case("oneOnOne")
                        }),
                    )
                }
            })
            .await?;
        let effective_preview = message
            .as_ref()
            .map(|message| {
                message.sidebar_preview_with_group_sender(is_group, fallback_sender.as_deref())
            })
            .unwrap_or(preview);
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let Some(mut record) = conversation_by_id_write(txn, store, &chat_id)? else {
                return Ok(((), false));
            };
            if record
                .conversation
                .last_message_at
                .as_deref()
                .is_some_and(|previous| {
                    compare_times(&created_at, previous) == Ordering::Less
                        || (created_at == previous
                            && !record.conversation.preview.trim().is_empty())
                })
            {
                return Ok(((), false));
            }
            let old = record.clone();
            record.conversation.preview = effective_preview.clone();
            record.conversation.last_message_at = Some(created_at.clone());
            record.search_preview = normalize_search(&record.conversation.preview);
            update_conversation_record(txn, store, &chat_id, &old, &record)?;
            Ok(((), true))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn clear_local_read_overrides(&self) -> Result<(), AppError> {
        self.write_named(|txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let mut changed = false;
            loop {
                // `Some(false)` overrides use state byte zero, so the reset
                // walks only the index entries that must actually be cleared.
                let rows = store.range_for_update(
                    txn,
                    "conversations_by_unread_override",
                    &[0],
                    &[1],
                    CONVERSATION_PAGE_SIZE,
                )?;
                if rows.is_empty() {
                    break;
                }
                let count = rows.len();
                for (key, primary) in rows {
                    if let Some(mut record) =
                        conversation_record_by_primary_write(txn, store, &primary)?
                    {
                        if record.unread_override == Some(false) {
                            let old = record.clone();
                            record.unread_override = None;
                            changed |= update_conversation_record(
                                txn,
                                store,
                                &record.conversation.id,
                                &old,
                                &record,
                            )?;
                        } else {
                            store.delete(txn, "conversations_by_unread_override", &key)?;
                        }
                    } else {
                        store.delete(txn, "conversations_by_unread_override", &key)?;
                    }
                }
                if count < CONVERSATION_PAGE_SIZE {
                    break;
                }
            }
            Ok(((), changed))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn mark_conversation_read(&self, chat_id: String) -> Result<(), AppError> {
        let latest = self
            .read_named({
                let lookup_chat_id = chat_id.clone();
                move |txn: &ReadTransaction<'_>, store: &LocalStore| {
                    Ok(
                        latest_timeline_messages_read(txn, store, &lookup_chat_id, 1)?
                            .into_iter()
                            .next(),
                    )
                }
            })
            .await?;
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let Some(mut record) = conversation_by_id_write(txn, store, &chat_id)? else {
                return Ok(((), false));
            };
            let old = record.clone();
            let provider_marker = record.conversation.last_read_at.as_deref();
            let local_marker = latest.as_ref().map(|message| message.created_at.as_str());
            let last_read_at = match (provider_marker, local_marker) {
                (Some(provider), Some(local))
                    if compare_times(provider, local) == Ordering::Greater =>
                {
                    Some(provider.to_owned())
                }
                (_, Some(local)) => Some(local.to_owned()),
                (Some(provider), None) => Some(provider.to_owned()),
                (None, None) => None,
            };
            record.conversation.is_unread = Some(false);
            record.unread_override = Some(false);
            if let Some(last_read_at) = last_read_at.as_ref() {
                record.conversation.last_read_at = Some(last_read_at.clone());
            }
            update_conversation_record(txn, store, &chat_id, &old, &record)?;
            Ok(((), true))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn mark_conversation_unread(&self, chat_id: String) -> Result<(), AppError> {
        self.mark_conversation_unread_at(chat_id, None).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn mark_conversation_unread_at(
        &self,
        chat_id: String,
        last_read_at: Option<String>,
    ) -> Result<(), AppError> {
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let Some(mut record) = conversation_by_id_write(txn, store, &chat_id)? else {
                return Ok(((), false));
            };
            let old = record.clone();
            record.conversation.is_unread = Some(true);
            record.unread_override = Some(true);
            if let Some(last_read_at) = last_read_at.as_ref() {
                record.conversation.last_read_at = Some(last_read_at.clone());
            }
            update_conversation_record(txn, store, &chat_id, &old, &record)?;
            Ok(((), true))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(super) async fn prepare_hidden_channel_history(
        &self,
        id: String,
        name: String,
    ) -> Result<(), AppError> {
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            if let Some(mut record) = conversation_by_id_write(txn, store, &id)? {
                let old = record.clone();
                record.conversation.title = name.clone();
                record.conversation.chat_type = "channel".to_owned();
                record.hidden = true;
                update_conversation_record(txn, store, &id, &old, &record)?;
            } else {
                let mut record = pending_conversation_record(id.clone());
                record.conversation.title = name.clone();
                record.conversation.chat_type = "channel".to_owned();
                record.hidden = true;
                store_conversation_record(txn, store, record)?;
            }
            Ok(((), true))
        })
        .await
    }
}

fn estimate_conversation_write_bytes(conversation: &Conversation) -> Result<usize, AppError> {
    let record = build_conversation_record(conversation.clone(), None);
    let encoded_bytes = encode_record(&record)
        .map_err(|error| app_store_error(&error))?
        .len();
    let estimated = encoded_bytes.saturating_mul(2).saturating_add(4096);
    if estimated > CONVERSATION_SAVE_MAX_ROW_BYTES {
        if crate::startup_trace::enabled() {
            let operation = crate::startup_trace::next_operation("save-conversation-row");
            let fields = format!(
                "write=save_conversations chat_id={:?} encoded_row_bytes={encoded_bytes} estimated_write_bytes={estimated} limit_bytes={CONVERSATION_SAVE_MAX_ROW_BYTES} code=local_store_write_too_large",
                conversation.id
            );
            eprintln!("[chat-sync-write-limit] op={operation} {fields}");
            crate::startup_trace::event(
                "chat_sync_write_limit_exceeded",
                crate::startup_trace::generation(),
                &operation,
                &fields,
            );
        }
        return Err(AppError::new(
            "local_store_write_too_large",
            format!(
                "write_limit=conversation_row limit_value={CONVERSATION_SAVE_MAX_ROW_BYTES} encoded_row_bytes={encoded_bytes} estimated_write_bytes={estimated}"
            ),
        ));
    }
    Ok(estimated)
}

fn trace_conversation_store_write_limit(
    operation: &str,
    write_name: &'static str,
    chat_id: Option<&str>,
    stage: &'static str,
    error: &StoreError,
) {
    if !crate::startup_trace::enabled() || !matches!(error, StoreError::WriteTooLarge { .. }) {
        return;
    }
    let chat_id = chat_id
        .map(|id| format!(" chat_id={id:?}"))
        .unwrap_or_default();
    let fields = format!(
        "write={write_name}{chat_id} stage={stage} code=local_store_write_too_large {error}"
    );
    eprintln!("[chat-sync-write-limit] op={operation} {fields}");
    crate::startup_trace::event(
        "chat_sync_write_limit_exceeded",
        crate::startup_trace::generation(),
        operation,
        &fields,
    );
}

fn rejected(code: &str, message: impl Into<String>) -> StoreError {
    StoreError::Rejected {
        code: code.to_owned(),
        message: message.into(),
    }
}

fn index_count(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    database: &'static str,
) -> Result<usize, StoreError> {
    const BATCH: usize = 10_000;
    let end = [u8::MAX; 480];
    let mut after: Option<Vec<u8>> = None;
    let mut count = 0usize;
    loop {
        let rows = match after.as_deref() {
            Some(cursor) => store.range_after(txn, database, cursor, &end, BATCH)?,
            None => store.range(txn, database, &[], &end, BATCH)?,
        };
        if rows.is_empty() {
            break;
        }
        let length = rows.len();
        after = rows.last().map(|(key, _)| key.clone());
        count = count.saturating_add(length);
        if length < BATCH {
            break;
        }
    }
    Ok(count)
}

fn activity_page_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    database: &'static str,
    offset: usize,
    limit: usize,
) -> Result<(Vec<Conversation>, bool), StoreError> {
    const MAX_BATCH: usize = 512;
    let batch_size = limit.saturating_add(1).clamp(1, MAX_BATCH);
    let wanted = offset.saturating_add(limit.saturating_add(1));
    let end = [u8::MAX; 480];
    let mut after: Option<Vec<u8>> = None;
    let mut seen = 0usize;
    let mut items = Vec::with_capacity(limit.saturating_add(1).min(1024));
    while seen < wanted {
        let rows = match after.as_deref() {
            Some(cursor) => store.range_after(txn, database, cursor, &end, batch_size)?,
            None => store.range(txn, database, &[], &end, batch_size)?,
        };
        if rows.is_empty() {
            break;
        }
        let length = rows.len();
        after = rows.last().map(|(key, _)| key.clone());
        for (_, primary) in rows {
            let Some(record) = conversation_record_by_primary_read(txn, store, &primary)? else {
                continue;
            };
            seen = seen.saturating_add(1);
            if seen > offset {
                items.push(project_conversation_read(txn, store, record)?);
                if items.len() >= limit.saturating_add(1) {
                    break;
                }
            }
            if seen >= wanted {
                break;
            }
        }
        if items.len() >= limit.saturating_add(1) || length < batch_size {
            break;
        }
    }
    let has_more = items.len() > limit;
    items.truncate(limit);
    Ok((items, has_more))
}

fn scan_conversations_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    mut visit: impl FnMut(&StoredConversationRecord) -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    const BATCH: usize = 512;
    let end = [u8::MAX; 480];
    let mut after: Option<Vec<u8>> = None;
    loop {
        let rows = match after.as_deref() {
            Some(cursor) => store.range_after(txn, "conversations", cursor, &end, BATCH)?,
            None => store.range(txn, "conversations", &[], &end, BATCH)?,
        };
        if rows.is_empty() {
            break;
        }
        let length = rows.len();
        for (primary, encoded) in &rows {
            after = Some(primary.clone());
            let record: StoredConversationRecord = decode_record(encoded)?;
            visit(&record)?;
        }
        if length < BATCH {
            break;
        }
    }
    Ok(())
}

fn read_conversation_page_for_update(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    after: Option<&[u8]>,
    limit: usize,
) -> Result<Vec<(Vec<u8>, StoredConversationRecord)>, StoreError> {
    let end = [u8::MAX; 480];
    let rows = match after {
        Some(cursor) => store.range_after_for_update(txn, "conversations", cursor, &end, limit)?,
        None => store.range_for_update(txn, "conversations", &[], &end, limit)?,
    };
    rows.into_iter()
        .map(|(key, encoded)| Ok((key, decode_record(&encoded)?)))
        .collect()
}

fn max_catalog_order_read_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
) -> Result<Option<i64>, StoreError> {
    let rows = store.range_for_update(txn, "conversations_by_catalog_order", &[0], &[1], 1)?;
    let Some((key, _)) = rows.first() else {
        return Ok(None);
    };
    let Some(bytes) = key.get(1..9) else {
        return Ok(None);
    };
    let mut sortable = [0; 8];
    for (target, source) in sortable.iter_mut().zip(bytes) {
        *target = !source;
    }
    let encoded = i64::from_be_bytes(sortable) ^ (1_i64 << 63);
    Ok(Some(encoded))
}

fn hidden_chat_ids_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
) -> Result<HashSet<String>, StoreError> {
    const BATCH: usize = 512;
    let end = [u8::MAX; 480];
    let mut after: Option<Vec<u8>> = None;
    let mut ids = HashSet::new();
    loop {
        let rows = match after.as_deref() {
            Some(cursor) => {
                store.range_after(txn, "conversations_by_hidden", cursor, &end, BATCH)?
            }
            None => store.range(txn, "conversations_by_hidden", &[], &end, BATCH)?,
        };
        if rows.is_empty() {
            break;
        }
        let length = rows.len();
        for (key, primary) in &rows {
            after = Some(key.clone());
            if let Some(record) = conversation_record_by_primary_read(txn, store, primary)? {
                ids.insert(record.conversation.id);
            }
        }
        if length < BATCH {
            break;
        }
    }
    Ok(ids)
}

fn read_id_rotation(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    after_id: &str,
    priority_id: Option<&str>,
    limit: usize,
    after_cursor: bool,
    ids: &mut Vec<String>,
) -> Result<(), StoreError> {
    // Use a synthetic maximum primary suffix so a missing/deleted cursor ID
    // still rotates lexically at its position. Resolving only stored IDs would
    // restart at the first row after a chat was removed during reconciliation.
    let cursor_key = (!after_id.is_empty()).then(|| {
        let primary_len = identity_prefix("conversation", b"").len() + 8;
        conversation_id_key(after_id, &vec![u8::MAX; primary_len])
    });
    let end = [u8::MAX; 480];
    let rows = match (after_cursor, cursor_key.as_deref()) {
        (true, Some(cursor)) => {
            store.range_after(txn, "conversations_by_id", cursor, &end, limit)?
        }
        (true, None) => store.range(txn, "conversations_by_id", &[], &end, limit)?,
        (false, Some(cursor)) => {
            let upper = prefix_successor(cursor).unwrap_or_else(|| end.to_vec());
            store.range(txn, "conversations_by_id", &[], &upper, limit)?
        }
        (false, None) => Vec::new(),
    };
    for (_, primary) in rows {
        let Some(record) = conversation_record_by_primary_read(txn, store, &primary)? else {
            continue;
        };
        let id = record.conversation.id;
        if id == "48:notes" || priority_id == Some(id.as_str()) || ids.contains(&id) {
            continue;
        }
        ids.push(id);
    }
    Ok(())
}

fn put_account_clear_progress(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    progress: super::AccountClearProgress,
    step: AccountClearStep,
) -> Result<(AccountClearStep, bool), StoreError> {
    store.put(
        txn,
        "metadata",
        super::ACCOUNT_CLEAR_PROGRESS_KEY,
        &encode_record(&progress)?,
    )?;
    Ok((step, true))
}

pub(super) fn clear_database_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    database: &'static str,
) -> Result<bool, StoreError> {
    let end = [u8::MAX; 480];
    let rows = store.range_for_update(txn, database, &[], &end, ACCOUNT_CLEAR_BATCH)?;
    let complete = rows.len() < ACCOUNT_CLEAR_BATCH;
    for (key, _) in &rows {
        store.delete(txn, database, key)?;
    }
    Ok(complete)
}

fn clear_metadata_prefix_chunk_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    prefix: &[u8],
) -> Result<bool, StoreError> {
    let end = prefix_successor(prefix).unwrap_or_else(|| vec![u8::MAX; 480]);
    let rows = store.range_for_update(txn, "metadata", prefix, &end, ACCOUNT_CLEAR_BATCH)?;
    let complete = rows.len() < ACCOUNT_CLEAR_BATCH;
    for (key, _) in &rows {
        store.delete(txn, "metadata", key)?;
    }
    Ok(complete)
}

pub(super) fn clear_metadata_account_keys_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
) -> Result<(), StoreError> {
    const ACCOUNT_KEYS: &[&str] = &[
        CURRENT_USER_METADATA_KEY,
        "last_selected_chat_id",
        CHAT_SECTIONS_METADATA_KEY,
        "current_user_profile",
        super::RICH_MEDIA_RECENT_EMOJI_KEY,
        super::RICH_MEDIA_RECENT_STICKER_KEY,
        "media_scan_v1",
        "media_scan_v2",
        "media_scan_v4",
        "media_reply_scan_v3",
        "media_epoch",
        super::messages::MESSAGE_CACHE_SIZE_METADATA_KEY,
        super::messages::OUTBOX_SIZE_METADATA_KEY,
        LOCALLY_CLEARED_CHAT_HISTORIES_KEY,
        "profile_photo_splash_hydration_account",
        ACTIVITY_FEED_SNAPSHOT_KEY,
    ];
    for key in ACCOUNT_KEYS {
        store.delete(txn, "metadata", key.as_bytes())?;
    }
    Ok(())
}

fn put_metadata(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    key: &str,
    value: &str,
) -> Result<bool, StoreError> {
    let encoded = encode_record(&value)?;
    let changed = store
        .get_for_update(txn, "metadata", key.as_bytes())?
        .is_none_or(|previous| previous != encoded.as_slice());
    if changed {
        store.put(txn, "metadata", key.as_bytes(), &encoded)?;
    }
    Ok(changed)
}

fn read_chat_sections(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
) -> Result<Vec<crate::domain::chat_section::ChatSection>, StoreError> {
    let Some(raw) = metadata_in_read(txn, store, CHAT_SECTIONS_METADATA_KEY)? else {
        return Ok(Vec::new());
    };
    serde_json::from_str(&raw)
        .map_err(|error| rejected("chat_sections_cache_invalid", error.to_string()))
}

fn conversation_primary_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
) -> Result<Option<Vec<u8>>, StoreError> {
    identity_key_in_read(txn, store, "conversation", chat_id.as_bytes())
}

fn conversation_primary_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
    create: bool,
) -> Result<Option<Vec<u8>>, StoreError> {
    identity_key_in_write(txn, store, "conversation", chat_id.as_bytes(), create)
}

fn conversation_by_id_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
) -> Result<Option<StoredConversationRecord>, StoreError> {
    let Some(primary) = conversation_primary_read(txn, store, chat_id)? else {
        return Ok(None);
    };
    conversation_record_by_primary_read(txn, store, &primary)
}

fn conversation_by_id_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
) -> Result<Option<StoredConversationRecord>, StoreError> {
    let Some(primary) = conversation_primary_write(txn, store, chat_id, false)? else {
        return Ok(None);
    };
    conversation_record_by_primary_write(txn, store, &primary)
}

fn conversation_record_by_primary_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    primary: &[u8],
) -> Result<Option<StoredConversationRecord>, StoreError> {
    store
        .get(txn, "conversations", primary)?
        .map(decode_record::<StoredConversationRecord>)
        .transpose()
}

fn conversation_record_by_primary_write(
    txn: &WriteTransaction<'_>,
    store: &LocalStore,
    primary: &[u8],
) -> Result<Option<StoredConversationRecord>, StoreError> {
    store
        .get_for_update(txn, "conversations", primary)?
        .map(decode_record::<StoredConversationRecord>)
        .transpose()
}

fn conversation_is_visible(record: &StoredConversationRecord) -> bool {
    !record.hidden
        && !record.hidden_by_provider
        && !matches!(
            record.conversation.chat_type.as_str(),
            "channel" | "pending"
        )
}

fn conversation_is_global_search_type(record: &StoredConversationRecord) -> bool {
    matches!(
        record.conversation.chat_type.as_str(),
        "oneOnOne" | "group" | "meeting"
    )
}

fn conversation_is_badge_eligible(record: &StoredConversationRecord) -> bool {
    let id = record.conversation.id.to_ascii_lowercase();
    matches!(
        record
            .conversation
            .chat_type
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "oneonone" | "group" | "meeting"
    ) && !record.hidden
        && !record.hidden_by_provider
        && id != "48:notifications"
        && id != "48:notes"
        && !id.ends_with("@thread.tacv2")
        && record.conversation.is_unread == Some(true)
        && !record.conversation.muted
}

fn activity_time(conversation: &Conversation) -> Option<i64> {
    conversation
        .effective_activity_at
        .as_deref()
        .and_then(datetime_millis)
}

fn recent_time(conversation: &Conversation) -> Option<i64> {
    conversation
        .effective_activity_at
        .as_deref()
        .or(conversation.last_message_at.as_deref())
        .and_then(datetime_millis)
}

fn conversation_activity_key(record: &StoredConversationRecord, primary: &[u8]) -> Vec<u8> {
    let conversation = &record.conversation;
    let activity = activity_time(conversation);
    let mut key = Vec::with_capacity(220 + primary.len());
    key.push(u8::from(activity.is_none()));
    key.extend_from_slice(&descending_i64(activity.unwrap_or_default()));
    key.push(u8::from(conversation.catalog_order.is_none()));
    key.extend_from_slice(&sortable_i64(
        conversation.catalog_order.unwrap_or_default(),
    ));
    push_bounded_component(&mut key, &conversation.id, 160);
    key.extend_from_slice(primary);
    key
}

fn conversation_global_recent_key(record: &StoredConversationRecord, primary: &[u8]) -> Vec<u8> {
    let conversation = &record.conversation;
    let activity = recent_time(conversation);
    let mut key = Vec::with_capacity(360 + primary.len());
    key.push(u8::from(activity.is_none()));
    key.extend_from_slice(&descending_i64(activity.unwrap_or_default()));
    push_bounded_component(&mut key, &conversation.title.to_ascii_lowercase(), 220);
    push_bounded_component(&mut key, &conversation.id, 80);
    key.extend_from_slice(primary);
    key
}

fn conversation_catalog_key(record: &StoredConversationRecord, primary: &[u8]) -> Option<Vec<u8>> {
    let order = record.conversation.catalog_order?;
    let mut key = Vec::with_capacity(180 + primary.len());
    key.push(u8::from(order >= 1_000_000));
    key.extend_from_slice(&descending_i64(order));
    push_bounded_component(&mut key, &record.conversation.id, 160);
    key.extend_from_slice(primary);
    Some(key)
}

fn conversation_id_key(id: &str, primary: &[u8]) -> Vec<u8> {
    let mut key = Vec::with_capacity(220 + primary.len());
    push_bounded_component(&mut key, id, 160);
    key.extend_from_slice(primary);
    key
}

fn conversation_override_key(record: &StoredConversationRecord, primary: &[u8]) -> Option<Vec<u8>> {
    let override_value = record.unread_override?;
    let mut key = Vec::with_capacity(180 + primary.len());
    key.push(u8::from(override_value));
    push_bounded_component(&mut key, &record.conversation.id, 160);
    key.extend_from_slice(primary);
    Some(key)
}

fn push_bounded_component(output: &mut Vec<u8>, value: &str, max_encoded_bytes: usize) {
    let mut encoded = 0usize;
    for byte in value.as_bytes() {
        let needed = if *byte == 0 { 2 } else { 1 };
        if encoded.saturating_add(needed) > max_encoded_bytes {
            break;
        }
        if *byte == 0 {
            output.extend_from_slice(&[0, 0xff]);
        } else {
            output.push(*byte);
        }
        encoded += needed;
    }
    output.extend_from_slice(&[0, 0]);
}

fn conversation_search_grams(record: &StoredConversationRecord) -> Vec<String> {
    let normalized = format!("{} {}", record.search_title, record.search_preview);
    let chars = normalized.chars().collect::<Vec<_>>();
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

fn conversation_member_rows(
    record: &StoredConversationRecord,
) -> Vec<(String, String, Option<String>)> {
    let mut seen = HashSet::new();
    record
        .conversation
        .avatar_members
        .iter()
        .filter_map(|member| {
            let normalized = normalize_presence_id(&member.user_id);
            if normalized.is_empty() || !seen.insert(normalized.clone()) {
                return None;
            }
            Some((
                normalized,
                member.user_id.trim().to_owned(),
                member
                    .display_name
                    .as_deref()
                    .map(str::trim)
                    .map(str::to_owned),
            ))
        })
        .collect()
}

fn member_activity_key(
    person_primary: &[u8],
    activity: Option<i64>,
    conversation_primary: &[u8],
) -> Vec<u8> {
    let mut key = Vec::with_capacity(person_primary.len() + conversation_primary.len() + 11);
    key.extend_from_slice(person_primary);
    key.push(u8::from(activity.is_none()));
    key.extend_from_slice(&descending_i64(activity.unwrap_or_default()));
    key.extend_from_slice(conversation_primary);
    key
}

fn global_person_activity_key(
    activity: Option<i64>,
    normalized_user_id: &str,
    person_primary: &[u8],
) -> Vec<u8> {
    let mut key = Vec::with_capacity(150 + person_primary.len());
    key.push(u8::from(activity.is_none()));
    key.extend_from_slice(&descending_i64(activity.unwrap_or_default()));
    push_bounded_component(&mut key, normalized_user_id, 120);
    key.extend_from_slice(person_primary);
    key
}

fn member_summary_marker(person_primary: &[u8]) -> Vec<u8> {
    let mut key = Vec::with_capacity(person_primary.len() + 1);
    key.extend_from_slice(person_primary);
    key.push(u8::MAX);
    key
}

fn decode_descending_i64(bytes: &[u8]) -> Option<i64> {
    let bytes: [u8; 8] = bytes.try_into().ok()?;
    let mut sortable = [0; 8];
    for (target, source) in sortable.iter_mut().zip(bytes) {
        *target = !source;
    }
    Some(i64::from_be_bytes(sortable) ^ (1_i64 << 63))
}

fn refresh_person_recent_summary_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    person_primary: &[u8],
) -> Result<(), StoreError> {
    let marker = member_summary_marker(person_primary);
    if let Some(encoded) = store.get_for_update(txn, "conversations_by_member_activity", &marker)? {
        let previous_global_key: Vec<u8> = decode_record(encoded)?;
        store.delete(txn, "people_by_recent_activity", &previous_global_key)?;
    }

    // The marker sorts after all ordinary edge rows; using it as an exclusive
    // bound prevents an empty membership set from being mistaken for an edge.
    let edge = store.range_for_update(
        txn,
        "conversations_by_member_activity",
        person_primary,
        &marker,
        1,
    )?;
    let Some((edge_key, encoded)) = edge.first() else {
        store.delete(txn, "conversations_by_member_activity", &marker)?;
        return Ok(());
    };
    let mut activity = member_activity_from_edge_key(person_primary, &edge_key)?;
    let (_, mut original_user_id, display_name): (Vec<u8>, String, Option<String>) =
        decode_record(encoded)?;
    let display_name = if display_name
        .as_deref()
        .is_none_or(|name| name.trim().is_empty())
    {
        if let Some((named_activity, named_user_id, name)) =
            recent_named_member_after_write(txn, store, person_primary, &edge_key, &marker)?
        {
            activity = named_activity;
            original_user_id = named_user_id;
            Some(name)
        } else {
            None
        }
    } else {
        display_name
    };
    let normalized_user_id = normalize_presence_id(&original_user_id);
    let global_key = global_person_activity_key(activity, &normalized_user_id, person_primary);
    let value = encode_record(&(person_primary.to_vec(), original_user_id, display_name))?;
    store.put(txn, "people_by_recent_activity", &global_key, &value)?;
    store.put(
        txn,
        "conversations_by_member_activity",
        &marker,
        &encode_record(&global_key)?,
    )?;
    Ok(())
}

fn member_activity_from_edge_key(
    person_primary: &[u8],
    edge_key: &[u8],
) -> Result<Option<i64>, StoreError> {
    let offset = person_primary.len();
    let flag = *edge_key.get(offset).ok_or_else(|| {
        rejected(
            "conversation_member_index_invalid",
            "Índice de participantes inválido.",
        )
    })?;
    let timestamp = edge_key.get(offset + 1..offset + 9).ok_or_else(|| {
        rejected(
            "conversation_member_index_invalid",
            "Índice de participantes inválido.",
        )
    })?;
    match flag {
        0 => decode_descending_i64(timestamp).map(Some).ok_or_else(|| {
            rejected(
                "conversation_member_index_invalid",
                "Índice de participantes contém um horário inválido.",
            )
        }),
        1 => Ok(None),
        _ => Err(rejected(
            "conversation_member_index_invalid",
            "Índice de participantes contém um marcador inválido.",
        )),
    }
}

fn recent_named_member_after_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    person_primary: &[u8],
    after: &[u8],
    end: &[u8],
) -> Result<Option<(Option<i64>, String, String)>, StoreError> {
    const PAGE_SIZE: usize = 128;
    let mut cursor = after.to_vec();
    loop {
        let page = store.range_after_for_update(
            txn,
            "conversations_by_member_activity",
            &cursor,
            end,
            PAGE_SIZE,
        )?;
        if page.is_empty() {
            return Ok(None);
        }
        cursor = page.last().map(|(key, _)| key.clone()).unwrap_or(cursor);
        for (key, encoded) in &page {
            let (_, user_id, display_name): (Vec<u8>, String, Option<String>) =
                decode_record(encoded)?;
            if let Some(name) = display_name.filter(|name| !name.trim().is_empty()) {
                return Ok(Some((
                    member_activity_from_edge_key(person_primary, key)?,
                    user_id,
                    name,
                )));
            }
        }
        if page.len() < PAGE_SIZE {
            return Ok(None);
        }
        // All rows in this bounded range share the person prefix. Keep the
        // parameter in the helper contract so callers cannot accidentally
        // scan a different member's edges.
        if !cursor.starts_with(person_primary) {
            return Ok(None);
        }
    }
}

fn put_conversation_core_indexes(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    primary: &[u8],
    record: &StoredConversationRecord,
) -> Result<(), StoreError> {
    let id_key = conversation_id_key(&record.conversation.id, primary);
    if conversation_is_visible(record) {
        store.put(txn, "conversations_by_id", &id_key, primary)?;
        let activity_key = conversation_activity_key(record, primary);
        store.put(txn, "conversations_by_activity", &activity_key, primary)?;
        if record.conversation.chat_type == "meeting" {
            store.put(
                txn,
                "conversations_by_meeting_activity",
                &activity_key,
                primary,
            )?;
        }
        if record
            .conversation
            .catalog_order
            .is_some_and(|order| order < 1_000_000)
        {
            store.put(
                txn,
                "conversations_by_reconciliation",
                &activity_key,
                primary,
            )?;
        }
    }
    if record.hidden || record.hidden_by_provider {
        store.put(txn, "conversations_by_hidden", &id_key, primary)?;
    }
    if conversation_is_badge_eligible(record) {
        store.put(txn, "conversations_by_badge", &id_key, primary)?;
    }
    if let Some(catalog_key) = conversation_catalog_key(record, primary) {
        store.put(txn, "conversations_by_catalog_order", &catalog_key, primary)?;
    }
    if conversation_is_global_search_type(record) {
        let recent_key = conversation_global_recent_key(record, primary);
        store.put(txn, "conversations_by_global_recent", &recent_key, primary)?;
    }
    if let Some(override_key) = conversation_override_key(record, primary) {
        store.put(
            txn,
            "conversations_by_unread_override",
            &override_key,
            primary,
        )?;
    }
    Ok(())
}

fn put_conversation_search_grams(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    primary: &[u8],
    record: &StoredConversationRecord,
) -> Result<(), StoreError> {
    for gram in conversation_search_grams(record) {
        let mut posting = vec![b'c'];
        push_string_component(&mut posting, &gram);
        posting.extend_from_slice(primary);
        store.put(txn, "search_terms", &posting, primary)?;
        let mut reverse = primary.to_vec();
        reverse.push(b'c');
        push_string_component(&mut reverse, &gram);
        store.put(txn, "search_terms_by_message", &reverse, primary)?;
    }
    Ok(())
}

fn put_conversation_member_activity(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    primary: &[u8],
    record: &StoredConversationRecord,
) -> Result<(), StoreError> {
    let activity = recent_time(&record.conversation);
    if conversation_is_global_search_type(record) {
        for (normalized, original_id, display_name) in conversation_member_rows(record) {
            let Some(person_primary) = identity_key_in_write(
                txn,
                store,
                "conversation_member",
                normalized.as_bytes(),
                true,
            )?
            else {
                continue;
            };
            let value = encode_record(&(primary.to_vec(), original_id, display_name))?;
            let by_member = member_activity_key(&person_primary, activity, primary);
            store.put(txn, "conversations_by_member_activity", &by_member, &value)?;
            refresh_person_recent_summary_in_write(txn, store, &person_primary)?;
        }
    }
    Ok(())
}

fn put_conversation_indexes(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    primary: &[u8],
    record: &StoredConversationRecord,
) -> Result<(), StoreError> {
    put_conversation_core_indexes(txn, store, primary, record)?;
    put_conversation_search_grams(txn, store, primary, record)?;
    put_conversation_member_activity(txn, store, primary, record)
}

fn remove_conversation_core_indexes(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    primary: &[u8],
    record: &StoredConversationRecord,
) -> Result<(), StoreError> {
    let id_key = conversation_id_key(&record.conversation.id, primary);
    store.delete(txn, "conversations_by_id", &id_key)?;
    let activity_key = conversation_activity_key(record, primary);
    store.delete(txn, "conversations_by_activity", &activity_key)?;
    store.delete(txn, "conversations_by_meeting_activity", &activity_key)?;
    store.delete(txn, "conversations_by_reconciliation", &activity_key)?;
    store.delete(txn, "conversations_by_hidden", &id_key)?;
    store.delete(txn, "conversations_by_badge", &id_key)?;
    if let Some(key) = conversation_catalog_key(record, primary) {
        store.delete(txn, "conversations_by_catalog_order", &key)?;
    }
    if conversation_is_global_search_type(record) {
        store.delete(
            txn,
            "conversations_by_global_recent",
            &conversation_global_recent_key(record, primary),
        )?;
    }
    if let Some(key) = conversation_override_key(record, primary) {
        store.delete(txn, "conversations_by_unread_override", &key)?;
    }
    Ok(())
}

fn remove_conversation_search_grams(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    primary: &[u8],
    record: &StoredConversationRecord,
) -> Result<(), StoreError> {
    for gram in conversation_search_grams(record) {
        let mut posting = vec![b'c'];
        push_string_component(&mut posting, &gram);
        posting.extend_from_slice(primary);
        store.delete(txn, "search_terms", &posting)?;
        let mut reverse = primary.to_vec();
        reverse.push(b'c');
        push_string_component(&mut reverse, &gram);
        store.delete(txn, "search_terms_by_message", &reverse)?;
    }
    Ok(())
}

fn remove_conversation_member_activity(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    primary: &[u8],
    record: &StoredConversationRecord,
) -> Result<(), StoreError> {
    let activity = recent_time(&record.conversation);
    if conversation_is_global_search_type(record) {
        for (normalized, _, _) in conversation_member_rows(record) {
            let Some(person_primary) = identity_key_in_write(
                txn,
                store,
                "conversation_member",
                normalized.as_bytes(),
                false,
            )?
            else {
                continue;
            };
            let by_member = member_activity_key(&person_primary, activity, primary);
            store.delete(txn, "conversations_by_member_activity", &by_member)?;
            refresh_person_recent_summary_in_write(txn, store, &person_primary)?;
            let end = prefix_successor(&person_primary).unwrap_or_else(|| vec![u8::MAX; 480]);
            if store
                .range_for_update(
                    txn,
                    "conversations_by_member_activity",
                    &person_primary,
                    &end,
                    1,
                )?
                .is_empty()
            {
                store.delete(txn, "identity_keys", &person_primary)?;
            }
        }
    }
    Ok(())
}

fn remove_conversation_indexes(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    primary: &[u8],
    record: &StoredConversationRecord,
) -> Result<(), StoreError> {
    remove_conversation_core_indexes(txn, store, primary, record)?;
    remove_conversation_search_grams(txn, store, primary, record)?;
    remove_conversation_member_activity(txn, store, primary, record)
}

fn store_conversation_record(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    mut record: StoredConversationRecord,
) -> Result<(), StoreError> {
    let id = record.conversation.id.clone();
    let primary =
        conversation_primary_write(txn, store, &id, true)?.ok_or(StoreError::WriterClosed)?;
    apply_conversation_preference_write(txn, store, &primary, &mut record)?;
    if let Some(previous) = conversation_record_by_primary_write(txn, store, &primary)? {
        update_conversation_record(txn, store, &id, &previous, &record)?;
        return Ok(());
    }
    store.put(txn, "conversations", &primary, &encode_record(&record)?)?;
    put_conversation_indexes(txn, store, &primary, &record)
}

fn delete_conversation_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
) -> Result<bool, StoreError> {
    let Some(primary) = conversation_primary_write(txn, store, chat_id, false)? else {
        return Ok(false);
    };
    let Some(record) = conversation_record_by_primary_write(txn, store, &primary)? else {
        store.delete(txn, "identity_keys", &primary)?;
        return Ok(false);
    };
    // SQLite's conversation foreign keys cascade into the local message
    // history, cache pages, sync cursor, pins, and message dependents.
    super::messages::delete_chat_records_in_write(txn, store, chat_id)?;
    if let Some(chat_primary) =
        identity_key_in_write(txn, store, "chat", chat_id.as_bytes(), false)?
    {
        store.delete(txn, "identity_keys", &chat_primary)?;
    }
    remove_conversation_indexes(txn, store, &primary, &record)?;
    store.delete(txn, "conversations", &primary)?;
    store.delete(txn, "identity_keys", &primary)?;
    // The old preferences table had no FK, so a per-chat deletion retains it.
    Ok(true)
}

fn update_conversation_record(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    id: &str,
    old: &StoredConversationRecord,
    new: &StoredConversationRecord,
) -> Result<bool, StoreError> {
    let old_encoded = encode_record(old)?;
    let mut normalized = new.clone();
    let primary =
        conversation_primary_write(txn, store, id, true)?.ok_or(StoreError::WriterClosed)?;
    apply_conversation_preference_write(txn, store, &primary, &mut normalized)?;
    let new_encoded = encode_record(&normalized)?;
    if old_encoded == new_encoded {
        return Ok(false);
    }
    remove_chat_avatar_if_replaced(txn, store, old, &normalized)?;
    remove_conversation_core_indexes(txn, store, &primary, old)?;
    let search_changed = old.search_title != normalized.search_title
        || old.search_preview != normalized.search_preview;
    if search_changed {
        remove_conversation_search_grams(txn, store, &primary, old)?;
    }
    let member_activity_changed = conversation_is_global_search_type(old)
        != conversation_is_global_search_type(&normalized)
        || recent_time(&old.conversation) != recent_time(&normalized.conversation)
        || conversation_member_rows(old) != conversation_member_rows(&normalized);
    if member_activity_changed {
        remove_conversation_member_activity(txn, store, &primary, old)?;
    }
    store.put(txn, "conversations", &primary, &new_encoded)?;
    put_conversation_core_indexes(txn, store, &primary, &normalized)?;
    if search_changed {
        put_conversation_search_grams(txn, store, &primary, &normalized)?;
    }
    if member_activity_changed {
        put_conversation_member_activity(txn, store, &primary, &normalized)?;
    }
    Ok(true)
}

fn apply_conversation_preference_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    primary: &[u8],
    record: &mut StoredConversationRecord,
) -> Result<(), StoreError> {
    if let Some(preference) = store.get_for_update(txn, "conversation_preferences", primary)? {
        record.conversation.muted = decode_record(preference)?;
    }
    Ok(())
}

fn remove_chat_avatar_if_replaced(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    old: &StoredConversationRecord,
    new: &StoredConversationRecord,
) -> Result<(), StoreError> {
    if !(new.conversation.avatar_photo_metadata_known || new.avatar_photo_ref.is_some())
        || old.avatar_photo_ref.is_none()
        || old.avatar_photo_ref == new.avatar_photo_ref
    {
        return Ok(());
    }
    let photo_id = format!("chat-avatar:{}", new.conversation.id.to_ascii_lowercase());
    if let Some(primary) =
        identity_key_in_write(txn, store, "profile_photo", photo_id.as_bytes(), false)?
    {
        store.delete(txn, "profile_photos", &primary)?;
        store.delete(txn, "identity_keys", &primary)?;
    }
    Ok(())
}

fn build_conversation_record(
    mut conversation: Conversation,
    previous: Option<&StoredConversationRecord>,
) -> StoredConversationRecord {
    let mut unread_override = previous.and_then(|record| record.unread_override);
    let mut hidden = previous.is_some_and(|record| record.hidden);
    let hidden_by_provider;
    if let Some(previous) = previous {
        let newer_activity = match (
            conversation.last_message_at.as_deref(),
            previous.conversation.last_message_at.as_deref(),
        ) {
            (Some(current), Some(old)) => compare_times(current, old) == Ordering::Greater,
            (Some(_), None) => true,
            _ => false,
        };
        if unread_override == Some(false) && newer_activity {
            unread_override = None;
        } else if unread_override.is_some_and(|override_value| {
            conversation
                .is_unread
                .is_none_or(|value| override_value != value)
        }) {
            conversation.is_unread = unread_override;
        } else if conversation.is_unread.is_none() {
            conversation.is_unread = previous.conversation.is_unread;
        }
        if conversation.is_unread.is_some() && unread_override == conversation.is_unread {
            unread_override = None;
        }
        if conversation.title == "Chat individual"
            && (conversation.avatar_members.is_empty()
                || participants_equal(
                    &conversation.avatar_members,
                    &previous.conversation.avatar_members,
                ))
        {
            conversation.title.clone_from(&previous.conversation.title);
        }
        if conversation.avatar_members.is_empty() {
            conversation
                .avatar_members
                .clone_from(&previous.conversation.avatar_members);
        }
        if conversation.avatar_photo_metadata_known {
            // Provider metadata is authoritative, including an explicit lack of a photo.
        } else if conversation.has_custom_avatar {
            // Preserve an existing custom avatar when the provider omits metadata.
        } else {
            conversation.has_custom_avatar = previous.conversation.has_custom_avatar;
        }
        if !conversation.avatar_photo_metadata_known && conversation.avatar_photo_ref.is_none() {
            conversation
                .avatar_photo_ref
                .clone_from(&previous.avatar_photo_ref);
        }
        conversation.avatar_photo_metadata_known |=
            previous.conversation.avatar_photo_metadata_known;
        conversation.catalog_order = conversation
            .catalog_order
            .or(previous.conversation.catalog_order);
        conversation.last_read_at = latest_timestamp(
            conversation.last_read_at.as_deref(),
            previous.conversation.last_read_at.as_deref(),
        );
        conversation.effective_activity_at = latest_timestamp(
            conversation.effective_activity_at.as_deref(),
            previous.conversation.effective_activity_at.as_deref(),
        );
        if !conversation.muted_known && previous.conversation.muted_known {
            conversation.muted = previous.conversation.muted;
            conversation.muted_known = true;
        }
        if conversation.is_active_meeting.is_none() {
            conversation.is_active_meeting = previous.conversation.is_active_meeting;
        }
        hidden_by_provider = conversation
            .provider_hidden
            .unwrap_or(previous.hidden_by_provider);
        hidden = previous.hidden;
    } else {
        hidden_by_provider = conversation.provider_hidden.unwrap_or(false);
    }
    let search_title = normalize_search(&conversation.title);
    let search_preview = normalize_search(&conversation.preview);
    let avatar_photo_ref = conversation.avatar_photo_ref.clone();
    StoredConversationRecord {
        conversation,
        avatar_photo_ref,
        unread_override,
        hidden,
        hidden_by_provider,
        search_title,
        search_preview,
    }
}

fn participants_equal(
    left: &[crate::domain::message::ConversationParticipant],
    right: &[crate::domain::message::ConversationParticipant],
) -> bool {
    left.len() == right.len()
        && left.iter().zip(right).all(|(left, right)| {
            left.user_id == right.user_id && left.display_name == right.display_name
        })
}

fn pending_conversation_record(chat_id: String) -> StoredConversationRecord {
    let conversation = Conversation {
        id: chat_id,
        provider_hidden: None,
        title: "Conversa em sincronização".to_owned(),
        preview: String::new(),
        last_message_at: None,
        last_read_at: None,
        effective_activity_at: None,
        catalog_order: None,
        is_active_meeting: None,
        chat_type: "pending".to_owned(),
        is_unread: None,
        is_mentioned: false,
        muted: false,
        muted_known: false,
        avatar_members: Vec::new(),
        has_custom_avatar: false,
        avatar_photo_metadata_known: false,
        avatar_photo_ref: None,
        activity_moves_chat: None,
        suppress_latest_activity_preview: false,
    };
    build_conversation_record(conversation, None)
}

fn project_conversation_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    record: StoredConversationRecord,
) -> Result<Conversation, StoreError> {
    let mut conversation = record.conversation;
    conversation.avatar_photo_ref = record.avatar_photo_ref;
    conversation.provider_hidden = None;
    conversation.is_mentioned = false;
    let Some(primary) =
        identity_key_in_read(txn, store, "conversation", conversation.id.as_bytes())?
    else {
        return Ok(conversation);
    };
    if let Some(raw) = store.get(txn, "conversation_preferences", &primary)? {
        conversation.muted = decode_record(raw)?;
    }
    // Meeting activity comes from the live meeting monitor. Walking each
    // meeting's timeline here makes catalog reads depend on message history.
    conversation.is_active_meeting = Some(false);
    Ok(conversation)
}

fn empty_conversation_sync_record() -> StoredConversationSyncRecord {
    StoredConversationSyncRecord {
        older_next_link: None,
        last_sync_at: None,
        delta_checkpoint_at: None,
        delta_next_link: None,
        catchup_next_link: None,
        catchup_target_created_at: None,
        catchup_target_message_id: None,
        older_pagination_initialized: false,
    }
}

fn recent_timeline_page_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
    after: Option<&[u8]>,
    limit: usize,
) -> Result<Vec<(Vec<u8>, Message)>, StoreError> {
    let Some(chat_key) = identity_key_in_read(txn, store, "chat", chat_id.as_bytes())? else {
        return Ok(Vec::new());
    };
    let Some(end) = prefix_successor(&chat_key) else {
        return Ok(Vec::new());
    };
    let rows = match after {
        Some(cursor) => {
            store.range_after(txn, "messages_by_chat_timestamp", cursor, &end, limit)?
        }
        None => store.range(txn, "messages_by_chat_timestamp", &chat_key, &end, limit)?,
    };
    let mut messages = Vec::with_capacity(rows.len());
    for (index_key, primary) in rows {
        let Some(encoded) = store.get(txn, "messages", &primary)? else {
            continue;
        };
        let record: StoredMessageRecord = decode_record(encoded)?;
        messages.push((index_key, record.message));
    }
    Ok(messages)
}

fn latest_timeline_messages_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
    limit: usize,
) -> Result<Vec<Message>, StoreError> {
    Ok(
        recent_timeline_page_read(txn, store, chat_id, None, limit.max(1))?
            .into_iter()
            .map(|(_, message)| message)
            .collect(),
    )
}

fn recent_timeline_page_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
    after: Option<&[u8]>,
    limit: usize,
) -> Result<Vec<(Vec<u8>, Message)>, StoreError> {
    let Some(chat_key) = identity_key_in_write(txn, store, "chat", chat_id.as_bytes(), false)?
    else {
        return Ok(Vec::new());
    };
    let Some(end) = prefix_successor(&chat_key) else {
        return Ok(Vec::new());
    };
    let rows = match after {
        Some(cursor) => {
            store.range_after_for_update(txn, "messages_by_chat_timestamp", cursor, &end, limit)?
        }
        None => {
            store.range_for_update(txn, "messages_by_chat_timestamp", &chat_key, &end, limit)?
        }
    };
    let mut messages = Vec::with_capacity(rows.len());
    for (index_key, primary) in rows {
        let Some(encoded) = store.get_for_update(txn, "messages", &primary)? else {
            continue;
        };
        let record: StoredMessageRecord = decode_record(encoded)?;
        messages.push((index_key, record.message));
    }
    Ok(messages)
}

fn latest_timeline_messages_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
    limit: usize,
) -> Result<Vec<Message>, StoreError> {
    Ok(
        recent_timeline_page_write(txn, store, chat_id, None, limit.max(1))?
            .into_iter()
            .map(|(_, message)| message)
            .collect(),
    )
}

fn is_non_moving_roster_event(message: &Message) -> bool {
    message.delivery_state == "system"
        && message
            .content
            .meeting_event
            .as_ref()
            .and_then(|event| event.get("kind"))
            .and_then(serde_json::Value::as_str)
            .is_some_and(|kind| matches!(kind, "membersRemoved" | "memberLeft" | "renamed"))
}

fn latest_moving_message_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
) -> Result<Option<Message>, StoreError> {
    const BATCH: usize = 256;
    let mut after: Option<Vec<u8>> = None;
    loop {
        let rows = recent_timeline_page_write(txn, store, chat_id, after.as_deref(), BATCH)?;
        if rows.is_empty() {
            return Ok(None);
        }
        let count = rows.len();
        for (key, message) in rows {
            after = Some(key);
            if !is_non_moving_roster_event(&message) {
                return Ok(Some(message));
            }
        }
        if count < BATCH {
            return Ok(None);
        }
    }
}

fn active_message_preview(conversation: &Conversation, message: &Message) -> Option<String> {
    let is_group = !conversation.chat_type.eq_ignore_ascii_case("oneOnOne");
    let fallback_sender = message.sender_id.as_deref().and_then(|sender_id| {
        conversation
            .avatar_members
            .iter()
            .find(|member| same_user(&member.user_id, sender_id))
            .and_then(|member| member.display_name.as_deref())
    });
    let sender_name_known = message.is_mine
        || (!message.sender_name.trim().is_empty()
            && !message.sender_name.eq_ignore_ascii_case("Microsoft Teams"))
        || fallback_sender.is_some();
    let preview = message.sidebar_preview_with_group_sender(is_group, fallback_sender);
    (has_sidebar_preview_content(&preview)
        && (!is_group || sender_name_known || message.delivery_state == "system"))
        .then_some(preview)
}

fn merge_preview_candidates(
    candidates: &mut Vec<(Option<String>, String, u8)>,
    at: Option<String>,
    preview: &str,
    priority: u8,
) {
    if has_sidebar_preview_content(preview) {
        candidates.push((at, preview.to_owned(), priority));
    }
}

fn preview_candidate_cmp(
    left: &(Option<String>, String, u8),
    right: &(Option<String>, String, u8),
) -> Ordering {
    match (left.0.as_deref(), right.0.as_deref()) {
        (Some(left), Some(right)) => compare_times(left, right),
        (Some(_), None) => Ordering::Greater,
        (None, Some(_)) => Ordering::Less,
        (None, None) => Ordering::Equal,
    }
    .then_with(|| left.2.cmp(&right.2))
}

fn latest_nonempty_time(values: &[Option<&str>]) -> Option<String> {
    values
        .iter()
        .flatten()
        .copied()
        .max_by(|left, right| compare_times(left, right))
        .map(str::to_owned)
}

pub(super) fn refresh_conversation_preview_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
) -> Result<bool, StoreError> {
    let Some(mut record) = conversation_by_id_write(txn, store, chat_id)? else {
        return Ok(false);
    };
    let old = record.clone();
    let latest = latest_timeline_messages_write(txn, store, chat_id, 1)?
        .into_iter()
        .next();
    let latest_is_roster = latest.as_ref().is_some_and(is_non_moving_roster_event);
    let non_moving = record.conversation.activity_moves_chat == Some(false) || latest_is_roster;
    let mut candidates = Vec::with_capacity(2);
    let previous_at = record.conversation.last_message_at.clone();
    if non_moving {
        let latest_moving = latest_moving_message_write(txn, store, chat_id)?;
        let event_at = latest.as_ref().map(|message| message.created_at.as_str());
        let previous_is_older = match (previous_at.as_deref(), event_at) {
            (Some(previous), Some(event)) => compare_times(previous, event).is_lt(),
            (_, None) => true,
            _ => false,
        };
        if previous_is_older {
            merge_preview_candidates(
                &mut candidates,
                previous_at.clone(),
                &record.conversation.preview,
                1,
            );
        }
        if let Some(message) = latest_moving {
            if let Some(preview) = active_message_preview(&record.conversation, &message) {
                candidates.push((Some(message.created_at), preview, 3));
            }
        }
        if candidates.is_empty() {
            // A latest roster change only affects the conversation's history;
            // keep the previous sidebar projection if there is no newer moving event.
            return Ok(false);
        }
        record.conversation.last_message_at = latest_nonempty_time(&[
            previous_is_older
                .then_some(previous_at.as_deref())
                .flatten(),
            latest_moving_time_for_candidates(&candidates),
        ]);
    } else {
        merge_preview_candidates(
            &mut candidates,
            previous_at.clone(),
            &record.conversation.preview,
            1,
        );
        if let Some(message) = latest.as_ref()
            && let Some(preview) = active_message_preview(&record.conversation, message)
        {
            candidates.push((Some(message.created_at.clone()), preview, 3));
        }
        record.conversation.last_message_at = latest_nonempty_time(&[
            previous_at.as_deref(),
            latest.as_ref().map(|message| message.created_at.as_str()),
        ]);
    }
    candidates.sort_by(preview_candidate_cmp);
    if let Some((_, preview, _)) = candidates.pop() {
        record.conversation.preview = preview;
    } else {
        record.conversation.preview.clear();
    }
    record.search_preview = normalize_search(&record.conversation.preview);
    update_conversation_record(txn, store, chat_id, &old, &record)
}

fn latest_moving_time_for_candidates(candidates: &[(Option<String>, String, u8)]) -> Option<&str> {
    candidates
        .iter()
        .filter_map(|(at, _, priority)| (*priority == 3).then_some(at.as_deref()).flatten())
        .max_by(|left, right| compare_times(left, right))
}

pub(super) fn advance_sidebar_activity_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
    messages: &[Message],
) -> Result<bool, StoreError> {
    advance_sidebar_activity_summary_in_write(
        txn,
        store,
        chat_id,
        summarize_sidebar_activity(messages),
    )
}

#[derive(Clone, Default)]
pub(super) struct SidebarActivitySummary {
    latest_participant: Option<String>,
    latest_event: Option<String>,
}

pub(super) fn summarize_sidebar_activity(messages: &[Message]) -> SidebarActivitySummary {
    let mut summary = SidebarActivitySummary::default();
    for message in messages {
        let target = match message.delivery_state.as_str() {
            "sent" | "deleted" if !message.id.starts_with("local:") => {
                &mut summary.latest_participant
            }
            "system"
                if message
                    .content
                    .meeting_event
                    .as_ref()
                    .and_then(|event| event.get("kind"))
                    .and_then(serde_json::Value::as_str)
                    == Some("memberJoined") =>
            {
                &mut summary.latest_participant
            }
            "system" if !is_non_moving_roster_event(message) => &mut summary.latest_event,
            _ => continue,
        };
        let Some(at) = sidebar_activity_timestamp(&message.created_at) else {
            continue;
        };
        if target
            .as_ref()
            .is_none_or(|current| compare_times(&at, current).is_gt())
        {
            *target = Some(at);
        }
    }
    summary
}

pub(super) fn advance_sidebar_activity_summary_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
    summary: SidebarActivitySummary,
) -> Result<bool, StoreError> {
    let Some(mut record) = conversation_by_id_write(txn, store, chat_id)? else {
        return Ok(false);
    };
    let old = record.clone();
    let candidate = if matches!(
        record.conversation.chat_type.as_str(),
        "meeting" | "pending"
    ) {
        summary.latest_participant
    } else {
        latest_timestamp(
            summary.latest_participant.as_deref(),
            summary.latest_event.as_deref(),
        )
    };
    let Some(candidate) = candidate else {
        return Ok(false);
    };
    if record
        .conversation
        .effective_activity_at
        .as_deref()
        .is_some_and(|current| compare_times(&candidate, current).is_le())
    {
        return Ok(false);
    }
    record.conversation.effective_activity_at = Some(candidate);
    update_conversation_record(txn, store, chat_id, &old, &record)
}

pub(super) fn restore_conversation_preview_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
    preview: Option<&str>,
    last_message_at: Option<&str>,
) -> Result<(), StoreError> {
    let Some(mut record) = conversation_by_id_write(txn, store, chat_id)? else {
        return Ok(());
    };
    let old = record.clone();
    record.conversation.preview = preview.unwrap_or_default().to_owned();
    record.conversation.last_message_at = last_message_at.map(str::to_owned);
    record.search_preview = normalize_search(&record.conversation.preview);
    update_conversation_record(txn, store, chat_id, &old, &record)?;
    Ok(())
}

fn sidebar_activity_timestamp(value: &str) -> Option<String> {
    DateTime::parse_from_rfc3339(value).ok().map(|time| {
        time.with_timezone(&Utc)
            .to_rfc3339_opts(SecondsFormat::Millis, true)
    })
}

fn has_sidebar_preview_content(preview: &str) -> bool {
    let preview = preview.trim();
    if preview.is_empty() {
        return false;
    }
    let content = preview
        .split_once(':')
        .map(|(_, content)| content.trim())
        .unwrap_or(preview);
    !matches!(
        content.to_ascii_lowercase().as_str(),
        "sem mensagens recentes" | "mensagem sem texto"
    )
}

fn merge_conversation_projection(
    conversation: &mut Conversation,
    previous: Option<&StoredConversationRecord>,
    latest_message: Option<&Message>,
) {
    recover_direct_application_title(conversation, latest_message);
    let reset_empty_meeting = conversation.chat_type == "meeting"
        && conversation.last_message_at.is_none()
        && conversation.preview.trim().is_empty()
        && latest_message.is_none();
    let latest_is_roster = latest_message.is_some_and(is_non_moving_roster_event);
    let non_moving = conversation.activity_moves_chat == Some(false) || latest_is_roster;
    let previous_at = (!reset_empty_meeting)
        .then(|| previous.and_then(|record| record.conversation.last_message_at.as_deref()))
        .flatten();
    let mut candidates = Vec::with_capacity(3);
    if non_moving {
        let event_at = conversation.last_message_at.as_deref();
        let stored_is_older = match (previous_at, event_at) {
            (Some(stored), Some(event)) => compare_times(stored, event).is_lt(),
            (_, None) => true,
            _ => false,
        };
        if stored_is_older
            && !reset_empty_meeting
            && let Some(previous) = previous
        {
            merge_preview_candidates(
                &mut candidates,
                previous.conversation.last_message_at.clone(),
                &previous.conversation.preview,
                1,
            );
        }
        if let Some(message) = latest_message.filter(|message| !is_non_moving_roster_event(message))
            && let Some(preview) = active_message_preview(conversation, message)
        {
            candidates.push((Some(message.created_at.clone()), preview, 3));
        }
        conversation.last_message_at = latest_nonempty_time(&[
            stored_is_older.then_some(previous_at).flatten(),
            latest_message
                .filter(|message| !is_non_moving_roster_event(message))
                .map(|message| message.created_at.as_str()),
        ]);
    } else {
        merge_preview_candidates(
            &mut candidates,
            conversation.last_message_at.clone(),
            &conversation.preview,
            2,
        );
        if !reset_empty_meeting && let Some(previous) = previous {
            merge_preview_candidates(
                &mut candidates,
                previous.conversation.last_message_at.clone(),
                &previous.conversation.preview,
                1,
            );
        }
        if let Some(message) = latest_message
            && let Some(preview) = active_message_preview(conversation, message)
        {
            candidates.push((Some(message.created_at.clone()), preview, 3));
        }
        conversation.last_message_at = latest_nonempty_time(&[
            conversation.last_message_at.as_deref(),
            previous_at,
            latest_message.map(|message| message.created_at.as_str()),
        ]);
    }
    candidates.sort_by(preview_candidate_cmp);
    if let Some((_, preview, _)) = candidates.pop() {
        conversation.preview = preview;
    } else {
        conversation.preview.clear();
    }
}

fn is_direct_fallback(title: &str) -> bool {
    let title = title.trim();
    title == "⟪i18n:chat-list.directChat⟫"
        || title.eq_ignore_ascii_case("Chat individual")
        || title.eq_ignore_ascii_case("Individual chat")
}

fn usable_application_name(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()
        && !value.eq_ignore_ascii_case("Microsoft Teams")
        && !is_direct_fallback(value))
    .then(|| value.to_owned())
}

fn is_application_message(message: &Message) -> bool {
    message.sender_id.as_deref().is_some_and(|sender_id| {
        sender_id
            .get(..3)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("28:"))
            || sender_id.to_ascii_lowercase().starts_with("bot:")
    })
}

fn latest_matching_message_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
    mut matches: impl FnMut(&Message) -> bool,
) -> Result<Option<Message>, StoreError> {
    const BATCH: usize = 256;
    let mut after: Option<Vec<u8>> = None;
    loop {
        let rows = recent_timeline_page_read(txn, store, chat_id, after.as_deref(), BATCH)?;
        if rows.is_empty() {
            return Ok(None);
        }
        let count = rows.len();
        for (key, message) in rows {
            after = Some(key);
            if matches(&message) {
                return Ok(Some(message));
            }
        }
        if count < BATCH {
            return Ok(None);
        }
    }
}

fn recover_direct_application_title_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    conversation: &mut Conversation,
) -> Result<(), StoreError> {
    if conversation.chat_type != "oneOnOne" || !is_direct_fallback(&conversation.title) {
        return Ok(());
    }
    let participant_name = conversation
        .avatar_members
        .iter()
        .find(|member| {
            member.identity_kind()
                == crate::domain::message::ConversationParticipantKind::Application
        })
        .and_then(|member| member.display_name.as_deref())
        .and_then(usable_application_name);
    if let Some(name) = participant_name {
        conversation.title = name;
        return Ok(());
    }
    if let Some(message) =
        latest_matching_message_read(txn, store, &conversation.id, is_application_message)?
        && let Some(name) = usable_application_name(&message.sender_name)
    {
        conversation.title = name;
    }
    Ok(())
}

fn recover_direct_application_title(
    conversation: &mut Conversation,
    latest_message: Option<&Message>,
) {
    if conversation.chat_type != "oneOnOne" || !is_direct_fallback(&conversation.title) {
        return;
    }
    let participant_name = conversation
        .avatar_members
        .iter()
        .find(|member| {
            member.identity_kind()
                == crate::domain::message::ConversationParticipantKind::Application
        })
        .and_then(|member| member.display_name.as_deref())
        .and_then(usable_application_name);
    let message_name = latest_message
        .filter(|message| is_application_message(message))
        .and_then(|message| usable_application_name(&message.sender_name));
    if let Some(name) = participant_name.or(message_name) {
        conversation.title = name;
    }
}

pub(super) fn latest_global_search_conversations_in_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    limit: usize,
) -> Result<Vec<StoredConversationRecord>, StoreError> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let rows = store.range(
        txn,
        "conversations_by_global_recent",
        &[],
        &[u8::MAX; 480],
        limit.max(1),
    )?;
    let mut conversations = Vec::with_capacity(rows.len());
    for (_, primary) in rows {
        if let Some(record) = conversation_record_by_primary_read(txn, store, &primary)?
            && conversation_is_global_search_type(&record)
        {
            // The legacy bootstrap intentionally included hidden chats.
            conversations.push(record);
        }
    }
    Ok(conversations)
}

pub(super) fn latest_global_search_people_in_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    current_user_id: &str,
    limit: usize,
) -> Result<Vec<(String, String)>, StoreError> {
    let current_user = normalize_presence_id(current_user_id);
    let mut people = Vec::with_capacity(limit);
    let mut seen = HashSet::new();
    let mut after: Option<Vec<u8>> = None;
    while people.len() < limit {
        let rows = match after.as_deref() {
            Some(cursor) => store.range_after(
                txn,
                "people_by_recent_activity",
                cursor,
                &[u8::MAX; 480],
                512,
            )?,
            None => store.range(txn, "people_by_recent_activity", &[], &[u8::MAX; 480], 512)?,
        };
        if rows.is_empty() {
            break;
        }
        let length = rows.len();
        for (key, value) in rows {
            after = Some(key);
            let (_, original_id, display_name): (Vec<u8>, String, Option<String>) =
                decode_record(&value)?;
            let normalized = normalize_presence_id(&original_id);
            let Some(display_name) = display_name
                .as_deref()
                .map(str::trim)
                .filter(|name| !name.is_empty())
            else {
                continue;
            };
            if normalized.is_empty() || normalized == current_user || !seen.insert(normalized) {
                continue;
            }
            people.push((original_id.trim().to_owned(), display_name.to_owned()));
            if people.len() == limit {
                break;
            }
        }
        if length < 512 {
            break;
        }
    }
    Ok(people)
}

pub(super) fn ensure_conversation_parent_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
) -> Result<Vec<u8>, StoreError> {
    if conversation_by_id_write(txn, store, chat_id)?.is_none() {
        store_conversation_record(txn, store, pending_conversation_record(chat_id.to_owned()))?;
    }
    identity_key_in_write(txn, store, "chat", chat_id.as_bytes(), true)?
        .ok_or(StoreError::WriterClosed)
}

fn latest_timestamp(left: Option<&str>, right: Option<&str>) -> Option<String> {
    match (left, right) {
        (Some(left), Some(right)) if compare_times(left, right) == Ordering::Greater => {
            Some(left.to_owned())
        }
        (Some(_), Some(right)) => Some(right.to_owned()),
        (Some(left), None) => Some(left.to_owned()),
        (None, Some(right)) => Some(right.to_owned()),
        (None, None) => None,
    }
}

fn compare_times(left: &str, right: &str) -> Ordering {
    match (
        DateTime::parse_from_rfc3339(left),
        DateTime::parse_from_rfc3339(right),
    ) {
        (Ok(left), Ok(right)) => left.timestamp_micros().cmp(&right.timestamp_micros()),
        _ => left.cmp(right),
    }
}

fn datetime_millis(value: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|value| value.timestamp_millis())
}

fn normalize_search(value: &str) -> String {
    value
        .nfd()
        .filter(|character| !unicode_normalization::char::is_combining_mark(*character))
        .flat_map(char::to_lowercase)
        .collect()
}
