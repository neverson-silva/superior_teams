use super::*;
use crate::startup_trace::TraceHttpRequest as _;
use futures_util::{SinkExt, StreamExt};

const CSA_RESOURCE: &str = "https://chatsvcagg.teams.microsoft.com";
const CSA_SCOPE: &str = "user_impersonation";
const ASSISTANT_RESOURCE: &str = "https://substrate.office.com/sydney";
const ASSISTANT_SCOPE: &str = "sydney.readwrite";
const ASSISTANT_CLIENT_ID: &str = "c0ab8ce9-e9a0-42e7-b064-33d422df41f1";
const ASSISTANT_REDIRECT_URI: &str = "brk-multihub://m365copilotapp.svc.cloud.microsoft";
const ASSISTANT_BROKER_REDIRECT_URI: &str = "https://teams.cloud.microsoft/v2/authv2";
const ASSISTANT_TIMEOUT: Duration = Duration::from_secs(55);

pub(crate) struct TranslatedMessageContent {
    pub(crate) message_id: String,
    pub(crate) content_json: String,
}

impl StartupData {
    /// Read the native Teams pinbar using the same CSA audience and discovered
    /// region as the other conversation features. Graph remains a fallback.
    pub(super) async fn chat_pinbar_message_ids(
        &self,
        chat_id: &str,
    ) -> Result<Vec<String>, AppError> {
        let region = self
            .authz_cache
            .get(&self.auth)
            .await
            .map_err(|detail| AppError::new("chat_pins_region", detail))?
            .mt_region;
        if region.is_empty()
            || region.len() > 24
            || !region
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        {
            return Err(AppError::new(
                "chat_pins_region",
                "A região do serviço de mensagens fixadas é inválida.",
            ));
        }
        let url = format!(
            "https://teams.cloud.microsoft/api/csa/{region}/api/v1/chats/{}/pinbar",
            catalog_mapping::urlencoding_segment(chat_id)
        );
        let token = self
            .auth
            .access_token(CSA_RESOURCE, CSA_SCOPE)
            .await
            .map_err(auth_app_error)?;
        let send = |token: String| {
            self.http
                .get(&url)
                .bearer_auth(token)
                .header("Origin", "https://teams.cloud.microsoft")
                .header("Accept", "application/json")
                .send_traced()
        };
        let mut response = send(token).await.map_err(|_| {
            AppError::new(
                "connection_lost",
                "Não foi possível carregar as mensagens fixadas.",
            )
        })?;
        if let Some(token) = self
            .auth
            .retry_token_for_http_challenge(
                response.status(),
                response.headers(),
                CSA_RESOURCE,
                CSA_SCOPE,
            )
            .await
            .map_err(auth_app_error)?
        {
            response = send(token).await.map_err(|_| {
                AppError::new(
                    "connection_lost",
                    "Não foi possível carregar as mensagens fixadas.",
                )
            })?;
        }
        let status = response.status();
        if !status.is_success() {
            self.auth.note_unrecovered_auth_status(status);
            return Err(AppError::new(
                if status == reqwest::StatusCode::UNAUTHORIZED {
                    "auth_required"
                } else {
                    "chat_pins_unavailable"
                },
                format!("Teams pinbar respondeu HTTP {}.", status.as_u16()),
            ));
        }
        let body: Value = response.json().await.map_err(|_| {
            AppError::new(
                "chat_pins_response",
                "Resposta de mensagens fixadas inválida.",
            )
        })?;
        let children = body
            .get("children")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                AppError::new(
                    "chat_pins_response",
                    "Resposta de mensagens fixadas inválida.",
                )
            })?;
        let mut pending = children
            .iter()
            .take(64)
            .map(|child| (child, 0))
            .collect::<Vec<_>>();
        let mut pins = Vec::new();
        let mut inspected = 0;
        while let Some((item, depth)) = pending.pop() {
            if inspected >= 256 {
                break;
            }
            inspected += 1;
            match item.get("type").and_then(Value::as_str) {
                Some("folder") if depth < 4 => {
                    pending.extend(
                        item.get("children")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .take(64)
                            .map(|child| (child, depth + 1)),
                    );
                }
                Some("pinmsg") if pins.len() < 64 => {
                    if let Some(id) = item
                        .get("pinBarItemId")
                        .or_else(|| item.pointer("/pinnedMessageProperties/messageId"))
                        .and_then(Value::as_str)
                        .filter(|id| !id.is_empty() && id.len() <= 512)
                    {
                        let timestamp = item
                            .pointer("/pinnedMessageProperties/pinnedDateTime")
                            .and_then(|value| {
                                value.as_i64().or_else(|| value.as_str()?.parse().ok())
                            })
                            .unwrap_or_default();
                        pins.push((timestamp, id.to_owned()));
                    }
                }
                _ => {}
            }
        }
        pins.sort_by_key(|pin| std::cmp::Reverse(pin.0));
        let mut ids = Vec::new();
        for (_, id) in pins {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        Ok(ids)
    }

    /// Requests one user initiated translation and converts the returned HTML
    /// into the same safe, persisted representation used for ordinary chat.
    pub(crate) async fn translate_message_for_display(
        &self,
        chat_id: &str,
        message_id: &str,
        version: Option<&str>,
        target_language: &str,
    ) -> Result<TranslatedMessageContent, AppError> {
        if !valid_chat_feature_id(chat_id) || !valid_chat_feature_id(message_id) {
            return Err(AppError::new(
                "message_translation_invalid",
                "A conversa ou mensagem não é válida para tradução.",
            ));
        }
        let language = target_language.trim().to_ascii_lowercase();
        if !(2..=16).contains(&language.len())
            || !language
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte == b'-')
        {
            return Err(AppError::new(
                "message_translation_language",
                "O idioma de destino da tradução é inválido.",
            ));
        }

        let region = self
            .authz_cache
            .get(&self.auth)
            .await
            .map_err(|_| {
                AppError::new(
                    "message_translation_region",
                    "Não foi possível descobrir a região do serviço de tradução.",
                )
            })?
            .mt_region;
        if region.is_empty()
            || region.len() > 24
            || !region
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        {
            return Err(AppError::new(
                "message_translation_region",
                "A região do serviço de tradução é inválida.",
            ));
        }
        let url = format!(
            "https://teams.cloud.microsoft/api/csa/{region}/api/v1/chats/{}/messages/languages/{}",
            catalog_mapping::urlencoding_segment(chat_id),
            catalog_mapping::urlencoding_segment(&language),
        );
        let mut entry = json!({"id": message_id});
        if let Some(version) = version.filter(|version| !version.trim().is_empty()) {
            if version.len() > 128 || version.chars().any(char::is_control) {
                return Err(AppError::new(
                    "message_translation_version",
                    "A versão da mensagem é inválida.",
                ));
            }
            entry["version"] = Value::String(version.to_owned());
        }
        let body = Value::Array(vec![entry]);
        let mut refreshed = false;
        let mut next_claims: Option<Option<String>> = None;
        let response = loop {
            let token = if let Some(claims) = next_claims.take() {
                self.auth
                    .refresh_access_token_with_claims(CSA_RESOURCE, CSA_SCOPE, claims.as_deref())
                    .await
            } else {
                self.auth.access_token(CSA_RESOURCE, CSA_SCOPE).await
            }
            .map_err(auth_app_error)?;
            let request = self
                .http
                .post(&url)
                .bearer_auth(token)
                .header("Accept", "application/json")
                .header("Content-Type", "application/json")
                .header("x-ms-use-acs-translation", "true")
                .header("x-ms-on-demand-translation", "true")
                .header("x-ms-request-id", uuid::Uuid::new_v4().to_string())
                .json(&body);
            let response = request.send_traced().await.map_err(|_| {
                AppError::new(
                    "connection_lost",
                    "Não foi possível conectar ao tradutor do Teams.",
                )
            })?;
            let claims = crate::auth::parse_www_authenticate_claims(response.headers());
            if !refreshed
                && (response.status() == reqwest::StatusCode::UNAUTHORIZED
                    || (response.status() == reqwest::StatusCode::FORBIDDEN && claims.is_some()))
            {
                refreshed = true;
                next_claims = Some(claims);
                continue;
            }
            break response;
        };
        let status = response.status();
        let result = response.json::<Value>().await.unwrap_or(Value::Null);
        if !status.is_success() {
            self.auth.note_unrecovered_auth_status(status);
            return Err(AppError::new(
                if status == reqwest::StatusCode::UNAUTHORIZED {
                    "auth_required"
                } else {
                    "message_translation_failed"
                },
                format!(
                    "O Teams não conseguiu traduzir esta mensagem (HTTP {}).",
                    status.as_u16()
                ),
            ));
        }
        let translation = result
            .as_array()
            .into_iter()
            .flatten()
            .find(|row| row.get("id").and_then(Value::as_str) == Some(message_id))
            .ok_or_else(|| {
                AppError::new(
                    "message_translation_empty",
                    "O Teams não retornou a tradução.",
                )
            })?;
        if translation.get("resultCode").and_then(Value::as_str) != Some("Success") {
            return Err(AppError::new(
                "message_translation_failed",
                "O Teams não encontrou uma tradução para esta mensagem.",
            ));
        }
        let html = translation
            .get("translatedContent")
            .and_then(Value::as_str)
            .filter(|content| !content.trim().is_empty())
            .ok_or_else(|| {
                AppError::new(
                    "message_translation_empty",
                    "A tradução retornada está vazia.",
                )
            })?;
        let content = parse_message_content(html, Vec::new(), Vec::new());
        Ok(TranslatedMessageContent {
            message_id: message_id.to_owned(),
            content_json: serde_json::to_string(&content).unwrap_or_else(|_| "{}".into()),
        })
    }

    /// Sends a chat scoped question through the Microsoft 365 assistant
    /// service. The chat identifier is attached as service context; message
    /// history stays local to the Teams service and is not copied into prompts.
    pub async fn request_chat_assistant_answer(
        &self,
        user_id: &str,
        chat_id: &str,
        prompt: &str,
        locale: &str,
        utc_offset_hours: i32,
    ) -> Result<String, AppError> {
        if !valid_chat_feature_id(user_id)
            || !valid_chat_feature_id(chat_id)
            || prompt.trim().is_empty()
            || prompt.chars().count() > 4000
        {
            return Err(AppError::new(
                "chat_assistant_input_invalid",
                "A pergunta para o assistente está vazia ou excede o limite permitido.",
            ));
        }
        let token = self
            .auth
            .embedded_app_access_token(
                ASSISTANT_RESOURCE,
                ASSISTANT_SCOPE,
                ASSISTANT_CLIENT_ID,
                ASSISTANT_REDIRECT_URI,
                ASSISTANT_BROKER_REDIRECT_URI,
            )
            .await
            .map_err(auth_app_error)?;
        let claims = jwt_payload(&token).ok_or_else(|| {
            AppError::new(
                "chat_assistant_auth",
                "Não foi possível verificar a sessão do assistente.",
            )
        })?;
        let tenant_id = claims
            .get("tid")
            .and_then(Value::as_str)
            .filter(|value| valid_chat_feature_id(value))
            .ok_or_else(|| {
                AppError::new(
                    "chat_assistant_auth",
                    "A sessão não informou o tenant Microsoft.",
                )
            })?;
        let request_id = uuid::Uuid::new_v4().simple().to_string();
        let session_id = uuid::Uuid::new_v4().to_string();
        let mut endpoint =
            Url::parse("wss://substrate.office.com/m365Copilot/Chathub/").map_err(|_| {
                AppError::new(
                    "chat_assistant_endpoint",
                    "O endereço do assistente é inválido.",
                )
            })?;
        endpoint
            .path_segments_mut()
            .map_err(|_| {
                AppError::new(
                    "chat_assistant_endpoint",
                    "O endereço do assistente é inválido.",
                )
            })?
            .push(&format!("{user_id}@{tenant_id}"));
        endpoint
            .query_pairs_mut()
            .append_pair("chatsessionid", &request_id)
            .append_pair("XRoutingParameterSessionKey", user_id)
            .append_pair("clientrequestid", &request_id)
            .append_pair("X-SessionId", &session_id)
            .append_pair("ConversationId", &uuid::Uuid::new_v4().to_string())
            .append_pair("source", "officeweb")
            .append_pair("product", "Office")
            .append_pair("agentHost", "Bizchat.FullScreen")
            .append_pair("licenseType", "Premium")
            .append_pair("isEdu", "false")
            .append_pair("agent", "work")
            .append_pair("scenario", "officeweb")
            .append_pair("access_token", &token);

        let invocation = json!({
            "type": 4,
            "invocationId": "0",
            "target": "chat",
            "arguments": [{
                "source": "teamshub",
                "clientCorrelationId": request_id,
                "sessionId": session_id,
                "optionsSets": ["enterprise_flux_work", "rich_responses"],
                "streamingMode": "ConciseWithPadding",
                "allowedMessageTypes": ["Chat", "Disengaged", "Progress", "EndOfRequest"],
                "requestId": request_id,
                "traceId": request_id,
                "isStartOfSession": true,
                "clientInfo": {
                    "clientPlatform": "web",
                    "clientAppName": "Teams",
                    "clientEntrypoint": "ChatPanel",
                    "clientSessionId": session_id,
                    "ProductCategory": "Chat",
                    "clientAppType": "Web",
                    "productEntryPoint": "ChatPanel"
                },
                "message": {
                    "author": "user",
                    "inputMethod": "Keyboard",
                    "text": prompt.trim(),
                    "requestId": request_id,
                    "locale": locale,
                    "locationInfo": {"timeZoneOffset": utc_offset_hours},
                    "messageType": "Chat",
                    "experienceType": "Default",
                    "messageAnnotations": [{
                        "id": chat_id,
                        "text": chat_id,
                        "messageAnnotationAppContext": "Teams",
                        "messageAnnotationSource": "ClientAnnotated",
                        "messageAnnotationMetadata": {"@type": "Chat", "annotationType": "Chat"},
                        "messageAnnotationType": "Chat"
                    }]
                }
            }]
        });
        let answer = tokio::time::timeout(ASSISTANT_TIMEOUT, async {
            let (mut socket, _) = tokio_tungstenite::connect_async(endpoint.as_str())
                .await
                .map_err(|_| {
                    AppError::new(
                        "chat_assistant_unavailable",
                        "Não foi possível conectar ao assistente Microsoft.",
                    )
                })?;
            socket
                .send(tokio_tungstenite::tungstenite::Message::Text(
                    "{\"protocol\":\"json\",\"version\":1}\u{001e}".into(),
                ))
                .await
                .map_err(|_| {
                    AppError::new(
                        "chat_assistant_unavailable",
                        "A conexão com o assistente foi encerrada.",
                    )
                })?;
            let _ = socket.next().await;
            socket
                .send(tokio_tungstenite::tungstenite::Message::Text(
                    format!("{}\u{001e}", invocation).into(),
                ))
                .await
                .map_err(|_| {
                    AppError::new(
                        "chat_assistant_unavailable",
                        "Não foi possível enviar a pergunta ao assistente.",
                    )
                })?;
            while let Some(frame) = socket.next().await {
                let frame = frame.map_err(|_| {
                    AppError::new(
                        "chat_assistant_unavailable",
                        "A resposta do assistente foi interrompida.",
                    )
                })?;
                let text = match frame {
                    tokio_tungstenite::tungstenite::Message::Text(text) => text.to_string(),
                    tokio_tungstenite::tungstenite::Message::Binary(bytes) => {
                        String::from_utf8_lossy(&bytes).into_owned()
                    }
                    tokio_tungstenite::tungstenite::Message::Close(_) => break,
                    _ => continue,
                };
                for chunk in text
                    .split('\u{001e}')
                    .filter(|chunk| !chunk.trim().is_empty())
                {
                    let Ok(message) = serde_json::from_str::<Value>(chunk) else {
                        continue;
                    };
                    if message.get("type").and_then(Value::as_u64) != Some(2) {
                        continue;
                    }
                    let messages = message
                        .pointer("/item/messages")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten();
                    let response = messages
                        .filter(|item| item.get("author").and_then(Value::as_str) == Some("bot"))
                        .filter(|item| item.get("messageType").is_none_or(|kind| kind == "Chat"))
                        .filter_map(|item| item.get("text").and_then(Value::as_str))
                        .last()
                        .map(clean_assistant_markup)
                        .filter(|text| !text.is_empty());
                    return response.ok_or_else(|| {
                        AppError::new(
                            "chat_assistant_empty",
                            "O assistente não retornou uma resposta.",
                        )
                    });
                }
            }
            Err(AppError::new(
                "chat_assistant_empty",
                "O assistente encerrou sem retornar uma resposta.",
            ))
        })
        .await
        .map_err(|_| {
            AppError::new(
                "chat_assistant_timeout",
                "O assistente demorou demais para responder.",
            )
        })??;
        Ok(answer)
    }
}

fn valid_chat_feature_id(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 512 && !value.chars().any(char::is_control)
}

fn jwt_payload(token: &str) -> Option<Value> {
    let payload = token.split('.').nth(1)?;
    let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(payload))
        .ok()?;
    serde_json::from_slice(&payload).ok()
}

fn clean_assistant_markup(answer: &str) -> String {
    let mut output = String::with_capacity(answer.len());
    let mut in_citation = false;
    for character in answer.chars() {
        match character {
            '\u{e200}' => in_citation = true,
            '\u{e201}' => in_citation = false,
            _ if !in_citation => output.push(character),
            _ => {}
        }
    }
    output
        .replace("<Person>", "")
        .replace("</Person>", "")
        .replace("<TeamsMessage>", "")
        .replace("</TeamsMessage>", "")
        .replace("<File>", "")
        .replace("</File>", "")
        .replace("<Event>", "")
        .replace("</Event>", "")
        .replace("<Email>", "")
        .replace("</Email>", "")
        .replace("<Chat>", "")
        .replace("</Chat>", "")
        .trim()
        .to_owned()
}
