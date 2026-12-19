//! Gravações de presença da conta atual.
//!
//! Contratos confirmados na versão Tauri
//! (`src-tauri/src/infrastructure/remote/graph/presence.rs`) e no serviço
//! `chatsvc::presence` usado por ela. Nenhuma chamada acontece na thread de UI:
//! este módulo é executado pelo runtime do backend.

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::json;

use crate::{auth::AuthService, infrastructure::local::database::CachedPresence};

const GRAPH: &str = "https://graph.microsoft.com";
const PRESENCE_RESOURCE: &str = "https://presence.teams.microsoft.com";
const PRESENCE_SCOPE: &str = "user_impersonation";
const TEAMS_PRESENCE_BASE: &str = "https://presence.teams.microsoft.com/v1";
const CLIENT_VERSION: &str = "1415/26091712213";
const NEVER_EXPIRES: &str = "9999-12-31T23:59:59.999Z";
const PINNED_NOTE_MARKER: &str = "<pinnednote></pinnednote>";

fn client() -> reqwest::Client {
    crate::infrastructure::remote::shared_http_client()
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

pub struct PresenceWriteError {
    pub reason: String,
    pub observed: Option<CachedPresence>,
}

impl From<String> for PresenceWriteError {
    fn from(reason: String) -> Self {
        Self {
            reason,
            observed: None,
        }
    }
}

/// Grava a preferência de presença e retorna imediatamente o estado otimista
/// (zero read-after-write polling; a confirmação autoritativa chega via push
/// Trouter `/unifiedPresenceService`).
pub async fn set_presence(
    auth: &AuthService,
    user_id: &str,
    availability_value: &str,
    duration: &str,
) -> Result<CachedPresence, PresenceWriteError> {
    let id = uuid::Uuid::parse_str(user_id.trim())
        .map_err(|_| "current user ID unavailable".to_owned())?
        .to_string();
    let Some((graph_availability, activity)) = availability(availability_value) else {
        return Err("unknown presence choice".to_owned().into());
    };
    let observed_at = Utc::now().timestamp_millis().max(0) as u64;
    let optimistic = || CachedPresence {
        user_id: id.to_ascii_lowercase(),
        availability: graph_availability.to_owned(),
        activity: Some(activity.to_owned()),
        out_of_office: false,
        observed_at,
        last_seen_at: None,
    };

    if write_graph_presence(auth, &id, graph_availability, activity, duration).await? {
        // Also mirror to Teams forceavailability when setting an explicit
        // user override so the Teams presence engine reflects it immediately.
        let _ = set_presence_via_teams(auth, graph_availability, duration).await;
        return Ok(optimistic());
    }

    set_presence_via_teams(auth, graph_availability, duration)
        .await
        .map_err(|reason| PresenceWriteError {
            reason,
            observed: None,
        })?;
    Ok(optimistic())
}

/// Publishes the temporary presence session used while a Teams call is active.
/// The app presence session is separate from the user's preferred status, so
/// clearing it after the call restores that preference without overwriting it.
pub async fn set_call_presence(auth: &AuthService, user_id: &str) -> Result<(), String> {
    let id = uuid::Uuid::parse_str(user_id.trim())
        .map_err(|_| "current user ID unavailable".to_owned())?
        .to_string();
    let token = auth
        .access_token(GRAPH, "Presence.ReadWrite")
        .await
        .map_err(|error| error.code.to_owned())?;
    let response = client()
        .post(format!("{GRAPH}/v1.0/users/{id}/presence/setPresence"))
        .bearer_auth(token)
        .json(&json!({
            "sessionId": crate::auth::CLIENT_ID,
            "availability": "Busy",
            "activity": "InACall",
            "expirationDuration": "PT4H",
        }))
        .send()
        .await
        .map_err(|_| "Microsoft Graph did not confirm the call presence".to_owned())?;
    if !response.status().is_success() {
        return Err(format!(
            "Graph call presence returned HTTP {}",
            response.status()
        ));
    }
    Ok(())
}

/// Removes this app's temporary call status. Returns whether a session existed.
pub async fn clear_call_presence(auth: &AuthService, user_id: &str) -> Result<bool, String> {
    let id = uuid::Uuid::parse_str(user_id.trim())
        .map_err(|_| "current user ID unavailable".to_owned())?
        .to_string();
    let token = auth
        .access_token(GRAPH, "Presence.ReadWrite")
        .await
        .map_err(|error| error.code.to_owned())?;
    let response = client()
        .post(format!("{GRAPH}/v1.0/users/{id}/presence/clearPresence"))
        .bearer_auth(token)
        .json(&json!({ "sessionId": crate::auth::CLIENT_ID }))
        .send()
        .await
        .map_err(|_| "Microsoft Graph did not confirm the call presence reset".to_owned())?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(false);
    }
    if !response.status().is_success() {
        return Err(format!(
            "Graph call presence reset returned HTTP {}",
            response.status()
        ));
    }
    Ok(true)
}

/// Returns false when Graph cannot authorize this write and Teams can be tried.
async fn write_graph_presence(
    auth: &AuthService,
    user_id: &str,
    availability: &str,
    activity: &str,
    duration: &str,
) -> Result<bool, String> {
    let token = match auth.access_token(GRAPH, "Presence.ReadWrite").await {
        Ok(token) => token,
        Err(error) if error.code == "auth_token_refresh_rejected" => return Ok(false),
        Err(error) => return Err(error.code.to_owned()),
    };
    let response = client()
        .post(format!(
            "{GRAPH}/v1.0/users/{user_id}/presence/setUserPreferredPresence"
        ))
        .bearer_auth(token)
        .json(&json!({
            "availability": availability,
            "activity": activity,
            "expirationDuration": graph_expiration(duration),
        }))
        .send()
        .await
        .map_err(|_| "o Microsoft Graph não confirmou a alteração do status".to_owned())?;
    let status = response.status();
    if status.is_success() {
        return Ok(true);
    }
    if matches!(
        status,
        reqwest::StatusCode::FORBIDDEN | reqwest::StatusCode::UNAUTHORIZED
    ) {
        return Ok(false);
    }
    Err(format!("Graph presence write returned HTTP {status}"))
}

async fn set_presence_via_teams(
    auth: &AuthService,
    availability_value: &str,
    duration: &str,
) -> Result<(), String> {
    let token = auth
        .access_token(PRESENCE_RESOURCE, PRESENCE_SCOPE)
        .await
        .map_err(|error| error.code.to_owned())?;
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
        Err(format!(
            "Teams presence write returned HTTP {}",
            response.status()
        ))
    }
}

/// Mensagem de status com validação idêntica à do cliente Tauri (280 pontos de
/// código, sem caracteres de controle exceto quebra de linha e tabulação).
pub async fn set_status_message(
    auth: &AuthService,
    user_id: &str,
    message: &str,
    duration: &str,
    show_when_messaged: bool,
) -> Result<(), String> {
    if uuid::Uuid::parse_str(user_id.trim()).is_err() {
        return Err("a sessão ainda não identificou a conta atual".into());
    }
    let message = message.trim();
    let count = message.chars().count();
    if count > 280
        || message
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return Err("a mensagem de status deve ter até 280 caracteres".into());
    }
    let expires_at = if message.is_empty() {
        None
    } else {
        let Some(delta) = expiration(duration) else {
            return Err("duração de mensagem desconhecida".into());
        };
        Some(Utc::now() + delta)
    };
    let token = auth
        .access_token(PRESENCE_RESOURCE, PRESENCE_SCOPE)
        .await
        .map_err(|error| error.message)?;
    let note_text = if message.is_empty() {
        String::new()
    } else {
        let escaped = escape_note_text(message);
        if show_when_messaged {
            format!("{escaped}{PINNED_NOTE_MARKER}")
        } else {
            escaped
        }
    };
    let body = if message.is_empty() {
        json!({ "message": "" })
    } else {
        json!({
            "message": note_text,
            "expiry": format_expiry(expires_at),
        })
    };
    let response = client()
        .put(format!("{TEAMS_PRESENCE_BASE}/me/publishnote"))
        .bearer_auth(token)
        .headers(teams_headers())
        .json(&body)
        .send()
        .await
        .map_err(|_| "o Teams não confirmou a mensagem de status".to_owned())?;
    if response.status().is_success() {
        Ok(())
    } else {
        Err("o Teams não confirmou a mensagem de status".into())
    }
}

fn escape_note_text(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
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
