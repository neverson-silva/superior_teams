use super::*;
use crate::infrastructure::local::database::open_account_database;
use crate::startup_trace::TraceHttpRequest as _;

fn startup_avatar_cache_keys(
    conversations: &[Conversation],
    sections: &[crate::domain::chat_section::ChatSection],
    selected_chat_id: Option<&str>,
) -> (Vec<String>, Vec<String>) {
    const MAX_VISIBLE_CHATS: usize = 64;
    const MAX_SECTION_IDS: usize = 256;

    let by_id = conversations
        .iter()
        .enumerate()
        .map(|(index, chat)| (chat.id.clone(), index))
        .collect::<HashMap<_, _>>();
    let mut candidates: Vec<&Conversation> = Vec::with_capacity(MAX_VISIBLE_CHATS);
    let mut seen_chats = HashSet::new();
    if let Some(selected_chat_id) = selected_chat_id {
        add_startup_avatar_candidate(
            selected_chat_id,
            &by_id,
            conversations,
            &mut candidates,
            &mut seen_chats,
            MAX_VISIBLE_CHATS,
        );
    }
    let mut section_ids_examined = 0usize;
    for section in sections {
        if section.kind == crate::domain::chat_section::SectionKind::Conversations {
            continue;
        }
        for chat_id in &section.chat_ids {
            add_startup_avatar_candidate(
                chat_id,
                &by_id,
                conversations,
                &mut candidates,
                &mut seen_chats,
                MAX_VISIBLE_CHATS,
            );
            section_ids_examined += 1;
            if candidates.len() >= MAX_VISIBLE_CHATS || section_ids_examined >= MAX_SECTION_IDS {
                break;
            }
        }
        if candidates.len() >= MAX_VISIBLE_CHATS || section_ids_examined >= MAX_SECTION_IDS {
            break;
        }
    }
    for chat in conversations.iter().take(32) {
        add_startup_avatar_candidate(
            &chat.id,
            &by_id,
            conversations,
            &mut candidates,
            &mut seen_chats,
            MAX_VISIBLE_CHATS,
        );
    }
    let mut avatar_ids = Vec::with_capacity(128);
    let mut seen_users = HashSet::new();
    for member in candidates
        .iter()
        .flat_map(|chat| chat.avatar_members.iter().take(4))
    {
        let user_id = crate::infrastructure::remote::teams::profile_photo_key(&member.user_id);
        let profile_id = uuid::Uuid::parse_str(&user_id).is_ok()
            || user_id.starts_with("28:")
            || user_id.starts_with("8:live:")
            || user_id.starts_with("live:");
        if profile_id && seen_users.insert(user_id.clone()) {
            avatar_ids.push(user_id);
            if avatar_ids.len() >= 128 {
                break;
            }
        }
    }
    let custom_avatar_keys = candidates
        .iter()
        .filter(|chat| chat.has_custom_avatar)
        .take(32)
        .map(|chat| format!("chat-avatar:{}", chat.id.to_ascii_lowercase()))
        .collect();
    (avatar_ids, custom_avatar_keys)
}

fn add_startup_avatar_candidate<'a>(
    chat_id: &str,
    by_id: &HashMap<String, usize>,
    conversations: &'a [Conversation],
    candidates: &mut Vec<&'a Conversation>,
    seen_chats: &mut HashSet<String>,
    limit: usize,
) {
    if candidates.len() >= limit || !seen_chats.insert(chat_id.to_owned()) {
        return;
    }
    if let Some(index) = by_id.get(chat_id) {
        candidates.push(&conversations[*index]);
    }
}

impl StartupData {
    pub async fn fetch_current_user_profile(&self) -> Result<CurrentUserProfile, AppError> {
        match self
            .get_json::<GraphProfile>(
                "/me?$select=id,displayName,mail,userPrincipalName",
                "User.Read",
            )
            .await
        {
            Ok(profile) => Ok(CurrentUserProfile {
                id: profile.id,
                display_name: profile.display_name,
                mail: profile.mail,
                user_principal_name: profile.user_principal_name,
            }),
            Err(error)
                if self.auth.account_kind() == crate::domain::account::AccountKind::Personal =>
            {
                let snap = self.authz_cache.get(&self.auth).await.map_err(|_| error)?;
                super::transport::consumer_profile_from_skype_token(&snap.skype_token).ok_or_else(
                    || {
                        AppError::new(
                            "account_identity_missing",
                            "Não foi possível identificar a conta Microsoft pessoal.",
                        )
                    },
                )
            }
            Err(error) => Err(error),
        }
    }

    /// Resolves account identity and hydrates the local snapshot before any
    /// optional remote catalog refresh, matching the Tauri startup barrier.
    pub async fn bootstrap_local(
        &self,
        startup_generation: u64,
        bound_account_id: Option<&str>,
    ) -> Result<StartupBootstrap, AppError> {
        let operation = crate::startup_trace::next_operation("local-bootstrap");
        let (database, profile, identity_from_cache) = if let Some(account_id) =
            bound_account_id.filter(|account_id| !account_id.trim().is_empty())
        {
            crate::startup_trace::event(
                "session_identity_lookup_completed",
                startup_generation,
                &operation,
                "identity_resolved=true source=credential_binding",
            );
            crate::startup_trace::event(
                "database_initialization_started",
                startup_generation,
                &operation,
                "source=credential_binding",
            );
            let database_started = Instant::now();
            let database = open_account_database(account_id).await?;
            crate::startup_trace::sample(
                "database_ready",
                startup_generation,
                &operation,
                &format!(
                    "source=credential_binding duration_us={}",
                    database_started.elapsed().as_micros()
                ),
            );
            let profile = CurrentUserProfile {
                id: account_id.to_owned(),
                display_name: None,
                mail: None,
                user_principal_name: None,
            };
            (database, profile, true)
        } else {
            crate::startup_trace::event(
                "session_identity_lookup_started",
                startup_generation,
                &operation,
                "source=graph_me",
            );
            let profile = self.fetch_current_user_profile().await?;
            crate::startup_trace::event(
                "session_identity_lookup_completed",
                startup_generation,
                &operation,
                "identity_resolved=true source=graph_me",
            );
            crate::startup_trace::event(
                "database_initialization_started",
                startup_generation,
                &operation,
                "source=resolved_identity",
            );
            let database_started = Instant::now();
            let database = open_account_database(&profile.id).await?;
            crate::startup_trace::sample(
                "database_ready",
                startup_generation,
                &operation,
                &format!(
                    "source=resolved_identity duration_us={}",
                    database_started.elapsed().as_micros()
                ),
            );
            (database, profile, false)
        };
        database
            .prepare_startup_account(
                profile.id.clone(),
                (!identity_from_cache).then(|| profile.clone()),
            )
            .await?;
        let profile = if identity_from_cache {
            database
                .cached_current_user_profile()
                .await?
                .filter(|cached| crate::domain::message::same_user(&cached.id, &profile.id))
                .unwrap_or(profile)
        } else {
            profile
        };

        if crate::startup_trace::enabled()
            && let Ok((stored, visible, hidden, meeting_prefixed, meeting_unprefixed)) =
                database.conversation_inventory_counts().await
        {
            crate::startup_trace::event(
                "database_conversation_count",
                startup_generation,
                &operation,
                &format!(
                    "stored_count={stored} visible_non_channel_count={visible} hidden_count={hidden} meeting_id_prefix_count={meeting_prefixed} meeting_without_prefix_count={meeting_unprefixed}"
                ),
            );
        }

        crate::startup_trace::event(
            "local_query_started",
            startup_generation,
            &operation,
            "entity=initial_ui_snapshot consistency=single_read_transaction",
        );
        let snapshot_started = Instant::now();
        let local_snapshot = database.local_startup_snapshot(profile.id.clone()).await?;
        let page_count = local_snapshot.base_conversation_count;
        let local_catalog_count = page_count;
        let conversations = local_snapshot.conversations;
        let chat_sections = local_snapshot.chat_sections;
        let hidden_chat_ids = local_snapshot.hidden_chat_ids;
        let selected_chat_id = local_snapshot.selected_chat_id;
        let initial_messages = local_snapshot.initial_messages;
        let initial_messages_has_more_older = local_snapshot.initial_messages_has_more_older;
        let chat_unread_count = local_snapshot.chat_unread_count;
        let activity_feed_snapshot = local_snapshot.activity_feed_snapshot;
        crate::startup_trace::event(
            "local_query_completed",
            startup_generation,
            &operation,
            &format!(
                "entity=initial_ui_snapshot conversation_count={} sections={} selected_chat={} messages={} unread={} duration_us={}",
                conversations.len(),
                chat_sections.len(),
                selected_chat_id.is_some(),
                initial_messages.len(),
                chat_unread_count,
                snapshot_started.elapsed().as_micros(),
            ),
        );
        if crate::startup_trace::enabled() {
            let mut one_on_one = 0usize;
            let mut group = 0usize;
            let mut meeting = 0usize;
            let mut pending = 0usize;
            let mut other = 0usize;
            for chat in &conversations {
                match chat.chat_type.trim().to_ascii_lowercase().as_str() {
                    "oneonone" => one_on_one += 1,
                    "group" => group += 1,
                    "meeting" => meeting += 1,
                    "pending" => pending += 1,
                    _ => other += 1,
                }
            }
            crate::startup_trace::event(
                "local_conversation_type_counts",
                startup_generation,
                &operation,
                &format!(
                    "one_on_one={one_on_one} group={group} meeting={meeting} pending={pending} other={other}"
                ),
            );
        }
        // Fotos e presença já persistidas entram no primeiro publish, como
        // o cache JS do Tauri: a lista abre com imagens, sem esperar a rede.
        // Leituras locais indexadas (lote IN), sem round-trip por usuário.
        let (mut all_avatar_ids, custom_avatar_keys) =
            startup_avatar_cache_keys(&conversations, &chat_sections, selected_chat_id.as_deref());
        let current_user_photo_id =
            crate::infrastructure::remote::teams::profile_photo_key(&profile.id);
        if uuid::Uuid::parse_str(&current_user_photo_id).is_ok()
            && !all_avatar_ids.contains(&current_user_photo_id)
        {
            all_avatar_ids.push(current_user_photo_id.clone());
        }
        // O bootstrap local não consulta a rede para resolver a foto do
        // usuário. A hidratação remota acontece em background assim que o ID
        // da conta está disponível, sem segurar a abertura da Chat List.
        // Presence is ephemeral and the local catalog can be large. Hydrate
        // only identities represented by the bounded startup avatar set; the
        // realtime/visible-chat path fills presence for the rest on demand.
        let presence_ids = all_avatar_ids
            .iter()
            .filter(|id| uuid::Uuid::parse_str(id).is_ok())
            .cloned()
            .collect::<Vec<_>>();
        let (cached_photos, cached_presence, cached_custom_avatars) = tokio::try_join!(
            database.cached_profile_photos(all_avatar_ids),
            database.cached_presence(
                presence_ids,
                crate::infrastructure::local::database::PRESENCE_DISPLAY_MAX_AGE_MS,
            ),
            database.cached_profile_photos(custom_avatar_keys),
        )?;
        let fresh_after = (chrono::Utc::now().timestamp_millis().max(0) as u64)
            .saturating_sub(crate::infrastructure::local::database::PRESENCE_FRESH_MAX_AGE_MS);
        let fresh_ids = cached_presence
            .iter()
            .filter(|row| {
                row.observed_at >= fresh_after
                    && crate::infrastructure::remote::teams_presence::is_known_availability(
                        &row.availability,
                    )
            })
            .map(|row| row.user_id.as_str())
            .collect::<std::collections::HashSet<_>>();
        // The account and direct chats have badges. Group mosaics do not need
        // presence to render. Bound first-window hydration to badge identities.
        let mut seen = std::collections::HashSet::new();
        let initial_presence_refresh_ids = std::iter::once(current_user_photo_id)
            .chain(
                conversations
                    .iter()
                    .filter(|chat| chat.chat_type == "oneOnOne")
                    .filter_map(|chat| chat.avatar_members.first())
                    .map(|member| {
                        crate::infrastructure::remote::teams::profile_photo_key(&member.user_id)
                    }),
            )
            .filter(|id| uuid::Uuid::parse_str(id).is_ok() && !fresh_ids.contains(id.as_str()))
            .filter(|id| seen.insert(id.clone()))
            .take(crate::infrastructure::remote::teams_presence::MAX_LOOKUP_IDS)
            .collect::<Vec<_>>();
        crate::startup_trace::event(
            "local_presence_hydrated",
            startup_generation,
            &operation,
            &format!(
                "cached={} fresh={} initial_refresh={}",
                cached_presence.len(),
                fresh_ids.len(),
                initial_presence_refresh_ids.len(),
            ),
        );
        let section_json = serde_json::to_string(&chat_sections).unwrap_or_else(|_| "[]".into());
        let (section_count, favorite_members, conversation_members, custom_members) =
            crate::startup_trace::section_counts(&section_json);
        crate::startup_trace::event(
            "local_sections_loaded",
            startup_generation,
            &operation,
            &format!(
                "section_count={section_count} favorite_members={favorite_members} conversation_members={conversation_members} custom_members={custom_members}"
            ),
        );
        crate::startup_trace::event(
            "local_section_rows_loaded",
            startup_generation,
            &operation,
            &format!(
                "page_count={page_count} hydrated_section_rows={} conversation_count={}",
                conversations.len().saturating_sub(page_count),
                conversations.len()
            ),
        );
        // An empty but successfully hydrated database is a valid first-use
        // snapshot. Remote requests are reconciliation, not readiness gates.
        let local_snapshot_ready = true;
        crate::startup_trace::event(
            "local_bootstrap_completed",
            startup_generation,
            &operation,
            &format!(
                "conversation_count={} initial_message_count={} selected_chat={}",
                conversations.len(),
                initial_messages.len(),
                selected_chat_id.is_some()
            ),
        );
        crate::startup_trace::sample(
            "local_snapshot_ready",
            startup_generation,
            &operation,
            &format!(
                "ready={} conversation_count={} section_count={}",
                local_snapshot_ready,
                conversations.len(),
                chat_sections.len()
            ),
        );
        // Cached photos and presence were resolved above; this composes the
        // first publish without additional database reads.
        let profiles_json =
            crate::infrastructure::remote::teams::chat_profiles_json_with_current_user(
                &conversations,
                &cached_photos,
                Some(&profile),
            );
        let custom_avatars_json = crate::infrastructure::remote::teams::chat_custom_avatars_json(
            &conversations,
            &cached_custom_avatars,
        );
        let presence_updates_json =
            crate::infrastructure::remote::teams::presence_updates_json(&cached_presence);
        let current_user_key = crate::infrastructure::remote::teams::profile_photo_key(&profile.id);
        let current_user_photo = cached_photos
            .get(&current_user_key)
            .and_then(|photo| photo.clone())
            .unwrap_or_default();
        crate::startup_trace::sample(
            "avatar_bootstrap_ready",
            startup_generation,
            &operation,
            &format!(
                "cached_photos={} current_user_photo_bytes={} presence={} custom_avatars_chats={}",
                cached_photos.len(),
                current_user_photo.len(),
                cached_presence.len(),
                custom_avatars_json.len()
            ),
        );
        Ok(StartupBootstrap {
            database,
            profile,
            conversations,
            local_catalog_count,
            hidden_chat_ids,
            chat_sections,
            local_snapshot_ready,
            selected_chat_id,
            initial_messages,
            initial_messages_has_more_older,
            profiles_json,
            custom_avatars_json,
            presence_updates_json,
            initial_presence_refresh_ids,
            current_user_photo,
            chat_unread_count,
            activity_feed_snapshot,
        })
    }

    /// Requests only the first catalog page, as the Tauri foreground refresh
    /// does. A separate background worker can follow `@odata.nextLink` later.

    /// Requests only the first catalog page, as the Tauri foreground refresh
    /// does. A separate background worker can follow `@odata.nextLink` later.
    pub async fn refresh_catalog(
        &self,
        database: &Database,
        current_user_id: &str,
    ) -> Result<(Vec<Conversation>, Option<String>), AppError> {
        let catalog: Result<ODataPage<GraphChat>, AppError> = self
            .get_json(
                "/me/chats?$top=50&$expand=members,lastMessagePreview&$orderby=lastMessagePreview/createdDateTime%20desc",
                "Chat.ReadBasic",
            )
            .await;
        let (conversations, warning) = match catalog {
            Ok(catalog) => {
                let conversations = catalog
                    .value
                    .into_iter()
                    .enumerate()
                    .map(|(index, chat)| chat.into_domain(current_user_id, index))
                    .collect::<Vec<_>>();
                database.save_conversations(conversations.clone()).await?;
                (conversations, None)
            }
            Err(error) => {
                let cached = database.list_conversations_page(0, 50).await?;
                catalog_fallback(cached.items, error.message)
            }
        };
        Ok((conversations, warning))
    }

    /// Reads cached history first and refreshes the latest ChatSvc page. The
    /// database's `(chat_id,id)` key makes replayed page items idempotent.
    pub async fn hydrate_chat(
        &self,
        database: &Database,
        chat_id: String,
        current_user_id: String,
    ) -> Result<Vec<Message>, AppError> {
        let cached = database.latest_messages(chat_id.clone(), 50).await?;
        let remote = self
            .chat_service_messages_page(&chat_id, &current_user_id, None, 50)
            .await;
        if let Ok(page) = remote {
            database
                .save_chat_message_page(chat_id.clone(), page.messages, page.next_link)
                .await?;
            return Ok(database.latest_messages(chat_id, 50).await?.items);
        }
        if !cached.items.is_empty() {
            return Ok(cached.items);
        }
        remote.map(|_| Vec::new())
    }

    pub(super) async fn post_json<T: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
        body: Value,
        permission: &str,
    ) -> Result<T, AppError> {
        self.post_json_with_prefer(path, body, permission, "outlook.timezone=\"UTC\"")
            .await
    }

    pub(super) async fn post_json_with_prefer<T: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
        body: Value,
        permission: &str,
        prefer: &str,
    ) -> Result<T, AppError> {
        let token = self
            .auth
            .access_token("https://graph.microsoft.com", permission)
            .await
            .map_err(auth_app_error)?;
        let response = self
            .http
            .post(format!("{GRAPH_ROOT}{path}"))
            .bearer_auth(token)
            .header("Accept", "application/json")
            .header("Prefer", prefer)
            .json(&body)
            .send_traced()
            .await
            .map_err(|_| {
                AppError::new(
                    "graph_connection",
                    "Não foi possível conectar ao Microsoft Graph.",
                )
            })?;
        let status = response.status();
        self.auth.note_unrecovered_auth_status(status);
        if !status.is_success() {
            let message = response.text().await.unwrap_or_default();
            return Err(AppError::new(
                if status.as_u16() == 401 {
                    "auth_required"
                } else if status.as_u16() == 403 {
                    "graph_forbidden"
                } else {
                    "graph_request_failed"
                },
                format!(
                    "Microsoft Graph respondeu HTTP {}: {}",
                    status.as_u16(),
                    message.chars().take(500).collect::<String>()
                ),
            ));
        }
        response.json().await.map_err(|_| {
            AppError::new(
                "graph_response",
                "A resposta de disponibilidade do Graph é inválida.",
            )
        })
    }

    pub(super) async fn get_json<T: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
        permission: &str,
    ) -> Result<T, AppError> {
        self.get_json_with_timeout(path, permission, std::time::Duration::from_secs(20))
            .await
    }

    pub(super) async fn get_json_with_timeout<T: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
        permission: &str,
        timeout: std::time::Duration,
    ) -> Result<T, AppError> {
        let token = self
            .auth
            .access_token("https://graph.microsoft.com", permission)
            .await
            .map_err(auth_app_error)?;
        let url = if path.starts_with("https://graph.microsoft.com/") {
            path.to_owned()
        } else {
            format!("{GRAPH_ROOT}{path}")
        };
        let mut response = self
            .http
            .get(&url)
            .bearer_auth(token)
            .header("Accept", "application/json")
            .header("Prefer", "outlook.timezone=\"UTC\"")
            .timeout(timeout)
            .send_traced()
            .await
            .map_err(|_| {
                AppError::new(
                    "graph_connection",
                    "Não foi possível conectar ao Microsoft Graph.",
                )
            })?;
        if let Some(token) = self
            .auth
            .retry_token_for_http_challenge(
                response.status(),
                response.headers(),
                "https://graph.microsoft.com",
                permission,
            )
            .await
            .map_err(auth_app_error)?
        {
            response = self
                .http
                .get(&url)
                .bearer_auth(token)
                .header("Accept", "application/json")
                .header("Prefer", "outlook.timezone=\"UTC\"")
                .timeout(timeout)
                .send_traced()
                .await
                .map_err(|_| {
                    AppError::new(
                        "graph_connection",
                        "Não foi possível conectar ao Microsoft Graph.",
                    )
                })?;
        }
        let status = response.status();
        if !status.is_success() {
            self.auth.note_unrecovered_auth_status(status);
            let details = response.json::<Value>().await.ok();
            let graph_code = details
                .as_ref()
                .and_then(|value| value.pointer("/error/code"))
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            let graph_message = details
                .as_ref()
                .and_then(|value| value.pointer("/error/message"))
                .and_then(Value::as_str)
                .unwrap_or("sem detalhes do Graph");
            return Err(AppError::new(
                if status.as_u16() == 401 {
                    "auth_required"
                } else if status.as_u16() == 403 {
                    "graph_forbidden"
                } else {
                    "graph_request_failed"
                },
                format!(
                    "Microsoft Graph respondeu HTTP {} ({graph_code}): {graph_message}",
                    status.as_u16(),
                ),
            ));
        }
        response.json().await.map_err(|_| {
            AppError::new(
                "graph_response_invalid",
                "A resposta do Microsoft Graph não pôde ser lida.",
            )
        })
    }
}
