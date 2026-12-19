//! Low-level, application-independent RocksDB adapter for Superior Teams.
//!
//! This crate deliberately exposes storage primitives only. Domain records,
//! repository contracts, account policy, and post-commit application events
//! belong to the GPUI infrastructure adapter.

use std::{
    collections::{BTreeMap, HashMap},
    fmt, fs,
    fs::File,
    marker::PhantomData,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, Weak},
    thread::{self, JoinHandle},
};

use bumpalo::Bump;
use rocksdb::{
    BlockBasedOptions, Cache, DB, DBCompressionType, Direction, IteratorMode, Options,
    SnapshotWithThreadMode, WriteBatch, WriteBufferManager, WriteOptions,
};
use serde::{Serialize, de::DeserializeOwned};
use tokio::sync::{mpsc, oneshot};

const BINCODE_RECORD_VERSION: u16 = 1;
const RECORD_FORMAT_VERSION: u16 = 2;
const BLOCK_CACHE_BYTES: usize = 64 << 20;
const MEMTABLE_BUDGET_BYTES: usize = 8 << 20;
const WRITE_BUFFER_BYTES: usize = 4 << 20;
const MAX_TRANSACTION_MUTATIONS: usize = 100_000;
// Allows an 8 MiB caller payload to expand during JSON serialization, with
// room for record metadata and indexes in the same transaction.
const MAX_TRANSACTION_BYTES: usize = 32 << 20;
const WRITER_QUEUE_CAPACITY: usize = 32;
const WRITER_MAX_BATCH: usize = 16;

static ENVIRONMENTS: OnceLock<Mutex<HashMap<PathBuf, Weak<Inner>>>> = OnceLock::new();
static BLOCK_CACHE: OnceLock<Cache> = OnceLock::new();
static WRITE_BUFFER_MANAGER: OnceLock<WriteBufferManager> = OnceLock::new();

pub const DATABASE_NAMES: &[&str] = &[
    "metadata",
    "identity_keys",
    "conversations",
    "conversations_by_id",
    "conversations_by_activity",
    "conversations_by_visible_activity",
    "conversations_by_meeting_activity",
    "conversations_by_hidden",
    "conversations_by_unread",
    "conversations_by_unread_override",
    "conversations_by_reconciliation",
    "conversations_by_badge",
    "conversations_by_catalog_order",
    "conversations_by_global_recent",
    "conversations_by_member_activity",
    "people_by_recent_activity",
    "conversations_by_section",
    "messages",
    "messages_by_call_id",
    "message_counts",
    "messages_by_chat_timestamp",
    "messages_by_chat_chronological",
    "messages_by_mine_created",
    "messages_by_server_id",
    "conversation_sync",
    "outgoing_message_outbox",
    "outgoing_outbox_by_chat",
    "outgoing_outbox_by_local_message",
    "realtime_message_inbox",
    "message_cache_pages",
    "message_cache_pages_by_lru",
    "message_cache_pages_by_age",
    "message_cache_pages_by_chat_kind",
    "message_cache_page_items",
    "message_cache_page_items_by_message",
    "channel_replies",
    "channel_replies_by_thread_time",
    "channel_thread_sync",
    "chat_sections",
    "pinned_chat_messages",
    "pinned_chat_messages_by_chat_time",
    "offline_history_pins",
    "profile_photos",
    "presence_snapshots",
    "notification_receipts",
    "notification_receipts_by_claimed",
    "calendar_range_cache",
    "calendar_range_cache_by_account_saved",
    "calendar_delta_events",
    "calendar_delta_events_by_account_start",
    "calendar_delta_events_by_account_end",
    "calendar_delta_state",
    "calendar_search_entries",
    "calendar_search_by_account_start",
    "calendar_search_by_event",
    "calendar_search_postings",
    "global_search_history",
    "global_search_history_by_recent",
    "search_messages_unindexed_by_chat",
    "conversation_preferences",
    "composer_drafts",
    "composer_drafts_by_updated",
    "presence_snapshots_by_age",
    "team_channel_groups",
    "channel_post_metadata",
    "channel_posts_by_activity",
    "outgoing_outbox_by_state_time",
    "realtime_inbox_by_retry_time",
    "realtime_inbox_by_chat_retry",
    "media_blobs",
    "media_resources",
    "media_resources_by_pending",
    "media_resources_by_hash",
    "media_refs",
    "media_refs_by_message",
    "media_refs_by_resource",
    "media_refs_by_selector",
    "media_dirty",
    "media_dirty_by_priority",
    "search_terms",
    "search_terms_by_message",
];

/// Read-only transaction view. Its mapped values are borrowed only for this
/// transaction and cannot be retained across the `LocalStore::read` call. The
/// arena owns copies returned by point reads until this short snapshot ends.
pub struct ReadTransaction<'txn> {
    snapshot: SnapshotWithThreadMode<'txn, DB>,
    arena: Bump,
}

/// Mutable transaction view. Writes are staged in an overlay and reach RocksDB
/// only after the complete operation succeeds; dropping it aborts the batch.
pub struct WriteTransaction<'txn> {
    snapshot: SnapshotWithThreadMode<'txn, DB>,
    arena: Bump,
    mutations: BTreeMap<(&'static str, Vec<u8>), Option<Vec<u8>>>,
    mutation_bytes: usize,
    _store: PhantomData<&'txn DB>,
}

pub trait ReadOperation<T> {
    fn run(self, txn: &ReadTransaction<'_>, store: &LocalStore) -> Result<T, StoreError>;
}

impl<T, F> ReadOperation<T> for F
where
    F: for<'txn> FnOnce(&ReadTransaction<'txn>, &LocalStore) -> Result<T, StoreError>,
{
    fn run(self, txn: &ReadTransaction<'_>, store: &LocalStore) -> Result<T, StoreError> {
        self(txn, store)
    }
}

/// Write closures may be applied more than once when an operation error aborts
/// a microbatch and the actor retries its members individually. Keep them
/// replay-safe and limit side effects to staging through `WriteTransaction`.
pub trait WriteOperation<T> {
    fn run(&mut self, txn: &mut WriteTransaction<'_>, store: &LocalStore) -> Result<T, StoreError>;
}

impl<T, F> WriteOperation<T> for F
where
    T: Send + 'static,
    F: for<'txn> FnMut(&mut WriteTransaction<'txn>, &LocalStore) -> Result<T, StoreError>,
{
    fn run(&mut self, txn: &mut WriteTransaction<'_>, store: &LocalStore) -> Result<T, StoreError> {
        self(txn, store)
    }
}

/// A private RocksDB instance. The caller passes a directory dedicated to
/// RocksDB; other local database files are not opened or modified here.
#[derive(Clone)]
pub struct LocalStore {
    inner: Arc<Inner>,
}

struct Inner {
    core: Arc<StoreCore>,
    writer: OnceLock<Result<WriteCoordinator, Arc<StoreError>>>,
}

struct StoreCore {
    db: DB,
    path: PathBuf,
    _process_lock: File,
    #[cfg(test)]
    fail_next_commit: std::sync::atomic::AtomicBool,
}

enum WriteTransactionError {
    Operation(StoreError),
    Commit(StoreError),
}

impl WriteTransactionError {
    fn into_store_error(self) -> StoreError {
        match self {
            Self::Operation(error) | Self::Commit(error) => error,
        }
    }
}

impl fmt::Debug for LocalStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LocalStore")
            .field("path", &self.inner.core.path)
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
pub enum StoreError {
    Io(std::io::Error),
    RocksDb(rocksdb::Error),
    MapFull,
    Codec(Box<bincode::ErrorKind>),
    JsonCodec(serde_json::Error),
    UnknownDatabase(&'static str),
    UnsupportedRecordVersion(u16),
    InvalidKey,
    WriterClosed,
    EnvironmentInUse,
    LegacyStoreAtPath,
    WriteTooLarge {
        namespace: &'static str,
        key_bytes: usize,
        value_bytes: usize,
        transaction_bytes: usize,
        projected_mutations: usize,
        limit_kind: &'static str,
        limit_value: usize,
    },
    Rejected {
        code: String,
        message: String,
    },
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "RocksDB directory error: {error}"),
            Self::RocksDb(error) => write!(f, "RocksDB operation failed: {error}"),
            Self::MapFull => f.write_str(
                "RocksDB write buffer is full; the transaction was aborted and the local data is unchanged",
            ),
            Self::Codec(error) => write!(f, "record codec failed: {error}"),
            Self::JsonCodec(error) => write!(f, "record codec failed: {error}"),
            Self::UnknownDatabase(name) => write!(f, "unknown local namespace: {name}"),
            Self::UnsupportedRecordVersion(version) => {
                write!(f, "unsupported local record version: {version}")
            }
            Self::InvalidKey => f.write_str("local key is invalid or exceeds its size limit"),
            Self::WriterClosed => f.write_str("RocksDB write coordinator has stopped"),
            Self::EnvironmentInUse => {
                f.write_str("this account's local store is already open in another process")
            }
            Self::LegacyStoreAtPath => f.write_str(
                "the requested RocksDB path already contains data from another local store",
            ),
            Self::WriteTooLarge {
                namespace,
                key_bytes,
                value_bytes,
                transaction_bytes,
                projected_mutations,
                limit_kind,
                limit_value,
            } => write!(
                f,
                "local write limit exceeded: limit_kind={limit_kind} limit_value={limit_value} namespace={namespace} key_bytes={key_bytes} value_bytes={value_bytes} projected_transaction_bytes={transaction_bytes} projected_mutations={projected_mutations}"
            ),
            Self::Rejected { code, message } => write!(f, "{code}: {message}"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<std::io::Error> for StoreError {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}

impl From<rocksdb::Error> for StoreError {
    fn from(value: rocksdb::Error) -> Self {
        Self::RocksDb(value)
    }
}

impl From<Box<bincode::ErrorKind>> for StoreError {
    fn from(value: Box<bincode::ErrorKind>) -> Self {
        Self::Codec(value)
    }
}

impl LocalStore {
    /// Opens a private RocksDB directory without touching other local stores.
    /// A path already occupied by a non-RocksDB store is rejected.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        Self::open_rocksdb(path.as_ref())
    }

    /// Compatibility with the historical LMDB API. RocksDB does not reserve a
    /// virtual map, so this hint is intentionally ignored; the adapter uses a
    /// fixed shared cache and write-buffer budget instead.
    pub fn open_with_map_size(
        path: impl AsRef<Path>,
        _map_size: usize,
    ) -> Result<Self, StoreError> {
        Self::open_rocksdb(path.as_ref())
    }

    fn open_rocksdb(requested_path: &Path) -> Result<Self, StoreError> {
        if requested_path.exists() && !requested_path.is_dir() {
            return Err(StoreError::LegacyStoreAtPath);
        }
        // Avoid changing a path that appears to be used by another local store.
        // The account adapter gives RocksDB its own `.rocksdb` destination.
        if requested_path.is_dir() && contains_lmdb_files(requested_path) {
            return Err(StoreError::LegacyStoreAtPath);
        }
        fs::create_dir_all(requested_path)?;
        let path = fs::canonicalize(requested_path)?;
        // Recheck the canonical location so aliases and symlinked paths cannot
        // bypass the destination safeguard.
        if contains_lmdb_files(&path) {
            return Err(StoreError::LegacyStoreAtPath);
        }

        let registry = ENVIRONMENTS.get_or_init(|| Mutex::new(HashMap::new()));
        let mut environments = registry
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(inner) = environments.get(&path).and_then(Weak::upgrade) {
            return Ok(Self { inner });
        }
        environments.remove(&path);

        restrict_permissions(&path, 0o700)?;
        let mut lock_options = fs::OpenOptions::new();
        lock_options
            .create(true)
            .truncate(false)
            .read(true)
            .write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            lock_options.mode(0o600);
        }
        let process_lock = lock_options.open(path.join("app.lock"))?;
        restrict_permissions(&path.join("app.lock"), 0o600)?;
        match process_lock.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => {
                return Err(StoreError::EnvironmentInUse);
            }
            Err(std::fs::TryLockError::Error(error)) => {
                return Err(StoreError::Io(error));
            }
        }

        let options = rocksdb_options();
        let db = DB::open(&options, &path)?;
        restrict_permissions(&path, 0o700)?;

        let core = Arc::new(StoreCore {
            db,
            path,
            _process_lock: process_lock,
            #[cfg(test)]
            fail_next_commit: std::sync::atomic::AtomicBool::new(false),
        });
        let inner = Arc::new(Inner {
            core,
            writer: OnceLock::new(),
        });
        environments.insert(inner.core.path.clone(), Arc::downgrade(&inner));
        Ok(Self { inner })
    }

    pub fn path(&self) -> &Path {
        &self.inner.core.path
    }

    /// Executes a short point-in-time read snapshot. Values returned by
    /// LocalStore::get are copied into transaction-owned arena storage and
    /// cannot outlive this closure.
    pub fn read<T, F>(&self, operation: F) -> Result<T, StoreError>
    where
        F: ReadOperation<T>,
    {
        let txn = ReadTransaction {
            snapshot: self.inner.core.db.snapshot(),
            arena: Bump::new(),
        };
        operation.run(&txn, self)
    }

    /// Executes a write operation against a snapshot plus an in-memory overlay.
    /// The single writer commits the overlay as one atomic RocksDB WriteBatch
    /// only after the operation closure succeeds.
    fn write_transaction<T>(
        &self,
        operation: &mut impl WriteOperation<T>,
    ) -> Result<T, WriteTransactionError> {
        let mut txn = WriteTransaction {
            snapshot: self.inner.core.db.snapshot(),
            arena: Bump::new(),
            mutations: BTreeMap::new(),
            mutation_bytes: 0,
            _store: PhantomData,
        };
        let value = operation
            .run(&mut txn, self)
            .map_err(WriteTransactionError::Operation)?;

        if !txn.mutations.is_empty() {
            let mut batch = WriteBatch::default();
            for ((database, key), value) in &txn.mutations {
                let physical_key =
                    physical_key(database, key).map_err(WriteTransactionError::Operation)?;
                match value {
                    Some(value) => batch.put(physical_key, value),
                    None => batch.delete(physical_key),
                }
            }
            let mut write_options = WriteOptions::default();
            // Keep WAL enabled for process-crash durability while avoiding per-batch
            // F_FULLFSYNC stalls on the single writer thread.
            write_options.disable_wal(false);
            write_options.set_sync(false);
            #[cfg(test)]
            if self
                .inner
                .core
                .fail_next_commit
                .swap(false, std::sync::atomic::Ordering::SeqCst)
            {
                return Err(WriteTransactionError::Commit(StoreError::Rejected {
                    code: "injected_commit_failure".to_owned(),
                    message: "injected by the LocalStore unit test".to_owned(),
                }));
            }
            self.inner
                .core
                .db
                .write_opt(batch, &write_options)
                .map_err(|error| WriteTransactionError::Commit(error.into()))?;
        }
        Ok(value)
    }

    /// Submits an atomic write to the environment's bounded FIFO writer queue.
    /// Primary records and their secondary indexes belong in the same closure.
    /// This future completes only after the RocksDB WriteBatch commits; bounded
    /// queue capacity provides async backpressure to producers.
    pub async fn write_async<F, T>(&self, operation: F) -> Result<T, Arc<StoreError>>
    where
        F: WriteOperation<T> + Send + 'static,
        T: Send + 'static,
    {
        // The bounded channel limits command count. A closure's heap captures
        // are opaque here, so queue memory is not byte-weighted; callers must
        // submit bounded pages. Staged key/value bytes are capped below.
        self.inner
            .writer
            .get_or_init(|| {
                WriteCoordinator::new(
                    Arc::clone(&self.inner.core),
                    WRITER_QUEUE_CAPACITY,
                    WRITER_MAX_BATCH,
                )
                .map_err(Arc::new)
            })
            .as_ref()
            .map_err(Arc::clone)?
            .submit(operation)
            .await
    }

    /// Imports or seeds a consistent group of records in one transaction.
    ///
    /// The closure can write durable records, identity-key allocator state,
    /// and any derived indexes through the same `WriteTransaction`; all of
    /// those writes commit together, or none do if the closure returns an
    /// error. The API intentionally exposes no RocksDB types. The mutation
    /// bound and FIFO writer behavior are the same as [`write_async`].
    pub async fn import_async<F, T>(&self, operation: F) -> Result<T, Arc<StoreError>>
    where
        F: WriteOperation<T> + Send + 'static,
        T: Send + 'static,
    {
        self.write_async(operation).await
    }

    pub fn get<'txn>(
        &self,
        txn: &'txn ReadTransaction<'_>,
        database: &'static str,
        key: &[u8],
    ) -> Result<Option<&'txn [u8]>, StoreError> {
        let physical_key = physical_key(database, key)?;
        let Some(value) = txn.snapshot.get_pinned(physical_key)? else {
            return Ok(None);
        };
        Ok(Some(txn.arena.alloc_slice_copy(value.as_ref())))
    }

    pub fn range(
        &self,
        txn: &ReadTransaction<'_>,
        database: &'static str,
        start: &[u8],
        end: &[u8],
        limit: usize,
    ) -> Result<Vec<(Vec<u8>, Vec<u8>)>, StoreError> {
        collect_snapshot_range(
            &txn.snapshot,
            database,
            start,
            end,
            false,
            limit.min(10_000),
        )
    }

    pub fn range_after(
        &self,
        txn: &ReadTransaction<'_>,
        database: &'static str,
        after: &[u8],
        end: &[u8],
        limit: usize,
    ) -> Result<Vec<(Vec<u8>, Vec<u8>)>, StoreError> {
        collect_snapshot_range(&txn.snapshot, database, after, end, true, limit.min(10_000))
    }

    pub fn get_for_update<'txn>(
        &self,
        txn: &'txn WriteTransaction<'_>,
        database: &'static str,
        key: &[u8],
    ) -> Result<Option<&'txn [u8]>, StoreError> {
        namespace_prefix(database)?;
        let store_key = (database, key.to_vec());
        if let Some(value) = txn.mutations.get(&store_key) {
            return Ok(value.as_deref());
        }
        let physical_key = physical_key(database, key)?;
        let Some(value) = txn.snapshot.get_pinned(physical_key)? else {
            return Ok(None);
        };
        Ok(Some(txn.arena.alloc_slice_copy(value.as_ref())))
    }

    pub fn range_for_update(
        &self,
        txn: &WriteTransaction<'_>,
        database: &'static str,
        start: &[u8],
        end: &[u8],
        limit: usize,
    ) -> Result<Vec<(Vec<u8>, Vec<u8>)>, StoreError> {
        self.range_for_update_inner(txn, database, start, end, false, limit)
    }

    pub fn range_after_for_update(
        &self,
        txn: &mut WriteTransaction<'_>,
        database: &'static str,
        after: &[u8],
        end: &[u8],
        limit: usize,
    ) -> Result<Vec<(Vec<u8>, Vec<u8>)>, StoreError> {
        self.range_for_update_inner(txn, database, after, end, true, limit)
    }

    fn range_for_update_inner(
        &self,
        txn: &WriteTransaction<'_>,
        database: &'static str,
        start: &[u8],
        end: &[u8],
        start_exclusive: bool,
        limit: usize,
    ) -> Result<Vec<(Vec<u8>, Vec<u8>)>, StoreError> {
        namespace_prefix(database)?;
        let output_limit = limit.min(10_000);
        if output_limit == 0 {
            return Ok(Vec::new());
        }
        let lower_bound = if start_exclusive {
            std::ops::Bound::Excluded((database, start.to_vec()))
        } else {
            std::ops::Bound::Included((database, start.to_vec()))
        };
        let overlay = txn
            .mutations
            .range((
                lower_bound,
                std::ops::Bound::Excluded((database, end.to_vec())),
            ))
            .collect::<Vec<_>>();
        let pending_deletes = overlay.iter().filter(|(_, value)| value.is_none()).count();
        // At most one base row can be hidden per pending deletion. Reading a
        // limit plus deletion-count of base rows is enough to return the first
        // limit rows after merging, while remaining bounded by the overlay.
        let base_limit = output_limit.saturating_add(pending_deletes);
        let base_rows = collect_snapshot_range(
            &txn.snapshot,
            database,
            start,
            end,
            start_exclusive,
            base_limit,
        )?;
        let mut merged = BTreeMap::<Vec<u8>, Vec<u8>>::new();
        for (key, value) in base_rows {
            merged.insert(key, value);
        }
        for ((_, key), value) in overlay {
            match value {
                Some(value) => {
                    merged.insert(key.clone(), value.clone());
                }
                None => {
                    merged.remove(key);
                }
            }
        }
        Ok(merged.into_iter().take(output_limit).collect())
    }

    pub fn put(
        &self,
        txn: &mut WriteTransaction<'_>,
        database: &'static str,
        key: &[u8],
        value: &[u8],
    ) -> Result<(), StoreError> {
        namespace_prefix(database)?;
        validate_key(key)?;
        let store_key = (database, key.to_vec());
        ensure_mutation_count(txn, &store_key, value.len())?;
        txn.mutation_bytes = next_mutation_bytes(txn, &store_key, Some(value))?;
        txn.mutations.insert(store_key, Some(value.to_vec()));
        Ok(())
    }

    pub fn delete(
        &self,
        txn: &mut WriteTransaction<'_>,
        database: &'static str,
        key: &[u8],
    ) -> Result<bool, StoreError> {
        namespace_prefix(database)?;
        validate_key(key)?;
        let store_key = (database, key.to_vec());
        let existed = match txn.mutations.get(&store_key) {
            Some(value) => value.is_some(),
            None => self.get_for_update(txn, database, key)?.is_some(),
        };
        ensure_mutation_count(txn, &store_key, 0)?;
        txn.mutation_bytes = next_mutation_bytes(txn, &store_key, None)?;
        txn.mutations.insert(store_key, None);
        Ok(existed)
    }

    /// Deletes a bounded key range by staging individual tombstones. The
    /// overlay makes this visible to later reads in the same write closure.
    pub fn delete_range(
        &self,
        txn: &mut WriteTransaction<'_>,
        database: &'static str,
        start: &[u8],
        end: &[u8],
        max_count: usize,
    ) -> Result<usize, StoreError> {
        let keys = self
            .range_for_update(txn, database, start, end, max_count)?
            .into_iter()
            .map(|(key, _)| key)
            .collect::<Vec<_>>();
        for key in &keys {
            self.delete(txn, database, key)?;
        }
        Ok(keys.len())
    }
}

fn ensure_mutation_count(
    txn: &WriteTransaction<'_>,
    store_key: &(&'static str, Vec<u8>),
    value_bytes: usize,
) -> Result<(), StoreError> {
    if !txn.mutations.contains_key(store_key) && txn.mutations.len() >= MAX_TRANSACTION_MUTATIONS {
        return Err(StoreError::WriteTooLarge {
            namespace: store_key.0,
            key_bytes: store_key.1.len(),
            value_bytes,
            transaction_bytes: txn.mutation_bytes,
            projected_mutations: txn.mutations.len().saturating_add(1),
            limit_kind: "mutation_count",
            limit_value: MAX_TRANSACTION_MUTATIONS,
        });
    }
    Ok(())
}

fn next_mutation_bytes(
    txn: &WriteTransaction<'_>,
    store_key: &(&'static str, Vec<u8>),
    value: Option<&[u8]>,
) -> Result<usize, StoreError> {
    let current = txn
        .mutations
        .get(store_key)
        .map(|existing| mutation_size(store_key.0, &store_key.1, existing.as_deref()))
        .unwrap_or_default();
    let next = txn
        .mutation_bytes
        .saturating_sub(current)
        .saturating_add(mutation_size(store_key.0, &store_key.1, value));
    if next > MAX_TRANSACTION_BYTES {
        let additional_mutation = if txn.mutations.contains_key(store_key) {
            0
        } else {
            1
        };
        let projected_mutations = txn.mutations.len().saturating_add(additional_mutation);
        return Err(StoreError::WriteTooLarge {
            namespace: store_key.0,
            key_bytes: store_key.1.len(),
            value_bytes: value.map_or(0, |value| value.len()),
            transaction_bytes: next,
            projected_mutations,
            limit_kind: "transaction_bytes",
            limit_value: MAX_TRANSACTION_BYTES,
        });
    }
    Ok(next)
}

fn mutation_size(database: &str, key: &[u8], value: Option<&[u8]>) -> usize {
    64usize
        .saturating_add(database.len())
        .saturating_add(key.len())
        .saturating_add(value.map_or(0, <[u8]>::len))
}

fn rocksdb_options() -> Options {
    let cache = BLOCK_CACHE.get_or_init(|| Cache::new_lru_cache(BLOCK_CACHE_BYTES));
    let write_buffer_manager = WRITE_BUFFER_MANAGER.get_or_init(|| {
        WriteBufferManager::new_write_buffer_manager_with_cache(
            MEMTABLE_BUDGET_BYTES,
            true,
            cache.clone(),
        )
    });

    let mut block_options = BlockBasedOptions::default();
    block_options.set_block_size(4 * 1024);
    block_options.set_block_cache(cache);
    block_options.set_cache_index_and_filter_blocks(true);
    block_options.set_pin_l0_filter_and_index_blocks_in_cache(true);

    let mut options = Options::default();
    options.create_if_missing(true);
    options.set_block_based_table_factory(&block_options);
    options.set_write_buffer_manager(write_buffer_manager);
    options.set_write_buffer_size(WRITE_BUFFER_BYTES);
    options.set_max_write_buffer_number(2);
    options.set_db_write_buffer_size(MEMTABLE_BUDGET_BYTES);
    options.set_max_background_jobs(1);
    options.set_max_subcompactions(1);
    options.set_max_open_files(512);
    options.set_keep_log_file_num(2);
    options.set_compression_type(DBCompressionType::None);
    options.set_allow_mmap_reads(false);
    options.set_allow_mmap_writes(false);
    options
}

fn namespace_prefix(database: &'static str) -> Result<Vec<u8>, StoreError> {
    if !DATABASE_NAMES.contains(&database) {
        return Err(StoreError::UnknownDatabase(database));
    }
    let name = database.as_bytes();
    let name_len = u16::try_from(name.len()).map_err(|_| StoreError::UnknownDatabase(database))?;
    let mut prefix = Vec::with_capacity(3 + name.len());
    prefix.push(0x01);
    prefix.extend_from_slice(&name_len.to_be_bytes());
    prefix.extend_from_slice(name);
    Ok(prefix)
}

fn physical_key(database: &'static str, key: &[u8]) -> Result<Vec<u8>, StoreError> {
    let mut physical = namespace_prefix(database)?;
    physical.extend_from_slice(key);
    Ok(physical)
}

fn in_range(key: &[u8], start: &[u8], end: &[u8], start_exclusive: bool) -> bool {
    let above_start = if start_exclusive {
        key > start
    } else {
        key >= start
    };
    above_start && key < end
}

fn collect_snapshot_range(
    snapshot: &SnapshotWithThreadMode<'_, DB>,
    database: &'static str,
    start: &[u8],
    end: &[u8],
    start_exclusive: bool,
    limit: usize,
) -> Result<Vec<(Vec<u8>, Vec<u8>)>, StoreError> {
    let prefix = namespace_prefix(database)?;
    if end <= start || limit == 0 {
        return Ok(Vec::new());
    }

    let mut physical_start = prefix.clone();
    physical_start.extend_from_slice(start);
    let mut rows = Vec::with_capacity(limit.min(128));
    let iterator = snapshot.iterator(IteratorMode::From(&physical_start, Direction::Forward));
    for entry in iterator {
        let (physical, value) = entry?;
        if !physical.starts_with(&prefix) {
            break;
        }
        let key = &physical[prefix.len()..];
        if key >= end {
            break;
        }
        if !in_range(key, start, end, start_exclusive) {
            continue;
        }
        rows.push((key.to_vec(), value.to_vec()));
        if rows.len() >= limit {
            break;
        }
    }
    Ok(rows)
}

/// Bounded, FIFO writer actor. Its dedicated OS thread sleeps in
/// `blocking_recv` when idle and drains only operations already queued, so it
/// adds no permanent polling timer or artificial batching delay. FIFO ordering
/// provides causal fairness between interactive, realtime, and sync writes;
/// callers should submit a sync page as one bounded batch instead of flooding
/// the queue with one command per record.
#[derive(Clone)]
pub struct WriteCoordinator {
    inner: Arc<WriterInner>,
}

struct WriterInner {
    sender: Mutex<Option<mpsc::Sender<Box<dyn WriteCommand>>>>,
    worker: Mutex<Option<JoinHandle<()>>>,
    #[cfg(test)]
    drop_started: Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for WriterInner {
    fn drop(&mut self) {
        self.sender
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        #[cfg(test)]
        self.drop_started
            .store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(worker) = self
            .worker
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            if worker.thread().id() != thread::current().id() {
                let _ = worker.join();
            }
        }
    }
}

trait WriteCommand: Send {
    fn apply(
        &mut self,
        txn: &mut WriteTransaction<'_>,
        store: &LocalStore,
    ) -> Result<(), StoreError>;
    fn finish(self: Box<Self>, result: Result<(), Arc<StoreError>>);
}

struct TypedWriteCommand<F, T> {
    operation: F,
    value: Option<T>,
    response: oneshot::Sender<Result<T, Arc<StoreError>>>,
}

impl<F, T> WriteCommand for TypedWriteCommand<F, T>
where
    F: WriteOperation<T> + Send + 'static,
    T: Send + 'static,
{
    fn apply(
        &mut self,
        txn: &mut WriteTransaction<'_>,
        store: &LocalStore,
    ) -> Result<(), StoreError> {
        self.value = Some(self.operation.run(txn, store)?);
        Ok(())
    }

    fn finish(self: Box<Self>, result: Result<(), Arc<StoreError>>) {
        let response = match result {
            Ok(()) => self
                .value
                .map(Ok)
                .unwrap_or_else(|| Err(Arc::new(StoreError::WriterClosed))),
            Err(error) => Err(error),
        };
        let _ = self.response.send(response);
    }
}

impl WriteCoordinator {
    fn new(
        core: Arc<StoreCore>,
        queue_capacity: usize,
        max_batch: usize,
    ) -> Result<Self, StoreError> {
        let (sender, mut receiver) = mpsc::channel::<Box<dyn WriteCommand>>(queue_capacity.max(1));
        let max_batch = max_batch.clamp(1, 128);
        let worker = thread::Builder::new()
            .name("superior-rocksdb-writer".to_owned())
            .spawn(move || {
                while let Some(first) = receiver.blocking_recv() {
                    // Keep RocksDB and its process lock alive while accepted
                    // commands drain after the final public handle is dropped.
                    let store = LocalStore {
                        inner: Arc::new(Inner {
                            core: Arc::clone(&core),
                            writer: OnceLock::new(),
                        }),
                    };
                    let mut batch = Vec::with_capacity(max_batch);
                    batch.push(first);
                    while batch.len() < max_batch {
                        match receiver.try_recv() {
                            Ok(command) => batch.push(command),
                            Err(_) => break,
                        }
                    }

                    let mut batch_operation =
                        |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                            for command in &mut batch {
                                command.apply(txn, store)?;
                            }
                            Ok(())
                        };
                    match store.write_transaction(&mut batch_operation) {
                        Ok(()) => {
                            for command in batch {
                                command.finish(Ok(()));
                            }
                        }
                        Err(WriteTransactionError::Commit(error)) => {
                            // A commit error can have an uncertain durable
                            // outcome. Never replay these commands.
                            let error = Arc::new(error);
                            for command in batch {
                                command.finish(Err(Arc::clone(&error)));
                            }
                        }
                        Err(WriteTransactionError::Operation(_)) => {
                            // A single rejected operation must not make
                            // unrelated callers in the same micro-batch fail.
                            // The combined txn has rolled back, so replay each
                            // storage-only, replay-safe closure in FIFO order
                            // and commit valid operations independently.
                            for mut command in batch {
                                let mut single_operation =
                                    |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                                        command.apply(txn, store)
                                    };
                                let result = store
                                    .write_transaction(&mut single_operation)
                                    .map_err(|error| Arc::new(error.into_store_error()));
                                command.finish(result);
                            }
                        }
                    }
                }
            })?;

        Ok(Self {
            inner: Arc::new(WriterInner {
                sender: Mutex::new(Some(sender)),
                worker: Mutex::new(Some(worker)),
                #[cfg(test)]
                drop_started: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            }),
        })
    }

    #[cfg(test)]
    fn queued_commands(&self) -> usize {
        self.inner
            .sender
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .map(|sender| sender.max_capacity() - sender.capacity())
            .unwrap_or(0)
    }

    #[cfg(test)]
    fn drop_started_signal(&self) -> Arc<std::sync::atomic::AtomicBool> {
        Arc::clone(&self.inner.drop_started)
    }

    /// Applies one operation and resolves only after the containing RocksDB
    /// batch commits. Queue capacity provides async backpressure.
    pub async fn submit<F, T>(&self, operation: F) -> Result<T, Arc<StoreError>>
    where
        F: WriteOperation<T> + Send + 'static,
        T: Send + 'static,
    {
        let (response, receiver) = oneshot::channel();
        let command = Box::new(TypedWriteCommand {
            operation,
            value: None,
            response,
        });
        let sender = self
            .inner
            .sender
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .cloned()
            .ok_or_else(|| {
                eprintln!("[rocksdb-writer] submit failed: sender closed (WriterClosed)");
                Arc::new(StoreError::WriterClosed)
            })?;
        sender.send(command).await.map_err(|_| {
            eprintln!("[rocksdb-writer] submit failed: writer channel dropped (WriterClosed)");
            Arc::new(StoreError::WriterClosed)
        })?;
        receiver.await.map_err(|_| {
            eprintln!("[rocksdb-writer] submit failed: writer response dropped (WriterClosed)");
            Arc::new(StoreError::WriterClosed)
        })?
    }
}

/// Writes a self-describing record so tagged message blocks, optional fields,
/// and provider JSON values round-trip through Serde.
pub fn encode_record<T: Serialize>(value: &T) -> Result<Vec<u8>, StoreError> {
    let mut encoded = RECORD_FORMAT_VERSION.to_be_bytes().to_vec();
    serde_json::to_writer(&mut encoded, value).map_err(StoreError::JsonCodec)?;
    Ok(encoded)
}

pub fn decode_record<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, StoreError> {
    let Some(header) = bytes.get(..2) else {
        return Err(StoreError::UnsupportedRecordVersion(0));
    };
    let version = u16::from_be_bytes([header[0], header[1]]);
    match version {
        BINCODE_RECORD_VERSION => Ok(bincode::deserialize(&bytes[2..])?),
        RECORD_FORMAT_VERSION => serde_json::from_slice(&bytes[2..]).map_err(StoreError::JsonCodec),
        _ => Err(StoreError::UnsupportedRecordVersion(version)),
    }
}

/// Encodes a signed integer so its bytewise order matches numeric ascending
/// order. Use [`descending_i64`] when an index needs recent-first ordering.
pub fn sortable_i64(value: i64) -> [u8; 8] {
    ((value as u64) ^ (1_u64 << 63)).to_be_bytes()
}

pub fn descending_i64(value: i64) -> [u8; 8] {
    let mut bytes = sortable_i64(value);
    bytes.iter_mut().for_each(|byte| *byte = !*byte);
    bytes
}

/// Adds a delimiter-safe string component to a composite key. Zero bytes are
/// escaped, so values cannot collide with either the component terminator or
/// another component. The resulting component preserves bytewise lexical order.
pub fn push_string_component(output: &mut Vec<u8>, value: &str) {
    for byte in value.as_bytes() {
        if *byte == 0 {
            output.extend_from_slice(&[0, 0xff]);
        } else {
            output.push(*byte);
        }
    }
    output.extend_from_slice(&[0, 0]);
}

pub fn conversation_message_key(chat_id: &str, timestamp_ms: i64, message_id: &str) -> Vec<u8> {
    let mut key = Vec::with_capacity(chat_id.len() + message_id.len() + 12);
    push_string_component(&mut key, chat_id);
    key.extend_from_slice(&descending_i64(timestamp_ms));
    push_string_component(&mut key, message_id);
    key
}

pub fn validate_key(key: &[u8]) -> Result<(), StoreError> {
    // Preserve the historical key bound so existing repository key encodings
    // remain valid and unusually large provider identifiers use explicit hashes.
    if key.is_empty() || key.len() > 480 {
        return Err(StoreError::InvalidKey);
    }
    Ok(())
}

fn contains_lmdb_files(path: &Path) -> bool {
    path.join("data.mdb").exists() || path.join("lock.mdb").exists()
}

#[cfg(unix)]
fn restrict_permissions(path: &Path, mode: u32) -> Result<(), StoreError> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    Ok(())
}

#[cfg(not(unix))]
fn restrict_permissions(_path: &Path, _mode: u32) -> Result<(), StoreError> {
    // Windows inherits the account-data directory ACL; no process-wide ACL
    // mutation is performed by the persistence adapter.
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejecting_lmdb_directory_leaves_original_files_unchanged() {
        let temp = tempfile::tempdir().expect("temp dir");
        let legacy = temp.path().join("legacy-lmdb");
        fs::create_dir(&legacy).expect("create legacy directory");
        fs::write(legacy.join("data.mdb"), b"legacy data contents").expect("write data.mdb");
        fs::write(legacy.join("lock.mdb"), b"legacy lock contents").expect("write lock.mdb");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&legacy, fs::Permissions::from_mode(0o755))
                .expect("set legacy directory permissions");
        }

        let snapshot = || {
            let mut files = fs::read_dir(&legacy)
                .expect("list legacy directory")
                .map(|entry| {
                    let entry = entry.expect("read directory entry");
                    (
                        entry.file_name().to_string_lossy().into_owned(),
                        fs::read(entry.path()).expect("read legacy file"),
                    )
                })
                .collect::<Vec<_>>();
            files.sort_by(|left, right| left.0.cmp(&right.0));
            files
        };
        let files_before = snapshot();
        #[cfg(unix)]
        let mode_before = {
            use std::os::unix::fs::PermissionsExt;
            fs::metadata(&legacy)
                .expect("read legacy directory metadata")
                .permissions()
                .mode()
                & 0o777
        };

        assert!(matches!(
            LocalStore::open(&legacy),
            Err(StoreError::LegacyStoreAtPath)
        ));

        assert_eq!(snapshot(), files_before);
        assert!(!legacy.join("app.lock").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode_after = fs::metadata(&legacy)
                .expect("read legacy directory metadata after rejection")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode_after, mode_before);
        }
    }

    async fn wait_for_queued_commands(store: &LocalStore, expected: usize) {
        let coordinator = store
            .inner
            .writer
            .get()
            .expect("writer initialized")
            .as_ref()
            .expect("writer started");
        for _ in 0..10_000 {
            if coordinator.queued_commands() >= expected {
                return;
            }
            tokio::task::yield_now().await;
        }
        panic!("writer did not accept {expected} queued commands");
    }

    #[test]
    fn sortable_keys_keep_signed_numeric_and_recent_first_order() {
        let ascending = [-20_i64, -1, 0, 1, 20]
            .map(sortable_i64)
            .map(|bytes| bytes.to_vec());
        let mut sorted_ascending = ascending.clone();
        sorted_ascending.sort();
        assert_eq!(ascending.as_slice(), sorted_ascending.as_slice());

        assert!(descending_i64(20) < descending_i64(1));
        assert!(descending_i64(1) < descending_i64(-1));

        let recent = conversation_message_key("chat", 20, "a");
        let older = conversation_message_key("chat", 10, "z");
        let other_chat = conversation_message_key("other", 100, "a");
        assert!(recent < older);
        assert!(older < other_chat);
    }

    #[test]
    fn composite_string_components_escape_nul_and_delimiters() {
        let mut first = Vec::new();
        push_string_component(&mut first, "ab\0c");
        push_string_component(&mut first, "d");
        let mut second = Vec::new();
        push_string_component(&mut second, "ab");
        push_string_component(&mut second, "c\0d");
        assert_ne!(first, second);
    }

    #[test]
    fn records_keep_explicit_version_and_legacy_codec() {
        let encoded = encode_record(&(42_u64, "persisted")).expect("encode");
        assert_eq!(&encoded[..2], &RECORD_FORMAT_VERSION.to_be_bytes());
        let decoded: (u64, String) = decode_record(&encoded).expect("decode");
        assert_eq!(decoded, (42, "persisted".to_owned()));
        assert!(matches!(
            decode_record::<String>(&[0, 99]),
            Err(StoreError::UnsupportedRecordVersion(99))
        ));

        let mut legacy = BINCODE_RECORD_VERSION.to_be_bytes().to_vec();
        legacy.extend_from_slice(&bincode::serialize(&"legacy").expect("legacy encode"));
        let decoded: String = decode_record(&legacy).expect("legacy decode");
        assert_eq!(decoded, "legacy");
    }

    #[tokio::test]
    async fn namespace_prefixes_are_binary_safe_and_ranges_stay_isolated() {
        let temp = tempfile::tempdir().expect("temp dir");
        let store = LocalStore::open(temp.path().join("account.rocksdb")).expect("open");
        store
            .write_async(|txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                for key in [b"a".as_slice(), b"b", b"c"] {
                    store.put(txn, "metadata", key, key)?;
                }
                store.put(txn, "conversations", b"a", b"chat-a")?;
                store.put(txn, "metadata", b"\0binary\xff", b"binary-value")?;
                Ok(())
            })
            .await
            .expect("seed");

        let rows = store
            .read(|txn: &ReadTransaction<'_>, store: &LocalStore| {
                let metadata = store.range(txn, "metadata", b"b", b"d", 10)?;
                let after = store.range_after(txn, "metadata", b"b", b"d", 10)?;
                let same_key_other_namespace =
                    store.get(txn, "conversations", b"a")?.map(<[u8]>::to_vec);
                let binary = store
                    .get(txn, "metadata", b"\0binary\xff")?
                    .map(<[u8]>::to_vec);
                Ok((metadata, after, same_key_other_namespace, binary))
            })
            .expect("read");
        assert_eq!(
            rows.0,
            vec![
                (b"b".to_vec(), b"b".to_vec()),
                (b"c".to_vec(), b"c".to_vec())
            ]
        );
        assert_eq!(rows.1, vec![(b"c".to_vec(), b"c".to_vec())]);
        assert_eq!(rows.2.as_deref(), Some(&b"chat-a"[..]));
        assert_eq!(rows.3.as_deref(), Some(&b"binary-value"[..]));
    }

    #[tokio::test]
    async fn failed_import_rolls_back_primary_identity_and_index_mutations() {
        let temp = tempfile::tempdir().expect("temp dir");
        let store = LocalStore::open(temp.path().join("rollback.rocksdb")).expect("open");
        let result = store
            .import_async(
                |txn: &mut WriteTransaction<'_>, store: &LocalStore| -> Result<(), StoreError> {
                    store.put(txn, "conversations", b"chat-1", b"primary")?;
                    store.put(txn, "identity_keys", b"chat:chat-1", b"allocated-17")?;
                    store.put(txn, "conversations_by_activity", &[b'x'; 481], b"secondary")?;
                    Ok(())
                },
            )
            .await;
        assert!(matches!(
            result,
            Err(error) if matches!(error.as_ref(), StoreError::InvalidKey)
        ));

        store
            .read(|txn: &ReadTransaction<'_>, store: &LocalStore| {
                assert_eq!(store.get(txn, "conversations", b"chat-1")?, None);
                assert_eq!(store.get(txn, "identity_keys", b"chat:chat-1")?, None);
                assert_eq!(
                    store.get(txn, "conversations_by_activity", &[b'x'; 481])?,
                    None
                );
                Ok(())
            })
            .expect("read after rollback");
    }

    #[tokio::test]
    async fn transaction_byte_limit_rejects_the_whole_operation() {
        let temp = tempfile::tempdir().expect("temp dir");
        let store = LocalStore::open(temp.path().join("byte-limit.rocksdb")).expect("open");
        let oversized = vec![b'x'; MAX_TRANSACTION_BYTES];
        let result = store
            .write_async(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                store.put(txn, "metadata", b"must-rollback", b"staged")?;
                store.put(txn, "metadata", b"oversized", &oversized)?;
                Ok(())
            })
            .await;
        assert!(matches!(
            result,
            Err(error) if matches!(error.as_ref(), StoreError::WriteTooLarge { .. })
        ));

        store
            .read(|txn: &ReadTransaction<'_>, store: &LocalStore| {
                assert_eq!(store.get(txn, "metadata", b"must-rollback")?, None);
                assert_eq!(store.get(txn, "metadata", b"oversized")?, None);
                Ok(())
            })
            .expect("read after rejected write");
    }

    #[tokio::test]
    async fn replacing_a_key_replaces_its_byte_charge() {
        let temp = tempfile::tempdir().expect("temp dir");
        let store = LocalStore::open(temp.path().join("byte-accounting.rocksdb")).expect("open");
        let large = vec![b'x'; 4096];
        store
            .write_async(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                store.put(txn, "metadata", b"key", &large)?;
                let before = txn.mutation_bytes;
                store.put(txn, "metadata", b"key", b"tiny")?;
                assert!(txn.mutation_bytes < before);
                assert_eq!(
                    txn.mutation_bytes,
                    mutation_size("metadata", b"key", Some(b"tiny"))
                );
                assert_eq!(txn.mutations.len(), 1);
                Ok(())
            })
            .await
            .expect("commit byte-accounted replacement");
    }

    #[test]
    fn mutation_count_limit_allows_rewrites_but_rejects_a_new_key() {
        let temp = tempfile::tempdir().expect("temp dir");
        let store = LocalStore::open(temp.path().join("mutation-limit.rocksdb")).expect("open");
        let mut mutations = BTreeMap::new();
        for index in 0..MAX_TRANSACTION_MUTATIONS {
            mutations.insert(("metadata", (index as u64).to_be_bytes().to_vec()), None);
        }
        let txn = WriteTransaction {
            snapshot: store.inner.core.db.snapshot(),
            arena: Bump::new(),
            mutations,
            mutation_bytes: 0,
            _store: PhantomData,
        };
        let existing = ("metadata", 0_u64.to_be_bytes().to_vec());
        let new_key = ("metadata", u64::MAX.to_be_bytes().to_vec());
        assert!(ensure_mutation_count(&txn, &existing).is_ok());
        assert!(matches!(
            ensure_mutation_count(&txn, &new_key),
            Err(StoreError::WriteTooLarge { .. })
        ));
    }

    #[tokio::test]
    async fn commit_error_is_returned_without_replaying_the_operation() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let temp = tempfile::tempdir().expect("temp dir");
        let store = LocalStore::open(temp.path().join("commit-error.rocksdb")).expect("open");
        store
            .inner
            .core
            .fail_next_commit
            .store(true, Ordering::SeqCst);
        let calls = Arc::new(AtomicUsize::new(0));
        let operation_calls = Arc::clone(&calls);
        let result = store
            .write_async(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                operation_calls.fetch_add(1, Ordering::SeqCst);
                store.put(txn, "metadata", b"uncertain", b"must-not-replay")?;
                Ok(())
            })
            .await;
        assert!(matches!(
            result,
            Err(error) if matches!(error.as_ref(), StoreError::Rejected { code, .. } if code == "injected_commit_failure")
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        store
            .read(|txn: &ReadTransaction<'_>, store: &LocalStore| {
                assert_eq!(store.get(txn, "metadata", b"uncertain")?, None);
                Ok(())
            })
            .expect("read after failed commit");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn operation_error_falls_back_in_fifo_order_and_is_replay_safe() {
        use std::sync::{
            Barrier,
            atomic::{AtomicUsize, Ordering},
            mpsc,
        };

        let temp = tempfile::tempdir().expect("temp dir");
        let store = LocalStore::open(temp.path().join("operation-error.rocksdb")).expect("open");
        let barrier = Arc::new(Barrier::new(2));
        let (started_tx, started_rx) = mpsc::channel();
        let blocking_store = store.clone();
        let blocking_barrier = Arc::clone(&barrier);
        let blocking = tokio::spawn(async move {
            blocking_store
                .write_async(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                    let _ = started_tx.send(());
                    blocking_barrier.wait();
                    store.put(txn, "metadata", b"first", b"committed")?;
                    Ok(())
                })
                .await
        });
        tokio::task::spawn_blocking(move || started_rx.recv().expect("writer started"))
            .await
            .expect("wait for writer");

        let invalid_calls = Arc::new(AtomicUsize::new(0));
        let operation_calls = Arc::clone(&invalid_calls);
        let invalid_store = store.clone();
        let invalid = tokio::spawn(async move {
            invalid_store
                .write_async(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                    operation_calls.fetch_add(1, Ordering::SeqCst);
                    store.put(txn, "metadata", b"partial", b"rolled-back")?;
                    store.put(txn, "metadata", &[b'x'; 481], b"invalid")?;
                    Ok(())
                })
                .await
        });
        let valid_store = store.clone();
        let valid = tokio::spawn(async move {
            valid_store
                .write_async(|txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                    store.put(txn, "metadata", b"last", b"committed")?;
                    Ok(())
                })
                .await
        });
        wait_for_queued_commands(&store, 2).await;
        barrier.wait();

        blocking
            .await
            .expect("join blocker")
            .expect("commit blocker");
        assert!(matches!(
            invalid.await.expect("join invalid"),
            Err(error) if matches!(error.as_ref(), StoreError::InvalidKey)
        ));
        valid.await.expect("join valid").expect("commit valid");
        assert_eq!(invalid_calls.load(Ordering::SeqCst), 2);

        store
            .read(|txn: &ReadTransaction<'_>, store: &LocalStore| {
                assert_eq!(
                    store.get(txn, "metadata", b"first")?,
                    Some(&b"committed"[..])
                );
                assert_eq!(store.get(txn, "metadata", b"partial")?, None);
                assert_eq!(
                    store.get(txn, "metadata", b"last")?,
                    Some(&b"committed"[..])
                );
                Ok(())
            })
            .expect("read recovered commands");
    }

    #[tokio::test]
    async fn import_commits_identity_allocation_and_derived_indexes_together() {
        let temp = tempfile::tempdir().expect("temp dir");
        let store = LocalStore::open(temp.path().join("import.rocksdb")).expect("open");
        store
            .import_async(|txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                store.put(
                    txn,
                    "conversations",
                    b"chat-17",
                    &encode_record(&"chat payload")?,
                )?;
                store.put(
                    txn,
                    "identity_keys",
                    b"chat:chat-17",
                    &encode_record(&17_u64)?,
                )?;
                store.put(
                    txn,
                    "conversations_by_id",
                    b"chat-17",
                    &encode_record(&"chat-17")?,
                )?;
                Ok(())
            })
            .await
            .expect("import commit");

        store
            .read(|txn: &ReadTransaction<'_>, store: &LocalStore| {
                assert_eq!(
                    decode_record::<String>(store.get(txn, "conversations", b"chat-17")?.unwrap())?,
                    "chat payload"
                );
                assert_eq!(
                    decode_record::<u64>(
                        store.get(txn, "identity_keys", b"chat:chat-17")?.unwrap()
                    )?,
                    17
                );
                assert_eq!(
                    decode_record::<String>(
                        store.get(txn, "conversations_by_id", b"chat-17")?.unwrap()
                    )?,
                    "chat-17"
                );
                Ok(())
            })
            .expect("verify imported records");
    }

    #[tokio::test]
    async fn write_overlay_supports_read_your_writes_ranges_and_deletes() {
        let temp = tempfile::tempdir().expect("temp dir");
        let store = LocalStore::open(temp.path().join("overlay.rocksdb")).expect("open");
        store
            .write_async(|txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                store.put(txn, "metadata", b"a", b"old-a")?;
                store.put(txn, "metadata", b"c", b"old-c")?;
                Ok(())
            })
            .await
            .expect("seed");

        store
            .write_async(|txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                store.put(txn, "metadata", b"b", b"new-b")?;
                store.put(txn, "metadata", b"z", b"upper-bound")?;
                store.put(txn, "conversations", b"b", b"other-namespace")?;
                assert_eq!(
                    store.get_for_update(txn, "metadata", b"b")?,
                    Some(&b"new-b"[..])
                );
                assert!(store.delete(txn, "metadata", b"a")?);
                let rows = store.range_for_update(txn, "metadata", b"a", b"z", 10)?;
                assert_eq!(
                    rows,
                    vec![
                        (b"b".to_vec(), b"new-b".to_vec()),
                        (b"c".to_vec(), b"old-c".to_vec())
                    ]
                );
                let after = store.range_after_for_update(txn, "metadata", b"b", b"z", 10)?;
                assert_eq!(after, vec![(b"c".to_vec(), b"old-c".to_vec())]);
                Ok(())
            })
            .await
            .expect("commit overlay");

        store
            .read(|txn: &ReadTransaction<'_>, store: &LocalStore| {
                assert_eq!(store.get(txn, "metadata", b"a")?, None);
                assert_eq!(store.get(txn, "metadata", b"b")?, Some(&b"new-b"[..]));
                Ok(())
            })
            .expect("read committed state");
    }

    #[tokio::test]
    async fn ordered_ranges_follow_encoded_timestamp_order() {
        let temp = tempfile::tempdir().expect("temp dir");
        let store = LocalStore::open(temp.path().join("ordering.rocksdb")).expect("open");
        store
            .write_async(|txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                for timestamp in [-2_i64, 0, 7] {
                    let key = descending_i64(timestamp);
                    store.put(txn, "messages_by_chat_timestamp", &key, &key)?;
                }
                Ok(())
            })
            .await
            .expect("seed");
        let rows = store
            .read(|txn: &ReadTransaction<'_>, store: &LocalStore| {
                store.range(txn, "messages_by_chat_timestamp", b"", &[0xff], 10)
            })
            .expect("range");
        let observed = rows.iter().map(|(key, _)| key.clone()).collect::<Vec<_>>();
        assert_eq!(
            observed,
            vec![
                descending_i64(7).to_vec(),
                descending_i64(0).to_vec(),
                descending_i64(-2).to_vec(),
            ]
        );
    }

    #[tokio::test]
    async fn database_reopens_with_committed_data() {
        let temp = tempfile::tempdir().expect("temp dir");
        let path = temp.path().join("reopen.rocksdb");
        {
            let store = LocalStore::open(&path).expect("open");
            store
                .write_async(|txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                    store.put(txn, "metadata", b"persist", b"after-reopen")?;
                    Ok(())
                })
                .await
                .expect("commit");
        }

        let reopened = LocalStore::open(&path).expect("reopen");
        reopened
            .read(|txn: &ReadTransaction<'_>, store: &LocalStore| {
                assert_eq!(
                    store.get(txn, "metadata", b"persist")?,
                    Some(&b"after-reopen"[..])
                );
                Ok(())
            })
            .expect("read reopened data");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_writers_are_fifo_and_do_not_lose_updates() {
        let temp = tempfile::tempdir().expect("temp dir");
        let store = LocalStore::open(temp.path().join("concurrent.rocksdb")).expect("open");
        let writers = (0..48)
            .map(|_| {
                let store = store.clone();
                tokio::spawn(async move {
                    store
                        .write_async(|txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                            let current = store
                                .get_for_update(txn, "metadata", b"counter")?
                                .map(decode_record::<u64>)
                                .transpose()?
                                .unwrap_or(0);
                            store.put(
                                txn,
                                "metadata",
                                b"counter",
                                &encode_record(&(current + 1))?,
                            )?;
                            Ok(())
                        })
                        .await
                })
            })
            .collect::<Vec<_>>();
        for writer in writers {
            writer.await.expect("join writer").expect("commit writer");
        }

        let count = store
            .read(|txn: &ReadTransaction<'_>, store: &LocalStore| {
                let Some(value) = store.get(txn, "metadata", b"counter")? else {
                    return Ok(0);
                };
                decode_record::<u64>(value)
            })
            .expect("read counter");
        assert_eq!(count, 48);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn dropping_last_store_handle_drains_accepted_writes() {
        use std::sync::{Barrier, mpsc};

        let temp = tempfile::tempdir().expect("temp dir");
        let path = temp.path().join("drop-drain.rocksdb");
        let store = LocalStore::open(&path).expect("open");
        let barrier = Arc::new(Barrier::new(2));
        let (started_tx, started_rx) = mpsc::channel();
        let first_store = store.clone();
        let first_barrier = Arc::clone(&barrier);
        let first = tokio::spawn(async move {
            first_store
                .write_async(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                    let _ = started_tx.send(());
                    first_barrier.wait();
                    store.put(txn, "metadata", b"in-flight", b"committed")?;
                    Ok(())
                })
                .await
        });
        tokio::task::spawn_blocking(move || started_rx.recv().expect("writer started"))
            .await
            .expect("wait for writer");

        let second_store = store.clone();
        let second = tokio::spawn(async move {
            second_store
                .write_async(|txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                    store.put(txn, "metadata", b"queued", b"committed")?;
                    Ok(())
                })
                .await
        });
        wait_for_queued_commands(&store, 1).await;
        let drop_started = store
            .inner
            .writer
            .get()
            .expect("writer initialized")
            .as_ref()
            .expect("writer started")
            .drop_started_signal();

        // Cancel both waiters after their commands were accepted. The final
        // public handle must close the sender and drain the actor before DB/LOCK
        // ownership is released.
        first.abort();
        second.abort();
        let _ = first.await;
        let _ = second.await;
        let (drop_started_tx, drop_started_rx) = mpsc::channel();
        let drop_thread = std::thread::spawn(move || {
            let _ = drop_started_tx.send(());
            drop(store);
        });
        tokio::task::spawn_blocking(move || drop_started_rx.recv().expect("drop started"))
            .await
            .expect("wait for drop");
        for _ in 0..10_000 {
            if drop_started.load(std::sync::atomic::Ordering::SeqCst) {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert!(drop_started.load(std::sync::atomic::Ordering::SeqCst));
        barrier.wait();
        tokio::task::spawn_blocking(move || drop_thread.join().expect("drop joined"))
            .await
            .expect("wait for writer drain");

        let reopened = LocalStore::open(&path).expect("reopen after drained drop");
        reopened
            .read(|txn: &ReadTransaction<'_>, store: &LocalStore| {
                assert_eq!(
                    store.get(txn, "metadata", b"in-flight")?,
                    Some(&b"committed"[..])
                );
                assert_eq!(
                    store.get(txn, "metadata", b"queued")?,
                    Some(&b"committed"[..])
                );
                Ok(())
            })
            .expect("read drained writes");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn database_directory_and_app_lock_are_private() {
        use std::os::unix::fs::PermissionsExt;

        let temp = tempfile::tempdir().expect("temp dir");
        let path = temp.path().join("private.rocksdb");
        let _store = LocalStore::open(&path).expect("open");
        assert_eq!(
            fs::metadata(&path)
                .expect("directory metadata")
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(path.join("app.lock"))
                .expect("lock metadata")
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }

    #[tokio::test]
    async fn opening_a_legacy_lmdb_path_fails_without_modifying_it() {
        let temp = tempfile::tempdir().expect("temp dir");
        let path = temp.path().join("legacy.lmdb");
        std::fs::create_dir(&path).expect("legacy dir");
        std::fs::write(path.join("data.mdb"), b"legacy-data").expect("legacy file");
        assert!(matches!(
            LocalStore::open(&path),
            Err(StoreError::LegacyStoreAtPath)
        ));
        assert_eq!(
            std::fs::read(path.join("data.mdb")).expect("preserved data"),
            b"legacy-data"
        );
    }
}
