use super::*;

impl StartupData {
    pub(super) async fn post_chat_service_json(
        &self,
        url: &str,
        payload: Value,
        action: &str,
    ) -> Result<Value, AppError> {
        let mut refreshed = false;
        let mut throttles = 0;
        let response = loop {
            let token = if refreshed {
                self.auth
                    .refresh_access_token(CHAT_SERVICE_RESOURCE, CHAT_SERVICE_SCOPE)
                    .await
            } else {
                self.auth
                    .access_token(CHAT_SERVICE_RESOURCE, CHAT_SERVICE_SCOPE)
                    .await
            }
            .map_err(auth_app_error)?;
            let response = self
                .http
                .post(url)
                .bearer_auth(token)
                .header("Origin", CHAT_SERVICE_ORIGIN)
                .header("Accept", "application/json")
                .json(&payload)
                .send()
                .await
                .map_err(|_| {
                    AppError::new("connection_lost", "Não foi possível conectar ao Teams.")
                })?;
            if response.status().as_u16() == 401 && !refreshed {
                refreshed = true;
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
        let body = response.json::<Value>().await.unwrap_or(Value::Null);
        if !status.is_success() {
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
        Ok(body)
    }
}
