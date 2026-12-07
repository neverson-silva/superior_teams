use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use url::Url;

use crate::{
    application::message_cache::{MessageCacheStats, MessageLru},
    application::message_remote::MessageRemote,
    domain::message::{
        ChatMember, ChatMessageSearchPage, ChatUnreadState, Conversation,
        ConversationMessageContext, ConversationMessageSearchFilters,
        ConversationMessageSearchPage, ConversationPage, ConversationParticipant, CreateChatInput,
        DELETED_MESSAGE_LABEL, Message, MessageIdPage, MessagePage, MessageWindowCursor,
        SavedMessage, graph_reaction_name, reaction_unicode, same_user,
    },
    domain::message_content::{ImageSource, MAX_MESSAGE_IMAGE_BYTES, MessageBlock},
    domain::user::CurrentUserProfile,
    errors::AppError,
    infrastructure::local::database::Database,
};

const CHAT_PIN_REMOTE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(25);
const CHAT_PIN_READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);
const CHAT_MESSAGE_RECONCILIATION_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

const PAGE_SIZE: usize = 50;
const MAX_RECENT_CATCHUP_PAGES: usize = 5;
const MAX_UNREAD_CHAT_IDS: usize = 200;

type ChatOperationLocks =
    tauri::async_runtime::Mutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>>;

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageSyncStats {
    pub remote_page_requests: u64,
    pub chat_catalog_page_requests: u64,
    pub fresh_sync_skips: u64,
    pub duplicate_sync_skips: u64,
}

fn id_page(page: MessagePage) -> MessageIdPage {
    MessageIdPage {
        items: page
            .items
            .into_iter()
            .map(|message| MessageWindowCursor {
                id: message.id,
                created_at: message.created_at,
            })
            .collect(),
        has_more_older: page.has_more_older,
        has_more_newer: false,
    }
}

fn message_preview(message: &Message) -> String {
    message.sidebar_preview()
}

fn page_reaches_message(messages: &[Message], anchor: Option<&Message>) -> bool {
    let Some(anchor) = anchor else {
        return true;
    };
    let Ok(anchor_time) = chrono::DateTime::parse_from_rfc3339(&anchor.created_at) else {
        return false;
    };
    messages.iter().any(|message| {
        chrono::DateTime::parse_from_rfc3339(&message.created_at)
            .ok()
            .is_some_and(|time| {
                time < anchor_time || (time == anchor_time && message.id <= anchor.id)
            })
    })
}

#[derive(Clone)]
pub struct MessageEngine<R: MessageRemote> {
    database: Database,
    remote: R,
    chat_next_link: Arc<tauri::async_runtime::Mutex<Option<String>>>,
    background_chat_next_link: Arc<tauri::async_runtime::Mutex<Option<String>>>,
    background_chat_catalog_sync: Arc<tauri::async_runtime::Mutex<()>>,
    background_chat_catalog_complete: Arc<AtomicBool>,
    chat_catalog_page_requests: Arc<AtomicU64>,
    history_sync: Arc<tauri::async_runtime::Mutex<()>>,
    chat_sync_locks: Arc<ChatOperationLocks>,
    chat_pin_locks: Arc<ChatOperationLocks>,
    sync_permits: Arc<tokio::sync::Semaphore>,
    remote_page_requests: Arc<AtomicU64>,
    fresh_sync_skips: Arc<AtomicU64>,
    duplicate_sync_skips: Arc<AtomicU64>,
    read_state_sync: Arc<tauri::async_runtime::Mutex<()>>,
    display_user_id: Arc<tokio::sync::RwLock<Option<String>>>,
    message_cache: Arc<MessageLru>,
}

impl<R: MessageRemote> MessageEngine<R> {
    pub fn new(database: Database, remote: R) -> Self {
        Self {
            database,
            remote,
            chat_next_link: Arc::new(tauri::async_runtime::Mutex::new(None)),
            background_chat_next_link: Arc::new(tauri::async_runtime::Mutex::new(None)),
            background_chat_catalog_sync: Arc::default(),
            background_chat_catalog_complete: Arc::new(AtomicBool::new(false)),
            chat_catalog_page_requests: Arc::new(AtomicU64::new(0)),
            history_sync: Arc::default(),
            chat_sync_locks: Arc::default(),
            chat_pin_locks: Arc::default(),
            sync_permits: Arc::new(tokio::sync::Semaphore::new(2)),
            remote_page_requests: Arc::new(AtomicU64::new(0)),
            fresh_sync_skips: Arc::new(AtomicU64::new(0)),
            duplicate_sync_skips: Arc::new(AtomicU64::new(0)),
            read_state_sync: Arc::default(),
            display_user_id: Arc::default(),
            message_cache: Arc::default(),
        }
    }

    pub async fn list_cached_chats(&self) -> Result<ConversationPage, AppError> {
        let mut page = self.database.list_conversations_page(0, PAGE_SIZE).await?;
        // Startup may read this cache while the catalog request is in flight.
        page.has_more |= self
            .chat_next_link
            .try_lock()
            .is_ok_and(|cursor| cursor.is_some());
        Ok(page)
    }

    pub async fn list_cached_meeting_chats(
        &self,
        offset: usize,
        limit: usize,
    ) -> Result<ConversationPage, AppError> {
        self.database
            .list_cached_meeting_conversations_page(offset, limit)
            .await
    }

    pub async fn cached_chat_ids(&self) -> Result<Vec<String>, AppError> {
        self.database.cached_chat_ids().await
    }

    pub fn sync_stats(&self) -> MessageSyncStats {
        MessageSyncStats {
            remote_page_requests: self.remote_page_requests.load(Ordering::Relaxed),
            chat_catalog_page_requests: self.chat_catalog_page_requests.load(Ordering::Relaxed),
            fresh_sync_skips: self.fresh_sync_skips.load(Ordering::Relaxed),
            duplicate_sync_skips: self.duplicate_sync_skips.load(Ordering::Relaxed),
        }
    }

    pub async fn cached_chat(&self, chat_id: String) -> Result<Option<Conversation>, AppError> {
        self.database.conversation_by_id(chat_id).await
    }

    pub async fn resolve_search_chat(&self, chat_id: String) -> Result<Conversation, AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        if let Some(conversation) = self.database.conversation_by_id(chat_id.clone()).await? {
            return Ok(conversation);
        }
        let current_user_id = self.display_user().await?;
        let conversation = tokio::time::timeout(
            std::time::Duration::from_secs(12),
            self.remote.chat_details(chat_id, current_user_id),
        )
        .await
        .map_err(|_| {
            AppError::new(
                "chat_search_resolve_timeout",
                "O Teams demorou para abrir a conversa encontrada.",
            )
        })??;
        self.database
            .save_conversations(vec![conversation.clone()])
            .await?;
        Ok(conversation)
    }

    pub async fn refresh_chat_details(&self, chat_id: String) -> Result<Conversation, AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        if self
            .database
            .conversation_by_id(chat_id.clone())
            .await?
            .is_none()
        {
            return Err(AppError::new(
                "chat_not_found",
                "A conversa não está disponível.",
            ));
        }
        let current_user_id = self.display_user().await?;
        let conversation = tokio::time::timeout(
            std::time::Duration::from_secs(12),
            self.remote.chat_details(chat_id, current_user_id),
        )
        .await
        .map_err(|_| {
            AppError::new(
                "chat_details_timeout",
                "O Teams demorou para confirmar os dados atualizados da conversa.",
            )
        })??;
        self.database
            .save_conversations(vec![conversation.clone()])
            .await?;
        Ok(conversation)
    }

    pub async fn last_selected_chat_id(&self) -> Result<Option<String>, AppError> {
        self.database.last_selected_chat_id().await
    }

    pub async fn set_last_selected_chat_id(&self, chat_id: String) -> Result<(), AppError> {
        if chat_id.is_empty() || chat_id.len() > 512 || chat_id.chars().any(char::is_control) {
            return Err(AppError::new(
                "invalid_chat_id",
                "A conversa selecionada é inválida.",
            ));
        }
        self.database.set_last_selected_chat_id(chat_id).await
    }

    pub async fn cached_profile_photos(
        &self,
        user_ids: Vec<String>,
    ) -> Result<std::collections::HashMap<String, Option<String>>, AppError> {
        self.database.cached_profile_photos(user_ids).await
    }

    pub async fn save_profile_photos(
        &self,
        photos: std::collections::HashMap<String, Option<String>>,
    ) -> Result<(), AppError> {
        self.database.save_profile_photos(photos).await
    }

    pub async fn has_local_account_identity(&self) -> Result<bool, AppError> {
        Ok(self.database.current_user_id().await?.is_some())
    }

    /// Confirms and persists the signed-in account ID before account-scoped
    /// caches are read or written. This is normally a local no-op after auth.
    pub async fn ensure_current_user_id(&self) -> Result<String, AppError> {
        self.validate_current_user().await
    }

    pub async fn cached_current_user_profile(
        &self,
    ) -> Result<Option<CurrentUserProfile>, AppError> {
        let Some(profile) = self.database.cached_current_user_profile().await? else {
            return Ok(None);
        };
        let current_user_id = self.database.current_user_id().await?;
        Ok(current_user_id
            .as_deref()
            .is_some_and(|id| same_user(id, &profile.id))
            .then_some(profile))
    }

    pub async fn save_current_user_profile(
        &self,
        profile: CurrentUserProfile,
    ) -> Result<(), AppError> {
        let Some(current_user_id) = self.database.current_user_id().await? else {
            return Err(AppError::new(
                "account_identity_missing",
                "O identificador da conta precisa ser confirmado antes de salvar o perfil local.",
            ));
        };
        if !same_user(&current_user_id, &profile.id) {
            return Err(AppError::new(
                "account_identity_mismatch",
                "O perfil recebido não pertence à conta local atual.",
            ));
        }
        self.database.save_current_user_profile(profile).await
    }

    pub async fn chat_unread_states(
        &self,
        chat_ids: Vec<String>,
    ) -> Result<Vec<ChatUnreadState>, AppError> {
        if chat_ids.len() > MAX_UNREAD_CHAT_IDS
            || chat_ids
                .iter()
                .any(|id| id.is_empty() || id.len() > 512 || id.chars().any(char::is_control))
        {
            return Err(AppError::new(
                "invalid_chat_ids",
                "A lista de conversas para consultar o estado de leitura está inválida.",
            ));
        }
        if chat_ids.is_empty() {
            return Ok(Vec::new());
        }
        let current_user_id = self.database.current_user_id().await?.unwrap_or_default();
        self.remote
            .chat_unread_states(current_user_id, chat_ids)
            .await
    }

    pub async fn list_saved_messages(&self) -> Result<Vec<SavedMessage>, AppError> {
        self.remote.list_saved_messages().await
    }

    pub async fn allow_priority_messages(&self) -> Result<bool, AppError> {
        self.validate_current_user().await?;
        self.remote.allow_priority_messages().await
    }

    pub async fn set_saved_message(
        &self,
        conversation_id: String,
        root_id: String,
        message_id: String,
        saved: bool,
    ) -> Result<(), AppError> {
        let invalid = |value: &str| {
            value.is_empty() || value.len() > 512 || value.chars().any(char::is_control)
        };
        if invalid(&conversation_id) || invalid(&root_id) || invalid(&message_id) {
            return Err(AppError::new(
                "saved_message_target_invalid",
                "A conversa ou mensagem para salvar está inválida.",
            ));
        }
        if message_id.parse::<u64>().is_err() {
            return Err(AppError::new(
                "saved_message_id_invalid",
                "Esta mensagem não pode ser salva pela sessão Teams atual.",
            ));
        }
        self.remote
            .set_saved_message(conversation_id, root_id, message_id, saved)
            .await
    }

    pub async fn search_chat_messages(
        &self,
        query: String,
        offset: usize,
    ) -> Result<ChatMessageSearchPage, AppError> {
        let query = query.trim();
        let length = query.chars().count();
        if !(2..=256).contains(&length) {
            return Err(AppError::new(
                "search_query_invalid",
                "Digite entre 2 e 256 caracteres para buscar mensagens.",
            ));
        }
        if offset > 10_000 {
            return Err(AppError::new(
                "search_offset_invalid",
                "A busca chegou ao limite de páginas disponíveis.",
            ));
        }
        self.remote
            .search_chat_messages(query.to_owned(), offset)
            .await
    }

    pub async fn search_conversation_messages(
        &self,
        chat_id: String,
        query: String,
        offset: usize,
        filters: ConversationMessageSearchFilters,
    ) -> Result<ConversationMessageSearchPage, AppError> {
        let chat_id = chat_id.trim().to_owned();
        let query = query.trim().to_owned();
        let length = query.chars().count();
        if chat_id.is_empty() || chat_id.len() > 512 || chat_id.chars().any(char::is_control) {
            return Err(AppError::new(
                "search_chat_invalid",
                "A conversa selecionada é inválida.",
            ));
        }
        if !(2..=256).contains(&length) {
            return Err(AppError::new(
                "search_query_invalid",
                "Digite entre 2 e 256 caracteres para buscar mensagens.",
            ));
        }
        if offset > 100_000 {
            return Err(AppError::new(
                "search_offset_invalid",
                "A busca chegou ao limite de páginas disponíveis.",
            ));
        }

        const RESULT_PAGE_SIZE: usize = 20;
        const MAX_OLDER_PAGES_PER_SEARCH: usize = 12;
        // Ask the local database for the requested result page plus one sentinel. OFFSET
        // keeps result pagination independent from the bounded older-history
        // scan performed below; limiting the entire match set to 250 made
        // later pages repeat forever and hid older matches.
        let wanted = RESULT_PAGE_SIZE + 1;
        let mut matches = self
            .database
            .search_messages_in_chat(
                chat_id.clone(),
                query.clone(),
                wanted,
                offset,
                filters.clone(),
            )
            .await?;
        let mut cursor = self.database.oldest_message_cursor(chat_id.clone()).await?;
        let mut has_more_history = self
            .database
            .get_older_next_link(chat_id.clone())
            .await?
            .is_some();

        for _ in 0..MAX_OLDER_PAGES_PER_SEARCH {
            if matches.len() >= wanted || !has_more_history {
                break;
            }
            let Some(oldest) = cursor.take() else {
                // A saved remote cursor without a local anchor cannot be
                // advanced safely. Stop advertising another page instead of
                // returning an endlessly clickable continuation.
                has_more_history = false;
                break;
            };
            let page = self
                .load_older(chat_id.clone(), oldest.created_at, oldest.id)
                .await?;
            has_more_history = page.has_more_older;
            if let Some(next_oldest) = page.items.first() {
                cursor = Some(MessageWindowCursor {
                    id: next_oldest.id.clone(),
                    created_at: next_oldest.created_at.clone(),
                });
            }
            if page.items.is_empty() {
                has_more_history = false;
                break;
            }
            matches = self
                .database
                .search_messages_in_chat(
                    chat_id.clone(),
                    query.clone(),
                    wanted,
                    offset,
                    filters.clone(),
                )
                .await?;
        }

        let has_scanned_more_results = matches.len() > RESULT_PAGE_SIZE;
        let items = matches
            .into_iter()
            .take(RESULT_PAGE_SIZE)
            .collect::<Vec<_>>();
        // The next offset counts results already shown. If the bounded remote
        // scan ended before finding a full page, keep the offset at the number
        // actually delivered so a subsequent scan cannot skip unseen hits.
        let next_offset = if has_scanned_more_results {
            Some(offset + RESULT_PAGE_SIZE)
        } else if has_more_history {
            Some(offset + items.len())
        } else {
            None
        };
        Ok(ConversationMessageSearchPage {
            items,
            next_offset,
            has_more_history,
        })
    }

    /// Load a bounded window around one search hit from the local database. Search has
    /// already materialized any remote pages it inspected, so navigation does
    /// not perform a second, unbounded history scan.
    pub async fn load_message_context(
        &self,
        chat_id: String,
        message_id: String,
    ) -> Result<ConversationMessageContext, AppError> {
        let chat_id = chat_id.trim().to_owned();
        let message_id = message_id.trim().to_owned();
        if chat_id.is_empty()
            || chat_id.len() > 512
            || chat_id.chars().any(char::is_control)
            || message_id.is_empty()
            || message_id.len() > 512
            || message_id.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "message_context_invalid",
                "A mensagem selecionada é inválida.",
            ));
        }
        const CONTEXT_PAGE: usize = 30;
        let target = match self
            .database
            .get_message(chat_id.clone(), message_id.clone())
            .await?
        {
            Some(message) => message,
            None => {
                // Global Graph search can find messages older than the local
                // conversation window. Fetch a bounded provider window around
                // the selected ID, persist it through the same local-store path,
                // then build the usual context from the index.
                let current_user_id = self.display_user().await?;
                let messages = self
                    .remote
                    .search_message_context(chat_id.clone(), message_id.clone(), current_user_id)
                    .await?;
                if !messages.iter().any(|message| message.id == message_id) {
                    return Err(AppError::new(
                        "message_context_missing",
                        "A mensagem encontrada não está mais disponível no histórico desta conversa.",
                    ));
                }
                self.database.save_graph_messages(messages).await?;
                self.database
                    .get_message(chat_id.clone(), message_id.clone())
                    .await?
                    .ok_or_else(|| {
                        AppError::new(
                            "message_context_missing",
                            "A mensagem encontrada não foi salva no histórico local.",
                        )
                    })?
            }
        };
        let before = self
            .database
            .messages_before(
                chat_id.clone(),
                target.created_at.clone(),
                target.id.clone(),
                CONTEXT_PAGE,
            )
            .await?;
        let (after, has_more_newer) = self
            .database
            .messages_after(
                chat_id.clone(),
                target.created_at.clone(),
                target.id.clone(),
                CONTEXT_PAGE,
            )
            .await?;
        let mut items = Vec::with_capacity(before.items.len() + 1 + after.len());
        items.extend(before.items);
        items.push(target);
        items.extend(after);
        let mut page = MessagePage {
            items,
            has_more_older: before.has_more_older,
        };
        classify_messages(&mut page, &self.display_user().await?);
        self.cache_messages(&page.items);
        Ok(ConversationMessageContext {
            chat_id,
            target_message_id: message_id,
            items: page.items,
            has_more_older: page.has_more_older,
            has_more_newer,
        })
    }

    pub async fn synchronize_account(&self, user_id: String) -> Result<(), AppError> {
        if user_id.trim().is_empty() {
            return Err(AppError::new(
                "account_identity_missing",
                "O Microsoft Graph não retornou o identificador da conta.",
            ));
        }
        let _history = self.history_sync.lock().await;
        let mut cursor = self.chat_next_link.lock().await;
        let _catalog = self.background_chat_catalog_sync.lock().await;
        let previous = self.database.current_user_id().await?;
        if !previous
            .as_deref()
            .is_some_and(|id| same_user(id, &user_id))
        {
            let derived_identity = self.display_user_id.read().await;
            if previous.is_some()
                || !derived_identity
                    .as_deref()
                    .is_some_and(|id| same_user(id, &user_id))
            {
                self.database.clear_account_data().await?;
                *cursor = None;
                *self.background_chat_next_link.lock().await = None;
                self.background_chat_catalog_complete
                    .store(false, Ordering::Release);
            }
            drop(derived_identity);
            self.database.save_current_user_id(user_id).await?;
            self.message_cache.clear();
        }
        Ok(())
    }

    pub async fn clear_local_account_data(&self) -> Result<(), AppError> {
        let _history = self.history_sync.lock().await;
        let mut cursor = self.chat_next_link.lock().await;
        let _catalog = self.background_chat_catalog_sync.lock().await;
        self.database.clear_account_data().await?;
        self.message_cache.clear();
        self.reset_display_user().await;
        *cursor = None;
        *self.background_chat_next_link.lock().await = None;
        self.background_chat_catalog_complete
            .store(false, Ordering::Release);
        Ok(())
    }

    pub async fn refresh_chats(&self) -> Result<ConversationPage, AppError> {
        // ChatSvc addresses the signed-in account as `ME`; listing conversations must
        // not be blocked by a separate Microsoft Graph `/me` permission.
        // Serialize refreshes with pagination: a page cursor is valid only for the
        // list snapshot that produced it. Keep the lock through the request and
        // cache write so a concurrent refresh cannot restore an older cursor.
        let mut cursor = self.chat_next_link.lock().await;
        let _catalog = self.background_chat_catalog_sync.lock().await;
        *cursor = None;
        let current_user_id = self.database.current_user_id().await?.unwrap_or_default();
        self.chat_catalog_page_requests
            .fetch_add(1, Ordering::Relaxed);
        let page = self.remote.list_chats(current_user_id, None).await?;
        if let Some(id) = page.display_user_id {
            *self.display_user_id.write().await = Some(id);
        }
        self.database
            .save_conversations(page.conversations.clone())
            .await?;
        self.database
            .set_catalog_page_order(
                page.conversations
                    .iter()
                    .map(|chat| chat.id.clone())
                    .collect(),
                true,
            )
            .await?;
        let items = self
            .database
            .conversations_for_ids(
                page.conversations
                    .iter()
                    .map(|chat| chat.id.clone())
                    .collect(),
            )
            .await?;
        *cursor = page.next_link.clone();
        *self.background_chat_next_link.lock().await = page.next_link.clone();
        self.background_chat_catalog_complete
            .store(page.next_link.is_none(), Ordering::Release);
        let has_more = cursor.is_some();
        Ok(ConversationPage { items, has_more })
    }

    pub async fn load_more_chats(&self) -> Result<ConversationPage, AppError> {
        let mut cursor = self.chat_next_link.lock().await;
        let Some(next_link) = cursor.clone() else {
            return Ok(ConversationPage {
                items: Vec::new(),
                has_more: false,
            });
        };
        let current_user_id = self.display_user().await?;
        let _catalog = self.background_chat_catalog_sync.lock().await;
        self.chat_catalog_page_requests
            .fetch_add(1, Ordering::Relaxed);
        let remote = match self
            .remote
            .list_chats(current_user_id, Some(next_link))
            .await
        {
            Ok(remote) => remote,
            Err(error) if error.code == "teams_chat_cursor" => {
                // A stale private-service cursor must never strand the UI in an
                // error state. Restart from the first page using the live session.
                drop(_catalog);
                *cursor = None;
                drop(cursor);
                return self.refresh_chats().await;
            }
            Err(error) => return Err(error),
        };
        self.database
            .save_conversations(remote.conversations.clone())
            .await?;
        self.database
            .set_catalog_page_order(
                remote
                    .conversations
                    .iter()
                    .map(|chat| chat.id.clone())
                    .collect(),
                false,
            )
            .await?;
        let items = self
            .database
            .conversations_for_ids(
                remote
                    .conversations
                    .iter()
                    .map(|chat| chat.id.clone())
                    .collect(),
            )
            .await?;
        if let Some(id) = remote.display_user_id {
            *self.display_user_id.write().await = Some(id);
        }
        *cursor = remote.next_link.clone();
        *self.background_chat_next_link.lock().await = remote.next_link.clone();
        self.background_chat_catalog_complete
            .store(remote.next_link.is_none(), Ordering::Release);
        Ok(ConversationPage {
            items,
            has_more: cursor.is_some(),
        })
    }

    /// Follows the same conversation-list cursor as the UI, but persists each
    /// bounded page independently so background message sync can reach chats the
    /// user has not scrolled to yet. This never loads message history.
    pub async fn sync_background_chat_catalog_page(&self) -> Result<bool, AppError> {
        let mut foreground_cursor = self.chat_next_link.lock().await;
        let _catalog = self.background_chat_catalog_sync.lock().await;
        if self
            .background_chat_catalog_complete
            .load(Ordering::Acquire)
        {
            return Ok(false);
        }
        let mut cursor = self.background_chat_next_link.lock().await;
        let current_user_id = self.database.current_user_id().await?.unwrap_or_default();
        self.chat_catalog_page_requests
            .fetch_add(1, Ordering::Relaxed);
        let page = match self
            .remote
            .list_chats(current_user_id.clone(), cursor.clone())
            .await
        {
            Ok(page) => page,
            Err(error) if error.code == "teams_chat_cursor" && cursor.is_some() => {
                *cursor = None;
                self.chat_catalog_page_requests
                    .fetch_add(1, Ordering::Relaxed);
                self.remote.list_chats(current_user_id, None).await?
            }
            Err(error) => return Err(error),
        };
        if let Some(id) = page.display_user_id {
            *self.display_user_id.write().await = Some(id);
        }
        let first_page = cursor.is_none();
        self.database
            .save_conversations(page.conversations.clone())
            .await?;
        self.database
            .set_catalog_page_order(
                page.conversations
                    .iter()
                    .map(|chat| chat.id.clone())
                    .collect(),
                first_page,
            )
            .await?;
        if first_page && foreground_cursor.is_none() {
            *foreground_cursor = page.next_link.clone();
        }
        *cursor = page.next_link;
        let has_more = cursor.is_some();
        self.background_chat_catalog_complete
            .store(!has_more, Ordering::Release);
        Ok(has_more)
    }

    pub async fn restart_background_chat_catalog(&self) {
        let _catalog = self.background_chat_catalog_sync.lock().await;
        *self.background_chat_next_link.lock().await = None;
        self.background_chat_catalog_complete
            .store(false, Ordering::Release);
    }

    pub async fn latest_messages(&self, chat_id: String) -> Result<MessagePage, AppError> {
        let mut page = self.database.latest_messages(chat_id, PAGE_SIZE).await?;
        classify_messages(&mut page, &self.display_user().await?);
        if let Some(message) = page.items.last() {
            let preview = message_preview(message);
            if !preview.trim().is_empty() {
                self.database
                    .update_conversation_preview(
                        message.chat_id.clone(),
                        preview,
                        message.created_at.clone(),
                    )
                    .await?;
            }
        }
        self.cache_messages(&page.items);
        Ok(page)
    }

    pub async fn latest_message_ids(&self, chat_id: String) -> Result<MessageIdPage, AppError> {
        let page = self.latest_messages(chat_id).await?;
        Ok(id_page(page))
    }

    pub async fn messages_by_ids(
        &self,
        chat_id: String,
        ids: Vec<String>,
    ) -> Result<Vec<Message>, AppError> {
        if ids.len() > 40
            || ids
                .iter()
                .any(|id| id.is_empty() || id.len() > 512 || id.chars().any(char::is_control))
        {
            return Err(AppError::new(
                "message_window_invalid",
                "A janela visível de mensagens é inválida.",
            ));
        }
        let mut found = std::collections::HashMap::with_capacity(ids.len());
        let mut missing = Vec::new();
        for id in &ids {
            if let Some(message) = self.message_cache.get(&chat_id, id) {
                found.insert(id.clone(), message);
            } else {
                missing.push(id.clone());
            }
        }
        if !missing.is_empty() {
            let messages = self.database.messages_by_ids(chat_id, missing).await?;
            for message in messages {
                self.message_cache.insert(message.clone());
                found.insert(message.id.clone(), message);
            }
        }
        Ok(ids.into_iter().filter_map(|id| found.remove(&id)).collect())
    }

    pub fn message_cache_stats(&self) -> MessageCacheStats {
        self.message_cache.stats()
    }

    pub(crate) fn invalidate_message_record(&self, chat_id: &str, message_id: &str) {
        self.message_cache.remove(chat_id, message_id);
    }

    pub async fn message_count(&self, chat_id: String) -> Result<u64, AppError> {
        self.database.message_count(chat_id).await
    }

    fn cache_messages(&self, messages: &[Message]) {
        for message in messages {
            self.message_cache.insert(message.clone());
        }
    }

    async fn chat_sync_gate(&self, chat_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        Self::chat_operation_gate(&self.chat_sync_locks, chat_id).await
    }

    async fn chat_operation_gate(
        locks: &ChatOperationLocks,
        chat_id: &str,
    ) -> Arc<tokio::sync::Mutex<()>> {
        let mut gates = locks.lock().await;
        gates.retain(|_, gate| gate.strong_count() > 0);
        if let Some(gate) = gates.get(chat_id).and_then(Weak::upgrade) {
            return gate;
        }
        let gate = Arc::new(tokio::sync::Mutex::new(()));
        gates.insert(chat_id.to_owned(), Arc::downgrade(&gate));
        gate
    }

    pub async fn load_section_chats(
        &self,
        chat_ids: Vec<String>,
        allow_remote: bool,
    ) -> Result<crate::domain::chat_section::SectionChatLoadResult, AppError> {
        if chat_ids.len() > 6
            || chat_ids.iter().any(|id| {
                (!(id.starts_with("19:") && !id.ends_with("@thread.tacv2")) && id != "48:notes")
                    || id.len() > 512
                    || id.chars().any(char::is_control)
            })
        {
            return Err(AppError::new(
                "section_chat_ids_invalid",
                "As conversas da seção são inválidas.",
            ));
        }
        let mut user_id: Option<String> = None;
        let mut chats = Vec::new();
        let mut unresolved_chat_ids = Vec::new();
        for batch in chat_ids.chunks(2) {
            let mut requests = tokio::task::JoinSet::new();
            for id in batch {
                // Section snapshots can outlive the chat-list catalog. Hidden
                // chats and meeting history are not eligible for ordinary
                // sidebar hydration; the dedicated Meetings filter owns that
                // history, while active meetings arrive through the catalog.
                if id.to_ascii_lowercase().starts_with("19:meeting_")
                    || self.database.conversation_is_hidden(id.clone()).await?
                {
                    continue;
                }
                if let Some(cached) = self.database.conversation_by_id(id.clone()).await? {
                    if cached.chat_type.trim().eq_ignore_ascii_case("meeting") {
                        continue;
                    }
                    chats.push(cached);
                    continue;
                }
                if id == "48:notes" {
                    chats.push(Conversation {
                        id: id.clone(),
                        title: "Conta".into(),
                        preview: String::new(),
                        last_message_at: None,
                        effective_activity_at: None,
                        catalog_order: None,
                        is_active_meeting: None,
                        chat_type: "oneOnOne".into(),
                        is_unread: None,
                        avatar_members: Vec::new(),
                        has_custom_avatar: false,
                        avatar_photo_ref: None,
                        activity_moves_chat: None,
                    });
                    continue;
                }
                if !allow_remote {
                    unresolved_chat_ids.push(id.clone());
                    continue;
                }
                let current_user_id = match user_id.as_ref() {
                    Some(user_id) => user_id.clone(),
                    None => {
                        let resolved = self.display_user().await?;
                        user_id = Some(resolved.clone());
                        resolved
                    }
                };
                let remote = self.remote.clone();
                let user_id = current_user_id;
                let id = id.clone();
                requests.spawn(async move {
                    let result = tokio::time::timeout(
                        std::time::Duration::from_secs(8),
                        remote.chat_details(id.clone(), user_id.clone()),
                    )
                    .await;
                    (id, user_id, result)
                });
            }
            while let Some(result) = requests.join_next().await {
                let Ok((id, request_user_id, result)) = result else {
                    continue;
                };
                match result {
                    Ok(Ok(chat)) => {
                        if chat.chat_type.trim().eq_ignore_ascii_case("meeting")
                            || chat.id.to_ascii_lowercase().starts_with("19:meeting_")
                            || self.database.conversation_is_hidden(id.clone()).await?
                        {
                            continue;
                        }
                        self.database.save_conversations(vec![chat.clone()]).await?;
                        chats.push(chat);
                    }
                    Ok(Err(error))
                        if matches!(
                            error.code.as_str(),
                            "connection_lost"
                                | "graph_throttled"
                                | "teams_rate_limited"
                                | "timeout"
                        ) =>
                    {
                        tokio::time::sleep(std::time::Duration::from_millis(350)).await;
                        match tokio::time::timeout(
                            std::time::Duration::from_secs(8),
                            self.remote.chat_details(id.clone(), request_user_id),
                        )
                        .await
                        {
                            Ok(Ok(chat)) => {
                                self.database.save_conversations(vec![chat.clone()]).await?;
                                chats.push(chat);
                            }
                            _ => unresolved_chat_ids.push(id),
                        }
                    }
                    Ok(Err(_)) | Err(_) => unresolved_chat_ids.push(id),
                }
            }
        }
        Ok(crate::domain::chat_section::SectionChatLoadResult {
            items: chats,
            unresolved_chat_ids,
        })
    }

    pub async fn chat_members(&self, chat_id: String) -> Result<Vec<ChatMember>, AppError> {
        if chat_id.trim().is_empty() || chat_id.len() > 512 || chat_id.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "invalid_chat_id",
                "O identificador da conversa é inválido.",
            ));
        }
        let mut members = self.remote.chat_members(chat_id).await?;
        let current_user_id = self.display_user().await?;
        members.sort_by_key(|member| {
            member
                .user_id
                .as_deref()
                .is_some_and(|id| same_user(id, &current_user_id))
        });
        Ok(members)
    }

    pub async fn start_chat_call(&self, chat_id: String) -> Result<String, AppError> {
        self.start_chat_call_with_mode(chat_id, true).await
    }

    pub async fn start_chat_call_with_mode(
        &self,
        chat_id: String,
        with_video: bool,
    ) -> Result<String, AppError> {
        if chat_id.trim().is_empty() || chat_id.len() > 512 || chat_id.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "invalid_chat_id",
                "O identificador da conversa é inválido.",
            ));
        }
        let current_user_id = self.validate_current_user().await?;
        let users = self
            .remote
            .chat_call_targets(chat_id, current_user_id)
            .await?;
        if users.is_empty() {
            return Err(AppError::new(
                "chat_call_no_targets",
                "O Graph não retornou o e-mail dos participantes. Não é possível iniciar uma chamada direta para este chat.",
            ));
        }
        teams_direct_call_url(&users, with_video)
    }

    pub async fn chat_meeting_participant_ids(
        &self,
        chat_id: String,
    ) -> Result<Vec<String>, AppError> {
        if chat_id.trim().is_empty() || chat_id.len() > 512 || chat_id.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "invalid_chat_id",
                "O identificador da conversa é inválido.",
            ));
        }
        let current_user_id = self.validate_current_user().await?;
        let members = self.remote.chat_members(chat_id).await?;
        let mut seen = HashSet::new();
        Ok(members
            .into_iter()
            .filter_map(|member| member.user_id)
            .filter(|user_id| {
                !same_user(user_id, &current_user_id)
                    && !user_id.trim().is_empty()
                    && user_id.len() <= 512
                    && !user_id.chars().any(char::is_control)
                    && seen.insert(user_id.to_ascii_lowercase())
            })
            .collect())
    }

    pub async fn chat_avatar_members(
        &self,
        chat_id: String,
    ) -> Result<Vec<ConversationParticipant>, AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        let current_user_id = self.display_user().await?;
        if current_user_id.trim().is_empty() {
            return Ok(Vec::new());
        }
        if let Some(cached) = self.database.conversation_by_id(chat_id.clone()).await?
            && !cached.avatar_members.is_empty()
        {
            return Ok(cached.avatar_members.into_iter().take(4).collect());
        }
        let members: Vec<_> = self
            .chat_members(chat_id.clone())
            .await?
            .into_iter()
            .filter_map(|member| {
                let user_id = member.user_id?;
                if same_user(&user_id, &current_user_id) {
                    return None;
                }
                Some(ConversationParticipant {
                    user_id,
                    display_name: member.display_name,
                })
            })
            .take(4)
            .collect();
        if let Some(mut cached) = self.database.conversation_by_id(chat_id).await? {
            if !members.is_empty() {
                cached.avatar_members = members.clone();
                self.database.save_conversations(vec![cached]).await?;
            }
        }
        Ok(members)
    }

    pub async fn current_display_user_id(&self) -> Result<String, AppError> {
        self.display_user().await
    }

    async fn display_user(&self) -> Result<String, AppError> {
        if let Some(id) = self.display_user_id.read().await.clone() {
            return Ok(id);
        }
        Ok(self.database.current_user_id().await?.unwrap_or_default())
    }

    pub async fn reset_display_user(&self) {
        *self.display_user_id.write().await = None;
    }

    pub async fn create_chat(&self, input: CreateChatInput) -> Result<Conversation, AppError> {
        let current_user_id = self.validate_current_user().await?;
        let input = normalize_create_chat_input(input)?;
        let conversation = self.remote.create_chat(current_user_id, input).await?;
        self.database
            .save_conversation_if_missing(conversation.clone())
            .await?;
        Ok(conversation)
    }

    pub async fn rename_group_chat(
        &self,
        chat_id: String,
        topic: String,
    ) -> Result<Conversation, AppError> {
        if chat_id.trim().is_empty() || chat_id.len() > 512 || chat_id.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "invalid_chat_id",
                "A conversa selecionada é inválida.",
            ));
        }
        let topic = topic.trim();
        if topic.is_empty()
            || topic.chars().count() > 250
            || topic.contains(':')
            || topic.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "invalid_chat_topic",
                "O nome do grupo deve ter de 1 a 250 caracteres e não pode conter dois-pontos.",
            ));
        }
        let mut conversation = self
            .database
            .conversation_by_id(chat_id.clone())
            .await?
            .ok_or_else(|| {
                AppError::new(
                    "chat_not_found",
                    "O grupo não está disponível na lista local de conversas.",
                )
            })?;
        if !conversation.chat_type.eq_ignore_ascii_case("group") {
            return Err(AppError::new(
                "chat_not_group",
                "Somente conversas em grupo podem ter o nome alterado.",
            ));
        }
        let confirmed_topic = self
            .remote
            .rename_group_chat(chat_id, topic.to_string())
            .await?;
        conversation.title = confirmed_topic;
        self.database
            .save_conversations(vec![conversation.clone()])
            .await
            .map_err(|_| {
                AppError::new(
                    "chat_topic_cache_update_failed",
                    "O Graph confirmou o novo nome, mas o cache local não foi atualizado.",
                )
            })?;
        Ok(conversation)
    }

    pub async fn remove_group_chat_member(
        &self,
        chat_id: String,
        user_id: String,
    ) -> Result<(), AppError> {
        if chat_id.trim().is_empty() || chat_id.len() > 512 || chat_id.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "invalid_chat_id",
                "A conversa selecionada é inválida.",
            ));
        }
        if user_id.trim().is_empty() || user_id.len() > 512 || user_id.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "invalid_chat_member",
                "O participante selecionado é inválido.",
            ));
        }
        let conversation = self
            .database
            .conversation_by_id(chat_id.clone())
            .await?
            .ok_or_else(|| {
                AppError::new(
                    "chat_not_found",
                    "O grupo não está disponível na lista local de conversas.",
                )
            })?;
        if !conversation.chat_type.eq_ignore_ascii_case("group") {
            return Err(AppError::new(
                "chat_not_group",
                "Somente conversas em grupo permitem remover participantes.",
            ));
        }
        let current_user_id = self.display_user().await?;
        if same_user(&user_id, &current_user_id) {
            return Err(AppError::new(
                "chat_member_self_remove",
                "Esta ação não pode remover sua própria conta.",
            ));
        }
        self.remote.remove_group_chat_member(chat_id, user_id).await
    }

    pub async fn add_group_chat_member(
        &self,
        chat_id: String,
        user_id: String,
        share_history: bool,
        add_as_guest: bool,
    ) -> Result<(), AppError> {
        if chat_id.trim().is_empty() || chat_id.len() > 512 || chat_id.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "invalid_chat_id",
                "A conversa selecionada é inválida.",
            ));
        }
        if user_id.trim().is_empty() || user_id.len() > 512 || user_id.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "invalid_chat_member",
                "O participante selecionado é inválido.",
            ));
        }
        let conversation = self
            .database
            .conversation_by_id(chat_id.clone())
            .await?
            .ok_or_else(|| {
                AppError::new(
                    "chat_not_found",
                    "O grupo não está disponível na lista local de conversas.",
                )
            })?;
        if !conversation.chat_type.eq_ignore_ascii_case("group") {
            return Err(AppError::new(
                "chat_not_group",
                "Somente conversas em grupo permitem adicionar participantes.",
            ));
        }
        let current_user_id = self.display_user().await?;
        if same_user(&user_id, &current_user_id) {
            return Err(AppError::new(
                "chat_member_self_add",
                "Sua conta já participa desta conversa.",
            ));
        }
        self.remote
            .add_group_chat_member(chat_id, user_id, share_history, add_as_guest)
            .await
    }

    pub async fn sync_chat(&self, chat_id: String) -> Result<MessagePage, AppError> {
        self.sync_chat_with_policy(chat_id, true)
            .await
            .map(|(page, _)| page)
    }

    pub async fn sync_chat_if_due(&self, chat_id: String) -> Result<bool, AppError> {
        self.sync_chat_with_policy(chat_id, false)
            .await
            .map(|(_, changed)| changed)
    }

    async fn sync_chat_with_policy(
        &self,
        chat_id: String,
        force: bool,
    ) -> Result<(MessagePage, bool), AppError> {
        if !force
            && let Some(page) = self
                .fresh_local_page_without_generic_member_events(chat_id.clone())
                .await?
        {
            self.fresh_sync_skips.fetch_add(1, Ordering::Relaxed);
            return Ok((page, false));
        }
        let chat_sync_gate = self.chat_sync_gate(&chat_id).await;
        let _chat_sync = match chat_sync_gate.try_lock() {
            Ok(guard) => guard,
            Err(_) => {
                self.duplicate_sync_skips.fetch_add(1, Ordering::Relaxed);
                chat_sync_gate.lock().await
            }
        };
        if !force
            && let Some(page) = self
                .fresh_local_page_without_generic_member_events(chat_id.clone())
                .await?
        {
            self.fresh_sync_skips.fetch_add(1, Ordering::Relaxed);
            return Ok((page, false));
        }
        let _permit =
            self.sync_permits.acquire().await.map_err(|_| {
                AppError::new("message_sync_stopped", "A sincronização foi encerrada.")
            })?;
        let result = async {
            let current_user_id = self.display_user().await?;
            let mut changed = false;
            let previous_latest = self
                .database
                .latest_messages(chat_id.clone(), 1)
                .await?
                .items
                .pop();

            // Keep sync on the same bounded ChatSvc history contract used by
            // scroll pagination. Graph's Chat.Read is not required to open a
            // chat or keep its newest page current.
            self.remote_page_requests.fetch_add(1, Ordering::Relaxed);
            let mut page = self
                .remote
                .latest_messages(chat_id.clone(), current_user_id.clone())
                .await?;
            let mut next_link = page.next_link.take();
            let mut messages = page.messages;
            classify_message_records(&mut messages, &current_user_id);
            changed |= !messages.is_empty();
            // Some chats return a sparse newest page (for example, a single
            // deleted message) together with a valid backward cursor. Treat
            // that cursor as part of the recent-page load: opening the chat
            // must not leave a one-row history that cannot scroll to trigger
            // pagination.
            let mut recent_message_ids = messages
                .iter()
                .map(|message| message.id.clone())
                .collect::<HashSet<_>>();
            let mut recent_message_count = recent_message_ids.len();
            self.cache_messages(&messages);
            self.database
                .save_recent_chat_message_page(chat_id.clone(), messages.clone(), next_link.clone())
                .await?;
            let mut reached_previous = page_reaches_message(&messages, previous_latest.as_ref());

            // Follow older cursors until the newest visible window is full and
            // the locally known latest row is reconciled. Each page is
            // committed to the local database before the next request.
            for _ in 0..MAX_RECENT_CATCHUP_PAGES {
                if next_link.is_none() || (reached_previous && recent_message_count >= PAGE_SIZE) {
                    break;
                }
                let Some(cursor) = next_link.take() else {
                    break;
                };
                self.remote_page_requests.fetch_add(1, Ordering::Relaxed);
                let mut older = self
                    .remote
                    .older_messages(cursor, chat_id.clone(), current_user_id.clone())
                    .await?;
                let older_messages = older.messages;
                next_link = older.next_link.take();
                if older_messages.is_empty() {
                    break;
                }
                let page_reaches_previous =
                    page_reaches_message(&older_messages, previous_latest.as_ref());
                let mut older_messages = older_messages;
                classify_message_records(&mut older_messages, &current_user_id);
                changed |= !older_messages.is_empty();
                // Remote pages may overlap at their cursor boundary. Count
                // distinct IDs so duplicates cannot make a sparse local
                // history appear to have a complete recent window.
                recent_message_count = recent_message_count.saturating_add(
                    older_messages
                        .iter()
                        .filter(|message| recent_message_ids.insert(message.id.clone()))
                        .count(),
                );
                self.cache_messages(&older_messages);
                self.database
                    .save_older_chat_message_page(
                        chat_id.clone(),
                        older_messages,
                        next_link.clone(),
                    )
                    .await?;
                reached_previous |= page_reaches_previous;
            }
            let mut latest = self
                .database
                .latest_messages(chat_id.clone(), PAGE_SIZE)
                .await?;
            classify_messages(&mut latest, &current_user_id);
            self.cache_messages(&latest.items);
            if let Some(message) = latest.items.last() {
                let preview = message_preview(message);
                if !preview.trim().is_empty() {
                    self.database
                        .update_conversation_preview(
                            chat_id.clone(),
                            preview,
                            message.created_at.clone(),
                        )
                        .await?;
                }
            }
            Ok((latest, changed))
        }
        .await;
        result
    }

    async fn fresh_local_page_without_generic_member_events(
        &self,
        chat_id: String,
    ) -> Result<Option<MessagePage>, AppError> {
        if !self
            .database
            .chat_sync_is_recent(chat_id.clone(), 120)
            .await?
        {
            return Ok(None);
        }
        let page = self.local_latest_page(chat_id).await?;
        if page.items.iter().any(has_generic_member_event_target) {
            return Ok(None);
        }
        Ok(Some(page))
    }

    async fn local_latest_page(&self, chat_id: String) -> Result<MessagePage, AppError> {
        let mut latest = self.database.latest_messages(chat_id, PAGE_SIZE).await?;
        classify_messages(&mut latest, &self.display_user().await?);
        if let Some(message) = latest.items.last() {
            let preview = message_preview(message);
            if !preview.trim().is_empty() {
                self.database
                    .update_conversation_preview(
                        message.chat_id.clone(),
                        preview,
                        message.created_at.clone(),
                    )
                    .await?;
            }
        }
        self.cache_messages(&latest.items);
        Ok(latest)
    }

    pub async fn sync_chat_message_ids(&self, chat_id: String) -> Result<MessageIdPage, AppError> {
        Ok(id_page(self.sync_chat(chat_id).await?))
    }

    pub async fn load_older(
        &self,
        chat_id: String,
        before_created_at: String,
        before_id: String,
    ) -> Result<MessagePage, AppError> {
        let _sync = self.history_sync.lock().await;
        let mut page = self
            .database
            .messages_before(
                chat_id.clone(),
                before_created_at.clone(),
                before_id.clone(),
                PAGE_SIZE,
            )
            .await?;
        if page.items.len() < PAGE_SIZE {
            if self
                .database
                .get_older_next_link(chat_id.clone())
                .await?
                .is_some()
            {
                let current_user_id = self.display_user().await?;
                if let Some(next_link) = self.database.get_older_next_link(chat_id.clone()).await? {
                    let remote = self
                        .remote
                        .older_messages(next_link, chat_id.clone(), current_user_id)
                        .await?;
                    self.database
                        .save_older_chat_message_page(
                            chat_id.clone(),
                            remote.messages,
                            remote.next_link,
                        )
                        .await?;
                    page = self
                        .database
                        .messages_before(chat_id, before_created_at, before_id, PAGE_SIZE)
                        .await?;
                }
            }
        }
        classify_messages(&mut page, &self.display_user().await?);
        self.cache_messages(&page.items);
        Ok(page)
    }

    pub async fn load_older_message_ids(
        &self,
        chat_id: String,
        before_created_at: String,
        before_id: String,
    ) -> Result<MessageIdPage, AppError> {
        Ok(id_page(
            self.load_older(chat_id, before_created_at, before_id)
                .await?,
        ))
    }

    pub async fn load_newer_message_ids(
        &self,
        chat_id: String,
        after_created_at: String,
        after_id: String,
    ) -> Result<MessageIdPage, AppError> {
        if after_created_at.is_empty() || after_id.is_empty() {
            return Err(AppError::new(
                "message_window_invalid",
                "O cursor das mensagens recentes é inválido.",
            ));
        }
        let (items, has_more_newer) = self
            .database
            .messages_after(chat_id.clone(), after_created_at, after_id, PAGE_SIZE)
            .await?;
        let mut page = MessagePage {
            items,
            has_more_older: false,
        };
        classify_messages(&mut page, &self.display_user().await?);
        self.cache_messages(&page.items);
        Ok(MessageIdPage {
            items: page
                .items
                .into_iter()
                .map(|message| MessageWindowCursor {
                    id: message.id,
                    created_at: message.created_at,
                })
                .collect(),
            has_more_older: false,
            has_more_newer,
        })
    }

    pub async fn send_message(
        &self,
        chat_id: String,
        body: String,
        client_message_id: String,
    ) -> Result<Message, AppError> {
        let body = normalize_message_body(body)?;

        let raw_id = client_message_id.strip_prefix("local:").ok_or_else(|| {
            AppError::new(
                "invalid_message_id",
                "O identificador local da mensagem é inválido.",
            )
        })?;
        uuid::Uuid::parse_str(raw_id).map_err(|_| {
            AppError::new(
                "invalid_message_id",
                "O identificador local da mensagem é inválido.",
            )
        })?;
        self.validate_current_user().await?;
        let local_id = client_message_id;
        let pending = Message::pending(
            local_id.clone(),
            chat_id.clone(),
            "Você".to_string(),
            body.clone(),
        );
        self.database
            .insert_pending_message(pending.clone())
            .await?;
        self.database
            .update_conversation_preview(
                chat_id.clone(),
                pending.sidebar_preview(),
                pending.created_at.clone(),
            )
            .await?;
        match self
            .remote
            .send_message(chat_id.clone(), body.clone())
            .await
        {
            Ok(message) => {
                self.database
                    .reconcile_sent_message(local_id, message.clone())
                    .await?;
                self.database
                    .update_conversation_preview(
                        chat_id,
                        message.sidebar_preview(),
                        message.created_at.clone(),
                    )
                    .await?;
                self.message_cache.insert(message.clone());
                Ok(message)
            }
            Err(error) => {
                let _ = self.database.mark_message_failed(chat_id, local_id).await;
                Err(error)
            }
        }
    }

    pub async fn send_rich_message(
        &self,
        chat_id: String,
        blocks: Vec<crate::domain::message_content::OutgoingBlock>,
        client_message_id: String,
        is_important: bool,
    ) -> Result<Message, AppError> {
        use crate::domain::message_content::OutgoingBlock;
        use base64::Engine as _;
        if blocks.is_empty() || blocks.len() > 64 {
            return Err(AppError::new(
                "message_content_invalid",
                "A mensagem não contém conteúdo ou excede o limite de blocos.",
            ));
        }
        let mut body_parts = Vec::new();
        let mut persisted = Vec::new();
        let mut total = 0usize;
        for block in &blocks {
            match block {
                OutgoingBlock::Text { text, .. } => {
                    total = total.saturating_add(text.len());
                    if !text.chars().any(|ch| !ch.is_whitespace()) {
                        continue;
                    }
                    body_parts.push(text.clone());
                    persisted.push(MessageBlock::Text { text: text.clone() });
                }
                OutgoingBlock::Code { language, code } => {
                    total = total.saturating_add(code.len());
                    let language = language.trim();
                    if language.is_empty()
                        || language.len() > 32
                        || !language
                            .chars()
                            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '+' | '-'))
                    {
                        return Err(AppError::new(
                            "message_language_invalid",
                            "A linguagem do bloco de código é inválida.",
                        ));
                    }
                    if code.is_empty() {
                        continue;
                    }
                    body_parts.push("Bloco de código".to_string());
                    persisted.push(MessageBlock::Code {
                        language: language.to_ascii_lowercase(),
                        code: code.clone(),
                    });
                }
                OutgoingBlock::Image { base64, .. } => {
                    let bytes = base64::engine::general_purpose::STANDARD
                        .decode(base64.as_bytes())
                        .map_err(|_| {
                            AppError::new("message_image_invalid", "Uma imagem não pôde ser lida.")
                        })?;
                    total = total.saturating_add(bytes.len());
                    if bytes.is_empty() || bytes.len() > MAX_MESSAGE_IMAGE_BYTES {
                        return Err(AppError::new(
                            "message_image_size",
                            "Cada imagem pode ter no máximo 8 MB.",
                        ));
                    }
                    body_parts.push("Imagem".into());
                    persisted.push(MessageBlock::Image {
                        source: ImageSource::Unavailable,
                        alt: String::new(),
                        width: None,
                        height: None,
                        inline_emoji: false,
                    });
                }
                OutgoingBlock::File { path, name } => {
                    if path.trim().is_empty()
                        || path.len() > 4096
                        || path.chars().any(char::is_control)
                        || name.trim().is_empty()
                        || name.len() > 255
                        || name.chars().any(char::is_control)
                    {
                        return Err(AppError::new(
                            "chat_file_invalid",
                            "O arquivo selecionado é inválido.",
                        ));
                    }
                    body_parts.push(format!("📎 {}", name.trim()));
                    persisted.push(MessageBlock::Text {
                        text: format!("📎 {}", name.trim()),
                    });
                }
                OutgoingBlock::Quote {
                    message_id,
                    sender_name,
                    time,
                    preview,
                } => {
                    if message_id.trim().is_empty()
                        || message_id.len() > 512
                        || message_id.chars().any(char::is_control)
                        || sender_name.len() > 255
                        || sender_name.chars().any(char::is_control)
                        || time.len() > 64
                        || time.chars().any(char::is_control)
                        || preview.len() > 16_384
                    {
                        return Err(AppError::new(
                            "message_quote_invalid",
                            "A citação da mensagem é inválida.",
                        ));
                    }
                    total = total.saturating_add(
                        message_id.len() + sender_name.len() + time.len() + preview.len(),
                    );
                    body_parts.push(format!("{}: {}", sender_name, preview));
                    persisted.push(MessageBlock::Quote {
                        message_id: message_id.clone(),
                        sender_name: Some(sender_name.clone()),
                        time: Some(time.clone()),
                        preview: preview.clone(),
                        media: Vec::new(),
                    });
                }
            }
        }
        if persisted.is_empty() || total > 8 * 1024 * 1024 {
            return Err(AppError::new(
                "message_content_invalid",
                "A mensagem está vazia ou excede 8 MB.",
            ));
        }
        let raw_id = client_message_id.strip_prefix("local:").ok_or_else(|| {
            AppError::new(
                "invalid_message_id",
                "O identificador local da mensagem é inválido.",
            )
        })?;
        uuid::Uuid::parse_str(raw_id).map_err(|_| {
            AppError::new(
                "invalid_message_id",
                "O identificador local da mensagem é inválido.",
            )
        })?;
        self.validate_current_user().await?;
        let body = body_parts.join("\n");
        let mut pending = Message::pending(
            client_message_id.clone(),
            chat_id.clone(),
            "Você".into(),
            body.clone(),
        );
        pending.is_important = is_important;
        pending.content.blocks = persisted;
        self.database
            .insert_pending_message(pending.clone())
            .await?;
        self.database
            .update_conversation_preview(
                chat_id.clone(),
                pending.sidebar_preview(),
                pending.created_at.clone(),
            )
            .await?;
        match self
            .remote
            .send_rich_message(chat_id.clone(), blocks, is_important)
            .await
        {
            Ok(message) => {
                self.database
                    .reconcile_sent_message(client_message_id, message.clone())
                    .await?;
                self.database
                    .update_conversation_preview(
                        chat_id,
                        message.sidebar_preview(),
                        message.created_at.clone(),
                    )
                    .await?;
                self.message_cache.insert(message.clone());
                Ok(message)
            }
            Err(error) => {
                let _ = self
                    .database
                    .mark_message_failed(chat_id, client_message_id)
                    .await;
                Err(error)
            }
        }
    }

    pub async fn mark_chat_read(&self, chat_id: String) -> Result<(), AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        // Respect read-receipt privacy: opening or locally marking a chat read
        // must not send a remote read horizon to other participants.
        self.database.mark_conversation_read(chat_id).await
    }

    /// Update only the local unread marker from a received message event.
    /// This deliberately does not call Graph or advance a remote read horizon.
    pub async fn mark_chat_unread_local(&self, chat_id: String) -> Result<(), AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        self.database.mark_conversation_unread(chat_id).await
    }

    pub async fn claim_notification_event(&self, event_key: String) -> Result<bool, AppError> {
        self.database.claim_notification_event(event_key).await
    }

    pub async fn mark_chat_unread(&self, chat_id: String) -> Result<(), AppError> {
        self.mark_chat_unread_from(chat_id, None).await
    }

    pub async fn mark_chat_unread_from(
        &self,
        chat_id: String,
        last_message_read_date_time: Option<String>,
    ) -> Result<(), AppError> {
        let _read_state = self.read_state_sync.lock().await;
        validate_chat_message_action_id(&chat_id, "chat")?;
        let last_message_read_date_time = last_message_read_date_time
            .map(|timestamp| {
                chrono::DateTime::parse_from_rfc3339(&timestamp)
                    .map(|date| {
                        date.with_timezone(&chrono::Utc)
                            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
                    })
                    .map_err(|_| {
                        AppError::new(
                            "invalid_message_timestamp",
                            "O horário da mensagem não é válido.",
                        )
                    })
            })
            .transpose()?;
        if self
            .database
            .conversation_by_id(chat_id.clone())
            .await?
            .is_none()
        {
            return Err(AppError::new(
                "chat_not_found",
                "A conversa não está disponível.",
            ));
        }
        let current_user_id = self.validate_current_user().await?;
        self.remote
            .mark_chat_unread(
                chat_id.clone(),
                current_user_id,
                last_message_read_date_time,
            )
            .await?;
        self.database.mark_conversation_unread(chat_id).await
    }

    pub async fn set_chat_hidden(&self, chat_id: String, hidden: bool) -> Result<(), AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        if self
            .database
            .conversation_by_id(chat_id.clone())
            .await?
            .is_none()
        {
            return Err(AppError::new(
                "chat_not_found",
                "A conversa não está disponível.",
            ));
        }
        let current_user_id = self.validate_current_user().await?;
        // Keep the sidebar state across app restarts and catalog refreshes. The
        // optimistic local write makes the item disappear immediately; restore
        // the prior state if the Microsoft operation fails.
        self.database
            .set_conversation_hidden(chat_id.clone(), hidden)
            .await?;
        if let Err(error) = self
            .remote
            .set_chat_hidden(chat_id.clone(), current_user_id, hidden)
            .await
        {
            let _ = self
                .database
                .set_conversation_hidden(chat_id, !hidden)
                .await;
            return Err(error);
        }
        Ok(())
    }

    pub async fn leave_chat(&self, chat_id: String) -> Result<(), AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        if self
            .database
            .conversation_by_id(chat_id.clone())
            .await?
            .is_none()
        {
            return Err(AppError::new(
                "chat_not_found",
                "A conversa não está disponível.",
            ));
        }
        let current_user_id = self.validate_current_user().await?;
        self.remote
            .remove_group_chat_member(chat_id.clone(), current_user_id)
            .await?;
        self.database.remove_conversation(chat_id.clone()).await?;
        Ok(())
    }

    pub async fn remove_chat_history(&self, chat_id: String) -> Result<(), AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        let conversation = self
            .database
            .conversation_by_id(chat_id.clone())
            .await?
            .ok_or_else(|| AppError::new("chat_not_found", "A conversa não está disponível."))?;
        self.validate_current_user().await?;
        let cleared_until_ms = conversation
            .last_message_at
            .as_deref()
            .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
            .map(|value| value.timestamp_millis().saturating_add(1))
            .unwrap_or_else(|| chrono::Utc::now().timestamp_millis());
        self.remote
            .clear_chat_history(chat_id.clone(), cleared_until_ms)
            .await?;
        self.database
            .clear_chat_history_locally(chat_id.clone(), cleared_until_ms)
            .await?;
        self.message_cache.remove_chat(&chat_id);
        Ok(())
    }

    pub async fn set_chat_muted(&self, chat_id: String, muted: bool) -> Result<(), AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        if self
            .database
            .conversation_by_id(chat_id.clone())
            .await?
            .is_none()
        {
            return Err(AppError::new(
                "chat_not_found",
                "A conversa não está disponível.",
            ));
        }
        self.validate_current_user().await?;
        self.remote.set_chat_muted(chat_id, muted).await
    }

    pub async fn chat_muted(&self, chat_id: String) -> Result<bool, AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        if self
            .database
            .conversation_by_id(chat_id.clone())
            .await?
            .is_none()
        {
            return Err(AppError::new(
                "chat_not_found",
                "A conversa não está disponível.",
            ));
        }
        self.validate_current_user().await?;
        self.remote.chat_muted(chat_id).await
    }

    pub async fn pinned_chat_message_ids(&self, chat_id: String) -> Result<Vec<String>, AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        let account = self.database.current_user_id().await?;
        let gate = Self::chat_operation_gate(&self.chat_pin_locks, &chat_id).await;
        let _pin = gate.lock().await;
        self.require_pin_cache_account(account.as_deref()).await?;
        let conversation = self
            .database
            .conversation_by_id(chat_id.clone())
            .await?
            .ok_or_else(|| AppError::new("chat_not_found", "A conversa não está disponível."))?;
        if !matches!(
            conversation.chat_type.as_str(),
            "oneOnOne" | "group" | "meeting"
        ) {
            return Err(AppError::new(
                "chat_type_unsupported",
                "Mensagens fixadas estão disponíveis somente em chats.",
            ));
        }
        let ids = tokio::time::timeout(
            CHAT_PIN_REMOTE_TIMEOUT,
            self.remote.pinned_chat_message_ids(chat_id.clone()),
        )
        .await
        .map_err(|_| {
            AppError::new(
                "pinned_messages_timeout",
                "O Graph demorou para responder sobre as mensagens fixadas.",
            )
        })??;
        let _account = self.history_sync.lock().await;
        self.require_pin_cache_account(account.as_deref()).await?;
        self.database
            .replace_cached_pinned_chat_message_ids(chat_id, ids.clone())
            .await?;
        Ok(ids)
    }

    pub async fn cached_pinned_chat_message_ids(
        &self,
        chat_id: String,
    ) -> Result<Vec<String>, AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        self.database
            .conversation_by_id(chat_id.clone())
            .await?
            .ok_or_else(|| AppError::new("chat_not_found", "A conversa não está disponível."))?;
        self.database.cached_pinned_chat_message_ids(chat_id).await
    }

    pub async fn chat_message_by_id(
        &self,
        chat_id: String,
        message_id: String,
    ) -> Result<Message, AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        validate_chat_message_action_id(&message_id, "message")?;
        let account = self.database.current_user_id().await?;
        self.database
            .conversation_by_id(chat_id.clone())
            .await?
            .ok_or_else(|| AppError::new("chat_not_found", "A conversa não está disponível."))?;
        if let Some(message) = self
            .database
            .get_message(chat_id.clone(), message_id.clone())
            .await?
            .filter(|message| message.delivery_state == "sent")
        {
            self.message_cache.insert(message.clone());
            return Ok(message);
        }
        let current_user_id = self.display_user().await?;
        let message = tokio::time::timeout(
            CHAT_PIN_READ_TIMEOUT,
            self.remote
                .chat_message_by_id(chat_id.clone(), message_id.clone(), current_user_id),
        )
        .await
        .map_err(|_| {
            AppError::new(
                "pinned_message_timeout",
                "O Graph demorou para carregar esta mensagem fixada.",
            )
        })??;
        if message.chat_id != chat_id || message.id != message_id {
            return Err(AppError::new(
                "message_chat_mismatch",
                "A mensagem fixada não corresponde à conversa solicitada.",
            ));
        }
        let _account = self.history_sync.lock().await;
        self.require_pin_cache_account(account.as_deref()).await?;
        self.database.apply_message_change(message.clone()).await?;
        self.message_cache.insert(message.clone());
        Ok(message)
    }

    /// Fetches a fresh message from Graph after a write whose transport result
    /// was interrupted. Unlike `chat_message_by_id`, this deliberately skips
    /// the local-first shortcut so reaction state can be reconciled with the
    /// server's current record.
    pub async fn refresh_chat_message_from_server(
        &self,
        chat_id: String,
        message_id: String,
    ) -> Result<Message, AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        validate_chat_message_action_id(&message_id, "message")?;
        self.database
            .conversation_by_id(chat_id.clone())
            .await?
            .ok_or_else(|| AppError::new("chat_not_found", "A conversa não está disponível."))?;
        let current_user_id = self.display_user().await?;
        let message = tokio::time::timeout(
            CHAT_MESSAGE_RECONCILIATION_TIMEOUT,
            self.remote
                .chat_message_by_id(chat_id.clone(), message_id.clone(), current_user_id),
        )
        .await
        .map_err(|_| {
            AppError::new(
                "message_reconciliation_timeout",
                "O Graph demorou para confirmar o estado atual da mensagem.",
            )
        })??;
        if message.chat_id != chat_id || message.id != message_id {
            return Err(AppError::new(
                "message_chat_mismatch",
                "A mensagem retornada não corresponde à conversa solicitada.",
            ));
        }
        self.database.apply_message_change(message.clone()).await?;
        self.message_cache.insert(message.clone());
        Ok(message)
    }

    pub async fn chat_tabs(
        &self,
        chat_id: String,
    ) -> Result<Vec<crate::domain::message::ChatTab>, AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        let conversation = self
            .database
            .conversation_by_id(chat_id.clone())
            .await?
            .ok_or_else(|| AppError::new("chat_not_found", "A conversa não está disponível."))?;
        if !matches!(
            conversation.chat_type.as_str(),
            "oneOnOne" | "group" | "meeting"
        ) {
            return Err(AppError::new(
                "chat_type_unsupported",
                "Apps e guias estão disponíveis somente em chats e reuniões.",
            ));
        }
        self.remote.chat_tabs(chat_id).await
    }

    pub async fn delete_chat_tab(&self, chat_id: String, tab_id: String) -> Result<(), AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        validate_chat_message_action_id(&tab_id, "guia")?;
        let conversation = self
            .database
            .conversation_by_id(chat_id.clone())
            .await?
            .ok_or_else(|| AppError::new("chat_not_found", "A conversa não está disponível."))?;
        if !matches!(
            conversation.chat_type.as_str(),
            "oneOnOne" | "group" | "meeting"
        ) {
            return Err(AppError::new(
                "chat_type_unsupported",
                "Apps e guias estão disponíveis somente em chats e reuniões.",
            ));
        }
        self.remote.delete_chat_tab(chat_id, tab_id).await
    }

    pub async fn add_chat_website_tab(
        &self,
        chat_id: String,
        display_name: String,
        website_url: String,
    ) -> Result<crate::domain::message::ChatTab, AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        let display_name = display_name.trim();
        if display_name.is_empty()
            || display_name.chars().count() > 50
            || display_name.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "chat_tab_name",
                "O nome da guia deve ter de 1 a 50 caracteres sem controles.",
            ));
        }
        let website_url = website_url.trim();
        if website_url.len() > 2048 {
            return Err(AppError::new(
                "chat_tab_url",
                "O endereço do site é muito longo.",
            ));
        }
        let parsed_url = Url::parse(website_url)
            .map_err(|_| AppError::new("chat_tab_url", "Informe um endereço HTTPS válido."))?;
        if parsed_url.scheme() != "https"
            || parsed_url.host_str().is_none()
            || !parsed_url.username().is_empty()
            || parsed_url.password().is_some()
            || parsed_url.fragment().is_some()
        {
            return Err(AppError::new(
                "chat_tab_url",
                "A guia de site precisa usar HTTPS, sem credenciais ou fragmento.",
            ));
        }
        let conversation = self
            .database
            .conversation_by_id(chat_id.clone())
            .await?
            .ok_or_else(|| AppError::new("chat_not_found", "A conversa não está disponível."))?;
        if !matches!(
            conversation.chat_type.as_str(),
            "oneOnOne" | "group" | "meeting"
        ) {
            return Err(AppError::new(
                "chat_type_unsupported",
                "Apps e guias estão disponíveis somente em chats e reuniões.",
            ));
        }
        self.remote
            .add_chat_website_tab(chat_id, display_name.to_owned(), parsed_url.to_string())
            .await
    }

    pub async fn set_chat_message_pinned(
        &self,
        chat_id: String,
        message_id: String,
        pinned: bool,
    ) -> Result<(), AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        validate_chat_message_action_id(&message_id, "message")?;
        let account = self.database.current_user_id().await?;
        let gate = Self::chat_operation_gate(&self.chat_pin_locks, &chat_id).await;
        let _pin = gate.lock().await;
        self.require_pin_cache_account(account.as_deref()).await?;
        let message = self
            .database
            .get_message(chat_id.clone(), message_id.clone())
            .await?
            .filter(|message| message.delivery_state == "sent")
            .ok_or_else(|| {
                AppError::new(
                    "message_not_available",
                    "Sincronize a mensagem antes de alterar se ela está fixada.",
                )
            })?;
        if message.chat_id != chat_id {
            return Err(AppError::new(
                "message_chat_mismatch",
                "A mensagem não pertence a este chat.",
            ));
        }
        tokio::time::timeout(
            CHAT_PIN_REMOTE_TIMEOUT,
            self.remote
                .set_chat_message_pinned(chat_id.clone(), message_id.clone(), pinned),
        )
        .await
        .map_err(|_| {
            AppError::new(
                "pinned_message_timeout",
                "O Graph demorou para confirmar a alteração da fixação.",
            )
        })??;
        let _account = self.history_sync.lock().await;
        self.require_pin_cache_account(account.as_deref()).await?;
        self.database
            .set_cached_chat_message_pinned(chat_id, message_id, pinned)
            .await
    }

    async fn require_pin_cache_account(&self, account: Option<&str>) -> Result<(), AppError> {
        if account.is_some() && self.database.current_user_id().await?.as_deref() == account {
            return Ok(());
        }
        Err(AppError::new(
            "auth_required",
            "A conta ativa mudou durante a ação de mensagem fixada.",
        ))
    }

    pub async fn change_message_reaction(
        &self,
        chat_id: String,
        message_id: String,
        reaction_type: String,
        remove: bool,
    ) -> Result<Message, AppError> {
        let reaction_type = normalize_reaction_type(reaction_type)?;
        let current_user_id = self.display_user().await?;
        if current_user_id.trim().is_empty() {
            return Err(AppError::new(
                "account_identity_missing",
                "Atualize a lista de conversas para identificar sua conta antes de reagir.",
            ));
        }
        let _sync = self.history_sync.lock().await;
        let mut message = self
            .database
            .get_message(chat_id.clone(), message_id.clone())
            .await?
            .filter(|message| message.delivery_state == "sent")
            .ok_or_else(|| {
                AppError::new(
                    "message_not_reactable",
                    "Esta mensagem não está disponível para receber uma reação.",
                )
            })?;

        if graph_reaction_name(&reaction_type).is_none() {
            return Err(AppError::new(
                "unsupported_message_reaction",
                "Escolha uma das reações disponíveis.",
            ));
        }

        self.remote
            .change_message_reaction(chat_id, message_id, reaction_type.clone(), remove)
            .await?;
        message.apply_confirmed_reaction(&current_user_id, &reaction_type, remove);
        // Keep the bounded process cache aligned with the already-confirmed
        // Graph write even if the subsequent local transaction fails.
        self.message_cache.insert(message.clone());
        self.database
            .save_graph_messages(vec![message.clone()])
            .await
            .map_err(|_| {
                AppError::new(
                    "message_cache_update_failed",
                    "O Graph confirmou a reação, mas o histórico local não foi atualizado.",
                )
            })?;
        Ok(message)
    }

    pub async fn change_message(
        &self,
        chat_id: String,
        message_id: String,
        new_body: Option<String>,
    ) -> Result<Message, AppError> {
        let new_body = new_body.map(normalize_message_body).transpose()?;
        let user_id = self.validate_current_user().await?;
        let _sync = self.history_sync.lock().await;
        let mut message = self
            .database
            .get_message(chat_id, message_id)
            .await?
            .filter(|message| {
                message
                    .sender_id
                    .as_deref()
                    .is_some_and(|id| same_user(id, &user_id))
                    && message.delivery_state == "sent"
            })
            .ok_or_else(|| {
                AppError::new(
                    "message_not_editable",
                    "Só é possível alterar suas próprias mensagens enviadas.",
                )
            })?;
        if let Some(body) = new_body {
            self.remote.edit_message(&message, body.clone()).await?;
            message.body = body;
        } else {
            self.remote
                .delete_message(user_id, message.chat_id.clone(), message.id.clone())
                .await?;
            message.body = DELETED_MESSAGE_LABEL.to_string();
            message.delivery_state = "deleted".to_string();
        }
        self.database
            .apply_message_change(message.clone())
            .await
            .map_err(|_| AppError::new(
                "message_cache_update_failed",
                "O Graph confirmou a alteração, mas o histórico local não foi atualizado. Reabra a conversa para sincronizar.",
            ))?;
        self.message_cache.insert(message.clone());
        Ok(message)
    }

    pub async fn set_message_important(
        &self,
        chat_id: String,
        message_id: String,
        important: bool,
    ) -> Result<Message, AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        validate_chat_message_action_id(&message_id, "message")?;
        let user_id = self.validate_current_user().await?;
        let _sync = self.history_sync.lock().await;
        let message = self
            .database
            .get_message(chat_id, message_id)
            .await?
            .filter(|message| {
                message.delivery_state == "sent"
                    && message
                        .sender_id
                        .as_deref()
                        .is_some_and(|id| same_user(id, &user_id))
            })
            .ok_or_else(|| {
                AppError::new(
                    "message_not_editable",
                    "Só é possível alterar a importância de uma mensagem própria enviada.",
                )
            })?;
        if message.is_urgent {
            return Err(AppError::new(
                "urgent_message_importance_locked",
                "Mensagens urgentes não podem ser alteradas por esta ação.",
            ));
        }
        if message.is_important == important {
            return Ok(message);
        }

        let updated = self
            .remote
            .set_message_important(message, important)
            .await?;
        self.database
            .apply_message_change(updated.clone())
            .await
            .map_err(|_| {
                AppError::new(
                    "message_cache_update_failed",
                    "O Graph confirmou a alteração, mas o histórico local não foi atualizado. Reabra a conversa para sincronizar.",
                )
            })?;
        self.message_cache.insert(updated.clone());
        Ok(updated)
    }

    pub async fn restore_message(
        &self,
        chat_id: String,
        message_id: String,
    ) -> Result<Message, AppError> {
        let user_id = self.validate_current_user().await?;
        let _sync = self.history_sync.lock().await;
        let _message = self
            .database
            .get_message(chat_id.clone(), message_id.clone())
            .await?
            .filter(|message| {
                message.delivery_state == "deleted"
                    && message
                        .sender_id
                        .as_deref()
                        .is_some_and(|id| same_user(id, &user_id))
            })
            .ok_or_else(|| {
                AppError::new(
                    "message_not_restorable",
                    "Só o autor pode desfazer a exclusão desta mensagem.",
                )
            })?;
        let restored = self
            .remote
            .restore_message(user_id, chat_id, message_id)
            .await?;
        self.database.apply_message_change(restored.clone()).await.map_err(|_| AppError::new(
            "message_cache_update_failed",
            "O Teams restaurou a mensagem, mas o histórico local não foi atualizado. Sincronize a conversa.",
        ))?;
        self.message_cache.insert(restored.clone());
        Ok(restored)
    }

    async fn validate_current_user(&self) -> Result<String, AppError> {
        let current_user = self.remote.current_user().await?;
        let _history = self.history_sync.lock().await;
        let cached_id = self.database.current_user_id().await?;
        if cached_id.as_deref() != Some(current_user.id.as_str()) {
            self.database.clear_account_data().await?;
            self.database
                .save_current_user_id(current_user.id.clone())
                .await?;
        }
        Ok(current_user.id)
    }
}

fn classify_messages(page: &mut MessagePage, user_id: &str) {
    classify_message_records(&mut page.items, user_id);
}

fn has_generic_member_event_target(message: &Message) -> bool {
    if message.delivery_state != "system" {
        return false;
    }
    let body = message.body.to_lowercase();
    body.contains("removeu um participante")
        || body.contains("adicionou um participante")
        || body.contains("removeu participantes")
        || body.contains("adicionou participantes")
}

fn classify_message_records(messages: &mut [Message], user_id: &str) {
    if user_id.is_empty() {
        return;
    }
    for message in messages {
        if message.delivery_state != "system"
            && let Some(sender) = &message.sender_id
        {
            message.is_mine = same_user(sender, user_id);
        }
    }
}

fn normalize_message_body(body: String) -> Result<String, AppError> {
    let body = body.trim();
    if body.is_empty() {
        return Err(AppError::new("empty_message", "Digite uma mensagem."));
    }
    if body.chars().count() > 28_000 {
        return Err(AppError::new(
            "message_too_long",
            "A mensagem excede o limite suportado.",
        ));
    }
    Ok(body.to_string())
}

fn normalize_reaction_type(reaction_type: String) -> Result<String, AppError> {
    let reaction_type = reaction_type.trim();
    if reaction_type.is_empty()
        || reaction_type.chars().count() > 32
        || reaction_type.chars().any(char::is_control)
    {
        return Err(AppError::new(
            "invalid_message_reaction",
            "O tipo da reação é inválido.",
        ));
    }
    Ok(reaction_unicode(reaction_type).to_string())
}

fn teams_direct_call_url(users: &[String], with_video: bool) -> Result<String, AppError> {
    if users.is_empty() {
        return Err(AppError::new(
            "chat_call_no_targets",
            "O Graph não retornou o e-mail dos participantes. Não é possível iniciar uma chamada direta para este chat.",
        ));
    }
    let mut url = Url::parse("https://teams.microsoft.com/l/call/0/0")
        .map_err(|_| AppError::new("teams_call_url", "O link de chamada é inválido."))?;
    url.query_pairs_mut()
        .append_pair("users", &users.join(","))
        .append_pair("withVideo", if with_video { "true" } else { "false" });
    Ok(url.into())
}

fn validate_chat_message_action_id(value: &str, kind: &str) -> Result<(), AppError> {
    if value.trim().is_empty() || value.len() > 512 || value.chars().any(char::is_control) {
        return Err(AppError::new(
            "invalid_chat_message_id",
            if kind == "chat" {
                "O chat selecionado é inválido."
            } else {
                "A mensagem selecionada é inválida."
            },
        ));
    }
    Ok(())
}

fn normalize_create_chat_input(mut input: CreateChatInput) -> Result<CreateChatInput, AppError> {
    let mut seen_recipients = HashSet::new();
    let allow_direct_object_id = input.recipients.len() == 1 && input.guest_recipients.is_empty();
    let mut normalize_recipients = |source: Vec<String>| -> Result<Vec<String>, AppError> {
        let mut normalized = Vec::with_capacity(source.len());
        for recipient in source {
            let recipient = recipient.trim();
            if recipient.is_empty() {
                continue;
            }
            // Graph explicitly accepts a directory object ID in a one-to-one
            // user's binding. A selected profile can identify the recipient
            // without relying on their email alias or a mutable UPN.
            let is_object_id = allow_direct_object_id
                && uuid::Uuid::parse_str(recipient)
                    .is_ok_and(|id| !id.is_nil() && id.to_string().eq_ignore_ascii_case(recipient));
            if !is_object_id
                && (recipient.len() > 256
                    || !recipient.split_once('@').is_some_and(|(name, domain)| {
                        !name.is_empty() && !domain.is_empty() && !domain.contains('@')
                    })
                    || recipient.chars().any(|character| {
                        character.is_whitespace()
                            || character.is_control()
                            || matches!(character, '\'' | '"' | '/' | '\\' | '?' | '&' | '=')
                    }))
            {
                return Err(AppError::new(
                    "invalid_chat_recipient",
                    "Informe um e-mail ou UPN válido para cada participante.",
                ));
            }
            if !seen_recipients.insert(recipient.to_lowercase()) {
                return Err(AppError::new(
                    "duplicate_chat_recipient",
                    "Remova endereços repetidos da lista de participantes.",
                ));
            }
            normalized.push(recipient.to_string());
        }
        Ok(normalized)
    };
    let recipients = normalize_recipients(input.recipients)?;
    let guest_recipients = normalize_recipients(input.guest_recipients)?;
    let recipient_count = recipients.len() + guest_recipients.len();

    if recipient_count == 0 {
        return Err(AppError::new(
            "missing_chat_recipient",
            "Adicione ao menos um participante para iniciar a conversa.",
        ));
    }
    if recipient_count > 199 {
        return Err(AppError::new(
            "too_many_chat_recipients",
            "O limite desta criação é de 200 pessoas, contando você.",
        ));
    }

    if recipient_count == 1 {
        input.topic = None;
    } else {
        let topic = input.topic.take().unwrap_or_default().trim().to_string();
        if topic.is_empty() {
            return Err(AppError::new(
                "missing_chat_topic",
                "Informe um nome para a conversa em grupo.",
            ));
        }
        if topic.chars().count() > 250 {
            return Err(AppError::new(
                "chat_topic_too_long",
                "O nome do grupo deve ter até 250 caracteres.",
            ));
        }
        input.topic = Some(topic);
    }

    input.recipients = recipients;
    input.guest_recipients = guest_recipients;
    Ok(input)
}

#[cfg(test)]
mod direct_call_tests {
    use super::teams_direct_call_url;

    #[test]
    fn builds_documented_teams_direct_call_deep_link() {
        let url = teams_direct_call_url(
            &[
                "person.one@example.com".to_owned(),
                "person.two@example.com".to_owned(),
            ],
            true,
        )
        .expect("a call link should be built for resolved UPNs");
        let parsed = url::Url::parse(&url).expect("the call link should be a URL");
        let query = parsed
            .query_pairs()
            .collect::<std::collections::HashMap<_, _>>();

        assert_eq!(parsed.host_str(), Some("teams.microsoft.com"));
        assert_eq!(parsed.path(), "/l/call/0/0");
        assert_eq!(
            query.get("users").map(|value| value.as_ref()),
            Some("person.one@example.com,person.two@example.com")
        );
        assert_eq!(
            query.get("withVideo").map(|value| value.as_ref()),
            Some("true")
        );
    }

    #[test]
    fn refuses_to_build_call_link_without_a_resolved_participant() {
        assert_eq!(
            teams_direct_call_url(&[], true).unwrap_err().code,
            "chat_call_no_targets"
        );
    }
}
