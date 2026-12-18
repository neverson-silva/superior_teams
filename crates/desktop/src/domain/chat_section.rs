use serde::{Deserialize, Serialize};

use super::message::Conversation;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SectionChatLoadResult {
    pub items: Vec<Conversation>,
    pub unresolved_chat_ids: Vec<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SectionKind {
    Favorites,
    Custom,
    Conversations,
    MutedChats,
    MeetingChats,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSection {
    pub id: String,
    pub title: String,
    pub kind: SectionKind,
    pub expanded: bool,
    pub chat_ids: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ChatListSectionVisibility {
    pub muted: Option<bool>,
    pub meeting: Option<bool>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SectionChange {
    Create {
        name: String,
    },
    Rename {
        section_id: String,
        name: String,
    },
    Delete {
        section_id: String,
    },
    MoveSection {
        section_id: String,
        target_id: String,
    },
    MoveChat {
        chat_id: String,
        section_id: Option<String>,
        anchor: Option<ChatAnchor>,
    },
    SetExpanded {
        section_id: String,
        expanded: bool,
    },
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatAnchor {
    pub chat_id: String,
    pub after: bool,
}
