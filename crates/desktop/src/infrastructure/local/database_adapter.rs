//! Account persistence boundary. Callers use the same data types and operations;
//! the concrete RocksDB adapter remains behind this infrastructure module.

use std::{cmp::Ordering, collections::HashSet, path::PathBuf};

use crate::{
    application::activity_badge::ActivityFeedSnapshot,
    domain::{
        chat_section::ChatSection,
        message::{Conversation, Message, MessageWindowCursor},
    },
    errors::AppError,
};

pub(crate) use super::rocks_database::RocksDatabase as Database;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedPresence {
    pub(crate) user_id: String,
    pub(crate) availability: String,
    pub(crate) activity: Option<String>,
    pub(crate) out_of_office: bool,
    pub(crate) observed_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) last_seen_at: Option<u64>,
}

pub(crate) const PRESENCE_DISPLAY_MAX_AGE_MS: u64 = 24 * 60 * 60 * 1000;
pub(crate) const PRESENCE_FRESH_MAX_AGE_MS: u64 = 5 * 60 * 1000;

/// All local fields required to build the first chat window, read from one
/// database snapshot so sections, selection, unread counts and messages agree.
pub struct LocalStartupSnapshot {
    pub(crate) base_conversation_count: usize,
    pub(crate) conversations: Vec<Conversation>,
    pub(crate) has_more_conversations: bool,
    pub(crate) chat_sections: Vec<ChatSection>,
    pub(crate) hidden_chat_ids: HashSet<String>,
    pub(crate) selected_chat_id: Option<String>,
    pub(crate) initial_messages: Vec<Message>,
    pub(crate) initial_messages_has_more_older: bool,
    pub(crate) chat_unread_count: usize,
    pub(crate) activity_feed_snapshot: ActivityFeedSnapshot,
}

/// A persisted remote page whose payload was evicted from the local cache.
/// `request_cursor=None` identifies the head page, which can be refreshed from
/// the provider's latest-messages endpoint.
pub struct EvictedMessagePage {
    pub(crate) request_cursor: Option<String>,
    pub(crate) page_kind: String,
    max_created_at: String,
    max_message_id: String,
}

impl EvictedMessagePage {
    pub(crate) fn new(
        request_cursor: Option<String>,
        page_kind: String,
        max_created_at: String,
        max_message_id: String,
    ) -> Self {
        Self {
            request_cursor,
            page_kind,
            max_created_at,
            max_message_id,
        }
    }

    pub(crate) fn is_before(&self, message: &Message) -> bool {
        compare_message_times(&message.created_at, &self.max_created_at)
            .then_with(|| message.id.cmp(&self.max_message_id))
            .is_gt()
    }
}

/// Durable continuation for a bounded recent-message catch-up that has not
/// yet reached the newest message known before that pass began.
pub struct RecentMessageCatchupCheckpoint {
    pub(crate) next_link: String,
    pub(crate) target: MessageWindowCursor,
}

/// Outgoing messages persisted before their first network attempt. Only rows
/// that never left the queued state are safe to retry automatically.
pub struct SafeOutgoingMessage {
    pub(crate) chat_id: String,
    pub(crate) local_message_id: String,
    pub(crate) payload_json: String,
}

#[derive(Clone)]
pub struct RealtimeMessageInvalidation {
    pub(crate) chat_id: String,
    pub(crate) message_id: Option<String>,
    pub(crate) kind: String,
    pub(crate) received_at: u64,
    pub(crate) inline_resource: Option<String>,
}

pub(crate) const MESSAGE_CACHE_BUDGET_BYTES: i64 = 3_000_000_000;
pub(crate) const OUTGOING_OUTBOX_BUDGET_BYTES: i64 = 64 * 1024 * 1024;
pub(crate) const OUTGOING_MESSAGE_PAYLOAD_LIMIT_BYTES: usize = 12 * 1024 * 1024;

pub(super) fn compare_message_times(left: &str, right: &str) -> Ordering {
    match (
        chrono::DateTime::parse_from_rfc3339(left),
        chrono::DateTime::parse_from_rfc3339(right),
    ) {
        (Ok(left), Ok(right)) => left.timestamp_micros().cmp(&right.timestamp_micros()),
        _ => left.cmp(right),
    }
}

fn account_database_path(account_id: &str) -> Result<PathBuf, AppError> {
    // Keep first-login startup captures isolated from the user's real account
    // database. This override is available only while opt-in tracing is on.
    if crate::startup_trace::enabled()
        && let Some(root) = std::env::var_os("SUPERIOR_TEAMS_STARTUP_TRACE_DATA_DIR")
    {
        let root = PathBuf::from(root);
        return Ok(root.join(account_database_filename(account_id)));
    }
    let directories = crate::infrastructure::local::app_dirs().ok_or_else(|| {
        AppError::new(
            "local_store_path",
            "Não foi possível localizar o diretório de dados local.",
        )
    })?;
    let root = directories.data_local_dir();
    Ok(root.join(account_database_filename(account_id)))
}

#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
pub(crate) async fn open_account_database(account_id: &str) -> Result<Database, AppError> {
    let account_path = account_database_path(account_id)?;
    Database::open(account_path).await
}

fn account_database_filename(account_id: &str) -> String {
    use sha2::Digest as _;
    let hash = sha2::Sha256::digest(account_id.as_bytes());
    let account = hash
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    format!("account-{account}.rocksdb")
}
