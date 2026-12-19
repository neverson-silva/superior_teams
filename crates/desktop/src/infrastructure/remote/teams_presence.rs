//! Native Teams presence snapshot and push subscription.
//!
//! Port of the `PresenceLookup` HTTP contract used by app-desktop. This lives
//! in the Qt application and uses its own AuthService/reqwest transport.

// Opt-in profiling fields are intentionally compiled out by the default build.
#![cfg_attr(
    not(feature = "dev-profiling"),
    allow(unused_variables, unused_assignments)
)]

use crate::startup_trace::TraceHttpRequest as _;
use std::time::Duration;

use serde_json::{Value, json};

use crate::{auth::AuthService, infrastructure::local::database::CachedPresence};

const PRESENCE_RESOURCE: &str = "https://presence.teams.microsoft.com";
const PRESENCE_SCOPE: &str = "user_impersonation";
const PRESENCE_URL: &str = "https://presence.teams.microsoft.com/v1/presence/getpresence/";
const SUBSCRIBE_URL: &str = "https://presence.teams.microsoft.com/v1/pubsub/subscriptions/";
const ENDPOINTS_URL: &str = "https://presence.teams.microsoft.com/v1/me/endpoints/";
const REPORT_ACTIVITY_URL: &str = "https://presence.teams.microsoft.com/v1/me/reportmyactivity/";
const TEAMS_ORIGIN: &str = "https://teams.cloud.microsoft";
const CLIENT_VERSION: &str = "1415/26091712213";
const ORGID_PREFIX: &str = "8:orgid:";
pub(crate) const MAX_LOOKUP_IDS: usize = 650;
const MAX_SUBSCRIBE_IDS: usize = 200;

static ACTIVE_ENDPOINT_ID: std::sync::OnceLock<std::sync::RwLock<Option<String>>> =
    std::sync::OnceLock::new();

fn active_endpoint_slot() -> &'static std::sync::RwLock<Option<String>> {
    ACTIVE_ENDPOINT_ID.get_or_init(|| std::sync::RwLock::new(None))
}

#[cfg(feature = "dev-profiling")]
macro_rules! presence_profile {
    ($level:ident, $($fields:tt)*) => {
        tracing::$level!(target: "superior_teams::presence", $($fields)*);
    };
}

#[cfg(not(feature = "dev-profiling"))]
macro_rules! presence_profile {
    ($level:ident, $($fields:tt)*) => {};
}

#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
pub async fn lookup(
    auth: &AuthService,
    user_ids: &[String],
) -> Result<Vec<CachedPresence>, String> {
    #[cfg(feature = "dev-profiling")]
    let lookup_started = std::time::Instant::now();
    let ids = normalized_ids(user_ids);
    presence_profile!(
        debug,
        stage = "snapshot_lookup_started",
        requested_ids = user_ids.len(),
        normalized_ids = ids.len(),
        batches = ids.len().div_ceil(MAX_LOOKUP_IDS),
        "presence snapshot lookup started"
    );
    let client = http_client();
    let mut snapshots = Vec::new();
    let observed_at = now_ms();
    for chunk in ids.chunks(MAX_LOOKUP_IDS) {
        #[cfg(feature = "dev-profiling")]
        let batch_started = std::time::Instant::now();
        let body = Value::Array(
            chunk
                .iter()
                .map(|id| json!({"mri": format!("{ORGID_PREFIX}{id}")}))
                .collect(),
        );
        let answer = send_with_retry(auth, &client, PRESENCE_URL, body, None).await?;
        let Some(rows) = answer.as_array() else {
            presence_profile!(
                warn,
                stage = "snapshot_lookup_batch_finished",
                outcome = "invalid_response",
                requested_ids = chunk.len(),
                elapsed_us = batch_started.elapsed().as_micros() as u64,
                "presence snapshot response was not an array"
            );
            return Err("presence response has no array".into());
        };
        let rows_received = rows.len();
        snapshots.extend(parse_presence_rows(rows, observed_at));
        presence_profile!(
            debug,
            stage = "snapshot_lookup_batch_finished",
            outcome = "ok",
            requested_ids = chunk.len(),
            rows_received,
            elapsed_us = batch_started.elapsed().as_micros() as u64,
            "presence snapshot batch finished"
        );
    }
    presence_profile!(
        info,
        stage = "snapshot_lookup_finished",
        normalized_ids = ids.len(),
        snapshots = snapshots.len(),
        elapsed_us = lookup_started.elapsed().as_micros() as u64,
        "presence snapshot lookup finished"
    );
    Ok(snapshots)
}

/// Reads the expanded Teams presence record used by a person card. The compact
/// snapshot remains the value persisted in `presence_snapshots`; note and
/// work-location fields are stored with the separately cached profile card.
#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
pub async fn profile_card_presence(auth: &AuthService, user_id: &str) -> Result<Value, String> {
    let id = uuid::Uuid::parse_str(&normalize_id(user_id))
        .map_err(|_| "person identity is not a directory UUID".to_owned())?
        .to_string();
    let client = http_client();
    let body = json!([{ "mri": format!("{ORGID_PREFIX}{id}") }]);
    let answer = send_with_retry(auth, &client, PRESENCE_URL, body, None).await?;
    let row = answer
        .as_array()
        .and_then(|rows| {
            rows.iter().find(|row| {
                row.get("mri")
                    .and_then(Value::as_str)
                    .is_some_and(|mri| normalize_id(mri) == id)
            })
        })
        .or_else(|| answer.as_array().and_then(|rows| rows.first()))
        .ok_or_else(|| "person presence was not returned".to_owned())?;
    let presence = row
        .get("presence")
        .ok_or_else(|| "person presence payload is incomplete".to_owned())?;
    let note = presence.get("note");
    let note_text = note
        .and_then(|value| value.get("message"))
        .and_then(Value::as_str)
        .map(strip_note_markup)
        .unwrap_or_default();
    let show_when_messaged = note
        .and_then(|value| value.get("message"))
        .and_then(Value::as_str)
        .is_some_and(|value| value.contains("<pinnednote></pinnednote>"));
    let work_location = presence
        .get("workLocation")
        .and_then(|value| value.get("location"))
        .and_then(Value::as_str)
        .filter(|value| matches!(*value, "Office" | "Remote"))
        .map(str::to_owned);
    Ok(json!({
        "availability": presence.get("availability").and_then(Value::as_str).unwrap_or_default(),
        "activity": presence.get("activity").and_then(Value::as_str),
        "statusMessage": note_text,
        "showWhenPeopleMessageMe": show_when_messaged,
        "workLocation": work_location,
        "outOfOffice": presence.pointer("/calendarData/isOutOfOffice").and_then(Value::as_bool).unwrap_or(false),
        "outOfOfficeMessage": presence.pointer("/calendarData/outOfOfficeNote/message").and_then(Value::as_str).map(strip_note_markup).unwrap_or_default(),
    }))
}

fn strip_note_markup(value: &str) -> String {
    let without_marker = value.replace("<pinnednote></pinnednote>", "");
    let mut plain = String::with_capacity(without_marker.len());
    let mut in_tag = false;
    for character in without_marker.chars() {
        match character {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => plain.push(character),
            _ => {}
        }
    }
    plain
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
        .trim()
        .to_owned()
}

/// Reads the signed-in user's status the same way the Tauri profile menu does:
/// try Graph `/me/presence`, then fall back to the Teams presence service.
#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
pub async fn current_user_presence(
    auth: &AuthService,
    user_id: &str,
) -> Result<CachedPresence, String> {
    #[cfg(feature = "dev-profiling")]
    let lookup_started = std::time::Instant::now();
    let graph_result = graph_current_user_presence(auth, user_id).await;
    if let Ok(snapshot) = graph_result.clone()
        && is_known_availability(&snapshot.availability)
    {
        presence_profile!(
            info,
            stage = "current_user_presence_finished",
            source = "graph",
            outcome = "known_state",
            elapsed_us = lookup_started.elapsed().as_micros() as u64,
            "current user presence resolved from Graph"
        );
        return Ok(snapshot);
    }

    match lookup(auth, &[user_id.to_owned()]).await {
        Ok(snapshots) => {
            if let Some(snapshot) = snapshots
                .into_iter()
                .find(|snapshot| normalize_id(&snapshot.user_id) == normalize_id(user_id))
            {
                presence_profile!(
                    info,
                    stage = "current_user_presence_finished",
                    source = "teams_presence_fallback",
                    outcome = "ok",
                    elapsed_us = lookup_started.elapsed().as_micros() as u64,
                    "current user presence resolved by fallback"
                );
                return Ok(snapshot);
            }
            presence_profile!(
                warn,
                stage = "current_user_presence_finished",
                source = "graph_after_empty_fallback",
                outcome = if graph_result.is_ok() {
                    "graph_result"
                } else {
                    "error"
                },
                elapsed_us = lookup_started.elapsed().as_micros() as u64,
                "current user presence fallback returned no matching row"
            );
            graph_result
        }
        Err(error) => {
            presence_profile!(
                warn,
                stage = "current_user_presence_finished",
                source = "graph_after_fallback_error",
                outcome = if graph_result.is_ok() {
                    "graph_result"
                } else {
                    "error"
                },
                elapsed_us = lookup_started.elapsed().as_micros() as u64,
                "current user presence fallback failed"
            );
            graph_result.or(Err(error))
        }
    }
}

#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
pub(crate) async fn graph_current_user_presence(
    auth: &AuthService,
    user_id: &str,
) -> Result<CachedPresence, String> {
    let started = std::time::Instant::now();
    let observed_at = now_ms();
    let token = auth
        .access_token("https://graph.microsoft.com", "Presence.Read")
        .await
        .map_err(|error| error.message)?;
    let response = http_client()
        .get("https://graph.microsoft.com/v1.0/me/presence")
        .bearer_auth(token)
        .send_traced()
        .await
        .map_err(|_| "current user Graph presence request failed".to_owned())?;
    presence_profile!(
        debug,
        stage = "graph_presence_response",
        http_status = response.status().as_u16(),
        elapsed_us = started.elapsed().as_micros() as u64,
        "Graph current user presence response received"
    );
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
        user_id: normalize_id(user_id),
        availability,
        activity: value
            .get("activity")
            .and_then(Value::as_str)
            .map(str::to_owned),
        out_of_office: value
            .pointer("/calendarData/isOutOfOffice")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        observed_at,
        last_seen_at: None,
    })
}

pub(crate) fn is_known_availability(availability: &str) -> bool {
    !matches!(
        availability.trim().to_ascii_lowercase().as_str(),
        "" | "unknown" | "presenceunknown"
    )
}

pub(crate) fn normalize_id(user_id: &str) -> String {
    let value = user_id.trim();
    value
        .get(..ORGID_PREFIX.len())
        .filter(|prefix| prefix.eq_ignore_ascii_case(ORGID_PREFIX))
        .map(|_| &value[ORGID_PREFIX.len()..])
        .unwrap_or(value)
        .to_ascii_lowercase()
}

#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
pub async fn subscribe(
    auth: &AuthService,
    endpoint_id: &str,
    trouter_uri: &str,
    user_ids: &[String],
) -> Result<(), String> {
    #[cfg(feature = "dev-profiling")]
    let started = std::time::Instant::now();
    if endpoint_id.is_empty() || trouter_uri.is_empty() {
        presence_profile!(
            warn,
            stage = "subscription_finished",
            outcome = "invalid_endpoint",
            "presence subscription endpoint is incomplete"
        );
        return Err("presence subscription endpoint is incomplete".into());
    }
    let ids = normalized_ids(user_ids);
    if ids.is_empty() {
        presence_profile!(
            debug,
            stage = "subscription_finished",
            outcome = "no_valid_users",
            requested_ids = user_ids.len(),
            "presence subscription contained no valid user IDs"
        );
        return Ok(());
    }
    let mut last_error = String::from("presence subscription failed");
    for (attempt_index, retry_delay) in [0u64, 1, 5, 15].into_iter().enumerate() {
        if retry_delay > 0 {
            presence_profile!(
                warn,
                stage = "subscription_retry_wait",
                attempt = attempt_index + 1,
                retry_delay_seconds = retry_delay,
                normalized_ids = ids.len(),
                "presence subscription retry scheduled"
            );
            tokio::time::sleep(Duration::from_secs(retry_delay)).await;
        }
        #[cfg(feature = "dev-profiling")]
        let attempt_started = std::time::Instant::now();
        match subscribe_once(auth, endpoint_id, trouter_uri, &ids).await {
            Ok(()) => {
                presence_profile!(
                    info,
                    stage = "subscription_attempt_finished",
                    attempt = attempt_index + 1,
                    outcome = "ok",
                    normalized_ids = ids.len(),
                    elapsed_us = attempt_started.elapsed().as_micros() as u64,
                    total_elapsed_us = started.elapsed().as_micros() as u64,
                    "presence subscription completed"
                );
                return Ok(());
            }
            Err(error) => {
                presence_profile!(
                    warn,
                    stage = "subscription_attempt_finished",
                    attempt = attempt_index + 1,
                    outcome = "error",
                    normalized_ids = ids.len(),
                    elapsed_us = attempt_started.elapsed().as_micros() as u64,
                    "presence subscription attempt failed"
                );
                last_error = error;
            }
        }
    }
    presence_profile!(
        error,
        stage = "subscription_finished",
        outcome = "retry_limit_reached",
        normalized_ids = ids.len(),
        elapsed_us = started.elapsed().as_micros() as u64,
        "presence subscription failed after retries"
    );
    Err(last_error)
}

/// Incrementally adds and/or removes UPS presence subscriptions without
/// purging existing subscriptions (`shouldPurgePreviousSubscriptions: false`).
#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
pub async fn subscribe_delta(
    auth: &AuthService,
    endpoint_id: &str,
    trouter_uri: &str,
    add_ids: &[String],
    remove_ids: &[String],
) -> Result<(), String> {
    #[cfg(feature = "dev-profiling")]
    let started = std::time::Instant::now();
    if endpoint_id.is_empty() || trouter_uri.is_empty() {
        presence_profile!(
            warn,
            stage = "subscription_delta_finished",
            outcome = "invalid_endpoint",
            "presence subscription delta endpoint is incomplete"
        );
        return Err("presence subscription endpoint is incomplete".into());
    }
    let add = normalized_ids(add_ids);
    let remove = normalized_ids(remove_ids);
    if add.is_empty() && remove.is_empty() {
        presence_profile!(
            debug,
            stage = "subscription_delta_finished",
            outcome = "no_changes",
            "presence subscription delta had no valid changes"
        );
        return Ok(());
    }
    let client = http_client();
    let url = format!("{SUBSCRIBE_URL}{endpoint_id}");
    let extra = presence_pubsub_headers(endpoint_id, "Teams-V2-Web", Some("cdlworker"))?;

    #[cfg(feature = "dev-profiling")]
    let mut requests = 0usize;
    if !remove.is_empty() {
        for chunk in remove.chunks(MAX_SUBSCRIBE_IDS) {
            let body = build_subscription_payload(trouter_uri, false, &[], chunk);
            let _ = send_with_retry(auth, &client, &url, body, Some(extra.clone())).await?;
            #[cfg(feature = "dev-profiling")]
            {
                requests += 1;
            }
        }
    }
    for chunk in add.chunks(MAX_SUBSCRIBE_IDS) {
        let body = build_subscription_payload(trouter_uri, false, chunk, &[]);
        let _ = send_with_retry(auth, &client, &url, body, Some(extra.clone())).await?;
        #[cfg(feature = "dev-profiling")]
        {
            requests += 1;
        }
    }
    presence_profile!(
        info,
        stage = "subscription_delta_finished",
        added_ids = add.len(),
        removed_ids = remove.len(),
        http_requests = requests,
        elapsed_us = started.elapsed().as_micros() as u64,
        "presence subscription delta finished"
    );
    Ok(())
}

/// Registers this desktop endpoint with Unified Presence Service so Teams
/// tracks live availability via Trouter `user.activity` (`"Transport"`) or
/// direct fallback (`"Direct"`).
#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
pub async fn register_endpoint(
    auth: &AuthService,
    endpoint_id: &str,
    activity_reporting: &str,
) -> Result<(), String> {
    #[cfg(feature = "dev-profiling")]
    let started = std::time::Instant::now();
    if endpoint_id.is_empty() {
        presence_profile!(
            warn,
            stage = "endpoint_registration_finished",
            outcome = "missing_endpoint",
            "presence endpoint registration skipped"
        );
        return Err("endpoint_id is empty".into());
    }
    let client = http_client();
    let token = auth
        .access_token(PRESENCE_RESOURCE, PRESENCE_SCOPE)
        .await
        .map_err(|error| error.message)?;
    let headers = presence_pubsub_headers(endpoint_id, "Teams-V2-Desktop", None)?;
    let body = build_endpoint_registration_body(endpoint_id, activity_reporting);
    #[cfg(feature = "dev-profiling")]
    let request_started = std::time::Instant::now();
    let response = client
        .put(ENDPOINTS_URL)
        .bearer_auth(token)
        .header("Origin", TEAMS_ORIGIN)
        .headers(headers)
        .json(&body)
        .send_traced()
        .await;
    let response = match response {
        Ok(response) => response,
        Err(error) => {
            presence_profile!(
                warn,
                stage = "endpoint_registration_http",
                outcome = "network_error",
                elapsed_us = request_started.elapsed().as_micros() as u64,
                "presence endpoint registration request failed"
            );
            return Err(format!("register presence endpoint failed: {error}"));
        }
    };
    presence_profile!(
        debug,
        stage = "endpoint_registration_http",
        http_status = response.status().as_u16(),
        elapsed_us = request_started.elapsed().as_micros() as u64,
        "presence endpoint registration response received"
    );
    if !response.status().is_success() {
        presence_profile!(
            warn,
            stage = "endpoint_registration_finished",
            outcome = "http_error",
            http_status = response.status().as_u16(),
            elapsed_us = started.elapsed().as_micros() as u64,
            "presence endpoint registration rejected"
        );
        return Err(format!(
            "register presence endpoint HTTP {}",
            response.status().as_u16()
        ));
    }
    presence_profile!(
        info,
        stage = "endpoint_registration_finished",
        outcome = "ok",
        elapsed_us = started.elapsed().as_micros() as u64,
        "presence endpoint registration finished"
    );
    if let Ok(mut slot) = active_endpoint_slot().write() {
        *slot = Some(endpoint_id.to_owned());
    }
    Ok(())
}

/// Updates this desktop endpoint's availability/activity via Teams Unified Presence
/// Service (`presence.teams.microsoft.com`), avoiding Graph `Presence.ReadWrite` 403s.
#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
pub async fn set_call_endpoint_presence(
    auth: &AuthService,
    availability: &str,
    activity: &str,
) -> Result<(), String> {
    let endpoint_id = {
        let mut slot = active_endpoint_slot()
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        slot.get_or_insert_with(|| uuid::Uuid::new_v4().to_string())
            .clone()
    };
    let client = http_client();
    let token = auth
        .access_token(PRESENCE_RESOURCE, PRESENCE_SCOPE)
        .await
        .map_err(|error| error.message)?;
    let headers = presence_pubsub_headers(&endpoint_id, "Teams-V2-Desktop", None)?;
    let body = json!({
        "id": endpoint_id,
        "availability": availability,
        "activity": activity,
        "activityReporting": "Transport",
        "deviceType": "Desktop",
    });
    let response = client
        .put(ENDPOINTS_URL)
        .bearer_auth(token)
        .header("Origin", TEAMS_ORIGIN)
        .headers(headers)
        .json(&body)
        .send_traced()
        .await
        .map_err(|error| format!("update call endpoint presence failed: {error}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "Teams presence endpoint returned HTTP {}",
            response.status().as_u16()
        ));
    }
    Ok(())
}

/// Removes this desktop endpoint from UPS on clean shutdown or endpoint rotate.
#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
pub async fn unregister_endpoint(auth: &AuthService, endpoint_id: &str) {
    if endpoint_id.is_empty() {
        return;
    }
    let Ok(token) = auth.access_token(PRESENCE_RESOURCE, PRESENCE_SCOPE).await else {
        return;
    };
    let Ok(headers) = presence_pubsub_headers(endpoint_id, "Teams-V2-Desktop", None) else {
        return;
    };
    #[cfg(feature = "dev-profiling")]
    let started = std::time::Instant::now();
    let result = http_client()
        .delete(format!("{ENDPOINTS_URL}{endpoint_id}"))
        .bearer_auth(token)
        .header("Origin", TEAMS_ORIGIN)
        .headers(headers)
        .send_traced()
        .await;
    #[cfg(feature = "dev-profiling")]
    let outcome = match result.as_ref() {
        Ok(response) if response.status().is_success() => "ok",
        Ok(_) => "http_error",
        Err(_) => "network_error",
    };
    #[cfg(feature = "dev-profiling")]
    let http_status = result
        .as_ref()
        .ok()
        .map(|response| response.status().as_u16())
        .unwrap_or(0);
    presence_profile!(
        debug,
        stage = "endpoint_unregistration_finished",
        outcome,
        http_status,
        elapsed_us = started.elapsed().as_micros() as u64,
        "presence endpoint unregistration finished"
    );
}

/// Direct HTTP activity fallback — used ONLY when Trouter has been offline
/// for more than 120 seconds.
#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
pub async fn report_direct_activity(
    auth: &AuthService,
    endpoint_id: &str,
    is_active: bool,
) -> Result<(), String> {
    let client = http_client();
    let headers = presence_pubsub_headers(endpoint_id, "Teams-V2-Desktop", None)?;
    let body = json!({
        "endpointId": endpoint_id,
        "isActive": is_active,
    });
    #[cfg(feature = "dev-profiling")]
    let started = std::time::Instant::now();
    if let Err(error) =
        send_with_retry(auth, &client, REPORT_ACTIVITY_URL, body, Some(headers)).await
    {
        presence_profile!(
            warn,
            stage = "direct_activity_report_finished",
            outcome = "error",
            elapsed_us = started.elapsed().as_micros() as u64,
            "direct presence activity report failed"
        );
        return Err(error);
    }
    presence_profile!(
        info,
        stage = "direct_activity_report_finished",
        active = is_active,
        outcome = "ok",
        elapsed_us = started.elapsed().as_micros() as u64,
        "direct presence activity report finished"
    );
    Ok(())
}

pub fn build_subscription_payload(
    trouter_uri: &str,
    purge: bool,
    add: &[String],
    remove: &[String],
) -> Value {
    json!({
        "trouterUri": trouter_uri,
        "shouldPurgePreviousSubscriptions": purge,
        "subscriptionsToAdd": add.iter().map(|id| json!({"mri": format!("{ORGID_PREFIX}{id}"), "source": "ups"})).collect::<Vec<_>>(),
        "subscriptionsToRemove": remove.iter().map(|id| json!({"mri": format!("{ORGID_PREFIX}{id}"), "source": "ups"})).collect::<Vec<_>>(),
    })
}

pub fn build_endpoint_registration_body(endpoint_id: &str, activity_reporting: &str) -> Value {
    json!({
        "id": endpoint_id,
        "availability": "Available",
        "activity": "Available",
        "activityReporting": activity_reporting,
        "deviceType": "Desktop",
    })
}

fn presence_pubsub_headers(
    endpoint_id: &str,
    user_agent: &str,
    client_type: Option<&str>,
) -> Result<reqwest::header::HeaderMap, String> {
    let mut extra = reqwest::header::HeaderMap::new();
    extra.insert(
        "x-ms-client-user-agent",
        user_agent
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
    if let Some(ct) = client_type {
        extra.insert(
            "x-ms-client-type",
            ct.parse().map_err(|_| "invalid client type header")?,
        );
    }
    Ok(extra)
}

#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
async fn subscribe_once(
    auth: &AuthService,
    endpoint_id: &str,
    trouter_uri: &str,
    ids: &[String],
) -> Result<(), String> {
    let client = http_client();
    let url = format!("{SUBSCRIBE_URL}{endpoint_id}");
    for (index, chunk) in ids.chunks(MAX_SUBSCRIBE_IDS).enumerate() {
        let body = build_subscription_payload(trouter_uri, index == 0, chunk, &[]);
        let extra = presence_pubsub_headers(endpoint_id, "Teams-V2-Web", Some("cdlworker"))?;
        let _ = send_with_retry(auth, &client, &url, body, Some(extra)).await?;
    }
    Ok(())
}

#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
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
    #[cfg(feature = "dev-profiling")]
    let mut attempts = 0usize;
    loop {
        #[cfg(feature = "dev-profiling")]
        {
            attempts += 1;
        }
        #[cfg(feature = "dev-profiling")]
        let auth_started = std::time::Instant::now();
        let token = if force_refresh {
            force_refresh = false;
            auth.refresh_access_token(PRESENCE_RESOURCE, PRESENCE_SCOPE)
                .await
        } else {
            auth.access_token(PRESENCE_RESOURCE, PRESENCE_SCOPE).await
        }
        .map_err(|error| {
            presence_profile!(
                warn,
                stage = "presence_request_token",
                attempt = attempts,
                outcome = "error",
                error_code = error.code,
                elapsed_us = auth_started.elapsed().as_micros() as u64,
                "presence request token acquisition failed"
            );
            error.message
        })?;
        presence_profile!(
            debug,
            stage = "presence_request_token",
            attempt = attempts,
            forced_refresh = did_refresh,
            elapsed_us = auth_started.elapsed().as_micros() as u64,
            "presence request token acquired"
        );
        let mut request = client
            .post(url)
            .bearer_auth(token)
            .header("Origin", TEAMS_ORIGIN)
            .json(&body);
        if let Some(headers) = &extra_headers {
            request = request.headers(headers.clone());
        }
        #[cfg(feature = "dev-profiling")]
        let request_started = std::time::Instant::now();
        let response = match request.send_traced().await {
            Ok(response) => response,
            Err(_) => {
                presence_profile!(
                    warn,
                    stage = "presence_http_attempt_finished",
                    attempt = attempts,
                    outcome = "network_error",
                    elapsed_us = request_started.elapsed().as_micros() as u64,
                    "presence HTTP request failed"
                );
                return Err("presence request failed".to_owned());
            }
        };
        let status = response.status();
        presence_profile!(
            debug,
            stage = "presence_http_attempt_finished",
            attempt = attempts,
            http_status = status.as_u16(),
            elapsed_us = request_started.elapsed().as_micros() as u64,
            "presence HTTP response received"
        );
        if status.as_u16() == 401 && !did_refresh {
            presence_profile!(
                warn,
                stage = "presence_http_retry",
                attempt = attempts,
                retry = "token_refresh",
                "presence endpoint rejected the current token"
            );
            did_refresh = true;
            force_refresh = true;
            continue;
        }
        if status.as_u16() == 429 && throttle_retries < 3 {
            let retry_after = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<u64>().ok())
                .unwrap_or(2)
                .clamp(1, 30);
            throttle_retries += 1;
            presence_profile!(
                warn,
                stage = "presence_http_retry",
                attempt = attempts,
                retry = "throttled",
                throttle_retry = throttle_retries,
                retry_after_seconds = retry_after,
                "presence endpoint throttled the request"
            );
            tokio::time::sleep(Duration::from_secs(retry_after)).await;
            continue;
        }
        #[cfg(feature = "dev-profiling")]
        let parse_started = std::time::Instant::now();
        let (value, parsed) = match response.json::<Value>().await {
            Ok(value) => (value, true),
            Err(_) => (Value::Null, false),
        };
        presence_profile!(
            debug,
            stage = "presence_response_parse",
            parsed,
            elapsed_us = parse_started.elapsed().as_micros() as u64,
            "presence response body processed"
        );
        if !status.is_success() {
            presence_profile!(
                warn,
                stage = "presence_request_finished",
                outcome = "http_error",
                http_status = status.as_u16(),
                attempts,
                throttle_retries,
                "presence HTTP request failed after retry policy"
            );
            return Err(format!(
                "presence endpoint returned HTTP {}",
                status.as_u16()
            ));
        }
        presence_profile!(
            debug,
            stage = "presence_request_finished",
            outcome = "ok",
            http_status = status.as_u16(),
            attempts,
            throttle_retries,
            "presence HTTP request completed"
        );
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
                last_seen_at: [
                    "lastActiveTime",
                    "lastSeenTime",
                    "lastActivityTime",
                    "lastSeen",
                ]
                .iter()
                .find_map(|key| presence.get(*key).or_else(|| row.get(*key)))
                .and_then(parse_presence_timestamp),
            })
        })
        .collect()
}

fn parse_presence_timestamp(value: &Value) -> Option<u64> {
    if let Some(timestamp) = value.as_u64() {
        return Some(if timestamp < 10_000_000_000 {
            timestamp.saturating_mul(1_000)
        } else {
            timestamp
        });
    }
    let value = value.as_str()?.trim();
    if let Ok(timestamp) = chrono::DateTime::parse_from_rfc3339(value) {
        return Some(timestamp.timestamp_millis().max(0) as u64);
    }
    let timestamp = value.parse::<u64>().ok()?;
    Some(if timestamp < 10_000_000_000 {
        timestamp.saturating_mul(1_000)
    } else {
        timestamp
    })
}

fn http_client() -> reqwest::Client {
    crate::infrastructure::remote::shared_http_client()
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
