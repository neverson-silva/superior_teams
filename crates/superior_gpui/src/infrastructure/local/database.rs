use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    path::Path,
    sync::{Arc, Mutex},
};

use super::turso_adapter::{
    Connection, Error as DatabaseError, OptionalExtension, Row, Transaction, params,
};
use crate::{
    domain::{
        calendar::{CachedCalendarRange, CalendarRange},
        chat_section::ChatSection,
        message::{
            Conversation, ConversationMessageSearchFilters, ConversationMessageSearchResult,
            ConversationPage, ConversationParticipant, Message, MessagePage, MessageWindowCursor,
            same_user,
        },
        search::{
            GlobalSearchBootstrap, GlobalSearchCalendarResult, GlobalSearchConversationResult,
            GlobalSearchMessageResult, GlobalSearchPerson,
        },
        teams::{ChannelReply, ChannelReplyPage},
        user::CurrentUserProfile,
    },
    errors::AppError,
};
use tokio::runtime::Handle as RuntimeHandle;
use tokio::task::spawn_blocking;
use turso::{Value, params_from_iter};
use unicode_normalization::UnicodeNormalization;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedPresence {
    pub user_id: String,
    pub availability: String,
    pub activity: Option<String>,
    pub out_of_office: bool,
    pub observed_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen_at: Option<u64>,
}

pub const PRESENCE_DISPLAY_MAX_AGE_MS: u64 = 24 * 60 * 60 * 1000;
pub const PRESENCE_FRESH_MAX_AGE_MS: u64 = 5 * 60 * 1000;

#[derive(Clone)]
pub struct Database {
    connection: Arc<Mutex<Connection>>,
}

const LOCAL_SCHEMA_VERSION: i64 = 5;
const LOCALLY_CLEARED_CHAT_HISTORIES_KEY: &str = "locally_cleared_chat_histories";

const CONVERSATION_SELECT_COLUMNS: &str = r#"
    c.id,c.title,c.preview,c.last_message_at,c.chat_type,c.is_unread,
    c.avatar_members_json,c.has_custom_avatar,c.avatar_photo_ref,
    c.sidebar_activity_at,c.catalog_order,
    CASE WHEN EXISTS (
        SELECT 1 FROM messages started
        WHERE started.chat_id=c.id
          AND started.delivery_state='system'
          AND json_valid(started.content_json)
          AND json_extract(started.content_json, '$.meetingEvent.kind')='call'
          AND json_extract(started.content_json, '$.meetingEvent.detail."@odata.type"')='#microsoft.graph.callStartedEventMessageDetail'
          AND NOT EXISTS (
              SELECT 1 FROM messages newer
              WHERE newer.chat_id=started.chat_id
                AND newer.delivery_state='system'
                AND json_valid(newer.content_json)
                AND json_extract(newer.content_json, '$.meetingEvent.kind')='call'
                AND (
                    newer.created_at > started.created_at
                    OR (newer.created_at = started.created_at AND newer.id > started.id)
                )
          )
    ) THEN 1 ELSE 0 END AS is_active_meeting,
    COALESCE((SELECT preference.is_muted FROM conversation_preferences preference
              WHERE preference.chat_id=c.id),0) AS is_muted,
    c.avatar_photo_metadata_known
"#;

fn conversation_select_sql(where_clause: &str) -> String {
    format!("SELECT {CONVERSATION_SELECT_COLUMNS} FROM conversations c {where_clause}")
}

fn conversation_from_row(row: &Row) -> Result<Conversation, DatabaseError> {
    Ok(Conversation {
        id: row.get(0)?,
        title: row.get(1)?,
        preview: row.get(2)?,
        last_message_at: row.get(3)?,
        chat_type: row.get(4)?,
        is_unread: row.get::<_, Option<i64>>(5)?.map(|value| value != 0),
        avatar_members: serde_json::from_str(&row.get::<_, String>(6)?).unwrap_or_default(),
        has_custom_avatar: row.get::<_, i64>(7)? != 0,
        avatar_photo_ref: row.get(8)?,
        avatar_photo_metadata_known: row.get::<_, i64>(13)? != 0,
        effective_activity_at: row.get(9)?,
        catalog_order: row.get(10)?,
        is_active_meeting: Some(row.get::<_, i64>(11)? != 0),
        muted: row.get::<_, i64>(12)? != 0,
        provider_hidden: None,
        activity_moves_chat: None,
    })
}

// Match the observed Teams timeline: member-left notices are omitted, and a
// completed call is represented by its ended event rather than both endpoints.
// The underlying rows stay persisted; this only affects timeline queries.
const CHAT_TIMELINE_EVENT_VISIBILITY_FILTER: &str = r#"
    NOT (
        m.delivery_state='system'
        AND json_valid(m.content_json)
        AND (
            json_extract(m.content_json, '$.meetingEvent.kind')='memberLeft'
            OR (
                json_extract(m.content_json, '$.meetingEvent.kind')='call'
                AND json_extract(m.content_json, '$.meetingEvent.detail."@odata.type"')='#microsoft.graph.callStartedEventMessageDetail'
                AND COALESCE(json_extract(m.content_json, '$.meetingEvent.detail.callId'),'')<>''
                AND EXISTS (
                    SELECT 1 FROM messages AS ended
                    WHERE ended.chat_id=m.chat_id
                      AND ended.delivery_state='system'
                      AND json_valid(ended.content_json)
                      AND json_extract(ended.content_json, '$.meetingEvent.kind')='call'
                      AND json_extract(ended.content_json, '$.meetingEvent.detail."@odata.type"')='#microsoft.graph.callEndedEventMessageDetail'
                      AND json_extract(ended.content_json, '$.meetingEvent.detail.callId')=
                          json_extract(m.content_json, '$.meetingEvent.detail.callId')
                )
            )
        )
    )
"#;

fn normalize_presence_id(value: &str) -> String {
    value
        .trim()
        .trim_start_matches("8:orgid:")
        .to_ascii_lowercase()
}

#[path = "database/calendar.rs"]
mod calendar;
#[path = "database/chat_sections.rs"]
mod chat_sections;
#[path = "database/conversations.rs"]
mod conversations;
#[path = "database/core.rs"]
mod core;
#[path = "database/messages.rs"]
mod messages;
#[path = "database/presence.rs"]
mod presence;
#[path = "database/profile.rs"]
mod profile;
#[path = "database/search.rs"]
mod search;

fn ensure_conversation_parent(
    transaction: &Transaction<'_>,
    chat_id: &str,
) -> Result<(), AppError> {
    transaction.execute(
        "INSERT OR IGNORE INTO conversations(id,title,preview,chat_type)
         VALUES(?1,'Conversa em sincronização','','pending')",
        [chat_id],
    )?;
    Ok(())
}

fn message_preview_for_chat(
    connection: &Connection,
    chat_id: &str,
    message: &Message,
) -> Result<String, AppError> {
    let metadata = connection
        .query_row(
            "SELECT chat_type,avatar_members_json FROM conversations WHERE id=?1",
            [chat_id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()?;
    let (chat_type, members_json) = metadata.unwrap_or_default();
    let is_group = !chat_type.eq_ignore_ascii_case("oneOnOne");
    let members: Vec<ConversationParticipant> =
        serde_json::from_str(&members_json).unwrap_or_default();
    let fallback_sender_name = if is_group {
        message.sender_id.as_deref().and_then(|sender_id| {
            members
                .iter()
                .find(|member| same_user(&member.user_id, sender_id))
                .and_then(|member| member.display_name.as_deref())
        })
    } else {
        None
    };
    Ok(message.sidebar_preview_with_group_sender(is_group, fallback_sender_name))
}

fn ensure_channel_thread_parent(
    transaction: &Transaction<'_>,
    channel_history_id: &str,
    parent_message_id: &str,
) -> Result<(), AppError> {
    let exists: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM messages WHERE chat_id=?1 AND id=?2)",
        params![channel_history_id, parent_message_id],
        |row| row.get(0),
    )?;
    if !exists {
        return Err(AppError::new(
            "channel_thread_missing",
            "A mensagem principal foi removida do histórico local do canal. Sincronize o canal e tente novamente.",
        ));
    }
    Ok(())
}

fn global_fts_query(query: &str) -> Option<String> {
    let normalized = normalize_search_text(query);
    let terms = normalized
        .split(|character: char| !character.is_alphanumeric())
        .filter(|term| !term.is_empty())
        .collect::<Vec<_>>();
    if terms.is_empty() {
        return None;
    }
    Some(
        terms
            .iter()
            .enumerate()
            .map(|(index, term)| {
                format!(
                    "{term}{}",
                    if index + 1 == terms.len() && term.chars().count() >= 2 {
                        "*"
                    } else {
                        ""
                    }
                )
            })
            .collect::<Vec<_>>()
            .join(" AND "),
    )
}

pub(super) fn normalize_search_text(value: &str) -> String {
    value
        .nfd()
        .filter(|character| !unicode_normalization::char::is_combining_mark(*character))
        .flat_map(char::to_lowercase)
        .collect()
}

/// Forma preparada de uma mensagem para persistência: todo o trabalho de CPU
/// (serialização e normalização Unicode) acontece fora do mutex global do
/// banco, antes de adquirir o lock. O lock cobre apenas as escritas curtas.
#[derive(Clone)]
pub(super) struct PreparedMessageInsert {
    message: Message,
    reactions_json: String,
    content_json: String,
    search_sender_name: String,
    search_body: String,
    search_content_json: String,
}

pub(super) fn prepare_message_insert(message: Message) -> PreparedMessageInsert {
    let reactions_json = serde_json::to_string(&message.reactions).unwrap_or_else(|_| "[]".into());
    let content_json = serde_json::to_string(&message.content).unwrap_or_else(|_| "{}".into());
    let search_sender_name = normalize_search_text(&message.sender_name);
    let search_body = normalize_search_text(&message.body);
    let search_content_json = normalize_search_text(&content_json);
    PreparedMessageInsert {
        message,
        reactions_json,
        content_json,
        search_sender_name,
        search_body,
        search_content_json,
    }
}

/// Tamanho máximo de mensagens por transação de salvamento. Transações longas
/// bloqueiam todas as leituras no mutex global; transações curtas permitem
/// que leituras interativas passem entre os lotes. Medido: páginas densas com
/// FTS chegam a ~80ms por mensagem; lotes de 5 limitam o bloqueio a ~400ms
/// no pior caso observado.
pub(super) const MESSAGE_SAVE_CHUNK_SIZE: usize = 5;

/// Tamanho máximo de conversas por transação de salvamento de catálogo, pelo
/// mesmo motivo de contenção do mutex global.
pub(super) const CONVERSATION_SAVE_CHUNK_SIZE: usize = 10;

fn insert_prepared_message(
    transaction: &Transaction<'_>,
    prepared: &PreparedMessageInsert,
) -> Result<bool, AppError> {
    let message = &prepared.message;
    let affected = transaction.execute(
        "INSERT INTO messages(chat_id,id,sender_id,sender_name,search_sender_name,body,search_body,created_at,is_mine,delivery_state,reactions_json,content_json,search_content_json,modified_at,is_important,is_urgent)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)
         ON CONFLICT(chat_id,id) DO UPDATE SET
         sender_id=COALESCE(excluded.sender_id,messages.sender_id), sender_name=excluded.sender_name,
         search_sender_name=excluded.search_sender_name,
         body=excluded.body, search_body=excluded.search_body, created_at=excluded.created_at, is_mine=excluded.is_mine,
         delivery_state=excluded.delivery_state,
         reactions_json=CASE WHEN excluded.delivery_state='deleted' THEN messages.reactions_json ELSE excluded.reactions_json END,
         content_json=CASE WHEN excluded.delivery_state='deleted' THEN messages.content_json ELSE excluded.content_json END,
         search_content_json=CASE WHEN excluded.delivery_state='deleted' THEN messages.search_content_json ELSE excluded.search_content_json END,
         modified_at=COALESCE(excluded.modified_at,messages.modified_at),
         is_important=excluded.is_important,is_urgent=excluded.is_urgent
         WHERE (messages.modified_at IS NULL
            OR (excluded.modified_at IS NOT NULL AND excluded.modified_at >= messages.modified_at)
            OR excluded.delivery_state='deleted')
           -- Páginas re-sincronizadas costumam trazer exatamente as mesmas
           -- linhas. Um UPDATE no-op ainda reescreveria os três índices FTS
           -- (~26ms por mensagem medido); pular quando nada mudou mantém o
           -- caminho de leitura livre durante a sincronização periódica.
           AND (messages.content_json != excluded.content_json
            OR messages.body != excluded.body
            OR messages.delivery_state != excluded.delivery_state
            OR messages.reactions_json != excluded.reactions_json
            OR messages.sender_name != excluded.sender_name
            OR messages.sender_id IS NOT excluded.sender_id
            OR messages.is_mine != excluded.is_mine
            OR messages.is_important != excluded.is_important
            OR messages.is_urgent != excluded.is_urgent
            OR messages.created_at != excluded.created_at)",
        params![message.chat_id, message.id, message.sender_id, message.sender_name, prepared.search_sender_name,
            message.body, prepared.search_body, message.created_at, message.is_mine, message.delivery_state, prepared.reactions_json,
            prepared.content_json, prepared.search_content_json, message.modified_at, message.is_important, message.is_urgent],
    )?;
    Ok(affected != 0)
}

fn insert_graph_message(
    transaction: &Transaction<'_>,
    message: &Message,
) -> Result<bool, AppError> {
    insert_prepared_message(transaction, &prepare_message_insert(message.clone()))
}

/// Persiste mensagens em lotes curtos. Cada lote adquire e libera o mutex
/// global do banco, permitindo que leituras interativas passem entre os
/// lotes em vez de esperar a página inteira (até ~2s em páginas densas).
pub(super) async fn insert_prepared_chunks(
    database: &Database,
    label: &'static str,
    prepared: Vec<PreparedMessageInsert>,
) -> Result<(), AppError> {
    for chunk in prepared.chunks(MESSAGE_SAVE_CHUNK_SIZE) {
        let chunk = chunk.to_vec();
        database
            .run_named(label, move |connection| {
                let transaction = connection.transaction()?;
                for prepared in &chunk {
                    ensure_conversation_parent(&transaction, &prepared.message.chat_id)?;
                    insert_prepared_message(&transaction, prepared)?;
                }
                transaction.commit()?;
                Ok(())
            })
            .await?;
    }
    Ok(())
}

fn compare_message_times(left: &str, right: &str) -> Ordering {
    match (
        chrono::DateTime::parse_from_rfc3339(left),
        chrono::DateTime::parse_from_rfc3339(right),
    ) {
        (Ok(left), Ok(right)) => left.timestamp_micros().cmp(&right.timestamp_micros()),
        _ => left.cmp(right),
    }
}

fn sidebar_activity_timestamp(value: &str) -> Option<String> {
    chrono::DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|time| {
            time.with_timezone(&chrono::Utc)
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
        })
}

fn is_direct_chat_fallback_title(title: &str) -> bool {
    let title = title.trim();
    title == "⟪i18n:chat-list.directChat⟫"
        || title.eq_ignore_ascii_case("Chat individual")
        || title.eq_ignore_ascii_case("Individual chat")
}

fn usable_application_display_name(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()
        && !value.eq_ignore_ascii_case("Microsoft Teams")
        && !is_direct_chat_fallback_title(value))
    .then(|| value.to_owned())
}

/// Recover the peer name for a direct bot chat when the fast catalog response
/// supplied only the generic direct-chat title. Message history carries the
/// stable application sender MRI and its display name even when the catalog
/// omitted the bot from its participant roster.
fn recover_direct_application_title(
    connection: &Connection,
    conversation: &mut Conversation,
) -> Result<(), AppError> {
    if conversation.chat_type != "oneOnOne" || !is_direct_chat_fallback_title(&conversation.title) {
        return Ok(());
    }
    let participant_name = conversation
        .avatar_members
        .iter()
        .find(|member| {
            member.identity_kind()
                == crate::domain::message::ConversationParticipantKind::Application
        })
        .and_then(|member| member.display_name.as_deref())
        .and_then(usable_application_display_name);
    let message_name = if participant_name.is_none() {
        connection
            .query_row(
                "SELECT sender_name FROM messages
                 WHERE chat_id=?1
                   AND (lower(trim(sender_id)) LIKE '28:%' OR lower(trim(sender_id)) LIKE 'bot:%')
                   AND trim(sender_name)!=''
                   AND lower(trim(sender_name))!='microsoft teams'
                   AND lower(trim(sender_name)) NOT IN ('chat individual','individual chat')
                 ORDER BY created_at DESC,id DESC LIMIT 1",
                [conversation.id.as_str()],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .and_then(|name| usable_application_display_name(&name))
    } else {
        None
    };
    if let Some(name) = participant_name.or(message_name) {
        conversation.title = name;
    }
    Ok(())
}

fn advance_sidebar_activity(
    connection: &Connection,
    chat_id: &str,
    messages: &[Message],
) -> Result<(), AppError> {
    let mut latest_participant = None;
    let mut latest_event = None;
    for message in messages {
        let target = match message.delivery_state.as_str() {
            "sent" | "deleted" if !message.id.starts_with("local:") => &mut latest_participant,
            "system"
                if message
                    .content
                    .meeting_event
                    .as_ref()
                    .and_then(|event| event.get("kind"))
                    .and_then(serde_json::Value::as_str)
                    == Some("memberJoined") =>
            {
                &mut latest_participant
            }
            "system"
                if !message.content.meeting_event.as_ref().is_some_and(|event| {
                    matches!(
                        event.get("kind").and_then(serde_json::Value::as_str),
                        Some("membersRemoved" | "memberLeft" | "renamed")
                    )
                }) =>
            {
                &mut latest_event
            }
            _ => continue,
        };
        if let Some(at) = sidebar_activity_timestamp(&message.created_at)
            && target.as_ref().is_none_or(|current| &at > current)
        {
            *target = Some(at);
        }
    }

    if latest_participant.is_some() || latest_event.is_some() {
        connection.execute(
            "WITH latest AS (
                SELECT CASE WHEN chat_type IN ('meeting','pending') OR ?3 IS NULL OR ?2 >= ?3 THEN ?2 ELSE ?3 END AS at
                FROM conversations WHERE id=?1
             )
             UPDATE conversations SET sidebar_activity_at=(SELECT at FROM latest)
             WHERE id=?1 AND (sidebar_activity_at IS NULL OR (SELECT at FROM latest) > sidebar_activity_at)",
            params![chat_id, latest_participant, latest_event],
        )?;
    }
    Ok(())
}

/// Keep the sidebar projection monotonic when a remote chat snapshot omits its
/// last-message body or arrives behind a message page already stored locally.
fn merge_conversation_preview(
    transaction: &Connection,
    conversation: &mut Conversation,
) -> Result<(), AppError> {
    recover_direct_application_title(transaction, conversation)?;
    let latest_cached_is_non_moving_roster_event = transaction
        .query_row(
            "SELECT content_json FROM messages WHERE chat_id=?1 ORDER BY created_at DESC,id DESC LIMIT 1",
            [conversation.id.as_str()],
            |row| row.get::<_, String>(0),
        )
        .optional()?
        .and_then(|content| serde_json::from_str::<serde_json::Value>(&content).ok())
        .and_then(|content| {
            content
                .pointer("/meetingEvent/kind")
                .and_then(serde_json::Value::as_str)
                .map(|kind| matches!(kind, "membersRemoved" | "memberLeft" | "renamed"))
        })
        .unwrap_or(false);
    if conversation.activity_moves_chat == Some(false) || latest_cached_is_non_moving_roster_event {
        conversation.activity_moves_chat = Some(false);
        return reconcile_non_moving_roster_event(transaction, conversation);
    }

    let stored = transaction
        .query_row(
            "SELECT preview,last_message_at FROM conversations WHERE id=?1",
            [conversation.id.as_str()],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
        )
        .optional()?;
    let latest_message = transaction
        .query_row(
            "SELECT id,chat_id,sender_id,sender_name,body,created_at,is_mine,delivery_state,reactions_json,content_json,modified_at,is_important,is_urgent
             FROM messages WHERE chat_id=?1 ORDER BY created_at DESC,id DESC LIMIT 1",
            [conversation.id.as_str()],
            map_message,
        )
        .optional()?;

    let mut candidates: Vec<(Option<String>, String, u8)> = Vec::with_capacity(3);
    if has_sidebar_preview_content(&conversation.preview) {
        candidates.push((
            conversation.last_message_at.clone(),
            conversation.preview.clone(),
            2,
        ));
    }
    if let Some((preview, at)) = &stored {
        if has_sidebar_preview_content(preview) {
            candidates.push((at.clone(), preview.clone(), 1));
        }
    }
    if let Some(message) = &latest_message {
        let is_group = conversation.chat_type != "oneOnOne";
        let fallback_sender_name = message.sender_id.as_deref().and_then(|sender_id| {
            conversation
                .avatar_members
                .iter()
                .find(|member| same_user(&member.user_id, sender_id))
                .and_then(|member| member.display_name.as_deref())
        });
        let sender_name_known = message.is_mine
            || (!message.sender_name.trim().is_empty()
                && !message.sender_name.eq_ignore_ascii_case("Microsoft Teams"))
            || fallback_sender_name.is_some();
        let preview = message.sidebar_preview_with_group_sender(is_group, fallback_sender_name);
        if has_sidebar_preview_content(&preview)
            && (!is_group || sender_name_known || message.delivery_state == "system")
        {
            candidates.push((Some(message.created_at.clone()), preview, 3));
        }
    }

    let newest_time = [
        conversation.last_message_at.as_ref(),
        stored.as_ref().and_then(|(_, at)| at.as_ref()),
        latest_message.as_ref().map(|message| &message.created_at),
    ]
    .into_iter()
    .flatten()
    .max_by(|left, right| compare_message_times(left, right))
    .cloned();

    candidates.sort_by(
        |(left_at, _, left_priority), (right_at, _, right_priority)| {
            match (left_at.as_deref(), right_at.as_deref()) {
                (Some(left), Some(right)) => compare_message_times(left, right),
                (Some(_), None) => Ordering::Greater,
                (None, Some(_)) => Ordering::Less,
                (None, None) => Ordering::Equal,
            }
            .then_with(|| left_priority.cmp(right_priority))
        },
    );
    if let Some((_, preview, _)) = candidates.pop() {
        conversation.preview = preview;
    } else {
        conversation.preview.clear();
    }
    conversation.last_message_at = newest_time;
    Ok(())
}

fn reconcile_non_moving_roster_event(
    transaction: &Connection,
    conversation: &mut Conversation,
) -> Result<(), AppError> {
    let event_at = conversation.last_message_at.clone();
    let stored = transaction
        .query_row(
            "SELECT preview,last_message_at FROM conversations WHERE id=?1",
            [conversation.id.as_str()],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
        )
        .optional()?;

    // Exclude roster events which Rusty's Teams reconciliation marks as
    // history-only. JSON is already normalized by the provider adapter.
    let latest_moving_message = transaction
        .query_row(
            "SELECT id,chat_id,sender_id,sender_name,body,created_at,is_mine,delivery_state,reactions_json,content_json,modified_at,is_important,is_urgent
             FROM messages
             WHERE chat_id=?1
               AND COALESCE(json_extract(content_json,'$.meetingEvent.kind'),'')
                   NOT IN ('membersRemoved','memberLeft','renamed')
             ORDER BY created_at DESC,id DESC LIMIT 1",
            [conversation.id.as_str()],
            map_message,
        )
        .optional()?;

    let stored_is_older_than_event = match (
        stored.as_ref().and_then(|(_, at)| at.as_deref()),
        event_at.as_deref(),
    ) {
        (Some(stored_at), Some(event_at)) => {
            compare_message_times(stored_at, event_at) == Ordering::Less
        }
        (_, None) => true,
        _ => false,
    };

    let mut candidates: Vec<(Option<String>, String, u8)> = Vec::with_capacity(2);
    if let Some((preview, at)) = &stored
        && stored_is_older_than_event
        && has_sidebar_preview_content(preview)
    {
        candidates.push((at.clone(), preview.clone(), 1));
    }
    if let Some(message) = &latest_moving_message {
        let is_group = conversation.chat_type != "oneOnOne";
        let fallback_sender_name = message.sender_id.as_deref().and_then(|sender_id| {
            conversation
                .avatar_members
                .iter()
                .find(|member| same_user(&member.user_id, sender_id))
                .and_then(|member| member.display_name.as_deref())
        });
        let preview = message.sidebar_preview_with_group_sender(is_group, fallback_sender_name);
        let sender_name_known = message.is_mine
            || (!message.sender_name.trim().is_empty()
                && !message.sender_name.eq_ignore_ascii_case("Microsoft Teams"))
            || fallback_sender_name.is_some();
        if has_sidebar_preview_content(&preview)
            && (!is_group || sender_name_known || message.delivery_state == "system")
        {
            candidates.push((Some(message.created_at.clone()), preview, 3));
        }
    }

    candidates.sort_by(
        |(left_at, _, left_priority), (right_at, _, right_priority)| {
            match (left_at.as_deref(), right_at.as_deref()) {
                (Some(left), Some(right)) => compare_message_times(left, right),
                (Some(_), None) => Ordering::Greater,
                (None, Some(_)) => Ordering::Less,
                (None, None) => Ordering::Equal,
            }
            .then_with(|| left_priority.cmp(right_priority))
        },
    );
    if let Some((_, preview, _)) = candidates.pop() {
        conversation.preview = preview;
    } else {
        conversation.preview.clear();
    }

    let message_at = latest_moving_message
        .as_ref()
        .map(|message| &message.created_at);
    conversation.last_message_at = [
        stored_is_older_than_event
            .then(|| stored.as_ref().and_then(|(_, at)| at.as_ref()))
            .flatten(),
        message_at,
    ]
    .into_iter()
    .flatten()
    .max_by(|left, right| compare_message_times(left, right))
    .cloned();
    Ok(())
}

fn has_sidebar_preview_content(preview: &str) -> bool {
    let preview = preview.trim();
    if preview.is_empty() {
        return false;
    }
    let content = preview
        .split_once(':')
        .map(|(_, content)| content.trim())
        .unwrap_or(preview);
    !matches!(
        content.to_ascii_lowercase().as_str(),
        "sem mensagens recentes" | "mensagem sem texto"
    )
}

fn map_message(row: &Row) -> Result<Message, DatabaseError> {
    let reactions_json: String = row.get(8)?;
    let content_json: String = row.get(9)?;
    let mut content = serde_json::from_str(&content_json).unwrap_or_default();
    crate::infrastructure::remote::message_content::recover_card_blocks(&mut content);
    Ok(Message {
        id: row.get(0)?,
        chat_id: row.get(1)?,
        sender_id: row.get(2)?,
        sender_name: row.get(3)?,
        body: row.get(4)?,
        created_at: row.get(5)?,
        is_mine: row.get(6)?,
        delivery_state: row.get(7)?,
        read_receipt_state: None,
        reactions: serde_json::from_str(&reactions_json).unwrap_or_default(),
        content,
        modified_at: row.get(10)?,
        is_important: row.get(11)?,
        is_urgent: row.get(12)?,
    })
}

fn map_channel_reply(
    row: &Row,
    channel_history_id: &str,
    parent_message_id: &str,
) -> Result<ChannelReply, DatabaseError> {
    Ok(ChannelReply {
        id: row.get(0)?,
        team_id: channel_history_id
            .strip_prefix("channel:")
            .and_then(|value| value.split_once(':').map(|(team_id, _)| team_id))
            .unwrap_or_default()
            .to_string(),
        channel_id: channel_history_id
            .strip_prefix("channel:")
            .and_then(|value| value.split_once(':').map(|(_, channel_id)| channel_id))
            .unwrap_or_default()
            .to_string(),
        parent_message_id: parent_message_id.to_string(),
        sender_id: row.get(1)?,
        sender_name: row.get(2)?,
        body: row.get(3)?,
        created_at: row.get(4)?,
        is_mine: row.get(5)?,
        delivery_state: row.get(6)?,
        is_important: row.get(8)?,
        is_urgent: row.get(9)?,
        reactions: serde_json::from_str(&row.get::<_, String>(7)?).unwrap_or_default(),
        content: serde_json::from_str(&row.get::<_, String>(10)?).unwrap_or_default(),
    })
}

#[cfg(test)]
mod qt_migration_tests {
    use super::*;
    use crate::domain::message_content::MessageContent;

    fn temporary_database_path() -> std::path::PathBuf {
        std::env::temp_dir().join(format!("superior-qt-{}.db", uuid::Uuid::new_v4()))
    }

    #[tokio::test]
    async fn local_store_uses_a_larger_fts_merge_threshold_for_sync_imports() {
        let path = temporary_database_path();
        let database = Database::open(&path).await.expect("open Qt database");
        let threshold: i64 = database
            .run(|connection| {
                connection
                    .query_row("PRAGMA fts_merge_threshold", (), |row| row.get::<_, i64>(0))
                    .map_err(|error| AppError::new("local_store_test", error.to_string()))
            })
            .await
            .expect("read FTS merge threshold");

        assert_eq!(threshold, 128);
    }

    #[tokio::test]
    async fn direct_bot_chat_title_is_recovered_from_saved_message_identity() {
        let path = temporary_database_path();
        let database = Database::open(&path).await.expect("open bot-chat database");
        let chat = Conversation {
            id: "bot-chat".into(),
            title: "⟪i18n:chat-list.directChat⟫".into(),
            preview: String::new(),
            last_message_at: None,
            effective_activity_at: None,
            catalog_order: Some(0),
            is_active_meeting: None,
            provider_hidden: None,
            chat_type: "oneOnOne".into(),
            is_unread: Some(false),
            muted: false,
            avatar_members: Vec::new(),
            has_custom_avatar: false,
            avatar_photo_metadata_known: true,
            avatar_photo_ref: None,
            activity_moves_chat: None,
        };
        database
            .save_conversations(vec![chat.clone()])
            .await
            .expect("save direct conversation");
        database
            .save_graph_messages(vec![Message {
                id: "bot-message".into(),
                chat_id: chat.id.clone(),
                sender_id: Some("28:app-fixture".into()),
                sender_name: "Comunicados".into(),
                body: "Aviso de teste".into(),
                created_at: "2026-12-11T12:00:00Z".into(),
                is_mine: false,
                delivery_state: "sent".into(),
                read_receipt_state: None,
                is_important: false,
                is_urgent: false,
                reactions: Vec::new(),
                content: MessageContent::default(),
                modified_at: None,
            }])
            .await
            .expect("save bot message");

        let projected = database
            .conversations_for_ids(vec![chat.id.clone()])
            .await
            .expect("project direct conversation");
        assert_eq!(projected[0].title, "Comunicados");

        // A later catalog refresh that still lacks the bot profile must retain
        // the recovered name in the durable conversation row.
        database
            .save_conversations(vec![chat.clone()])
            .await
            .expect("refresh direct conversation");
        let chat_id = chat.id.clone();
        let persisted_title = database
            .run(move |connection| {
                connection
                    .query_row(
                        "SELECT title FROM conversations WHERE id=?1",
                        [chat_id.as_str()],
                        |row| row.get::<_, String>(0),
                    )
                    .map_err(AppError::from)
            })
            .await
            .expect("read persisted title");
        assert_eq!(persisted_title, "Comunicados");

        drop(database);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn account_profile_photos_are_written_only_for_the_active_account() {
        let path = temporary_database_path();
        let database = Database::open(&path).await.expect("open Qt database");
        database
            .save_current_user_id("account-one".into())
            .await
            .expect("set active account");
        assert!(
            !database
                .account_profile_photo_hydration_complete("account-one".into())
                .await
                .expect("read missing hydration marker")
        );

        database
            .save_account_profile_photos(
                "account-two".into(),
                std::collections::HashMap::from([(
                    "person-1".into(),
                    Some("data:image/png;base64,AA==".into()),
                )]),
            )
            .await
            .expect("ignore stale account write");
        assert!(
            database
                .cached_profile_photos(vec!["person-1".into()])
                .await
                .expect("read empty photo cache")
                .is_empty()
        );

        database
            .save_account_profile_photos(
                "account-one".into(),
                std::collections::HashMap::from([(
                    "person-1".into(),
                    Some("data:image/png;base64,AA==".into()),
                )]),
            )
            .await
            .expect("write active account photo");
        assert_eq!(
            database
                .cached_profile_photos(vec!["person-1".into()])
                .await
                .expect("read active account photo")
                .get("person-1")
                .and_then(Option::as_deref),
            Some("data:image/png;base64,AA==")
        );
        assert!(
            !database
                .mark_account_profile_photo_hydration_complete("account-two".into())
                .await
                .expect("reject stale account hydration marker")
        );
        assert!(
            database
                .mark_account_profile_photo_hydration_complete("account-one".into())
                .await
                .expect("mark active account hydration complete")
        );
        assert!(
            database
                .account_profile_photo_hydration_complete("account-one".into())
                .await
                .expect("read active account hydration marker")
        );

        drop(database);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn persists_and_reopens_conversations_and_messages() {
        let path = temporary_database_path();
        let database = Database::open(&path).await.expect("open Turso database");
        database
            .save_conversations(vec![Conversation {
                id: "chat-1".into(),
                title: "Real conversation".into(),
                preview: "hello".into(),
                last_message_at: Some("2026-12-07T12:00:00Z".into()),
                effective_activity_at: None,
                catalog_order: Some(0),
                is_active_meeting: None,
                chat_type: "oneOnOne".into(),
                is_unread: Some(false),
                muted: false,
                avatar_members: vec![],
                has_custom_avatar: false,
                avatar_photo_metadata_known: false,
                avatar_photo_ref: None,
                provider_hidden: None,
                activity_moves_chat: None,
            }])
            .await
            .expect("save conversation");
        database
            .save_graph_messages(vec![Message {
                id: "message-1".into(),
                chat_id: "chat-1".into(),
                sender_id: Some("user-1".into()),
                sender_name: "Neverson".into(),
                body: "hello".into(),
                created_at: "2026-12-07T12:00:00Z".into(),
                is_mine: true,
                delivery_state: "sent".into(),
                read_receipt_state: None,
                is_important: false,
                is_urgent: false,
                reactions: vec![],
                content: MessageContent::default(),
                modified_at: None,
            }])
            .await
            .expect("save message");
        drop(database);

        let reopened = Database::open(&path).await.expect("reopen Turso database");
        let conversations = reopened
            .list_conversations_page(0, 20)
            .await
            .expect("read conversations");
        assert_eq!(conversations.items.len(), 1);
        assert_eq!(conversations.items[0].id, "chat-1");
        let messages = reopened
            .latest_messages("chat-1".into(), 20)
            .await
            .expect("read messages");
        assert_eq!(messages.items.len(), 1);
        assert_eq!(messages.items[0].body, "hello");

        drop(reopened);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn rich_card_attachment_survives_local_database_reopen() {
        let path = temporary_database_path();
        let database = Database::open(&path).await.expect("open Turso database");
        let attachment = serde_json::json!({
            "id": "card-fixture",
            "contentType": "application/vnd.microsoft.card.adaptive",
            "content": {
                "type": "AdaptiveCard",
                "version": "1.4",
                "futureProperty": {"kept": true},
                "body": [{"type": "TextBlock", "text": "Persisted card body"}]
            }
        });
        let expected_content = MessageContent {
            blocks: vec![crate::domain::message_content::MessageBlock::Card {
                title: "Persisted card title".into(),
                blocks: vec![crate::domain::message_content::MessageBlock::Text {
                    text: "Persisted card body".into(),
                }],
                actions: vec![],
            }],
            attachments: vec![attachment],
            ..Default::default()
        };
        database
            .save_graph_messages(vec![Message {
                id: "card-message".into(),
                chat_id: "card-chat".into(),
                sender_id: Some("28:app-fixture".into()),
                sender_name: "Application".into(),
                body: "Persisted card body".into(),
                created_at: "2026-12-11T12:00:00Z".into(),
                is_mine: false,
                delivery_state: "sent".into(),
                read_receipt_state: None,
                is_important: false,
                is_urgent: false,
                reactions: vec![],
                content: expected_content.clone(),
                modified_at: None,
            }])
            .await
            .expect("persist card message");
        drop(database);

        let reopened = Database::open(&path).await.expect("reopen Turso database");
        let messages = reopened
            .latest_messages("card-chat".into(), 20)
            .await
            .expect("read card message");
        assert_eq!(messages.items.len(), 1);
        assert_eq!(messages.items[0].content, expected_content);
        assert_eq!(
            messages.items[0].content.attachments[0]["content"]["futureProperty"]["kept"],
            true
        );

        drop(reopened);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn conversation_summary_pages_cover_the_full_cached_catalog() {
        let path = temporary_database_path();
        let database = Database::open(&path).await.expect("open account database");
        let conversations = (0..205)
            .map(|index| Conversation {
                id: format!("chat-{index}"),
                title: format!("Conversation {index}"),
                preview: String::new(),
                last_message_at: None,
                effective_activity_at: None,
                catalog_order: Some(index),
                is_active_meeting: None,
                chat_type: "oneOnOne".into(),
                is_unread: Some(false),
                muted: false,
                avatar_members: vec![],
                has_custom_avatar: false,
                avatar_photo_metadata_known: false,
                avatar_photo_ref: None,
                provider_hidden: None,
                activity_moves_chat: None,
            })
            .collect::<Vec<_>>();
        database
            .save_conversations(conversations)
            .await
            .expect("save local chat summaries");

        let mut all = Vec::new();
        let mut offset = 0usize;
        let mut page_count = 0usize;
        loop {
            let page = database
                .list_conversations_page(offset, 100)
                .await
                .expect("read a bounded local page");
            let page_len = page.items.len();
            all.extend(page.items);
            offset += page_len;
            page_count += 1;
            if !page.has_more {
                break;
            }
        }

        assert_eq!(all.len(), 205);
        assert_eq!(page_count, 3);
        assert_eq!(
            all.iter()
                .map(|conversation| conversation.id.as_str())
                .collect::<std::collections::HashSet<_>>()
                .len(),
            205
        );

        drop(database);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn chat_mute_preference_round_trips_and_survives_catalog_upserts() {
        let path = temporary_database_path();
        let database = Database::open(&path).await.expect("open account database");
        let chat = Conversation {
            id: "chat-muted".into(),
            title: "Muted chat".into(),
            preview: String::new(),
            last_message_at: None,
            effective_activity_at: None,
            catalog_order: Some(0),
            is_active_meeting: None,
            chat_type: "oneOnOne".into(),
            is_unread: Some(false),
            muted: false,
            avatar_members: vec![],
            has_custom_avatar: false,
            avatar_photo_metadata_known: false,
            avatar_photo_ref: None,
            provider_hidden: None,
            activity_moves_chat: None,
        };
        database
            .save_conversations(vec![chat.clone()])
            .await
            .expect("save remote catalog row");
        database
            .set_conversation_muted(chat.id.clone(), true)
            .await
            .expect("save local mute preference");
        drop(database);

        let reopened = Database::open(&path)
            .await
            .expect("reopen account database");
        assert!(
            reopened
                .conversation_by_id(chat.id.clone())
                .await
                .expect("read muted chat")
                .expect("chat exists")
                .muted
        );

        // A provider refresh supplies its default false value; the separate
        // local preference row must remain authoritative across the upsert.
        reopened
            .save_conversations(vec![chat.clone()])
            .await
            .expect("upsert remote catalog row");
        assert!(
            reopened
                .conversation_by_id("chat-muted".into())
                .await
                .expect("read upserted chat")
                .expect("chat exists")
                .muted
        );

        drop(reopened);
        let other_account_path = temporary_database_path();
        let other_account = Database::open(&other_account_path)
            .await
            .expect("open another account database");
        other_account
            .save_conversations(vec![chat])
            .await
            .expect("save same chat in another account");
        assert!(
            !other_account
                .conversation_by_id("chat-muted".into())
                .await
                .expect("read other account chat")
                .expect("chat exists in other account")
                .muted
        );
        drop(other_account);
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(other_account_path);
    }

    #[tokio::test]
    async fn schema_two_database_migrates_chat_mute_preferences() {
        let path = temporary_database_path();
        let database = Database::open(&path)
            .await
            .expect("create fixture database");
        database
            .run(|connection| {
                connection
                    .execute_batch("DROP TABLE conversation_preferences; PRAGMA user_version=2;")?;
                Ok(())
            })
            .await
            .expect("prepare schema two fixture");
        drop(database);

        let migrated = Database::open(&path)
            .await
            .expect("migrate schema two database");
        let schema_version = migrated
            .run(|connection| {
                connection
                    .query_row("PRAGMA user_version", (), |row| row.get::<_, i64>(0))
                    .map_err(AppError::from)
            })
            .await
            .expect("read migrated schema version");
        assert_eq!(schema_version, LOCAL_SCHEMA_VERSION);
        migrated
            .set_conversation_muted("chat-after-migration".into(), true)
            .await
            .expect("write migrated preference table");

        drop(migrated);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn message_pages_follow_chronological_cursor_without_duplicates() {
        let path = temporary_database_path();
        let database = Database::open(&path).await.expect("open Turso database");
        let messages = (1..=4)
            .map(|minute| Message {
                id: format!("message-{minute}"),
                chat_id: "chat-paging".into(),
                sender_id: Some("peer".into()),
                sender_name: "Peer".into(),
                body: format!("message {minute}"),
                created_at: format!("2026-12-07T12:{minute:02}:00Z"),
                is_mine: false,
                delivery_state: "sent".into(),
                read_receipt_state: None,
                is_important: false,
                is_urgent: false,
                reactions: vec![],
                content: MessageContent::default(),
                modified_at: None,
            })
            .collect();
        database
            .save_graph_messages(messages)
            .await
            .expect("save messages");

        let latest = database
            .latest_messages("chat-paging".into(), 2)
            .await
            .expect("load latest page");
        assert_eq!(
            latest
                .items
                .iter()
                .map(|message| message.id.as_str())
                .collect::<Vec<_>>(),
            ["message-3", "message-4"]
        );
        assert!(latest.has_more_older);

        let older = database
            .messages_before(
                "chat-paging".into(),
                latest.items[0].created_at.clone(),
                latest.items[0].id.clone(),
                2,
            )
            .await
            .expect("load previous page");
        assert_eq!(
            older
                .items
                .iter()
                .map(|message| message.id.as_str())
                .collect::<Vec<_>>(),
            ["message-1", "message-2"]
        );
        assert!(!older.has_more_older);

        drop(database);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn opening_a_conversation_persists_its_read_state_locally() {
        let path = temporary_database_path();
        let database = Database::open(&path).await.expect("open Turso database");
        database
            .save_conversations(vec![Conversation {
                id: "chat-read-state".into(),
                title: "Unread conversation".into(),
                preview: "new message".into(),
                last_message_at: Some("2026-12-07T12:00:00Z".into()),
                effective_activity_at: None,
                catalog_order: Some(0),
                is_active_meeting: None,
                chat_type: "oneOnOne".into(),
                is_unread: Some(true),
                muted: false,
                avatar_members: vec![],
                has_custom_avatar: false,
                avatar_photo_metadata_known: false,
                avatar_photo_ref: None,
                provider_hidden: None,
                activity_moves_chat: None,
            }])
            .await
            .expect("save unread conversation");

        database
            .mark_conversation_read("chat-read-state".into())
            .await
            .expect("mark conversation read");

        let conversations = database
            .list_conversations_page(0, 20)
            .await
            .expect("read conversation state");
        assert_eq!(conversations.items.len(), 1);
        assert_eq!(conversations.items[0].is_unread, Some(false));

        drop(database);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn clearing_account_data_removes_chat_cache_and_account_identity() {
        let path = temporary_database_path();
        let database = Database::open(&path).await.expect("open Turso database");
        database
            .save_current_user_id("account-1".into())
            .await
            .expect("save account identity");
        database
            .save_conversations(vec![Conversation {
                id: "chat-1".into(),
                title: "Cached conversation".into(),
                preview: "cached message".into(),
                last_message_at: Some("2026-12-07T12:00:00Z".into()),
                effective_activity_at: None,
                catalog_order: Some(0),
                is_active_meeting: None,
                chat_type: "oneOnOne".into(),
                is_unread: Some(false),
                muted: false,
                avatar_members: vec![],
                has_custom_avatar: false,
                avatar_photo_metadata_known: false,
                avatar_photo_ref: None,
                provider_hidden: None,
                activity_moves_chat: None,
            }])
            .await
            .expect("save conversation");
        database
            .save_graph_messages(vec![Message {
                id: "message-1".into(),
                chat_id: "chat-1".into(),
                sender_id: Some("account-1".into()),
                sender_name: "Current user".into(),
                body: "cached message".into(),
                created_at: "2026-12-07T12:00:00Z".into(),
                is_mine: true,
                delivery_state: "sent".into(),
                read_receipt_state: None,
                is_important: false,
                is_urgent: false,
                reactions: vec![],
                content: MessageContent::default(),
                modified_at: None,
            }])
            .await
            .expect("save message");

        database
            .clear_account_data()
            .await
            .expect("clear account cache");

        assert_eq!(
            database.current_user_id().await.expect("read identity"),
            None
        );
        assert!(
            database
                .list_conversations_page(0, 20)
                .await
                .expect("read conversations")
                .items
                .is_empty()
        );
        assert!(
            database
                .latest_messages("chat-1".into(), 20)
                .await
                .expect("read messages")
                .items
                .is_empty()
        );

        drop(database);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn unread_non_muted_chat_count_excludes_muted_hidden_channels_and_activity_feed() {
        let path =
            std::env::temp_dir().join(format!("superior-unread-badge-{}.db", uuid::Uuid::new_v4()));
        let database = Database::open(&path).await.expect("open Turso database");
        database
            .save_current_user_id("account-1".into())
            .await
            .expect("save identity");

        let mk_chat = |id: &str, chat_type: &str, unread: bool| Conversation {
            id: id.into(),
            title: id.into(),
            preview: "msg".into(),
            last_message_at: Some("2026-12-11T10:00:00Z".into()),
            effective_activity_at: Some("2026-12-11T10:00:00Z".into()),
            catalog_order: Some(0),
            chat_type: chat_type.into(),
            is_unread: Some(unread),
            is_active_meeting: None,
            muted: false,
            avatar_members: vec![],
            has_custom_avatar: false,
            avatar_photo_metadata_known: false,
            avatar_photo_ref: None,
            provider_hidden: None,
            activity_moves_chat: None,
        };

        database
            .save_conversations(vec![
                mk_chat("19:chat-unread", "oneOnOne", true),
                mk_chat("19:chat-muted", "group", true),
                mk_chat("19:chat-read", "oneOnOne", false),
                mk_chat("19:chat-channel", "channel", true),
                mk_chat("19:chat-hidden", "group", true),
                mk_chat("48:notifications", "oneOnOne", true),
            ])
            .await
            .expect("save conversations");
        database
            .set_conversation_muted("19:chat-muted".into(), true)
            .await
            .expect("mute chat");
        database
            .set_conversation_hidden("19:chat-hidden".into(), true)
            .await
            .expect("hide chat");

        assert_eq!(
            database
                .unread_non_muted_chat_count()
                .await
                .expect("count unread chats"),
            1
        );

        database
            .mark_conversation_read("19:chat-unread".into())
            .await
            .expect("mark read");
        assert_eq!(
            database
                .unread_non_muted_chat_count()
                .await
                .expect("count unread chats after mark read"),
            0
        );

        database
            .mark_conversation_unread("19:chat-unread".into())
            .await
            .expect("mark unread");
        assert_eq!(
            database
                .unread_non_muted_chat_count()
                .await
                .expect("count unread chats after mark unread"),
            1
        );

        drop(database);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn activity_feed_snapshot_persists_and_clears_on_sign_out() {
        use crate::application::activity_badge::{
            ActivityBadgeItem, ActivityFeedSnapshot, ActivityHorizons,
        };

        let path = std::env::temp_dir().join(format!(
            "superior-activity-cache-{}.db",
            uuid::Uuid::new_v4()
        ));
        let database = Database::open(&path).await.expect("open Turso database");

        let mut snapshot = ActivityFeedSnapshot::default();
        snapshot.replace_from_remote(
            vec![ActivityBadgeItem {
                message_id: "act-1".into(),
                timestamp_ms: 2000,
                version_ms: 2000,
                read_flag: false,
            }],
            ActivityHorizons {
                seen_ms: 1000,
                bookmark_ms: 1000,
            },
        );
        database
            .save_activity_feed_snapshot(snapshot.clone())
            .await
            .expect("save activity snapshot");

        let loaded = database
            .cached_activity_feed_snapshot()
            .await
            .expect("load activity snapshot");
        assert_eq!(loaded, snapshot);
        assert_eq!(loaded.bell_count(), 1);

        database
            .clear_account_data()
            .await
            .expect("clear account data");
        let cleared = database
            .cached_activity_feed_snapshot()
            .await
            .expect("load cleared activity snapshot");
        assert!(cleared.items.is_empty());
        assert_eq!(cleared.bell_count(), 0);

        drop(database);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn profile_photos_persist_on_disk_migrate_legacy_rows_and_clear_on_sign_out() {
        use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
        use image::{ImageBuffer, ImageFormat, Rgba};

        let path =
            std::env::temp_dir().join(format!("superior-avatar-disk-{}.db", uuid::Uuid::new_v4()));
        let account_id = format!("disk-acct-{}", uuid::Uuid::new_v4());
        let database = Database::open(&path).await.expect("open Turso database");
        database
            .save_current_user_id(account_id.clone())
            .await
            .expect("save identity");

        let img: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(256, 256, Rgba([10, 100, 200, 255]));
        let mut png_bytes = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png_bytes), ImageFormat::Png)
            .expect("encode png");
        let data_url = format!("data:image/png;base64,{}", BASE64.encode(&png_bytes));

        database
            .save_account_profile_photos(
                account_id.clone(),
                HashMap::from([("peer-disk".into(), Some(data_url.clone()))]),
            )
            .await
            .expect("save disk avatar");

        let stored = database
            .cached_profile_photos(vec!["peer-disk".into()])
            .await
            .expect("read cached avatar");
        let file_url = stored
            .get("peer-disk")
            .and_then(Option::as_deref)
            .expect("cached file url");
        assert!(file_url.starts_with("file://"));
        let disk_path = url::Url::parse(file_url)
            .expect("parse file url")
            .to_file_path()
            .expect("to file path");
        assert!(disk_path.is_file());

        // Legacy data_url already sitting in SQLite is lazily migrated on read.
        database
            .run({
                let legacy = data_url;
                move |connection| {
                    connection.execute(
                        "INSERT OR REPLACE INTO profile_photos(user_id,data_url,updated_at) VALUES('peer-legacy',?1,unixepoch())",
                        [legacy],
                    )?;
                    Ok(())
                }
            })
            .await
            .expect("insert legacy row");
        let migrated = database
            .cached_profile_photos(vec!["peer-legacy".into()])
            .await
            .expect("migrate legacy row");
        let migrated_url = migrated
            .get("peer-legacy")
            .and_then(Option::as_deref)
            .expect("migrated url");
        assert!(migrated_url.starts_with("file://"));
        let migrated_path = url::Url::parse(migrated_url)
            .expect("parse migrated url")
            .to_file_path()
            .expect("to migrated path");
        assert!(migrated_path.is_file());

        database
            .clear_account_data()
            .await
            .expect("clear account data");
        assert!(!disk_path.exists());
        assert!(!migrated_path.exists());

        drop(database);
        let _ = std::fs::remove_file(path);
    }
}
