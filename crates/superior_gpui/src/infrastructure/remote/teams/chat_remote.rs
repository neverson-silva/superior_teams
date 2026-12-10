use super::*;

impl MessageRemote for StartupData {
    fn current_user(&self) -> RemoteFuture<'_, RemoteUser> {
        Box::pin(async move {
            let profile: GraphProfile = self.get_json("/me?$select=id", "User.Read").await?;
            Ok(RemoteUser { id: profile.id })
        })
    }

    fn list_chats(
        &self,
        current_user_id: String,
        next_link: Option<String>,
    ) -> RemoteFuture<'_, RemoteChatPage> {
        Box::pin(async move {
            if next_link
                .as_deref()
                .is_none_or(|link| link.starts_with(CHAT_LIST_CURSOR_PREFIX))
            {
                match self
                    .list_chat_service_page(&current_user_id, next_link.as_deref())
                    .await
                {
                    Ok(page) if !page.conversations.is_empty() || page.next_link.is_some() => {
                        return Ok(page);
                    }
                    Ok(empty_page) => {
                        return resolve_empty_chat_service_page(
                            empty_page,
                            self.list_graph_chats_page(&current_user_id).await,
                        );
                    }
                    Err(chat_service_error) => {
                        if let Ok(graph_page) = self.list_graph_chats_page(&current_user_id).await {
                            if !graph_page.conversations.is_empty() {
                                return Ok(graph_page);
                            }
                        }
                        return Err(chat_service_error);
                    }
                }
            }
            let path = match next_link.as_deref() {
                Some(link) => {
                    validate_graph_cursor(link, "/me/chats")?;
                    link.to_owned()
                }
                None => format!(
                    "{GRAPH_ROOT}/me/chats?$top=50&$expand=members,lastMessagePreview&$orderby=lastMessagePreview/createdDateTime%20desc"
                ),
            };
            let page: ODataPage<GraphChat> = self.get_json(&path, "Chat.ReadBasic").await?;
            let conversations = page
                .value
                .into_iter()
                .enumerate()
                .map(|(index, chat)| chat.into_domain(&current_user_id, index))
                .collect();
            let next_link = page
                .next_link
                .filter(|link| validate_graph_cursor(link, "/me/chats").is_ok());
            Ok(RemoteChatPage {
                conversations,
                next_link,
                display_user_id: None,
            })
        })
    }

    fn chat_details(
        &self,
        chat_id: String,
        current_user_id: String,
    ) -> RemoteFuture<'_, Conversation> {
        Box::pin(async move {
            if chat_id.trim().is_empty()
                || chat_id.len() > 512
                || chat_id.chars().any(char::is_control)
            {
                return Err(AppError::new(
                    "invalid_chat_id",
                    "O identificador da conversa é inválido.",
                ));
            }

            // Old chats assigned to a custom folder are not necessarily in the
            // first ChatSvc catalog page. Match Tauri's CSA detail lookup so
            // folder hydration can reconstruct those rows without borrowing
            // state from another client or database.
            let url = format!(
                "https://teams.cloud.microsoft/api/csa/emea/api/v1/teams/users/me/chats/{}",
                urlencoding_segment(&chat_id)
            );
            let mut token = self
                .auth
                .access_token(CHAT_SECTIONS_RESOURCE, CHAT_SECTIONS_SCOPE)
                .await
                .map_err(auth_app_error)?;
            let mut refreshed = false;
            let response = loop {
                let response = self
                    .http
                    .get(&url)
                    .bearer_auth(&token)
                    .header("Accept", "application/json")
                    .send()
                    .await
                    .map_err(|_| {
                        AppError::new("connection_lost", "Não foi possível conectar ao Teams.")
                    })?;
                if response.status() == reqwest::StatusCode::UNAUTHORIZED && !refreshed {
                    refreshed = true;
                    token = self
                        .auth
                        .refresh_access_token(CHAT_SECTIONS_RESOURCE, CHAT_SECTIONS_SCOPE)
                        .await
                        .map_err(auth_app_error)?;
                    continue;
                }
                break response;
            };
            let status = response.status();
            let body = response.json::<Value>().await.unwrap_or(Value::Null);
            if !status.is_success() || body["id"].as_str() != Some(chat_id.as_str()) {
                return Err(AppError::new(
                    "section_chat_unavailable",
                    "O Teams não retornou esta conversa.",
                ));
            }

            let thread_type = if body["isOneOnOne"].as_bool() == Some(true) {
                "OneToOneChat"
            } else if body["chatType"]
                .as_str()
                .is_some_and(|value| value.eq_ignore_ascii_case("meeting"))
            {
                "Meeting"
            } else {
                "Chat"
            };
            let record = serde_json::json!({
                "id": chat_id,
                "threadProperties": {
                    "productThreadType": thread_type,
                    "topic": body["title"],
                    "createdat": body["createdAt"],
                },
                "members": body["members"],
                "lastMessage": body["lastMessage"],
            });
            let mut conversation = map_chat_service_conversation(&record, &current_user_id, 0)
                .ok_or_else(|| {
                    AppError::new(
                        "section_chat_unavailable",
                        "O Teams não retornou esta conversa.",
                    )
                })?;
            self.fill_chat_service_conversation_names(std::slice::from_mut(&mut conversation))
                .await;
            Ok(conversation)
        })
    }

    fn chat_unread_states(
        &self,
        current_user_id: String,
        chat_ids: Vec<String>,
    ) -> RemoteFuture<'_, Vec<ChatUnreadState>> {
        Box::pin(async move {
            if chat_ids.len() > 200
                || chat_ids.iter().any(|id| {
                    id.trim().is_empty() || id.len() > 512 || id.chars().any(char::is_control)
                })
            {
                return Err(AppError::new(
                    "invalid_chat_ids",
                    "A lista de conversas para consultar o estado de leitura está inválida.",
                ));
            }
            let mut remaining = chat_ids.into_iter().collect::<HashSet<_>>();
            let mut next_link = None;
            let mut states = Vec::with_capacity(remaining.len());
            for _ in 0..MAX_UNREAD_CHAT_PAGES {
                let url = match next_link.as_deref() {
                    Some(link) => {
                        validate_graph_cursor(link, "/me/chats")?;
                        link.to_owned()
                    }
                    None => graph_chat_unread_list_url()?,
                };
                let page: ODataPage<GraphChat> = self.get_json(&url, "Chat.ReadBasic").await?;
                for chat in page.value {
                    if remaining.remove(&chat.id) {
                        states.push(ChatUnreadState {
                            chat_id: chat.id.clone(),
                            is_unread: chat.unread_state(&current_user_id),
                        });
                    }
                }
                if remaining.is_empty() {
                    break;
                }
                let Some(link) = page.next_link else { break };
                if validate_graph_cursor(&link, "/me/chats").is_err() {
                    break;
                }
                next_link = Some(link);
            }
            Ok(states)
        })
    }

    fn chat_members(&self, chat_id: String) -> RemoteFuture<'_, Vec<ChatMember>> {
        Box::pin(async move {
            if chat_id.trim().is_empty()
                || chat_id.len() > 512
                || chat_id.chars().any(char::is_control)
            {
                return Err(AppError::new(
                    "invalid_chat_id",
                    "O identificador da conversa é inválido.",
                ));
            }
            // ChatSvc thread IDs (19:...@thread.v2) are private Teams IDs;
            // Graph /chats/{id}/members does not resolve them. Read the same
            // thread roster endpoint as Tauri's ChatListing::thread.
            let mut url = Url::parse(CHAT_SERVICE_ROOT)
                .map_err(|_| AppError::new("teams_chat_url", "O endereço do Teams é inválido."))?;
            {
                let mut segments = url.path_segments_mut().map_err(|_| {
                    AppError::new("teams_chat_url", "O endereço do Teams é inválido.")
                })?;
                segments.pop_if_empty();
                segments.pop(); // conversations
                segments.pop(); // ME
                segments.pop(); // users
                segments.push("threads").push(&chat_id);
            }
            url.query_pairs_mut()
                .append_pair("view", "msnp24Equivalent");
            let body = self
                .get_chat_service_json(url.as_str(), "carregar participantes")
                .await?;
            let values = body["members"].as_array().ok_or_else(|| {
                AppError::new(
                    "teams_members",
                    "O serviço de conversas do Teams retornou uma lista de participantes inválida.",
                )
            })?;
            let mut members = values
                .iter()
                .filter_map(|member| {
                    let id = member["id"].as_str()?;
                    let user_id = id.strip_prefix("8:orgid:")?;
                    Some(ChatMember {
                        id: Some(id.to_owned()),
                        user_id: Some(user_id.to_ascii_lowercase()),
                        display_name: member["displayName"].as_str().map(str::to_owned),
                        email: None,
                        roles: member["role"]
                            .as_str()
                            .filter(|role| role.eq_ignore_ascii_case("admin"))
                            .map(|_| vec!["owner".to_owned()])
                            .unwrap_or_default(),
                    })
                })
                .collect::<Vec<_>>();
            let names = self
                .chat_service_profile_names(
                    members
                        .iter()
                        .filter_map(|member| member.user_id.clone())
                        .collect(),
                )
                .await;
            for member in &mut members {
                if let Some(id) = member.user_id.as_deref()
                    && let Some(name) = names.get(&id.to_ascii_lowercase())
                {
                    member.display_name = Some(name.clone());
                }
            }
            Ok(members)
        })
    }

    fn send_message(&self, chat_id: String, content: String) -> RemoteFuture<'_, Message> {
        Box::pin(async move {
            self.send_graph_text(
                &chat_id,
                vec![OutgoingBlock::Text {
                    text: content,
                    mentions: Vec::new(),
                }],
                false,
            )
            .await
        })
    }

    fn send_rich_message(
        &self,
        chat_id: String,
        blocks: Vec<OutgoingBlock>,
        is_important: bool,
    ) -> RemoteFuture<'_, Message> {
        Box::pin(async move {
            if blocks
                .iter()
                .any(|block| matches!(block, OutgoingBlock::File { .. }))
            {
                self.send_graph_file_message(&chat_id, blocks, is_important)
                    .await
            } else {
                self.send_graph_text(&chat_id, blocks, is_important).await
            }
        })
    }

    fn latest_messages(
        &self,
        chat_id: String,
        current_user_id: String,
    ) -> RemoteFuture<'_, RemoteMessagePage> {
        Box::pin(async move {
            match self
                .chat_service_messages_page(&chat_id, &current_user_id, None)
                .await
            {
                Ok(chat_service_page)
                    if chat_service_page.messages.len() >= CHAT_PAGE_SIZE
                        || chat_service_page.next_link.is_some() =>
                {
                    Ok(chat_service_page)
                }
                Ok(mut chat_service_page) => {
                    match self.graph_messages_page(&chat_id, &current_user_id).await {
                        Ok(graph_page) if !graph_page.messages.is_empty() => {
                            let mut seen = chat_service_page
                                .messages
                                .iter()
                                .map(|message| message.id.clone())
                                .collect::<std::collections::HashSet<_>>();
                            chat_service_page.messages.extend(
                                graph_page
                                    .messages
                                    .into_iter()
                                    .filter(|message| seen.insert(message.id.clone())),
                            );
                            chat_service_page.next_link =
                                graph_page.next_link.or(chat_service_page.next_link);
                        }
                        _ => {}
                    }
                    Ok(chat_service_page)
                }
                Err(chat_service_error) => self
                    .graph_messages_page(&chat_id, &current_user_id)
                    .await
                    .or(Err(chat_service_error)),
            }
        })
    }

    fn older_messages(
        &self,
        next_link: String,
        chat_id: String,
        current_user_id: String,
    ) -> RemoteFuture<'_, RemoteMessagePage> {
        Box::pin(async move {
            if let Some(cursor) = next_link.strip_prefix(CHAT_MESSAGE_CURSOR_PREFIX) {
                return self
                    .chat_service_messages_page(&chat_id, &current_user_id, Some(cursor))
                    .await;
            }
            let route = format!("/chats/{}/messages", urlencoding_segment(&chat_id));
            validate_graph_cursor(&next_link, &route)?;
            let page: ODataPage<GraphMessage> = self.get_json(&next_link, "Chat.Read").await?;
            let messages = page
                .value
                .into_iter()
                .map(|message| message.into_domain(&chat_id, &current_user_id))
                .collect();
            let next_link = page
                .next_link
                .filter(|link| validate_graph_cursor(link, &route).is_ok());
            Ok(RemoteMessagePage {
                messages,
                next_link,
            })
        })
    }
}
