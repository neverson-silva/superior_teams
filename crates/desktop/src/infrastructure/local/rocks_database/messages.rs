use super::*;

use std::collections::HashSet;

use crate::domain::{
    message::{Message, MessagePage, MessageWindowCursor},
    teams::{ChannelReply, ChannelReplyPage},
};
use chrono::{DateTime, Utc};

const LIVE_MESSAGE_CACHE_PAGE_SIZE: usize = 100;
const MESSAGE_CACHE_MAX_AGE_MONTHS: u32 = 6;
// Cache eviction shares the RocksDB write coordinator with realtime writes,
// pagination cursors, and message state. Keep each transaction short so a
// large stale cache cannot monopolize the single writer during app startup.
const MESSAGE_CACHE_AGE_EVICTION_BATCH_SIZE: usize = 8;
const MESSAGE_CACHE_BUDGET_EVICTION_BATCH_SIZE: usize = 128;
const MESSAGE_CACHE_AGE_EVICTION_MAX_PAGES: usize = 256;
const MESSAGE_SCAN_PAGE_SIZE: usize = 256;
const CACHE_PAGE_SCAN_LIMIT: usize = 256;
const MESSAGE_SAVE_CHUNK_ROWS: usize = 4;
const MESSAGE_SAVE_CHUNK_BYTES: usize = 6 << 20;
const MESSAGE_PAGE_STAGE_ROWS: usize = 128;
pub(super) const MESSAGE_CACHE_SIZE_METADATA_KEY: &str = "message_cache_payload_bytes";
pub(super) const OUTBOX_SIZE_METADATA_KEY: &str = "outgoing_outbox_payload_bytes";
const REALTIME_SEQUENCE_METADATA_KEY: &str = "realtime_message_inbox_sequence";
const NOTIFICATION_SEQUENCE_METADATA_KEY: &str = "notification_receipt_sequence";
const PIN_SEQUENCE_METADATA_KEY: &str = "pinned_message_sequence";
const MEDIA_EMOJI_RECOVERY_METADATA_KEY: &str = "media_emoji_recovery";
const MEDIA_EMOJI_RECOVERY_VERSION: &str = "3";

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(super) struct StoredConversationSyncRecord {
    pub(super) older_next_link: Option<String>,
    pub(super) last_sync_at: Option<String>,
    pub(super) delta_checkpoint_at: Option<String>,
    pub(super) delta_next_link: Option<String>,
    pub(super) catchup_next_link: Option<String>,
    pub(super) catchup_target_created_at: Option<String>,
    pub(super) catchup_target_message_id: Option<String>,
    pub(super) older_pagination_initialized: bool,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct MessageCachePageRecord {
    chat_id: String,
    page_key: String,
    page_kind: String,
    request_cursor: Option<String>,
    next_cursor: Option<String>,
    min_created_at: Option<String>,
    min_message_id: Option<String>,
    max_created_at: Option<String>,
    max_message_id: Option<String>,
    message_count: usize,
    estimated_bytes: u64,
    last_accessed_at: i64,
    is_evicted: bool,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct PinnedMessageRecord {
    chat_id: String,
    message_id: String,
    updated_at: String,
    sequence: u64,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct OfflineHistoryPinRecord {
    pinned_at: i64,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct ChannelThreadSyncRecord {
    older_next_link: Option<String>,
    older_pagination_initialized: bool,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct OutgoingMessageRecord {
    chat_id: String,
    local_message_id: String,
    payload_json: String,
    state: String,
    created_at: String,
    previous_preview: Option<String>,
    previous_last_message_at: Option<String>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct RealtimeInboxRecord {
    chat_id: String,
    message_id: Option<String>,
    kind: String,
    received_at: u64,
    inline_resource: Option<serde_json::Value>,
    attempt_count: u8,
    next_retry_at: i64,
    sequence: u64,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct NotificationReceiptRecord {
    claimed_at: i64,
    sequence: u64,
}

struct PendingRealtimeRow {
    primary: Vec<u8>,
    sequence: u64,
    invalidation: RealtimeMessageInvalidation,
}

struct StagedMessagePage {
    primary: Vec<u8>,
    estimated_bytes: u64,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct ChannelReplyRecord {
    history_id: String,
    reply: ChannelReply,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct StoredMediaBlobRecord {
    hash: String,
    mime: String,
    byte_len: i64,
    bytes: Vec<u8>,
    created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct StoredMediaResourceRecord {
    resource_key: String,
    hash: Option<String>,
    priority: i64,
    attempts: i64,
    next_attempt: i64,
    last_error: Option<String>,
    created_at: i64,
    updated_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct StoredMediaRefRecord {
    chat_id: String,
    message_id: String,
    selector: String,
    resource_key: String,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct StoredMediaDirtyRecord {
    chat_id: String,
    message_id: String,
    priority: i64,
}

fn recover_stored_message(record: &mut StoredMessageRecord) {
    crate::infrastructure::remote::message_content::recover_card_blocks(
        &mut record.message.content,
    );
}

fn media_ref_identity(chat_id: &str, message_id: &str, selector: &str) -> Vec<u8> {
    let mut raw = Vec::with_capacity(chat_id.len() + message_id.len() + selector.len() + 6);
    push_string_component(&mut raw, chat_id);
    push_string_component(&mut raw, message_id);
    push_string_component(&mut raw, selector);
    raw
}

fn media_ref_owner_identity(chat_id: &str, message_id: &str) -> Vec<u8> {
    let mut raw = Vec::with_capacity(chat_id.len() + message_id.len() + 4);
    push_string_component(&mut raw, chat_id);
    push_string_component(&mut raw, message_id);
    raw
}

fn media_ref_by_message_key(owner: &[u8], primary: &[u8]) -> Vec<u8> {
    let mut key = Vec::with_capacity(owner.len() + primary.len());
    key.extend_from_slice(owner);
    key.extend_from_slice(primary);
    key
}

fn media_ref_by_resource_key(resource: &[u8], primary: &[u8]) -> Vec<u8> {
    let mut key = Vec::with_capacity(resource.len() + primary.len());
    key.extend_from_slice(resource);
    key.extend_from_slice(primary);
    key
}

fn media_ref_by_selector_key(selector: &[u8], primary: &[u8]) -> Vec<u8> {
    let mut key = Vec::with_capacity(selector.len() + primary.len());
    key.extend_from_slice(selector);
    key.extend_from_slice(primary);
    key
}

fn media_resource_pending_key(record: &StoredMediaResourceRecord, primary: &[u8]) -> Vec<u8> {
    let mut key = Vec::with_capacity(16 + primary.len());
    key.extend_from_slice(&sortable_i64(record.next_attempt));
    key.extend_from_slice(&descending_i64(record.priority));
    key.extend_from_slice(primary);
    key
}

fn media_resource_hash_key(hash: &str, primary: &[u8]) -> Vec<u8> {
    let mut key = Vec::with_capacity(hash.len() + primary.len() + 2);
    push_string_component(&mut key, hash);
    key.extend_from_slice(primary);
    key
}

fn media_dirty_priority_key(record: &StoredMediaDirtyRecord, primary: &[u8]) -> Vec<u8> {
    let mut key = Vec::with_capacity(8 + primary.len());
    key.extend_from_slice(&descending_i64(record.priority));
    key.extend_from_slice(primary);
    key
}

fn media_dirty_identity(chat_id: &str, message_id: &str) -> Vec<u8> {
    let mut raw = Vec::with_capacity(chat_id.len() + message_id.len() + 4);
    push_string_component(&mut raw, chat_id);
    push_string_component(&mut raw, message_id);
    raw
}

impl RocksDatabase {
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn recent_message_catchup_checkpoint(
        &self,
        chat_id: String,
    ) -> Result<Option<RecentMessageCatchupCheckpoint>, AppError> {
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            let Some(sync) = conversation_sync_in_read(txn, store, &chat_id)? else {
                return Ok(None);
            };
            let (Some(next_link), Some(created_at), Some(id)) = (
                sync.catchup_next_link,
                sync.catchup_target_created_at,
                sync.catchup_target_message_id,
            ) else {
                return Ok(None);
            };
            Ok(Some(RecentMessageCatchupCheckpoint {
                next_link,
                target: MessageWindowCursor { created_at, id },
            }))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn save_recent_message_catchup_checkpoint(
        &self,
        chat_id: String,
        checkpoint: Option<RecentMessageCatchupCheckpoint>,
    ) -> Result<(), AppError> {
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let chat_key =
                super::conversations::ensure_conversation_parent_in_write(txn, store, &chat_id)?;
            let mut sync = conversation_sync_in_write(txn, store, &chat_key)?
                .unwrap_or_else(empty_conversation_sync);
            match checkpoint.as_ref() {
                Some(checkpoint) if !checkpoint.next_link.is_empty() => {
                    sync.catchup_next_link = Some(checkpoint.next_link.clone());
                    sync.catchup_target_created_at = Some(checkpoint.target.created_at.clone());
                    sync.catchup_target_message_id = Some(checkpoint.target.id.clone());
                }
                _ => {
                    sync.catchup_next_link = None;
                    sync.catchup_target_created_at = None;
                    sync.catchup_target_message_id = None;
                }
            }
            store.put(txn, "conversation_sync", &chat_key, &encode_record(&sync)?)?;
            Ok(((), true))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn maintain_message_cache(&self) -> Result<usize, AppError> {
        self.write_named(|txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let expired = evict_expired_message_cache_pages_in_write(txn, store)?;
            let evicted = evict_message_cache_pages_in_write_with_limit(
                txn,
                store,
                MESSAGE_CACHE_AGE_EVICTION_BATCH_SIZE,
            )?;
            Ok((
                expired.saturating_add(evicted),
                expired != 0 || evicted != 0,
            ))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn cached_pinned_chat_message_ids(
        &self,
        chat_id: String,
    ) -> Result<Vec<String>, AppError> {
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            let Some(chat_key) = identity_key_in_read(txn, store, "chat", chat_id.as_bytes())?
            else {
                return Ok(Vec::new());
            };
            let end = prefix_successor(&chat_key).unwrap_or_else(|| vec![u8::MAX; 480]);
            let mut result = Vec::new();
            let mut cursor: Option<Vec<u8>> = None;
            loop {
                let rows = match cursor.as_deref() {
                    Some(after) => store.range_after(
                        txn,
                        "pinned_chat_messages_by_chat_time",
                        after,
                        &end,
                        MESSAGE_SCAN_PAGE_SIZE,
                    )?,
                    None => store.range(
                        txn,
                        "pinned_chat_messages_by_chat_time",
                        &chat_key,
                        &end,
                        MESSAGE_SCAN_PAGE_SIZE,
                    )?,
                };
                if rows.is_empty() {
                    break;
                }
                cursor = rows.last().map(|(key, _)| key.clone());
                for (_, primary_key) in &rows {
                    let Some(encoded) = store.get(txn, "pinned_chat_messages", primary_key)? else {
                        continue;
                    };
                    let record: PinnedMessageRecord = decode_record(encoded)?;
                    result.push(record.message_id);
                }
                if rows.len() < MESSAGE_SCAN_PAGE_SIZE {
                    break;
                }
            }
            Ok(result)
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn replace_cached_pinned_chat_message_ids(
        &self,
        chat_id: String,
        message_ids: Vec<String>,
    ) -> Result<(), AppError> {
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let chat_key =
                super::conversations::ensure_conversation_parent_in_write(txn, store, &chat_id)?;
            let mut changed = delete_pins_for_chat(txn, store, &chat_key)?;
            let now = Utc::now().to_rfc3339();
            let mut sequence = next_sequence(txn, store, PIN_SEQUENCE_METADATA_KEY)?;
            let mut seen = HashSet::with_capacity(message_ids.len());
            for message_id in &message_ids {
                if !seen.insert(message_id.clone()) {
                    continue;
                }
                sequence = sequence.saturating_add(1);
                let key = pin_primary_key(&chat_id, &message_id);
                let identity = identity_key_in_write(txn, store, "pinned_message", &key, true)?
                    .ok_or(StoreError::WriterClosed)?;
                let record = PinnedMessageRecord {
                    chat_id: chat_id.clone(),
                    message_id: message_id.clone(),
                    updated_at: now.clone(),
                    sequence,
                };
                let encoded = encode_record(&record)?;
                store.put(txn, "pinned_chat_messages", &identity, &encoded)?;
                put_pin_index(txn, store, &chat_key, &identity, &record)?;
                changed = true;
            }
            if changed {
                set_sequence(txn, store, PIN_SEQUENCE_METADATA_KEY, sequence)?;
            }
            Ok(((), changed))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn set_cached_chat_message_pinned(
        &self,
        chat_id: String,
        message_id: String,
        pinned: bool,
    ) -> Result<(), AppError> {
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let chat_key =
                super::conversations::ensure_conversation_parent_in_write(txn, store, &chat_id)?;
            let raw_key = pin_primary_key(&chat_id, &message_id);
            let existing = identity_key_in_write(txn, store, "pinned_message", &raw_key, pinned)?;
            if !pinned {
                let changed = if let Some(key) = existing {
                    remove_pin(txn, store, &chat_key, &key)?
                } else {
                    false
                };
                return Ok(((), changed));
            }
            let key = existing.unwrap_or_else(|| Vec::new());
            let key = if key.is_empty() {
                identity_key_in_write(txn, store, "pinned_message", &raw_key, true)?
                    .ok_or(StoreError::WriterClosed)?
            } else {
                key
            };
            if let Some(previous) = store
                .get_for_update(txn, "pinned_chat_messages", &key)?
                .map(decode_record::<PinnedMessageRecord>)
                .transpose()?
            {
                remove_pin_index(txn, store, &chat_key, &key, &previous)?;
            }
            let sequence = next_sequence(txn, store, PIN_SEQUENCE_METADATA_KEY)?.saturating_add(1);
            set_sequence(txn, store, PIN_SEQUENCE_METADATA_KEY, sequence)?;
            let record = PinnedMessageRecord {
                chat_id: chat_id.clone(),
                message_id: message_id.clone(),
                updated_at: Utc::now().to_rfc3339(),
                sequence,
            };
            store.put(txn, "pinned_chat_messages", &key, &encode_record(&record)?)?;
            put_pin_index(txn, store, &chat_key, &key, &record)?;
            Ok(((), true))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(super) async fn cleanup_abandoned_message_page_stages(&self) -> Result<(), AppError> {
        let start = [4u8];
        let end = [5u8];
        let mut after: Option<Vec<u8>> = None;
        loop {
            let cursor = after.clone();
            let (last_key, count, stages) = self
                .read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
                    let rows = match cursor.as_deref() {
                        Some(key) => store.range_after(
                            txn,
                            "message_cache_pages_by_lru",
                            key,
                            &end,
                            CACHE_PAGE_SCAN_LIMIT,
                        )?,
                        None => store.range(
                            txn,
                            "message_cache_pages_by_lru",
                            &start,
                            &end,
                            CACHE_PAGE_SCAN_LIMIT,
                        )?,
                    };
                    let count = rows.len();
                    let last_key = rows.last().map(|(key, _)| key.clone());
                    let mut stages = Vec::new();
                    for (_, primary) in rows {
                        let Some(encoded) = store.get(txn, "message_cache_pages", &primary)? else {
                            continue;
                        };
                        let page: MessageCachePageRecord = decode_record(encoded)?;
                        if page.page_kind.starts_with("staging:") {
                            stages.push((page.chat_id, primary));
                        }
                    }
                    Ok((last_key, count, stages))
                })
                .await?;
            for (chat_id, primary) in stages {
                cleanup_staged_message_page(self, chat_id, primary).await?;
            }
            let Some(last_key) = last_key else {
                break;
            };
            after = Some(last_key);
            if count < CACHE_PAGE_SCAN_LIMIT {
                break;
            }
        }
        Ok(())
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn save_graph_messages(&self, messages: Vec<Message>) -> Result<(), AppError> {
        let _change_batch = self.begin_change_batch();
        let mut remaining = messages.into_iter();
        let mut pending = None;
        loop {
            let mut chunk = Vec::with_capacity(MESSAGE_SAVE_CHUNK_ROWS);
            let mut estimated_bytes = 0usize;
            while chunk.len() < MESSAGE_SAVE_CHUNK_ROWS {
                let Some(message) = pending.take().or_else(|| remaining.next()) else {
                    break;
                };
                let row_bytes = estimate_message_write_bytes(&message)?;
                if !chunk.is_empty()
                    && estimated_bytes.saturating_add(row_bytes) > MESSAGE_SAVE_CHUNK_BYTES
                {
                    pending = Some(message);
                    break;
                }
                estimated_bytes = estimated_bytes.saturating_add(row_bytes);
                chunk.push(message);
                if estimated_bytes >= MESSAGE_SAVE_CHUNK_BYTES {
                    break;
                }
            }
            if chunk.is_empty() {
                break;
            }
            self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                let mut changed = false;
                for message in &chunk {
                    super::conversations::ensure_conversation_parent_in_write(
                        txn,
                        store,
                        &message.chat_id,
                    )?;
                    changed |= insert_message_in_write(txn, store, message)?;
                    append_live_cached_message_in_write(txn, store, message)?;
                }
                let evicted = evict_message_cache_pages_in_write(txn, store)?;
                Ok(((), changed || evicted != 0))
            })
            .await?;
        }
        Ok(())
    }

    async fn prepare_staged_message_page(
        &self,
        chat_id: String,
        page_kind: String,
        request_cursor: Option<String>,
        next_cursor: Option<String>,
        mut messages: Vec<Message>,
    ) -> Result<StagedMessagePage, AppError> {
        let trace_operation = crate::startup_trace::enabled()
            .then(|| crate::startup_trace::next_operation("message-page-stage"));
        for message in &mut messages {
            message.chat_id.clone_from(&chat_id);
        }
        let stage_key = format!("staging:{}", uuid::Uuid::new_v4());
        let oldest = messages
            .iter()
            .min_by(|left, right| compare_message_cursor(left, right))
            .map(|message| (message.created_at.clone(), message.id.clone()));
        let newest = messages
            .iter()
            .max_by(|left, right| compare_message_cursor(left, right))
            .map(|message| (message.created_at.clone(), message.id.clone()));
        let estimated_bytes = messages.iter().fold(0u64, |total, message| {
            total.saturating_add(cached_message_payload_bytes(message))
        });

        let stage_chat_id = chat_id.clone();
        let stage_page_key = stage_key.clone();
        let stage_page_kind = format!("staging:{page_kind}");
        let stage_request_cursor = request_cursor.clone();
        let stage_next_cursor = next_cursor.clone();
        let staged_message_count = messages
            .iter()
            .map(|message| message.id.as_str())
            .collect::<HashSet<_>>()
            .len();
        let stage_primary = self
            .write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                let chat_key = super::conversations::ensure_conversation_parent_in_write(
                    txn,
                    store,
                    &stage_chat_id,
                )?;
                let primary = cache_page_primary_key_write(
                    txn,
                    store,
                    &stage_chat_id,
                    &stage_page_key,
                    true,
                )?
                .ok_or(StoreError::WriterClosed)?;
                let page = MessageCachePageRecord {
                    chat_id: stage_chat_id.clone(),
                    page_key: stage_page_key.clone(),
                    page_kind: stage_page_kind.clone(),
                    request_cursor: stage_request_cursor.clone(),
                    next_cursor: stage_next_cursor.clone(),
                    min_created_at: oldest.as_ref().map(|value| value.0.clone()),
                    min_message_id: oldest.as_ref().map(|value| value.1.clone()),
                    max_created_at: newest.as_ref().map(|value| value.0.clone()),
                    max_message_id: newest.as_ref().map(|value| value.1.clone()),
                    message_count: staged_message_count,
                    // Staging rows are hidden and do not consume the cache
                    // budget until their manifest is published.
                    estimated_bytes: 0,
                    last_accessed_at: Utc::now().timestamp_millis(),
                    is_evicted: true,
                };
                update_message_cache_page(txn, store, &primary, page)?;
                let _ = chat_key;
                Ok((primary, true))
            })
            .await?;

        let stage_result = async {
            let mut remaining = messages.into_iter();
            let mut pending = None;
            loop {
                let mut chunk = Vec::with_capacity(MESSAGE_SAVE_CHUNK_ROWS);
                let mut estimated_bytes = 0usize;
                while chunk.len() < MESSAGE_SAVE_CHUNK_ROWS {
                    let Some(message) = pending.take().or_else(|| remaining.next()) else {
                        break;
                    };
                    let row_bytes = estimate_message_write_bytes(&message)?;
                    if !chunk.is_empty()
                        && estimated_bytes.saturating_add(row_bytes) > MESSAGE_SAVE_CHUNK_BYTES
                    {
                        pending = Some(message);
                        break;
                    }
                    estimated_bytes = estimated_bytes.saturating_add(row_bytes);
                    chunk.push(message);
                    if estimated_bytes >= MESSAGE_SAVE_CHUNK_BYTES {
                        break;
                    }
                }
                if chunk.is_empty() {
                    break;
                }
                if estimated_bytes >= MESSAGE_SAVE_CHUNK_BYTES / 2
                    && let Some(operation) = trace_operation.as_deref()
                {
                    let fields = format!(
                        "chat_id={chat_id:?} page_kind={page_kind} chunk_messages={} estimated_write_bytes={estimated_bytes}",
                        chunk.len()
                    );
                    crate::startup_trace::event(
                        "message_page_stage_chunk_prepared",
                        crate::startup_trace::generation(),
                        operation,
                        &fields,
                    );
                }
                let chunk_chat_id = chat_id.clone();
                let chunk_stage_primary = stage_primary.clone();
                let chunk_page_kind = page_kind.clone();
                let chunk_trace_operation = trace_operation.clone();
                self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                    let Some(encoded_stage) =
                        store.get_for_update(txn, "message_cache_pages", &chunk_stage_primary)?
                    else {
                        return Err(StoreError::Rejected {
                            code: "local_store_page_stage_expired".to_owned(),
                            message: "A preparação da página local expirou.".to_owned(),
                        });
                    };
                    let stage: MessageCachePageRecord = decode_record(encoded_stage)?;
                    if !stage.page_kind.starts_with("staging:") {
                        return Err(StoreError::Rejected {
                            code: "local_store_page_stage_expired".to_owned(),
                            message: "A preparação da página local expirou.".to_owned(),
                        });
                    }
                    super::conversations::ensure_conversation_parent_in_write(
                        txn,
                        store,
                        &chunk_chat_id,
                    )?;
                    for message in &chunk {
                        if let Err(error) = insert_message_in_write(txn, store, message) {
                            if let Some(operation) = chunk_trace_operation.as_deref() {
                                trace_message_page_write_limit(
                                    operation,
                                    &chunk_chat_id,
                                    Some(&message.id),
                                    "stage_message_record_and_indexes",
                                    &chunk_page_kind,
                                    &error,
                                );
                            }
                            return Err(error);
                        }
                        let message_primary = message_primary_key_write(
                            txn,
                            store,
                            &chunk_chat_id,
                            &message.id,
                            false,
                        )?
                        .ok_or(StoreError::WriterClosed)?;
                        if let Err(error) = put_message_page_membership(
                            txn,
                            store,
                            &chunk_stage_primary,
                            &message_primary,
                        ) {
                            if let Some(operation) = chunk_trace_operation.as_deref() {
                                trace_message_page_write_limit(
                                    operation,
                                    &chunk_chat_id,
                                    Some(&message.id),
                                    "stage_message_page_membership",
                                    &chunk_page_kind,
                                    &error,
                                );
                            }
                            return Err(error);
                        }
                    }
                    Ok(((), !chunk.is_empty()))
                })
                .await?;
            }
            Ok::<(), AppError>(())
        }
        .await;

        if let Err(error) = stage_result {
            if let Err(cleanup_error) =
                cleanup_staged_message_page(self, chat_id, stage_primary).await
            {
                eprintln!(
                    "[local-store] message page cleanup failed code={}",
                    cleanup_error.code
                );
            }
            return Err(error);
        }
        Ok(StagedMessagePage {
            primary: stage_primary,
            estimated_bytes,
        })
    }

    pub(super) async fn persist_staged_recent_chat_message_page(
        &self,
        chat_id: String,
        messages: Vec<Message>,
        older_next_link: Option<String>,
    ) -> Result<(), AppError> {
        let activity = super::conversations::summarize_sidebar_activity(&messages);
        let preserve_cursor = messages.is_empty() && older_next_link.is_none();
        let stage = self
            .prepare_staged_message_page(
                chat_id.clone(),
                "head".to_owned(),
                None,
                older_next_link.clone(),
                messages,
            )
            .await?;
        let stage_primary = stage.primary.clone();
        let estimated_bytes = stage.estimated_bytes;
        let commit_chat_id = chat_id.clone();
        let commit_next_link = older_next_link.clone();
        let result = self
            .write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                let chat_key = super::conversations::ensure_conversation_parent_in_write(
                    txn,
                    store,
                    &commit_chat_id,
                )?;
                let previous_head_cursor =
                    head_message_page_next_cursor_in_write(txn, store, &commit_chat_id)?;
                let previous_sync = conversation_sync_in_write(txn, store, &chat_key)?;
                let preserve_existing_cursor = preserve_cursor
                    || (previous_head_cursor.is_some()
                        && previous_sync.as_ref().is_some_and(|sync| {
                            sync.older_next_link.as_deref()
                                != previous_head_cursor.as_ref().and_then(Option::as_deref)
                        }));

                publish_staged_message_page_in_write(
                    txn,
                    store,
                    &commit_chat_id,
                    &stage_primary,
                    "head",
                    commit_next_link.as_deref(),
                    estimated_bytes,
                )?;
                super::conversations::advance_sidebar_activity_summary_in_write(
                    txn,
                    store,
                    &commit_chat_id,
                    activity.clone(),
                )?;
                super::conversations::refresh_conversation_preview_in_write(
                    txn,
                    store,
                    &commit_chat_id,
                )?;
                let mut sync = previous_sync.unwrap_or_else(empty_conversation_sync);
                if !preserve_existing_cursor {
                    sync.older_next_link = commit_next_link.clone();
                }
                sync.last_sync_at = Some(Utc::now().to_rfc3339());
                sync.delta_next_link = None;
                sync.older_pagination_initialized = true;
                store.put(txn, "conversation_sync", &chat_key, &encode_record(&sync)?)?;
                evict_message_cache_pages_in_write(txn, store)?;
                Ok(((), true))
            })
            .await;
        if let Err(error) = result {
            if let Err(cleanup_error) =
                cleanup_staged_message_page(self, chat_id, stage.primary).await
            {
                eprintln!(
                    "[local-store] message page cleanup failed code={}",
                    cleanup_error.code
                );
            }
            return Err(error);
        }
        Ok(())
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn save_chat_message_page(
        &self,
        chat_id: String,
        messages: Vec<Message>,
        next_link: Option<String>,
    ) -> Result<(), AppError> {
        let _change_batch = self.begin_change_batch();
        if should_stage_message_page(&messages)? {
            let stage = self
                .prepare_staged_message_page(
                    chat_id.clone(),
                    "head".to_owned(),
                    None,
                    next_link.clone(),
                    messages,
                )
                .await?;
            let stage_primary = stage.primary.clone();
            let estimated_bytes = stage.estimated_bytes;
            let commit_chat_id = chat_id.clone();
            let commit_next_link = next_link.clone();
            let result = self
                .write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                    let chat_key = super::conversations::ensure_conversation_parent_in_write(
                        txn,
                        store,
                        &commit_chat_id,
                    )?;
                    publish_staged_message_page_in_write(
                        txn,
                        store,
                        &commit_chat_id,
                        &stage_primary,
                        "head",
                        commit_next_link.as_deref(),
                        estimated_bytes,
                    )?;
                    let mut sync = conversation_sync_in_write(txn, store, &chat_key)?
                        .unwrap_or_else(empty_conversation_sync);
                    sync.older_next_link = commit_next_link.clone();
                    sync.last_sync_at = Some(Utc::now().to_rfc3339());
                    sync.older_pagination_initialized = true;
                    store.put(txn, "conversation_sync", &chat_key, &encode_record(&sync)?)?;
                    evict_message_cache_pages_in_write(txn, store)?;
                    Ok(((), true))
                })
                .await;
            if let Err(error) = result {
                if let Err(cleanup_error) =
                    cleanup_staged_message_page(self, chat_id, stage.primary).await
                {
                    eprintln!(
                        "[local-store] message page cleanup failed code={}",
                        cleanup_error.code
                    );
                }
                return Err(error);
            }
            return Ok(());
        }
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let chat_key =
                super::conversations::ensure_conversation_parent_in_write(txn, store, &chat_id)?;
            let mut normalized = Vec::with_capacity(messages.len());
            for source in &messages {
                let mut message = source.clone();
                message.chat_id.clone_from(&chat_id);
                insert_message_in_write(txn, store, &message)?;
                normalized.push(message);
            }
            record_cached_message_page_in_write(
                txn,
                store,
                &chat_id,
                "head",
                None,
                next_link.as_deref(),
                &normalized,
            )?;
            let mut sync = conversation_sync_in_write(txn, store, &chat_key)?
                .unwrap_or_else(empty_conversation_sync);
            sync.older_next_link = next_link.clone();
            sync.last_sync_at = Some(Utc::now().to_rfc3339());
            sync.older_pagination_initialized = true;
            store.put(txn, "conversation_sync", &chat_key, &encode_record(&sync)?)?;
            evict_message_cache_pages_in_write(txn, store)?;
            Ok(((), true))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn save_older_chat_message_page(
        &self,
        chat_id: String,
        request_cursor: String,
        messages: Vec<Message>,
        next_link: Option<String>,
    ) -> Result<(), AppError> {
        self.persist_older_chat_message_page(chat_id, request_cursor, messages, next_link, true)
            .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn save_refilled_chat_message_page(
        &self,
        chat_id: String,
        request_cursor: Option<String>,
        page_kind: String,
        messages: Vec<Message>,
        next_link: Option<String>,
    ) -> Result<(), AppError> {
        let _change_batch = self.begin_change_batch();
        if page_kind == "legacy" {
            return self
                .persist_legacy_chat_message_page(chat_id, request_cursor, messages, next_link)
                .await;
        }
        if page_kind == "head" {
            return self
                .persist_refilled_head_page(chat_id, messages, next_link)
                .await;
        }
        self.persist_older_chat_message_page(
            chat_id,
            request_cursor.unwrap_or_default(),
            messages,
            next_link,
            false,
        )
        .await
    }

    async fn persist_refilled_head_page(
        &self,
        chat_id: String,
        messages: Vec<Message>,
        next_link: Option<String>,
    ) -> Result<(), AppError> {
        if should_stage_message_page(&messages)? {
            let stage = self
                .prepare_staged_message_page(
                    chat_id.clone(),
                    "head".to_owned(),
                    None,
                    next_link.clone(),
                    messages,
                )
                .await?;
            let stage_primary = stage.primary.clone();
            let estimated_bytes = stage.estimated_bytes;
            let commit_chat_id = chat_id.clone();
            let commit_next_link = next_link.clone();
            let result = self
                .write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                    super::conversations::ensure_conversation_parent_in_write(
                        txn,
                        store,
                        &commit_chat_id,
                    )?;
                    publish_staged_message_page_in_write(
                        txn,
                        store,
                        &commit_chat_id,
                        &stage_primary,
                        "head",
                        commit_next_link.as_deref(),
                        estimated_bytes,
                    )?;
                    evict_message_cache_pages_in_write(txn, store)?;
                    Ok(((), true))
                })
                .await;
            if let Err(error) = result {
                if let Err(cleanup_error) =
                    cleanup_staged_message_page(self, chat_id, stage.primary).await
                {
                    eprintln!(
                        "[local-store] message page cleanup failed code={}",
                        cleanup_error.code
                    );
                }
                return Err(error);
            }
            return Ok(());
        }
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            super::conversations::ensure_conversation_parent_in_write(txn, store, &chat_id)?;
            let mut normalized = Vec::with_capacity(messages.len());
            for source in &messages {
                let mut message = source.clone();
                message.chat_id.clone_from(&chat_id);
                insert_message_in_write(txn, store, &message)?;
                normalized.push(message);
            }
            record_cached_message_page_in_write(
                txn,
                store,
                &chat_id,
                "head",
                None,
                next_link.as_deref(),
                &normalized,
            )?;
            evict_message_cache_pages_in_write(txn, store)?;
            Ok(((), true))
        })
        .await
    }

    async fn persist_legacy_chat_message_page(
        &self,
        chat_id: String,
        request_cursor: Option<String>,
        messages: Vec<Message>,
        next_link: Option<String>,
    ) -> Result<(), AppError> {
        let request_cursor = request_cursor
            .filter(|cursor| !cursor.is_empty())
            .ok_or_else(|| {
                AppError::new(
                    "message_history_cursor",
                    "O cursor do histórico local expirou.",
                )
            })?;
        if should_stage_message_page(&messages)? {
            let oldest = messages
                .iter()
                .min_by(|left, right| compare_message_cursor(left, right))
                .cloned();
            let stage = self
                .prepare_staged_message_page(
                    chat_id.clone(),
                    "history".to_owned(),
                    Some(request_cursor),
                    next_link.clone(),
                    messages,
                )
                .await?;
            let stage_primary = stage.primary.clone();
            let estimated_bytes = stage.estimated_bytes;
            let commit_chat_id = chat_id.clone();
            let commit_next_link = next_link.clone();
            let result = self
                .write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                    super::conversations::ensure_conversation_parent_in_write(
                        txn,
                        store,
                        &commit_chat_id,
                    )?;
                    publish_staged_message_page_in_write(
                        txn,
                        store,
                        &commit_chat_id,
                        &stage_primary,
                        "history",
                        commit_next_link.as_deref(),
                        estimated_bytes,
                    )?;
                    let legacy_key = cache_page_identity(&commit_chat_id, "legacy");
                    if let Some(page_primary) =
                        identity_key_in_write(txn, store, "message_cache_page", &legacy_key, false)?
                        && let Some(mut page) = store
                            .get_for_update(txn, "message_cache_pages", &page_primary)?
                            .map(decode_record::<MessageCachePageRecord>)
                            .transpose()?
                    {
                        if let Some(next) = commit_next_link.as_ref() {
                            page.request_cursor = Some(next.clone());
                            page.next_cursor = Some(next.clone());
                            if let Some(oldest) = oldest.as_ref() {
                                let moves_boundary = match (
                                    page.max_created_at.as_deref(),
                                    page.max_message_id.as_deref(),
                                ) {
                                    (Some(current_at), Some(current_id)) => {
                                        compare_message_times(&oldest.created_at, current_at)
                                            .then_with(|| oldest.id.as_str().cmp(current_id))
                                            .is_lt()
                                    }
                                    _ => true,
                                };
                                if moves_boundary {
                                    page.max_created_at = Some(oldest.created_at.clone());
                                    page.max_message_id = Some(oldest.id.clone());
                                }
                            }
                            update_message_cache_page(txn, store, &page_primary, page)?;
                        } else {
                            delete_message_cache_page(txn, store, &page_primary)?;
                        }
                    }
                    evict_message_cache_pages_in_write(txn, store)?;
                    Ok(((), true))
                })
                .await;
            if let Err(error) = result {
                if let Err(cleanup_error) =
                    cleanup_staged_message_page(self, chat_id, stage.primary).await
                {
                    eprintln!(
                        "[local-store] message page cleanup failed code={}",
                        cleanup_error.code
                    );
                }
                return Err(error);
            }
            return Ok(());
        }
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            super::conversations::ensure_conversation_parent_in_write(txn, store, &chat_id)?;
            let mut normalized = Vec::with_capacity(messages.len());
            for source in &messages {
                let mut message = source.clone();
                message.chat_id.clone_from(&chat_id);
                insert_message_in_write(txn, store, &message)?;
                normalized.push(message);
            }
            let oldest = normalized
                .iter()
                .min_by(|left, right| compare_message_cursor(left, right));
            if !normalized.is_empty() {
                record_cached_message_page_in_write(
                    txn,
                    store,
                    &chat_id,
                    "history",
                    Some(&request_cursor),
                    next_link.as_deref(),
                    &normalized,
                )?;
            }
            let Some(chat_key) =
                identity_key_in_write(txn, store, "chat", chat_id.as_bytes(), false)?
            else {
                return Err(StoreError::WriterClosed);
            };
            let legacy_key = cache_page_identity(&chat_id, "legacy");
            if let Some(page_key) =
                identity_key_in_write(txn, store, "message_cache_page", &legacy_key, false)?
            {
                if let Some(mut page) = store
                    .get_for_update(txn, "message_cache_pages", &page_key)?
                    .map(decode_record::<MessageCachePageRecord>)
                    .transpose()?
                {
                    if let Some(next) = next_link.as_ref() {
                        page.request_cursor = Some(next.clone());
                        page.next_cursor = Some(next.clone());
                        if let Some(oldest) = oldest {
                            let moves_boundary = match (
                                page.max_created_at.as_deref(),
                                page.max_message_id.as_deref(),
                            ) {
                                (Some(current_at), Some(current_id)) => {
                                    compare_message_times(&oldest.created_at, current_at)
                                        .then_with(|| oldest.id.as_str().cmp(current_id))
                                        .is_lt()
                                }
                                _ => true,
                            };
                            if moves_boundary {
                                page.max_created_at = Some(oldest.created_at.clone());
                                page.max_message_id = Some(oldest.id.clone());
                            }
                        }
                    } else {
                        delete_message_cache_page(txn, store, &page_key)?;
                    }
                    if page.next_cursor.is_some() {
                        update_message_cache_page(txn, store, &page_key, page)?;
                    }
                }
            }
            let _ = chat_key;
            evict_message_cache_pages_in_write(txn, store)?;
            Ok(((), true))
        })
        .await
    }

    async fn persist_older_chat_message_page(
        &self,
        chat_id: String,
        request_cursor: String,
        messages: Vec<Message>,
        next_link: Option<String>,
        advance_sync_cursor: bool,
    ) -> Result<(), AppError> {
        if should_stage_message_page(&messages)? {
            let stage = self
                .prepare_staged_message_page(
                    chat_id.clone(),
                    "history".to_owned(),
                    Some(request_cursor.clone()),
                    next_link.clone(),
                    messages,
                )
                .await?;
            let stage_primary = stage.primary.clone();
            let estimated_bytes = stage.estimated_bytes;
            let commit_chat_id = chat_id.clone();
            let commit_cursor = request_cursor.clone();
            let commit_next_link = next_link.clone();
            let result = self
                .write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                    let chat_key = super::conversations::ensure_conversation_parent_in_write(
                        txn,
                        store,
                        &commit_chat_id,
                    )?;
                    publish_staged_message_page_in_write(
                        txn,
                        store,
                        &commit_chat_id,
                        &stage_primary,
                        "history",
                        commit_next_link.as_deref(),
                        estimated_bytes,
                    )?;
                    if advance_sync_cursor {
                        let mut sync = conversation_sync_in_write(txn, store, &chat_key)?
                            .unwrap_or_else(empty_conversation_sync);
                        if !sync.older_pagination_initialized
                            || sync.older_next_link.as_deref() == Some(commit_cursor.as_str())
                        {
                            sync.older_next_link = commit_next_link.clone();
                            sync.older_pagination_initialized = true;
                            store.put(
                                txn,
                                "conversation_sync",
                                &chat_key,
                                &encode_record(&sync)?,
                            )?;
                        }
                    }
                    evict_message_cache_pages_in_write(txn, store)?;
                    Ok(((), true))
                })
                .await;
            if let Err(error) = result {
                if let Err(cleanup_error) =
                    cleanup_staged_message_page(self, chat_id, stage.primary).await
                {
                    eprintln!(
                        "[local-store] message page cleanup failed code={}",
                        cleanup_error.code
                    );
                }
                return Err(error);
            }
            return Ok(());
        }
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let chat_key =
                super::conversations::ensure_conversation_parent_in_write(txn, store, &chat_id)?;
            let mut normalized = Vec::with_capacity(messages.len());
            for source in &messages {
                let mut message = source.clone();
                message.chat_id.clone_from(&chat_id);
                insert_message_in_write(txn, store, &message)?;
                normalized.push(message);
            }
            record_cached_message_page_in_write(
                txn,
                store,
                &chat_id,
                "history",
                Some(&request_cursor),
                next_link.as_deref(),
                &normalized,
            )?;
            if advance_sync_cursor {
                let mut sync = conversation_sync_in_write(txn, store, &chat_key)?
                    .unwrap_or_else(empty_conversation_sync);
                if !sync.older_pagination_initialized
                    || sync.older_next_link.as_deref() == Some(request_cursor.as_str())
                {
                    sync.older_next_link = next_link.clone();
                    sync.older_pagination_initialized = true;
                    store.put(txn, "conversation_sync", &chat_key, &encode_record(&sync)?)?;
                }
            }
            evict_message_cache_pages_in_write(txn, store)?;
            Ok(((), true))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn evicted_message_page_between(
        &self,
        chat_id: String,
        before_created_at: String,
        before_id: String,
    ) -> Result<Option<EvictedMessagePage>, AppError> {
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            let Some(chat_key) = identity_key_in_read(txn, store, "chat", chat_id.as_bytes())?
            else {
                return Ok(None);
            };
            let mut best: Option<MessageCachePageRecord> = None;
            visit_chat_cache_pages_in_read(txn, store, &chat_key, |page| {
                if !page.is_evicted
                    || !matches!(page.page_kind.as_str(), "head" | "history" | "legacy")
                    || page.min_created_at.as_deref().is_none_or(|min| {
                        !message_cursor_less(
                            min,
                            page.min_message_id.as_deref().unwrap_or(""),
                            &before_created_at,
                            &before_id,
                        )
                    })
                {
                    return Ok(false);
                }
                if best.as_ref().is_none_or(|current| {
                    message_cursor_less(
                        current.max_created_at.as_deref().unwrap_or_default(),
                        current.max_message_id.as_deref().unwrap_or_default(),
                        page.max_created_at.as_deref().unwrap_or_default(),
                        page.max_message_id.as_deref().unwrap_or_default(),
                    )
                }) {
                    best = Some(page.clone());
                }
                Ok(false)
            })?;
            Ok(best.map(|page| {
                EvictedMessagePage::new(
                    page.request_cursor,
                    page.page_kind,
                    page.max_created_at
                        .or(page.min_created_at)
                        .unwrap_or_default(),
                    page.max_message_id
                        .or(page.min_message_id)
                        .unwrap_or_default(),
                )
            }))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn set_keep_chat_history_offline(
        &self,
        chat_id: String,
        keep_offline: bool,
    ) -> Result<(), AppError> {
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let chat_key =
                super::conversations::ensure_conversation_parent_in_write(txn, store, &chat_id)?;
            if keep_offline {
                let record = OfflineHistoryPinRecord {
                    pinned_at: Utc::now().timestamp_millis(),
                };
                store.put(
                    txn,
                    "offline_history_pins",
                    &chat_key,
                    &encode_record(&record)?,
                )?;
                Ok(((), true))
            } else {
                let changed = store.delete(txn, "offline_history_pins", &chat_key)?;
                let evicted = evict_message_cache_pages_in_write(txn, store)?;
                Ok(((), changed || evicted != 0))
            }
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn save_channel_replies(
        &self,
        channel_history_id: String,
        parent_message_id: String,
        replies: Vec<ChannelReply>,
    ) -> Result<(), AppError> {
        if replies.is_empty() {
            return Ok(());
        }
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let Some((_, parent_key)) = channel_thread_keys_write(
                txn,
                store,
                &channel_history_id,
                &parent_message_id,
                false,
            )? else {
                return Err(rejected(
                    "channel_thread_missing",
                    "A mensagem principal foi removida do histórico local do canal. Sincronize o canal e tente novamente.",
                ));
            };
            if store
                .get_for_update(txn, "messages", &parent_key)?
                .is_none()
            {
                return Err(rejected(
                    "channel_thread_missing",
                    "A mensagem principal foi removida do histórico local do canal. Sincronize o canal e tente novamente.",
                ));
            }

            let mut changed = false;
            let mut newest_reply: Option<String> = None;
            for source in &replies {
                let reply = source.clone();
                let primary = channel_reply_primary_identity(
                    &channel_history_id,
                    &parent_message_id,
                    &reply.id,
                );
                let key = identity_key_in_write(
                    txn,
                    store,
                    "channel_reply",
                    &primary,
                    true,
                )?
                .ok_or(StoreError::WriterClosed)?;
                let previous = store
                    .get_for_update(txn, "channel_replies", &key)?
                    .map(decode_record::<ChannelReplyRecord>)
                    .transpose()?;
                if let Some(previous) = &previous {
                    remove_channel_reply_index(
                        txn,
                        store,
                        &channel_history_id,
                        &parent_message_id,
                        &key,
                        &previous.reply,
                    )?;
                }
                let reply = normalize_channel_reply_ids(
                    reply,
                    &channel_history_id,
                    &parent_message_id,
                );
                if let Some(previous) = previous.as_ref() {
                    let previous_reply = normalize_channel_reply_ids(
                        previous.reply.clone(),
                        &channel_history_id,
                        &parent_message_id,
                    );
                    sync_reply_media_dirty_after_update(
                        txn,
                        store,
                        &channel_history_id,
                        &previous_reply,
                        &reply,
                    )?;
                } else {
                    sync_reply_media_dirty_after_insert(
                        txn,
                        store,
                        &channel_history_id,
                        &reply,
                    )?;
                }
                if newest_reply
                    .as_deref()
                    .is_none_or(|current| compare_message_times(&reply.created_at, current).is_gt())
                {
                    newest_reply = Some(reply.created_at.clone());
                }
                let record = ChannelReplyRecord {
                    history_id: channel_history_id.clone(),
                    reply,
                };
                store.put(
                    txn,
                    "channel_replies",
                    &key,
                    &encode_record(&record)?,
                )?;
                put_channel_reply_index(
                    txn,
                    store,
                    &channel_history_id,
                    &parent_message_id,
                    &key,
                    &record.reply,
                )?;
                changed = true;
            }
            if let Some(newest_reply) = newest_reply.as_deref() {
                super::teams::record_channel_reply_activity_in_write(
                    txn,
                    store,
                    &channel_history_id,
                    &parent_message_id,
                    newest_reply,
                )?;
            }
            Ok(((), changed))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn get_channel_reply(
        &self,
        channel_history_id: String,
        parent_message_id: String,
        reply_id: String,
    ) -> Result<Option<ChannelReply>, AppError> {
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            let identity =
                channel_reply_primary_identity(&channel_history_id, &parent_message_id, &reply_id);
            let Some(key) = identity_key_in_read(txn, store, "channel_reply", &identity)? else {
                return Ok(None);
            };
            let Some(encoded) = store.get(txn, "channel_replies", &key)? else {
                return Ok(None);
            };
            let record: ChannelReplyRecord = decode_record(encoded)?;
            Ok(Some(normalize_channel_reply_ids(
                record.reply,
                &channel_history_id,
                &parent_message_id,
            )))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn latest_channel_replies(
        &self,
        channel_history_id: String,
        parent_message_id: String,
        limit: usize,
    ) -> Result<ChannelReplyPage, AppError> {
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            let limit = limit.clamp(1, 100);
            let mut replies = read_channel_replies(
                txn,
                store,
                &channel_history_id,
                &parent_message_id,
                limit.saturating_add(1),
                None,
            )?;
            let has_local_older = replies.len() > limit;
            if has_local_older {
                replies.pop();
            }
            replies.reverse();
            let has_remote_older = channel_thread_next_link_in_read(
                txn,
                store,
                &channel_history_id,
                &parent_message_id,
            )?
            .is_some();
            Ok(ChannelReplyPage {
                items: replies,
                has_more_older: has_local_older || has_remote_older,
            })
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn channel_replies_before(
        &self,
        channel_history_id: String,
        parent_message_id: String,
        before_created_at: String,
        before_id: String,
        limit: usize,
    ) -> Result<ChannelReplyPage, AppError> {
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            let limit = limit.clamp(1, 100);
            let cursor = channel_thread_keys_read(
                txn,
                store,
                &channel_history_id,
                &parent_message_id,
            )?
            .map(|(history_key, parent_key)| {
                channel_reply_cursor_key(&history_key, &parent_key, &before_created_at, &before_id)
            });
            let mut replies = read_channel_replies(
                txn,
                store,
                &channel_history_id,
                &parent_message_id,
                limit.saturating_add(1),
                cursor,
            )?;
            let has_local_older = replies.len() > limit;
            if has_local_older {
                replies.pop();
            }
            replies.reverse();
            let has_remote_older = channel_thread_next_link_in_read(
                txn,
                store,
                &channel_history_id,
                &parent_message_id,
            )?
            .is_some();
            Ok(ChannelReplyPage {
                items: replies,
                has_more_older: has_local_older || has_remote_older,
            })
        })
        .await
    }

    pub(super) fn channel_reply_count_in_write(
        txn: &mut WriteTransaction<'_>,
        store: &LocalStore,
        channel_history_id: &str,
        parent_message_id: &str,
    ) -> Result<usize, StoreError> {
        let Some((history_key, parent_key)) =
            channel_thread_keys_write(txn, store, channel_history_id, parent_message_id, false)?
        else {
            return Ok(0);
        };
        let prefix = channel_thread_prefix(&history_key, &parent_key);
        let Some(end) = prefix_successor(&prefix) else {
            return Ok(0);
        };
        let mut count = 0usize;
        let mut after: Option<Vec<u8>> = None;
        loop {
            let rows = match after.as_deref() {
                Some(key) => store.range_after_for_update(
                    txn,
                    "channel_replies_by_thread_time",
                    key,
                    &end,
                    MESSAGE_SCAN_PAGE_SIZE,
                )?,
                None => store.range_for_update(
                    txn,
                    "channel_replies_by_thread_time",
                    &prefix,
                    &end,
                    MESSAGE_SCAN_PAGE_SIZE,
                )?,
            };
            if rows.is_empty() {
                break;
            }
            count = count.saturating_add(rows.len());
            after = rows.last().map(|(key, _)| key.clone());
            if rows.len() < MESSAGE_SCAN_PAGE_SIZE {
                break;
            }
        }
        Ok(count)
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn channel_thread_pagination_initialized(
        &self,
        channel_history_id: String,
        parent_message_id: String,
    ) -> Result<bool, AppError> {
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            Ok(
                channel_thread_sync_in_read(txn, store, &channel_history_id, &parent_message_id)?
                    .is_some_and(|sync| sync.older_pagination_initialized),
            )
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn channel_thread_next_link(
        &self,
        channel_history_id: String,
        parent_message_id: String,
    ) -> Result<Option<String>, AppError> {
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            Ok(channel_thread_next_link_in_read(
                txn,
                store,
                &channel_history_id,
                &parent_message_id,
            )?)
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn save_channel_thread_next_link(
        &self,
        channel_history_id: String,
        parent_message_id: String,
        next_link: Option<String>,
    ) -> Result<(), AppError> {
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let Some((history_key, parent_key)) = channel_thread_keys_write(
                txn,
                store,
                &channel_history_id,
                &parent_message_id,
                false,
            )? else {
                return Err(rejected(
                    "channel_thread_missing",
                    "A mensagem principal foi removida do histórico local do canal. Sincronize o canal e tente novamente.",
                ));
            };
            if store.get_for_update(txn, "messages", &parent_key)?.is_none() {
                return Err(rejected(
                    "channel_thread_missing",
                    "A mensagem principal foi removida do histórico local do canal. Sincronize o canal e tente novamente.",
                ));
            }
            let key = channel_thread_sync_key(&history_key, &parent_key);
            let record = ChannelThreadSyncRecord {
                older_next_link: next_link.clone(),
                older_pagination_initialized: true,
            };
            store.put(
                txn,
                "channel_thread_sync",
                &key,
                &encode_record(&record)?,
            )?;
            Ok(((), true))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn get_message(
        &self,
        chat_id: String,
        id: String,
    ) -> Result<Option<Message>, AppError> {
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            let Some(key) = message_primary_key_read(txn, store, &chat_id, &id)? else {
                return Ok(None);
            };
            let Some(encoded) = store.get(txn, "messages", &key)? else {
                return Ok(None);
            };
            let mut record: StoredMessageRecord = decode_record(encoded)?;
            recover_stored_message(&mut record);
            Ok(Some(record.message))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn messages_by_ids(
        &self,
        chat_id: String,
        ids: Vec<String>,
    ) -> Result<Vec<Message>, AppError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            let mut messages = Vec::with_capacity(ids.len());
            let mut seen = HashSet::with_capacity(ids.len());
            for id in &ids {
                if !seen.insert(id) {
                    continue;
                }
                let Some(key) = message_primary_key_read(txn, store, &chat_id, id)? else {
                    continue;
                };
                if let Some(encoded) = store.get(txn, "messages", &key)? {
                    let mut record: StoredMessageRecord = decode_record(encoded)?;
                    recover_stored_message(&mut record);
                    messages.push(record.message);
                }
            }
            Ok(messages)
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn apply_message_change(&self, message: Message) -> Result<(), AppError> {
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let Some(conversation_key) = identity_key_in_write(
                txn,
                store,
                "conversation",
                message.chat_id.as_bytes(),
                false,
            )?
            else {
                return Err(rejected(
                    "message_parent_missing",
                    "A conversa da mensagem não existe mais no armazenamento local.",
                ));
            };
            if store
                .get_for_update(txn, "conversations", &conversation_key)?
                .is_none()
            {
                return Err(rejected(
                    "message_parent_missing",
                    "A conversa da mensagem não existe mais no armazenamento local.",
                ));
            }
            let changed = insert_message_in_write(txn, store, &message)?;
            if changed {
                append_live_cached_message_in_write(txn, store, &message)?;
                super::conversations::refresh_conversation_preview_in_write(
                    txn,
                    store,
                    &message.chat_id,
                )?;
            }
            let evicted = evict_message_cache_pages_in_write(txn, store)?;
            Ok(((), changed || evicted != 0))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn latest_messages(
        &self,
        chat_id: String,
        limit: usize,
    ) -> Result<MessagePage, AppError> {
        self.query_latest_messages(chat_id, limit, true).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn latest_messages_for_projection(
        &self,
        chat_id: String,
        limit: usize,
    ) -> Result<MessagePage, AppError> {
        self.query_latest_messages(chat_id, limit, false).await
    }

    async fn query_latest_messages(
        &self,
        chat_id: String,
        limit: usize,
        touch_cache: bool,
    ) -> Result<MessagePage, AppError> {
        let page = self
            .read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
                let limit = limit.clamp(1, 100);
                let messages =
                    latest_visible_messages_in_read(txn, store, &chat_id, limit.saturating_add(1))?;
                let mut messages = messages;
                let has_local_older = messages.len() > limit;
                if has_local_older {
                    messages.remove(0);
                }
                let has_remote_older = chat_has_older_history_in_read(txn, store, &chat_id)?;
                Ok(MessagePage {
                    items: messages,
                    has_more_older: has_local_older || has_remote_older,
                })
            })
            .await?;
        if touch_cache && !page.items.is_empty() {
            let chat_id = page
                .items
                .first()
                .map(|message| message.chat_id.clone())
                .unwrap_or_default();
            let touched_messages = page.items.clone();
            self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                let changed =
                    touch_cached_message_pages_in_write(txn, store, &chat_id, &touched_messages)?;
                Ok(((), changed))
            })
            .await?;
        }
        Ok(page)
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn message_count(&self, chat_id: String) -> Result<u64, AppError> {
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            let Some(chat_key) = identity_key_in_read(txn, store, "chat", chat_id.as_bytes())?
            else {
                return Ok(0);
            };
            let Some(bytes) = store.get(txn, "message_counts", &chat_key)? else {
                return Ok(0);
            };
            Ok(decode_record(bytes)?)
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn oldest_message_cursor(
        &self,
        chat_id: String,
    ) -> Result<Option<MessageWindowCursor>, AppError> {
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            let Some(chat_key) = identity_key_in_read(txn, store, "chat", chat_id.as_bytes())?
            else {
                return Ok(None);
            };
            let Some(end) = prefix_successor(&chat_key) else {
                return Ok(None);
            };
            let Some((_, primary_key)) = store
                .range(txn, "messages_by_chat_chronological", &chat_key, &end, 1)?
                .into_iter()
                .next()
            else {
                return Ok(None);
            };
            let Some(encoded) = store.get(txn, "messages", &primary_key)? else {
                return Ok(None);
            };
            let record: StoredMessageRecord = decode_record(encoded)?;
            Ok(Some(MessageWindowCursor {
                id: record.message.id,
                created_at: record.message.created_at,
            }))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    #[cfg_attr(
        feature = "dev-profiling",
        tracing::instrument(skip_all, name = "history.local_page")
    )]
    pub(crate) async fn messages_before(
        &self,
        chat_id: String,
        before_created_at: String,
        before_id: String,
        limit: usize,
    ) -> Result<MessagePage, AppError> {
        let page = self
            .messages_before_for_projection(chat_id.clone(), before_created_at, before_id, limit)
            .await?;
        if !page.items.is_empty() {
            let touched_messages = page.items.clone();
            self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                let changed =
                    touch_cached_message_pages_in_write(txn, store, &chat_id, &touched_messages)?;
                Ok(((), changed))
            })
            .await?;
        }
        Ok(page)
    }

    /// Read-only viewport retrieval: cache-recency writes must not delay a
    /// history page. Explicit cache-mutating consumers retain messages_before.
    #[cfg_attr(
        feature = "dev-profiling",
        tracing::instrument(skip_all, name = "history.local_projection")
    )]
    pub(crate) async fn messages_before_for_projection(
        &self,
        chat_id: String,
        before_created_at: String,
        before_id: String,
        limit: usize,
    ) -> Result<MessagePage, AppError> {
        let read_chat_id = chat_id.clone();
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            let limit = limit.clamp(1, 100);
            let messages = messages_before_in_read(
                txn,
                store,
                &read_chat_id,
                &before_created_at,
                &before_id,
                limit.saturating_add(1),
            )?;
            let mut messages = messages;
            let has_local_older = messages.len() > limit;
            if has_local_older {
                messages.pop();
            }
            messages.reverse();
            // A full local page already proves there is older history. Avoid
            // scanning every cache-page metadata row on each viewport request.
            let has_remote_older = !has_local_older
                && chat_has_older_history_before_in_read(
                    txn,
                    store,
                    &read_chat_id,
                    &before_created_at,
                    &before_id,
                )?;
            Ok(MessagePage {
                items: messages,
                has_more_older: has_local_older || has_remote_older,
            })
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn messages_after(
        &self,
        chat_id: String,
        after_created_at: String,
        after_id: String,
        limit: usize,
    ) -> Result<(Vec<Message>, bool), AppError> {
        let (messages, has_more) = self
            .read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
                messages_after_in_read(
                    txn,
                    store,
                    &chat_id,
                    &after_created_at,
                    &after_id,
                    limit.clamp(1, 100).saturating_add(1),
                )
            })
            .await?;
        let mut messages = messages;
        let has_more = has_more || messages.len() > limit.clamp(1, 100);
        messages.truncate(limit.clamp(1, 100));
        if !messages.is_empty() {
            let chat_id = messages[0].chat_id.clone();
            let touched_messages = messages.clone();
            self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                let changed =
                    touch_cached_message_pages_in_write(txn, store, &chat_id, &touched_messages)?;
                Ok(((), changed))
            })
            .await?;
        }
        Ok((messages, has_more))
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn get_older_next_link(
        &self,
        chat_id: String,
    ) -> Result<Option<String>, AppError> {
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            Ok(conversation_sync_in_read(txn, store, &chat_id)?
                .and_then(|sync| sync.older_next_link))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn older_pagination_initialized(
        &self,
        chat_id: String,
    ) -> Result<bool, AppError> {
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            Ok(conversation_sync_in_read(txn, store, &chat_id)?
                .is_some_and(|sync| sync.older_pagination_initialized))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn save_older_next_link(
        &self,
        chat_id: String,
        next_link: Option<String>,
    ) -> Result<(), AppError> {
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let chat_key =
                super::conversations::ensure_conversation_parent_in_write(txn, store, &chat_id)?;
            let mut sync = conversation_sync_in_write(txn, store, &chat_key)?
                .unwrap_or_else(empty_conversation_sync);
            sync.older_next_link = next_link.clone();
            sync.last_sync_at = Some(Utc::now().to_rfc3339());
            sync.older_pagination_initialized = true;
            store.put(txn, "conversation_sync", &chat_key, &encode_record(&sync)?)?;
            Ok(((), true))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn insert_pending_message(&self, message: Message) -> Result<(), AppError> {
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            super::conversations::ensure_conversation_parent_in_write(
                txn,
                store,
                &message.chat_id,
            )?;
            let changed = insert_message_in_write(txn, store, &message)?;
            append_live_cached_message_in_write(txn, store, &message)?;
            if changed {
                super::conversations::refresh_conversation_preview_in_write(
                    txn,
                    store,
                    &message.chat_id,
                )?;
            }
            let evicted = evict_message_cache_pages_in_write(txn, store)?;
            Ok(((), changed || evicted != 0))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn reconcile_sent_message(
        &self,
        local_id: String,
        sent: Message,
    ) -> Result<(), AppError> {
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            super::conversations::ensure_conversation_parent_in_write(txn, store, &sent.chat_id)?;
            if let Some(local_key) =
                message_primary_key_write(txn, store, &sent.chat_id, &local_id, false)?
            {
                delete_message_in_write(txn, store, &local_key)?;
            }
            delete_outgoing_message_in_write(txn, store, &sent.chat_id, &local_id)?;
            insert_message_in_write(txn, store, &sent)?;
            append_live_cached_message_in_write(txn, store, &sent)?;
            super::conversations::advance_sidebar_activity_in_write(
                txn,
                store,
                &sent.chat_id,
                std::slice::from_ref(&sent),
            )?;
            super::conversations::refresh_conversation_preview_in_write(txn, store, &sent.chat_id)?;
            evict_message_cache_pages_in_write(txn, store)?;
            Ok(((), true))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn enqueue_outgoing_message(
        &self,
        message: Message,
        payload_json: String,
    ) -> Result<(), AppError> {
        if payload_json.len() > OUTGOING_MESSAGE_PAYLOAD_LIMIT_BYTES {
            return Err(AppError::new(
                "outgoing_outbox_payload_too_large",
                "O conteúdo pendente excede o limite local de envio.",
            ));
        }
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            super::conversations::ensure_conversation_parent_in_write(
                txn,
                store,
                &message.chat_id,
            )?;
            let bytes = metadata_in_write(txn, store, OUTBOX_SIZE_METADATA_KEY)?
                .and_then(|value| value.parse::<i64>().ok())
                .unwrap_or_default();
            let primary = outbox_primary_key_write(
                txn,
                store,
                &message.chat_id,
                &message.id,
                true,
            )?
            .ok_or(StoreError::WriterClosed)?;
            let previous = store
                .get_for_update(txn, "outgoing_message_outbox", &primary)?
                .map(decode_record::<OutgoingMessageRecord>)
                .transpose()?;
            if previous.is_some() {
                return Ok(((), false));
            }
            let next_size = bytes.saturating_add(payload_json.len().min(i64::MAX as usize) as i64);
            if next_size > OUTGOING_OUTBOX_BUDGET_BYTES {
                return Err(rejected(
                    "outgoing_outbox_full",
                    "A fila local de envios atingiu o limite. Resolva os envios pendentes antes de continuar.",
                ));
            }
            let mut previous_preview = None;
            let mut previous_last_message_at = None;
            if let Some(conversation_key) = identity_key_in_write(
                txn,
                store,
                "conversation",
                message.chat_id.as_bytes(),
                false,
            )? && let Some(encoded) = store.get_for_update(txn, "conversations", &conversation_key)?
            {
                let conversation: StoredConversationRecord = decode_record(encoded)?;
                previous_preview = Some(conversation.conversation.preview);
                previous_last_message_at = conversation.conversation.last_message_at;
            }
            insert_message_in_write(txn, store, &message)?;
            append_live_cached_message_in_write(txn, store, &message)?;
            let record = OutgoingMessageRecord {
                chat_id: message.chat_id.clone(),
                local_message_id: message.id.clone(),
                payload_json: payload_json.clone(),
                state: "queued".to_owned(),
                created_at: Utc::now().to_rfc3339(),
                previous_preview,
                previous_last_message_at,
            };
            store.put(
                txn,
                "outgoing_message_outbox",
                &primary,
                &encode_record(&record)?,
            )?;
            put_outbox_state_index(txn, store, &primary, &record)?;
            set_metadata(txn, store, OUTBOX_SIZE_METADATA_KEY, &next_size.to_string())?;
            super::conversations::advance_sidebar_activity_in_write(
                txn,
                store,
                &message.chat_id,
                std::slice::from_ref(&message),
            )?;
            super::conversations::refresh_conversation_preview_in_write(
                txn,
                store,
                &message.chat_id,
            )?;
            evict_message_cache_pages_in_write(txn, store)?;
            Ok(((), true))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn discard_uncertain_outgoing_message(
        &self,
        chat_id: String,
        local_message_id: String,
    ) -> Result<(), AppError> {
        if !local_message_id.starts_with("local:") {
            return Err(AppError::new(
                "outgoing_message_not_uncertain",
                "Só é possível remover uma mensagem local de envio incerto.",
            ));
        }
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let Some(primary) =
                outbox_primary_key_write(txn, store, &chat_id, &local_message_id, false)?
            else {
                return Err(rejected(
                    "outgoing_message_not_uncertain",
                    "O envio não está mais disponível para resolução local.",
                ));
            };
            let record = store
                .get_for_update(txn, "outgoing_message_outbox", &primary)?
                .map(decode_record::<OutgoingMessageRecord>)
                .transpose()?
                .filter(|record| record.state == "uncertain")
                .ok_or_else(|| {
                    rejected(
                        "outgoing_message_not_uncertain",
                        "O envio não está mais disponível para resolução local.",
                    )
                })?;
            let Some(message_key) =
                message_primary_key_write(txn, store, &chat_id, &local_message_id, false)?
            else {
                return Err(rejected(
                    "outgoing_message_not_uncertain",
                    "O envio mudou de estado e não foi removido.",
                ));
            };
            let current = store
                .get_for_update(txn, "messages", &message_key)?
                .map(decode_record::<StoredMessageRecord>)
                .transpose()?
                .ok_or_else(|| {
                    rejected(
                        "outgoing_message_not_uncertain",
                        "O envio mudou de estado e não foi removido.",
                    )
                })?;
            if !matches!(
                current.message.delivery_state.as_str(),
                "uncertain" | "failed"
            ) {
                return Err(rejected(
                    "outgoing_message_not_uncertain",
                    "O envio mudou de estado e não foi removido.",
                ));
            }
            let latest = latest_message_key_in_write(txn, store, &chat_id)?;
            let is_still_latest = latest.as_deref() == Some(message_key.as_slice());
            delete_message_in_write(txn, store, &message_key)?;
            delete_outgoing_message_in_write(txn, store, &chat_id, &local_message_id)?;
            if is_still_latest {
                super::conversations::restore_conversation_preview_in_write(
                    txn,
                    store,
                    &chat_id,
                    record.previous_preview.as_deref(),
                    record.previous_last_message_at.as_deref(),
                )?;
            }
            evict_message_cache_pages_in_write(txn, store)?;
            Ok(((), true))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn claim_next_safe_outgoing_message(
        &self,
    ) -> Result<Option<SafeOutgoingMessage>, AppError> {
        self.write_named(|txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let mut prefix = Vec::new();
            push_string_component(&mut prefix, "queued");
            let Some(end) = prefix_successor(&prefix) else {
                return Ok((None, false));
            };
            let Some((index, primary)) = store
                .range_for_update(txn, "outgoing_outbox_by_state_time", &prefix, &end, 1)?
                .into_iter()
                .next()
            else {
                return Ok((None, false));
            };
            let Some(encoded) = store.get_for_update(txn, "outgoing_message_outbox", &primary)?
            else {
                store.delete(txn, "outgoing_outbox_by_state_time", &index)?;
                return Ok((None, true));
            };
            let mut record: OutgoingMessageRecord = decode_record(encoded)?;
            record.state = "attempting".to_owned();
            store.delete(txn, "outgoing_outbox_by_state_time", &index)?;
            store.put(
                txn,
                "outgoing_message_outbox",
                &primary,
                &encode_record(&record)?,
            )?;
            put_outbox_state_index(txn, store, &primary, &record)?;
            Ok((
                Some(SafeOutgoingMessage {
                    chat_id: record.chat_id,
                    local_message_id: record.local_message_id,
                    payload_json: record.payload_json,
                }),
                true,
            ))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn mark_outgoing_message_attempting(
        &self,
        chat_id: String,
        local_message_id: String,
    ) -> Result<(), AppError> {
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let Some(primary) =
                outbox_primary_key_write(txn, store, &chat_id, &local_message_id, false)?
            else {
                return Err(rejected(
                    "outgoing_outbox_state",
                    "O envio local não está disponível para iniciar.",
                ));
            };
            let Some(mut record) = store
                .get_for_update(txn, "outgoing_message_outbox", &primary)?
                .map(decode_record::<OutgoingMessageRecord>)
                .transpose()?
            else {
                return Err(rejected(
                    "outgoing_outbox_state",
                    "O envio local não está disponível para iniciar.",
                ));
            };
            if record.state != "queued" {
                return Err(rejected(
                    "outgoing_outbox_state",
                    "O envio local não está disponível para iniciar.",
                ));
            }
            remove_outbox_state_index(txn, store, &primary, &record)?;
            record.state = "attempting".to_owned();
            store.put(
                txn,
                "outgoing_message_outbox",
                &primary,
                &encode_record(&record)?,
            )?;
            put_outbox_state_index(txn, store, &primary, &record)?;
            Ok(((), true))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn mark_message_uncertain(
        &self,
        chat_id: String,
        id: String,
    ) -> Result<(), AppError> {
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let Some(primary) = message_primary_key_write(txn, store, &chat_id, &id, false)? else {
                return Ok(((), false));
            };
            let Some(mut stored) = store
                .get_for_update(txn, "messages", &primary)?
                .map(decode_record::<StoredMessageRecord>)
                .transpose()?
            else {
                return Ok(((), false));
            };
            let changed = stored.message.delivery_state != "uncertain";
            if changed {
                let previous = stored.message.clone();
                stored.message.delivery_state = "uncertain".to_owned();
                sync_root_media_dirty_after_update(txn, store, &previous, &stored.message)?;
                store.put(txn, "messages", &primary, &encode_record(&stored)?)?;
            }
            if let Some(outbox) = outbox_primary_key_write(txn, store, &chat_id, &id, false)?
                && let Some(mut record) = store
                    .get_for_update(txn, "outgoing_message_outbox", &outbox)?
                    .map(decode_record::<OutgoingMessageRecord>)
                    .transpose()?
                && record.state != "uncertain"
            {
                remove_outbox_state_index(txn, store, &outbox, &record)?;
                record.state = "uncertain".to_owned();
                store.put(
                    txn,
                    "outgoing_message_outbox",
                    &outbox,
                    &encode_record(&record)?,
                )?;
                put_outbox_state_index(txn, store, &outbox, &record)?;
                return Ok(((), true));
            }
            Ok(((), changed))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn persist_realtime_message_invalidation(
        &self,
        account_id: Option<String>,
        chat_id: String,
        message_id: Option<String>,
        kind: String,
        received_at: u64,
        inline_resource: Option<serde_json::Value>,
    ) -> Result<(), AppError> {
        if chat_id.is_empty()
            || chat_id.len() > 512
            || chat_id.chars().any(char::is_control)
            || kind.is_empty()
            || kind.len() > 64
            || kind.chars().any(char::is_control)
            || message_id
                .as_deref()
                .is_some_and(|id| id.len() > 512 || id.chars().any(char::is_control))
        {
            return Err(AppError::new(
                "realtime_inbox_event_invalid",
                "A invalidação realtime recebida é inválida.",
            ));
        }
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let current_account = metadata_in_write(txn, store, "current_user_id")?;
            if account_id.as_deref().is_none()
                || current_account.as_deref() != account_id.as_deref()
            {
                return Err(rejected(
                    "realtime_inbox_account_changed",
                    "A conta do evento em tempo real não é mais a conta atual.",
                ));
            }
            let chat_key = identity_key_in_write(txn, store, "chat", chat_id.as_bytes(), true)?
                .ok_or(StoreError::WriterClosed)?;
            let received_at = received_at.min(i64::MAX as u64);
            let raw_key = realtime_identity(&chat_id, message_id.as_deref(), &kind, received_at);
            let primary = identity_key_in_write(txn, store, "realtime_message", &raw_key, true)?
                .ok_or(StoreError::WriterClosed)?;
            if store
                .get_for_update(txn, "realtime_message_inbox", &primary)?
                .is_some()
            {
                return Ok(((), false));
            }
            let sequence =
                next_sequence(txn, store, REALTIME_SEQUENCE_METADATA_KEY)?.saturating_add(1);
            let record = RealtimeInboxRecord {
                chat_id: chat_id.clone(),
                message_id: message_id.clone(),
                kind: kind.clone(),
                received_at,
                inline_resource: inline_resource.clone(),
                attempt_count: 0,
                next_retry_at: i64::MIN,
                sequence,
            };
            store.put(
                txn,
                "realtime_message_inbox",
                &primary,
                &encode_record(&record)?,
            )?;
            put_realtime_indexes(txn, store, &chat_key, &primary, &record)?;
            set_sequence(txn, store, REALTIME_SEQUENCE_METADATA_KEY, sequence)?;
            Ok(((), true))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn pending_realtime_message_invalidations(
        &self,
        priority_chat_id: Option<String>,
        limit: usize,
        replay_started_at: i64,
    ) -> Result<Vec<RealtimeMessageInvalidation>, AppError> {
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            let limit = limit.clamp(1, 32);
            if replay_started_at < 0 {
                return Ok(Vec::new());
            }
            let mut seen = HashSet::new();
            let mut result = Vec::with_capacity(limit);
            if let Some(priority) = priority_chat_id
                .as_deref()
                .filter(|value| !value.is_empty())
                && let Some(chat_key) =
                    identity_key_in_read(txn, store, "chat", priority.as_bytes())?
            {
                let mut end = chat_key.clone();
                end.extend_from_slice(&sortable_i64(replay_started_at));
                end.extend_from_slice(&[u8::MAX; 480]);
                let priority_rows = collect_due_realtime_rows(
                    txn,
                    store,
                    "realtime_inbox_by_chat_retry",
                    &chat_key,
                    &end,
                    replay_started_at,
                    limit,
                    &seen,
                )?;
                for row in priority_rows {
                    seen.insert(row.primary);
                    result.push(row.invalidation);
                }
            }
            if result.len() < limit {
                let mut end = sortable_i64(replay_started_at).to_vec();
                end.extend_from_slice(&[u8::MAX; 480]);
                let rows = collect_due_realtime_rows(
                    txn,
                    store,
                    "realtime_inbox_by_retry_time",
                    &[],
                    &end,
                    replay_started_at,
                    limit - result.len(),
                    &seen,
                )?;
                for row in rows {
                    seen.insert(row.primary);
                    result.push(row.invalidation);
                }
            }
            Ok(result)
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn defer_realtime_message_invalidation(
        &self,
        chat_id: String,
        message_id: Option<String>,
        kind: String,
        received_at: u64,
    ) -> Result<(), AppError> {
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let raw_key = realtime_identity(
                &chat_id,
                message_id.as_deref(),
                &kind,
                received_at.min(i64::MAX as u64),
            );
            let Some(primary) =
                identity_key_in_write(txn, store, "realtime_message", &raw_key, false)?
            else {
                return Ok(((), false));
            };
            let Some(mut record) = store
                .get_for_update(txn, "realtime_message_inbox", &primary)?
                .map(decode_record::<RealtimeInboxRecord>)
                .transpose()?
            else {
                return Ok(((), false));
            };
            let chat_key =
                identity_key_in_write(txn, store, "chat", record.chat_id.as_bytes(), false)?
                    .ok_or(StoreError::WriterClosed)?;
            remove_realtime_indexes(txn, store, &chat_key, &primary, &record)?;
            let now = Utc::now().timestamp_millis();
            let delay = if record.attempt_count >= 10 {
                15 * 60 * 1000
            } else {
                (1000_i64.saturating_mul(1_i64 << record.attempt_count.min(10))).min(15 * 60 * 1000)
            };
            record.attempt_count = record.attempt_count.saturating_add(1).min(10);
            record.next_retry_at = now.saturating_add(delay);
            store.put(
                txn,
                "realtime_message_inbox",
                &primary,
                &encode_record(&record)?,
            )?;
            put_realtime_indexes(txn, store, &chat_key, &primary, &record)?;
            Ok(((), true))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn complete_realtime_message_invalidation(
        &self,
        chat_id: String,
        message_id: Option<String>,
        kind: String,
        received_at: u64,
    ) -> Result<(), AppError> {
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let raw_key = realtime_identity(
                &chat_id,
                message_id.as_deref(),
                &kind,
                received_at.min(i64::MAX as u64),
            );
            let Some(primary) =
                identity_key_in_write(txn, store, "realtime_message", &raw_key, false)?
            else {
                return Ok(((), false));
            };
            let Some(record) = store
                .get_for_update(txn, "realtime_message_inbox", &primary)?
                .map(decode_record::<RealtimeInboxRecord>)
                .transpose()?
            else {
                return Ok(((), false));
            };
            let chat_key =
                identity_key_in_write(txn, store, "chat", record.chat_id.as_bytes(), false)?
                    .ok_or(StoreError::WriterClosed)?;
            remove_realtime_indexes(txn, store, &chat_key, &primary, &record)?;
            store.delete(txn, "realtime_message_inbox", &primary)?;
            store.delete(txn, "identity_keys", &primary)?;
            Ok(((), true))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn claim_notification_event(
        &self,
        event_key: String,
    ) -> Result<bool, AppError> {
        if event_key.is_empty() || event_key.len() > 1100 || event_key.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "notification_event_invalid",
                "O evento de notificação é inválido.",
            ));
        }
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let primary = identity_key_in_write(
                txn,
                store,
                "notification_receipt",
                event_key.as_bytes(),
                true,
            )?
            .ok_or(StoreError::WriterClosed)?;
            if store
                .get_for_update(txn, "notification_receipts", &primary)?
                .is_some()
            {
                return Ok((false, false));
            }
            let sequence =
                next_sequence(txn, store, NOTIFICATION_SEQUENCE_METADATA_KEY)?.saturating_add(1);
            let record = NotificationReceiptRecord {
                claimed_at: Utc::now().timestamp_millis(),
                sequence,
            };
            store.put(
                txn,
                "notification_receipts",
                &primary,
                &encode_record(&record)?,
            )?;
            store.put(
                txn,
                "notification_receipts_by_claimed",
                &notification_receipt_order_key(&record, &primary),
                &primary,
            )?;
            set_sequence(txn, store, NOTIFICATION_SEQUENCE_METADATA_KEY, sequence)?;
            prune_notification_receipts_in_write(txn, store)?;
            Ok((true, true))
        })
        .await
    }
}

fn rejected(code: &str, message: impl Into<String>) -> StoreError {
    StoreError::Rejected {
        code: code.to_owned(),
        message: message.into(),
    }
}

fn serialized_media_fields<T: serde::Serialize, U: serde::Serialize>(
    content: &T,
    reactions: &U,
) -> (String, String) {
    (
        serde_json::to_string(content).unwrap_or_default(),
        serde_json::to_string(reactions).unwrap_or_default(),
    )
}

fn media_content_has_image_or_attachments(content_json: &str) -> bool {
    content_json.contains("\"kind\":\"image\"") || content_json.contains("\"attachments\":[")
}

fn media_reply_content_has_image(content_json: &str) -> bool {
    content_json.contains("\"kind\":\"image\"")
}

fn media_reactions_have_custom_content(reactions_json: &str) -> bool {
    reactions_json.contains("customContentId")
}

fn media_priority_from_created_at(created_at: &str) -> i64 {
    DateTime::parse_from_rfc3339(created_at)
        .map(|value| value.timestamp())
        .unwrap_or_default()
}

fn put_media_dirty_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
    message_id: &str,
    priority: i64,
) -> Result<bool, StoreError> {
    let raw = media_dirty_identity(chat_id, message_id);
    let primary = identity_key_in_write(txn, store, "media_dirty", &raw, true)?
        .ok_or(StoreError::WriterClosed)?;
    let previous = store
        .get_for_update(txn, "media_dirty", &primary)?
        .map(decode_record::<StoredMediaDirtyRecord>)
        .transpose()?;
    if let Some(previous) = previous
        .as_ref()
        .filter(|record| record.priority == priority)
    {
        store.put(
            txn,
            "media_dirty_by_priority",
            &media_dirty_priority_key(previous, &primary),
            &primary,
        )?;
        return Ok(false);
    }
    if let Some(previous) = previous.as_ref() {
        store.delete(
            txn,
            "media_dirty_by_priority",
            &media_dirty_priority_key(previous, &primary),
        )?;
    }
    let record = StoredMediaDirtyRecord {
        chat_id: chat_id.to_owned(),
        message_id: message_id.to_owned(),
        priority,
    };
    store.put(txn, "media_dirty", &primary, &encode_record(&record)?)?;
    store.put(
        txn,
        "media_dirty_by_priority",
        &media_dirty_priority_key(&record, &primary),
        &primary,
    )?;
    Ok(true)
}

fn delete_media_dirty_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
    message_id: &str,
) -> Result<bool, StoreError> {
    let raw = media_dirty_identity(chat_id, message_id);
    let Some(primary) = identity_key_in_write(txn, store, "media_dirty", &raw, false)? else {
        return Ok(false);
    };
    let Some(encoded) = store.get_for_update(txn, "media_dirty", &primary)? else {
        store.delete(txn, "identity_keys", &primary)?;
        return Ok(false);
    };
    let record: StoredMediaDirtyRecord = decode_record(encoded)?;
    store.delete(
        txn,
        "media_dirty_by_priority",
        &media_dirty_priority_key(&record, &primary),
    )?;
    store.delete(txn, "media_dirty", &primary)?;
    store.delete(txn, "identity_keys", &primary)?;
    Ok(true)
}

fn media_message_chat_id_for_reply(history_id: &str, parent_message_id: &str) -> String {
    let tuple = [history_id, parent_message_id];
    format!(
        "channel-reply:{}",
        serde_json::to_string(&tuple).unwrap_or_else(|_| "[]".to_owned())
    )
}

fn media_root_has_candidate(content_json: &str, reactions_json: &str) -> bool {
    media_content_has_image_or_attachments(content_json)
        || media_reactions_have_custom_content(reactions_json)
}

fn media_reply_has_candidate(content_json: &str, reactions_json: &str) -> bool {
    media_reply_content_has_image(content_json)
        || media_reactions_have_custom_content(reactions_json)
}

fn sync_root_media_dirty_after_insert(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    message: &Message,
) -> Result<bool, StoreError> {
    if message.delivery_state != "sent" {
        return Ok(false);
    }
    let (content, reactions) = serialized_media_fields(&message.content, &message.reactions);
    if !media_root_has_candidate(&content, &reactions) {
        return Ok(false);
    }
    put_media_dirty_in_write(
        txn,
        store,
        &message.chat_id,
        &message.id,
        media_priority_from_created_at(&message.created_at),
    )
}

fn sync_root_media_dirty_after_update(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    previous: &Message,
    next: &Message,
) -> Result<bool, StoreError> {
    let (old_content, old_reactions) =
        serialized_media_fields(&previous.content, &previous.reactions);
    let (new_content, new_reactions) = serialized_media_fields(&next.content, &next.reactions);
    let changed = old_content != new_content
        || old_reactions != new_reactions
        || previous.delivery_state != next.delivery_state;
    if !changed
        || !(media_root_has_candidate(&old_content, &old_reactions)
            || media_root_has_candidate(&new_content, &new_reactions))
    {
        return Ok(false);
    }
    put_media_dirty_in_write(
        txn,
        store,
        &next.chat_id,
        &next.id,
        media_priority_from_created_at(&next.created_at),
    )
}

fn sync_reply_media_dirty_after_insert(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    history_id: &str,
    reply: &ChannelReply,
) -> Result<bool, StoreError> {
    if reply.delivery_state != "sent" {
        return Ok(false);
    }
    let (content, reactions) = serialized_media_fields(&reply.content, &reply.reactions);
    if !media_reply_has_candidate(&content, &reactions) {
        return Ok(false);
    }
    put_media_dirty_in_write(
        txn,
        store,
        &media_message_chat_id_for_reply(history_id, &reply.parent_message_id),
        &reply.id,
        media_priority_from_created_at(&reply.created_at),
    )
}

fn sync_reply_media_dirty_after_update(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    history_id: &str,
    previous: &ChannelReply,
    next: &ChannelReply,
) -> Result<bool, StoreError> {
    let (old_content, old_reactions) =
        serialized_media_fields(&previous.content, &previous.reactions);
    let (new_content, new_reactions) = serialized_media_fields(&next.content, &next.reactions);
    let changed = old_content != new_content
        || old_reactions != new_reactions
        || previous.delivery_state != next.delivery_state;
    if !changed
        || !(media_reply_has_candidate(&old_content, &old_reactions)
            || media_reply_has_candidate(&new_content, &new_reactions))
    {
        return Ok(false);
    }
    put_media_dirty_in_write(
        txn,
        store,
        &media_message_chat_id_for_reply(history_id, &next.parent_message_id),
        &next.id,
        media_priority_from_created_at(&next.created_at),
    )
}

fn remove_media_resource_indexes_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    primary: &[u8],
    record: &StoredMediaResourceRecord,
) -> Result<(), StoreError> {
    if record.hash.is_none() {
        store.delete(
            txn,
            "media_resources_by_pending",
            &media_resource_pending_key(record, primary),
        )?;
    }
    if let Some(hash) = record.hash.as_deref() {
        store.delete(
            txn,
            "media_resources_by_hash",
            &media_resource_hash_key(hash, primary),
        )?;
    }
    Ok(())
}

fn put_media_resource_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    record: StoredMediaResourceRecord,
) -> Result<bool, StoreError> {
    let primary = identity_key_in_write(
        txn,
        store,
        "media_resource",
        record.resource_key.as_bytes(),
        true,
    )?
    .ok_or(StoreError::WriterClosed)?;
    let previous = store
        .get_for_update(txn, "media_resources", &primary)?
        .map(decode_record::<StoredMediaResourceRecord>)
        .transpose()?;
    if let Some(previous) = previous.as_ref() {
        remove_media_resource_indexes_in_write(txn, store, &primary, previous)?;
    }
    store.put(txn, "media_resources", &primary, &encode_record(&record)?)?;
    if record.hash.is_none() {
        store.put(
            txn,
            "media_resources_by_pending",
            &media_resource_pending_key(&record, &primary),
            &primary,
        )?;
    }
    if let Some(hash) = record.hash.as_deref() {
        store.put(
            txn,
            "media_resources_by_hash",
            &media_resource_hash_key(hash, &primary),
            &primary,
        )?;
    }
    Ok(previous.as_ref() != Some(&record))
}

fn put_media_ref_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    record: StoredMediaRefRecord,
) -> Result<bool, StoreError> {
    let resource_primary = identity_key_in_write(
        txn,
        store,
        "media_resource",
        record.resource_key.as_bytes(),
        false,
    )?
    .ok_or_else(|| {
        rejected(
            "media_resource_missing",
            "A referência aponta para recurso ausente.",
        )
    })?;
    if store
        .get_for_update(txn, "media_resources", &resource_primary)?
        .is_none()
    {
        return Err(rejected(
            "media_resource_missing",
            "A referência aponta para recurso ausente.",
        ));
    }
    let owner_raw = media_ref_owner_identity(&record.chat_id, &record.message_id);
    let owner_primary = identity_key_in_write(txn, store, "media_message_owner", &owner_raw, true)?
        .ok_or(StoreError::WriterClosed)?;
    let selector_primary = identity_key_in_write(
        txn,
        store,
        "media_selector",
        record.selector.as_bytes(),
        true,
    )?
    .ok_or(StoreError::WriterClosed)?;
    let primary = identity_key_in_write(
        txn,
        store,
        "media_ref",
        &media_ref_identity(&record.chat_id, &record.message_id, &record.selector),
        true,
    )?
    .ok_or(StoreError::WriterClosed)?;
    let previous = store
        .get_for_update(txn, "media_refs", &primary)?
        .map(decode_record::<StoredMediaRefRecord>)
        .transpose()?;
    if let Some(previous) = previous.as_ref() {
        if let Some(previous_resource) = identity_key_in_write(
            txn,
            store,
            "media_resource",
            previous.resource_key.as_bytes(),
            false,
        )? {
            store.delete(
                txn,
                "media_refs_by_resource",
                &media_ref_by_resource_key(&previous_resource, &primary),
            )?;
        }
        if let Some(previous_owner) = identity_key_in_write(
            txn,
            store,
            "media_message_owner",
            &media_ref_owner_identity(&previous.chat_id, &previous.message_id),
            false,
        )? {
            store.delete(
                txn,
                "media_refs_by_message",
                &media_ref_by_message_key(&previous_owner, &primary),
            )?;
        }
        if let Some(previous_selector) = identity_key_in_write(
            txn,
            store,
            "media_selector",
            previous.selector.as_bytes(),
            false,
        )? {
            store.delete(
                txn,
                "media_refs_by_selector",
                &media_ref_by_selector_key(&previous_selector, &primary),
            )?;
            // When the selector changes, release its identity once its last
            // reference is gone. Keep the identity when the new record still
            // uses the same selector.
            if previous.selector != record.selector {
                delete_media_selector_identity_if_unused(txn, store, &previous_selector)?;
            }
        }
    }
    store.put(txn, "media_refs", &primary, &encode_record(&record)?)?;
    store.put(
        txn,
        "media_refs_by_message",
        &media_ref_by_message_key(&owner_primary, &primary),
        &primary,
    )?;
    store.put(
        txn,
        "media_refs_by_resource",
        &media_ref_by_resource_key(&resource_primary, &primary),
        &primary,
    )?;
    store.put(
        txn,
        "media_refs_by_selector",
        &media_ref_by_selector_key(&selector_primary, &primary),
        &primary,
    )?;
    Ok(previous.as_ref() != Some(&record))
}

fn delete_media_ref_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    primary: &[u8],
) -> Result<bool, StoreError> {
    let Some(encoded) = store.get_for_update(txn, "media_refs", primary)? else {
        return Ok(false);
    };
    let record: StoredMediaRefRecord = decode_record(encoded)?;
    let owner_raw = media_ref_owner_identity(&record.chat_id, &record.message_id);
    if let Some(owner_primary) =
        identity_key_in_write(txn, store, "media_message_owner", &owner_raw, false)?
    {
        store.delete(
            txn,
            "media_refs_by_message",
            &media_ref_by_message_key(&owner_primary, primary),
        )?;
    }
    if let Some(resource_primary) = identity_key_in_write(
        txn,
        store,
        "media_resource",
        record.resource_key.as_bytes(),
        false,
    )? {
        store.delete(
            txn,
            "media_refs_by_resource",
            &media_ref_by_resource_key(&resource_primary, primary),
        )?;
    }
    if let Some(selector_primary) = identity_key_in_write(
        txn,
        store,
        "media_selector",
        record.selector.as_bytes(),
        false,
    )? {
        store.delete(
            txn,
            "media_refs_by_selector",
            &media_ref_by_selector_key(&selector_primary, primary),
        )?;
        delete_media_selector_identity_if_unused(txn, store, &selector_primary)?;
    }
    store.delete(txn, "media_refs", primary)?;
    store.delete(txn, "identity_keys", primary)?;
    Ok(true)
}

fn delete_media_selector_identity_if_unused(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    selector_primary: &[u8],
) -> Result<(), StoreError> {
    let Some(end) = prefix_successor(selector_primary) else {
        return Ok(());
    };
    if store
        .range_for_update(txn, "media_refs_by_selector", selector_primary, &end, 1)?
        .is_empty()
    {
        store.delete(txn, "identity_keys", selector_primary)?;
    }
    Ok(())
}

fn delete_media_refs_for_message_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
    message_id: &str,
) -> Result<bool, StoreError> {
    let owner_raw = media_ref_owner_identity(chat_id, message_id);
    let Some(owner_primary) =
        identity_key_in_write(txn, store, "media_message_owner", &owner_raw, false)?
    else {
        return Ok(false);
    };
    let Some(end) = prefix_successor(&owner_primary) else {
        return Ok(false);
    };
    let mut changed = false;
    loop {
        let rows = store.range_for_update(
            txn,
            "media_refs_by_message",
            &owner_primary,
            &end,
            MESSAGE_SCAN_PAGE_SIZE,
        )?;
        if rows.is_empty() {
            break;
        }
        for (index_key, primary) in &rows {
            if store.get_for_update(txn, "media_refs", primary)?.is_some() {
                changed |= delete_media_ref_in_write(txn, store, primary)?;
            } else {
                store.delete(txn, "media_refs_by_message", index_key)?;
                changed = true;
            }
        }
    }
    if store
        .range_for_update(txn, "media_refs_by_message", &owner_primary, &end, 1)?
        .is_empty()
    {
        store.delete(txn, "identity_keys", &owner_primary)?;
    }
    Ok(changed)
}

/// Runs the version-3 media recovery once, after all imported media rows are
/// present. The selector index keeps this bounded to matching references.
pub(super) fn recover_media_emoji_jobs_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
) -> Result<bool, StoreError> {
    if metadata_in_write(txn, store, MEDIA_EMOJI_RECOVERY_METADATA_KEY)?.as_deref()
        == Some(MEDIA_EMOJI_RECOVERY_VERSION)
    {
        return Ok(false);
    }
    use sha2::{Digest, Sha256};
    let selector = format!("{:x}", Sha256::digest(b"discover\0original-message"));
    let selector_primary =
        identity_key_in_write(txn, store, "media_selector", selector.as_bytes(), false)?;
    let changed = true;
    if let Some(selector_primary) = selector_primary {
        if let Some(end) = prefix_successor(&selector_primary) {
            let mut after: Option<Vec<u8>> = None;
            loop {
                let rows = match after.as_deref() {
                    Some(key) => store.range_after_for_update(
                        txn,
                        "media_refs_by_selector",
                        key,
                        &end,
                        MESSAGE_SCAN_PAGE_SIZE,
                    )?,
                    None => store.range_for_update(
                        txn,
                        "media_refs_by_selector",
                        &selector_primary,
                        &end,
                        MESSAGE_SCAN_PAGE_SIZE,
                    )?,
                };
                if rows.is_empty() {
                    break;
                }
                after = rows.last().map(|(key, _)| key.clone());
                for (_, primary) in &rows {
                    let Some(encoded_ref) = store.get_for_update(txn, "media_refs", primary)?
                    else {
                        continue;
                    };
                    let reference: StoredMediaRefRecord = decode_record(encoded_ref)?;
                    if reference.selector != selector {
                        continue;
                    }
                    let Some(resource_primary) = identity_key_in_write(
                        txn,
                        store,
                        "media_resource",
                        reference.resource_key.as_bytes(),
                        false,
                    )?
                    else {
                        continue;
                    };
                    let Some(encoded_resource) =
                        store.get_for_update(txn, "media_resources", &resource_primary)?
                    else {
                        continue;
                    };
                    let mut resource: StoredMediaResourceRecord = decode_record(encoded_resource)?;
                    if resource.hash.is_none() && resource.last_error.is_some() {
                        remove_media_resource_indexes_in_write(
                            txn,
                            store,
                            &resource_primary,
                            &resource,
                        )?;
                        resource.next_attempt = 0;
                        store.put(
                            txn,
                            "media_resources",
                            &resource_primary,
                            &encode_record(&resource)?,
                        )?;
                        store.put(
                            txn,
                            "media_resources_by_pending",
                            &media_resource_pending_key(&resource, &resource_primary),
                            &resource_primary,
                        )?;
                    }
                }
                if rows.len() < MESSAGE_SCAN_PAGE_SIZE {
                    break;
                }
            }
        }
    }
    set_metadata(
        txn,
        store,
        MEDIA_EMOJI_RECOVERY_METADATA_KEY,
        MEDIA_EMOJI_RECOVERY_VERSION,
    )?;
    Ok(changed)
}

pub(super) fn empty_conversation_sync() -> StoredConversationSyncRecord {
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

pub(super) fn conversation_sync_in_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
) -> Result<Option<StoredConversationSyncRecord>, StoreError> {
    let Some(chat_key) = identity_key_in_read(txn, store, "chat", chat_id.as_bytes())? else {
        return Ok(None);
    };
    store
        .get(txn, "conversation_sync", &chat_key)?
        .map(decode_record::<StoredConversationSyncRecord>)
        .transpose()
}

pub(super) fn conversation_sync_in_write(
    txn: &WriteTransaction<'_>,
    store: &LocalStore,
    chat_key: &[u8],
) -> Result<Option<StoredConversationSyncRecord>, StoreError> {
    store
        .get_for_update(txn, "conversation_sync", chat_key)?
        .map(decode_record::<StoredConversationSyncRecord>)
        .transpose()
}

pub(super) fn store_conversation_sync_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_key: &[u8],
    record: &StoredConversationSyncRecord,
) -> Result<(), StoreError> {
    store.put(txn, "conversation_sync", chat_key, &encode_record(record)?)?;
    Ok(())
}

pub(super) fn chat_has_older_history_in_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
) -> Result<bool, StoreError> {
    if conversation_sync_in_read(txn, store, chat_id)?
        .is_some_and(|sync| sync.older_next_link.is_some())
    {
        return Ok(true);
    }
    let Some(chat_key) = identity_key_in_read(txn, store, "chat", chat_id.as_bytes())? else {
        return Ok(false);
    };
    let mut found = false;
    visit_chat_cache_pages_in_read(txn, store, &chat_key, |page| {
        found = page.is_evicted && matches!(page.page_kind.as_str(), "head" | "history" | "legacy");
        Ok(found)
    })?;
    Ok(found)
}

pub(super) fn chat_has_older_history_before_in_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
    before_created_at: &str,
    before_id: &str,
) -> Result<bool, StoreError> {
    if conversation_sync_in_read(txn, store, chat_id)?
        .is_some_and(|sync| sync.older_next_link.is_some())
    {
        return Ok(true);
    }
    let Some(chat_key) = identity_key_in_read(txn, store, "chat", chat_id.as_bytes())? else {
        return Ok(false);
    };
    let mut found = false;
    visit_chat_cache_pages_in_read(txn, store, &chat_key, |page| {
        found = page.is_evicted
            && matches!(page.page_kind.as_str(), "head" | "history" | "legacy")
            && page.min_created_at.as_deref().is_some_and(|min| {
                message_cursor_less(
                    min,
                    page.min_message_id.as_deref().unwrap_or_default(),
                    before_created_at,
                    before_id,
                )
            });
        Ok(found)
    })?;
    Ok(found)
}

pub(super) fn max_evicted_message_page_timestamp_in_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
) -> Result<Option<String>, StoreError> {
    let Some(chat_key) = identity_key_in_read(txn, store, "chat", chat_id.as_bytes())? else {
        return Ok(None);
    };
    let mut latest: Option<String> = None;
    visit_chat_cache_pages_in_read(txn, store, &chat_key, |page| {
        if !page.is_evicted || !matches!(page.page_kind.as_str(), "head" | "history" | "legacy") {
            return Ok(false);
        }
        let candidate = page
            .max_created_at
            .clone()
            .or_else(|| page.min_created_at.clone());
        if let Some(candidate) = candidate
            && latest
                .as_deref()
                .is_none_or(|current| compare_message_times(&candidate, current).is_gt())
        {
            latest = Some(candidate);
        }
        Ok(false)
    })?;
    Ok(latest)
}

fn visit_chat_cache_pages_in_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    chat_key: &[u8],
    mut visit: impl FnMut(&MessageCachePageRecord) -> Result<bool, StoreError>,
) -> Result<(), StoreError> {
    let prefix = cache_page_chat_prefix(chat_key);
    let Some(end) = prefix_successor(&prefix) else {
        return Ok(());
    };
    let mut cursor: Option<Vec<u8>> = None;
    loop {
        let rows = match cursor.as_deref() {
            Some(after) => store.range_after(
                txn,
                "message_cache_pages_by_chat_kind",
                after,
                &end,
                MESSAGE_SCAN_PAGE_SIZE,
            )?,
            None => store.range(
                txn,
                "message_cache_pages_by_chat_kind",
                &prefix,
                &end,
                MESSAGE_SCAN_PAGE_SIZE,
            )?,
        };
        if rows.is_empty() {
            break;
        }
        cursor = rows.last().map(|(key, _)| key.clone());
        for (_, primary) in &rows {
            let Some(encoded) = store.get(txn, "message_cache_pages", primary)? else {
                continue;
            };
            let page: MessageCachePageRecord = decode_record(encoded)?;
            if visit(&page)? {
                return Ok(());
            }
        }
        if rows.len() < MESSAGE_SCAN_PAGE_SIZE {
            break;
        }
    }
    Ok(())
}

fn message_row_identity(chat_id: &str, message_id: &str) -> Vec<u8> {
    let mut identity = Vec::with_capacity(chat_id.len() + message_id.len() + 4);
    push_string_component(&mut identity, chat_id);
    push_string_component(&mut identity, message_id);
    identity
}

fn message_primary_key_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
    message_id: &str,
) -> Result<Option<Vec<u8>>, StoreError> {
    identity_key_in_read(
        txn,
        store,
        "message_row",
        &message_row_identity(chat_id, message_id),
    )
}

fn message_primary_key_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
    message_id: &str,
    create: bool,
) -> Result<Option<Vec<u8>>, StoreError> {
    identity_key_in_write(
        txn,
        store,
        "message_row",
        &message_row_identity(chat_id, message_id),
        create,
    )
}

fn timestamp_millis(timestamp: &str) -> i64 {
    DateTime::parse_from_rfc3339(timestamp)
        .map(|date| date.timestamp_millis())
        .unwrap_or_default()
}

fn timestamp_sort_value(timestamp: &str) -> i64 {
    DateTime::parse_from_rfc3339(timestamp)
        .map(|date| date.timestamp_micros())
        .unwrap_or_default()
}

fn compare_message_cursor(left: &Message, right: &Message) -> std::cmp::Ordering {
    compare_message_times(&left.created_at, &right.created_at).then_with(|| left.id.cmp(&right.id))
}

fn message_cursor_less(
    left_created_at: &str,
    left_id: &str,
    right_created_at: &str,
    right_id: &str,
) -> bool {
    compare_message_times(left_created_at, right_created_at)
        .then_with(|| left_id.cmp(right_id))
        .is_lt()
}

fn timeline_key(chat_key: &[u8], message: &Message) -> Vec<u8> {
    let mut key = Vec::with_capacity(chat_key.len() + message.id.len() + 10);
    key.extend_from_slice(chat_key);
    key.extend_from_slice(&descending_i64(timestamp_sort_value(&message.created_at)));
    push_descending_string_component(&mut key, &message.id);
    key
}

fn chronological_key(chat_key: &[u8], message: &Message) -> Vec<u8> {
    let mut key = Vec::with_capacity(chat_key.len() + message.id.len() + 10);
    key.extend_from_slice(chat_key);
    key.extend_from_slice(&sortable_i64(timestamp_sort_value(&message.created_at)));
    push_ordered_string_component(&mut key, &message.id);
    key
}

fn push_descending_string_component(key: &mut Vec<u8>, value: &str) {
    let encoded_len = value
        .len()
        .saturating_add(value.as_bytes().iter().filter(|byte| **byte == 0).count())
        .saturating_add(2);
    if encoded_len > 320 {
        key.extend_from_slice(&[u8::MAX, u8::MAX]);
        key.extend_from_slice(&sha2::Sha256::digest(value.as_bytes()));
        return;
    }
    for byte in value.as_bytes() {
        let inverse = !byte;
        if inverse == u8::MAX {
            key.extend_from_slice(&[u8::MAX, 0]);
        } else {
            key.push(inverse);
        }
    }
    key.extend_from_slice(&[u8::MAX, u8::MAX]);
}

fn push_ordered_string_component(key: &mut Vec<u8>, value: &str) {
    let encoded_len = value
        .len()
        .saturating_add(value.as_bytes().iter().filter(|byte| **byte == 0).count())
        .saturating_add(2);
    if encoded_len > 320 {
        key.extend_from_slice(&[u8::MAX, u8::MAX]);
        key.extend_from_slice(&sha2::Sha256::digest(value.as_bytes()));
    } else {
        push_string_component(key, value);
    }
}

fn mine_created_key(chat_key: &[u8], message: &Message, primary: &[u8]) -> Vec<u8> {
    let mut key = Vec::with_capacity(8 + chat_key.len() + primary.len());
    key.extend_from_slice(&descending_i64(timestamp_sort_value(&message.created_at)));
    key.extend_from_slice(chat_key);
    key.extend_from_slice(primary);
    key
}

fn server_id_key(message: &Message, chat_key: &[u8]) -> Vec<u8> {
    let mut key = identity_prefix("server_message_id", message.id.as_bytes());
    key.reserve(chat_key.len());
    key.extend_from_slice(chat_key);
    key
}

fn call_id(message: &Message) -> Option<&str> {
    let event = message.content.meeting_event.as_ref()?;
    (event.get("kind")?.as_str()? == "call")
        .then(|| event.get("detail")?.get("callId")?.as_str())
        .flatten()
        .filter(|value| !value.is_empty())
}

fn call_event_type(message: &Message) -> Option<&str> {
    let event = message.content.meeting_event.as_ref()?;
    (event.get("kind")?.as_str()? == "call")
        .then(|| event.get("detail")?.get("@odata.type")?.as_str())
        .flatten()
}

fn call_id_key(call_id: &str, chat_key: &[u8], message: &Message, primary: &[u8]) -> Vec<u8> {
    let mut key = Vec::with_capacity(call_id.len() + chat_key.len() + 16 + primary.len());
    let call_key = identity_prefix("call_id", call_id.as_bytes());
    key.extend_from_slice(&call_key);
    key.extend_from_slice(chat_key);
    key.extend_from_slice(&descending_i64(timestamp_sort_value(&message.created_at)));
    key.extend_from_slice(primary);
    key
}

fn message_index_keys(chat_key: &[u8], primary: &[u8], message: &Message) -> MessageIndexKeys {
    MessageIndexKeys {
        timeline: timeline_key(chat_key, message),
        chronological: chronological_key(chat_key, message),
        mine: message
            .is_mine
            .then(|| mine_created_key(chat_key, message, primary)),
        server_id: server_id_key(message, chat_key),
        call_id: call_id(message).map(|id| call_id_key(id, chat_key, message, primary)),
    }
}

#[derive(Default)]
struct MessageIndexKeys {
    timeline: Vec<u8>,
    chronological: Vec<u8>,
    mine: Option<Vec<u8>>,
    server_id: Vec<u8>,
    call_id: Option<Vec<u8>>,
}

fn remove_message_indexes(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_key: &[u8],
    primary: &[u8],
    message: &Message,
) -> Result<(), StoreError> {
    let keys = message_index_keys(chat_key, primary, message);
    store.delete(txn, "messages_by_chat_timestamp", &keys.timeline)?;
    store.delete(txn, "messages_by_chat_chronological", &keys.chronological)?;
    if let Some(key) = keys.mine {
        store.delete(txn, "messages_by_mine_created", &key)?;
    }
    store.delete(txn, "messages_by_server_id", &keys.server_id)?;
    if let Some(key) = keys.call_id {
        store.delete(txn, "messages_by_call_id", &key)?;
    }
    Ok(())
}

fn put_message_indexes(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_key: &[u8],
    primary: &[u8],
    message: &Message,
) -> Result<(), StoreError> {
    let keys = message_index_keys(chat_key, primary, message);
    store.put(txn, "messages_by_chat_timestamp", &keys.timeline, primary)?;
    store.put(
        txn,
        "messages_by_chat_chronological",
        &keys.chronological,
        primary,
    )?;
    if let Some(key) = keys.mine {
        store.put(txn, "messages_by_mine_created", &key, primary)?;
    }
    store.put(txn, "messages_by_server_id", &keys.server_id, primary)?;
    if let Some(key) = keys.call_id {
        store.put(txn, "messages_by_call_id", &key, primary)?;
    }
    Ok(())
}

pub(super) fn insert_message_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    incoming: &Message,
) -> Result<bool, StoreError> {
    let mut normalized_incoming = incoming.clone();
    crate::infrastructure::remote::message_content::recover_card_blocks(
        &mut normalized_incoming.content,
    );
    let incoming = &normalized_incoming;
    let chat_key = identity_key_in_write(txn, store, "chat", incoming.chat_id.as_bytes(), true)?
        .ok_or(StoreError::WriterClosed)?;
    let primary = message_primary_key_write(txn, store, &incoming.chat_id, &incoming.id, true)?
        .ok_or(StoreError::WriterClosed)?;
    let previous = store
        .get_for_update(txn, "messages", &primary)?
        .map(decode_record::<StoredMessageRecord>)
        .transpose()?;
    let mut next = incoming.clone();
    if let Some(previous) = &previous {
        let modified_is_current = previous.message.modified_at.is_none()
            || incoming
                .modified_at
                .as_deref()
                .is_some_and(|next_modified| {
                    previous
                        .message
                        .modified_at
                        .as_deref()
                        .is_none_or(|old_modified| {
                            compare_message_times(next_modified, old_modified).is_ge()
                        })
                })
            || incoming.delivery_state == "deleted";
        if !modified_is_current || !message_payload_changed(&previous.message, incoming) {
            return Ok(false);
        }
        next.sender_id = incoming
            .sender_id
            .clone()
            .or_else(|| previous.message.sender_id.clone());
        next.modified_at = incoming
            .modified_at
            .clone()
            .or_else(|| previous.message.modified_at.clone());
        // Deletion records are tombstones with intentionally empty content and
        // reactions. Restoring the previous payload would render the deleted
        // message again after either a realtime update or a warmup sync.
        remove_message_indexes(txn, store, &chat_key, &primary, &previous.message)?;
        super::search::replace_message_search_indexes(
            txn,
            store,
            &chat_key,
            &primary,
            Some(&previous.message),
            Some(&next),
        )?;
        sync_root_media_dirty_after_update(txn, store, &previous.message, &next)?;
    } else {
        let mut count = message_count_in_write(txn, store, &chat_key)?;
        count = count.saturating_add(1);
        store.put(txn, "message_counts", &chat_key, &encode_record(&count)?)?;
        super::search::replace_message_search_indexes(
            txn,
            store,
            &chat_key,
            &primary,
            None,
            Some(&next),
        )?;
        sync_root_media_dirty_after_insert(txn, store, &next)?;
    }
    store.put(
        txn,
        "messages",
        &primary,
        &encode_record(&StoredMessageRecord {
            message: next.clone(),
        })?,
    )?;
    put_message_indexes(txn, store, &chat_key, &primary, &next)?;
    refresh_cached_message_pages_for_message_in_write(txn, store, &primary)?;
    Ok(true)
}

fn estimate_message_write_bytes(message: &Message) -> Result<usize, AppError> {
    let record = StoredMessageRecord {
        message: message.clone(),
    };
    let encoded_bytes = encode_record(&record)
        .map_err(|error| app_store_error(&error))?
        .len();
    let estimated = encoded_bytes.saturating_mul(2).saturating_add(16_384);
    Ok(estimated)
}

fn trace_message_page_write_limit(
    operation: &str,
    chat_id: &str,
    message_id: Option<&str>,
    stage: &'static str,
    page_kind: &str,
    error: &StoreError,
) {
    if !crate::startup_trace::enabled() || !matches!(error, StoreError::WriteTooLarge { .. }) {
        return;
    }
    let message_id = message_id
        .map(|id| format!(" message_id={id:?}"))
        .unwrap_or_default();
    let fields = format!(
        "chat_id={chat_id:?}{message_id} write=message_page_stage page_kind={page_kind} stage={stage} code=local_store_write_too_large {error}"
    );
    eprintln!("[chat-sync-write-limit] op={operation} {fields}");
    crate::startup_trace::event(
        "chat_sync_write_limit_exceeded",
        crate::startup_trace::generation(),
        operation,
        &fields,
    );
}

pub(super) fn should_stage_message_page(messages: &[Message]) -> Result<bool, AppError> {
    if messages.len() > MESSAGE_SAVE_CHUNK_ROWS {
        return Ok(true);
    }
    let mut estimated_bytes = 4096usize;
    for message in messages {
        estimated_bytes = estimated_bytes
            .saturating_add(estimate_message_write_bytes(message)?)
            .saturating_add(512);
        if estimated_bytes > MESSAGE_SAVE_CHUNK_BYTES {
            return Ok(true);
        }
    }
    Ok(false)
}

fn message_payload_changed(previous: &Message, next: &Message) -> bool {
    previous.body != next.body
        || previous.content != next.content
        || previous.delivery_state != next.delivery_state
        || previous.reactions != next.reactions
        || previous.sender_name != next.sender_name
        || previous.sender_id != next.sender_id
        || previous.is_mine != next.is_mine
        || previous.is_important != next.is_important
        || previous.is_urgent != next.is_urgent
        || previous.created_at != next.created_at
}

fn message_count_in_write(
    txn: &WriteTransaction<'_>,
    store: &LocalStore,
    chat_key: &[u8],
) -> Result<u64, StoreError> {
    let Some(encoded) = store.get_for_update(txn, "message_counts", chat_key)? else {
        return Ok(0);
    };
    decode_record(encoded)
}

fn delete_message_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    primary: &[u8],
) -> Result<bool, StoreError> {
    let Some(encoded) = store.get_for_update(txn, "messages", primary)? else {
        return Ok(false);
    };
    let record: StoredMessageRecord = decode_record(encoded)?;
    let message = record.message;
    let chat_key = identity_key_in_write(txn, store, "chat", message.chat_id.as_bytes(), false)?
        .ok_or(StoreError::WriterClosed)?;
    if message.chat_id.starts_with("channel:") {
        delete_channel_thread_records_for_message_in_write(
            txn,
            store,
            &message.chat_id,
            &message.id,
            primary,
        )?;
        super::teams::delete_channel_post_metadata_in_write(
            txn,
            store,
            &message.chat_id,
            &message.id,
        )?;
    }
    delete_media_dirty_in_write(txn, store, &message.chat_id, &message.id)?;
    delete_media_refs_for_message_in_write(txn, store, &message.chat_id, &message.id)?;
    remove_message_indexes(txn, store, &chat_key, primary, &message)?;
    super::search::replace_message_search_indexes(
        txn,
        store,
        &chat_key,
        primary,
        Some(&message),
        None,
    )?;
    remove_message_from_cache_pages_in_write(txn, store, primary)?;
    store.delete(txn, "messages", primary)?;
    store.delete(txn, "identity_keys", primary)?;
    let count = message_count_in_write(txn, store, &chat_key)?.saturating_sub(1);
    if count == 0 {
        store.delete(txn, "message_counts", &chat_key)?;
    } else {
        store.put(txn, "message_counts", &chat_key, &encode_record(&count)?)?;
    }
    Ok(true)
}

fn delete_channel_thread_records_for_message_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    history_id: &str,
    parent_message_id: &str,
    parent_primary: &[u8],
) -> Result<bool, StoreError> {
    let Some(history_key) = identity_key_in_write(
        txn,
        store,
        "channel_history",
        &channel_history_identity(history_id),
        false,
    )?
    else {
        return Ok(false);
    };
    let prefix = channel_thread_prefix(&history_key, parent_primary);
    let Some(end) = prefix_successor(&prefix) else {
        return Ok(false);
    };
    let reply_chat_id = media_message_chat_id_for_reply(history_id, parent_message_id);
    let mut changed = false;
    loop {
        let rows = store.range_for_update(
            txn,
            "channel_replies_by_thread_time",
            &prefix,
            &end,
            MESSAGE_SCAN_PAGE_SIZE,
        )?;
        if rows.is_empty() {
            break;
        }
        for (index_key, reply_primary) in &rows {
            if let Some(encoded) = store.get_for_update(txn, "channel_replies", reply_primary)? {
                let record: ChannelReplyRecord = decode_record(encoded)?;
                let reply =
                    normalize_channel_reply_ids(record.reply, history_id, parent_message_id);
                remove_channel_reply_index(
                    txn,
                    store,
                    history_id,
                    parent_message_id,
                    reply_primary,
                    &reply,
                )?;
                delete_media_dirty_in_write(txn, store, &reply_chat_id, &reply.id)?;
                delete_media_refs_for_message_in_write(txn, store, &reply_chat_id, &reply.id)?;
                store.delete(txn, "channel_replies", reply_primary)?;
                store.delete(txn, "identity_keys", reply_primary)?;
            } else {
                store.delete(txn, "channel_replies_by_thread_time", index_key)?;
            }
            changed = true;
        }
    }
    let sync_key = channel_thread_sync_key(&history_key, parent_primary);
    changed |= store.delete(txn, "channel_thread_sync", &sync_key)?;
    Ok(changed)
}

fn latest_message_key_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
) -> Result<Option<Vec<u8>>, StoreError> {
    let Some(chat_key) = identity_key_in_write(txn, store, "chat", chat_id.as_bytes(), false)?
    else {
        return Ok(None);
    };
    let Some(end) = prefix_successor(&chat_key) else {
        return Ok(None);
    };
    Ok(store
        .range_for_update(txn, "messages_by_chat_timestamp", &chat_key, &end, 1)?
        .into_iter()
        .next()
        .map(|(_, primary)| primary))
}

pub(super) fn timeline_message_visible_in_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    message: &Message,
) -> Result<bool, StoreError> {
    if message.delivery_state == "system"
        && call_event_type(message).is_some_and(|event_type| {
            event_type.eq_ignore_ascii_case("#microsoft.graph.callStartedEventMessageDetail")
        })
    {
        let Some(call_id) = call_id(message) else {
            return Ok(true);
        };
        let Some(chat_key) = identity_key_in_read(txn, store, "chat", message.chat_id.as_bytes())?
        else {
            return Ok(true);
        };
        let mut prefix = identity_prefix("call_id", call_id.as_bytes());
        prefix.extend_from_slice(&chat_key);
        let Some(end) = prefix_successor(&prefix) else {
            return Ok(true);
        };
        let mut after = prefix;
        loop {
            let batch = store.range_after(
                txn,
                "messages_by_call_id",
                &after,
                &end,
                MESSAGE_SCAN_PAGE_SIZE,
            )?;
            if batch.is_empty() {
                break;
            }
            after = batch.last().map(|(key, _)| key.clone()).unwrap_or(after);
            for (_, primary) in &batch {
                let Some(encoded) = store.get(txn, "messages", primary)? else {
                    continue;
                };
                let other: StoredMessageRecord = decode_record(encoded)?;
                if other.message.delivery_state == "system"
                    && call_event_type(&other.message).is_some_and(|event_type| {
                        event_type
                            .eq_ignore_ascii_case("#microsoft.graph.callEndedEventMessageDetail")
                    })
                {
                    return Ok(false);
                }
            }
            if batch.len() < MESSAGE_SCAN_PAGE_SIZE {
                break;
            }
        }
    }
    if message.delivery_state == "system"
        && message
            .content
            .meeting_event
            .as_ref()
            .and_then(|event| event.get("kind"))
            .and_then(serde_json::Value::as_str)
            .is_some_and(|kind| kind == "memberLeft")
    {
        return Ok(false);
    }
    Ok(true)
}

pub(super) fn latest_visible_messages_in_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
    limit: usize,
) -> Result<Vec<Message>, StoreError> {
    let Some(chat_key) = identity_key_in_read(txn, store, "chat", chat_id.as_bytes())? else {
        return Ok(Vec::new());
    };
    let Some(end) = prefix_successor(&chat_key) else {
        return Ok(Vec::new());
    };
    let limit = limit.clamp(1, 101);
    let mut rows = Vec::with_capacity(limit);
    let mut cursor: Option<Vec<u8>> = None;
    while rows.len() < limit {
        let batch = match cursor.as_deref() {
            Some(after) => store.range_after(
                txn,
                "messages_by_chat_timestamp",
                after,
                &end,
                MESSAGE_SCAN_PAGE_SIZE,
            )?,
            None => store.range(
                txn,
                "messages_by_chat_timestamp",
                &chat_key,
                &end,
                MESSAGE_SCAN_PAGE_SIZE,
            )?,
        };
        if batch.is_empty() {
            break;
        }
        cursor = batch.last().map(|(key, _)| key.clone());
        for (_, primary) in &batch {
            let Some(encoded) = store.get(txn, "messages", primary)? else {
                continue;
            };
            let mut record: StoredMessageRecord = decode_record(encoded)?;
            recover_stored_message(&mut record);
            if timeline_message_visible_in_read(txn, store, &record.message)? {
                rows.push(record.message);
                if rows.len() == limit {
                    break;
                }
            }
        }
        if batch.len() < MESSAGE_SCAN_PAGE_SIZE {
            break;
        }
    }
    rows.reverse();
    Ok(rows)
}

pub(super) fn latest_channel_post_messages(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    history_id: &str,
    limit: usize,
) -> Result<Vec<Message>, StoreError> {
    let Some(history_key) = identity_key_in_read(
        txn,
        store,
        "channel_history",
        &channel_history_identity(history_id),
    )?
    else {
        return Ok(Vec::new());
    };
    let Some(end) = prefix_successor(&history_key) else {
        return Ok(Vec::new());
    };
    let limit = limit.clamp(1, 100);
    let mut messages = Vec::with_capacity(limit);
    let mut after: Option<Vec<u8>> = None;
    while messages.len() < limit {
        let batch = match after.as_deref() {
            Some(key) => store.range_after(
                txn,
                "channel_posts_by_activity",
                key,
                &end,
                MESSAGE_SCAN_PAGE_SIZE,
            )?,
            None => store.range(
                txn,
                "channel_posts_by_activity",
                &history_key,
                &end,
                MESSAGE_SCAN_PAGE_SIZE,
            )?,
        };
        if batch.is_empty() {
            break;
        }
        after = batch.last().map(|(key, _)| key.clone());
        for (_, primary) in &batch {
            let Some(encoded) = store.get(txn, "messages", primary)? else {
                continue;
            };
            let mut record: StoredMessageRecord = decode_record(encoded)?;
            recover_stored_message(&mut record);
            if timeline_message_visible_in_read(txn, store, &record.message)? {
                messages.push(record.message);
                if messages.len() == limit {
                    break;
                }
            }
        }
        if batch.len() < MESSAGE_SCAN_PAGE_SIZE {
            break;
        }
    }
    Ok(messages)
}

fn messages_before_in_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
    before_created_at: &str,
    before_id: &str,
    limit: usize,
) -> Result<Vec<Message>, StoreError> {
    let Some(chat_key) = identity_key_in_read(txn, store, "chat", chat_id.as_bytes())? else {
        return Ok(Vec::new());
    };
    let Some(end) = prefix_successor(&chat_key) else {
        return Ok(Vec::new());
    };
    let mut cursor = timeline_cursor_key(&chat_key, before_created_at, before_id);
    let mut rows = Vec::with_capacity(limit.min(101));
    while rows.len() < limit {
        let scan_limit = (limit - rows.len()).min(MESSAGE_SCAN_PAGE_SIZE);
        let batch =
            store.range_after(txn, "messages_by_chat_timestamp", &cursor, &end, scan_limit)?;
        if batch.is_empty() {
            break;
        }
        cursor = batch.last().map(|(key, _)| key.clone()).unwrap_or(cursor);
        for (_, primary) in &batch {
            let Some(encoded) = store.get(txn, "messages", primary)? else {
                continue;
            };
            let mut record: StoredMessageRecord = decode_record(encoded)?;
            recover_stored_message(&mut record);
            if timeline_message_visible_in_read(txn, store, &record.message)? {
                rows.push(record.message);
                if rows.len() == limit {
                    break;
                }
            }
        }
        if batch.len() < scan_limit {
            break;
        }
    }
    Ok(rows)
}

fn messages_after_in_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
    after_created_at: &str,
    after_id: &str,
    limit: usize,
) -> Result<(Vec<Message>, bool), StoreError> {
    let Some(chat_key) = identity_key_in_read(txn, store, "chat", chat_id.as_bytes())? else {
        return Ok((Vec::new(), false));
    };
    let Some(end) = prefix_successor(&chat_key) else {
        return Ok((Vec::new(), false));
    };
    let cursor = chronological_cursor_key(&chat_key, after_created_at, after_id);
    let mut rows = Vec::with_capacity(limit.min(101));
    let mut after = cursor;
    while rows.len() < limit {
        let batch = store.range_after(
            txn,
            "messages_by_chat_chronological",
            &after,
            &end,
            MESSAGE_SCAN_PAGE_SIZE,
        )?;
        if batch.is_empty() {
            break;
        }
        after = batch.last().map(|(key, _)| key.clone()).unwrap_or(after);
        for (_, primary) in &batch {
            let Some(encoded) = store.get(txn, "messages", primary)? else {
                continue;
            };
            let mut record: StoredMessageRecord = decode_record(encoded)?;
            recover_stored_message(&mut record);
            if timeline_message_visible_in_read(txn, store, &record.message)? {
                rows.push(record.message);
                if rows.len() == limit {
                    break;
                }
            }
        }
        if batch.len() < MESSAGE_SCAN_PAGE_SIZE {
            break;
        }
    }
    let has_more = rows.len() >= limit;
    Ok((rows, has_more))
}

fn timeline_cursor_key(chat_key: &[u8], created_at: &str, message_id: &str) -> Vec<u8> {
    let mut key = Vec::with_capacity(chat_key.len() + message_id.len() + 10);
    key.extend_from_slice(chat_key);
    key.extend_from_slice(&descending_i64(timestamp_sort_value(created_at)));
    push_descending_string_component(&mut key, message_id);
    key
}

fn chronological_cursor_key(chat_key: &[u8], created_at: &str, message_id: &str) -> Vec<u8> {
    let mut key = Vec::with_capacity(chat_key.len() + message_id.len() + 10);
    key.extend_from_slice(chat_key);
    key.extend_from_slice(&sortable_i64(timestamp_sort_value(created_at)));
    push_ordered_string_component(&mut key, message_id);
    key
}

fn cache_page_identity(chat_id: &str, page_key: &str) -> Vec<u8> {
    let mut identity = Vec::with_capacity(chat_id.len() + page_key.len() + 4);
    push_string_component(&mut identity, chat_id);
    push_string_component(&mut identity, page_key);
    identity
}

fn cache_page_primary_key_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
    page_key: &str,
    create: bool,
) -> Result<Option<Vec<u8>>, StoreError> {
    identity_key_in_write(
        txn,
        store,
        "message_cache_page",
        &cache_page_identity(chat_id, page_key),
        create,
    )
}

async fn cleanup_staged_message_page(
    database: &RocksDatabase,
    chat_id: String,
    page_primary: Vec<u8>,
) -> Result<(), AppError> {
    loop {
        let cleanup_chat_id = chat_id.clone();
        let cleanup_primary = page_primary.clone();
        let result = database
            .write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                let Some(encoded) =
                    store.get_for_update(txn, "message_cache_pages", &cleanup_primary)?
                else {
                    return Ok((false, false));
                };
                let page: MessageCachePageRecord = decode_record(encoded)?;
                if page.chat_id != cleanup_chat_id || !page.page_kind.starts_with("staging:") {
                    return Ok((false, false));
                }
                let end = prefix_successor(&cleanup_primary).ok_or(StoreError::InvalidKey)?;
                let rows = store.range_for_update(
                    txn,
                    "message_cache_page_items",
                    &cleanup_primary,
                    &end,
                    MESSAGE_PAGE_STAGE_ROWS,
                )?;
                let page_kind = match page.page_kind.strip_prefix("staging:") {
                    Some("head") => "head",
                    Some("history") => "history",
                    _ => {
                        return Err(StoreError::Rejected {
                            code: "local_store_page_stage_kind_invalid".to_owned(),
                            message: "O tipo da página de mensagens local está inválido."
                                .to_owned(),
                        });
                    }
                };
                let mut valid_messages = Vec::with_capacity(rows.len());
                for (item_key, message_primary) in &rows {
                    let message = store
                        .get_for_update(txn, "messages", message_primary)?
                        .map(decode_record::<StoredMessageRecord>)
                        .transpose()?
                        .map(|record| record.message)
                        .filter(|message| message.chat_id == cleanup_chat_id);
                    valid_messages.push((item_key.clone(), message_primary.clone(), message));
                }

                if valid_messages
                    .iter()
                    .any(|(_, _, message)| message.is_some())
                {
                    let logical_page_key =
                        cache_page_key(page_kind, page.request_cursor.as_deref());
                    let logical_primary = cache_page_primary_key_write(
                        txn,
                        store,
                        &cleanup_chat_id,
                        &logical_page_key,
                        true,
                    )?
                    .ok_or(StoreError::WriterClosed)?;
                    let existing = store
                        .get_for_update(txn, "message_cache_pages", &logical_primary)?
                        .map(decode_record::<MessageCachePageRecord>)
                        .transpose()?;
                    let mut partial = match existing {
                        Some(existing)
                            if existing.chat_id == cleanup_chat_id
                                && existing.page_kind == page_kind =>
                        {
                            existing
                        }
                        Some(_) => {
                            return Err(StoreError::Rejected {
                                code: "local_store_page_stage_identity_conflict".to_owned(),
                                message:
                                    "A página local de mensagens conflita com uma página existente."
                                        .to_owned(),
                            });
                        }
                        None => MessageCachePageRecord {
                            chat_id: cleanup_chat_id.clone(),
                            page_key: logical_page_key,
                            page_kind: page_kind.to_owned(),
                            request_cursor: page.request_cursor.clone(),
                            next_cursor: None,
                            min_created_at: None,
                            min_message_id: None,
                            max_created_at: None,
                            max_message_id: None,
                            message_count: 0,
                            estimated_bytes: 0,
                            last_accessed_at: Utc::now().timestamp_millis(),
                            is_evicted: true,
                        },
                    };
                    partial.request_cursor = page.request_cursor.clone();
                    partial.next_cursor = None;
                    partial.is_evicted = true;
                    partial.last_accessed_at = Utc::now().timestamp_millis();
                    for (_, message_primary, message) in &valid_messages {
                        let Some(message) = message else {
                            continue;
                        };
                        let logical_item = cache_page_item_key(&logical_primary, message_primary);
                        if store
                            .get_for_update(txn, "message_cache_page_items", &logical_item)?
                            .is_none()
                        {
                            put_message_page_membership(
                                txn,
                                store,
                                &logical_primary,
                                message_primary,
                            )?;
                            partial.message_count = partial.message_count.saturating_add(1);
                            partial.estimated_bytes = partial
                                .estimated_bytes
                                .saturating_add(cached_message_payload_bytes(message));
                            let pair = (message.created_at.clone(), message.id.clone());
                            if partial
                                .min_created_at
                                .as_deref()
                                .zip(partial.min_message_id.as_deref())
                                .is_none_or(|current| {
                                    message_cursor_less(&pair.0, &pair.1, current.0, current.1)
                                })
                            {
                                partial.min_created_at = Some(pair.0.clone());
                                partial.min_message_id = Some(pair.1.clone());
                            }
                            if partial
                                .max_created_at
                                .as_deref()
                                .zip(partial.max_message_id.as_deref())
                                .is_none_or(|current| {
                                    message_cursor_less(current.0, current.1, &pair.0, &pair.1)
                                })
                            {
                                partial.max_created_at = Some(pair.0);
                                partial.max_message_id = Some(pair.1);
                            }
                        }
                    }
                    if partial.message_count > 0 {
                        update_message_cache_page(txn, store, &logical_primary, partial)?;
                    }
                }

                for (item_key, message_primary, _) in &valid_messages {
                    store.delete(
                        txn,
                        "message_cache_page_items_by_message",
                        &cache_page_reverse_item_key(message_primary, &cleanup_primary),
                    )?;
                    store.delete(txn, "message_cache_page_items", item_key)?;
                }
                let remains = !store
                    .range_for_update(txn, "message_cache_page_items", &cleanup_primary, &end, 1)?
                    .is_empty();
                if !remains {
                    let chat_key = identity_key_in_write(
                        txn,
                        store,
                        "chat",
                        cleanup_chat_id.as_bytes(),
                        false,
                    )?
                    .ok_or(StoreError::WriterClosed)?;
                    store.delete(
                        txn,
                        "message_cache_pages_by_lru",
                        &cache_page_lru_key(&page, &cleanup_primary),
                    )?;
                    store.delete(
                        txn,
                        "message_cache_pages_by_chat_kind",
                        &cache_page_order_key(&chat_key, &page, &cleanup_primary),
                    )?;
                    store.delete(
                        txn,
                        "message_cache_pages_by_age",
                        &cache_page_age_key(&page, &cleanup_primary),
                    )?;
                    store.delete(txn, "message_cache_pages", &cleanup_primary)?;
                    store.delete(txn, "identity_keys", &cleanup_primary)?;
                }
                Ok((remains, !rows.is_empty() || !remains))
            })
            .await;
        match result {
            Ok(true) => tokio::task::yield_now().await,
            Ok(false) => return Ok(()),
            Err(error) => return Err(error),
        }
    }
}

fn publish_staged_message_page_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
    page_primary: &[u8],
    page_kind: &str,
    next_cursor: Option<&str>,
    estimated_bytes: u64,
) -> Result<(), StoreError> {
    let Some(encoded) = store.get_for_update(txn, "message_cache_pages", page_primary)? else {
        return Err(StoreError::Rejected {
            code: "local_store_page_stage_missing".to_owned(),
            message: "A página local de mensagens não pôde ser publicada.".to_owned(),
        });
    };
    let mut staged: MessageCachePageRecord = decode_record(encoded)?;
    if staged.chat_id != chat_id || staged.page_kind != format!("staging:{page_kind}") {
        return Err(StoreError::Rejected {
            code: "local_store_page_stage_expired".to_owned(),
            message: "A preparação da página local expirou antes de ser publicada.".to_owned(),
        });
    }

    let membership_end = prefix_successor(page_primary).ok_or(StoreError::InvalidKey)?;
    let mut membership_count = 0usize;
    let mut membership_after: Option<Vec<u8>> = None;
    loop {
        let rows = match membership_after.as_deref() {
            Some(cursor) => store.range_after_for_update(
                txn,
                "message_cache_page_items",
                cursor,
                &membership_end,
                MESSAGE_PAGE_STAGE_ROWS,
            )?,
            None => store.range_for_update(
                txn,
                "message_cache_page_items",
                page_primary,
                &membership_end,
                MESSAGE_PAGE_STAGE_ROWS,
            )?,
        };
        if rows.is_empty() {
            break;
        }
        let count = rows.len();
        membership_count = membership_count.saturating_add(count);
        if membership_count > staged.message_count {
            break;
        }
        membership_after = rows.last().map(|(key, _)| key.clone());
        if count < MESSAGE_PAGE_STAGE_ROWS {
            break;
        }
    }
    if membership_count != staged.message_count {
        return Err(StoreError::Rejected {
            code: "local_store_page_stage_incomplete".to_owned(),
            message: "A preparação da página local está incompleta.".to_owned(),
        });
    }

    let chat_key = identity_key_in_write(txn, store, "chat", chat_id.as_bytes(), false)?
        .ok_or(StoreError::WriterClosed)?;
    let prefix = cache_page_kind_prefix(&chat_key, page_kind);
    let end = prefix_successor(&prefix).ok_or(StoreError::InvalidKey)?;
    let mut after: Option<Vec<u8>> = None;
    loop {
        let rows = match after.as_deref() {
            Some(cursor) => store.range_after_for_update(
                txn,
                "message_cache_pages_by_chat_kind",
                cursor,
                &end,
                CACHE_PAGE_SCAN_LIMIT,
            )?,
            None => store.range_for_update(
                txn,
                "message_cache_pages_by_chat_kind",
                &prefix,
                &end,
                CACHE_PAGE_SCAN_LIMIT,
            )?,
        };
        if rows.is_empty() {
            break;
        }
        let count = rows.len();
        for (index_key, previous_primary) in rows {
            after = Some(index_key);
            if previous_primary == page_primary {
                continue;
            }
            let Some(encoded) =
                store.get_for_update(txn, "message_cache_pages", &previous_primary)?
            else {
                continue;
            };
            let mut previous: MessageCachePageRecord = decode_record(encoded)?;
            if previous.request_cursor == staged.request_cursor && !previous.is_evicted {
                previous.is_evicted = true;
                update_message_cache_page(txn, store, &previous_primary, previous)?;
            }
        }
        if count < CACHE_PAGE_SCAN_LIMIT {
            break;
        }
    }

    staged.page_kind = page_kind.to_owned();
    // Staged rows are stored under a temporary identity so their large payload
    // can be written in bounded chunks. Once published, expose the logical
    // page key expected by the normal cache contract (for example `head`).
    staged.page_key = cache_page_key(page_kind, staged.request_cursor.as_deref());
    staged.next_cursor = next_cursor.map(str::to_owned);
    staged.estimated_bytes = estimated_bytes;
    staged.last_accessed_at = Utc::now().timestamp_millis();
    staged.is_evicted = false;
    update_message_cache_page(txn, store, page_primary, staged.clone())?;
    if page_kind == "head"
        && let Some(legacy) = cache_page_primary_key_write(txn, store, chat_id, "legacy", false)?
        && let Some(encoded) = store.get_for_update(txn, "message_cache_pages", &legacy)?
    {
        let mut page: MessageCachePageRecord = decode_record(encoded)?;
        page.request_cursor = next_cursor.map(str::to_owned);
        page.next_cursor = next_cursor.map(str::to_owned);
        update_message_cache_page(txn, store, &legacy, page)?;
    }
    Ok(())
}

fn cache_page_chat_prefix(chat_key: &[u8]) -> Vec<u8> {
    chat_key.to_vec()
}

fn cache_page_kind_prefix(chat_key: &[u8], page_kind: &str) -> Vec<u8> {
    let mut key = chat_key.to_vec();
    push_string_component(&mut key, page_kind);
    key
}

fn cache_page_order_key(
    chat_key: &[u8],
    record: &MessageCachePageRecord,
    primary: &[u8],
) -> Vec<u8> {
    let mut key = cache_page_kind_prefix(chat_key, &record.page_kind);
    key.extend_from_slice(&sortable_i64(timestamp_sort_value(
        record.min_created_at.as_deref().unwrap_or_default(),
    )));
    push_ordered_string_component(
        &mut key,
        record.min_message_id.as_deref().unwrap_or_default(),
    );
    key.extend_from_slice(primary);
    key
}

fn cache_page_lru_key(record: &MessageCachePageRecord, primary: &[u8]) -> Vec<u8> {
    let mut key = Vec::with_capacity(1 + 8 + primary.len());
    key.push(match record.page_kind.as_str() {
        "history" => 0,
        "live" => 1,
        "head" => 2,
        "legacy" => 3,
        _ => 4,
    });
    key.extend_from_slice(&sortable_i64(record.last_accessed_at));
    key.extend_from_slice(primary);
    key
}

fn cache_page_age_key(record: &MessageCachePageRecord, primary: &[u8]) -> Vec<u8> {
    let mut key = Vec::with_capacity(8 + primary.len());
    key.extend_from_slice(&sortable_i64(timestamp_millis(
        record.min_created_at.as_deref().unwrap_or_default(),
    )));
    key.extend_from_slice(primary);
    key
}

fn cache_page_item_key(page_primary: &[u8], message_primary: &[u8]) -> Vec<u8> {
    let mut key = Vec::with_capacity(page_primary.len() + message_primary.len());
    key.extend_from_slice(page_primary);
    key.extend_from_slice(message_primary);
    key
}

fn cache_page_reverse_item_key(message_primary: &[u8], page_primary: &[u8]) -> Vec<u8> {
    let mut key = Vec::with_capacity(message_primary.len() + page_primary.len());
    key.extend_from_slice(message_primary);
    key.extend_from_slice(page_primary);
    key
}

fn cached_message_payload_bytes(message: &Message) -> u64 {
    let reaction_bytes = serde_json::to_vec(&message.reactions).map_or(0, |value| value.len());
    let content_bytes = serde_json::to_vec(&message.content).map_or(0, |value| value.len());
    message
        .id
        .len()
        .saturating_add(message.sender_id.as_deref().map_or(0, str::len))
        .saturating_add(message.sender_name.len())
        .saturating_add(message.body.len())
        .saturating_add(reaction_bytes)
        .saturating_add(content_bytes)
        .saturating_add(message.created_at.len())
        // Match the legacy cache budget's accounting for its normalized
        // sender/body/content search columns, which duplicated these payloads.
        .saturating_add(message.sender_name.len())
        .saturating_add(message.body.len())
        .saturating_add(content_bytes) as u64
}

fn cache_total_bytes_in_write(
    txn: &WriteTransaction<'_>,
    store: &LocalStore,
) -> Result<i64, StoreError> {
    Ok(
        metadata_in_write(txn, store, MESSAGE_CACHE_SIZE_METADATA_KEY)?
            .and_then(|value| value.parse::<i64>().ok())
            .unwrap_or_default(),
    )
}

fn set_cache_total_bytes_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    bytes: i64,
) -> Result<(), StoreError> {
    set_metadata(
        txn,
        store,
        MESSAGE_CACHE_SIZE_METADATA_KEY,
        &bytes.max(0).to_string(),
    )
}

fn update_message_cache_page(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    primary: &[u8],
    page: MessageCachePageRecord,
) -> Result<(), StoreError> {
    let previous = store
        .get_for_update(txn, "message_cache_pages", primary)?
        .map(decode_record::<MessageCachePageRecord>)
        .transpose()?;
    if let Some(old) = previous.as_ref() {
        let old_chat_key =
            identity_key_in_write(txn, store, "chat", old.chat_id.as_bytes(), false)?
                .ok_or(StoreError::WriterClosed)?;
        store.delete(
            txn,
            "message_cache_pages_by_lru",
            &cache_page_lru_key(old, primary),
        )?;
        store.delete(
            txn,
            "message_cache_pages_by_chat_kind",
            &cache_page_order_key(&old_chat_key, old, primary),
        )?;
        store.delete(
            txn,
            "message_cache_pages_by_age",
            &cache_page_age_key(old, primary),
        )?;
    }
    let chat_key = identity_key_in_write(txn, store, "chat", page.chat_id.as_bytes(), true)?
        .ok_or(StoreError::WriterClosed)?;
    let bytes = cache_total_bytes_in_write(txn, store)?
        .saturating_sub(
            previous
                .as_ref()
                .map_or(0, |old| old.estimated_bytes.min(i64::MAX as u64) as i64),
        )
        .saturating_add(page.estimated_bytes.min(i64::MAX as u64) as i64);
    store.put(txn, "message_cache_pages", primary, &encode_record(&page)?)?;
    store.put(
        txn,
        "message_cache_pages_by_lru",
        &cache_page_lru_key(&page, primary),
        primary,
    )?;
    store.put(
        txn,
        "message_cache_pages_by_chat_kind",
        &cache_page_order_key(&chat_key, &page, primary),
        primary,
    )?;
    store.put(
        txn,
        "message_cache_pages_by_age",
        &cache_page_age_key(&page, primary),
        primary,
    )?;
    set_cache_total_bytes_in_write(txn, store, bytes)?;
    Ok(())
}

fn delete_message_cache_page(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    primary: &[u8],
) -> Result<bool, StoreError> {
    let Some(encoded) = store.get_for_update(txn, "message_cache_pages", primary)? else {
        return Ok(false);
    };
    let page: MessageCachePageRecord = decode_record(encoded)?;
    let Some(chat_key) = identity_key_in_write(txn, store, "chat", page.chat_id.as_bytes(), false)?
    else {
        return Err(StoreError::WriterClosed);
    };
    store.delete(
        txn,
        "message_cache_pages_by_lru",
        &cache_page_lru_key(&page, primary),
    )?;
    store.delete(
        txn,
        "message_cache_pages_by_chat_kind",
        &cache_page_order_key(&chat_key, &page, primary),
    )?;
    store.delete(
        txn,
        "message_cache_pages_by_age",
        &cache_page_age_key(&page, primary),
    )?;
    let prefix = primary.to_vec();
    let Some(end) = prefix_successor(&prefix) else {
        return Ok(false);
    };
    loop {
        let rows = store.range_for_update(
            txn,
            "message_cache_page_items",
            &prefix,
            &end,
            MESSAGE_SCAN_PAGE_SIZE,
        )?;
        if rows.is_empty() {
            break;
        }
        for (item_key, message_primary) in &rows {
            store.delete(
                txn,
                "message_cache_page_items_by_message",
                &cache_page_reverse_item_key(message_primary, primary),
            )?;
            store.delete(txn, "message_cache_page_items", item_key)?;
        }
        if rows.len() < MESSAGE_SCAN_PAGE_SIZE {
            break;
        }
    }
    let total = cache_total_bytes_in_write(txn, store)?
        .saturating_sub(page.estimated_bytes.min(i64::MAX as u64) as i64);
    set_cache_total_bytes_in_write(txn, store, total)?;
    let deleted = store.delete(txn, "message_cache_pages", primary)?;
    store.delete(txn, "identity_keys", primary)?;
    Ok(deleted)
}

pub(super) fn record_cached_message_page_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
    page_kind: &str,
    request_cursor: Option<&str>,
    next_cursor: Option<&str>,
    messages: &[Message],
) -> Result<(), StoreError> {
    let page_key = cache_page_key(page_kind, request_cursor);
    let primary = cache_page_primary_key_write(txn, store, chat_id, &page_key, true)?
        .ok_or(StoreError::WriterClosed)?;
    let mut sorted: Vec<&Message> = messages.iter().collect();
    sorted.sort_by(|left, right| {
        compare_message_times(&left.created_at, &right.created_at)
            .then_with(|| left.id.cmp(&right.id))
    });
    let min = sorted.first().copied();
    let max = sorted.last().copied();
    let estimated_bytes = messages.iter().fold(0u64, |total, message| {
        total.saturating_add(cached_message_payload_bytes(message))
    });
    let now = Utc::now().timestamp_millis();
    let page = MessageCachePageRecord {
        chat_id: chat_id.to_owned(),
        page_key: page_key.clone(),
        page_kind: page_kind.to_owned(),
        request_cursor: request_cursor.map(str::to_owned),
        next_cursor: next_cursor.map(str::to_owned),
        min_created_at: min.map(|message| message.created_at.clone()),
        min_message_id: min.map(|message| message.id.clone()),
        max_created_at: max.map(|message| message.created_at.clone()),
        max_message_id: max.map(|message| message.id.clone()),
        message_count: messages.len(),
        estimated_bytes,
        last_accessed_at: now,
        is_evicted: false,
    };
    delete_page_members(txn, store, &primary)?;
    update_message_cache_page(txn, store, &primary, page)?;
    for message in messages {
        if let Some(message_primary) =
            message_primary_key_write(txn, store, &message.chat_id, &message.id, false)?
        {
            put_message_page_membership(txn, store, &primary, &message_primary)?;
            if page_kind != "legacy" {
                remove_message_from_legacy_page(txn, store, &message_primary, chat_id)?;
            }
        }
    }
    refresh_cached_message_page_accounting_in_write(txn, store, &primary)?;
    if page_kind == "head"
        && let Some(legacy) = cache_page_primary_key_write(txn, store, chat_id, "legacy", false)?
        && let Some(encoded) = store.get_for_update(txn, "message_cache_pages", &legacy)?
    {
        let mut page: MessageCachePageRecord = decode_record(encoded)?;
        page.request_cursor = next_cursor.map(str::to_owned);
        page.next_cursor = next_cursor.map(str::to_owned);
        update_message_cache_page(txn, store, &legacy, page)?;
    }
    Ok(())
}

pub(super) fn record_message_page_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
    page_kind: &str,
    request_cursor: Option<&str>,
    next_cursor: Option<&str>,
    messages: &[Message],
) -> Result<(), StoreError> {
    record_cached_message_page_in_write(
        txn,
        store,
        chat_id,
        page_kind,
        request_cursor,
        next_cursor,
        messages,
    )
}

fn cache_page_key(page_kind: &str, request_cursor: Option<&str>) -> String {
    match request_cursor.filter(|cursor| !cursor.is_empty()) {
        Some(cursor) => {
            let digest = sha2::Sha256::digest(cursor.as_bytes());
            let suffix = digest
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>();
            format!("{page_kind}:{suffix}")
        }
        None => page_kind.to_owned(),
    }
}

pub(super) fn head_message_page_next_cursor_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
) -> Result<Option<Option<String>>, StoreError> {
    let Some(chat_key) = identity_key_in_write(txn, store, "chat", chat_id.as_bytes(), false)?
    else {
        return Ok(None);
    };
    let prefix = cache_page_kind_prefix(&chat_key, "head");
    let Some(end) = prefix_successor(&prefix) else {
        return Ok(None);
    };
    let mut after: Option<Vec<u8>> = None;
    let mut newest: Option<MessageCachePageRecord> = None;
    loop {
        let rows = match after.as_deref() {
            Some(cursor) => store.range_after_for_update(
                txn,
                "message_cache_pages_by_chat_kind",
                cursor,
                &end,
                CACHE_PAGE_SCAN_LIMIT,
            )?,
            None => store.range_for_update(
                txn,
                "message_cache_pages_by_chat_kind",
                &prefix,
                &end,
                CACHE_PAGE_SCAN_LIMIT,
            )?,
        };
        if rows.is_empty() {
            break;
        }
        after = rows.last().map(|(key, _)| key.clone());
        for (_, primary) in &rows {
            let Some(encoded) = store.get_for_update(txn, "message_cache_pages", primary)? else {
                continue;
            };
            let page: MessageCachePageRecord = decode_record(encoded)?;
            if page.page_kind == "head"
                && !page.is_evicted
                && newest
                    .as_ref()
                    .is_none_or(|current| page.last_accessed_at >= current.last_accessed_at)
            {
                newest = Some(page);
            }
        }
        if rows.len() < CACHE_PAGE_SCAN_LIMIT {
            break;
        }
    }
    Ok(newest.map(|page| page.next_cursor))
}

fn delete_page_members(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    page_primary: &[u8],
) -> Result<(), StoreError> {
    let Some(end) = prefix_successor(page_primary) else {
        return Ok(());
    };
    loop {
        let rows = store.range_for_update(
            txn,
            "message_cache_page_items",
            page_primary,
            &end,
            MESSAGE_SCAN_PAGE_SIZE,
        )?;
        if rows.is_empty() {
            break;
        }
        for (key, message_primary) in &rows {
            store.delete(
                txn,
                "message_cache_page_items_by_message",
                &cache_page_reverse_item_key(message_primary, page_primary),
            )?;
            store.delete(txn, "message_cache_page_items", key)?;
        }
        if rows.len() < MESSAGE_SCAN_PAGE_SIZE {
            break;
        }
    }
    Ok(())
}

fn put_message_page_membership(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    page_primary: &[u8],
    message_primary: &[u8],
) -> Result<(), StoreError> {
    store.put(
        txn,
        "message_cache_page_items",
        &cache_page_item_key(page_primary, message_primary),
        message_primary,
    )?;
    store.put(
        txn,
        "message_cache_page_items_by_message",
        &cache_page_reverse_item_key(message_primary, page_primary),
        page_primary,
    )?;
    Ok(())
}

fn remove_message_from_legacy_page(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    message_primary: &[u8],
    chat_id: &str,
) -> Result<(), StoreError> {
    let Some(page_primary) = cache_page_primary_key_write(txn, store, chat_id, "legacy", false)?
    else {
        return Ok(());
    };
    let item = cache_page_item_key(&page_primary, message_primary);
    if store.delete(txn, "message_cache_page_items", &item)? {
        store.delete(
            txn,
            "message_cache_page_items_by_message",
            &cache_page_reverse_item_key(message_primary, &page_primary),
        )?;
        refresh_cached_message_page_accounting_in_write(txn, store, &page_primary)?;
    }
    Ok(())
}

fn refresh_cached_message_page_accounting_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    page_primary: &[u8],
) -> Result<(), StoreError> {
    let Some(encoded) = store.get_for_update(txn, "message_cache_pages", page_primary)? else {
        return Ok(());
    };
    let mut page: MessageCachePageRecord = decode_record(encoded)?;
    let Some(end) = prefix_successor(page_primary) else {
        return Ok(());
    };
    let mut count = 0usize;
    let mut bytes = 0u64;
    let mut min: Option<(String, String)> = None;
    let mut max: Option<(String, String)> = None;
    let mut after: Option<Vec<u8>> = None;
    loop {
        let rows = match after.as_deref() {
            Some(key) => store.range_after_for_update(
                txn,
                "message_cache_page_items",
                key,
                &end,
                MESSAGE_SCAN_PAGE_SIZE,
            )?,
            None => store.range_for_update(
                txn,
                "message_cache_page_items",
                page_primary,
                &end,
                MESSAGE_SCAN_PAGE_SIZE,
            )?,
        };
        if rows.is_empty() {
            break;
        }
        after = rows.last().map(|(key, _)| key.clone());
        for (_, message_primary) in &rows {
            let Some(encoded_message) = store.get_for_update(txn, "messages", message_primary)?
            else {
                continue;
            };
            let record: StoredMessageRecord = decode_record(encoded_message)?;
            let message = record.message;
            let pair = (message.created_at.clone(), message.id.clone());
            if min.as_ref().is_none_or(|current| {
                compare_message_times(&pair.0, &current.0)
                    .then_with(|| pair.1.cmp(&current.1))
                    .is_lt()
            }) {
                min = Some(pair.clone());
            }
            if max.as_ref().is_none_or(|current| {
                compare_message_times(&pair.0, &current.0)
                    .then_with(|| pair.1.cmp(&current.1))
                    .is_gt()
            }) {
                max = Some(pair);
            }
            count = count.saturating_add(1);
            bytes = bytes.saturating_add(cached_message_payload_bytes(&message));
        }
        if rows.len() < MESSAGE_SCAN_PAGE_SIZE {
            break;
        }
    }
    if !page.is_evicted {
        page.min_created_at = min.as_ref().map(|pair| pair.0.clone());
        page.min_message_id = min.as_ref().map(|pair| pair.1.clone());
        page.max_created_at = max.as_ref().map(|pair| pair.0.clone());
        page.max_message_id = max.as_ref().map(|pair| pair.1.clone());
    }
    page.message_count = count;
    page.estimated_bytes = bytes;
    update_message_cache_page(txn, store, page_primary, page)
}

fn refresh_cached_message_pages_for_message_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    message_primary: &[u8],
) -> Result<(), StoreError> {
    let Some(end) = prefix_successor(message_primary) else {
        return Ok(());
    };
    let pages = store.range_for_update(
        txn,
        "message_cache_page_items_by_message",
        message_primary,
        &end,
        CACHE_PAGE_SCAN_LIMIT,
    )?;
    for (_, page_primary) in pages {
        refresh_cached_message_page_accounting_in_write(txn, store, &page_primary)?;
    }
    Ok(())
}

fn remove_message_from_cache_pages_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    message_primary: &[u8],
) -> Result<(), StoreError> {
    let Some(end) = prefix_successor(message_primary) else {
        return Ok(());
    };
    let pages = store.range_for_update(
        txn,
        "message_cache_page_items_by_message",
        message_primary,
        &end,
        CACHE_PAGE_SCAN_LIMIT,
    )?;
    let mut affected = Vec::with_capacity(pages.len());
    for (_, page_primary) in pages {
        let item = cache_page_item_key(&page_primary, message_primary);
        store.delete(txn, "message_cache_page_items", &item)?;
        store.delete(
            txn,
            "message_cache_page_items_by_message",
            &cache_page_reverse_item_key(message_primary, &page_primary),
        )?;
        affected.push(page_primary);
    }
    for page_primary in affected {
        refresh_cached_message_page_accounting_in_write(txn, store, &page_primary)?;
    }
    Ok(())
}

pub(super) fn append_live_cached_message_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    message: &Message,
) -> Result<(), StoreError> {
    let Some(message_primary) =
        message_primary_key_write(txn, store, &message.chat_id, &message.id, false)?
    else {
        return Ok(());
    };
    let Some(chat_key) =
        identity_key_in_write(txn, store, "chat", message.chat_id.as_bytes(), true)?
    else {
        return Err(StoreError::WriterClosed);
    };
    let reverse_prefix = message_primary.clone();
    if let Some(reverse_end) = prefix_successor(&reverse_prefix) {
        let pages = store.range_for_update(
            txn,
            "message_cache_page_items_by_message",
            &reverse_prefix,
            &reverse_end,
            CACHE_PAGE_SCAN_LIMIT,
        )?;
        let mut active = Vec::new();
        for (_, page_primary) in pages {
            if let Some(encoded) =
                store.get_for_update(txn, "message_cache_pages", &page_primary)?
            {
                let mut page: MessageCachePageRecord = decode_record(encoded)?;
                if !page.is_evicted {
                    page.last_accessed_at = Utc::now().timestamp_millis();
                    update_message_cache_page(txn, store, &page_primary, page)?;
                    active.push(page_primary);
                }
            }
        }
        if !active.is_empty() {
            remove_message_from_legacy_page(txn, store, &message_primary, &message.chat_id)?;
            return Ok(());
        }
    }

    let live_prefix = cache_page_kind_prefix(&chat_key, "live");
    let live_end = prefix_successor(&live_prefix).ok_or(StoreError::InvalidKey)?;
    let mut target: Option<(Vec<u8>, MessageCachePageRecord)> = None;
    let mut cursor: Option<Vec<u8>> = None;
    loop {
        let pages = match cursor.as_deref() {
            Some(after) => store.range_after_for_update(
                txn,
                "message_cache_pages_by_chat_kind",
                after,
                &live_end,
                MESSAGE_SCAN_PAGE_SIZE,
            )?,
            None => store.range_for_update(
                txn,
                "message_cache_pages_by_chat_kind",
                &live_prefix,
                &live_end,
                MESSAGE_SCAN_PAGE_SIZE,
            )?,
        };
        if pages.is_empty() {
            break;
        }
        cursor = pages.last().map(|(key, _)| key.clone());
        for (_, page_primary) in &pages {
            let Some(encoded) = store.get_for_update(txn, "message_cache_pages", page_primary)?
            else {
                continue;
            };
            let page: MessageCachePageRecord = decode_record(encoded)?;
            if !page.is_evicted
                && page.message_count < LIVE_MESSAGE_CACHE_PAGE_SIZE
                && target.as_ref().is_none_or(|(_, current)| {
                    compare_message_times(
                        page.max_created_at.as_deref().unwrap_or_default(),
                        current.max_created_at.as_deref().unwrap_or_default(),
                    )
                    .then_with(|| page.max_message_id.cmp(&current.max_message_id))
                    .is_gt()
                })
            {
                target = Some((page_primary.clone(), page));
            }
        }
        if pages.len() < MESSAGE_SCAN_PAGE_SIZE {
            break;
        }
    }
    let (page_primary, mut page) = match target {
        Some(target) => target,
        None => {
            let page_key = format!("live:{}", uuid::Uuid::new_v4());
            let page_primary =
                cache_page_primary_key_write(txn, store, &message.chat_id, &page_key, true)?
                    .ok_or(StoreError::WriterClosed)?;
            let page = MessageCachePageRecord {
                chat_id: message.chat_id.clone(),
                page_key,
                page_kind: "live".to_owned(),
                request_cursor: None,
                next_cursor: None,
                min_created_at: Some(message.created_at.clone()),
                min_message_id: Some(message.id.clone()),
                max_created_at: Some(message.created_at.clone()),
                max_message_id: Some(message.id.clone()),
                message_count: 0,
                estimated_bytes: 0,
                last_accessed_at: Utc::now().timestamp_millis(),
                is_evicted: false,
            };
            update_message_cache_page(txn, store, &page_primary, page.clone())?;
            (page_primary, page)
        }
    };
    put_message_page_membership(txn, store, &page_primary, &message_primary)?;
    page.last_accessed_at = Utc::now().timestamp_millis();
    update_message_cache_page(txn, store, &page_primary, page)?;
    refresh_cached_message_page_accounting_in_write(txn, store, &page_primary)?;
    remove_message_from_legacy_page(txn, store, &message_primary, &message.chat_id)?;
    Ok(())
}

pub(super) fn touch_cached_message_pages_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
    messages: &[Message],
) -> Result<bool, StoreError> {
    if messages.is_empty() {
        return Ok(false);
    }
    let now = Utc::now().timestamp_millis();
    let mut touched = HashSet::new();
    let mut changed = false;
    for message in messages {
        if message.chat_id != chat_id {
            continue;
        }
        let Some(primary) = message_primary_key_write(txn, store, chat_id, &message.id, false)?
        else {
            continue;
        };
        let Some(end) = prefix_successor(&primary) else {
            continue;
        };
        let pages = store.range_for_update(
            txn,
            "message_cache_page_items_by_message",
            &primary,
            &end,
            CACHE_PAGE_SCAN_LIMIT,
        )?;
        for (_, page_primary) in pages {
            if !touched.insert(page_primary.clone()) {
                continue;
            }
            let Some(encoded) = store.get_for_update(txn, "message_cache_pages", &page_primary)?
            else {
                continue;
            };
            let mut page: MessageCachePageRecord = decode_record(encoded)?;
            if page.last_accessed_at != now {
                page.last_accessed_at = now;
                update_message_cache_page(txn, store, &page_primary, page)?;
                changed = true;
            }
        }
    }
    Ok(changed)
}

fn message_is_pinned_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    message: &Message,
) -> Result<bool, StoreError> {
    let raw_key = pin_primary_key(&message.chat_id, &message.id);
    let Some(primary) = identity_key_in_write(txn, store, "pinned_message", &raw_key, false)?
    else {
        return Ok(false);
    };
    Ok(store
        .get_for_update(txn, "pinned_chat_messages", &primary)?
        .is_some())
}

fn message_shared_with_other_page_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    message_primary: &[u8],
    current_page: &[u8],
) -> Result<bool, StoreError> {
    let Some(end) = prefix_successor(message_primary) else {
        return Ok(false);
    };
    for (_, page_primary) in store.range_for_update(
        txn,
        "message_cache_page_items_by_message",
        message_primary,
        &end,
        CACHE_PAGE_SCAN_LIMIT,
    )? {
        if page_primary == current_page {
            continue;
        }
        if store
            .get_for_update(txn, "message_cache_pages", &page_primary)?
            .is_some()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn evict_page_payload_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    page_primary: &[u8],
    max_messages: usize,
    older_than: Option<&str>,
) -> Result<usize, StoreError> {
    let Some(encoded) = store.get_for_update(txn, "message_cache_pages", page_primary)? else {
        return Ok(0);
    };
    let page: MessageCachePageRecord = decode_record(encoded)?;
    let Some(chat_key) = identity_key_in_write(txn, store, "chat", page.chat_id.as_bytes(), false)?
    else {
        return Ok(0);
    };
    if store
        .get_for_update(txn, "offline_history_pins", &chat_key)?
        .is_some()
    {
        return Ok(0);
    }
    let Some(end) = prefix_successor(page_primary) else {
        return Ok(0);
    };
    let rows = store.range_for_update(
        txn,
        "message_cache_page_items",
        page_primary,
        &end,
        max_messages.min(10_000),
    )?;
    let mut deleted = 0usize;
    let mut detached = 0usize;
    for (_, message_primary) in rows {
        let Some(encoded_message) = store.get_for_update(txn, "messages", &message_primary)? else {
            store.delete(
                txn,
                "message_cache_page_items",
                &cache_page_item_key(page_primary, &message_primary),
            )?;
            store.delete(
                txn,
                "message_cache_page_items_by_message",
                &cache_page_reverse_item_key(&message_primary, page_primary),
            )?;
            detached = detached.saturating_add(1);
            continue;
        };
        let message: StoredMessageRecord = decode_record(encoded_message)?;
        if older_than.is_some_and(|cutoff| {
            !compare_message_times(&message.message.created_at, cutoff).is_lt()
        }) {
            continue;
        }
        if matches!(
            message.message.delivery_state.as_str(),
            "pending" | "failed" | "uncertain"
        ) || message_is_pinned_in_write(txn, store, &message.message)?
        {
            continue;
        }
        if message_shared_with_other_page_in_write(txn, store, &message_primary, page_primary)? {
            store.delete(
                txn,
                "message_cache_page_items",
                &cache_page_item_key(page_primary, &message_primary),
            )?;
            store.delete(
                txn,
                "message_cache_page_items_by_message",
                &cache_page_reverse_item_key(&message_primary, page_primary),
            )?;
            detached = detached.saturating_add(1);
            continue;
        }
        if delete_message_in_write(txn, store, &message_primary)? {
            deleted = deleted.saturating_add(1);
        }
    }
    if deleted == 0 && detached == 0 {
        return Ok(0);
    }
    let old_boundaries = (
        page.min_created_at,
        page.min_message_id,
        page.max_created_at,
        page.max_message_id,
    );
    refresh_cached_message_page_accounting_in_write(txn, store, page_primary)?;
    if let Some(encoded) = store.get_for_update(txn, "message_cache_pages", page_primary)? {
        let mut refreshed: MessageCachePageRecord = decode_record(encoded)?;
        refreshed.is_evicted = true;
        refreshed.min_created_at = old_boundaries.0;
        refreshed.min_message_id = old_boundaries.1;
        refreshed.max_created_at = old_boundaries.2;
        refreshed.max_message_id = old_boundaries.3;
        refreshed.last_accessed_at = Utc::now().timestamp_millis();
        update_message_cache_page(txn, store, page_primary, refreshed)?;
    }
    Ok(deleted.saturating_add(detached))
}

pub(super) fn evict_message_cache_pages_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
) -> Result<usize, StoreError> {
    evict_message_cache_pages_in_write_with_limit(
        txn,
        store,
        MESSAGE_CACHE_BUDGET_EVICTION_BATCH_SIZE,
    )
}

fn evict_message_cache_pages_in_write_with_limit(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    batch_size: usize,
) -> Result<usize, StoreError> {
    let mut total = cache_total_bytes_in_write(txn, store)?;
    if total <= MESSAGE_CACHE_BUDGET_BYTES {
        return Ok(0);
    }
    let stale_before = Utc::now().timestamp_millis().saturating_sub(60_000);
    let stale_boundary = sortable_i64(stale_before);
    let mut evicted = 0usize;
    let mut processed_messages = 0usize;
    for priority in 0u8..=3 {
        let start = [priority];
        let mut end = start.to_vec();
        end.extend_from_slice(&stale_boundary);
        let mut after: Option<Vec<u8>> = None;
        loop {
            if total <= MESSAGE_CACHE_BUDGET_BYTES
                || evicted >= MESSAGE_CACHE_AGE_EVICTION_MAX_PAGES
                || processed_messages >= batch_size
            {
                break;
            }
            let rows = match after.as_deref() {
                Some(key) => store.range_after_for_update(
                    txn,
                    "message_cache_pages_by_lru",
                    key,
                    &end,
                    CACHE_PAGE_SCAN_LIMIT,
                )?,
                None => store.range_for_update(
                    txn,
                    "message_cache_pages_by_lru",
                    &start,
                    &end,
                    CACHE_PAGE_SCAN_LIMIT,
                )?,
            };
            if rows.is_empty() {
                break;
            }
            after = rows.last().map(|(key, _)| key.clone());
            for (_, primary) in &rows {
                if total <= MESSAGE_CACHE_BUDGET_BYTES
                    || evicted >= MESSAGE_CACHE_AGE_EVICTION_MAX_PAGES
                    || processed_messages >= batch_size
                {
                    break;
                }
                let Some(encoded) = store.get_for_update(txn, "message_cache_pages", primary)?
                else {
                    continue;
                };
                let page: MessageCachePageRecord = decode_record(encoded)?;
                if page.estimated_bytes == 0
                    || page.last_accessed_at >= stale_before
                    || (page.page_kind == "legacy" && page.request_cursor.is_none())
                {
                    continue;
                }
                let removed = evict_page_payload_in_write(
                    txn,
                    store,
                    primary,
                    batch_size.saturating_sub(processed_messages),
                    None,
                )?;
                if removed == 0 {
                    continue;
                }
                evicted = evicted.saturating_add(1);
                processed_messages = processed_messages.saturating_add(removed);
                total = cache_total_bytes_in_write(txn, store)?;
            }
            if rows.len() < CACHE_PAGE_SCAN_LIMIT {
                break;
            }
        }
        if total <= MESSAGE_CACHE_BUDGET_BYTES || evicted >= MESSAGE_CACHE_AGE_EVICTION_MAX_PAGES {
            break;
        }
    }
    Ok(evicted)
}

fn evict_expired_message_cache_pages_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
) -> Result<usize, StoreError> {
    let now = Utc::now();
    let Some(expired_before) =
        now.checked_sub_months(chrono::Months::new(MESSAGE_CACHE_MAX_AGE_MONTHS))
    else {
        return Ok(0);
    };
    let expired_before_text = expired_before.to_rfc3339();
    let mut end = sortable_i64(expired_before.timestamp_millis()).to_vec();
    end.extend_from_slice(&[u8::MAX; 480]);
    let mut evicted = 0usize;
    let mut deleted_messages = 0usize;
    let mut scanned_pages = 0usize;
    let mut after: Option<Vec<u8>> = None;
    loop {
        if deleted_messages >= MESSAGE_CACHE_AGE_EVICTION_BATCH_SIZE
            || scanned_pages >= MESSAGE_CACHE_AGE_EVICTION_MAX_PAGES
        {
            break;
        }
        let rows = match after.as_deref() {
            Some(key) => store.range_after_for_update(
                txn,
                "message_cache_pages_by_age",
                key,
                &end,
                CACHE_PAGE_SCAN_LIMIT,
            )?,
            None => store.range_for_update(
                txn,
                "message_cache_pages_by_age",
                &[],
                &end,
                CACHE_PAGE_SCAN_LIMIT,
            )?,
        };
        if rows.is_empty() {
            break;
        }
        after = rows.last().map(|(key, _)| key.clone());
        for (_, primary) in &rows {
            if deleted_messages >= MESSAGE_CACHE_AGE_EVICTION_BATCH_SIZE
                || scanned_pages >= MESSAGE_CACHE_AGE_EVICTION_MAX_PAGES
            {
                break;
            }
            scanned_pages = scanned_pages.saturating_add(1);
            let Some(encoded) = store.get_for_update(txn, "message_cache_pages", primary)? else {
                continue;
            };
            let page: MessageCachePageRecord = decode_record(encoded)?;
            if page.page_kind.starts_with("staging:")
                || !page.min_created_at.as_deref().is_some_and(|date| {
                    DateTime::parse_from_rfc3339(date).is_ok_and(|date| date < expired_before)
                })
                || (page.page_kind == "legacy" && page.request_cursor.is_none())
            {
                continue;
            }
            let deleted = evict_page_payload_in_write(
                txn,
                store,
                primary,
                MESSAGE_CACHE_AGE_EVICTION_BATCH_SIZE.saturating_sub(deleted_messages),
                Some(&expired_before_text),
            )?;
            if deleted > 0 {
                deleted_messages = deleted_messages.saturating_add(deleted);
                evicted = evicted.saturating_add(1);
            }
        }
        if rows.len() < CACHE_PAGE_SCAN_LIMIT {
            break;
        }
    }
    Ok(evicted)
}

fn pin_primary_key(chat_id: &str, message_id: &str) -> Vec<u8> {
    let mut key = Vec::with_capacity(chat_id.len() + message_id.len() + 4);
    push_string_component(&mut key, chat_id);
    push_string_component(&mut key, message_id);
    key
}

fn pin_order_key(chat_key: &[u8], primary: &[u8], record: &PinnedMessageRecord) -> Vec<u8> {
    let mut key = Vec::with_capacity(chat_key.len() + 16 + primary.len());
    key.extend_from_slice(chat_key);
    key.extend_from_slice(&sortable_i64(timestamp_millis(&record.updated_at)));
    key.extend_from_slice(&record.sequence.to_be_bytes());
    key.extend_from_slice(primary);
    key
}

fn put_pin_index(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_key: &[u8],
    primary: &[u8],
    record: &PinnedMessageRecord,
) -> Result<(), StoreError> {
    store.put(
        txn,
        "pinned_chat_messages_by_chat_time",
        &pin_order_key(chat_key, primary, record),
        primary,
    )
}

fn remove_pin_index(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_key: &[u8],
    primary: &[u8],
    record: &PinnedMessageRecord,
) -> Result<(), StoreError> {
    store.delete(
        txn,
        "pinned_chat_messages_by_chat_time",
        &pin_order_key(chat_key, primary, record),
    )?;
    Ok(())
}

fn remove_pin(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_key: &[u8],
    primary: &[u8],
) -> Result<bool, StoreError> {
    let Some(encoded) = store.get_for_update(txn, "pinned_chat_messages", primary)? else {
        return Ok(false);
    };
    let record: PinnedMessageRecord = decode_record(encoded)?;
    remove_pin_index(txn, store, chat_key, primary, &record)?;
    let deleted = store.delete(txn, "pinned_chat_messages", primary)?;
    store.delete(txn, "identity_keys", primary)?;
    Ok(deleted)
}

fn delete_pins_for_chat(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_key: &[u8],
) -> Result<bool, StoreError> {
    let Some(end) = prefix_successor(chat_key) else {
        return Ok(false);
    };
    let mut changed = false;
    loop {
        let rows = store.range_for_update(
            txn,
            "pinned_chat_messages_by_chat_time",
            chat_key,
            &end,
            MESSAGE_SCAN_PAGE_SIZE,
        )?;
        if rows.is_empty() {
            break;
        }
        for (_, primary) in &rows {
            changed |= remove_pin(txn, store, chat_key, primary)?;
        }
    }
    Ok(changed)
}

pub(super) fn delete_chat_records_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
) -> Result<bool, StoreError> {
    let Some(chat_key) = identity_key_in_write(txn, store, "chat", chat_id.as_bytes(), false)?
    else {
        return Ok(false);
    };
    let mut changed = false;
    let history_key = identity_key_in_write(
        txn,
        store,
        "channel_history",
        &channel_history_identity(chat_id),
        false,
    )?;
    if history_key.is_some() {
        changed |=
            super::teams::delete_channel_post_metadata_for_history_in_write(txn, store, chat_id)?;
    }
    let Some(message_end) = prefix_successor(&chat_key) else {
        return Ok(false);
    };
    loop {
        let rows = store.range_for_update(
            txn,
            "messages_by_chat_timestamp",
            &chat_key,
            &message_end,
            MESSAGE_SCAN_PAGE_SIZE,
        )?;
        if rows.is_empty() {
            break;
        }
        for (_, primary) in &rows {
            changed |= delete_message_in_write(txn, store, primary)?;
        }
    }

    if let Some(page_end) = prefix_successor(&chat_key) {
        loop {
            let pages = store.range_for_update(
                txn,
                "message_cache_pages_by_chat_kind",
                &chat_key,
                &page_end,
                MESSAGE_SCAN_PAGE_SIZE,
            )?;
            if pages.is_empty() {
                break;
            }
            for (_, primary) in &pages {
                changed |= delete_message_cache_page(txn, store, primary)?;
            }
        }
    }

    changed |= store.delete(txn, "message_counts", &chat_key)?;
    changed |= delete_pins_for_chat(txn, store, &chat_key)?;
    changed |= store.delete(txn, "offline_history_pins", &chat_key)?;
    changed |= store.delete(txn, "conversation_sync", &chat_key)?;

    if let Some(end) = prefix_successor(&chat_key) {
        loop {
            let outbox = store.range_for_update(
                txn,
                "outgoing_outbox_by_chat",
                &chat_key,
                &end,
                MESSAGE_SCAN_PAGE_SIZE,
            )?;
            if outbox.is_empty() {
                break;
            }
            for (_, primary) in &outbox {
                if let Some(encoded) =
                    store.get_for_update(txn, "outgoing_message_outbox", primary)?
                {
                    let record: OutgoingMessageRecord = decode_record(encoded)?;
                    changed |= delete_outgoing_message_in_write(
                        txn,
                        store,
                        &record.chat_id,
                        &record.local_message_id,
                    )?;
                }
            }
        }
        loop {
            let inbox = store.range_for_update(
                txn,
                "realtime_inbox_by_chat_retry",
                &chat_key,
                &end,
                MESSAGE_SCAN_PAGE_SIZE,
            )?;
            if inbox.is_empty() {
                break;
            }
            for (_, primary) in &inbox {
                if let Some(encoded) =
                    store.get_for_update(txn, "realtime_message_inbox", primary)?
                {
                    let record: RealtimeInboxRecord = decode_record(encoded)?;
                    remove_realtime_indexes(txn, store, &chat_key, primary, &record)?;
                    store.delete(txn, "realtime_message_inbox", primary)?;
                    store.delete(txn, "identity_keys", primary)?;
                    changed = true;
                }
            }
        }
    }

    if let Some(history_key) = history_key {
        if let Some(end) = prefix_successor(&history_key) {
            loop {
                let replies = store.range_for_update(
                    txn,
                    "channel_replies_by_thread_time",
                    &history_key,
                    &end,
                    MESSAGE_SCAN_PAGE_SIZE,
                )?;
                if replies.is_empty() {
                    break;
                }
                for (index, primary) in &replies {
                    if let Some(encoded) = store.get_for_update(txn, "channel_replies", primary)? {
                        let record: ChannelReplyRecord = decode_record(encoded)?;
                        let parent_id = record.reply.parent_message_id.clone();
                        let reply = normalize_channel_reply_ids(record.reply, chat_id, &parent_id);
                        let reply_chat_id = media_message_chat_id_for_reply(chat_id, &parent_id);
                        delete_media_dirty_in_write(txn, store, &reply_chat_id, &reply.id)?;
                        delete_media_refs_for_message_in_write(
                            txn,
                            store,
                            &reply_chat_id,
                            &reply.id,
                        )?;
                    }
                    store.delete(txn, "channel_replies", primary)?;
                    store.delete(txn, "channel_replies_by_thread_time", index)?;
                    store.delete(txn, "identity_keys", primary)?;
                    changed = true;
                }
            }
            loop {
                let sync = store.range_for_update(
                    txn,
                    "channel_thread_sync",
                    &history_key,
                    &end,
                    MESSAGE_SCAN_PAGE_SIZE,
                )?;
                if sync.is_empty() {
                    break;
                }
                for (key, _) in &sync {
                    store.delete(txn, "channel_thread_sync", key)?;
                    changed = true;
                }
            }
            store.delete(txn, "identity_keys", &history_key)?;
        }
    }
    Ok(changed)
}

fn channel_history_identity(history_id: &str) -> Vec<u8> {
    let mut key = b"channel_post".to_vec();
    push_string_component(&mut key, history_id);
    key
}

fn channel_thread_keys_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    history_id: &str,
    parent_message_id: &str,
    create: bool,
) -> Result<Option<(Vec<u8>, Vec<u8>)>, StoreError> {
    let Some(history_key) = identity_key_in_write(
        txn,
        store,
        "channel_history",
        &channel_history_identity(history_id),
        create,
    )?
    else {
        return Ok(None);
    };
    let Some(parent_key) =
        message_primary_key_write(txn, store, history_id, parent_message_id, create)?
    else {
        return Ok(None);
    };
    Ok(Some((history_key, parent_key)))
}

fn channel_thread_keys_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    history_id: &str,
    parent_message_id: &str,
) -> Result<Option<(Vec<u8>, Vec<u8>)>, StoreError> {
    let Some(history_key) = identity_key_in_read(
        txn,
        store,
        "channel_history",
        &channel_history_identity(history_id),
    )?
    else {
        return Ok(None);
    };
    let Some(parent_key) = message_primary_key_read(txn, store, history_id, parent_message_id)?
    else {
        return Ok(None);
    };
    Ok(Some((history_key, parent_key)))
}

fn channel_thread_prefix(history_key: &[u8], parent_key: &[u8]) -> Vec<u8> {
    let mut prefix = Vec::with_capacity(history_key.len() + parent_key.len());
    prefix.extend_from_slice(history_key);
    prefix.extend_from_slice(parent_key);
    prefix
}

fn channel_thread_sync_key(history_key: &[u8], parent_key: &[u8]) -> Vec<u8> {
    channel_thread_prefix(history_key, parent_key)
}

fn channel_reply_primary_identity(
    history_id: &str,
    parent_message_id: &str,
    reply_id: &str,
) -> Vec<u8> {
    let mut key =
        Vec::with_capacity(history_id.len() + parent_message_id.len() + reply_id.len() + 6);
    push_string_component(&mut key, history_id);
    push_string_component(&mut key, parent_message_id);
    push_string_component(&mut key, reply_id);
    key
}

fn channel_reply_cursor_key(
    history_key: &[u8],
    parent_key: &[u8],
    created_at: &str,
    reply_id: &str,
) -> Vec<u8> {
    let mut key = channel_thread_prefix(history_key, parent_key);
    key.extend_from_slice(&descending_i64(timestamp_sort_value(created_at)));
    push_descending_string_component(&mut key, reply_id);
    key
}

fn channel_reply_index_key(history_key: &[u8], parent_key: &[u8], reply: &ChannelReply) -> Vec<u8> {
    let mut key = channel_thread_prefix(history_key, parent_key);
    key.extend_from_slice(&descending_i64(timestamp_sort_value(&reply.created_at)));
    push_descending_string_component(&mut key, &reply.id);
    key
}

fn normalize_channel_reply_ids(
    mut reply: ChannelReply,
    history_id: &str,
    parent_message_id: &str,
) -> ChannelReply {
    let mut parts = history_id
        .strip_prefix("channel:")
        .unwrap_or_default()
        .splitn(2, ':');
    reply.team_id = parts.next().unwrap_or_default().to_owned();
    reply.channel_id = parts.next().unwrap_or_default().to_owned();
    reply.parent_message_id = parent_message_id.to_owned();
    reply
}

fn remove_channel_reply_index(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    history_id: &str,
    parent_message_id: &str,
    primary: &[u8],
    reply: &ChannelReply,
) -> Result<(), StoreError> {
    let Some((history_key, parent_key)) =
        channel_thread_keys_write(txn, store, history_id, parent_message_id, false)?
    else {
        return Ok(());
    };
    store.delete(
        txn,
        "channel_replies_by_thread_time",
        &channel_reply_index_key(&history_key, &parent_key, reply),
    )?;
    let _ = primary;
    Ok(())
}

fn put_channel_reply_index(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    history_id: &str,
    parent_message_id: &str,
    primary: &[u8],
    reply: &ChannelReply,
) -> Result<(), StoreError> {
    let Some((history_key, parent_key)) =
        channel_thread_keys_write(txn, store, history_id, parent_message_id, false)?
    else {
        return Err(StoreError::WriterClosed);
    };
    store.put(
        txn,
        "channel_replies_by_thread_time",
        &channel_reply_index_key(&history_key, &parent_key, reply),
        primary,
    )?;
    Ok(())
}

fn read_channel_replies(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    history_id: &str,
    parent_message_id: &str,
    limit: usize,
    after: Option<Vec<u8>>,
) -> Result<Vec<ChannelReply>, StoreError> {
    let Some((history_key, parent_key)) =
        channel_thread_keys_read(txn, store, history_id, parent_message_id)?
    else {
        return Ok(Vec::new());
    };
    let prefix = channel_thread_prefix(&history_key, &parent_key);
    let Some(end) = prefix_successor(&prefix) else {
        return Ok(Vec::new());
    };
    let mut cursor = after;
    let mut replies = Vec::with_capacity(limit.min(101));
    while replies.len() < limit {
        let batch = match cursor.as_deref() {
            Some(after) => store.range_after(
                txn,
                "channel_replies_by_thread_time",
                after,
                &end,
                MESSAGE_SCAN_PAGE_SIZE,
            )?,
            None => store.range(
                txn,
                "channel_replies_by_thread_time",
                &prefix,
                &end,
                MESSAGE_SCAN_PAGE_SIZE,
            )?,
        };
        if batch.is_empty() {
            break;
        }
        cursor = batch.last().map(|(key, _)| key.clone());
        for (_, primary) in &batch {
            let Some(encoded) = store.get(txn, "channel_replies", primary)? else {
                continue;
            };
            let record: ChannelReplyRecord = decode_record(encoded)?;
            replies.push(normalize_channel_reply_ids(
                record.reply,
                history_id,
                parent_message_id,
            ));
            if replies.len() == limit {
                break;
            }
        }
        if batch.len() < MESSAGE_SCAN_PAGE_SIZE {
            break;
        }
    }
    Ok(replies)
}

fn channel_thread_sync_in_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    history_id: &str,
    parent_message_id: &str,
) -> Result<Option<ChannelThreadSyncRecord>, StoreError> {
    let Some((history_key, parent_key)) =
        channel_thread_keys_read(txn, store, history_id, parent_message_id)?
    else {
        return Ok(None);
    };
    store
        .get(
            txn,
            "channel_thread_sync",
            &channel_thread_sync_key(&history_key, &parent_key),
        )?
        .map(decode_record::<ChannelThreadSyncRecord>)
        .transpose()
}

fn channel_thread_next_link_in_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    history_id: &str,
    parent_message_id: &str,
) -> Result<Option<String>, StoreError> {
    Ok(
        channel_thread_sync_in_read(txn, store, history_id, parent_message_id)?
            .and_then(|sync| sync.older_next_link),
    )
}

fn outbox_primary_key_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
    local_message_id: &str,
    create: bool,
) -> Result<Option<Vec<u8>>, StoreError> {
    let Some(chat_key) = identity_key_in_write(txn, store, "chat", chat_id.as_bytes(), create)?
    else {
        return Ok(None);
    };
    let message_key = identity_key_in_write(
        txn,
        store,
        "outgoing_local_message",
        local_message_id.as_bytes(),
        create,
    )?;
    let Some(message_key) = message_key else {
        return Ok(None);
    };
    let mut key = chat_key;
    key.extend_from_slice(&message_key);
    Ok(Some(key))
}

fn outbox_state_index_key(
    record: &OutgoingMessageRecord,
    primary: &[u8],
) -> Result<Vec<u8>, StoreError> {
    let component_len = |value: &str| {
        let escaped_nuls = value.as_bytes().iter().filter(|byte| **byte == 0).count();
        value.len().checked_add(escaped_nuls)?.checked_add(2)
    };
    let key_len = component_len(&record.state)
        .and_then(|len| len.checked_add(component_len(&record.created_at)?))
        .and_then(|len| len.checked_add(component_len(&record.local_message_id)?))
        .and_then(|len| len.checked_add(primary.len()));
    if !matches!(key_len, Some(len) if len <= 480) {
        return Err(rejected(
            "outgoing_outbox_index_key_too_large",
            "A chave ordenada da mensagem de saída excede o limite do armazenamento local.",
        ));
    }
    let mut key = Vec::with_capacity(key_len.expect("key length was checked"));
    push_string_component(&mut key, &record.state);
    // SQLite orders the original TEXT timestamp, then the local id. Preserve
    // that exact lexical order instead of collapsing timestamps to millis or
    // using a hashed identity as the tie-breaker.
    push_string_component(&mut key, &record.created_at);
    push_string_component(&mut key, &record.local_message_id);
    key.extend_from_slice(primary);
    Ok(key)
}

fn outbox_chat_index_key(chat_id: &str, primary: &[u8], chat_key: &[u8]) -> Vec<u8> {
    let _ = chat_id;
    let mut key = Vec::with_capacity(chat_key.len() + primary.len());
    key.extend_from_slice(chat_key);
    key.extend_from_slice(primary);
    key
}

fn put_outbox_state_index(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    primary: &[u8],
    record: &OutgoingMessageRecord,
) -> Result<(), StoreError> {
    // The variable-length text components are preflighted against the 480
    // byte portability limit before this key is allocated.
    let state_time_key = outbox_state_index_key(record, primary)?;
    store.put(
        txn,
        "outgoing_outbox_by_state_time",
        &state_time_key,
        primary,
    )?;
    let chat_key = identity_key_in_write(txn, store, "chat", record.chat_id.as_bytes(), true)?
        .ok_or(StoreError::WriterClosed)?;
    store.put(
        txn,
        "outgoing_outbox_by_chat",
        &outbox_chat_index_key(&record.chat_id, primary, &chat_key),
        primary,
    )?;
    let local_message_key = identity_key_in_write(
        txn,
        store,
        "outgoing_local_message",
        record.local_message_id.as_bytes(),
        true,
    )?
    .ok_or(StoreError::WriterClosed)?;
    let mut local_key = local_message_key;
    local_key.extend_from_slice(primary);
    store.put(txn, "outgoing_outbox_by_local_message", &local_key, primary)?;
    Ok(())
}

fn remove_outbox_state_index(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    primary: &[u8],
    record: &OutgoingMessageRecord,
) -> Result<(), StoreError> {
    store.delete(
        txn,
        "outgoing_outbox_by_state_time",
        &outbox_state_index_key(record, primary)?,
    )?;
    if let Some(chat_key) =
        identity_key_in_write(txn, store, "chat", record.chat_id.as_bytes(), false)?
    {
        store.delete(
            txn,
            "outgoing_outbox_by_chat",
            &outbox_chat_index_key(&record.chat_id, primary, &chat_key),
        )?;
    }
    if let Some(local_message_key) = identity_key_in_write(
        txn,
        store,
        "outgoing_local_message",
        record.local_message_id.as_bytes(),
        false,
    )? {
        let mut local_key = local_message_key;
        local_key.extend_from_slice(primary);
        store.delete(txn, "outgoing_outbox_by_local_message", &local_key)?;
    }
    Ok(())
}

fn delete_outgoing_message_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_id: &str,
    local_message_id: &str,
) -> Result<bool, StoreError> {
    let Some(primary) = outbox_primary_key_write(txn, store, chat_id, local_message_id, false)?
    else {
        return Ok(false);
    };
    let Some(encoded) = store.get_for_update(txn, "outgoing_message_outbox", &primary)? else {
        return Ok(false);
    };
    let record: OutgoingMessageRecord = decode_record(encoded)?;
    remove_outbox_state_index(txn, store, &primary, &record)?;
    store.delete(txn, "outgoing_message_outbox", &primary)?;
    if let Some(local_message_key) = identity_key_in_write(
        txn,
        store,
        "outgoing_local_message",
        record.local_message_id.as_bytes(),
        false,
    )? {
        if let Some(end) = prefix_successor(&local_message_key)
            && store
                .range_for_update(
                    txn,
                    "outgoing_outbox_by_local_message",
                    &local_message_key,
                    &end,
                    1,
                )?
                .is_empty()
        {
            store.delete(txn, "identity_keys", &local_message_key)?;
        }
    }
    let bytes = metadata_in_write(txn, store, OUTBOX_SIZE_METADATA_KEY)?
        .and_then(|value| value.parse::<i64>().ok())
        .unwrap_or_default()
        .saturating_sub(record.payload_json.len().min(i64::MAX as usize) as i64)
        .max(0);
    set_metadata(txn, store, OUTBOX_SIZE_METADATA_KEY, &bytes.to_string())?;
    Ok(true)
}

fn realtime_identity(
    chat_id: &str,
    message_id: Option<&str>,
    kind: &str,
    received_at: u64,
) -> Vec<u8> {
    let mut key =
        Vec::with_capacity(chat_id.len() + kind.len() + message_id.map_or(0, str::len) + 20);
    push_string_component(&mut key, chat_id);
    push_string_component(&mut key, message_id.unwrap_or_default());
    push_string_component(&mut key, kind);
    key.extend_from_slice(&sortable_i64(received_at.min(i64::MAX as u64) as i64));
    key
}

fn realtime_global_order_key(record: &RealtimeInboxRecord, primary: &[u8]) -> Vec<u8> {
    let mut key = Vec::with_capacity(16 + primary.len());
    key.extend_from_slice(&sortable_i64(record.next_retry_at));
    key.extend_from_slice(&sortable_i64(record.received_at.min(i64::MAX as u64) as i64));
    key.extend_from_slice(&record.sequence.to_be_bytes());
    key.extend_from_slice(primary);
    key
}

fn realtime_chat_order_key(
    chat_key: &[u8],
    record: &RealtimeInboxRecord,
    primary: &[u8],
) -> Vec<u8> {
    let mut key = Vec::with_capacity(chat_key.len() + 16 + primary.len());
    key.extend_from_slice(chat_key);
    key.extend_from_slice(&sortable_i64(record.next_retry_at));
    key.extend_from_slice(&sortable_i64(record.received_at.min(i64::MAX as u64) as i64));
    key.extend_from_slice(&record.sequence.to_be_bytes());
    key.extend_from_slice(primary);
    key
}

fn put_realtime_indexes(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_key: &[u8],
    primary: &[u8],
    record: &RealtimeInboxRecord,
) -> Result<(), StoreError> {
    store.put(
        txn,
        "realtime_inbox_by_retry_time",
        &realtime_global_order_key(record, primary),
        primary,
    )?;
    store.put(
        txn,
        "realtime_inbox_by_chat_retry",
        &realtime_chat_order_key(chat_key, record, primary),
        primary,
    )?;
    Ok(())
}

fn remove_realtime_indexes(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    chat_key: &[u8],
    primary: &[u8],
    record: &RealtimeInboxRecord,
) -> Result<(), StoreError> {
    store.delete(
        txn,
        "realtime_inbox_by_retry_time",
        &realtime_global_order_key(record, primary),
    )?;
    store.delete(
        txn,
        "realtime_inbox_by_chat_retry",
        &realtime_chat_order_key(chat_key, record, primary),
    )?;
    Ok(())
}

fn collect_due_realtime_rows(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    index_name: &'static str,
    start: &[u8],
    end: &[u8],
    replay_started_at: i64,
    limit: usize,
    excluded: &HashSet<Vec<u8>>,
) -> Result<Vec<PendingRealtimeRow>, StoreError> {
    let limit = limit.max(1);
    let mut result: Vec<PendingRealtimeRow> = Vec::with_capacity(limit);
    let mut cursor: Option<Vec<u8>> = None;
    loop {
        let batch = match cursor.as_deref() {
            Some(after) => {
                store.range_after(txn, index_name, after, end, MESSAGE_SCAN_PAGE_SIZE)?
            }
            None => store.range(txn, index_name, start, end, MESSAGE_SCAN_PAGE_SIZE)?,
        };
        if batch.is_empty() {
            break;
        }
        cursor = batch.last().map(|(key, _)| key.clone());
        for (_, primary) in &batch {
            if excluded.contains(primary) {
                continue;
            }
            let Some(encoded) = store.get(txn, "realtime_message_inbox", primary)? else {
                continue;
            };
            let record: RealtimeInboxRecord = decode_record(encoded)?;
            if record.next_retry_at > replay_started_at
                || record.received_at > replay_started_at as u64
            {
                continue;
            }
            let candidate = PendingRealtimeRow {
                primary: primary.clone(),
                sequence: record.sequence,
                invalidation: RealtimeMessageInvalidation {
                    chat_id: record.chat_id,
                    message_id: record.message_id,
                    kind: record.kind,
                    received_at: record.received_at,
                    inline_resource: record
                        .inline_resource
                        .and_then(|value| serde_json::to_string(&value).ok()),
                },
            };
            let position = result.partition_point(|existing| {
                existing
                    .invalidation
                    .received_at
                    .cmp(&candidate.invalidation.received_at)
                    .then_with(|| existing.sequence.cmp(&candidate.sequence))
                    .then_with(|| existing.primary.cmp(&candidate.primary))
                    .is_le()
            });
            if position < limit {
                result.insert(position, candidate);
                if result.len() > limit {
                    result.pop();
                }
            }
        }
        if batch.len() < MESSAGE_SCAN_PAGE_SIZE {
            break;
        }
    }
    Ok(result)
}

fn notification_receipt_order_key(record: &NotificationReceiptRecord, primary: &[u8]) -> Vec<u8> {
    let mut key = Vec::with_capacity(16 + primary.len());
    key.extend_from_slice(&sortable_i64(record.claimed_at));
    key.extend_from_slice(&record.sequence.to_be_bytes());
    key.extend_from_slice(primary);
    key
}

fn prune_notification_receipts_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
) -> Result<(), StoreError> {
    let all = store.range_for_update(
        txn,
        "notification_receipts_by_claimed",
        &[],
        &[u8::MAX; 480],
        10_000,
    )?;
    let excess = all.len().saturating_sub(2_000);
    for (index, primary) in all.iter().take(excess) {
        store.delete(txn, "notification_receipts", primary)?;
        store.delete(txn, "notification_receipts_by_claimed", index)?;
        store.delete(txn, "identity_keys", primary)?;
    }
    Ok(())
}

fn next_sequence(
    txn: &WriteTransaction<'_>,
    store: &LocalStore,
    metadata_key: &str,
) -> Result<u64, StoreError> {
    Ok(metadata_in_write(txn, store, metadata_key)?
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or_default())
}

fn set_sequence(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    metadata_key: &str,
    sequence: u64,
) -> Result<(), StoreError> {
    set_metadata(txn, store, metadata_key, &sequence.to_string())
}

fn set_metadata(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    key: &str,
    value: &str,
) -> Result<(), StoreError> {
    store.put(txn, "metadata", key.as_bytes(), &encode_record(&value)?)
}

fn scan_read_database(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    database: &'static str,
    mut visit: impl FnMut(&[u8], &[u8]) -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    let end = [u8::MAX; 480];
    let page_size = match database {
        // These records can contain multi-megabyte bodies, payloads, or media.
        // Keep the validation working set bounded independently of record size.
        "messages"
        | "channel_replies"
        | "media_blobs"
        | "outgoing_message_outbox"
        | "realtime_message_inbox" => 1,
        _ => 256,
    };
    let mut after: Option<Vec<u8>> = None;
    loop {
        let rows = match after.as_deref() {
            Some(key) => store.range_after(txn, database, key, &end, page_size)?,
            None => store.range(txn, database, &[], &end, page_size)?,
        };
        if rows.is_empty() {
            break;
        }
        after = rows.last().map(|(key, _)| key.clone());
        for (key, value) in &rows {
            visit(key, value)?;
        }
        if rows.len() < page_size {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_message(chat_id: &str, id: &str, created_at: &str, body: &str) -> Message {
        Message {
            id: id.to_owned(),
            chat_id: chat_id.to_owned(),
            sender_id: Some("8:orgid:member".to_owned()),
            sender_name: "Pessoa".to_owned(),
            body: body.to_owned(),
            created_at: created_at.to_owned(),
            is_mine: false,
            delivery_state: "sent".to_owned(),
            read_receipt_state: None,
            is_important: false,
            is_urgent: false,
            reactions: Vec::new(),
            content: Default::default(),
            modified_at: None,
        }
    }

    #[tokio::test]
    async fn cache_maintenance_evicts_expired_history_in_bounded_batches() {
        let path = std::env::temp_dir().join(format!(
            "superior-history-maintenance-{}.rocksdb",
            uuid::Uuid::new_v4()
        ));
        let database = RocksDatabase::open(&path).await.expect("test store");
        let chat_id = "expired-history".to_owned();
        let messages = (0..300)
            .map(|index| {
                fixture_message(
                    &chat_id,
                    &format!("{index:06}"),
                    "2020-01-01T00:00:00.000Z",
                    "expired cache payload",
                )
            })
            .collect::<Vec<_>>();
        database
            .save_older_chat_message_page(
                chat_id.clone(),
                "expired-page".to_owned(),
                messages,
                Some("next-page".to_owned()),
            )
            .await
            .expect("seed an expired cache page");

        let remaining = || async {
            let mut cursor_created_at = "2021-01-01T00:00:00.000Z".to_owned();
            let mut cursor_id = "zzzzzz".to_owned();
            let mut count = 0usize;
            loop {
                let page = database
                    .messages_before_for_projection(
                        chat_id.clone(),
                        cursor_created_at.clone(),
                        cursor_id.clone(),
                        100,
                    )
                    .await
                    .expect("read the remaining local rows");
                if page.items.is_empty() {
                    break;
                }
                count += page.items.len();
                let oldest = page.items.first().expect("nonempty page");
                cursor_created_at = oldest.created_at.clone();
                cursor_id = oldest.id.clone();
            }
            count
        };

        let mut previous: usize = 300;
        let mut batches = 0;
        loop {
            let evicted_pages = database.maintain_message_cache().await.unwrap();
            if evicted_pages == 0 {
                break;
            }
            let current = remaining().await;
            let removed = previous.saturating_sub(current);
            assert!(removed > 0 && removed <= MESSAGE_CACHE_AGE_EVICTION_BATCH_SIZE);
            previous = current;
            batches += 1;
        }
        assert_eq!(previous, 0);
        assert_eq!(
            batches,
            300_usize.div_ceil(MESSAGE_CACHE_AGE_EVICTION_BATCH_SIZE)
        );
        assert_eq!(database.maintain_message_cache().await.unwrap(), 0);

        drop(database);
        std::fs::remove_dir_all(path).expect("remove test store");
    }

    #[tokio::test]
    async fn cursor_pages_ten_thousand_local_messages_with_timestamp_ties() {
        let path = std::env::temp_dir().join(format!(
            "superior-history-pagination-{}.rocksdb",
            uuid::Uuid::new_v4()
        ));
        let database = RocksDatabase::open(&path).await.expect("test store");
        for batch in 0..100 {
            database
                .write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                    super::super::conversations::ensure_conversation_parent_in_write(
                        txn, store, "history",
                    )?;
                    for index in batch * 100..(batch + 1) * 100 {
                        let row = fixture_message(
                            "history",
                            &format!("{index:06}"),
                            "2026-12-16T10:00:00.000Z",
                            "bounded fixture",
                        );
                        insert_message_in_write(txn, store, &row)?;
                    }
                    Ok(((), true))
                })
                .await
                .expect("seed history");
        }
        let mut cursor = "999999".to_owned();
        let mut ids = std::collections::HashSet::new();
        let mut timings = Vec::new();
        let mut projection_timings = Vec::new();
        loop {
            let start = std::time::Instant::now();
            let page = database
                .messages_before(
                    "history".into(),
                    "2026-12-16T10:00:00.000Z".into(),
                    cursor.clone(),
                    40,
                )
                .await
                .expect("page");
            timings.push(start.elapsed().as_micros());
            let start = std::time::Instant::now();
            let projection = database
                .messages_before_for_projection(
                    "history".into(),
                    "2026-12-16T10:00:00.000Z".into(),
                    cursor.clone(),
                    40,
                )
                .await
                .expect("projection page");
            projection_timings.push(start.elapsed().as_micros());
            assert_eq!(
                projection.items.iter().map(|m| &m.id).collect::<Vec<_>>(),
                page.items.iter().map(|m| &m.id).collect::<Vec<_>>()
            );
            assert!(page.items.len() <= 40);
            if page.items.is_empty() {
                break;
            }
            assert!(page.items.windows(2).all(|pair| pair[0].id < pair[1].id));
            cursor = page.items[0].id.clone();
            for row in page.items {
                assert!(ids.insert(row.id), "duplicate across cursor pages");
            }
        }
        assert_eq!(ids.len(), 10_000);
        timings.sort_unstable();
        eprintln!(
            "history local 10000 rows, page=40: p50={}us p95={}us p99={}us max={}us",
            timings[timings.len() / 2],
            timings[timings.len() * 95 / 100],
            timings[timings.len() * 99 / 100],
            timings.last().unwrap()
        );
        projection_timings.sort_unstable();
        let t = &projection_timings;
        eprintln!(
            "history read-only 10000 rows, page=40: p50={}us p95={}us p99={}us max={}us",
            t[t.len() / 2],
            t[t.len() * 95 / 100],
            t[t.len() * 99 / 100],
            t.last().unwrap()
        );
        drop(database);
        std::fs::remove_dir_all(path).expect("remove test store");
    }

    #[tokio::test]
    async fn interrupted_stage_chunk_has_membership_for_recovery() {
        let path = std::env::temp_dir().join(format!(
            "superior-rocks-stage-chunk-recovery-{}.rocksdb",
            uuid::Uuid::new_v4()
        ));
        let chat_id = "stage-chunk-recovery-chat".to_owned();
        let request_cursor = "cursor-before-interrupted-page".to_owned();
        let message = fixture_message(
            &chat_id,
            "committed-stage-row",
            "2026-12-16T10:00:00.000Z",
            "one committed chunk",
        );
        let stage_key = format!("staging:{}", uuid::Uuid::new_v4());
        let stage_chat_id = chat_id.clone();
        let stage_request_cursor = request_cursor.clone();
        let stage_message = message.clone();
        let database = RocksDatabase::open(&path).await.expect("open test store");
        database
            .write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                super::super::conversations::ensure_conversation_parent_in_write(
                    txn,
                    store,
                    &stage_chat_id,
                )?;
                let primary =
                    cache_page_primary_key_write(txn, store, &stage_chat_id, &stage_key, true)?
                        .ok_or(StoreError::WriterClosed)?;
                let page = MessageCachePageRecord {
                    chat_id: stage_chat_id.clone(),
                    page_key: stage_key.clone(),
                    page_kind: "staging:history".to_owned(),
                    request_cursor: Some(stage_request_cursor.clone()),
                    next_cursor: Some("cursor-after-interrupted-page".to_owned()),
                    min_created_at: Some(stage_message.created_at.clone()),
                    min_message_id: Some(stage_message.id.clone()),
                    max_created_at: Some(stage_message.created_at.clone()),
                    max_message_id: Some(stage_message.id.clone()),
                    message_count: 1,
                    estimated_bytes: 0,
                    last_accessed_at: Utc::now().timestamp_millis(),
                    is_evicted: true,
                };
                update_message_cache_page(txn, store, &primary, page)?;
                insert_message_in_write(txn, store, &stage_message)?;
                let message_primary = message_primary_key_write(
                    txn,
                    store,
                    &stage_chat_id,
                    &stage_message.id,
                    false,
                )?
                .ok_or(StoreError::WriterClosed)?;
                put_message_page_membership(txn, store, &primary, &message_primary)?;
                Ok(((), true))
            })
            .await
            .expect("commit one recoverable stage chunk");
        drop(database);

        let reopened = RocksDatabase::open(&path)
            .await
            .expect("reopen should adopt the committed stage chunk");
        let read_chat_id = chat_id.clone();
        let read_cursor = request_cursor.clone();
        let (page, ids) = reopened
            .read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
                let page_key = cache_page_key("history", Some(&read_cursor));
                let identity = cache_page_identity(&read_chat_id, &page_key);
                let Some(primary) =
                    identity_key_in_read(txn, store, "message_cache_page", &identity)?
                else {
                    return Ok((None, Vec::new()));
                };
                let page = store
                    .get(txn, "message_cache_pages", &primary)?
                    .map(decode_record::<MessageCachePageRecord>)
                    .transpose()?;
                let end = prefix_successor(&primary).ok_or(StoreError::InvalidKey)?;
                let members = store.range(
                    txn,
                    "message_cache_page_items",
                    &primary,
                    &end,
                    MESSAGE_PAGE_STAGE_ROWS,
                )?;
                let mut ids = Vec::with_capacity(members.len());
                for (_, message_primary) in members {
                    if let Some(encoded) = store.get(txn, "messages", &message_primary)? {
                        ids.push(decode_record::<StoredMessageRecord>(encoded)?.message.id);
                    }
                }
                Ok((page, ids))
            })
            .await
            .expect("read recovered stage chunk");
        let page = page.expect("recovered page has an owner");
        assert_eq!(ids, vec![message.id]);
        assert_eq!(page.page_kind, "history");
        assert_eq!(page.next_cursor, None);
        assert_eq!(page.message_count, 1);
        assert!(page.is_evicted);
        drop(reopened);
        let _ = std::fs::remove_dir_all(path);
    }

    #[tokio::test]
    async fn abandoned_stage_reopens_as_partial_page_and_refetch_replaces_it() {
        let path = std::env::temp_dir().join(format!(
            "superior-rocks-stage-recovery-{}.rocksdb",
            uuid::Uuid::new_v4()
        ));
        let chat_id = "stage-recovery-chat".to_owned();
        let request_cursor = "graph-cursor-before-page".to_owned();
        let next_cursor = "graph-cursor-after-page".to_owned();
        let messages = vec![
            fixture_message(
                &chat_id,
                "staged-1",
                "2026-12-16T10:00:00.000Z",
                "partial one",
            ),
            fixture_message(
                &chat_id,
                "staged-2",
                "2026-12-16T10:01:00.000Z",
                "partial two",
            ),
        ];
        let expected_bytes = messages
            .iter()
            .map(cached_message_payload_bytes)
            .sum::<u64>();
        let database = RocksDatabase::open(&path).await.expect("open test store");
        database
            .save_older_next_link(chat_id.clone(), Some(request_cursor.clone()))
            .await
            .expect("save the current Graph cursor");
        let stage = database
            .prepare_staged_message_page(
                chat_id.clone(),
                "history".to_owned(),
                Some(request_cursor.clone()),
                Some(next_cursor),
                messages.clone(),
            )
            .await
            .expect("write staged messages and memberships");
        let visible_before_publication = database
            .latest_messages(chat_id.clone(), 10)
            .await
            .expect("read staged rows before page publication");
        assert_eq!(visible_before_publication.items.len(), 2);
        assert_eq!(
            database
                .get_older_next_link(chat_id.clone())
                .await
                .expect("read unchanged Graph cursor")
                .as_deref(),
            Some(request_cursor.as_str())
        );
        drop(database);

        let reopened = RocksDatabase::open(&path)
            .await
            .expect("open should recover abandoned page stage");
        let chat_id_for_read = chat_id.clone();
        let request_cursor_for_read = request_cursor.clone();
        let stage_primary = stage.primary.clone();
        let recovered = reopened
            .read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
                let logical_key = cache_page_key("history", Some(&request_cursor_for_read));
                let identity = cache_page_identity(&chat_id_for_read, &logical_key);
                let primary = identity_key_in_read(txn, store, "message_cache_page", &identity)?;
                let Some(primary) = primary else {
                    return Ok((None, Vec::new(), true));
                };
                let page = store
                    .get(txn, "message_cache_pages", &primary)?
                    .map(decode_record::<MessageCachePageRecord>)
                    .transpose()?;
                let end = prefix_successor(&primary).ok_or(StoreError::InvalidKey)?;
                let members = store.range(
                    txn,
                    "message_cache_page_items",
                    &primary,
                    &end,
                    MESSAGE_PAGE_STAGE_ROWS,
                )?;
                let mut ids = Vec::with_capacity(members.len());
                for (_, message_primary) in &members {
                    if let Some(encoded) = store.get(txn, "messages", message_primary)? {
                        ids.push(decode_record::<StoredMessageRecord>(encoded)?.message.id);
                    }
                }
                let stage_removed = store
                    .get(txn, "message_cache_pages", &stage_primary)?
                    .is_none();
                Ok((page, ids, stage_removed))
            })
            .await
            .expect("read recovered partial page");
        let (page, mut owner_ids, stage_removed) = recovered;
        let page = page.expect("partial page has a stable logical owner");
        owner_ids.sort();
        assert_eq!(owner_ids, vec!["staged-1", "staged-2"]);
        assert_eq!(page.page_kind, "history");
        assert_eq!(
            page.request_cursor.as_deref(),
            Some(request_cursor.as_str())
        );
        assert_eq!(page.next_cursor, None);
        assert_eq!(page.message_count, 2);
        assert_eq!(page.estimated_bytes, expected_bytes);
        assert!(
            page.is_evicted,
            "partial page remains eligible for eviction"
        );
        assert!(stage_removed, "temporary staging manifest was removed");
        assert_eq!(
            reopened
                .get_older_next_link(chat_id.clone())
                .await
                .expect("read Graph cursor after recovery")
                .as_deref(),
            Some(request_cursor.as_str())
        );

        let replacement = fixture_message(
            &chat_id,
            "refetched",
            "2026-12-16T10:02:00.000Z",
            "replacement page",
        );
        reopened
            .save_older_chat_message_page(
                chat_id.clone(),
                request_cursor.clone(),
                vec![replacement],
                Some("graph-cursor-after-refetch".to_owned()),
            )
            .await
            .expect("refetch replaces the partial page");
        assert_eq!(
            reopened
                .get_older_next_link(chat_id.clone())
                .await
                .expect("read advanced cursor after successful refetch")
                .as_deref(),
            Some("graph-cursor-after-refetch")
        );
        let chat_id_for_read = chat_id.clone();
        let request_cursor_for_read = request_cursor.clone();
        let replaced = reopened
            .read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
                let logical_key = cache_page_key("history", Some(&request_cursor_for_read));
                let identity = cache_page_identity(&chat_id_for_read, &logical_key);
                let Some(primary) =
                    identity_key_in_read(txn, store, "message_cache_page", &identity)?
                else {
                    return Ok((None, Vec::new()));
                };
                let page = store
                    .get(txn, "message_cache_pages", &primary)?
                    .map(decode_record::<MessageCachePageRecord>)
                    .transpose()?;
                let end = prefix_successor(&primary).ok_or(StoreError::InvalidKey)?;
                let members = store.range(
                    txn,
                    "message_cache_page_items",
                    &primary,
                    &end,
                    MESSAGE_PAGE_STAGE_ROWS,
                )?;
                let mut ids = Vec::with_capacity(members.len());
                for (_, message_primary) in &members {
                    if let Some(encoded) = store.get(txn, "messages", message_primary)? {
                        ids.push(decode_record::<StoredMessageRecord>(encoded)?.message.id);
                    }
                }
                Ok((page, ids))
            })
            .await
            .expect("read replaced page");
        let (page, ids) = replaced;
        let page = page.expect("refetched page keeps its logical identity");
        assert_eq!(ids, vec!["refetched"]);
        assert_eq!(page.message_count, 1);
        assert_eq!(
            page.next_cursor.as_deref(),
            Some("graph-cursor-after-refetch")
        );
        assert!(!page.is_evicted);

        drop(reopened);
        let _ = std::fs::remove_dir_all(path);
    }
}
