//! Incoming call push decoder, FlightProxy attach/ringing/decline client,
//! callAgent/* callback classifier, and ringing state machine.
//!
//! 100% cross-platform pure Rust — implements the Trouter `evt: 107 / 109`
//! (`EVT_TEAMS_CALL` / `EVT_GROUP_VIDEO_CALL`) push flow observed in
//! `libSlimCoreWebview2` and Teams Web clients.

use std::{
    collections::HashMap,
    io::Read,
    time::{Duration, Instant},
};

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use flate2::read::{GzDecoder, ZlibDecoder};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::auth::AuthService;

pub const EVT_TEAMS_CALL: i64 = 107;
pub const EVT_GROUP_VIDEO_CALL: i64 = 109;
pub const RING_TIMEOUT: Duration = Duration::from_secs(30);
pub const SEEN_DEDUPE_WINDOW: Duration = Duration::from_secs(120);

const IC3_RESOURCE: &str = "https://ic3.teams.office.com";
const IC3_SCOPE: &str = "Teams.AccessAsUser.All";
const FLIGHTPROXY_EP_ROOT: &str = "https://api.flightproxy.teams.microsoft.com/api/v2/ep";
const TEAMS_ORIGIN: &str = "https://teams.cloud.microsoft";
const MAX_INFLATED_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncomingCallNotification {
    pub evt: i64,
    pub call_id: String,
    pub participant_id: String,
    pub caller_mri: String,
    pub caller_name: String,
    pub is_group_or_meeting: bool,
    pub subject: String,
    pub thread_id: Option<String>,
    pub offered_modalities: Vec<String>,
    pub attach_url: String,
    pub conversation_controller_url: Option<String>,
    pub sdp_offer_blob: Option<String>,
    pub received_at_ms: u64,
}

impl IncomingCallNotification {
    pub fn has_video_offer(&self) -> bool {
        self.offered_modalities
            .iter()
            .any(|m| m.eq_ignore_ascii_case("video"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttachedCallLinks {
    pub progress_url: Option<String>,
    pub acceptance_url: Option<String>,
    pub call_leg_url: Option<String>,
    pub media_answer_url: Option<String>,
    pub end_url: Option<String>,
    pub callback_tag: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RingEndReason {
    CallerCancelled,
    AcceptedElsewhere { by: Option<String> },
    Rejected,
    AcceptedLocally,
    TimedOut,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActiveRingEvent {
    Ringing(IncomingCallNotification),
    Ended {
        call_id: String,
        reason: RingEndReason,
    },
}

/// Decodes a Trouter `3:::` push body carrying `"evt": 107 | 109` and `gp`
/// (base64 JSON) or `cp` (base64 + zlib/gzip JSON).
pub fn decode_incoming_call_push(
    body: &Value,
    received_at_ms: u64,
) -> Option<IncomingCallNotification> {
    let evt = body.get("evt").and_then(Value::as_i64)?;
    if evt != EVT_TEAMS_CALL && evt != EVT_GROUP_VIDEO_CALL {
        return None;
    }

    let inner = decode_push_envelope(body)?;
    let call_notif = inner
        .get("callNotification")
        .or_else(|| inner.get("callInvitation"))?;

    let debug_content = inner
        .get("debugContent")
        .or_else(|| call_notif.get("debugContent"));
    let call_id = debug_content
        .and_then(|d| d.get("callId"))
        .and_then(Value::as_str)
        .or_else(|| call_notif.get("callId").and_then(Value::as_str))
        .or_else(|| body.get("id").and_then(Value::as_str))
        .map(str::to_owned)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());

    let participant_id = call_notif
        .pointer("/to/participantId")
        .and_then(Value::as_str)
        .or_else(|| {
            debug_content
                .and_then(|d| d.get("participantId"))
                .and_then(Value::as_str)
        })
        .unwrap_or_default()
        .to_owned();

    let caller_mri = call_notif
        .pointer("/from/id")
        .and_then(Value::as_str)
        .or_else(|| call_notif.get("from").and_then(Value::as_str))
        .unwrap_or_default()
        .to_owned();

    let caller_name = call_notif
        .pointer("/from/displayName")
        .and_then(Value::as_str)
        .or_else(|| call_notif.get("displayName").and_then(Value::as_str))
        .or_else(|| {
            inner
                .pointer("/conversationInvitation/organizerName")
                .and_then(Value::as_str)
        })
        .unwrap_or("Chamada recebida")
        .to_owned();

    let conv_inv = inner.get("conversationInvitation");
    let is_multi_party = conv_inv
        .and_then(|c| c.get("isMultiParty"))
        .and_then(Value::as_bool)
        .unwrap_or(evt == EVT_GROUP_VIDEO_CALL);

    let subject = conv_inv
        .and_then(|c| c.get("subject"))
        .and_then(Value::as_str)
        .or_else(|| call_notif.get("subject").and_then(Value::as_str))
        .unwrap_or_default()
        .to_owned();

    let thread_id = inner
        .pointer("/groupChat/threadId")
        .and_then(Value::as_str)
        .or_else(|| {
            conv_inv
                .and_then(|c| c.get("threadId"))
                .and_then(Value::as_str)
        })
        .map(str::to_owned)
        .filter(|s| !s.is_empty());

    let offered_modalities = call_notif
        .get("callModalities")
        .or_else(|| call_notif.get("modalities"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| vec!["Audio".to_owned()]);

    let attach_url = call_notif
        .pointer("/links/attach")
        .and_then(Value::as_str)
        .or_else(|| {
            call_notif
                .pointer("/links/acceptance")
                .and_then(Value::as_str)
        })
        .unwrap_or_default()
        .to_owned();

    let conversation_controller_url = conv_inv
        .and_then(|c| c.get("conversationController"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .filter(|s| !s.is_empty());

    let sdp_offer_blob = call_notif
        .pointer("/mediaContent/blob")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .filter(|s| !s.is_empty());

    Some(IncomingCallNotification {
        evt,
        call_id,
        participant_id,
        caller_mri,
        caller_name,
        is_group_or_meeting: is_multi_party || thread_id.is_some(),
        subject,
        thread_id,
        offered_modalities,
        attach_url,
        conversation_controller_url,
        sdp_offer_blob,
        received_at_ms,
    })
}

/// Decodes `gp` (base64 JSON) or `cp` (base64 zlib/gzip JSON) payloads, or
/// returns the body itself when already expanded.
pub fn decode_push_envelope(body: &Value) -> Option<Value> {
    if let Some(cp) = body.get("cp").and_then(Value::as_str) {
        let compressed = BASE64.decode(cp.trim()).ok()?;
        let text = decompress_zlib_or_gzip(&compressed)?;
        return serde_json::from_str(&text).ok();
    }
    if let Some(gp) = body.get("gp").and_then(Value::as_str) {
        let raw = BASE64.decode(gp.trim()).ok()?;
        return serde_json::from_slice(&raw).ok();
    }
    if body.get("callNotification").is_some() || body.get("callInvitation").is_some() {
        return Some(body.clone());
    }
    None
}

pub fn decompress_zlib_or_gzip(bytes: &[u8]) -> Option<String> {
    fn read_bounded<R: Read>(decoder: R) -> Option<String> {
        let mut out = String::new();
        decoder
            .take((MAX_INFLATED_BYTES as u64).saturating_add(1))
            .read_to_string(&mut out)
            .ok()?;
        (out.len() <= MAX_INFLATED_BYTES && !out.is_empty()).then_some(out)
    }
    read_bounded(GzDecoder::new(bytes))
        .or_else(|| read_bounded(ZlibDecoder::new(bytes)))
        .or_else(|| read_bounded(flate2::read::DeflateDecoder::new(bytes)))
}

/// Routes `*.skype.com` backend signaling URLs through Teams FlightProxy
/// (`/api/v2/ep/{host}{path}`), leaving already-proxied or localhost URLs intact.
pub fn route_via_flightproxy(raw_url: &str) -> String {
    let Ok(parsed) = url::Url::parse(raw_url) else {
        return raw_url.to_owned();
    };
    let Some(host) = parsed.host_str() else {
        return raw_url.to_owned();
    };
    if host.ends_with(".skype.com") || host == "skype.com" {
        let mut tail = parsed.path().to_owned();
        if let Some(query) = parsed.query() {
            tail.push('?');
            tail.push_str(query);
        }
        format!("{FLIGHTPROXY_EP_ROOT}/{host}{tail}")
    } else {
        raw_url.to_owned()
    }
}

/// Builds the `callAgent` callback URL prefix rooted at the Trouter `surl`.
pub fn call_agent_callback_url(surl: &str, call_id: &str, tag: &str, suffix: &str) -> String {
    let base = surl.trim_end_matches('/');
    let suffix = suffix.trim_start_matches('/');
    format!("{base}/callAgent/{call_id}/{tag}/{suffix}")
}

/// Builds the `callAcceptanceAcknowledgement` response body required by Trouter
/// when answering a `call/acceptance` callback.
pub fn build_acceptance_acknowledgement(callback_path: &str, surl: &str) -> Value {
    let base = surl.trim_end_matches('/');
    let prefix = callback_path
        .strip_suffix("/call/acceptance/")
        .or_else(|| callback_path.strip_suffix("/call/acceptance"))
        .unwrap_or("callAgent");
    let link = |leaf: &str| format!("{base}/{prefix}/call/{leaf}/");
    json!({
        "callAcceptanceAcknowledgement": {
            "links": {
                "mediaRenegotiation": link("mediaRenegotiation"),
                "transfer": link("transfer"),
                "replacement": link("replacement"),
                "balanceUpdate": link("balanceUpdate"),
                "retargetCompletion": link("retargetCompletion"),
                "controlVideoStreaming": link("controlVideoStreaming"),
                "updateMediaDescriptions": link("updateMediaDescriptions"),
                "end": link("end")
            }
        }
    })
}

/// Extracts `acceptedElsewhereBy` or cancellation reason from a `call/end`
/// callback body.
pub fn parse_call_end_reason(body: &Value) -> RingEndReason {
    let elsewhere = body
        .pointer("/callEnd/acceptedElsewhereBy/displayName")
        .and_then(Value::as_str)
        .or_else(|| {
            body.pointer("/callEnd/acceptedElsewhereBy/id")
                .and_then(Value::as_str)
        })
        .or_else(|| body.get("acceptedElsewhereBy").and_then(Value::as_str));
    if let Some(by) = elsewhere {
        return RingEndReason::AcceptedElsewhere {
            by: (!by.is_empty()).then(|| by.to_owned()),
        };
    }
    let code = body
        .pointer("/callEnd/code")
        .and_then(Value::as_u64)
        .or_else(|| body.get("code").and_then(Value::as_u64));
    if code == Some(603) {
        return RingEndReason::Rejected;
    }
    RingEndReason::CallerCancelled
}

/// Pure, deterministic ringing state machine with `(call_id, participant_id)`
/// deduplication over a 120s window.
#[derive(Default)]
pub struct RingStateMachine {
    seen: HashMap<(String, String), Instant>,
    active_ring: Option<(IncomingCallNotification, Instant)>,
}

impl RingStateMachine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn active(&self) -> Option<&IncomingCallNotification> {
        self.active_ring.as_ref().map(|(n, _)| n)
    }

    pub fn ingest_push(
        &mut self,
        notif: IncomingCallNotification,
        now: Instant,
    ) -> Option<ActiveRingEvent> {
        self.seen
            .retain(|_, ts| now.saturating_duration_since(*ts) <= SEEN_DEDUPE_WINDOW);
        let key = (notif.call_id.clone(), notif.participant_id.clone());
        if self.seen.contains_key(&key) {
            return None;
        }
        self.seen.insert(key, now);
        self.active_ring = Some((notif.clone(), now));
        Some(ActiveRingEvent::Ringing(notif))
    }

    pub fn on_call_end(&mut self, call_id: &str, reason: RingEndReason) -> Option<ActiveRingEvent> {
        let matches = self
            .active_ring
            .as_ref()
            .is_some_and(|(n, _)| n.call_id == call_id);
        if matches {
            self.active_ring = None;
            return Some(ActiveRingEvent::Ended {
                call_id: call_id.to_owned(),
                reason,
            });
        }
        None
    }

    pub fn expire_if_timed_out(&mut self, now: Instant) -> Option<ActiveRingEvent> {
        let timed_out = self
            .active_ring
            .as_ref()
            .is_some_and(|(_, started)| now.saturating_duration_since(*started) >= RING_TIMEOUT);
        if timed_out {
            let (notif, _) = self.active_ring.take()?;
            return Some(ActiveRingEvent::Ended {
                call_id: notif.call_id,
                reason: RingEndReason::TimedOut,
            });
        }
        None
    }
}

/// Attaches to an incoming call via FlightProxy and posts `status: "ringing"`.
pub async fn attach_and_ring(
    auth: &AuthService,
    http: &reqwest::Client,
    surl: &str,
    notif: &IncomingCallNotification,
) -> Result<AttachedCallLinks, String> {
    if notif.attach_url.is_empty() {
        return Err("incoming call notification missing attach URL".into());
    }
    let token = auth
        .access_token(IC3_RESOURCE, IC3_SCOPE)
        .await
        .map_err(|e| e.message)?;
    attach_and_ring_with_token(http, &token, surl, notif).await
}

pub async fn attach_and_ring_with_token(
    http: &reqwest::Client,
    ic3_token: &str,
    surl: &str,
    notif: &IncomingCallNotification,
) -> Result<AttachedCallLinks, String> {
    let tag = uuid::Uuid::new_v4().simple().to_string()[..8].to_owned();
    let end_cb = call_agent_callback_url(surl, &notif.call_id, &tag, "call/end/");
    let progress_cb = call_agent_callback_url(surl, &notif.call_id, &tag, "call/progress/");
    let mut attach_body = json!({
        "callAttach": {
            "links": {
                "end": end_cb,
                "progress": progress_cb
            }
        }
    });
    if let Some(conv_url) = &notif.conversation_controller_url {
        attach_body["additionalActions"] = json!([{
            "name": "join",
            "url": conv_url,
            "links": {
                "conversationUpdate": call_agent_callback_url(surl, &notif.call_id, &tag, "conversation/conversationUpdate/"),
                "rosterUpdate": call_agent_callback_url(surl, &notif.call_id, &tag, "conversation/rosterUpdate/"),
                "conversationEnd": call_agent_callback_url(surl, &notif.call_id, &tag, "conversation/conversationEnd/")
            }
        }]);
    }

    let target = route_via_flightproxy(&notif.attach_url);
    let response = http
        .post(&target)
        .bearer_auth(ic3_token)
        .header("Origin", TEAMS_ORIGIN)
        .json(&attach_body)
        .send()
        .await
        .map_err(|e| format!("call attach failed: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("call attach HTTP {}", response.status().as_u16()));
    }
    let payload: Value = response.json().await.unwrap_or(Value::Null);
    let links = payload
        .get("links")
        .or_else(|| payload.pointer("/callAttach/links"))
        .unwrap_or(&Value::Null);
    let extract = |k: &str| links.get(k).and_then(Value::as_str).map(str::to_owned);
    let attached = AttachedCallLinks {
        progress_url: extract("progress"),
        acceptance_url: extract("acceptance"),
        call_leg_url: extract("callLeg").or_else(|| extract("self")),
        media_answer_url: extract("mediaAnswer"),
        end_url: extract("end"),
        callback_tag: tag,
    };

    if let Some(progress_url) = &attached.progress_url {
        let routed = route_via_flightproxy(progress_url);
        let progress_body = json!({
            "callProgress": {
                "status": "ringing",
                "phrase": "ringing"
            }
        });
        let _ = http
            .post(&routed)
            .bearer_auth(ic3_token)
            .header("Origin", TEAMS_ORIGIN)
            .json(&progress_body)
            .send()
            .await;
    }
    Ok(attached)
}

/// Accepts an attached incoming call via FlightProxy (`POST {links.acceptance}`),
/// supporting both 1:1 direct calls and group/meeting invitations.
pub async fn accept_call(
    auth: &AuthService,
    http: &reqwest::Client,
    links: &AttachedCallLinks,
    modalities: &[&str],
    sdp_answer_blob: Option<&str>,
) -> Result<Value, String> {
    let token = auth
        .access_token(IC3_RESOURCE, IC3_SCOPE)
        .await
        .map_err(|e| e.message)?;
    accept_call_with_token(http, &token, links, modalities, sdp_answer_blob).await
}

pub async fn accept_call_with_token(
    http: &reqwest::Client,
    ic3_token: &str,
    links: &AttachedCallLinks,
    modalities: &[&str],
    sdp_answer_blob: Option<&str>,
) -> Result<Value, String> {
    let target_raw = links
        .acceptance_url
        .as_deref()
        .ok_or_else(|| "no acceptance URL returned from callAttach".to_owned())?;
    let target = route_via_flightproxy(target_raw);
    let mut body = json!({
        "callAcceptance": {
            "acceptedModalities": modalities,
        }
    });
    if let Some(blob) = sdp_answer_blob.filter(|s| !s.trim().is_empty()) {
        body["callAcceptance"]["mediaContent"] = json!({
            "contentType": "application/sdp",
            "blob": blob,
        });
    }
    let resp = http
        .post(&target)
        .bearer_auth(ic3_token)
        .header("Origin", TEAMS_ORIGIN)
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("call accept failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("call accept HTTP {}", resp.status().as_u16()));
    }
    Ok(resp.json::<Value>().await.unwrap_or(Value::Null))
}

/// Declines an incoming call leg with SIP 603 Decline.
pub async fn decline_call_with_token(
    http: &reqwest::Client,
    ic3_token: &str,
    links: &AttachedCallLinks,
) -> Result<(), String> {
    let target_raw = links
        .call_leg_url
        .as_deref()
        .or(links.end_url.as_deref())
        .ok_or_else(|| "no callLeg or end URL to decline".to_owned())?;
    let target = route_via_flightproxy(target_raw);
    let resp = http
        .delete(&target)
        .bearer_auth(ic3_token)
        .header("Origin", TEAMS_ORIGIN)
        .json(&json!({"code": 603, "subCode": 0, "phrase": "Decline"}))
        .send()
        .await
        .map_err(|e| format!("call decline failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("call decline HTTP {}", resp.status().as_u16()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::ZlibEncoder};
    use std::io::Write;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn decodes_evt_107_base64_gp_direct_call() {
        let inner = json!({
            "debugContent": { "callId": "call-107", "participantId": "part-1" },
            "callNotification": {
                "from": { "id": "8:orgid:caller-guid", "displayName": "Maria Silva" },
                "to": { "participantId": "part-1" },
                "callModalities": ["Audio", "Video"],
                "links": { "attach": "https://api.cc.skype.com/cc/v1/calls/call-107/attach" }
            }
        });
        let gp = BASE64.encode(inner.to_string().as_bytes());
        let push = json!({ "evt": 107, "gp": gp });

        let decoded = decode_incoming_call_push(&push, 1000).expect("decoded evt 107");
        assert_eq!(decoded.call_id, "call-107");
        assert_eq!(decoded.participant_id, "part-1");
        assert_eq!(decoded.caller_name, "Maria Silva");
        assert!(decoded.has_video_offer());
        assert!(!decoded.is_group_or_meeting);
        assert_eq!(
            route_via_flightproxy(&decoded.attach_url),
            "https://api.flightproxy.teams.microsoft.com/api/v2/ep/api.cc.skype.com/cc/v1/calls/call-107/attach"
        );
    }

    #[test]
    fn decodes_evt_109_zlib_cp_meeting_invite_and_deduplicates() {
        let inner = json!({
            "debugContent": { "callId": "call-109", "participantId": "part-9" },
            "callNotification": {
                "from": { "id": "8:orgid:org-1", "displayName": "Carlos" },
                "to": { "participantId": "part-9" },
                "callModalities": ["Audio"],
                "links": { "attach": "https://api.cc.skype.com/cc/v1/calls/call-109/attach" }
            },
            "conversationInvitation": {
                "conversationController": "https://api.cc.skype.com/conv/c-1",
                "isMultiParty": true,
                "subject": "Daily Standup"
            },
            "groupChat": { "threadId": "19:meeting_abc@thread.v2" }
        });
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(inner.to_string().as_bytes()).unwrap();
        let cp = BASE64.encode(enc.finish().unwrap());
        let push = json!({ "evt": 109, "cp": cp });

        let notif = decode_incoming_call_push(&push, 2000).expect("decoded evt 109");
        assert!(notif.is_group_or_meeting);
        assert_eq!(notif.subject, "Daily Standup");
        assert_eq!(notif.thread_id.as_deref(), Some("19:meeting_abc@thread.v2"));

        let now = Instant::now();
        let mut sm = RingStateMachine::new();
        assert!(matches!(
            sm.ingest_push(notif.clone(), now),
            Some(ActiveRingEvent::Ringing(_))
        ));
        // Duplicate push within 120s window is suppressed.
        assert!(
            sm.ingest_push(notif.clone(), now + Duration::from_secs(5))
                .is_none()
        );
        // Accepted elsewhere cancels ring immediately.
        let end = parse_call_end_reason(&json!({
            "callEnd": { "acceptedElsewhereBy": { "displayName": "iPhone" } }
        }));
        assert_eq!(
            sm.on_call_end("call-109", end),
            Some(ActiveRingEvent::Ended {
                call_id: "call-109".into(),
                reason: RingEndReason::AcceptedElsewhere {
                    by: Some("iPhone".into())
                }
            })
        );
        assert!(sm.active().is_none());
    }

    #[tokio::test]
    async fn attach_ringing_and_decline_work_against_mock_http_server() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let mut seen_methods = Vec::new();
            for step in 0..3 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or_default().to_owned();
                seen_methods.push(first_line);
                let body = if step == 0 {
                    format!(
                        r#"{{"links":{{"progress":"http://{addr}/progress","callLeg":"http://{addr}/leg","acceptance":"http://{addr}/accept"}}}}"#
                    )
                } else {
                    "{}".to_owned()
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(resp.as_bytes()).await.unwrap();
            }
            seen_methods
        });

        let notif = IncomingCallNotification {
            evt: EVT_TEAMS_CALL,
            call_id: "c-test".into(),
            participant_id: "p-test".into(),
            caller_mri: "8:orgid:u1".into(),
            caller_name: "Alice".into(),
            is_group_or_meeting: false,
            subject: String::new(),
            thread_id: None,
            offered_modalities: vec!["Audio".into()],
            attach_url: format!("http://{addr}/attach"),
            conversation_controller_url: None,
            sdp_offer_blob: None,
            received_at_ms: 0,
        };
        let http = reqwest::Client::new();
        let links =
            attach_and_ring_with_token(&http, "ic3-tok", "https://t.example/v4/f/s", &notif)
                .await
                .unwrap();
        assert!(links.progress_url.is_some());
        decline_call_with_token(&http, "ic3-tok", &links)
            .await
            .unwrap();

        let methods = server.await.unwrap();
        assert!(methods[0].starts_with("POST /attach"));
        assert!(methods[1].starts_with("POST /progress"));
        assert!(methods[2].starts_with("DELETE /leg"));
    }

    #[tokio::test]
    async fn accept_call_posts_modalities_to_acceptance_url_against_mock_server() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = stream.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let body = r#"{"accepted":true}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(resp.as_bytes()).await.unwrap();
            req
        });

        let links = AttachedCallLinks {
            progress_url: None,
            acceptance_url: Some(format!("http://{addr}/accept")),
            call_leg_url: None,
            media_answer_url: None,
            end_url: None,
            callback_tag: "tag1".into(),
        };
        let http = reqwest::Client::new();
        let out = accept_call_with_token(&http, "ic3-tok", &links, &["Audio", "Video"], None)
            .await
            .unwrap();
        assert_eq!(out["accepted"], Value::Bool(true));

        let req = server.await.unwrap();
        assert!(req.starts_with("POST /accept"));
        assert!(req.contains("\"acceptedModalities\":[\"Audio\",\"Video\"]"));
    }
}
