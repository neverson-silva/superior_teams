use crate::{
    application::call_history_remote::CallHistoryRemote, domain::call_history::CallHistoryEntry,
    errors::AppError,
};

#[derive(Clone)]
pub struct CallHistoryEngine<R: CallHistoryRemote> {
    remote: R,
}

impl<R: CallHistoryRemote> CallHistoryEngine<R> {
    pub fn new(remote: R) -> Self {
        Self { remote }
    }

    pub async fn list(&self) -> Result<Vec<CallHistoryEntry>, AppError> {
        self.remote.list_call_history().await
    }
}
