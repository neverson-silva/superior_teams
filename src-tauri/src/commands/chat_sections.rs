use tauri::State;

use crate::{
    AppState,
    domain::chat_section::{ChatSection, SectionChange, SectionChatLoadResult},
    errors::AppError,
};

#[tauri::command]
pub async fn list_chat_sections(state: State<'_, AppState>) -> Result<Vec<ChatSection>, AppError> {
    state.chat_sections.list().await
}

#[tauri::command]
pub async fn get_cached_chat_sections(
    state: State<'_, AppState>,
) -> Result<Option<Vec<ChatSection>>, AppError> {
    state.chat_sections.cached().await
}

#[tauri::command]
pub async fn change_chat_sections(
    change: SectionChange,
    state: State<'_, AppState>,
) -> Result<Vec<ChatSection>, AppError> {
    state.chat_sections.change(change).await
}

#[tauri::command]
pub async fn load_section_chats(
    chat_ids: Vec<String>,
    allow_remote: bool,
    state: State<'_, AppState>,
) -> Result<SectionChatLoadResult, AppError> {
    state
        .engine
        .load_section_chats(chat_ids, allow_remote)
        .await
}
