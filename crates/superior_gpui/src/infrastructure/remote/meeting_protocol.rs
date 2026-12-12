// Copyright (c) 2026 Daniel Däschle
// Invitation routing adapted from teams-linux-rs, Copyright (c) 2026 (MIT).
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
    pub thread_id: Option<String>,
    pub message_id: Option<String>,
    pub tenant_id: Option<String>,
    pub organizer_id: Option<String>,
    pub reply_chain_message_id: Option<String>,
    pub meeting_data: Option<Value>,
}

impl MeetingTarget {
    fn group_chat(&self) -> Value {
        self.thread_id.as_ref().map_or(
            Value::Null,
            |thread| json!({"threadId": thread, "messageId": self.message_id}),
        )
    }

    fn meeting_info(&self) -> Value {
        match (&self.tenant_id, &self.organizer_id) {
            (Some(tenant), Some(organizer)) => {
                let mut info = json!({"tenantId": tenant, "organizerId": organizer});
                if let Some(message) = &self.reply_chain_message_id {
                    info["replyChainMessageId"] = json!(message);
                }
                info
            }
            _ => Value::Null,
        }
    }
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

/// Return the known lobby state of a participant from the roster shapes used
/// by Teams. Lobby participants often have no `call` endpoint yet; the
/// `endpoints.*.lobby` marker is the authoritative signal in that case.
pub fn participant_admission_state(participant: &Value) -> Option<bool> {
    let mut explicit_not_waiting = false;
    for key in [
        "inLobby",
        "isInLobby",
        "isWaitingInLobby",
        "waitingInLobby",
        "isWaiting",
        "waiting",
    ] {
        if let Some(waiting) = participant.get(key).and_then(Value::as_bool) {
            if waiting {
                return Some(true);
            }
            explicit_not_waiting = true;
        }
    }

    let endpoints = match participant.get("endpoints") {
        Some(Value::Object(endpoints)) => endpoints.values().collect::<Vec<_>>(),
        Some(Value::Array(endpoints)) => endpoints.iter().collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    if endpoints
        .iter()
        .any(|endpoint| endpoint.get("lobby").is_some_and(Value::is_object))
    {
        return Some(true);
    }
    if endpoints
        .iter()
        .any(|endpoint| endpoint.get("call").is_some_and(Value::is_object))
    {
        return Some(false);
    }

    for holder in [Some(participant), participant.get("details")]
        .into_iter()
        .flatten()
    {
        for key in [
            "admissionState",
            "admissionStatus",
            "lobbyState",
            "lobbyStatus",
            "participantState",
            "state",
            "status",
        ] {
            let Some(state) = holder.get(key).and_then(Value::as_str) else {
                continue;
            };
            let normalized = state
                .chars()
                .filter(|character| character.is_ascii_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect::<String>();
            match normalized.as_str() {
                "waiting"
                | "waitinginlobby"
                | "inlobby"
                | "lobby"
                | "pendingadmission"
                | "awaitingadmission"
                | "waitingforadmission" => return Some(true),
                "connected" | "inmeeting" | "admitted" | "joined" | "active" | "inconference" => {
                    explicit_not_waiting = true;
                }
                _ => {}
            }
        }
    }
    explicit_not_waiting.then_some(false)
}

/// Resolve an explicit participant mute state from the roster shapes used by
/// Teams. The signaling adapter may put the state on the participant, an
/// endpoint, or an audio media stream; absence remains unknown.
pub fn participant_microphone_muted(participant: &Value) -> Option<bool> {
    let endpoints = match participant.get("endpoints") {
        Some(Value::Object(endpoints)) => endpoints.values().collect::<Vec<_>>(),
        Some(Value::Array(endpoints)) => endpoints.iter().collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    let endpoint_states = endpoints
        .into_iter()
        .filter_map(endpoint_microphone_muted)
        .collect::<Vec<_>>();

    if endpoint_states.contains(&false) {
        Some(false)
    } else if endpoint_states.contains(&true) {
        Some(true)
    } else {
        participant
            .get("isMuted")
            .and_then(Value::as_bool)
            .or_else(|| participant.get("muted").and_then(Value::as_bool))
    }
}

fn endpoint_microphone_muted(endpoint: &Value) -> Option<bool> {
    let endpoint_states = [
        endpoint.get("isMuted").and_then(Value::as_bool),
        endpoint
            .pointer("/endpointState/state/isMuted")
            .and_then(Value::as_bool),
        endpoint
            .pointer("/endpointMetadata/isMicrophoneOn")
            .and_then(Value::as_bool)
            .map(|microphone_on| !microphone_on),
    ];
    let streams = endpoint
        .pointer("/call/mediaStreams")
        .or_else(|| endpoint.get("mediaStreams"))
        .and_then(Value::as_array);
    let server_muted = streams.into_iter().flatten().filter_map(|stream| {
        let kind = stream.get("type").and_then(Value::as_str)?;
        matches!(
            kind.to_ascii_lowercase().as_str(),
            "audio" | "audio-teleconferencing"
        )
        .then(|| stream.get("serverMuted").and_then(Value::as_bool))
        .flatten()
    });
    let has_server_mute = server_muted.into_iter().any(|muted| muted);
    let has_explicit_mute = endpoint_states.contains(&Some(true));
    let has_explicit_unmute = endpoint_states.contains(&Some(false));

    if has_server_mute || has_explicit_mute {
        Some(true)
    } else if has_explicit_unmute {
        Some(false)
    } else {
        // `serverMuted == false` only rules out a server-enforced mute. It
        // does not prove that the participant has opened their microphone.
        None
    }
}

pub fn participant_has_left(participant: &Value) -> bool {
    if participant.is_null() {
        return true;
    }
    ["state", "status"]
        .iter()
        .filter_map(|key| participant.get(key).and_then(Value::as_str))
        .map(|state| state.trim().to_ascii_lowercase())
        .any(|state| {
            matches!(
                state.as_str(),
                "disconnected" | "left" | "removed" | "terminated" | "departed"
            )
        })
}

impl Conversation {
    pub fn link(&self, name: &str) -> Result<&str> {
        self.links
            .get(name)
            .map(String::as_str)
            .ok_or_else(|| MeetingProtocolError::new(format!("conversation has no '{name}' link")))
    }
}

/// Finds the current server-side media-control URL in signaling envelopes.
/// Teams can place mixer links at the response root or beside a nested media
/// answer, so walk a bounded number of protocol objects and prefer the newer
/// `applyChannelParameters` name over its compatibility alias.
pub fn media_control_link(body: &Value) -> Option<String> {
    fn link(value: &Value) -> Option<String> {
        value
            .as_str()
            .or_else(|| value.get("href").and_then(Value::as_str))
            .or_else(|| value.get("url").and_then(Value::as_str))
            .filter(|url| !url.is_empty())
            .map(str::to_owned)
    }

    fn collect(value: &Value, depth: usize, current: &mut Option<String>, legacy: &mut Option<String>) {
        if depth > 8 {
            return;
        }
        match value {
            Value::Object(map) => {
                if let Some(Value::Object(links)) = map.get("links") {
                    for (name, value) in links {
                        if name.eq_ignore_ascii_case("applyChannelParameters") {
                            *current = link(value);
                        } else if name.eq_ignore_ascii_case("controlVideoStreaming") {
                            *legacy = link(value);
                        }
                    }
                }
                for child in map.values() {
                    collect(child, depth + 1, current, legacy);
                }
            }
            Value::Array(items) => {
                for child in items {
                    collect(child, depth + 1, current, legacy);
                }
            }
            _ => {}
        }
    }

    let mut current = None;
    let mut legacy = None;
    collect(body, 0, &mut current, &mut legacy);
    current.or(legacy)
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

/// Preserve opaque `/meet/` invitations for epconv. Legacy invitations provide
/// a thread and message, with optional tenant/organizer context. A public URL
/// is never converted to a guessed thread or a second conversation.
pub fn target_from_join_url(join_url: &str) -> Option<MeetingTarget> {
    if join_url.len() > 16 * 1024 || join_url.chars().any(char::is_control) {
        return None;
    }
    let parsed = Url::parse(join_url.trim()).ok()?;
    if parsed.scheme() != "https"
        || !matches!(
            parsed.host_str(),
            Some("teams.microsoft.com" | "teams.cloud.microsoft")
        )
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.port().is_some()
        || parsed.fragment().is_some()
    {
        return None;
    }
    let mut target = MeetingTarget {
        thread_id: None,
        message_id: None,
        tenant_id: None,
        organizer_id: None,
        reply_chain_message_id: None,
        meeting_data: None,
    };
    if let Some(code) = parsed.path().strip_prefix("/meet/") {
        if code.is_empty()
            || code.len() > 128
            || !code
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        {
            return None;
        }
        target.meeting_data = Some(json!({"meetingCode": "", "meetingUrl": parsed.as_str()}));
        return Some(target);
    }
    let mut segments = parsed.path().strip_prefix(MEETUP_PATH)?.split('/');
    let thread = percent_encoding::percent_decode_str(segments.next()?)
        .decode_utf8()
        .ok()?;
    if !valid_thread_id(&thread) {
        return None;
    }
    let message = percent_encoding::percent_decode_str(segments.next()?)
        .decode_utf8()
        .ok()?;
    if !valid_message_id(&message) || segments.next().is_some() {
        return None;
    }
    target.thread_id = Some(thread.into_owned());
    target.message_id = Some(message.to_string());
    target.reply_chain_message_id = (message != "0").then(|| message.into_owned());
    let mut contexts = parsed.query_pairs().filter(|(name, _)| name == "context");
    if let Some((_, context)) = contexts.next() {
        if contexts.next().is_some() {
            return None;
        }
        // query_pairs already decoded the query once.
        let context: Value = serde_json::from_str(&context).ok()?;
        let tenant = non_empty_text(&context, "Tid")?;
        let organizer = non_empty_text(&context, "Oid")?;
        uuid::Uuid::parse_str(&tenant).ok()?;
        uuid::Uuid::parse_str(&organizer).ok()?;
        target.tenant_id = Some(tenant);
        target.organizer_id = Some(organizer);
        if let Some(message) = context.get("MessageId").filter(|value| !value.is_null()) {
            let message = message.as_str()?;
            if !message.is_empty() {
                if !valid_message_id(message) {
                    return None;
                }
                target.reply_chain_message_id = (message != "0").then(|| message.to_owned());
            }
        }
    }
    Some(target)
}

/// Reads a meeting coordinate tuple encoded by Teams as
/// `<tenant>/<organizer>/<thread-with-first-colon-as-underscore>/<message>`.
pub fn target_from_coordinates(coordinates: &str) -> Option<MeetingTarget> {
    let mut parts = coordinates.split('/');
    let tenant_id = parts.next()?.trim();
    let organizer_id = parts.next()?.trim();
    let thread = parts.next()?.trim();
    let message = parts.next()?.trim();
    if tenant_id.is_empty() || organizer_id.is_empty() {
        return None;
    }
    let thread_id = thread.replacen('_', ":", 1);
    (valid_thread_id(&thread_id) && valid_message_id(message)).then(|| MeetingTarget {
        thread_id: Some(thread_id),
        message_id: Some(message.to_owned()),
        tenant_id: Some(tenant_id.to_owned()),
        organizer_id: Some(organizer_id.to_owned()),
        reply_chain_message_id: (message != "0").then(|| message.to_owned()),
        meeting_data: None,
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
        "capabilities": null,
        "endpointCapabilities": ENDPOINT_CAPABILITIES,
        "clientEndpointCapabilities": CLIENT_ENDPOINT_CAPABILITIES,
        "endpointMetadata": {"holographicCapabilities": 3},
        "groupContext": null,
        "groupChat": meeting.group_chat(),
        "meetingInfo": meeting.meeting_info(),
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
    muted: bool,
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

    let mut body = json!({
        "conversationRequest": request,
        "contentSharing": null,
        "participants": {"from": from.wire(), "to": []},
        "capabilities": null,
        "endpointCapabilities": ENDPOINT_CAPABILITIES,
        "clientEndpointCapabilities": CLIENT_ENDPOINT_CAPABILITIES,
        "endpointMetadata": {"holographicCapabilities": 3},
        "groupContext": null,
        "groupChat": meeting.group_chat(),
        "meetingInfo": meeting.meeting_info(),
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
    });
    body["endpointState"]["state"] = json!({"isMuted": muted});
    if let Some(data) = &meeting.meeting_data {
        body["meetingData"] = data.clone();
    }
    body
}

/// Body sent to `conversation.links["removeParticipant"]` when transferring an
/// active call/meeting to this device (`RemoveEndpointScope::Other`), removing
/// all other endpoints for the current user while keeping this endpoint live.
pub fn remove_other_endpoints_body(from: &MeetingParticipant, callbacks: &CallbackLinks) -> Value {
    json!({
        "participants": {
            "from": from.wire(),
            "toEndpoints": [{
                "id": from.mri,
                "endpointId": from.endpoint_id,
            }],
            "scope": "all",
        },
        "links": {
            "removeParticipantSuccess": callbacks.conversation("removeParticipantSuccess"),
            "removeParticipantFailure": callbacks.conversation("removeParticipantFailure"),
        },
    })
}

/// Body used by the organizer to deny one participant waiting in the lobby.
/// This is the same `removeParticipant` call used by the Rust Teams client;
/// it targets the waiting participant, rather than the organizer's endpoints.
pub fn deny_lobby_participant_body(
    from: &MeetingParticipant,
    participant_id: &str,
    display_name: &str,
    callbacks: &CallbackLinks,
) -> Value {
    json!({
        "participants": {
            "from": from.wire(),
            "to": [{"id": participant_id, "displayName": display_name}],
        },
        "links": {
            "removeParticipantSuccess": callbacks.conversation("removeParticipantSuccess"),
            "removeParticipantFailure": callbacks.conversation("removeParticipantFailure"),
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

/// Carry the resolver's routing fields into the media request on the same
/// controller. Do not leave and create another conversation after resolution.
pub fn apply_resolution(target: &mut MeetingTarget, body: &Value) -> Result<()> {
    if let Some(chat) = body
        .pointer("/activeModalities/groupChat")
        .filter(|value| !value.is_null())
    {
        let thread = chat
            .get("threadId")
            .and_then(Value::as_str)
            .filter(|thread| valid_thread_id(thread))
            .ok_or_else(|| MeetingProtocolError::new("invalid resolved groupChat threadId"))?;
        if target
            .thread_id
            .as_deref()
            .is_some_and(|expected| expected != thread)
        {
            return Err(MeetingProtocolError::new(
                "resolved groupChat differs from invitation",
            ));
        }
        target.thread_id = Some(thread.to_owned());
        target.message_id = match chat.get("messageId").filter(|value| !value.is_null()) {
            Some(value) => Some(
                value
                    .as_str()
                    .filter(|message| valid_message_id(message))
                    .ok_or_else(|| MeetingProtocolError::new("invalid resolved messageId"))?
                    .to_owned(),
            ),
            None => None,
        };
    }
    if let Some(info) = body.get("meetingInfo").filter(|value| !value.is_null()) {
        let field = |key| {
            non_empty_text(info, key)
                .filter(|text| text.len() <= 128 && !text.chars().any(char::is_control))
        };
        target.tenant_id = Some(
            field("tenantId")
                .ok_or_else(|| MeetingProtocolError::new("invalid resolved tenantId"))?,
        );
        target.organizer_id = Some(
            field("organizerId")
                .ok_or_else(|| MeetingProtocolError::new("invalid resolved organizerId"))?,
        );
        if let Some(value) = info
            .get("replyChainMessageId")
            .filter(|value| !value.is_null())
        {
            let message = value
                .as_str()
                .filter(|message| valid_message_id(message))
                .ok_or_else(|| MeetingProtocolError::new("invalid resolved replyChainMessageId"))?;
            target.reply_chain_message_id = (message != "0").then(|| message.to_owned());
        }
    }
    if let Some(data) = body.get("meetingData").filter(|value| !value.is_null()) {
        let mut canonical = Map::new();
        for key in ["meetingCode", "passcode"] {
            if let Some(value) = data.get(key).filter(|value| !value.is_null()) {
                let text = value
                    .as_str()
                    .filter(|text| text.len() <= 128 && !text.chars().any(char::is_control))
                    .ok_or_else(|| MeetingProtocolError::new("invalid resolved meetingData"))?;
                canonical.insert(key.to_owned(), json!(text));
            }
        }
        if !canonical.is_empty() {
            target.meeting_data = Some(Value::Object(canonical));
        }
    }
    Ok(())
}

fn valid_thread_id(thread: &str) -> bool {
    thread.len() <= 2048
        && thread.starts_with("19:")
        && (thread.ends_with("@thread.v2") || thread.ends_with("@thread.skype"))
        && !thread.chars().any(|character| {
            character.is_control()
                || character.is_whitespace()
                || matches!(character, '/' | '\\' | '?' | '#')
        })
}

fn valid_message_id(message: &str) -> bool {
    !message.is_empty() && message.len() <= 128 && message.bytes().all(|byte| byte.is_ascii_digit())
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

fn non_empty_text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)?
        .as_str()
        .filter(|text| !text.trim().is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_control_link_reads_nested_mixer_links_and_prefers_current_name() {
        let body = json!({
            "callAcceptance": {"links": {
                "controlVideoStreaming": "https://teams.example/legacy",
                "applyChannelParameters": {"href": "https://teams.example/current"}
            }}
        });
        assert_eq!(
            media_control_link(&body).as_deref(),
            Some("https://teams.example/current")
        );
    }

    #[test]
    fn media_control_link_falls_back_to_control_video_streaming() {
        let body = json!({
            "mediaAnswer": {"links": {
                "controlVideoStreaming": "https://teams.example/control"
            }}
        });
        assert_eq!(
            media_control_link(&body).as_deref(),
            Some("https://teams.example/control")
        );
        assert_eq!(media_control_link(&json!({})), None);
    }

    #[test]
    fn participant_microphone_muted_reads_roster_endpoint_states() {
        assert_eq!(
            participant_microphone_muted(&json!({"isMuted": true})),
            Some(true)
        );
        assert_eq!(
            participant_microphone_muted(&json!({
                "endpoints": {
                    "ep": {"endpointState": {"state": {"isMuted": true}}}
                }
            })),
            Some(true)
        );
        assert_eq!(
            participant_microphone_muted(&json!({
                "endpoints": {
                    "ep": {"endpointMetadata": {"isMicrophoneOn": false}}
                }
            })),
            Some(true)
        );
        assert_eq!(
            participant_microphone_muted(&json!({
                "endpoints": {
                    "ep": {"call": {"mediaStreams": [
                        {"type": "video", "serverMuted": true},
                        {"type": "audio", "serverMuted": true}
                    ]}}
                }
            })),
            Some(true)
        );
        assert_eq!(participant_microphone_muted(&json!({})), None);
    }

    #[test]
    fn any_open_endpoint_keeps_aggregate_microphone_open() {
        assert_eq!(
            participant_microphone_muted(&json!({
                "endpoints": {
                    "muted-device": {"endpointState": {"state": {"isMuted": true}}},
                    "open-device": {"endpointState": {"state": {"isMuted": false}}}
                }
            })),
            Some(false)
        );
    }

    #[test]
    fn endpoint_mute_state_overrides_conflicting_participant_fallback() {
        assert_eq!(
            participant_microphone_muted(&json!({
                "isMuted": false,
                "endpoints": {
                    "ep": {
                        "endpointState": {"state": {"isMuted": true}},
                        "call": {"mediaStreams": [{"type": "audio", "serverMuted": false}]}
                    }
                }
            })),
            Some(true)
        );
        assert_eq!(
            participant_microphone_muted(&json!({
                "isMuted": true,
                "endpoints": {
                    "ep": {
                        "endpointState": {"state": {"isMuted": false}},
                        "call": {"mediaStreams": [{"type": "audio", "serverMuted": false}]}
                    }
                }
            })),
            Some(false)
        );
    }

    #[test]
    fn server_mute_wins_conflicts_with_endpoint_open_state() {
        assert_eq!(
            participant_microphone_muted(&json!({
                "isMuted": false,
                "endpoints": {
                    "ep": {
                        "isMuted": false,
                        "call": {"mediaStreams": [
                            {"type": "video", "serverMuted": true},
                            {"type": "audio", "serverMuted": true}
                        ]}
                    }
                }
            })),
            Some(true)
        );
        assert_eq!(
            participant_microphone_muted(&json!({
                "endpoints": {
                    "ep": {
                        "isMuted": false,
                        "endpointState": {"state": {"isMuted": true}}
                    }
                }
            })),
            Some(true)
        );
    }

    #[test]
    fn remove_other_endpoints_body_targets_self_mri_with_scope_all() {
        let participant = MeetingParticipant {
            mri: "8:orgid:user-123".to_owned(),
            display_name: "Neverson".to_owned(),
            endpoint_id: "ep-this-device".to_owned(),
            participant_id: "part-1".to_owned(),
            language_id: "pt-BR".to_owned(),
        };
        let callbacks = CallbackLinks::new("https://trouter.example/a1b2/", "call-99");
        let body = remove_other_endpoints_body(&participant, &callbacks);
        assert_eq!(body["participants"]["from"]["id"], "8:orgid:user-123");
        assert_eq!(body["participants"]["from"]["endpointId"], "ep-this-device");
        assert_eq!(body["participants"]["scope"], "all");
        assert_eq!(
            body["participants"]["toEndpoints"],
            json!([{"id": "8:orgid:user-123", "endpointId": "ep-this-device"}])
        );
        let success_link = body["links"]["removeParticipantSuccess"]
            .as_str()
            .expect("success link");
        let failure_link = body["links"]["removeParticipantFailure"]
            .as_str()
            .expect("failure link");
        assert!(success_link.contains("callAgent/call-99/"));
        assert!(success_link.ends_with("/conversation/removeParticipantSuccess/"));
        assert!(failure_link.ends_with("/conversation/removeParticipantFailure/"));
    }

    #[test]
    fn deny_lobby_participant_body_targets_the_waiting_person() {
        let organizer = MeetingParticipant {
            mri: "8:orgid:organizer-1".to_owned(),
            display_name: "Organizer".to_owned(),
            endpoint_id: "ep-organizer".to_owned(),
            participant_id: "organizer-participant".to_owned(),
            language_id: "pt-BR".to_owned(),
        };
        let callbacks = CallbackLinks::new("https://trouter.example/a1b2/", "call-99");
        let body = deny_lobby_participant_body(
            &organizer,
            "8:orgid:waiting-1",
            "Waiting Person",
            &callbacks,
        );

        assert_eq!(body["participants"]["from"]["id"], "8:orgid:organizer-1");
        assert_eq!(
            body["participants"]["to"],
            json!([{"id":"8:orgid:waiting-1","displayName":"Waiting Person"}])
        );
        assert!(body.get("debugContent").is_none());
        assert!(
            body["links"]["removeParticipantSuccess"]
                .as_str()
                .expect("success link")
                .ends_with("/conversation/removeParticipantSuccess/")
        );
        assert!(
            body["links"]["removeParticipantFailure"]
                .as_str()
                .expect("failure link")
                .ends_with("/conversation/removeParticipantFailure/")
        );
    }
}
