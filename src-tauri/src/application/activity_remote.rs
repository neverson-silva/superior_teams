use std::{future::Future, pin::Pin};

use crate::{domain::activity::Mention, errors::AppError};

pub type ActivityFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, AppError>> + Send + 'a>>;

pub trait ActivityRemote: Clone + Send + Sync + 'static {
    fn list_mentions(&self) -> ActivityFuture<'_, Vec<Mention>>;
    fn mark_mention_read(&self, message_id: String) -> ActivityFuture<'_, ()>;
    fn mark_all_mentions_read(&self, timestamp_ms: i64) -> ActivityFuture<'_, ()>;
}
