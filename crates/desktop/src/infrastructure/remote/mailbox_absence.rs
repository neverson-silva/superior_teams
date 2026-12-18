//! Microsoft Graph v1.0 mailboxSettings adapter.
//! https://learn.microsoft.com/graph/api/user-update-mailboxsettings
use crate::{auth::AuthService, domain::absence::AutomaticReplies};

pub async fn exchange(
    auth: &AuthService,
    update: Option<AutomaticReplies>,
) -> Result<AutomaticReplies, String> {
    let scope = if update.is_some() {
        "MailboxSettings.ReadWrite"
    } else {
        "MailboxSettings.Read"
    };
    let client = super::shared_http_client();
    for attempt in 0..2 {
        let token = auth
            .access_token("https://graph.microsoft.com", scope)
            .await
            .map_err(|_| "settings.absence.permission".to_owned())?;
        let request = if let Some(settings) = &update {
            client
                .patch("https://graph.microsoft.com/v1.0/me/mailboxSettings")
                .json(&serde_json::json!({"automaticRepliesSetting": settings}))
        } else {
            client
                .get("https://graph.microsoft.com/v1.0/me/mailboxSettings/automaticRepliesSetting")
        };
        let response = request
            .bearer_auth(token)
            .send()
            .await
            .map_err(|_| "settings.absence.network".to_owned())?;
        if response.status() == reqwest::StatusCode::UNAUTHORIZED && attempt == 0 {
            auth.refresh_access_token("https://graph.microsoft.com", scope)
                .await
                .map_err(|_| "settings.absence.permission".to_owned())?;
            continue;
        }
        if !response.status().is_success() {
            let status = response.status();
            let body: serde_json::Value = response.json().await.unwrap_or_default();
            eprintln!(
                "[absence] Graph {} code={}",
                status,
                body.pointer("/error/code")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown")
            );
            return Err(if status.as_u16() == 403 || status.as_u16() == 401 {
                "settings.absence.permission"
            } else {
                "settings.absence.serviceError"
            }
            .into());
        }
        let body: serde_json::Value = response
            .json()
            .await
            .map_err(|_| "settings.absence.serviceError".to_owned())?;
        let replies = if update.is_some() {
            body.get("automaticRepliesSetting")
                .cloned()
                .ok_or("settings.absence.serviceError")?
        } else {
            body
        };
        if !matches!(
            replies.get("status").and_then(|v| v.as_str()),
            Some("disabled" | "alwaysEnabled" | "scheduled")
        ) {
            return Err("settings.absence.serviceError".into());
        }
        return serde_json::from_value(replies).map_err(|_| "settings.absence.serviceError".into());
    }
    Err("settings.absence.permission".into())
}
