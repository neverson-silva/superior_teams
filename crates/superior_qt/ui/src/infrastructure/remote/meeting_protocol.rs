// Copyright (c) 2026 Daniel Däschle
//
// SPDX-License-Identifier: MIT
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};
use url::Url;

const CALLBACK_ROOT: &str = "callAgent/";
const MEETUP_PATH: &str = "/l/meetup-join/";
const MEETING_MESSAGE_ID: &str = "0";
const SDP_CONTENT_TYPE: &str = "application/sdp-ngc-1.0";
const ENDPOINT_CAPABILITIES: u64 = 73_463;
const CLIENT_ENDPOINT_CAPABILITIES: u64 = 47_150_826;
const PLATFORM_NAME: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/155.0.0.0 Safari/537.36";
const CONVERSATION_LINK_NAMES: [&str; 11] = [
    "conversationEnd",
    "conversationUpdate",
    "localParticipantUpdate",
    "addParticipantSuccess",
    "addParticipantFailure",
    "addModalitySuccess",
    "addModalityFailure",
    "confirmUnmute",
    "receiveMessage",
    "contentSharingUpdate",
    "contentSharingEnd",
];
const SUBSCRIBE_LINK_NAMES: [&str; 6] = [
    "conversationEnd",
    "conversationUpdate",
    "localParticipantUpdate",
    "addParticipantSuccess",
    "addParticipantFailure",
    "receiveMessage",
];
const CALL_LINK_NAMES: [&str; 5] = [
    "progress",
    "mediaAnswer",
    "acceptance",
    "redirection",
    "end",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeetingProtocolError(String);

impl MeetingProtocolError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl std::fmt::Display for MeetingProtocolError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "meeting protocol: {}", self.0)
    }
}

impl std::error::Error for MeetingProtocolError {}

pub type Result<T> = std::result::Result<T, MeetingProtocolError>;

#[derive(Debug, Clone, PartialEq)]
pub struct MeetingTarget {
    pub thread_id: String,
    pub tenant_id: String,
    pub organizer_id: String,
    pub meeting_data: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeetingParticipant {
    pub mri: String,
    pub display_name: String,
    pub endpoint_id: String,
    pub participant_id: String,
    pub language_id: String,
}

impl MeetingParticipant {
    pub fn wire(&self) -> Value {
        json!({
            "id": self.mri,
            "displayName": self.display_name,
            "endpointId": self.endpoint_id,
            "participantId": self.participant_id,
            "languageId": self.language_id,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Conversation {
    pub controller: String,
    pub links: BTreeMap<String, String>,
    pub chat_thread: Option<String>,
    pub roster: Option<Value>,
}

impl Conversation {
    pub fn link(&self, name: &str) -> Result<&str> {
        self.links
            .get(name)
            .map(String::as_str)
            .ok_or_else(|| MeetingProtocolError::new(format!("conversation has no '{name}' link")))
    }
}

/// Callback routes hosted by the current Teams Trouter session.
///
/// The base is the `surl` announced by Trouter and the call ID separates this
/// meeting's callbacks from other signaling traffic on the same endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallbackLinks {
    base: String,
    call_id: String,
}

impl CallbackLinks {
    pub fn new(surl: &str, call_id: &str) -> Self {
        let mut base = surl.to_owned();
        if !base.ends_with('/') {
            base.push('/');
        }
        Self {
            base,
            call_id: call_id.to_owned(),
        }
    }

    pub fn call_id(&self) -> &str {
        &self.call_id
    }

    pub fn link(&self, scope: &str, event: &str) -> String {
        let tag = &uuid::Uuid::new_v4().simple().to_string()[..8];
        format!(
            "{}{CALLBACK_ROOT}{}/{tag}/{scope}/{event}/",
            self.base, self.call_id
        )
    }

    pub fn conversation(&self, event: &str) -> String {
        self.link("conversation", event)
    }

    pub fn call(&self, event: &str) -> String {
        self.link("call", event)
    }
}

/// Extracts meeting coordinates from a Teams `/l/meetup-join/` URL.
///
/// As in the Teams client contract, the host is not part of the meeting
/// coordinates; the path supplies the thread ID and the `context` JSON supplies
/// tenant and organizer IDs.
pub fn target_from_join_url(join_url: &str) -> Option<MeetingTarget> {
    let parsed = Url::parse(join_url).ok()?;
    let decoded_path = percent_decoded(parsed.path());
    let path_suffix = decoded_path
        .find(MEETUP_PATH)
        .map(|index| &decoded_path[index + MEETUP_PATH.len()..])?;
    let thread_id = path_suffix
        .split(['/', '?', '#'])
        .next()
        .filter(|thread| thread.starts_with("19:"))?
        .to_owned();
    let context = parsed.query_pairs().find_map(|(name, value)| {
        (name.eq_ignore_ascii_case("context") || value.trim_start().starts_with('{'))
            .then(|| parse_context(&value))
            .flatten()
    })?;

    Some(MeetingTarget {
        thread_id,
        tenant_id: non_empty_text(&context, "Tid")?,
        organizer_id: non_empty_text(&context, "Oid")?,
        meeting_data: None,
    })
}

/// Reads a meeting coordinate tuple encoded by Teams as
/// `<tenant>/<organizer>/<thread-with-first-colon-as-underscore>/<message>`.
pub fn target_from_coordinates(coordinates: &str) -> Option<MeetingTarget> {
    let mut parts = coordinates.split('/');
    let tenant_id = parts.next()?.trim();
    let organizer_id = parts.next()?.trim();
    let thread = parts.next()?.trim();
    if tenant_id.is_empty() || organizer_id.is_empty() {
        return None;
    }
    let thread_id = thread.replacen('_', ":", 1);
    thread_id.starts_with("19:").then(|| MeetingTarget {
        thread_id,
        tenant_id: tenant_id.to_owned(),
        organizer_id: organizer_id.to_owned(),
        meeting_data: None,
    })
}

/// Body used by Teams epconv to resolve the IDs from a created meeting.
pub fn resolve_body(
    from: &MeetingParticipant,
    callbacks: &CallbackLinks,
    meeting_data: &Value,
) -> Value {
    json!({
        "conversationRequest": subscribe_request(callbacks),
        "participants": {"from": from.wire()},
        "groupChat": null,
        "meetingInfo": null,
        "meetingData": meeting_data,
        "meetingPreferences": {"shouldResurrect": "resurrect"},
        "endpointState": endpoint_state(),
    })
}

/// Body used to subscribe to the conversation that owns an existing meeting.
pub fn subscribe_body(
    from: &MeetingParticipant,
    callbacks: &CallbackLinks,
    meeting: &MeetingTarget,
) -> Value {
    json!({
        "conversationRequest": subscribe_request(callbacks),
        "participants": {"from": from.wire()},
        "groupChat": {"threadId": meeting.thread_id, "messageId": MEETING_MESSAGE_ID},
        "meetingInfo": {
            "tenantId": meeting.tenant_id,
            "organizerId": meeting.organizer_id,
        },
        "endpointState": endpoint_state(),
    })
}

/// Body used to join a subscribed meeting with an already transformed Teams SDP offer.
pub fn join_body(
    from: &MeetingParticipant,
    callbacks: &CallbackLinks,
    meeting: &MeetingTarget,
    offer_sdp: &str,
    media_leg_id: &str,
    modalities: &[String],
) -> Value {
    let call_links = link_map(&CALL_LINK_NAMES, |name| callbacks.call(name));
    let request = json!({
        "conversationType": null,
        "subject": null,
        "suppressDialout": true,
        "roster": roster_request(callbacks),
        "properties": conversation_properties(),
        "links": link_map(&CONVERSATION_LINK_NAMES, |name| callbacks.conversation(name)),
    });
    let media_content = json!({
        "contentType": SDP_CONTENT_TYPE,
        "blob": offer_sdp,
        "clientLocation": "DE",
        "mediaLegId": media_leg_id,
        "mediaDescriptions": {"descriptions": [], "requestId": 1},
    });

    json!({
        "conversationRequest": request,
        "contentSharing": null,
        "participants": {"from": from.wire(), "to": []},
        "capabilities": null,
        "endpointCapabilities": ENDPOINT_CAPABILITIES,
        "clientEndpointCapabilities": CLIENT_ENDPOINT_CAPABILITIES,
        "endpointMetadata": {"holographicCapabilities": 3},
        "groupContext": null,
        "groupChat": {"threadId": meeting.thread_id, "messageId": MEETING_MESSAGE_ID},
        "meetingInfo": {
            "tenantId": meeting.tenant_id,
            "organizerId": meeting.organizer_id,
        },
        "meetingData": meeting.meeting_data.clone().unwrap_or(Value::Null),
        "endpointState": endpoint_state(),
        "callInvitation": {
            "callModalities": modalities,
            "replaces": null,
            "transferor": null,
            "clientTransferContext": null,
            "customContext": null,
            "links": call_links,
            "clientContentForMediaController": {
                "controlVideoStreaming": callbacks.call("controlVideoStreaming"),
                "csrcInfo": callbacks.call("csrcInfo"),
            },
            "pstnContent": {
                "emergencyCallCountry": "",
                "platformName": PLATFORM_NAME,
                "publicApiCall": false,
            },
            "emergencyContent": null,
            "mediaContent": media_content,
        },
    })
}

/// Parse the common conversation envelope returned by epconv and join.
pub fn conversation_from(body: &Value) -> Result<Conversation> {
    let controller = body["conversationController"]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| MeetingProtocolError::new("answer without conversationController"))?
        .to_owned();
    let links = body["links"]
        .as_object()
        .map(|links| {
            links
                .iter()
                .filter_map(|(name, url)| Some((name.clone(), url.as_str()?.to_owned())))
                .collect()
        })
        .unwrap_or_default();
    let roster = body["roster"].as_object().map(|_| body["roster"].clone());
    Ok(Conversation {
        controller,
        links,
        chat_thread: body["activeModalities"]["groupChat"]["threadId"]
            .as_str()
            .map(str::to_owned),
        roster,
    })
}

/// Parse the target returned when resolving a `meetingData` payload.
pub fn target_from_resolve(body: &Value, meeting_data: &Value) -> Result<MeetingTarget> {
    let thread_id = body["activeModalities"]["groupChat"]["threadId"]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| MeetingProtocolError::new("meeting response has no groupChat threadId"))?
        .to_owned();
    let tenant_id = body["meetingInfo"]["tenantId"]
        .as_str()
        .or_else(|| body["tenantId"].as_str())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| MeetingProtocolError::new("meeting response has no tenantId"))?
        .to_owned();
    let organizer_id = body["meetingInfo"]["organizerId"]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| MeetingProtocolError::new("meeting response has no organizerId"))?
        .to_owned();
    Ok(MeetingTarget {
        thread_id,
        tenant_id,
        organizer_id,
        meeting_data: Some(meeting_data.clone()),
    })
}

fn subscribe_request(callbacks: &CallbackLinks) -> Value {
    json!({
        "roster": roster_request(callbacks),
        "properties": conversation_properties(),
        "links": link_map(&SUBSCRIBE_LINK_NAMES, |name| callbacks.conversation(name)),
    })
}

fn roster_request(callbacks: &CallbackLinks) -> Value {
    json!({
        "type": "Delta",
        "rosterUpdate": callbacks.conversation("rosterUpdate"),
    })
}

fn conversation_properties() -> Value {
    json!({
        "allowConversationWithoutHost": true,
        "enableGroupCallEventMessages": true,
        "enableGroupCallUpgradeMessage": false,
        "enableGroupCallMeetupGeneration": false,
    })
}

fn endpoint_state() -> Value {
    json!({
        "endpointStateSequenceNumber": 2,
        "endpointProperties": {
            "additionalEndpointProperties": {
                "infoShownInReportMode": "FullInformation",
            },
        },
    })
}

fn link_map(names: &[&str], make: impl Fn(&str) -> String) -> Map<String, Value> {
    names
        .iter()
        .map(|name| ((*name).to_owned(), Value::String(make(name))))
        .collect()
}

fn parse_context(value: &str) -> Option<Value> {
    let trimmed = value.trim();
    serde_json::from_str(trimmed)
        .ok()
        .or_else(|| context_object(trimmed).and_then(|json| serde_json::from_str(json).ok()))
}

fn context_object(value: &str) -> Option<&str> {
    let start = value.find('{')?;
    let mut depth = 0usize;
    let mut quoted = false;
    let mut escaped = false;
    for (offset, character) in value[start..].char_indices() {
        if quoted {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                quoted = false;
            }
            continue;
        }
        match character {
            '"' => quoted = true,
            '{' => depth += 1,
            '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(&value[start..=start + offset]);
                }
            }
            _ => {}
        }
    }
    None
}

fn non_empty_text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)?
        .as_str()
        .filter(|text| !text.trim().is_empty())
        .map(str::to_owned)
}

fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let hex = bytes
            .get(index + 1..index + 3)
            .and_then(|pair| std::str::from_utf8(pair).ok())
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match (bytes[index], hex) {
            (b'%', Some(byte)) => {
                decoded.push(byte);
                index += 3;
            }
            (byte, _) => {
                decoded.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}
