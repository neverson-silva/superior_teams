use std::{
    cmp::Ordering,
    collections::HashMap,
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
}

#[derive(Clone)]
pub struct Database {
    connection: Arc<Mutex<Connection>>,
}

const LOCAL_SCHEMA_VERSION: i64 = 2;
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
    ) THEN 1 ELSE 0 END AS is_active_meeting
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
        effective_activity_at: row.get(9)?,
        catalog_order: row.get(10)?,
        is_active_meeting: Some(row.get::<_, i64>(11)? != 0),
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

fn insert_graph_message(
    transaction: &Transaction<'_>,
    message: &Message,
) -> Result<bool, AppError> {
    let reactions_json = serde_json::to_string(&message.reactions).unwrap_or_else(|_| "[]".into());
    let content_json = serde_json::to_string(&message.content).unwrap_or_else(|_| "{}".into());
    let search_sender_name = normalize_search_text(&message.sender_name);
    let search_body = normalize_search_text(&message.body);
    let search_content_json = normalize_search_text(&content_json);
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
         WHERE messages.modified_at IS NULL
            OR (excluded.modified_at IS NOT NULL AND excluded.modified_at >= messages.modified_at)
            OR excluded.delivery_state='deleted'",
        params![message.chat_id, message.id, message.sender_id, message.sender_name, search_sender_name,
            message.body, search_body, message.created_at, message.is_mine, message.delivery_state, reactions_json,
            content_json, search_content_json, message.modified_at, message.is_important, message.is_urgent],
    )?;
    Ok(affected != 0)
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
        if has_sidebar_preview_content(&preview) && (!is_group || sender_name_known) {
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
        if has_sidebar_preview_content(&preview) && (!is_group || sender_name_known) {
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
        content: serde_json::from_str(&content_json).unwrap_or_default(),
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
                avatar_members: vec![],
                has_custom_avatar: false,
                avatar_photo_ref: None,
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
                avatar_members: vec![],
                has_custom_avatar: false,
                avatar_photo_ref: None,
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
                avatar_members: vec![],
                has_custom_avatar: false,
                avatar_photo_ref: None,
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
}
