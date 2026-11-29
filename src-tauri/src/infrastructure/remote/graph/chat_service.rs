use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use chrono::{DateTime, Datelike, SecondsFormat, Utc};
use serde_json::{Value, json};
use session::{Method, Request, SPACES, Scope, Session};
use url::Url;

use super::super::{CHAT_SERVICE_RESOURCE, CHAT_SERVICE_ROOT, CHAT_SERVICE_SCOPE};
use super::chat_people::{
    avatar_members, direct_chat_peer, display_user_from_chats, thread_member,
};
use super::message_content::{
    is_custom_emoji_image_url, parse_message_content, parse_message_text,
    plain_text_with_inline_emoji as plain_text,
};
use crate::{
    application::message_remote::{RemoteChatPage, RemoteMessagePage},
    domain::message::{
        ChatMember, Conversation, ConversationParticipant, DELETED_MESSAGE_LABEL, Message,
        MessageReaction, ReactionPerson, SavedMessage, reaction_unicode, same_user,
    },
    errors::AppError,
    infrastructure::security::auth_service::{
        AuthService, ensure_teams_http_success, map_teams_session_error,
        network_block_payload_error,
    },
};

const CHAT_PAGE_SIZE: usize = 50;
const SAVED_PAGE_SIZE: usize = 200;
const SAVED_CONVERSATION_ID: &str = "48:saved";
const OLDER_CURSOR_PREFIX: &str = "chatsvc-message:next:";
pub(super) const CHAT_LIST_CURSOR_PREFIX: &str = "chatsvc-chat:next:";
static CHAT_MEDIA_DOWNLOADS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(3);
const SPACES_RESOURCE: &str = "https://api.spaces.skype.com";
const SPACES_SCOPE: &str = "authorization.readwrite";
const SKYPE_AUTHZ_URL: &str = "https://teams.microsoft.com/api/authsvc/v1.0/authz";
const DEFAULT_MIDDLE_TIER_BASE: &str = "https://teams.cloud.microsoft/api/mt/emea";
const MEET_NOW_PATH: &str = "beta/me/calendarEvents/privateMeeting/schedulingService/create";
const TEAMS_WEB_CLIENT_VERSION: &str = "1415/26091712213";
const MAX_CHAT_AVATAR_BYTES: usize = 8 * 1_048_576;
const MAX_INLINE_IMAGE_BYTES: usize = 8 * 1_048_576;

#[derive(Clone)]
pub(super) struct ChatServiceClient {
    auth: Arc<AuthService>,
    names: Arc<tokio::sync::Mutex<HashMap<String, String>>>,
    skype_token: Arc<tokio::sync::Mutex<Option<CachedSkypeToken>>>,
    media_http: reqwest::Client,
}

#[derive(Clone)]
struct CachedSkypeToken {
    value: String,
    expires_at: Instant,
    middle_tier_base: Option<String>,
}

#[derive(serde::Deserialize)]
struct SkypeAuthzResponse {
    tokens: Option<SkypeAuthzTokens>,
    #[serde(rename = "regionGtms")]
    region_gtms: Option<Value>,
}

#[derive(serde::Deserialize)]
struct SkypeAuthzTokens {
    #[serde(rename = "skypeToken")]
    skype_token: Option<String>,
    #[serde(rename = "expiresIn")]
    expires_in: Option<u64>,
}

impl ChatServiceClient {
    pub(super) fn new(auth: Arc<AuthService>) -> Self {
        Self {
            auth,
            names: Arc::default(),
            skype_token: Arc::default(),
            media_http: reqwest::Client::builder()
                .timeout(Duration::from_secs(20))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new()),
        }
    }

    pub(super) async fn custom_avatar_photo(
        &self,
        reference: &str,
    ) -> Result<Option<String>, AppError> {
        let _permit = CHAT_MEDIA_DOWNLOADS.acquire().await.map_err(|_| {
            AppError::new(
                "chat_avatar_unavailable",
                "O carregador de fotos do chat foi encerrado.",
            )
        })?;
        let reference = reference.trim();
        if reference.is_empty() || reference.len() > 4096 || reference.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "chat_avatar_invalid",
                "A referência da foto do chat é inválida.",
            ));
        }
        let url = validated_chat_avatar_url(reference)?;
        // Rusty's Ams::download_image executes a JavaScript token helper through
        // Session::run_with_token. Our embedded token provider returns a token
        // directly and therefore cannot execute that JS body. Use Better Teams'
        // checked-in authsvc + AMS HTTP contract behind this typed adapter.
        let mut skype_token = self.skype_access_token(false).await?;
        let mut response = self.request_chat_avatar(&url, &skype_token).await?;
        if response.status() == reqwest::StatusCode::UNAUTHORIZED {
            skype_token = self.skype_access_token(true).await?;
            response = self.request_chat_avatar(&url, &skype_token).await?;
        }
        if !response.status().is_success() {
            return Err(AppError::new(
                "chat_avatar_unavailable",
                "Não foi possível carregar a foto do chat.",
            ));
        }
        if response
            .content_length()
            .is_some_and(|length| length > MAX_CHAT_AVATAR_BYTES as u64)
        {
            return Err(AppError::new(
                "chat_avatar_invalid",
                "O Teams retornou uma foto inválida.",
            ));
        }
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_string();
        let mut response = response;
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| {
            AppError::new(
                "chat_avatar_unavailable",
                "Não foi possível carregar a foto do chat.",
            )
        })? {
            if bytes.len().saturating_add(chunk.len()) > MAX_CHAT_AVATAR_BYTES {
                return Err(AppError::new(
                    "chat_avatar_invalid",
                    "O Teams retornou uma foto inválida.",
                ));
            }
            bytes.extend_from_slice(&chunk);
        }
        let mime = content_type
            .split(';')
            .next()
            .map(str::trim)
            .filter(|mime| {
                matches!(
                    *mime,
                    "image/png" | "image/jpeg" | "image/gif" | "image/webp"
                )
            })
            .ok_or_else(|| {
                AppError::new(
                    "chat_avatar_invalid",
                    "O Teams retornou um formato de foto inválido.",
                )
            })?;
        if bytes.is_empty() || !valid_avatar_image(&bytes) {
            return Err(AppError::new(
                "chat_avatar_invalid",
                "O Teams retornou uma foto inválida.",
            ));
        }
        let encoded = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &bytes);
        Ok(Some(format!("data:{mime};base64,{encoded}")))
    }

    /// Downloads message images hosted by the Teams AMS object store.
    /// The Rusty Teams Ams helper executes a JavaScript token body; the
    /// embedded Tauri session exposes direct delegated tokens instead, so use
    /// the source-inferred authsvc + skype_token HTTP flow documented from
    /// Better Teams behind this adapter.
    pub(super) async fn download_teams_message_image(
        &self,
        raw_url: &str,
    ) -> Result<chatsvc::LinkImage, AppError> {
        let _permit = CHAT_MEDIA_DOWNLOADS.acquire().await.map_err(|_| {
            AppError::new(
                "chat_image_unavailable",
                "O carregador de imagens do chat foi encerrado.",
            )
        })?;
        let url = validated_teams_message_image_url(raw_url)?;
        let mut token = self.skype_access_token(false).await?;
        let mut response = self.request_teams_message_image(&url, &token).await?;
        if response.status() == reqwest::StatusCode::UNAUTHORIZED {
            token = self.skype_access_token(true).await?;
            response = self.request_teams_message_image(&url, &token).await?;
        }
        if !response.status().is_success() {
            return Err(AppError::new(
                "chat_image_unavailable",
                "O serviço Teams não conseguiu carregar esta imagem.",
            ));
        }
        if response
            .content_length()
            .is_some_and(|length| length > MAX_INLINE_IMAGE_BYTES as u64)
        {
            return Err(AppError::new(
                "chat_image_invalid",
                "A imagem do Teams excede o limite de 8 MB.",
            ));
        }
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .to_owned();
        if !matches!(
            content_type.as_str(),
            "image/png" | "image/jpeg" | "image/gif" | "image/webp"
        ) {
            return Err(AppError::new(
                "chat_image_invalid",
                "O Teams retornou um formato de imagem não suportado.",
            ));
        }
        let mut bytes = Vec::new();
        let mut response = response;
        while let Some(chunk) = response.chunk().await.map_err(|_| {
            AppError::new(
                "chat_image_unavailable",
                "O serviço Teams não conseguiu carregar esta imagem.",
            )
        })? {
            if bytes.len().saturating_add(chunk.len()) > MAX_INLINE_IMAGE_BYTES {
                return Err(AppError::new(
                    "chat_image_invalid",
                    "A imagem do Teams excede o limite de 8 MB.",
                ));
            }
            bytes.extend_from_slice(&chunk);
        }
        if bytes.is_empty() || !valid_avatar_image(&bytes) {
            return Err(AppError::new(
                "chat_image_invalid",
                "O Teams retornou dados de imagem inválidos.",
            ));
        }
        Ok(chatsvc::LinkImage {
            bytes,
            content_type,
        })
    }

    async fn request_teams_message_image(
        &self,
        url: &Url,
        skype_token: &str,
    ) -> Result<reqwest::Response, AppError> {
        self.media_http
            .get(url.as_str())
            .header(
                reqwest::header::AUTHORIZATION,
                format!("skype_token {skype_token}"),
            )
            .send()
            .await
            .map_err(|_| {
                AppError::new(
                    "chat_image_unavailable",
                    "O serviço Teams não conseguiu carregar esta imagem.",
                )
            })
    }

    async fn request_chat_avatar(
        &self,
        url: &Url,
        skype_token: &str,
    ) -> Result<reqwest::Response, AppError> {
        self.media_http
            .get(url.as_str())
            .header(
                reqwest::header::AUTHORIZATION,
                format!("skype_token {skype_token}"),
            )
            .send()
            .await
            .map_err(|_| {
                AppError::new(
                    "chat_avatar_unavailable",
                    "Não foi possível carregar a foto do chat.",
                )
            })
    }

    async fn skype_access_token(&self, force_refresh: bool) -> Result<String, AppError> {
        let mut cached = self.skype_token.lock().await;
        if !force_refresh
            && let Some(token) = cached
                .as_ref()
                .filter(|token| token.expires_at > Instant::now())
        {
            return Ok(token.value.clone());
        }
        let aad_token = self
            .auth
            .delegated_access_token(SPACES_RESOURCE, SPACES_SCOPE)
            .await?;
        let response = self
            .media_http
            .post(SKYPE_AUTHZ_URL)
            .bearer_auth(aad_token)
            .header(reqwest::header::CONTENT_LENGTH, "0")
            .send()
            .await
            .map_err(|_| {
                AppError::new(
                    "chat_avatar_unavailable",
                    "Não foi possível autorizar a foto do chat.",
                )
            })?;
        if !response.status().is_success() {
            return Err(AppError::new(
                "chat_avatar_unavailable",
                "Não foi possível autorizar a foto do chat.",
            ));
        }
        let authz: SkypeAuthzResponse = response.json().await.map_err(|_| {
            AppError::new(
                "chat_avatar_invalid",
                "A Microsoft retornou uma resposta de autorização de foto inválida.",
            )
        })?;
        let tokens = authz.tokens.ok_or_else(|| {
            AppError::new(
                "chat_avatar_invalid",
                "A Microsoft não retornou autorização para a foto do chat.",
            )
        })?;
        let value = tokens
            .skype_token
            .filter(|token| !token.is_empty())
            .ok_or_else(|| {
                AppError::new(
                    "chat_avatar_invalid",
                    "A Microsoft não retornou autorização para a foto do chat.",
                )
            })?;
        let lifetime = tokens.expires_in.unwrap_or(300).saturating_sub(30).max(30);
        let middle_tier_base = authz
            .region_gtms
            .as_ref()
            .and_then(|gtms| gtms.get("middleTier"))
            .and_then(Value::as_str)
            .and_then(validated_middle_tier_base);
        *cached = Some(CachedSkypeToken {
            value: value.clone(),
            expires_at: Instant::now() + Duration::from_secs(lifetime),
            middle_tier_base,
        });
        Ok(value)
    }

    pub(super) async fn create_meet_now(&self, subject: &str) -> Result<Value, AppError> {
        let subject = subject.trim();
        if subject.is_empty() || subject.chars().count() > 250 {
            return Err(AppError::new(
                "meeting_title",
                "Informe um título de reunião com até 250 caracteres.",
            ));
        }

        let session = self.auth.session().await?;
        let mut skype_token = self.skype_access_token(false).await?;
        let mut middle_tier_base = self.middle_tier_base().await;
        let response = match self
            .request_meet_now(&session, subject, &skype_token, &middle_tier_base)
            .await
        {
            Ok(response) => response,
            Err(session::Error::Api { status: 401, .. }) => {
                // The AAD session retries expired bearer tokens itself. A 401
                // after that retry can therefore be the Skype XToken; renew it
                // once and repeat the idempotency-free create call only once.
                skype_token = self.skype_access_token(true).await?;
                middle_tier_base = self.middle_tier_base().await;
                self.request_meet_now(&session, subject, &skype_token, &middle_tier_base)
                    .await
                    .map_err(map_meet_now_session_error)?
            }
            Err(error) => return Err(map_meet_now_session_error(error)),
        };
        let body = response.body;
        if let Some(error) = network_block_payload_error(&body) {
            return Err(error);
        }

        body.get("value")
            .filter(|value| value.is_object())
            .cloned()
            .ok_or_else(|| {
                AppError::new(
                    "meeting_response",
                    "O Teams não retornou os dados da reunião instantânea.",
                )
            })
    }

    pub(super) async fn prepare_meet_now(&self) -> Result<(), AppError> {
        self.skype_access_token(false).await.map(|_| ())
    }

    async fn request_meet_now(
        &self,
        session: &Session,
        subject: &str,
        skype_token: &str,
        middle_tier_base: &str,
    ) -> session::Result<session::ApiResponse> {
        let url = format!("{}/{MEET_NOW_PATH}", middle_tier_base.trim_end_matches('/'));
        let mut request = Request::with_body(
            Method::Post,
            url,
            json!({
                "meetingType": "MeetNow",
                "isStreamEnabled": false,
                "subject": subject,
                "unhideChatThread": true,
            }),
        );
        request.headers.extend([
            ("Accept".to_owned(), "application/json".to_owned()),
            ("Content-Type".to_owned(), "application/json".to_owned()),
            ("x-ms-client-type".to_owned(), "TeamsV2Web".to_owned()),
            (
                "x-ms-client-version".to_owned(),
                TEAMS_WEB_CLIENT_VERSION.to_owned(),
            ),
            ("x-skypetoken".to_owned(), skype_token.to_owned()),
        ]);

        session
            .send(request, &Scope::new(SPACES, "user_impersonation"))
            .await
    }

    async fn middle_tier_base(&self) -> String {
        self.skype_token
            .lock()
            .await
            .as_ref()
            .and_then(|token| token.middle_tier_base.clone())
            .unwrap_or_else(|| DEFAULT_MIDDLE_TIER_BASE.to_owned())
    }

    pub(super) async fn set_chat_muted(&self, chat_id: &str, muted: bool) -> Result<(), AppError> {
        let mut url = Url::parse(CHAT_SERVICE_ROOT)
            .map_err(|_| AppError::new("teams_chat_url", "O endereço do Teams é inválido."))?;
        url.path_segments_mut()
            .map_err(|_| AppError::new("teams_chat_url", "O endereço do Teams é inválido."))?
            .push(chat_id)
            .push("properties");
        url.query_pairs_mut().append_pair("name", "alerts");
        let request = Request::with_body(
            Method::Put,
            url.to_string(),
            json!({ "alerts": if muted { "false" } else { "true" } }),
        );
        let response = self
            .auth
            .session()
            .await?
            .send(
                request,
                &Scope::new(CHAT_SERVICE_RESOURCE, CHAT_SERVICE_SCOPE),
            )
            .await
            .map_err(map_teams_session_error)?;
        ensure_teams_http_success(response.status, "alterar o mudo da conversa")?;
        if let Some(error) = network_block_payload_error(&response.body) {
            return Err(error);
        }
        Ok(())
    }

    pub(super) async fn clear_chat_history(
        &self,
        chat_id: &str,
        cleared_until_ms: i64,
    ) -> Result<(), AppError> {
        let mut url = Url::parse(CHAT_SERVICE_ROOT)
            .map_err(|_| AppError::new("teams_chat_url", "O endereço do Teams é inválido."))?;
        url.path_segments_mut()
            .map_err(|_| AppError::new("teams_chat_url", "O endereço do Teams é inválido."))?
            .push(chat_id)
            .push("properties");
        url.query_pairs_mut().append_pair("name", "clearHistoryTime");
        let request = Request::with_body(
            Method::Put,
            url.to_string(),
            json!({ "clearHistoryTime": cleared_until_ms }),
        );
        let response = self
            .auth
            .session()
            .await?
            .send(
                request,
                &Scope::new(CHAT_SERVICE_RESOURCE, CHAT_SERVICE_SCOPE),
            )
            .await
            .map_err(map_teams_session_error)?;
        ensure_teams_http_success(response.status, "remover o histórico do chat")?;
        if let Some(error) = network_block_payload_error(&response.body) {
            return Err(error);
        }
        Ok(())
    }

    pub(super) async fn chat_muted(&self, chat_id: &str) -> Result<bool, AppError> {
        let session = self.auth.session().await?;
        let conversation = chatsvc::ChatListing::new(&session)
            .conversation(chat_id)
            .await
            .map_err(|error| match error {
                chatsvc::Error::Session(error) => map_teams_session_error(error),
                _ => AppError::new(
                    "teams_chat_settings",
                    "Não foi possível consultar o mudo do chat.",
                ),
            })?;
        if let Some(error) = network_block_payload_error(&conversation) {
            return Err(error);
        }
        Ok(conversation["properties"]["alerts"].as_str() == Some("false"))
    }

    pub(super) async fn post_file_message(
        &self,
        chat_id: &str,
        html: &str,
        display_name: &str,
        file_properties: &Value,
        is_important: bool,
    ) -> Result<String, AppError> {
        let mut url = Url::parse(CHAT_SERVICE_ROOT)
            .map_err(|_| AppError::new("teams_chat_url", "O endereço do Teams é inválido."))?;
        url.path_segments_mut()
            .map_err(|_| AppError::new("teams_chat_url", "O endereço do Teams é inválido."))?
            .push(chat_id)
            .push("messages");
        let properties = json!({
            "importance": if is_important { "high" } else { "" },
            "links": "[]",
            "mentions": "[]",
            "onbehalfof": null,
            "files": file_properties.to_string(),
            "qtdMsgs": "[]",
            "formatVariant": "TEAMS"
        });
        let body = json!({
            "clientmessageid": new_chat_service_client_message_id(),
            "content": html,
            "messagetype": "RichText/Html",
            "contenttype": "text",
            "imdisplayname": display_name,
            "amsreferences": [],
            "properties": properties
        });
        let mut request = Request::with_body(Method::Post, url.to_string(), body);
        request
            .headers
            .push(("Content-Type".into(), "application/json".into()));
        let response = self
            .auth
            .session()
            .await?
            .send(
                request,
                &Scope::new(CHAT_SERVICE_RESOURCE, CHAT_SERVICE_SCOPE),
            )
            .await
            .map_err(map_teams_session_error)?;
        ensure_teams_http_success(response.status, "enviar uma mensagem com arquivo")?;
        if let Some(error) = network_block_payload_error(&response.body) {
            return Err(error);
        }
        let arrival = response
            .body
            .get("OriginalArrivalTime")
            .and_then(|value| match value {
                Value::String(value) => Some(value.clone()),
                Value::Number(value) => Some(value.to_string()),
                _ => None,
            })
            .filter(|value| value.parse::<i64>().is_ok())
            .ok_or_else(|| {
                AppError::new(
                    "teams_message_response",
                    "O Teams não confirmou o envio da mensagem com arquivo.",
                )
            })?;
        Ok(arrival)
    }

    pub(super) async fn allow_priority_messages(&self) -> Result<bool, AppError> {
        let request = Request::with_body(
            Method::Post,
            "https://teams.cloud.microsoft/api/mt/emea/beta/users/useraggregatesettings".to_owned(),
            json!({ "messagingPolicy": true }),
        );
        let mut request = request;
        request.headers.extend([
            ("x-ms-client-type".to_owned(), "TeamsV2Web".to_owned()),
            (
                "x-ms-client-version".to_owned(),
                "1415/26091712213".to_owned(),
            ),
            ("Accept".to_owned(), "application/json".to_owned()),
        ]);
        let response = self
            .auth
            .session()
            .await?
            .send(request, &Scope::new(SPACES, "user_impersonation"))
            .await
            .map_err(map_teams_session_error)?;
        ensure_teams_http_success(response.status, "ler a política de mensagens prioritárias")?;
        Ok(response
            .body
            .pointer("/messagingPolicy/value/allowPriorityMessages")
            .and_then(Value::as_bool)
            .unwrap_or(true))
    }

    pub(super) async fn list_saved_messages(&self) -> Result<Vec<SavedMessage>, AppError> {
        let response = self
            .auth
            .session()
            .await?
            .send(
                Request::get(saved_messages_url()?),
                &Scope::new(CHAT_SERVICE_RESOURCE, CHAT_SERVICE_SCOPE),
            )
            .await
            .map_err(map_teams_session_error)?;
        ensure_teams_http_success(response.status, "carregar mensagens salvas")?;
        if let Some(error) = network_block_payload_error(&response.body) {
            return Err(error);
        }
        parse_saved_messages(&response.body)
    }

    pub(super) async fn set_saved_message(
        &self,
        conversation_id: &str,
        root_id: &str,
        message_id: &str,
        saved: bool,
    ) -> Result<(), AppError> {
        let message_number = message_id.parse::<u64>().map_err(|_| {
            AppError::new(
                "saved_message_id_invalid",
                "Esta mensagem não pode ser salva pela sessão Teams atual.",
            )
        })?;
        let url = saved_metadata_url(conversation_id, root_id)?;
        let mut request = Request::with_body(
            Method::Put,
            url,
            json!({ "s": u8::from(saved), "mid": message_number }),
        );
        request
            .headers
            .push(("Content-Type".to_string(), "application/json".to_string()));
        let response = self
            .auth
            .session()
            .await?
            .send(
                request,
                &Scope::new(CHAT_SERVICE_RESOURCE, CHAT_SERVICE_SCOPE),
            )
            .await
            .map_err(map_teams_session_error)?;
        ensure_teams_http_success(response.status, "salvar uma mensagem")?;
        if let Some(error) = network_block_payload_error(&response.body) {
            return Err(error);
        }
        Ok(())
    }

    pub(super) async fn list_chats_page(
        &self,
        current_user_id: &str,
        next_link: Option<&str>,
    ) -> Result<RemoteChatPage, AppError> {
        // A backwardLink is only a pagination hint. Keep validation and recovery
        // at the provider boundary so an old or unfamiliar cursor cannot become
        // an authentication failure in the chat UI.
        let url = match next_link {
            Some(next_link) => normalize_chat_service_url(next_link, CHAT_SERVICE_ROOT)
                .unwrap_or_else(|_| first_chat_service_page_url()),
            None => first_chat_service_page_url(),
        };
        let request_url = url.clone();
        let response = self
            .auth
            .session()
            .await?
            .send(
                Request::get(url),
                &Scope::new(CHAT_SERVICE_RESOURCE, CHAT_SERVICE_SCOPE),
            )
            .await
            .map_err(map_teams_session_error)?;
        ensure_teams_http_success(response.status, "carregar conversas")?;
        if let Some(error) = network_block_payload_error(&response.body) {
            return Err(error);
        }
        let records = response.body["conversations"].as_array().ok_or_else(|| {
            AppError::new(
                "teams_chat_response",
                "O serviço de conversas do Teams retornou uma lista inválida.",
            )
        })?;
        let display_user_id =
            display_user_from_chats(records.iter().filter_map(|chat| chat["id"].as_str()));
        let display_user = display_user_id.as_deref().unwrap_or(current_user_id);
        let mut conversations = map_chat_service_conversations(records, display_user);
        self.fill_conversation_names(&mut conversations).await;
        let next_link = response
            .body
            .pointer("/_metadata/backwardLink")
            .and_then(Value::as_str)
            // Pagination belongs to the provider page, not to our local mapper.
            // A page can contain valid conversation records that this client does
            // not render; dropping its cursor would hide every older page.
            .filter(|link| !link.is_empty() && *link != request_url && !records.is_empty())
            .and_then(|link| normalize_chat_service_url(link, &request_url).ok());
        Ok(RemoteChatPage {
            conversations,
            next_link: next_link.map(|link| format!("{CHAT_LIST_CURSOR_PREFIX}{link}")),
            display_user_id,
        })
    }

    pub(super) async fn chat_details(
        &self,
        id: &str,
        current_user_id: &str,
    ) -> Result<Conversation, AppError> {
        let session = self.auth.session().await?;
        let invalid = || {
            AppError::new(
                "section_chat_unavailable",
                "O Teams não retornou esta conversa.",
            )
        };
        let chat = chatsvc::aggregator_chat(&session, id)
            .await
            .map_err(|_| invalid())?;
        if chat["id"].as_str() != Some(id) {
            return Err(invalid());
        }
        let thread_type = if chat["isOneOnOne"].as_bool() == Some(true) {
            "OneToOneChat"
        } else if chat["chatType"]
            .as_str()
            .is_some_and(|value| value.eq_ignore_ascii_case("meeting"))
        {
            "Meeting"
        } else {
            "Chat"
        };
        let record = json!({
            "id": id,
            "threadProperties": {
                "productThreadType": thread_type,
                "topic": chat["title"],
                "createdat": chat["createdAt"],
            },
            "members": chat["members"],
            "lastMessage": chat["lastMessage"],
        });
        let mut conversation =
            map_chat_service_conversation(&record, current_user_id).ok_or_else(invalid)?;
        self.fill_conversation_names(std::slice::from_mut(&mut conversation))
            .await;
        Ok(conversation)
    }

    async fn fill_conversation_names(&self, conversations: &mut [Conversation]) {
        let unresolved = conversations
            .iter()
            .flat_map(|chat| {
                chat.avatar_members
                    .iter()
                    .filter(|member| member.display_name.is_none())
                    .map(|member| member.user_id.clone())
            })
            .collect();
        let names = self.participant_names(unresolved).await;
        for chat in conversations {
            for member in &mut chat.avatar_members {
                if member.display_name.is_none() {
                    member.display_name = names
                        .get(&normalize_chat_service_user_id(&member.user_id))
                        .cloned();
                }
            }
            if chat.chat_type == "oneOnOne"
                && let Some(name) = chat
                    .avatar_members
                    .first()
                    .and_then(|member| member.display_name.as_ref())
            {
                chat.title.clone_from(name);
            }
        }
    }

    pub(super) async fn participant_names(&self, ids: Vec<String>) -> HashMap<String, String> {
        let mut known = self.names.lock().await;
        let normalized_ids: Vec<_> = ids
            .iter()
            .map(|id| normalize_chat_service_user_id(id))
            .collect();
        let mut missing: Vec<_> = normalized_ids
            .iter()
            .filter(|id| uuid::Uuid::parse_str(id).is_ok() && !known.contains_key(id.as_str()))
            .cloned()
            .collect();
        missing.sort_unstable();
        missing.dedup();
        if !missing.is_empty()
            && let Ok(Ok(profiles)) = tokio::time::timeout(Duration::from_secs(4), async {
                let session = self.auth.session().await?;
                chatsvc::UserProfiles::new(&session)
                    .fetch(&missing)
                    .await
                    .map_err(|_| {
                        AppError::new(
                            "teams_people",
                            "O Teams não retornou os perfis dos participantes.",
                        )
                    })
            })
            .await
        {
            if known.len() + profiles.len() > 512 {
                known.clear();
            }
            known.extend(profiles.into_iter().filter_map(|profile| {
                Some((
                    normalize_chat_service_user_id(&profile.user_id),
                    profile.display_name?,
                ))
            }));
        }
        normalized_ids
            .into_iter()
            .filter_map(|id| known.get(&id).cloned().map(|name| (id, name)))
            .collect()
    }

    async fn fill_message_reaction_names(&self, messages: &mut [Message]) {
        let ids: Vec<String> = messages
            .iter()
            .flat_map(|message| message.reactions.iter())
            .flat_map(|reaction| reaction.people.iter())
            .map(|person| person.id.clone())
            .filter(|id| uuid::Uuid::parse_str(id).is_ok())
            .collect();
        if ids.is_empty() {
            return;
        }
        let names = self.participant_names(ids).await;
        for person in messages
            .iter_mut()
            .flat_map(|message| message.reactions.iter_mut())
            .flat_map(|reaction| reaction.people.iter_mut())
        {
            if person.display_name.is_none() {
                person.display_name = names
                    .get(&normalize_chat_service_user_id(&person.id))
                    .cloned();
            }
        }
    }

    pub(super) async fn chat_members(&self, chat_id: &str) -> Result<Vec<ChatMember>, AppError> {
        let session = self.auth.session().await?;
        let thread = chatsvc::ChatListing::new(&session)
            .thread(chat_id)
            .await
            .map_err(|error| match error {
                chatsvc::Error::Session(error) => map_teams_session_error(error),
                _ => AppError::new("teams_members", "O Teams não retornou os participantes."),
            })?;
        let mut members: Vec<_> = thread["members"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(thread_member)
            .collect();
        let names = self
            .participant_names(
                members
                    .iter()
                    .filter_map(|member| member.user_id.clone())
                    .collect(),
            )
            .await;
        for member in &mut members {
            member.display_name = member
                .user_id
                .as_ref()
                .and_then(|id| names.get(&normalize_chat_service_user_id(id)))
                .cloned();
        }
        Ok(members)
    }

    pub(super) async fn latest_messages_page(
        &self,
        chat_id: &str,
        current_user_id: &str,
    ) -> Result<RemoteMessagePage, AppError> {
        self.chat_service_messages(chat_id, current_user_id, None)
            .await
    }

    pub(super) async fn message_for_media_repair(
        &self,
        chat_id: &str,
        message_id: &str,
        current_user_id: &str,
    ) -> Result<Option<Message>, AppError> {
        if message_id.is_empty() || !message_id.bytes().all(|byte| byte.is_ascii_digit()) {
            return Ok(None);
        }
        let session = self.auth.session().await?;
        let url = chatsvc::Messages::new(&session).message_window_url(
            chat_id,
            message_id,
            chatsvc::WindowDirection::Bidirectional,
            5,
        );
        let response = session
            .send(Request::get(url), &chatsvc::messages::messages_scope())
            .await
            .map_err(map_teams_session_error)?;
        ensure_teams_http_success(response.status, "recuperar mídia da mensagem")?;
        if let Some(error) = network_block_payload_error(&response.body) {
            return Err(error);
        }
        let records = response.body["messages"].as_array().ok_or_else(|| {
            AppError::new(
                "teams_message_response",
                "O serviço de mensagens retornou uma lista inválida.",
            )
        })?;
        Ok(records
            .iter()
            .find(|record| {
                record.get("id").and_then(chatsvc::id_text).as_deref() == Some(message_id)
            })
            .and_then(|record| {
                chat_service_message(chat_id, current_user_id, record, &HashMap::new())
            }))
    }

    pub(super) async fn search_message_context(
        &self,
        chat_id: &str,
        message_id: &str,
        current_user_id: &str,
    ) -> Result<Vec<Message>, AppError> {
        if message_id.is_empty() || !message_id.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(AppError::new(
                "message_context_missing",
                "O identificador da mensagem encontrada não pode ser recuperado pelo histórico do Teams.",
            ));
        }
        let session = self.auth.session().await?;
        let url = chatsvc::Messages::new(&session).message_window_url(
            chat_id,
            message_id,
            chatsvc::WindowDirection::Bidirectional,
            30,
        );
        let response = session
            .send(Request::get(url), &chatsvc::messages::messages_scope())
            .await
            .map_err(map_teams_session_error)?;
        ensure_teams_http_success(response.status, "localizar mensagem da pesquisa")?;
        if let Some(error) = network_block_payload_error(&response.body) {
            return Err(error);
        }
        let records = response.body["messages"].as_array().ok_or_else(|| {
            AppError::new(
                "teams_message_response",
                "O serviço de mensagens retornou uma lista inválida.",
            )
        })?;
        let mut messages = records
            .iter()
            .filter_map(|record| {
                chat_service_message(chat_id, current_user_id, record, &HashMap::new())
            })
            .collect::<Vec<_>>();
        if !messages.iter().any(|message| message.id == message_id) {
            return Err(AppError::new(
                "message_context_missing",
                "A mensagem encontrada não está mais disponível no histórico desta conversa.",
            ));
        }
        messages.sort_by(|left, right| {
            left.created_at
                .cmp(&right.created_at)
                .then_with(|| left.id.cmp(&right.id))
        });
        self.fill_message_reaction_names(&mut messages).await;
        Ok(messages)
    }

    pub(super) async fn older_messages_page(
        &self,
        next_link: &str,
        chat_id: &str,
        current_user_id: &str,
    ) -> Result<RemoteMessagePage, AppError> {
        let cursor = next_link.strip_prefix(OLDER_CURSOR_PREFIX).ok_or_else(|| {
            AppError::new(
                "teams_message_cursor",
                "O cursor do histórico de mensagens do Teams é inválido.",
            )
        })?;
        self.chat_service_messages(chat_id, current_user_id, Some(cursor))
            .await
    }

    async fn chat_service_messages(
        &self,
        chat_id: &str,
        current_user_id: &str,
        cursor: Option<&str>,
    ) -> Result<RemoteMessagePage, AppError> {
        let url = chat_service_messages_url(chat_id, cursor)?;
        let response = self
            .auth
            .session()
            .await?
            .send(
                Request::get(url.to_string()),
                &Scope::new(CHAT_SERVICE_RESOURCE, CHAT_SERVICE_SCOPE),
            )
            .await
            .map_err(|error| match error {
                session::Error::Api { status: 403, .. } => AppError::new(
                    "teams_messages_forbidden",
                    "O ChatSvc recusou a leitura do histórico desta conversa (HTTP 403). Isso não confirma, por si só, falta de escopo OAuth; a recusa também pode vir da política do tenant ou do acesso à conversa.",
                ),
                other => map_teams_session_error(other),
            })?;
        ensure_teams_http_success(response.status, "carregar mensagens")?;
        if let Some(error) = network_block_payload_error(&response.body) {
            return Err(error);
        }
        let records = response.body["messages"].as_array().ok_or_else(|| {
            AppError::new(
                "teams_message_response",
                "O serviço de mensagens do Teams retornou uma lista inválida.",
            )
        })?;
        let records: Vec<&Value> = records.iter().collect();
        let provider_page_has_records = !records.is_empty();
        let event_participant_ids = records
            .iter()
            .flat_map(|message| {
                let Some(kind) = message.get("messagetype").and_then(Value::as_str) else {
                    return Vec::new();
                };
                if !chatsvc::graph_events::is_event(kind) {
                    return Vec::new();
                }
                if let Some(activity) = chat_service_meeting_activity(chat_id, message) {
                    let mut ids = activity.initiator_id.into_iter().collect::<Vec<_>>();
                    if let chatsvc::ThreadActivityKind::MembersJoined { member_ids } = activity.kind
                    {
                        ids.extend(member_ids);
                    }
                    return ids;
                }
                let mut ids = message
                    .get("from")
                    .and_then(chat_service_sender_id)
                    .into_iter()
                    .collect::<Vec<_>>();
                let content = message
                    .get("content")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let Some(detail) =
                    chatsvc::graph_events::event_detail(kind, content, chat_id, None)
                else {
                    return Vec::new();
                };
                if let Some(members) = detail.get("members").and_then(Value::as_array) {
                    ids.extend(members.iter().filter_map(|member| {
                        member.get("id").and_then(Value::as_str).map(str::to_owned)
                    }));
                }
                // Rusty's normalized event contract carries the responsible person
                // in these fields. Resolve names through the same bounded profile
                // cache used for chat participants instead of showing a generic
                // "Microsoft Teams" actor in the timeline.
                for field in ["initiator", "meetingOrganizer"] {
                    if let Some(id) = detail
                        .pointer(&format!("/{field}/user/id"))
                        .and_then(Value::as_str)
                    {
                        ids.push(id.to_owned());
                    }
                }
                if let Some(participants) = detail.get("callParticipants").and_then(Value::as_array)
                {
                    ids.extend(participants.iter().filter_map(|participant| {
                        participant
                            .pointer("/participant/user/id")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                    }));
                }
                ids
            })
            .collect::<Vec<_>>();
        let event_names = self.participant_names(event_participant_ids).await;
        let mut messages: Vec<Message> = records
            .into_iter()
            .filter_map(|message| {
                chat_service_message(chat_id, current_user_id, message, &event_names)
            })
            .collect();
        self.fill_message_reaction_names(&mut messages).await;
        let backward_link = response
            .body
            .pointer("/_metadata/backwardLink")
            .and_then(Value::as_str)
            .filter(|link| !link.trim().is_empty() && Some(*link) != cursor)
            // Keep walking provider pages even when a page contains message
            // kinds this UI intentionally does not render. Otherwise one such
            // page becomes a false end-of-history for meeting threads.
            .filter(|_| provider_page_has_records);
        let next_link = backward_link
            .map(|link| normalize_chat_service_messages_url(link, chat_id))
            .transpose()?
            .map(|link| format!("{OLDER_CURSOR_PREFIX}{link}"));
        Ok(RemoteMessagePage {
            messages,
            next_link,
        })
    }
}

fn validated_middle_tier_base(value: &str) -> Option<String> {
    let url = Url::parse(value).ok()?;
    let host = url.host_str()?;
    let trusted_host = host == "teams.cloud.microsoft"
        || host == "teams.microsoft.com"
        || host.ends_with(".teams.microsoft.com")
        || host == "teams.microsoft.us"
        || host.ends_with(".teams.microsoft.us");
    if url.scheme() != "https"
        || !trusted_host
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.path().starts_with("/api/mt/")
    {
        return None;
    }
    Some(format!(
        "https://{}{}",
        host,
        url.path().trim_end_matches('/')
    ))
}

fn map_meet_now_session_error(error: session::Error) -> AppError {
    match error {
        session::Error::Api {
            status: 403,
            message,
            body,
            ..
        } => {
            let error = body.get("error").unwrap_or(&body);
            let code = error.get("code").and_then(Value::as_str);
            let detail = error
                .get("message")
                .and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty())
                .unwrap_or(&message);
            let request_id = error
                .get("innerError")
                .or_else(|| error.get("innererror"))
                .and_then(|inner| inner.get("request-id").or_else(|| inner.get("requestId")))
                .or_else(|| error.get("requestId"))
                .and_then(Value::as_str);

            let mut explanation =
                String::from("O Teams recusou a criação da reunião instantânea (HTTP 403).");
            if let Some(code) = code.filter(|value| !value.trim().is_empty()) {
                explanation.push_str(&format!(" Código Teams: {code}."));
            }
            if !detail.eq_ignore_ascii_case("forbidden") {
                explanation.push_str(&format!(
                    " Detalhe Teams: {}",
                    detail.chars().take(320).collect::<String>()
                ));
            }
            if let Some(request_id) = request_id.filter(|value| !value.trim().is_empty()) {
                explanation.push_str(&format!(" Request ID: {request_id}."));
            }
            AppError::new("teams_forbidden", explanation)
        }
        other => map_teams_session_error(other),
    }
}

fn new_chat_service_client_message_id() -> String {
    let value = uuid::Uuid::new_v4().as_u128();
    let mut id = format!("{}{}", (value >> 96) as u32, (value >> 64) as u32);
    id.truncate(19);
    id
}

fn saved_messages_url() -> Result<String, AppError> {
    let mut url = Url::parse(CHAT_SERVICE_ROOT)
        .map_err(|_| AppError::new("teams_saved_url", "O endereço do Teams é inválido."))?;
    url.path_segments_mut()
        .map_err(|_| AppError::new("teams_saved_url", "O endereço do Teams é inválido."))?
        .push(SAVED_CONVERSATION_ID)
        .push("messages");
    url.query_pairs_mut()
        .append_pair("view", "msnp24Equivalent")
        .append_pair("pageSize", &SAVED_PAGE_SIZE.to_string())
        .append_pair("startTime", "1");
    Ok(url.to_string())
}

fn saved_metadata_url(conversation_id: &str, root_id: &str) -> Result<String, AppError> {
    if conversation_id.is_empty()
        || conversation_id.len() > 512
        || conversation_id.chars().any(char::is_control)
        || root_id.is_empty()
        || root_id.len() > 512
        || root_id.chars().any(char::is_control)
    {
        return Err(AppError::new(
            "saved_message_target_invalid",
            "A conversa ou mensagem para salvar está inválida.",
        ));
    }
    let mut url = Url::parse(CHAT_SERVICE_ROOT)
        .map_err(|_| AppError::new("teams_saved_url", "O endereço do Teams é inválido."))?;
    url.path_segments_mut()
        .map_err(|_| AppError::new("teams_saved_url", "O endereço do Teams é inválido."))?
        .push(conversation_id)
        .push("rcmetadata")
        .push(root_id);
    Ok(url.to_string())
}

fn parse_saved_messages(body: &Value) -> Result<Vec<SavedMessage>, AppError> {
    let messages = body["messages"].as_array().ok_or_else(|| {
        AppError::new(
            "teams_saved_response",
            "O serviço de mensagens salvas retornou uma resposta inválida.",
        )
    })?;
    let mut saved = messages
        .iter()
        .filter_map(parse_saved_message)
        .collect::<Vec<_>>();
    saved.sort_by(|left, right| right.saved_at.cmp(&left.saved_at));
    Ok(saved)
}

fn parse_saved_message(message: &Value) -> Option<SavedMessage> {
    let activity_value = message.pointer("/properties/activity")?;
    let activity = match activity_value {
        Value::String(value) => serde_json::from_str::<Value>(value).ok()?,
        Value::Object(_) => activity_value.clone(),
        _ => return None,
    };
    if activity.get("activityType")?.as_str()? != "savedMessage" {
        return None;
    }
    let message_id = saved_text(&activity, "sourceMessageId")?;
    let saved_at = DateTime::parse_from_rfc3339(activity.get("activityTimestamp")?.as_str()?)
        .ok()?
        .with_timezone(&Utc)
        .to_rfc3339_opts(SecondsFormat::Millis, true);
    Some(SavedMessage {
        conversation_id: saved_text(&activity, "sourceThreadId")?,
        root_id: saved_text(&activity, "sourceReplyChainId").unwrap_or_else(|| message_id.clone()),
        message_id,
        author_id: saved_text(&activity, "sourceUserId"),
        author_name: saved_text(&activity, "sourceUserImDisplayName"),
        preview: saved_text(&activity, "messagePreview").unwrap_or_default(),
        saved_at,
        topic: saved_text(&activity, "sourceThreadTopic"),
    })
}

fn saved_text(value: &Value, key: &str) -> Option<String> {
    match value.get(key)? {
        Value::String(value) => Some(value.clone()),
        Value::Number(value) => Some(value.to_string()),
        _ => None,
    }
}

fn first_chat_service_page_url() -> String {
    format!("{CHAT_SERVICE_ROOT}?view=msnp24Equivalent&pageSize={CHAT_PAGE_SIZE}")
}

fn normalize_chat_service_url(value: &str, base: &str) -> Result<String, AppError> {
    let parsed = Url::parse(value)
        .or_else(|_| Url::parse(base).and_then(|base| base.join(value.trim())))
        .map_err(|_| {
            AppError::new(
                "teams_chat_cursor",
                "O cursor de conversas do Teams é inválido.",
            )
        })?;
    let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
    let path = parsed
        .path_segments()
        .map(|segments| segments.map(str::to_ascii_lowercase).collect::<Vec<_>>())
        .unwrap_or_default();
    let is_teams_host = host == "teams.cloud.microsoft"
        || host == "teams.microsoft.com"
        || host.ends_with(".teams.microsoft.com");
    let is_conversation_route = path
        .windows(3)
        .any(|segments| segments == ["users", "me", "conversations"]);
    if parsed.scheme() != "https"
        || !is_teams_host
        || !is_conversation_route
        || parsed.port().is_some()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err(AppError::new(
            "teams_chat_cursor",
            "O cursor não pertence à lista de conversas do Teams.",
        ));
    }
    Ok(parsed.to_string())
}

fn map_chat_service_conversations(
    conversations: &[Value],
    current_user_id: &str,
) -> Vec<Conversation> {
    conversations
        .iter()
        .filter_map(|conversation| map_chat_service_conversation(conversation, current_user_id))
        .collect()
}

fn validated_chat_avatar_url(reference: &str) -> Result<Url, AppError> {
    let value = reference.trim();
    if value.is_empty() || value.len() > 4096 || value.chars().any(char::is_control) {
        return Err(AppError::new(
            "chat_avatar_invalid",
            "A referência da foto do chat é inválida.",
        ));
    }
    let url_value = value.strip_prefix("URL@").ok_or_else(|| {
        AppError::new(
            "chat_avatar_invalid",
            "A referência da foto do chat é inválida.",
        )
    })?;
    let url = Url::parse(url_value).map_err(|_| {
        AppError::new(
            "chat_avatar_invalid",
            "A referência da foto do chat é inválida.",
        )
    })?;
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    let path = url.path().trim_start_matches('/');
    let segments: Vec<_> = path.split('/').collect();
    let valid_object_id = segments.get(2).is_some_and(|id| {
        !id.is_empty()
            && id.len() <= 128
            && id
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '-')
    });
    let valid_view = segments.get(4).is_some_and(|view| {
        !view.is_empty()
            && view.len() <= 64
            && view.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '_' | '-')
            })
    });
    if url.scheme() != "https"
        || !(host.ends_with(".asyncgw.teams.microsoft.com") || host.ends_with(".asm.skype.com"))
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || segments.len() != 5
        || segments[0] != "v1"
        || segments[1] != "objects"
        || segments[3] != "views"
        || !valid_object_id
        || !valid_view
    {
        return Err(AppError::new(
            "chat_avatar_invalid",
            "A referência da foto do chat não pertence ao serviço de imagens do Teams.",
        ));
    }
    Ok(url)
}

fn validated_teams_message_image_url(raw_url: &str) -> Result<Url, AppError> {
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
    let urlp_image = host.ends_with(".asyncgw.teams.microsoft.com")
        && segments == ["urlp", "v1", "url", "image", "Thumbnail"];
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || !(ams_url || urlp_image || is_custom_emoji_image_url(raw_url))
    {
        return Err(AppError::new(
            "chat_image_invalid",
            "O endereço da imagem não pertence ao armazenamento de mídia do Teams.",
        ));
    }
    Ok(url)
}

fn valid_avatar_image(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(b"\xff\xd8\xff")
        || bytes.starts_with(b"GIF87a")
        || bytes.starts_with(b"GIF89a")
        || (bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP")
}

#[cfg(test)]
mod custom_avatar_tests {
    use super::*;

    #[test]
    fn accepts_teams_custom_avatar_reference_shape() {
        let url = validated_chat_avatar_url(
            "URL@https://us-prod.asyncgw.teams.microsoft.com/v1/objects/abc-123/views/avatar_fullsize",
        ).unwrap();
        assert_eq!(url.host_str(), Some("us-prod.asyncgw.teams.microsoft.com"));
    }

    #[test]
    fn rejects_non_teams_hosts_and_ambiguous_urls() {
        for reference in [
            "URL@https://example.com/v1/objects/abc/views/avatar_fullsize",
            "URL@http://us-prod.asyncgw.teams.microsoft.com/v1/objects/abc/views/avatar_fullsize",
            "URL@https://us-prod.asyncgw.teams.microsoft.com/v1/objects/abc/views/avatar_fullsize?x=1",
            "URL@https://us-prod.asyncgw.teams.microsoft.com.evil.test/v1/objects/abc/views/avatar_fullsize",
            "URL@https://user@us-prod.asyncgw.teams.microsoft.com/v1/objects/abc/views/avatar_fullsize",
        ] {
            assert!(
                validated_chat_avatar_url(reference).is_err(),
                "accepted {reference}"
            );
        }
    }

    #[test]
    fn accepts_supported_image_signatures_and_rejects_html() {
        assert!(valid_avatar_image(b"\x89PNG\r\n\x1a\nimage"));
        assert!(valid_avatar_image(b"\xff\xd8\xff\xe0jpeg"));
        assert!(valid_avatar_image(b"GIF89aimage"));
        assert!(valid_avatar_image(b"RIFF0000WEBPimage"));
        assert!(!valid_avatar_image(b"<html>not an image"));
    }

    #[test]
    fn parses_skype_authsvc_contract_without_logging_or_persisting_token() {
        let parsed: SkypeAuthzResponse = serde_json::from_str(
            r#"{"tokens":{"skypeToken":"fixture-token","expiresIn":600},"regionGtms":{"chatService":"https://example.invalid"}}"#,
        ).unwrap();
        let tokens = parsed.tokens.unwrap();
        assert_eq!(tokens.skype_token.as_deref(), Some("fixture-token"));
        assert_eq!(tokens.expires_in, Some(600));
        assert!(
            serde_json::from_str::<SkypeAuthzResponse>(r#"{"tokens":{}}"#)
                .unwrap()
                .tokens
                .unwrap()
                .skype_token
                .is_none()
        );
    }
}

fn map_chat_service_conversation(
    conversation: &Value,
    current_user_id: &str,
) -> Option<Conversation> {
    let id = conversation.get("id")?.as_str()?;
    let chat_type = chat_service_chat_type(conversation, id)?;
    let thread = &conversation["threadProperties"];
    let last_message = &conversation["lastMessage"];
    let message_type = last_message
        .get("messagetype")
        .or_else(|| last_message.get("messageType"))
        .and_then(Value::as_str);
    let activity_moves_chat = message_type.and_then(|kind| match kind {
        kind if chat_type == "meeting" && chatsvc::graph_events::is_event(kind) => Some(false),
        "ThreadActivity/DeleteMember"
        | "ThreadActivity/MemberLeft"
        | "ThreadActivity/TopicUpdate" => Some(false),
        "ThreadActivity/AddMember" => Some(true),
        _ => None,
    });
    let topic = thread
        .get("topic")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|topic| {
            !topic.is_empty()
                && !(chat_type == "oneOnOne" && topic.eq_ignore_ascii_case("chat individual"))
        });
    let direct = chat_type == "oneOnOne";
    // Bot/application participants can have a useful display name but no user UUID.
    // Keep that name for the conversation title without treating the identity as a user
    // for avatar photos, presence subscriptions, or member lookups.
    let named_peer = direct
        .then(|| chat_service_named_peer(conversation, current_user_id))
        .flatten();
    let mut participants: Vec<_> = conversation["members"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(chat_service_participant)
        .collect();
    if direct && let Some(peer) = direct_chat_peer(id, current_user_id) {
        participants.retain(|member| same_user(&member.user_id, peer));
        if participants.is_empty() {
            participants.push(ConversationParticipant {
                user_id: peer.to_ascii_lowercase(),
                display_name: None,
            });
        }
    }
    let last_sender = last_message.get("from").and_then(chat_service_sender_id);
    if let Some(member) = participants.iter_mut().find(|member| {
        member.display_name.is_none()
            && last_sender
                .as_deref()
                .is_some_and(|sender| same_user(&member.user_id, sender))
    }) {
        member.display_name = chat_service_sender_name(last_message).map(str::to_owned);
    }
    let avatar_members = avatar_members(participants, current_user_id, direct);
    let avatar_photo_ref = thread
        .get("picture")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|picture| {
            !picture.is_empty() && picture.len() <= 4096 && !picture.chars().any(char::is_control)
        })
        .map(str::to_owned);
    let has_custom_avatar = avatar_photo_ref.is_some();
    let title = if direct {
        avatar_members
            .first()
            .and_then(|member| member.display_name.clone())
            .or(named_peer)
            .or_else(|| {
                let sender_id = last_message.get("from").and_then(chat_service_sender_id);
                sender_id
                    .as_deref()
                    .filter(|sender| !same_user(sender, current_user_id))
                    .and_then(|_| chat_service_sender_name(last_message).map(str::to_owned))
            })
    } else {
        topic.map(str::to_owned)
    }
    .unwrap_or_else(|| match chat_type {
        "oneOnOne" => "Chat individual".to_owned(),
        "meeting" => "Reunião".to_owned(),
        _ => "Chat em grupo".to_owned(),
    });
    let preview_content = last_message
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let preview_attachments = last_message
        .get("attachments")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let structured_preview =
        parse_message_content(preview_content, preview_attachments, Vec::new());
    let preview_body = structured_preview.preview().trim().to_owned();
    let preview_body = if preview_body.is_empty() {
        plain_text(preview_content).trim().to_owned()
    } else {
        preview_body
    };
    let preview_sender_id = last_message.get("from").and_then(chat_service_sender_id);
    let preview_sender_name = preview_sender_id
        .as_deref()
        .and_then(|sender_id| {
            avatar_members
                .iter()
                .find(|member| same_user(&member.user_id, sender_id))
                .and_then(|member| member.display_name.as_deref())
        })
        .or_else(|| chat_service_sender_name(last_message))
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .and_then(|name| name.split_whitespace().next());
    let preview = if preview_body.is_empty() {
        String::new()
    } else if preview_sender_id
        .as_deref()
        .is_some_and(|sender_id| same_user(sender_id, current_user_id))
    {
        format!("Você: {preview_body}")
    } else if !direct || structured_preview.is_attachment_only() {
        preview_sender_name
            .map(|name| format!("{name}: {preview_body}"))
            .unwrap_or(preview_body)
    } else {
        preview_body
    };
    // Thread creation time is not conversation activity. Meeting threads can
    // exist without messages and must not jump ahead of chats with activity.
    let last_message_at = chat_service_message_time(last_message);
    let effective_activity_at = last_message_at.clone().filter(|_| {
        activity_moves_chat != Some(false)
            && (chat_type != "meeting"
                || match message_type {
                    Some(kind) => kind == "Text" || kind.starts_with("RichText"),
                    None => !preview_content.trim().is_empty() || preview_sender_id.is_some(),
                })
    });
    Some(Conversation {
        id: id.to_owned(),
        title,
        preview,
        last_message_at,
        effective_activity_at,
        catalog_order: None,
        is_active_meeting: None,
        chat_type: chat_type.to_owned(),
        is_unread: None,
        avatar_members,
        has_custom_avatar,
        avatar_photo_ref,
        activity_moves_chat,
    })
}

#[cfg(test)]
mod conversation_activity_tests {
    use super::*;

    #[test]
    fn empty_meeting_chat_does_not_use_thread_creation_as_activity() {
        let conversation = serde_json::json!({
            "id": "19:meeting_empty@thread.v2",
            "threadProperties": {
                "topic": "Daily",
                "createdat": "2026-11-21T12:00:00Z"
            },
            "lastMessage": {}
        });

        let mapped = map_chat_service_conversation(&conversation, "current-user").unwrap();
        assert_eq!(mapped.chat_type, "meeting");
        assert_eq!(mapped.last_message_at, None);
    }

    #[test]
    fn conversation_activity_comes_from_last_message_timestamp() {
        let conversation = serde_json::json!({
            "id": "19:meeting_active@thread.v2",
            "threadProperties": {
                "topic": "Daily",
                "createdat": "2026-11-20T12:00:00Z"
            },
            "lastMessage": {
                "originalarrivaltime": "2026-11-21T13:45:00Z",
                "content": "Atualização"
            }
        });

        let mapped = map_chat_service_conversation(&conversation, "current-user").unwrap();
        assert_eq!(
            mapped.last_message_at.as_deref(),
            Some("2026-11-21T13:45:00.000Z")
        );
    }

    #[test]
    fn meeting_events_do_not_rank_and_missing_dates_never_use_sync_time() {
        let mut conversation = json!({
            "id": "19:meeting_old@thread.v2",
            "lastMessage": {
                "id": "call-event",
                "messageType": "Event/Call",
                "originalArrivalTime": "2026-11-21T13:45:00Z"
            }
        });
        let mapped = map_chat_service_conversation(&conversation, "current-user").unwrap();
        assert!(mapped.last_message_at.is_some());
        assert_eq!(mapped.effective_activity_at, None);

        conversation["lastMessage"]["originalArrivalTime"] = json!("");
        let message = &conversation["lastMessage"];
        assert!(chat_service_message_time(message).is_none());
        assert!(
            chat_service_message(&mapped.id, "current-user", message, &HashMap::new()).is_none()
        );
    }
}

fn chat_service_named_peer(conversation: &Value, current_user_id: &str) -> Option<String> {
    conversation["members"]
        .as_array()?
        .iter()
        .filter(|member| {
            let id = ["userId", "mri", "id"]
                .iter()
                .find_map(|key| member[*key].as_str());
            !id.is_some_and(|id| {
                let normalized = id.strip_prefix("8:orgid:").unwrap_or(id);
                same_user(normalized, current_user_id)
            })
        })
        .find_map(|member| {
            ["displayName", "friendlyName"]
                .iter()
                .find_map(|key| {
                    member[*key]
                        .as_str()
                        .map(str::trim)
                        .filter(|name| !name.is_empty())
                })
                .map(str::to_owned)
        })
}

fn chat_service_chat_type(conversation: &Value, id: &str) -> Option<&'static str> {
    if id.starts_with("48:") || id.ends_with("@thread.tacv2") {
        return None;
    }
    if id.ends_with("@unq.gbl.spaces") {
        return Some("oneOnOne");
    }
    // Rusty Teams' checked-in graph_events adapter identifies meeting threads by
    // this stable ID prefix as well as by event payload. Preserve that signal
    // when the conversation-list projection omits threadProperties.
    if id.to_ascii_lowercase().starts_with("19:meeting_") {
        return Some("meeting");
    }
    // The checked-in Rusty aggregator exposes this field for meeting chats.
    // Some conversation-list projections include it even when threadProperties
    // is omitted, so preserve it at the provider mapping boundary.
    if conversation["chatType"]
        .as_str()
        .is_some_and(|value| value.eq_ignore_ascii_case("meeting"))
    {
        return Some("meeting");
    }
    if let Some(product_type) = conversation["threadProperties"]["productThreadType"].as_str() {
        return if product_type.eq_ignore_ascii_case("OneToOneChat") {
            Some("oneOnOne")
        } else if product_type.eq_ignore_ascii_case("Meeting") {
            Some("meeting")
        } else if product_type.eq_ignore_ascii_case("Chat") {
            Some("group")
        } else {
            None
        };
    }
    match conversation["threadProperties"]["threadType"].as_str() {
        Some(value) if value.eq_ignore_ascii_case("chat") && id.starts_with("19:") => {
            Some("group")
        }
        Some(value) if value.eq_ignore_ascii_case("meeting") => Some("meeting"),
        _ => None,
    }
}

fn chat_service_participant(member: &Value) -> Option<ConversationParticipant> {
    let raw_id = ["userId", "mri", "id"]
        .iter()
        .find_map(|key| member[*key].as_str())?;
    let id = raw_id.strip_prefix("8:orgid:").unwrap_or(raw_id);
    let user_id = uuid::Uuid::parse_str(id).ok()?.to_string();
    let display_name = ["displayName", "friendlyName"]
        .iter()
        .find_map(|key| {
            member[*key]
                .as_str()
                .map(str::trim)
                .filter(|name| !name.is_empty())
        })
        .map(str::to_owned);
    Some(ConversationParticipant {
        user_id,
        display_name,
    })
}

fn chat_service_sender_id(value: &Value) -> Option<String> {
    let sender = value.as_str()?;
    let mri = sender.rsplit('/').next()?;
    Some(mri.strip_prefix("8:orgid:").unwrap_or(mri).to_owned())
}

fn chat_service_sender_name(message: &Value) -> Option<&str> {
    ["imdisplayname", "imDisplayName"].iter().find_map(|key| {
        message[*key]
            .as_str()
            .map(str::trim)
            .filter(|name| !name.is_empty())
    })
}

fn chat_service_timestamp(value: Option<&Value>) -> Option<String> {
    let value = value?;
    chat_service_millis(value)
        .and_then(DateTime::<Utc>::from_timestamp_millis)
        .or_else(|| {
            DateTime::parse_from_rfc3339(value.as_str()?)
                .ok()
                .map(|time| time.with_timezone(&Utc))
        })
        .map(|time| time.to_rfc3339_opts(SecondsFormat::Millis, true))
}

fn chat_service_message_time(message: &Value) -> Option<String> {
    [
        "originalarrivaltime",
        "originalArrivalTime",
        "composetime",
        "composeTime",
    ]
    .iter()
    .find_map(|field| chat_service_timestamp(message.get(*field)))
    .or_else(|| {
        // ChatSvc uses epoch milliseconds as message IDs.
        DateTime::<Utc>::from_timestamp_millis(chat_service_millis(message.get("id")?)?)
            .map(|time| time.to_rfc3339_opts(SecondsFormat::Millis, true))
    })
}

fn chat_service_messages_url(chat_id: &str, cursor: Option<&str>) -> Result<Url, AppError> {
    if let Some(cursor) = cursor {
        return normalize_chat_service_messages_url(cursor, chat_id);
    }
    let mut url = Url::parse(CHAT_SERVICE_ROOT)
        .map_err(|_| AppError::new("teams_chat_url", "O endereço do Teams é inválido."))?;
    url.path_segments_mut()
        .map_err(|_| AppError::new("teams_chat_url", "O endereço do Teams é inválido."))?
        .push(chat_id)
        .push("messages");
    url.query_pairs_mut()
        .append_pair("pageSize", &CHAT_PAGE_SIZE.to_string());
    Ok(url)
}

fn normalize_chat_service_messages_url(value: &str, chat_id: &str) -> Result<Url, AppError> {
    let mut expected = Url::parse(CHAT_SERVICE_ROOT)
        .map_err(|_| AppError::new("teams_chat_url", "O endereço do Teams é inválido."))?;
    expected
        .path_segments_mut()
        .map_err(|_| AppError::new("teams_chat_url", "O endereço do Teams é inválido."))?
        .push(chat_id)
        .push("messages");
    let parsed = Url::parse(value)
        .or_else(|_| expected.join(value.trim()))
        .map_err(|_| {
            AppError::new(
                "teams_message_cursor",
                "O cursor do histórico de mensagens do Teams é inválido.",
            )
        })?;
    let same_messages_route = parsed.path().eq_ignore_ascii_case(expected.path());
    if parsed.scheme() != "https"
        || parsed.host_str() != Some("teams.cloud.microsoft")
        || parsed.port().is_some()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || !same_messages_route
    {
        return Err(AppError::new(
            "teams_message_cursor",
            "O cursor não pertence ao histórico desta conversa do Teams.",
        ));
    }
    Ok(parsed)
}

fn chat_service_millis(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str()?.parse::<i64>().ok())
}

fn chat_service_message(
    chat_id: &str,
    current_user_id: &str,
    message: &Value,
    event_names: &HashMap<String, String>,
) -> Option<Message> {
    let id = message.get("id").and_then(|value| match value {
        Value::String(id) => Some(id.clone()),
        Value::Number(id) => Some(id.to_string()),
        _ => None,
    })?;
    let sender_id = message.get("from").and_then(chat_service_sender_id);
    let sender_name = chat_service_sender_name(message)
        .unwrap_or("Microsoft Teams")
        .to_owned();
    let message_type = message
        .get("messagetype")
        .or_else(|| message.get("messageType"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    // Keep the meeting/chat activities that the checked-in Rusty adapter knows
    // how to normalize. Unknown thread activity remains ignored instead of
    // manufacturing a generic event row.
    let supported_thread_activity = matches!(
        message_type,
        "ThreadActivity/AddMember"
            | "ThreadActivity/DeleteMember"
            | "ThreadActivity/MemberLeft"
            | "ThreadActivity/TopicUpdate"
            | "ThreadActivity/MemberJoined"
    );
    if message_type.starts_with("ThreadActivity/") && !supported_thread_activity {
        return None;
    }
    let created_at = chat_service_message_time(message)?;
    if chatsvc::graph_events::is_event(message_type) {
        let meeting_activity = chat_service_meeting_activity(chat_id, message);
        let raw_event = message
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let event_detail = if meeting_activity.is_some() {
            None
        } else {
            chatsvc::graph_events::event_detail(
                message_type,
                raw_event,
                chat_id,
                sender_id.as_deref(),
            )
        };
        let body = meeting_activity.as_ref().map_or_else(
            || chat_service_event_text(message_type, message, chat_id, event_names),
            |activity| chat_service_meeting_activity_text(activity, event_names),
        );
        let initiator_id = meeting_activity
            .as_ref()
            .and_then(|activity| activity.initiator_id.as_deref())
            .or_else(|| {
                event_detail
                    .as_ref()
                    .and_then(|detail| detail.pointer("/initiator/user/id"))
                    .and_then(Value::as_str)
            });
        let event_sender_name = initiator_id
            .and_then(|id| chat_service_event_name(event_names, id))
            .cloned()
            .unwrap_or_default();
        let event_sender_id = initiator_id.map(str::to_owned);
        let (event_kind, mut event_detail) = if let Some(activity) = &meeting_activity {
            match &activity.kind {
                chatsvc::ThreadActivityKind::MembersJoined { member_ids } => (
                    "invited",
                    Some(json!({
                        "initiator": activity.initiator_id,
                        "members": member_ids,
                    })),
                ),
                chatsvc::ThreadActivityKind::TopicUpdated { topic } => (
                    "meetingNamed",
                    Some(json!({
                        "initiator": activity.initiator_id,
                        "topic": topic,
                    })),
                ),
            }
        } else {
            let kind = match message_type {
                "Event/Call" => "call",
                "RichText/Media_CallRecording" => "recording",
                "RichText/Media_CallTranscript" => "transcript",
                "ThreadActivity/AddMember" => "membersAdded",
                "ThreadActivity/DeleteMember" => "membersRemoved",
                "ThreadActivity/MemberLeft" => "memberLeft",
                "ThreadActivity/TopicUpdate" => "renamed",
                _ => "activity",
            };
            (kind, event_detail)
        };
        if let Some(detail) = event_detail.as_mut() {
            enrich_chat_service_event_detail(detail, event_names);
        }
        let meeting_event = if meeting_activity.is_some() {
            Some(json!({
                "kind": event_kind,
                "detail": event_detail,
            }))
        } else {
            event_detail.map(|detail| json!({"kind": event_kind, "detail": detail}))
        };
        return Some(Message {
            id,
            chat_id: chat_id.to_owned(),
            sender_id: event_sender_id,
            sender_name: event_sender_name,
            body,
            created_at,
            is_mine: sender_id
                .as_deref()
                .is_some_and(|sender| same_user(sender, current_user_id)),
            delivery_state: "system".to_owned(),
            is_important: false,
            is_urgent: false,
            reactions: Vec::new(),
            content: crate::domain::message_content::MessageContent {
                meeting_event,
                ..Default::default()
            },
            modified_at: None,
        });
    }
    let properties = &message["properties"];
    let deleted = properties
        .get("deletetime")
        .and_then(chat_service_millis)
        .is_some_and(|time| time > 0);
    let body_html = message
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let body = if deleted {
        DELETED_MESSAGE_LABEL.to_owned()
    } else if message_type == "Text" {
        body_html.to_owned()
    } else {
        plain_text(body_html)
    };
    let content = if deleted {
        Default::default()
    } else {
        let attachments = message
            .get("attachments")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mentions = message
            .get("mentions")
            .and_then(Value::as_array)
            .filter(|mentions| !mentions.is_empty())
            .cloned()
            .or_else(|| properties["mentions"].as_array().cloned())
            .or_else(|| serde_json::from_str(properties["mentions"].as_str()?).ok())
            .unwrap_or_default();
        if message_type == "Text" {
            parse_message_text(body_html.to_owned(), attachments, mentions)
        } else {
            parse_message_content(body_html, attachments, mentions)
        }
    };
    let reactions = chat_service_reactions(message, current_user_id);
    let modified_at = ["lasteditedtime", "lastEditTime", "lastmodifiedtime"]
        .iter()
        .find_map(|key| chat_service_timestamp(message.get(*key)));
    Some(Message {
        id,
        chat_id: chat_id.to_owned(),
        is_mine: sender_id
            .as_deref()
            .is_some_and(|sender| same_user(sender, current_user_id)),
        sender_id,
        sender_name,
        body,
        created_at,
        delivery_state: if deleted { "deleted" } else { "sent" }.to_owned(),
        is_important: false,
        is_urgent: false,
        reactions,
        content,
        modified_at,
    })
}

fn chat_service_event_text(
    message_type: &str,
    message: &Value,
    chat_id: &str,
    event_names: &HashMap<String, String>,
) -> String {
    let content = message
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let detail = chatsvc::graph_events::event_detail(message_type, content, chat_id, None);
    let payload_names = chat_service_event_names(content);
    let event_kind = detail
        .as_ref()
        .and_then(|value| value.get("@odata.type"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    // A system message's sender is not necessarily the person who initiated
    // the event. Attribute the action only from its explicit initiator field.
    let initiator_id = detail
        .as_ref()
        .and_then(|value| value.pointer("/initiator/user/id"))
        .and_then(Value::as_str);
    let members: Vec<(usize, &str)> = detail
        .as_ref()
        .and_then(|value| value.get("members"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(index, member)| {
            member
                .get("id")
                .and_then(Value::as_str)
                .map(|id| (index, id))
        })
        .filter(|(_, id)| {
            event_kind != "#microsoft.graph.membersAddedEventMessageDetail"
                || detail
                    .as_ref()
                    .and_then(|value| value.get("members"))
                    .and_then(Value::as_array)
                    .is_none_or(|items| items.len() <= 1)
                || initiator_id != Some(*id)
        })
        .collect();
    // friendlyname tags are optional and may be omitted for only some targets.
    // Use positional payload names only when every member has one; otherwise a
    // shortened list could attribute one person's name to someone else.
    let payload_names = (payload_names.len()
        == detail
            .as_ref()
            .and_then(|value| value.get("members"))
            .and_then(Value::as_array)
            .map_or(0, Vec::len))
    .then_some(payload_names)
    .unwrap_or_default();
    let names: Vec<String> = members
        .iter()
        .map(|(index, id)| {
            payload_names
                .get(*index)
                .cloned()
                .or_else(|| chat_service_event_name(event_names, id).cloned())
                .unwrap_or_else(|| "um participante".to_owned())
        })
        .collect();
    let actor = initiator_id
        .and_then(|id| chat_service_event_name(event_names, id))
        .map(String::as_str)
        .unwrap_or("Alguém");
    let first_name = names
        .first()
        .map(String::as_str)
        .unwrap_or("um participante");
    let targets = match names.as_slice() {
        [] => "participantes".to_owned(),
        [one] => one.clone(),
        [first, second] => format!("{first} e {second}"),
        [first, rest @ ..] => format!("{first} e mais {}", rest.len()),
    };
    match event_kind {
        "#microsoft.graph.membersAddedEventMessageDetail" => {
            let visible_from = detail
                .as_ref()
                .and_then(|value| value.get("visibleHistoryStartDateTime"))
                .and_then(Value::as_str);
            match visible_from
                .and_then(|visible_from| chat_service_shared_history_days(visible_from, message))
            {
                Some(Some(0)) => format!("{actor} adicionou {targets} ao chat."),
                Some(None) => format!(
                    "{actor} adicionou {targets} ao chat e compartilhou todo o histórico de chats."
                ),
                Some(Some(1)) => format!(
                    "{actor} adicionou {targets} ao chat e compartilhou o histórico do último dia."
                ),
                Some(Some(days)) => format!(
                    "{actor} adicionou {targets} ao chat e compartilhou o histórico dos últimos {days} dias."
                ),
                None => format!("{actor} adicionou {targets} ao chat."),
            }
        }
        "#microsoft.graph.membersDeletedEventMessageDetail" => {
            let initiator_left = names.len() == 1
                && initiator_id.is_some()
                && detail
                    .as_ref()
                    .and_then(|value| value.pointer("/members/0/id"))
                    .and_then(Value::as_str)
                    .is_some_and(|member_id| {
                        initiator_id.is_some_and(|id| id.eq_ignore_ascii_case(member_id))
                    });
            if initiator_left {
                format!("{actor} saiu do chat.")
            } else {
                format!("{actor} removeu {targets} do chat.")
            }
        }
        "#microsoft.graph.membersLeftEventMessageDetail" => format!("{first_name} saiu do chat."),
        "#microsoft.graph.chatRenamedEventMessageDetail" => {
            let topic = detail
                .as_ref()
                .and_then(|value| value.get("chatDisplayName"))
                .and_then(Value::as_str)
                .filter(|name| !name.is_empty());
            match topic {
                Some(topic) => format!("{actor} alterou o nome do grupo para {topic}."),
                None => format!("{actor} removeu o nome do grupo."),
            }
        }
        "#microsoft.graph.callStartedEventMessageDetail" => "Chamada iniciada.".to_owned(),
        "#microsoft.graph.callEndedEventMessageDetail" => "Chamada encerrada.".to_owned(),
        "#microsoft.graph.callRecordingEventMessageDetail" => {
            "Gravação da chamada atualizada.".to_owned()
        }
        "#microsoft.graph.callTranscriptEventMessageDetail" => {
            "Transcrição da chamada disponível.".to_owned()
        }
        _ if message_type == "ThreadActivity/MemberJoined" => {
            if actor == "Alguém" {
                "Um participante entrou na reunião.".to_owned()
            } else {
                format!("{actor} entrou na reunião.")
            }
        }
        _ if message_type.starts_with("ThreadActivity/") => {
            "A atividade do chat foi atualizada.".to_owned()
        }
        _ => "Evento do chat.".to_owned(),
    }
}

fn chat_service_shared_history_days(visible_from: &str, message: &Value) -> Option<Option<u32>> {
    let visible_from = DateTime::parse_from_rfc3339(visible_from).ok()?;
    if visible_from.year() <= 1 {
        return Some(None);
    }
    let created_at = [
        "originalarrivaltime",
        "originalArrivalTime",
        "composetime",
        "composeTime",
    ]
    .iter()
    .find_map(|field| chat_service_timestamp(message.get(*field)))
    .and_then(|created_at| DateTime::parse_from_rfc3339(&created_at).ok())?;
    let seconds = (created_at - visible_from).num_seconds();
    let days = (seconds + 43_200) / 86_400;
    Some(Some(u32::try_from(days.max(0)).unwrap_or(u32::MAX)))
}

fn chat_service_meeting_activity(
    chat_id: &str,
    message: &Value,
) -> Option<chatsvc::ThreadActivity> {
    if !chat_id.to_ascii_lowercase().starts_with("19:meeting_") {
        return None;
    }
    let message_type = message.get("messagetype").and_then(Value::as_str)?;
    if !matches!(
        message_type,
        "ThreadActivity/MemberJoined" | "ThreadActivity/TopicUpdate"
    ) {
        return None;
    }
    chatsvc::thread_activity::parse_thread_activities(&json!({ "messages": [message] }))
        .into_iter()
        .next()
}

fn chat_service_meeting_activity_text(
    activity: &chatsvc::ThreadActivity,
    event_names: &HashMap<String, String>,
) -> String {
    match &activity.kind {
        chatsvc::ThreadActivityKind::MembersJoined { member_ids } => {
            let names: Vec<String> = member_ids
                .iter()
                .map(|id| {
                    chat_service_event_name(event_names, id)
                        .cloned()
                        .unwrap_or_else(|| "um participante".to_owned())
                })
                .collect();
            let targets = match names.as_slice() {
                [] => "um participante".to_owned(),
                [one] => one.clone(),
                [first, second] => format!("{first} e {second}"),
                [first, rest @ ..] => format!("{first} e mais {}", rest.len()),
            };
            let verb = if names.len() == 1 {
                "foi convidado"
            } else {
                "foram convidados"
            };
            format!("{targets} {verb} para a reunião.")
        }
        chatsvc::ThreadActivityKind::TopicUpdated { topic } => {
            let actor = activity
                .initiator_id
                .as_deref()
                .and_then(|id| chat_service_event_name(event_names, id))
                .map(String::as_str)
                .unwrap_or("Alguém");
            format!("{actor} nomeou a reunião {topic}.")
        }
    }
}

fn chat_service_event_name<'a>(
    event_names: &'a HashMap<String, String>,
    user_id: &str,
) -> Option<&'a String> {
    let normalized_id = normalize_chat_service_user_id(user_id);
    event_names
        .get(&normalized_id)
        .or_else(|| event_names.get(user_id))
        .or_else(|| {
            event_names
                .iter()
                .find(|(id, _)| normalize_chat_service_user_id(id) == normalized_id)
                .map(|(_, name)| name)
        })
}

fn normalize_chat_service_user_id(user_id: &str) -> String {
    let id = user_id.trim().rsplit(':').next().unwrap_or(user_id.trim());
    uuid::Uuid::parse_str(id)
        .map(|uuid| uuid.to_string())
        .unwrap_or_else(|_| id.to_ascii_lowercase())
}

fn enrich_chat_service_event_detail(detail: &mut Value, names: &HashMap<String, String>) {
    let initiator_id = detail
        .pointer("/initiator/user/id")
        .or_else(|| detail.get("initiator"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    if let Some(id) = initiator_id
        && let Some(name) = chat_service_event_name(names, &id)
    {
        if let Some(initiator_user) = detail.pointer_mut("/initiator/user")
            && let Some(initiator_user) = initiator_user.as_object_mut()
            && initiator_user
                .get("displayName")
                .and_then(Value::as_str)
                .is_none_or(|display_name| display_name.trim().is_empty())
        {
            initiator_user.insert("displayName".to_owned(), json!(name));
        } else if detail.get("initiator").and_then(Value::as_str).is_some() {
            detail["initiator"] = json!({ "user": { "id": id, "displayName": name } });
        }
    }

    let Some(members) = detail.get_mut("members").and_then(Value::as_array_mut) else {
        return;
    };
    for member in members {
        let id = member
            .get("id")
            .and_then(Value::as_str)
            .or_else(|| member.as_str())
            .map(str::to_owned);
        let Some(id) = id else { continue };
        let Some(name) = chat_service_event_name(names, &id) else {
            continue;
        };
        if let Some(member) = member.as_object_mut() {
            if member
                .get("displayName")
                .and_then(Value::as_str)
                .is_none_or(|display_name| display_name.trim().is_empty())
            {
                member.insert("displayName".to_owned(), json!(name));
            }
        } else {
            *member = json!({ "id": id, "displayName": name });
        }
    }
}

fn chat_service_event_names(content: &str) -> Vec<String> {
    // Roster payloads sometimes include friendly names inside detailedtargetinfo;
    // do not expose MRIs when that optional display metadata is absent.
    let document = scraper::Html::parse_fragment(content);
    let Ok(selector) = scraper::Selector::parse("friendlyname") else {
        return Vec::new();
    };
    document
        .select(&selector)
        .map(|element| element.text().collect::<String>().trim().to_owned())
        .filter(|name| !name.is_empty() && !name.starts_with("orgid:"))
        .collect()
}

fn chat_service_reactions(message: &Value, current_user_id: &str) -> Vec<MessageReaction> {
    let emotions = chatsvc::parse_message_emotions(&json!({ "messages": [message] }));
    let Some(emotions) = emotions.first() else {
        return Vec::new();
    };
    let mut grouped = std::collections::BTreeMap::<String, Vec<ReactionPerson>>::new();
    for reaction in &emotions.reactions {
        let Some(glyph) = chatsvc::reaction_glyph_for_key(&reaction.key) else {
            continue;
        };
        let Some(id) = reaction.user_id.as_deref().filter(|id| !id.is_empty()) else {
            continue;
        };
        let people = grouped
            .entry(reaction_unicode(&glyph).to_string())
            .or_default();
        if !people.iter().any(|person| same_user(&person.id, id)) {
            people.push(ReactionPerson {
                id: id.to_string(),
                display_name: None,
                reacted_at: reaction
                    .time_ms
                    .and_then(chrono::DateTime::<Utc>::from_timestamp_millis)
                    .map(|time| time.to_rfc3339_opts(SecondsFormat::Millis, true)),
            });
        }
    }
    grouped
        .into_iter()
        .map(|(reaction_type, people)| MessageReaction {
            reaction_type,
            count: people.len().min(u32::MAX as usize) as u32,
            is_mine: people
                .iter()
                .any(|person| same_user(&person.id, current_user_id)),
            custom_content_id: None,
            display_name: None,
            people,
        })
        .collect()
}
