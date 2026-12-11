use serde_json::Value;

use crate::{
    application::{message_engine::MessageEngine, message_remote::MessageRemote},
    domain::message::{Conversation, MessagePage, is_meeting_chat_id},
    errors::AppError,
    infrastructure::remote::teams::parse_inline_trouter_message,
};

#[derive(Debug)]
pub struct RealtimeChatSync {
    pub messages: Option<MessagePage>,
    pub conversation: Option<Conversation>,
    pub applied_inline: bool,
}

/// Applies a Trouter invalidation through `MessageEngine` (legacy path without
/// inline payload — triggers a targeted `sync_chat`).
pub async fn sync_realtime_chat<R: MessageRemote>(
    engine: &MessageEngine<R>,
    chat_id: String,
    kind: &str,
) -> Result<RealtimeChatSync, AppError> {
    apply_realtime_event_inline(engine, chat_id, kind, None).await
}

/// Zero-polling realtime application path:
/// - `read_receipt`: clears local unread state in Turso immediately (0 HTTP).
/// - `new_message` / `message_update` with complete `inline_resource` on an
///   already-cached conversation: upserts directly into Turso (0 HTTP).
/// - Falls back to targeted HTTP fetch ONLY when the conversation is unknown
///   locally, `thread_update`, `pins_changed`, or the inline payload is incomplete.
pub async fn apply_realtime_event_inline<R: MessageRemote>(
    engine: &MessageEngine<R>,
    chat_id: String,
    kind: &str,
    inline_resource: Option<&Value>,
) -> Result<RealtimeChatSync, AppError> {
    if kind == "read_receipt" {
        let Some(resource) = inline_resource else {
            return Ok(RealtimeChatSync {
                messages: None,
                conversation: None,
                applied_inline: true,
            });
        };
        let existing_chat = engine.cached_chat(chat_id.clone()).await?;
        let Some(desired_unread) =
            conversation_update_unread_state(resource, existing_chat.as_ref())
        else {
            // Non-horizon ConversationUpdate (mute, topic, metadata, etc.) must
            // NEVER alter the conversation's unread indicator.
            return Ok(RealtimeChatSync {
                messages: None,
                conversation: None,
                applied_inline: true,
            });
        };
        if desired_unread {
            let _ = engine.mark_chat_unread_local(chat_id.clone()).await;
        } else {
            let _ = engine.mark_chat_read(chat_id.clone()).await;
        }
        let conversation = engine.cached_chat(chat_id).await?;
        return Ok(RealtimeChatSync {
            messages: None,
            conversation,
            applied_inline: true,
        });
    }

    let existing_chat = engine.cached_chat(chat_id.clone()).await?;
    if existing_chat.is_none() && is_meeting_chat_id(&chat_id) {
        let conversation = engine.resolve_search_chat(chat_id.clone()).await?;
        if kind == "thread_update" {
            return Ok(RealtimeChatSync {
                messages: None,
                conversation: Some(conversation),
                applied_inline: false,
            });
        }
    }

    if kind == "thread_update" {
        let conversation = engine.refresh_chat_details(chat_id).await?;
        return Ok(RealtimeChatSync {
            messages: None,
            conversation: Some(conversation),
            applied_inline: false,
        });
    }

    // Inline zero-HTTP upsert for complete `new_message` / `message_update` frames
    // when the conversation is already known in Turso.
    if matches!(kind, "new_message" | "message_update")
        && existing_chat.is_some()
        && let Some(resource) = inline_resource
    {
        let current_user_id = engine.current_display_user_id().await.unwrap_or_default();
        if let Some(parsed) = parse_inline_trouter_message(&chat_id, &current_user_id, resource) {
            let has_useful_body = !parsed.body.is_empty()
                || parsed.delivery_state == "deleted"
                || !parsed.reactions.is_empty()
                || !parsed.content.blocks.is_empty();
            if has_useful_body {
                let page = engine.apply_inline_message(parsed).await?;
                let conversation = engine.cached_chat(chat_id).await?;
                return Ok(RealtimeChatSync {
                    messages: Some(page),
                    conversation,
                    applied_inline: true,
                });
            }
        }
    }

    let messages = engine.sync_chat(chat_id.clone()).await?;
    let conversation = engine.cached_chat(chat_id).await?;
    Ok(RealtimeChatSync {
        messages: Some(messages),
        conversation,
        applied_inline: false,
    })
}

fn ci_property<'a>(properties: &'a Value, name: &str) -> Option<&'a Value> {
    let obj = properties.as_object()?;
    obj.get(name).or_else(|| {
        obj.iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value)
    })
}

fn parse_horizon_pair(value: Option<&Value>) -> Option<(i64, &str)> {
    let text = value?.as_str()?.trim();
    let mut parts = text.split(';');
    let arrival: i64 = parts.next()?.trim().parse().ok()?;
    let _original = parts.next();
    let message_id = parts.next().map(str::trim).unwrap_or("");
    Some((arrival, message_id))
}

/// Evaluates whether a Trouter `ConversationUpdate` actually changes the
/// current user's own unread state.
///
/// Returns:
/// - `Some(true)` if an explicit `consumptionHorizonBookmark` (Mark as Unread) is active.
/// - `Some(false)` ONLY if `properties.consumptionhorizon` is present and reaches
///   or passes the conversation's cached `last_message_at`.
/// - `None` if the update carries no read-horizon information (e.g. metadata/mute
///   changes) or if the horizon is still behind `last_message_at`.
fn conversation_update_unread_state(
    resource: &Value,
    existing_chat: Option<&Conversation>,
) -> Option<bool> {
    let properties = resource.get("properties")?;
    if let Some((arrival, message_id)) =
        parse_horizon_pair(ci_property(properties, "consumptionHorizonBookmark"))
        && arrival > 0
        && message_id != "0"
    {
        return Some(true);
    }
    let (read_until, read_id) = parse_horizon_pair(ci_property(properties, "consumptionhorizon"))?;
    if read_until <= 0 {
        return None;
    }
    let read_id_ms = read_id
        .parse::<i64>()
        .ok()
        .filter(|id| (1_000_000_000_000..100_000_000_000_000).contains(id));
    let effective_read_ms = read_id_ms.map_or(read_until, |id_ms| read_until.max(id_ms));
    if let Some(last_at) = existing_chat
        .and_then(|chat| chat.last_message_at.as_deref())
        .and_then(|ts| chrono::DateTime::parse_from_rfc3339(ts).ok())
        .map(|dt| dt.timestamp_millis())
        && last_at > effective_read_ms
    {
        // Horizon is still behind the latest message -> keep unread!
        return None;
    }
    Some(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        application::message_remote::{RemoteFuture, RemoteMessagePage},
        infrastructure::local::database::Database,
    };
    use serde_json::json;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    #[derive(Clone, Default)]
    struct CountingRemote {
        calls: Arc<AtomicUsize>,
    }

    impl MessageRemote for CountingRemote {
        fn latest_messages(
            &self,
            _chat_id: String,
            _current_user_id: String,
        ) -> RemoteFuture<'_, RemoteMessagePage> {
            self.calls.fetch_add(1, Ordering::AcqRel);
            Box::pin(async {
                Err(AppError::new(
                    "unexpected_http",
                    "inline realtime upsert must not hit HTTP",
                ))
            })
        }
    }

    #[tokio::test]
    async fn inline_new_message_and_read_receipt_commit_to_turso_with_zero_http_calls() {
        let db_path = std::env::temp_dir().join(format!(
            "superior-inline-rt-{}.db",
            uuid::Uuid::new_v4()
        ));
        let db = Database::open(&db_path).await.unwrap();
        db.save_current_user_id("self-user-id".into())
            .await
            .unwrap();
        db.save_conversations(vec![Conversation {
            id: "19:inline-chat".into(),
            title: "Inline Test".into(),
            preview: String::new(),
            last_message_at: None,
            effective_activity_at: None,
            catalog_order: Some(0),
            is_active_meeting: None,
            chat_type: "oneOnOne".into(),
            is_unread: Some(true),
            muted: false,
            avatar_members: vec![],
            has_custom_avatar: false,
            avatar_photo_metadata_known: false,
            avatar_photo_ref: None,
            provider_hidden: None,
            activity_moves_chat: None,
        }])
        .await
        .unwrap();

        let remote = CountingRemote::default();
        let engine = MessageEngine::new(db.clone(), remote.clone());

        // 1) Inline NewMessage -> saved with ZERO HTTP requests!
        let resource = json!({
            "id": "1733900000000",
            "messagetype": "Text",
            "content": "Oi pelo Trouter sem polling!",
            "from": "https://emea.ng.msg.teams.microsoft.com/v1/users/ME/contacts/8:orgid:peer-1",
            "imdisplayname": "Ana",
            "composetime": "2026-12-11T12:00:00.000Z"
        });
        let res = apply_realtime_event_inline(
            &engine,
            "19:inline-chat".into(),
            "new_message",
            Some(&resource),
        )
        .await
        .expect("inline apply succeeded");
        assert!(res.applied_inline);
        assert_eq!(remote.calls.load(Ordering::Acquire), 0);
        let page = res.messages.expect("messages page");
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].body, "Oi pelo Trouter sem polling!");
        assert_eq!(page.items[0].sender_name, "Ana");

        // 2) ConversationUpdate WITHOUT consumptionhorizon must NOT clear unread!
        let metadata_update = json!({
            "id": "19:inline-chat",
            "properties": { "alerts": "true" }
        });
        let meta_res = apply_realtime_event_inline(
            &engine,
            "19:inline-chat".into(),
            "read_receipt",
            Some(&metadata_update),
        )
        .await
        .expect("metadata conversation update succeeded");
        assert!(meta_res.conversation.is_none());
        assert_eq!(
            engine
                .cached_chat("19:inline-chat".into())
                .await
                .unwrap()
                .and_then(|c| c.is_unread),
            Some(true),
            "non-horizon ConversationUpdate must preserve unread state"
        );

        // 2b) ConversationUpdate with consumptionhorizon BEHIND last_message_at must NOT clear unread!
        let older_horizon = json!({
            "id": "19:inline-chat",
            "properties": {
                "consumptionhorizon": "1700000000000;1700000000000;1700000000000"
            }
        });
        let older_res = apply_realtime_event_inline(
            &engine,
            "19:inline-chat".into(),
            "read_receipt",
            Some(&older_horizon),
        )
        .await
        .expect("older horizon update succeeded");
        assert!(older_res.conversation.is_none());
        assert_eq!(
            engine
                .cached_chat("19:inline-chat".into())
                .await
                .unwrap()
                .and_then(|c| c.is_unread),
            Some(true),
            "stale consumptionhorizon behind last message must preserve unread state"
        );

        // 2c) ConversationUpdate with consumptionhorizon AT/PAST last_message_at clears unread (0 HTTP)!
        let read_horizon = json!({
            "id": "19:inline-chat",
            "properties": {
                "consumptionhorizon": "1800000000000;1800000000000;1800000000000"
            }
        });
        let rr = apply_realtime_event_inline(
            &engine,
            "19:inline-chat".into(),
            "read_receipt",
            Some(&read_horizon),
        )
        .await
        .expect("read receipt succeeded");
        assert!(rr.applied_inline);
        assert_eq!(remote.calls.load(Ordering::Acquire), 0);
        assert_eq!(rr.conversation.and_then(|c| c.is_unread), Some(false));

        // 2d) ConversationUpdate with consumptionHorizonBookmark marks chat UNREAD!
        let bookmark_unread = json!({
            "id": "19:inline-chat",
            "properties": {
                "consumptionHorizonBookmark": "1800000000000;1800000000000;1733900000000"
            }
        });
        let bm = apply_realtime_event_inline(
            &engine,
            "19:inline-chat".into(),
            "read_receipt",
            Some(&bookmark_unread),
        )
        .await
        .expect("bookmark unread succeeded");
        assert_eq!(bm.conversation.and_then(|c| c.is_unread), Some(true));

        // 3) Inline MessageUpdate deletion with string `deletetime` -> ZERO HTTP!
        let deleted_resource = json!({
            "id": "1733900000000",
            "messagetype": "Text",
            "content": "",
            "from": "https://emea.ng.msg.teams.microsoft.com/v1/users/ME/contacts/8:orgid:peer-1",
            "imdisplayname": "Ana",
            "composetime": "2026-12-11T12:00:00.000Z",
            "properties": { "deletetime": "1797001200000" }
        });
        let del = apply_realtime_event_inline(
            &engine,
            "19:inline-chat".into(),
            "message_update",
            Some(&deleted_resource),
        )
        .await
        .expect("inline delete succeeded");
        assert!(del.applied_inline);
        assert_eq!(remote.calls.load(Ordering::Acquire), 0);
        let page = del.messages.expect("messages page after delete");
        assert_eq!(page.items[0].delivery_state, "deleted");

        drop(engine);
        drop(db);
        let _ = std::fs::remove_file(&db_path);
        let _ = std::fs::remove_file(db_path.with_extension("db-wal"));
        let _ = std::fs::remove_file(db_path.with_extension("db-shm"));
    }
}
