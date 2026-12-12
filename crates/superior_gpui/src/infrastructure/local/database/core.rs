use super::*;

impl Database {
    pub async fn open(path: impl AsRef<Path>) -> Result<Self, AppError> {
        let path = path.as_ref().to_path_buf();
        let runtime = RuntimeHandle::current();
        spawn_blocking(move || Self::open_blocking(path, runtime))
            .await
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
                avatar_photo_metadata_known INTEGER NOT NULL DEFAULT 0,
                catalog_order INTEGER,
                sidebar_activity_at TEXT,
                is_hidden INTEGER NOT NULL DEFAULT 0,
                is_hidden_by_provider INTEGER NOT NULL DEFAULT 0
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
                last_seen_at INTEGER,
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
            CREATE TABLE IF NOT EXISTS calendar_delta_events (
                account_id TEXT NOT NULL,
                event_id TEXT NOT NULL,
                starts_at TEXT NOT NULL,
                ends_at TEXT NOT NULL,
                cancelled INTEGER NOT NULL DEFAULT 0,
                data_json TEXT NOT NULL,
                updated_at INTEGER NOT NULL,
                PRIMARY KEY(account_id, event_id)
            );
            CREATE TABLE IF NOT EXISTS calendar_delta_state (
                account_id TEXT PRIMARY KEY,
                window_start TEXT NOT NULL,
                window_end TEXT NOT NULL,
                delta_link TEXT NOT NULL,
                last_synced_at INTEGER NOT NULL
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
        let has_provider_visibility: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('conversations') WHERE name='is_hidden_by_provider')",
            (),
            |row| row.get(0),
        )?;
        if !has_provider_visibility {
            connection.execute_batch(
                "ALTER TABLE conversations ADD COLUMN is_hidden_by_provider INTEGER NOT NULL DEFAULT 0;",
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
        let has_avatar_photo_metadata_known: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('conversations') WHERE name='avatar_photo_metadata_known')",
            (),
            |row| row.get(0),
        )?;
        if !has_avatar_photo_metadata_known {
            connection.execute_batch(
                "ALTER TABLE conversations ADD COLUMN avatar_photo_metadata_known INTEGER NOT NULL DEFAULT 0;",
            )?;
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
        crate::infrastructure::local::message_media::migrate(&connection)?;
        if schema_version < 3 {
            connection.execute_batch(
                "CREATE TABLE IF NOT EXISTS conversation_preferences (
                    chat_id TEXT PRIMARY KEY,
                    is_muted INTEGER NOT NULL DEFAULT 0
                );",
            )?;
        }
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

    #[track_caller]
    pub(super) async fn run<T, F>(&self, operation: F) -> Result<T, AppError>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T, AppError> + Send + 'static,
    {
        self.run_named(caller_label(), operation).await
    }

    pub(super) async fn run_named<T, F>(
        &self,
        label: &'static str,
        operation: F,
    ) -> Result<T, AppError>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T, AppError> + Send + 'static,
    {
        let connection = self.connection.clone();
        spawn_blocking(move || {
            let wait_started = std::time::Instant::now();
            let mut connection = connection
                .lock()
                .map_err(|_| AppError::new("local_store", "O histórico local está ocupado."))?;
            let wait_us = wait_started.elapsed().as_micros() as u64;
            let exec_started = std::time::Instant::now();
            let result = operation(&mut connection);
            let exec_us = exec_started.elapsed().as_micros() as u64;
            // Conteúdo-livre: apenas tempos e rótulo da operação. Detecta
            // leituras enfileiradas atrás de escritas de sincronização.
            if crate::startup_trace::enabled() && wait_us + exec_us > 20_000 {
                crate::startup_trace::event(
                    "db.slow_query",
                    crate::startup_trace::generation(),
                    "local-store",
                    &format!("op={label} wait_us={wait_us} exec_us={exec_us}"),
                );
            }
        let has_last_seen_at = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('presence_snapshots') WHERE name='last_seen_at')",
            (),
            |row| row.get::<_, bool>(0),
        )?;
        if !has_last_seen_at {
            connection.execute_batch(
                "ALTER TABLE presence_snapshots ADD COLUMN last_seen_at INTEGER;",
            )?;
        }
            result
        })
        .await
        .map_err(|_| AppError::new("local_store", "A consulta local foi interrompida."))?
    }
}

#[track_caller]
fn caller_label() -> &'static str {
    static LABELS: std::sync::OnceLock<Mutex<HashMap<(&'static str, u32), &'static str>>> =
        std::sync::OnceLock::new();
    let location = std::panic::Location::caller();
    let key = (location.file(), location.line());
    let map = LABELS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(&cached) = guard.get(&key) {
        return cached;
    }
    let file = key.0.rsplit('/').next().unwrap_or(key.0);
    // Internado uma única vez por ponto de chamada para identificar query lenta
    // sem vazar memória a cada execução.
    let label: &'static str = Box::leak(format!("{file}:{}", key.1).into_boxed_str());
    guard.insert(key, label);
    label
}
