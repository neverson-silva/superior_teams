use crate::{
    application::{message_engine::MessageEngine, message_remote::MessageRemote},
    domain::message::{Conversation, MessagePage, is_meeting_chat_id},
    errors::AppError,
};

#[derive(Debug)]
pub struct RealtimeChatSync {
    pub messages: Option<MessagePage>,
    pub conversation: Option<Conversation>,
}

/// Applies a Trouter invalidation through the same MessageEngine path used by
/// startup and explicit chat selection. The engine commits remote pages to
/// Turso before the returned snapshot is published to the UI.
pub async fn sync_realtime_chat<R: MessageRemote>(
    engine: &MessageEngine<R>,
    chat_id: String,
    kind: &str,
) -> Result<RealtimeChatSync, AppError> {
    if is_meeting_chat_id(&chat_id) && engine.cached_chat(chat_id.clone()).await?.is_none() {
        // A Teams event can arrive before its conversation reaches the catalog.
        let conversation = engine.resolve_search_chat(chat_id.clone()).await?;
        if kind == "thread_update" {
            return Ok(RealtimeChatSync {
                messages: None,
                conversation: Some(conversation),
            });
        }
    }
    if kind == "thread_update" {
        let conversation = engine.refresh_chat_details(chat_id).await?;
        return Ok(RealtimeChatSync {
            messages: None,
            conversation: Some(conversation),
        });
    }

    let messages = engine.sync_chat(chat_id.clone()).await?;
    let conversation = engine.cached_chat(chat_id).await?;
    Ok(RealtimeChatSync {
        messages: Some(messages),
        conversation,
    })
}
