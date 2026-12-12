use std::borrow::Cow;

use super::{classify_image_source, classify_message_link, id_text};
use crate::domain::message_content::{CardLink, MessageBlock, is_teams_card_attachment};
use serde_json::Value;

const MAX_CARDS: usize = 16;
const MAX_CARD_BYTES: usize = 128 * 1024;
const MAX_CARD_NODES: usize = 128;
const MAX_CARD_DEPTH: usize = 12;

#[derive(Default)]
pub(super) struct CardAttachments(Vec<(Option<String>, Option<MessageBlock>)>);

impl CardAttachments {
    pub(super) fn new(attachments: &[Value]) -> Self {
        let mut cards = Vec::new();
        for attachment in attachments
            .iter()
            .filter(|attachment| is_teams_card_attachment(attachment))
            .take(MAX_CARDS)
        {
            let id = attachment.get("id").and_then(id_text);
            if id.is_some() && cards.iter().any(|(known, _)| known == &id) {
                continue;
            }
            cards.push((id, Some(parse_card(attachment))));
        }
        Self(cards)
    }

    pub(super) fn take(&mut self, id: &str) -> Option<MessageBlock> {
        self.0
            .iter_mut()
            .find(|(key, _)| key.as_deref() == Some(id))?
            .1
            .take()
    }

    pub(super) fn remaining(self) -> impl Iterator<Item = MessageBlock> {
        self.0.into_iter().filter_map(|(_, card)| card)
    }
}

fn parse_card(attachment: &Value) -> MessageBlock {
    let content = match attachment.get("content") {
        Some(Value::String(json)) if json.len() <= MAX_CARD_BYTES => {
            serde_json::from_str::<Value>(json).ok().map(Cow::Owned)
        }
        Some(value @ Value::Object(_)) => Some(Cow::Borrowed(value)),
        _ => None,
    };
    let card = content.as_deref().unwrap_or(&Value::Null);
    let mut title = card_text(&card["title"]).or_else(|| card_text(&attachment["name"]));
    let mut parsed = CardBody::new();
    if card["type"].as_str() == Some("AdaptiveCard") {
        let body = items(&card["body"]);
        let mut start = 0;
        if title.is_none()
            && let Some(heading) = body.first().filter(|heading| {
                heading["type"].as_str() == Some("TextBlock")
                    && (heading["style"].as_str() == Some("heading")
                        || heading["weight"]
                            .as_str()
                            .is_some_and(|weight| weight.eq_ignore_ascii_case("bolder")))
                    && heading["selectAction"].is_null()
            })
            && let Some(text) = card_text(&heading["text"])
            && !text.contains("](")
        {
            title = Some(text);
            start = 1;
        }
        parsed.elements(&body[start..], 0);
        parsed.add_actions(&card["actions"]);
    } else {
        // Hero, Thumbnail and connector cards expose their sections directly.
        parsed.legacy_section(card);
        for section in items(&card["sections"]).iter().take(MAX_CARD_NODES) {
            parsed.legacy_section(section);
        }
    }
    if !parsed
        .blocks
        .iter()
        .any(|block| matches!(block, MessageBlock::Image { .. }))
        && let Some(url) = attachment["thumbnailUrl"].as_str()
    {
        parsed.image(&serde_json::json!({"url": url}));
    }
    if parsed.blocks.is_empty() && parsed.actions.is_empty() {
        let summary = card_text(&card["fallbackText"])
            .or_else(|| card_text(&card["summary"]))
            .or_else(|| card_text(&card["speak"]));
        if let Some(summary) = summary {
            parsed.text(summary);
        } else if title.is_none() {
            title = Some("⟪i18n:message-content.teamsCard⟫".to_owned());
        }
    }
    MessageBlock::Card {
        title: title.unwrap_or_default(),
        blocks: parsed.blocks,
        actions: parsed.actions,
    }
}

struct CardBody {
    blocks: Vec<MessageBlock>,
    actions: Vec<CardLink>,
    remaining_nodes: usize,
}

impl CardBody {
    fn new() -> Self {
        Self {
            blocks: Vec::new(),
            actions: Vec::new(),
            remaining_nodes: MAX_CARD_NODES,
        }
    }

    fn elements(&mut self, elements: &[Value], depth: usize) {
        if depth > MAX_CARD_DEPTH {
            return;
        }
        for element in elements {
            if self.remaining_nodes == 0 {
                return;
            }
            self.remaining_nodes -= 1;
            if element["isVisible"].as_bool() == Some(false) {
                continue;
            }
            match element["type"].as_str() {
                Some("TextBlock") => {
                    if let Some(text) = card_text(&element["text"]) {
                        self.text(text);
                    }
                }
                Some("RichTextBlock") => {
                    let text: String = items(&element["inlines"])
                        .iter()
                        .filter_map(|inline| inline.as_str().or_else(|| inline["text"].as_str()))
                        .flat_map(str::chars)
                        .take(4096)
                        .collect();
                    if let Some(text) = card_text(&Value::String(text)) {
                        self.text(text);
                    }
                }
                Some("Container" | "Column") => self.elements(items(&element["items"]), depth + 1),
                Some("ColumnSet") => self.elements(items(&element["columns"]), depth + 1),
                Some("ImageSet") => self.elements(items(&element["images"]), depth + 1),
                Some("Image") => self.image(element),
                Some("FactSet") => self.facts(&element["facts"]),
                Some("ActionSet") => self.add_actions(&element["actions"]),
                _ if element["fallback"].is_object() => {
                    self.elements(std::slice::from_ref(&element["fallback"]), depth + 1);
                }
                _ => {}
            }
            self.add_action(&element["selectAction"]);
        }
    }

    fn legacy_section(&mut self, section: &Value) {
        for key in ["activityTitle", "subtitle", "activitySubtitle", "text"] {
            if let Some(text) = card_text(&section[key]) {
                self.text(text);
            }
        }
        self.facts(&section["facts"]);
        for image in items(&section["images"]).iter().take(8) {
            self.image(image);
        }
        for key in ["buttons", "potentialAction"] {
            self.add_actions(&section[key]);
        }
    }

    fn text(&mut self, text: String) {
        if self.blocks.len() >= MAX_CARD_NODES {
            return;
        }
        if matches!(
            self.blocks.last(),
            Some(MessageBlock::Text { .. } | MessageBlock::Link { .. })
        ) {
            // Each Adaptive Card TextBlock is a paragraph with its own
            // spacing semantics. Keep the break explicit in the durable
            // native representation instead of flattening adjacent blocks.
            self.blocks.push(MessageBlock::Text {
                text: "\n\n".into(),
            });
        }
        let mut remaining = text.as_str();
        while self.blocks.len() + 2 < MAX_CARD_NODES {
            let Some((before, link)) = remaining.split_once('[') else {
                break;
            };
            let Some((label, destination)) = link.split_once("](") else {
                break;
            };
            let Some((url, after)) = destination.split_once(')') else {
                break;
            };
            let Some(url) = classify_message_link(url) else {
                break;
            };
            let (before, after) = if let (Some(before), Some(after)) =
                (before.strip_suffix("**"), after.strip_prefix("**"))
            {
                (before, after)
            } else {
                (before, after)
            };
            if !before.is_empty() {
                self.blocks.push(MessageBlock::Text {
                    text: before.to_owned(),
                });
            }
            self.blocks.push(MessageBlock::Link {
                text: label.to_owned(),
                url,
            });
            remaining = after;
        }
        if !remaining.is_empty() && self.blocks.len() < MAX_CARD_NODES {
            self.blocks.push(MessageBlock::Text {
                text: remaining.to_owned(),
            });
        }
    }

    fn facts(&mut self, facts: &Value) {
        for fact in items(facts).iter().take(MAX_CARD_NODES) {
            if self.blocks.len() >= MAX_CARD_NODES {
                break;
            }
            let title = card_text(&fact["title"]).or_else(|| card_text(&fact["name"]));
            if let Some(title) = title {
                let text = match card_text(&fact["value"]) {
                    Some(value) => format!("{title} · {value}"),
                    None => title,
                };
                self.text(text);
            }
        }
    }

    fn image(&mut self, image: &Value) {
        if self.blocks.len() >= MAX_CARD_NODES {
            return;
        }
        let alt = card_text(&image["altText"])
            .or_else(|| card_text(&image["alt"]))
            .unwrap_or_default();
        if let Some(source) = image["url"]
            .as_str()
            .or_else(|| image["image"].as_str())
            .and_then(classify_image_source)
        {
            self.blocks.push(MessageBlock::Image {
                source,
                alt,
                width: None,
                height: None,
                inline_emoji: false,
            });
        } else if !alt.is_empty() {
            self.text(alt);
        }
    }

    fn add_actions(&mut self, value: &Value) {
        for action in items(value).iter().take(MAX_CARD_NODES) {
            self.add_action(action);
        }
    }

    fn add_action(&mut self, action: &Value) {
        if self.actions.len() >= 8 {
            return;
        }
        let kind = action["type"].as_str().or_else(|| action["@type"].as_str());
        let url = match kind {
            Some("Action.OpenUrl" | "Action.OpenURL") => action["url"].as_str(),
            Some("openUrl") => action["value"].as_str(),
            Some("OpenUri") => items(&action["targets"])
                .iter()
                .find(|target| target["os"].as_str() == Some("default"))
                .and_then(|target| target["uri"].as_str()),
            _ => None,
        };
        if action["isEnabled"].as_bool() == Some(false) {
            return;
        }
        if let Some(url) = url.and_then(classify_message_link)
            && let Some(label) = card_text(&action["title"]).or_else(|| card_text(&action["name"]))
            && !self
                .actions
                .iter()
                .any(|known| known.url == url && known.label == label)
        {
            self.actions.push(CardLink { label, url });
        }
    }
}

fn items(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn card_text(value: &Value) -> Option<String> {
    let text = value.as_str()?.trim();
    (!text.is_empty()).then(|| text.chars().take(4096).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adaptive_card_keeps_paragraphs_actions_and_original_payload() {
        let attachment = serde_json::json!({
            "id": "fixture-card",
            "contentType": "application/vnd.microsoft.card.adaptive",
            "content": {
                "type": "AdaptiveCard",
                "version": "1.4",
                "futureHostProperty": {"preserved": true},
                "body": [
                    {"type": "TextBlock", "text": "Aviso importante", "weight": "Bolder", "size": "Large", "wrap": true},
                    {"type": "TextBlock", "text": "Primeiro parágrafo do comunicado.", "wrap": true},
                    {"type": "TextBlock", "text": "Segundo parágrafo do comunicado.", "wrap": true}
                ],
                "actions": [
                    {"type": "Action.OpenUrl", "title": "Abrir formulário", "url": "https://example.com/form"}
                ]
            }
        });

        let duplicated_fallback = "Aviso importantePrimeiro parágrafo do comunicado.Segundo parágrafo do comunicado.Abrir formulário".repeat(2);
        let content = super::super::parse_message_content(
            &duplicated_fallback,
            vec![attachment.clone()],
            Vec::new(),
        );

        assert_eq!(content.attachments, vec![attachment]);
        assert_eq!(
            content.attachments[0]["content"]["futureHostProperty"]["preserved"],
            true
        );
        assert_eq!(
            content.blocks.len(),
            1,
            "duplicate fallback must not be a second bubble"
        );
        let Some(MessageBlock::Card {
            title,
            blocks,
            actions,
        }) = content.blocks.first()
        else {
            panic!("expected an Adaptive Card block");
        };
        assert_eq!(title, "Aviso importante");
        let paragraph_text = blocks
            .iter()
            .filter_map(|block| match block {
                MessageBlock::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect::<String>();
        assert_eq!(
            paragraph_text,
            "Primeiro parágrafo do comunicado.\n\nSegundo parágrafo do comunicado."
        );
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].label, "Abrir formulário");
        assert_eq!(actions[0].url, "https://example.com/form");
    }
}
