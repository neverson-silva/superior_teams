use super::*;
use crate::domain::message_content::is_teams_card_attachment;
use crate::infrastructure::remote::message_content::recover_card_blocks;
use futures_util::StreamExt;

fn restore_missing_card_attachments(current: &mut Message, remote: Message) -> usize {
    if current.delivery_state != "sent"
        || remote.delivery_state != "sent"
        || !same_provider_message(current, &remote)
        || current
            .content
            .attachments
            .iter()
            .any(is_teams_card_attachment)
    {
        return 0;
    }
    // ChatSvc's epoch-millisecond IDs can differ from Graph message IDs.
    // Match cross-provider details by sender, arrival time, and body when the
    // exact provider id is not shared.
    let cards = remote
        .content
        .attachments
        .into_iter()
        .filter(is_teams_card_attachment)
        .collect::<Vec<_>>();
    let restored = cards.len();
    current.content.attachments.extend(cards);
    recover_card_blocks(&mut current.content);
    restored
}

#[derive(Default)]
struct CardAttachmentRecoveryStats {
    pending_before: usize,
    pending_after: usize,
    detail_requests: usize,
    detail_successes: usize,
    detail_cards: usize,
    detail_errors: usize,
    detail_timeouts: usize,
    restored: usize,
    unresolved: usize,
    error_codes: std::collections::BTreeMap<String, usize>,
}

impl CardAttachmentRecoveryStats {
    fn error_summary(&self) -> String {
        self.error_codes
            .iter()
            .map(|(code, count)| format!("{code}:{count}"))
            .collect::<Vec<_>>()
            .join(",")
    }
}

async fn recover_pending_chat_service_cards(
    startup_data: &StartupData,
    page: &mut RemoteMessagePage,
    chat_id: &str,
    current_user_id: &str,
) -> CardAttachmentRecoveryStats {
    let started = std::time::Instant::now();
    let deadline = started + std::time::Duration::from_secs(8);
    let pending = page
        .messages
        .iter()
        .enumerate()
        .filter(|(_, message)| needs_card_recovery(message))
        .map(|(index, message)| (index, message.id.clone()))
        .take(CHAT_PAGE_SIZE)
        .collect::<Vec<_>>();
    let mut stats = CardAttachmentRecoveryStats {
        pending_before: pending.len(),
        detail_requests: pending.len(),
        ..Default::default()
    };
    let details = futures_util::stream::iter(pending.into_iter().map(|(index, message_id)| {
        let startup_data = startup_data.clone();
        let chat_id = chat_id.to_owned();
        let current_user_id = current_user_id.to_owned();
        async move {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return (index, Err(None));
            }
            let result = tokio::time::timeout(
                remaining,
                startup_data.chat_service_message_details(&chat_id, &message_id, &current_user_id),
            )
            .await
            .map_err(|_| None)
            .and_then(|result| result.map_err(Some));
            (index, result)
        }
    }))
    .buffer_unordered(6)
    .collect::<Vec<_>>()
    .await;

    for (index, result) in details {
        match result {
            Ok(Some(message)) => {
                stats.detail_successes += 1;
                let card_count = message
                    .content
                    .attachments
                    .iter()
                    .filter(|attachment| is_teams_card_attachment(attachment))
                    .count();
                stats.detail_cards += card_count;
                let restored = restore_missing_card_attachments(&mut page.messages[index], message);
                stats.restored += restored;
                stats.unresolved += usize::from(card_count == 0 || restored == 0);
            }
            Ok(None) => stats.unresolved += 1,
            Err(Some(error)) => {
                stats.detail_errors += 1;
                *stats.error_codes.entry(error.code).or_default() += 1;
            }
            Err(None) => stats.detail_timeouts += 1,
        }
    }
    stats.pending_after = page
        .messages
        .iter()
        .filter(|message| needs_card_recovery(message))
        .count();
    stats
}

fn same_provider_sender(left: &str, right: &str) -> bool {
    if same_user(left, right) {
        return true;
    }
    // ChatSvc exposes app identities as `28:<app-id>`, while Graph's
    // `from.application.id` is the bare app id. Compare these only when one
    // side carries the application namespace.
    let left_application = left
        .get(..3)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("28:"));
    let right_application = right
        .get(..3)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("28:"));
    if left_application == right_application {
        return false;
    }
    fn bare_id(id: &str) -> &str {
        let id = id.trim();
        if id
            .get(..3)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("28:"))
        {
            &id[3..]
        } else if id
            .get(..8)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("8:orgid:"))
        {
            &id[8..]
        } else {
            id
        }
    }
    let left_id = bare_id(left);
    let right_id = bare_id(right);
    !left_id.is_empty() && left_id.eq_ignore_ascii_case(right_id)
}

fn same_provider_message(current: &Message, graph: &Message) -> bool {
    if current.id == graph.id {
        return true;
    }
    if let (Some(left), Some(right)) = (current.sender_id.as_deref(), graph.sender_id.as_deref())
        && !same_provider_sender(left, right)
    {
        return false;
    }
    let (Some(current_time), Some(graph_time)) = (
        chrono::DateTime::parse_from_rfc3339(&current.created_at).ok(),
        chrono::DateTime::parse_from_rfc3339(&graph.created_at).ok(),
    ) else {
        return false;
    };
    if (current_time.timestamp_millis() - graph_time.timestamp_millis()).abs() > 2_000 {
        return false;
    }
    let current_text = recovery_text(&current.body);
    let graph_text = recovery_text(&graph.body);
    current_text.is_empty()
        || graph_text.is_empty()
        || current_text.contains(&graph_text)
        || graph_text.contains(&current_text)
}

fn recovery_text(body: &str) -> String {
    let flattened = plain_text_with_inline_emoji(body)
        .chars()
        .filter(|character| !character.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect::<Vec<_>>();
    if flattened.len() >= 8
        && flattened.len() % 2 == 0
        && flattened[..flattened.len() / 2] == flattened[flattened.len() / 2..]
    {
        flattened[..flattened.len() / 2].iter().copied().collect()
    } else {
        flattened.into_iter().collect()
    }
}

fn needs_card_recovery(message: &Message) -> bool {
    message.delivery_state == "sent"
        && message
            .content
            .needs_card_attachment_recovery(&message.body)
}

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
                    .list_chat_service_page(&current_user_id, next_link.as_deref(), true)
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

    fn startup_chat_page(&self, current_user_id: String) -> RemoteFuture<'_, RemoteChatPage> {
        Box::pin(async move {
            match self
                .list_chat_service_page(&current_user_id, None, false)
                .await
            {
                Ok(page) if !page.conversations.is_empty() || page.next_link.is_some() => Ok(page),
                Ok(page) => resolve_empty_chat_service_page(
                    page,
                    self.list_graph_chats_page(&current_user_id).await,
                ),
                Err(error) => match self.list_graph_chats_page(&current_user_id).await {
                    Ok(page) if !page.conversations.is_empty() => Ok(page),
                    _ => Err(error),
                },
            }
        })
    }

    fn search_chat_messages(
        &self,
        query: String,
        offset: usize,
    ) -> RemoteFuture<'_, ChatMessageSearchPage> {
        Box::pin(async move {
            let query = query.trim();
            if query.is_empty()
                || query.chars().count() > 256
                || query.chars().any(char::is_control)
            {
                return Err(AppError::new(
                    "search_query_invalid",
                    "A pesquisa está vazia ou contém caracteres inválidos.",
                ));
            }
            if offset > 10_000 {
                return Err(AppError::new(
                    "search_offset_invalid",
                    "A busca chegou ao limite de páginas disponíveis.",
                ));
            }
            const PAGE_SIZE: usize = 25;
            let response: Value = self
                .post_json(
                    "/search/query",
                    json!({
                        "requests": [{
                            "entityTypes": ["chatMessage"],
                            "query": { "queryString": query },
                            "from": offset,
                            "size": PAGE_SIZE
                        }]
                    }),
                    "Chat.Read",
                )
                .await?;
            let Some(container) = response
                .pointer("/value/0/hitsContainers/0")
                .and_then(Value::as_object)
            else {
                return Ok(ChatMessageSearchPage {
                    items: Vec::new(),
                    next_offset: None,
                });
            };
            let raw_hits = container
                .get("hits")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let more = container
                .get("moreResultsAvailable")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let next_offset = (more && !raw_hits.is_empty())
                .then_some(offset.saturating_add(raw_hits.len()))
                .filter(|next| *next <= 10_000);
            let items = raw_hits
                .iter()
                .filter_map(|hit| {
                    let resource = hit.get("resource")?;
                    let message_id = resource.get("id")?.as_str()?.trim();
                    let chat_id = resource.get("chatId")?.as_str()?.trim();
                    if message_id.is_empty()
                        || message_id.len() > 512
                        || message_id.chars().any(char::is_control)
                        || chat_id.is_empty()
                        || chat_id.len() > 512
                        || chat_id.chars().any(char::is_control)
                    {
                        return None;
                    }
                    let sender_name = resource
                        .pointer("/from/emailAddress/name")
                        .and_then(Value::as_str)
                        .or_else(|| {
                            resource
                                .pointer("/from/emailAddress/address")
                                .and_then(Value::as_str)
                        })
                        .unwrap_or("Microsoft Teams")
                        .to_owned();
                    Some(ChatMessageSearchResult {
                        message_id: message_id.to_owned(),
                        chat_id: chat_id.to_owned(),
                        summary: hit
                            .get("summary")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                        sender_name,
                        created_at: resource
                            .get("createdDateTime")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                    })
                })
                .collect();
            Ok(ChatMessageSearchPage { items, next_offset })
        })
    }

    fn search_message_context(
        &self,
        chat_id: String,
        message_id: String,
        current_user_id: String,
    ) -> RemoteFuture<'_, Vec<Message>> {
        Box::pin(async move {
            if chat_id.trim().is_empty()
                || chat_id.len() > 512
                || chat_id.chars().any(char::is_control)
                || message_id.trim().is_empty()
                || message_id.len() > 512
                || message_id.chars().any(char::is_control)
            {
                return Err(AppError::new(
                    "message_context_invalid",
                    "A mensagem selecionada é inválida.",
                ));
            }
            let path = format!(
                "/chats/{}/messages/{}",
                urlencoding_segment(&chat_id),
                urlencoding_segment(&message_id)
            );
            let graph_message: GraphMessage = self.get_json(&path, "Chat.Read").await?;
            if graph_message.id != message_id {
                return Err(AppError::new(
                    "message_context_missing",
                    "O Teams retornou uma mensagem diferente da selecionada.",
                ));
            }
            Ok(vec![graph_message.into_domain(&chat_id, &current_user_id)])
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
                if let Some(next_token) = if !refreshed {
                    self.auth
                        .retry_token_for_http_challenge(
                            response.status(),
                            response.headers(),
                            CHAT_SECTIONS_RESOURCE,
                            CHAT_SECTIONS_SCOPE,
                        )
                        .await
                        .map_err(auth_app_error)?
                } else {
                    None
                } {
                    refreshed = true;
                    token = next_token;
                    continue;
                }
                break response;
            };
            let status = response.status();
            self.auth.note_unrecovered_auth_status(status);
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
            let picture_value = body
                .pointer("/threadProperties/picture")
                .or_else(|| body.pointer("/properties/picture"))
                .or_else(|| body.get("picture"));
            let avatar_photo_metadata_known = picture_value.is_some();
            let picture = picture_value.cloned().unwrap_or(Value::Null);
            let record = serde_json::json!({
                "id": chat_id,
                "avatarPhotoMetadataKnown": avatar_photo_metadata_known,
                "threadProperties": {
                    "productThreadType": thread_type,
                    "topic": body["title"],
                    "createdat": body["createdAt"],
                    "picture": picture,
                    "hidden": body.pointer("/threadProperties/hidden"),
                },
                "properties": body["properties"],
                "members": body["members"],
                "lastMessage": body["lastMessage"],
                "lastMessageTimeUtc": body["lastMessageTimeUtc"],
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
                    let user_id = if id
                        .get(..8)
                        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("8:orgid:"))
                    {
                        id[8..].to_ascii_lowercase()
                    } else if id
                        .get(..3)
                        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("28:"))
                    {
                        id.to_ascii_lowercase()
                    } else {
                        return None;
                    };
                    Some(ChatMember {
                        id: Some(id.to_owned()),
                        user_id: Some(user_id),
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
            let mut page = match self
                .chat_service_messages_page(&chat_id, &current_user_id, None, CHAT_PAGE_SIZE)
                .await
            {
                Ok(page) => page,
                Err(chat_service_error) => self
                    .graph_messages_page(&chat_id, &current_user_id)
                    .await
                    .or(Err(chat_service_error))?,
            };
            let fill_sparse_page = page.messages.len() < CHAT_PAGE_SIZE && page.next_link.is_none();
            let recover_cards = page.messages.iter().any(needs_card_recovery);
            if !fill_sparse_page && !recover_cards {
                return Ok(page);
            }
            let pending_before = page
                .messages
                .iter()
                .filter(|message| needs_card_recovery(message))
                .count();
            let recovery_started = std::time::Instant::now();
            if recover_cards {
                // Graph chatMessage reads need delegated Chat.Read, which is
                // not part of the Teams token in this tenant. Fetch the
                // authoritative message through the same ChatSvc detail route
                // used by the Tauri client instead of retrying a known 403.
                let stats =
                    recover_pending_chat_service_cards(self, &mut page, &chat_id, &current_user_id)
                        .await;
                let error_summary = stats.error_summary();
                eprintln!(
                    "[chat-card-recovery] source=chat_service pending_before={} pending_after={} detail_requests={} detail_successes={} detail_cards={} detail_errors={} detail_error_codes={} detail_timeouts={} restored={} unresolved={} elapsed_ms={}",
                    stats.pending_before,
                    stats.pending_after,
                    stats.detail_requests,
                    stats.detail_successes,
                    stats.detail_cards,
                    stats.detail_errors,
                    if error_summary.is_empty() {
                        "none"
                    } else {
                        &error_summary
                    },
                    stats.detail_timeouts,
                    stats.restored,
                    stats.unresolved,
                    recovery_started.elapsed().as_millis()
                );
                crate::startup_trace::event(
                    "chat.card_attachment_recovery",
                    crate::startup_trace::generation(),
                    "chat-service-message-details",
                    &format!(
                        "source=chat_service pending_before={} pending_after={} detail_requests={} detail_successes={} detail_cards={} detail_errors={} detail_error_codes={} detail_timeouts={} restored={} unresolved={} elapsed_us={}",
                        stats.pending_before,
                        stats.pending_after,
                        stats.detail_requests,
                        stats.detail_successes,
                        stats.detail_cards,
                        stats.detail_errors,
                        if error_summary.is_empty() {
                            "none"
                        } else {
                            &error_summary
                        },
                        stats.detail_timeouts,
                        stats.restored,
                        stats.unresolved,
                        recovery_started.elapsed().as_micros()
                    ),
                );
                // A ChatSvc detail route is the source of record for these
                // payloads. Do not follow it with a Graph page request: the
                // tenant rejects Graph Chat.Read and the extra 6 s timeout
                // made opening bot conversations needlessly slow.
                return Ok(page);
            }
            // Local history is already published before this remote refresh.
            // Keep sparse-page reconciliation bounded without holding the
            // first chat-list or conversation frame.
            let page_timeout = if recover_cards { 6 } else { 2 };
            let total_timeout = if recover_cards { 8 } else { 2 };
            let deadline = recovery_started + std::time::Duration::from_secs(total_timeout);
            let graph_page = tokio::time::timeout(
                std::time::Duration::from_secs(page_timeout),
                self.graph_messages_page(&chat_id, &current_user_id),
            )
            .await;
            match graph_page {
                Ok(Ok(graph_page)) => {
                    let graph_message_count = graph_page.messages.len();
                    let graph_card_count = graph_page
                        .messages
                        .iter()
                        .map(|message| {
                            message
                                .content
                                .attachments
                                .iter()
                                .filter(|attachment| is_teams_card_attachment(attachment))
                                .count()
                        })
                        .sum::<usize>();
                    let mut matched = std::collections::HashSet::new();
                    let mut matched_message_count = 0usize;
                    let mut recovered_card_count = 0usize;
                    let mut ambiguous_match_count = 0usize;
                    let mut sparse_message_count = 0usize;
                    let mut detail_requests = 0usize;
                    let mut detail_successes = 0usize;
                    let mut detail_card_count = 0usize;
                    let mut detail_errors = 0usize;
                    let mut detail_timeouts = 0usize;
                    let mut detail_error_codes = std::collections::BTreeMap::<String, usize>::new();
                    for mut message in graph_page.messages {
                        let exact = page
                            .messages
                            .iter()
                            .enumerate()
                            .filter(|(_, current)| {
                                current.id == message.id && !matched.contains(&current.id)
                            })
                            .map(|(index, _)| index)
                            .collect::<Vec<_>>();
                        let candidates = if exact.is_empty() {
                            page.messages
                                .iter()
                                .enumerate()
                                .filter(|(_, current)| {
                                    !matched.contains(&current.id)
                                        && same_provider_message(current, &message)
                                })
                                .map(|(index, _)| index)
                                .collect::<Vec<_>>()
                        } else {
                            exact
                        };
                        if candidates.len() == 1 {
                            let index = candidates[0];
                            matched_message_count += 1;
                            let current_needs_card = needs_card_recovery(&page.messages[index]);
                            let graph_has_card = message
                                .content
                                .attachments
                                .iter()
                                .any(is_teams_card_attachment);
                            if current_needs_card && !graph_has_card && detail_requests < 16 {
                                let remaining =
                                    deadline.saturating_duration_since(std::time::Instant::now());
                                if !remaining.is_zero() {
                                    detail_requests += 1;
                                    let graph_message_id = message.id.clone();
                                    match tokio::time::timeout(
                                        remaining,
                                        self.graph_message_details(
                                            &chat_id,
                                            &graph_message_id,
                                            &current_user_id,
                                        ),
                                    )
                                    .await
                                    {
                                        Ok(Ok(detail)) => {
                                            detail_successes += 1;
                                            detail_card_count += detail
                                                .content
                                                .attachments
                                                .iter()
                                                .filter(|attachment| {
                                                    is_teams_card_attachment(attachment)
                                                })
                                                .count();
                                            message = detail;
                                        }
                                        Ok(Err(error)) => {
                                            detail_errors += 1;
                                            *detail_error_codes.entry(error.code).or_default() += 1;
                                        }
                                        Err(_) => detail_timeouts += 1,
                                    }
                                }
                            }
                            recovered_card_count += restore_missing_card_attachments(
                                &mut page.messages[index],
                                message,
                            );
                            matched.insert(page.messages[index].id.clone());
                        } else if candidates.len() > 1 {
                            ambiguous_match_count += 1;
                        } else if fill_sparse_page {
                            page.messages.push(message);
                            sparse_message_count += 1;
                        }
                    }
                    if fill_sparse_page {
                        page.next_link = graph_page.next_link.or(page.next_link);
                    }
                    let pending_after = page
                        .messages
                        .iter()
                        .filter(|message| needs_card_recovery(message))
                        .count();
                    let detail_error_summary = detail_error_codes
                        .iter()
                        .map(|(code, count)| format!("{code}:{count}"))
                        .collect::<Vec<_>>()
                        .join(",");
                    if recover_cards {
                        eprintln!(
                            "[chat-card-recovery] result=ok pending_before={pending_before} pending_after={pending_after} graph_messages={graph_message_count} graph_cards={graph_card_count} matched={matched_message_count} detail_requests={detail_requests} detail_successes={detail_successes} detail_cards={detail_card_count} detail_errors={detail_errors} detail_error_codes={} detail_timeouts={detail_timeouts} restored={recovered_card_count} ambiguous={ambiguous_match_count} elapsed_ms={}",
                            if detail_error_summary.is_empty() {
                                "none"
                            } else {
                                &detail_error_summary
                            },
                            recovery_started.elapsed().as_millis()
                        );
                    }
                    crate::startup_trace::event(
                        "chat.card_attachment_recovery",
                        crate::startup_trace::generation(),
                        "latest-messages",
                        &format!(
                            "result=ok pending_before={pending_before} pending_after={pending_after} graph_messages={graph_message_count} graph_cards={graph_card_count} matched={matched_message_count} detail_requests={detail_requests} detail_successes={detail_successes} detail_cards={detail_card_count} detail_errors={detail_errors} detail_error_codes={} detail_timeouts={detail_timeouts} restored={recovered_card_count} ambiguous={ambiguous_match_count} sparse_added={sparse_message_count} elapsed_us={}",
                            if detail_error_summary.is_empty() {
                                "none"
                            } else {
                                &detail_error_summary
                            },
                            recovery_started.elapsed().as_micros()
                        ),
                    );
                }
                Ok(Err(error)) => {
                    eprintln!(
                        "[chat-card-recovery] result=error pending_before={pending_before} code={} elapsed_ms={}",
                        error.code,
                        recovery_started.elapsed().as_millis()
                    );
                    crate::startup_trace::event(
                        "chat.card_attachment_recovery",
                        crate::startup_trace::generation(),
                        "latest-messages",
                        &format!(
                            "result=error pending_before={pending_before} code={} elapsed_us={}",
                            error.code,
                            recovery_started.elapsed().as_micros()
                        ),
                    );
                }
                Err(_) => {
                    eprintln!(
                        "[chat-card-recovery] result=timeout pending_before={pending_before} page_timeout_seconds={page_timeout} total_timeout_seconds={total_timeout} elapsed_ms={}",
                        recovery_started.elapsed().as_millis()
                    );
                    crate::startup_trace::event(
                        "chat.card_attachment_recovery",
                        crate::startup_trace::generation(),
                        "latest-messages",
                        &format!(
                            "result=timeout pending_before={pending_before} page_timeout_seconds={page_timeout} total_timeout_seconds={total_timeout} elapsed_us={}",
                            recovery_started.elapsed().as_micros()
                        ),
                    );
                }
            }
            Ok(page)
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
                let mut page = self
                    .chat_service_messages_page(
                        &chat_id,
                        &current_user_id,
                        Some(cursor),
                        CHAT_PAGE_SIZE,
                    )
                    .await?;
                if page.messages.iter().any(needs_card_recovery) {
                    let started = std::time::Instant::now();
                    let stats = recover_pending_chat_service_cards(
                        self,
                        &mut page,
                        &chat_id,
                        &current_user_id,
                    )
                    .await;
                    let error_summary = stats.error_summary();
                    crate::startup_trace::event(
                        "chat.card_attachment_recovery",
                        crate::startup_trace::generation(),
                        "older-chat-service-message-details",
                        &format!(
                            "source=chat_service pending_before={} pending_after={} detail_requests={} detail_successes={} detail_cards={} detail_errors={} detail_error_codes={} detail_timeouts={} restored={} unresolved={} elapsed_us={}",
                            stats.pending_before,
                            stats.pending_after,
                            stats.detail_requests,
                            stats.detail_successes,
                            stats.detail_cards,
                            stats.detail_errors,
                            if error_summary.is_empty() {
                                "none"
                            } else {
                                &error_summary
                            },
                            stats.detail_timeouts,
                            stats.restored,
                            stats.unresolved,
                            started.elapsed().as_micros()
                        ),
                    );
                }
                return Ok(page);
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

#[cfg(test)]
mod card_recovery_tests {
    use super::*;

    fn chat_service_message() -> Message {
        let body = "Mensagem do aplicativoMensagem do aplicativo";
        let mut content = crate::domain::message_content::MessageContent {
            blocks: vec![crate::domain::message_content::MessageBlock::Text {
                text: body.to_owned(),
            }],
            ..Default::default()
        };
        crate::infrastructure::remote::message_content::mark_card_attachment_pending(&mut content);
        Message {
            id: "chat-service-epoch-id".into(),
            chat_id: "local-chat-key".into(),
            sender_id: Some("28:app-guid".into()),
            sender_name: "Comunicados".into(),
            body: "Mensagem do aplicativo".into(),
            created_at: "2026-12-11T12:00:00Z".into(),
            is_mine: false,
            delivery_state: "sent".into(),
            read_receipt_state: None,
            is_important: false,
            is_urgent: false,
            reactions: Vec::new(),
            content,
            modified_at: None,
        }
    }

    #[test]
    fn graph_application_message_restores_card_from_chat_service_fallback() {
        let mut current = chat_service_message();
        assert!(current.content.card_attachment_pending);
        assert_eq!(current.content.blocks.len(), 1);

        let attachment = serde_json::json!({
            "id": "fixture-card",
            "contentType": "application/vnd.microsoft.card.adaptive",
            "content": {
                "type": "AdaptiveCard",
                "version": "1.4",
                "body": [
                    {"type": "TextBlock", "text": "Aviso estruturado", "weight": "Bolder"},
                    {"type": "TextBlock", "text": "Corpo completo do comunicado."}
                ],
                "actions": [
                    {"type": "Action.OpenUrl", "title": "Abrir", "url": "https://example.com"}
                ]
            }
        });
        let graph = GraphMessage {
            id: "graph-message-id".into(),
            created_date_time: Some("2026-12-11T12:00:00Z".into()),
            last_modified_date_time: None,
            deleted_date_time: None,
            from: Some(GraphFrom {
                user: None,
                application: Some(GraphApplication {
                    id: Some("app-guid".into()),
                    display_name: Some("Comunicados".into()),
                }),
            }),
            body: Some(GraphBody {
                content: Some("Mensagem do aplicativo".into()),
                content_type: Some("text".into()),
            }),
            message_type: None,
            importance: None,
            event_detail: None,
            attachments: Some(vec![attachment.clone()]),
            mentions: Some(Vec::new()),
            reactions: Vec::new(),
        }
        .into_domain("local-chat-key", "current-user");

        assert_eq!(graph.sender_id.as_deref(), Some("app-guid"));
        assert_eq!(graph.sender_name, "Comunicados");
        assert!(same_provider_sender("28:app-guid", "app-guid"));
        assert_eq!(restore_missing_card_attachments(&mut current, graph), 1);
        assert!(!current.content.card_attachment_pending);
        assert!(current.content.attachments.contains(&attachment));
        assert!(current.content.blocks.iter().any(|block| matches!(
            block,
            crate::domain::message_content::MessageBlock::Card { title, .. }
                if title == "Aviso estruturado"
        )));
    }
}
