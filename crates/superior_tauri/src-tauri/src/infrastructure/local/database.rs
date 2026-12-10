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
use tauri::async_runtime::RuntimeHandle;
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

impl Database {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, AppError> {
        let path = path.as_ref().to_path_buf();
        let runtime = tauri::async_runtime::handle();
        std::thread::Builder::new()
            .name("turso-local-bootstrap".into())
            .spawn(move || Self::open_blocking(path, runtime))
            .map_err(|error| {
                AppError::new(
                    "local_store",
                    format!("Não foi possível iniciar o bootstrap do banco local: {error}"),
                )
            })?
            .join()
            .map_err(|_| {
                AppError::new(
                    "local_store",
                    "O bootstrap do banco local foi interrompido.",
                )
            })?
    }

    fn open_blocking(path: impl AsRef<Path>, runtime: RuntimeHandle) -> Result<Self, AppError> {
        let connection = Connection::open(path, runtime)?;
        let schema_version: i64 =
            connection.query_row("PRAGMA user_version", (), |row| row.get(0))?;
        if schema_version > LOCAL_SCHEMA_VERSION {
            return Err(AppError::new(
                "local_store_schema",
                format!(
                    "O banco local usa o schema {schema_version}, mais novo que o suportado ({LOCAL_SCHEMA_VERSION})."
                ),
            ));
        }
        connection.execute_batch("PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON;")?;
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS conversations (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                search_title TEXT NOT NULL DEFAULT '',
                preview TEXT NOT NULL DEFAULT '',
                search_preview TEXT NOT NULL DEFAULT '',
                last_message_at TEXT,
                chat_type TEXT NOT NULL DEFAULT 'group',
                is_unread INTEGER,
                is_unread_override INTEGER,
                avatar_members_json TEXT NOT NULL DEFAULT '[]',
                has_custom_avatar INTEGER NOT NULL DEFAULT 0,
                avatar_photo_ref TEXT,
                catalog_order INTEGER,
                sidebar_activity_at TEXT,
                is_hidden INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS messages (
                chat_id TEXT NOT NULL,
                id TEXT NOT NULL,
                sender_id TEXT,
                sender_name TEXT NOT NULL,
                search_sender_name TEXT NOT NULL DEFAULT '',
                body TEXT NOT NULL,
                search_body TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL,
                is_mine INTEGER NOT NULL DEFAULT 0,
                delivery_state TEXT NOT NULL DEFAULT 'sent',
                reactions_json TEXT NOT NULL DEFAULT '[]',
                content_json TEXT NOT NULL DEFAULT '{}',
                search_content_json TEXT NOT NULL DEFAULT '',
                modified_at TEXT,
                is_important INTEGER NOT NULL DEFAULT 0,
                is_urgent INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (chat_id, id),
                FOREIGN KEY (chat_id) REFERENCES conversations(id) ON DELETE CASCADE
            );
            CREATE INDEX IF NOT EXISTS messages_by_chat_order
                ON messages(chat_id, created_at DESC, id DESC);
            CREATE TABLE IF NOT EXISTS conversation_sync (
                chat_id TEXT PRIMARY KEY,
                older_next_link TEXT,
                last_sync_at TEXT,
                delta_checkpoint_at TEXT,
                delta_next_link TEXT,
                older_pagination_initialized INTEGER NOT NULL DEFAULT 0,
                FOREIGN KEY (chat_id) REFERENCES conversations(id) ON DELETE CASCADE
            );
            CREATE TABLE IF NOT EXISTS channel_replies (
                channel_history_id TEXT NOT NULL,
                parent_message_id TEXT NOT NULL,
                id TEXT NOT NULL,
                sender_id TEXT,
                sender_name TEXT NOT NULL,
                body TEXT NOT NULL,
                created_at TEXT NOT NULL,
                is_mine INTEGER NOT NULL DEFAULT 0,
                delivery_state TEXT NOT NULL DEFAULT 'sent',
                reactions_json TEXT NOT NULL DEFAULT '[]',
                is_important INTEGER NOT NULL DEFAULT 0,
                is_urgent INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (channel_history_id, parent_message_id, id),
                FOREIGN KEY (channel_history_id, parent_message_id)
                    REFERENCES messages(chat_id, id) ON DELETE CASCADE
            );
            CREATE INDEX IF NOT EXISTS channel_replies_by_thread_order
                ON channel_replies(channel_history_id, parent_message_id, created_at DESC, id DESC);
            CREATE TABLE IF NOT EXISTS channel_thread_sync (
                channel_history_id TEXT NOT NULL,
                parent_message_id TEXT NOT NULL,
                older_next_link TEXT,
                older_pagination_initialized INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (channel_history_id, parent_message_id),
                FOREIGN KEY (channel_history_id, parent_message_id)
                    REFERENCES messages(chat_id, id) ON DELETE CASCADE
            );
            CREATE TABLE IF NOT EXISTS app_metadata (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS pinned_chat_messages (
                chat_id TEXT NOT NULL,
                message_id TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                PRIMARY KEY (chat_id, message_id),
                FOREIGN KEY (chat_id) REFERENCES conversations(id) ON DELETE CASCADE
            );
            CREATE INDEX IF NOT EXISTS pinned_chat_messages_by_chat
                ON pinned_chat_messages(chat_id, updated_at DESC);
            CREATE TABLE IF NOT EXISTS profile_photos (
                user_id TEXT PRIMARY KEY,
                data_url TEXT,
                updated_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS presence_snapshots (
                account_id TEXT NOT NULL,
                user_id TEXT NOT NULL,
                availability TEXT NOT NULL,
                activity TEXT,
                out_of_office INTEGER NOT NULL DEFAULT 0,
                observed_at INTEGER NOT NULL,
                PRIMARY KEY(account_id, user_id)
            );
            CREATE TABLE IF NOT EXISTS notification_receipts (
                event_key TEXT PRIMARY KEY,
                claimed_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS calendar_range_cache (
                account_id TEXT NOT NULL,
                starts_at TEXT NOT NULL,
                ends_at TEXT NOT NULL,
                data_json TEXT NOT NULL,
                saved_at INTEGER NOT NULL,
                PRIMARY KEY(account_id, starts_at, ends_at)
            );
            CREATE TABLE IF NOT EXISTS calendar_search_entries (
                account_id TEXT NOT NULL,
                range_start TEXT NOT NULL,
                range_end TEXT NOT NULL,
                event_id TEXT NOT NULL,
                title TEXT NOT NULL,
                starts_at TEXT NOT NULL,
                ends_at TEXT NOT NULL,
                location TEXT,
                search_text TEXT NOT NULL,
                PRIMARY KEY(account_id,range_start,range_end,event_id)
            );
            CREATE INDEX IF NOT EXISTS calendar_search_by_account_start
                ON calendar_search_entries(account_id,starts_at DESC);
            CREATE TABLE IF NOT EXISTS global_search_history (
                account_id TEXT NOT NULL,
                query_key TEXT NOT NULL,
                query TEXT NOT NULL,
                searched_at INTEGER NOT NULL,
                PRIMARY KEY(account_id, query_key)
            );",
        )?;
        connection.execute_batch(
            "CREATE INDEX IF NOT EXISTS global_search_history_recent
                 ON global_search_history(account_id, searched_at DESC);
             CREATE INDEX IF NOT EXISTS global_message_search_idx
                 ON messages USING fts(search_sender_name,search_body,search_content_json);",
        )?;
        let has_catalog_order: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('conversations') WHERE name='catalog_order')",
            (),
            |row| row.get(0),
        )?;
        if !has_catalog_order {
            connection
                .execute_batch("ALTER TABLE conversations ADD COLUMN catalog_order INTEGER;")?;
        }
        let has_sidebar_activity: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('conversations') WHERE name='sidebar_activity_at')",
            (),
            |row| row.get(0),
        )?;
        if !has_sidebar_activity {
            // Old meeting previews could use the thread or a system event date.
            // Only recover meeting activity from a cached participant message.
            connection.execute_batch(
                "BEGIN;
                 ALTER TABLE conversations ADD COLUMN sidebar_activity_at TEXT;
                 UPDATE conversations
                 SET sidebar_activity_at=CASE WHEN chat_type IN ('meeting','pending') THEN (
                     SELECT strftime('%Y-%m-%dT%H:%M:%fZ',m.created_at)
                     FROM messages m
                     WHERE m.chat_id=conversations.id AND m.delivery_state IN ('sent','deleted')
                       AND m.id NOT LIKE 'local:%'
                     ORDER BY m.created_at DESC,m.id DESC LIMIT 1
                 ) ELSE strftime('%Y-%m-%dT%H:%M:%fZ',last_message_at) END;
                 COMMIT;",
            )?;
        }
        let has_hidden_state: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('conversations') WHERE name='is_hidden')",
            (),
            |row| row.get(0),
        )?;
        if !has_hidden_state {
            connection.execute_batch(
                "ALTER TABLE conversations ADD COLUMN is_hidden INTEGER NOT NULL DEFAULT 0;",
            )?;
        }
        // Older Graph cache entries can carry meeting thread ids while being
        // stored as group chats. Repair them before any cached list is read.
        connection.execute(
            "UPDATE conversations SET chat_type='meeting'
             WHERE lower(trim(chat_type))='meeting'
                OR lower(substr(id,1,11))='19:meeting_'",
            (),
        )?;
        // Remove the placeholder previously synthesized for generic ChatSvc
        // ThreadActivity records. It was never a conversation message.
        connection.execute(
            "DELETE FROM messages
             WHERE delivery_state='system' AND body='A atividade do chat foi atualizada.'",
            (),
        )?;
        connection.execute(
            "UPDATE conversations
             SET preview=COALESCE((
                     SELECT body FROM messages
                     WHERE messages.chat_id=conversations.id
                     ORDER BY created_at DESC,id DESC LIMIT 1
                 ), ''),
                 last_message_at=(
                     SELECT created_at FROM messages
                     WHERE messages.chat_id=conversations.id
                     ORDER BY created_at DESC,id DESC LIMIT 1
                 )
             WHERE preview='A atividade do chat foi atualizada.'",
            (),
        )?;
        // Older chat-list mapping used the meeting thread's creation timestamp
        // as activity when no lastMessage existed. That made empty meeting
        // threads appear among active chats. The current provider contract only
        // sets last_message_at from lastMessage, so clear those stale projections.
        connection.execute(
            "UPDATE conversations
             SET last_message_at=NULL
             WHERE chat_type='meeting'
               AND trim(preview)=''
               AND NOT EXISTS (SELECT 1 FROM messages WHERE messages.chat_id=conversations.id)",
            (),
        )?;
        // Older versions inserted a visible placeholder row while a chat's first
        // message page was being saved. Keep its messages for the foreign key, but
        // exclude the synthetic identity from all chat-list and sync enumeration.
        connection.execute(
            "UPDATE conversations SET chat_type='pending' WHERE title='Conversa em sincronização' AND chat_type != 'channel'",
            (),
        )?;
        let has_older_pagination_state: bool = connection.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM pragma_table_info('conversation_sync')
                WHERE name='older_pagination_initialized'
            )",
            (),
            |row| row.get(0),
        )?;
        if !has_older_pagination_state {
            // Rows already present were synchronized before this flag existed. Treat their
            // saved cursor (including NULL, which means exhausted) as initialized.
            connection.execute_batch(
                "ALTER TABLE conversation_sync ADD COLUMN older_pagination_initialized
                    INTEGER NOT NULL DEFAULT 1;",
            )?;
        }
        let has_delta_checkpoint: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('conversation_sync') WHERE name='delta_checkpoint_at')",
            (),
            |row| row.get(0),
        )?;
        if !has_delta_checkpoint {
            connection.execute_batch(
                "ALTER TABLE conversation_sync ADD COLUMN delta_checkpoint_at TEXT;
                 UPDATE conversation_sync SET delta_checkpoint_at=last_sync_at WHERE delta_checkpoint_at IS NULL;",
            )?;
        }
        let has_delta_cursor: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('conversation_sync') WHERE name='delta_next_link')",
            (),
            |row| row.get(0),
        )?;
        if !has_delta_cursor {
            connection
                .execute_batch("ALTER TABLE conversation_sync ADD COLUMN delta_next_link TEXT;")?;
        }
        let has_reactions: bool = connection.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM pragma_table_info('messages')
                WHERE name='reactions_json'
            )",
            (),
            |row| row.get(0),
        )?;
        if !has_reactions {
            connection.execute_batch(
                "ALTER TABLE messages ADD COLUMN reactions_json TEXT NOT NULL DEFAULT '[]';",
            )?;
        }
        for (name, migration) in [
            (
                "content_json",
                "ALTER TABLE messages ADD COLUMN content_json TEXT NOT NULL DEFAULT '{}';",
            ),
            (
                "modified_at",
                "ALTER TABLE messages ADD COLUMN modified_at TEXT;",
            ),
        ] {
            let exists: bool = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('messages') WHERE name = ?1)",
                [name],
                |row| row.get(0),
            )?;
            if !exists {
                connection.execute_batch(migration)?;
            }
        }
        for (table, name) in [
            ("messages", "is_important"),
            ("channel_replies", "is_important"),
            ("messages", "is_urgent"),
            ("channel_replies", "is_urgent"),
        ] {
            // Table and column names come only from this fixed migration list. Turso's
            // Turso's table-valued PRAGMA does not reliably bind its table name as a parameter.
            let column_exists_query = format!(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('{table}') WHERE name = '{name}')"
            );
            let exists: bool = connection.query_row(&column_exists_query, (), |row| row.get(0))?;
            if !exists {
                connection.execute_batch(&format!(
                    "ALTER TABLE {table} ADD COLUMN {name} INTEGER NOT NULL DEFAULT 0;"
                ))?;
            }
        }
        let has_conversation_unread_state: bool = connection.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM pragma_table_info('conversations')
                WHERE name='is_unread'
            )",
            (),
            |row| row.get(0),
        )?;
        if !has_conversation_unread_state {
            connection.execute_batch("ALTER TABLE conversations ADD COLUMN is_unread INTEGER;")?;
        }
        let has_conversation_unread_override: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('conversations') WHERE name='is_unread_override')",
            (),
            |row| row.get(0),
        )?;
        if !has_conversation_unread_override {
            connection.execute_batch(
                "ALTER TABLE conversations ADD COLUMN is_unread_override INTEGER;",
            )?;
        }
        let has_avatar_members: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('conversations') WHERE name='avatar_members_json')",
            (),
            |row| row.get(0),
        )?;
        if !has_avatar_members {
            connection.execute_batch(
                "ALTER TABLE conversations ADD COLUMN avatar_members_json TEXT NOT NULL DEFAULT '[]';",
            )?;
        }
        let has_custom_avatar: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('conversations') WHERE name='has_custom_avatar')",
            (),
            |row| row.get(0),
        )?;
        if !has_custom_avatar {
            connection.execute_batch(
                "ALTER TABLE conversations ADD COLUMN has_custom_avatar INTEGER NOT NULL DEFAULT 0;",
            )?;
        }
        let has_avatar_photo_ref: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('conversations') WHERE name='avatar_photo_ref')",
            (),
            |row| row.get(0),
        )?;
        if !has_avatar_photo_ref {
            connection
                .execute_batch("ALTER TABLE conversations ADD COLUMN avatar_photo_ref TEXT;")?;
        }
        let has_channel_reply_reactions: bool = connection.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM pragma_table_info('channel_replies')
                WHERE name='reactions_json'
            )",
            (),
            |row| row.get(0),
        )?;
        if !has_channel_reply_reactions {
            connection.execute_batch(
                "ALTER TABLE channel_replies ADD COLUMN reactions_json TEXT NOT NULL DEFAULT '[]';",
            )?;
        }
        super::message_media::migrate(&connection)?;
        // The idempotent baseline and additive upgrades above must all succeed
        // before recording the schema version. A newer app can then introduce
        // versioned steps without silently opening a database it cannot read.
        if schema_version < LOCAL_SCHEMA_VERSION {
            connection.execute_batch(&format!("PRAGMA user_version = {LOCAL_SCHEMA_VERSION};"))?;
        }
        Ok(Self {
            connection: Arc::new(Mutex::new(connection)),
        })
    }

    pub(super) async fn run<T, F>(&self, operation: F) -> Result<T, AppError>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T, AppError> + Send + 'static,
    {
        let connection = self.connection.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let mut connection = connection
                .lock()
                .map_err(|_| AppError::new("local_store", "O histórico local está ocupado."))?;
            operation(&mut connection)
        })
        .await
        .map_err(|_| AppError::new("local_store", "A consulta local foi interrompida."))?
    }

    pub async fn cached_pinned_chat_message_ids(
        &self,
        chat_id: String,
    ) -> Result<Vec<String>, AppError> {
        self.run(move |connection| {
            let mut statement = connection.prepare(
                "SELECT message_id FROM pinned_chat_messages WHERE chat_id=?1 ORDER BY updated_at, rowid",
            )?;
            let ids = statement
                .query_map([chat_id], |row| row.get(0))?
                .collect::<Result<Vec<String>, _>>()?;
            Ok(ids)
        })
        .await
    }

    pub async fn replace_cached_pinned_chat_message_ids(
        &self,
        chat_id: String,
        message_ids: Vec<String>,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            transaction.execute(
                "DELETE FROM pinned_chat_messages WHERE chat_id=?1",
                [chat_id.as_str()],
            )?;
            let now = chrono::Utc::now().to_rfc3339();
            for message_id in message_ids {
                transaction.execute(
                    "INSERT OR IGNORE INTO pinned_chat_messages(chat_id,message_id,updated_at) VALUES(?1,?2,?3)",
                    params![chat_id, message_id, now],
                )?;
            }
            transaction.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn set_cached_chat_message_pinned(
        &self,
        chat_id: String,
        message_id: String,
        pinned: bool,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            if pinned {
                connection.execute(
                    "INSERT OR REPLACE INTO pinned_chat_messages(chat_id,message_id,updated_at) VALUES(?1,?2,?3)",
                    params![chat_id, message_id, chrono::Utc::now().to_rfc3339()],
                )?;
            } else {
                connection.execute(
                    "DELETE FROM pinned_chat_messages WHERE chat_id=?1 AND message_id=?2",
                    params![chat_id, message_id],
                )?;
            }
            Ok(())
        })
        .await
    }

    pub async fn list_conversations_page(
        &self,
        offset: usize,
        limit: usize,
    ) -> Result<ConversationPage, AppError> {
        self.run(move |connection| {
            let limit = limit.clamp(1, 100) as i64;
            let offset = offset.min(i64::MAX as usize) as i64;
            let sql = conversation_select_sql(
                "WHERE c.is_hidden=0 AND c.chat_type NOT IN ('channel','pending')
                 ORDER BY (c.sidebar_activity_at IS NULL),c.sidebar_activity_at DESC,
                          (c.catalog_order IS NULL),c.catalog_order,c.id
                 LIMIT ?1 OFFSET ?2",
            );
            let mut statement = connection.prepare(&sql)?;
            let mut rows = statement
                .query_map(params![limit + 1, offset], conversation_from_row)?
                .collect::<Result<Vec<_>, _>>()?;
            let has_more = rows.len() as i64 > limit;
            if has_more {
                rows.pop();
            }
            for conversation in &mut rows {
                merge_conversation_preview(connection, conversation)?;
            }
            Ok(ConversationPage {
                items: rows,
                has_more,
            })
        })
        .await
    }

    pub async fn list_cached_meeting_conversations_page(
        &self,
        offset: usize,
        limit: usize,
    ) -> Result<ConversationPage, AppError> {
        self.run(move |connection| {
            let limit = limit.clamp(1, 100) as i64;
            let offset = offset.min(i64::MAX as usize) as i64;
            let sql = conversation_select_sql(
                "WHERE c.is_hidden=0 AND c.chat_type='meeting'
                 ORDER BY (c.sidebar_activity_at IS NULL),c.sidebar_activity_at DESC,
                          (c.catalog_order IS NULL),c.catalog_order,c.id
                 LIMIT ?1 OFFSET ?2",
            );
            let mut statement = connection.prepare(&sql)?;
            let mut rows = statement
                .query_map(params![limit + 1, offset], conversation_from_row)?
                .collect::<Result<Vec<_>, _>>()?;
            let has_more = rows.len() as i64 > limit;
            if has_more {
                rows.pop();
            }
            for conversation in &mut rows {
                merge_conversation_preview(connection, conversation)?;
            }
            Ok(ConversationPage {
                items: rows,
                has_more,
            })
        })
        .await
    }

    pub async fn cached_chat_ids(&self) -> Result<Vec<String>, AppError> {
        self.run(|connection| {
            let mut statement = connection.prepare(
                "SELECT id FROM conversations
                 WHERE is_hidden=0 AND chat_type NOT IN ('channel','pending') AND id != '48:notes'
                 ORDER BY (sidebar_activity_at IS NULL),sidebar_activity_at DESC,
                          (catalog_order IS NULL),catalog_order,id",
            )?;
            let ids = statement
                .query_map((), |row| row.get(0))?
                .collect::<Result<Vec<String>, _>>()?;
            Ok(ids)
        })
        .await
    }

    pub async fn chat_sync_is_recent(
        &self,
        chat_id: String,
        max_age_seconds: i64,
    ) -> Result<bool, AppError> {
        self.run(move |connection| {
            let last_sync: Option<String> = connection
                .query_row(
                    "SELECT last_sync_at FROM conversation_sync WHERE chat_id=?1",
                    [chat_id],
                    |row| row.get(0),
                )
                .optional()?
                .flatten();
            let Some(last_sync) = last_sync else {
                return Ok(false);
            };
            let Ok(last_sync) = chrono::DateTime::parse_from_rfc3339(&last_sync) else {
                return Ok(false);
            };
            Ok(
                (chrono::Utc::now() - last_sync.with_timezone(&chrono::Utc)).num_seconds()
                    < max_age_seconds,
            )
        })
        .await
    }

    pub async fn save_incremental_chat_messages(
        &self,
        chat_id: String,
        messages: Vec<Message>,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            ensure_conversation_parent(&transaction, &chat_id)?;
            advance_sidebar_activity(&transaction, &chat_id, &messages)?;
            for mut message in messages {
                message.chat_id.clone_from(&chat_id);
                insert_graph_message(&transaction, &message)?;
            }
            let latest_message = transaction
                .query_row(
                    "SELECT id,chat_id,sender_id,sender_name,body,created_at,is_mine,delivery_state,reactions_json,content_json,modified_at,is_important,is_urgent
                     FROM messages WHERE chat_id=?1 ORDER BY created_at DESC,id DESC LIMIT 1",
                    [chat_id.as_str()],
                    map_message,
                )
                .optional()?;
            if let Some(message) = latest_message {
                let preview = message_preview_for_chat(&transaction, &chat_id, &message)?;
                let search_preview = normalize_search_text(&preview);
                transaction.execute(
                    "UPDATE conversations SET preview=?2,search_preview=?4,last_message_at=?3 WHERE id=?1",
                    params![chat_id, preview, message.created_at, search_preview],
                )?;
            }
            transaction.commit()?;
            Ok(())
        }).await
    }

    /// Persist a bounded newest-page read and its older-history cursor.
    /// The page is also the background sync checkpoint: history edits outside
    /// this page are reconciled only when that history page is loaded again.
    pub async fn save_recent_chat_message_page(
        &self,
        chat_id: String,
        messages: Vec<Message>,
        older_next_link: Option<String>,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            ensure_conversation_parent(&transaction, &chat_id)?;
            let preserve_cursor = messages.is_empty() && older_next_link.is_none();
            advance_sidebar_activity(&transaction, &chat_id, &messages)?;
            for mut message in messages {
                message.chat_id.clone_from(&chat_id);
                insert_graph_message(&transaction, &message)?;
            }
            let latest_message = transaction
                .query_row(
                    "SELECT id,chat_id,sender_id,sender_name,body,created_at,is_mine,delivery_state,reactions_json,content_json,modified_at,is_important,is_urgent
                     FROM messages WHERE chat_id=?1 ORDER BY created_at DESC,id DESC LIMIT 1",
                    [chat_id.as_str()],
                    map_message,
                )
                .optional()?;
            if let Some(message) = latest_message {
                let preview = message_preview_for_chat(&transaction, &chat_id, &message)?;
                let search_preview = normalize_search_text(&preview);
                transaction.execute(
                    "UPDATE conversations SET preview=?2,search_preview=?4,last_message_at=?3 WHERE id=?1",
                    params![chat_id, preview, message.created_at, search_preview],
                )?;
            }
            let now = chrono::Utc::now().to_rfc3339();
            transaction.execute(
                "INSERT INTO conversation_sync(chat_id,older_next_link,last_sync_at,delta_next_link,older_pagination_initialized)
                 VALUES(?1,?2,?3,NULL,1)
                 ON CONFLICT(chat_id) DO UPDATE SET
                    older_next_link=CASE WHEN ?4 THEN conversation_sync.older_next_link ELSE excluded.older_next_link END,
                    last_sync_at=excluded.last_sync_at,
                    delta_next_link=NULL,
                    older_pagination_initialized=1",
                params![chat_id, older_next_link, now, preserve_cursor],
            )?;
            transaction.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn conversation_by_id(
        &self,
        chat_id: String,
    ) -> Result<Option<Conversation>, AppError> {
        self.run(move |connection| {
            let sql = conversation_select_sql(
                "WHERE c.id=?1 AND c.chat_type NOT IN ('channel','pending')",
            );
            connection
                .query_row(&sql, [chat_id], conversation_from_row)
                .optional()
                .map_err(AppError::from)
        })
        .await
    }

    pub async fn conversation_is_hidden(&self, chat_id: String) -> Result<bool, AppError> {
        self.run(move |connection| {
            connection
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM conversations WHERE id=?1 AND is_hidden=1)",
                    [chat_id],
                    |row| row.get::<_, bool>(0),
                )
                .map_err(AppError::from)
        })
        .await
    }

    pub async fn set_conversation_hidden(
        &self,
        chat_id: String,
        hidden: bool,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            connection.execute(
                "UPDATE conversations SET is_hidden=?2 WHERE id=?1 AND chat_type NOT IN ('channel','pending')",
                params![chat_id, i64::from(hidden)],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn clear_account_data(&self) -> Result<(), AppError> {
        self.run(|connection| {
            let transaction = connection.transaction()?;
            transaction.execute("DELETE FROM conversations", ())?;
            transaction.execute("DELETE FROM media_resources", ())?;
            transaction.execute("DELETE FROM media_blobs", ())?;
            transaction.execute("DELETE FROM calendar_search_entries", ())?;
            transaction.execute("DELETE FROM calendar_range_cache", ())?;
            transaction.execute("DELETE FROM global_search_history", ())?;
            transaction.execute("DELETE FROM notification_receipts", ())?;
            transaction.execute(
                "DELETE FROM app_metadata WHERE key IN ('current_user_id','last_selected_chat_id','chat_sections_snapshot','current_user_profile','media_scan_v1','media_scan_v2','media_scan_v4','media_reply_scan_v3','media_epoch','locally_cleared_chat_histories')",
                (),
            )?;
            transaction.execute("DELETE FROM profile_photos", ())?;
            transaction.execute("DELETE FROM presence_snapshots", ())?;
            transaction.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn cached_calendar_range(
        &self,
        starts_at: String,
        ends_at: String,
    ) -> Result<Option<CachedCalendarRange>, AppError> {
        self.run(move |connection| {
            let requested_start = chrono::DateTime::parse_from_rfc3339(&starts_at)
                .map_err(|error| AppError::new("calendar_cache", error.to_string()))?;
            let requested_end = chrono::DateTime::parse_from_rfc3339(&ends_at)
                .map_err(|error| AppError::new("calendar_cache", error.to_string()))?;
            if requested_start >= requested_end {
                return Ok(None);
            }
            let account_id = connection.query_row(
                "SELECT value FROM app_metadata WHERE key='current_user_id'",
                (),
                |row| row.get::<_, String>(0),
            ).optional()?;
            let Some(account_id) = account_id.filter(|id| !id.trim().is_empty()) else { return Ok(None) };
            let mut statement = connection.prepare(
                "SELECT starts_at, ends_at, data_json, saved_at FROM calendar_range_cache
                 WHERE account_id=?1 AND starts_at < ?3 AND ends_at > ?2
                 ORDER BY saved_at DESC LIMIT 8",
            )?;
            let snapshots = statement.query_map(params![account_id, starts_at, ends_at], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get::<_, i64>(3)?))
            })?.collect::<Result<Vec<_>, _>>()?;
            if snapshots.is_empty() { return Ok(None); }

            let mut intervals = Vec::with_capacity(snapshots.len());
            let mut events = std::collections::HashMap::new();
            let mut truncated = false;
            let mut newest_saved_at = 0_i64;
            for (snapshot_start, snapshot_end, json, saved_at) in snapshots {
                newest_saved_at = newest_saved_at.max(saved_at);
                let interval_start = chrono::DateTime::parse_from_rfc3339(&snapshot_start).ok();
                let interval_end = chrono::DateTime::parse_from_rfc3339(&snapshot_end).ok();
                if let (Some(start), Some(end)) = (interval_start, interval_end) {
                    intervals.push((start, end));
                }
                let range: CalendarRange = serde_json::from_str(&json).map_err(|error| {
                    AppError::new("calendar_cache", format!("O cache local da agenda está inválido: {error}"))
                })?;
                truncated |= range.truncated;
                for event in range.events {
                    let event_start = chrono::DateTime::parse_from_rfc3339(&event.starts_at).ok();
                    let event_end = chrono::DateTime::parse_from_rfc3339(&event.ends_at).ok();
                    let overlaps = matches!((event_start, event_end), (Some(start), Some(end)) if start < requested_end && end > requested_start);
                    if overlaps {
                        events.entry(event.id.clone()).or_insert(event);
                    }
                }
            }

            intervals.sort_by_key(|(start, _)| *start);
            let mut covered_until = requested_start;
            let mut covered = false;
            for (start, end) in intervals {
                if end <= covered_until { continue; }
                if start > covered_until { break; }
                covered_until = end;
                if covered_until >= requested_end {
                    covered = true;
                    break;
                }
            }
            let mut events = events.into_values().collect::<Vec<_>>();
            events.sort_by(|a, b| a.starts_at.cmp(&b.starts_at).then_with(|| a.id.cmp(&b.id)));
            let fresh = covered && newest_saved_at >= chrono::Utc::now().timestamp_millis().saturating_sub(5 * 60 * 1000);
            Ok(Some(CachedCalendarRange {
                range: CalendarRange { events, truncated },
                complete: covered && !truncated,
                fresh,
            }))
        }).await
    }

    pub async fn calendar_range_cache_is_fresh(
        &self,
        starts_at: String,
        ends_at: String,
    ) -> Result<bool, AppError> {
        self.run(move |connection| {
            let requested_start = chrono::DateTime::parse_from_rfc3339(&starts_at)
                .map_err(|error| AppError::new("calendar_cache", error.to_string()))?;
            let requested_end = chrono::DateTime::parse_from_rfc3339(&ends_at)
                .map_err(|error| AppError::new("calendar_cache", error.to_string()))?;
            if requested_start >= requested_end {
                return Ok(false);
            }
            let account_id = connection
                .query_row(
                    "SELECT value FROM app_metadata WHERE key='current_user_id'",
                    (),
                    |row| row.get::<_, String>(0),
                )
                .optional()?;
            let Some(account_id) = account_id.filter(|id| !id.trim().is_empty()) else {
                return Ok(false);
            };
            let mut statement = connection.prepare(
                "SELECT starts_at,ends_at,saved_at FROM calendar_range_cache
                 WHERE account_id=?1 AND starts_at < ?3 AND ends_at > ?2
                 ORDER BY saved_at DESC LIMIT 8",
            )?;
            let rows = statement
                .query_map(params![account_id, starts_at, ends_at], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let mut intervals = Vec::with_capacity(rows.len());
            let mut newest_saved_at = 0_i64;
            for (start, end, saved_at) in rows {
                newest_saved_at = newest_saved_at.max(saved_at);
                if let (Ok(start), Ok(end)) = (
                    chrono::DateTime::parse_from_rfc3339(&start),
                    chrono::DateTime::parse_from_rfc3339(&end),
                ) {
                    intervals.push((start, end));
                }
            }
            intervals.sort_by_key(|(start, _)| *start);
            let mut covered_until = requested_start;
            for (start, end) in intervals {
                if end <= covered_until {
                    continue;
                }
                if start > covered_until {
                    break;
                }
                covered_until = end;
                if covered_until >= requested_end {
                    break;
                }
            }
            let covered = covered_until >= requested_end;
            Ok(covered
                && newest_saved_at
                    >= chrono::Utc::now()
                        .timestamp_millis()
                        .saturating_sub(5 * 60 * 1000))
        })
        .await
    }

    pub async fn save_calendar_range(
        &self,
        starts_at: String,
        ends_at: String,
        range: CalendarRange,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            let account_id = connection.query_row(
                "SELECT value FROM app_metadata WHERE key='current_user_id'",
                (),
                |row| row.get::<_, String>(0),
            ).optional()?;
            let Some(account_id) = account_id.filter(|id| !id.trim().is_empty()) else {
                return Err(AppError::new(
                    "calendar_account_identity_missing",
                    "A conta Microsoft ainda não foi confirmada para salvar o cache da agenda.",
                ));
            };
            let json = serde_json::to_string(&range)
                .map_err(|error| AppError::new("calendar_cache", error.to_string()))?;
            let transaction = connection.transaction()?;
            transaction.execute(
                "DELETE FROM calendar_search_entries WHERE account_id=?1 AND range_start=?2 AND range_end=?3",
                params![account_id, starts_at, ends_at],
            )?;
            transaction.execute(
                "INSERT INTO calendar_range_cache(account_id,starts_at,ends_at,data_json,saved_at)
                 VALUES(?1,?2,?3,?4,?5)
                 ON CONFLICT(account_id,starts_at,ends_at) DO UPDATE SET data_json=excluded.data_json,saved_at=excluded.saved_at",
                params![account_id, starts_at, ends_at, json, chrono::Utc::now().timestamp_millis()],
            )?;
            for event in range.events {
                let searchable = normalize_search_text(&format!(
                    "{} {} {}",
                    event.title,
                    event.location.as_deref().unwrap_or_default(),
                    event.description.as_deref().unwrap_or_default(),
                ));
                transaction.execute(
                    "INSERT INTO calendar_search_entries(account_id,range_start,range_end,event_id,title,starts_at,ends_at,location,search_text)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                    params![account_id, starts_at, ends_at, event.id, event.title, event.starts_at,
                        event.ends_at, event.location, searchable],
                )?;
            }
            transaction.execute(
                "DELETE FROM calendar_range_cache WHERE account_id=?1 AND (starts_at,ends_at) IN (
                    SELECT starts_at,ends_at FROM calendar_range_cache WHERE account_id=?1
                    ORDER BY saved_at DESC LIMIT -1 OFFSET 16
                 )",
                [account_id.as_str()],
            )?;
            transaction.execute(
                "DELETE FROM calendar_search_entries WHERE account_id=?1 AND NOT EXISTS(
                    SELECT 1 FROM calendar_range_cache cache
                    WHERE cache.account_id=calendar_search_entries.account_id
                      AND cache.starts_at=calendar_search_entries.range_start
                      AND cache.ends_at=calendar_search_entries.range_end
                 )",
                [account_id.as_str()],
            )?;
            transaction.commit()?;
            Ok(())
        }).await
    }

    pub async fn cached_presence(
        &self,
        user_ids: Vec<String>,
        max_age_ms: u64,
    ) -> Result<Vec<CachedPresence>, AppError> {
        self.run(move |connection| {
            let account_id = connection.query_row(
                "SELECT value FROM app_metadata WHERE key='current_user_id'",
                (),
                |row| row.get::<_, String>(0),
            ).optional()?;
            let Some(account_id) = account_id else { return Ok(Vec::new()) };
            let wanted = user_ids.into_iter().map(|id| normalize_presence_id(&id)).filter(|id| !id.is_empty()).collect::<std::collections::HashSet<_>>();
            if wanted.is_empty() { return Ok(Vec::new()) }
            let cutoff = (chrono::Utc::now().timestamp_millis().max(0) as u64).saturating_sub(max_age_ms);
            let mut statement = connection.prepare(
                "SELECT user_id,availability,activity,out_of_office,observed_at FROM presence_snapshots WHERE account_id=?1 AND observed_at>=?2"
            )?;
            let rows = statement.query_map(params![account_id, cutoff], |row| Ok(CachedPresence {
                user_id: row.get(0)?, availability: row.get(1)?, activity: row.get(2)?,
                out_of_office: row.get::<_, i64>(3)? != 0, observed_at: row.get::<_, i64>(4)?.max(0) as u64,
            }))?;
            let mut result = Vec::new();
            for row in rows {
                let row = row?;
                if wanted.contains(&normalize_presence_id(&row.user_id)) { result.push(row); }
            }
            Ok(result)
        }).await
    }

    pub async fn save_presence(&self, snapshots: Vec<CachedPresence>) -> Result<(), AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            let account_id = transaction.query_row(
                "SELECT value FROM app_metadata WHERE key='current_user_id'", (), |row| row.get::<_, String>(0),
            ).optional()?;
            let Some(account_id) = account_id else { return Ok(()) };
            for snapshot in snapshots {
                let user_id = normalize_presence_id(&snapshot.user_id);
                if user_id.is_empty() { continue; }
                transaction.execute(
                    "INSERT INTO presence_snapshots(account_id,user_id,availability,activity,out_of_office,observed_at) VALUES(?1,?2,?3,?4,?5,?6)
                     ON CONFLICT(account_id,user_id) DO UPDATE SET availability=excluded.availability,activity=excluded.activity,out_of_office=excluded.out_of_office,observed_at=excluded.observed_at
                     WHERE excluded.observed_at >= presence_snapshots.observed_at",
                    params![account_id, user_id, snapshot.availability, snapshot.activity, snapshot.out_of_office as i64, snapshot.observed_at as i64],
                )?;
            }
            let stale_before = chrono::Utc::now().timestamp_millis().max(0) - 14 * 24 * 60 * 60 * 1000;
            transaction.execute("DELETE FROM presence_snapshots WHERE observed_at < ?1", [stale_before])?;
            transaction.commit()?;
            Ok(())
        }).await
    }

    pub async fn cached_chat_sections(&self) -> Result<Option<Vec<ChatSection>>, AppError> {
        self.run(|connection| {
            let snapshot = connection
                .query_row(
                    "SELECT value FROM app_metadata WHERE key='chat_sections_snapshot'",
                    (),
                    |row| row.get::<_, String>(0),
                )
                .optional()?;
            snapshot
                .map(|value| {
                    serde_json::from_str(&value).map_err(|error| {
                        AppError::new("chat_sections_cache_invalid", error.to_string())
                    })
                })
                .transpose()
        })
        .await
    }

    pub async fn save_chat_sections(&self, sections: Vec<ChatSection>) -> Result<(), AppError> {
        self.run(move |connection| {
            let snapshot = serde_json::to_string(&sections)
                .map_err(|error| AppError::new("chat_sections_cache_encode", error.to_string()))?;
            connection.execute(
                "INSERT INTO app_metadata(key,value) VALUES('chat_sections_snapshot',?1)
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [snapshot.as_str()],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn remove_conversation(&self, chat_id: String) -> Result<(), AppError> {
        self.run(move |connection| {
            connection.execute("DELETE FROM conversations WHERE id=?1", [chat_id])?;
            Ok(())
        })
        .await
    }

    pub async fn clear_chat_history_locally(
        &self,
        chat_id: String,
        cleared_until_ms: i64,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            let current: Option<String> = transaction
                .query_row(
                    "SELECT value FROM app_metadata WHERE key=?1",
                    [LOCALLY_CLEARED_CHAT_HISTORIES_KEY],
                    |row| row.get(0),
                )
                .optional()?;
            let mut cleared: HashMap<String, i64> = current
                .and_then(|value| serde_json::from_str(&value).ok())
                .unwrap_or_default();
            cleared.insert(chat_id.clone(), cleared_until_ms);
            let snapshot = serde_json::to_string(&cleared)
                .map_err(|error| AppError::new("chat_history_cache_encode", error.to_string()))?;
            transaction.execute(
                "INSERT INTO app_metadata(key,value) VALUES(?1,?2)
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [LOCALLY_CLEARED_CHAT_HISTORIES_KEY, snapshot.as_str()],
            )?;
            transaction.execute("DELETE FROM conversations WHERE id=?1", [chat_id])?;
            transaction.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn save_conversations(
        &self,
        conversations: Vec<Conversation>,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            let current_cleared: Option<String> = transaction
                .query_row(
                    "SELECT value FROM app_metadata WHERE key=?1",
                    [LOCALLY_CLEARED_CHAT_HISTORIES_KEY],
                    |row| row.get(0),
                )
                .optional()?;
            let mut cleared_histories: HashMap<String, i64> = current_cleared
                .and_then(|value| serde_json::from_str(&value).ok())
                .unwrap_or_default();
            let mut cleared_histories_changed = false;
            for mut conversation in conversations {
                if let Some(cleared_until_ms) = cleared_histories.get(&conversation.id).copied() {
                    let newest_message_ms = conversation
                        .last_message_at
                        .as_deref()
                        .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
                        .map(|value| value.timestamp_millis());
                    if newest_message_ms.is_none_or(|value| value <= cleared_until_ms) {
                        transaction.execute(
                            "DELETE FROM conversations WHERE id=?1",
                            [conversation.id.as_str()],
                        )?;
                        continue;
                    }
                    cleared_histories.remove(&conversation.id);
                    cleared_histories_changed = true;
                }
                let sidebar_activity_at = conversation.effective_activity_at
                    .as_deref()
                    .and_then(sidebar_activity_timestamp);
                if conversation.chat_type == "meeting"
                    && conversation.last_message_at.is_none()
                    && conversation.preview.trim().is_empty()
                {
                    transaction.execute(
                        "UPDATE conversations
                         SET preview='',last_message_at=NULL
                         WHERE id=?1
                           AND NOT EXISTS (SELECT 1 FROM messages WHERE messages.chat_id=conversations.id)",
                        [conversation.id.as_str()],
                    )?;
                }
                let previous_last_message_at: Option<String> = transaction
                    .query_row(
                        "SELECT last_message_at FROM conversations WHERE id=?1",
                        [conversation.id.as_str()],
                        |row| row.get(0),
                    )
                    .optional()?
                    .flatten();
                merge_conversation_preview(&transaction, &mut conversation)?;
                let has_newer_activity = match (
                    conversation.last_message_at.as_deref(),
                    previous_last_message_at.as_deref(),
                ) {
                    (Some(current), Some(previous)) => {
                        compare_message_times(current, previous) == Ordering::Greater
                    }
                    (Some(_), None) => true,
                    _ => false,
                };
                let search_title = normalize_search_text(&conversation.title);
                let search_preview = normalize_search_text(&conversation.preview);
                if let Some(photo_ref) = conversation.avatar_photo_ref.as_deref() {
                    transaction.execute(
                        "DELETE FROM profile_photos WHERE user_id=?1 AND EXISTS(
                            SELECT 1 FROM conversations
                            WHERE id=?2 AND avatar_photo_ref IS NOT NULL AND avatar_photo_ref != ?3
                        )",
                        params![
                            format!("chat-avatar:{}", conversation.id.to_ascii_lowercase()),
                            conversation.id,
                            photo_ref,
                        ],
                    )?;
                }
                transaction.execute(
                    "INSERT INTO conversations(id,title,search_title,preview,search_preview,last_message_at,chat_type,is_unread,avatar_members_json,has_custom_avatar,avatar_photo_ref,catalog_order,sidebar_activity_at)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
                     ON CONFLICT(id) DO UPDATE SET
                     title=CASE WHEN excluded.title='Chat individual' AND (excluded.avatar_members_json='[]' OR conversations.avatar_members_json=excluded.avatar_members_json)
                         THEN conversations.title ELSE excluded.title END,
                     search_title=CASE WHEN excluded.title='Chat individual' AND (excluded.avatar_members_json='[]' OR conversations.avatar_members_json=excluded.avatar_members_json)
                         THEN conversations.search_title ELSE excluded.search_title END,
                     preview=excluded.preview,
                     search_preview=excluded.search_preview,
                     last_message_at=excluded.last_message_at, chat_type=excluded.chat_type,
                     is_unread=CASE
                         WHEN conversations.is_unread_override=0 AND ?14=1
                         THEN excluded.is_unread
                         WHEN conversations.is_unread_override IS NOT NULL
                             AND (excluded.is_unread IS NULL
                                  OR conversations.is_unread_override != excluded.is_unread)
                         THEN conversations.is_unread_override
                         ELSE excluded.is_unread END,
                     is_unread_override=CASE
                         WHEN conversations.is_unread_override=0 AND ?14=1
                         THEN NULL
                         WHEN excluded.is_unread IS NOT NULL
                             AND conversations.is_unread_override=excluded.is_unread
                         THEN NULL ELSE conversations.is_unread_override END,
                     avatar_members_json=CASE WHEN excluded.avatar_members_json='[]' THEN conversations.avatar_members_json ELSE excluded.avatar_members_json END,
                     has_custom_avatar=CASE WHEN excluded.has_custom_avatar=1 THEN 1 ELSE conversations.has_custom_avatar END,
                     avatar_photo_ref=COALESCE(excluded.avatar_photo_ref,conversations.avatar_photo_ref),
                     catalog_order=COALESCE(excluded.catalog_order,conversations.catalog_order),
                     sidebar_activity_at=CASE
                         WHEN conversations.sidebar_activity_at IS NULL OR excluded.sidebar_activity_at > conversations.sidebar_activity_at
                         THEN excluded.sidebar_activity_at ELSE conversations.sidebar_activity_at END",
                    params![
                        conversation.id,
                        conversation.title,
                        search_title,
                        conversation.preview,
                        search_preview,
                        conversation.last_message_at,
                        conversation.chat_type,
                        conversation.is_unread.map(i64::from),
                        serde_json::to_string(&conversation.avatar_members).unwrap_or_else(|_| "[]".into()),
                        i64::from(conversation.has_custom_avatar),
                        conversation.avatar_photo_ref,
                        conversation.catalog_order,
                        sidebar_activity_at,
                        i64::from(has_newer_activity),
                    ],
                )?;
            }
            if cleared_histories_changed {
                let snapshot = serde_json::to_string(&cleared_histories).map_err(|error| {
                    AppError::new("chat_history_cache_encode", error.to_string())
                })?;
                transaction.execute(
                    "INSERT INTO app_metadata(key,value) VALUES(?1,?2)
                     ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                    [LOCALLY_CLEARED_CHAT_HISTORIES_KEY, snapshot.as_str()],
                )?;
            }
            transaction.commit()?;
            Ok(())
        })
        .await
    }

    /// Persist the provider's array order for one bounded catalog page. A new
    /// first page moves prior ranks behind the current snapshot until older
    /// pages are reconciled, preserving local-first visibility without guessing
    /// ordering from message timestamps.
    pub async fn set_catalog_page_order(
        &self,
        ids: Vec<String>,
        reset_snapshot: bool,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            if reset_snapshot {
                transaction.execute(
                    "UPDATE conversations SET catalog_order=catalog_order+1000000 WHERE catalog_order IS NOT NULL",
                    (),
                )?;
            }
            let mut next = if reset_snapshot {
                0
            } else {
                transaction.query_row(
                    "SELECT COALESCE(MAX(catalog_order)+1,0) FROM conversations WHERE catalog_order < 1000000",
                    (),
                    |row| row.get::<_, i64>(0),
                )?
            };
            for id in ids {
                if reset_snapshot {
                    transaction.execute(
                        "UPDATE conversations SET catalog_order=?2 WHERE id=?1",
                        params![id, next],
                    )?;
                } else {
                    transaction.execute(
                        "UPDATE conversations SET catalog_order=CASE WHEN catalog_order IS NULL OR catalog_order >= 1000000 THEN ?2 ELSE catalog_order END WHERE id=?1",
                        params![id, next],
                    )?;
                }
                next += 1;
            }
            transaction.commit()?;
            Ok(())
        }).await
    }

    /// Reloads a bounded set of catalog rows and projects their previews.
    /// The persisted ordering timestamp is independent of this history read.
    pub async fn conversations_for_ids(
        &self,
        ids: Vec<String>,
    ) -> Result<Vec<Conversation>, AppError> {
        self.run(move |connection| {
            let mut conversations = Vec::with_capacity(ids.len());
            for id in ids {
                let sql = conversation_select_sql(
                    "WHERE c.id=?1 AND c.is_hidden=0 AND c.chat_type NOT IN ('channel','pending')",
                );
                let conversation = connection
                    .query_row(&sql, [id.as_str()], conversation_from_row)
                    .optional()?;
                if let Some(mut conversation) = conversation {
                    merge_conversation_preview(connection, &mut conversation)?;
                    conversations.push(conversation);
                }
            }
            Ok(conversations)
        })
        .await
    }

    pub async fn save_conversation_if_missing(
        &self,
        conversation: Conversation,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            connection.execute(
                "INSERT OR IGNORE INTO conversations(id,title,preview,last_message_at,chat_type,is_unread,avatar_members_json,has_custom_avatar,avatar_photo_ref)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                params![
                    conversation.id,
                    conversation.title,
                    conversation.preview,
                    conversation.last_message_at,
                    conversation.chat_type,
                    conversation.is_unread.map(i64::from),
                    serde_json::to_string(&conversation.avatar_members).unwrap_or_else(|_| "[]".into()),
                    i64::from(conversation.has_custom_avatar),
                    conversation.avatar_photo_ref,
                ],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn save_channel_conversations(
        &self,
        conversations: Vec<Conversation>,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            for conversation in conversations {
                transaction.execute(
                    "INSERT INTO conversations(id,title,search_title,preview,search_preview,last_message_at,chat_type)
                     VALUES(?1,?2,?3,'','',NULL,'channel')
                     ON CONFLICT(id) DO UPDATE SET title=excluded.title,search_title=excluded.search_title,chat_type='channel'",
                    params![conversation.id, conversation.title, normalize_search_text(&conversation.title)],
                )?;
            }
            transaction.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn save_graph_messages(&self, messages: Vec<Message>) -> Result<(), AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            for message in messages {
                ensure_conversation_parent(&transaction, &message.chat_id)?;
                insert_graph_message(&transaction, &message)?;
            }
            transaction.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn save_chat_message_page(
        &self,
        chat_id: String,
        messages: Vec<Message>,
        next_link: Option<String>,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            ensure_conversation_parent(&transaction, &chat_id)?;
            for mut message in messages {
                // The requested conversation owns the page. Keep the foreign key
                // aligned with that key even if a provider omits its conversation ID.
                message.chat_id.clone_from(&chat_id);
                insert_graph_message(&transaction, &message)?;
            }
            transaction.execute(
                "INSERT INTO conversation_sync(chat_id,older_next_link,last_sync_at,older_pagination_initialized)
                 VALUES(?1,?2,?3,1)
                 ON CONFLICT(chat_id) DO UPDATE SET older_next_link=excluded.older_next_link,
                 last_sync_at=excluded.last_sync_at,older_pagination_initialized=1",
                params![chat_id, next_link, chrono::Utc::now().to_rfc3339()],
            )?;
            transaction.commit()?;
            Ok(())
        }).await
    }

    pub async fn save_older_chat_message_page(
        &self,
        chat_id: String,
        messages: Vec<Message>,
        next_link: Option<String>,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            ensure_conversation_parent(&transaction, &chat_id)?;
            for mut message in messages {
                message.chat_id.clone_from(&chat_id);
                insert_graph_message(&transaction, &message)?;
            }
            transaction.execute(
                "INSERT INTO conversation_sync(chat_id,older_next_link,older_pagination_initialized)
                 VALUES(?1,?2,1)
                 ON CONFLICT(chat_id) DO UPDATE SET
                    older_next_link=excluded.older_next_link,
                    older_pagination_initialized=1",
                params![chat_id, next_link],
            )?;
            transaction.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn save_channel_replies(
        &self,
        channel_history_id: String,
        parent_message_id: String,
        replies: Vec<ChannelReply>,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            ensure_channel_thread_parent(&transaction, &channel_history_id, &parent_message_id)?;
            for reply in replies {
                let reactions_json =
                    serde_json::to_string(&reply.reactions).unwrap_or_else(|_| "[]".to_string());
                transaction.execute(
                    "INSERT INTO channel_replies(channel_history_id,parent_message_id,id,sender_id,sender_name,body,created_at,is_mine,delivery_state,reactions_json,is_important,is_urgent,content_json)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
                     ON CONFLICT(channel_history_id,parent_message_id,id) DO UPDATE SET
                     sender_id=excluded.sender_id,sender_name=excluded.sender_name,body=excluded.body,
                     created_at=excluded.created_at,is_mine=excluded.is_mine,delivery_state=excluded.delivery_state,
                     reactions_json=excluded.reactions_json,is_important=excluded.is_important,is_urgent=excluded.is_urgent,content_json=excluded.content_json",
                    params![channel_history_id, parent_message_id, reply.id, reply.sender_id,
                        reply.sender_name, reply.body, reply.created_at, reply.is_mine, reply.delivery_state, reactions_json, reply.is_important, reply.is_urgent, serde_json::to_string(&reply.content).unwrap_or_else(|_| "{}".to_string())],
                )?;
            }
            transaction.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn get_channel_reply(
        &self,
        channel_history_id: String,
        parent_message_id: String,
        reply_id: String,
    ) -> Result<Option<ChannelReply>, AppError> {
        self.run(move |connection| {
            Ok(connection
                .query_row(
                    "SELECT id,sender_id,sender_name,body,created_at,is_mine,delivery_state,reactions_json,is_important,is_urgent,content_json
                     FROM channel_replies
                     WHERE channel_history_id=?1 AND parent_message_id=?2 AND id=?3",
                    params![channel_history_id, parent_message_id, reply_id],
                    |row| map_channel_reply(row, &channel_history_id, &parent_message_id),
                )
                .optional()?)
        })
        .await
    }

    pub async fn latest_channel_replies(
        &self,
        channel_history_id: String,
        parent_message_id: String,
        limit: usize,
    ) -> Result<ChannelReplyPage, AppError> {
        self.run(move |connection| {
            let limit = limit.clamp(1, 100) as i64;
            let mut statement = connection.prepare(
                "SELECT id,sender_id,sender_name,body,created_at,is_mine,delivery_state,reactions_json,is_important,is_urgent,content_json
                 FROM channel_replies WHERE channel_history_id=?1 AND parent_message_id=?2
                 ORDER BY created_at DESC,id DESC LIMIT ?3",
            )?;
            let mut replies = statement
                .query_map(params![channel_history_id, parent_message_id, limit + 1], |row| {
                    map_channel_reply(row, &channel_history_id, &parent_message_id)
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let has_local_older = replies.len() as i64 > limit;
            if has_local_older {
                replies.pop();
            }
            replies.reverse();
            let has_remote_older: bool = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM channel_thread_sync
                 WHERE channel_history_id=?1 AND parent_message_id=?2 AND older_next_link IS NOT NULL)",
                params![channel_history_id, parent_message_id],
                |row| row.get(0),
            )?;
            Ok(ChannelReplyPage {
                items: replies,
                has_more_older: has_local_older || has_remote_older,
            })
        })
        .await
    }

    pub async fn channel_replies_before(
        &self,
        channel_history_id: String,
        parent_message_id: String,
        before_created_at: String,
        before_id: String,
        limit: usize,
    ) -> Result<ChannelReplyPage, AppError> {
        self.run(move |connection| {
            let limit = limit.clamp(1, 100) as i64;
            let mut statement = connection.prepare(
                "SELECT id,sender_id,sender_name,body,created_at,is_mine,delivery_state,reactions_json,is_important,is_urgent,content_json
                 FROM channel_replies WHERE channel_history_id=?1 AND parent_message_id=?2
                 AND (created_at < ?3 OR (created_at = ?3 AND id < ?4))
                 ORDER BY created_at DESC,id DESC LIMIT ?5",
            )?;
            let mut replies = statement
                .query_map(
                    params![channel_history_id, parent_message_id, before_created_at, before_id, limit + 1],
                    |row| map_channel_reply(row, &channel_history_id, &parent_message_id),
                )?
                .collect::<Result<Vec<_>, _>>()?;
            let has_local_older = replies.len() as i64 > limit;
            if has_local_older {
                replies.pop();
            }
            replies.reverse();
            let has_remote_older: bool = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM channel_thread_sync
                 WHERE channel_history_id=?1 AND parent_message_id=?2 AND older_next_link IS NOT NULL)",
                params![channel_history_id, parent_message_id],
                |row| row.get(0),
            )?;
            Ok(ChannelReplyPage {
                items: replies,
                has_more_older: has_local_older || has_remote_older,
            })
        })
        .await
    }

    pub async fn channel_thread_pagination_initialized(
        &self,
        channel_history_id: String,
        parent_message_id: String,
    ) -> Result<bool, AppError> {
        self.run(move |connection| {
            connection
                .query_row(
                    "SELECT older_pagination_initialized FROM channel_thread_sync
                     WHERE channel_history_id=?1 AND parent_message_id=?2",
                    params![channel_history_id, parent_message_id],
                    |row| row.get(0),
                )
                .optional()
                .map(|initialized| initialized.unwrap_or(false))
                .map_err(AppError::from)
        })
        .await
    }

    pub async fn channel_thread_next_link(
        &self,
        channel_history_id: String,
        parent_message_id: String,
    ) -> Result<Option<String>, AppError> {
        self.run(move |connection| {
            connection
                .query_row(
                    "SELECT older_next_link FROM channel_thread_sync
                     WHERE channel_history_id=?1 AND parent_message_id=?2",
                    params![channel_history_id, parent_message_id],
                    |row| row.get(0),
                )
                .optional()
                .map(Option::flatten)
                .map_err(AppError::from)
        })
        .await
    }

    pub async fn save_channel_thread_next_link(
        &self,
        channel_history_id: String,
        parent_message_id: String,
        next_link: Option<String>,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            ensure_channel_thread_parent(&transaction, &channel_history_id, &parent_message_id)?;
            transaction.execute(
                "INSERT INTO channel_thread_sync(channel_history_id,parent_message_id,older_next_link,older_pagination_initialized)
                 VALUES(?1,?2,?3,1)
                 ON CONFLICT(channel_history_id,parent_message_id) DO UPDATE SET
                 older_next_link=excluded.older_next_link,older_pagination_initialized=1",
                params![channel_history_id, parent_message_id, next_link],
            )?;
            transaction.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn get_message(
        &self,
        chat_id: String,
        id: String,
    ) -> Result<Option<Message>, AppError> {
        self.run(move |connection| {
            Ok(connection
                .query_row(
                    "SELECT id,chat_id,sender_id,sender_name,body,created_at,is_mine,delivery_state,reactions_json,content_json,modified_at,is_important,is_urgent
                 FROM messages WHERE chat_id=?1 AND id=?2",
                    params![chat_id, id],
                    map_message,
                )
                .optional()?)
        })
        .await
    }

    pub async fn messages_by_ids(
        &self,
        chat_id: String,
        ids: Vec<String>,
    ) -> Result<Vec<Message>, AppError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        self.run(move |connection| {
            let placeholders = std::iter::repeat_n("?", ids.len())
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!(
                    "SELECT id,chat_id,sender_id,sender_name,body,created_at,is_mine,delivery_state,reactions_json,content_json,modified_at,is_important,is_urgent
                 FROM messages WHERE chat_id=? AND id IN ({placeholders})"
            );
            let mut values = Vec::with_capacity(ids.len() + 1);
            values.push(Value::Text(chat_id));
            values.extend(ids.into_iter().map(Value::Text));
            let mut statement = connection.prepare(&sql)?;
            let messages = statement
                .query_map(params_from_iter(values), map_message)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(messages)
        })
        .await
    }

    pub async fn apply_message_change(&self, message: Message) -> Result<(), AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            if !insert_graph_message(&transaction, &message)? {
                return Ok(());
            }
            let preview = message_preview_for_chat(&transaction, &message.chat_id, &message)?;
            let search_preview = normalize_search_text(&preview);
            transaction.execute(
                "UPDATE conversations SET preview=?2,search_preview=?5 WHERE id=?1 AND last_message_at=?3
                 AND ?4=(SELECT id FROM messages WHERE chat_id=?1 ORDER BY created_at DESC,id DESC LIMIT 1)",
                params![
                    message.chat_id,
                    preview,
                    message.created_at,
                    message.id,
                    search_preview,
                ],
            )?;
            transaction.commit()?;
            Ok(())
        }).await
    }

    pub async fn latest_messages(
        &self,
        chat_id: String,
        limit: usize,
    ) -> Result<MessagePage, AppError> {
        self.run(move |connection| {
            let limit = limit.clamp(1, 100) as i64;
            let sql = format!(
                "SELECT m.id,m.chat_id,m.sender_id,m.sender_name,m.body,m.created_at,m.is_mine,m.delivery_state,m.reactions_json,m.content_json,m.modified_at,m.is_important,m.is_urgent
                 FROM messages AS m WHERE m.chat_id=?1 AND {CHAT_TIMELINE_EVENT_VISIBILITY_FILTER}
                 ORDER BY m.created_at DESC,m.id DESC LIMIT ?2"
            );
            let mut statement = connection.prepare(&sql)?;
            let mut messages = statement.query_map(params![chat_id, limit + 1], map_message)?
                .collect::<Result<Vec<_>, _>>()?;
            let has_local_older = messages.len() as i64 > limit;
            if has_local_older { messages.pop(); }
            messages.reverse();
            let has_remote_older: bool = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM conversation_sync WHERE chat_id=?1 AND older_next_link IS NOT NULL)",
                [chat_id.as_str()], |row| row.get(0),
            )?;
            Ok(MessagePage { items: messages, has_more_older: has_local_older || has_remote_older })
        }).await
    }

    pub async fn message_count(&self, chat_id: String) -> Result<u64, AppError> {
        self.run(move |connection| {
            let count: i64 = connection.query_row(
                "SELECT COUNT(*) FROM messages WHERE chat_id=?1",
                [chat_id],
                |row| row.get(0),
            )?;
            Ok(count.max(0) as u64)
        })
        .await
    }

    pub async fn search_messages_in_chat(
        &self,
        chat_id: String,
        query: String,
        limit: usize,
        offset: usize,
        filters: ConversationMessageSearchFilters,
    ) -> Result<Vec<ConversationMessageSearchResult>, AppError> {
        self.run(move |connection| {
            let limit = limit.clamp(1, 250) as i64;
            let offset = offset.min(i64::MAX as usize) as i64;
            let normalized_query = normalize_search_text(&query);
            let normalized_sender = filters.sender.as_deref().map(normalize_search_text).unwrap_or_default();
            // Limit and offset follow the sender/date/filter parameters (?3–?7).
            let sql = format!("SELECT m.id, m.chat_id, m.sender_name, substr(m.body, 1, 500), m.created_at, m.is_mine
                 FROM messages AS m
                 WHERE m.chat_id=?1 AND {CHAT_TIMELINE_EVENT_VISIBILITY_FILTER}
                   AND (instr(m.search_body, ?2) > 0 OR instr(m.search_content_json, ?2) > 0)
                   AND (?3='' OR instr(m.search_sender_name, ?3) > 0)
                   AND (?4='' OR m.created_at >= ?4) AND (?5='' OR m.created_at < ?5)
                   AND (?6=0 OR (
                     CASE WHEN json_valid(m.content_json) THEN json_array_length(COALESCE(json_extract(m.content_json,'$.attachments'),'[]')) ELSE 0 END > 0
                     OR EXISTS (
                       SELECT 1 FROM json_each(CASE WHEN json_valid(m.content_json) THEN m.content_json ELSE '{{}}' END, '$.blocks') AS block
                       WHERE json_extract(block.value, '$.kind') = 'image'
                     )
                   ))
                   AND (?7=0 OR CASE WHEN json_valid(m.content_json) THEN json_array_length(COALESCE(json_extract(m.content_json,'$.mentions'),'[]')) ELSE 0 END > 0)
                 ORDER BY m.created_at DESC, m.id DESC LIMIT ?8 OFFSET ?9");
            let mut statement = connection.prepare(&sql)?;
            let rows = statement.query_map(params![chat_id, normalized_query, normalized_sender, filters.after.unwrap_or_default(), filters.before.unwrap_or_default(), filters.attachments_only, filters.mentions_only, limit, offset], |row| {
                let body: String = row.get(3)?;
                Ok(ConversationMessageSearchResult {
                    message_id: row.get(0)?,
                    chat_id: row.get(1)?,
                    sender_name: row.get(2)?,
                    summary: if body.trim().is_empty() { "Conteúdo da mensagem".to_owned() } else { body },
                    created_at: row.get(4)?,
                    is_mine: row.get(5)?,
                })
            })?.collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        }).await
    }

    pub async fn global_search_bootstrap(&self) -> Result<GlobalSearchBootstrap, AppError> {
        self.run(|connection| {
            let account_id = connection.query_row(
                "SELECT value FROM app_metadata WHERE key='current_user_id'",
                (),
                |row| row.get::<_, String>(0),
            ).optional()?;
            let Some(account_id) = account_id.filter(|id| !id.trim().is_empty()) else {
                return Ok(GlobalSearchBootstrap::default());
            };

            let recent_searches = {
                let mut statement = connection.prepare(
                    "SELECT query FROM global_search_history WHERE account_id=?1
                     ORDER BY searched_at DESC LIMIT 6",
                )?;
                statement.query_map([account_id.as_str()], |row| row.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()?
            };
            let recent_conversations = {
                let mut statement = connection.prepare(
                    "SELECT id,title,chat_type,preview,last_message_at FROM conversations
                     WHERE chat_type IN ('oneOnOne','group','meeting')
                     ORDER BY COALESCE(sidebar_activity_at,last_message_at,'') DESC,title COLLATE NOCASE
                     LIMIT 3",
                )?;
                statement.query_map((), |row| Ok(GlobalSearchConversationResult {
                    id: row.get(0)?, title: row.get(1)?, chat_type: row.get(2)?,
                    preview: row.get(3)?, last_message_at: row.get(4)?,
                }))?.collect::<Result<Vec<_>, _>>()?
            };
            let people = {
                let mut statement = connection.prepare(
                    "SELECT user_id, display_name FROM (
                       SELECT trim(json_extract(member.value,'$.userId')) AS user_id,
                              trim(COALESCE(json_extract(member.value,'$.displayName'),'')) AS display_name,
                              max(COALESCE(c.sidebar_activity_at,c.last_message_at,'')) AS recent_at
                       FROM conversations c,
                            json_each(CASE WHEN json_valid(c.avatar_members_json) THEN c.avatar_members_json ELSE '[]' END) member
                       WHERE c.chat_type IN ('oneOnOne','group','meeting')
                         AND trim(COALESCE(json_extract(member.value,'$.userId'),''))<>''
                         AND trim(COALESCE(json_extract(member.value,'$.displayName'),''))<>''
                         AND lower(replace(trim(json_extract(member.value,'$.userId')),'8:orgid:',''))<>
                             lower(replace(?1,'8:orgid:',''))
                       GROUP BY lower(replace(trim(json_extract(member.value,'$.userId')),'8:orgid:',''))
                     ) ORDER BY recent_at DESC LIMIT 7",
                )?;
                statement.query_map([account_id.as_str()], |row| Ok(GlobalSearchPerson {
                    id: row.get(0)?,
                    display_name: row.get(1)?,
                }))?.collect::<Result<Vec<_>, _>>()?
            };
            Ok(GlobalSearchBootstrap { people, recent_searches, recent_conversations })
        }).await
    }

    pub async fn record_global_search(&self, query: String) -> Result<(), AppError> {
        let query = query.trim().to_owned();
        let length = query.chars().count();
        if !(1..=256).contains(&length) || query.chars().any(char::is_control) {
            return Err(AppError::new(
                "search_query_invalid",
                "A pesquisa precisa ter entre 1 e 256 caracteres.",
            ));
        }
        self.run(move |connection| {
            let Some(account_id) = connection.query_row(
                "SELECT value FROM app_metadata WHERE key='current_user_id'",
                (),
                |row| row.get::<_, String>(0),
            ).optional()? else {
                return Ok(());
            };
            let query_key = query.to_lowercase();
            connection.execute(
                "INSERT INTO global_search_history(account_id,query_key,query,searched_at)
                 VALUES(?1,?2,?3,?4)
                 ON CONFLICT(account_id,query_key) DO UPDATE SET query=excluded.query,searched_at=excluded.searched_at",
                params![account_id, query_key, query, chrono::Utc::now().timestamp()],
            )?;
            connection.execute(
                "DELETE FROM global_search_history WHERE account_id=?1 AND query_key NOT IN (
                   SELECT query_key FROM global_search_history WHERE account_id=?1 ORDER BY searched_at DESC LIMIT 20
                 )",
                [account_id.as_str()],
            )?;
            Ok(())
        }).await
    }

    pub async fn remove_global_search_history(&self, query: String) -> Result<(), AppError> {
        let query_key = query.trim().to_lowercase();
        self.run(move |connection| {
            let account_id = connection
                .query_row(
                    "SELECT value FROM app_metadata WHERE key='current_user_id'",
                    (),
                    |row| row.get::<_, String>(0),
                )
                .optional()?;
            let Some(account_id) = account_id.filter(|id| !id.trim().is_empty()) else {
                return Ok(());
            };
            connection.execute(
                "DELETE FROM global_search_history WHERE account_id=?1 AND query_key=?2",
                params![account_id, query_key],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn clear_global_search_history(&self) -> Result<(), AppError> {
        self.run(|connection| {
            if let Some(account_id) = connection
                .query_row(
                    "SELECT value FROM app_metadata WHERE key='current_user_id'",
                    (),
                    |row| row.get::<_, String>(0),
                )
                .optional()?
            {
                connection.execute(
                    "DELETE FROM global_search_history WHERE account_id=?1",
                    [account_id],
                )?;
            }
            Ok(())
        })
        .await
    }

    pub async fn search_global_cached_messages(
        &self,
        query: String,
        category: String,
        offset: usize,
        limit: usize,
        sender: Option<String>,
        after: Option<String>,
        before: Option<String>,
        chat_id: Option<String>,
    ) -> Result<Vec<GlobalSearchMessageResult>, AppError> {
        let query = query.trim().to_owned();
        if query.is_empty() || query.chars().count() > 256 || query.chars().any(char::is_control) {
            return Err(AppError::new(
                "search_query_invalid",
                "A pesquisa está vazia ou contém caracteres inválidos.",
            ));
        }
        let sender = sender
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        if sender
            .as_ref()
            .is_some_and(|value| value.chars().count() > 100 || value.chars().any(char::is_control))
        {
            return Err(AppError::new(
                "search_filter_invalid",
                "O filtro de remetente é inválido.",
            ));
        }
        for boundary in [after.as_deref(), before.as_deref()].into_iter().flatten() {
            if boundary.chars().count() > 40 || boundary.chars().any(char::is_control) {
                return Err(AppError::new(
                    "search_filter_invalid",
                    "O filtro de data é inválido.",
                ));
            }
            chrono::DateTime::parse_from_rfc3339(boundary).map_err(|_| {
                AppError::new("search_filter_invalid", "O filtro de data é inválido.")
            })?;
        }
        let chat_id = chat_id
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        if chat_id
            .as_ref()
            .is_some_and(|value| value.chars().count() > 512 || value.chars().any(char::is_control))
        {
            return Err(AppError::new(
                "search_filter_invalid",
                "O filtro de conversa é inválido.",
            ));
        }
        let Some(fts_query) = global_fts_query(&query) else {
            return Ok(Vec::new());
        };
        let normalized_sender = sender.as_deref().map(normalize_search_text);
        let filter = match category.as_str() {
            "files" => {
                "(CASE WHEN json_valid(m.content_json) THEN json_array_length(COALESCE(json_extract(m.content_json,'$.attachments'),'[]')) ELSE 0 END > 0 OR EXISTS(SELECT 1 FROM json_each(CASE WHEN json_valid(m.content_json) THEN m.content_json ELSE '{}' END,'$.blocks') b WHERE json_extract(b.value,'$.kind')='image' AND COALESCE(json_extract(b.value,'$.inlineEmoji'),0)<>1))"
            }
            "images" => {
                "(EXISTS(SELECT 1 FROM json_each(CASE WHEN json_valid(m.content_json) THEN m.content_json ELSE '{}' END,'$.blocks') b WHERE json_extract(b.value,'$.kind')='image' AND COALESCE(json_extract(b.value,'$.inlineEmoji'),0)<>1) OR EXISTS(SELECT 1 FROM json_each(CASE WHEN json_valid(m.content_json) THEN m.content_json ELSE '{}' END,'$.attachments') a WHERE lower(COALESCE(json_extract(a.value,'$.contentType'),json_extract(a.value,'$.mimeType'),'')) LIKE 'image/%'))"
            }
            "messages" | "all" => "1=1",
            _ => {
                return Err(AppError::new(
                    "search_category_invalid",
                    "A categoria de pesquisa não é válida.",
                ));
            }
        };
        self.run(move |connection| {
            let has_account: bool = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM app_metadata WHERE key='current_user_id' AND trim(value)<>'')",
                (),
                |row| row.get(0),
            )?;
            if !has_account { return Ok(Vec::new()); }
            let limit = limit.clamp(1, 50) as i64;
            let offset = offset.min(10_000) as i64;
            let sql = format!(
                "SELECT m.id,m.chat_id,c.title,c.chat_type,substr(m.body,1,500),m.sender_name,m.created_at,m.is_mine,
                        (CASE WHEN json_valid(m.content_json) THEN json_array_length(COALESCE(json_extract(m.content_json,'$.attachments'),'[]')) ELSE 0 END > 0 OR EXISTS(SELECT 1 FROM json_each(CASE WHEN json_valid(m.content_json) THEN m.content_json ELSE '{{}}' END,'$.blocks') b WHERE json_extract(b.value,'$.kind')='image' AND COALESCE(json_extract(b.value,'$.inlineEmoji'),0)<>1)),
                        (EXISTS(SELECT 1 FROM json_each(CASE WHEN json_valid(m.content_json) THEN m.content_json ELSE '{{}}' END,'$.blocks') b WHERE json_extract(b.value,'$.kind')='image' AND COALESCE(json_extract(b.value,'$.inlineEmoji'),0)<>1) OR EXISTS(SELECT 1 FROM json_each(CASE WHEN json_valid(m.content_json) THEN m.content_json ELSE '{{}}' END,'$.attachments') a WHERE lower(COALESCE(json_extract(a.value,'$.contentType'),json_extract(a.value,'$.mimeType'),'')) LIKE 'image/%'))
                 FROM messages m
                 JOIN conversations c ON c.id=m.chat_id
                 WHERE fts_match(m.search_sender_name,m.search_body,m.search_content_json,?1) AND {filter}
                   AND m.delivery_state='sent' AND {CHAT_TIMELINE_EVENT_VISIBILITY_FILTER}
                   AND (?4 IS NULL OR instr(m.search_sender_name,?4)>0)
                   AND (?5 IS NULL OR m.created_at>=?5)
                   AND (?6 IS NULL OR m.created_at<?6)
                   AND (?7 IS NULL OR m.chat_id=?7)
                 ORDER BY fts_score(m.search_sender_name,m.search_body,m.search_content_json,?1) DESC,m.created_at DESC,m.id DESC LIMIT ?2 OFFSET ?3"
            );
            let mut statement = connection.prepare(&sql)?;
            statement.query_map(params![fts_query, limit, offset, normalized_sender, after, before, chat_id], |row| {
                let mut summary: String = row.get(4)?;
                if summary.trim().is_empty() { summary = "Conteúdo da mensagem".into(); }
                Ok(GlobalSearchMessageResult {
                    message_id: row.get(0)?, chat_id: row.get(1)?, chat_title: row.get(2)?, chat_type: row.get(3)?,
                    summary, sender_name: row.get(5)?, created_at: row.get(6)?, is_mine: row.get(7)?,
                    has_files: row.get(8)?, has_images: row.get(9)?,
                })
            })?.collect::<Result<Vec<_>, _>>().map_err(AppError::from)
        }).await
    }

    pub async fn search_global_cached_conversations(
        &self,
        query: String,
        category: String,
        limit: usize,
    ) -> Result<Vec<GlobalSearchConversationResult>, AppError> {
        let query = query.trim().to_owned();
        if query.is_empty() || query.chars().count() > 256 || query.chars().any(char::is_control) {
            return Err(AppError::new(
                "search_query_invalid",
                "A pesquisa está vazia ou contém caracteres inválidos.",
            ));
        }
        let filter = match category.as_str() {
            "all" | "chats" => "c.chat_type IN ('oneOnOne','group')",
            "groups" => "c.chat_type='group'",
            "channels" => "c.chat_type='channel'",
            "meetings" => "c.chat_type='meeting'",
            _ => {
                return Err(AppError::new(
                    "search_category_invalid",
                    "A categoria de pesquisa não é válida.",
                ));
            }
        };
        let normalized_query = normalize_search_text(&query);
        self.run(move |connection| {
            let has_account: bool = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM app_metadata WHERE key='current_user_id' AND trim(value)<>'')",
                (),
                |row| row.get(0),
            )?;
            if !has_account { return Ok(Vec::new()); }
            let limit = limit.clamp(1, 50) as i64;
            let sql = format!(
                "SELECT id,title,chat_type,preview,last_message_at FROM conversations c
                 WHERE {filter} AND (instr(c.search_title,?1)>0 OR instr(c.search_preview,?1)>0)
                 ORDER BY COALESCE(c.sidebar_activity_at,c.last_message_at,'') DESC,c.title COLLATE NOCASE LIMIT ?2"
            );
            let mut statement = connection.prepare(&sql)?;
            statement.query_map(params![normalized_query, limit], |row| Ok(GlobalSearchConversationResult {
                id: row.get(0)?, title: row.get(1)?, chat_type: row.get(2)?, preview: row.get(3)?, last_message_at: row.get(4)?,
            }))?.collect::<Result<Vec<_>, _>>().map_err(AppError::from)
        }).await
    }

    pub async fn search_global_cached_calendar(
        &self,
        query: String,
        limit: usize,
    ) -> Result<Vec<GlobalSearchCalendarResult>, AppError> {
        let query = query.trim().to_owned();
        if query.is_empty() || query.chars().count() > 256 || query.chars().any(char::is_control) {
            return Err(AppError::new(
                "search_query_invalid",
                "A pesquisa está vazia ou contém caracteres inválidos.",
            ));
        }
        let normalized_query = normalize_search_text(&query);
        self.run(move |connection| {
            let Some(account_id) = connection
                .query_row(
                    "SELECT value FROM app_metadata WHERE key='current_user_id'",
                    (),
                    |row| row.get::<_, String>(0),
                )
                .optional()?
            else {
                return Ok(Vec::new());
            };
            let mut statement = connection.prepare(
                "SELECT entry.event_id,entry.title,entry.starts_at,entry.ends_at,entry.location,
                     COALESCE((
                         SELECT json_extract(event.value,'$.allDay')
                         FROM calendar_range_cache AS cache,
                              json_each(CASE WHEN json_valid(cache.data_json) THEN cache.data_json ELSE '{}' END,'$.events') AS event
                         WHERE cache.account_id=?1 AND cache.starts_at=entry.range_start
                           AND cache.ends_at=entry.range_end AND json_extract(event.value,'$.id')=entry.event_id
                         LIMIT 1
                     ),0)
                 FROM (
                     SELECT event_id,title,starts_at,ends_at,location,range_start,range_end
                     FROM calendar_search_entries WHERE account_id=?1 AND instr(search_text,?2)>0
                     GROUP BY event_id,title,starts_at,ends_at,location
                     ORDER BY starts_at DESC LIMIT ?3
                 ) AS entry
                 ORDER BY entry.starts_at DESC",
            )?;
            statement
                .query_map(
                    params![account_id, normalized_query, limit.clamp(1, 50) as i64],
                    |row| {
                        Ok(GlobalSearchCalendarResult {
                            id: row.get(0)?,
                            title: row.get(1)?,
                            starts_at: row.get(2)?,
                            ends_at: row.get(3)?,
                            location: row.get(4)?,
                            all_day: row.get::<_, i64>(5)? != 0,
                        })
                    },
                )?
                .collect::<Result<Vec<_>, _>>()
                .map_err(AppError::from)
        })
        .await
    }

    pub async fn oldest_message_cursor(
        &self,
        chat_id: String,
    ) -> Result<Option<MessageWindowCursor>, AppError> {
        self.run(move |connection| {
            connection.query_row(
                "SELECT id, created_at FROM messages WHERE chat_id=?1 ORDER BY created_at ASC, id ASC LIMIT 1",
                [chat_id.as_str()],
                |row| Ok(MessageWindowCursor { id: row.get(0)?, created_at: row.get(1)? }),
            ).optional().map_err(AppError::from)
        }).await
    }

    pub async fn messages_before(
        &self,
        chat_id: String,
        before_created_at: String,
        before_id: String,
        limit: usize,
    ) -> Result<MessagePage, AppError> {
        self.run(move |connection| {
            let limit = limit.clamp(1, 100) as i64;
            let sql = format!(
                "SELECT m.id,m.chat_id,m.sender_id,m.sender_name,m.body,m.created_at,m.is_mine,m.delivery_state,m.reactions_json,m.content_json,m.modified_at,m.is_important,m.is_urgent
                 FROM messages AS m WHERE m.chat_id=?1 AND {CHAT_TIMELINE_EVENT_VISIBILITY_FILTER}
                   AND (m.created_at < ?2 OR (m.created_at = ?2 AND m.id < ?3))
                 ORDER BY m.created_at DESC,m.id DESC LIMIT ?4"
            );
            let mut statement = connection.prepare(&sql)?;
            let mut messages = statement.query_map(params![chat_id, before_created_at, before_id, limit + 1], map_message)?
                .collect::<Result<Vec<_>, _>>()?;
            let has_local_older = messages.len() as i64 > limit;
            if has_local_older { messages.pop(); }
            messages.reverse();
            let has_remote_older: bool = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM conversation_sync WHERE chat_id=?1 AND older_next_link IS NOT NULL)",
                [chat_id.as_str()], |row| row.get(0),
            )?;
            Ok(MessagePage { items: messages, has_more_older: has_local_older || has_remote_older })
        }).await
    }

    pub async fn messages_after(
        &self,
        chat_id: String,
        after_created_at: String,
        after_id: String,
        limit: usize,
    ) -> Result<(Vec<Message>, bool), AppError> {
        self.run(move |connection| {
            let limit = limit.clamp(1, 100) as i64;
            let sql = format!(
                "SELECT m.id,m.chat_id,m.sender_id,m.sender_name,m.body,m.created_at,m.is_mine,m.delivery_state,m.reactions_json,m.content_json,m.modified_at,m.is_important,m.is_urgent
                 FROM messages AS m WHERE m.chat_id=?1 AND {CHAT_TIMELINE_EVENT_VISIBILITY_FILTER}
                   AND (m.created_at > ?2 OR (m.created_at = ?2 AND m.id > ?3))
                 ORDER BY m.created_at,m.id LIMIT ?4"
            );
            let mut statement = connection.prepare(&sql)?;
            let mut messages = statement
                .query_map(params![chat_id, after_created_at, after_id, limit + 1], map_message)?
                .collect::<Result<Vec<_>, _>>()?;
            let has_more_newer = messages.len() as i64 > limit;
            if has_more_newer { messages.pop(); }
            Ok((messages, has_more_newer))
        }).await
    }

    pub async fn get_older_next_link(&self, chat_id: String) -> Result<Option<String>, AppError> {
        self.run(move |connection| {
            connection
                .query_row(
                    "SELECT older_next_link FROM conversation_sync WHERE chat_id=?1",
                    [chat_id.as_str()],
                    |row| row.get(0),
                )
                .optional()
                .map(Option::flatten)
                .map_err(AppError::from)
        })
        .await
    }

    pub async fn older_pagination_initialized(&self, chat_id: String) -> Result<bool, AppError> {
        self.run(move |connection| {
            connection
                .query_row(
                    "SELECT older_pagination_initialized FROM conversation_sync WHERE chat_id=?1",
                    [chat_id.as_str()],
                    |row| row.get(0),
                )
                .optional()
                .map(|initialized| initialized.unwrap_or(false))
                .map_err(AppError::from)
        })
        .await
    }

    pub async fn save_older_next_link(
        &self,
        chat_id: String,
        next_link: Option<String>,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            ensure_conversation_parent(&transaction, &chat_id)?;
            transaction.execute(
                "INSERT INTO conversation_sync(chat_id,older_next_link,last_sync_at,older_pagination_initialized)
                 VALUES(?1,?2,?3,1)
                 ON CONFLICT(chat_id) DO UPDATE SET older_next_link=excluded.older_next_link,
                 last_sync_at=excluded.last_sync_at,older_pagination_initialized=1",
                params![chat_id, next_link, chrono::Utc::now().to_rfc3339()],
            )?;
            transaction.commit()?;
            Ok(())
        }).await
    }

    pub async fn save_current_user_id(&self, id: String) -> Result<(), AppError> {
        self.run(move |connection| {
            connection.execute(
                "INSERT INTO app_metadata(key,value) VALUES('current_user_id',?1)
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [id.as_str()],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn current_user_id(&self) -> Result<Option<String>, AppError> {
        self.run(|connection| {
            connection
                .query_row(
                    "SELECT value FROM app_metadata WHERE key='current_user_id'",
                    (),
                    |row| row.get(0),
                )
                .optional()
                .map_err(AppError::from)
        })
        .await
    }

    pub async fn save_current_user_profile(
        &self,
        profile: CurrentUserProfile,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            let value = serde_json::to_string(&profile)
                .map_err(|error| AppError::new("current_user_profile_encode", error.to_string()))?;
            connection.execute(
                "INSERT INTO app_metadata(key,value) VALUES('current_user_profile',?1)
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [value.as_str()],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn cached_current_user_profile(
        &self,
    ) -> Result<Option<CurrentUserProfile>, AppError> {
        self.run(|connection| {
            let current_user_id = connection
                .query_row(
                    "SELECT value FROM app_metadata WHERE key='current_user_id'",
                    (),
                    |row| row.get::<_, String>(0),
                )
                .optional()?;
            let value = connection
                .query_row(
                    "SELECT value FROM app_metadata WHERE key='current_user_profile'",
                    (),
                    |row| row.get::<_, String>(0),
                )
                .optional()?;
            let profile = value
                .map(|value| {
                    serde_json::from_str(&value).map_err(|error| {
                        AppError::new("current_user_profile_cache_invalid", error.to_string())
                    })
                })
                .transpose()?;
            if profile.is_some() {
                return Ok(profile);
            }
            let Some(id) = current_user_id else {
                return Ok(None);
            };
            // Existing databases can contain the account ID and its sent
            // messages without the newer full profile snapshot. Reuse the
            // verified sender label for the self chat and profile menu while
            // network identity fields are being restored.
            let display_name = connection
                .query_row(
                    "SELECT sender_name FROM messages
                     WHERE is_mine=1 AND trim(sender_name) != ''
                     ORDER BY created_at DESC LIMIT 1",
                    (),
                    |row| row.get::<_, String>(0),
                )
                .optional()?;
            Ok(display_name.map(|display_name| CurrentUserProfile {
                id,
                display_name: Some(display_name),
                mail: None,
                user_principal_name: None,
            }))
        })
        .await
    }

    pub async fn set_last_selected_chat_id(&self, chat_id: String) -> Result<(), AppError> {
        self.run(move |connection| {
            connection.execute(
                "INSERT INTO app_metadata(key,value) VALUES('last_selected_chat_id',?1)
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [chat_id.as_str()],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn last_selected_chat_id(&self) -> Result<Option<String>, AppError> {
        self.run(|connection| {
            connection
                .query_row(
                    "SELECT value FROM app_metadata WHERE key='last_selected_chat_id'",
                    (),
                    |row| row.get(0),
                )
                .optional()
                .map_err(AppError::from)
        })
        .await
    }

    pub async fn cached_profile_photos(
        &self,
        user_ids: Vec<String>,
    ) -> Result<std::collections::HashMap<String, Option<String>>, AppError> {
        self.run(move |connection| {
            let mut photos = std::collections::HashMap::with_capacity(user_ids.len());
            let mut statement = connection.prepare_cached(
                "SELECT data_url FROM profile_photos WHERE user_id=?1
                     AND (data_url IS NOT NULL OR updated_at >= unixepoch()-600)",
            )?;
            for user_id in user_ids {
                if let Some(photo) = statement
                    .query_row([user_id.as_str()], |row| row.get::<_, Option<String>>(0))
                    .optional()?
                {
                    photos.insert(user_id, photo);
                }
            }
            Ok(photos)
        })
        .await
    }

    pub async fn save_profile_photos(
        &self,
        photos: std::collections::HashMap<String, Option<String>>,
    ) -> Result<(), AppError> {
        self.write_profile_photos(None, photos).await
    }

    pub(crate) async fn save_account_profile_photos(
        &self,
        account_id: String,
        photos: std::collections::HashMap<String, Option<String>>,
    ) -> Result<(), AppError> {
        self.write_profile_photos(Some(account_id), photos).await
    }

    async fn write_profile_photos(
        &self,
        account_id: Option<String>,
        photos: std::collections::HashMap<String, Option<String>>,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            if let Some(account) = account_id {
                let matches: bool = transaction.query_row(
                    "SELECT EXISTS(SELECT 1 FROM app_metadata WHERE key='current_user_id' AND value=?1)",
                    [account], |row| row.get(0),
                )?;
                if !matches { return Ok(()); }
            }
            let now = chrono::Utc::now().timestamp();
            for (user_id, data_url) in photos {
                transaction.execute(
                    "INSERT INTO profile_photos(user_id,data_url,updated_at) VALUES(?1,?2,?3)
                     ON CONFLICT(user_id) DO UPDATE SET data_url=excluded.data_url,updated_at=excluded.updated_at",
                    params![user_id.to_ascii_lowercase(), data_url, now],
                )?;
            }
            transaction.commit()?;
            Ok(())
        }).await
    }

    pub async fn insert_pending_message(&self, message: Message) -> Result<(), AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            ensure_conversation_parent(&transaction, &message.chat_id)?;
            insert_graph_message(&transaction, &message)?;
            transaction.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn reconcile_sent_message(
        &self,
        local_id: String,
        sent: Message,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            ensure_conversation_parent(&transaction, &sent.chat_id)?;
            transaction.execute(
                "DELETE FROM messages WHERE chat_id=?1 AND id=?2",
                params![sent.chat_id, local_id],
            )?;
            insert_graph_message(&transaction, &sent)?;
            advance_sidebar_activity(&transaction, &sent.chat_id, std::slice::from_ref(&sent))?;
            transaction.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn mark_message_failed(&self, chat_id: String, id: String) -> Result<(), AppError> {
        self.run(move |connection| {
            connection.execute(
                "UPDATE messages SET delivery_state='failed' WHERE chat_id=?1 AND id=?2",
                params![chat_id, id],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn update_conversation_preview(
        &self,
        chat_id: String,
        preview: String,
        created_at: String,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            let effective_preview = connection
                .query_row(
                    "SELECT id,chat_id,sender_id,sender_name,body,created_at,is_mine,delivery_state,reactions_json,content_json,modified_at,is_important,is_urgent
                     FROM messages WHERE chat_id=?1 AND created_at=?2 ORDER BY id DESC LIMIT 1",
                    params![chat_id, created_at],
                    map_message,
                )
                .optional()?
                .map(|message| message_preview_for_chat(connection, &chat_id, &message))
                .transpose()?
                .unwrap_or(preview);
            connection.execute(
                "UPDATE conversations SET preview=?2,search_preview=?4,last_message_at=?3
                 WHERE id=?1 AND (last_message_at IS NULL OR ?3 >= last_message_at OR (last_message_at=?3 AND trim(preview)=''))",
                params![chat_id, effective_preview, created_at, normalize_search_text(&effective_preview)],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn mark_conversation_read(&self, chat_id: String) -> Result<(), AppError> {
        self.run(move |connection| {
            connection.execute(
                "UPDATE conversations SET is_unread=0,is_unread_override=0 WHERE id=?1",
                params![chat_id],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn mark_conversation_unread(&self, chat_id: String) -> Result<(), AppError> {
        self.run(move |connection| {
            connection.execute(
                "UPDATE conversations SET is_unread=1,is_unread_override=1 WHERE id=?1",
                params![chat_id],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn claim_notification_event(&self, event_key: String) -> Result<bool, AppError> {
        if event_key.is_empty() || event_key.len() > 1100 || event_key.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "notification_event_invalid",
                "O evento de notificação é inválido.",
            ));
        }
        self.run(move |connection| {
            let now = chrono::Utc::now().timestamp_millis();
            let inserted = connection.execute(
                "INSERT OR IGNORE INTO notification_receipts(event_key, claimed_at) VALUES(?1, ?2)",
                params![event_key, now],
            )?;
            connection.execute(
                "DELETE FROM notification_receipts WHERE event_key IN (
                    SELECT event_key FROM notification_receipts ORDER BY claimed_at DESC LIMIT -1 OFFSET 2000
                )",
                (),
            )?;
            Ok(inserted == 1)
        }).await
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        message::{MessageReaction, ReactionPerson},
        message_content::{ImageSource, MessageBlock, MessageContent},
        user::CurrentUserProfile,
    };

    fn temp_db() -> (Database, std::path::PathBuf) {
        let path = std::env::temp_dir().join(format!(
            "superior-teams-message-{}.turso",
            uuid::Uuid::new_v4()
        ));
        (
            Database::open(&path).expect("create temp Turso database"),
            path,
        )
    }

    #[tokio::test]
    async fn fresh_database_records_supported_schema_version() {
        let (database, _path) = temp_db();
        let schema_version = database
            .run(|connection| {
                Ok(connection.query_row("PRAGMA user_version", (), |row| row.get::<_, i64>(0))?)
            })
            .await
            .unwrap();

        assert_eq!(schema_version, LOCAL_SCHEMA_VERSION);
    }

    fn conversation() -> Conversation {
        Conversation {
            id: "chat-test".into(),
            title: "Teste".into(),
            preview: String::new(),
            last_message_at: None,
            effective_activity_at: None,
            catalog_order: None,
            is_active_meeting: None,
            chat_type: "group".into(),
            is_unread: None,
            avatar_members: vec![],
            has_custom_avatar: false,
            avatar_photo_ref: None,
            activity_moves_chat: None,
        }
    }

    fn message(id: &str) -> Message {
        Message {
            id: id.into(),
            chat_id: "chat-test".into(),
            sender_id: Some("user-1".into()),
            sender_name: "Ana".into(),
            body: "antes depois".into(),
            created_at: "2026-11-18T12:00:00Z".into(),
            is_mine: false,
            delivery_state: "sent".into(),
            is_important: false,
            is_urgent: false,
            reactions: vec![MessageReaction {
                reaction_type: "👍".into(),
                count: 1,
                is_mine: false,
                custom_content_id: None,
                display_name: None,
                people: vec![ReactionPerson {
                    id: "user-2".into(),
                    display_name: Some("Bia".into()),
                    reacted_at: Some("2026-11-18T12:01:00Z".into()),
                }],
            }],
            content: MessageContent {
                blocks: vec![
                    MessageBlock::Text {
                        text: "antes".into(),
                    },
                    MessageBlock::Code {
                        language: "rust".into(),
                        code: "\tfn main() {}\n".into(),
                    },
                    MessageBlock::Image {
                        source: ImageSource::Hosted { id: "hc-1".into() },
                        alt: "diagrama".into(),
                        width: Some(1200),
                        height: Some(800),
                        inline_emoji: false,
                    },
                    MessageBlock::Text {
                        text: "depois".into(),
                    },
                ],
                attachments: vec![],
                mentions: vec![],
                meeting_event: None,
            },
            modified_at: Some("2026-11-18T12:02:00Z".into()),
        }
    }

    #[tokio::test]
    async fn global_search_uses_persistent_fts_and_removes_stale_terms() {
        let (database, path) = temp_db();
        database
            .save_current_user_id("user-1".into())
            .await
            .unwrap();
        database
            .save_conversations(vec![conversation()])
            .await
            .unwrap();
        database
            .save_channel_conversations(vec![Conversation {
                id: "channel:team-1:channel-1".into(),
                title: "Geral".into(),
                preview: String::new(),
                last_message_at: None,
                effective_activity_at: None,
                catalog_order: None,
                is_active_meeting: None,
                chat_type: "channel".into(),
                is_unread: None,
                avatar_members: vec![],
                has_custom_avatar: false,
                avatar_photo_ref: None,
                activity_moves_chat: None,
            }])
            .await
            .unwrap();
        let mut item = message("global-search-message");
        item.sender_name = "Ação da Ana".into();
        item.body = "Reunião sobre orçamento".into();
        database
            .save_graph_messages(vec![item.clone()])
            .await
            .unwrap();
        let mut channel_message = message("channel-search-message");
        channel_message.chat_id = "channel:team-1:channel-1".into();
        channel_message.body = "canal de pagamentos".into();
        database
            .save_graph_messages(vec![channel_message])
            .await
            .unwrap();

        let initial = database
            .search_global_cached_messages(
                "orcamento".into(),
                "all".into(),
                0,
                10,
                None,
                None,
                None,
                None,
            )
            .await
            .unwrap();
        assert_eq!(
            initial.len(),
            1,
            "diacritics are ignored by the persistent FTS index"
        );
        assert_eq!(initial[0].sender_name, "Ação da Ana");
        let image_results = database
            .search_global_cached_messages(
                "orcamento".into(),
                "images".into(),
                0,
                10,
                None,
                None,
                None,
                None,
            )
            .await
            .unwrap();
        assert_eq!(
            image_results.len(),
            1,
            "ordinary image blocks are searchable in the image scope"
        );

        let by_sender = database
            .search_global_cached_messages(
                "ana".into(),
                "all".into(),
                0,
                10,
                None,
                None,
                None,
                None,
            )
            .await
            .unwrap();
        assert_eq!(
            by_sender.len(),
            2,
            "sender names are searchable across chats and channels too"
        );

        let by_filter = database
            .search_global_cached_messages(
                "orcamento".into(),
                "messages".into(),
                0,
                10,
                Some("ana".into()),
                Some("2026-11-18T12:00:00Z".into()),
                Some("2026-11-19T00:00:00Z".into()),
                None,
            )
            .await
            .unwrap();
        assert_eq!(
            by_filter.len(),
            1,
            "sender and inclusive local-date filters narrow indexed results"
        );
        let outside_date = database
            .search_global_cached_messages(
                "orcamento".into(),
                "messages".into(),
                0,
                10,
                None,
                None,
                Some("2026-11-18T12:00:00Z".into()),
                None,
            )
            .await
            .unwrap();
        assert!(
            outside_date.is_empty(),
            "the exclusive upper bound excludes later instants"
        );

        assert_eq!(
            database
                .search_global_cached_conversations("Teste".into(), "groups".into(), 10)
                .await
                .unwrap()
                .len(),
            1
        );
        assert!(
            database
                .search_global_cached_conversations("Teste".into(), "channels".into(), 10)
                .await
                .unwrap()
                .is_empty()
        );
        let channels = database
            .search_global_cached_conversations("geral".into(), "channels".into(), 10)
            .await
            .unwrap();
        assert_eq!(
            channels.len(),
            1,
            "cached channel names are available in the channel scope"
        );
        let channel_messages = database
            .search_global_cached_messages(
                "pagamentos".into(),
                "messages".into(),
                0,
                10,
                None,
                None,
                None,
                None,
            )
            .await
            .unwrap();
        assert_eq!(
            channel_messages[0].chat_type, "channel",
            "indexed channel messages retain their navigation identity"
        );

        let mut custom_emoji = message("inline-custom-emoji");
        custom_emoji.body = "adesivo colorido".into();
        custom_emoji.content.attachments.clear();
        custom_emoji.content.blocks = vec![MessageBlock::Image {
            source: ImageSource::Unavailable,
            alt: "custom emoji".into(),
            width: None,
            height: None,
            inline_emoji: true,
        }];
        database
            .save_graph_messages(vec![custom_emoji])
            .await
            .unwrap();
        let emoji_in_images = database
            .search_global_cached_messages(
                "adesivo".into(),
                "images".into(),
                0,
                10,
                None,
                None,
                None,
                None,
            )
            .await
            .unwrap();
        assert!(
            emoji_in_images.is_empty(),
            "custom inline emoji must not be classified as a user image"
        );

        item.body = "Consulta nova".into();
        database.save_graph_messages(vec![item]).await.unwrap();
        let stale = database
            .search_global_cached_messages(
                "orcamento".into(),
                "all".into(),
                0,
                10,
                None,
                None,
                None,
                None,
            )
            .await
            .unwrap();
        assert!(
            stale.is_empty(),
            "updated messages must not keep stale indexed terms"
        );

        let plan = database
            .run(|connection| {
                connection
                    .query_row(
                        "EXPLAIN QUERY PLAN SELECT rowid FROM messages WHERE fts_match(search_sender_name,search_body,search_content_json,'consulta*')",
                        (),
                        |row| row.get::<_, String>(3),
                    )
                    .map_err(AppError::from)
            })
            .await
            .unwrap();
        assert!(
            plan.to_ascii_lowercase().contains("fts"),
            "expected native FTS index use, got: {plan}"
        );

        database
            .record_global_search("orçamento".into())
            .await
            .unwrap();
        drop(database);
        let reopened = Database::open(&path).unwrap();
        reopened
            .save_current_user_id("user-1".into())
            .await
            .unwrap();
        assert_eq!(
            reopened
                .global_search_bootstrap()
                .await
                .unwrap()
                .recent_searches,
            vec!["orçamento"]
        );
        reopened
            .remove_global_search_history("ORÇAMENTO".into())
            .await
            .unwrap();
        assert!(
            reopened
                .global_search_bootstrap()
                .await
                .unwrap()
                .recent_searches
                .is_empty()
        );
        reopened
            .record_global_search("mensagem 1".into())
            .await
            .unwrap();
        reopened
            .record_global_search("mensagem 2".into())
            .await
            .unwrap();
        reopened.clear_global_search_history().await.unwrap();
        assert!(
            reopened
                .global_search_bootstrap()
                .await
                .unwrap()
                .recent_searches
                .is_empty()
        );
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn repairs_legacy_custom_emoji_and_reuses_one_asset_after_reopening() {
        let (database, path) = temp_db();
        database
            .save_current_user_id("user-1".into())
            .await
            .unwrap();
        let url =
            "https://us-prod.asyncgw.teams.microsoft.com/v1/objects/0-wus-test/views/imgt2_anim";
        let mut legacy = message("emoji-message");
        legacy.body.clear();
        legacy.content.blocks = vec![
            MessageBlock::Image {
                source: ImageSource::Unavailable,
                alt: "sample-emoji".into(),
                width: None,
                height: None,
                inline_emoji: false,
            };
            9
        ];
        let mut fresh = legacy.clone();
        fresh.content.blocks = vec![
            MessageBlock::Image {
                source: ImageSource::Teams { url: url.into() },
                alt: "sample-emoji".into(),
                width: None,
                height: None,
                inline_emoji: true,
            };
            9
        ];

        database.save_graph_messages(vec![legacy]).await.unwrap();
        database.index_message_media(None).await.unwrap();
        let discover = database.next_media_job().await.unwrap().unwrap();
        assert_eq!(discover.reference.kind, "discover");
        assert!(
            database
                .repair_message_media_sources(discover, fresh.clone())
                .await
                .unwrap()
        );
        database.index_message_media(None).await.unwrap();
        let download = database.next_media_job().await.unwrap().unwrap();
        assert_eq!(download.reference.value, url);
        let reference = download.reference.clone();
        let image = include_bytes!("../../../../src/assets/presence/teams-available.png").to_vec();
        database
            .persist_media(download, image.clone(), "image/png")
            .await
            .unwrap();
        assert!(database.next_media_job().await.unwrap().is_none());
        drop(database);

        let offline = Database::open(&path).unwrap();
        let records = offline
            .messages_by_ids(fresh.chat_id, vec![fresh.id])
            .await
            .unwrap();
        assert_eq!(records[0].content, fresh.content);
        assert_eq!(records[0].reactions, fresh.reactions);
        assert_eq!(
            offline.read_message_media(reference, false).await.unwrap(),
            Some(("image/png".into(), image))
        );
    }

    #[tokio::test]
    async fn media_backfill_resumes_and_reuses_verified_bytes_after_reopening() {
        use crate::infrastructure::local::message_media::MediaReference;
        let (database, path) = temp_db();
        database
            .save_current_user_id("user-1".into())
            .await
            .unwrap();
        let source = "https://eu-api.asm.skype.com/v1/objects/test/views/imgo?signature=old";
        let make = |id: &str, chat_id: &str| {
            let mut message = message(id);
            message.chat_id = chat_id.into();
            message.content.blocks = vec![MessageBlock::Image {
                source: ImageSource::Teams { url: source.into() },
                alt: String::new(),
                width: None,
                height: None,
                inline_emoji: false,
            }];
            message
        };
        let reference = |id: &str, chat_id: &str| MediaReference {
            chat_id: chat_id.into(),
            message_id: id.into(),
            kind: "teams".into(),
            value: source.into(),
        };
        let image = include_bytes!("../../../../src/assets/presence/teams-available.png").to_vec();
        database
            .save_graph_messages(vec![
                make("old-message", "chat-test"),
                make("another-message", "unopened-chat"),
            ])
            .await
            .unwrap();
        // Simulate messages written by the release before discovery triggers existed.
        database
            .run(|connection| {
                connection.execute("DELETE FROM media_dirty", ())?;
                Ok(())
            })
            .await
            .unwrap();
        database.index_message_media(None).await.unwrap();
        assert!(
            !database
                .media_storage_stats()
                .await
                .unwrap()
                .backfill_complete
        );
        let first_job = database
            .next_media_job()
            .await
            .unwrap()
            .expect("persistent pending job");
        drop(database);

        let reopened = Database::open(&path).unwrap();
        let resumed = reopened
            .next_media_job()
            .await
            .unwrap()
            .expect("job survives exit");
        assert_eq!(first_job.key, resumed.key);
        let (affected, duplicate) = reopened
            .persist_media(resumed, image.clone(), "image/png")
            .await
            .unwrap();
        assert_eq!(affected.len(), 2);
        assert!(!duplicate);
        assert!(reopened.next_media_job().await.unwrap().is_none());
        reopened.index_message_media(None).await.unwrap();
        assert!(
            reopened
                .media_storage_stats()
                .await
                .unwrap()
                .backfill_complete
        );
        drop(reopened);

        let offline = Database::open(&path).unwrap();
        let mut reads = Vec::new();
        for _ in 0..20 {
            for (id, chat) in [
                ("old-message", "chat-test"),
                ("another-message", "unopened-chat"),
            ] {
                let start = std::time::Instant::now();
                let local = offline
                    .read_message_media(reference(id, chat), false)
                    .await
                    .unwrap()
                    .unwrap();
                reads.push(start.elapsed().as_micros());
                assert_eq!(local, ("image/png".to_owned(), image.clone()));
            }
        }
        reads.sort_unstable();
        eprintln!(
            "media fixture offline alternating 40 reads p95={}us bytes={}",
            reads[37],
            image.len()
        );
        assert_eq!(
            offline.media_storage_stats().await.unwrap().bytes,
            image.len() as u64
        );
        let mut renewed = reference("another-message", "unopened-chat");
        renewed.value = source.replace("=old", "=renewed");
        let mut refreshed = make("another-message", "unopened-chat");
        refreshed.content.blocks[0] = MessageBlock::Image {
            source: ImageSource::Teams {
                url: renewed.value.clone(),
            },
            alt: String::new(),
            width: None,
            height: None,
            inline_emoji: false,
        };
        offline.save_graph_messages(vec![refreshed]).await.unwrap();
        offline.index_message_media(None).await.unwrap();
        assert!(offline.next_media_job().await.unwrap().is_none());
        assert_eq!(
            offline
                .read_message_media(renewed.clone(), false)
                .await
                .unwrap()
                .unwrap()
                .1,
            image
        );
        // Keep length valid so the integrity check, rather than the SQL constraint, detects corruption.
        offline
            .run(|connection| {
                connection.execute("UPDATE media_blobs SET bytes=zeroblob(byte_len)", ())?;
                Ok(())
            })
            .await
            .unwrap();
        assert_eq!(
            offline
                .read_message_media(reference("old-message", "chat-test"), false)
                .await
                .unwrap_err()
                .code,
            "local_media_corrupt",
        );
        let retry = offline
            .next_media_job()
            .await
            .unwrap()
            .expect("corrupt resource is requeued");
        offline
            .persist_media(retry, image, "image/png")
            .await
            .unwrap();
        assert!(
            offline
                .read_message_media(renewed.clone(), true)
                .await
                .unwrap()
                .is_some()
        );
        offline
            .run(|connection| {
                // Force an inconsistent cache in this disposable fixture only.
                connection.execute_batch(
                    "PRAGMA foreign_keys=OFF; DELETE FROM media_blobs; PRAGMA foreign_keys=ON;",
                )?;
                Ok(())
            })
            .await
            .unwrap();
        assert_eq!(
            offline
                .read_message_media(renewed, false)
                .await
                .unwrap_err()
                .code,
            "local_media_corrupt"
        );
        assert!(offline.next_media_job().await.unwrap().is_some());
        offline.clear_account_data().await.unwrap();
        assert!(
            offline
                .read_message_media(reference("old-message", "chat-test"), false)
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(offline.media_storage_stats().await.unwrap().bytes, 0);
        drop(offline);
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn media_index_preserves_and_revokes_a_channel_reply_image() {
        use crate::infrastructure::local::message_media::MediaReference;
        let (database, path) = temp_db();
        database
            .save_current_user_id("user-1".into())
            .await
            .unwrap();
        let root = "channel:team:19:test@thread.tacv2";
        let parent = "root";
        let reply_id = "reply";
        let mut parent_message = message(parent);
        parent_message.chat_id = root.into();
        parent_message.content = MessageContent::default();
        database
            .save_graph_messages(vec![parent_message])
            .await
            .unwrap();
        let mut reply = ChannelReply {
            id: reply_id.into(),
            team_id: "team".into(),
            channel_id: "19:test@thread.tacv2".into(),
            parent_message_id: parent.into(),
            sender_id: None,
            sender_name: "Pessoa".into(),
            body: String::new(),
            created_at: "2026-11-18T12:00:00Z".into(),
            is_mine: false,
            delivery_state: "sent".into(),
            is_important: false,
            is_urgent: false,
            reactions: vec![],
            content: MessageContent {
                blocks: vec![MessageBlock::Image {
                    source: ImageSource::Hosted {
                        id: "hosted-1".into(),
                    },
                    alt: String::new(),
                    width: None,
                    height: None,
                    inline_emoji: false,
                }],
                ..Default::default()
            },
        };
        database
            .save_channel_replies(root.into(), parent.into(), vec![reply.clone()])
            .await
            .unwrap();
        database.index_message_media(None).await.unwrap();
        let reference = MediaReference {
            chat_id: format!("channel-reply:{}", serde_json::json!([root, parent])),
            message_id: reply_id.into(),
            kind: "hosted".into(),
            value: "hosted-1".into(),
        };
        let job = database
            .next_media_job()
            .await
            .unwrap()
            .expect("indexed channel reply image");
        assert_eq!(job.reference.chat_id, reference.chat_id);
        let bytes = include_bytes!("../../../../src/assets/presence/teams-available.png").to_vec();
        database
            .persist_media(job, bytes.clone(), "image/png")
            .await
            .unwrap();
        assert_eq!(
            database
                .read_message_media(reference.clone(), false)
                .await
                .unwrap()
                .unwrap()
                .1,
            bytes
        );
        reply.delivery_state = "deleted".into();
        database
            .save_channel_replies(root.into(), parent.into(), vec![reply])
            .await
            .unwrap();
        assert!(
            database
                .read_message_media(reference, false)
                .await
                .unwrap()
                .is_none()
        );
        database.index_message_media(None).await.unwrap();
        assert_eq!(database.media_storage_stats().await.unwrap().bytes, 0);
        drop(database);
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn current_user_profile_is_account_local_persistent_and_removed_with_account_data() {
        let (database, path) = temp_db();
        let profile = CurrentUserProfile {
            id: "user-1".into(),
            display_name: Some("Pessoa Teste".into()),
            mail: Some("pessoa@example.invalid".into()),
            user_principal_name: None,
        };
        database
            .save_current_user_id("user-1".into())
            .await
            .unwrap();
        database
            .save_current_user_profile(profile.clone())
            .await
            .unwrap();
        drop(database);
        let database = Database::open(&path).unwrap();
        assert_eq!(
            database
                .cached_current_user_profile()
                .await
                .unwrap()
                .unwrap()
                .id,
            profile.id
        );
        database.clear_account_data().await.unwrap();
        assert!(
            database
                .cached_current_user_profile()
                .await
                .unwrap()
                .is_none()
        );
        drop(database);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn current_user_profile_uses_a_verified_sent_message_name_when_profile_snapshot_is_missing()
     {
        let (database, path) = temp_db();
        database
            .save_current_user_id("user-1".into())
            .await
            .unwrap();
        database
            .save_conversations(vec![conversation()])
            .await
            .unwrap();
        let mut sent = message("sent-name");
        sent.is_mine = true;
        sent.sender_name = "Neverson Bento da Silva".into();
        sent.created_at = "2026-11-20T12:00:00Z".into();
        database.save_graph_messages(vec![sent]).await.unwrap();

        let profile = database
            .cached_current_user_profile()
            .await
            .unwrap()
            .unwrap();
        assert_eq!(profile.id, "user-1");
        assert_eq!(
            profile.display_name.as_deref(),
            Some("Neverson Bento da Silva")
        );
        assert!(profile.mail.is_none());

        drop(database);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn persists_mixed_content_reactions_and_legacy_rows() {
        let (db, path) = temp_db();
        db.save_conversations(vec![conversation()]).await.unwrap();
        db.save_chat_message_page("chat-test".into(), vec![message("m1")], None)
            .await
            .unwrap();
        let loaded = db
            .get_message("chat-test".into(), "m1".into())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(loaded.content, message("m1").content);
        assert_eq!(
            loaded.reactions[0].people[0].display_name.as_deref(),
            Some("Bia")
        );
        // Old rows have `{}` as content_json and the default must remain readable.
        db.run(|connection| { connection.execute("INSERT INTO messages(chat_id,id,sender_name,body,created_at) VALUES('chat-test','legacy','Ana','plain','2026-11-17T00:00:00Z')", ())?; Ok(()) }).await.unwrap();
        assert!(
            db.get_message("chat-test".into(), "legacy".into())
                .await
                .unwrap()
                .unwrap()
                .content
                .blocks
                .is_empty()
        );
        drop(db);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn pinned_chat_message_cache_survives_restart_and_reconciles() {
        let (db, path) = temp_db();
        db.save_conversations(vec![conversation()]).await.unwrap();
        db.replace_cached_pinned_chat_message_ids(
            "chat-test".into(),
            vec!["m2".into(), "m1".into(), "m2".into()],
        )
        .await
        .unwrap();
        assert_eq!(
            db.cached_pinned_chat_message_ids("chat-test".into())
                .await
                .unwrap(),
            vec!["m2", "m1"]
        );
        drop(db);

        let reopened = Database::open(&path).unwrap();
        assert_eq!(
            reopened
                .cached_pinned_chat_message_ids("chat-test".into())
                .await
                .unwrap(),
            vec!["m2", "m1"]
        );
        reopened
            .set_cached_chat_message_pinned("chat-test".into(), "m1".into(), false)
            .await
            .unwrap();
        assert_eq!(
            reopened
                .cached_pinned_chat_message_ids("chat-test".into())
                .await
                .unwrap(),
            vec!["m2"]
        );
        drop(reopened);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn soft_delete_keeps_original_content_for_authorized_restore_flow() {
        let (db, path) = temp_db();
        db.save_conversations(vec![conversation()]).await.unwrap();
        db.save_chat_message_page("chat-test".into(), vec![message("m1")], None)
            .await
            .unwrap();
        let mut deleted = message("m1");
        deleted.body = crate::domain::message::DELETED_MESSAGE_LABEL.into();
        deleted.delivery_state = "deleted".into();
        deleted.content = MessageContent::default();
        deleted.reactions.clear();
        db.apply_message_change(deleted).await.unwrap();
        let loaded = db
            .get_message("chat-test".into(), "m1".into())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(loaded.delivery_state, "deleted");
        assert_eq!(loaded.content, message("m1").content);
        assert_eq!(loaded.reactions.len(), 1);
        drop(db);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn recent_page_updates_are_idempotent_and_persist_older_history_cursor() {
        let (db, path) = temp_db();
        db.save_conversations(vec![conversation()]).await.unwrap();
        let mut updated = message("m1");
        updated.body = "editada".into();
        updated.modified_at = Some("2026-11-18T12:05:00Z".into());
        db.save_recent_chat_message_page(
            "chat-test".into(),
            vec![updated.clone()],
            Some("older-cursor".into()),
        )
        .await
        .unwrap();
        db.save_recent_chat_message_page(
            "chat-test".into(),
            vec![updated],
            Some("older-cursor".into()),
        )
        .await
        .unwrap();
        assert!(
            db.chat_sync_is_recent("chat-test".into(), 120)
                .await
                .unwrap()
        );
        assert_eq!(
            db.get_message("chat-test".into(), "m1".into())
                .await
                .unwrap()
                .unwrap()
                .body,
            "editada"
        );
        assert_eq!(
            db.get_older_next_link("chat-test".into())
                .await
                .unwrap()
                .as_deref(),
            Some("older-cursor")
        );
        drop(db);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn incremental_messages_do_not_publish_a_synthetic_chat_identity() {
        let (db, path) = temp_db();
        db.save_incremental_chat_messages("chat-test".into(), vec![message("m1")])
            .await
            .unwrap();

        assert!(
            db.list_conversations_page(0, 20)
                .await
                .unwrap()
                .items
                .is_empty()
        );
        assert!(db.cached_chat_ids().await.unwrap().is_empty());
        assert!(
            db.conversation_by_id("chat-test".into())
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            db.get_message("chat-test".into(), "m1".into())
                .await
                .unwrap()
                .is_some()
        );

        let mut actual = conversation();
        actual.title = "Conversa real".into();
        actual.avatar_members = vec![crate::domain::message::ConversationParticipant {
            user_id: "user-1".into(),
            display_name: Some("Pessoa real".into()),
        }];
        db.save_conversations(vec![actual.clone()]).await.unwrap();
        let visible = db
            .conversation_by_id("chat-test".into())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(visible.title, actual.title);
        assert_eq!(visible.avatar_members.len(), 1);

        drop(db);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn cached_meeting_history_orders_chats_by_participant_activity() {
        let (db, path) = temp_db();
        let meeting_id = "meeting".to_string();
        let mut meeting = conversation();
        meeting.id.clone_from(&meeting_id);
        meeting.chat_type = "meeting".into();
        meeting.catalog_order = Some(0);
        let mut chat = conversation();
        chat.catalog_order = Some(1);
        chat.last_message_at = Some("2026-11-20T12:00:00Z".into());
        chat.effective_activity_at.clone_from(&chat.last_message_at);
        db.save_conversations(vec![meeting, chat]).await.unwrap();

        let mut old_message = message("old-message");
        old_message.created_at = "2026-11-18T12:00:00Z".into();
        let mut system_event = message("roster-event");
        system_event.created_at = "2026-11-22T12:00:00Z".into();
        system_event.delivery_state = "system".into();
        system_event.content.meeting_event = Some(serde_json::json!({"kind": "call"}));
        db.save_recent_chat_message_page(
            meeting_id.clone(),
            vec![old_message, system_event.clone()],
            None,
        )
        .await
        .unwrap();
        db.update_conversation_preview(
            meeting_id.clone(),
            system_event.body,
            system_event.created_at,
        )
        .await
        .unwrap();

        let cached = db.list_conversations_page(0, 1).await.unwrap();
        assert_eq!(cached.items[0].id, "chat-test");
        assert!(cached.has_more);
        let cached_meeting = db
            .conversation_by_id(meeting_id.clone())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            cached_meeting.effective_activity_at.as_deref(),
            Some("2026-11-18T12:00:00.000Z")
        );
        assert_eq!(cached_meeting.catalog_order, Some(0));
        let catalog = db
            .conversations_for_ids(vec![meeting_id.clone()])
            .await
            .unwrap();
        assert_eq!(
            catalog[0].effective_activity_at,
            cached_meeting.effective_activity_at
        );

        let mut new_message = message("new-message");
        new_message.created_at = "2026-11-21T12:00:00Z".into();
        db.save_recent_chat_message_page(meeting_id.clone(), vec![new_message], None)
            .await
            .unwrap();
        drop(db);
        let reopened = Database::open(&path).unwrap();
        assert_eq!(
            reopened.list_conversations_page(0, 1).await.unwrap().items[0].id,
            meeting_id
        );
        drop(reopened);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn empty_incremental_page_keeps_preview_from_latest_known_message() {
        let (db, path) = temp_db();
        db.save_conversations(vec![conversation()]).await.unwrap();
        db.save_incremental_chat_messages("chat-test".into(), vec![message("m1")])
            .await
            .unwrap();
        let before = db
            .conversation_by_id("chat-test".into())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            before.preview,
            "Ana: antes Bloco de código Enviou uma imagem depois"
        );

        db.save_incremental_chat_messages("chat-test".into(), Vec::new())
            .await
            .unwrap();
        let after = db
            .conversation_by_id("chat-test".into())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(after.preview, before.preview);
        assert_eq!(after.last_message_at, before.last_message_at);
        drop(db);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn extensive_history_queries_remain_bounded() {
        let (db, path) = temp_db();
        db.save_conversations(vec![conversation()]).await.unwrap();
        let messages = (0..500)
            .map(|index| {
                let mut item = message(&format!("m{index:04}"));
                item.created_at = format!("2026-11-18T12:{:02}:{:02}Z", index / 60, index % 60);
                item
            })
            .collect();
        db.save_chat_message_page("chat-test".into(), messages, None)
            .await
            .unwrap();
        assert_eq!(db.message_count("chat-test".into()).await.unwrap(), 500);
        let page = db.latest_messages("chat-test".into(), 50).await.unwrap();
        assert_eq!(page.items.len(), 50);
        assert!(page.has_more_older);
        drop(db);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn chat_sections_survive_database_reopen_with_order_and_membership() {
        let (db, path) = temp_db();
        let sections = vec![
            ChatSection {
                id: "favorites".into(),
                title: "Favoritos".into(),
                kind: crate::domain::chat_section::SectionKind::Favorites,
                expanded: true,
                chat_ids: vec!["chat-a".into(), "chat-b".into()],
            },
            ChatSection {
                id: "custom-1".into(),
                title: "Projeto".into(),
                kind: crate::domain::chat_section::SectionKind::Custom,
                expanded: false,
                chat_ids: vec!["chat-c".into()],
            },
        ];
        db.save_chat_sections(sections).await.unwrap();
        drop(db);

        let reopened = Database::open(&path).unwrap();
        let loaded = reopened.cached_chat_sections().await.unwrap().unwrap();
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].id, "favorites");
        assert_eq!(loaded[0].chat_ids, vec!["chat-a", "chat-b"]);
        assert_eq!(loaded[1].title, "Projeto");
        assert!(!loaded[1].expanded);

        reopened.clear_account_data().await.unwrap();
        assert!(reopened.cached_chat_sections().await.unwrap().is_none());
        drop(reopened);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn empty_catalog_avatar_fields_do_not_overwrite_persisted_members_or_photo() {
        let (db, path) = temp_db();
        let mut saved = conversation();
        saved.avatar_members = vec![crate::domain::message::ConversationParticipant {
            user_id: "person-1".into(),
            display_name: Some("Pessoa".into()),
        }];
        saved.has_custom_avatar = true;
        saved.avatar_photo_ref = Some("URL@https://example.invalid/avatar".into());
        db.save_conversations(vec![saved]).await.unwrap();
        db.save_profile_photos(std::collections::HashMap::from([(
            "chat-avatar:chat-test".into(),
            Some("data:image/png;base64,c2FtcGxl".into()),
        )]))
        .await
        .unwrap();

        db.save_conversations(vec![conversation()]).await.unwrap();
        let loaded = db
            .conversation_by_id("chat-test".into())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(loaded.avatar_members.len(), 1);
        assert!(loaded.has_custom_avatar);
        assert_eq!(
            loaded.avatar_photo_ref.as_deref(),
            Some("URL@https://example.invalid/avatar")
        );
        let photos = db
            .cached_profile_photos(vec!["chat-avatar:chat-test".into()])
            .await
            .unwrap();
        assert_eq!(
            photos
                .get("chat-avatar:chat-test")
                .and_then(Option::as_deref),
            Some("data:image/png;base64,c2FtcGxl")
        );

        drop(db);
        let reopened = Database::open(&path).unwrap();
        let after_restart = reopened
            .conversation_by_id("chat-test".into())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(after_restart.avatar_members.len(), 1);
        assert!(after_restart.has_custom_avatar);
        assert_eq!(
            after_restart.avatar_photo_ref.as_deref(),
            Some("URL@https://example.invalid/avatar")
        );
        assert!(
            reopened
                .cached_profile_photos(vec!["chat-avatar:chat-test".into()])
                .await
                .unwrap()
                .contains_key("chat-avatar:chat-test")
        );

        let mut changed_photo = after_restart;
        changed_photo.avatar_photo_ref = Some("URL@https://example.invalid/new-avatar".into());
        reopened
            .save_conversations(vec![changed_photo])
            .await
            .unwrap();
        assert!(
            !reopened
                .cached_profile_photos(vec!["chat-avatar:chat-test".into()])
                .await
                .unwrap()
                .contains_key("chat-avatar:chat-test")
        );

        drop(reopened);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn conversation_search_applies_sender_dates_attachments_and_mentions() {
        let (db, path) = temp_db();
        let mut with_metadata = message("metadata");
        with_metadata.body = "Release planning".into();
        with_metadata.created_at = "2026-11-18T12:00:00Z".into();
        with_metadata.content.blocks = vec![MessageBlock::Text {
            text: "Release planning".into(),
        }];
        with_metadata.content.attachments = vec![serde_json::json!({"name": "plan.docx"})];
        with_metadata.content.mentions = vec![serde_json::json!({"displayName": "Bia"})];

        let mut later_from_bob = message("bob");
        later_from_bob.body = "Release planning".into();
        later_from_bob.sender_name = "Bob Silva".into();
        later_from_bob.created_at = "2026-11-19T12:00:00Z".into();
        later_from_bob.content.blocks = vec![MessageBlock::Text {
            text: "Release planning".into(),
        }];

        let mut image_only = message("image-only");
        image_only.body = "Release planning".into();
        image_only.content.attachments.clear();

        db.save_chat_message_page(
            "chat-test".into(),
            vec![with_metadata, later_from_bob, image_only],
            None,
        )
        .await
        .unwrap();

        let sender_and_date = db
            .search_messages_in_chat(
                "chat-test".into(),
                "release".into(),
                20,
                0,
                ConversationMessageSearchFilters {
                    sender: Some("bob".into()),
                    after: Some("2026-11-19T00:00:00Z".into()),
                    before: Some("2026-11-20T00:00:00Z".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(sender_and_date.len(), 1);
        assert_eq!(sender_and_date[0].message_id, "bob");

        let attachments = db
            .search_messages_in_chat(
                "chat-test".into(),
                "release".into(),
                20,
                0,
                ConversationMessageSearchFilters {
                    attachments_only: true,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(attachments.len(), 2);
        assert!(attachments.iter().any(|item| item.message_id == "metadata"));
        assert!(
            attachments
                .iter()
                .any(|item| item.message_id == "image-only")
        );

        let mentions = db
            .search_messages_in_chat(
                "chat-test".into(),
                "release".into(),
                20,
                0,
                ConversationMessageSearchFilters {
                    mentions_only: true,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(mentions.len(), 1);
        assert_eq!(mentions[0].message_id, "metadata");

        drop(db);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn conversation_search_matches_unicode_case_in_body_and_sender() {
        let (db, path) = temp_db();
        let mut accented = message("unicode-search");
        accented.sender_name = "JOÃO DA SILVA".into();
        accented.body = "AÇÃO concluída no chat".into();
        accented.content.blocks = vec![MessageBlock::Text {
            text: accented.body.clone(),
        }];
        db.save_chat_message_page("chat-test".into(), vec![accented], None)
            .await
            .unwrap();

        let matches = db
            .search_messages_in_chat(
                "chat-test".into(),
                "ação".into(),
                20,
                0,
                ConversationMessageSearchFilters {
                    sender: Some("joão".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();

        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].message_id, "unicode-search");
        assert_eq!(matches[0].sender_name, "JOÃO DA SILVA");

        drop(db);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn conversation_search_uses_stable_turso_result_offsets() {
        let (db, path) = temp_db();
        let messages = (0..45)
            .map(|index| {
                let mut item = message(&format!("search-{index:03}"));
                item.body = "needle in a message".into();
                item.created_at = format!("2026-11-18T12:00:{:02}Z", index);
                item
            })
            .collect();
        db.save_chat_message_page("chat-test".into(), messages, None)
            .await
            .unwrap();

        let first = db
            .search_messages_in_chat(
                "chat-test".into(),
                "needle".into(),
                21,
                0,
                ConversationMessageSearchFilters::default(),
            )
            .await
            .unwrap();
        let second = db
            .search_messages_in_chat(
                "chat-test".into(),
                "needle".into(),
                21,
                20,
                ConversationMessageSearchFilters::default(),
            )
            .await
            .unwrap();
        assert_eq!(first.len(), 21);
        assert_eq!(second.len(), 21);
        assert_eq!(first[20].message_id, second[0].message_id);
        assert_ne!(first[19].message_id, second[0].message_id);

        drop(db);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn failed_turso_transaction_rolls_back_all_writes() {
        let (database, path) = temp_db();
        let result: Result<(), AppError> = database
            .run(|connection| {
                let transaction = connection.transaction()?;
                transaction.execute(
                    "INSERT INTO conversations(id,title) VALUES(?1,?2)",
                    params!["rolled-back", "Temporary"],
                )?;
                Err(AppError::new("injected_failure", "rollback validation"))
            })
            .await;

        assert!(result.is_err());
        assert!(
            database
                .conversation_by_id("rolled-back".into())
                .await
                .unwrap()
                .is_none(),
            "dropping a failed transaction must not leave partial data"
        );
        drop(database);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn concurrent_turso_readers_and_writers_preserve_committed_messages() {
        let (database, path) = temp_db();
        let writer_count = 24;
        let writers = (0..writer_count).map(|index| {
            let database = database.clone();
            tokio::spawn(async move {
                let mut item = message(&format!("concurrent-{index:02}"));
                item.created_at = format!("2026-11-18T12:{index:02}:00Z");
                database.save_graph_messages(vec![item]).await
            })
        });
        let reader_database = database.clone();
        let reader = tokio::spawn(async move {
            for _ in 0..16 {
                reader_database
                    .latest_messages("chat-test".into(), 8)
                    .await?;
            }
            Ok::<(), AppError>(())
        });

        for writer in writers {
            writer.await.unwrap().unwrap();
        }
        reader.await.unwrap().unwrap();
        assert_eq!(
            database.message_count("chat-test".into()).await.unwrap(),
            writer_count as u64
        );
        let recent = database
            .latest_messages("chat-test".into(), writer_count)
            .await
            .unwrap();
        assert_eq!(recent.items.len(), writer_count);
        assert_eq!(recent.items.first().unwrap().id, "concurrent-00");
        assert_eq!(recent.items.last().unwrap().id, "concurrent-23");

        drop(database);
        let reopened = Database::open(&path).unwrap();
        assert_eq!(
            reopened.message_count("chat-test".into()).await.unwrap(),
            writer_count as u64,
            "all committed writes must survive closing and reopening the local Turso database"
        );
        drop(reopened);
        let _ = std::fs::remove_file(path);
    }

    type CompatibilityRow = (
        String,
        String,
        String,
        i64,
        Option<String>,
        Option<Vec<u8>>,
        i64,
        i64,
    );

    #[derive(Debug, PartialEq)]
    struct CompatibilitySnapshot {
        rows: Vec<CompatibilityRow>,
        json_each_matches: i64,
        view_rows: i64,
        trigger_rows: i64,
        rolled_back_rows: i64,
        cascade_rows: i64,
        foreign_keys_enabled: bool,
        invalid_json_rejected: bool,
        missing_parent_rejected: bool,
    }

    const COMPATIBILITY_SCHEMA: &str = r#"
        CREATE TABLE parity_conversations (
            id TEXT PRIMARY KEY,
            title TEXT NOT NULL UNIQUE
        );
        CREATE TABLE parity_messages (
            row_id INTEGER PRIMARY KEY,
            chat_id TEXT NOT NULL REFERENCES parity_conversations(id) ON DELETE CASCADE,
            message_id TEXT NOT NULL,
            body TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            is_mine INTEGER NOT NULL CHECK(is_mine IN (0,1)),
            content_json TEXT NOT NULL CHECK(json_valid(content_json)),
            payload BLOB,
            optional_text TEXT,
            UNIQUE(chat_id,message_id)
        );
        CREATE INDEX parity_messages_recent
            ON parity_messages(chat_id,created_at DESC) WHERE optional_text IS NULL;
        CREATE TABLE parity_audit(message_id TEXT NOT NULL);
        CREATE TRIGGER parity_message_inserted AFTER INSERT ON parity_messages
        BEGIN
            INSERT INTO parity_audit VALUES(new.message_id);
        END;
        CREATE VIEW parity_feed AS
            SELECT chat_id,message_id,body,created_at FROM parity_messages;
    "#;

    const COMPATIBILITY_UPSERT: &str = r#"
        INSERT INTO parity_messages(
            chat_id,message_id,body,created_at,is_mine,content_json,payload,optional_text
        ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
        ON CONFLICT(chat_id,message_id) DO UPDATE SET
            body=excluded.body,created_at=excluded.created_at,is_mine=excluded.is_mine,
            content_json=excluded.content_json,payload=excluded.payload,
            optional_text=excluded.optional_text
        RETURNING body
    "#;

    fn capture_sqlite_compatibility_snapshot(
        connection: &rusqlite::Connection,
    ) -> rusqlite::Result<CompatibilitySnapshot> {
        connection.execute_batch("PRAGMA foreign_keys=ON;")?;
        connection.execute_batch(COMPATIBILITY_SCHEMA)?;
        connection.execute(
            "INSERT INTO parity_conversations VALUES(?1,?2) ON CONFLICT(id) DO UPDATE SET title=excluded.title",
            rusqlite::params!["c1", "Chat one"],
        )?;
        connection.execute(
            "INSERT INTO parity_conversations VALUES(?1,?2) ON CONFLICT(id) DO UPDATE SET title=excluded.title",
            rusqlite::params!["c2", "Chat two"],
        )?;
        let initial = connection.query_row(
            COMPATIBILITY_UPSERT,
            rusqlite::params![
                "c1",
                "m1",
                "old",
                1_i64,
                true,
                r#"{"n":1,"tags":["alpha","beta"]}"#,
                vec![0_u8, 1, 255],
                Option::<String>::None
            ],
            |row| row.get::<_, String>(0),
        )?;
        assert_eq!(initial, "old");
        let updated = connection.query_row(
            COMPATIBILITY_UPSERT,
            rusqlite::params![
                "c1",
                "m1",
                "latest",
                3_i64,
                false,
                r#"{"n":2,"tags":["alpha"]}"#,
                vec![4_u8, 5],
                Some("present")
            ],
            |row| row.get::<_, String>(0),
        )?;
        assert_eq!(updated, "latest");
        connection.query_row(
            COMPATIBILITY_UPSERT,
            rusqlite::params![
                "c1",
                "m2",
                "middle",
                2_i64,
                false,
                r#"{"n":0,"tags":[]}"#,
                Option::<Vec<u8>>::None,
                Option::<String>::None
            ],
            |row| row.get::<_, String>(0),
        )?;
        connection.query_row(
            COMPATIBILITY_UPSERT,
            rusqlite::params![
                "c2",
                "m3",
                "other chat",
                4_i64,
                true,
                r#"{"n":7,"tags":["alpha","gamma"]}"#,
                vec![7_u8],
                Option::<String>::None
            ],
            |row| row.get::<_, String>(0),
        )?;
        {
            let transaction = connection.unchecked_transaction()?;
            transaction.query_row(
                COMPATIBILITY_UPSERT,
                rusqlite::params![
                    "c1",
                    "rollback",
                    "temporary",
                    5_i64,
                    false,
                    r#"{"n":9,"tags":[]}"#,
                    Option::<Vec<u8>>::None,
                    Option::<String>::None
                ],
                |row| row.get::<_, String>(0),
            )?;
        }
        let invalid_json_rejected = connection
            .execute(
                COMPATIBILITY_UPSERT,
                rusqlite::params![
                    "c1",
                    "invalid",
                    "bad",
                    6_i64,
                    false,
                    "not-json",
                    Option::<Vec<u8>>::None,
                    Option::<String>::None
                ],
            )
            .is_err();
        let missing_parent_rejected = connection
            .execute(
                COMPATIBILITY_UPSERT,
                rusqlite::params![
                    "missing",
                    "orphan",
                    "bad",
                    6_i64,
                    false,
                    r#"{"n":1}"#,
                    Option::<Vec<u8>>::None,
                    Option::<String>::None
                ],
            )
            .is_err();
        let rows = {
            let mut statement = connection.prepare(
                "WITH ranked AS (
                    SELECT chat_id,message_id,body,created_at,optional_text,payload,
                           CAST(json_extract(content_json,'$.n') AS INTEGER) AS json_n,
                           ROW_NUMBER() OVER(PARTITION BY chat_id ORDER BY created_at DESC,message_id DESC) AS rank
                    FROM parity_messages
                 )
                 SELECT chat_id,message_id,body,created_at,optional_text,payload,json_n,rank
                 FROM ranked ORDER BY chat_id,rank",
            )?;
            statement
                .query_map([], |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                        row.get(6)?,
                        row.get(7)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        let json_each_matches = connection.query_row(
            "SELECT COUNT(*) FROM parity_messages AS m,json_each(m.content_json,'$.tags') AS tag WHERE tag.value='alpha'",
            [],
            |row| row.get(0),
        )?;
        let view_rows =
            connection.query_row("SELECT COUNT(*) FROM parity_feed", [], |row| row.get(0))?;
        let trigger_rows =
            connection.query_row("SELECT COUNT(*) FROM parity_audit", [], |row| row.get(0))?;
        let rolled_back_rows = connection.query_row(
            "SELECT COUNT(*) FROM parity_messages WHERE message_id='rollback'",
            [],
            |row| row.get(0),
        )?;
        connection.execute("DELETE FROM parity_conversations WHERE id='c2'", [])?;
        let cascade_rows = connection.query_row(
            "SELECT COUNT(*) FROM parity_messages WHERE chat_id='c2'",
            [],
            |row| row.get(0),
        )?;
        let foreign_keys_enabled =
            connection.query_row("PRAGMA foreign_keys", [], |row| row.get(0))?;
        Ok(CompatibilitySnapshot {
            rows,
            json_each_matches,
            view_rows,
            trigger_rows,
            rolled_back_rows,
            cascade_rows,
            foreign_keys_enabled,
            invalid_json_rejected,
            missing_parent_rejected,
        })
    }

    async fn capture_turso_compatibility_snapshot(
        database: &Database,
    ) -> Result<CompatibilitySnapshot, AppError> {
        database
            .run(|connection| {
                connection.execute_batch("PRAGMA foreign_keys=ON;")?;
                connection.execute_batch(COMPATIBILITY_SCHEMA)?;
                connection.execute(
                    "INSERT INTO parity_conversations VALUES(?1,?2) ON CONFLICT(id) DO UPDATE SET title=excluded.title",
                    params!["c1", "Chat one"],
                )?;
                connection.execute(
                    "INSERT INTO parity_conversations VALUES(?1,?2) ON CONFLICT(id) DO UPDATE SET title=excluded.title",
                    params!["c2", "Chat two"],
                )?;
                let initial: String = connection.query_row(
                    COMPATIBILITY_UPSERT,
                    params!["c1", "m1", "old", 1_i64, true, r#"{"n":1,"tags":["alpha","beta"]}"#, vec![0_u8, 1, 255], Option::<String>::None],
                    |row| row.get(0),
                )?;
                assert_eq!(initial, "old");
                let updated: String = connection.query_row(
                    COMPATIBILITY_UPSERT,
                    params!["c1", "m1", "latest", 3_i64, false, r#"{"n":2,"tags":["alpha"]}"#, vec![4_u8, 5], Some("present")],
                    |row| row.get(0),
                )?;
                assert_eq!(updated, "latest");
                connection.query_row(
                    COMPATIBILITY_UPSERT,
                    params!["c1", "m2", "middle", 2_i64, false, r#"{"n":0,"tags":[]}"#, Option::<Vec<u8>>::None, Option::<String>::None],
                    |row| row.get::<_, String>(0),
                )?;
                connection.query_row(
                    COMPATIBILITY_UPSERT,
                    params!["c2", "m3", "other chat", 4_i64, true, r#"{"n":7,"tags":["alpha","gamma"]}"#, vec![7_u8], Option::<String>::None],
                    |row| row.get::<_, String>(0),
                )?;
                {
                    let transaction = connection.transaction()?;
                    transaction.query_row(
                        COMPATIBILITY_UPSERT,
                        params!["c1", "rollback", "temporary", 5_i64, false, r#"{"n":9,"tags":[]}"#, Option::<Vec<u8>>::None, Option::<String>::None],
                        |row| row.get::<_, String>(0),
                    )?;
                }
                let invalid_json_rejected = connection
                    .execute(
                        COMPATIBILITY_UPSERT,
                        params!["c1", "invalid", "bad", 6_i64, false, "not-json", Option::<Vec<u8>>::None, Option::<String>::None],
                    )
                    .is_err();
                let missing_parent_rejected = connection
                    .execute(
                        COMPATIBILITY_UPSERT,
                        params!["missing", "orphan", "bad", 6_i64, false, r#"{"n":1}"#, Option::<Vec<u8>>::None, Option::<String>::None],
                    )
                    .is_err();
                let rows = {
                    let mut statement = connection.prepare(
                        "WITH ranked AS (
                            SELECT chat_id,message_id,body,created_at,optional_text,payload,
                                   CAST(json_extract(content_json,'$.n') AS INTEGER) AS json_n,
                                   ROW_NUMBER() OVER(PARTITION BY chat_id ORDER BY created_at DESC,message_id DESC) AS rank
                            FROM parity_messages
                         )
                         SELECT chat_id,message_id,body,created_at,optional_text,payload,json_n,rank
                         FROM ranked ORDER BY chat_id,rank",
                    )?;
                    statement
                        .query_map((), |row| {
                            Ok((
                                row.get(0)?,
                                row.get(1)?,
                                row.get(2)?,
                                row.get(3)?,
                                row.get(4)?,
                                row.get(5)?,
                                row.get(6)?,
                                row.get(7)?,
                            ))
                        })?
                        .collect::<Result<Vec<_>, _>>()?
                };
                let json_each_matches = connection.query_row(
                    "SELECT COUNT(*) FROM parity_messages AS m,json_each(m.content_json,'$.tags') AS tag WHERE tag.value='alpha'",
                    (),
                    |row| row.get(0),
                )?;
                let view_rows: i64 = connection.query_row("SELECT COUNT(*) FROM parity_feed", (), |row| row.get(0))?;
                let trigger_rows: i64 = connection.query_row("SELECT COUNT(*) FROM parity_audit", (), |row| row.get(0))?;
                let rolled_back_rows: i64 = connection.query_row(
                    "SELECT COUNT(*) FROM parity_messages WHERE message_id='rollback'",
                    (),
                    |row| row.get(0),
                )?;
                connection.execute("DELETE FROM parity_conversations WHERE id='c2'", ())?;
                let cascade_rows: i64 = connection.query_row(
                    "SELECT COUNT(*) FROM parity_messages WHERE chat_id='c2'",
                    (),
                    |row| row.get(0),
                )?;
                let foreign_keys_enabled: bool = connection.query_row("PRAGMA foreign_keys", (), |row| row.get(0))?;
                Ok(CompatibilitySnapshot {
                    rows,
                    json_each_matches,
                    view_rows,
                    trigger_rows,
                    rolled_back_rows,
                    cascade_rows,
                    foreign_keys_enabled,
                    invalid_json_rejected,
                    missing_parent_rejected,
                })
            })
            .await
    }

    #[tokio::test]
    async fn local_turso_matches_sqlite_reference_for_shared_persistence_contracts() {
        let (database, path) = temp_db();
        let turso = capture_turso_compatibility_snapshot(&database)
            .await
            .unwrap();
        let sqlite_connection = rusqlite::Connection::open_in_memory().unwrap();
        let sqlite = capture_sqlite_compatibility_snapshot(&sqlite_connection).unwrap();
        assert_eq!(turso, sqlite);
        assert!(turso.invalid_json_rejected);
        assert!(turso.missing_parent_rejected);
        assert_eq!(turso.rolled_back_rows, 0);
        assert_eq!(turso.cascade_rows, 0);
        assert!(turso.foreign_keys_enabled);
        drop(database);
        let _ = std::fs::remove_file(path);
    }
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
