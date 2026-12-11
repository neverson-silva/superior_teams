use super::*;

impl GraphChat {
    pub(super) fn unread_state(&self, current_user_id: &str) -> Option<bool> {
        let preview = self.last_message_preview.as_ref()?;
        if preview.is_deleted == Some(true)
            || preview.message_type.as_deref().is_some_and(|kind| {
                ["systemEvent", "chatEvent", "systemEventMessage"]
                    .iter()
                    .any(|ignored| kind.eq_ignore_ascii_case(ignored))
            })
        {
            return Some(false);
        }
        let created_at = preview.created_date_time.as_deref()?;
        let sender_id = preview
            .from
            .as_ref()
            .and_then(|from| from.user.as_ref())
            .and_then(|user| user.id.as_deref());
        if sender_id.is_some_and(|sender| same_user(sender, current_user_id)) {
            return Some(false);
        }
        if let Some(last_read_at) = self
            .viewpoint
            .as_ref()
            .and_then(|viewpoint| viewpoint.last_message_read_date_time.as_deref())
        {
            let created_at = chrono::DateTime::parse_from_rfc3339(created_at).ok()?;
            let last_read_at = chrono::DateTime::parse_from_rfc3339(last_read_at).ok()?;
            return Some(created_at > last_read_at);
        }
        sender_id.map(|sender| !same_user(sender, current_user_id))
    }

    pub(super) fn into_domain(self, current_user_id: &str, catalog_order: usize) -> Conversation {
        let is_unread = self.unread_state(current_user_id);
        let chat_type = if self.id.to_ascii_lowercase().starts_with("19:meeting_") {
            "meeting"
        } else if self.chat_type.eq_ignore_ascii_case("oneOnOne") {
            "oneOnOne"
        } else if self.chat_type.eq_ignore_ascii_case("meeting") {
            "meeting"
        } else {
            "group"
        };
        let direct = chat_type == "oneOnOne";
        let named_peer = direct
            .then(|| {
                self.members
                    .iter()
                    .filter(|member| {
                        let id = member.user_id.as_deref().or(member.id.as_deref());
                        !id.is_some_and(|id| {
                            let normalized = id.strip_prefix("8:orgid:").unwrap_or(id);
                            same_user(normalized, current_user_id)
                        })
                    })
                    .find_map(|member| {
                        member
                            .display_name
                            .as_deref()
                            .map(str::trim)
                            .filter(|name| !name.is_empty())
                            .map(str::to_owned)
                    })
            })
            .flatten();
        let direct_peer = direct
            .then(|| direct_chat_peer(&self.id, current_user_id))
            .flatten();
        let last_sender_id = self
            .last_message_preview
            .as_ref()
            .and_then(|preview| preview.from.as_ref())
            .and_then(|from| from.user.as_ref())
            .and_then(|user| user.id.clone());
        let last_sender_name = self
            .last_message_preview
            .as_ref()
            .and_then(|preview| preview.from.as_ref())
            .and_then(|from| from.user.as_ref())
            .and_then(|user| user.display_name.clone());
        let mut members = self
            .members
            .into_iter()
            .filter_map(|member| {
                let user_id = member.user_id.or(member.id)?;
                (!same_user(&user_id, current_user_id)).then_some(ConversationParticipant {
                    user_id,
                    display_name: member.display_name,
                })
            })
            .collect::<Vec<_>>();
        if let Some(peer) = direct_peer.as_deref() {
            members.retain(|member| same_user(&member.user_id, peer));
            if members.is_empty() {
                members.push(ConversationParticipant {
                    user_id: peer.to_owned(),
                    display_name: None,
                });
            }
        }
        if let Some(member) = members.iter_mut().find(|member| {
            member.display_name.is_none()
                && last_sender_id
                    .as_deref()
                    .is_some_and(|sender| same_user(&member.user_id, sender))
        }) {
            member.display_name = last_sender_name.clone();
        }
        let topic = self.topic.filter(|topic| {
            !topic.trim().is_empty()
                && !(direct && topic.trim().eq_ignore_ascii_case("chat individual"))
        });
        let title = topic
            .or_else(|| match chat_type {
                "oneOnOne" => members
                    .first()
                    .and_then(|member| member.display_name.clone())
                    .or(named_peer.clone())
                    .or_else(|| {
                        last_sender_id
                            .as_deref()
                            .filter(|sender| !same_user(sender, current_user_id))
                            .and(last_sender_name.clone())
                    }),
                "meeting" => Some("⟪i18n:calls.meeting⟫".into()),
                _ => {
                    let names = members
                        .iter()
                        .filter_map(|member| member.display_name.clone())
                        .take(3)
                        .collect::<Vec<_>>();
                    (!names.is_empty()).then(|| names.join(", "))
                }
            })
            .unwrap_or_else(|| match chat_type {
                "oneOnOne" => "⟪i18n:chat-list.directChat⟫".into(),
                "meeting" => "⟪i18n:calls.meeting⟫".into(),
                _ => "⟪i18n:chat-list.groupChat⟫".into(),
            });
        let preview = self
            .last_message_preview
            .as_ref()
            .and_then(|preview| preview.body.as_ref().map(GraphBody::text))
            .unwrap_or_default();
        let last_message_at = self
            .last_message_preview
            .as_ref()
            .and_then(|preview| preview.created_date_time.clone());
        // The Graph /me/chats contract used here has no group-chat picture or
        // custom-avatar presence field. Keep those unset; save_conversations
        // preserves a picture and flag already learned from ChatSvc.
        Conversation {
            id: self.id,
            provider_hidden: self.viewpoint.as_ref().and_then(|viewpoint| viewpoint.is_hidden),
            title,
            preview,
            effective_activity_at: last_message_at.clone(),
            last_message_at,
            catalog_order: Some(catalog_order as i64),
            is_active_meeting: None,
            chat_type: chat_type.into(),
            is_unread,
            muted: false,
            avatar_members: members,
            has_custom_avatar: false,
            avatar_photo_metadata_known: chat_type != "group",
            avatar_photo_ref: None,
            activity_moves_chat: None,
        }
    }
}

impl GraphMessage {
    pub(super) fn into_domain(self, chat_id: &str, current_user_id: &str) -> Message {
        let sender = self.from.and_then(|from| from.user);
        let sender_id = sender.as_ref().and_then(|user| user.id.clone());
        let sender_name = sender
            .and_then(|user| user.display_name)
            .unwrap_or_else(|| "Microsoft Teams".into());
        let body_text = self
            .body
            .as_ref()
            .and_then(|body| body.content.as_deref())
            .unwrap_or_default();
        let body = if self.deleted_date_time.is_some() {
            crate::domain::message::DELETED_MESSAGE_LABEL.into()
        } else {
            self.body.as_ref().map(GraphBody::text).unwrap_or_default()
        };
        let created_at = self
            .created_date_time
            .or(self.last_modified_date_time)
            .unwrap_or_default();
        let content = if self.deleted_date_time.is_some() {
            MessageContent::default()
        } else {
            let attachments = self.attachments.unwrap_or_default();
            let mentions = self.mentions.unwrap_or_default();
            if self
                .body
                .as_ref()
                .is_some_and(|body| body.content_type.as_deref() == Some("text"))
            {
                parse_message_text(body_text.to_owned(), attachments, mentions)
            } else {
                parse_message_content(body_text, attachments, mentions)
            }
        };
        let reactions = self
            .reactions
            .into_iter()
            .filter_map(|reaction| {
                let kind = reaction.reaction_type?;
                let user = reaction.user.and_then(|from| from.user);
                Some(crate::domain::message::MessageReaction {
                    reaction_type: kind,
                    count: 1,
                    is_mine: user
                        .as_ref()
                        .and_then(|person| person.id.as_deref())
                        .is_some_and(|id| same_user(id, current_user_id)),
                    custom_content_id: None,
                    display_name: reaction.display_name,
                    people: user
                        .map(|person| {
                            vec![crate::domain::message::ReactionPerson {
                                id: person.id.unwrap_or_default(),
                                display_name: person.display_name,
                                reacted_at: reaction.created_date_time,
                            }]
                        })
                        .unwrap_or_default(),
                })
            })
            .collect();
        let is_system = self
            .message_type
            .as_deref()
            .is_some_and(|kind| kind != "message");
        Message {
            id: self.id,
            chat_id: chat_id.into(),
            sender_id: sender_id.clone(),
            sender_name: if is_system {
                String::new()
            } else {
                sender_name
            },
            body,
            created_at,
            is_mine: sender_id
                .as_deref()
                .is_some_and(|id| same_user(id, current_user_id)),
            delivery_state: if self.deleted_date_time.is_some() {
                "deleted"
            } else if is_system {
                "system"
            } else {
                "sent"
            }
            .into(),
            read_receipt_state: None,
            is_important: matches!(self.importance.as_deref(), Some("high" | "urgent")),
            is_urgent: self.importance.as_deref() == Some("urgent"),
            reactions,
            content,
            modified_at: None,
        }
    }
}

impl GraphBody {
    fn text(&self) -> String {
        let content = self.content.as_deref().unwrap_or_default();
        if self.content_type.as_deref() == Some("text") {
            content.to_owned()
        } else {
            plain_text(content)
        }
    }
}

#[cfg(test)]
mod message_mapping_tests {
    use super::*;
    use crate::domain::message_content::MessageBlock;

    #[test]
    fn graph_html_text_is_mapped_once_and_body_remains_only_a_fallback() {
        let graph_message: GraphMessage = serde_json::from_value(serde_json::json!({
            "id": "synthetic-message-1",
            "createdDateTime": "2026-12-10T12:00:00Z",
            "messageType": "message",
            "from": { "user": { "id": "sender-1", "displayName": "Fixture Sender" } },
            "body": { "contentType": "html", "content": "<p>fixture text once</p>" }
        }))
        .expect("synthetic Graph message should deserialize");

        let mapped = graph_message.into_domain("synthetic-chat", "other-user");

        assert_eq!(mapped.body, "fixture text once");
        assert_eq!(
            mapped.content.blocks,
            vec![MessageBlock::Text {
                text: "fixture text once".into()
            }]
        );
    }
}
