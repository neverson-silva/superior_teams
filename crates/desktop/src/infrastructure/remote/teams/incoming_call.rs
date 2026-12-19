//! Incoming call push decoder, FlightProxy attach/ringing/decline client,
//! callAgent/* callback classifier, and ringing state machine.
//!
//! 100% cross-platform pure Rust — implements the Trouter `evt: 107 / 109`
//! (`EVT_TEAMS_CALL` / `EVT_GROUP_VIDEO_CALL`) push flow observed in
//! `libSlimCoreWebview2` and Teams Web clients.

use std::{io::Read, time::Duration};

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use flate2::read::{GzDecoder, ZlibDecoder};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::auth::AuthService;

pub const EVT_TEAMS_CALL: i64 = 107;
pub const EVT_GROUP_VIDEO_CALL: i64 = 109;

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
        self.evt == EVT_GROUP_VIDEO_CALL
            || self
                .offered_modalities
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
        .filter(|s| !s.is_empty())?;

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
        .unwrap_or_default()
        .to_owned();

    let conv_inv = inner.get("conversationInvitation");
    let is_multi_party = conv_inv
        .and_then(|c| c.get("isMultiParty"))
        .and_then(Value::as_bool)
        .unwrap_or(false);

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
        is_group_or_meeting: is_multi_party
            || thread_id
                .as_deref()
                .is_some_and(|id| id.starts_with("19:meeting_")),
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

/// Accepted call transport. The same callback receiver moves from ringing to
/// the native meeting engine; no second signaling connection is opened.
pub(crate) struct IncomingMediaSession {
    pub notification: IncomingCallNotification,
    pub generation: std::sync::Arc<std::sync::atomic::AtomicU64>,
    pub expected_generation: u64,
    pub participant: crate::infrastructure::remote::meeting_protocol::MeetingParticipant,
    pub callbacks: crate::infrastructure::remote::meeting_protocol::CallbackLinks,
    pub realtime: crate::infrastructure::remote::meeting_realtime::MeetingRealtime,
    pub attachment: IncomingAttachment,
}

#[derive(Clone, Debug)]
pub(crate) struct IncomingAttachment {
    pub links: AttachedCallLinks,
    pub offer_sdp: Option<String>,
    pub conversation: Option<crate::infrastructure::remote::meeting_protocol::Conversation>,
}

pub(crate) async fn attach_invitation(
    auth: &AuthService,
    notification: &IncomingCallNotification,
    participant: &crate::infrastructure::remote::meeting_protocol::MeetingParticipant,
    callbacks: &crate::infrastructure::remote::meeting_protocol::CallbackLinks,
) -> Result<IncomingAttachment, crate::errors::AppError> {
    use crate::infrastructure::remote::meeting_protocol::{MeetingTarget, subscribe_body};
    let mut body = json!({
        "attach":{"requireMediaContent":notification.sdp_offer_blob.is_none(),"links":{"end":callbacks.call("end")}},
        "capabilities":null,"endpointCapabilities":73463,
    });
    if let Some(controller) = notification.conversation_controller_url.as_deref() {
        let target = MeetingTarget {
            thread_id: notification.thread_id.clone(),
            message_id: None,
            tenant_id: None,
            organizer_id: None,
            reply_chain_message_id: None,
            meeting_data: None,
            direct_callee: None,
        };
        body["additionalActions"] = json!([{"name":"join","url":controller,"waitForResponse":true,"input":subscribe_body(participant,callbacks,&target)}]);
    }
    let response = post(auth, &notification.attach_url, body).await?;
    let invitation = response.get("callInvitation").ok_or_else(|| {
        crate::errors::AppError::new(
            "incoming_attach_contract",
            "O serviço não retornou a sessão de chamada recebida.",
        )
    })?;
    let links = invitation.get("links").unwrap_or(&Value::Null);
    let extract = |key: &str| links.get(key).and_then(Value::as_str).map(str::to_owned);
    let attached = IncomingAttachment {
        links: AttachedCallLinks {
            progress_url: extract("progress"),
            acceptance_url: extract("acceptance"),
            call_leg_url: extract("callLeg"),
            media_answer_url: extract("mediaAnswer"),
            end_url: extract("end"),
            callback_tag: String::new(),
        },
        offer_sdp: invitation
            .pointer("/mediaContent/blob")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| notification.sdp_offer_blob.clone()),
        conversation: crate::infrastructure::remote::meeting_protocol::conversation_from(
            &response["additionalActionResponses"][0]["output"],
        )
        .ok(),
    };
    if let Some(url) = attached.links.progress_url.as_deref() {
        post(auth,url,json!({"callProgress":{"sender":participant.wire(),"status":"ringing","phrase":"ringing"}})).await?;
    }
    Ok(attached)
}

pub(crate) async fn post(
    auth: &AuthService,
    url: &str,
    body: Value,
) -> Result<Value, crate::errors::AppError> {
    request(auth, url, reqwest::Method::POST, body).await
}
pub(crate) async fn decline(
    auth: &AuthService,
    links: &AttachedCallLinks,
) -> Result<(), crate::errors::AppError> {
    let url = links
        .call_leg_url
        .as_deref()
        .or(links.end_url.as_deref())
        .ok_or_else(|| {
            crate::errors::AppError::new(
                "incoming_decline_contract",
                "O serviço não forneceu uma ação para recusar esta chamada.",
            )
        })?;
    request(auth,url,reqwest::Method::DELETE,json!({"callEnd":{"code":603,"subCode":0,"phrase":"CallEndReasonLocalUserInitiated","resultCategories":["Success"]}})).await.map(|_|())
}
async fn request(
    auth: &AuthService,
    raw: &str,
    method: reqwest::Method,
    body: Value,
) -> Result<Value, crate::errors::AppError> {
    use crate::errors::AppError;
    let parsed = url::Url::parse(raw).map_err(|_| {
        AppError::new(
            "incoming_signaling_url",
            "Endereço de sinalização inválido.",
        )
    })?;
    let host = parsed.host_str().unwrap_or_default();
    if parsed.scheme() != "https"
        || !(host.ends_with(".skype.com") || host == "api.flightproxy.teams.microsoft.com")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.port().is_some()
    {
        return Err(AppError::new(
            "incoming_signaling_url",
            "Endereço de sinalização não autorizado.",
        ));
    }
    let token = auth
        .access_token(IC3_RESOURCE, IC3_SCOPE)
        .await
        .map_err(|error| AppError::new("incoming_auth", error.message))?;
    let response = crate::infrastructure::remote::shared_http_client()
        .request(method, route_via_flightproxy(raw))
        .bearer_auth(token)
        .header("Origin", TEAMS_ORIGIN)
        .json(&body)
        .timeout(Duration::from_secs(25))
        .send()
        .await
        .map_err(|_| AppError::new("incoming_network", "O serviço de chamada não respondeu."))?;
    if !response.status().is_success() {
        return Err(AppError::new(
            if matches!(response.status().as_u16(), 404 | 410) {
                "incoming_ended"
            } else {
                "incoming_signaling"
            },
            format!(
                "O serviço de chamada respondeu HTTP {}.",
                response.status().as_u16()
            ),
        ));
    }
    if response.status() == reqwest::StatusCode::NO_CONTENT {
        return Ok(Value::Null);
    }
    response.json().await.map_err(|_| {
        AppError::new(
            "incoming_response",
            "O serviço de chamada retornou uma resposta inválida.",
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn incoming_push_requires_stable_identity_and_preserves_modalities() {
        let push = json!({"evt":107,"callNotification":{"callId":"call-id","from":{"id":"8:orgid:caller","displayName":"Caller"},"callModalities":["Audio","Video"],"links":{"attach":"https://cc.skype.com/attach"}}});
        let call = decode_incoming_call_push(&push, 1).unwrap();
        assert!(call.has_video_offer());
        assert!(!call.is_group_or_meeting);
        let mut no_id = push;
        no_id["callNotification"]
            .as_object_mut()
            .unwrap()
            .remove("callId");
        assert!(decode_incoming_call_push(&no_id, 1).is_none());
    }
    #[test]
    fn incoming_remote_end_reconciles_other_devices() {
        assert!(matches!(
            parse_call_end_reason(&json!({"callEnd":{"acceptedElsewhereBy":{"id":"phone"}}})),
            RingEndReason::AcceptedElsewhere { .. }
        ));
        assert_eq!(
            parse_call_end_reason(&json!({"callEnd":{"code":603}})),
            RingEndReason::Rejected
        );
    }
}
