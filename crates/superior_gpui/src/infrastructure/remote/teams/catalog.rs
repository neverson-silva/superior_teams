use super::*;

impl StartupData {
    /// Resolves account identity and hydrates the local snapshot before any
    /// optional remote catalog refresh, matching the Tauri startup barrier.
    pub async fn bootstrap_local(
        &self,
        startup_generation: u64,
    ) -> Result<StartupBootstrap, AppError> {
        let operation = crate::startup_trace::next_operation("local-bootstrap");
        crate::startup_trace::event(
            "session_identity_lookup_started",
            startup_generation,
            &operation,
            "source=graph_me",
        );
        let profile: GraphProfile = self
            .get_json(
                "/me?$select=id,displayName,mail,userPrincipalName",
                "User.Read",
            )
            .await?;
        crate::startup_trace::event(
            "session_identity_lookup_completed",
            startup_generation,
            &operation,
            "identity_resolved=true",
        );
        let profile = CurrentUserProfile {
            id: profile.id,
            display_name: profile.display_name,
            mail: profile.mail,
            user_principal_name: profile.user_principal_name,
        };
        crate::startup_trace::event(
            "database_initialization_started",
            startup_generation,
            &operation,
            "",
        );
        let database = open_account_database(&profile.id).await?;
        crate::startup_trace::event("database_ready", startup_generation, &operation, "");
        database.save_current_user_id(profile.id.clone()).await?;
        database.save_current_user_profile(profile.clone()).await?;
        database.clear_local_read_overrides().await?;

        if crate::startup_trace::enabled() {
            let (stored, visible, hidden, meeting_prefixed, meeting_unprefixed) =
                database.conversation_inventory_counts().await?;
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
            "entity=conversations offset=0 limit=100",
        );
        let cached_page = database.list_conversations_page(0, 100).await?;
        let mut conversations = cached_page.items;
        crate::startup_trace::event(
            "local_query_completed",
            startup_generation,
            &operation,
            &format!(
                "entity=conversations count={} has_more={}",
                conversations.len(),
                cached_page.has_more,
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
        // Section members can be missing from the regular conversation table
        // snapshot (for example, chats pinned into an older custom folder).
        // Hydrate those summaries from SQLite before exposing a cache-first
        // snapshot; message history is still read only for the selected chat.
        let chat_sections = database.cached_chat_sections().await?.unwrap_or_default();
        let section_chat_ids = chat_sections
            .iter()
            .filter(|section| {
                section.kind != crate::domain::chat_section::SectionKind::Conversations
            })
            .flat_map(|section| section.chat_ids.iter())
            .filter(|chat_id| chat_id.as_str() != "48:notes")
            .cloned()
            .collect::<std::collections::HashSet<_>>();
        let section_rows = database
            .conversations_for_ids(section_chat_ids.into_iter().collect())
            .await?;
        let page_count = conversations.len();
        for chat in section_rows {
            if !conversations.iter().any(|existing| existing.id == chat.id) {
                conversations.push(chat);
            }
        }
        // Fotos e presença já persistidas entram no primeiro publish, como
        // o cache JS do Tauri: a lista abre com imagens, sem esperar a rede.
        // Leituras locais indexadas (lote IN), sem round-trip por usuário.
        let mut all_avatar_ids =
            crate::infrastructure::remote::teams::chat_avatar_ids_all(&conversations);
        let current_user_photo_id =
            crate::infrastructure::remote::teams::profile_photo_key(&profile.id);
        if uuid::Uuid::parse_str(&current_user_photo_id).is_ok()
            && !all_avatar_ids.contains(&current_user_photo_id)
        {
            all_avatar_ids.push(current_user_photo_id.clone());
        }
        let cached_photos = database
            .cached_profile_photos(all_avatar_ids)
            .await
            .unwrap_or_default();
        // O bootstrap local não consulta a rede para resolver a foto do
        // usuário. A hidratação remota acontece em background assim que o ID
        // da conta está disponível, sem segurar a abertura da Chat List.
        let presence_ids =
            crate::infrastructure::remote::teams::chat_presence_ids_with_current_user(
                &conversations,
                Some(profile.id.as_str()),
            );
        let cached_presence = database
            .cached_presence(
                presence_ids,
                crate::infrastructure::local::database::PRESENCE_DISPLAY_MAX_AGE_MS,
            )
            .await
            .unwrap_or_default();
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
        // presence to render. Bound the splash to one batch of badge identities.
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
        let hidden_chat_ids = database.hidden_chat_ids().await?;
        let saved_chat_id = database
            .last_selected_chat_id()
            .await?
            .filter(|id| !hidden_chat_ids.contains(id));
        if let Some(saved_id) = saved_chat_id.as_deref()
            && !conversations.iter().any(|chat| chat.id == saved_id)
        {
            conversations.extend(
                database.conversations_for_ids(vec![saved_id.to_owned()]).await?,
            );
        }
        let local_snapshot_ready = !conversations.is_empty() || !chat_sections.is_empty();
        let saved_self_chat = saved_chat_id.as_deref() == Some("48:notes")
            && chat_sections.iter().any(|section| {
                section.chat_ids.iter().any(|chat_id| chat_id == "48:notes")
            });
        let selected_chat_id = if saved_self_chat {
            saved_chat_id
        } else {
            choose_startup_chat_id(&conversations, saved_chat_id.as_deref())
        };
        let (initial_messages, initial_messages_has_more_older) = match selected_chat_id.as_ref() {
            Some(chat_id) => {
                crate::startup_trace::event(
                    "local_query_started",
                    startup_generation,
                    &operation,
                    "entity=selected_chat_messages limit=50",
                );
                let page = database.latest_messages(chat_id.clone(), 50).await?;
                crate::startup_trace::event(
                    "local_query_completed",
                    startup_generation,
                    &operation,
                    &format!(
                        "entity=selected_chat_messages count={} has_more_older={}",
                        page.items.len(),
                        page.has_more_older
                    ),
                );
                (page.items, page.has_more_older)
            }
            None => (Vec::new(), false),
        };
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
        crate::startup_trace::event(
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
        // `cached_photos` e `cached_presence` já foram resolvidos acima
        // (incluindo o fetch do splash para a foto do usuário). Aqui só
        // compõem os JSONs do primeiro publish; sem nova leitura ao banco.
        let profiles_json =
            crate::infrastructure::remote::teams::chat_profiles_json_with_current_user(
                &conversations,
                &cached_photos,
                Some(&profile),
            );
        let custom_avatar_keys = conversations
            .iter()
            .filter(|chat| chat.has_custom_avatar)
            .map(|chat| format!("chat-avatar:{}", chat.id.to_ascii_lowercase()))
            .collect::<Vec<_>>();
        let cached_custom_avatars = database
            .cached_profile_photos(custom_avatar_keys)
            .await
            .unwrap_or_default();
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
        crate::startup_trace::event(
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
        let (chat_unread_count, activity_snapshot) = tokio::join!(
            database.unread_non_muted_chat_count(),
            database.cached_activity_feed_snapshot(),
        );
        let chat_unread_count = chat_unread_count.unwrap_or(0);
        let activity_feed_snapshot = activity_snapshot.unwrap_or_default();
        Ok(StartupBootstrap {
            database,
            profile,
            conversations,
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

    /// Reads cached history first and refreshes the latest Graph page. The
    /// database's `(chat_id,id)` key makes replayed page items idempotent.

    /// Reads cached history first and refreshes the latest Graph page. The
    /// database's `(chat_id,id)` key makes replayed page items idempotent.
    pub async fn hydrate_chat(
        &self,
        database: &Database,
        chat_id: String,
        current_user_id: String,
    ) -> Result<Vec<Message>, AppError> {
        let cached = database.latest_messages(chat_id.clone(), 50).await?;
        let url = format!(
            "/chats/{}/messages?$top=50&$orderby=createdDateTime%20desc",
            urlencoding_segment(&chat_id)
        );
        let remote = self
            .get_json::<ODataPage<GraphMessage>>(&url, "Chat.Read")
            .await;
        if let Ok(page) = remote {
            let mut messages = page
                .value
                .into_iter()
                .map(|message| message.into_domain(&chat_id, &current_user_id))
                .collect::<Vec<_>>();
            messages.sort_by(|left, right| {
                left.created_at
                    .cmp(&right.created_at)
                    .then_with(|| left.id.cmp(&right.id))
            });
            database
                .save_chat_message_page(chat_id.clone(), messages, None)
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
            .header("Prefer", "outlook.timezone=\"UTC\"")
            .json(&body)
            .send()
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
        let response = self
            .http
            .get(url)
            .bearer_auth(token)
            .header("Accept", "application/json")
            .header("Prefer", "outlook.timezone=\"UTC\"")
            .timeout(timeout)
            .send()
            .await
            .map_err(|_| {
                AppError::new(
                    "graph_connection",
                    "Não foi possível conectar ao Microsoft Graph.",
                )
            })?;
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
