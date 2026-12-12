use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageContent {
    #[serde(default)]
    pub blocks: Vec<MessageBlock>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mentions: Vec<Value>,
    /// Provider-normalized meeting activity details retained with the local message.
    /// This is optional so existing `content_json` rows remain compatible.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meeting_event: Option<Value>,
    /// ChatSvc can omit the rich-card attachment for bot and announcement messages.
    /// Keep those messages eligible for recovery on later refreshes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub card_attachment_pending: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum MessageBlock {
    Text {
        text: String,
    },
    Link {
        text: String,
        url: String,
    },
    Mention {
        text: String,
        #[serde(
            rename = "userId",
            alias = "user_id",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        user_id: Option<String>,
    },
    List {
        ordered: bool,
        start: Option<i32>,
        reversed: bool,
        items: Vec<MessageListItem>,
    },
    Quote {
        message_id: String,
        sender_name: Option<String>,
        time: Option<String>,
        preview: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        media: Vec<MessageBlock>,
    },
    Code {
        language: String,
        code: String,
    },
    Card {
        title: String,
        blocks: Vec<MessageBlock>,
        actions: Vec<CardLink>,
    },
    Image {
        source: ImageSource,
        alt: String,
        width: Option<u32>,
        height: Option<u32>,
        #[serde(
            default,
            rename = "inlineEmoji",
            skip_serializing_if = "std::ops::Not::not"
        )]
        inline_emoji: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CardLink {
    pub label: String,
    pub url: String,
}

pub(crate) fn is_teams_card_attachment(attachment: &Value) -> bool {
    let kind = attachment
        .get("contentType")
        .or_else(|| attachment.get("contenttype"))
        .or_else(|| attachment.get("mimeType"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    kind.starts_with("application/vnd.microsoft.card.")
        || kind.starts_with("application/vnd.microsoft.teams.card.")
        || kind == "application/vnd.microsoft.teams.messaging-announcementbanner"
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MessageListItem {
    pub value: Option<i32>,
    pub blocks: Vec<MessageBlock>,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ImageSource {
    Hosted { id: String },
    Teams { url: String },
    Public { url: String },
    Unavailable,
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum OutgoingBlock {
    Text {
        text: String,
        #[serde(default)]
        mentions: Vec<OutgoingMention>,
    },
    Code {
        language: String,
        code: String,
    },
    Image {
        name: String,
        base64: String,
        mime_type: String,
    },
    File {
        path: String,
        name: String,
    },
    Quote {
        message_id: String,
        sender_name: String,
        time: String,
        preview: String,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutgoingMention {
    /// UTF-16 code-unit offset used by the browser text control.
    pub start: usize,
    /// UTF-16 code-unit length used by the browser text control.
    pub length: usize,
    pub user_id: String,
}

pub const MAX_MESSAGE_IMAGE_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_MESSAGE_CONTENT_BYTES: usize = 8 * 1024 * 1024;

impl MessageContent {
    /// ChatSvc can flatten announcement cards into an adjacent duplicate of
    /// their text while omitting the attachment that carries the card layout.
    /// This identifies that shape so the remote adapter can recover the
    /// structured attachment through the provider's detail route before treating the page as fresh.
    pub fn needs_card_attachment_recovery(&self, body: &str) -> bool {
        if self.attachments.iter().any(is_teams_card_attachment)
            || self
                .leaf_blocks()
                .any(|block| matches!(block, MessageBlock::Card { .. }))
        {
            return false;
        }
        if self.card_attachment_pending {
            return true;
        }
        let flattened = body
            .chars()
            .filter(|character| !character.is_whitespace())
            .collect::<Vec<_>>();
        if flattened.len() < 8 || flattened.len() % 2 != 0 {
            return false;
        }
        let midpoint = flattened.len() / 2;
        flattened[..midpoint] == flattened[midpoint..]
    }

    pub fn media_blocks(&self) -> impl Iterator<Item = &MessageBlock> {
        let mut sources = std::collections::HashSet::new();
        self.leaf_blocks()
            .flat_map(|block| match block {
                MessageBlock::Image { .. } => std::slice::from_ref(block).iter(),
                MessageBlock::Quote { media, .. } => media.iter(),
                MessageBlock::Card { blocks, .. } => blocks.iter(),
                _ => [].iter(),
            })
            .filter(move |block| match block {
                MessageBlock::Image {
                    source,
                    inline_emoji,
                    ..
                } => *inline_emoji || sources.insert(source),
                _ => false,
            })
    }

    pub fn leaf_blocks(&self) -> impl Iterator<Item = &MessageBlock> {
        let mut current = self.blocks.iter();
        let mut stack = Vec::new();
        std::iter::from_fn(move || {
            loop {
                match current.next() {
                    Some(MessageBlock::List { items, .. }) if !items.is_empty() => {
                        stack.push(std::mem::replace(&mut current, items[0].blocks.iter()));
                        stack.extend(items.iter().skip(1).rev().map(|item| item.blocks.iter()));
                    }
                    Some(MessageBlock::List { .. }) => {}
                    Some(block) => return Some(block),
                    None => current = stack.pop()?,
                }
            }
        })
    }

    pub fn preview(&self) -> String {
        let block_images = self
            .leaf_blocks()
            .filter(|block| {
                matches!(
                    block,
                    MessageBlock::Image {
                        inline_emoji: false,
                        ..
                    }
                )
            })
            .count();
        let attachments = self.attachment_preview_counts();
        let block_gifs = self
            .leaf_blocks()
            .filter(|block| image_block_is_gif(block))
            .count();
        let images = block_images.max(attachments.images + attachments.gifs);
        let gifs = block_gifs.max(attachments.gifs).min(images);
        let mut descriptions = Vec::new();
        let mut image_inserted = false;
        for block in self.leaf_blocks() {
            match block {
                MessageBlock::Text { text } if !text.trim().is_empty() => {
                    descriptions.push(if is_standalone_http_url(text.trim()) {
                        "⟪i18n:chat-preview.sharedLink⟫".to_owned()
                    } else {
                        text.trim().to_owned()
                    });
                }
                MessageBlock::Link { text, url } if !text.trim().is_empty() => {
                    descriptions.push(if is_link_url_text(text, url) {
                        "⟪i18n:chat-preview.sharedLink⟫".to_owned()
                    } else {
                        text.trim().to_owned()
                    });
                }
                MessageBlock::Mention { text, .. } => descriptions.push(text.trim().to_owned()),
                MessageBlock::Code { .. } => {
                    descriptions.push("⟪i18n:chat-preview.codeBlock⟫".to_owned())
                }
                MessageBlock::Image {
                    inline_emoji: true,
                    alt,
                    ..
                } => {
                    descriptions.push(emoji_preview(alt));
                }
                MessageBlock::Image { .. } if !image_inserted => {
                    descriptions.push(image_preview_label(images, gifs));
                    image_inserted = true;
                }
                MessageBlock::Text { .. }
                | MessageBlock::Link { .. }
                | MessageBlock::Quote { .. }
                | MessageBlock::List { .. }
                | MessageBlock::Card { .. }
                | MessageBlock::Image { .. } => {}
            }
        }
        if !image_inserted && images > 0 {
            descriptions.push(image_preview_label(images, gifs));
        }
        let mut attachment_descriptions = Vec::new();
        if attachments.videos > 0 {
            attachment_descriptions.push(counted_action_label(
                "chat-preview.videoOne",
                "chat-preview.videos",
                attachments.videos,
            ));
        }
        if attachments.files > 0 {
            attachment_descriptions.push(counted_action_label(
                "chat-preview.fileOne",
                "chat-preview.files",
                attachments.files,
            ));
        }
        if attachments.cards > 0 {
            attachment_descriptions.push(counted_action_label(
                "chat-preview.cardOne",
                "chat-preview.cards",
                attachments.cards,
            ));
        }
        if !attachment_descriptions.is_empty() {
            descriptions.push(attachment_descriptions.join(" · "));
        }
        descriptions.join(" ")
    }

    /// Return the normalized message text used by a conversation preview.
    /// Structured content wins over the provider's flattened body so quotes
    /// and attachment summaries are not replaced by quoted or raw body text.
    pub fn sidebar_preview_body(&self, body: &str) -> String {
        let event_type = self
            .meeting_event
            .as_ref()
            .and_then(|event| event.pointer("/detail/@odata.type"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        if event_type.ends_with("callEndedEventMessageDetail") {
            return crate::domain::message::MEETING_ENDED_LABEL.to_owned();
        }

        let content_preview = self.preview();
        let preview = if !content_preview.trim().is_empty() {
            content_preview
        } else if self
            .blocks
            .iter()
            .any(|block| matches!(block, MessageBlock::Quote { .. }))
        {
            "⟪i18n:chat-preview.reply⟫".to_owned()
        } else {
            body.to_owned()
        };
        preview.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    pub fn has_attachment_preview(&self) -> bool {
        self.leaf_blocks().any(|block| {
            matches!(
                block,
                MessageBlock::Image {
                    inline_emoji: false,
                    ..
                } | MessageBlock::Card { .. }
            )
        }) || self.attachments.iter().any(|attachment| {
            attachment.as_object().is_some_and(|attachment| {
                let content_type = attachment
                    .get("contentType")
                    .or_else(|| attachment.get("contenttype"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim()
                    .to_ascii_lowercase();
                content_type != "forwardedmessagereference"
                    && content_type != "messagereference"
                    && (attachment.contains_key("contentType")
                        || attachment.contains_key("contenttype")
                        || attachment.contains_key("name"))
            })
        })
    }

    pub fn is_attachment_only(&self) -> bool {
        let blocks = || self.leaf_blocks();
        self.has_attachment_preview()
            && !blocks().any(
                |block| matches!(block, MessageBlock::Text { text } | MessageBlock::Link { text, .. } | MessageBlock::Mention { text, .. } if !text.trim().is_empty())
                    || matches!(block, MessageBlock::Image { inline_emoji: true, .. }),
            )
            || blocks().any(|block| matches!(block, MessageBlock::Link { text, url } if is_link_url_text(text, url)))
                && !blocks().any(|block| matches!(block, MessageBlock::Text { text } | MessageBlock::Mention { text, .. } if !text.trim().is_empty()))
    }

    fn attachment_preview_counts(&self) -> AttachmentPreviewCounts {
        let mut counts = AttachmentPreviewCounts::default();
        for attachment in &self.attachments {
            if !attachment.is_object() {
                continue;
            }
            let content_type = attachment
                .get("contentType")
                .or_else(|| attachment.get("contenttype"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            let name = attachment
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            let extension = name
                .rsplit_once('.')
                .map(|(_, extension)| extension)
                .unwrap_or_default();

            if content_type == "forwardedmessagereference" || content_type == "messagereference" {
                continue;
            } else if is_teams_card_attachment(attachment) {
                counts.cards += 1;
            } else if content_type.starts_with("video/")
                || matches!(extension, "mp4" | "mov" | "webm" | "m4v" | "avi")
            {
                counts.videos += 1;
            } else if content_type == "image/gif" || extension == "gif" {
                counts.gifs += 1;
            } else if content_type.starts_with("image/")
                || matches!(extension, "png" | "jpg" | "jpeg" | "webp" | "bmp")
            {
                counts.images += 1;
            } else if !content_type.is_empty() || !name.is_empty() {
                // Graph's documented `reference` attachment points to a shared
                // file; other named/content-typed attachments are files unless
                // a more specific media or card type above matched.
                counts.files += 1;
            }
        }
        counts
    }
}

#[derive(Default)]
struct AttachmentPreviewCounts {
    images: usize,
    gifs: usize,
    videos: usize,
    files: usize,
    cards: usize,
}

fn image_preview_label(images: usize, gifs: usize) -> String {
    let gif_count = gifs.min(images);
    let image_count = images.saturating_sub(gif_count);
    let mut labels = Vec::with_capacity(2);
    if image_count > 0 {
        labels.push(counted_action_label(
            "chat-preview.imageOne",
            "chat-preview.images",
            image_count,
        ));
    }
    if gif_count > 0 {
        labels.push(counted_action_label(
            "chat-preview.gifOne",
            "chat-preview.gifs",
            gif_count,
        ));
    }
    labels.join(" · ")
}

fn counted_action_label(singular_key: &str, plural_key: &str, count: usize) -> String {
    if count == 1 {
        format!("⟪i18n:{singular_key}⟫")
    } else {
        format!("⟪i18n:{plural_key}|count={count}⟫")
    }
}

fn emoji_preview(alt: &str) -> String {
    let name = alt.trim().trim_matches(':');
    if name.is_empty() {
        "⟪i18n:chat-preview.customEmoji⟫".to_owned()
    } else {
        format!(":{name}:")
    }
}

fn image_block_is_gif(block: &MessageBlock) -> bool {
    let MessageBlock::Image {
        source,
        alt,
        inline_emoji: false,
        ..
    } = block
    else {
        return false;
    };
    let source_url = match source {
        ImageSource::Teams { url } | ImageSource::Public { url } => url.as_str(),
        ImageSource::Hosted { .. } | ImageSource::Unavailable => "",
    };
    [source_url, alt.as_str()]
        .into_iter()
        .any(|value| value.to_ascii_lowercase().contains(".gif"))
}

fn is_link_url_text(text: &str, url: &str) -> bool {
    let parse = |value: &str| {
        let value = value.trim();
        let normalized = if value.starts_with("www.") {
            format!("https://{value}")
        } else {
            value.to_owned()
        };
        url::Url::parse(&normalized).ok().filter(|parsed| {
            matches!(parsed.scheme(), "http" | "https") && parsed.host_str().is_some()
        })
    };
    let Some(displayed) = parse(text) else {
        return false;
    };
    let Some(target) = parse(url) else {
        return false;
    };
    displayed.host_str() == target.host_str()
        && displayed.path() == target.path()
        && displayed.query() == target.query()
}

fn is_standalone_http_url(value: &str) -> bool {
    url::Url::parse(value.trim()).is_ok_and(|parsed| {
        matches!(parsed.scheme(), "http" | "https")
            && parsed.host_str().is_some()
            && parsed.username().is_empty()
            && parsed.password().is_none()
    })
}
