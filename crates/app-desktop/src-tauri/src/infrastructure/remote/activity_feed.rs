use std::{collections::HashSet, sync::Arc};

use chatsvc::{ActivityFeed, MentionKind as ChatSvcMentionKind, mentions_of};

use crate::{
    application::activity_remote::{ActivityFuture, ActivityRemote},
    domain::activity::{Mention, MentionKind},
    errors::AppError,
    infrastructure::security::auth_service::{AuthService, map_teams_session_error},
};

const MAX_RETURNED_MENTIONS: usize = 200;

#[derive(Clone)]
pub struct ChatServiceActivityClient {
    auth: Arc<AuthService>,
}

impl ChatServiceActivityClient {
    pub fn new(auth: Arc<AuthService>) -> Self {
        Self { auth }
    }

    async fn fetch_mentions(&self) -> Result<Vec<Mention>, AppError> {
        let session = self.auth.session().await?;
        let feed = ActivityFeed::new(&session);
        let snapshot = feed.snapshot().await.map_err(map_activity_error)?;
        let mut seen_messages = HashSet::new();
        let mut mentions = mentions_of(&snapshot)
            .into_iter()
            .filter_map(|mention| {
                let item = snapshot.items.iter().find(|item| {
                    item.activity_id == mention.activity_id
                        && item.source_thread_id == mention.source_thread_id
                        && item.source_message_id == mention.source_message_id
                        && item.timestamp_ms == mention.timestamp_ms
                })?;
                if !seen_messages.insert(item.message_id.clone()) {
                    return None;
                }
                Some(Mention {
                    activity_id: mention.activity_id,
                    message_id: item.message_id.clone(),
                    kind: match mention.kind {
                        ChatSvcMentionKind::Personal => MentionKind::Personal,
                        ChatSvcMentionKind::Channel => MentionKind::Channel,
                        ChatSvcMentionKind::Team => MentionKind::Team,
                    },
                    thread_id: mention.source_thread_id,
                    source_message_id: mention.source_message_id,
                    sender_name: item.source_user_name.clone(),
                    preview: item.preview.clone(),
                    thread_topic: item.thread_topic.clone(),
                    timestamp_ms: mention.timestamp_ms,
                    is_read: mention.is_read,
                })
            })
            .collect::<Vec<_>>();
        mentions.sort_by_key(|mention| std::cmp::Reverse(mention.timestamp_ms));
        mentions.truncate(MAX_RETURNED_MENTIONS);
        Ok(mentions)
    }

    async fn set_mention_read(&self, message_id: &str) -> Result<(), AppError> {
        let session = self.auth.session().await?;
        ActivityFeed::new(&session)
            .mark_read(message_id)
            .await
            .map_err(map_activity_error)
    }

    async fn set_all_mentions_read(&self, timestamp_ms: i64) -> Result<(), AppError> {
        let session = self.auth.session().await?;
        ActivityFeed::new(&session)
            .mark_all_read(timestamp_ms)
            .await
            .map_err(map_activity_error)
    }
}

impl ActivityRemote for ChatServiceActivityClient {
    fn list_mentions(&self) -> ActivityFuture<'_, Vec<Mention>> {
        Box::pin(self.fetch_mentions())
    }

    fn mark_mention_read(&self, message_id: String) -> ActivityFuture<'_, ()> {
        Box::pin(async move { self.set_mention_read(&message_id).await })
    }

    fn mark_all_mentions_read(&self, timestamp_ms: i64) -> ActivityFuture<'_, ()> {
        Box::pin(self.set_all_mentions_read(timestamp_ms))
    }
}

fn map_activity_error(error: chatsvc::Error) -> AppError {
    match error {
        chatsvc::Error::Session(error) => map_teams_session_error(error),
        chatsvc::Error::AccessDenied => AppError::new(
            "teams_activity_forbidden",
            "O Teams recusou o acesso às notificações desta conta.",
        ),
        _ => AppError::new(
            "teams_activity_unavailable",
            "Não foi possível carregar as menções do Teams. Tente novamente.",
        ),
    }
}
