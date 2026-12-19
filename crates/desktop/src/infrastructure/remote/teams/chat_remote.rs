use super::chat_service_messages::ChatServiceMutationResponse;
use super::*;
use crate::domain::message::CreateChatInput;
use crate::domain::message_content::is_teams_card_attachment;
use crate::infrastructure::remote::message_content::recover_card_blocks;
use crate::startup_trace::TraceHttpRequest as _;
use futures_util::{StreamExt, stream};

async fn graph_search_hits(
    data: &StartupData,
    entity_type: &str,
    query: &str,
    offset: usize,
    permission: &str,
) -> Result<(Vec<Value>, Option<usize>), AppError> {
    const PAGE_SIZE: usize = 25;
    let response: Value = data
        .post_json_with_prefer(
            "/search/query",
            json!({
                "requests": [{
                    "entityTypes": [entity_type],
                    "query": { "queryString": query },
                    "from": offset,
                    "size": PAGE_SIZE
                }]
            }),
            permission,
            "include-unknown-enum-members",
        )
        .await?;
    let Some(container) = response
        .pointer("/value/0/hitsContainers/0")
        .and_then(Value::as_object)
    else {
        return Ok((Vec::new(), None));
    };
    let hits = container
        .get("hits")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let more = container
        .get("moreResultsAvailable")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let next = (more && !hits.is_empty())
        .then_some(offset.saturating_add(hits.len()))
        .filter(|next| *next <= 10_000);
    Ok((hits, next))
}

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

fn validate_chat_service_id(value: &str, field: &str) -> Result<(), AppError> {
    if value.trim().is_empty() || value.len() > 512 || value.chars().any(char::is_control) {
        return Err(AppError::new(
            "teams_chat_id_invalid",
            format!("O identificador de {field} é inválido."),
        ));
    }
    Ok(())
}

fn canonical_directory_id(value: &str) -> Option<String> {
    let parsed = uuid::Uuid::parse_str(value.trim()).ok()?;
    (!parsed.is_nil()).then(|| parsed.to_string())
}

fn chat_service_member_id(value: &str) -> Result<String, AppError> {
    let value = value.trim();
    let id = value
        .get(..8)
        .filter(|prefix| prefix.eq_ignore_ascii_case("8:orgid:"))
        .map(|_| &value[8..])
        .unwrap_or(value);
    let id = canonical_directory_id(id).ok_or_else(|| {
        AppError::new(
            "chat_member_invalid",
            "O identificador do participante não é válido para o Teams.",
        )
    })?;
    Ok(format!("8:orgid:{id}"))
}

fn chat_service_threads_url() -> Result<Url, AppError> {
    let mut url = Url::parse(CHAT_SERVICE_ROOT)
        .map_err(|_| AppError::new("teams_chat_url", "O endereço do Teams é inválido."))?;
    url.path_segments_mut()
        .map_err(|_| AppError::new("teams_chat_url", "O endereço do Teams é inválido."))?
        .pop()
        .pop()
        .pop()
        .push("threads");
    Ok(url)
}

fn chat_service_property_url(chat_id: &str, property: &str) -> Result<String, AppError> {
    validate_chat_service_id(chat_id, "chat")?;
    if property.is_empty() || !property.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return Err(AppError::new(
            "teams_chat_property_invalid",
            "A propriedade da conversa é inválida.",
        ));
    }
    let mut url = Url::parse(CHAT_SERVICE_ROOT)
        .map_err(|_| AppError::new("teams_chat_url", "O endereço do Teams é inválido."))?;
    url.path_segments_mut()
        .map_err(|_| AppError::new("teams_chat_url", "O endereço do Teams é inválido."))?
        .push(chat_id)
        .push("properties");
    url.query_pairs_mut().append_pair("name", property);
    Ok(url.to_string())
}

fn chat_service_thread_member_url(chat_id: &str, member_id: &str) -> Result<String, AppError> {
    validate_chat_service_id(chat_id, "chat")?;
    let mut url = chat_service_threads_url()?;
    url.path_segments_mut()
        .map_err(|_| AppError::new("teams_chat_url", "O endereço do Teams é inválido."))?
        .push(chat_id)
        .push("members")
        .push(member_id);
    Ok(url.to_string())
}

fn directory_address(value: &str) -> Result<String, AppError> {
    let value = value.trim();
    let Some((local, domain)) = value.split_once('@') else {
        return Err(AppError::new(
            "invalid_chat_recipient",
            "Informe um e-mail ou UPN válido para cada participante.",
        ));
    };
    if value.len() > 256
        || local.is_empty()
        || domain.is_empty()
        || domain.contains('@')
        || value.chars().any(|character| {
            character.is_whitespace()
                || character.is_control()
                || matches!(character, '\'' | '"' | '/' | '\\' | '?' | '&' | '=' | ';')
        })
    {
        return Err(AppError::new(
            "invalid_chat_recipient",
            "Informe um e-mail ou UPN válido para cada participante.",
        ));
    }
    Ok(value.to_owned())
}

fn created_thread_id(reply: &ChatServiceMutationResponse) -> Option<String> {
    fn parse_candidate(value: &str) -> Option<String> {
        let value = value.trim();
        if value.starts_with("19:") {
            return (value.len() <= 512 && !value.chars().any(char::is_control))
                .then(|| value.to_owned());
        }
        let final_segment = value.split('?').next()?.rsplit('/').next()?;
        let decoded = percent_encoding::percent_decode_str(final_segment)
            .decode_utf8()
            .ok()?;
        (decoded.starts_with("19:")
            && decoded.len() <= 512
            && !decoded.chars().any(char::is_control))
        .then(|| decoded.into_owned())
    }

    [
        reply.body.get("id").and_then(Value::as_str),
        reply.body.get("threadId").and_then(Value::as_str),
        reply.body.get("location").and_then(Value::as_str),
        reply.location.as_deref(),
    ]
    .into_iter()
    .flatten()
    .find_map(parse_candidate)
}

fn created_echo_test_thread_id(reply: &ChatServiceMutationResponse) -> Option<String> {
    let thread_id = created_thread_id(reply)?;
    if thread_id.len() > 2048
        || !thread_id.starts_with("19:")
        || !(thread_id.ends_with("@thread.v2") || thread_id.ends_with("@thread.skype"))
        || thread_id
            .chars()
            .any(|character| character.is_control() || character.is_whitespace())
    {
        return None;
    }
    if let Some(location) = reply.location.as_deref() {
        let threads = chat_service_threads_url().ok()?;
        let resolved = threads.join(location).ok()?;
        if resolved.scheme() != threads.scheme()
            || resolved.host_str() != threads.host_str()
            || resolved.port_or_known_default() != threads.port_or_known_default()
        {
            return None;
        }
        let prefix = format!("{}/", threads.path().trim_end_matches('/'));
        let suffix = resolved.path().strip_prefix(&prefix)?;
        let segment = suffix.split('/').next()?;
        let location_thread = percent_encoding::percent_decode_str(segment)
            .decode_utf8()
            .ok()?;
        if location_thread != thread_id {
            return None;
        }
    }
    Some(thread_id)
}

fn unread_bookmark_value(message: &Message, now_ms: i64) -> Result<String, AppError> {
    let message_id = message.id.trim();
    if message_id.is_empty()
        || message_id.len() > 128
        || message_id
            .chars()
            .any(|character| character.is_control() || character == ';')
    {
        return Err(AppError::new(
            "teams_message_id_invalid",
            "O identificador da mensagem para marcar como não lida é inválido.",
        ));
    }
    let arrived_at = DateTime::parse_from_rfc3339(&message.created_at)
        .map_err(|_| {
            AppError::new(
                "teams_message_time_invalid",
                "O horário da mensagem para marcar como não lida é inválido.",
            )
        })?
        .timestamp_millis();
    Ok(format!(
        "{};{now_ms};{message_id}",
        arrived_at.saturating_sub(1)
    ))
}

impl StartupData {
    async fn directory_user_for_address(&self, address: &str) -> Result<String, AppError> {
        let escaped = address.replace('\'', "''");
        let filter = format!("mail eq '{escaped}' or userPrincipalName eq '{escaped}'");
        let mut url = Url::parse(&format!("{GRAPH_ROOT}/users"))
            .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
        url.query_pairs_mut()
            .append_pair("$filter", &filter)
            .append_pair("$select", "id,mail,userPrincipalName")
            .append_pair("$top", "20");
        let mut next_url = Some(url.to_string());
        let mut matching_ids = HashSet::new();
        for page_index in 0..4 {
            let Some(current_url) = next_url.take() else {
                break;
            };
            if !current_url.starts_with(&format!("{GRAPH_ROOT}/users?")) {
                validate_graph_cursor(&current_url, "/users")?;
            }
            let page: ODataPage<GraphDirectoryUser> =
                self.get_json(&current_url, "User.ReadBasic.All").await?;
            for user in page.value {
                let address_matches = user
                    .mail
                    .as_deref()
                    .into_iter()
                    .chain(user.user_principal_name.as_deref())
                    .any(|candidate| candidate.eq_ignore_ascii_case(address));
                if address_matches && let Some(id) = canonical_directory_id(&user.id) {
                    matching_ids.insert(id);
                }
            }
            if let Some(link) = page.next_link {
                validate_graph_cursor(&link, "/users")?;
                if page_index == 3 {
                    return Err(AppError::new(
                        "chat_recipient_lookup_incomplete",
                        "A consulta ao diretório não terminou; tente novamente.",
                    ));
                }
                next_url = Some(link);
            }
        }
        match matching_ids.len() {
            1 => Ok(matching_ids.into_iter().next().unwrap_or_default()),
            0 => Err(AppError::new(
                "chat_recipient_not_found",
                "O Teams não encontrou esse participante no diretório.",
            )),
            _ => Err(AppError::new(
                "chat_recipient_ambiguous",
                "O endereço corresponde a mais de um participante no diretório.",
            )),
        }
    }

    async fn resolve_chat_recipient(&self, value: &str) -> Result<String, AppError> {
        if let Some(id) = canonical_directory_id(value) {
            return Ok(id);
        }
        let address = directory_address(value)?;
        self.directory_user_for_address(&address).await
    }

    async fn set_chat_service_property(
        &self,
        chat_id: &str,
        property: &str,
        value: Value,
        action: &str,
    ) -> Result<(), AppError> {
        let url = chat_service_property_url(chat_id, property)?;
        self.send_chat_service_json(
            reqwest::Method::PUT,
            &url,
            Some(json!({ (property): value })),
            action,
        )
        .await?;
        Ok(())
    }
}

impl MessageRemote for StartupData {
    fn pinned_chat_message_ids(&self, chat_id: String) -> RemoteFuture<'_, Vec<String>> {
        Box::pin(async move { self.chat_pinbar_message_ids(&chat_id).await })
    }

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
                .post_json_with_prefer(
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
                    "include-unknown-enum-members",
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

    fn search_people(
        &self,
        query: String,
        offset: usize,
    ) -> RemoteFuture<
        '_,
        crate::domain::search::GraphSearchPage<crate::domain::search::GraphPersonSearchResult>,
    > {
        Box::pin(async move {
            let (hits, next_offset) =
                graph_search_hits(self, "person", query.trim(), offset, "People.Read").await?;
            let mut seen = std::collections::HashSet::new();
            let items = hits
                .iter()
                .filter_map(|hit| {
                    let resource = hit.get("resource")?;
                    let display_name = resource
                        .get("displayName")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim();
                    if display_name.is_empty() || display_name.len() > 512 {
                        return None;
                    }
                    let email = resource
                        .pointer("/emailAddresses/0/address")
                        .and_then(Value::as_str)
                        .or_else(|| resource.get("emailAddress").and_then(Value::as_str))
                        .or_else(|| resource.get("mail").and_then(Value::as_str))
                        .unwrap_or_default()
                        .trim()
                        .to_owned();
                    let user_principal_name = resource
                        .get("userPrincipalName")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim()
                        .to_owned();
                    let id = resource
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim()
                        .to_owned();
                    let key = if !id.is_empty() {
                        id.to_lowercase()
                    } else if !user_principal_name.is_empty() {
                        user_principal_name.to_lowercase()
                    } else {
                        display_name.to_lowercase()
                    };
                    if !seen.insert(key) {
                        return None;
                    }
                    Some(crate::domain::search::GraphPersonSearchResult {
                        id,
                        display_name: display_name.to_owned(),
                        user_principal_name,
                        email,
                        job_title: resource
                            .get("jobTitle")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                        department: resource
                            .get("department")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                        company_name: resource
                            .get("companyName")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                    })
                })
                .collect();
            Ok(crate::domain::search::GraphSearchPage { items, next_offset })
        })
    }

    fn search_files(
        &self,
        query: String,
        offset: usize,
    ) -> RemoteFuture<
        '_,
        crate::domain::search::GraphSearchPage<crate::domain::search::GraphFileSearchResult>,
    > {
        Box::pin(async move {
            let (hits, next_offset) =
                graph_search_hits(self, "driveItem", query.trim(), offset, "Files.Read.All")
                    .await?;
            let mut seen = std::collections::HashSet::new();
            let items = hits
                .iter()
                .filter_map(|hit| {
                    let resource = hit.get("resource")?;
                    let file_name = resource
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim();
                    let web_url = resource
                        .get("webUrl")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim();
                    if file_name.is_empty() || web_url.is_empty() || file_name.len() > 1024 {
                        return None;
                    }
                    let id = resource
                        .get("id")
                        .and_then(Value::as_str)
                        .or_else(|| hit.get("hitId").and_then(Value::as_str))
                        .unwrap_or_default()
                        .trim()
                        .to_owned();
                    let key = if id.is_empty() { web_url } else { id.as_str() };
                    if !seen.insert(key.to_owned()) {
                        return None;
                    }
                    Some(crate::domain::search::GraphFileSearchResult {
                        id,
                        file_name: file_name.to_owned(),
                        web_url: web_url.to_owned(),
                        mime_type: resource
                            .pointer("/file/mimeType")
                            .and_then(Value::as_str)
                            .or_else(|| resource.get("mimeType").and_then(Value::as_str))
                            .unwrap_or_default()
                            .to_owned(),
                        owner: resource
                            .pointer("/createdBy/user/displayName")
                            .and_then(Value::as_str)
                            .or_else(|| {
                                resource
                                    .pointer("/lastModifiedBy/user/displayName")
                                    .and_then(Value::as_str)
                            })
                            .unwrap_or_default()
                            .to_owned(),
                        modified_at: resource
                            .get("lastModifiedDateTime")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                    })
                })
                .collect();
            Ok(crate::domain::search::GraphSearchPage { items, next_offset })
        })
    }

    fn commander_suggestions(
        &self,
        query: String,
        session_id: String,
    ) -> RemoteFuture<'_, crate::domain::search::CommanderSuggestions> {
        Box::pin(async move { StartupData::commander_suggestions(self, query, session_id).await })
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
            let message = self
                .chat_service_message_details(&chat_id, &message_id, &current_user_id)
                .await?
                .filter(|message| message.id == message_id)
                .ok_or_else(|| {
                    AppError::new(
                        "message_context_missing",
                        "A mensagem encontrada não está mais disponível no histórico desta conversa.",
                    )
                })?;
            Ok(vec![message])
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
                    .send_traced()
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
            let picture_values = [
                body.pointer("/threadProperties/picture"),
                body.pointer("/properties/picture"),
                body.get("picture"),
            ];
            // The detail endpoint can include a null placeholder in
            // threadProperties while the configured picture is present in
            // properties or at the response root. Prefer a usable reference
            // across all supported locations before falling back to the first
            // non-null value, so the synthetic catalog row does not lose it.
            let picture_reference = picture_values
                .iter()
                .flatten()
                .filter_map(|picture| picture.as_str())
                .map(str::trim)
                .find(|picture| {
                    !picture.is_empty()
                        && picture.len() <= 4096
                        && !picture.chars().any(char::is_control)
                });
            let picture = picture_reference
                .map(|picture| Value::String(picture.to_owned()))
                .or_else(|| {
                    picture_values
                        .iter()
                        .flatten()
                        .find(|picture| !picture.is_null())
                        .map(|picture| (*picture).clone())
                })
                .unwrap_or(Value::Null);
            let avatar_photo_metadata_known = picture_values.iter().any(Option::is_some);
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
            self.fill_chat_service_conversation_names(
                std::slice::from_mut(&mut conversation),
                &current_user_id,
            )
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

    fn create_chat(
        &self,
        current_user_id: String,
        input: CreateChatInput,
    ) -> RemoteFuture<'_, Conversation> {
        Box::pin(async move {
            let current_member = chat_service_member_id(&current_user_id)?;
            let topic = input.topic.map(|value| value.trim().to_owned());
            let mut recipients = input
                .recipients
                .into_iter()
                .chain(input.guest_recipients)
                .collect::<Vec<_>>();
            if recipients.is_empty() {
                return Err(AppError::new(
                    "missing_chat_recipient",
                    "Adicione ao menos um participante para iniciar a conversa.",
                ));
            }
            if recipients.len() > 199 {
                return Err(AppError::new(
                    "too_many_chat_recipients",
                    "O limite desta criação é de 200 pessoas, contando você.",
                ));
            }
            for recipient in &mut recipients {
                if canonical_directory_id(recipient).is_none() {
                    *recipient = directory_address(recipient)?;
                }
            }
            let group = recipients.len() > 1;
            let topic = if group {
                let value = topic.unwrap_or_default();
                if value.is_empty()
                    || value.chars().count() > 250
                    || value.contains(':')
                    || value.chars().any(char::is_control)
                {
                    return Err(AppError::new(
                        "chat_topic_invalid",
                        "O nome do grupo deve ter entre 1 e 250 caracteres e não pode conter dois-pontos.",
                    ));
                }
                Some(value)
            } else {
                None
            };

            let mut resolved = stream::iter(
                recipients
                    .into_iter()
                    .map(|recipient| async move { self.resolve_chat_recipient(&recipient).await }),
            )
            .buffer_unordered(8);
            let mut recipient_ids = HashSet::new();
            while let Some(result) = resolved.next().await {
                let id = result?;
                if id != current_member[8..] {
                    recipient_ids.insert(id);
                }
            }
            if recipient_ids.is_empty() {
                return Err(AppError::new(
                    "chat_recipient_self",
                    "Escolha outra pessoa para iniciar a conversa.",
                ));
            }

            let mut user_ids = recipient_ids.into_iter().collect::<Vec<_>>();
            user_ids.sort_unstable();
            let one_to_one = user_ids.len() == 1;
            let mut members = vec![current_member];
            members.extend(user_ids.iter().map(|id| format!("8:orgid:{id}")));
            members.sort_unstable();
            let member_rows = members
                .iter()
                .map(|id| json!({"id": id, "role": "Admin"}))
                .collect::<Vec<_>>();
            let mut properties = serde_json::Map::new();
            properties.insert("threadType".into(), json!("chat"));
            properties.insert("fixedRoster".into(), json!(one_to_one));
            properties.insert("uniquerosterthread".into(), json!(one_to_one));
            properties.insert("chatFilesIndexId".into(), json!("2"));
            if !one_to_one && let Some(topic) = topic.as_deref() {
                properties.insert("topic".into(), json!(topic));
            }
            let payload = json!({
                "members": member_rows,
                "properties": Value::Object(properties),
            });
            let url = chat_service_threads_url()?.to_string();
            let reply = self
                .send_chat_service_json(
                    reqwest::Method::POST,
                    &url,
                    Some(payload),
                    "criar a conversa",
                )
                .await?;
            let chat_id = created_thread_id(&reply).ok_or_else(|| {
                AppError::new(
                    "teams_chat_create_response",
                    "O Teams criou a solicitação, mas não retornou o identificador da conversa.",
                )
            })?;

            if let Ok(conversation) = self
                .chat_details(chat_id.clone(), current_user_id.clone())
                .await
            {
                return Ok(conversation);
            }

            let mut conversation = Conversation {
                id: chat_id,
                provider_hidden: Some(false),
                title: topic.unwrap_or_default(),
                preview: String::new(),
                last_message_at: None,
                last_read_at: None,
                effective_activity_at: None,
                catalog_order: None,
                is_active_meeting: Some(false),
                chat_type: if one_to_one { "oneOnOne" } else { "group" }.into(),
                is_unread: Some(false),
                is_mentioned: false,
                muted: false,
                muted_known: false,
                avatar_members: user_ids
                    .into_iter()
                    .map(|user_id| ConversationParticipant {
                        user_id,
                        display_name: None,
                    })
                    .collect(),
                has_custom_avatar: false,
                avatar_photo_metadata_known: false,
                avatar_photo_ref: None,
                activity_moves_chat: Some(false),
                suppress_latest_activity_preview: false,
            };
            self.fill_chat_service_conversation_names(
                std::slice::from_mut(&mut conversation),
                &current_user_id,
            )
            .await;
            Ok(conversation)
        })
    }

    fn create_echo_test_bot_thread(&self, current_user_id: String) -> RemoteFuture<'_, String> {
        Box::pin(async move {
            let current_member = chat_service_member_id(&current_user_id)?;
            let payload = json!({
                "members": [
                    {"id": current_member, "role": "Admin"},
                    {"id": crate::infrastructure::remote::meeting_protocol::ECHO_TEST_BOT_MRI, "role": "Admin"},
                ],
                "properties": {
                    "threadType": "chat",
                    "chatFilesIndexId": "2",
                    "fixedRoster": true,
                    "uniquerosterthread": true,
                },
            });
            let url = chat_service_threads_url()?.to_string();
            let response = self
                .send_chat_service_json(
                    reqwest::Method::POST,
                    &url,
                    Some(payload),
                    "criar a conversa do Test Call Bot",
                )
                .await?;
            created_echo_test_thread_id(&response).ok_or_else(|| {
                AppError::new(
                    "teams_echo_test_bot_response",
                    "O serviço de conversas do Teams não retornou um identificador válido para o Test Call Bot.",
                )
            })
        })
    }

    fn mark_chat_unread(
        &self,
        chat_id: String,
        current_user_id: String,
        last_message_read_date_time: Option<String>,
    ) -> RemoteFuture<'_, ()> {
        Box::pin(async move {
            validate_chat_service_id(&chat_id, "chat")?;
            validate_chat_service_id(&current_user_id, "usuário")?;
            let last_read = last_message_read_date_time
                .as_deref()
                .map(|value| {
                    DateTime::parse_from_rfc3339(value).map_err(|_| {
                        AppError::new(
                            "invalid_message_timestamp",
                            "O horário da última leitura não é válido.",
                        )
                    })
                })
                .transpose()?;

            let mut cursor: Option<String> = None;
            let mut unread_target: Option<(DateTime<chrono::FixedOffset>, Message)> = None;
            for _ in 0..24 {
                let page = self
                    .chat_service_messages_page(&chat_id, &current_user_id, cursor.as_deref(), 50)
                    .await?;
                let mut oldest_on_page = None;
                for message in page.messages {
                    let Ok(created_at) = DateTime::parse_from_rfc3339(&message.created_at) else {
                        continue;
                    };
                    oldest_on_page = Some(
                        oldest_on_page
                            .map_or(created_at, |oldest: DateTime<chrono::FixedOffset>| {
                                oldest.min(created_at)
                            }),
                    );
                    if message.delivery_state == "deleted"
                        || last_read.is_some_and(|horizon| created_at <= horizon)
                    {
                        continue;
                    }
                    let replace = unread_target.as_ref().is_none_or(|(current, _)| {
                        if last_read.is_some() {
                            created_at < *current
                        } else {
                            created_at > *current
                        }
                    });
                    if replace {
                        unread_target = Some((created_at, message));
                    }
                }
                if last_read.is_none()
                    || oldest_on_page
                        .is_some_and(|oldest| last_read.is_some_and(|read| oldest <= read))
                {
                    break;
                }
                let Some(next) = page.next_link else {
                    break;
                };
                let Some(raw_cursor) = next.strip_prefix(CHAT_MESSAGE_CURSOR_PREFIX) else {
                    break;
                };
                cursor = Some(raw_cursor.to_owned());
            }
            let Some((_, message)) = unread_target else {
                return Err(AppError::new(
                    "chat_unread_target_missing",
                    "Não há mensagem disponível para marcar esta conversa como não lida.",
                ));
            };
            let now_ms = Utc::now().timestamp_millis().max(0);
            let bookmark = unread_bookmark_value(&message, now_ms)?;
            self.set_chat_service_property(
                &chat_id,
                "consumptionHorizonBookmark",
                json!(bookmark),
                "marcar a conversa como não lida",
            )
            .await
        })
    }

    fn set_chat_hidden(
        &self,
        chat_id: String,
        _current_user_id: String,
        hidden: bool,
    ) -> RemoteFuture<'_, ()> {
        Box::pin(async move {
            validate_chat_service_id(&chat_id, "chat")?;
            let hidden_at = hidden.then(|| Utc::now().timestamp_millis().max(0));
            self.set_chat_service_property(
                &chat_id,
                "unpinnedTime",
                hidden_at.map_or(Value::Null, |value| json!(value)),
                if hidden {
                    "ocultar a conversa"
                } else {
                    "restaurar a conversa"
                },
            )
            .await?;
            self.set_chat_service_property(
                &chat_id,
                "historyHiddenTime",
                hidden_at.map_or(Value::Null, |value| json!(value.to_string())),
                if hidden {
                    "ocultar o histórico da conversa"
                } else {
                    "restaurar o histórico da conversa"
                },
            )
            .await
        })
    }

    fn set_chat_muted(&self, chat_id: String, muted: bool) -> RemoteFuture<'_, ()> {
        Box::pin(async move {
            validate_chat_service_id(&chat_id, "chat")?;
            self.set_chat_service_property(
                &chat_id,
                "alerts",
                json!(if muted { "false" } else { "true" }),
                if muted {
                    "silenciar a conversa"
                } else {
                    "ativar os alertas da conversa"
                },
            )
            .await
        })
    }

    fn remove_group_chat_member(&self, chat_id: String, user_id: String) -> RemoteFuture<'_, ()> {
        Box::pin(async move {
            let member_id = chat_service_member_id(&user_id)?;
            let url = chat_service_thread_member_url(&chat_id, &member_id)?;
            self.send_chat_service_json(
                reqwest::Method::DELETE,
                &url,
                None,
                "sair da conversa em grupo",
            )
            .await?;
            Ok(())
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
                    custom_emojis: Vec::new(),
                    format_markdown: false,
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
                self.send_graph_file_message(&chat_id, blocks, is_important, None, None)
                    .await
            } else {
                self.send_graph_text(&chat_id, blocks, is_important).await
            }
        })
    }

    fn send_rich_message_with_upload_progress(
        &self,
        chat_id: String,
        blocks: Vec<OutgoingBlock>,
        is_important: bool,
        progress: crate::application::message_remote::MessageUploadProgress,
        cancel: tokio::sync::watch::Receiver<bool>,
    ) -> RemoteFuture<'_, Message> {
        Box::pin(async move {
            if blocks
                .iter()
                .any(|block| matches!(block, OutgoingBlock::File { .. }))
            {
                self.send_graph_file_message(
                    &chat_id,
                    blocks,
                    is_important,
                    Some(progress),
                    Some(cancel),
                )
                .await
            } else {
                self.send_graph_text(&chat_id, blocks, is_important).await
            }
        })
    }

    fn invoke_card_action(
        &self,
        chat_id: String,
        message_id: String,
        bot_id: String,
        name: Option<String>,
        value: Value,
        display_name: String,
    ) -> RemoteFuture<'_, Value> {
        Box::pin(async move {
            StartupData::invoke_card_action(
                self,
                &chat_id,
                &message_id,
                &bot_id,
                name.as_deref(),
                value,
                &display_name,
            )
            .await
        })
    }

    fn edit_message(&self, message: &Message, body: String) -> RemoteFuture<'_, ()> {
        let chat_id = message.chat_id.clone();
        let message_id = message.id.clone();
        Box::pin(async move {
            self.patch_chat_message_body(&chat_id, &message_id, &body)
                .await
        })
    }

    fn change_message_reaction(
        &self,
        chat_id: String,
        message_id: String,
        reaction_type: String,
        remove: bool,
    ) -> RemoteFuture<'_, ()> {
        Box::pin(async move {
            self.change_chat_message_reaction(&chat_id, &message_id, &reaction_type, remove)
                .await
        })
    }

    fn delete_message(
        &self,
        user_id: String,
        chat_id: String,
        message_id: String,
    ) -> RemoteFuture<'_, ()> {
        Box::pin(async move {
            self.soft_remove_chat_message(&user_id, &chat_id, &message_id)
                .await
        })
    }

    fn chat_message_by_id(
        &self,
        chat_id: String,
        message_id: String,
        current_user_id: String,
    ) -> RemoteFuture<'_, Message> {
        Box::pin(async move {
            self.chat_service_message_details(&chat_id, &message_id, &current_user_id)
                .await?
                .ok_or_else(|| {
                    AppError::new(
                        "message_not_found",
                        "A mensagem não está disponível no Teams.",
                    )
                })
        })
    }

    fn latest_messages(
        &self,
        chat_id: String,
        current_user_id: String,
    ) -> RemoteFuture<'_, RemoteMessagePage> {
        Box::pin(async move {
            let mut page = self
                .chat_service_messages_page(&chat_id, &current_user_id, None, CHAT_PAGE_SIZE)
                .await?;
            if page.messages.iter().any(needs_card_recovery) {
                let recovery_started = std::time::Instant::now();
                // Resolve sparse card fields through ChatSvc, keeping card
                // recovery on the same authorized route as message history.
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
            // Older releases persisted Graph `@odata.nextLink` cursors. Never
            // send those to Graph: restart the ChatSvc cursor and skip its
            // current page so this request still returns older history.
            let cursor = if let Some(cursor) = next_link.strip_prefix(CHAT_MESSAGE_CURSOR_PREFIX) {
                cursor.to_owned()
            } else {
                let latest = self
                    .chat_service_messages_page(&chat_id, &current_user_id, None, CHAT_PAGE_SIZE)
                    .await?;
                let Some(next) = latest.next_link.as_deref() else {
                    return Ok(RemoteMessagePage {
                        messages: Vec::new(),
                        next_link: None,
                    });
                };
                let Some(cursor) = next.strip_prefix(CHAT_MESSAGE_CURSOR_PREFIX) else {
                    return Err(AppError::new(
                        "message_history_cursor",
                        "O cursor do histórico local expirou.",
                    ));
                };
                cursor.to_owned()
            };
            let mut page = self
                .chat_service_messages_page(
                    &chat_id,
                    &current_user_id,
                    Some(&cursor),
                    CHAT_PAGE_SIZE,
                )
                .await?;
            if page.messages.iter().any(needs_card_recovery) {
                let started = std::time::Instant::now();
                let stats =
                    recover_pending_chat_service_cards(self, &mut page, &chat_id, &current_user_id)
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
            Ok(page)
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
            subject: None,
            replies: None,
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

#[cfg(test)]
mod echo_test_bot_tests {
    use super::*;

    #[test]
    fn echo_test_bot_uses_the_existing_chat_service_threads_route() {
        let url = chat_service_threads_url().expect("ChatService threads URL");
        let root = Url::parse(CHAT_SERVICE_ROOT).expect("existing ChatService root");
        assert_eq!(url.host_str(), root.host_str());
        assert_eq!(url.path(), "/api/chatsvc/emea/v1/threads");
    }

    #[test]
    fn accepts_only_the_thread_returned_by_the_existing_chat_service_route() {
        let reply = ChatServiceMutationResponse {
            body: json!({"id":"19:echo@thread.v2"}),
            location: Some(
                "https://teams.cloud.microsoft/api/chatsvc/emea/v1/threads/19%3Aecho%40thread.v2"
                    .into(),
            ),
        };
        assert_eq!(
            created_echo_test_thread_id(&reply).as_deref(),
            Some("19:echo@thread.v2")
        );
    }

    #[test]
    fn rejects_cross_origin_or_mismatched_chat_service_locations() {
        for location in [
            "https://attacker.example/api/chatsvc/emea/v1/threads/19%3Aecho%40thread.v2",
            "https://teams.cloud.microsoft/api/chatsvc/emea/v1/threads/19%3Aother%40thread.v2",
            "https://teams.cloud.microsoft/api/chatsvc/emea/v1/other/19%3Aecho%40thread.v2",
        ] {
            let reply = ChatServiceMutationResponse {
                body: json!({"id":"19:echo@thread.v2"}),
                location: Some(location.into()),
            };
            assert!(created_echo_test_thread_id(&reply).is_none(), "{location}");
        }
    }
}
