use super::*;

pub(super) fn choose_startup_chat_id(
    conversations: &[Conversation],
    saved_chat_id: Option<&str>,
) -> Option<String> {
    saved_chat_id
        .filter(|saved| conversations.iter().any(|chat| chat.id == *saved))
        .map(str::to_owned)
        .or_else(|| conversations.first().map(|chat| chat.id.clone()))
}

pub(super) fn resolve_empty_chat_service_page(
    empty_page: RemoteChatPage,
    graph_page: Result<RemoteChatPage, AppError>,
) -> Result<RemoteChatPage, AppError> {
    match graph_page {
        Ok(page) if !page.conversations.is_empty() => Ok(page),
        Ok(_) => Ok(empty_page),
        Err(error) => Err(error),
    }
}

pub(super) fn chat_service_retry_delay(header: Option<&str>) -> std::time::Duration {
    let requested = header
        .and_then(|value| value.trim().parse::<f64>().ok())
        .and_then(|seconds| std::time::Duration::try_from_secs_f64(seconds).ok())
        .unwrap_or(CHAT_SERVICE_DEFAULT_RETRY);
    requested
        .max(std::time::Duration::from_secs(1))
        .min(CHAT_SERVICE_MAX_RETRY)
}

pub(super) fn validate_graph_cursor(value: &str, expected_path: &str) -> Result<(), AppError> {
    let url = url::Url::parse(value)
        .map_err(|_| AppError::new("graph_cursor_invalid", "O cursor remoto é inválido."))?;
    let expected_path = format!("/v1.0{}", expected_path);
    if url.scheme() != "https"
        || url.host_str() != Some("graph.microsoft.com")
        || url.port().is_some()
        || !url.path().eq_ignore_ascii_case(&expected_path)
    {
        return Err(AppError::new(
            "graph_cursor_invalid",
            "O cursor remoto não pertence à coleção Graph esperada.",
        ));
    }
    Ok(())
}

pub(super) fn graph_chat_unread_list_url() -> Result<String, AppError> {
    let mut url = Url::parse(&format!("{GRAPH_ROOT}/me/chats"))
        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
    url.query_pairs_mut()
        .append_pair("$top", &CHAT_PAGE_SIZE.to_string())
        .append_pair("$expand", "lastMessagePreview")
        .append_pair("$orderby", "lastMessagePreview/createdDateTime desc");
    Ok(url.to_string())
}

pub(super) fn normalize_chat_service_url(value: &str, expected: &str) -> Result<String, AppError> {
    let expected = Url::parse(expected)
        .map_err(|_| AppError::new("teams_chat_url", "O endereço do Teams é inválido."))?;
    let parsed = Url::parse(value)
        .or_else(|_| expected.join(value.trim()))
        .map_err(|_| AppError::new("teams_chat_cursor", "O cursor remoto do Teams é inválido."))?;
    if parsed.scheme() != "https"
        || parsed.host_str() != Some("teams.cloud.microsoft")
        || parsed.port().is_some()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || !parsed.path().eq_ignore_ascii_case(expected.path())
    {
        return Err(AppError::new(
            "teams_chat_cursor",
            "O cursor não pertence à coleção de conversas/mensagens do Teams.",
        ));
    }
    Ok(parsed.to_string())
}

pub(super) fn chat_service_messages_route(chat_id: &str) -> Result<String, AppError> {
    let mut url = Url::parse(CHAT_SERVICE_ROOT)
        .map_err(|_| AppError::new("teams_chat_url", "O endereço do Teams é inválido."))?;
    url.path_segments_mut()
        .map_err(|_| AppError::new("teams_chat_url", "O endereço do Teams é inválido."))?
        .push(chat_id)
        .push("messages");
    Ok(url.to_string())
}

pub(super) fn direct_chat_peer(chat_id: &str, current_user_id: &str) -> Option<String> {
    let lower = chat_id.to_ascii_lowercase();
    let pair = lower.strip_prefix("19:")?.strip_suffix("@unq.gbl.spaces")?;
    let (first, second) = pair.split_once('_')?;
    if same_user(first, current_user_id) {
        Some(second.to_owned())
    } else if same_user(second, current_user_id) {
        Some(first.to_owned())
    } else {
        None
    }
}

pub(super) fn direct_chat_ids(chat_id: &str) -> Option<(&str, &str)> {
    let pair = chat_id
        .strip_prefix("19:")?
        .strip_suffix("@unq.gbl.spaces")?;
    let (first, second) = pair.split_once('_')?;
    (!first.is_empty() && !second.is_empty()).then_some((first, second))
}

/// ChatSvc IDs are scoped to `ME`, but a single direct chat cannot identify
/// which half of its ID pair belongs to the signed-in account. Intersect the
/// UUID pairs across the returned catalog and accept only an unambiguous
/// identity (or a self-chat pair), matching the original Tauri adapter.
pub(super) fn display_user_from_chats<'a>(ids: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut pairs = ids.filter_map(direct_chat_ids).filter(|(left, right)| {
        uuid::Uuid::parse_str(left).is_ok() && uuid::Uuid::parse_str(right).is_ok()
    });
    let (first, second) = pairs.next()?;
    let mut candidates = vec![first];
    if !same_user(first, second) {
        candidates.push(second);
    }
    for (left, right) in pairs {
        candidates.retain(|candidate| same_user(candidate, left) || same_user(candidate, right));
    }
    (candidates.len() == 1).then(|| candidates[0].to_ascii_lowercase())
}

pub(super) fn avatar_members(
    members: impl IntoIterator<Item = ConversationParticipant>,
    current_user_id: &str,
    direct: bool,
) -> Vec<ConversationParticipant> {
    if current_user_id.trim().is_empty() {
        return Vec::new();
    }
    let mut unique = Vec::new();
    for member in members {
        if same_user(&member.user_id, current_user_id)
            || unique.iter().any(|existing: &ConversationParticipant| {
                same_user(&existing.user_id, &member.user_id)
            })
        {
            continue;
        }
        unique.push(member);
    }
    unique.truncate(if direct { 1 } else { 4 });
    unique
}

pub(super) fn map_chat_service_conversation(
    value: &Value,
    current_user_id: &str,
    order: usize,
) -> Option<Conversation> {
    let id = value.get("id")?.as_str()?.to_owned();
    if id.starts_with("48:") || id.ends_with("@thread.tacv2") {
        return None;
    }
    let properties = &value["threadProperties"];
    let chat_type = if id.ends_with("@unq.gbl.spaces") {
        "oneOnOne"
    } else if id.to_ascii_lowercase().starts_with("19:meeting_")
        || value["chatType"]
            .as_str()
            .is_some_and(|kind| kind.eq_ignore_ascii_case("meeting"))
        || properties["productThreadType"]
            .as_str()
            .is_some_and(|kind| kind.eq_ignore_ascii_case("meeting"))
        || properties["threadType"]
            .as_str()
            .is_some_and(|kind| kind.eq_ignore_ascii_case("meeting"))
    {
        "meeting"
    } else if properties["productThreadType"]
        .as_str()
        .is_some_and(|kind| kind.eq_ignore_ascii_case("OneToOneChat"))
    {
        "oneOnOne"
    } else {
        "group"
    };
    let direct = chat_type == "oneOnOne";
    // Keep a useful display name for a named peer even when the provider omits
    // that member's UUID. This is how the Tauri conversation mapper resolves
    // direct chats whose member projection is incomplete.
    let named_peer = direct
        .then(|| chat_service_named_peer(value, current_user_id))
        .flatten();
    let mut participants = value["members"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|member| {
            let raw_id = ["userId", "mri", "id"]
                .iter()
                .find_map(|key| member[*key].as_str())?;
            let user_id = raw_id.strip_prefix("8:orgid:").unwrap_or(raw_id);
            if user_id.is_empty() || same_user(user_id, current_user_id) {
                return None;
            }
            let display_name = ["displayName", "friendlyName"]
                .iter()
                .find_map(|key| member[*key].as_str())
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_owned);
            Some(crate::domain::message::ConversationParticipant {
                user_id: user_id.to_owned(),
                display_name,
            })
        })
        .collect::<Vec<_>>();
    if chat_type == "oneOnOne"
        && let Some(peer) = direct_chat_peer(&id, current_user_id)
    {
        participants.retain(|member| same_user(&member.user_id, &peer));
        if participants.is_empty() {
            participants.push(ConversationParticipant {
                user_id: peer,
                display_name: None,
            });
        }
    }
    let last_message = &value["lastMessage"];
    let last_sender = last_message.get("from").and_then(chat_service_sender_id);
    if let Some(member) = participants.iter_mut().find(|member| {
        member.display_name.is_none()
            && last_sender
                .as_deref()
                .is_some_and(|sender| same_user(&member.user_id, sender))
    }) {
        member.display_name = chat_service_sender_name(last_message).map(str::to_owned);
    }
    let participants = avatar_members(participants, current_user_id, direct);
    let message_content = last_message["content"].as_str().unwrap_or_default();
    let preview_text = plain_text_with_inline_emoji(message_content);
    let sender_id = chat_service_sender_id(last_message);
    let preview = if preview_text.is_empty() {
        String::new()
    } else if sender_id
        .as_deref()
        .is_some_and(|sender| same_user(sender, current_user_id))
    {
        format!("⟪i18n:chat-preview.you⟫: {preview_text}")
    } else {
        preview_text
    };
    let last_message_at = chat_service_timestamp(last_message.get("originalarrivaltime"))
        .or_else(|| chat_service_timestamp(last_message.get("originalArrivalTime")));
    let topic = properties["topic"].as_str().map(str::trim).filter(|topic| {
        !topic.is_empty() && !(direct && topic.eq_ignore_ascii_case("chat individual"))
    });
    let title = if direct {
        participants
            .first()
            .and_then(|person| person.display_name.clone())
            .or(named_peer)
            .or_else(|| {
                last_sender
                    .as_deref()
                    .filter(|sender| !same_user(sender, current_user_id))
                    .and_then(|_| chat_service_sender_name(last_message).map(str::to_owned))
            })
    } else {
        topic.map(str::to_owned)
    }
    .unwrap_or_else(|| match chat_type {
        "oneOnOne" => "⟪i18n:chat-list.directChat⟫".into(),
        "meeting" => "⟪i18n:calls.meeting⟫".into(),
        _ => participants
            .iter()
            .filter_map(|person| person.display_name.as_deref())
            .take(3)
            .collect::<Vec<_>>()
            .join(", "),
    });
    let avatar_photo_ref = properties["picture"]
        .as_str()
        .map(str::trim)
        .filter(|picture| {
            !picture.is_empty() && picture.len() <= 4096 && !picture.chars().any(char::is_control)
        })
        .map(str::to_owned);
    Some(Conversation {
        id,
        title,
        preview,
        effective_activity_at: last_message_at.clone(),
        last_message_at,
        catalog_order: Some(order as i64),
        is_active_meeting: None,
        chat_type: chat_type.to_owned(),
        is_unread: None,
        avatar_members: participants,
        has_custom_avatar: avatar_photo_ref.is_some(),
        avatar_photo_ref,
        activity_moves_chat: None,
    })
}

pub(super) fn chat_service_sender_id(value: &Value) -> Option<String> {
    let sender = value.get("from")?.as_str()?;
    let id = sender.rsplit('/').next()?;
    Some(id.strip_prefix("8:orgid:").unwrap_or(id).to_owned())
}

pub(super) fn chat_service_named_peer(value: &Value, current_user_id: &str) -> Option<String> {
    value["members"]
        .as_array()?
        .iter()
        .filter(|member| {
            let id = ["userId", "mri", "id"]
                .iter()
                .find_map(|key| member[*key].as_str());
            !id.is_some_and(|id| {
                let normalized = id.strip_prefix("8:orgid:").unwrap_or(id);
                same_user(normalized, current_user_id)
            })
        })
        .find_map(|member| {
            ["displayName", "friendlyName"]
                .iter()
                .find_map(|key| {
                    member[*key]
                        .as_str()
                        .map(str::trim)
                        .filter(|name| !name.is_empty())
                })
                .map(str::to_owned)
        })
}

pub(super) fn chat_service_sender_name(value: &Value) -> Option<&str> {
    ["imdisplayname", "imDisplayName"]
        .iter()
        .find_map(|key| value[*key].as_str())
        .map(str::trim)
        .filter(|name| !name.is_empty())
}

pub(super) fn chat_service_timestamp(value: Option<&Value>) -> Option<String> {
    let value = value?;
    value
        .as_i64()
        .or_else(|| value.as_str()?.parse::<i64>().ok())
        .and_then(DateTime::<Utc>::from_timestamp_millis)
        .or_else(|| {
            DateTime::parse_from_rfc3339(value.as_str()?)
                .ok()
                .map(|date| date.with_timezone(&Utc))
        })
        .map(|date| date.to_rfc3339_opts(SecondsFormat::Millis, true))
}

pub(super) fn map_chat_service_message(
    chat_id: &str,
    current_user_id: &str,
    value: &Value,
) -> Option<Message> {
    let id = value.get("id").and_then(|id| match id {
        Value::String(id) => Some(id.clone()),
        Value::Number(id) => Some(id.to_string()),
        _ => None,
    })?;
    let sender_id = chat_service_sender_id(value);
    let sender_name = chat_service_sender_name(value)
        .unwrap_or("Microsoft Teams")
        .to_owned();
    let message_type = value
        .get("messagetype")
        .or_else(|| value.get("messageType"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let created_at = chat_service_timestamp(value.get("originalarrivaltime"))
        .or_else(|| chat_service_timestamp(value.get("originalArrivalTime")))
        .or_else(|| {
            value
                .get("id")
                .and_then(|id| id.as_i64().or_else(|| id.as_str()?.parse().ok()))
                .and_then(DateTime::<Utc>::from_timestamp_millis)
                .map(|date| date.to_rfc3339_opts(SecondsFormat::Millis, true))
        })?;
    if message_type.starts_with("ThreadActivity/") || message_type.starts_with("Event/") {
        return None;
    }
    let deleted = value["properties"]["deletetime"]
        .as_i64()
        .is_some_and(|time| time > 0);
    let raw_body = value
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let body = if deleted {
        "⟪i18n:chat-preview.deleted⟫".to_owned()
    } else if message_type == "Text" {
        raw_body.to_owned()
    } else {
        plain_text_with_inline_emoji(raw_body)
    };
    let attachments = value
        .get("attachments")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mentions = value
        .get("mentions")
        .and_then(Value::as_array)
        .filter(|mentions| !mentions.is_empty())
        .cloned()
        .or_else(|| value["properties"]["mentions"].as_array().cloned())
        .or_else(|| serde_json::from_str(value["properties"]["mentions"].as_str()?).ok())
        .unwrap_or_default();
    let content = if deleted {
        MessageContent::default()
    } else if message_type == "Text" {
        parse_message_text(raw_body.to_owned(), attachments, mentions)
    } else {
        parse_message_content(raw_body, attachments, mentions)
    };
    Some(Message {
        id,
        chat_id: chat_id.to_owned(),
        is_mine: sender_id
            .as_deref()
            .is_some_and(|sender| same_user(sender, current_user_id)),
        sender_id,
        sender_name,
        body,
        created_at,
        delivery_state: if deleted { "deleted" } else { "sent" }.to_owned(),
        read_receipt_state: None,
        is_important: value["properties"]["importance"].as_str() == Some("high"),
        is_urgent: value["properties"]["importance"].as_str() == Some("urgent"),
        reactions: Vec::new(),
        content,
        modified_at: chat_service_timestamp(value.get("lasteditedtime")),
    })
}

pub(super) fn auth_app_error(error: AuthError) -> AppError {
    AppError::new(error.code, error.message)
}

pub(super) fn account_database_path(account_id: &str) -> Result<PathBuf, AppError> {
    // Keep Qt data in an account-scoped file. The Tauri database is a separate
    // store and is never opened or used as a fallback by this application.
    let directories =
        directories::ProjectDirs::from("com", "superiorteams", "app").ok_or_else(|| {
            AppError::new(
                "local_store_path",
                "Não foi possível localizar o diretório de dados local.",
            )
        })?;
    let root = directories.data_local_dir();
    std::fs::create_dir_all(root).map_err(|_| {
        AppError::new(
            "local_store_path",
            "Não foi possível criar o diretório de dados local.",
        )
    })?;
    Ok(root.join(account_database_filename(account_id)))
}

pub(super) async fn open_account_database(account_id: &str) -> Result<Database, AppError> {
    let account_path = account_database_path(account_id)?;
    Database::open(account_path).await
}

#[cfg(test)]
pub(super) async fn open_account_database_at(
    root: &std::path::Path,
    account_id: &str,
) -> Result<Database, AppError> {
    std::fs::create_dir_all(root).map_err(|_| {
        AppError::new(
            "local_store_path",
            "Não foi possível criar o diretório de dados local.",
        )
    })?;
    let account_path = root.join(account_database_filename(account_id));
    Database::open(account_path).await
}

pub(super) fn account_database_filename(account_id: &str) -> String {
    use sha2::Digest as _;
    let hash = sha2::Sha256::digest(account_id.as_bytes());
    let account = hash
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    format!("account-{account}.db")
}

pub(super) fn catalog_fallback(
    cached: Vec<Conversation>,
    remote_error: String,
) -> (Vec<Conversation>, Option<String>) {
    let warning = cached.is_empty().then_some(remote_error);
    (cached, warning)
}

pub(super) fn urlencoding_segment(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}
