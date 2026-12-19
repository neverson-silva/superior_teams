use std::collections::HashSet;

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use serde::Deserialize;

use super::StartupData;
use crate::{domain::rich_media::OrganizationCustomEmoji, errors::AppError};

const GRAPH_CUSTOM_EMOJI_SCOPE: &str = "TeamworkCustomEmoji.Read";
const GRAPH_CUSTOM_EMOJI_LIST: &str =
    "https://graph.microsoft.com/beta/teamwork/messaging/customEmojis";
const PAGE_SIZE: usize = 32;
const MAX_PAGES: usize = 4;
const MAX_EMOJIS: usize = PAGE_SIZE * MAX_PAGES;
const MAX_EMOJI_BYTES: usize = 1024 * 1024;
const MAX_CATALOG_BYTES: usize = 16 * 1024 * 1024;

#[derive(Deserialize)]
struct CustomEmojiPage {
    #[serde(default, rename = "@odata.nextLink")]
    next_link: Option<String>,
    #[serde(default)]
    value: Vec<CustomEmojiResponse>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CustomEmojiResponse {
    id: String,
    display_name: String,
    content_type: String,
    content_bytes: String,
}

impl StartupData {
    /// Loads a bounded slice of the tenant's custom emoji catalog from Graph beta.
    pub(crate) async fn organization_custom_emojis(
        &self,
    ) -> Result<Vec<OrganizationCustomEmoji>, AppError> {
        let mut next = Some(format!("{GRAPH_CUSTOM_EMOJI_LIST}?$top={PAGE_SIZE}"));
        let mut seen_pages = HashSet::new();
        let mut seen_emojis = HashSet::new();
        let mut emojis = Vec::new();
        let mut total_bytes = 0usize;

        while let Some(url) = next.take() {
            if !seen_pages.insert(url.clone()) || seen_pages.len() > MAX_PAGES {
                break;
            }
            let page: CustomEmojiPage = self
                .get_json(&url, GRAPH_CUSTOM_EMOJI_SCOPE)
                .await
                .map_err(map_custom_emoji_error)?;

            for item in page.value {
                let name = item.display_name.trim();
                let id = item.id.trim();
                let content_type = item.content_type.trim().to_ascii_lowercase();
                if !valid_custom_emoji_name(name)
                    || !valid_custom_emoji_id(id)
                    || !matches!(content_type.as_str(), "image/png" | "image/gif")
                    || !seen_emojis.insert(id.to_owned())
                {
                    continue;
                }
                let content_bytes = BASE64.decode(item.content_bytes.trim()).map_err(|_| {
                    AppError::new(
                        "organization_custom_emoji_response_invalid",
                        "O Graph retornou um emoji personalizado inválido.",
                    )
                })?;
                if content_bytes.is_empty()
                    || content_bytes.len() > MAX_EMOJI_BYTES
                    || total_bytes.saturating_add(content_bytes.len()) > MAX_CATALOG_BYTES
                {
                    continue;
                }
                if !matches_custom_emoji_signature(&content_type, &content_bytes) {
                    continue;
                }
                total_bytes += content_bytes.len();
                emojis.push(OrganizationCustomEmoji {
                    id: id.to_owned(),
                    display_name: name.to_owned(),
                    content_type,
                    content_bytes,
                });
                if emojis.len() >= MAX_EMOJIS || total_bytes >= MAX_CATALOG_BYTES {
                    break;
                }
            }

            if emojis.len() >= MAX_EMOJIS || total_bytes >= MAX_CATALOG_BYTES {
                break;
            }
            next = page.next_link.filter(valid_next_link);
        }

        emojis.sort_by(|left, right| {
            left.display_name
                .to_ascii_lowercase()
                .cmp(&right.display_name.to_ascii_lowercase())
        });
        Ok(emojis)
    }
}

fn map_custom_emoji_error(error: AppError) -> AppError {
    match error.code.as_str() {
        "graph_forbidden" | "graph_scope_unavailable" => AppError::new(
            "organization_custom_emoji_forbidden",
            "O Microsoft Graph não autorizou a leitura dos emojis personalizados da organização. Entre novamente para conceder a permissão solicitada.",
        ),
        "auth_required" => AppError::new(
            "auth_required",
            "Entre novamente para autorizar a leitura dos emojis personalizados da organização.",
        ),
        _ => error,
    }
}

fn valid_next_link(value: &String) -> bool {
    let Ok(url) = url::Url::parse(&value) else {
        return false;
    };
    url.scheme() == "https"
        && url.host_str() == Some("graph.microsoft.com")
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.path() == "/beta/teamwork/messaging/customEmojis"
}

pub(crate) fn valid_custom_emoji_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

pub(crate) fn valid_custom_emoji_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

pub(crate) fn matches_custom_emoji_signature(content_type: &str, bytes: &[u8]) -> bool {
    match content_type {
        "image/png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "image/gif" => bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"),
        _ => false,
    }
}
