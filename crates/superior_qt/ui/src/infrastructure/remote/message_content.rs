use std::collections::{HashMap, HashSet};

use ego_tree::NodeRef;
use scraper::{Html, node::Node};
use serde_json::Value;

use crate::domain::message_content::{ImageSource, MessageBlock, MessageContent, MessageListItem};

const MAX_BLOCKS: usize = 512;
const MAX_MARKUP_NODES: usize = 4096;
const MAX_MARKUP_DEPTH: usize = 32;

/// Converts provider HTML into the single safe, durable representation used by
/// both new messages and messages loaded from local history.
pub(crate) fn parse_message_content(
    html: &str,
    attachments: Vec<Value>,
    mentions: Vec<Value>,
) -> MessageContent {
    parse_markup(html, attachments, mentions, None)
}

pub(super) fn parse_channel_media_content(
    html: &str,
    attachments: Vec<Value>,
    mentions: Vec<Value>,
    team: &str,
    channel: &str,
    parent: Option<&str>,
    message: &str,
) -> MessageContent {
    let mut parsed = parse_markup(
        html,
        attachments,
        mentions,
        Some((team, channel, parent, message)),
    );
    parsed.attachments.clear();
    let has_image = parsed.media_blocks().next().is_some();
    if has_image {
        parsed
    } else {
        MessageContent::default()
    }
}

fn parse_markup(
    html: &str,
    attachments: Vec<Value>,
    mentions: Vec<Value>,
    channel: Option<(&str, &str, Option<&str>, &str)>,
) -> MessageContent {
    let document = Html::parse_fragment(html);
    let mut blocks = Vec::new();
    let mut context = MarkupContext {
        mention_ids: mentions
            .iter()
            .filter_map(|mention| {
                mention
                    .get("id")
                    .or_else(|| mention.get("itemid"))
                    .and_then(id_text)
            })
            .collect(),
        mention_user_ids: mention_user_ids(&mentions),
        remaining_nodes: MAX_MARKUP_NODES,
        channel,
    };
    walk(*document.root_element(), &mut blocks, &mut context, 0);
    normalize_text_blocks(&mut blocks);
    blocks.truncate(MAX_BLOCKS);
    let mut content = MessageContent {
        blocks,
        attachments,
        mentions,
        meeting_event: None,
    };
    append_attachment_media(&mut content, &context);
    content
}

fn append_attachment_media(content: &mut MessageContent, context: &MarkupContext<'_>) {
    let mut media = Vec::new();
    let mut remaining_nodes = MAX_MARKUP_NODES;
    for attachment in &content.attachments {
        if remaining_nodes == 0 || media.len() == 32 {
            break;
        }
        if let Some(data) = attachment
            .get("contentType")
            .and_then(Value::as_str)
            .filter(|kind| kind.eq_ignore_ascii_case("application/vnd.microsoft.card.adaptive"))
            .and_then(|_| attachment.get("content"))
        {
            if let Some(json) = data.as_str() {
                if json.len() <= 131_072
                    && let Ok(parsed) = serde_json::from_str::<Value>(json)
                {
                    collect_card_images(&parsed, context, &mut media, &mut remaining_nodes, 0);
                }
            } else {
                collect_card_images(data, context, &mut media, &mut remaining_nodes, 0);
            }
        }
        if media.len() < 32 {
            let is_image = attachment
                .get("contentType")
                .and_then(Value::as_str)
                .is_some_and(|kind| kind.starts_with("image/"));
            let field = if is_image {
                "contentUrl"
            } else {
                "thumbnailUrl"
            };
            if let Some(source) = attachment
                .get(field)
                .and_then(Value::as_str)
                .and_then(|url| context.classify_image(url))
            {
                media.push(MessageBlock::Image {
                    source,
                    alt: String::new(),
                    width: None,
                    height: None,
                    inline_emoji: false,
                });
            }
        }
    }
    let mut known = content
        .media_blocks()
        .filter_map(|block| match block {
            MessageBlock::Image { source, .. } => serde_json::to_string(source).ok(),
            _ => None,
        })
        .collect::<HashSet<_>>();
    content.blocks.extend(media.into_iter().filter(|block| {
        let MessageBlock::Image { source, .. } = block else {
            return false;
        };
        serde_json::to_string(source).is_ok_and(|source| known.insert(source))
    }));
}

fn collect_card_images(
    node: &Value,
    context: &MarkupContext<'_>,
    media: &mut Vec<MessageBlock>,
    remaining: &mut usize,
    depth: usize,
) {
    if *remaining == 0 || media.len() == 32 || depth > MAX_MARKUP_DEPTH {
        return;
    }
    *remaining -= 1;
    match node {
        Value::Array(items) => {
            for item in items {
                collect_card_images(item, context, media, remaining, depth + 1);
                if *remaining == 0 || media.len() == 32 {
                    break;
                }
            }
        }
        Value::Object(object) => {
            if object.get("type").and_then(Value::as_str) == Some("Image")
                && let Some(source) = object
                    .get("url")
                    .and_then(Value::as_str)
                    .and_then(|url| context.classify_image(url))
            {
                let alt = object
                    .get("altText")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                media.push(MessageBlock::Image {
                    source,
                    alt: alt.chars().take(256).collect(),
                    width: None,
                    height: None,
                    inline_emoji: false,
                });
            } else {
                for key in ["body", "items", "columns", "images", "card"] {
                    if let Some(value) = object.get(key) {
                        collect_card_images(value, context, media, remaining, depth + 1);
                    }
                }
            }
        }
        _ => {}
    }
}

pub(crate) fn recover_attachment_media(content: &mut MessageContent) -> bool {
    let before = content.blocks.len();
    let context = MarkupContext {
        mention_ids: HashSet::new(),
        mention_user_ids: HashMap::new(),
        remaining_nodes: MAX_MARKUP_NODES,
        channel: None,
    };
    append_attachment_media(content, &context);
    content.blocks.len() > before
}

pub(crate) fn parse_message_text(
    text: String,
    attachments: Vec<Value>,
    mentions: Vec<Value>,
) -> MessageContent {
    let blocks = if text.is_empty() {
        Vec::new()
    } else {
        vec![MessageBlock::Text { text }]
    };
    let mut content = MessageContent {
        blocks,
        attachments,
        mentions,
        meeting_event: None,
    };
    recover_attachment_media(&mut content);
    content
}

/// Flattens Graph HTML for the channel message view while retaining the Unicode
/// alt text exposed for standard emoji and a readable fallback for custom emoji.
pub(crate) fn plain_text_with_inline_emoji(html: &str) -> String {
    let document = Html::parse_fragment(html);
    let mut output = String::with_capacity(html.len());
    walk_plain_text(*document.root_element(), &mut output);
    output.trim().to_string()
}

fn walk_plain_text(node: NodeRef<'_, Node>, output: &mut String) {
    match node.value() {
        Node::Text(text) => output.push_str(text),
        Node::Element(element) => {
            let tag = element.name();
            if matches!(tag, "script" | "style" | "noscript") {
                return;
            }
            if tag == "emoji" {
                if let Some(alt) = element
                    .attr("alt")
                    .or_else(|| element.attr("title"))
                    .map(str::trim)
                    .filter(|alt| !alt.is_empty())
                {
                    output.push_str(alt);
                }
                return;
            }
            if tag == "customemoji" {
                if let Some(name) = element
                    .attr("alt")
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                {
                    output.push(':');
                    output.push_str(name);
                    output.push(':');
                }
                return;
            }
            if tag == "br" {
                output.push('\n');
                return;
            }
            let block = matches!(tag, "p" | "div" | "li" | "h1" | "h2" | "h3");
            if block && !output.is_empty() && !output.ends_with('\n') {
                output.push('\n');
            }
            for child in node.children() {
                walk_plain_text(child, output);
            }
            if block && !output.ends_with('\n') {
                output.push('\n');
            }
        }
        _ => {
            for child in node.children() {
                walk_plain_text(child, output);
            }
        }
    }
}

struct MarkupContext<'a> {
    mention_ids: HashSet<String>,
    mention_user_ids: HashMap<String, String>,
    remaining_nodes: usize,
    channel: Option<(&'a str, &'a str, Option<&'a str>, &'a str)>,
}

impl MarkupContext<'_> {
    fn classify_image(&self, source: &str) -> Option<ImageSource> {
        if let Some((team, channel, parent, message)) = self.channel
            && let Some(id) =
                hosted_content_id_for_channel_message(source, team, channel, parent, message)
        {
            return Some(ImageSource::Hosted { id });
        }
        classify_image_source(source)
    }
}

fn mention_user_ids(mentions: &[Value]) -> HashMap<String, String> {
    mentions
        .iter()
        .filter_map(|mention| {
            let mention_id = mention
                .get("id")
                .or_else(|| mention.get("itemid"))
                .and_then(id_text)?;
            let raw_user_id = if let Some(mentioned) = mention.get("mentioned") {
                mentioned.get("user")?.get("id")?.as_str()?
            } else {
                // ChatSvc correlates the mention span's itemid with its properties.mentions entry.
                mention.get("itemid")?;
                match mention.get("mentionType") {
                    None => {}
                    Some(kind) if kind.as_str() == Some("person") => {}
                    _ => return None,
                }
                let mri = mention.get("mri")?.as_str()?;
                mri.get(..8)
                    .filter(|prefix| prefix.eq_ignore_ascii_case("8:orgid:"))?;
                mri
            };
            let user_id = match raw_user_id.get(..8) {
                Some(prefix) if prefix.eq_ignore_ascii_case("8:orgid:") => &raw_user_id[8..],
                _ => raw_user_id,
            };
            let user_id = uuid::Uuid::parse_str(user_id).ok()?;
            (!user_id.is_nil()).then(|| (mention_id, user_id.to_string()))
        })
        .collect()
}

fn walk(
    node: NodeRef<'_, Node>,
    blocks: &mut Vec<MessageBlock>,
    context: &mut MarkupContext,
    depth: usize,
) {
    if blocks.len() >= MAX_BLOCKS || context.remaining_nodes == 0 || depth > MAX_MARKUP_DEPTH {
        return;
    }
    context.remaining_nodes -= 1;
    match node.value() {
        Node::Text(text) => {
            if !text.is_empty() {
                let text = text.replace(['\r', '\n', '\t'], " ");
                if !text.bytes().all(|byte| byte == b' ')
                    || (!blocks.is_empty()
                        && !ends_with_text_newline(blocks)
                        && !matches!(blocks.last(), Some(MessageBlock::List { .. })))
                {
                    push_text(blocks, text);
                }
            }
        }
        Node::Element(element) => {
            let tag = element.name();
            if matches!(tag, "script" | "style" | "noscript") {
                return;
            }
            if tag == "blockquote"
                && element
                    .attr("itemtype")
                    .is_some_and(|itemtype| itemtype.contains("schema.skype.com/Reply"))
            {
                let item = |property: &str| {
                    node.descendants()
                        .find(|descendant| matches!(descendant.value(), Node::Element(child) if child.attr("itemprop") == Some(property)))
                };
                let item_text = |property: &str| {
                    let element = item(property)?;
                    let mut text = String::new();
                    append_exact_text(element, &mut text);
                    let text = text.trim().to_string();
                    (!text.is_empty()).then_some(text)
                };
                let Some(message_id) = element.attr("itemid").map(str::to_owned) else {
                    return;
                };
                let preview = item_text("preview").unwrap_or_default();
                let media = item("preview")
                    .into_iter()
                    .flat_map(|preview| preview.descendants())
                    .filter_map(|node| {
                        let Node::Element(element) = node.value() else {
                            return None;
                        };
                        let (attribute, inline_emoji) = match element.name() {
                            "img" => (
                                "src",
                                element.attr("itemtype").is_some_and(|value| {
                                    is_skype_item_type(value, "Emoji")
                                        || is_skype_item_type(value, "CustomEmoji")
                                }),
                            ),
                            "customemoji" => ("source", true),
                            _ => return None,
                        };
                        let url = element.attr(attribute)?;
                        let emoji_url = (element.name() == "img")
                            .then(|| inline_emoji_url(element))
                            .flatten();
                        let inline_emoji = inline_emoji || emoji_url.is_some();
                        let source = emoji_url
                            .map(|url| ImageSource::Teams { url: url.into() })
                            .or_else(|| context.classify_image(url))?;
                        // Relative hosted IDs inside a quote may belong to the quoted
                        // message. Use only complete references in this position.
                        (!matches!(source, ImageSource::Hosted { .. })).then(|| {
                            MessageBlock::Image {
                                source,
                                alt: element.attr("alt").unwrap_or_default().to_owned(),
                                width: None,
                                height: None,
                                inline_emoji,
                            }
                        })
                    })
                    .take(16)
                    .collect();
                let time = item_text("time").or_else(|| quote_time_from_id(&message_id));
                blocks.push(MessageBlock::Quote {
                    message_id,
                    sender_name: item_text("mri")
                        .or_else(|| item_text("sender"))
                        .or_else(|| item_text("author")),
                    time,
                    preview,
                    media,
                });
                return;
            }
            let mention_id = match tag {
                "at" => element.attr("id"),
                "span"
                    if matches!(
                        element.attr("itemtype"),
                        Some(
                            "http://schema.skype.com/Mention" | "https://schema.skype.com/Mention"
                        )
                    ) =>
                {
                    element.attr("itemid")
                }
                _ => None,
            };
            if mention_id.is_some_and(|id| context.mention_ids.contains(id)) {
                let text = exact_text(node);
                if !text.trim().is_empty() {
                    blocks.push(MessageBlock::Mention {
                        text,
                        user_id: mention_id
                            .and_then(|id| context.mention_user_ids.get(id).cloned()),
                    });
                    return;
                }
            }
            if matches!(tag, "ol" | "ul") {
                let mut items = Vec::new();
                for item in node.children() {
                    let Node::Element(li) = item.value() else {
                        continue;
                    };
                    if li.name() != "li" {
                        continue;
                    }
                    if context.remaining_nodes == 0 || items.len() >= MAX_BLOCKS {
                        break;
                    }
                    context.remaining_nodes -= 1;
                    let mut children = Vec::new();
                    for child in item.children() {
                        walk(child, &mut children, context, depth + 1);
                    }
                    normalize_text_blocks(&mut children);
                    items.push(MessageListItem {
                        value: li.attr("value").and_then(|value| value.parse().ok()),
                        blocks: children,
                    });
                }
                if !items.is_empty() {
                    blocks.push(MessageBlock::List {
                        ordered: tag == "ol",
                        start: element.attr("start").and_then(|value| value.parse().ok()),
                        reversed: element.attr("reversed").is_some(),
                        items,
                    });
                }
                return;
            }
            if tag == "a" {
                if let (Some(url), text) = (
                    element.attr("href").and_then(classify_message_link),
                    exact_text(node),
                ) && !text.trim().is_empty()
                {
                    blocks.push(MessageBlock::Link { text, url });
                    return;
                }
                for child in node.children() {
                    walk(child, blocks, context, depth + 1);
                }
                return;
            }
            if tag == "pre" || tag == "codeblock" {
                let code_node = node.descendants().find(|descendant| matches!(descendant.value(), Node::Element(child) if child.name() == "code"));
                let language = code_node
                    .and_then(|code| match code.value() {
                        Node::Element(element) => element.attr("class"),
                        _ => None,
                    })
                    .and_then(language_from_class)
                    .or_else(|| element.attr("class").and_then(language_from_class))
                    .unwrap_or_else(|| "plaintext".to_string());
                let mut code = String::new();
                append_exact_text(code_node.unwrap_or(node), &mut code);
                blocks.push(MessageBlock::Code { language, code });
                return;
            }
            if tag == "customemoji" {
                blocks.push(MessageBlock::Image {
                    source: element
                        .attr("source")
                        .and_then(|url| context.classify_image(url))
                        .filter(|source| {
                            matches!(
                                source,
                                ImageSource::Hosted { .. } | ImageSource::Teams { .. }
                            )
                        })
                        .unwrap_or(ImageSource::Unavailable),
                    alt: element.attr("alt").unwrap_or_default().trim().to_owned(),
                    width: None,
                    height: None,
                    inline_emoji: true,
                });
                return;
            }
            if tag == "emoji" {
                let alt = element
                    .attr("alt")
                    .or_else(|| element.attr("title"))
                    .unwrap_or_default()
                    .trim();
                if !alt.is_empty() {
                    push_text(blocks, alt.to_string());
                }
                return;
            }
            if tag == "img" {
                let url = element.attr("src").unwrap_or_default();
                let alt = element.attr("alt").unwrap_or_default();
                let item_type = element.attr("itemtype").unwrap_or_default();
                let emoji_url = inline_emoji_url(element);
                let custom_emoji =
                    is_skype_item_type(item_type, "CustomEmoji") || emoji_url.is_some();
                let emoji_item = is_skype_item_type(item_type, "Emoji");
                if emoji_item && alt.chars().any(|character| !character.is_ascii()) && !custom_emoji
                {
                    push_text(blocks, alt.to_owned());
                    return;
                }
                let source = emoji_url
                    .map(|url| ImageSource::Teams { url: url.into() })
                    .or_else(|| context.classify_image(url))
                    .unwrap_or(ImageSource::Unavailable);
                let dimension = |name: &str| {
                    element
                        .attr(name)
                        .and_then(|value| value.parse::<u32>().ok())
                        .filter(|n| *n > 0 && *n <= 20_000)
                };
                blocks.push(MessageBlock::Image {
                    source,
                    alt: alt.to_owned(),
                    width: dimension("width"),
                    height: dimension("height"),
                    inline_emoji: emoji_item || custom_emoji,
                });
                return;
            }
            if tag == "p" {
                if !blocks.is_empty() {
                    ensure_text_newline_suffix(blocks, 1);
                }
                if node.children().all(
                    |child| matches!(child.value(), Node::Text(text) if text.trim().is_empty()),
                ) {
                    push_text(blocks, "\n".into());
                } else {
                    for child in node.children() {
                        walk(child, blocks, context, depth + 1);
                    }
                }
                ensure_text_newline_suffix(blocks, 1);
                return;
            }
            if matches!(tag, "div" | "li" | "blockquote" | "h1" | "h2" | "h3") {
                if !blocks.is_empty() && !ends_with_text_newline(blocks) {
                    push_text(blocks, "\n".into());
                }
                for child in node.children() {
                    walk(child, blocks, context, depth + 1);
                }
                if !ends_with_text_newline(blocks) {
                    push_text(blocks, "\n".into());
                }
                return;
            }
            if tag == "br" {
                push_text(blocks, "\n".into());
                return;
            }
            for child in node.children() {
                walk(child, blocks, context, depth + 1);
            }
        }
        _ => {
            for child in node.children() {
                walk(child, blocks, context, depth + 1);
            }
        }
    }
}

fn quote_time_from_id(message_id: &str) -> Option<String> {
    let millis = message_id.parse::<i64>().ok()?;
    let timestamp = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(millis)?;
    Some(timestamp.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
}

fn append_exact_text(node: NodeRef<'_, Node>, output: &mut String) {
    match node.value() {
        Node::Text(text) => output.push_str(text),
        Node::Element(element) if element.name() == "br" => output.push('\n'),
        _ => {
            for child in node.children() {
                append_exact_text(child, output);
            }
        }
    }
}

fn exact_text(node: NodeRef<'_, Node>) -> String {
    let mut text = String::new();
    append_exact_text(node, &mut text);
    text
}

fn classify_message_link(value: &str) -> Option<String> {
    let parsed = url::Url::parse(value).ok()?;
    (matches!(parsed.scheme(), "http" | "https")
        && parsed.host_str().is_some()
        && parsed.username().is_empty()
        && parsed.password().is_none())
    .then(|| parsed.to_string())
}

fn push_text(blocks: &mut Vec<MessageBlock>, text: String) {
    if let Some(MessageBlock::Text { text: previous }) = blocks.last_mut() {
        previous.push_str(&text);
    } else {
        blocks.push(MessageBlock::Text { text });
    }
}

fn ends_with_text_newline(blocks: &[MessageBlock]) -> bool {
    matches!(blocks.last(), Some(MessageBlock::Text { text }) if text.ends_with('\n'))
}

fn ensure_text_newline_suffix(blocks: &mut Vec<MessageBlock>, minimum: usize) {
    let trailing = match blocks.last() {
        Some(MessageBlock::Text { text }) => text
            .chars()
            .rev()
            .take_while(|character| *character == '\n')
            .count(),
        _ => 0,
    };
    if trailing < minimum {
        push_text(blocks, "\n".repeat(minimum - trailing));
    }
}

fn normalize_text_blocks(blocks: &mut Vec<MessageBlock>) {
    for index in 0..blocks.len() {
        if matches!(
            blocks.get(index.wrapping_sub(1)),
            Some(MessageBlock::Quote { .. } | MessageBlock::List { .. })
        ) && let Some(MessageBlock::Text { text }) = blocks.get_mut(index)
        {
            *text = trim_boundary_blank_lines(text, true);
        }
        if matches!(
            blocks.get(index),
            Some(MessageBlock::Quote { .. } | MessageBlock::List { .. })
        ) && index > 0
            && let Some(MessageBlock::Text { text }) = blocks.get_mut(index - 1)
        {
            *text = trim_boundary_blank_lines(text, false);
        }
    }

    if let Some(MessageBlock::Text { text }) = blocks.first_mut() {
        *text = text.trim_start_matches('\n').to_owned();
    }
    if let Some(MessageBlock::Text { text }) = blocks.last_mut() {
        text.truncate(text.trim_end_matches('\n').len());
    }
    while matches!(blocks.first(), Some(MessageBlock::Text { text }) if text.is_empty()) {
        blocks.remove(0);
    }
    while matches!(blocks.last(), Some(MessageBlock::Text { text }) if text.is_empty()) {
        blocks.pop();
    }
}

fn language_from_class(class: &str) -> Option<String> {
    class.split_ascii_whitespace().find_map(|token| {
        let language = token
            .strip_prefix("language-")
            .or_else(|| token.strip_prefix("lang-"))?;
        let language = language.trim().to_ascii_lowercase();
        (!language.is_empty()
            && language.len() <= 32
            && language
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '+' || ch == '-'))
        .then_some(language)
    })
}

pub(super) fn classify_image_source(source: &str) -> Option<ImageSource> {
    if source.starts_with("data:") {
        return None;
    }
    if let Some(hosted) = source.strip_prefix("../hostedContents/") {
        let id = decode_hosted_segment(hosted.strip_suffix("/$value")?)?;
        return Some(ImageSource::Hosted { id });
    }
    if graph_hosted_image_reference(source).is_some() {
        return Some(ImageSource::Teams {
            url: source.to_string(),
        });
    }
    if let Some(url) = custom_emoji_image_url(source, None) {
        return Some(ImageSource::Teams { url: url.into() });
    }
    let url = url::Url::parse(source).ok()?;
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let host = url.host_str()?.to_ascii_lowercase();
    let confirmed_teams_image = is_teams_cdn_image_url(source)
        || (host.ends_with(".asyncgw.teams.microsoft.com")
            && url.path().starts_with("/urlp/v1/url/"))
        || (host.ends_with(".asm.skype.com") && url.path().starts_with("/v1/objects/"));
    if confirmed_teams_image {
        Some(ImageSource::Teams {
            url: url.to_string(),
        })
    } else if host == "giphy.com"
        || host.ends_with(".giphy.com")
        || host == "tenor.com"
        || host.ends_with(".tenor.com")
    {
        Some(ImageSource::Public {
            url: url.to_string(),
        })
    } else {
        None
    }
}

fn is_skype_item_type(value: &str, name: &str) -> bool {
    value
        .strip_prefix("http://")
        .or_else(|| value.strip_prefix("https://"))
        .and_then(|value| value.strip_prefix("schema.skype.com/"))
        == Some(name)
}

pub(crate) fn is_custom_emoji_image_url(source: &str) -> bool {
    custom_emoji_image_url(source, None).is_some()
}

fn inline_emoji_url(element: &scraper::node::Element) -> Option<url::Url> {
    let object_id = element
        .attr("itemtype")
        .filter(|kind| is_skype_item_type(kind, "CustomEmoji"))
        .and_then(|_| element.attr("itemid"))
        .and_then(custom_emoji_object_id);
    custom_emoji_image_url(element.attr("src")?, object_id)
}

fn id_text(value: &Value) -> Option<String> {
    match value {
        Value::String(value) => Some(value.clone()),
        Value::Number(value) => Some(value.to_string()),
        _ => None,
    }
}

fn custom_emoji_object_id(item_id: &str) -> Option<&str> {
    item_id
        .split_once(';')
        .map(|(_, object_id)| object_id)
        .filter(|object_id| !object_id.is_empty())
}

fn custom_emoji_image_url(source: &str, item_object_id: Option<&str>) -> Option<url::Url> {
    if !source.contains("/views/imgt2_anim") {
        return None;
    }
    let mut url = url::Url::parse(source).ok()?;
    let host = url.host_str()?;
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || !(host.ends_with(".asyncgw.teams.microsoft.com") || host.ends_with(".asm.skype.com"))
    {
        return None;
    }
    let parts: Vec<_> = url.path_segments()?.collect();
    match parts.as_slice() {
        ["v1", "objects", id, "views", "imgt2_anim"]
            if !id.is_empty()
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-') => {}
        // ChatSvc can use both locators for the same emoji. Use the AMS
        // object identifier from itemid to confirm the tenant alias.
        ["v1", tenant, "objects", id, "views", "imgt2_anim"]
            if tenant.len() == 36
                && uuid::Uuid::parse_str(tenant).is_ok()
                && item_object_id == Some(*id) =>
        {
            url.set_path(&format!("/v1/objects/{id}/views/imgt2_anim"));
        }
        _ => return None,
    }
    url.set_fragment(None);
    Some(url)
}

pub(crate) fn graph_hosted_image_reference(source: &str) -> Option<(String, String, String)> {
    let url = url::Url::parse(source).ok()?;
    if url.scheme() != "https"
        || url.host_str() != Some("graph.microsoft.com")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let segments = url.path_segments()?.collect::<Vec<_>>();
    if segments.len() != 8
        || segments[0] != "v1.0"
        || segments[1] != "chats"
        || segments[3] != "messages"
        || segments[5] != "hostedContents"
        || segments[7] != "$value"
    {
        return None;
    }
    Some((
        decode_hosted_segment(segments[2])?,
        decode_hosted_segment(segments[4])?,
        decode_hosted_segment(segments[6])?,
    ))
}

fn decode_hosted_segment(raw: &str) -> Option<String> {
    // Split the URL first. A slash in an encoded opaque ID remains part of
    // that ID and is encoded again by graph_url when making the request.
    if raw.is_empty() || raw.len() > 1536 || raw.contains(['/', '&', '#', '?']) {
        return None;
    }
    let form_value = format!("id={}", raw.replace('+', "%2B"));
    let segment = url::form_urlencoded::parse(form_value.as_bytes())
        .next()
        .map(|(_, segment)| segment.into_owned())?;
    (!matches!(segment.as_str(), "" | "." | "..")
        && segment.len() <= 512
        && segment.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(byte, b':' | b'@' | b'.' | b'_' | b'-' | b'+' | b'=' | b'/')
        }))
    .then_some(segment)
}

pub(super) fn hosted_content_id_for_message(
    source: &str,
    chat_id: &str,
    message_id: &str,
) -> Option<String> {
    let (source_chat, source_message, id) = graph_hosted_image_reference(source)?;
    (source_chat == chat_id && source_message == message_id).then_some(id)
}

pub(super) fn hosted_content_id_for_channel_message(
    source: &str,
    team_id: &str,
    channel_id: &str,
    parent_message_id: Option<&str>,
    message_id: &str,
) -> Option<String> {
    let url = url::Url::parse(source).ok()?;
    if url.scheme() != "https"
        || url.host_str() != Some("graph.microsoft.com")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let segments = url.path_segments()?.collect::<Vec<_>>();
    let valid_route = if let Some(parent_message_id) = parent_message_id {
        segments.len() == 12
            && segments[0] == "v1.0"
            && segments[1] == "teams"
            && decode_hosted_segment(segments[2]).as_deref() == Some(team_id)
            && segments[3] == "channels"
            && decode_hosted_segment(segments[4]).as_deref() == Some(channel_id)
            && segments[5] == "messages"
            && decode_hosted_segment(segments[6]).as_deref() == Some(parent_message_id)
            && segments[7] == "replies"
            && decode_hosted_segment(segments[8]).as_deref() == Some(message_id)
            && segments[9] == "hostedContents"
            && segments[11] == "$value"
    } else {
        segments.len() == 10
            && segments[0] == "v1.0"
            && segments[1] == "teams"
            && decode_hosted_segment(segments[2]).as_deref() == Some(team_id)
            && segments[3] == "channels"
            && decode_hosted_segment(segments[4]).as_deref() == Some(channel_id)
            && segments[5] == "messages"
            && decode_hosted_segment(segments[6]).as_deref() == Some(message_id)
            && segments[7] == "hostedContents"
            && segments[9] == "$value"
    };
    if !valid_route {
        return None;
    }
    let hosted_id = if parent_message_id.is_some() {
        segments[10]
    } else {
        segments[8]
    };
    decode_hosted_segment(hosted_id)
}

pub(crate) fn is_teams_cdn_image_url(source: &str) -> bool {
    let Ok(url) = url::Url::parse(source) else {
        return false;
    };
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.host_str() == Some("statics.teams.cdn.office.net")
}

/// Markup whitespace on a block boundary is structural, not a visible line in
/// the message. Remove only whitespace-only lines there; keep indentation on
/// the first/last content line and preserve blank lines inside the text block.
fn trim_boundary_blank_lines(text: &str, leading: bool) -> String {
    let mut remaining = text;
    if leading {
        while let Some(newline) = remaining.find('\n') {
            if !remaining[..newline].chars().all(char::is_whitespace) {
                break;
            }
            remaining = &remaining[newline + 1..];
        }
    } else {
        while let Some(newline) = remaining.rfind('\n') {
            if !remaining[newline + 1..].chars().all(char::is_whitespace) {
                break;
            }
            remaining = &remaining[..newline];
        }
    }
    remaining.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_custom_emoji_references_share_the_normalized_ams_source() {
        let url =
            "https://us-prod.asyncgw.teams.microsoft.com/v1/objects/0-wus-test/views/imgt2_anim";
        let alias = url.replace(
            "/v1/objects/",
            "/v1/12345678-1234-4234-8234-123456789abc/objects/",
        );
        let image = |source: &str, object: &str| {
            format!(
                "<img itemtype=\"http://schema.skype.com/CustomEmoji\" itemid=\"sample-emoji;{object}\" alt=\"sample-emoji\" src=\"{source}\">"
            )
        };
        let mut html = format!(
            "<p>Veja {}{}",
            image(url, "0-wus-test"),
            image(&alias, "0-wus-test").repeat(8)
        );
        html.push_str("</p><img src=\"https://eu-api.asm.skype.com/v1/objects/test/views/imgo\">");
        let parsed = parse_message_content(&html, vec![], vec![]);
        assert_eq!(parsed.media_blocks().count(), 10);
        for block in parsed.media_blocks().take(9) {
            assert!(matches!(block, MessageBlock::Image {
                inline_emoji: true, source: ImageSource::Teams { url: actual }, alt, ..
            } if actual == url && alt == "sample-emoji"));
        }
        assert!(matches!(
            parsed.media_blocks().last(),
            Some(MessageBlock::Image {
                inline_emoji: false,
                ..
            })
        ));
        assert_eq!(parsed.preview().matches(":sample-emoji:").count(), 9);
        assert_eq!(
            parsed
                .preview()
                .matches("⟪i18n:chat-preview.imageOne⟫")
                .count(),
            1
        );
        assert!(classify_image_source(&url.replace(".com/", ".com.example.invalid/")).is_none());
        assert!(classify_image_source(&url.replace("/views/imgt2_anim", "/views/other")).is_none());
        let mismatched = parse_message_content(&image(&alias, "different-object"), vec![], vec![]);
        assert!(matches!(
            mismatched.media_blocks().next(),
            Some(MessageBlock::Image {
                inline_emoji: true,
                source: ImageSource::Unavailable,
                ..
            })
        ));

        let graph = parse_message_content(
            r#"<p><customemoji alt="sample-emoji" source="../hostedContents/aWQ9/$value"></customemoji></p>"#,
            vec![],
            vec![],
        );
        assert!(
            matches!(graph.media_blocks().next(), Some(MessageBlock::Image {
            inline_emoji: true, source: ImageSource::Hosted { id }, ..
        }) if id == "aWQ9")
        );
    }

    #[test]
    fn decodes_opaque_hosted_id_and_scopes_channel_reply_images() {
        assert_eq!(
            classify_image_source("../hostedContents/Ab%2Bc%2F%3D/$value"),
            Some(ImageSource::Hosted {
                id: "Ab+c/=".to_owned()
            }),
        );
        let html = r#"<img src="https://graph.microsoft.com/v1.0/teams/team/channels/19%3Ac%40thread.tacv2/messages/root/replies/reply/hostedContents/Ab%2B/$value">"#;
        let scoped = parse_channel_media_content(
            html,
            vec![],
            vec![],
            "team",
            "19:c@thread.tacv2",
            Some("root"),
            "reply",
        );
        assert!(
            matches!(&scoped.blocks[0], MessageBlock::Image { source: ImageSource::Hosted { id }, .. } if id == "Ab+")
        );
        let wrong_scope = parse_channel_media_content(
            html,
            vec![],
            vec![],
            "team",
            "19:c@thread.tacv2",
            Some("another"),
            "reply",
        );
        assert!(matches!(
            &wrong_scope.blocks[0],
            MessageBlock::Image {
                source: ImageSource::Unavailable,
                ..
            }
        ));
    }

    #[test]
    fn indexes_allowed_quote_and_card_images_without_visiting_foreign_urls() {
        let parsed = parse_message_content(
            r#"<blockquote itemtype="http://schema.skype.com/Reply" itemid="1"><span itemprop="preview"><img src="https://media.giphy.com/quoted.gif"></span></blockquote>Resposta"#,
            vec![serde_json::json!({
                "contentType": "application/vnd.microsoft.card.adaptive",
                "content": { "type": "AdaptiveCard", "body": [
                    { "type": "Image", "url": "https://media.giphy.com/quoted.gif" },
                    { "type": "Image", "url": "https://media.giphy.com/card.gif" },
                    { "type": "Image", "url": "https://example.invalid/foreign.png" }
                ] },
            })],
            vec![],
        );
        assert_eq!(parsed.media_blocks().count(), 2);
        assert!(matches!(&parsed.blocks[0], MessageBlock::Quote { media, .. } if media.len() == 1));
    }

    #[test]
    fn preserves_language_and_exact_code_whitespace() {
        let parsed = parse_message_content(
            "<p>Antes</p><pre><code class=\"language-rust\">\tfn main() {<br>    println!(\"hi\");<br>}</code></pre><p>Depois</p>",
            vec![],
            vec![],
        );
        assert!(parsed.blocks.iter().any(|block| matches!(block, MessageBlock::Code { language, code } if language == "rust" && code == "\tfn main() {\n    println!(\"hi\");\n}")));
        assert!(
            parsed.blocks.iter().any(
                |block| matches!(block, MessageBlock::Text { text } if text.contains("Antes"))
            )
        );
        assert!(
            parsed.blocks.iter().any(
                |block| matches!(block, MessageBlock::Text { text } if text.contains("Depois"))
            )
        );
    }

    #[test]
    fn rejects_untrusted_image_schemes_and_hosts() {
        assert!(classify_image_source("data:image/png;base64,AAAA").is_none());
        assert!(classify_image_source("https://evil.example/x.png").is_none());
        assert!(matches!(
            classify_image_source("https://media.giphy.com/x.gif"),
            Some(ImageSource::Public { .. })
        ));
        assert!(classify_image_source("https://api.teams.microsoft.com/internal/image").is_none());
        assert!(
            classify_image_source("https://de-prod.asyncgw.teams.microsoft.com/api/image")
                .is_none()
        );
        assert!(matches!(
            classify_image_source(
                "https://statics.teams.cdn.office.net/evergreen-assets/stickerassets/a/b.gif?v=5"
            ),
            Some(ImageSource::Teams { .. })
        ));
        assert!(is_teams_cdn_image_url(
            "https://statics.teams.cdn.office.net/evergreen-assets/stickerassets/a/b.gif?v=5"
        ));
        assert!(!is_teams_cdn_image_url(
            "https://statics.teams.cdn.office.net.evil.example/a.gif"
        ));
    }

    #[test]
    fn retains_multiple_inline_images_and_attachment_metadata() {
        let attachments = vec![serde_json::json!({"id":"attachment-1","contentType":"image/gif"})];
        let parsed = parse_message_content(
            "<p>before</p><img src=\"../hostedContents/1/$value\" alt=\"first\"><img src=\"https://media.giphy.com/second.gif\"><p>after</p>",
            attachments.clone(),
            vec![serde_json::json!({"id":0,"mentionText":"Ana"})],
        );
        assert_eq!(parsed.attachments, attachments);
        assert_eq!(
            parsed
                .blocks
                .iter()
                .filter(|block| matches!(block, MessageBlock::Image { .. }))
                .count(),
            2
        );
        assert!(
            parsed.blocks.iter().any(
                |block| matches!(block, MessageBlock::Text { text } if text.contains("before"))
            )
        );
        assert!(
            parsed.blocks.iter().any(
                |block| matches!(block, MessageBlock::Text { text } if text.contains("after"))
            )
        );
    }

    #[test]
    fn preserves_safe_html_links_and_leaves_unsafe_schemes_as_plain_text() {
        let parsed = parse_message_content(
            "<p>Leia <a href=\"https://learn.microsoft.com/graph?view=v1.0\">a documentação</a> e <a href=\"javascript:alert(1)\">este texto</a>.</p>",
            vec![],
            vec![],
        );

        assert!(parsed.blocks.iter().any(|block| matches!(
            block,
            MessageBlock::Link { text, url }
                if text == "a documentação"
                    && url == "https://learn.microsoft.com/graph?view=v1.0"
        )));
        assert!(parsed.blocks.iter().any(|block| matches!(
            block,
            MessageBlock::Text { text } if text.contains("este texto")
        )));
        assert!(!parsed.blocks.iter().any(|block| matches!(
            block,
            MessageBlock::Link { url, .. } if url.starts_with("javascript:")
        )));
    }

    #[test]
    fn parses_teams_inline_reply_as_a_separate_quote_block() {
        let parsed = parse_message_content(
            "<blockquote itemscope itemtype=\"http://schema.skype.com/Reply\" itemid=\"1712345678901\"><strong itemprop=\"mri\">Vitor Hugo Arthuzo</strong> <span itemprop=\"time\">18/11/2026 10:19</span><p itemprop=\"preview\">uau ta desligado</p></blockquote><p>soh a nossa instancia do Sync, ou TUDO?</p>",
            vec![],
            vec![],
        );

        assert!(matches!(
            parsed.blocks.first(),
            Some(MessageBlock::Quote { message_id, sender_name: Some(sender), time: Some(time), preview, .. })
                if message_id == "1712345678901"
                    && sender == "Vitor Hugo Arthuzo"
                    && time == "18/11/2026 10:19"
                    && preview == "uau ta desligado"
        ));
        assert!(parsed.blocks.iter().any(|block| matches!(
            block,
            MessageBlock::Text { text }
                if !text.starts_with('\n')
                    && text.contains("soh a nossa instancia do Sync, ou TUDO?")
        )));
    }

    #[test]
    fn removes_markup_whitespace_lines_at_both_quote_boundaries() {
        let parsed = parse_message_content(
            "<div>Antes</div> \n<blockquote itemscope itemtype=\"http://schema.skype.com/Reply\" itemid=\"1712345678901\"><strong itemprop=\"mri\">Pessoa</strong><p itemprop=\"preview\">Mensagem citada</p></blockquote> \n<div>Resposta</div>",
            vec![],
            vec![],
        );

        assert!(
            matches!(
                parsed.blocks.as_slice(),
                [MessageBlock::Text { text: before }, MessageBlock::Quote { .. }, MessageBlock::Text { text: after }]
                    if before == "Antes" && after == "Resposta"
            ),
            "quote boundaries should not retain whitespace-only lines: {:?}",
            parsed.blocks
        );
    }

    #[test]
    fn derives_quoted_message_time_when_provider_omits_visible_time() {
        let parsed = parse_message_content(
            "<blockquote itemscope itemtype=\"http://schema.skype.com/Reply\" itemid=\"1712345678901\"><strong itemprop=\"mri\">Vitor Hugo Arthuzo</strong><p itemprop=\"preview\">mensagem citada</p></blockquote>",
            vec![],
            vec![],
        );

        assert!(matches!(
            parsed.blocks.first(),
            Some(MessageBlock::Quote { sender_name: Some(sender), time: Some(time), .. })
                if sender == "Vitor Hugo Arthuzo" && time == "2024-04-05T19:34:38.901Z"
        ));
    }

    #[test]
    fn preserves_explicit_blank_paragraphs() {
        let parsed = parse_message_content(
            "<p>linha um</p><p><br></p><p><br></p><p>linha dois</p>",
            vec![],
            vec![],
        );

        assert!(parsed.blocks.iter().any(|block| matches!(
            block,
            MessageBlock::Text { text }
                if text == "linha um\n\n\nlinha dois"
        )));
    }

    #[test]
    fn preserves_list_structure_and_highlights_only_linked_mention_markers() {
        let parsed = parse_message_content(
            r#"<p>Neverson e <at id="0">Neverson</at> com <at id="2">Neverson</at>.</p>
                <ol start="7" reversed><li>Primeiro<ul><li><a href="https://example.com/a">link</a></li></ul></li>
                <li value="3"><span itemtype="http://schema.skype.com/Mention" itemid="1">Ana</span></li></ol>"#,
            vec![],
            vec![
                serde_json::json!({ "id": 0 }),
                serde_json::json!({ "itemid": "1" }),
            ],
        );
        assert_eq!(
            parsed.blocks[0],
            MessageBlock::Text {
                text: "Neverson e ".into()
            }
        );
        assert_eq!(
            parsed.blocks[1],
            MessageBlock::Mention {
                text: "Neverson".into(),
                user_id: None
            }
        );
        assert_eq!(
            parsed.blocks[2],
            MessageBlock::Text {
                text: " com Neverson.".into()
            }
        );
        let MessageBlock::List {
            ordered: true,
            start: Some(7),
            reversed: true,
            items,
        } = &parsed.blocks[3]
        else {
            panic!("expected the original ordered list");
        };
        assert!(matches!(
            &items[0].blocks[1],
            MessageBlock::List { ordered: false, .. }
        ));
        assert_eq!(items[1].value, Some(3));
        assert_eq!(
            items[1].blocks,
            vec![MessageBlock::Mention {
                text: "Ana".into(),
                user_id: None
            }]
        );

        let serialized = serde_json::to_string(&parsed).unwrap();
        let restored: MessageContent = serde_json::from_str(&serialized).unwrap();
        assert_eq!(restored, parsed);
        assert_eq!(
            restored.preview(),
            "Neverson e Neverson com Neverson. Primeiro link Ana"
        );
    }

    #[test]
    fn chat_service_person_mentions_expose_user_id_to_the_ui() {
        let id = "12345678-1234-4234-8234-123456789abc";
        let parsed = parse_message_content(
            r#"<p>Bo: <span itemtype="http://schema.skype.com/Mention" itemid="0">Bo</span> e <span itemtype="http://schema.skype.com/Mention" itemid="1">@everyone</span></p>"#,
            vec![],
            vec![
                serde_json::json!({ "itemid": 0, "mri": format!("8:orgid:{id}"), "mentionType": "person", "displayName": "Bo Sample" }),
                serde_json::json!({ "itemid": "1", "mri": "19:chat@thread.v2" }),
            ],
        );

        let payload = serde_json::to_value(parsed).unwrap();
        assert_eq!(payload["blocks"][0]["kind"], "text");
        assert_eq!(
            payload["blocks"][1],
            serde_json::json!({
                "kind": "mention", "text": "Bo", "userId": id,
            })
        );
        assert_eq!(
            payload["blocks"][3],
            serde_json::json!({
                "kind": "mention", "text": "@everyone",
            })
        );
        let legacy: MessageBlock = serde_json::from_value(serde_json::json!({
            "kind": "mention", "text": "Bo", "user_id": id,
        }))
        .unwrap();
        assert_eq!(serde_json::to_value(legacy).unwrap(), payload["blocks"][1]);
    }

    #[test]
    fn outgoing_image_wire_fields_use_camel_case() {
        let outgoing: crate::domain::message_content::OutgoingBlock = serde_json::from_value(serde_json::json!({
            "kind":"image", "name":"animated.gif", "base64":"R0lGODlhAQABAIAAAAUEBA==", "mimeType":"image/gif"
        })).expect("frontend's camelCase image payload should deserialize");
        assert!(
            matches!(outgoing, crate::domain::message_content::OutgoingBlock::Image { name, mime_type, .. } if name == "animated.gif" && mime_type == "image/gif")
        );
    }
}
