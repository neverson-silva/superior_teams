use crate::{
    application::activity_remote::ActivityRemote, domain::activity::Mention, errors::AppError,
};

const MAX_ACTIVITY_MESSAGE_ID_LENGTH: usize = 512;

#[derive(Clone)]
pub struct ActivityEngine<R: ActivityRemote> {
    remote: R,
}

impl<R: ActivityRemote> ActivityEngine<R> {
    pub fn new(remote: R) -> Self {
        Self { remote }
    }

    pub async fn list_mentions(&self) -> Result<Vec<Mention>, AppError> {
        self.remote.list_mentions().await
    }

    pub async fn mark_mention_read(&self, message_id: String) -> Result<(), AppError> {
        if message_id.trim().is_empty()
            || message_id.len() > MAX_ACTIVITY_MESSAGE_ID_LENGTH
            || message_id.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "invalid_activity_message_id",
                "O identificador da notificação é inválido.",
            ));
        }
        self.remote.mark_mention_read(message_id).await
    }

    pub async fn mark_all_mentions_read(&self) -> Result<(), AppError> {
        self.remote
            .mark_all_mentions_read(chrono::Utc::now().timestamp_millis())
            .await
    }
}
