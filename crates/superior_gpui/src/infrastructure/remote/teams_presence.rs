//! Native Teams presence snapshot and push subscription.
//!
//! Port of the `PresenceLookup` HTTP contract used by app-desktop. This lives
//! in the Qt application and uses its own AuthService/reqwest transport.

use std::time::Duration;

use serde_json::{Value, json};

use crate::{auth::AuthService, infrastructure::local::database::CachedPresence};

const PRESENCE_RESOURCE: &str = "https://presence.teams.microsoft.com";
const PRESENCE_SCOPE: &str = "user_impersonation";
const PRESENCE_URL: &str = "https://presence.teams.microsoft.com/v1/presence/getpresence/";
const SUBSCRIBE_URL: &str = "https://presence.teams.microsoft.com/v1/pubsub/subscriptions/";
const TEAMS_ORIGIN: &str = "https://teams.cloud.microsoft";
const CLIENT_VERSION: &str = "1415/26091712213";
const ORGID_PREFIX: &str = "8:orgid:";
const MAX_LOOKUP_IDS: usize = 650;
const MAX_SUBSCRIBE_IDS: usize = 200;

pub async fn lookup(
    auth: &AuthService,
    user_ids: &[String],
) -> Result<Vec<CachedPresence>, String> {
    let ids = normalized_ids(user_ids);
    let client = http_client();
    let mut snapshots = Vec::new();
    let observed_at = now_ms();
    for chunk in ids.chunks(MAX_LOOKUP_IDS) {
        let body = Value::Array(
            chunk
                .iter()
                .map(|id| json!({"mri": format!("{ORGID_PREFIX}{id}")}))
                .collect(),
        );
        let answer = send_with_retry(auth, &client, PRESENCE_URL, body, None).await?;
        let Some(rows) = answer.as_array() else {
            return Err("presence response has no array".into());
        };
        snapshots.extend(parse_presence_rows(rows, observed_at));
    }
    Ok(snapshots)
}

/// Reads the signed-in user's status the same way the Tauri profile menu does:
/// try Graph `/me/presence`, then fall back to the Teams presence service.
pub async fn current_user_presence(
    auth: &AuthService,
    user_id: &str,
) -> Result<CachedPresence, String> {
    let graph_result = graph_current_user_presence(auth).await;
    if let Ok(mut snapshot) = graph_result.clone()
        && is_known_availability(&snapshot.availability)
    {
        snapshot.user_id = normalize_id(user_id);
        return Ok(snapshot);
    }

    match lookup(auth, &[user_id.to_owned()]).await {
        Ok(snapshots) => {
            if let Some(snapshot) = snapshots
                .into_iter()
                .find(|snapshot| normalize_id(&snapshot.user_id) == normalize_id(user_id))
            {
                return Ok(snapshot);
            }
            graph_result.map(|mut snapshot| {
                snapshot.user_id = normalize_id(user_id);
                snapshot
            })
        }
        Err(error) => graph_result
            .map(|mut snapshot| {
                snapshot.user_id = normalize_id(user_id);
                snapshot
            })
            .or(Err(error)),
    }
}

async fn graph_current_user_presence(auth: &AuthService) -> Result<CachedPresence, String> {
    let token = auth
        .access_token("https://graph.microsoft.com", "Presence.Read")
        .await
        .map_err(|error| error.message)?;
    let response = http_client()
        .get("https://graph.microsoft.com/v1.0/me/presence")
        .bearer_auth(token)
        .send()
        .await
        .map_err(|_| "current user Graph presence request failed".to_owned())?;
    if !response.status().is_success() {
        return Err(format!(
            "current user Graph presence returned HTTP {}",
            response.status()
        ));
    }
    let value = response
        .json::<Value>()
        .await
        .map_err(|_| "current user Graph presence response was invalid".to_owned())?;
    let availability = value
        .get("availability")
        .and_then(Value::as_str)
        .unwrap_or("Unknown")
        .to_owned();
    Ok(CachedPresence {
        user_id: String::new(),
        availability,
        activity: value
            .get("activity")
            .and_then(Value::as_str)
            .map(str::to_owned),
        out_of_office: value
            .pointer("/calendarData/isOutOfOffice")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        observed_at: now_ms(),
    })
}

fn is_known_availability(availability: &str) -> bool {
    !matches!(
        availability.trim().to_ascii_lowercase().as_str(),
        "" | "unknown" | "presenceunknown"
    )
}

fn normalize_id(user_id: &str) -> String {
    let value = user_id.trim();
    value
        .get(..ORGID_PREFIX.len())
        .filter(|prefix| prefix.eq_ignore_ascii_case(ORGID_PREFIX))
        .map(|_| &value[ORGID_PREFIX.len()..])
        .unwrap_or(value)
        .to_ascii_lowercase()
}

pub async fn subscribe(
    auth: &AuthService,
    endpoint_id: &str,
    trouter_uri: &str,
    user_ids: &[String],
) -> Result<(), String> {
    if endpoint_id.is_empty() || trouter_uri.is_empty() {
        return Err("presence subscription endpoint is incomplete".into());
    }
    let ids = normalized_ids(user_ids);
    if ids.is_empty() {
        return Ok(());
    }
    let mut last_error = String::from("presence subscription failed");
    for retry_delay in [0u64, 1, 5, 15] {
        if retry_delay > 0 {
            tokio::time::sleep(Duration::from_secs(retry_delay)).await;
        }
        match subscribe_once(auth, endpoint_id, trouter_uri, &ids).await {
            Ok(()) => return Ok(()),
            Err(error) => last_error = error,
        }
    }
    Err(last_error)
}

async fn subscribe_once(
    auth: &AuthService,
    endpoint_id: &str,
    trouter_uri: &str,
    ids: &[String],
) -> Result<(), String> {
    let client = http_client();
    let url = format!("{SUBSCRIBE_URL}{endpoint_id}");
    for (index, chunk) in ids.chunks(MAX_SUBSCRIBE_IDS).enumerate() {
        let body = json!({
            "trouterUri": trouter_uri,
            "shouldPurgePreviousSubscriptions": index == 0,
            "subscriptionsToAdd": chunk.iter().map(|id| json!({"mri": format!("{ORGID_PREFIX}{id}"), "source": "ups"})).collect::<Vec<_>>(),
            "subscriptionsToRemove": []
        });
        let mut extra = reqwest::header::HeaderMap::new();
        extra.insert(
            "x-ms-client-user-agent",
            "Teams-V2-Web"
                .parse()
                .map_err(|_| "invalid user agent header")?,
        );
        extra.insert(
            "x-ms-correlation-id",
            uuid::Uuid::new_v4()
                .to_string()
                .parse()
                .map_err(|_| "invalid correlation header")?,
        );
        extra.insert(
            "x-ms-client-version",
            CLIENT_VERSION
                .parse()
                .map_err(|_| "invalid client version header")?,
        );
        extra.insert(
            "x-ms-endpoint-id",
            endpoint_id.parse().map_err(|_| "invalid endpoint header")?,
        );
        extra.insert(
            "x-ms-client-type",
            "cdlworker"
                .parse()
                .map_err(|_| "invalid client type header")?,
        );
        let _ = send_with_retry(auth, &client, &url, body, Some(extra)).await?;
    }
    Ok(())
}

async fn send_with_retry(
    auth: &AuthService,
    client: &reqwest::Client,
    url: &str,
    body: Value,
    extra_headers: Option<reqwest::header::HeaderMap>,
) -> Result<Value, String> {
    let mut force_refresh = false;
    let mut did_refresh = false;
    let mut throttle_retries = 0usize;
    loop {
        let token = if force_refresh {
            force_refresh = false;
            auth.refresh_access_token(PRESENCE_RESOURCE, PRESENCE_SCOPE)
                .await
        } else {
            auth.access_token(PRESENCE_RESOURCE, PRESENCE_SCOPE).await
        }
        .map_err(|error| error.message)?;
        let mut request = client
            .post(url)
            .bearer_auth(token)
            .header("Origin", TEAMS_ORIGIN)
            .json(&body);
        if let Some(headers) = &extra_headers {
            request = request.headers(headers.clone());
        }
        let response = request
            .send()
            .await
            .map_err(|_| "presence request failed".to_owned())?;
        if response.status().as_u16() == 401 && !did_refresh {
            did_refresh = true;
            force_refresh = true;
            continue;
        }
        if response.status().as_u16() == 429 && throttle_retries < 3 {
            let retry_after = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<u64>().ok())
                .unwrap_or(2)
                .clamp(1, 30);
            throttle_retries += 1;
            tokio::time::sleep(Duration::from_secs(retry_after)).await;
            continue;
        }
        let status = response.status();
        let value = response.json::<Value>().await.unwrap_or(Value::Null);
        if !status.is_success() {
            return Err(format!(
                "presence endpoint returned HTTP {}",
                status.as_u16()
            ));
        }
        return Ok(value);
    }
}

fn normalized_ids(user_ids: &[String]) -> Vec<String> {
    let mut ids = user_ids
        .iter()
        .map(|id| {
            id.trim()
                .strip_prefix(ORGID_PREFIX)
                .unwrap_or(id.trim())
                .to_ascii_lowercase()
        })
        .filter(|id| uuid::Uuid::parse_str(id).is_ok())
        .collect::<Vec<_>>();
    ids.sort_unstable();
    ids.dedup();
    ids
}

fn parse_presence_rows(rows: &[Value], observed_at: u64) -> Vec<CachedPresence> {
    rows.iter()
        .filter_map(|row| {
            let mri = row.get("mri")?.as_str()?;
            let presence = row.get("presence")?;
            Some(CachedPresence {
                user_id: mri.strip_prefix(ORGID_PREFIX).unwrap_or(mri).to_owned(),
                availability: presence.get("availability")?.as_str()?.to_owned(),
                activity: presence
                    .get("activity")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                out_of_office: presence
                    .pointer("/calendarData/isOutOfOffice")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                observed_at,
            })
        })
        .collect()
}

fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presence_ids_are_normalized_deduplicated_and_uuid_scoped() {
        let ids = normalized_ids(&[
            "8:orgid:AAAAAAAA-0000-0000-0000-000000000001".into(),
            "aaaaaaaa-0000-0000-0000-000000000001".into(),
            "not-a-user-id".into(),
        ]);
        assert_eq!(ids, ["aaaaaaaa-0000-0000-0000-000000000001"]);
    }

    #[test]
    fn presence_snapshot_maps_availability_activity_and_oof() {
        let rows = json!([
            {"mri":"8:orgid:user-1", "presence":{"availability":"Away", "activity":"OffWork", "calendarData":{"isOutOfOffice":true}}},
            {"mri":"8:orgid:user-2", "presence":{"activity":"Busy"}},
            {"mri":"invalid"}
        ]);
        let snapshots = parse_presence_rows(rows.as_array().unwrap(), 123);
        assert_eq!(snapshots.len(), 1);
        let snapshot = &snapshots[0];
        assert_eq!(snapshot.user_id, "user-1");
        assert_eq!(snapshot.availability, "Away");
        assert_eq!(snapshot.activity.as_deref(), Some("OffWork"));
        assert!(snapshot.out_of_office);
        assert_eq!(snapshot.observed_at, 123);
    }
}
