use super::*;
use crate::startup_trace::TraceHttpRequest as _;

const MESSAGE_IMAGE_MAX_DECODED_BYTES: u64 = 128 * 1024 * 1024;
const MESSAGE_IMAGE_MAX_EDGE: u32 = 32_768;

fn valid_skype_media_token(token: &str) -> bool {
    !token.is_empty() && token.len() <= 8192 && !token.contains(['\r', '\n'])
}

impl StartupData {
    /// Fetches a supported image referenced by a real Graph chat message.
    /// Protected Teams media uses the existing tokens; public Giphy and Tenor
    /// media is restricted to those hosts. Only validated image bytes cross
    /// the local cache boundary.
    pub async fn fetch_message_image(
        &self,
        chat_id: &str,
        message_id: &str,
        source_kind: &str,
        source_value: &str,
    ) -> Result<(Vec<u8>, &'static str), AppError> {
        let _permit = MESSAGE_IMAGE_DOWNLOADS.acquire().await.map_err(|_| {
            AppError::new(
                "chat_image_unavailable",
                "O carregador de imagens do chat foi encerrado.",
            )
        })?;
        let source = resolve_message_image_url(chat_id, message_id, source_kind, source_value)?;
        let primary = match self.request_message_image(&source.url, source.auth).await {
            Ok(response) => read_message_image_response(response).await,
            Err(error) => Err(error),
        };
        match primary {
            Ok(image) => Ok(image),
            Err(primary_error) => {
                let Some(graph_fallback) = source.graph_fallback else {
                    return Err(primary_error);
                };
                let response = self
                    .request_message_image(&graph_fallback, MessageImageAuth::Graph)
                    .await?;
                read_message_image_response(response).await
            }
        }
    }

    pub(super) async fn request_message_image(
        &self,
        url: &Url,
        auth: MessageImageAuth,
    ) -> Result<reqwest::Response, AppError> {
        let request = |client: &reqwest::Client| {
            client
                .get(url.clone())
                .header("Accept", "image/png,image/jpeg,image/gif,image/webp")
        };
        match auth {
            MessageImageAuth::Graph => {
                let mut token = self
                    .auth
                    .access_token("https://graph.microsoft.com", "Chat.Read")
                    .await
                    .map_err(auth_app_error)?;
                let mut response = request(&self.media_http)
                    .bearer_auth(&token)
                    .send_traced()
                    .await
                    .map_err(message_image_network_error)?;
                if response.status() == reqwest::StatusCode::UNAUTHORIZED {
                    token = self
                        .auth
                        .refresh_access_token("https://graph.microsoft.com", "Chat.Read")
                        .await
                        .map_err(auth_app_error)?;
                    response = request(&self.media_http)
                        .bearer_auth(token)
                        .send_traced()
                        .await
                        .map_err(message_image_network_error)?;
                }
                Ok(response)
            }
            MessageImageAuth::Teams => {
                let mut token = self.teams_media_token(false).await?;
                let mut response = self.request_teams_media_image(url, &token).await?;
                if response.status() == reqwest::StatusCode::UNAUTHORIZED {
                    token = self.teams_media_token(true).await?;
                    response = self.request_teams_media_image(url, &token).await?;
                }
                Ok(response)
            }
            MessageImageAuth::PublicTeamsCdn => request(&self.media_http)
                .send_traced()
                .await
                .map_err(message_image_network_error),
            MessageImageAuth::Public => {
                let response = request(&self.media_http)
                    .send_traced()
                    .await
                    .map_err(message_image_network_error)?;
                if !is_public_message_image_url(response.url()) {
                    return Err(AppError::new(
                        "chat_image_invalid",
                        "O redirecionamento da imagem saiu dos domínios Giphy e Tenor.",
                    ));
                }
                Ok(response)
            }
        }
    }

    pub(super) async fn teams_media_token(&self, force_refresh: bool) -> Result<String, AppError> {
        let mut cached = self.media_token_cache.token.lock().await;
        if !force_refresh
            && let Some(token) = cached
                .as_ref()
                .filter(|token| token.expires_at > Instant::now())
        {
            return Ok(token.value.clone());
        }
        // The established image authorization uses the Teams media origin.
        // The regional authz service also supports the shared media token.
        let token = match self.fetch_media_authorization(force_refresh).await {
            Ok(token) => token,
            Err(primary_error) => {
                let snapshot = if force_refresh {
                    self.authz_cache.force_refresh(&self.auth).await
                } else {
                    self.authz_cache.get(&self.auth).await
                }
                .map_err(|_| primary_error)?;
                if !valid_skype_media_token(&snapshot.skype_token) {
                    return Err(AppError::new(
                        "chat_image_invalid",
                        "A Microsoft não retornou autorização para imagens Teams.",
                    ));
                }
                CachedTeamsMediaToken {
                    value: snapshot.skype_token,
                    expires_at: snapshot.expires_at,
                }
            }
        };
        let value = token.value.clone();
        *cached = Some(token);
        Ok(value)
    }

    async fn fetch_media_authorization(
        &self,
        force_refresh: bool,
    ) -> Result<CachedTeamsMediaToken, AppError> {
        let aad_token = if force_refresh {
            self.auth
                .refresh_access_token(TEAMS_SPACES_RESOURCE, TEAMS_MEDIA_AUTHZ_SCOPE)
                .await
        } else {
            self.auth
                .access_token(TEAMS_SPACES_RESOURCE, TEAMS_MEDIA_AUTHZ_SCOPE)
                .await
        }
        .map_err(auth_app_error)?;
        let response = self
            .media_http
            .post(TEAMS_MEDIA_AUTHZ_URL)
            .bearer_auth(aad_token)
            .header(reqwest::header::CONTENT_LENGTH, "0")
            .send_traced()
            .await
            .map_err(|_| {
                AppError::new(
                    "chat_image_unavailable",
                    "Não foi possível autorizar o carregamento da imagem Teams.",
                )
            })?;
        if !response.status().is_success() {
            return Err(AppError::new(
                "chat_image_unavailable",
                format!(
                    "A autorização de imagens Teams respondeu HTTP {}.",
                    response.status().as_u16()
                ),
            ));
        }
        let value: Value = response.json().await.map_err(|_| {
            AppError::new(
                "chat_image_invalid",
                "A resposta de autorização de imagens Teams é inválida.",
            )
        })?;
        let token = value
            .pointer("/tokens/skypeToken")
            .and_then(Value::as_str)
            .filter(|token| valid_skype_media_token(token))
            .ok_or_else(|| {
                AppError::new(
                    "chat_image_invalid",
                    "A Microsoft não retornou autorização para imagens Teams.",
                )
            })?
            .to_owned();
        let lifetime = value
            .pointer("/tokens/expiresIn")
            .and_then(Value::as_u64)
            .unwrap_or(300)
            .saturating_sub(30)
            .max(30);
        Ok(CachedTeamsMediaToken {
            value: token,
            expires_at: Instant::now() + Duration::from_secs(lifetime),
        })
    }

    pub(super) async fn request_teams_media_image(
        &self,
        url: &Url,
        token: &str,
    ) -> Result<reqwest::Response, AppError> {
        self.media_http
            .get(url.clone())
            .header(
                reqwest::header::AUTHORIZATION,
                format!("skype_token {token}"),
            )
            .header("Accept", "image/png,image/jpeg,image/gif,image/webp")
            .send_traced()
            .await
            .map_err(message_image_network_error)
    }

    /// Stores an image in an account-isolated local cache and returns its
    /// file URL for Qt Quick's asynchronous image loader.

    /// Stores an image in an account-isolated local cache and returns its
    /// file URL for Qt Quick's asynchronous image loader.
    pub async fn cached_message_image_url(
        &self,
        account_id: &str,
        chat_id: &str,
        message_id: &str,
        source_kind: &str,
        source_value: &str,
    ) -> Result<String, AppError> {
        let cache_file =
            message_image_cache_path(account_id, chat_id, message_id, source_kind, source_value)?;
        for extension in ["png", "jpg", "gif", "webp"] {
            let candidate = cache_file.with_extension(extension);
            if candidate.is_file()
                && std::fs::metadata(&candidate)
                    .is_ok_and(|metadata| metadata.len() > 0 && metadata.len() <= 8 * 1024 * 1024)
            {
                if cached_image_dimensions_allowed(&candidate) {
                    touch_cached_image(&candidate);
                    return Url::from_file_path(candidate)
                        .map(|url| url.to_string())
                        .map_err(|_| {
                            AppError::new(
                                "chat_image_cache",
                                "O caminho da imagem local é inválido.",
                            )
                        });
                }
                let _ = std::fs::remove_file(candidate);
            }
        }

        let (bytes, mime) = self
            .fetch_message_image(chat_id, message_id, source_kind, source_value)
            .await?;
        if let Some(parent) = cache_file.parent() {
            std::fs::create_dir_all(parent).map_err(|_| {
                AppError::new(
                    "chat_image_cache",
                    "Não foi possível preparar o cache de imagens.",
                )
            })?;
        }
        let extension = match mime {
            "image/png" => "png",
            "image/jpeg" => "jpg",
            "image/gif" => "gif",
            "image/webp" => "webp",
            _ => {
                return Err(AppError::new(
                    "chat_image_invalid",
                    "O formato de imagem não é suportado.",
                ));
            }
        };
        let target = cache_file.with_extension(extension);
        let temporary = target.with_extension(format!("{extension}.tmp"));
        std::fs::write(&temporary, bytes).map_err(|_| {
            AppError::new(
                "chat_image_cache",
                "Não foi possível salvar a imagem local.",
            )
        })?;
        std::fs::rename(&temporary, &target).map_err(|_| {
            let _ = std::fs::remove_file(&temporary);
            AppError::new(
                "chat_image_cache",
                "Não foi possível concluir o cache da imagem.",
            )
        })?;
        if let Some(parent) = target.parent() {
            prune_message_image_cache(parent, &target);
        }
        Url::from_file_path(target)
            .map(|url| url.to_string())
            .map_err(|_| AppError::new("chat_image_cache", "O caminho da imagem local é inválido."))
    }
}

pub(super) fn message_image_cache_path(
    account_id: &str,
    chat_id: &str,
    message_id: &str,
    source_kind: &str,
    source_value: &str,
) -> Result<PathBuf, AppError> {
    if account_id.is_empty() || account_id.len() > 512 {
        return Err(AppError::new(
            "chat_image_invalid",
            "A conta da imagem não é válida.",
        ));
    }
    let directories = crate::infrastructure::local::app_dirs()
        .ok_or_else(|| AppError::new("chat_image_cache", "O cache local não está disponível."))?;
    let account_hash = sha256_hex(account_id.as_bytes());
    let key =
        serde_json::to_vec(&[chat_id, message_id, source_kind, source_value]).map_err(|_| {
            AppError::new(
                "chat_image_cache",
                "Não foi possível identificar a imagem local.",
            )
        })?;
    let image_hash = sha256_hex(&key);
    Ok(directories
        .cache_dir()
        .join("message-media")
        .join(account_hash)
        .join(format!("{image_hash}.cache")))
}

pub(super) fn prune_message_image_cache(directory: &std::path::Path, keep: &std::path::Path) {
    const CACHE_LIMIT: u64 = 128 * 1024 * 1024;
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut files = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            let extension = path.extension()?.to_str()?;
            if !matches!(extension, "png" | "jpg" | "gif" | "webp") || path == keep {
                return None;
            }
            let metadata = entry.metadata().ok()?;
            Some((
                path,
                metadata.len(),
                metadata
                    .modified()
                    .unwrap_or(std::time::SystemTime::UNIX_EPOCH),
            ))
        })
        .collect::<Vec<_>>();
    let keep_size = std::fs::metadata(keep)
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    let mut total = files.iter().map(|(_, bytes, _)| *bytes).sum::<u64>() + keep_size;
    files.sort_by_key(|(_, _, modified)| *modified);
    for (path, bytes, _) in files {
        if total <= CACHE_LIMIT {
            break;
        }
        if std::fs::remove_file(path).is_ok() {
            total = total.saturating_sub(bytes);
        }
    }
}

pub(super) fn sha256_hex(value: &[u8]) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(value)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub(super) fn detected_message_image_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.get(0..4) == Some(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

pub(super) fn resolve_message_image_url(
    chat_id: &str,
    message_id: &str,
    source_kind: &str,
    source_value: &str,
) -> Result<ResolvedMessageImageUrl, AppError> {
    if chat_id.trim().is_empty()
        || message_id.trim().is_empty()
        || chat_id.len() > 512
        || message_id.len() > 512
        || source_value.is_empty()
        || source_value.len() > 4096
        || [chat_id, message_id, source_value]
            .iter()
            .any(|value| value.chars().any(char::is_control))
    {
        return Err(AppError::new(
            "chat_image_invalid",
            "A referência da imagem da conversa é inválida.",
        ));
    }

    let (raw_url, auth) = match source_kind {
        "hosted" => {
            let graph_url = format!(
                "{GRAPH_ROOT}/chats/{}/messages/{}/hostedContents/{}/$value",
                urlencoding_segment(chat_id),
                urlencoding_segment(message_id),
                urlencoding_segment(source_value),
            );
            if let Some(media_url) = hosted_content_image_url(&graph_url) {
                (media_url, MessageImageAuth::Teams)
            } else {
                (graph_url, MessageImageAuth::Graph)
            }
        }
        "teams" => {
            if let Some((source_chat, source_message, _)) =
                graph_hosted_image_reference(source_value)
            {
                if source_chat != chat_id || source_message != message_id {
                    return Err(AppError::new(
                        "chat_image_invalid",
                        "A imagem hospedada aponta para outra conversa ou mensagem.",
                    ));
                }
                if let Some(media_url) = hosted_content_image_url(source_value) {
                    (media_url, MessageImageAuth::Teams)
                } else {
                    (source_value.to_owned(), MessageImageAuth::Graph)
                }
            } else if is_teams_cdn_image_url(source_value) {
                (source_value.to_owned(), MessageImageAuth::PublicTeamsCdn)
            } else {
                (
                    validated_teams_message_image_url(source_value)?.to_string(),
                    MessageImageAuth::Teams,
                )
            }
        }
        "public" => (
            validated_public_message_image_url(source_value)?.to_string(),
            MessageImageAuth::Public,
        ),
        _ => {
            return Err(AppError::new(
                "chat_image_invalid",
                "A origem da imagem não pode ser carregada com autenticação.",
            ));
        }
    };
    let graph_fallback = if auth == MessageImageAuth::Teams
        && matches!(source_kind, "hosted" | "teams")
    {
        let graph_url = match source_kind {
            "hosted" => Some(format!(
                "{GRAPH_ROOT}/chats/{}/messages/{}/hostedContents/{}/$value",
                urlencoding_segment(chat_id),
                urlencoding_segment(message_id),
                urlencoding_segment(source_value),
            )),
            "teams" => graph_hosted_image_reference(source_value).map(|_| source_value.to_owned()),
            _ => None,
        };
        graph_url.and_then(|value| Url::parse(&value).ok())
    } else {
        None
    };
    let url = Url::parse(&raw_url).map_err(|_| {
        AppError::new(
            "chat_image_invalid",
            "O endereço da imagem da conversa é inválido.",
        )
    })?;
    Ok(ResolvedMessageImageUrl {
        url,
        auth,
        graph_fallback,
    })
}

pub(super) fn hosted_content_image_url(graph_url: &str) -> Option<String> {
    const HOSTED_CONTENTS_SEGMENT: &str = "/hostedContents/";
    const HOSTED_URL_KEY: &str = ",url=";
    let encoded = graph_url
        .split(HOSTED_CONTENTS_SEGMENT)
        .nth(1)?
        .split('/')
        .next()?;
    let bytes = BASE64
        .decode(encoded)
        .or_else(|_| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(encoded))
        .ok()?;
    let decoded = String::from_utf8(bytes).ok()?;
    let (_, media_url) = decoded.split_once(HOSTED_URL_KEY)?;
    validated_teams_message_image_url(media_url)
        .ok()
        .map(|url| url.to_string())
}

pub(super) fn validated_teams_message_image_url(raw_url: &str) -> Result<Url, AppError> {
    let url = Url::parse(raw_url).map_err(|_| {
        AppError::new(
            "chat_image_invalid",
            "O endereço da imagem do Teams é inválido.",
        )
    })?;
    let host = url.host_str().unwrap_or_default();
    let segments: Vec<_> = url.path_segments().into_iter().flatten().collect();
    let ams_url = host.ends_with(".asm.skype.com")
        && segments.len() >= 5
        && segments[0] == "v1"
        && segments[1] == "objects"
        && !segments[2].is_empty()
        && segments[3] == "views"
        && !segments[4].is_empty();
    let asyncgw_card_image = is_teams_asyncgw_card_image_url(raw_url);
    let asyncgw_urlp_image = is_teams_asyncgw_urlp_image_url(raw_url);
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || !(ams_url
            || asyncgw_urlp_image
            || asyncgw_card_image
            || is_custom_emoji_image_url(raw_url))
    {
        return Err(AppError::new(
            "chat_image_invalid",
            "O endereço da imagem não pertence ao armazenamento de mídia do Teams.",
        ));
    }
    Ok(url)
}

fn validated_public_message_image_url(raw_url: &str) -> Result<Url, AppError> {
    let url = Url::parse(raw_url).map_err(|_| {
        AppError::new(
            "chat_image_invalid",
            "O endereço público da imagem da conversa é inválido.",
        )
    })?;
    if !is_public_message_image_url(&url) {
        return Err(AppError::new(
            "chat_image_invalid",
            "O endereço da imagem não pertence ao Giphy ou ao Tenor.",
        ));
    }
    Ok(url)
}

fn is_public_message_image_url(url: &Url) -> bool {
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return false;
    }
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    host == "giphy.com"
        || host.ends_with(".giphy.com")
        || host == "tenor.com"
        || host.ends_with(".tenor.com")
}

pub(super) fn message_image_network_error(_: reqwest::Error) -> AppError {
    AppError::new(
        "chat_image_unavailable",
        "Não foi possível carregar a imagem da conversa.",
    )
}

/// Return an absent body when it exceeds the requested limit, including
/// responses with no Content-Length. Callers retain their own MIME and status rules.
pub(super) async fn read_bounded_media_body(
    mut response: reqwest::Response,
    max_bytes: usize,
) -> Result<Option<Vec<u8>>, reqwest::Error> {
    if response
        .content_length()
        .is_some_and(|length| length > max_bytes as u64)
    {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if chunk.len() > max_bytes - bytes.len() {
            return Ok(None);
        }
        let needed = bytes.len() + chunk.len();
        if needed > bytes.capacity() {
            let capacity = bytes
                .capacity()
                .saturating_mul(2)
                .max(needed)
                .min(max_bytes);
            bytes.reserve_exact(capacity - bytes.len());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(Some(bytes))
}

pub(super) async fn read_message_image_response(
    response: reqwest::Response,
) -> Result<(Vec<u8>, &'static str), AppError> {
    if !response.status().is_success() {
        let status = response.status();
        return Err(AppError::new(
            if status.as_u16() == 401 {
                "auth_required"
            } else if status.as_u16() == 403 {
                "graph_forbidden"
            } else {
                "chat_image_unavailable"
            },
            format!("O serviço de imagens respondeu HTTP {}.", status.as_u16()),
        ));
    }
    if response
        .content_length()
        .is_some_and(|length| length > MESSAGE_IMAGE_MAX_BYTES as u64)
    {
        return Err(AppError::new(
            "chat_image_invalid",
            "A imagem da conversa excede o limite de 8 MB.",
        ));
    }
    let declared_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if !matches!(
        declared_type.as_str(),
        "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "application/octet-stream"
    ) {
        return Err(AppError::new(
            "chat_image_invalid",
            "O serviço de imagens retornou um formato não suportado.",
        ));
    }
    let bytes = read_bounded_media_body(response, MESSAGE_IMAGE_MAX_BYTES)
        .await
        .map_err(|_| {
            AppError::new(
                "chat_image_unavailable",
                "A resposta da imagem não pôde ser lida.",
            )
        })?
        .ok_or_else(|| {
            AppError::new(
                "chat_image_invalid",
                "A imagem da conversa excede o limite de 8 MB.",
            )
        })?;
    if bytes.is_empty() {
        return Err(AppError::new(
            "chat_image_invalid",
            "A imagem da conversa está vazia.",
        ));
    }
    let mime = detected_message_image_type(&bytes).ok_or_else(|| {
        AppError::new(
            "chat_image_invalid",
            "O Teams retornou um formato de imagem não suportado.",
        )
    })?;
    if !declared_type.is_empty()
        && declared_type != "application/octet-stream"
        && declared_type != mime
    {
        return Err(AppError::new(
            "chat_image_invalid",
            "O tipo de conteúdo da imagem não corresponde aos seus dados.",
        ));
    }
    if !image_dimensions_allowed(&bytes) {
        return Err(AppError::new(
            "chat_image_invalid",
            "A resolução da imagem excede o limite de prévia.",
        ));
    }
    Ok((bytes, mime))
}

fn cached_image_dimensions_allowed(path: &std::path::Path) -> bool {
    let Ok(reader) = image::ImageReader::open(path) else {
        return false;
    };
    let Ok(reader) = reader.with_guessed_format() else {
        return false;
    };
    reader
        .into_dimensions()
        .is_ok_and(|(width, height)| message_image_dimensions_allowed(width, height))
}

fn image_dimensions_allowed(bytes: &[u8]) -> bool {
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes));
    let Ok(reader) = reader.with_guessed_format() else {
        return false;
    };
    reader
        .into_dimensions()
        .is_ok_and(|(width, height)| message_image_dimensions_allowed(width, height))
}

fn message_image_dimensions_allowed(width: u32, height: u32) -> bool {
    if width == 0
        || height == 0
        || width > MESSAGE_IMAGE_MAX_EDGE
        || height > MESSAGE_IMAGE_MAX_EDGE
    {
        return false;
    }
    u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|pixels| pixels.checked_mul(4))
        .is_some_and(|bytes| bytes <= MESSAGE_IMAGE_MAX_DECODED_BYTES)
}

fn touch_cached_image(path: &std::path::Path) {
    if let Ok(file) = std::fs::OpenOptions::new().write(true).open(path) {
        let _ = file.set_modified(std::time::SystemTime::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adaptive_card_asyncgw_image_uses_authenticated_teams_media_route() {
        let image_url =
            "https://us-prod.asyncgw.teams.microsoft.com/v1/objects/0-wus-test/views/imgo";
        let resolved = resolve_message_image_url("chat", "message", "teams", image_url)
            .expect("observed Teams card image route is valid");

        assert_eq!(resolved.url.as_str(), image_url);
        assert_eq!(resolved.auth, MessageImageAuth::Teams);
        assert!(resolved.graph_fallback.is_none());
    }

    #[test]
    fn adaptive_card_external_image_proxy_uses_authenticated_teams_media_route() {
        let image_url = "https://us-prod.asyncgw.teams.microsoft.com/urlp/v1/url/content?url=https%3A%2F%2Fcdn.example.com%2Fcard.png&v=1";
        let resolved = resolve_message_image_url("chat", "message", "teams", image_url)
            .expect("Teams external-card image proxy is valid");

        assert_eq!(resolved.url.as_str(), image_url);
        assert_eq!(resolved.auth, MessageImageAuth::Teams);
        assert!(resolved.graph_fallback.is_none());
    }

    #[test]
    fn adaptive_card_asyncgw_image_rejects_unrelated_routes() {
        for image_url in [
            "https://us-prod.asyncgw.teams.microsoft.com/v1/objects/0-wus-test/views/other",
            "https://us-prod.asyncgw.teams.microsoft.com/api/image",
            "https://us-prod.asyncgw.teams.microsoft.com.evil.example/v1/objects/0-wus-test/views/imgo",
        ] {
            assert!(
                validated_teams_message_image_url(image_url).is_err(),
                "unexpectedly accepted {image_url}"
            );
        }
    }
}
