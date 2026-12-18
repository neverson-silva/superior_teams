use super::*;

impl<R: MessageRemote> MessageEngine<R> {
    pub fn new(database: Database, remote: R) -> Self {
        Self {
            database,
            remote,
            chat_next_link: Arc::new(tokio::sync::Mutex::new(None)),
            background_chat_next_link: Arc::new(tokio::sync::Mutex::new(None)),
            background_chat_catalog_sync: Arc::default(),
            background_chat_catalog_complete: Arc::new(AtomicBool::new(false)),
            chat_catalog_page_requests: Arc::new(AtomicU64::new(0)),
            local_chat_offset: Arc::new(AtomicUsize::new(100)),
            local_chat_pages_exhausted: Arc::new(AtomicBool::new(false)),
            history_sync: Arc::default(),
            chat_sync_locks: Arc::default(),
            chat_pin_locks: Arc::default(),
            sync_permits: Arc::new(tokio::sync::Semaphore::new(2)),
            background_sync_permits: Arc::new(tokio::sync::Semaphore::new(1)),
            remote_page_requests: Arc::new(AtomicU64::new(0)),
            fresh_sync_skips: Arc::new(AtomicU64::new(0)),
            duplicate_sync_skips: Arc::new(AtomicU64::new(0)),
            read_state_sync: Arc::default(),
            display_user_id: Arc::default(),
            message_cache: Arc::default(),
            card_task_documents: Arc::default(),
        }
    }

    pub fn sync_stats(&self) -> MessageSyncStats {
        MessageSyncStats {
            remote_page_requests: self.remote_page_requests.load(Ordering::Relaxed),
            chat_catalog_page_requests: self.chat_catalog_page_requests.load(Ordering::Relaxed),
            fresh_sync_skips: self.fresh_sync_skips.load(Ordering::Relaxed),
            duplicate_sync_skips: self.duplicate_sync_skips.load(Ordering::Relaxed),
        }
    }
}
