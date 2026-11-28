use crate::{
    AppState,
    domain::message::{
        ChatMessageSearchPage, ChatUnreadState, Conversation, ConversationMessageSearchFilters,
        ConversationMessageSearchPage, ConversationPage, ConversationParticipant, CreateChatInput,
        Message, MessageIdPage, MessagePage, SavedMessage,
    },
    errors::AppError,
};
use base64::Engine as _;
use tauri::State;

const CHAT_SYNC_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(75);
const CHAT_CATALOG_SYNC_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);
const CHAT_STARTUP_MESSAGE_SYNC_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);
const MAX_CHAT_AVATAR_THUMBNAIL_DATA_URL_BYTES: usize = 700_032;

#[tauri::command]
pub async fn get_chat_avatar_photos(
    user_ids: Vec<String>,
    state: State<'_, AppState>,
) -> Result<std::collections::HashMap<String, Option<String>>, AppError> {
    crate::application::message_media::participant_photos(&state, user_ids).await
}

#[tauri::command]
pub async fn get_cached_chat_avatar_photos(
    user_ids: Vec<String>,
    state: State<'_, AppState>,
) -> Result<std::collections::HashMap<String, Option<String>>, AppError> {
    state.engine.cached_profile_photos(user_ids).await
}

#[tauri::command]
pub async fn get_chat_custom_avatar_photo(
    chat_id: String,
    state: State<'_, AppState>,
) -> Result<Option<String>, AppError> {
    if chat_id.is_empty() || chat_id.len() > 512 {
        return Err(AppError::new(
            "chat_avatar_invalid",
            "O identificador do chat é inválido.",
        ));
    }
    let cache_key = format!("chat-avatar:{}", chat_id.to_ascii_lowercase());
    let cached = state
        .engine
        .cached_profile_photos(vec![cache_key.clone()])
        .await?;
    if let Some(Some(photo)) = cached.get(&cache_key) {
        return Ok(Some(photo.clone()));
    }
    let conversation = state.engine.cached_chat(chat_id.clone()).await?;
    let Some(reference) = conversation.and_then(|chat| chat.avatar_photo_ref) else {
        return Ok(None);
    };
    let photo = tokio::time::timeout(
        std::time::Duration::from_secs(25),
        state.graph.custom_chat_avatar_photo(&reference),
    )
    .await
    .map_err(|_| AppError::new("avatar_timeout", "A foto do chat demorou a carregar."))??;
    Ok(photo)
}

#[tauri::command]
pub async fn cache_chat_custom_avatar_thumbnail(
    chat_id: String,
    data_url: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    if chat_id.is_empty() || chat_id.len() > 512 || chat_id.chars().any(char::is_control) {
        return Err(AppError::new(
            "chat_avatar_invalid",
            "O identificador do chat é inválido.",
        ));
    }
    let conversation = state.engine.cached_chat(chat_id.clone()).await?;
    if !conversation.is_some_and(|chat| chat.has_custom_avatar && chat.avatar_photo_ref.is_some()) {
        return Err(AppError::new(
            "chat_avatar_invalid",
            "A conversa não tem uma foto própria configurada.",
        ));
    }
    validate_chat_avatar_thumbnail(&data_url)?;
    let key = format!("chat-avatar:{}", chat_id.to_ascii_lowercase());
    state
        .engine
        .save_profile_photos(std::collections::HashMap::from([(key, Some(data_url))]))
        .await?;
    Ok(())
}

fn validate_chat_avatar_thumbnail(data_url: &str) -> Result<(), AppError> {
    let (mime, encoded) = [
        ("image/png", "data:image/png;base64,"),
        ("image/jpeg", "data:image/jpeg;base64,"),
        ("image/webp", "data:image/webp;base64,"),
    ]
    .into_iter()
    .find_map(|(mime, prefix)| data_url.strip_prefix(prefix).map(|encoded| (mime, encoded)))
    .ok_or_else(|| AppError::new("chat_avatar_invalid", "A miniatura da foto é inválida."))?;
    if encoded.is_empty()
        || encoded.len() > 700_000
        || data_url.len() > MAX_CHAT_AVATAR_THUMBNAIL_DATA_URL_BYTES
    {
        return Err(AppError::new(
            "chat_avatar_invalid",
            "A miniatura da foto excede o limite local.",
        ));
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|_| AppError::new("chat_avatar_invalid", "A miniatura da foto é inválida."))?;
    let valid = match mime {
        "image/png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "image/jpeg" => bytes.starts_with(b"\xff\xd8\xff"),
        "image/webp" => bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP",
        _ => false,
    };
    if !valid {
        return Err(AppError::new(
            "chat_avatar_invalid",
            "A miniatura da foto é inválida.",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod chat_avatar_thumbnail_tests {
    use super::*;

    #[test]
    fn accepts_a_bounded_webp_thumbnail_and_rejects_invalid_payloads() {
        let webp_signature = b"RIFF\0\0\0\0WEBP";
        let encoded = base64::engine::general_purpose::STANDARD.encode(webp_signature);
        let data_url = format!("data:image/webp;base64,{encoded}");
        assert!(validate_chat_avatar_thumbnail(&data_url).is_ok());
        assert!(validate_chat_avatar_thumbnail("data:image/png;base64,AAAA").is_err());
        assert!(
            validate_chat_avatar_thumbnail(&format!(
                "data:image/webp;base64,{}",
                "A".repeat(700_001)
            ))
            .is_err()
        );
    }
}

#[tauri::command]
pub async fn get_chat_display_user_id(state: State<'_, AppState>) -> Result<String, AppError> {
    state.engine.current_display_user_id().await
}

#[tauri::command]
pub async fn get_chat_avatar_members(
    chat_id: String,
    state: State<'_, AppState>,
) -> Result<Vec<ConversationParticipant>, AppError> {
    let members = tokio::time::timeout(
        std::time::Duration::from_secs(8),
        state.engine.chat_avatar_members(chat_id),
    )
    .await
    .map_err(|_| AppError::new("avatar_timeout", "Os participantes demoraram a carregar."))??;
    Ok(members
        .into_iter()
        .filter_map(|member| {
            let user_id = uuid::Uuid::parse_str(&member.user_id).ok()?.to_string();
            Some(ConversationParticipant {
                user_id,
                display_name: member.display_name,
            })
        })
        .collect())
}

#[tauri::command]
pub async fn list_cached_chats(state: State<'_, AppState>) -> Result<ConversationPage, AppError> {
    state.engine.list_cached_chats().await
}

#[tauri::command]
pub async fn list_cached_meeting_chats(
    offset: usize,
    limit: usize,
    state: State<'_, AppState>,
) -> Result<ConversationPage, AppError> {
    if offset > 1_000_000 {
        return Err(AppError::new(
            "invalid_offset",
            "A página solicitada é inválida.",
        ));
    }
    state
        .engine
        .list_cached_meeting_chats(offset, limit.clamp(1, 100))
        .await
}

#[tauri::command]
pub async fn get_cached_chat(
    chat_id: String,
    state: State<'_, AppState>,
) -> Result<Option<Conversation>, AppError> {
    state.engine.cached_chat(chat_id).await
}

#[tauri::command]
pub async fn refresh_chat_details(
    chat_id: String,
    state: State<'_, AppState>,
) -> Result<Conversation, AppError> {
    state.engine.refresh_chat_details(chat_id).await
}

#[tauri::command]
pub async fn get_last_selected_chat_id(
    state: State<'_, AppState>,
) -> Result<Option<String>, AppError> {
    state.engine.last_selected_chat_id().await
}

#[tauri::command]
pub async fn set_last_selected_chat_id(
    chat_id: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.engine.set_last_selected_chat_id(chat_id).await
}

#[tauri::command]
pub async fn refresh_chats(state: State<'_, AppState>) -> Result<ConversationPage, AppError> {
    tokio::time::timeout(CHAT_CATALOG_SYNC_TIMEOUT, state.engine.refresh_chats())
        .await
        .map_err(|_| {
            AppError::new(
                "chat_catalog_timeout",
                "A lista de conversas demorou demais para sincronizar. Verifique a conexão e tente novamente.",
            )
        })?
}

#[tauri::command]
pub async fn get_chat_members(
    chat_id: String,
    state: State<'_, AppState>,
) -> Result<Vec<crate::domain::message::ChatMember>, AppError> {
    state.engine.chat_members(chat_id).await
}

#[tauri::command]
pub async fn get_chat_call_link(
    chat_id: String,
    state: State<'_, AppState>,
) -> Result<String, AppError> {
    state.engine.start_chat_call(chat_id).await
}

#[tauri::command]
pub async fn get_chat_call_link_for_mode(
    chat_id: String,
    with_video: bool,
    state: State<'_, AppState>,
) -> Result<String, AppError> {
    state.engine.start_chat_call_with_mode(chat_id, with_video).await
}

#[tauri::command]
pub async fn get_chat_unread_states(
    chat_ids: Vec<String>,
    state: State<'_, AppState>,
) -> Result<Vec<ChatUnreadState>, AppError> {
    state.engine.chat_unread_states(chat_ids).await
}

#[tauri::command]
pub async fn list_saved_messages(
    state: State<'_, AppState>,
) -> Result<Vec<SavedMessage>, AppError> {
    state.engine.list_saved_messages().await
}

#[tauri::command]
pub async fn allow_priority_messages(state: State<'_, AppState>) -> Result<bool, AppError> {
    state.engine.allow_priority_messages().await
}

#[tauri::command]
pub async fn set_saved_message(
    conversation_id: String,
    root_id: String,
    message_id: String,
    saved: bool,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state
        .engine
        .set_saved_message(conversation_id, root_id, message_id, saved)
        .await
}

#[tauri::command]
pub async fn create_chat(
    input: CreateChatInput,
    state: State<'_, AppState>,
) -> Result<Conversation, AppError> {
    state.engine.create_chat(input).await
}

#[tauri::command]
pub async fn rename_group_chat(
    chat_id: String,
    topic: String,
    state: State<'_, AppState>,
) -> Result<crate::domain::message::Conversation, AppError> {
    state.engine.rename_group_chat(chat_id, topic).await
}

#[tauri::command]
pub async fn remove_group_chat_member(
    chat_id: String,
    user_id: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state
        .engine
        .remove_group_chat_member(chat_id, user_id)
        .await
}

#[tauri::command]
pub async fn add_group_chat_member(
    chat_id: String,
    user_id: String,
    share_history: bool,
    add_as_guest: bool,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state
        .engine
        .add_group_chat_member(chat_id, user_id, share_history, add_as_guest)
        .await
}

#[tauri::command]
pub async fn search_directory_people(
    query: String,
    state: State<'_, AppState>,
) -> Result<Vec<crate::domain::user::DirectoryPerson>, AppError> {
    state.graph.search_directory_people(&query).await
}

#[tauri::command]
pub async fn get_chat_user_profile(
    user_id: String,
    state: State<'_, AppState>,
) -> Result<crate::domain::user::ChatUserProfile, AppError> {
    tokio::time::timeout(
        std::time::Duration::from_secs(8),
        state.graph.chat_user_profile(&user_id),
    )
    .await
    .map_err(|_| AppError::new("teams_profile_timeout", "As informações do perfil demoraram a carregar."))?
}

#[tauri::command]
pub async fn get_chat_user_org_chart(
    user_id: String,
    state: State<'_, AppState>,
) -> Result<crate::domain::user::ChatUserOrgChart, AppError> {
    tokio::time::timeout(
        std::time::Duration::from_secs(8),
        state.graph.chat_user_org_chart(&user_id),
    )
    .await
    .map_err(|_| AppError::new("teams_org_chart_timeout", "O organograma demorou a carregar."))?
}

#[tauri::command]
pub async fn load_more_chats(state: State<'_, AppState>) -> Result<ConversationPage, AppError> {
    state.engine.load_more_chats().await
}

#[tauri::command]
pub async fn search_chat_messages(
    query: String,
    offset: usize,
    state: State<'_, AppState>,
) -> Result<ChatMessageSearchPage, AppError> {
    state.engine.search_chat_messages(query, offset).await
}

#[tauri::command]
pub async fn resolve_search_chat(
    chat_id: String,
    state: State<'_, AppState>,
) -> Result<Conversation, AppError> {
    state.engine.resolve_search_chat(chat_id).await
}

#[tauri::command]
pub async fn get_global_search_bootstrap(
    state: State<'_, AppState>,
) -> Result<crate::domain::search::GlobalSearchBootstrap, AppError> {
    state.database.global_search_bootstrap().await
}

#[tauri::command]
pub async fn record_global_search(
    query: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.database.record_global_search(query).await
}

#[tauri::command]
pub async fn remove_global_search_history(
    query: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.database.remove_global_search_history(query).await
}

#[tauri::command]
pub async fn clear_global_search_history(
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.database.clear_global_search_history().await
}

#[tauri::command]
pub async fn search_global_cached_messages(
    query: String,
    category: String,
    offset: usize,
    limit: usize,
    sender: Option<String>,
    after: Option<String>,
    before: Option<String>,
    chat_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<Vec<crate::domain::search::GlobalSearchMessageResult>, AppError> {
    state.database.search_global_cached_messages(query, category, offset, limit, sender, after, before, chat_id).await
}

#[tauri::command]
pub async fn search_global_cached_conversations(
    query: String,
    category: String,
    limit: usize,
    state: State<'_, AppState>,
) -> Result<Vec<crate::domain::search::GlobalSearchConversationResult>, AppError> {
    state.database.search_global_cached_conversations(query, category, limit).await
}

#[tauri::command]
pub async fn search_global_cached_calendar(
    query: String,
    limit: usize,
    state: State<'_, AppState>,
) -> Result<Vec<crate::domain::search::GlobalSearchCalendarResult>, AppError> {
    state.database.search_global_cached_calendar(query, limit).await
}

#[tauri::command]
pub async fn search_conversation_messages(
    chat_id: String,
    query: String,
    offset: usize,
    filters: ConversationMessageSearchFilters,
    state: State<'_, AppState>,
) -> Result<ConversationMessageSearchPage, AppError> {
    state
        .engine
        .search_conversation_messages(chat_id, query, offset, filters)
        .await
}

#[tauri::command]
pub async fn load_chat_message_context(
    chat_id: String,
    message_id: String,
    state: State<'_, AppState>,
) -> Result<crate::domain::message::ConversationMessageContext, AppError> {
    state.engine.load_message_context(chat_id, message_id).await
}

#[tauri::command]
pub async fn get_latest_messages(
    chat_id: String,
    state: State<'_, AppState>,
) -> Result<MessagePage, AppError> {
    state.engine.latest_messages(chat_id).await
}

#[tauri::command]
pub async fn get_latest_message_ids(
    chat_id: String,
    state: State<'_, AppState>,
) -> Result<MessageIdPage, AppError> {
    state.engine.latest_message_ids(chat_id).await
}

#[tauri::command]
pub async fn claim_notification_event(
    event_key: String,
    state: State<'_, AppState>,
) -> Result<bool, AppError> {
    state.engine.claim_notification_event(event_key).await
}

#[tauri::command]
pub async fn get_chat_notification_preferences(
    state: State<'_, AppState>,
) -> Result<crate::infrastructure::remote::graph::ChatNotificationPreferences, AppError> {
    state.graph.chat_notification_preferences().await
}

#[tauri::command]
pub async fn get_chat_notification_delivery_settings(
    chat_id: String,
    state: State<'_, AppState>,
) -> Result<crate::infrastructure::remote::graph::ChatNotificationDeliverySettings, AppError> {
    state
        .graph
        .chat_notification_delivery_settings(&chat_id)
        .await
}

#[tauri::command]
pub async fn get_messages_by_ids(
    chat_id: String,
    ids: Vec<String>,
    state: State<'_, AppState>,
) -> Result<Vec<Message>, AppError> {
    state.engine.messages_by_ids(chat_id, ids).await
}

#[tauri::command]
pub async fn get_message_cache_stats(
    state: State<'_, AppState>,
) -> Result<crate::application::message_cache::MessageCacheStats, AppError> {
    Ok(state.engine.message_cache_stats())
}

#[tauri::command]
pub async fn get_chat_message_count(
    chat_id: String,
    state: State<'_, AppState>,
) -> Result<u64, AppError> {
    state.engine.message_count(chat_id).await
}

#[tauri::command]
pub async fn get_message_sync_stats(
    state: State<'_, AppState>,
) -> Result<crate::application::message_engine::MessageSyncStats, AppError> {
    Ok(state.engine.sync_stats())
}

#[tauri::command]
pub async fn sync_chat_messages(
    chat_id: String,
    state: State<'_, AppState>,
) -> Result<MessagePage, AppError> {
    tokio::time::timeout(CHAT_SYNC_TIMEOUT, state.engine.sync_chat(chat_id))
        .await
        .map_err(|_| {
            AppError::new(
                "timeout",
                "A sincronização desta conversa excedeu 75 segundos. As mensagens locais continuam disponíveis; tente novamente quando a conexão estabilizar.",
            )
        })?
}

/// Force a bounded recent-message reconciliation without returning the page
/// through IPC. Startup can hydrate the persisted page after every chat has
/// been synchronized, while keeping large message payloads out of JS memory.
#[tauri::command]
pub async fn sync_chat_messages_for_startup(
    chat_id: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    tokio::time::timeout(CHAT_SYNC_TIMEOUT, async {
        state.engine.sync_chat(chat_id).await.map(|_| ())
    })
    .await
    .map_err(|_| {
        AppError::new(
            "timeout",
            "A sincronização inicial desta conversa excedeu 75 segundos. Tente novamente quando a conexão estabilizar.",
        )
    })?
}

#[tauri::command]
pub async fn sync_chat_messages_if_due(
    chat_id: String,
    state: State<'_, AppState>,
) -> Result<bool, AppError> {
    tokio::time::timeout(CHAT_SYNC_TIMEOUT, state.engine.sync_chat_if_due(chat_id))
        .await
        .map_err(|_| {
            AppError::new(
                "timeout",
                "A sincronização desta conversa excedeu 75 segundos. Ela será retomada em segundo plano.",
            )
        })?
}

/// Keep the startup wait shorter than regular history synchronization. A
/// stalled Teams request becomes a retryable splash error instead of a loader
/// that never resolves.
#[tauri::command]
pub async fn sync_chat_messages_if_due_for_startup(
    chat_id: String,
    state: State<'_, AppState>,
) -> Result<bool, AppError> {
    tokio::time::timeout(
        CHAT_STARTUP_MESSAGE_SYNC_TIMEOUT,
        state.engine.sync_chat_if_due(chat_id),
    )
    .await
    .map_err(|_| {
        AppError::new(
            "startup_message_sync_timeout",
            "A sincronização inicial das mensagens demorou demais. Verifique a conexão e tente novamente.",
        )
    })?
}

#[tauri::command]
pub async fn get_cached_chat_ids(state: State<'_, AppState>) -> Result<Vec<String>, AppError> {
    state.engine.cached_chat_ids().await
}

#[tauri::command]
pub async fn sync_background_chat_catalog_page(
    state: State<'_, AppState>,
) -> Result<bool, AppError> {
    state.engine.sync_background_chat_catalog_page().await
}

#[tauri::command]
pub async fn restart_background_chat_catalog(state: State<'_, AppState>) -> Result<(), AppError> {
    state.engine.restart_background_chat_catalog().await;
    Ok(())
}

#[tauri::command]
pub async fn sync_chat_message_ids(
    chat_id: String,
    state: State<'_, AppState>,
) -> Result<MessageIdPage, AppError> {
    state.engine.sync_chat_message_ids(chat_id).await
}

#[tauri::command]
pub async fn load_older_messages(
    chat_id: String,
    before_created_at: String,
    before_id: String,
    state: State<'_, AppState>,
) -> Result<MessagePage, AppError> {
    state
        .engine
        .load_older(chat_id, before_created_at, before_id)
        .await
}

#[tauri::command]
pub async fn load_older_message_ids(
    chat_id: String,
    before_created_at: String,
    before_id: String,
    state: State<'_, AppState>,
) -> Result<MessageIdPage, AppError> {
    state
        .engine
        .load_older_message_ids(chat_id, before_created_at, before_id)
        .await
}

#[tauri::command]
pub async fn load_newer_message_ids(
    chat_id: String,
    after_created_at: String,
    after_id: String,
    state: State<'_, AppState>,
) -> Result<MessageIdPage, AppError> {
    state
        .engine
        .load_newer_message_ids(chat_id, after_created_at, after_id)
        .await
}

#[tauri::command]
pub async fn send_message(
    chat_id: String,
    body: String,
    client_message_id: String,
    state: State<'_, AppState>,
) -> Result<Message, AppError> {
    state
        .engine
        .send_message(chat_id, body, client_message_id)
        .await
}

#[tauri::command]
pub async fn send_rich_message(
    chat_id: String,
    blocks: Vec<crate::domain::message_content::OutgoingBlock>,
    client_message_id: String,
    is_important: bool,
    state: State<'_, AppState>,
) -> Result<Message, AppError> {
    state
        .engine
        .send_rich_message(chat_id, blocks, client_message_id, is_important)
        .await
}

#[tauri::command]
pub async fn mark_chat_read(chat_id: String, state: State<'_, AppState>) -> Result<(), AppError> {
    state.engine.mark_chat_read(chat_id).await
}

#[tauri::command]
pub async fn mark_chat_unread_local(
    chat_id: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.engine.mark_chat_unread_local(chat_id).await
}

#[tauri::command]
pub async fn mark_chat_unread(chat_id: String, state: State<'_, AppState>) -> Result<(), AppError> {
    state.engine.mark_chat_unread(chat_id).await
}

#[tauri::command]
pub async fn mark_chat_unread_from_message(
    chat_id: String,
    last_message_read_date_time: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state
        .engine
        .mark_chat_unread_from(chat_id, Some(last_message_read_date_time))
        .await
}

#[tauri::command]
pub async fn set_chat_hidden(
    chat_id: String,
    hidden: bool,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.engine.set_chat_hidden(chat_id, hidden).await
}

#[tauri::command]
pub async fn leave_chat(chat_id: String, state: State<'_, AppState>) -> Result<(), AppError> {
    state.engine.leave_chat(chat_id).await
}

#[tauri::command]
pub async fn set_chat_muted(
    chat_id: String,
    muted: bool,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.engine.set_chat_muted(chat_id, muted).await
}

#[tauri::command]
pub async fn get_chat_muted(chat_id: String, state: State<'_, AppState>) -> Result<bool, AppError> {
    state.engine.chat_muted(chat_id).await
}

#[tauri::command]
pub async fn list_pinned_chat_message_ids(
    chat_id: String,
    state: State<'_, AppState>,
) -> Result<Vec<String>, AppError> {
    state.engine.pinned_chat_message_ids(chat_id).await
}

#[tauri::command]
pub async fn list_cached_pinned_chat_message_ids(
    chat_id: String,
    state: State<'_, AppState>,
) -> Result<Vec<String>, AppError> {
    state.engine.cached_pinned_chat_message_ids(chat_id).await
}

#[tauri::command]
pub async fn get_chat_message_by_id(
    chat_id: String,
    message_id: String,
    state: State<'_, AppState>,
) -> Result<Message, AppError> {
    state.engine.chat_message_by_id(chat_id, message_id).await
}

#[tauri::command]
pub async fn refresh_chat_message_from_server(
    chat_id: String,
    message_id: String,
    state: State<'_, AppState>,
) -> Result<Message, AppError> {
    state
        .engine
        .refresh_chat_message_from_server(chat_id, message_id)
        .await
}

#[tauri::command]
pub async fn list_chat_tabs(
    chat_id: String,
    state: State<'_, AppState>,
) -> Result<Vec<crate::domain::message::ChatTab>, AppError> {
    state.engine.chat_tabs(chat_id).await
}

#[tauri::command]
pub async fn delete_chat_tab(
    chat_id: String,
    tab_id: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.engine.delete_chat_tab(chat_id, tab_id).await
}

#[tauri::command]
pub async fn add_chat_website_tab(
    chat_id: String,
    display_name: String,
    website_url: String,
    state: State<'_, AppState>,
) -> Result<crate::domain::message::ChatTab, AppError> {
    state
        .engine
        .add_chat_website_tab(chat_id, display_name, website_url)
        .await
}

#[tauri::command]
pub async fn set_chat_message_pinned(
    chat_id: String,
    message_id: String,
    pinned: bool,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state
        .engine
        .set_chat_message_pinned(chat_id, message_id, pinned)
        .await
}

#[tauri::command]
pub async fn set_message_important(
    chat_id: String,
    message_id: String,
    important: bool,
    state: State<'_, AppState>,
) -> Result<Message, AppError> {
    state
        .engine
        .set_message_important(chat_id, message_id, important)
        .await
}

#[tauri::command]
pub async fn change_message_reaction(
    chat_id: String,
    message_id: String,
    reaction_type: String,
    remove: bool,
    state: State<'_, AppState>,
) -> Result<Message, AppError> {
    state
        .engine
        .change_message_reaction(chat_id, message_id, reaction_type, remove)
        .await
}

#[tauri::command]
pub async fn edit_message(
    chat_id: String,
    message_id: String,
    body: String,
    state: State<'_, AppState>,
) -> Result<Message, AppError> {
    state
        .engine
        .change_message(chat_id, message_id, Some(body))
        .await
}

#[tauri::command]
pub async fn delete_message(
    chat_id: String,
    message_id: String,
    state: State<'_, AppState>,
) -> Result<Message, AppError> {
    state.engine.change_message(chat_id, message_id, None).await
}

#[tauri::command]
pub async fn restore_message(
    chat_id: String,
    message_id: String,
    state: State<'_, AppState>,
) -> Result<Message, AppError> {
    state.engine.restore_message(chat_id, message_id).await
}

