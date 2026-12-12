use super::*;
use crate::domain::message::{
    MEETING_MEMBER_JOINED_LABEL, is_meeting_chat_id, is_meeting_join_activity,
};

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

fn chat_service_read_horizon(value: Option<&Value>) -> Option<(i64, &str)> {
    let mut fields = value?.as_str()?.split(';');
    let arrival = fields.next()?.trim().parse::<i64>().ok()?;
    fields.next()?.trim().parse::<i64>().ok()?;
    let message_id = fields.next()?.trim();
    (arrival >= 0 && !message_id.is_empty() && fields.next().is_none())
        .then_some((arrival, message_id))
}

fn chat_service_unread_state(
    conversation: &Value,
    last_message: &Value,
    last_arrival: Option<DateTime<Utc>>,
    sender_id: Option<&str>,
    current_user_id: &str,
) -> Option<bool> {
    let properties = &conversation["properties"];
    let bookmark = chat_service_value_ci(properties, "consumptionHorizonBookmark");
    if chat_service_read_horizon(bookmark)
        .is_some_and(|(arrival, message_id)| arrival > 0 && message_id != "0")
    {
        return Some(true);
    }
    let horizon = chat_service_value_ci(properties, "consumptionhorizon");
    let (read_until, read_id) = chat_service_read_horizon(horizon)?;
    if sender_id.is_some_and(|sender| same_user(sender, current_user_id)) {
        return Some(false);
    }
    if chat_service_value_ci(last_message, "messagetype")
        .and_then(Value::as_str)
        .is_some_and(|kind| kind.starts_with("ThreadActivity/") || kind.starts_with("Event/"))
        || last_message["properties"]["deletetime"]
            .as_i64()
            .is_some_and(|time| time > 0)
    {
        return None;
    }

    let epoch_millis = |value| (1_000_000_000_000..100_000_000_000_000).contains(&value);
    let latest_id = &last_message["id"];
    let latest_id_ms = latest_id
        .as_i64()
        .or_else(|| latest_id.as_str()?.parse().ok())
        .filter(|id| epoch_millis(*id));
    // The horizon can contain a client ID or the server's time-based ID.
    let matches_last_message = read_id != "0"
        && ["id", "clientmessageid", "skypeeditedid"]
            .iter()
            .any(|field| {
                chat_service_value_ci(last_message, field).and_then(Value::as_str) == Some(read_id)
            });
    let read_id_ms = read_id.parse().ok().filter(|id| epoch_millis(*id));
    let last_message_id_was_read = latest_id_ms
        .zip(read_id_ms)
        .is_some_and(|(latest, read)| latest <= read);
    if matches_last_message || last_message_id_was_read {
        return Some(false);
    }
    let latest_arrival = parse_chat_service_timestamp(conversation.get("lastMessageTimeUtc"))
        .map(|time| time.timestamp_millis())
        .filter(|time| *time > 0)
        .or_else(|| last_arrival.map(|time| time.timestamp_millis()))
        .or(latest_id_ms)?;
    Some(latest_arrival > read_until)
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
    } else if is_meeting_chat_id(&id)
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
    let member_values = chat_service_value_ci(value, "members")
        .and_then(chat_service_array)
        .unwrap_or_default();
    let mut participants = member_values
        .iter()
        .filter_map(|member| {
            let raw_id = chat_service_member_id(member)?;
            let user_id = raw_id.strip_prefix("8:orgid:").unwrap_or(raw_id);
            if user_id.is_empty() || same_user(user_id, current_user_id) {
                return None;
            }
            let display_name = chat_service_member_name(member).map(str::to_owned);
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
    if direct {
        participants.retain(|member| !same_user(&member.user_id, current_user_id));
        if let Some(sender_id) = last_sender
            .as_deref()
            .filter(|sender| !same_user(sender, current_user_id))
        {
            if let Some(member) = participants
                .iter_mut()
                .find(|member| same_user(&member.user_id, sender_id))
            {
                if member.display_name.is_none() {
                    member.display_name = chat_service_sender_name(last_message).map(str::to_owned);
                }
            } else {
                // In one-to-one bot chats, ChatSvc can return the signed-in
                // user in `members` while the bot appears only as `lastMessage.from`.
                // Prefer that actual peer so the row gets its display name and avatar.
                participants.insert(
                    0,
                    crate::domain::message::ConversationParticipant {
                        user_id: sender_id.to_owned(),
                        display_name: chat_service_sender_name(last_message).map(str::to_owned),
                    },
                );
            }
        }
    }
    let participants = avatar_members(participants, current_user_id, direct);
    let preview = if chat_type == "meeting" && is_member_joined_activity(last_message) {
        MEETING_MEMBER_JOINED_LABEL.to_owned()
    } else {
        let message_content = last_message["content"].as_str().unwrap_or_default();
        let text = plain_text_with_inline_emoji(message_content);
        if !text.is_empty()
            && last_sender
                .as_deref()
                .is_some_and(|sender| same_user(sender, current_user_id))
        {
            format!("⟪i18n:chat-preview.you⟫: {text}")
        } else {
            text
        }
    };
    let last_arrival = chat_service_message_arrival(last_message);
    let is_unread = chat_service_unread_state(
        value,
        last_message,
        last_arrival,
        last_sender.as_deref(),
        current_user_id,
    );
    let meeting_activity = if chat_type == "meeting" {
        parse_chat_service_timestamp(value.get("lastMessageTimeUtc"))
    } else {
        None
    };
    let provider_hidden = chat_service_hidden(value, last_arrival);
    let format_timestamp = |time: DateTime<Utc>| time.to_rfc3339_opts(SecondsFormat::Millis, true);
    let last_message_at = last_arrival.or(meeting_activity).map(format_timestamp);
    let effective_activity_at = last_arrival
        .max(meeting_activity)
        .or_else(|| {
            if chat_type == "meeting" {
                parse_chat_service_timestamp(chat_service_value_ci(properties, "createdat"))
            } else {
                None
            }
        })
        .map(format_timestamp);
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
            .or_else(|| {
                chat_service_sender_is_automated(last_message)
                    .then(|| chat_service_sender_name(last_message).map(str::to_owned))
                    .flatten()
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
    let avatar_pictures = [
        chat_service_value_ci(properties, "picture"),
        chat_service_value_ci(&value["properties"], "picture"),
        chat_service_value_ci(value, "picture"),
    ];
    let avatar_photo_ref = avatar_pictures
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .find(|picture| {
            !picture.is_empty() && picture.len() <= 4096 && !picture.chars().any(char::is_control)
        })
        .map(str::to_owned);
    Some(Conversation {
        id,
        provider_hidden,
        title,
        preview,
        effective_activity_at,
        last_message_at,
        catalog_order: Some(order as i64),
        is_active_meeting: None,
        chat_type: chat_type.to_owned(),
        is_unread,
        muted: false,
        avatar_members: participants,
        has_custom_avatar: avatar_photo_ref.is_some(),
        avatar_photo_metadata_known: value
            .get("avatarPhotoMetadataKnown")
            .and_then(Value::as_bool)
            .unwrap_or_else(|| avatar_pictures.iter().any(Option::is_some)),
        avatar_photo_ref,
        activity_moves_chat: None,
    })
}

fn chat_service_hidden(value: &Value, last_arrival: Option<DateTime<Utc>>) -> Option<bool> {
    let properties = &value["properties"];
    let flags = [properties, &value["threadProperties"]]
        .into_iter()
        .filter_map(|bag| chat_service_value_ci(bag, "hidden"))
        .filter_map(|flag| {
            flag.as_bool().or_else(|| {
                flag.as_str()
                    .and_then(|s| s.trim().to_ascii_lowercase().parse::<bool>().ok())
            })
        });
    let mut hidden = None;
    for flag in flags {
        if flag {
            return Some(true);
        }
        hidden = Some(false);
    }

    let hidden_at = ["historyHiddenTime", "unpinnedTime", "clearHistoryTime"]
        .into_iter()
        .filter_map(|key| parse_chat_service_timestamp(chat_service_value_ci(properties, key)))
        .filter(|time| time.timestamp_millis() > 0)
        .max();
    if let Some(hidden_at) = hidden_at {
        let latest = last_arrival.max(parse_chat_service_timestamp(
            value.get("lastMessageTimeUtc"),
        ));
        return Some(latest.is_none_or(|time| time <= hidden_at));
    }
    hidden.or_else(|| {
        ["historyHiddenTime", "unpinnedTime"]
            .into_iter()
            .any(|key| chat_service_value_ci(properties, key).is_some_and(Value::is_null))
            .then_some(false)
    })
}

pub(super) fn chat_service_sender_id(value: &Value) -> Option<String> {
    let sender = chat_service_value_ci(value, "from")?;
    let id = if let Some(sender) = sender.as_str() {
        sender.rsplit('/').next()?
    } else {
        let identity = chat_service_identity(sender);
        chat_service_value_ci(identity, "mri")
            .or_else(|| chat_service_value_ci(identity, "userId"))
            .or_else(|| chat_service_value_ci(identity, "id"))?
            .as_str()?
    };
    Some(id.strip_prefix("8:orgid:").unwrap_or(id).to_owned())
}

fn chat_service_sender_is_automated(value: &Value) -> bool {
    let Some(sender) = chat_service_value_ci(value, "from") else {
        return false;
    };
    chat_service_value_ci(sender, "application").is_some()
        || chat_service_value_ci(sender, "bot").is_some()
}

pub(super) fn chat_service_named_peer(value: &Value, current_user_id: &str) -> Option<String> {
    chat_service_array(chat_service_value_ci(value, "members")?)?
        .iter()
        .filter(|member| {
            let id = chat_service_member_id(member);
            !id.is_some_and(|id| {
                let normalized = id.strip_prefix("8:orgid:").unwrap_or(id);
                same_user(normalized, current_user_id)
            })
        })
        .find_map(|member| chat_service_member_name(member).map(str::to_owned))
}

pub(super) fn chat_service_sender_name(value: &Value) -> Option<&str> {
    chat_service_value_ci(value, "imdisplayname")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .or_else(|| {
            ["displayName", "friendlyName", "name"]
                .iter()
                .find_map(|key| chat_service_value_ci(value, key).and_then(Value::as_str))
                .map(str::trim)
                .filter(|name| !name.is_empty())
        })
        .or_else(|| {
            let sender = chat_service_value_ci(value, "from")?;
            let identity = chat_service_identity(sender);
            ["displayName", "friendlyName", "name"]
                .iter()
                .find_map(|key| chat_service_value_ci(identity, key).and_then(Value::as_str))
                .map(str::trim)
                .filter(|name| !name.is_empty())
        })
}

fn chat_service_identity(value: &Value) -> &Value {
    [
        "user",
        "application",
        "bot",
        "aadUser",
        "identity",
        "emailAddress",
    ]
    .iter()
    .find_map(|key| chat_service_value_ci(value, key))
    .unwrap_or(value)
}

fn chat_service_member_id(member: &Value) -> Option<&str> {
    let identity = chat_service_identity(member);
    ["userId", "mri", "id"]
        .iter()
        .find_map(|key| chat_service_value_ci(member, key).and_then(Value::as_str))
        .or_else(|| {
            ["userId", "mri", "id"]
                .iter()
                .find_map(|key| chat_service_value_ci(identity, key).and_then(Value::as_str))
        })
}

fn chat_service_member_name(member: &Value) -> Option<&str> {
    let identity = chat_service_identity(member);
    ["displayName", "friendlyName", "name", "title"]
        .iter()
        .find_map(|key| chat_service_value_ci(member, key).and_then(Value::as_str))
        .or_else(|| {
            ["displayName", "friendlyName", "name", "title"]
                .iter()
                .find_map(|key| chat_service_value_ci(identity, key).and_then(Value::as_str))
        })
        .map(str::trim)
        .filter(|name| !name.is_empty())
}

pub(super) fn chat_service_timestamp(value: Option<&Value>) -> Option<String> {
    parse_chat_service_timestamp(value)
        .map(|date| date.to_rfc3339_opts(SecondsFormat::Millis, true))
}

fn parse_chat_service_timestamp(value: Option<&Value>) -> Option<DateTime<Utc>> {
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
    custom_content_id: Option<String>,
    display_name: Option<String>,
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
            custom_content_id: custom_content_id.clone(),
            display_name: display_name.clone(),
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

fn chat_service_message_reactions(
    value: &Value,
    chat_id: &str,
    message_id: &str,
    current_user_id: &str,
) -> Vec<MessageReaction> {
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
            let Some(raw_reaction_type) =
                chat_service_value_ci(&item, "reactionType").and_then(Value::as_str)
            else {
                continue;
            };
            let (reaction_type, custom_content_id) = if raw_reaction_type
                .eq_ignore_ascii_case("custom")
            {
                let Some(custom_content_id) = chat_service_value_ci(&item, "reactionContentUrl")
                    .and_then(Value::as_str)
                    .and_then(|url| {
                        crate::infrastructure::remote::message_content::
                            hosted_content_id_for_message(url, chat_id, message_id)
                    })
                else {
                    continue;
                };
                (
                    format!("custom:{custom_content_id}"),
                    Some(custom_content_id),
                )
            } else {
                let Some(reaction_type) = chat_service_reaction_glyph(raw_reaction_type) else {
                    continue;
                };
                (reaction_type, None)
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
            let display_name = custom_content_id
                .as_ref()
                .and_then(|_| chat_service_value_ci(&item, "displayName"))
                .and_then(Value::as_str)
                .map(str::to_owned);
            add_chat_service_reaction(
                &mut reactions,
                reaction_type,
                person,
                1,
                current_user_id,
                custom_content_id,
                display_name,
            );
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
            add_chat_service_reaction(
                &mut reactions,
                reaction_type,
                None,
                count,
                current_user_id,
                None,
                None,
            );
        } else {
            for user in users {
                add_chat_service_reaction(
                    &mut reactions,
                    reaction_type.clone(),
                    chat_service_person(&user),
                    1,
                    current_user_id,
                    None,
                    None,
                );
            }
        }
    }
    reactions
}

fn is_member_joined_activity(value: &Value) -> bool {
    chat_service_value_ci(value, "messagetype")
        .and_then(Value::as_str)
        .is_some_and(is_meeting_join_activity)
}

fn chat_service_message_arrival(value: &Value) -> Option<DateTime<Utc>> {
    parse_chat_service_timestamp(chat_service_value_ci(value, "originalarrivaltime"))
        .or_else(|| parse_chat_service_timestamp(chat_service_value_ci(value, "composetime")))
        .or_else(|| {
            let id = value.get("id")?;
            let millis = id.as_i64().or_else(|| id.as_str()?.parse().ok())?;
            (1_000_000_000_000..100_000_000_000_000)
                .contains(&millis)
                .then(|| DateTime::<Utc>::from_timestamp_millis(millis))
                .flatten()
        })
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
    let created_at =
        chat_service_message_arrival(value)?.to_rfc3339_opts(SecondsFormat::Millis, true);
    if is_meeting_chat_id(chat_id) && is_member_joined_activity(value) {
        return Some(Message {
            id,
            chat_id: chat_id.to_owned(),
            sender_id: None,
            sender_name: String::new(),
            body: MEETING_MEMBER_JOINED_LABEL.to_owned(),
            created_at,
            delivery_state: "system".to_owned(),
            content: MessageContent {
                meeting_event: Some(json!({"kind": "memberJoined"})),
                ..MessageContent::default()
            },
            is_mine: false,
            read_receipt_state: None,
            is_important: false,
            is_urgent: false,
            reactions: Vec::new(),
            modified_at: None,
        });
    }
    if message_type.starts_with("ThreadActivity/") || message_type.starts_with("Event/") {
        return None;
    }
    let deleted = value["properties"]["deletetime"]
        .as_i64()
        .or_else(|| {
            value["properties"]["deletetime"]
                .as_str()
                .and_then(|s| s.parse::<i64>().ok())
        })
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
    let mut content = if deleted {
        MessageContent::default()
    } else if message_type == "Text" {
        parse_message_text(raw_body.to_owned(), attachments, mentions)
    } else {
        parse_message_content(raw_body, attachments, mentions)
    };
    let lower_message_type = message_type.to_ascii_lowercase();
    if !deleted
        && (lower_message_type.contains("card")
            || lower_message_type.contains("announcement")
            || raw_body.to_ascii_lowercase().contains("<attachment"))
    {
        crate::infrastructure::remote::message_content::mark_card_attachment_pending(&mut content);
    }
    Some(Message {
        id: id.clone(),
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
        reactions: chat_service_message_reactions(value, chat_id, &id, current_user_id),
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
