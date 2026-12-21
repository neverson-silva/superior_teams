use super::*;
use crate::startup_trace::TraceHttpRequest as _;

pub(super) struct ChatServiceMutationResponse {
    pub(super) body: Value,
    pub(super) location: Option<String>,
}

impl StartupData {
    pub(super) async fn post_chat_service_json(
        &self,
        url: &str,
        payload: Value,
        action: &str,
    ) -> Result<Value, AppError> {
        self.send_chat_service_json(reqwest::Method::POST, url, Some(payload), action)
            .await
            .map(|response| response.body)
    }

    pub(super) async fn send_chat_service_json(
        &self,
        method: reqwest::Method,
        url: &str,
        payload: Option<Value>,
        action: &str,
    ) -> Result<ChatServiceMutationResponse, AppError> {
        let mut next_refresh_claims: Option<Option<String>> = None;
        let mut refreshed = false;
        let mut throttles = 0;
        let origin = super::transport::transport_origin(self.auth.account_kind());
        let response = loop {
            let (force_refresh, claims) = match next_refresh_claims.take() {
                Some(claims) => (true, claims),
                None => (false, None),
            };
            let credential = super::transport::acquire_transport_credential(
                &self.auth,
                &self.authz_cache,
                CHAT_SERVICE_RESOURCE,
                CHAT_SERVICE_SCOPE,
                force_refresh,
                claims.as_deref(),
            )
            .await
            .map_err(auth_app_error)?;
            let mut request = credential
                .apply_to_chat_request(self.http.request(method.clone(), url))
                .header("Origin", origin)
                .header("Accept", "application/json");
            if let Some(payload) = payload.as_ref() {
                request = request.json(payload);
            }
            let response = request.send_traced().await.map_err(|_| {
                AppError::new("connection_lost", "Não foi possível conectar ao Teams.")
            })?;
            let claims = crate::auth::parse_www_authenticate_claims(response.headers());
            if !refreshed
                && (response.status().as_u16() == 401
                    || (response.status().as_u16() == 403 && claims.is_some()))
            {
                refreshed = true;
                next_refresh_claims = Some(claims);
                continue;
            }
            if response.status().as_u16() == 429 && throttles < CHAT_SERVICE_MAX_THROTTLE_RETRIES {
                let retry_after = response
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|value| value.to_str().ok())
                    .map(str::to_owned);
                throttles += 1;
                tokio::time::sleep(chat_service_retry_delay(retry_after.as_deref())).await;
                continue;
            }
            break response;
        };
        let status = response.status();
        let location = response
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let body = response.json::<Value>().await.unwrap_or(Value::Null);
        if !status.is_success() {
            self.auth.note_unrecovered_auth_status(status);
            return Err(AppError::new(
                if status.as_u16() == 401 {
                    "auth_required"
                } else {
                    "teams_chat_request"
                },
                format!("Não foi possível {action}: HTTP {}.", status.as_u16()),
            ));
        }
        if body
            .pointer("/error/code")
            .or_else(|| body.get("errorCode"))
            .and_then(Value::as_str)
            .is_some_and(|code| {
                matches!(
                    code.to_ascii_lowercase().as_str(),
                    "network_blocked" | "networkblock" | "access_blocked"
                )
            })
        {
            return Err(AppError::new(
                "teams_network_blocked",
                "A política de rede do Teams bloqueou esta operação.",
            ));
        }
        if let Some(error) = body.get("error") {
            if !error.is_null() {
                return Err(AppError::new(
                    "teams_chat_request",
                    format!("O Teams não conseguiu {action}."),
                ));
            }
        }
        Ok(ChatServiceMutationResponse { body, location })
    }
}
