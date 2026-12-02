use std::{future::Future, pin::Pin};

use crate::{domain::call_history::CallHistoryEntry, errors::AppError};

pub type CallHistoryFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Vec<CallHistoryEntry>, AppError>> + Send + 'a>>;

pub trait CallHistoryRemote: Clone + Send + Sync + 'static {
    fn list_call_history(&self) -> CallHistoryFuture<'_>;
}
