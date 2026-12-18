use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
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
        SavedMessage, reaction_unicode, same_user,
    },
    domain::message_content::{ImageSource, MAX_MESSAGE_IMAGE_BYTES, MessageBlock},
    domain::user::CurrentUserProfile,
    errors::AppError,
    infrastructure::local::database::{Database, RecentMessageCatchupCheckpoint},
};

const CHAT_PIN_REMOTE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(25);
const CHAT_PIN_READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);
const CHAT_MESSAGE_RECONCILIATION_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

const PAGE_SIZE: usize = 50;
pub(crate) const CHAT_OPEN_PROJECTION_PAGE_SIZE: usize = 24;
const MAX_RECENT_CATCHUP_PAGES: usize = 5;
const MAX_UNREAD_CHAT_IDS: usize = 200;

type ChatOperationLocks = tokio::sync::Mutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>>;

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
    page_reaches_cursor(
        messages,
        &MessageWindowCursor {
            id: anchor.id.clone(),
            created_at: anchor.created_at.clone(),
        },
    )
}

fn page_reaches_cursor(messages: &[Message], anchor: &MessageWindowCursor) -> bool {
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
    chat_next_link: Arc<tokio::sync::Mutex<Option<String>>>,
    background_chat_next_link: Arc<tokio::sync::Mutex<Option<String>>>,
    background_chat_catalog_sync: Arc<tokio::sync::Mutex<()>>,
    background_chat_catalog_complete: Arc<AtomicBool>,
    chat_catalog_page_requests: Arc<AtomicU64>,
    local_chat_offset: Arc<AtomicUsize>,
    local_chat_pages_exhausted: Arc<AtomicBool>,
    history_sync: Arc<tokio::sync::Mutex<()>>,
    chat_sync_locks: Arc<ChatOperationLocks>,
    chat_pin_locks: Arc<ChatOperationLocks>,
    sync_permits: Arc<tokio::sync::Semaphore>,
    background_sync_permits: Arc<tokio::sync::Semaphore>,
    remote_page_requests: Arc<AtomicU64>,
    fresh_sync_skips: Arc<AtomicU64>,
    duplicate_sync_skips: Arc<AtomicU64>,
    read_state_sync: Arc<tokio::sync::Mutex<()>>,
    display_user_id: Arc<tokio::sync::RwLock<Option<String>>>,
    message_cache: Arc<MessageLru>,
    card_task_documents: Arc<tokio::sync::Mutex<HashMap<String, serde_json::Value>>>,
}

#[path = "message_engine/account.rs"]
mod account;
#[path = "message_engine/card_actions.rs"]
mod card_actions;
#[path = "message_engine/catalog.rs"]
mod catalog;
#[path = "message_engine/conversation_actions.rs"]
mod conversation_actions;
#[path = "message_engine/core.rs"]
mod core;
#[path = "message_engine/message_mutations.rs"]
mod message_mutations;
#[path = "message_engine/message_pages.rs"]
mod message_pages;
#[path = "message_engine/read_state.rs"]
mod read_state;
#[path = "message_engine/search.rs"]
mod search;
pub use search::{
    CONVERSATION_SEARCH_PAGE_SIZE, ConversationMessageSearchOutcome, GLOBAL_SEARCH_PAGE_SIZE,
};
#[path = "message_engine/sending.rs"]
mod sending;
#[path = "message_engine/sync.rs"]
mod sync;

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
    let reaction_type = reaction_unicode(reaction_type);
    if emojis::get(reaction_type).is_none() {
        return Err(AppError::new(
            "unsupported_message_reaction",
            "Escolha um emoji disponível para reagir.",
        ));
    }
    Ok(reaction_type.to_owned())
}

#[cfg(test)]
mod reaction_type_tests {
    use super::normalize_reaction_type;

    #[test]
    fn accepts_unicode_and_skin_toned_graph_reactions() {
        assert_eq!(normalize_reaction_type("like".into()).unwrap(), "👍");
        assert_eq!(normalize_reaction_type("👍🏽".into()).unwrap(), "👍🏽");
        assert_eq!(normalize_reaction_type("👨‍👩‍👧‍👦".into()).unwrap(), "👨‍👩‍👧‍👦");
    }

    #[test]
    fn rejects_values_that_are_not_unicode_emoji() {
        assert_eq!(
            normalize_reaction_type("not an emoji".into())
                .unwrap_err()
                .code,
            "unsupported_message_reaction"
        );
    }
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

#[cfg(test)]
mod sync_integration_tests {
    use std::{
        collections::VecDeque,
        sync::{Arc, Mutex},
    };

    use super::MessageEngine;
    use crate::{
        application::message_remote::{MessageRemote, RemoteFuture, RemoteMessagePage},
        domain::{
            message::{Conversation, Message},
            message_content::MessageContent,
        },
        errors::AppError,
        infrastructure::local::database::Database,
    };

    #[derive(Clone, Default)]
    struct FixtureRemote {
        latest: Arc<Mutex<Option<RemoteMessagePage>>>,
        older: Arc<Mutex<VecDeque<RemoteMessagePage>>>,
    }

    impl MessageRemote for FixtureRemote {
        fn latest_messages(
            &self,
            _chat_id: String,
            _current_user_id: String,
        ) -> RemoteFuture<'_, RemoteMessagePage> {
            let latest = self.latest.clone();
            Box::pin(async move {
                latest.lock().unwrap().take().ok_or_else(|| {
                    AppError::new("fixture_empty", "No latest fixture page remains.")
                })
            })
        }

        fn older_messages(
            &self,
            _next_link: String,
            _chat_id: String,
            _current_user_id: String,
        ) -> RemoteFuture<'_, RemoteMessagePage> {
            let older = self.older.clone();
            Box::pin(async move {
                older
                    .lock()
                    .unwrap()
                    .pop_front()
                    .ok_or_else(|| AppError::new("fixture_empty", "No older fixture page remains."))
            })
        }
    }

    fn message(id: &str, minute: u8) -> Message {
        Message {
            id: id.into(),
            chat_id: "chat-sync-fixture".into(),
            sender_id: Some("peer".into()),
            sender_name: "Pessoa".into(),
            body: id.into(),
            created_at: format!("2026-12-08T12:{minute:02}:00Z"),
            is_mine: false,
            delivery_state: "sent".into(),
            read_receipt_state: None,
            is_important: false,
            is_urgent: false,
            reactions: vec![],
            content: MessageContent::default(),
            modified_at: None,
        }
    }

    fn temporary_database_path() -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "superior-message-engine-{}.db",
            uuid::Uuid::new_v4()
        ))
    }

    #[tokio::test]
    async fn sync_persists_overlapping_remote_pages_once_and_reuses_fresh_local_page() {
        let path = temporary_database_path();
        let database = Database::open(&path).await.expect("open RocksDB fixture");
        database
            .save_current_user_id("account-fixture".into())
            .await
            .expect("save account identity");
        database
            .save_conversations(vec![Conversation {
                id: "chat-sync-fixture".into(),
                title: "Fixture chat".into(),
                preview: String::new(),
                last_message_at: None,
                last_read_at: None,
                effective_activity_at: None,
                catalog_order: Some(0),
                is_active_meeting: None,
                chat_type: "oneOnOne".into(),
                is_unread: Some(false),
                is_mentioned: false,
                muted: false,
                muted_known: false,
                avatar_members: vec![],
                has_custom_avatar: false,
                avatar_photo_metadata_known: false,
                avatar_photo_ref: None,
                provider_hidden: None,
                activity_moves_chat: None,
                suppress_latest_activity_preview: false,
            }])
            .await
            .expect("save fixture conversation");

        let remote = FixtureRemote::default();
        *remote.latest.lock().unwrap() = Some(RemoteMessagePage {
            messages: vec![message("message-2", 2), message("message-3", 3)],
            next_link: Some("fixture://older-page".into()),
        });
        remote.older.lock().unwrap().push_back(RemoteMessagePage {
            messages: vec![message("message-1", 1), message("message-2", 2)],
            next_link: None,
        });

        let engine = MessageEngine::new(database.clone(), remote);
        let page = engine
            .sync_chat("chat-sync-fixture".into())
            .await
            .expect("sync remote pages");
        let persisted = database
            .latest_messages("chat-sync-fixture".into(), 20)
            .await
            .expect("read synced local messages");

        assert_eq!(
            persisted
                .items
                .iter()
                .map(|message| message.id.as_str())
                .collect::<Vec<_>>(),
            ["message-1", "message-2", "message-3"]
        );
        assert_eq!(page.items.len(), 3);
        assert_eq!(engine.sync_stats().remote_page_requests, 2);

        assert!(
            !engine
                .sync_chat_if_due("chat-sync-fixture".into())
                .await
                .expect("reuse fresh local page")
        );
        assert_eq!(engine.sync_stats().remote_page_requests, 2);
        assert_eq!(engine.sync_stats().fresh_sync_skips, 1);

        drop(engine);
        drop(database);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }

    #[tokio::test]
    async fn load_older_fetches_remote_cursor_after_local_history_is_exhausted() {
        let path = temporary_database_path();
        let database = Database::open(&path).await.expect("open RocksDB fixture");
        database
            .save_current_user_id("account-fixture".into())
            .await
            .expect("save account identity");
        database
            .save_recent_chat_message_page(
                "chat-sync-fixture".into(),
                vec![message("anchor-50", 50)],
                Some("fixture://older-page".into()),
            )
            .await
            .expect("save local head and remote cursor");

        let remote = FixtureRemote::default();
        remote.older.lock().unwrap().push_back(RemoteMessagePage {
            messages: (0..50)
                .map(|minute| message(&format!("message-{minute:02}"), minute))
                .collect(),
            next_link: Some("fixture://older-page-next".into()),
        });
        let engine = MessageEngine::new(database.clone(), remote);

        let page = engine
            .load_older(
                "chat-sync-fixture".into(),
                "2026-12-08T12:50:00Z".into(),
                "anchor-50".into(),
            )
            .await
            .expect("fetch the remote page after local history");

        assert_eq!(page.items.len(), 50);
        assert_eq!(
            page.items.first().map(|message| message.id.as_str()),
            Some("message-00")
        );
        assert_eq!(
            page.items.last().map(|message| message.id.as_str()),
            Some("message-49")
        );
        assert!(page.has_more_older);

        drop(engine);
        drop(database);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }

    #[tokio::test]
    async fn timeline_skips_remote_pages_newer_than_its_anchor_until_older_rows_arrive() {
        let path = temporary_database_path();
        let database = Database::open(&path).await.expect("open RocksDB fixture");
        database
            .save_current_user_id("account-fixture".into())
            .await
            .expect("save account identity");
        database
            .save_recent_chat_message_page(
                "chat-sync-fixture".into(),
                vec![message("anchor-50", 50)],
                Some("fixture://older-page".into()),
            )
            .await
            .expect("save local head and remote cursor");

        let remote = FixtureRemote::default();
        remote.older.lock().unwrap().push_back(RemoteMessagePage {
            messages: (0..50)
                .map(|minute| {
                    let mut row = message(&format!("newer-{minute:02}"), minute);
                    row.created_at = format!("2026-12-08T13:{minute:02}:00Z");
                    row
                })
                .collect(),
            next_link: Some("fixture://older-page-next".into()),
        });
        remote.older.lock().unwrap().push_back(RemoteMessagePage {
            messages: (0..50)
                .map(|minute| message(&format!("message-{minute:02}"), minute))
                .collect(),
            next_link: Some("fixture://older-page-final".into()),
        });
        let engine = MessageEngine::new(database.clone(), remote);
        let (_cancel, cancelled) = tokio::sync::oneshot::channel();

        let page = engine
            .load_older_for_timeline(
                "chat-sync-fixture".into(),
                "2026-12-08T12:50:00Z".into(),
                "anchor-50".into(),
                cancelled,
            )
            .await
            .expect("advance past a remote page newer than the visible anchor");

        assert_eq!(page.items.len(), 50);
        assert_eq!(
            page.items.first().map(|message| message.id.as_str()),
            Some("message-00")
        );
        assert_eq!(
            page.items.last().map(|message| message.id.as_str()),
            Some("message-49")
        );
        assert!(page.has_more_older);

        drop(engine);
        drop(database);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }
}
