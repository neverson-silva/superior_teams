use super::*;

impl StartupData {
    /// Resolves account identity and hydrates the local snapshot before any
    /// optional remote catalog refresh, matching the Tauri startup barrier.
    pub async fn bootstrap_local(&self) -> Result<StartupBootstrap, AppError> {
        let profile: GraphProfile = self
            .get_json(
                "/me?$select=id,displayName,mail,userPrincipalName",
                "User.Read",
            )
            .await?;
        let profile = CurrentUserProfile {
            id: profile.id,
            display_name: profile.display_name,
            mail: profile.mail,
            user_principal_name: profile.user_principal_name,
        };
        let database = open_account_database(&profile.id).await?;
        database.save_current_user_id(profile.id.clone()).await?;
        database.save_current_user_profile(profile.clone()).await?;

        let mut conversations = database.list_conversations_page(0, 50).await?.items;
        let saved_chat_id = database.last_selected_chat_id().await?;
        if let Some(saved_id) = saved_chat_id.as_deref()
            && !conversations.iter().any(|chat| chat.id == saved_id)
            && let Some(saved_chat) = database.conversation_by_id(saved_id.to_owned()).await?
        {
            conversations.push(saved_chat);
        }
        let selected_chat_id = choose_startup_chat_id(&conversations, saved_chat_id.as_deref());
        let (initial_messages, initial_messages_has_more_older) = match selected_chat_id.as_ref() {
            Some(chat_id) => {
                let page = database.latest_messages(chat_id.clone(), 50).await?;
                (page.items, page.has_more_older)
            }
            None => (Vec::new(), false),
        };
        Ok(StartupBootstrap {
            database,
            profile,
            conversations,
            selected_chat_id,
            initial_messages,
            initial_messages_has_more_older,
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
