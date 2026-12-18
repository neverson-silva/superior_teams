use super::*;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(bound(deserialize = "T: Deserialize<'de>"))]
pub(super) struct ODataPage<T> {
    #[serde(default)]
    pub(super) value: Vec<T>,
    #[serde(rename = "@odata.nextLink")]
    pub(super) next_link: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GraphProfile {
    pub(super) id: String,
    pub(super) display_name: Option<String>,
    pub(super) mail: Option<String>,
    pub(super) user_principal_name: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GraphChat {
    pub(super) id: String,
    pub(super) chat_type: String,
    pub(super) topic: Option<String>,
    #[serde(default)]
    pub(super) members: Vec<GraphMember>,
    pub(super) last_message_preview: Option<GraphPreview>,
    pub(super) viewpoint: Option<GraphViewpoint>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GraphMember {
    pub(super) id: Option<String>,
    pub(super) user_id: Option<String>,
    pub(super) display_name: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GraphChatMember {
    #[serde(rename = "id")]
    _id: Option<String>,
    pub(super) user_id: Option<String>,
    #[serde(rename = "displayName")]
    _display_name: Option<String>,
    #[serde(rename = "email")]
    _email: Option<String>,
    #[serde(rename = "roles", default)]
    _roles: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GraphUploadSession {
    pub(super) upload_url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GraphUploadedItem {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) web_url: Option<String>,
    pub(super) web_dav_url: Option<String>,
    pub(super) e_tag: Option<String>,
    pub(super) parent_reference: Option<GraphParentReference>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GraphParentReference {
    pub(super) drive_id: Option<String>,
}

pub(super) struct UploadedChatFile {
    pub(super) name: String,
    pub(super) web_url: String,
    pub(super) content_url: String,
    pub(super) attachment_id: String,
    pub(super) drive_id: String,
    pub(super) item_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GraphPreview {
    pub(super) created_date_time: Option<String>,
    pub(super) is_deleted: Option<bool>,
    pub(super) message_type: Option<String>,
    pub(super) body: Option<GraphBody>,
    pub(super) from: Option<GraphFrom>,
    #[serde(default)]
    pub(super) attachments: Vec<Value>,
    pub(super) mentions: Option<Vec<Value>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GraphViewpoint {
    pub(super) last_message_read_date_time: Option<String>,
    pub(super) is_hidden: Option<bool>,
}

#[derive(Deserialize)]
pub(super) struct GraphFrom {
    pub(super) user: Option<GraphUser>,
    pub(super) application: Option<GraphApplication>,
}

#[derive(Deserialize)]
pub(super) struct GraphUser {
    pub(super) id: Option<String>,
    #[serde(rename = "displayName")]
    pub(super) display_name: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GraphDirectoryUser {
    pub(super) id: String,
    pub(super) display_name: Option<String>,
    pub(super) mail: Option<String>,
    pub(super) user_principal_name: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GraphApplication {
    pub(super) id: Option<String>,
    pub(super) display_name: Option<String>,
}

impl GraphFrom {
    pub(super) fn identity_id(&self) -> Option<&str> {
        self.user
            .as_ref()
            .and_then(|user| user.id.as_deref())
            .or_else(|| {
                self.application
                    .as_ref()
                    .and_then(|application| application.id.as_deref())
            })
    }

    pub(super) fn display_name(&self) -> Option<&str> {
        self.user
            .as_ref()
            .and_then(|user| user.display_name.as_deref())
            .or_else(|| {
                self.application
                    .as_ref()
                    .and_then(|application| application.display_name.as_deref())
            })
    }
}

#[derive(Deserialize)]
pub(super) struct GraphBody {
    pub(super) content: Option<String>,
    #[serde(rename = "contentType")]
    pub(super) content_type: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GraphMessage {
    pub(super) id: String,
    #[serde(default)]
    pub(super) subject: Option<String>,
    pub(super) created_date_time: Option<String>,
    pub(super) last_modified_date_time: Option<String>,
    pub(super) deleted_date_time: Option<String>,
    pub(super) from: Option<GraphFrom>,
    pub(super) body: Option<GraphBody>,
    pub(super) message_type: Option<String>,
    pub(super) importance: Option<String>,
    pub(super) event_detail: Option<Value>,
    pub(super) attachments: Option<Vec<Value>>,
    pub(super) mentions: Option<Vec<Value>>,
    #[serde(default)]
    pub(super) replies: Option<Vec<GraphMessage>>,
    #[serde(default)]
    pub(super) reactions: Vec<GraphReaction>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GraphReaction {
    pub(super) reaction_type: Option<String>,
    pub(super) user: Option<GraphFrom>,
    pub(super) display_name: Option<String>,
    pub(super) created_date_time: Option<String>,
    pub(super) reaction_content_url: Option<String>,
}

#[derive(Debug)]
pub(super) struct PlannedSectionWrite {
    pub(super) method: reqwest::Method,
    pub(super) url: String,
    pub(super) body: Value,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RemoteSectionKind {
    Favorites,
    UserCreated,
    Other,
}

pub(super) struct RemoteSection {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) kind: RemoteSectionKind,
    pub(super) expanded: bool,
    pub(super) chat_ids: Vec<String>,
}

pub(super) struct RemoteSectionSnapshot {
    pub(super) hierarchy_version: i64,
    pub(super) order: Vec<String>,
    pub(super) folders: Vec<RemoteSection>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MessageImageAuth {
    Graph,
    Teams,
    PublicTeamsCdn,
    Public,
}

pub(super) struct ResolvedMessageImageUrl {
    pub(super) url: Url,
    pub(super) auth: MessageImageAuth,
    pub(super) graph_fallback: Option<Url>,
}
