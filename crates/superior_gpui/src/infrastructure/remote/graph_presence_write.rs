//! Gravações de presença da conta atual.
//!
//! Contratos confirmados na versão Tauri
//! (`src-tauri/src/infrastructure/remote/graph/presence.rs`) e no serviço
//! `chatsvc::presence` usado por ela. Nenhuma chamada acontece na thread de UI:
//! este módulo é executado pelo runtime do backend.

use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::json;

use crate::auth::AuthService;

const GRAPH: &str = "https://graph.microsoft.com";
const PRESENCE_RESOURCE: &str = "https://presence.teams.microsoft.com";
const PRESENCE_SCOPE: &str = "user_impersonation";
const TEAMS_PRESENCE_BASE: &str = "https://presence.teams.microsoft.com/v1";
const CLIENT_VERSION: &str = "1415/26091712213";
const NEVER_EXPIRES: &str = "9999-12-31T23:59:59.999Z";

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

fn expiration(duration: &str) -> Option<chrono::Duration> {
    match duration {
        "oneHour" => Some(chrono::Duration::hours(1)),
        "fourHours" => Some(chrono::Duration::hours(4)),
        "oneDay" => Some(chrono::Duration::days(1)),
        _ => None,
    }
}

fn graph_expiration(duration: &str) -> &'static str {
    match duration {
        "fourHours" => "PT4H",
        "oneDay" => "P1D",
        _ => "PT1H",
    }
}

fn availability(availability: &str) -> Option<(&'static str, &'static str)> {
    match availability.trim().to_ascii_lowercase().as_str() {
        "available" => Some(("Available", "Available")),
        "busy" => Some(("Busy", "Busy")),
        "donotdisturb" => Some(("DoNotDisturb", "DoNotDisturb")),
        "berightback" => Some(("BeRightBack", "BeRightBack")),
        "away" => Some(("Away", "Away")),
        "offline" => Some(("Offline", "OffWork")),
        _ => None,
    }
}

async fn graph_token(auth: &AuthService, scope: &str) -> Result<String, String> {
    auth.access_token(GRAPH, scope)
        .await
        .map_err(|error| error.message)
}

fn is_forbidden(status: reqwest::StatusCode, body: &str) -> bool {
    status == reqwest::StatusCode::FORBIDDEN
        || body.contains("graph_forbidden")
        || body.contains("AADSTS")
}

/// Define a presença preferida. Tenta o Graph com `Presence.ReadWrite` e,
/// quando o tenant recusa esse escopo, usa o mesmo fallback do cliente Tauri:
/// `PUT /me/forceavailability/` no serviço de presença do Teams.
pub async fn set_presence(
    auth: &AuthService,
    user_id: &str,
    availability_value: &str,
    duration: &str,
) -> Result<(), String> {
    if uuid::Uuid::parse_str(user_id.trim()).is_err() {
        return Err("a sessão ainda não identificou a conta atual".into());
    }
    let Some((graph_availability, activity)) = availability(availability_value) else {
        return Err("status de presença desconhecido".into());
    };
    let token = graph_token(auth, "Presence.ReadWrite").await?;
    let response = client()
        .post(format!(
            "{GRAPH}/v1.0/users/{user_id}/presence/setUserPreferredPresence"
        ))
        .bearer_auth(token)
        .json(&json!({
            "availability": graph_availability,
            "activity": activity,
            "expirationDuration": graph_expiration(duration),
        }))
        .send()
        .await
        .map_err(|_| "o Microsoft Graph não confirmou a alteração do status".to_owned())?;
    let status = response.status();
    let body = response.text().await.unwrap_or_default();
    if status.is_success() {
        return Ok(());
    }
    if is_forbidden(status, &body) {
        return set_presence_via_teams(auth, graph_availability, duration).await;
    }
    Err("o Microsoft Graph não confirmou a alteração do status".into())
}

async fn set_presence_via_teams(
    auth: &AuthService,
    availability_value: &str,
    duration: &str,
) -> Result<(), String> {
    let token = auth
        .access_token(PRESENCE_RESOURCE, PRESENCE_SCOPE)
        .await
        .map_err(|error| error.message)?;
    let mut body = json!({ "availability": availability_value });
    if availability_value.eq_ignore_ascii_case("offline") {
        body["activity"] = json!("OffWork");
    }
    if let Some(delta) = expiration(duration) {
        body["desiredExpirationTime"] = json!(format_expiry(Some(Utc::now() + delta)));
    }
    let response = client()
        .put(format!("{TEAMS_PRESENCE_BASE}/me/forceavailability/"))
        .bearer_auth(token)
        .headers(teams_headers())
        .json(&body)
        .send()
        .await
        .map_err(|_| "o Teams não confirmou a alteração do status".to_owned())?;
    if response.status().is_success() {
        Ok(())
    } else {
        Err("o Teams não confirmou a alteração do status".into())
    }
}

/// Mensagem de status com validação idêntica à do cliente Tauri (280 pontos de
/// código, sem caracteres de controle exceto quebra de linha e tabulação).
pub async fn set_status_message(
    auth: &AuthService,
    user_id: &str,
    message: &str,
    duration: &str,
) -> Result<(), String> {
    if uuid::Uuid::parse_str(user_id.trim()).is_err() {
        return Err("a sessão ainda não identificou a conta atual".into());
    }
    let message = message.trim();
    let count = message.chars().count();
    if count == 0
        || count > 280
        || message
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return Err("escreva uma mensagem de status com até 280 caracteres".into());
    }
    let Some(delta) = expiration(duration) else {
        return Err("duração de mensagem desconhecida".into());
    };
    let expires_at = format_iso_utc(Utc::now() + delta);
    let token = graph_token(auth, "Presence.ReadWrite").await?;
    let response = client()
        .post(format!(
            "{GRAPH}/v1.0/users/{user_id}/presence/setStatusMessage"
        ))
        .bearer_auth(token)
        .json(&json!({
            "statusMessage": {
                "message": { "content": message, "contentType": "text" },
                "expiryDateTime": { "dateTime": expires_at, "timeZone": "UTC" },
            },
        }))
        .send()
        .await
        .map_err(|_| "o Microsoft Graph não confirmou a mensagem de status".to_owned())?;
    if response.status().is_success() {
        Ok(())
    } else {
        Err("o Microsoft Graph não confirmou a mensagem de status".into())
    }
}

/// `location`: "office", "remote" ou "clear". `ends_at` é um RFC3339 com o
/// fim do dia local da conta; `clear` não envia expiração.
pub async fn set_work_location(
    auth: &AuthService,
    location: &str,
    ends_at: Option<&str>,
) -> Result<(), String> {
    let code = match location {
        "office" => 1,
        "remote" => 2,
        "clear" => 0,
        _ => return Err("local de trabalho desconhecido".into()),
    };
    let token = auth
        .access_token(PRESENCE_RESOURCE, PRESENCE_SCOPE)
        .await
        .map_err(|error| error.message)?;
    let mut body = json!({ "location": code });
    if code != 0 {
        let expiry = ends_at
            .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
            .map(|value| format_expiry(Some(value.with_timezone(&Utc))))
            .unwrap_or_else(|| NEVER_EXPIRES.to_owned());
        body["expirationTime"] = json!(expiry);
    }
    let response = client()
        .put(format!("{TEAMS_PRESENCE_BASE}/me/workLocation/"))
        .bearer_auth(token)
        .headers(teams_headers())
        .json(&body)
        .send()
        .await
        .map_err(|_| "o Teams não confirmou a alteração do local de trabalho".to_owned())?;
    if response.status().is_success() {
        Ok(())
    } else {
        Err("o Teams não confirmou a alteração do local de trabalho".into())
    }
}

fn teams_headers() -> reqwest::header::HeaderMap {
    let mut headers = reqwest::header::HeaderMap::new();
    let mut insert = |name: reqwest::header::HeaderName, value: &str| {
        if let Ok(value) = reqwest::header::HeaderValue::from_str(value) {
            headers.insert(name, value);
        }
    };
    insert(
        reqwest::header::HeaderName::from_static("x-ms-client-user-agent"),
        "Teams-V2-Desktop",
    );
    insert(
        reqwest::header::HeaderName::from_static("x-ms-correlation-id"),
        &uuid::Uuid::new_v4().to_string(),
    );
    insert(
        reqwest::header::HeaderName::from_static("x-ms-client-version"),
        CLIENT_VERSION,
    );
    headers
}

fn format_expiry(expires_at: Option<DateTime<Utc>>) -> String {
    match expires_at {
        Some(value) => value.to_rfc3339_opts(SecondsFormat::Millis, true),
        None => NEVER_EXPIRES.to_owned(),
    }
}

fn format_iso_utc(value: DateTime<Utc>) -> String {
    value.format("%Y-%m-%dT%H:%M:%S").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn availability_values_match_the_teams_contract() {
        assert_eq!(availability("busy"), Some(("Busy", "Busy")));
        assert_eq!(availability("offline"), Some(("Offline", "OffWork")));
        assert_eq!(
            availability("donotdisturb"),
            Some(("DoNotDisturb", "DoNotDisturb"))
        );
        assert_eq!(availability("nope"), None);
    }

    #[test]
    fn expiration_values_match_the_graph_contract() {
        assert_eq!(graph_expiration("oneHour"), "PT1H");
        assert_eq!(graph_expiration("fourHours"), "PT4H");
        assert_eq!(graph_expiration("oneDay"), "P1D");
        assert_eq!(graph_expiration("unknown"), "PT1H");
    }
}
