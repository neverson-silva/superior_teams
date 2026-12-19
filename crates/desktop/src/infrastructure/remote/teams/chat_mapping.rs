use super::*;

impl GraphChat {
    pub(super) fn unread_state(&self, current_user_id: &str) -> Option<bool> {
        let preview = self.last_message_preview.as_ref()?;
        if preview.is_deleted == Some(true)
            || preview
                .message_type
                .as_deref()
                .is_some_and(|kind| !kind.eq_ignore_ascii_case("message"))
        {
            return Some(false);
        }
        let created_at = preview.created_date_time.as_deref()?;
        let sender_id = preview.from.as_ref().and_then(GraphFrom::identity_id);
        if sender_id.is_some_and(|sender| same_user(sender, current_user_id)) {
            return Some(false);
        }
        let Some(viewpoint) = self.viewpoint.as_ref() else {
            // An incoming last message alone does not prove it is unread. If
            // Graph omitted this user's read horizon, leave the state unknown.
            return None;
        };
        if let Some(last_read_at) = viewpoint.last_message_read_date_time.as_deref() {
            let created_at = chrono::DateTime::parse_from_rfc3339(created_at).ok()?;
            let last_read_at = chrono::DateTime::parse_from_rfc3339(last_read_at).ok()?;
            return Some(created_at > last_read_at);
        }
        sender_id.map(|sender| !same_user(sender, current_user_id))
    }

    pub(super) fn into_domain(self, current_user_id: &str, catalog_order: usize) -> Conversation {
        let is_echo_test_chat =
            self.members.iter().any(|member| {
                member
                    .user_id
                    .as_deref()
                    .or(member.id.as_deref())
                    .is_some_and(super::catalog_mapping::is_echo_test_bot_id)
            }) || super::catalog_mapping::direct_chat_peer(&self.id, current_user_id)
                .as_deref()
                .is_some_and(super::catalog_mapping::is_echo_test_bot_id)
                || self
                    .last_message_preview
                    .as_ref()
                    .and_then(|preview| preview.from.as_ref())
                    .and_then(GraphFrom::identity_id)
                    .is_some_and(super::catalog_mapping::is_echo_test_bot_id);
        let is_unread = self.unread_state(current_user_id);
        let is_mentioned = is_unread == Some(true)
            && self
                .last_message_preview
                .as_ref()
                .and_then(|preview| preview.mentions.as_ref())
                .is_some_and(|mentions| {
                    super::catalog_mapping::message_mentions_user(mentions, current_user_id)
                });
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
        let last_sender = self
            .last_message_preview
            .as_ref()
            .and_then(|preview| preview.from.as_ref());
        let last_sender_is_application =
            last_sender.is_some_and(|sender| sender.application.is_some());
        let last_sender_id = last_sender
            .and_then(GraphFrom::identity_id)
            .map(|sender_id| {
                if last_sender_is_application {
                    super::chat_service::normalized_bot_profile_mri(sender_id)
                        .unwrap_or_else(|| sender_id.to_owned())
                } else {
                    sender_id.to_owned()
                }
            });
        let last_sender_name = self
            .last_message_preview
            .as_ref()
            .and_then(|preview| preview.from.as_ref())
            .and_then(GraphFrom::display_name)
            .map(str::to_owned);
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
        if direct
            && last_sender_is_application
            && let (Some(sender_id), Some(display_name)) =
                (last_sender_id.as_deref(), last_sender_name.as_deref())
        {
            if let Some(member) = members.iter_mut().find(|member| {
                same_user(&member.user_id, sender_id)
                    || super::chat_service::normalized_bot_profile_mri(&member.user_id).as_deref()
                        == Some(sender_id)
            }) {
                member.user_id = sender_id.to_owned();
                member.display_name = Some(display_name.to_owned());
            } else {
                members.insert(
                    0,
                    ConversationParticipant {
                        user_id: sender_id.to_owned(),
                        display_name: Some(display_name.to_owned()),
                    },
                );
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
        let suppress_latest_activity_preview = self
            .last_message_preview
            .as_ref()
            .and_then(|preview| preview.message_type.as_deref())
            .is_some_and(crate::domain::message::is_chat_membership_event_type);
        let preview = if suppress_latest_activity_preview {
            String::new()
        } else {
            self.last_message_preview
                .as_ref()
                .map(|preview| {
                    if preview.is_deleted == Some(true) {
                        return crate::domain::message::DELETED_MESSAGE_LABEL.to_owned();
                    }
                    preview
                        .body
                        .as_ref()
                        .map(|body| {
                            body.chat_list_preview(
                                preview.attachments.clone(),
                                preview.mentions.clone().unwrap_or_default(),
                            )
                        })
                        .unwrap_or_default()
                })
                .unwrap_or_default()
        };
        let last_message_at = self
            .last_message_preview
            .as_ref()
            .and_then(|preview| preview.created_date_time.clone());
        // The Graph /me/chats contract used here has no group-chat picture or
        // custom-avatar presence field. Keep those unset; save_conversations
        // preserves a picture and flag already learned from ChatSvc.
        Conversation {
            id: self.id,
            provider_hidden: if is_echo_test_chat {
                Some(true)
            } else {
                self.viewpoint
                    .as_ref()
                    .and_then(|viewpoint| viewpoint.is_hidden)
            },
            title,
            preview,
            last_read_at: self
                .viewpoint
                .as_ref()
                .and_then(|viewpoint| viewpoint.last_message_read_date_time.clone()),
            effective_activity_at: last_message_at.clone(),
            last_message_at,
            catalog_order: Some(catalog_order as i64),
            is_active_meeting: None,
            chat_type: chat_type.into(),
            is_unread,
            is_mentioned,
            muted: false,
            muted_known: false,
            avatar_members: members,
            has_custom_avatar: false,
            avatar_photo_metadata_known: chat_type != "group",
            avatar_photo_ref: None,
            activity_moves_chat: None,
            suppress_latest_activity_preview,
        }
    }
}

impl GraphMessage {
    pub(super) fn into_channel_thread(
        mut self,
        team_id: &str,
        channel_id: &str,
        current_user_id: &str,
    ) -> ChannelPostThread {
        let subject = self.subject.take();
        let embedded_replies = self.replies.take().unwrap_or_default();
        let reply_count = embedded_replies.len();
        let history_id = crate::domain::teams::channel_history_key(team_id, channel_id);
        let root = self.into_domain(&history_id, current_user_id);
        let post = ChannelMessage {
            id: root.id.clone(),
            team_id: team_id.to_owned(),
            channel_id: channel_id.to_owned(),
            subject,
            sender_id: root.sender_id,
            sender_name: root.sender_name,
            body: root.body,
            created_at: root.created_at,
            is_mine: root.is_mine,
            delivery_state: root.delivery_state,
            is_important: root.is_important,
            is_urgent: root.is_urgent,
            reactions: root.reactions,
            attachments: Vec::new(),
            content: root.content,
        };

        let mut replies = embedded_replies
            .into_iter()
            .map(|reply| {
                let message = reply.into_domain(&history_id, current_user_id);
                ChannelReply {
                    id: message.id,
                    team_id: team_id.to_owned(),
                    channel_id: channel_id.to_owned(),
                    parent_message_id: post.id.clone(),
                    sender_id: message.sender_id,
                    sender_name: message.sender_name,
                    body: message.body,
                    created_at: message.created_at,
                    is_mine: message.is_mine,
                    delivery_state: message.delivery_state,
                    is_important: message.is_important,
                    is_urgent: message.is_urgent,
                    reactions: message.reactions,
                    content: message.content,
                }
            })
            .collect::<Vec<_>>();
        replies.sort_by(|left, right| {
            left.created_at
                .cmp(&right.created_at)
                .then_with(|| left.id.cmp(&right.id))
        });
        if replies.len() > 3 {
            replies.drain(..replies.len() - 3);
        }

        ChannelPostThread {
            post,
            reply_count,
            replies,
        }
    }

    pub(super) fn into_domain(self, chat_id: &str, current_user_id: &str) -> Message {
        let graph_sender_id = self
            .from
            .as_ref()
            .and_then(GraphFrom::identity_id)
            .map(str::to_owned);
        let sender_name = self
            .from
            .as_ref()
            .and_then(GraphFrom::display_name)
            .unwrap_or("Microsoft Teams")
            .to_owned();
        let body_text = self
            .body
            .as_ref()
            .and_then(|body| body.content.as_deref())
            .unwrap_or_default();
        let message_type = self.message_type.as_deref().unwrap_or("message");
        let is_system_message =
            !message_type.eq_ignore_ascii_case("message") || self.event_detail.is_some();
        let event_detail = self.event_detail.clone().or_else(|| {
            is_system_message.then(|| {
                json!({
                    "@odata.type": "#microsoft.graph.eventMessageDetail",
                    "providerMessageType": message_type,
                })
            })
        });
        let event_type = event_detail
            .as_ref()
            .and_then(|detail| detail.get("@odata.type"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        let meeting_started = event_type.ends_with("callStartedEventMessageDetail");
        let event_actor_id = event_detail.as_ref().and_then(|detail| {
            detail
                .pointer("/initiator/user/id")
                .or_else(|| detail.pointer("/initiator/application/id"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        });
        let sender_id = event_actor_id.or(graph_sender_id);
        let body = if self.deleted_date_time.is_some() {
            crate::domain::message::DELETED_MESSAGE_LABEL.into()
        } else if meeting_started {
            crate::domain::message::MEETING_STARTED_LABEL.to_owned()
        } else if is_system_message {
            crate::domain::message::SYSTEM_EVENT_LABEL.to_owned()
        } else {
            self.body.as_ref().map(GraphBody::text).unwrap_or_default()
        };
        let created_at = self
            .created_date_time
            .or(self.last_modified_date_time.clone())
            .unwrap_or_default();
        let mut content = if self.deleted_date_time.is_some() {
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
        if self.deleted_date_time.is_none()
            && let Some(detail) = event_detail.as_ref()
            && is_system_message
        {
            let kind = graph_event_kind(detail);
            content.meeting_event = Some(json!({
                "kind": kind,
                "detail": detail,
                "providerBody": body_text,
            }));
        }
        let mut reactions = Vec::<crate::domain::message::MessageReaction>::new();
        for reaction in self.reactions {
            let Some(kind) = reaction.reaction_type else {
                continue;
            };
            let (reaction_type, custom_content_id) = if kind.eq_ignore_ascii_case("custom") {
                let Some(custom_content_id) =
                    reaction.reaction_content_url.as_deref().and_then(|url| {
                        crate::infrastructure::remote::message_content::
                            hosted_content_id_for_message(url, chat_id, &self.id)
                    })
                else {
                    continue;
                };
                (
                    format!("custom:{custom_content_id}"),
                    Some(custom_content_id),
                )
            } else {
                (
                    crate::domain::message::reaction_unicode(&kind).to_owned(),
                    None,
                )
            };
            let Some(user) = reaction.user.and_then(|from| from.user) else {
                continue;
            };
            let Some(user_id) = user.id.filter(|id| !id.trim().is_empty()) else {
                continue;
            };
            let is_mine = same_user(&user_id, current_user_id);
            let index = reactions
                .iter()
                .position(|existing| existing.reaction_type == reaction_type)
                .unwrap_or_else(|| {
                    reactions.push(crate::domain::message::MessageReaction {
                        reaction_type: reaction_type.clone(),
                        count: 0,
                        is_mine: false,
                        custom_content_id: custom_content_id.clone(),
                        display_name: reaction.display_name.clone(),
                        people: Vec::new(),
                    });
                    reactions.len() - 1
                });
            let group = &mut reactions[index];
            if group
                .people
                .iter()
                .any(|person| same_user(&person.id, &user_id))
            {
                continue;
            }
            group.is_mine |= is_mine;
            group.people.push(crate::domain::message::ReactionPerson {
                id: user_id,
                display_name: user.display_name,
                reacted_at: reaction.created_date_time,
            });
            group.count = group.count.saturating_add(1);
        }
        let is_system = is_system_message;
        Message {
            id: self.id,
            chat_id: chat_id.into(),
            sender_id: sender_id.clone(),
            sender_name: if is_system {
                event_detail
                    .as_ref()
                    .and_then(|detail| {
                        detail
                            .pointer("/initiator/user/displayName")
                            .or_else(|| detail.pointer("/initiator/application/displayName"))
                    })
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned)
                    .or_else(|| {
                        event_detail
                            .as_ref()
                            .and_then(|detail| detail.pointer("/member/displayName"))
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|name| !name.is_empty())
                            .map(str::to_owned)
                    })
                    .or_else(|| {
                        let name = sender_name.trim();
                        (!name.is_empty() && !name.eq_ignore_ascii_case("Microsoft Teams"))
                            .then(|| name.to_owned())
                    })
                    .unwrap_or_default()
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
            modified_at: self.last_modified_date_time,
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

    fn chat_list_preview(&self, attachments: Vec<Value>, mentions: Vec<Value>) -> String {
        let content = self.content.as_deref().unwrap_or_default();
        let plain_text = self
            .content_type
            .as_deref()
            .is_some_and(|kind| kind.eq_ignore_ascii_case("text"));
        format_message_preview_body(content, plain_text, attachments, mentions)
    }
}

#[cfg(test)]
mod message_mapping_tests {
    use super::*;
    use crate::domain::message_content::MessageBlock;

    #[test]
    fn graph_chat_catalog_preview_compacts_html_before_persisting_the_row() {
        let graph_chat: GraphChat = serde_json::from_value(serde_json::json!({
            "id": "19:me_other@thread.v2",
            "chatType": "group",
            "lastMessagePreview": {
                "body": {
                    "contentType": "html",
                    "content": "<p>Oziel Pereira Neves:</p><p>Vitor, eu consegui finalizar.</p>"
                },
                "createdDateTime": "2026-12-16T12:00:00Z",
                "messageType": "message"
            }
        }))
        .expect("synthetic Graph chat should deserialize");

        let mapped = graph_chat.into_domain("me", 0);
        assert_eq!(
            mapped.preview,
            "Oziel Pereira Neves: Vitor, eu consegui finalizar."
        );
        assert!(!mapped.preview.contains('\n'));
    }

    #[test]
    fn graph_deleted_chat_preview_keeps_its_system_summary() {
        let graph_chat: GraphChat = serde_json::from_value(serde_json::json!({
            "id": "19:me_other@thread.v2",
            "chatType": "group",
            "lastMessagePreview": {
                "body": {"contentType":"html", "content":"<p>old body</p>"},
                "createdDateTime": "2026-12-16T12:00:00Z",
                "isDeleted": true,
                "messageType": "message"
            }
        }))
        .expect("synthetic deleted Graph chat should deserialize");

        let mapped = graph_chat.into_domain("me", 0);
        assert_eq!(
            mapped.preview,
            crate::domain::message::DELETED_MESSAGE_LABEL
        );
    }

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
