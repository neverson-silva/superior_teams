//! RocksDB-backed local persistence adapter used by account repositories.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use chrono::Utc;
use sha2::{Digest, Sha256};
use superior_local_persistence::{
    LocalStore, ReadOperation, ReadTransaction, StoreError, WriteOperation, WriteTransaction,
    decode_record, descending_i64, encode_record, push_string_component, sortable_i64,
};
use tokio::runtime::Handle as RuntimeHandle;

use super::database::{
    CachedPresence, EvictedMessagePage, LocalStartupSnapshot, MESSAGE_CACHE_BUDGET_BYTES,
    OUTGOING_MESSAGE_PAYLOAD_LIMIT_BYTES, OUTGOING_OUTBOX_BUDGET_BYTES,
    RealtimeMessageInvalidation, RecentMessageCatchupCheckpoint, SafeOutgoingMessage,
    compare_message_times,
};
use crate::{domain::chat_section::ChatSection, errors::AppError};

const DRAFT_PAYLOAD_LIMIT_BYTES: usize = crate::domain::message_content::MAX_MESSAGE_CONTENT_BYTES;
const PRESENCE_STALE_AFTER_MS: i64 = 14 * 24 * 60 * 60 * 1000;
const PRESENCE_PRUNE_BATCH: usize = 1000;
const CHAT_SECTIONS_METADATA_KEY: &str = "chat_sections_snapshot";
const CURRENT_USER_METADATA_KEY: &str = "current_user_id";
const RICH_MEDIA_RECENT_EMOJI_KEY: &str = "rich_media_recent_emojis_v1";
const RICH_MEDIA_RECENT_EMOJI_LIMIT: usize = 48;
const RICH_MEDIA_RECENT_STICKER_KEY: &str = "rich_media_recent_stickers_v1";
const RICH_MEDIA_RECENT_STICKER_LIMIT: usize = 24;
const ACCOUNT_CLEAR_PROGRESS_KEY: &[u8] = b"account_clear_progress_v1";

#[derive(Clone, Copy, Debug, serde::Deserialize, serde::Serialize, PartialEq, Eq)]
enum AccountClearPhase {
    Databases,
    ProfileCards,
    CalendarCounts,
    MetadataKeys,
    IdentityKeys,
    AvatarFiles,
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
struct AccountClearProgress {
    account_id: Option<String>,
    phase: AccountClearPhase,
    remaining_databases: Vec<String>,
}
#[derive(Clone)]
pub(crate) struct RocksDatabase {
    store: LocalStore,
    runtime: RuntimeHandle,
    change_revision: tokio::sync::watch::Sender<u64>,
    change_batch: Arc<Mutex<ChangeBatchState>>,
}

#[derive(Default)]
struct ChangeBatchState {
    depth: usize,
    dirty: bool,
}

pub(crate) struct ChangeBatchGuard {
    state: Arc<Mutex<ChangeBatchState>>,
    change_revision: tokio::sync::watch::Sender<u64>,
}

impl Drop for ChangeBatchGuard {
    fn drop(&mut self) {
        let should_notify = {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.depth = state.depth.saturating_sub(1);
            if state.depth == 0 && state.dirty {
                state.dirty = false;
                true
            } else {
                false
            }
        };
        if should_notify {
            publish_revision(&self.change_revision);
        }
    }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct ComposerDraftRecord {
    chat_id: String,
    payload_json: String,
    updated_at_ms: i64,
}

impl RocksDatabase {
    /// `path` names the RocksDB directory. Other local database paths are ignored.
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn open(path: impl AsRef<Path>) -> Result<Self, AppError> {
        let path: PathBuf = path.as_ref().to_path_buf();
        let runtime = RuntimeHandle::try_current()
            .unwrap_or_else(|_| crate::app_backend::runtime_handle().clone());
        let worker_runtime = runtime.clone();
        let store = runtime
            .spawn_blocking(move || {
                LocalStore::open(&path).map_err(|error| app_store_error(&error))
            })
            .await
            .map_err(|_| {
                AppError::new(
                    "local_store",
                    "O bootstrap do armazenamento RocksDB foi interrompido.",
                )
            })??;
        let (change_revision, _) = tokio::sync::watch::channel(0);
        let database = Self {
            store,
            runtime: worker_runtime,
            change_revision,
            change_batch: Arc::new(Mutex::new(ChangeBatchState::default())),
        };
        database.resume_account_data_clear().await?;
        database.cleanup_abandoned_message_page_stages().await?;
        database
            .write_named(|txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                let changed = messages::recover_media_emoji_jobs_in_write(txn, store)?;
                Ok(((), changed))
            })
            .await?;
        Ok(database)
    }

    pub(crate) fn subscribe_changes(&self) -> tokio::sync::watch::Receiver<u64> {
        self.change_revision.subscribe()
    }

    pub(crate) fn begin_change_batch(&self) -> ChangeBatchGuard {
        {
            let mut state = self
                .change_batch
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.depth = state.depth.saturating_add(1);
        }
        ChangeBatchGuard {
            state: Arc::clone(&self.change_batch),
            change_revision: self.change_revision.clone(),
        }
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    async fn read_named<T, F>(&self, operation: F) -> Result<T, AppError>
    where
        T: Send + 'static,
        F: ReadOperation<T> + Send + 'static,
    {
        let store = self.store.clone();
        let queued = crate::dev_profiling::profiling_requested().then(std::time::Instant::now);
        self.runtime
            .spawn_blocking(move || {
                if let Some(queued) = queued {
                    crate::dev_profiling::event_with_details(
                        "history.read_worker_queue",
                        0,
                        "rocksdb",
                        &format!("queue_us={}", queued.elapsed().as_micros()),
                    );
                }
                let _profile = crate::dev_profiling::profile_scope("rocksdb.read_worker");
                store.read(operation)
            })
            .await
            .map_err(|_| AppError::new("local_store", "A leitura RocksDB foi interrompida."))?
            .map_err(|error| app_store_error(&error))
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    async fn write_named<T, F>(&self, operation: F) -> Result<T, AppError>
    where
        T: Send + 'static,
        F: WriteOperation<(T, bool)> + Send + 'static,
    {
        let (value, changed) = self
            .store
            .write_async(operation)
            .await
            .map_err(|error| app_store_error(error.as_ref()))?;
        if changed {
            self.note_change();
        }
        Ok(value)
    }

    fn note_change(&self) {
        let should_notify = {
            let mut state = self
                .change_batch
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if state.depth > 0 {
                state.dirty = true;
                false
            } else {
                true
            }
        };
        if should_notify {
            publish_revision(&self.change_revision);
        }
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn cached_metadata(&self, key: String) -> Result<Option<String>, AppError> {
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            let Some(value) = store.get(txn, "metadata", key.as_bytes())? else {
                return Ok(None);
            };
            decode_record(value).map(Some)
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn save_metadata(&self, key: String, value: String) -> Result<(), AppError> {
        if key.is_empty() || key.len() > 480 || key.chars().any(char::is_control) {
            return Err(AppError::new(
                "local_store_metadata_key_invalid",
                "A chave dos metadados locais não é válida.",
            ));
        }
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let encoded = encode_record(&value)?;
            let changed = store
                .get_for_update(txn, "metadata", key.as_bytes())?
                .is_none_or(|previous| previous != encoded.as_slice());
            if changed {
                store.put(txn, "metadata", key.as_bytes(), &encoded)?;
            }
            Ok(((), changed))
        })
        .await
    }

    /// Recent emoji history lives in the account-bound RocksDB store and is
    /// removed by the existing account-data clear operation.
    pub(crate) async fn recent_rich_media_emojis(
        &self,
        account_id: String,
    ) -> Result<Vec<String>, AppError> {
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            if account_id.trim().is_empty()
                || metadata_in_read(txn, store, CURRENT_USER_METADATA_KEY)?.as_deref()
                    != Some(account_id.as_str())
            {
                return Ok(Vec::new());
            }
            let Some(encoded) =
                store.get(txn, "metadata", RICH_MEDIA_RECENT_EMOJI_KEY.as_bytes())?
            else {
                return Ok(Vec::new());
            };
            decode_record::<Vec<String>>(encoded).map(normalize_recent_emojis)
        })
        .await
    }

    pub(crate) async fn remember_rich_media_emoji(
        &self,
        account_id: String,
        glyph: String,
    ) -> Result<Vec<String>, AppError> {
        if account_id.trim().is_empty() || glyph.len() > 64 || emojis::get(&glyph).is_none() {
            return Err(AppError::new(
                "rich_media_emoji_invalid",
                "O emoji escolhido não é válido.",
            ));
        }
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            if metadata_in_write(txn, store, CURRENT_USER_METADATA_KEY)?.as_deref()
                != Some(account_id.as_str())
            {
                return Err(StoreError::Rejected {
                    code: "local_store_account_unverified".to_owned(),
                    message: "O histórico de emojis exige uma conta autenticada.".to_owned(),
                });
            }
            let key = RICH_MEDIA_RECENT_EMOJI_KEY.as_bytes();
            let mut recent = store
                .get_for_update(txn, "metadata", key)?
                .map(decode_record::<Vec<String>>)
                .transpose()?
                .unwrap_or_default();
            recent = normalize_recent_emojis(recent);
            recent.retain(|item| item != &glyph);
            recent.insert(0, glyph.clone());
            recent.truncate(RICH_MEDIA_RECENT_EMOJI_LIMIT);
            let encoded = encode_record(&recent)?;
            let changed = store
                .get_for_update(txn, "metadata", key)?
                .is_none_or(|previous| previous != encoded.as_slice());
            if changed {
                store.put(txn, "metadata", key, &encoded)?;
            }
            Ok((recent, changed))
        })
        .await
    }

    pub(crate) async fn recent_rich_media_stickers(
        &self,
        account_id: String,
    ) -> Result<Vec<String>, AppError> {
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            if account_id.trim().is_empty()
                || metadata_in_read(txn, store, CURRENT_USER_METADATA_KEY)?.as_deref()
                    != Some(account_id.as_str())
            {
                return Ok(Vec::new());
            }
            let Some(encoded) =
                store.get(txn, "metadata", RICH_MEDIA_RECENT_STICKER_KEY.as_bytes())?
            else {
                return Ok(Vec::new());
            };
            decode_record::<Vec<String>>(encoded).map(normalize_recent_sticker_ids)
        })
        .await
    }

    pub(crate) async fn remember_rich_media_sticker(
        &self,
        account_id: String,
        sticker_id: String,
    ) -> Result<Vec<String>, AppError> {
        if account_id.trim().is_empty()
            || sticker_id.len() > 128
            || crate::domain::sticker_catalog::find(&sticker_id).is_none()
        {
            return Err(AppError::new(
                "rich_media_sticker_invalid",
                "A figurinha escolhida não é válida.",
            ));
        }
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            if metadata_in_write(txn, store, CURRENT_USER_METADATA_KEY)?.as_deref()
                != Some(account_id.as_str())
            {
                return Err(StoreError::Rejected {
                    code: "local_store_account_unverified".to_owned(),
                    message: "O histórico de figurinhas exige uma conta autenticada.".to_owned(),
                });
            }
            let key = RICH_MEDIA_RECENT_STICKER_KEY.as_bytes();
            let mut recent = store
                .get_for_update(txn, "metadata", key)?
                .map(decode_record::<Vec<String>>)
                .transpose()?
                .unwrap_or_default();
            recent = normalize_recent_sticker_ids(recent);
            recent.retain(|item| item != &sticker_id);
            recent.insert(0, sticker_id.clone());
            recent.truncate(RICH_MEDIA_RECENT_STICKER_LIMIT);
            let encoded = encode_record(&recent)?;
            let changed = store
                .get_for_update(txn, "metadata", key)?
                .is_none_or(|previous| previous != encoded.as_slice());
            if changed {
                store.put(txn, "metadata", key, &encoded)?;
            }
            Ok((recent, changed))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn cached_chat_sections(&self) -> Result<Option<Vec<ChatSection>>, AppError> {
        let Some(value) = self
            .cached_metadata(CHAT_SECTIONS_METADATA_KEY.to_owned())
            .await?
        else {
            return Ok(None);
        };
        serde_json::from_str(&value)
            .map(Some)
            .map_err(|error| AppError::new("chat_sections_cache_invalid", error.to_string()))
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn save_chat_sections(
        &self,
        sections: Vec<ChatSection>,
    ) -> Result<(), AppError> {
        let snapshot = serde_json::to_string(&sections)
            .map_err(|error| AppError::new("chat_sections_cache_encode", error.to_string()))?;
        self.save_metadata(CHAT_SECTIONS_METADATA_KEY.to_owned(), snapshot)
            .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn load_all_composer_drafts(&self) -> Result<Vec<(String, String)>, AppError> {
        self.read_named(|txn: &ReadTransaction<'_>, store: &LocalStore| {
            let high = [u8::MAX; 480];
            const PAGE_SIZE: usize = 1000;
            let mut after: Option<Vec<u8>> = None;
            let mut drafts = Vec::new();
            loop {
                let rows = match after.as_deref() {
                    Some(cursor) => store.range_after(
                        txn,
                        "composer_drafts_by_updated",
                        cursor,
                        &high,
                        PAGE_SIZE,
                    )?,
                    None => {
                        store.range(txn, "composer_drafts_by_updated", &[], &high, PAGE_SIZE)?
                    }
                };
                if rows.is_empty() {
                    break;
                }
                let count = rows.len();
                for (key, chat_id) in rows {
                    if let Some(value) = store.get(txn, "composer_drafts", &chat_id)? {
                        let record: ComposerDraftRecord = decode_record(value)?;
                        drafts.push((record.chat_id, record.payload_json));
                    }
                    after = Some(key);
                }
                if count < PAGE_SIZE {
                    break;
                }
            }
            Ok(drafts)
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn load_composer_draft(
        &self,
        chat_id: String,
    ) -> Result<Option<String>, AppError> {
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            let Some(primary_key) =
                identity_key_in_read(txn, store, "composer_draft", chat_id.as_bytes())?
            else {
                return Ok(None);
            };
            let Some(value) = store.get(txn, "composer_drafts", &primary_key)? else {
                return Ok(None);
            };
            let record: ComposerDraftRecord = decode_record(value)?;
            Ok(Some(record.payload_json))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn save_composer_draft(
        &self,
        chat_id: String,
        payload_json: Option<String>,
    ) -> Result<(), AppError> {
        if chat_id.is_empty() || chat_id.len() > 512 || chat_id.chars().any(char::is_control) {
            return Err(AppError::new(
                "composer_draft_chat_invalid",
                "A conversa deste rascunho não é válida.",
            ));
        }
        if payload_json
            .as_ref()
            .is_some_and(|payload| payload.len() > DRAFT_PAYLOAD_LIMIT_BYTES)
        {
            return Err(AppError::new(
                "composer_draft_too_large",
                "O rascunho excede o limite permitido.",
            ));
        }
        let payload_json = payload_json.filter(|payload| !payload.trim().is_empty());
        let updated_at_ms = Utc::now().timestamp_millis();
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let Some(primary_key) = identity_key_in_write(
                txn,
                store,
                "composer_draft",
                chat_id.as_bytes(),
                payload_json.is_some(),
            )?
            else {
                return Ok(((), false));
            };
            let previous = store
                .get_for_update(txn, "composer_drafts", &primary_key)?
                .map(decode_record::<ComposerDraftRecord>)
                .transpose()?;
            if let Some(previous) = &previous {
                let previous_key = draft_order_key(previous.updated_at_ms, &primary_key);
                store.delete(txn, "composer_drafts_by_updated", &previous_key)?;
            }
            let Some(payload_json) = payload_json.as_ref() else {
                let changed = store.delete(txn, "composer_drafts", &primary_key)?;
                store.delete(txn, "identity_keys", &primary_key)?;
                return Ok(((), changed));
            };
            let record = ComposerDraftRecord {
                chat_id: chat_id.clone(),
                payload_json: payload_json.clone(),
                updated_at_ms,
            };
            let encoded = encode_record(&record)?;
            let order_key = draft_order_key(updated_at_ms, &primary_key);
            store.put(txn, "composer_drafts", &primary_key, &encoded)?;
            store.put(txn, "composer_drafts_by_updated", &order_key, &primary_key)?;
            Ok(((), true))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn cached_presence(
        &self,
        user_ids: Vec<String>,
        max_age_ms: u64,
    ) -> Result<Vec<CachedPresence>, AppError> {
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            let Some(account_id) = metadata_in_read(txn, store, CURRENT_USER_METADATA_KEY)? else {
                return Ok(Vec::new());
            };
            let mut wanted = user_ids
                .iter()
                .map(|id| normalize_presence_id(id))
                .filter(|id| !id.is_empty())
                .collect::<Vec<_>>();
            wanted.sort_unstable();
            wanted.dedup();
            let cutoff = (Utc::now().timestamp_millis().max(0) as u64).saturating_sub(max_age_ms);
            let mut result = Vec::with_capacity(wanted.len());
            for user_id in wanted {
                let identity = presence_key(&account_id, &user_id);
                let Some(key) = identity_key_in_read(txn, store, "presence", &identity)? else {
                    continue;
                };
                let Some(value) = store.get(txn, "presence_snapshots", &key)? else {
                    continue;
                };
                let snapshot: CachedPresence = decode_record(value)?;
                if snapshot.observed_at >= cutoff {
                    result.push(snapshot);
                }
            }
            Ok(result)
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn save_presence(
        &self,
        snapshots: Vec<CachedPresence>,
    ) -> Result<(), AppError> {
        let stale_before = Utc::now().timestamp_millis().max(0) - PRESENCE_STALE_AFTER_MS;
        for chunk in snapshots.chunks(128) {
            let chunk = chunk.to_vec();
            self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                let Some(account_id) = metadata_in_write(txn, store, CURRENT_USER_METADATA_KEY)?
                else {
                    return Ok(((), false));
                };
                let mut changed = false;
                for mut snapshot in chunk.iter().cloned() {
                    let user_id = normalize_presence_id(&snapshot.user_id);
                    if user_id.is_empty() {
                        continue;
                    }
                    snapshot.user_id = user_id.clone();
                    let identity = presence_key(&account_id, &user_id);
                    let key = identity_key_in_write(txn, store, "presence", &identity, true)?
                        .ok_or(StoreError::WriterClosed)?;
                    let previous = store
                        .get_for_update(txn, "presence_snapshots", &key)?
                        .map(decode_record::<CachedPresence>)
                        .transpose()?;
                    if let Some(previous) = &previous {
                        if snapshot.observed_at < previous.observed_at
                            || (is_unknown_presence(&snapshot.availability)
                                && !is_unknown_presence(&previous.availability))
                        {
                            continue;
                        }
                        if snapshot.last_seen_at.is_none() {
                            snapshot.last_seen_at = previous.last_seen_at;
                        }
                        let old_index = presence_age_key(previous.observed_at, &key);
                        store.delete(txn, "presence_snapshots_by_age", &old_index)?;
                    }
                    let encoded = encode_record(&snapshot)?;
                    let index_key = presence_age_key(snapshot.observed_at, &key);
                    store.put(txn, "presence_snapshots", &key, &encoded)?;
                    store.put(txn, "presence_snapshots_by_age", &index_key, &key)?;
                    changed = true;
                }
                Ok(((), changed))
            })
            .await?;
        }

        loop {
            let removed = self
                .write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                    let Some(_account_id) =
                        metadata_in_write(txn, store, CURRENT_USER_METADATA_KEY)?
                    else {
                        return Ok((0usize, false));
                    };
                    let end = sortable_i64(stale_before);
                    let stale = store.range_for_update(
                        txn,
                        "presence_snapshots_by_age",
                        &[],
                        &end,
                        PRESENCE_PRUNE_BATCH,
                    )?;
                    for (index_key, primary_key) in &stale {
                        store.delete(txn, "presence_snapshots", primary_key)?;
                        store.delete(txn, "presence_snapshots_by_age", index_key)?;
                        store.delete(txn, "identity_keys", primary_key)?;
                    }
                    let count = stale.len();
                    Ok((count, count > 0))
                })
                .await?;
            if removed < PRESENCE_PRUNE_BATCH {
                break;
            }
        }
        Ok(())
    }

    /// Realtime and interactive callers retain distinct application paths,
    /// while the historical persistence contract serializes both through the
    /// same bounded FIFO writer.
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn save_realtime_presence(
        &self,
        snapshots: Vec<CachedPresence>,
    ) -> Result<(), AppError> {
        self.save_presence(snapshots).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn save_interactive_presence(
        &self,
        snapshots: Vec<CachedPresence>,
    ) -> Result<(), AppError> {
        self.save_presence(snapshots).await
    }
}

fn normalize_recent_emojis(recent: Vec<String>) -> Vec<String> {
    let mut normalized: Vec<String> =
        Vec::with_capacity(recent.len().min(RICH_MEDIA_RECENT_EMOJI_LIMIT));
    for glyph in recent {
        if glyph.len() <= 64
            && emojis::get(&glyph).is_some()
            && !normalized.iter().any(|item| item == &glyph)
        {
            normalized.push(glyph);
        }
        if normalized.len() == RICH_MEDIA_RECENT_EMOJI_LIMIT {
            break;
        }
    }
    normalized
}

fn normalize_recent_sticker_ids(recent: Vec<String>) -> Vec<String> {
    let mut normalized = Vec::with_capacity(recent.len().min(RICH_MEDIA_RECENT_STICKER_LIMIT));
    for sticker_id in recent {
        if sticker_id.len() <= 128
            && crate::domain::sticker_catalog::find(&sticker_id).is_some()
            && !normalized.iter().any(|item| item == &sticker_id)
        {
            normalized.push(sticker_id);
        }
        if normalized.len() == RICH_MEDIA_RECENT_STICKER_LIMIT {
            break;
        }
    }
    normalized
}

fn publish_revision(revision: &tokio::sync::watch::Sender<u64>) {
    revision.send_modify(|value| *value = value.wrapping_add(1));
}

fn app_store_error(error: &StoreError) -> AppError {
    match error {
        StoreError::Rejected { code, message } => AppError::new(code.clone(), message.clone()),
        StoreError::WriteTooLarge {
            namespace,
            key_bytes,
            value_bytes,
            transaction_bytes,
            projected_mutations,
            limit_kind,
            limit_value,
        } => AppError::new(
            "local_store_write_too_large",
            format!(
                "write_limit={limit_kind} limit_value={limit_value} namespace={namespace} key_bytes={key_bytes} value_bytes={value_bytes} projected_transaction_bytes={transaction_bytes} projected_mutations={projected_mutations}"
            ),
        ),
        _ => AppError::new(
            "local_store",
            format!("Falha ao acessar o armazenamento local: {error}"),
        ),
    }
}

fn metadata_in_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    key: &str,
) -> Result<Option<String>, StoreError> {
    let Some(value) = store.get(txn, "metadata", key.as_bytes())? else {
        return Ok(None);
    };
    decode_record(value).map(Some)
}

fn metadata_in_write(
    txn: &WriteTransaction<'_>,
    store: &LocalStore,
    key: &str,
) -> Result<Option<String>, StoreError> {
    let Some(value) = store.get_for_update(txn, "metadata", key.as_bytes())? else {
        return Ok(None);
    };
    decode_record(value).map(Some)
}

fn draft_order_key(updated_at_ms: i64, primary_key: &[u8]) -> Vec<u8> {
    let mut key = Vec::with_capacity(8 + primary_key.len());
    key.extend_from_slice(&descending_i64(updated_at_ms));
    key.extend_from_slice(primary_key);
    key
}

fn presence_key(account_id: &str, user_id: &str) -> Vec<u8> {
    let mut key = Vec::with_capacity(account_id.len() + user_id.len() + 4);
    push_string_component(&mut key, account_id);
    push_string_component(&mut key, user_id);
    key
}

fn identity_prefix(namespace: &str, value: &[u8]) -> Vec<u8> {
    let digest = Sha256::digest(value);
    let mut prefix = Vec::with_capacity(namespace.len() + digest.len() + 4);
    prefix.push(0xff);
    push_string_component(&mut prefix, namespace);
    prefix.extend_from_slice(&digest);
    prefix
}

fn identity_key_in_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    namespace: &str,
    value: &[u8],
) -> Result<Option<Vec<u8>>, StoreError> {
    let prefix = identity_prefix(namespace, value);
    let Some(end) = prefix_successor(&prefix) else {
        return Ok(None);
    };
    for (key, stored_value) in store.range(txn, "identity_keys", &prefix, &end, 1000)? {
        if stored_value == value {
            return Ok(Some(key));
        }
    }
    Ok(None)
}

fn identity_key_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    namespace: &str,
    value: &[u8],
    create: bool,
) -> Result<Option<Vec<u8>>, StoreError> {
    let prefix = identity_prefix(namespace, value);
    let Some(end) = prefix_successor(&prefix) else {
        return Ok(None);
    };
    let bucket = store.range_for_update(txn, "identity_keys", &prefix, &end, 1000)?;
    if let Some((key, _)) = bucket
        .iter()
        .find(|(_, stored_value)| stored_value == value)
    {
        return Ok(Some(key.clone()));
    }
    if !create {
        return Ok(None);
    }
    if bucket.len() == 1000 {
        return Err(StoreError::Rejected {
            code: "local_store_key_collision_bucket_full".to_owned(),
            message: "Não foi possível resolver uma colisão de identificadores locais.".to_owned(),
        });
    }
    let highest_slot = bucket
        .iter()
        .filter_map(|(key, _)| key.get(prefix.len()..prefix.len() + 8))
        .map(|bytes| u64::from_be_bytes(bytes.try_into().expect("eight-byte identity slot")))
        .max();
    let next_slot = match highest_slot {
        Some(u64::MAX) => {
            return Err(StoreError::Rejected {
                code: "local_store_key_collision_bucket_full".to_owned(),
                message: "Não há mais identificadores de colisão disponíveis.".to_owned(),
            });
        }
        Some(slot) => slot + 1,
        None => 0,
    };
    let mut key = prefix;
    key.extend_from_slice(&next_slot.to_be_bytes());
    store.put(txn, "identity_keys", &key, value)?;
    Ok(Some(key))
}

fn prefix_successor(prefix: &[u8]) -> Option<Vec<u8>> {
    let mut end = prefix.to_vec();
    for index in (0..end.len()).rev() {
        if end[index] != u8::MAX {
            end[index] += 1;
            end.truncate(index + 1);
            return Some(end);
        }
    }
    None
}

fn presence_age_key(observed_at_ms: u64, primary_key: &[u8]) -> Vec<u8> {
    let mut key = Vec::with_capacity(8 + primary_key.len());
    key.extend_from_slice(&sortable_i64(observed_at_ms.min(i64::MAX as u64) as i64));
    key.extend_from_slice(primary_key);
    key
}

fn normalize_presence_id(value: &str) -> String {
    value
        .trim()
        .trim_start_matches("8:orgid:")
        .to_ascii_lowercase()
}

fn is_unknown_presence(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "" | "unknown" | "presenceunknown"
    )
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct ProfilePhotoRecord {
    user_id: String,
    data_url: Option<String>,
    updated_at: i64,
}

/// SQL kept these account-local fields beside the public conversation model.
/// The RocksDB adapter persists them in one versioned value and maintains indexes
/// in the same transaction.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct StoredConversationRecord {
    conversation: crate::domain::message::Conversation,
    #[serde(default)]
    avatar_photo_ref: Option<String>,
    unread_override: Option<bool>,
    hidden: bool,
    hidden_by_provider: bool,
    search_title: String,
    search_preview: String,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct StoredMessageRecord {
    message: crate::domain::message::Message,
}

#[path = "rocks_database/calendar.rs"]
mod calendar;
#[path = "rocks_database/conversations.rs"]
mod conversations;
#[path = "rocks_database/messages.rs"]
mod messages;
#[path = "rocks_database/profile.rs"]
mod profile;
#[path = "rocks_database/search.rs"]
mod search;
#[path = "rocks_database/teams.rs"]
mod teams;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::message::{Conversation, ConversationParticipant, Message};
    use std::collections::HashMap;

    fn fixture_conversation(id: &str) -> Conversation {
        Conversation {
            id: id.to_owned(),
            provider_hidden: None,
            title: "Grupo de teste".to_owned(),
            preview: "mensagem de teste".to_owned(),
            last_message_at: Some("2026-12-16T12:00:00.000Z".to_owned()),
            last_read_at: None,
            effective_activity_at: Some("2026-12-16T12:00:00.000Z".to_owned()),
            catalog_order: Some(7),
            is_active_meeting: Some(false),
            chat_type: "group".to_owned(),
            is_unread: Some(true),
            is_mentioned: false,
            muted: false,
            muted_known: false,
            avatar_members: vec![
                ConversationParticipant {
                    user_id: "8:orgid:member-a".to_owned(),
                    display_name: Some("Pessoa A".to_owned()),
                },
                ConversationParticipant {
                    user_id: "8:orgid:member-b".to_owned(),
                    display_name: Some("Pessoa B".to_owned()),
                },
            ],
            has_custom_avatar: true,
            avatar_photo_metadata_known: true,
            avatar_photo_ref: Some("chat-avatar:group-fixture".to_owned()),
            activity_moves_chat: None,
            suppress_latest_activity_preview: false,
        }
    }

    fn fixture_message(chat_id: &str, index: usize) -> Message {
        Message {
            id: format!("message-{index:02}"),
            chat_id: chat_id.to_owned(),
            sender_id: Some("8:orgid:member-a".to_owned()),
            sender_name: "Pessoa A".to_owned(),
            body: format!("mensagem persistida {index:02}"),
            created_at: format!("2026-12-16T12:{:02}:00.000Z", index),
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

    #[test]
    fn order_and_presence_keys_are_deterministic() {
        assert!(draft_order_key(20, b"chat") < draft_order_key(10, b"chat"));
        assert_eq!(presence_key("acct", "user"), presence_key("acct", "user"));
        assert_ne!(presence_key("a", "bc"), presence_key("ab", "c"));
    }

    #[tokio::test]
    async fn clearing_account_data_removes_derived_counters() {
        let path = std::env::temp_dir().join(format!(
            "superior-clear-account-{}.rocksdb",
            uuid::Uuid::new_v4()
        ));
        let database = RocksDatabase::open(&path).await.expect("open test store");
        database
            .write_named(|txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                store.put(
                    txn,
                    "metadata",
                    b"calendar_gram_count\0test",
                    &encode_record(&2_u64)?,
                )?;
                store.put(
                    txn,
                    "metadata",
                    messages::MESSAGE_CACHE_SIZE_METADATA_KEY.as_bytes(),
                    &encode_record(&"3000000001".to_owned())?,
                )?;
                store.put(
                    txn,
                    "metadata",
                    messages::OUTBOX_SIZE_METADATA_KEY.as_bytes(),
                    &encode_record(&"67108865".to_owned())?,
                )?;
                store.put(txn, "conversations", b"conversation", b"test")?;
                Ok(((), true))
            })
            .await
            .expect("seed test store");

        database
            .clear_account_data()
            .await
            .expect("clear account data");
        drop(database);

        let reopened = RocksDatabase::open(&path)
            .await
            .expect("reopen cleared store");
        let (calendar_counts, conversations, message_cache_bytes, outbox_bytes) = reopened
            .store
            .read(|txn: &ReadTransaction<'_>, store: &LocalStore| {
                let calendar_counts_end = prefix_successor(b"calendar_gram_count\0")
                    .expect("calendar-count prefix has a successor");
                let calendar_counts = store.range(
                    txn,
                    "metadata",
                    b"calendar_gram_count\0",
                    &calendar_counts_end,
                    8,
                )?;
                let conversations = store.range(txn, "conversations", &[], &[u8::MAX; 480], 8)?;
                let message_cache_bytes = store
                    .get(
                        txn,
                        "metadata",
                        messages::MESSAGE_CACHE_SIZE_METADATA_KEY.as_bytes(),
                    )?
                    .map(decode_record::<String>)
                    .transpose()?;
                let outbox_bytes = store
                    .get(
                        txn,
                        "metadata",
                        messages::OUTBOX_SIZE_METADATA_KEY.as_bytes(),
                    )?
                    .map(decode_record::<String>)
                    .transpose()?;
                Ok((
                    calendar_counts.len(),
                    conversations.len(),
                    message_cache_bytes,
                    outbox_bytes,
                ))
            })
            .expect("read test store");
        assert_eq!(calendar_counts, 0);
        assert_eq!(conversations, 0);
        assert_eq!(message_cache_bytes, None);
        assert_eq!(outbox_bytes, None);
        drop(reopened);
        let _ = std::fs::remove_dir_all(path);
    }

    #[tokio::test]
    async fn reopens_group_conversation_custom_photo_messages_and_unread_count() {
        let path = std::env::temp_dir().join(format!(
            "superior-rocks-reopen-parity-{}.rocksdb",
            uuid::Uuid::new_v4()
        ));
        let chat_id = "group-fixture".to_owned();
        let photo_key = format!("chat-avatar:{chat_id}");
        let database = RocksDatabase::open(&path).await.expect("open test store");
        database
            .save_conversations(vec![fixture_conversation(&chat_id)])
            .await
            .expect("save group conversation");
        database
            .save_profile_photos(HashMap::from([(
                photo_key.clone(),
                Some("data:image/png;base64,AA==".to_owned()),
            )]))
            .await
            .expect("save custom group photo");
        database
            .save_chat_message_page(
                chat_id.clone(),
                (0..33)
                    .map(|index| fixture_message(&chat_id, index))
                    .collect(),
                Some("older-page-token".to_owned()),
            )
            .await
            .expect("save staged message page");
        drop(database);

        let reopened = RocksDatabase::open(&path)
            .await
            .expect("reopen persisted test store");
        let conversation = reopened
            .conversation_by_id(chat_id.clone())
            .await
            .expect("read conversation")
            .expect("conversation exists");
        assert_eq!(conversation.chat_type, "group");
        assert!(conversation.has_custom_avatar);
        assert!(conversation.avatar_photo_metadata_known);
        assert_eq!(conversation.avatar_members.len(), 2);
        assert_eq!(
            conversation.avatar_members[0].display_name.as_deref(),
            Some("Pessoa A")
        );
        let photos = reopened
            .cached_profile_photos(vec![photo_key.clone()])
            .await
            .expect("read custom photo");
        assert_eq!(
            photos.get(&photo_key).and_then(Option::as_deref),
            Some("data:image/png;base64,AA==")
        );

        let page = reopened
            .latest_messages(chat_id.clone(), 50)
            .await
            .expect("read messages after reopen");
        assert_eq!(page.items.len(), 33);
        assert_eq!(
            page.items.last().map(|message| message.body.as_str()),
            Some("mensagem persistida 32")
        );
        assert_eq!(
            reopened
                .message_count(chat_id.clone())
                .await
                .expect("read message count"),
            33
        );
        assert_eq!(
            reopened
                .unread_non_muted_chat_count()
                .await
                .expect("read unread chat count"),
            1
        );

        let next_cursor = reopened
            .write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                Ok((
                    messages::head_message_page_next_cursor_in_write(txn, store, &chat_id)?,
                    false,
                ))
            })
            .await
            .expect("read published head cursor");
        assert_eq!(next_cursor, Some(Some("older-page-token".to_owned())));

        drop(reopened);
        let _ = std::fs::remove_dir_all(path);
    }

    #[tokio::test]
    async fn account_clear_resumes_bounded_work_after_reopen() {
        let path = std::env::temp_dir().join(format!(
            "superior-rocks-clear-resume-{}.rocksdb",
            uuid::Uuid::new_v4()
        ));
        let chat_id = "clear-resume-chat".to_owned();
        let database = RocksDatabase::open(&path).await.expect("open test store");
        database
            .save_conversations(vec![fixture_conversation(&chat_id)])
            .await
            .expect("save fixture conversation");
        let profile_card_value =
            encode_record(&"fixture profile".to_owned()).expect("encode profile card value");
        database
            .write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                for index in 0..1_100 {
                    let key = format!("profile_card:fixture-{index:04}");
                    store.put(txn, "metadata", key.as_bytes(), &profile_card_value)?;
                }
                Ok(((), true))
            })
            .await
            .expect("seed profile cards across clear batches");

        database
            .start_account_data_clear()
            .await
            .expect("persist clear progress");
        assert!(matches!(
            database
                .advance_account_data_clear()
                .await
                .expect("clear one bounded database chunk"),
            conversations::AccountClearStep::Continue
        ));
        let remaining_profiles = database
            .store
            .read(|txn: &ReadTransaction<'_>, store: &LocalStore| {
                let end = prefix_successor(b"profile_card:")
                    .expect("profile-card prefix has a successor");
                store.range(txn, "metadata", b"profile_card:", &end, 2_000)
            })
            .expect("read partially cleared profile cards");
        assert_eq!(remaining_profiles.len(), 1_100);
        drop(database);

        let reopened = RocksDatabase::open(&path)
            .await
            .expect("open resumes interrupted account clear");
        assert!(
            reopened
                .conversation_by_id(chat_id)
                .await
                .expect("read cleared conversation")
                .is_none()
        );
        let (remaining_profiles, progress) = reopened
            .store
            .read(|txn: &ReadTransaction<'_>, store: &LocalStore| {
                let end = prefix_successor(b"profile_card:")
                    .expect("profile-card prefix has a successor");
                let profiles = store.range(txn, "metadata", b"profile_card:", &end, 2)?;
                let progress = store.get(txn, "metadata", ACCOUNT_CLEAR_PROGRESS_KEY)?;
                Ok((profiles.len(), progress.is_some()))
            })
            .expect("read resumed clear state");
        assert_eq!(remaining_profiles, 0);
        assert!(!progress);
        drop(reopened);
        let _ = std::fs::remove_dir_all(path);
    }
    #[tokio::test]
    async fn rich_media_recent_emojis_are_bound_to_the_current_account() {
        let path = std::env::temp_dir().join(format!(
            "superior-rocks-rich-media-recents-{}.rocksdb",
            uuid::Uuid::new_v4()
        ));
        let database = RocksDatabase::open(&path).await.expect("open test store");
        let account_id = "rich-media-account-a".to_owned();
        database
            .prepare_startup_account(account_id.clone(), None)
            .await
            .expect("bind test account");
        let recent = database
            .remember_rich_media_emoji(account_id.clone(), "👍".to_owned())
            .await
            .expect("save selected emoji");
        assert_eq!(recent, vec!["👍"]);
        let wrong_account = database
            .recent_rich_media_emojis("rich-media-account-b".to_owned())
            .await
            .expect("read must return no other account data");
        assert!(wrong_account.is_empty());
        let expected = database
            .recent_rich_media_emojis(account_id.clone())
            .await
            .expect("read current account history");
        assert_eq!(expected, vec!["👍"]);
        assert!(
            database
                .remember_rich_media_emoji("rich-media-account-b".to_owned(), "❤️".to_owned())
                .await
                .is_err()
        );
        drop(database);
        let _ = std::fs::remove_dir_all(path);
    }

    #[tokio::test]
    async fn rich_media_recent_stickers_are_bound_to_the_current_account() {
        let path = std::env::temp_dir().join(format!(
            "superior-rocks-rich-media-stickers-{}.rocksdb",
            uuid::Uuid::new_v4()
        ));
        let database = RocksDatabase::open(&path).await.expect("open test store");
        let account_id = "rich-media-sticker-account-a".to_owned();
        database
            .prepare_startup_account(account_id.clone(), None)
            .await
            .expect("bind test account");
        let recent = database
            .remember_rich_media_sticker(account_id.clone(), "Clippy_HelloThere".to_owned())
            .await
            .expect("save selected sticker");
        assert_eq!(recent, vec!["Clippy_HelloThere"]);
        assert!(
            database
                .recent_rich_media_stickers("rich-media-sticker-account-b".to_owned())
                .await
                .expect("read other account history")
                .is_empty()
        );
        assert!(
            database
                .remember_rich_media_sticker(account_id, "unknown-sticker".to_owned())
                .await
                .is_err()
        );
        drop(database);
        let _ = std::fs::remove_dir_all(path);
    }
}
