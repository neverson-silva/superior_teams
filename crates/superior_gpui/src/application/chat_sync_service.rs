//! Bounded, account scoped background chat reconciliation.
//!
//! This mirrors the recovery sweep in the authorized Tauri app. Trouter remains
//! the intended low latency event source; this worker fills gaps after restart,
//! reconnect, or a missed event.

use std::collections::HashSet;

use crate::{
    application::{message_engine::MessageEngine, message_remote::MessageRemote},
    errors::AppError,
};

pub const SCAN_INTERVAL: std::time::Duration = std::time::Duration::from_secs(120);
pub const CATALOG_REFRESH_INTERVAL: std::time::Duration = std::time::Duration::from_secs(15 * 60);
pub const CATALOG_CONTINUE_DELAY: std::time::Duration = std::time::Duration::from_millis(1_500);
/// Keep each reconciliation burst small: a chat may require network pages and
/// parsing rich message markup. The selected chat is always first in the batch.
pub const CHAT_SYNC_CONTINUE_DELAY: std::time::Duration = std::time::Duration::from_secs(10);
pub const MAX_CHATS_PER_SWEEP: usize = 8;

#[derive(Default)]
pub struct ChatSyncSweep {
    pub changed_chat_ids: Vec<String>,
    pub hidden_chat_ids: Option<HashSet<String>>,
    pub catalog_page_synced: bool,
    pub catalog_has_more: bool,
    pub cached_chats_remain: bool,
    pub issue: Option<AppError>,
    pub requires_reauthentication: bool,
}

/// Returns at most the Tauri sweep limit, rotating after the last completed ID
/// while always putting the currently open chat first.
pub fn prioritized_chat_batch(
    chat_ids: &[String],
    last_synced_chat_id: Option<&str>,
    priority_chat_id: Option<&str>,
) -> Vec<String> {
    let mut unique = Vec::with_capacity(chat_ids.len());
    for chat_id in chat_ids {
        if !chat_id.is_empty() && !unique.iter().any(|existing| existing == chat_id) {
            unique.push(chat_id.clone());
        }
    }

    if unique.is_empty() {
        return unique;
    }

    let start = last_synced_chat_id
        .and_then(|last| unique.iter().position(|chat_id| chat_id == last))
        .map_or(0, |index| (index + 1) % unique.len());
    unique.rotate_left(start);

    if let Some(priority) = priority_chat_id
        && let Some(index) = unique.iter().position(|chat_id| chat_id == priority)
    {
        let selected = unique.remove(index);
        unique.insert(0, selected);
    }

    unique.truncate(MAX_CHATS_PER_SWEEP);
    unique
}

/// Synchronizes one bounded catalog page and one rotating batch of cached chats.
/// Transient failures follow the same three attempts and exponential delays as
/// the Tauri background worker. A failed chat does not block the rest of the
/// batch; auth invalidation is the only condition that pauses it.
pub async fn sync_sweep<R: MessageRemote>(
    engine: &MessageEngine<R>,
    last_synced_chat_id: &mut Option<String>,
    priority_chat_id: Option<&str>,
) -> ChatSyncSweep {
    let mut outcome = ChatSyncSweep::default();
    match engine.sync_background_chat_catalog_page().await {
        Ok(page) => {
            outcome.catalog_page_synced = page.is_some();
            outcome.catalog_has_more = page.unwrap_or(false);
            if outcome.catalog_page_synced {
                outcome.hidden_chat_ids = engine.hidden_chat_ids().await.ok();
            }
        }
        Err(error) => outcome.issue = Some(error),
    }
    if outcome
        .issue
        .as_ref()
        .is_some_and(|error| error.code == "auth_required")
    {
        outcome.requires_reauthentication = true;
        return outcome;
    }

    let (chat_ids, has_more) = match engine
        .cached_chat_id_batch(
            last_synced_chat_id.clone(),
            priority_chat_id.map(str::to_owned),
            MAX_CHATS_PER_SWEEP,
        )
        .await
    {
        Ok(batch) => batch,
        Err(error) => {
            outcome.issue.get_or_insert(error);
            return outcome;
        }
    };
    let batch = prioritized_chat_batch(&chat_ids, last_synced_chat_id.as_deref(), priority_chat_id);
    outcome.cached_chats_remain = has_more;
    if let Some(last) = batch.last() {
        *last_synced_chat_id = Some(last.clone());
    }

    for chat_id in batch {
        let mut synced = false;
        for attempt in 0..3 {
            match engine.sync_chat_if_due(chat_id.clone()).await {
                Ok(changed) => {
                    if changed {
                        outcome.changed_chat_ids.push(chat_id.clone());
                    }
                    synced = true;
                    break;
                }
                Err(error) if error.code == "auth_required" => {
                    outcome.requires_reauthentication = true;
                    outcome.issue.get_or_insert(error);
                    return outcome;
                }
                Err(error) if is_retryable(&error) && attempt < 2 => {
                    tokio::time::sleep(std::time::Duration::from_secs(1 << attempt)).await;
                }
                Err(error) => {
                    outcome.issue.get_or_insert(error);
                    break;
                }
            }
        }
        if !synced && outcome.requires_reauthentication {
            break;
        }
    }
    outcome
}

fn is_retryable(error: &AppError) -> bool {
    matches!(
        error.code.as_str(),
        "connection_lost" | "graph_throttled" | "teams_rate_limited" | "timeout"
    )
}

#[cfg(test)]
mod tests {
    use super::{MAX_CHATS_PER_SWEEP, prioritized_chat_batch};

    #[test]
    fn chat_sweep_rotates_and_prioritizes_the_selected_chat() {
        let chats = (0..45).map(|n| format!("chat-{n}")).collect::<Vec<_>>();
        let batch = prioritized_chat_batch(&chats, Some("chat-4"), Some("chat-30"));

        assert_eq!(batch.len(), MAX_CHATS_PER_SWEEP);
        assert_eq!(batch[0], "chat-30");
        assert_eq!(batch[1], "chat-5");
        assert_eq!(batch[2], "chat-6");
        assert_eq!(batch.last().map(String::as_str), Some("chat-11"));
        assert_eq!(
            batch.iter().collect::<std::collections::HashSet<_>>().len(),
            batch.len()
        );
    }

    #[test]
    fn chat_sweep_deduplicates_ids_and_handles_missing_cursor() {
        let chats = vec!["chat-a".into(), "chat-a".into(), "chat-b".into()];
        assert_eq!(
            prioritized_chat_batch(&chats, Some("deleted-chat"), None),
            vec!["chat-a", "chat-b"]
        );
    }
}
