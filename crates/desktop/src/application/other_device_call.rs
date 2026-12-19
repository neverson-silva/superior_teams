//! Companion / Other-Device active call detector and state tracker.
//!
//! Mirrors Microsoft Teams' `ActiveCallsOnEndpointsService` &
//! `LiveMeetingStatusBarUserJoinedCallService`:
//! - Cold-start / Trouter reconnect pull from:
//!   `GET https://api.flightproxy.teams.microsoft.com/api/v2/ep/api.userstore.skype.com/api/v1/user/{mri}/conversations?nocache={ms}`
//! - Real-time Trouter push notifications:
//!   `evt: 115` (`ActiveCallStart` / `USER_JOINED_CALL`) and `evt: 116` (`ActiveCallEnd`)
//! - Filtering out any call currently active or being joined in this app instance,
//!   and tracking per-`callId` user dismissal until the remote call ends.

use std::collections::{HashMap, HashSet};

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::auth::AuthService;

const IC3_RESOURCE: &str = "https://ic3.teams.office.com";
const IC3_SCOPE: &str = "Teams.AccessAsUser.All";
const USERSTORE_CONVERSATIONS_BASE: &str =
    "https://api.flightproxy.teams.microsoft.com/api/v2/ep/api.userstore.skype.com/api/v1/user";
const TEAMS_ORIGIN: &str = "https://teams.cloud.microsoft";

pub const EVT_OTHER_DEVICE_CALL_START: i64 = 115;
pub const EVT_OTHER_DEVICE_CALL_END: i64 = 116;

const PATH_SEGMENT_ENCODE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OtherDeviceCall {
    pub call_id: String,
    pub conversation_id: String,
    pub message_id: String,
    pub reply_chain_message_id: Option<String>,
    pub tenant_id: Option<String>,
    pub organizer_id: Option<String>,
    pub meeting_code: Option<String>,
    pub conversation_controller: Option<String>,
    pub call_url: Option<String>,
    pub participants: Vec<String>,
    pub title: String,
    pub is_meeting: bool,
    pub user_join_time: Option<String>,
}

/// Parses a single `UserCallInfo` item returned by `api.userstore.skype.com`
/// or Trouter `evt: 115` / `116`.
///
/// Returns `(correlation_id, ended, Some(info))`. When `ended == true` (e.g.
/// `paActiveCallDetails.activeCallState == false`), callers should remove the entry.
pub fn parse_user_call_info(item: &Value) -> Option<(String, bool, Option<OtherDeviceCall>)> {
    let call_id = item
        .get("correlationId")
        .or_else(|| item.get("callId"))
        .or_else(|| item.get("id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_owned();

    let pa_ended = item
        .pointer("/paActiveCallDetails/activeCallState")
        .and_then(Value::as_bool)
        == Some(false);
    let state_ended = item
        .get("callState")
        .and_then(Value::as_str)
        .is_some_and(|s| {
            s.eq_ignore_ascii_case("ended")
                || s.eq_ignore_ascii_case("disconnected")
                || s.eq_ignore_ascii_case("terminated")
        });
    if pa_ended || state_ended {
        return Some((call_id, true, None));
    }

    let group_ctx = item.get("groupContext");
    let thread_id = group_ctx
        .and_then(|g| g.get("threadId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            item.get("conversationId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_default()
        .to_owned();

    let message_id = group_ctx
        .and_then(|g| g.get("messageId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("0")
        .to_owned();

    let meeting_info = item.get("meetingInfo");
    let tenant_id = meeting_info
        .and_then(|m| m.get("tenantId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let organizer_id = meeting_info
        .and_then(|m| m.get("organizerId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let reply_chain_message_id = meeting_info
        .and_then(|m| m.get("replyChainMessageId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "0")
        .map(str::to_owned);

    let meeting_code = item
        .pointer("/meetingData/meetingCode")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let conversation_controller = item
        .get("conversationController")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let call_url = item
        .get("callUrl")
        .or_else(|| item.get("meetingJoinUrl"))
        .or_else(|| item.pointer("/meetingData/meetingUrl"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let participants = item
        .get("participants")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|p| {
                    p.as_str()
                        .or_else(|| p.get("id").and_then(Value::as_str))
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let title = item
        .get("subject")
        .or_else(|| item.pointer("/meetingInfo/subject"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_default()
        .to_owned();

    let user_join_time = item
        .get("userJoinTime")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    // Scheduled / channel / meetup-join calls have `meetingInfo`, `meetingData`,
    // or a `19:meeting_*` thread; 1:1 / group chat calls do not.
    let is_meeting = tenant_id.is_some()
        || organizer_id.is_some()
        || meeting_code.is_some()
        || crate::domain::message::is_meeting_chat_id(&thread_id)
        || (group_ctx.is_some() && message_id != "0");

    Some((
        call_id.clone(),
        false,
        Some(OtherDeviceCall {
            call_id,
            conversation_id: thread_id,
            message_id,
            reply_chain_message_id,
            tenant_id,
            organizer_id,
            meeting_code,
            conversation_controller,
            call_url,
            participants,
            title,
            is_meeting,
            user_join_time,
        }),
    ))
}

/// Normalizes a user identifier (`oid` or `8:orgid:oid`) into `8:orgid:<oid>`
/// expected by `api.userstore.skype.com`.
pub fn normalize_skype_mri(user_id: &str) -> Option<String> {
    let trimmed = user_id.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("8:") {
        Some(trimmed.to_owned())
    } else {
        Some(format!("8:orgid:{trimmed}"))
    }
}

/// Builds a canonical `teams.microsoft.com/l/meetup-join/...` URL or returns the
/// original `call_url` when joining a meeting/call active on another device.
pub fn join_url_for_other_device_call(call: &OtherDeviceCall) -> Option<String> {
    if let Some(url) = call.call_url.as_deref()
        && crate::infrastructure::remote::meeting_protocol::target_from_join_url(url).is_some()
    {
        return Some(url.to_owned());
    }
    if !call.conversation_id.is_empty()
        && let (Some(tenant), Some(organizer)) = (&call.tenant_id, &call.organizer_id)
    {
        let encoded_thread =
            utf8_percent_encode(&call.conversation_id, PATH_SEGMENT_ENCODE).to_string();
        let msg = if call.message_id.is_empty() {
            "0"
        } else {
            &call.message_id
        };
        let mut ctx = serde_json::json!({
            "Tid": tenant,
            "Oid": organizer,
        });
        if let Some(reply_chain) = &call.reply_chain_message_id
            && reply_chain != "0"
        {
            ctx["MessageId"] = Value::String(reply_chain.clone());
        }
        let encoded_ctx = utf8_percent_encode(&ctx.to_string(), PATH_SEGMENT_ENCODE).to_string();
        return Some(format!(
            "https://teams.microsoft.com/l/meetup-join/{encoded_thread}/{msg}?context={encoded_ctx}"
        ));
    }
    if !call.conversation_id.is_empty() {
        let encoded_thread =
            utf8_percent_encode(&call.conversation_id, PATH_SEGMENT_ENCODE).to_string();
        let msg = if call.message_id.is_empty() {
            "0"
        } else {
            &call.message_id
        };
        return Some(format!(
            "https://teams.microsoft.com/l/meetup-join/{encoded_thread}/{msg}"
        ));
    }
    call.conversation_controller.clone()
}

/// Optional serialized override metadata passed into `join_meeting` so calls
/// with a `conversationController` (or missing public `context` URL params) can
/// still route directly to the live Teams call controller.
pub fn meeting_data_json_for_other_device_call(call: &OtherDeviceCall) -> String {
    let mut map = serde_json::Map::new();
    if let Some(code) = &call.meeting_code {
        map.insert("meetingCode".into(), Value::String(code.clone()));
    }
    if let Some(controller) = &call.conversation_controller {
        map.insert(
            "_conversationController".into(),
            Value::String(controller.clone()),
        );
    }
    if !call.conversation_id.is_empty() {
        map.insert(
            "_threadId".into(),
            Value::String(call.conversation_id.clone()),
        );
    }
    if !call.message_id.is_empty() {
        map.insert("_messageId".into(), Value::String(call.message_id.clone()));
    }
    if let Some(tenant) = &call.tenant_id {
        map.insert("_tenantId".into(), Value::String(tenant.clone()));
    }
    if let Some(organizer) = &call.organizer_id {
        map.insert("_organizerId".into(), Value::String(organizer.clone()));
    }
    Value::Object(map).to_string()
}

/// Fetches currently active calls across user's other endpoints from Skype
/// UserCallStore (`api.userstore.skype.com`).
#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
pub async fn fetch_active_calls_from_userstore(
    auth: &AuthService,
    http: &reqwest::Client,
    my_mri: &str,
) -> Result<Vec<Value>, String> {
    let Some(mri) = normalize_skype_mri(my_mri) else {
        return Ok(Vec::new());
    };
    let encoded_mri = utf8_percent_encode(&mri, PATH_SEGMENT_ENCODE).to_string();
    let nocache = chrono::Utc::now().timestamp_millis();
    let url =
        format!("{USERSTORE_CONVERSATIONS_BASE}/{encoded_mri}/conversations?nocache={nocache}");
    let mut token = auth
        .access_token(IC3_RESOURCE, IC3_SCOPE)
        .await
        .map_err(|e| e.message)?;

    for attempt in 0..2 {
        let resp = http
            .get(&url)
            .bearer_auth(&token)
            .header("X-MS-Migration", "True")
            .header("Origin", TEAMS_ORIGIN)
            .header("Accept", "application/json")
            .send()
            .await
            .map_err(|e| e.to_string())?;
        let status = resp.status();
        if status.as_u16() == 404 {
            tracing::info!(
                target: "superior_teams::other_device_call",
                event = "userstore_http_response",
                status = 404,
                shape = "not_found",
                items = 0,
            );
            return Ok(Vec::new());
        }
        if attempt == 0
            && let Some(refreshed) = auth
                .retry_token_for_http_challenge(status, resp.headers(), IC3_RESOURCE, IC3_SCOPE)
                .await
                .map_err(|e| e.message)?
        {
            token = refreshed;
            continue;
        }
        if !status.is_success() {
            auth.note_unrecovered_auth_status(status);
            return Err(format!("userstore HTTP {}", status.as_u16()));
        }
        let val: Value = resp.json().await.map_err(|e| e.to_string())?;
        if let Some(arr) = val.as_array() {
            tracing::info!(
                target: "superior_teams::other_device_call",
                event = "userstore_http_response",
                status = status.as_u16(),
                shape = "array",
                items = arr.len(),
            );
            return Ok(arr.clone());
        }
        if let Some(arr) = val
            .get("conversations")
            .or_else(|| val.get("activeCalls"))
            .or_else(|| val.get("calls"))
            .or_else(|| val.get("value"))
            .and_then(Value::as_array)
        {
            tracing::info!(
                target: "superior_teams::other_device_call",
                event = "userstore_http_response",
                status = status.as_u16(),
                shape = "object_array",
                items = arr.len(),
            );
            return Ok(arr.clone());
        }
        let keys = val
            .as_object()
            .map(|obj| obj.keys().cloned().collect::<Vec<_>>().join(","))
            .unwrap_or_default();
        tracing::warn!(
            target: "superior_teams::other_device_call",
            event = "userstore_http_response",
            status = status.as_u16(),
            shape = "unrecognized",
            keys = %keys,
            items = 0,
        );
        return Ok(Vec::new());
    }
    Ok(Vec::new())
}

#[derive(Default, Debug)]
pub struct OtherDeviceCallTracker {
    calls: HashMap<String, OtherDeviceCall>,
    order: Vec<String>,
    dismissed_call_ids: HashSet<String>,
    local_active_threads: HashSet<String>,
    local_active_join_urls: HashSet<String>,
}

impl OtherDeviceCallTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.calls.is_empty()
    }

    /// Replaces the full active-call table from a `UserCallStoreRegistry` fetch.
    /// Returns `true` if the visible banner call changed.
    pub fn replace_from_call_store(&mut self, items: &[Value]) -> bool {
        let before = self.current_banner_call();
        let mut next_calls = HashMap::new();
        let mut next_order = Vec::new();
        for item in items {
            if let Some((call_id, ended, Some(info))) = parse_user_call_info(item)
                && !ended
            {
                if let Some(existing) = self.calls.get(&call_id)
                    && info.title.is_empty()
                    && !existing.title.is_empty()
                {
                    let mut merged = info;
                    merged.title = existing.title.clone();
                    next_calls.insert(call_id.clone(), merged);
                } else {
                    next_calls.insert(call_id.clone(), info);
                }
                next_order.push(call_id);
            }
        }
        self.dismissed_call_ids
            .retain(|id| next_calls.contains_key(id));
        self.calls = next_calls;
        self.order = next_order;
        self.current_banner_call() != before
    }

    /// Applies an incoming `evt: 115` (`ActiveCallStart`) or `evt: 116` (`ActiveCallEnd`) payload.
    /// Returns `true` if the visible banner call changed.
    pub fn apply_push(&mut self, evt: i64, payload: &Value) -> bool {
        let before = self.current_banner_call();
        match evt {
            EVT_OTHER_DEVICE_CALL_START => {
                if let Some((call_id, ended, maybe_info)) = parse_user_call_info(payload) {
                    if ended {
                        self.calls.remove(&call_id);
                        self.order.retain(|id| id != &call_id);
                        self.dismissed_call_ids.remove(&call_id);
                    } else if let Some(mut info) = maybe_info {
                        if let Some(existing) = self.calls.get(&call_id)
                            && info.title.is_empty()
                            && !existing.title.is_empty()
                        {
                            info.title = existing.title.clone();
                        }
                        self.calls.insert(call_id.clone(), info);
                        self.order.retain(|id| id != &call_id);
                        self.order.push(call_id);
                    }
                }
            }
            EVT_OTHER_DEVICE_CALL_END => {
                if let Some(call_id) = payload
                    .get("correlationId")
                    .or_else(|| payload.get("callId"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    self.calls.remove(call_id);
                    self.order.retain(|id| id != call_id);
                    self.dismissed_call_ids.remove(call_id);
                }
            }
            _ => {}
        }
        self.current_banner_call() != before
    }

    pub fn update_title(&mut self, call_id: &str, title: String, is_meeting: Option<bool>) -> bool {
        let before = self.current_banner_call();
        if let Some(call) = self.calls.get_mut(call_id) {
            call.title = title;
            if let Some(meeting) = is_meeting {
                call.is_meeting = meeting;
            }
        }
        self.current_banner_call() != before
    }

    pub fn dismiss(&mut self, call_id: &str) -> bool {
        let before = self.current_banner_call();
        self.dismissed_call_ids.insert(call_id.to_owned());
        self.current_banner_call() != before
    }

    /// Marks the currently active/joining local meeting coordinates so the banner
    /// hides immediately once the user starts joining on this endpoint.
    pub fn set_local_active(&mut self, join_url: Option<&str>, thread_id: Option<&str>) -> bool {
        let before = self.current_banner_call();
        self.local_active_threads.clear();
        self.local_active_join_urls.clear();
        if let Some(url) = join_url.map(str::trim).filter(|s| !s.is_empty()) {
            self.local_active_join_urls.insert(url.to_owned());
            if let Some(target) =
                crate::infrastructure::remote::meeting_protocol::target_from_join_url(url)
                && let Some(thread) = target.thread_id
            {
                self.local_active_threads.insert(thread);
            }
        }
        if let Some(thread) = thread_id.map(str::trim).filter(|s| !s.is_empty()) {
            self.local_active_threads.insert(thread.to_owned());
        }
        self.current_banner_call() != before
    }

    fn is_local_call(&self, call: &OtherDeviceCall) -> bool {
        if !call.conversation_id.is_empty()
            && self.local_active_threads.contains(&call.conversation_id)
        {
            return true;
        }
        if let Some(url) = &call.call_url
            && self.local_active_join_urls.contains(url)
        {
            return true;
        }
        false
    }

    pub fn current_banner_call(&self) -> Option<OtherDeviceCall> {
        self.order.iter().rev().find_map(|id| {
            let call = self.calls.get(id)?;
            if self.dismissed_call_ids.contains(id) || self.is_local_call(call) {
                return None;
            }
            Some(call.clone())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_evt_115_meeting_and_hides_on_evt_116() {
        let mut tracker = OtherDeviceCallTracker::new();
        let evt115 = json!({
            "correlationId": "call-abc-123",
            "userJoinTime": "2026-12-12T12:00:00Z",
            "groupContext": {
                "threadId": "19:meeting_xyz@thread.v2",
                "messageId": "1797070000"
            },
            "meetingInfo": {
                "organizerId": "11111111-2222-3333-4444-555555555555",
                "tenantId": "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee",
                "replyChainMessageId": "1797070000"
            }
        });
        assert!(tracker.apply_push(EVT_OTHER_DEVICE_CALL_START, &evt115));
        let banner = tracker.current_banner_call().expect("banner active");
        assert_eq!(banner.call_id, "call-abc-123");
        assert!(banner.is_meeting);
        let url = join_url_for_other_device_call(&banner).expect("meetup join url");
        assert!(url.starts_with("https://teams.microsoft.com/l/meetup-join/"));
        assert!(
            crate::infrastructure::remote::meeting_protocol::target_from_join_url(&url).is_some()
        );

        let evt116 = json!({ "correlationId": "call-abc-123" });
        assert!(tracker.apply_push(EVT_OTHER_DEVICE_CALL_END, &evt116));
        assert!(tracker.current_banner_call().is_none());
    }

    #[test]
    fn hides_banner_when_same_meeting_is_active_locally_or_dismissed() {
        let mut tracker = OtherDeviceCallTracker::new();
        let call = json!({
            "correlationId": "call-1",
            "groupContext": {
                "threadId": "19:meeting_local@thread.v2",
                "messageId": "0"
            },
            "meetingInfo": {
                "organizerId": "11111111-2222-3333-4444-555555555555",
                "tenantId": "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"
            }
        });
        assert!(tracker.replace_from_call_store(&[call]));
        assert!(tracker.current_banner_call().is_some());

        // Local join suppresses banner.
        assert!(tracker.set_local_active(None, Some("19:meeting_local@thread.v2")));
        assert!(tracker.current_banner_call().is_none());

        // Leaving restores banner unless dismissed.
        assert!(tracker.set_local_active(None, None));
        assert!(tracker.current_banner_call().is_some());
        assert!(tracker.dismiss("call-1"));
        assert!(tracker.current_banner_call().is_none());
    }

    #[test]
    fn parses_one_to_one_call_without_group_context() {
        let mut tracker = OtherDeviceCallTracker::new();
        let one_to_one = json!({
            "correlationId": "call-p2p-1",
            "conversationId": "19:user1_user2@unq.gbl.spaces",
            "conversationController": "https://cc.skype.com/cc/v1/123",
            "participants": ["8:orgid:user1", "8:orgid:user2"]
        });
        assert!(tracker.apply_push(EVT_OTHER_DEVICE_CALL_START, &one_to_one));
        let banner = tracker.current_banner_call().expect("p2p banner");
        assert!(!banner.is_meeting);
        assert_eq!(
            banner.conversation_controller.as_deref(),
            Some("https://cc.skype.com/cc/v1/123")
        );
    }

    #[test]
    fn parses_call_id_fallback_and_ignores_terminated_calls() {
        let mut tracker = OtherDeviceCallTracker::new();
        let active = json!({
            "callId": "call-fallback-1",
            "conversationId": "19:meeting_abc@thread.v2",
            "callState": "connected"
        });
        let terminated = json!({
            "callId": "call-fallback-2",
            "conversationId": "19:meeting_old@thread.v2",
            "callState": "terminated"
        });
        assert!(tracker.replace_from_call_store(&[active, terminated]));
        let banner = tracker.current_banner_call().expect("active call banner");
        assert_eq!(banner.call_id, "call-fallback-1");
    }
}
