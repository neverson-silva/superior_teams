use super::*;
use crate::domain::message::{
    MEETING_MEMBER_JOINED_LABEL, MEETING_STARTED_LABEL, is_meeting_chat_id,
    is_meeting_join_activity,
};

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

pub(super) fn chat_service_messages_route_with_root(
    root: &str,
    chat_id: &str,
) -> Result<String, AppError> {
    let mut url = Url::parse(root)
        .map_err(|_| AppError::new("teams_chat_url", "O endereço do Teams é inválido."))?;
    url.path_segments_mut()
        .map_err(|_| AppError::new("teams_chat_url", "O endereço do Teams é inválido."))?
        .push(chat_id)
        .push("messages");
    Ok(url.to_string())
}

pub(super) fn chat_service_messages_route(chat_id: &str) -> Result<String, AppError> {
    chat_service_messages_route_with_root(CHAT_SERVICE_ROOT, chat_id)
}

pub(super) fn direct_chat_peer(chat_id: &str, current_user_id: &str) -> Option<String> {
    let lower = chat_id.to_ascii_lowercase();
    let pair = lower.strip_prefix("19:")?.strip_suffix("@unq.gbl.spaces")?;
    let (first, second) = pair.split_once('_')?;
    let first_is_bot = first.starts_with("28:");
    let second_is_bot = second.starts_with("28:");
    if first_is_bot != second_is_bot {
        // A bot can be the only other participant even when the account's
        // ChatSvc MRI differs from its Graph `/me` ID. The `28:` identity in
        // the direct-chat ID is enough to recover that peer, as in Teams.
        return Some(if first_is_bot { first } else { second }.to_owned());
    }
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

fn chat_service_read_marker(conversation: &Value) -> Option<String> {
    let horizon = chat_service_value_ci(&conversation["properties"], "consumptionhorizon");
    let (arrival, _) = chat_service_read_horizon(horizon)?;
    chrono::DateTime::from_timestamp_millis(arrival)
        .map(|timestamp| timestamp.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
}

fn chat_service_unread_state(
    conversation: &Value,
    last_message: &Value,
    last_arrival: Option<DateTime<Utc>>,
    sender_id: Option<&str>,
    current_user_id: &str,
) -> Option<bool> {
    let properties = &conversation["properties"];
    let last_message_type = chat_service_value_ci(last_message, "messagetype")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let is_regular_user_message =
        last_message_type == "text" || last_message_type.starts_with("richtext/");
    let is_call_media_event = matches!(
        last_message_type.as_str(),
        "richtext/media_callrecording" | "richtext/media_calltranscript"
    );
    let last_message_is_hidden = !is_regular_user_message
        || is_call_media_event
        || chat_service_value_ci(&last_message["properties"], "deletetime")
            .and_then(|value| {
                value
                    .as_i64()
                    .or_else(|| value.as_str().and_then(|raw| raw.parse::<i64>().ok()))
            })
            .is_some_and(|time| time > 0);
    if last_message_is_hidden {
        // Teams excludes system, unknown, and deleted last-message types from
        // the chat unread badge, even if an older unread bookmark is present.
        return Some(false);
    }
    let bookmark = chat_service_value_ci(properties, "consumptionHorizonBookmark");
    if let Some((arrival, message_id)) = chat_service_read_horizon(bookmark)
        && arrival > 0
        && message_id != "0"
    {
        return Some(true);
    }
    let horizon = chat_service_value_ci(properties, "consumptionhorizon");
    let (read_until, read_id) = chat_service_read_horizon(horizon)?;
    if sender_id.is_some_and(|sender| same_user(sender, current_user_id)) {
        return Some(false);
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

pub(super) fn message_mentions_user(mentions: &[Value], current_user_id: &str) -> bool {
    message_mentions_person(mentions, current_user_id)
        || mentions.iter().any(|mention| {
            ["mentionType", "type"]
                .iter()
                .find_map(|key| chat_service_value_ci(mention, key).and_then(Value::as_str))
                .is_some_and(|kind| kind.eq_ignore_ascii_case("everyone"))
        })
}

pub(crate) fn message_mentions_person(mentions: &[Value], current_user_id: &str) -> bool {
    if current_user_id.is_empty() {
        return false;
    }
    mentions.iter().any(|mention| {
        let direct_id = ["userId", "user_id", "mri", "id"]
            .iter()
            .find_map(|key| chat_service_value_ci(mention, key).and_then(Value::as_str));
        if direct_id.is_some_and(|id| same_user(id, current_user_id)) {
            return true;
        }
        let mentioned_user = chat_service_value_ci(mention, "mentioned")
            .and_then(|value| chat_service_value_ci(value, "user"));
        if mentioned_user
            .and_then(|user| {
                ["id", "userId", "mri"]
                    .iter()
                    .find_map(|key| chat_service_value_ci(user, key).and_then(Value::as_str))
            })
            .is_some_and(|id| same_user(id, current_user_id))
        {
            return true;
        }
        false
    })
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
            let user_id = if super::chat_service::chat_service_member_is_application(member) {
                super::chat_service::normalized_bot_profile_mri(raw_id)
                    .unwrap_or_else(|| raw_id.to_owned())
            } else {
                raw_id.strip_prefix("8:orgid:").unwrap_or(raw_id).to_owned()
            };
            if user_id.is_empty() || same_user(&user_id, current_user_id) {
                return None;
            }
            let display_name = chat_service_member_name(member).map(str::to_owned);
            Some(crate::domain::message::ConversationParticipant {
                user_id,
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
    // The device call-test flow creates a real one-to-one thread with
    // Microsoft's Echo bot. Keep that thread addressable by the call flow,
    // but out of the user's ordinary chat catalog.
    let is_echo_test_chat = member_values
        .iter()
        .filter_map(chat_service_member_id)
        .any(is_echo_test_bot_id)
        || direct_chat_peer(&id, current_user_id)
            .as_deref()
            .is_some_and(is_echo_test_bot_id)
        || last_sender.as_deref().is_some_and(is_echo_test_bot_id);
    let automated_sender = chat_service_sender_is_automated(last_message);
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
    let has_application_member = participants.iter().any(|member| {
        member.identity_kind() == crate::domain::message::ConversationParticipantKind::Application
    });
    if crate::startup_trace::enabled() && (automated_sender || has_application_member) {
        let application_members = participants
            .iter()
            .filter(|member| {
                member.identity_kind()
                    == crate::domain::message::ConversationParticipantKind::Application
            })
            .count();
        let sender_is_application = last_sender.as_deref().is_some_and(|sender| {
            sender
                .get(..3)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("28:"))
        });
        let sender_in_roster = last_sender.as_deref().is_some_and(|sender| {
            participants
                .iter()
                .any(|member| same_user(&member.user_id, sender))
        });
        crate::startup_trace::event(
            "chat.application_identity_mapping",
            crate::startup_trace::generation(),
            "chat-service",
            &format!(
                "type={chat_type} automated_sender={automated_sender} sender_is_application={sender_is_application} roster_members={} application_members={application_members} sender_in_roster={sender_in_roster} profile_candidate={}",
                participants.len(),
                direct
                    && participants.first().is_some_and(|member| {
                        member.identity_kind()
                            == crate::domain::message::ConversationParticipantKind::Application
                    })
            ),
        );
    }
    let suppress_latest_activity_preview = is_chat_membership_activity(last_message);
    let preview = if suppress_latest_activity_preview {
        String::new()
    } else if is_call_ended_activity(last_message) {
        crate::domain::message::MEETING_ENDED_LABEL.to_owned()
    } else if chat_type == "meeting" && is_member_joined_activity(last_message) {
        MEETING_MEMBER_JOINED_LABEL.to_owned()
    } else if chat_service_message_is_deleted(last_message) {
        crate::domain::message::DELETED_MESSAGE_LABEL.to_owned()
    } else {
        let message_content = last_message["content"].as_str().unwrap_or_default();
        let (attachments, _) = chat_service_message_attachments(last_message);
        let mentions = chat_service_value_ci(last_message, "mentions")
            .or_else(|| chat_service_value_ci(&last_message["properties"], "mentions"))
            .and_then(chat_service_array)
            .into_iter()
            .flatten()
            .collect();
        let text = format_message_preview_body(
            message_content,
            last_message["messagetype"]
                .as_str()
                .or_else(|| last_message["messageType"].as_str())
                .is_some_and(|kind| kind.eq_ignore_ascii_case("Text")),
            attachments,
            mentions,
        );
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
    let is_mentioned = is_unread == Some(true)
        && chat_service_value_ci(last_message, "mentions")
            .or_else(|| chat_service_value_ci(&last_message["properties"], "mentions"))
            .and_then(chat_service_array)
            .is_some_and(|mentions| message_mentions_user(&mentions, current_user_id));
    let meeting_activity = if chat_type == "meeting" {
        parse_chat_service_timestamp(value.get("lastMessageTimeUtc"))
    } else {
        None
    };
    let provider_hidden = if is_echo_test_chat {
        Some(true)
    } else {
        chat_service_hidden(value, last_arrival)
    };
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
                automated_sender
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
    let muted = chat_service_muted(value);
    Some(Conversation {
        id,
        provider_hidden,
        title,
        preview,
        last_read_at: chat_service_read_marker(value),
        effective_activity_at,
        last_message_at,
        catalog_order: Some(order as i64),
        is_active_meeting: None,
        chat_type: chat_type.to_owned(),
        is_unread,
        is_mentioned,
        muted: muted.unwrap_or(false),
        muted_known: muted.is_some(),
        avatar_members: participants,
        has_custom_avatar: avatar_photo_ref.is_some(),
        avatar_photo_metadata_known: value
            .get("avatarPhotoMetadataKnown")
            .and_then(Value::as_bool)
            // A null picture is a common placeholder in a catalog row, not
            // proof that the chat has no configured picture. Keep metadata
            // unknown so the visible-chat details request can resolve it.
            .unwrap_or_else(|| {
                avatar_pictures
                    .iter()
                    .flatten()
                    .any(|picture| !picture.is_null())
            }),
        avatar_photo_ref,
        activity_moves_chat: None,
        suppress_latest_activity_preview,
    })
}

pub(super) fn is_echo_test_bot_id(id: &str) -> bool {
    let Some(normalized) = super::chat_service::normalized_bot_profile_mri(id) else {
        return false;
    };
    same_user(
        &normalized,
        crate::infrastructure::remote::meeting_protocol::ECHO_TEST_BOT_MRI,
    )
}

fn chat_service_muted(value: &Value) -> Option<bool> {
    [&value["properties"], &value["threadProperties"], value]
        .into_iter()
        .filter_map(|properties| chat_service_value_ci(properties, "alerts"))
        .find_map(|alerts_enabled| {
            let alerts_enabled = alerts_enabled.as_bool().or_else(|| {
                alerts_enabled
                    .as_str()
                    .and_then(|value| value.trim().parse::<bool>().ok())
            })?;
            Some(!alerts_enabled)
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
    let is_application = super::chat_service::chat_service_member_is_application(sender);
    let id = if let Some(sender) = sender.as_str() {
        sender.rsplit('/').next()?
    } else {
        let identity = chat_service_identity(sender);
        chat_service_value_ci(identity, "mri")
            .or_else(|| chat_service_value_ci(identity, "userId"))
            .or_else(|| chat_service_value_ci(identity, "id"))?
            .as_str()?
    };
    let id = id.strip_prefix("8:orgid:").unwrap_or(id);
    if is_application {
        super::chat_service::normalized_bot_profile_mri(id)
    } else {
        Some(id.to_owned())
    }
}

fn chat_service_sender_is_automated(value: &Value) -> bool {
    let Some(sender) = chat_service_value_ci(value, "from") else {
        return false;
    };
    super::chat_service::chat_service_member_is_application(sender)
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

pub(super) fn chat_service_value_ci<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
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

fn is_chat_membership_activity(value: &Value) -> bool {
    chat_service_event_message_type(value)
        .is_some_and(crate::domain::message::is_chat_membership_event_type)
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

/// ChatSvc stores Adaptive Card attachments either in the normalized
/// `attachments` array or in the message's `properties.cards` metadata. Promote
/// the latter without discarding provider fields so both wire shapes share the
/// same durable message-content parser.
fn chat_service_message_attachments(value: &Value) -> (Vec<Value>, usize) {
    let mut attachments = chat_service_value_ci(value, "attachments")
        .and_then(chat_service_array)
        .unwrap_or_default();
    let property_cards = chat_service_value_ci(value, "properties")
        .and_then(|properties| chat_service_value_ci(properties, "cards"))
        .and_then(chat_service_array)
        .unwrap_or_default();
    // ChatSvc keeps unfurl metadata in properties.links, independently of cards.
    if let Some(links) = chat_service_value_ci(value, "properties")
        .and_then(|properties| chat_service_value_ci(properties, "links"))
        .and_then(chat_service_array)
    {
        for link in links.into_iter().take(8) {
            if link.get("previewenabled").and_then(Value::as_bool) != Some(true) {
                continue;
            }
            let Some(url) = link.get("url").and_then(Value::as_str).filter(|url| {
                url::Url::parse(url).is_ok_and(|url| matches!(url.scheme(), "https" | "http"))
            }) else {
                continue;
            };
            let Some(preview) = link.get("preview").filter(|preview| preview.is_object()) else {
                continue;
            };
            if preview.get("title").and_then(Value::as_str).is_none() {
                continue;
            }
            let images = preview
                .get("previewurl")
                .and_then(Value::as_str)
                .map(|url| vec![json!({"url":url})])
                .unwrap_or_default();
            attachments.push(json!({
                "id": format!("link-preview:{}", url),
                "contentType": "application/vnd.microsoft.card.thumbnail",
                "content": {
                    "type":"SuperiorTeamsLinkPreview", "url":url,
                    "title": preview["title"], "text": preview["description"], "images": images,
                    "buttons": [{"type":"openUrl", "title":url::Url::parse(url).ok().and_then(|url| url.host_str().map(str::to_owned)).unwrap_or_default(), "value":url}]
                }
            }));
        }
    }
    let property_card_count = property_cards.len();

    for mut card in property_cards {
        let Some(content) = chat_service_value_ci(&card, "content")
            .filter(|content| !content.is_null())
            .cloned()
        else {
            continue;
        };
        let content_type = chat_service_value_ci(&card, "contentType")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|content_type| !content_type.is_empty())
            .unwrap_or("application/vnd.microsoft.card.adaptive")
            .to_owned();
        let provider_id = chat_service_value_ci(&card, "id")
            .or_else(|| chat_service_value_ci(&card, "cardClientId"))
            .filter(|id| !id.is_null())
            .cloned();
        let app_id = chat_service_value_ci(&card, "appId")
            .filter(|app_id| !app_id.is_null())
            .cloned();
        let card_id = provider_id
            .as_ref()
            .and_then(Value::as_str)
            .map(str::to_owned);

        let Some(object) = card.as_object_mut() else {
            continue;
        };
        if object.get("content").is_none_or(Value::is_null) {
            object.insert("content".to_owned(), content);
        }
        if object.get("contentType").is_none_or(Value::is_null) {
            object.insert("contentType".to_owned(), Value::String(content_type));
        }
        if object.get("id").is_none_or(Value::is_null)
            && let Some(id) = provider_id
        {
            object.insert("id".to_owned(), id);
        }
        if object.get("teamsAppId").is_none_or(Value::is_null)
            && let Some(app_id) = app_id
        {
            object.insert("teamsAppId".to_owned(), app_id);
        }

        let already_present = card_id.as_deref().is_some_and(|card_id| {
            attachments.iter().any(|attachment| {
                chat_service_value_ci(attachment, "id").and_then(Value::as_str) == Some(card_id)
            })
        });
        if !already_present {
            attachments.push(card);
        }
    }

    (attachments, property_card_count)
}

/// ChatSvc can encode a `RichText/Media_Card` card collection inside a
/// `<Swift b64="…">` marker instead of exposing it in `attachments` or
/// `properties.cards`. Keep the provider attachment shape, then let the same
/// durable card parser handle all three representations.
fn chat_service_swift_card_attachments(raw_body: &str) -> Vec<Value> {
    use base64::Engine as _;

    const MARKER: &str = "<Swift b64=\"";
    const MAX_ENCODED_BYTES: usize = 180 * 1024;
    const MAX_DECODED_BYTES: usize = 128 * 1024;
    const MAX_ATTACHMENTS: usize = 16;

    let Some(start) = raw_body.find(MARKER).map(|start| start + MARKER.len()) else {
        return Vec::new();
    };
    let Some(encoded) = raw_body[start..].split('\"').next() else {
        return Vec::new();
    };
    if encoded.is_empty() || encoded.len() > MAX_ENCODED_BYTES {
        return Vec::new();
    }
    let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(encoded) else {
        return Vec::new();
    };
    if decoded.len() > MAX_DECODED_BYTES {
        return Vec::new();
    }
    let Ok(payload) = serde_json::from_slice::<Value>(&decoded) else {
        return Vec::new();
    };

    payload
        .get("attachments")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_ATTACHMENTS)
        .enumerate()
        .filter_map(|(index, source)| {
            let mut attachment = source.as_object()?.clone();
            let content = attachment.get("content")?.clone();
            if content.is_null() {
                return None;
            }
            attachment
                .entry("id".to_owned())
                .or_insert_with(|| Value::String(format!("swift-{index}")));
            let content_type = attachment
                .get("contentType")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
                .or_else(|| {
                    (content.get("type").and_then(Value::as_str) == Some("AdaptiveCard"))
                        .then(|| "application/vnd.microsoft.card.adaptive".to_owned())
                })?;
            attachment.insert("contentType".to_owned(), Value::String(content_type));
            Some(Value::Object(attachment))
        })
        .collect()
}

fn chat_service_attachment_content(value: &Value) -> Option<Value> {
    let content = chat_service_value_ci(value, "content")?;
    Some(match content {
        Value::String(text) => {
            serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.clone()))
        }
        value => value.clone(),
    })
}

fn chat_service_same_card_payload(left: &Value, right: &Value) -> bool {
    let left_type = chat_service_value_ci(left, "contentType")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let right_type = chat_service_value_ci(right, "contentType")
        .and_then(Value::as_str)
        .unwrap_or_default();
    left_type.eq_ignore_ascii_case(right_type)
        && chat_service_attachment_content(left).is_some()
        && chat_service_attachment_content(left) == chat_service_attachment_content(right)
}

fn chat_service_event_message_type(value: &Value) -> Option<&str> {
    let message_type = chat_service_value_ci(value, "messagetype")
        .or_else(|| chat_service_value_ci(value, "messageType"))
        .and_then(Value::as_str)?
        .trim();
    chat_service_event_odata_type(message_type).map(|_| message_type)
}

fn is_call_ended_activity(value: &Value) -> bool {
    chat_service_event_message_type(value)
        .and_then(chat_service_event_odata_type)
        .is_some_and(|detail_type| detail_type.ends_with("callEndedEventMessageDetail"))
}

fn chat_service_message_is_deleted(value: &Value) -> bool {
    chat_service_value_ci(&value["properties"], "deletetime")
        .and_then(|time| {
            time.as_i64().or_else(|| {
                time.as_str()
                    .and_then(|value| value.trim().parse::<i64>().ok())
            })
        })
        .is_some_and(|time| time > 0)
}

fn chat_service_event_odata_type(message_type: &str) -> Option<&'static str> {
    let normalized = message_type.trim().to_ascii_lowercase();
    let suffix = normalized
        .strip_prefix("event/")
        .or_else(|| normalized.strip_prefix("threadactivity/"));
    match normalized.as_str() {
        "event/call" | "event/callstarted" => {
            Some("#microsoft.graph.callStartedEventMessageDetail")
        }
        "event/callended" => Some("#microsoft.graph.callEndedEventMessageDetail"),
        "event/callrecording" | "richtext/media_callrecording" => {
            Some("#microsoft.graph.callRecordingEventMessageDetail")
        }
        "event/calltranscript" | "richtext/media_calltranscript" => {
            Some("#microsoft.graph.callTranscriptEventMessageDetail")
        }
        "event/membersadded" | "threadactivity/addmember" | "threadactivity/memberadded" => {
            Some("#microsoft.graph.membersAddedEventMessageDetail")
        }
        "event/membersdeleted"
        | "threadactivity/deletemember"
        | "threadactivity/removemember"
        | "threadactivity/memberremoved" => {
            Some("#microsoft.graph.membersDeletedEventMessageDetail")
        }
        "event/membersjoined" | "threadactivity/memberjoined" => {
            Some("#microsoft.graph.membersJoinedEventMessageDetail")
        }
        "event/membersleft" | "threadactivity/memberleft" => {
            Some("#microsoft.graph.membersLeftEventMessageDetail")
        }
        "event/chatrenamed" | "threadactivity/topicupdate" => {
            Some("#microsoft.graph.chatRenamedEventMessageDetail")
        }
        "event/conversationmemberroleupdated" => {
            Some("#microsoft.graph.conversationMemberRoleUpdatedEventMessageDetail")
        }
        "event/meetingpolicyupdated" => {
            Some("#microsoft.graph.meetingPolicyUpdatedEventMessageDetail")
        }
        "event/channeladded" => Some("#microsoft.graph.channelAddedEventMessageDetail"),
        "event/channeldeleted" => Some("#microsoft.graph.channelDeletedEventMessageDetail"),
        "event/channeldescriptionupdated" => {
            Some("#microsoft.graph.channelDescriptionUpdatedEventMessageDetail")
        }
        "event/channelrenamed" => Some("#microsoft.graph.channelRenamedEventMessageDetail"),
        "event/channelsharingupdated" => {
            Some("#microsoft.graph.channelSharingUpdatedEventMessageDetail")
        }
        "event/channelsetasfavoritebydefault" => {
            Some("#microsoft.graph.channelSetAsFavoriteByDefaultEventMessageDetail")
        }
        "event/channelunsetasfavoritebydefault" => {
            Some("#microsoft.graph.channelUnsetAsFavoriteByDefaultEventMessageDetail")
        }
        "event/messagepinned" | "threadactivity/pinneditemsupdate" => {
            Some("#microsoft.graph.messagePinnedEventMessageDetail")
        }
        "event/messageunpinned" => Some("#microsoft.graph.messageUnpinnedEventMessageDetail"),
        "event/tabupdated" => Some("#microsoft.graph.tabUpdatedEventMessageDetail"),
        "event/teamarchived" => Some("#microsoft.graph.teamArchivedEventMessageDetail"),
        "event/teamcreated" => Some("#microsoft.graph.teamCreatedEventMessageDetail"),
        "event/teamdescriptionupdated" => {
            Some("#microsoft.graph.teamDescriptionUpdatedEventMessageDetail")
        }
        "event/teamjoiningdisabled" => {
            Some("#microsoft.graph.teamJoiningDisabledEventMessageDetail")
        }
        "event/teamjoiningenabled" => Some("#microsoft.graph.teamJoiningEnabledEventMessageDetail"),
        "event/teamrenamed" => Some("#microsoft.graph.teamRenamedEventMessageDetail"),
        "event/teamunarchived" => Some("#microsoft.graph.teamUnarchivedEventMessageDetail"),
        "event/teamsappinstalled" => Some("#microsoft.graph.teamsAppInstalledEventMessageDetail"),
        "event/teamsappremoved" => Some("#microsoft.graph.teamsAppRemovedEventMessageDetail"),
        "event/teamsappupgraded" => Some("#microsoft.graph.teamsAppUpgradedEventMessageDetail"),
        _ if suffix.is_some() => Some("#microsoft.graph.eventMessageDetail"),
        _ => None,
    }
}

pub(super) fn chat_service_event_initiator_id(value: &Value) -> Option<String> {
    chat_service_event_message_type(value)?;
    let content = chat_service_event_content(value)?;
    let initiator = chat_service_event_field(&content, "initiator")?;
    normalize_chat_service_event_actor_id(&initiator)
}

pub(super) fn chat_service_event_participant_ids(value: &Value) -> Vec<String> {
    if chat_service_event_message_type(value).is_none() {
        return Vec::new();
    }
    let Some(content) = chat_service_event_content(value) else {
        return Vec::new();
    };
    let mut ids = chat_service_event_initiator_id(value)
        .into_iter()
        .collect::<Vec<_>>();
    for field in ["target", "member", "members", "participant"] {
        ids.extend(
            chat_service_event_values(&content, field)
                .iter()
                .filter_map(|target| normalize_chat_service_event_actor_id(target)),
        );
    }
    ids.sort_unstable();
    ids.dedup();
    ids
}

fn chat_service_event_content(value: &Value) -> Option<String> {
    let content = chat_service_value_ci(value, "content")?;
    match content {
        Value::String(content) => Some(content.clone()),
        Value::Null => None,
        content => serde_json::to_string(content).ok(),
    }
}

fn chat_service_event_field(content: &str, field: &str) -> Option<String> {
    chat_service_event_values(content, field).into_iter().next()
}

fn chat_service_event_values(content: &str, field: &str) -> Vec<String> {
    if content.len() > 64 * 1024 {
        return Vec::new();
    }
    if let Ok(value) = serde_json::from_str::<Value>(content) {
        if let Some(field_value) = chat_service_value_ci(&value, field) {
            let values = field_value
                .as_array()
                .map(|items| items.iter().collect::<Vec<_>>())
                .unwrap_or_else(|| vec![field_value]);
            let parsed = values
                .into_iter()
                .filter_map(|item| {
                    item.as_str()
                        .or_else(|| item.pointer("/user/id").and_then(Value::as_str))
                        .or_else(|| item.get("id").and_then(Value::as_str))
                        .map(str::trim)
                        .filter(|text| !text.is_empty())
                        .map(str::to_owned)
                })
                .collect::<Vec<_>>();
            if !parsed.is_empty() {
                return parsed;
            }
        }
    }

    let lower = content.to_ascii_lowercase();
    let field = field.to_ascii_lowercase();
    let tag_prefix = format!("<{field}");
    let close = format!("</{field}>");
    let mut search_from = 0;
    let mut values = Vec::new();
    while search_from < lower.len() {
        let Some(start) = lower[search_from..]
            .find(&tag_prefix)
            .map(|offset| offset + search_from)
        else {
            break;
        };
        let Some(boundary) = lower.as_bytes().get(start + tag_prefix.len()).copied() else {
            break;
        };
        if !matches!(boundary, b'>' | b' ' | b'\t' | b'\r' | b'\n') {
            search_from = start + tag_prefix.len();
            continue;
        }
        let Some(value_start) = content[start..].find('>').map(|offset| offset + start + 1) else {
            break;
        };
        let Some(value_end) = lower[value_start..]
            .find(&close)
            .map(|offset| offset + value_start)
        else {
            break;
        };
        let value = content[value_start..value_end].trim();
        if !value.is_empty() {
            values.push(value.to_owned());
        }
        search_from = value_end + close.len();
    }
    values
}

fn normalize_chat_service_event_actor_id(value: &str) -> Option<String> {
    let decoded = percent_encoding::percent_decode_str(value).decode_utf8_lossy();
    let value = decoded.trim().rsplit('/').next()?.trim();
    let value = value
        .get(..8)
        .filter(|prefix| prefix.eq_ignore_ascii_case("8:orgid:"))
        .map(|_| &value[8..])
        .unwrap_or(value)
        .trim();
    if let Ok(id) = uuid::Uuid::parse_str(value) {
        return Some(id.to_string());
    }
    value
        .get(..3)
        .filter(|prefix| prefix.eq_ignore_ascii_case("28:"))
        .map(|_| value.to_ascii_lowercase())
        .filter(|id| {
            id.len() <= 260
                && id[3..]
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        })
}

fn chat_service_event_profile_name<'a>(
    event_names: &'a HashMap<String, String>,
    user_id: &str,
) -> Option<&'a String> {
    let normalized = normalize_chat_service_event_actor_id(user_id)?;
    event_names.get(&normalized)
}

pub(super) fn graph_event_kind(detail: &Value) -> &'static str {
    if let Some(kind) = detail
        .get("providerMessageType")
        .and_then(Value::as_str)
        .and_then(crate::domain::message::chat_membership_event_kind)
    {
        return kind;
    }
    let event_type = detail
        .get("@odata.type")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .rsplit('.')
        .next()
        .unwrap_or_default();
    match event_type {
        "callStartedEventMessageDetail" | "callEndedEventMessageDetail" => "call",
        "callRecordingEventMessageDetail" => "recording",
        "callTranscriptEventMessageDetail" => "transcript",
        "membersAddedEventMessageDetail" => "membersAdded",
        "membersDeletedEventMessageDetail" => "membersRemoved",
        "membersJoinedEventMessageDetail" => "membersJoined",
        "membersLeftEventMessageDetail" => "memberLeft",
        "chatRenamedEventMessageDetail" => "renamed",
        "conversationMemberRoleUpdatedEventMessageDetail" => "memberRoleUpdated",
        "meetingPolicyUpdatedEventMessageDetail" => "meetingPolicyUpdated",
        "channelAddedEventMessageDetail" => "channelAdded",
        "channelDeletedEventMessageDetail" => "channelDeleted",
        "channelDescriptionUpdatedEventMessageDetail" => "channelDescriptionUpdated",
        "channelRenamedEventMessageDetail" => "channelRenamed",
        "channelSharingUpdatedEventMessageDetail" => "channelSharingUpdated",
        "channelSetAsFavoriteByDefaultEventMessageDetail" => "channelSetFavoriteDefault",
        "channelUnsetAsFavoriteByDefaultEventMessageDetail" => "channelUnsetFavoriteDefault",
        "messagePinnedEventMessageDetail" => "messagePinned",
        "messageUnpinnedEventMessageDetail" => "messageUnpinned",
        "tabUpdatedEventMessageDetail" => "tabUpdated",
        "teamArchivedEventMessageDetail" => "teamArchived",
        "teamCreatedEventMessageDetail" => "teamCreated",
        "teamDescriptionUpdatedEventMessageDetail" => "teamDescriptionUpdated",
        "teamJoiningDisabledEventMessageDetail" => "teamJoiningDisabled",
        "teamJoiningEnabledEventMessageDetail" => "teamJoiningEnabled",
        "teamRenamedEventMessageDetail" => "teamRenamed",
        "teamUnarchivedEventMessageDetail" => "teamUnarchived",
        "teamsAppInstalledEventMessageDetail" => "teamsAppInstalled",
        "teamsAppRemovedEventMessageDetail" => "teamsAppRemoved",
        "teamsAppUpgradedEventMessageDetail" => "teamsAppUpgraded",
        _ => "activity",
    }
}

fn chat_service_event_payload_name(content: &str, names: &[&str]) -> Option<String> {
    names
        .iter()
        .find_map(|name| chat_service_event_field(content, name))
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
}

fn map_chat_service_system_event(
    id: String,
    chat_id: &str,
    current_user_id: &str,
    value: &Value,
    created_at: String,
    sender_id: Option<String>,
    sender_name: String,
    event_names: &HashMap<String, String>,
) -> Message {
    const GENERIC_DETAIL: &str = "#microsoft.graph.eventMessageDetail";

    let message_type = chat_service_value_ci(value, "messagetype")
        .or_else(|| chat_service_value_ci(value, "messageType"))
        .and_then(Value::as_str)
        .unwrap_or("Event/Unknown");
    let detail_type = chat_service_event_odata_type(message_type).unwrap_or(GENERIC_DETAIL);
    let raw_content = chat_service_event_content(value).unwrap_or_default();
    let initiator_id = chat_service_event_initiator_id(value);
    let payload_name = chat_service_event_payload_name(
        &raw_content,
        &["initiatorDisplayName", "initiatorName", "actorDisplayName"],
    );
    let initiator_name = initiator_id
        .as_deref()
        .and_then(|id| chat_service_event_profile_name(event_names, id))
        .cloned()
        .or(payload_name)
        .or_else(|| {
            let name = sender_name.trim();
            (!name.is_empty() && !name.eq_ignore_ascii_case("Microsoft Teams"))
                .then(|| name.to_owned())
        });

    let mut detail = json!({
        "@odata.type": detail_type,
        "providerMessageType": message_type,
    });
    if raw_content.len() <= 64 * 1024 && !raw_content.is_empty() {
        detail["providerContent"] = json!(raw_content);
    }
    if let Some(initiator_id) = initiator_id.as_deref() {
        let mut user = json!({"id": initiator_id});
        if let Some(name) = initiator_name.as_deref() {
            user["displayName"] = json!(name);
        }
        detail["initiator"] = json!({"user": user});
    }

    let mut members = Vec::new();
    for raw_id in ["target", "member", "members", "participant"]
        .into_iter()
        .flat_map(|field| chat_service_event_values(&raw_content, field))
    {
        let Some(member_id) = normalize_chat_service_event_actor_id(&raw_id) else {
            continue;
        };
        let mut member = json!({"id": member_id.as_str()});
        if let Some(name) = chat_service_event_payload_name(
            &raw_content,
            &["targetDisplayName", "memberDisplayName", "displayName"],
        ) {
            member["displayName"] = json!(name);
        } else if let Some(name) = event_names.get(&member_id) {
            member["displayName"] = json!(name);
        }
        if !members.iter().any(|existing: &Value| {
            existing.get("id").and_then(Value::as_str) == Some(member_id.as_str())
        }) {
            members.push(member);
        }
    }
    if !members.is_empty() {
        detail["members"] = json!(members);
        if members.len() == 1 {
            detail["member"] = members[0].clone();
        }
    }

    if detail_type.ends_with("callStartedEventMessageDetail") {
        detail["callEventType"] = json!(
            chat_service_event_field(&raw_content, "callEventType")
                .unwrap_or_else(|| "meeting".to_owned())
        );
    }
    if let Some(call_id) = chat_service_event_payload_name(&raw_content, &["callId", "meetingId"]) {
        detail["callId"] = json!(call_id);
    }
    for (field, aliases) in [
        ("oldName", &["oldName", "oldTopic"][..]),
        ("newName", &["newName", "newTopic", "topic", "title"][..]),
        ("reason", &["reason", "callEndReason"][..]),
        ("role", &["role", "newRole"][..]),
    ] {
        if let Some(value) = chat_service_event_payload_name(&raw_content, aliases) {
            detail[field] = json!(value);
        }
    }

    let event_sender_id = initiator_id.or(sender_id);
    let event_kind = graph_event_kind(&detail);
    let is_meeting_start = detail_type.ends_with("callStartedEventMessageDetail");
    Message {
        id,
        chat_id: chat_id.to_owned(),
        sender_id: event_sender_id.clone(),
        sender_name: initiator_name.unwrap_or_default(),
        body: if is_meeting_start {
            MEETING_STARTED_LABEL.to_owned()
        } else {
            crate::domain::message::SYSTEM_EVENT_LABEL.to_owned()
        },
        created_at,
        is_mine: event_sender_id
            .as_deref()
            .is_some_and(|sender| same_user(sender, current_user_id)),
        delivery_state: "system".to_owned(),
        read_receipt_state: None,
        is_important: false,
        is_urgent: false,
        reactions: Vec::new(),
        content: MessageContent {
            meeting_event: Some(json!({"kind": event_kind, "detail": detail})),
            ..MessageContent::default()
        },
        modified_at: None,
    }
}

pub(super) fn map_chat_service_message(
    chat_id: &str,
    current_user_id: &str,
    value: &Value,
) -> Option<Message> {
    map_chat_service_message_with_event_names(chat_id, current_user_id, value, &HashMap::new())
}

pub(super) fn map_chat_service_message_with_event_names(
    chat_id: &str,
    current_user_id: &str,
    value: &Value,
    event_names: &HashMap<String, String>,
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
    let sender_is_application = sender_id.as_deref().is_some_and(|sender| {
        sender
            .get(..3)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("28:"))
    });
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
    if chat_service_event_message_type(value).is_some() {
        return Some(map_chat_service_system_event(
            id,
            chat_id,
            current_user_id,
            value,
            created_at,
            sender_id,
            sender_name,
            event_names,
        ));
    }
    let deleted = chat_service_message_is_deleted(value);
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
    let (mut attachments, property_card_count) = chat_service_message_attachments(value);
    let swift_attachment_count = if message_type.eq_ignore_ascii_case("RichText/Media_Card") {
        let swift_attachments = chat_service_swift_card_attachments(raw_body);
        let count = swift_attachments.len();
        for attachment in swift_attachments {
            let duplicate = attachments.iter().any(|known| {
                let known_id = chat_service_value_ci(known, "id").and_then(Value::as_str);
                let attachment_id =
                    chat_service_value_ci(&attachment, "id").and_then(Value::as_str);
                known_id.is_some() && known_id == attachment_id
                    || chat_service_same_card_payload(known, &attachment)
            });
            if !duplicate {
                attachments.push(attachment);
            }
        }
        count
    } else {
        0
    };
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
    if crate::startup_trace::enabled()
        && (lower_message_type.contains("card")
            || lower_message_type.contains("announcement")
            || raw_body.to_ascii_lowercase().contains("<attachment")
            || sender_is_application
            || content
                .attachments
                .iter()
                .any(crate::domain::message_content::is_teams_card_attachment))
    {
        let lower_body = raw_body.to_ascii_lowercase();
        let inline_card_marker = lower_body.contains("application/vnd.microsoft.card.")
            || lower_body.contains("application/vnd.microsoft.teams.card.")
            || lower_body.contains("application/vnd.microsoft.teams.messaging-announcementbanner");
        let card_attachments = content
            .attachments
            .iter()
            .filter(|attachment| {
                crate::domain::message_content::is_teams_card_attachment(attachment)
            })
            .count();
        crate::startup_trace::event(
            "chat.message_card_wire_shape",
            crate::startup_trace::generation(),
            "chat-service",
            &format!(
                "text_message={} sender_is_application={sender_is_application} body_bytes={} attachments={} property_card_records={property_card_count} swift_card_records={swift_attachment_count} card_attachments={card_attachments} inline_card_marker={inline_card_marker} parsed_card_blocks={} detail_pending={}",
                message_type == "Text",
                raw_body.len(),
                content.attachments.len(),
                content
                    .leaf_blocks()
                    .filter(|block| matches!(
                        block,
                        crate::domain::message_content::MessageBlock::Card { .. }
                    ))
                    .count(),
                content.card_attachment_pending
            ),
        );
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
