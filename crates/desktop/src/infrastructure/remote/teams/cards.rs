use super::*;
use crate::startup_trace::TraceHttpRequest as _;

const CARD_INVOKE_FALLBACK_REGION: &str = "de";
const MAX_CARD_RESPONSE_BYTES: usize = 256 * 1024;

impl StartupData {
    pub(super) async fn invoke_card_action(
        &self,
        chat_id: &str,
        message_id: &str,
        bot_id: &str,
        name: Option<&str>,
        value: Value,
        display_name: &str,
    ) -> Result<Value, AppError> {
        let bot_id = normalize_card_bot_id(bot_id).ok_or_else(|| {
            AppError::new(
                "card_action_unavailable",
                "O aplicativo deste cartão é inválido.",
            )
        })?;
        let region = self
            .authz_cache
            .get(&self.auth)
            .await
            .map_err(|_| {
                AppError::new(
                    "card_service_unavailable",
                    "Não foi possível localizar o serviço de cartões.",
                )
            })?
            .mt_region;
        let app_id = self.card_app_id(chat_id, &region, &bot_id).await?;
        let user_token = self
            .auth
            .access_token(TEAMS_SPACES_RESOURCE, TEAMS_SPACES_SCOPE)
            .await
            .map_err(auth_app_error)?;
        let mut payload = json!({
            "appId": app_id,
            "messageType": "RichText/Media_Card",
            "value": value,
            "imdisplayname": display_name,
            "userAadToken": user_token,
            "serverMessageId": message_id,
            "conversation": {"id": chat_id},
        });
        if let Some(name) = name {
            payload["name"] = Value::String(name.to_owned());
        }
        let url = card_invoke_url(&region, &bot_id)?;
        match self.post_card_action(&url, payload.clone()).await {
            Ok(response) => Ok(response),
            Err(error)
                if error.code == "card_action_not_found"
                    && region != CARD_INVOKE_FALLBACK_REGION =>
            {
                let fallback = card_invoke_url(CARD_INVOKE_FALLBACK_REGION, &bot_id)?;
                self.post_card_action(&fallback, payload).await
            }
            Err(error) => Err(error),
        }
    }

    async fn card_app_id(
        &self,
        chat_id: &str,
        region: &str,
        bot_id: &str,
    ) -> Result<String, AppError> {
        if chat_id.trim().is_empty()
            || chat_id.len() > 512
            || chat_id.chars().any(char::is_control)
            || !valid_card_region(region)
        {
            return Err(AppError::new(
                "invalid_card_action",
                "A conversa ou a região do cartão é inválida.",
            ));
        }
        let mut url = Url::parse(&format!(
            "https://teams.cloud.microsoft/api/mt/{region}/beta/chats"
        ))
        .map_err(|_| {
            AppError::new(
                "card_service_unavailable",
                "O endereço do serviço de cartões é inválido.",
            )
        })?;
        url.path_segments_mut()
            .map_err(|_| {
                AppError::new(
                    "card_service_unavailable",
                    "O endereço do serviço de cartões é inválido.",
                )
            })?
            .push(chat_id)
            .push("apps")
            .push("chatentitlements");
        let mut token = self
            .auth
            .access_token(TEAMS_SPACES_RESOURCE, TEAMS_SPACES_SCOPE)
            .await
            .map_err(auth_app_error)?;
        let response = self
            .http
            .get(url.clone())
            .bearer_auth(&token)
            .header("Origin", CHAT_SERVICE_ORIGIN)
            .header("Accept", "application/json")
            .send_traced()
            .await
            .map_err(|_| {
                AppError::new(
                    "connection_lost",
                    "Não foi possível carregar os aplicativos desta conversa.",
                )
            })?;
        let response = if response.status().as_u16() == 401 {
            token = self
                .auth
                .refresh_access_token(TEAMS_SPACES_RESOURCE, TEAMS_SPACES_SCOPE)
                .await
                .map_err(auth_app_error)?;
            self.http
                .get(url)
                .bearer_auth(token)
                .header("Origin", CHAT_SERVICE_ORIGIN)
                .header("Accept", "application/json")
                .send_traced()
                .await
                .map_err(|_| {
                    AppError::new(
                        "connection_lost",
                        "Não foi possível carregar os aplicativos desta conversa.",
                    )
                })?
        } else {
            response
        };
        let status = response.status();
        let body = response.json::<Value>().await.unwrap_or(Value::Null);
        if !status.is_success() {
            self.auth.note_unrecovered_auth_status(status);
            return Err(AppError::new(
                if status.as_u16() == 401 {
                    "auth_required"
                } else {
                    "card_apps_unavailable"
                },
                format!(
                    "Não foi possível verificar o aplicativo do cartão: HTTP {}.",
                    status.as_u16()
                ),
            ));
        }
        let definitions = body
            .pointer("/value/definitions")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                AppError::new(
                    "card_apps_unavailable",
                    "O Teams não informou os aplicativos desta conversa.",
                )
            })?;
        let matching = definitions
            .iter()
            .filter_map(|definition| {
                let app_id = definition.get("id")?.as_str()?.trim();
                let bots = definition.get("bots").and_then(Value::as_array)?;
                let matches_bot = bots.iter().any(|bot| {
                    bot.get("id")
                        .and_then(Value::as_str)
                        .and_then(normalize_card_bot_id)
                        .is_some_and(|id| id.eq_ignore_ascii_case(bot_id))
                });
                (matches_bot
                    && !app_id.is_empty()
                    && app_id.len() <= 256
                    && !app_id.chars().any(char::is_control))
                .then(|| app_id.to_owned())
            })
            .collect::<Vec<_>>();
        match matching.as_slice() {
            [app_id] => Ok(app_id.clone()),
            [] => Err(AppError::new(
                "card_app_not_found",
                "O aplicativo que enviou este cartão não está instalado na conversa.",
            )),
            _ => Err(AppError::new(
                "card_app_ambiguous",
                "Não foi possível identificar o aplicativo que enviou este cartão.",
            )),
        }
    }

    async fn post_card_action(&self, url: &str, mut payload: Value) -> Result<Value, AppError> {
        let mut chat_token = self
            .auth
            .access_token(CHAT_SERVICE_RESOURCE, CHAT_SERVICE_SCOPE)
            .await
            .map_err(auth_app_error)?;
        let mut refreshed = false;
        let response = loop {
            let response = self
                .http
                .post(url)
                .bearer_auth(&chat_token)
                .header("Origin", CHAT_SERVICE_ORIGIN)
                .header("Accept", "application/json")
                .header("x-ms-migration", "True")
                .header("behavioroverride", "redirectAs404")
                .json(&payload)
                .send_traced()
                .await
                .map_err(|_| {
                    AppError::new(
                        "connection_lost",
                        "Não foi possível enviar a ação do cartão.",
                    )
                })?;
            let claims = crate::auth::parse_www_authenticate_claims(response.headers());
            if !refreshed
                && (response.status().as_u16() == 401
                    || (response.status().as_u16() == 403 && claims.is_some()))
            {
                refreshed = true;
                chat_token = self
                    .auth
                    .refresh_access_token_with_claims(
                        CHAT_SERVICE_RESOURCE,
                        CHAT_SERVICE_SCOPE,
                        claims.as_deref(),
                    )
                    .await
                    .map_err(auth_app_error)?;
                let user_token = self
                    .auth
                    .refresh_access_token(TEAMS_SPACES_RESOURCE, TEAMS_SPACES_SCOPE)
                    .await
                    .map_err(auth_app_error)?;
                payload["userAadToken"] = Value::String(user_token);
                continue;
            }
            break response;
        };
        if response.status().as_u16() == 404 {
            return Err(AppError::new(
                "card_action_not_found",
                "O serviço regional do aplicativo não foi encontrado.",
            ));
        }
        let status = response.status();
        let body = response.json::<Value>().await.unwrap_or(Value::Null);
        if !status.is_success() {
            self.auth.note_unrecovered_auth_status(status);
            return Err(AppError::new(
                if status.as_u16() == 401 {
                    "auth_required"
                } else {
                    "card_action_failed"
                },
                format!(
                    "O aplicativo não concluiu a ação do cartão: HTTP {}.",
                    status.as_u16()
                ),
            ));
        }
        if serde_json::to_vec(&body).map_or(true, |body| body.len() > MAX_CARD_RESPONSE_BYTES) {
            return Err(AppError::new(
                "card_response_too_large",
                "A resposta do aplicativo excede o limite suportado.",
            ));
        }
        Ok(body)
    }
}

fn card_invoke_url(region: &str, bot_id: &str) -> Result<String, AppError> {
    if !valid_card_region(region) {
        return Err(AppError::new(
            "card_service_unavailable",
            "A região do serviço de cartões é inválida.",
        ));
    }
    let mut url = Url::parse(&format!(
        "https://teams.cloud.microsoft/api/chatsvc/{region}/v1/agents"
    ))
    .map_err(|_| {
        AppError::new(
            "card_service_unavailable",
            "O endereço do serviço de cartões é inválido.",
        )
    })?;
    url.path_segments_mut()
        .map_err(|_| {
            AppError::new(
                "card_service_unavailable",
                "O endereço do serviço de cartões é inválido.",
            )
        })?
        .push(bot_id)
        .push("invoke");
    Ok(url.into())
}

fn valid_card_region(region: &str) -> bool {
    !region.is_empty()
        && region.len() <= 24
        && region
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn normalize_card_bot_id(value: &str) -> Option<String> {
    let value = value.trim();
    let id = value.strip_prefix("28:").unwrap_or(value);
    if id.is_empty() || id.len() > 256 || id.chars().any(char::is_control) {
        return None;
    }
    Some(format!("28:{id}"))
}
