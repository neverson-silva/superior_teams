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
    /// Inline formatting retained from provider HTML. Older persisted rows
    /// continue to deserialize as `Text` blocks.
    StyledText {
        text: String,
        #[serde(default)]
        style: MessageTextStyle,
    },
    InlineCode {
        code: String,
    },
    HorizontalRule,
    BlockQuote {
        blocks: Vec<MessageBlock>,
    },
    Table {
        rows: Vec<Vec<Vec<MessageBlock>>>,
    },
    Carousel {
        #[serde(default, rename = "initialPage")]
        initial_page: usize,
        pages: Vec<Vec<MessageBlock>>,
    },
    Chart {
        title: String,
        chart_type: String,
        points: Vec<MessageChartPoint>,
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
        /// Original card document retained for interactive rendering and safe
        /// action validation. Older cached message rows have no document.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        document: Option<Value>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        custom_emoji: Option<CustomEmojiReference>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomEmojiReference {
    pub id: String,
    pub display_name: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageChartPoint {
    pub label: String,
    pub value: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub series: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageTextStyle {
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub italic: bool,
    #[serde(default)]
    pub strike: bool,
    #[serde(default)]
    pub underline: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading_level: Option<u8>,
}

impl MessageTextStyle {
    pub fn is_plain(&self) -> bool {
        !self.bold
            && !self.italic
            && !self.strike
            && !self.underline
            && self.color.is_none()
            && self.background_color.is_none()
            && self.baseline.is_none()
            && self.font_size.is_none()
            && self.heading_level.is_none()
    }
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

#[derive(Serialize, Deserialize)]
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
        #[serde(default)]
        custom_emojis: Vec<OutgoingCustomEmoji>,
        #[serde(default)]
        format_markdown: bool,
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

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutgoingCustomEmoji {
    pub id: String,
    pub display_name: String,
    pub content_type: String,
    pub content_base64: String,
}

#[derive(Serialize, Deserialize)]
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

/// Converts plain typed text into literal text blocks without interpreting Markdown.
pub fn compose_plain_blocks(source: &str) -> Vec<MessageBlock> {
    if source.is_empty() {
        return Vec::new();
    }
    vec![MessageBlock::Text {
        text: source.to_owned(),
    }]
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClipboardPasteAction {
    JsonCode { pretty: String },
    Markdown { text: String },
    PlainText(String),
}

fn pretty_json_source(source: &str) -> Option<String> {
    let trimmed = source.trim_start_matches('\u{feff}').trim();
    if !(trimmed.starts_with('{') && trimmed.ends_with('}'))
        && !(trimmed.starts_with('[') && trimmed.ends_with(']'))
    {
        return None;
    }
    let value = serde_json::from_str::<Value>(trimmed).ok()?;
    serde_json::to_string_pretty(&value).ok()
}

fn starts_with_curl_command(source: &str) -> bool {
    source
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .is_some_and(|line| {
            let line = line
                .strip_prefix("$ ")
                .or_else(|| line.strip_prefix("❯ "))
                .unwrap_or(line);
            let command = line.split_ascii_whitespace().next().unwrap_or_default();
            command
                .rsplit('/')
                .next()
                .is_some_and(|name| name.eq_ignore_ascii_case("curl"))
        })
}

/// Corrects common missing or mismatched language tags on code blocks and
/// pretty-prints valid JSON before it reaches the message renderer.
pub(crate) fn normalize_automatic_code_block(language: &str, source: &str) -> (String, String) {
    let requested = language.trim();
    let normalized = requested.to_ascii_lowercase();
    let unspecified = matches!(
        normalized.as_str(),
        "" | "plain" | "plaintext" | "text" | "code"
    );
    let pretty_json = pretty_json_source(source);

    if let Some(pretty) = pretty_json.as_ref()
        && (unspecified || normalized == "rust")
    {
        return ("json".to_owned(), pretty.clone());
    }
    if starts_with_curl_command(source) && (unspecified || normalized == "rust") {
        return ("bash".to_owned(), source.to_owned());
    }

    let normalized_language = if requested.is_empty() {
        String::new()
    } else {
        requested.to_owned()
    };
    let code = if normalized == "json" {
        pretty_json.unwrap_or_else(|| source.to_owned())
    } else {
        source.to_owned()
    };
    (normalized_language, code)
}

/// Classifies pasted clipboard text:
/// - Valid JSON objects/arrays are pretty-printed into a JSON code block.
/// - Text with clear Markdown structure is marked for rich Markdown conversion.
/// - Plain text and non-JSON code (SQL, PHP, Rust, etc.) remain plain text.
pub fn parse_clipboard_content(text: &str) -> ClipboardPasteAction {
    if let Some(pretty) = pretty_json_source(text) {
        return ClipboardPasteAction::JsonCode { pretty };
    }
    if looks_like_markdown(text) {
        return ClipboardPasteAction::Markdown {
            text: text.to_owned(),
        };
    }
    ClipboardPasteAction::PlainText(text.to_owned())
}

fn looks_like_markdown(text: &str) -> bool {
    let lines = text.lines().collect::<Vec<_>>();
    let mut fence_count = 0usize;
    for line in &lines {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            fence_count += 1;
            continue;
        }
        if compose_heading_line(line).is_some()
            || compose_quote_line(line).is_some()
            || compose_list_line(line).is_some()
        {
            return true;
        }
    }
    if fence_count >= 2 {
        return true;
    }
    has_markdown_inline_pair(text, "**")
        || has_markdown_inline_pair(text, "__")
        || has_markdown_inline_pair(text, "~~")
        || has_markdown_inline_pair(text, "`")
        || has_markdown_link(text)
}

fn has_markdown_inline_pair(text: &str, delimiter: &str) -> bool {
    let mut search_from = 0usize;
    while let Some(rel_start) = text[search_from..].find(delimiter) {
        let start = search_from + rel_start;
        let content_start = start + delimiter.len();
        let Some(rel_end) = text[content_start..].find(delimiter) else {
            return false;
        };
        let content = &text[content_start..content_start + rel_end];
        if !content.is_empty()
            && !content.starts_with(' ')
            && !content.ends_with(' ')
            && !content.contains('\n')
        {
            return true;
        }
        search_from = content_start;
    }
    false
}

fn has_markdown_link(text: &str) -> bool {
    let mut search_from = 0usize;
    while let Some(rel_start) = text[search_from..].find('[') {
        let start = search_from + rel_start;
        let rest = &text[start + 1..];
        if let Some(mid) = rest.find("](") {
            let label = &rest[..mid];
            let after_mid = &rest[mid + 2..];
            if !label.is_empty()
                && !label.contains('\n')
                && let Some(end) = after_mid.find(')')
            {
                let url = &after_mid[..end];
                if url.starts_with("http://") || url.starts_with("https://") {
                    return true;
                }
            }
        }
        search_from = start + 1;
    }
    false
}

fn compose_heading_line(line: &str) -> Option<(u8, &str)> {
    let trimmed = line.trim_start();
    let hashes = trimmed.bytes().take_while(|b| *b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = trimmed[hashes..].strip_prefix(' ')?;
    if rest.trim().is_empty() {
        return None;
    }
    Some((hashes as u8, rest.trim()))
}

/// Converts the small Markdown and inline HTML subset used by the composer
/// into the same structured blocks used by received messages.
pub fn compose_markdown_blocks(source: &str) -> Vec<MessageBlock> {
    let lines = source.lines().collect::<Vec<_>>();
    let mut blocks = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        if line.trim().is_empty() {
            index += 1;
            continue;
        }
        if let Some(language) = line.trim().strip_prefix("```") {
            let mut code = Vec::new();
            index += 1;
            while index < lines.len() && !lines[index].trim().starts_with("```") {
                code.push(lines[index]);
                index += 1;
            }
            index = (index + 1).min(lines.len());
            let source = code.join("\n");
            let (language, code) = normalize_automatic_code_block(language.trim(), &source);
            blocks.push(MessageBlock::Code { language, code });
            continue;
        }
        if let Some((level, heading_text)) = compose_heading_line(line) {
            index += 1;
            blocks.push(MessageBlock::StyledText {
                text: heading_text.to_owned(),
                style: MessageTextStyle {
                    bold: true,
                    heading_level: Some(level),
                    ..Default::default()
                },
            });
            continue;
        }
        if let Some(quote) = compose_quote_line(line) {
            let mut quoted = vec![quote];
            index += 1;
            while index < lines.len() {
                if let Some(line) = compose_quote_line(lines[index]) {
                    quoted.push(line);
                    index += 1;
                } else {
                    break;
                }
            }
            blocks.push(MessageBlock::BlockQuote {
                blocks: compose_inline_blocks(&quoted.join("\n")),
            });
            continue;
        }
        if let Some((ordered, first_value, item)) = compose_list_line(line) {
            let mut items = vec![MessageListItem {
                value: first_value,
                blocks: compose_inline_blocks(item),
            }];
            index += 1;
            while index < lines.len() {
                let Some((next_ordered, value, item)) = compose_list_line(lines[index]) else {
                    break;
                };
                if next_ordered != ordered {
                    break;
                }
                items.push(MessageListItem {
                    value,
                    blocks: compose_inline_blocks(item),
                });
                index += 1;
            }
            blocks.push(MessageBlock::List {
                ordered,
                start: first_value,
                reversed: false,
                items,
            });
            continue;
        }
        let mut paragraph = vec![line];
        index += 1;
        while index < lines.len()
            && !lines[index].trim().is_empty()
            && !lines[index].trim().starts_with("```")
            && compose_heading_line(lines[index]).is_none()
            && compose_quote_line(lines[index]).is_none()
            && compose_list_line(lines[index]).is_none()
        {
            paragraph.push(lines[index]);
            index += 1;
        }
        blocks.extend(compose_inline_blocks(&paragraph.join("\n")));
    }
    blocks
}

fn compose_quote_line(line: &str) -> Option<&str> {
    line.trim_start().strip_prefix("> ").or_else(|| {
        line.trim_start()
            .strip_prefix('>')
            .filter(|rest| rest.is_empty())
    })
}

fn compose_list_line(line: &str) -> Option<(bool, Option<i32>, &str)> {
    let line = line.trim_start();
    let (marker, ordered, value) = if line.starts_with("- ") {
        (2, false, None)
    } else if line.starts_with("* ") {
        (2, false, None)
    } else if line.starts_with("+ ") {
        (2, false, None)
    } else {
        let digits = line.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0
            || line.as_bytes().get(digits) != Some(&b'.')
            || line.as_bytes().get(digits + 1) != Some(&b' ')
        {
            return None;
        }
        let value = line[..digits].parse::<i32>().ok();
        (digits + 2, true, value)
    };
    Some((ordered, value, &line[marker..]))
}

fn compose_inline_blocks(source: &str) -> Vec<MessageBlock> {
    let mut blocks = Vec::new();
    let mut cursor = 0;
    while cursor < source.len() {
        let rest = &source[cursor..];
        let mut found: Option<(usize, usize, usize, &'static str)> = None;
        for (relative, _) in rest.char_indices() {
            let start = cursor + relative;
            let candidate = &source[start..];
            if candidate.starts_with("![")
                && let Some(label_end) = candidate[2..].find("](")
                && let Some(url_end) = candidate[2 + label_end + 2..].find(')')
            {
                let end = start + 2 + label_end + 2 + url_end + 1;
                found = Some((start, start + 2 + label_end, end, "image"));
                break;
            }
            if candidate.starts_with('[')
                && let Some(label_end) = candidate.find("](")
                && let Some(url_end) = candidate[label_end + 2..].find(')')
            {
                let end = start + label_end + 2 + url_end + 1;
                found = Some((start, start + label_end, end, "link"));
                break;
            }
            let delimiter: &'static str = if candidate.starts_with("**") {
                "**"
            } else if candidate.starts_with("__") {
                "__"
            } else if candidate.starts_with("~~") {
                "~~"
            } else if candidate.starts_with('`') {
                "`"
            } else if candidate.starts_with("<sup>") {
                "<sup>"
            } else if candidate.starts_with("<sub>") {
                "<sub>"
            } else if candidate.starts_with("<small>") {
                "<small>"
            } else if candidate.starts_with("<big>") {
                "<big>"
            } else if candidate.starts_with("<u>") {
                "<u>"
            } else if candidate.starts_with('_') {
                "_"
            } else if candidate.starts_with('*') {
                "*"
            } else {
                continue;
            };
            let close = match delimiter {
                "<sup>" => "</sup>",
                "<sub>" => "</sub>",
                "<small>" => "</small>",
                "<big>" => "</big>",
                "<u>" => "</u>",
                marker => marker,
            };
            let content_start = start + delimiter.len();
            let Some(relative_end) = source[content_start..].find(close) else {
                continue;
            };
            let content_end = content_start + relative_end;
            if content_end == content_start {
                continue;
            }
            let end = content_end + close.len();
            found = Some((start, content_start, end, delimiter));
            break;
        }
        let Some((start, content_start, end, kind)) = found else {
            push_compose_text(&mut blocks, rest.to_owned());
            break;
        };
        if start > cursor {
            push_compose_text(&mut blocks, source[cursor..start].to_owned());
        }
        if kind == "link" {
            let label_end = content_start;
            let label = &source[start + 1..label_end];
            let url_start = label_end + 2;
            let url = &source[url_start..end - 1];
            if safe_compose_url(url) {
                blocks.push(MessageBlock::Link {
                    text: label.to_owned(),
                    url: url.to_owned(),
                });
            } else {
                push_compose_text(&mut blocks, source[start..end].to_owned());
            }
        } else if kind == "image" {
            let alt = &source[start + 2..content_start];
            let url = &source[content_start + 2..end - 1];
            if let Some(source) = composer_image_source(url)
                && alt.len() <= 512
            {
                blocks.push(MessageBlock::Image {
                    source,
                    alt: alt.to_owned(),
                    width: None,
                    height: None,
                    inline_emoji: false,
                    custom_emoji: None,
                });
            } else {
                push_compose_text(&mut blocks, source[start..end].to_owned());
            }
        } else if kind == "`" {
            blocks.push(MessageBlock::InlineCode {
                code: source[content_start..end - 1].to_owned(),
            });
        } else {
            let mut style = MessageTextStyle::default();
            match kind {
                "**" | "__" => style.bold = true,
                "*" | "_" => style.italic = true,
                "~~" => style.strike = true,
                "<u>" => style.underline = true,
                "<sup>" => {
                    style.baseline = Some("superscript".into());
                    style.font_size = Some(12);
                }
                "<sub>" => {
                    style.baseline = Some("subscript".into());
                    style.font_size = Some(12);
                }
                "<small>" => style.font_size = Some(11),
                "<big>" => style.font_size = Some(18),
                _ => {}
            }
            for inner in compose_inline_blocks(
                &source[content_start
                    ..end
                        - match kind {
                            "<sup>" => "</sup>".len(),
                            "<sub>" => "</sub>".len(),
                            "<small>" => "</small>".len(),
                            "<big>" => "</big>".len(),
                            "<u>" => "</u>".len(),
                            _ => kind.len(),
                        }],
            ) {
                match inner {
                    MessageBlock::Text { text } => blocks.push(MessageBlock::StyledText {
                        text,
                        style: style.clone(),
                    }),
                    MessageBlock::StyledText {
                        text,
                        style: mut inner_style,
                    } => {
                        inner_style.bold |= style.bold;
                        inner_style.italic |= style.italic;
                        inner_style.strike |= style.strike;
                        inner_style.underline |= style.underline;
                        inner_style.baseline = style.baseline.clone().or(inner_style.baseline);
                        inner_style.font_size = style.font_size.or(inner_style.font_size);
                        blocks.push(MessageBlock::StyledText {
                            text,
                            style: inner_style,
                        });
                    }
                    block => blocks.push(block),
                }
            }
        }
        cursor = end;
    }
    blocks
}

pub(crate) fn compose_inline_markup(source: &str) -> Vec<MessageBlock> {
    compose_inline_blocks(source)
}

fn push_compose_text(blocks: &mut Vec<MessageBlock>, text: String) {
    if text.is_empty() {
        return;
    }
    if let Some(MessageBlock::Text { text: previous }) = blocks.last_mut() {
        previous.push_str(&text);
    } else {
        blocks.push(MessageBlock::Text { text });
    }
}

fn safe_compose_url(value: &str) -> bool {
    let Ok(url) = url::Url::parse(value) else {
        return false;
    };
    matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none()
}

fn composer_image_source(value: &str) -> Option<ImageSource> {
    let Ok(url) = url::Url::parse(value) else {
        return None;
    };
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let host = url.host_str()?.to_ascii_lowercase();
    if host == "giphy.com" || host.ends_with(".giphy.com") {
        return Some(ImageSource::Public {
            url: value.to_owned(),
        });
    }
    if host != "statics.teams.cdn.office.net" {
        return None;
    }
    if url.query().is_some_and(|query| query != "v=5") {
        return None;
    }
    let segments = url.path_segments()?.collect::<Vec<_>>();
    let ["evergreen-assets", "stickerassets", category, file] = segments.as_slice() else {
        return None;
    };
    let valid_category = category.ends_with("-250x250")
        && category
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-'));
    let valid_file = file
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
        && (file.ends_with(".gif") || file.ends_with(".png"));
    (valid_category && valid_file).then(|| ImageSource::Teams {
        url: value.to_owned(),
    })
}

fn mention_field<'a>(value: &'a Value, name: &str) -> Option<&'a Value> {
    value
        .as_object()?
        .iter()
        .find_map(|(key, value)| key.eq_ignore_ascii_case(name).then_some(value))
}

fn mention_references_user(mention: &Value, user_id: &str) -> bool {
    let id_matches = |value: &Value| {
        value
            .as_str()
            .is_some_and(|id| crate::domain::message::same_user(id, user_id))
    };
    let direct_match = ["userId", "user_id", "mri", "id"]
        .iter()
        .any(|field| mention_field(mention, field).is_some_and(id_matches));
    let nested_user =
        mention_field(mention, "mentioned").and_then(|mentioned| mention_field(mentioned, "user"));
    let nested_match = ["id", "userId", "mri"].iter().any(|field| {
        nested_user
            .and_then(|user| mention_field(user, field))
            .is_some_and(id_matches)
    });
    let is_everyone = ["mentionType", "type"].iter().any(|field| {
        mention_field(mention, field)
            .and_then(Value::as_str)
            .is_some_and(|kind| kind.eq_ignore_ascii_case("everyone"))
    });

    direct_match || nested_match || is_everyone
}

impl MessageContent {
    pub fn mentions_everyone(&self) -> bool {
        self.mentions.iter().any(|mention| {
            ["mentionType", "type"].iter().any(|field| {
                mention_field(mention, field)
                    .and_then(Value::as_str)
                    .is_some_and(|kind| kind.eq_ignore_ascii_case("everyone"))
            })
        })
    }

    /// Returns whether the provider's structured mention metadata targets this
    /// user. Message text alone is not enough to identify a real mention.
    pub fn mentions_user(&self, user_id: &str) -> bool {
        let user_id = user_id.trim();
        if user_id.is_empty() {
            return false;
        }

        self.mentions
            .iter()
            .any(|mention| mention_references_user(mention, user_id))
            || self.leaf_blocks().any(|block| {
                matches!(block, MessageBlock::Mention { user_id: Some(mentioned), .. }
                    if crate::domain::message::same_user(mentioned, user_id))
            })
    }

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
        let mut candidates = Vec::new();
        collect_message_images(&self.blocks, &mut candidates);
        candidates.into_iter().filter(move |block| match block {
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
        let mut stack: Vec<std::slice::Iter<'_, MessageBlock>> = Vec::new();
        std::iter::from_fn(move || {
            loop {
                match current.next() {
                    Some(MessageBlock::List { items, .. }) if !items.is_empty() => {
                        stack.push(std::mem::replace(&mut current, items[0].blocks.iter()));
                        stack.extend(items.iter().skip(1).rev().map(|item| item.blocks.iter()));
                    }
                    Some(MessageBlock::BlockQuote { blocks }) if !blocks.is_empty() => {
                        stack.push(std::mem::replace(&mut current, blocks.iter()));
                    }
                    Some(MessageBlock::Table { rows }) => {
                        let cells = rows.iter().flat_map(|row| row.iter()).collect::<Vec<_>>();
                        if let Some(first) = cells.first() {
                            stack.push(std::mem::replace(&mut current, first.iter()));
                            stack.extend(cells.iter().skip(1).rev().map(|cell| cell.iter()));
                        }
                    }
                    Some(MessageBlock::Carousel { pages, .. }) => {
                        if let Some(first) = pages.first() {
                            stack.push(std::mem::replace(&mut current, first.iter()));
                            stack.extend(pages.iter().skip(1).rev().map(|page| page.iter()));
                        }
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
                MessageBlock::Text { text } | MessageBlock::StyledText { text, .. }
                    if !text.trim().is_empty() =>
                {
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
                MessageBlock::Chart { title, .. } if !title.trim().is_empty() => {
                    descriptions.push(title.trim().to_owned());
                }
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
                | MessageBlock::StyledText { .. }
                | MessageBlock::InlineCode { .. }
                | MessageBlock::HorizontalRule
                | MessageBlock::Link { .. }
                | MessageBlock::Quote { .. }
                | MessageBlock::BlockQuote { .. }
                | MessageBlock::Table { .. }
                | MessageBlock::Carousel { .. }
                | MessageBlock::List { .. }
                | MessageBlock::Card { .. }
                | MessageBlock::Chart { .. }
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
        if self.is_membership_change_event() {
            return String::new();
        }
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
        normalize_message_preview_text(&preview)
    }

    pub fn is_membership_change_event(&self) -> bool {
        self.meeting_event.as_ref().is_some_and(|event| {
            let kind = event
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let provider_type = event
                .pointer("/detail/providerMessageType")
                .or_else(|| event.get("providerMessageType"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            matches!(
                kind,
                "membersAdded"
                    | "membersRemoved"
                    | "membersJoined"
                    | "memberJoined"
                    | "memberLeft"
                    | "memberAdded"
                    | "memberRemoved"
            ) || crate::domain::message::is_chat_membership_event_type(provider_type)
        })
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
                |block| matches!(block, MessageBlock::Text { text } | MessageBlock::StyledText { text, .. } | MessageBlock::Link { text, .. } | MessageBlock::Mention { text, .. } if !text.trim().is_empty())
                    || matches!(block, MessageBlock::Image { inline_emoji: true, .. }),
            )
            || blocks().any(|block| matches!(block, MessageBlock::Link { text, url } if is_link_url_text(text, url)))
                && !blocks().any(|block| matches!(block, MessageBlock::Text { text } | MessageBlock::StyledText { text, .. } | MessageBlock::Mention { text, .. } if !text.trim().is_empty()))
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

/// Collapse all Unicode whitespace in derived chat-list text without changing
/// the stored message body. This runs while a preview/view model is built, not
/// while GPUI renders each frame.
pub fn normalize_message_preview_text(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    let mut pending_space = false;
    for character in value.chars() {
        if character.is_whitespace() {
            pending_space = !output.is_empty();
        } else {
            if pending_space {
                output.push(' ');
                pending_space = false;
            }
            output.push(character);
        }
    }
    output
}

#[cfg(test)]
mod preview_tests {
    use super::*;

    #[test]
    fn preview_text_collapses_newlines_tabs_and_unicode_separators() {
        let input = " \tVitor,\r\n\rEu consegui\u{2028}finalizar.\u{2029}\nPodemos\tagora?  ";
        assert_eq!(
            normalize_message_preview_text(input),
            "Vitor, Eu consegui finalizar. Podemos agora?"
        );
    }

    #[test]
    fn preview_text_keeps_graphemes_and_long_unbroken_words_intact() {
        let emoji = "👩🏽‍💻";
        let long_word = "x".repeat(4096);
        let normalized = normalize_message_preview_text(&format!("  {emoji}\n{long_word}  "));
        assert_eq!(normalized, format!("{emoji} {long_word}"));
        assert!(normalized.starts_with(emoji));
    }

    #[test]
    fn preview_text_handles_empty_and_whitespace_only_values() {
        assert_eq!(normalize_message_preview_text(""), "");
        assert_eq!(normalize_message_preview_text(" \r\n\t\u{2028} "), "");
    }
}

#[cfg(test)]
mod composer_media_source_tests {
    use super::*;

    #[test]
    fn composer_accepts_only_supported_giphy_and_teams_sticker_sources() {
        assert!(matches!(
            composer_image_source("https://media.giphy.com/media/abc/giphy.gif"),
            Some(ImageSource::Public { .. })
        ));
        assert!(matches!(
            composer_image_source(
                "https://statics.teams.cdn.office.net/evergreen-assets/stickerassets/clippy-250x250/Clippy_HelloThere.gif?v=5"
            ),
            Some(ImageSource::Teams { .. })
        ));
        assert!(composer_image_source(
            "https://statics.teams.cdn.office.net.evil.invalid/evergreen-assets/stickerassets/clippy-250x250/Clippy.gif"
        )
        .is_none());
        assert!(composer_image_source(
            "https://statics.teams.cdn.office.net:443/evergreen-assets/stickerassets/clippy-250x250/Clippy.gif"
        )
        .is_none());
        assert!(composer_image_source(
            "https://statics.teams.cdn.office.net/evergreen-assets/avatars/clippy-250x250/Clippy.gif"
        )
        .is_none());
    }

    #[test]
    fn compose_markdown_preserves_valid_sticker_urls_as_teams_media() {
        let blocks = compose_markdown_blocks(
            "![Clippy](https://statics.teams.cdn.office.net/evergreen-assets/stickerassets/clippy-250x250/Clippy_HelloThere.gif?v=5)",
        );
        assert!(matches!(
            blocks.as_slice(),
            [MessageBlock::Image {
                source: ImageSource::Teams { url },
                alt,
                ..
            }] if url.ends_with("Clippy_HelloThere.gif?v=5") && alt == "Clippy"
        ));
    }
}

fn collect_message_images<'a>(blocks: &'a [MessageBlock], output: &mut Vec<&'a MessageBlock>) {
    for block in blocks {
        match block {
            MessageBlock::Image { .. } => output.push(block),
            MessageBlock::Quote { media, .. } => collect_message_images(media, output),
            MessageBlock::BlockQuote { blocks } | MessageBlock::Card { blocks, .. } => {
                collect_message_images(blocks, output)
            }
            MessageBlock::Table { rows } => {
                for cell in rows.iter().flat_map(|row| row.iter()) {
                    collect_message_images(cell, output);
                }
            }
            MessageBlock::Carousel { pages, .. } => {
                for page in pages {
                    collect_message_images(page, output);
                }
            }
            MessageBlock::List { items, .. } => {
                for item in items {
                    collect_message_images(&item.blocks, output);
                }
            }
            _ => {}
        }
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

#[cfg(test)]
mod composer_paste_tests {
    use super::{
        ClipboardPasteAction, MessageBlock, compose_markdown_blocks, compose_plain_blocks,
        parse_clipboard_content,
    };

    #[test]
    fn valid_json_paste_is_detected_and_pretty_printed() {
        let action = parse_clipboard_content(r#"{"name":"teams","items":[1,2]}"#);
        assert_eq!(
            action,
            ClipboardPasteAction::JsonCode {
                pretty: "{\n  \"name\": \"teams\",\n  \"items\": [\n    1,\n    2\n  ]\n}"
                    .to_owned(),
            }
        );
    }

    #[test]
    fn sql_php_and_rust_pastes_remain_plain_text() {
        for sample in [
            "SELECT * FROM users WHERE active = 1;",
            "<?php echo $user->name; ?>",
            "fn main() { let x = 2 * 3; println!(\"{x}\"); }",
        ] {
            assert_eq!(
                parse_clipboard_content(sample),
                ClipboardPasteAction::PlainText(sample.to_owned()),
                "expected plain text for sample: {sample}"
            );
        }
    }

    #[test]
    fn markdown_paste_is_detected_and_headings_are_parsed() {
        let md = "# Titulo\n\nTexto **negrito** e [link](https://example.com)";
        assert!(matches!(
            parse_clipboard_content(md),
            ClipboardPasteAction::Markdown { .. }
        ));
        let blocks = compose_markdown_blocks(md);
        assert!(matches!(
            blocks.first(),
            Some(MessageBlock::StyledText { text, style })
                if text == "Titulo" && style.heading_level == Some(1)
        ));
    }

    #[test]
    fn plain_blocks_do_not_interpret_markdown_characters() {
        let blocks = compose_plain_blocks("*nao negrito* _nao italico_ > nao citacao");
        assert_eq!(
            blocks,
            vec![MessageBlock::Text {
                text: "*nao negrito* _nao italico_ > nao citacao".to_owned(),
            }]
        );
    }
}
