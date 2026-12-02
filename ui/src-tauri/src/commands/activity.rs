use crate::{AppState, domain::activity::Mention, errors::AppError};
use tauri::State;

#[tauri::command]
pub async fn list_mentions(state: State<'_, AppState>) -> Result<Vec<Mention>, AppError> {
    state.activity.list_mentions().await
}

#[tauri::command]
pub async fn mark_mention_read(
    message_id: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.activity.mark_mention_read(message_id).await
}

#[tauri::command]
pub async fn mark_all_mentions_read(state: State<'_, AppState>) -> Result<(), AppError> {
    state.activity.mark_all_mentions_read().await
}
