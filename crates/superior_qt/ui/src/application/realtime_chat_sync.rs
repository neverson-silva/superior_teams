use crate::{
    application::{message_engine::MessageEngine, message_remote::MessageRemote},
    domain::message::{Conversation, MessagePage},
    errors::AppError,
};

#[derive(Debug)]
pub struct RealtimeChatSync {
    pub messages: Option<MessagePage>,
    pub conversation: Option<Conversation>,
}

/// Applies a Trouter invalidation through the same MessageEngine path used by
/// startup and explicit chat selection. The engine commits remote pages to
/// Turso before the returned snapshot is published to QML.
pub async fn sync_realtime_chat<R: MessageRemote>(
    engine: &MessageEngine<R>,
    chat_id: String,
    kind: &str,
) -> Result<RealtimeChatSync, AppError> {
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
