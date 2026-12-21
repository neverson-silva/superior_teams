use super::message_content::MessageContent;
use serde::{Deserialize, Serialize};

// Stable presentation tokens keep persisted previews locale-neutral. QML
// resolves these tokens against the active MessageCatalog at render time.
pub const DELETED_MESSAGE_LABEL: &str = "⟪i18n:chat-preview.deleted⟫";
pub(crate) const MEETING_MEMBER_JOINED_LABEL: &str = "⟪i18n:chat-preview.meetingMemberJoined⟫";
pub(crate) const MEETING_STARTED_LABEL: &str = "⟪i18n:chat-preview.meetingStartedGeneric⟫";
pub(crate) const MEETING_ENDED_LABEL: &str = "⟪i18n:chat-preview.meetingEnded⟫";
pub(crate) const SYSTEM_EVENT_LABEL: &str = "⟪i18n:chat-preview.systemEventGeneric⟫";

pub(crate) fn is_meeting_chat_id(id: &str) -> bool {
    id.get(.."19:meeting_".len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("19:meeting_"))
}

pub(crate) fn is_meeting_join_activity(message_type: &str) -> bool {
    matches!(
        message_type,
        "ThreadActivity/AddMember" | "ThreadActivity/MemberJoined"
    )
}

pub(crate) fn chat_membership_event_kind(message_type: &str) -> Option<&'static str> {
    match message_type.trim().to_ascii_lowercase().as_str() {
        "threadactivity/addmember"
        | "threadactivity/memberadded"
        | "event/memberadded"
        | "event/membersadded"
        | "membersaddedeventmessagedetail" => Some("membersAdded"),
        "threadactivity/deletemember"
        | "threadactivity/removemember"
        | "threadactivity/memberremoved"
        | "event/memberremoved"
        | "event/membersdeleted"
        | "membersdeletedeventmessagedetail" => Some("membersRemoved"),
        "threadactivity/memberjoined"
        | "event/membersjoined"
        | "membersjoinedeventmessagedetail" => Some("membersJoined"),
        "threadactivity/memberleft" | "event/membersleft" | "memberslefteventmessagedetail" => {
            Some("memberLeft")
        }
        _ => None,
    }
}

pub(crate) fn is_chat_membership_event_type(message_type: &str) -> bool {
    chat_membership_event_kind(message_type).is_some()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Conversation {
    pub id: String,
    /// Visibility reported by the provider for the signed-in account.
    #[serde(default, skip_serializing)]
    pub provider_hidden: Option<bool>,
    pub title: String,
    pub preview: String,
    pub last_message_at: Option<String>,
    /// Provider's read horizon for the current account, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_read_at: Option<String>,
    /// Sidebar ordering timestamp from eligible provider activity, separate from
    /// the history timestamp displayed with the preview.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_activity_at: Option<String>,
    /// Position in the last authoritative Teams conversation catalog page.
    /// Kept locally so re-opening the app does not reconstruct server order
    /// from timestamps that can differ for system and meeting events.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_order: Option<i64>,
    /// True when cached call activity has a start event without a matching end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_active_meeting: Option<bool>,
    pub chat_type: String,
    pub is_unread: Option<bool>,
    /// True when the current user's unread message contains a direct mention.
    #[serde(default)]
    pub is_mentioned: bool,
    /// Effective notification mute state. ChatSvc provides the default when
    /// available, and an explicit device preference overrides it.
    #[serde(default)]
    pub muted: bool,
    /// Whether the provider's notification-alert property was present in the
    /// last authoritative chat catalog row.
    #[serde(default)]
    pub muted_known: bool,
    #[serde(default)]
    pub avatar_members: Vec<ConversationParticipant>,
    #[serde(default)]
    pub has_custom_avatar: bool,
    /// Whether the provider supplied authoritative group-photo metadata.
    /// Graph's chat catalog omits this field, so those rows must be resolved
    /// lazily through ChatSvc before treating a participant mosaic as final.
    #[serde(default)]
    pub avatar_photo_metadata_known: bool,
    #[serde(default, skip_serializing)]
    pub avatar_photo_ref: Option<String>,
    /// ChatSvc roster events such as leaving/removing a member or renaming a
    /// conversation are retained in local history but do not move the chat in Teams.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity_moves_chat: Option<bool>,
    /// The provider confirmed that the latest activity is a member change.
    /// Keep it in history, but omit it from the chat-list preview.
    #[serde(default, skip_serializing)]
    pub(crate) suppress_latest_activity_preview: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationParticipant {
    pub user_id: String,
    pub display_name: Option<String>,
}

/// Semantic identity class derived from the provider's stable identity form.
/// Teams bot MRIs use the `28:` namespace; unknown values remain unknown so a
/// missing user UUID is never treated as proof of a human participant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConversationParticipantKind {
    Human,
    Application,
    Unknown,
}

impl ConversationParticipantKind {
    pub fn from_provider_id(id: &str) -> Self {
        let id = id.trim();
        if id
            .get(..3)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("28:"))
        {
            return Self::Application;
        }
        if id
            .get(..8)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("8:orgid:"))
            || uuid::Uuid::parse_str(id).is_ok()
        {
            return Self::Human;
        }
        Self::Unknown
    }
}

impl ConversationParticipant {
    pub fn identity_kind(&self) -> ConversationParticipantKind {
        ConversationParticipantKind::from_provider_id(&self.user_id)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatTab {
    pub id: String,
    pub display_name: String,
    pub app_name: Option<String>,
    pub web_url: Option<String>,
}

pub fn same_user(left: &str, right: &str) -> bool {
    fn strip_mri_prefix(id: &str) -> &str {
        let id = id.trim();
        if id
            .get(..8)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("8:orgid:"))
        {
            &id[8..]
        } else if id
            .get(..7)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("8:live:"))
        {
            &id[7..]
        } else {
            id
        }
    }
    let left = strip_mri_prefix(left);
    let right = strip_mri_prefix(right);
    !left.is_empty() && left.eq_ignore_ascii_case(right)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatUnreadState {
    pub chat_id: String,
    pub is_unread: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedMessage {
    pub conversation_id: String,
    pub message_id: String,
    pub root_id: String,
    pub author_id: Option<String>,
    pub author_name: Option<String>,
    pub preview: String,
    pub saved_at: String,
    pub topic: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationPage {
    pub items: Vec<Conversation>,
    pub has_more: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMember {
    pub id: Option<String>,
    pub user_id: Option<String>,
    pub display_name: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    pub roles: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateChatInput {
    pub recipients: Vec<String>,
    #[serde(default)]
    pub guest_recipients: Vec<String>,
    pub topic: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: String,
    pub chat_id: String,
    pub sender_id: Option<String>,
    pub sender_name: String,
    pub body: String,
    pub created_at: String,
    pub is_mine: bool,
    pub delivery_state: String,
    /// Populated only when Teams provides a real read-receipt state for this message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_receipt_state: Option<String>,
    #[serde(default)]
    pub is_important: bool,
    #[serde(default)]
    pub is_urgent: bool,
    #[serde(default)]
    pub reactions: Vec<MessageReaction>,
    #[serde(default)]
    pub content: MessageContent,
    #[serde(default)]
    pub modified_at: Option<String>,
}

impl Message {
    pub fn is_membership_change_event(&self) -> bool {
        self.content.is_membership_change_event()
    }

    /// Produces a non-empty sidebar summary from the actual message payload.
    /// Structured content takes precedence over Graph's flattened body so a
    /// reply preview does not accidentally show only its quoted message.
    pub fn sidebar_preview(&self) -> String {
        self.sidebar_preview_with_group_sender(false, None)
    }

    /// Group conversation rows identify the author for every ordinary message.
    pub fn sidebar_preview_for_conversation(&self, is_group: bool) -> String {
        self.sidebar_preview_with_group_sender(is_group, None)
    }

    pub fn sidebar_preview_with_group_sender(
        &self,
        is_group: bool,
        fallback_sender_name: Option<&str>,
    ) -> String {
        if self.delivery_state == "deleted" {
            return if self.body.trim().is_empty() {
                DELETED_MESSAGE_LABEL.to_owned()
            } else {
                self.body.clone()
            };
        }
        let body = self.content.sidebar_preview_body(&self.body);
        if body.is_empty() || self.delivery_state == "system" {
            return body;
        }
        if self.is_mine {
            format!("⟪i18n:chat-preview.you⟫: {body}")
        } else if is_group || self.content.is_attachment_only() {
            let sender = self.sender_name.trim();
            let sender = if sender.is_empty() || sender.eq_ignore_ascii_case("Microsoft Teams") {
                fallback_sender_name.unwrap_or(sender).trim()
            } else {
                sender
            };
            if sender.is_empty() {
                body
            } else {
                let first_name = sender.split_whitespace().next().unwrap_or(sender);
                format!("{first_name}: {body}")
            }
        } else {
            body
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageReaction {
    pub reaction_type: String,
    pub count: u32,
    pub is_mine: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_content_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub people: Vec<ReactionPerson>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReactionPerson {
    pub id: String,
    pub display_name: Option<String>,
    pub reacted_at: Option<String>,
}

pub fn reaction_unicode(reaction_type: &str) -> &str {
    match reaction_type {
        "like" => "👍",
        "heart" => "❤️",
        "laugh" => "😂",
        "surprised" => "😮",
        "sad" => "😢",
        "angry" => "😠",
        _ => reaction_type,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessagePage {
    pub items: Vec<Message>,
    pub has_more_older: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageWindowCursor {
    pub id: String,
    pub created_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageIdPage {
    pub items: Vec<MessageWindowCursor>,
    pub has_more_older: bool,
    #[serde(default)]
    pub has_more_newer: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessageSearchResult {
    pub message_id: String,
    pub chat_id: String,
    pub summary: String,
    pub sender_name: String,
    pub created_at: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessageSearchPage {
    pub items: Vec<ChatMessageSearchResult>,
    pub next_offset: Option<usize>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationMessageSearchResult {
    pub message_id: String,
    pub chat_id: String,
    pub summary: String,
    pub sender_name: String,
    pub created_at: String,
    pub is_mine: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationMessageSearchPage {
    pub items: Vec<ConversationMessageSearchResult>,
    pub next_offset: Option<usize>,
    /// True when older remote history still exists beyond the bounded scan.
    pub has_more_history: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationMessageSearchFilters {
    pub sender: Option<String>,
    pub after: Option<String>,
    pub before: Option<String>,
    pub attachments_only: bool,
    pub mentions_only: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationMessageContext {
    pub chat_id: String,
    pub target_message_id: String,
    pub items: Vec<Message>,
    pub has_more_older: bool,
    pub has_more_newer: bool,
}

impl Message {
    /// Applies the actor's reaction delta after Graph confirms setReaction or
    /// unsetReaction. The server's 204 is authoritative for this one actor;
    /// other participants' reactions are left untouched until the next read.
    pub fn apply_confirmed_reaction(&mut self, user_id: &str, reaction_type: &str, remove: bool) {
        let index = self
            .reactions
            .iter()
            .position(|reaction| reaction.reaction_type == reaction_type);
        let is_in_people = |reaction: &MessageReaction| {
            reaction
                .people
                .iter()
                .any(|person| same_user(&person.id, user_id))
        };

        if remove {
            let Some(index) = index else { return };
            let reaction = &mut self.reactions[index];
            if !reaction.is_mine && !is_in_people(reaction) {
                return;
            }
            reaction.count = reaction.count.saturating_sub(1);
            reaction.is_mine = false;
            reaction
                .people
                .retain(|person| !same_user(&person.id, user_id));
            if reaction.count == 0 {
                self.reactions.remove(index);
            }
            return;
        }

        if let Some(index) = index {
            let reaction = &mut self.reactions[index];
            if !reaction.is_mine && !is_in_people(reaction) {
                reaction.count = reaction.count.saturating_add(1);
                reaction.people.push(ReactionPerson {
                    id: user_id.to_owned(),
                    display_name: None,
                    reacted_at: Some(chrono_now()),
                });
            }
            reaction.is_mine = true;
        } else {
            self.reactions.push(MessageReaction {
                reaction_type: reaction_type.to_owned(),
                count: 1,
                is_mine: true,
                custom_content_id: None,
                display_name: None,
                people: vec![ReactionPerson {
                    id: user_id.to_owned(),
                    display_name: None,
                    reacted_at: Some(chrono_now()),
                }],
            });
        }
    }

    pub fn pending(id: String, chat_id: String, sender_name: String, body: String) -> Self {
        Self {
            id,
            chat_id,
            sender_id: None,
            sender_name,
            body,
            created_at: chrono_now(),
            is_mine: true,
            delivery_state: "pending".to_string(),
            read_receipt_state: None,
            is_important: false,
            is_urgent: false,
            reactions: Vec::new(),
            content: MessageContent::default(),
            modified_at: None,
        }
    }
}

fn chrono_now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

#[cfg(test)]
mod sidebar_preview_tests {
    use super::*;
    use crate::domain::message_content::MessageBlock;

    fn message() -> Message {
        Message {
            id: "m1".into(),
            chat_id: "c1".into(),
            sender_id: Some("u1".into()),
            sender_name: "Ana".into(),
            body: "quoted text only".into(),
            created_at: "2026-11-20T12:00:00Z".into(),
            is_mine: true,
            delivery_state: "sent".into(),
            read_receipt_state: None,
            is_important: false,
            is_urgent: false,
            reactions: Vec::new(),
            content: MessageContent::default(),
            modified_at: None,
        }
    }

    #[test]
    fn preview_uses_reply_text_instead_of_quoted_body_and_marks_my_message() {
        let mut message = message();
        message.content.blocks = vec![
            MessageBlock::Quote {
                message_id: "quoted-id".into(),
                sender_name: Some("João".into()),
                time: None,
                preview: "quoted text only".into(),
                media: Vec::new(),
            },
            MessageBlock::Text {
                text: "  Sim, vou revisar agora.  ".into(),
            },
        ];
        assert_eq!(
            message.sidebar_preview(),
            "⟪i18n:chat-preview.you⟫: Sim, vou revisar agora."
        );
    }

    #[test]
    fn preview_does_not_blank_known_content_and_preserves_deleted_label() {
        let mut message = message();
        message.body.clear();
        assert_eq!(message.sidebar_preview(), "");
        message.delivery_state = "deleted".into();
        message.body.clear();
        assert_eq!(message.sidebar_preview(), DELETED_MESSAGE_LABEL);
    }

    #[test]
    fn preview_describes_images_and_contextualizes_the_sender() {
        let mut message = message();
        message.is_mine = false;
        message.body.clear();
        message.content.blocks = vec![MessageBlock::Image {
            source: crate::domain::message_content::ImageSource::Unavailable,
            alt: String::new(),
            width: None,
            height: None,
            inline_emoji: false,
            custom_emoji: None,
        }];
        assert_eq!(
            message.sidebar_preview(),
            "Ana: ⟪i18n:chat-preview.imageOne⟫"
        );

        message.is_mine = true;
        assert_eq!(
            message.sidebar_preview(),
            "⟪i18n:chat-preview.you⟫: ⟪i18n:chat-preview.imageOne⟫"
        );
    }

    #[test]
    fn preview_deduplicates_inline_images_and_graph_attachment_metadata() {
        let mut message = message();
        message.is_mine = false;
        message.body.clear();
        message.content.blocks = vec![MessageBlock::Image {
            source: crate::domain::message_content::ImageSource::Unavailable,
            alt: String::new(),
            width: None,
            height: None,
            inline_emoji: false,
            custom_emoji: None,
        }];
        message.content.attachments = vec![serde_json::json!({
            "contentType": "image/png",
            "name": "inline.png"
        })];
        assert_eq!(
            message.sidebar_preview(),
            "Ana: ⟪i18n:chat-preview.imageOne⟫"
        );

        message.content.blocks.push(MessageBlock::Image {
            source: crate::domain::message_content::ImageSource::Unavailable,
            alt: String::new(),
            width: None,
            height: None,
            inline_emoji: false,
            custom_emoji: None,
        });
        assert_eq!(
            message.sidebar_preview(),
            "Ana: ⟪i18n:chat-preview.images|count=2⟫"
        );
    }

    #[test]
    fn preview_classifies_graph_video_file_and_adaptive_card_attachments() {
        let mut message = message();
        message.body.clear();
        message.content.attachments = vec![
            serde_json::json!({"contentType":"video/mp4","name":"demo.mp4"}),
            serde_json::json!({"contentType":"reference","name":"planilha.xlsx"}),
            serde_json::json!({"contentType":"application/vnd.microsoft.card.adaptive"}),
        ];
        assert_eq!(
            message.sidebar_preview(),
            "⟪i18n:chat-preview.you⟫: ⟪i18n:chat-preview.videoOne⟫ · ⟪i18n:chat-preview.fileOne⟫ · ⟪i18n:chat-preview.cardOne⟫"
        );
    }

    #[test]
    fn confirmed_reaction_delta_adds_actor_once_and_preserves_other_people() {
        let mut message = message();
        message.reactions.push(MessageReaction {
            reaction_type: "👍".into(),
            count: 1,
            is_mine: false,
            custom_content_id: None,
            display_name: None,
            people: vec![ReactionPerson {
                id: "u2".into(),
                display_name: Some("Bia".into()),
                reacted_at: None,
            }],
        });

        message.apply_confirmed_reaction("u1", "👍", false);
        message.apply_confirmed_reaction("u1", "👍", false);
        let reaction = &message.reactions[0];
        assert_eq!(reaction.count, 2);
        assert!(reaction.is_mine);
        assert_eq!(reaction.people.len(), 2);
    }

    #[test]
    fn confirmed_reaction_removal_keeps_other_people_and_removes_empty_group() {
        let mut message = message();
        message.reactions.push(MessageReaction {
            reaction_type: "❤️".into(),
            count: 2,
            is_mine: true,
            custom_content_id: None,
            display_name: None,
            people: vec![
                ReactionPerson {
                    id: "u1".into(),
                    display_name: Some("Ana".into()),
                    reacted_at: None,
                },
                ReactionPerson {
                    id: "u2".into(),
                    display_name: Some("Bia".into()),
                    reacted_at: None,
                },
            ],
        });
        message.apply_confirmed_reaction("u1", "❤️", true);
        assert_eq!(message.reactions[0].count, 1);
        assert!(!message.reactions[0].is_mine);
        assert_eq!(message.reactions[0].people[0].id, "u2");

        message.apply_confirmed_reaction("u2", "❤️", true);
        assert!(message.reactions.is_empty());
    }
}
