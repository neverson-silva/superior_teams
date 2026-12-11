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

pub(super) fn normalize_chat_service_catalog_url(
    value: &str,
    expected: &str,
) -> Result<String, AppError> {
    let expected = Url::parse(expected)
        .map_err(|_| AppError::new("teams_chat_url", "O endereço do Teams é inválido."))?;
    let parsed = Url::parse(value)
        .or_else(|_| expected.join(value.trim()))
        .map_err(|_| AppError::new("teams_chat_cursor", "O cursor remoto do Teams é inválido."))?;
    if !valid_chat_service_origin(&parsed) || parsed.origin() != expected.origin() {
        return Err(AppError::new(
            "teams_chat_cursor",
            "O cursor não pertence à lista de conversas do Teams.",
        ));
    }

    let expected_segments = path_segments(&expected);
    let actual_segments = path_segments(&parsed);
    let Some(expected_route) = conversation_route_index(&expected_segments) else {
        return Err(AppError::new(
            "teams_chat_url",
            "O endereço da lista de conversas do Teams é inválido.",
        ));
    };
    let Some(actual_route) = conversation_route_index(&actual_segments) else {
        return Err(AppError::new(
            "teams_chat_cursor",
            "O cursor não pertence à lista de conversas do Teams.",
        ));
    };
    let expected_user_index = expected_route + 1;
    let actual_user_index = actual_route + 1;
    if expected_segments.len() != actual_segments.len()
        || !expected_segments
            .iter()
            .zip(&actual_segments)
            .enumerate()
            .all(|(index, (expected, actual))| {
                index == expected_user_index || expected.eq_ignore_ascii_case(actual)
            })
        || !safe_chat_service_user_segment(&actual_segments[actual_user_index])
    {
        return Err(AppError::new(
            "teams_chat_cursor",
            "O cursor não pertence à lista de conversas do Teams.",
        ));
    }
    Ok(parsed.to_string())
}

pub(super) fn chat_service_catalog_cursor_rejection_reason(
    value: &str,
    expected: &str,
) -> &'static str {
    let Ok(expected) = Url::parse(expected) else {
        return "invalid_expected_url";
    };
    let Ok(parsed) = Url::parse(value).or_else(|_| expected.join(value.trim())) else {
        return "invalid_url";
    };
    if !valid_chat_service_origin(&parsed) || parsed.origin() != expected.origin() {
        return "origin_mismatch";
    }
    let expected_segments = path_segments(&expected);
    let actual_segments = path_segments(&parsed);
    let Some(expected_route) = conversation_route_index(&expected_segments) else {
        return "invalid_expected_route";
    };
    let Some(actual_route) = conversation_route_index(&actual_segments) else {
        return "conversation_route_missing";
    };
    let expected_user_index = expected_route + 1;
    let actual_user_index = actual_route + 1;
    if expected_segments.len() != actual_segments.len()
        || !expected_segments
            .iter()
            .zip(&actual_segments)
            .enumerate()
            .all(|(index, (expected, actual))| {
                index == expected_user_index || expected.eq_ignore_ascii_case(actual)
            })
    {
        return "conversation_route_mismatch";
    }
    if !safe_chat_service_user_segment(&actual_segments[actual_user_index]) {
        return "unsafe_user_segment";
    }
    "accepted"
}

// Catalog cursors are emitted by the authenticated ChatSvc response. ChatSvc
// may identify the collection owner with an opaque service ID rather than the
// Graph `/me` ID used by the client. Keep the cursor bound to the same origin
// and exact collection route, allowing only that owner segment to vary.
fn safe_chat_service_user_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment.len() <= 256
        && segment != "."
        && segment != ".."
        && !segment
            .chars()
            .any(|character| character == '/' || character == '\\' || character.is_control())
}

pub(super) fn chat_service_cursor_path_shape(value: &str, expected: &str) -> String {
    let Ok(expected) = Url::parse(expected) else {
        return "invalid".into();
    };
    let Ok(parsed) = Url::parse(value).or_else(|_| expected.join(value.trim())) else {
        return "invalid".into();
    };
    path_segments(&parsed)
        .iter()
        .map(|segment| match segment.as_str() {
            "api" | "csa" | "chatsvc" | "emea" | "v1" | "teams" | "users" | "me"
            | "conversations" | "messages" => segment.as_str(),
            _ => "*",
        })
        .collect::<Vec<_>>()
        .join("/")
}

pub(super) fn chat_service_cursor_user_id_shape(value: &str, expected: &str) -> &'static str {
    let Ok(expected) = Url::parse(expected) else {
        return "invalid";
    };
    let Ok(parsed) = Url::parse(value).or_else(|_| expected.join(value.trim())) else {
        return "invalid";
    };
    let segments = path_segments(&parsed);
    let Some(route) = conversation_route_index(&segments) else {
        return "route_missing";
    };
    let Some(user_id) = segments.get(route + 1).map(String::as_str) else {
        return "missing";
    };
    if user_id == "me" {
        return "me_placeholder";
    }
    if user_id.starts_with("8:orgid:") {
        return "orgid";
    }
    if uuid::Uuid::parse_str(user_id).is_ok() {
        return "uuid";
    }
    if user_id.contains('@') {
        return "mri";
    }
    "opaque"
}

fn valid_chat_service_origin(url: &Url) -> bool {
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    let valid_host = host == "teams.cloud.microsoft"
        || host == "teams.microsoft.com"
        || host.ends_with(".teams.microsoft.com");
    url.scheme() == "https"
        && valid_host
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
}

fn path_segments(url: &Url) -> Vec<String> {
    let mut segments = url
        .path_segments()
        .into_iter()
        .flatten()
        .map(|segment| {
            percent_encoding::percent_decode_str(segment)
                .decode_utf8_lossy()
                .to_ascii_lowercase()
        })
        .collect::<Vec<_>>();
    while segments.last().is_some_and(String::is_empty) {
        segments.pop();
    }
    segments
}

fn conversation_route_index(segments: &[String]) -> Option<usize> {
    segments.windows(3).position(|parts| {
        parts[0] == "users" && !parts[1].is_empty() && parts[2] == "conversations"
    })
}

pub(super) fn chat_service_cursor_rejection_reason(value: &str, expected: &str) -> &'static str {
    let Ok(expected) = Url::parse(expected) else {
        return "invalid_expected_url";
    };
    let Ok(parsed) = Url::parse(value).or_else(|_| expected.join(value.trim())) else {
        return "invalid_url";
    };
    if parsed.scheme() != "https" {
        return "scheme_mismatch";
    }
    if parsed.host_str() != Some("teams.cloud.microsoft") {
        return "host_mismatch";
    }
    if parsed.port().is_some() {
        return "unexpected_port";
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return "embedded_credentials";
    }
    if parsed.path().eq_ignore_ascii_case(expected.path()) {
        return "accepted";
    }
    if parsed
        .path()
        .trim_end_matches('/')
        .eq_ignore_ascii_case(expected.path().trim_end_matches('/'))
    {
        return "path_trailing_slash_only";
    }
    if parsed
        .path()
        .starts_with(&format!("{}/", expected.path().trim_end_matches('/')))
    {
        return "path_is_expected_route_child";
    }
    if expected
        .path()
        .starts_with(&format!("{}/", parsed.path().trim_end_matches('/')))
    {
        return "path_is_expected_route_parent";
    }
    "path_unrelated"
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

pub(super) fn is_self_direct_chat(chat_id: &str, current_user_id: &str) -> bool {
    direct_chat_peer(chat_id, current_user_id)
        .as_deref()
        .is_some_and(|peer| same_user(peer, current_user_id))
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
    // Teams exposes its synthetic `48:notes` self chat through the Favorites
    // folder. Some ChatSvc pages also include a `19:<me>_<me>@...` direct row;
    // it is the same signed-in user and must not appear as a second chat.
    if direct && is_self_direct_chat(&id, current_user_id) {
        return None;
    }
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
    // ChatSvc usually keeps the configured picture under threadProperties,
    // while some catalog responses expose it at the conversation root.
    let avatar_photo_ref = properties["picture"]
        .as_str()
        .or_else(|| value["picture"].as_str())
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
        muted: false,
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

fn chat_service_value_ci<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value
        .as_object()?
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(key))
        .map(|(_, value)| value)
}

fn chat_service_array(value: &Value) -> Option<Vec<Value>> {
    match value {
        Value::Array(items) => Some(items.clone()),
        Value::String(serialized) => serde_json::from_str::<Value>(serialized)
            .ok()?
            .as_array()
            .cloned(),
        _ => None,
    }
}

fn chat_service_reaction_glyph(value: &str) -> Option<String> {
    let value = value.trim();
    let (key, tone) = value
        .rsplit_once("-tone")
        .map(|(key, tone)| (key, tone.parse::<u8>().ok()))
        .unwrap_or((value, None));
    let glyph = match key.to_ascii_lowercase().as_str() {
        "like" | "yes" | "👍" => "👍",
        "heart" | "rainbowheart2" | "cactuslove" | "❤️" | "❤" => "❤️",
        "laugh" | "cwl" | "😂" => "😂",
        "surprised" | "😮" => "😮",
        "sad" | "cry" | "😢" => "😢",
        "angry" | "😠" => "😠",
        _ => return None,
    };
    let tone_marker = match (glyph, tone) {
        ("👍", Some(1)) => "🏻",
        ("👍", Some(2)) => "🏼",
        ("👍", Some(3)) => "🏽",
        ("👍", Some(4)) => "🏾",
        ("👍", Some(5)) => "🏿",
        _ => "",
    };
    Some(format!("{glyph}{tone_marker}"))
}

fn chat_service_person(value: &Value) -> Option<ReactionPerson> {
    let id = chat_service_value_ci(value, "mri")
        .or_else(|| chat_service_value_ci(value, "id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())?
        .to_owned();
    let display_name = chat_service_value_ci(value, "displayName")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned);
    Some(ReactionPerson {
        id,
        display_name,
        reacted_at: None,
    })
}

fn add_chat_service_reaction(
    reactions: &mut Vec<MessageReaction>,
    reaction_type: String,
    person: Option<ReactionPerson>,
    count: u32,
    current_user_id: &str,
) {
    if count == 0 {
        return;
    }
    let index = reactions
        .iter()
        .position(|reaction| reaction.reaction_type == reaction_type);
    let index = index.unwrap_or_else(|| {
        reactions.push(MessageReaction {
            reaction_type: reaction_type.clone(),
            count: 0,
            is_mine: false,
            custom_content_id: None,
            display_name: None,
            people: Vec::new(),
        });
        reactions.len() - 1
    });
    let reaction = &mut reactions[index];
    if let Some(person) = person {
        if reaction
            .people
            .iter()
            .any(|existing| same_user(&existing.id, &person.id))
        {
            return;
        }
        reaction.is_mine |= same_user(&person.id, current_user_id);
        reaction.people.push(person);
    }
    reaction.count = reaction.count.saturating_add(count);
}

fn chat_service_message_reactions(value: &Value, current_user_id: &str) -> Vec<MessageReaction> {
    let properties = chat_service_value_ci(value, "properties");
    let graph_reactions = chat_service_value_ci(value, "reactions")
        .filter(|reactions| !reactions.is_null())
        .or_else(|| {
            properties
                .and_then(|properties| chat_service_value_ci(properties, "reactions"))
                .filter(|reactions| !reactions.is_null())
        });
    let mut reactions = Vec::new();

    if let Some(items) = graph_reactions.and_then(chat_service_array) {
        for item in items {
            let Some(reaction_type) = chat_service_value_ci(&item, "reactionType")
                .and_then(Value::as_str)
                .and_then(chat_service_reaction_glyph)
            else {
                continue;
            };
            let identity = chat_service_value_ci(&item, "user");
            let identity = identity
                .and_then(|user| chat_service_value_ci(user, "user"))
                .or(identity);
            let mut person = identity.and_then(chat_service_person);
            if let Some(person) = person.as_mut() {
                person.reacted_at = chat_service_value_ci(&item, "createdDateTime")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
            }
            add_chat_service_reaction(&mut reactions, reaction_type, person, 1, current_user_id);
        }
        return reactions;
    }

    let emotions = properties
        .and_then(|properties| chat_service_value_ci(properties, "emotions"))
        .or_else(|| chat_service_value_ci(value, "emotions"));
    for emotion in emotions.and_then(chat_service_array).unwrap_or_default() {
        let Some(reaction_type) = chat_service_value_ci(&emotion, "key")
            .and_then(Value::as_str)
            .and_then(chat_service_reaction_glyph)
        else {
            continue;
        };
        let users = chat_service_value_ci(&emotion, "users")
            .and_then(chat_service_array)
            .unwrap_or_default();
        if users.is_empty() {
            let count = chat_service_value_ci(&emotion, "count")
                .and_then(Value::as_u64)
                .unwrap_or_default()
                .min(u32::MAX as u64) as u32;
            add_chat_service_reaction(&mut reactions, reaction_type, None, count, current_user_id);
        } else {
            for user in users {
                add_chat_service_reaction(
                    &mut reactions,
                    reaction_type.clone(),
                    chat_service_person(&user),
                    1,
                    current_user_id,
                );
            }
        }
    }
    reactions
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
        reactions: chat_service_message_reactions(value, current_user_id),
        content,
        modified_at: chat_service_timestamp(value.get("lasteditedtime")),
    })
}

pub(super) fn auth_app_error(error: AuthError) -> AppError {
    AppError::new(error.code, error.message)
}

pub(super) fn account_database_path(account_id: &str) -> Result<PathBuf, AppError> {
    // Keep first-login startup captures isolated from the user's real account
    // database. This override is available only while opt-in tracing is on.
    if crate::startup_trace::enabled()
        && let Some(root) = std::env::var_os("SUPERIOR_TEAMS_STARTUP_TRACE_DATA_DIR")
    {
        let root = PathBuf::from(root);
        std::fs::create_dir_all(&root).map_err(|_| {
            AppError::new(
                "local_store_path",
                "Não foi possível criar o diretório de dados local.",
            )
        })?;
        return Ok(root.join(account_database_filename(account_id)));
    }
    let directories = crate::infrastructure::local::app_dirs().ok_or_else(|| {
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
