//! Event-driven monitor for scheduled meetings that have become live/active.
//!
//! Startup and reconnect reconciliation checks only calendar entries whose
//! scheduled interval contains the current time. Trouter push frames
//! (`Event/Call`, `Signal/Flamingo`, `ThreadActivity/MemberJoined`,
//! `ThreadUpdate`) keep those snapshots current between reconciliations by
//! validating `awareness_conversationLiveState` on `19:meeting_*@thread.v2`.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::auth::AuthService;
use crate::domain::{calendar::CalendarRange, message::is_meeting_chat_id};

const IC3_RESOURCE: &str = "https://ic3.teams.office.com";
const IC3_SCOPE: &str = "Teams.AccessAsUser.All";
const TEAMS_ORIGIN: &str = "https://teams.cloud.microsoft";
const CALENDAR_LOOKUP_LIMIT: usize = 8;
const CALENDAR_LOOKUP_CONCURRENCY: usize = 4;

struct CalendarMeetingCandidate {
    thread_id: String,
    title: String,
    join_url: Option<String>,
    starts_at_ms: i64,
}

#[derive(Default)]
pub struct CalendarLiveMeetingSnapshot {
    pub meetings: Vec<LiveMeetingInfo>,
    pub lookups_attempted: usize,
    pub lookups_failed: usize,
    pub complete: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveMeetingInfo {
    pub thread_id: String,
    pub title: String,
    pub status: String,
    pub participant_count: Option<u32>,
    pub join_url: Option<String>,
    pub expires_at_ms: i64,
}

impl LiveMeetingInfo {
    pub fn is_active(&self, now_ms: i64) -> bool {
        self.status.eq_ignore_ascii_case("Active") && self.expires_at_ms > now_ms
    }
}

/// Parses `awareness_conversationLiveState*` from a ChatSvc conversation JSON
/// response (`GET /api/chatsvc/{region}/v1/users/ME/conversations/{thread}?view=msnp24Equivalent`).
pub fn parse_awareness_live_state(
    thread_id: &str,
    conversation_json: &Value,
    now_ms: i64,
) -> Option<LiveMeetingInfo> {
    let title = conversation_json
        .pointer("/threadProperties/topic")
        .and_then(Value::as_str)
        .or_else(|| {
            conversation_json
                .pointer("/properties/topic")
                .and_then(Value::as_str)
        })
        .unwrap_or("Reunião")
        .to_owned();
    let join_url = conversation_json
        .pointer("/threadProperties/joinUrl")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            conversation_json
                .pointer("/threadProperties/meeting")
                .and_then(Value::as_str)
                .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
                .and_then(|v| {
                    v.get("joinUrl")
                        .or_else(|| v.get("joinWebUrl"))
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                })
        });

    let sources = [
        conversation_json
            .get("properties")
            .and_then(Value::as_object),
        conversation_json
            .get("threadProperties")
            .and_then(Value::as_object),
    ];

    for map in sources.into_iter().flatten() {
        for (key, val) in map {
            if !key.starts_with("awareness_conversationLiveState") {
                continue;
            }
            let parsed_val: Value = match val {
                Value::String(raw) => serde_json::from_str(raw).unwrap_or(Value::Null),
                other => other.clone(),
            };
            let status = parsed_val
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !status.eq_ignore_ascii_case("Active") {
                continue;
            }
            let expires_at_ms = parsed_val
                .get("expiration")
                .and_then(parse_timestamp_ms)
                .unwrap_or(now_ms + 30 * 60 * 1000);
            if expires_at_ms <= now_ms {
                continue;
            }
            let participant_count = parsed_val
                .get("participantCount")
                .or_else(|| parsed_val.get("activeParticipants"))
                .and_then(Value::as_u64)
                .map(|n| n as u32);
            return Some(LiveMeetingInfo {
                thread_id: thread_id.to_owned(),
                title,
                status: "Active".to_owned(),
                participant_count,
                join_url,
                expires_at_ms,
            });
        }
    }
    None
}

fn parse_timestamp_ms(val: &Value) -> Option<i64> {
    if let Some(n) = val.as_i64() {
        return Some(if n < 10_000_000_000 { n * 1000 } else { n });
    }
    let s = val.as_str()?;
    if let Ok(n) = s.parse::<i64>() {
        return Some(if n < 10_000_000_000 { n * 1000 } else { n });
    }
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|dt| dt.with_timezone(&Utc).timestamp_millis())
}

/// Fetches a single meeting conversation snapshot on demand when triggered by
/// a Trouter push event (never called on a timer).
#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
pub async fn fetch_live_meeting_state(
    auth: &AuthService,
    http: &reqwest::Client,
    mt_region: &str,
    thread_id: &str,
) -> Result<Option<LiveMeetingInfo>, String> {
    let token = auth
        .access_token(IC3_RESOURCE, IC3_SCOPE)
        .await
        .map_err(|e| e.message)?;
    let encoded_thread = thread_id.replace(':', "%3A").replace('@', "%40");
    let url = format!(
        "https://teams.cloud.microsoft/api/chatsvc/{mt_region}/v1/users/ME/conversations/{encoded_thread}?view=msnp24Equivalent"
    );
    fetch_live_meeting_state_from_url(http, &token, &url, thread_id).await
}

#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
pub async fn fetch_live_meeting_state_from_url(
    http: &reqwest::Client,
    ic3_token: &str,
    url: &str,
    thread_id: &str,
) -> Result<Option<LiveMeetingInfo>, String> {
    let response = http
        .get(url)
        .bearer_auth(ic3_token)
        .header("Origin", TEAMS_ORIGIN)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| format!("live meeting lookup failed: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("live meeting HTTP {}", response.status().as_u16()));
    }
    let body: Value = response
        .json()
        .await
        .map_err(|e| format!("live meeting invalid JSON: {e}"))?;
    let now_ms = Utc::now().timestamp_millis();
    Ok(parse_awareness_live_state(thread_id, &body, now_ms))
}

/// Revalidates scheduled meetings that overlap `now` against Teams' live
/// conversation state. This is the cold-start/reconnect counterpart to the
/// Trouter-driven updates handled by [`LiveMeetingMonitor`].
pub async fn reconcile_calendar_snapshot(
    auth: &AuthService,
    http: &reqwest::Client,
    mt_region: &str,
    calendar: &CalendarRange,
    monitor: &tokio::sync::Mutex<LiveMeetingMonitor>,
    now_ms: i64,
) -> CalendarLiveMeetingSnapshot {
    let candidates = in_progress_meeting_candidates(calendar, now_ms);
    let candidates = {
        let mut monitor = monitor.lock().await;
        candidates
            .into_iter()
            .filter(|candidate| monitor.begin_lookup(&candidate.thread_id))
            .collect::<Vec<_>>()
    };
    let lookups_attempted = candidates.len();
    let auth = auth.clone();
    let http = http.clone();
    let mt_region = mt_region.to_owned();
    let results = futures_util::stream::iter(candidates.into_iter().map(|candidate| {
        let auth = auth.clone();
        let http = http.clone();
        let mt_region = mt_region.clone();
        async move {
            let result =
                fetch_live_meeting_state(&auth, &http, &mt_region, &candidate.thread_id).await;
            (candidate, result)
        }
    }))
    .buffer_unordered(CALENDAR_LOOKUP_CONCURRENCY)
    .collect::<Vec<_>>()
    .await;

    let mut lookups_failed = 0;
    for (candidate, result) in results {
        let mut monitor = monitor.lock().await;
        match result {
            Ok(mut state) => {
                if let Some(info) = state.as_mut() {
                    if crate::domain::calendar::calendar_event_title_needs_fallback(&info.title)
                        || info.title == "Reunião"
                    {
                        info.title.clone_from(&candidate.title);
                    }
                    if info.join_url.as_deref().is_none_or(str::is_empty) {
                        info.join_url.clone_from(&candidate.join_url);
                    }
                }
                monitor.complete_lookup(&candidate.thread_id, state, now_ms);
            }
            Err(_) => {
                monitor.cancel_lookup(&candidate.thread_id);
                lookups_failed += 1;
            }
        }
    }

    let monitor = monitor.lock().await;
    CalendarLiveMeetingSnapshot {
        meetings: monitor.active_meetings(Utc::now().timestamp_millis()),
        lookups_attempted,
        lookups_failed,
        complete: !monitor.has_lookups_in_flight(),
    }
}

fn in_progress_meeting_candidates(
    calendar: &CalendarRange,
    now_ms: i64,
) -> Vec<CalendarMeetingCandidate> {
    let mut candidates = calendar
        .events
        .iter()
        .filter_map(|event| {
            if event.cancelled
                || event.all_day
                || (!event.is_online_meeting && event.join_url.is_none())
            {
                return None;
            }
            let starts_at_ms = chrono::DateTime::parse_from_rfc3339(&event.starts_at)
                .ok()?
                .timestamp_millis();
            let ends_at_ms = chrono::DateTime::parse_from_rfc3339(&event.ends_at)
                .ok()?
                .timestamp_millis();
            if starts_at_ms > now_ms || ends_at_ms <= now_ms {
                return None;
            }

            let join_url = event
                .join_url
                .as_deref()
                .map(str::trim)
                .filter(|url| !url.is_empty())
                .map(str::to_owned);
            let thread_id = event
                .thread_id
                .as_deref()
                .map(str::trim)
                .filter(|thread_id| !thread_id.is_empty())
                .map(str::to_owned)
                .or_else(|| {
                    join_url
                        .as_deref()
                        .and_then(
                            crate::infrastructure::remote::meeting_protocol::target_from_join_url,
                        )
                        .and_then(|target| target.thread_id)
                })?;
            if !is_meeting_chat_id(&thread_id) {
                return None;
            }

            let title =
                if crate::domain::calendar::calendar_event_title_needs_fallback(&event.title) {
                    "Reunião".to_owned()
                } else {
                    event.title.clone()
                };
            Some(CalendarMeetingCandidate {
                thread_id,
                title,
                join_url,
                starts_at_ms,
            })
        })
        .collect::<Vec<_>>();
    candidates.sort_by_key(|candidate| candidate.starts_at_ms);
    let mut seen = HashSet::new();
    candidates.retain(|candidate| seen.insert(candidate.thread_id.clone()));
    candidates.truncate(CALENDAR_LOOKUP_LIMIT);
    candidates
}

/// Tracks active live meetings without polling; pruned on updates and reads.
#[derive(Default)]
pub struct LiveMeetingMonitor {
    active: HashMap<String, LiveMeetingInfo>,
    lookups_in_flight: HashSet<String>,
}

impl LiveMeetingMonitor {
    pub fn new() -> Self {
        Self::default()
    }

    /// Updates state for `thread_id`. Returns `Some(info)` ONLY on transition
    /// from inactive → active (so the UI shows the "Reunião iniciada" banner once).
    pub fn update(
        &mut self,
        thread_id: &str,
        state: Option<LiveMeetingInfo>,
        now_ms: i64,
    ) -> Option<LiveMeetingInfo> {
        self.lookups_in_flight.remove(thread_id);
        self.prune_expired(now_ms);
        match state {
            Some(info) if info.is_active(now_ms) => {
                let newly_started = !self.active.contains_key(thread_id);
                self.active.insert(thread_id.to_owned(), info.clone());
                newly_started.then_some(info)
            }
            _ => {
                self.active.remove(thread_id);
                None
            }
        }
    }

    pub fn begin_lookup(&mut self, thread_id: &str) -> bool {
        self.lookups_in_flight.insert(thread_id.to_owned())
    }

    pub fn cancel_lookup(&mut self, thread_id: &str) {
        self.lookups_in_flight.remove(thread_id);
    }

    pub fn complete_lookup(
        &mut self,
        thread_id: &str,
        state: Option<LiveMeetingInfo>,
        now_ms: i64,
    ) -> Option<LiveMeetingInfo> {
        self.update(thread_id, state, now_ms)
    }

    pub fn has_lookups_in_flight(&self) -> bool {
        !self.lookups_in_flight.is_empty()
    }

    pub fn prune_expired(&mut self, now_ms: i64) {
        self.active.retain(|_, info| info.is_active(now_ms));
    }

    pub fn active_meetings(&self, now_ms: i64) -> Vec<LiveMeetingInfo> {
        self.active
            .values()
            .filter(|info| info.is_active(now_ms))
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_active_awareness_live_state_and_emits_transition_once() {
        let now_ms = 1_700_000_000_000i64;
        let payload = json!({
            "threadProperties": {
                "topic": "Sprint Review",
                "joinUrl": "https://teams.microsoft.com/l/meetup-join/19%3ameeting_1"
            },
            "properties": {
                "awareness_conversationLiveState_v1": json!({
                    "status": "Active",
                    "expiration": now_ms + 600_000,
                    "participantCount": 4
                }).to_string()
            }
        });

        let info = parse_awareness_live_state("19:meeting_1@thread.v2", &payload, now_ms)
            .expect("active meeting parsed");
        assert_eq!(info.title, "Sprint Review");
        assert_eq!(info.participant_count, Some(4));

        let mut monitor = LiveMeetingMonitor::new();
        // First transition fires notification
        assert!(
            monitor
                .update("19:meeting_1@thread.v2", Some(info.clone()), now_ms)
                .is_some()
        );
        // Duplicate active update does not spam banner
        assert!(
            monitor
                .update("19:meeting_1@thread.v2", Some(info), now_ms + 1_000)
                .is_none()
        );
        assert_eq!(monitor.active_meetings(now_ms + 2_000).len(), 1);
        // Expiration clears automatically
        assert!(monitor.active_meetings(now_ms + 700_000).is_empty());
    }

    #[test]
    fn ignores_inactive_or_expired_live_state() {
        let now_ms = 1_700_000_000_000i64;
        let ended = json!({
            "properties": {
                "awareness_conversationLiveState": {
                    "status": "Ended",
                    "expiration": now_ms + 600_000
                }
            }
        });
        assert!(parse_awareness_live_state("19:meeting_2@thread.v2", &ended, now_ms).is_none());

        let expired = json!({
            "properties": {
                "awareness_conversationLiveState": {
                    "status": "Active",
                    "expiration": now_ms - 1_000
                }
            }
        });
        assert!(parse_awareness_live_state("19:meeting_2@thread.v2", &expired, now_ms).is_none());
    }

    #[test]
    fn extracts_join_url_from_nested_thread_properties_meeting_json() {
        let now_ms = 1_700_000_000_000i64;
        let payload = json!({
            "threadProperties": {
                "topic": "Design Sync",
                "meeting": r#"{"joinUrl":"https://teams.microsoft.com/l/meetup-join/19%3ameeting_nested/0"}"#
            },
            "properties": {
                "awareness_conversationLiveState": {
                    "status": "Active",
                    "expiration": now_ms + 600_000,
                    "participantCount": 3
                }
            }
        });
        let info = parse_awareness_live_state("19:meeting_nested@thread.v2", &payload, now_ms)
            .expect("live state with nested meeting joinUrl");
        assert_eq!(
            info.join_url.as_deref(),
            Some("https://teams.microsoft.com/l/meetup-join/19%3ameeting_nested/0")
        );
        assert_eq!(info.participant_count, Some(3));
    }
}
