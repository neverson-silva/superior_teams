//! One-time catalog and message reconciliation during account warmup.

use std::{
    collections::HashSet,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use futures_util::StreamExt;

use crate::{
    application::{message_engine::MessageEngine, message_remote::MessageRemote},
    errors::AppError,
};

pub const STARTUP_RECENT_CHAT_LIMIT: usize = 8;
const STARTUP_CHAT_SYNC_CONCURRENCY: usize = 4;

#[derive(Default)]
pub struct StartupChatSync {
    pub changed_chat_ids: Vec<String>,
    pub hidden_chat_ids: Option<HashSet<String>>,
    pub catalog_page_synced: bool,
    pub queued_chat_count: usize,
    pub completed_chat_count: usize,
    pub issue: Option<AppError>,
    pub requires_reauthentication: bool,
}

/// Prioritizes the open chat within a bounded group of recent chats.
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

    unique.truncate(STARTUP_RECENT_CHAT_LIMIT);
    unique
}

/// Refreshes one background catalog page. Newly projected rows are handed to
/// `sync_projected_chat_ids` by the Chatlist view after they reach its section
/// projection.
#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
pub async fn sync_startup_chats<R: MessageRemote>(
    engine: &MessageEngine<R>,
    _priority_chat_id: Option<&str>,
    _keep_going: &(dyn Fn() -> bool + Send + Sync),
) -> StartupChatSync {
    let mut outcome = StartupChatSync::default();
    match engine.sync_background_chat_catalog_page().await {
        Ok(page) => {
            outcome.catalog_page_synced = page.is_some();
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
    }
    outcome
}

/// Refreshes only IDs emitted by the Chatlist's section projection. Database
/// reads below determine freshness and sparse bot heads; they never expand the
/// set of conversations being synchronized.
#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
pub async fn sync_projected_chat_ids<R: MessageRemote>(
    engine: &MessageEngine<R>,
    projected_chat_ids: Vec<String>,
    priority_chat_id: Option<&str>,
    keep_going: &(dyn Fn() -> bool + Send + Sync),
) -> StartupChatSync {
    let mut outcome = StartupChatSync::default();

    let mut unique = HashSet::new();
    let mut chat_ids = projected_chat_ids
        .into_iter()
        .filter(|chat_id| {
            !chat_id.is_empty()
                && !chat_id.starts_with("local:")
                && !chat_id.starts_with("team-channel:")
                && unique.insert(chat_id.clone())
        })
        .collect::<Vec<_>>();
    if chat_ids.is_empty() || !keep_going() {
        return outcome;
    }
    let projected = chat_ids.iter().cloned().collect::<HashSet<_>>();

    // Conversation metadata is used only to recognize sparse bot previews.
    // The projected ID set remains the sole source of warmup targets.
    let chats = engine.list_all_cached_chats().await.unwrap_or_default();
    let mut bot_chats_with_preview = HashSet::new();
    for chat in &chats {
        if projected.contains(&chat.id)
            && !chat.preview.trim().is_empty()
            && chat.avatar_members.iter().any(|member| {
                member.identity_kind()
                    == crate::domain::message::ConversationParticipantKind::Application
            })
        {
            bot_chats_with_preview.insert(chat.id.clone());
        }
    }

    let missing = match engine.startup_chats_with_missing_messages().await {
        Ok(chats) => chats
            .into_iter()
            .filter(|chat_id| projected.contains(chat_id))
            .collect::<HashSet<_>>(),
        Err(error) => {
            outcome.issue.get_or_insert(error);
            HashSet::new()
        }
    };

    // Sparse bot heads can otherwise look fresh while carrying only a single
    // activity card. Recheck those in the background as well.
    let mut force_sync = missing;
    for chat_id in &bot_chats_with_preview {
        if !keep_going() {
            return outcome;
        }
        if engine
            .message_count(chat_id.clone())
            .await
            .is_ok_and(|count| count <= 1)
        {
            force_sync.insert(chat_id.clone());
        }
    }

    if let Some(priority) = priority_chat_id
        && let Some(index) = chat_ids.iter().position(|chat_id| chat_id == priority)
    {
        let selected = chat_ids.remove(index);
        chat_ids.insert(0, selected);
    }
    outcome.queued_chat_count = chat_ids.len();
    if !keep_going() {
        return outcome;
    }

    let cancelled = Arc::new(AtomicBool::new(false));
    let results = futures_util::stream::iter(chat_ids.into_iter().map(|chat_id| {
        let engine = engine.clone();
        let force_sync = force_sync.contains(&chat_id);
        let cancelled = Arc::clone(&cancelled);
        async move {
            if cancelled.load(Ordering::Acquire) || !keep_going() {
                return None;
            }
            for attempt in 0..3 {
                if cancelled.load(Ordering::Acquire) || !keep_going() {
                    return None;
                }
                let result = if force_sync {
                    engine
                        .sync_chat_while(chat_id.clone(), || keep_going())
                        .await
                        .map(|_| true)
                } else {
                    engine
                        .sync_chat_if_due_while(chat_id.clone(), || keep_going())
                        .await
                };
                match result {
                    Ok(changed) => return Some((chat_id, changed, None, false)),
                    Err(error) if error.code == "auth_required" => {
                        cancelled.store(true, Ordering::Release);
                        return Some((chat_id, false, Some(error), true));
                    }
                    Err(error) if is_retryable(&error) && attempt < 2 => {
                        tokio::time::sleep(std::time::Duration::from_secs(1 << attempt)).await;
                    }
                    Err(error) => return Some((chat_id, false, Some(error), false)),
                }
            }
            None
        }
    }))
    .buffer_unordered(STARTUP_CHAT_SYNC_CONCURRENCY)
    .collect::<Vec<_>>()
    .await;

    for (chat_id, changed, error, requires_reauthentication) in results.into_iter().flatten() {
        outcome.completed_chat_count += 1;
        if changed {
            outcome.changed_chat_ids.push(chat_id);
        }
        if let Some(error) = error {
            outcome.requires_reauthentication |= requires_reauthentication;
            outcome.issue.get_or_insert(error);
        }
    }
    outcome
}

/// Reconcile recent chat heads after the realtime transport reports a gap.
/// This is event-triggered, uses the same ChatSvc history path as warmup, and
/// stays bounded to the refreshed first catalog page plus the selected chat.
#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
pub async fn sync_reconnected_chats<R: MessageRemote>(
    engine: &MessageEngine<R>,
    priority_chat_id: Option<&str>,
    keep_going: &(dyn Fn() -> bool + Send + Sync),
) -> StartupChatSync {
    let mut outcome = StartupChatSync::default();
    if !keep_going() {
        return outcome;
    }
    match engine.refresh_chats().await {
        Ok(page) => {
            outcome.catalog_page_synced = true;
            outcome.hidden_chat_ids = engine.hidden_chat_ids().await.ok();

            let mut recent: Vec<_> = page.items.into_iter().map(|chat| chat.id).collect();
            if let Some(priority) = priority_chat_id
                && !recent.iter().any(|id| id == priority)
            {
                recent.insert(0, priority.to_owned());
            }
            let batch = prioritized_chat_batch(&recent, None, priority_chat_id);
            for chat_id in batch {
                if !keep_going() {
                    break;
                }
                for attempt in 0..3 {
                    if !keep_going() {
                        break;
                    }
                    match engine
                        .sync_chat_while(chat_id.clone(), || keep_going())
                        .await
                    {
                        Ok(_) => {
                            outcome.changed_chat_ids.push(chat_id.clone());
                            break;
                        }
                        Err(error) if error.code == "auth_required" => {
                            outcome.requires_reauthentication = true;
                            outcome.issue = Some(error);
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
            }
        }
        Err(error) => {
            outcome.requires_reauthentication = error.code == "auth_required";
            outcome.issue = Some(error);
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
    use super::{STARTUP_RECENT_CHAT_LIMIT, prioritized_chat_batch};

    #[test]
    fn chat_sweep_rotates_and_prioritizes_the_selected_chat() {
        let chats = (0..45).map(|n| format!("chat-{n}")).collect::<Vec<_>>();
        let batch = prioritized_chat_batch(&chats, Some("chat-4"), Some("chat-30"));

        assert_eq!(batch.len(), STARTUP_RECENT_CHAT_LIMIT);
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
