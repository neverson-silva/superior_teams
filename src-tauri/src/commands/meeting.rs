use crate::{AppState, domain::meeting::InstantMeeting, errors::AppError};
use tauri::State;

#[tauri::command]
pub async fn create_instant_meeting(
    title: String,
    chat_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<InstantMeeting, AppError> {
    state.meetings.create_instant_meeting(title, chat_id).await
}
