use crate::{AppState, domain::call_history::CallHistoryEntry, errors::AppError};
use tauri::State;

#[tauri::command]
pub async fn list_call_history(
    state: State<'_, AppState>,
) -> Result<Vec<CallHistoryEntry>, AppError> {
    state.call_history.list().await
}
