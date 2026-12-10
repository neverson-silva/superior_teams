use super::*;

pub(super) fn parse_tint(value: &str, fallback: u32) -> u32 {
    u32::from_str_radix(value.trim_start_matches('#'), 16).unwrap_or(fallback) & 0x00ff_ffff
}

pub(super) fn initials(value: &str) -> String {
    value
        .split_whitespace()
        .take(2)
        .filter_map(|part| part.chars().next())
        .collect::<String>()
        .to_uppercase()
}

pub(super) fn project_conversations(json: &str) -> Vec<ConversationViewModel> {
    parse_rows(json)
        .iter()
        .map(|row| {
            let members_json = string(row, "membersJson");
            let members = parse_rows(&members_json)
                .iter()
                .map(|member| value_string(member, &["displayName", "userId"]))
                .filter(|name| !name.is_empty())
                .collect();
            let title = string(row, "title");
            ConversationViewModel {
                chat_id: string(row, "chatId"),
                initials: if string(row, "initials").is_empty() {
                    initials(&title)
                } else {
                    string(row, "initials")
                },
                title,
                preview: string(row, "preview"),
                typing_names: string(row, "typingNames"),
                profile_id: string(row, "profileId"),
                tint: parse_tint(&string(row, "tint"), 0x7772b4),
                time: string(row, "time"),
                unread: string(row, "unread"),
                unread_known: row
                    .get("unreadKnown")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                mention: row.get("mention").and_then(Value::as_bool).unwrap_or(false),
                last_message_at: string(row, "lastMessageAt"),
                effective_activity_at: string(row, "effectiveActivityAt"),
                catalog_order: row.get("catalogOrder").and_then(Value::as_i64),
                group: row.get("group").and_then(Value::as_bool).unwrap_or(false),
                muted: row.get("muted").and_then(Value::as_bool).unwrap_or(false),
                meeting: row.get("meeting").and_then(Value::as_bool).unwrap_or(false),
                active_meeting: row
                    .get("activeMeeting")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                presence: string(row, "presence"),
                draft: row.get("draft").and_then(Value::as_bool).unwrap_or(false),
                section_id: string(row, "section"),
                members,
                has_custom_avatar: row
                    .get("hasCustomAvatar")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            }
        })
        .collect()
}

pub(super) fn append_chat_rows(
    cache: &mut HashMap<String, Value>,
    base_json: &str,
    page_json: &str,
) {
    let base_ids = parse_rows(base_json)
        .iter()
        .map(|row| string(row, "chatId"))
        .collect::<std::collections::HashSet<_>>();
    for row in parse_rows(page_json) {
        let chat_id = string(&row, "chatId");
        if chat_id.is_empty() || base_ids.contains(&chat_id) || cache.contains_key(&chat_id) {
            continue;
        }
        cache.insert(chat_id, row);
    }
}

pub(super) fn accumulate_chat_row_updates(cache: &mut HashMap<String, Value>, updates_json: &str) {
    for mut row in parse_rows(updates_json) {
        let chat_id = string(&row, "chatId");
        if chat_id.is_empty() {
            continue;
        }
        if let Some(object) = row.as_object_mut() {
            object.remove("section");
        }
        let mut merged = cache
            .get(&chat_id)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if let Some(incoming) = row.as_object() {
            for (key, value) in incoming {
                merged.insert(key.clone(), value.clone());
            }
        }
        cache.insert(chat_id, Value::Object(merged));
    }
}

/// Qt `AppWindow.qml::applyChatAvatarMembers` stores each loaded avatar
/// roster on its conversation row, so a later roster for another chat does not
/// erase it. Keep the same row-level copy until the catalog is reloaded.
pub(super) fn remember_chat_avatar_roster(
    cache: &mut HashMap<String, Value>,
    conversations: &[ConversationViewModel],
    avatar_members_json: &str,
) {
    let roster = serde_json::from_str::<Value>(avatar_members_json).unwrap_or(Value::Null);
    let chat_id = string(&roster, "chatId");
    if chat_id.is_empty()
        || !conversations
            .iter()
            .any(|conversation| conversation.chat_id == chat_id)
    {
        return;
    }
    let members_json = roster
        .get("members")
        .filter(|members| members.is_array())
        .map(Value::to_string)
        .unwrap_or_else(|| "[]".into());
    let custom_avatar = string(&roster, "customAvatarSource");
    let entry = cache
        .entry(chat_id.clone())
        .or_insert_with(|| serde_json::json!({ "chatId": chat_id }));
    let Some(entry) = entry.as_object_mut() else {
        return;
    };
    if entry.get("membersJson").and_then(Value::as_str) != Some(members_json.as_str()) {
        entry.insert("membersJson".into(), Value::String(members_json));
    }
    if !custom_avatar.is_empty() {
        entry.insert("customAvatarSource".into(), Value::String(custom_avatar));
    }
}

pub(super) fn merge_chat_catalog_json(
    base_json: &str,
    appended_rows: &HashMap<String, Value>,
    row_updates: &HashMap<String, Value>,
    unread_updates: &HashMap<String, Value>,
) -> String {
    let mut rows = Vec::<Value>::new();
    let mut row_indexes = HashMap::<String, usize>::new();
    for row in parse_rows(base_json) {
        let chat_id = string(&row, "chatId");
        if chat_id.is_empty() {
            rows.push(row);
            continue;
        }
        if let Some(index) = row_indexes.get(&chat_id).copied() {
            rows[index] = row;
        } else {
            row_indexes.insert(chat_id, rows.len());
            rows.push(row);
        }
    }
    let mut appended = appended_rows.values().cloned().collect::<Vec<_>>();
    appended.sort_by(|left, right| {
        let left_order = left.get("catalogOrder").and_then(Value::as_i64);
        let right_order = right.get("catalogOrder").and_then(Value::as_i64);
        left_order
            .cmp(&right_order)
            .then_with(|| string(left, "chatId").cmp(&string(right, "chatId")))
    });
    for row in appended {
        let chat_id = string(&row, "chatId");
        if chat_id.is_empty() || row_indexes.contains_key(&chat_id) {
            continue;
        }
        row_indexes.insert(chat_id, rows.len());
        rows.push(row);
    }
    for (chat_id, update) in row_updates {
        let Some(index) = row_indexes.get(chat_id).copied() else {
            let mut row = update.clone();
            if let Some(object) = row.as_object_mut() {
                object.remove("section");
            }
            row_indexes.insert(chat_id.clone(), rows.len());
            rows.push(row);
            continue;
        };
        let Some(target) = rows[index].as_object_mut() else {
            continue;
        };
        if let Some(update) = update.as_object() {
            for (key, value) in update {
                if key != "section" {
                    target.insert(key.clone(), value.clone());
                }
            }
        }
    }
    for (chat_id, update) in unread_updates {
        let Some(index) = row_indexes.get(chat_id).copied() else {
            continue;
        };
        let Some(target) = rows[index].as_object_mut() else {
            continue;
        };
        target.insert("unreadKnown".into(), Value::Bool(true));
        target.insert(
            "unread".into(),
            Value::String(
                if update.get("isUnread").and_then(Value::as_bool) == Some(true) {
                    "1".into()
                } else {
                    String::new()
                },
            ),
        );
    }
    serde_json::to_string(&rows).unwrap_or_else(|_| "[]".into())
}

pub(super) fn project_chat_avatar_data(
    conversations_json: &str,
    sections_json: &str,
    profiles_json: &str,
    custom_avatars_json: &str,
    avatar_members_json: &str,
    current_user_id: &str,
    current_user_photo: &str,
) -> Vec<(String, ChatAvatarData)> {
    let profiles = serde_json::from_str::<Value>(profiles_json).unwrap_or(Value::Null);
    let custom_avatars = serde_json::from_str::<Value>(custom_avatars_json).unwrap_or(Value::Null);
    let avatar_roster = serde_json::from_str::<Value>(avatar_members_json).unwrap_or(Value::Null);
    let roster_chat_id = string(&avatar_roster, "chatId");
    let roster_members = avatar_roster
        .get("members")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut projected = parse_rows(conversations_json)
        .iter()
        .map(|row| {
            let chat_id = string(row, "chatId");
            let row_members = if roster_chat_id == chat_id && !roster_members.is_empty() {
                roster_members.clone()
            } else {
                parse_rows(&string(row, "membersJson"))
            };
            let members = row_members
                .iter()
                .filter_map(|member| {
                    let user_id = value_string(member, &["userId", "id"]);
                    let profile = profile_for_user(&profiles, &user_id);
                    let display_name = value_string(member, &["displayName", "name"]);
                    Some(ChatAvatarMember {
                        user_id,
                        display_name: if display_name.is_empty() {
                            optional_value_string(
                                profile,
                                &["displayName", "userPrincipalName", "mail"],
                            )
                        } else {
                            display_name
                        },
                        photo: non_empty(optional_value_string(profile, &["photo"])),
                    })
                })
                .collect();
            let profile_id = string(row, "profileId");
            let profile = profile_for_user(&profiles, &profile_id);
            let inline_avatar = if roster_chat_id == chat_id {
                non_empty(string(&avatar_roster, "customAvatarSource"))
            } else {
                None
            };
            let custom_avatar = inline_avatar
                .or_else(|| non_empty(string(row, "customAvatarSource")))
                .or_else(|| {
                    non_empty(
                        custom_avatars
                            .get(&chat_id)
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                    )
                });
            let presence = optional_value_string(profile, &["presence"]);
            (
                chat_id,
                ChatAvatarData {
                    members,
                    profile_photo: non_empty(optional_value_string(profile, &["photo"])),
                    custom_avatar,
                    presence: if presence == "unknown" {
                        String::new()
                    } else {
                        presence
                    },
                },
            )
        })
        .collect::<Vec<_>>();

    let self_chat_is_in_source = parse_rows(conversations_json)
        .iter()
        .any(|row| string(row, "chatId") == "48:notes");
    let self_chat_has_section_membership = project_sections(sections_json)
        .iter()
        .any(|section| section.chat_ids.iter().any(|chat_id| chat_id == "48:notes"));
    if self_chat_is_in_source || self_chat_has_section_membership {
        let profile = profile_for_user(&profiles, current_user_id);
        projected.push((
            "48:notes".into(),
            ChatAvatarData {
                profile_photo: non_empty(current_user_photo.to_owned())
                    .or_else(|| non_empty(optional_value_string(profile, &["photo"]))),
                presence: optional_value_string(profile, &["presence"]),
                ..ChatAvatarData::default()
            },
        ));
    }
    projected
}

pub(super) fn merge_chat_profile_cache(cache: &mut HashMap<String, Value>, updates_json: &str) {
    let Ok(Value::Object(updates)) = serde_json::from_str::<Value>(updates_json) else {
        return;
    };
    for (user_id, update) in updates {
        let Some(update) = update.as_object() else {
            continue;
        };
        let mut merged = cache
            .get(&user_id)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let previous_photo = merged.get("photo").cloned();
        let previous_presence = merged.get("presence").cloned();
        for (key, value) in update {
            merged.insert(key.clone(), value.clone());
        }
        if update
            .get("photo")
            .is_some_and(|photo| photo.as_str().is_none_or(str::is_empty))
            && previous_photo
                .as_ref()
                .and_then(Value::as_str)
                .is_some_and(|photo| !photo.is_empty())
        {
            merged.insert(
                "photo".into(),
                previous_photo.expect("the previous non-empty photo was checked"),
            );
        }
        if update.get("presence").and_then(Value::as_str) == Some("unknown")
            && previous_presence
                .as_ref()
                .and_then(Value::as_str)
                .is_some_and(|presence| !presence.is_empty() && presence != "unknown")
        {
            merged.insert(
                "presence".into(),
                previous_presence.expect("the previous known presence was checked"),
            );
        }
        cache.insert(user_id, Value::Object(merged));
    }
}

pub(super) fn normalized_chat_user_id(value: &str) -> String {
    let value = value.trim().to_ascii_lowercase();
    value.strip_prefix("8:orgid:").unwrap_or(&value).to_owned()
}

pub(super) fn optional_value_string(row: Option<&Value>, keys: &[&str]) -> String {
    row.map(|row| value_string(row, keys)).unwrap_or_default()
}

pub(super) fn profile_for_user<'a>(profiles: &'a Value, user_id: &str) -> Option<&'a Value> {
    let normalized = normalized_chat_user_id(user_id);
    if normalized.is_empty() {
        return None;
    }
    profiles.as_object()?.iter().find_map(|(key, profile)| {
        let profile_id = string(profile, "id");
        (normalized_chat_user_id(key) == normalized
            || normalized_chat_user_id(&profile_id) == normalized)
            .then_some(profile)
    })
}

pub(super) fn project_sections(json: &str) -> Vec<ChatSectionViewModel> {
    parse_rows(json)
        .iter()
        .map(|row| ChatSectionViewModel {
            section_id: string(row, "id"),
            title: string(row, "title"),
            kind: string(row, "kind"),
            expanded: row.get("expanded").and_then(Value::as_bool).unwrap_or(true),
            chat_ids: row
                .get("chatIds")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
        })
        .collect()
}

pub(super) fn project_chat_members(json: &str) -> Vec<ChatMemberViewModel> {
    parse_rows(json)
        .iter()
        .map(|row| {
            let display_name = string(row, "displayName");
            let member_initials = string(row, "initials");
            ChatMemberViewModel {
                user_id: string(row, "userId"),
                initials: if member_initials.is_empty() {
                    initials(&display_name)
                } else {
                    member_initials
                },
                display_name,
                role: string(row, "role"),
                tint: parse_tint(&string(row, "tint"), 0x7772b4),
            }
        })
        .collect()
}

pub(super) fn project_messages(json: &str) -> Vec<ChatMessage> {
    parse_rows(json)
        .iter()
        .map(|row| {
            let author = string(row, "author");
            let reaction = string(row, "reaction");
            ChatMessage {
                id: value_string(row, &["messageId", "id"]),
                created_at: string(row, "createdAt"),
                sender_id: string(row, "senderId"),
                author: author.clone(),
                initials: if string(row, "initials").is_empty() {
                    initials(&author)
                } else {
                    string(row, "initials")
                },
                tint: parse_tint(&string(row, "tint"), 0x7772b4),
                time: string(row, "time"),
                date: string(row, "date"),
                body: string(row, "body"),
                content_json: string(row, "contentJson"),
                mine: row.get("mine").and_then(Value::as_bool).unwrap_or(false),
                important: row
                    .get("important")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                reaction: (!reaction.is_empty()).then_some(reaction),
                has_attachment: row
                    .get("hasAttachment")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                delivery_state: string(row, "deliveryState"),
                read_receipt_state: string(row, "readReceiptState"),
            }
        })
        .collect()
}

/// First row of Qt `AppWindow.qml::sectionedChatRows`, which
/// `applyBackendConversations` selects when the backend selection is absent
/// from the catalog and no row matches the current title.
pub(super) fn first_sectioned_chat_id(
    conversations: &[ConversationViewModel],
    sections: &[ChatSectionViewModel],
) -> Option<String> {
    let eligible = |chat: &&ConversationViewModel| !chat.meeting || chat.active_meeting;
    if sections.is_empty() {
        return conversations
            .iter()
            .filter(eligible)
            .min_by(|left, right| compare_activity_rows(left, right))
            .map(|chat| chat.chat_id.clone());
    }
    let explicit_membership = sections
        .iter()
        .filter(|section| section.kind != "conversations")
        .flat_map(|section| section.chat_ids.iter())
        .collect::<std::collections::HashSet<_>>();
    sections.iter().find_map(|section| {
        if section.kind == "conversations" {
            conversations
                .iter()
                .filter(eligible)
                .filter(|chat| {
                    !explicit_membership.contains(&chat.chat_id)
                        && !section.chat_ids.contains(&chat.chat_id)
                })
                .min_by(|left, right| compare_activity_rows(left, right))
                .map(|chat| chat.chat_id.clone())
        } else {
            section.chat_ids.iter().find_map(|chat_id| {
                conversations
                    .iter()
                    .filter(eligible)
                    .find(|chat| &chat.chat_id == chat_id)
                    .map(|chat| chat.chat_id.clone())
            })
        }
    })
}

/// Qt `AppWindow.qml::compareActivityRows`.
fn compare_activity_rows(
    left: &ConversationViewModel,
    right: &ConversationViewModel,
) -> std::cmp::Ordering {
    let parse = |value: &str| {
        chrono::DateTime::parse_from_rfc3339(value)
            .ok()
            .map(|instant| instant.timestamp_millis())
    };
    let left_order = left.catalog_order.unwrap_or(i64::MAX);
    let right_order = right.catalog_order.unwrap_or(i64::MAX);
    match (
        parse(&left.effective_activity_at),
        parse(&right.effective_activity_at),
    ) {
        (Some(left_at), Some(right_at)) => right_at.cmp(&left_at),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    }
    .then_with(|| left_order.cmp(&right_order))
    .then_with(|| left.chat_id.cmp(&right.chat_id))
}
