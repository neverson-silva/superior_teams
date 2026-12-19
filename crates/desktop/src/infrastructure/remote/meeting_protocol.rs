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

use crate::domain::meeting::MeetingReactionKind;
use serde_json::{Map, Value, json};
use url::Url;

const CALLBACK_ROOT: &str = "callAgent/";
const MEETUP_PATH: &str = "/l/meetup-join/";
pub const ECHO_TEST_BOT_MRI: &str = "28:cf28171e-fcfd-47e4-a1d6-79460b0b3ca0";
const SDP_CONTENT_TYPE: &str = "application/sdp-ngc-1.0";
const ENDPOINT_CAPABILITIES: u64 = 73_463;
const CLIENT_ENDPOINT_CAPABILITIES: u64 = 47_150_826;
const PLATFORM_NAME: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/155.0.0.0 Safari/537.36";
const CONVERSATION_LINK_NAMES: [&str; 12] = [
    "conversationEnd",
    "conversationUpdate",
    "localParticipantUpdate",
    "addParticipantSuccess",
    "addParticipantFailure",
    "addModalitySuccess",
    "addModalityFailure",
    "confirmUnmute",
    "receiveMessage",
    "sendMessageStatus",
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
    /// Only the official Echo Test Bot is allowed on this direct-call path.
    pub direct_callee: Option<String>,
}

impl MeetingTarget {
    fn group_chat(&self) -> Value {
        self.thread_id.as_ref().map_or(
            Value::Null,
            |thread| json!({
                "threadId": thread,
                "messageId": if self.direct_callee.is_some() { Value::Null } else { self.message_id.clone().map(Value::String).unwrap_or(Value::Null) },
            }),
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IncomingMeetingReaction {
    pub reaction_id: Option<String>,
    pub participant_id: String,
    pub endpoint_participant_id: Option<String>,
    pub kind: MeetingReactionKind,
    pub skin_tone: Option<u8>,
    pub count: u32,
}

/// Preserve the server's explicit reaction permission when it is present.
/// Missing metadata stays unknown and is not treated as a denial.
pub fn reactions_disabled(body: &Value) -> Option<bool> {
    body.pointer("/meetingDetails/disableReactions")
        .or_else(|| body.get("disableReactions"))
        .and_then(Value::as_bool)
}

pub fn raise_hand_body(
    from: &MeetingParticipant,
    sequence_number: u32,
    skin_tone: Option<u8>,
) -> Value {
    let mut content = json!({});
    if let Some(tone) = skin_tone.filter(|tone| (1..=5).contains(tone)) {
        content["skinTone"] = json!(tone);
    }
    json!({
        "from": from.wire(),
        "publishedState": {
            "stateType": "raiseHands",
            "level": "user",
            "content": content,
            "sequenceNumber": sequence_number,
        },
    })
}

pub fn remove_raised_hand_body(
    from: &MeetingParticipant,
    sequence_number: u32,
    state_id: &str,
) -> Value {
    json!({
        "from": from.wire(),
        "sequenceNumber": sequence_number,
        "scope": "specified",
        "stateIds": [state_id],
    })
}

/// Clears raised hands across the current meeting using its live signaling link.
pub fn remove_all_raised_hands_body(from: &MeetingParticipant, sequence_number: u32) -> Value {
    json!({
        "from": from.wire(),
        "sequenceNumber": sequence_number,
        "scope": "all",
        "stateType": "raiseHands",
    })
}

/// Builds a server-scoped mute request for the selected meeting participants.
/// The caller must resolve targets from the current roster and use the
/// conversation's server-provided `mute` link.
pub fn mute_participants_body(from: &MeetingParticipant, participant_ids: &[String]) -> Value {
    json!({
        "from": from.wire(),
        "scope": "specified",
        "muteParticipants": participant_ids.iter().map(|id| json!({"id": id})).collect::<Vec<_>>(),
        "mediaTypes": ["audio"],
    })
}

/// Builds the NGC conversation message used to publish a meeting reaction to
/// every call participant. The existing conversation link is the transport.
pub fn send_reaction_body(
    from: &MeetingParticipant,
    kind: MeetingReactionKind,
    skin_tone: Option<u8>,
    reaction_id: &str,
    callbacks: &CallbackLinks,
) -> Value {
    let mut value = json!({
        "id": reaction_id,
        "name": kind.wire_name(),
        "count": 1,
    });
    if matches!(
        kind,
        MeetingReactionKind::Like | MeetingReactionKind::Applause
    ) && let Some(tone) = skin_tone.filter(|tone| (1..=5).contains(tone))
    {
        value["attributes"] = json!({"skinTone": tone});
    }
    json!({
        "from": from.wire(),
        "messageContent": [{
            "operationId": uuid::Uuid::new_v4().to_string(),
            "type": "Reaction",
            "scope": "all",
            "to": [],
            "payload": {"values": [value]},
            "links": {"sendMessageStatus": callbacks.conversation("sendMessageStatus")},
        }],
    })
}

/// Reads reaction events from the conversation's receiveMessage callback.
/// Non-reaction messages and identities without a stable participant id are
/// ignored so the presentation layer never guesses which tile to animate.
pub fn parse_incoming_reactions(body: &Value) -> Vec<IncomingMeetingReaction> {
    const MAX_MESSAGES: usize = 32;
    const MAX_VALUES: usize = 16;
    const MAX_ID_BYTES: usize = 512;

    fn safe_id(value: Option<&Value>, max_len: usize) -> Option<String> {
        value
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty() && id.len() <= max_len && !id.chars().any(char::is_control))
            .map(str::to_owned)
    }

    let envelope = body.get("receiveMessage").unwrap_or(body);
    let messages: Vec<&Value> = match envelope.get("messageContent") {
        Some(Value::Array(messages)) => messages.iter().take(MAX_MESSAGES).collect(),
        _ => vec![envelope],
    };
    let top_from = envelope.get("from");
    let mut reactions = Vec::new();
    for message in messages {
        if !message
            .get("type")
            .and_then(Value::as_str)
            .is_some_and(|kind| kind.eq_ignore_ascii_case("Reaction"))
        {
            continue;
        }
        let from = message.get("from").or(top_from);
        let Some(participant_id) = safe_id(from.and_then(|from| from.get("id")), MAX_ID_BYTES)
        else {
            continue;
        };
        let endpoint_participant_id = safe_id(from.and_then(|from| from.get("participantId")), 256);
        let Some(values) = message
            .get("payload")
            .and_then(|payload| payload.get("values"))
            .and_then(Value::as_array)
        else {
            continue;
        };
        for value in values.iter().take(MAX_VALUES) {
            let Some(kind) = value
                .get("name")
                .and_then(Value::as_str)
                .and_then(MeetingReactionKind::from_wire)
            else {
                continue;
            };
            let count = value
                .get("count")
                .and_then(Value::as_u64)
                .and_then(|count| u32::try_from(count).ok())
                .unwrap_or(1)
                .clamp(1, 100);
            let skin_tone = value
                .pointer("/attributes/skinTone")
                .and_then(|tone| {
                    tone.as_u64()
                        .and_then(|tone| u8::try_from(tone).ok())
                        .or_else(|| tone.as_str()?.trim().parse::<u8>().ok())
                })
                .filter(|tone| (1..=5).contains(tone));
            let reaction_id = safe_id(value.get("id"), 128);
            reactions.push(IncomingMeetingReaction {
                reaction_id,
                participant_id: participant_id.clone(),
                endpoint_participant_id: endpoint_participant_id.clone(),
                kind,
                skin_tone,
                count,
            });
        }
    }
    reactions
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
    let endpoint_states = participant_media_endpoints(participant)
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

/// Whether Teams explicitly blocked this participant's audio stream. This is
/// distinct from the endpoint's local mute preference and must not be hidden
/// by an optimistic local microphone toggle.
pub fn participant_server_microphone_muted(participant: &Value) -> bool {
    participant_media_endpoints(participant)
        .into_iter()
        .any(|endpoint| {
            endpoint.get("serverMuted").and_then(Value::as_bool) == Some(true)
                || endpoint_media_streams(endpoint).into_iter().any(|stream| {
                    stream
                        .get("type")
                        .and_then(Value::as_str)
                        .is_some_and(|kind| {
                            matches!(
                                kind.to_ascii_lowercase().as_str(),
                                "audio" | "audio-teleconferencing"
                            )
                        })
                        && stream.get("serverMuted").and_then(Value::as_bool) == Some(true)
                })
        })
}

/// Resolves the mute state for one outgoing audio source. This keeps a muted
/// endpoint from inheriting an open state from another device that shares the
/// same participant identity.
pub fn participant_audio_source_muted(
    participant: &Value,
    endpoint: &Value,
    stream: &Value,
) -> Option<bool> {
    if stream.get("serverMuted").and_then(Value::as_bool) == Some(true) {
        return Some(true);
    }

    // A server mute is a hard block, but `serverMuted: false` only means the
    // service is not forcing the mute. Prefer the participant's own endpoint
    // state whenever it is present, and use the stream value only as a fallback
    // when the local microphone state is otherwise unknown.
    endpoint_explicit_microphone_muted(endpoint)
        .or_else(|| {
            participant
                .get("isMuted")
                .and_then(Value::as_bool)
                .or_else(|| participant.get("muted").and_then(Value::as_bool))
        })
        .or_else(|| stream.get("serverMuted").and_then(Value::as_bool))
}

/// Returns endpoint objects in the roster's supported object or array shapes,
/// including participant-level media streams when the server places them there.
pub fn participant_media_endpoints(participant: &Value) -> Vec<&Value> {
    let mut endpoints = match participant.get("endpoints") {
        Some(Value::Object(endpoints)) => endpoints.values().collect(),
        Some(Value::Array(endpoints)) => endpoints.iter().collect(),
        _ => Vec::new(),
    };
    if participant.get("call").is_some() || participant.get("mediaStreams").is_some() {
        endpoints.push(participant);
    }
    endpoints
}

/// Reads a call's media streams from either the nested call object or the
/// flattened roster endpoint shape.
pub fn endpoint_media_streams(endpoint: &Value) -> Vec<&Value> {
    endpoint
        .pointer("/call/mediaStreams")
        .and_then(Value::as_array)
        .or_else(|| endpoint.get("mediaStreams").and_then(Value::as_array))
        .map(|streams| streams.iter().collect())
        .unwrap_or_default()
}

/// Treats an omitted direction as send-capable, matching the Teams roster
/// shape observed in existing clients. Explicit receive-only and server-muted
/// streams are excluded.
pub fn media_stream_is_sending(stream: &Value) -> bool {
    if stream.get("serverMuted").and_then(Value::as_bool) == Some(true) {
        return false;
    }
    stream
        .get("direction")
        .and_then(Value::as_str)
        .map(str::trim)
        .is_none_or(|direction| {
            direction.is_empty() || direction.to_ascii_lowercase().starts_with("send")
        })
}

fn endpoint_microphone_muted(endpoint: &Value) -> Option<bool> {
    let has_server_mute = endpoint_media_streams(endpoint).into_iter().any(|stream| {
        let kind = stream.get("type").and_then(Value::as_str);
        kind.is_some_and(|kind| {
            matches!(
                kind.to_ascii_lowercase().as_str(),
                "audio" | "audio-teleconferencing"
            )
        }) && stream.get("serverMuted").and_then(Value::as_bool) == Some(true)
    });
    if has_server_mute {
        Some(true)
    } else {
        endpoint_explicit_microphone_muted(endpoint)
    }
}

fn endpoint_explicit_microphone_muted(endpoint: &Value) -> Option<bool> {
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
    let has_explicit_mute = endpoint_states.contains(&Some(true));
    let has_explicit_unmute = endpoint_states.contains(&Some(false));

    if has_explicit_mute {
        Some(true)
    } else if has_explicit_unmute {
        Some(false)
    } else {
        // `serverMuted == false` only rules out a server-enforced mute. It
        // does not prove that the participant has opened their microphone.
        None
    }
}

/// Read the participant's hand rank from the roster row or its endpoints.
/// The outer option distinguishes an update carrying a state collection from
/// one that does not touch state; `Some(None)` explicitly lowers the hand.
/// Match the roster parser used by Teams clients: a row-level raised hand wins,
/// otherwise inspect endpoint state collections when present.
pub fn participant_raised_hand_rank_update(participant: &Value) -> Option<Option<u64>> {
    fn rank(states: &Value) -> Option<u64> {
        let is_raised_hand = |state: &&Value| {
            state
                .get("stateType")
                .or_else(|| state.get("type"))
                .and_then(Value::as_str)
                .is_some_and(|state_type| state_type.eq_ignore_ascii_case("raiseHands"))
        };
        let state = match states {
            Value::Array(states) => states.iter().take(64).find(is_raised_hand),
            Value::Object(states) => states.values().take(64).find(is_raised_hand),
            _ => None,
        }?;
        Some(
            state
                .get("typeRank")
                .or_else(|| state.get("rank"))
                .and_then(Value::as_u64)
                .unwrap_or(1),
        )
    }

    let participant_states = participant
        .get("publishedStates")
        .or_else(|| participant.get("states"));
    let participant_rank = participant_states.and_then(rank);
    if participant_rank.is_some() {
        return Some(participant_rank);
    }

    let endpoints = match participant.get("endpoints") {
        Some(Value::Object(endpoints)) => endpoints.values().collect::<Vec<_>>(),
        Some(Value::Array(endpoints)) => endpoints.iter().collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    let state_updates = endpoints
        .iter()
        .filter_map(|endpoint| {
            endpoint
                .get("publishedStates")
                .or_else(|| endpoint.get("states"))
        })
        .collect::<Vec<_>>();
    if !state_updates.is_empty() {
        return Some(state_updates.iter().find_map(|states| rank(states)));
    }

    participant_states.map(|_| None)
}

pub fn participant_has_left(participant: &Value) -> bool {
    if participant.is_null() {
        return true;
    }
    // Microsoft Graph's meeting roster delta marks removed participants with
    // `removedState` (an empty object is still a removal tombstone). The
    // in-call Teams roster callback can carry the same participant shape.
    if participant
        .get("removedState")
        .is_some_and(|removed_state| !removed_state.is_null())
    {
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

/// A roster snapshot or delta as delivered by a Teams conversation callback.
/// `participants` is normalized to `(participant id, row)` pairs while keeping
/// the borrowed rows available to the call-state reducer.
pub struct ParsedRosterUpdate<'a> {
    pub root: &'a Value,
    pub participants: Vec<(String, &'a Value)>,
    pub kind: &'static str,
    pub shape: &'static str,
    pub sequence_number: Option<&'a Value>,
    pub participant_counts: Option<&'a Value>,
    wrapper_key: Option<&'static str>,
}

/// Parse the object and array roster forms Teams uses for conversation state.
/// Invitation `participants.from/to` objects are not roster updates.
pub fn parse_roster_update(body: &Value) -> Option<ParsedRosterUpdate<'_>> {
    fn participants(root: &Value) -> Option<&Value> {
        root.get("participants")
            .or_else(|| root.get("participants@delta"))
    }

    let (root, wrapper_key) = ["roster", "rosterUpdate"]
        .into_iter()
        .find_map(|key| {
            body.get(key)
                .filter(|root| participants(root).is_some())
                .map(|root| (root, Some(key)))
        })
        .or_else(|| {
            let roster_participants = participants(body)?;
            let is_delta = body.get("participants@delta").is_some();
            let invitation = !is_delta
                && (roster_participants.get("from").is_some()
                    || roster_participants.get("to").is_some());
            (matches!(roster_participants, Value::Object(_) | Value::Array(_)) && !invitation)
                .then_some((body, None))
        })?;

    let participants_value = participants(root)?;
    let (shape, participants) = match participants_value {
        Value::Object(map) => (
            "object",
            map.iter()
                .map(|(key, row)| {
                    let id = row
                        .get("mri")
                        .and_then(Value::as_str)
                        .or_else(|| row.get("id").and_then(Value::as_str))
                        .unwrap_or(key)
                        .to_owned();
                    (id, row)
                })
                .collect(),
        ),
        Value::Array(rows) => (
            "array",
            rows.iter()
                .filter_map(|row| {
                    let id = row
                        .get("mri")
                        .and_then(Value::as_str)
                        .or_else(|| row.get("id").and_then(Value::as_str))?;
                    Some((id.to_owned(), row))
                })
                .collect(),
        ),
        _ => return None,
    };
    let kind = if root
        .get("type")
        .and_then(Value::as_str)
        .is_some_and(|kind| kind.eq_ignore_ascii_case("full"))
    {
        "full"
    } else {
        "delta"
    };

    Some(ParsedRosterUpdate {
        root,
        participants,
        kind,
        shape,
        sequence_number: root
            .get("sequenceNumber")
            .or_else(|| body.get("sequenceNumber")),
        participant_counts: root
            .get("participantCounts")
            .or_else(|| body.get("participantCounts")),
        wrapper_key,
    })
}

/// Return a roster with an object keyed by stable participant identity.
/// Keeping the call's internal representation canonical lets existing media
/// and UI projections continue to consume one shape even when a server update
/// used an array or a `rosterUpdate` wrapper.
pub fn canonicalize_roster(body: &Value) -> Value {
    let Some(parsed) = parse_roster_update(body) else {
        return body.clone();
    };

    let mut normalized = parsed.root.clone();
    let mut participants = Map::new();
    for (id, row) in parsed.participants {
        participants.insert(id, row.clone());
    }
    normalized["participants"] = Value::Object(participants);

    if let Some(wrapper_key) = parsed.wrapper_key
        && let Some(outer) = body.as_object()
        && let Some(normalized_object) = normalized.as_object_mut()
    {
        for (key, value) in outer {
            if key != wrapper_key && !normalized_object.contains_key(key) {
                normalized_object.insert(key.clone(), value.clone());
            }
        }
    }

    normalized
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

    fn collect(
        value: &Value,
        depth: usize,
        current: &mut Option<String>,
        legacy: &mut Option<String>,
    ) {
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

fn protocol_link(value: &Value) -> Option<String> {
    value
        .as_str()
        .or_else(|| value.get("href").and_then(Value::as_str))
        .or_else(|| value.get("url").and_then(Value::as_str))
        .filter(|url| !url.is_empty())
        .map(str::to_owned)
}

/// Collects link objects from a signaling envelope, preserving the server's
/// names so a newer conversation update can replace stale leave or mute URLs.
pub fn signaling_links_from(body: &Value) -> BTreeMap<String, String> {
    fn collect(value: &Value, depth: usize, links: &mut BTreeMap<String, String>) {
        if depth > 8 {
            return;
        }
        match value {
            Value::Object(map) => {
                if let Some(Value::Object(links_object)) = map.get("links") {
                    for (name, value) in links_object {
                        if let Some(url) = protocol_link(value) {
                            links.insert(name.clone(), url);
                        }
                    }
                }
                for child in map.values() {
                    collect(child, depth + 1, links);
                }
            }
            Value::Array(items) => {
                for child in items {
                    collect(child, depth + 1, links);
                }
            }
            _ => {}
        }
    }

    let mut links = BTreeMap::new();
    collect(body, 0, &mut links);
    links
}

/// Finds the current mixer endpoint used to enable or retire an outgoing
/// camera media line.
pub fn update_media_descriptions_link(body: &Value) -> Option<String> {
    fn collect(value: &Value, depth: usize, result: &mut Option<String>) {
        if depth > 8 {
            return;
        }
        match value {
            Value::Object(map) => {
                if let Some(Value::Object(links)) = map.get("links") {
                    for (name, value) in links {
                        if name.eq_ignore_ascii_case("updateMediaDescriptions") {
                            *result = protocol_link(value);
                        }
                    }
                }
                for child in map.values() {
                    collect(child, depth + 1, result);
                }
            }
            Value::Array(items) => {
                for child in items {
                    collect(child, depth + 1, result);
                }
            }
            _ => {}
        }
    }

    let mut result = None;
    collect(body, 0, &mut result);
    result
}

/// The call acceptance callback includes the URL to which the client must
/// acknowledge the accepted SDP answer.
pub fn acceptance_acknowledgement_link(acceptance: &Value) -> Option<String> {
    acceptance
        .pointer("/links/acknowledgement")
        .and_then(protocol_link)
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

/// Callback registrations sent after the Teams controller accepts the call.
pub fn call_acceptance_acknowledgement_body(callbacks: &CallbackLinks) -> Value {
    json!({
        "callAcceptanceAcknowledgement": {
            "links": {
                "mediaRenegotiation": callbacks.call("mediaRenegotiation"),
                "transfer": callbacks.call("transfer"),
                "replacement": callbacks.call("replacement"),
                "balanceUpdate": callbacks.call("balanceUpdate"),
                "retargetCompletion": callbacks.call("retargetCompletion"),
                "controlVideoStreaming": callbacks.call("controlVideoStreaming"),
                "updateMediaDescriptions": callbacks.call("updateMediaDescriptions"),
            }
        }
    })
}

/// Preserve opaque `/meet/` invitations for epconv. Legacy invitations provide
/// a thread and message, with optional tenant/organizer context. A public URL
/// is never converted to a guessed thread or a second conversation.
pub fn target_from_join_url(join_url: &str) -> Option<MeetingTarget> {
    if join_url.len() > 16 * 1024 || join_url.chars().any(char::is_control) {
        return None;
    }
    let parsed = Url::parse(join_url.trim()).ok()?;
    let public_code_link = parsed.path().starts_with("/meet/");
    let trusted_host = matches!(
        parsed.host_str(),
        Some("teams.microsoft.com" | "teams.cloud.microsoft")
    ) || (public_code_link && parsed.host_str() == Some("teams.live.com"));
    if parsed.scheme() != "https"
        || !trusted_host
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
        direct_callee: None,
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
        let passcode = parsed
            .query_pairs()
            .find(|(name, _)| name == "p")
            .map(|(_, value)| value.into_owned());
        target.meeting_data = Some(json!({
            "meetingCode": code,
            "passcode": passcode,
            "meetingUrl": parsed.as_str(),
        }));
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
        direct_callee: None,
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
        "endpointState": endpoint_state(2),
    })
}

/// Resolve a public `/meet/` invitation without creating a media call.
/// The conversation request subscribes only to roster updates so prejoin can
/// show people already in the meeting before the user joins.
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
        "endpointState": endpoint_state(2),
        "meetingData": meeting_data,
        "meetingPreferences": {"shouldResurrect": "resurrect"},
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
    endpoint_state_sequence: u32,
    muted: bool,
) -> Value {
    let call_links = link_map(&CALL_LINK_NAMES, |name| callbacks.call(name));
    let request = json!({
        "conversationType": null,
        "subject": null,
        "suppressDialout": meeting.direct_callee.is_none(),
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

    let recipients = meeting.direct_callee.as_ref().map_or_else(
        || json!([]),
        |callee| json!([{"id": callee, "participantId": from.participant_id}]),
    );
    let mut body = json!({
        "conversationRequest": request,
        "contentSharing": null,
        "participants": {"from": from.wire(), "to": recipients},
        "capabilities": null,
        "endpointCapabilities": ENDPOINT_CAPABILITIES,
        "clientEndpointCapabilities": CLIENT_ENDPOINT_CAPABILITIES,
        "endpointMetadata": {"holographicCapabilities": 3},
        "groupContext": null,
        "groupChat": meeting.group_chat(),
        "meetingInfo": meeting.meeting_info(),
        "endpointState": endpoint_state(endpoint_state_sequence),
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

/// Accept an attached incoming invitation with a real SDP answer and the
/// callback links owned by its existing realtime endpoint.
pub(crate) fn incoming_acceptance_body(
    from: &MeetingParticipant,
    callbacks: &CallbackLinks,
    sdp: &str,
    media_leg: &str,
    modalities: &[&str],
) -> Value {
    json!({"callAcceptance":{
        "acceptedBy":from.wire(),"acceptedCallModalities":modalities,
        "endpointCapabilities":ENDPOINT_CAPABILITIES,"clientEndpointCapabilities":CLIENT_ENDPOINT_CAPABILITIES,
        "links":link_map(&["end","mediaRenegotiation","transfer","replacement","balanceUpdate","retargetCompletion","updateMediaDescriptions"],|name|callbacks.call(name)),
        "clientContentForMediaController":{"controlVideoStreaming":callbacks.call("controlVideoStreaming"),"csrcInfo":callbacks.call("csrcInfo")},
        "mediaContent":{"contentType":SDP_CONTENT_TYPE,"blob":sdp,"clientLocation":"DE","mediaLegId":media_leg,"mediaDescriptions":{"descriptions":[],"requestId":1}},
        "pstnContent":{"emergencyCallCountry":"","platformName":PLATFORM_NAME,"publicApiCall":false},"callKeepAliveInterval":null
    }})
}

/// Build the direct outgoing invitation used to ring the official Teams Echo
/// Test Bot after the native media call has been created.
pub fn echo_test_bot_invitation_body(
    from: &MeetingParticipant,
    callbacks: &CallbackLinks,
    thread_id: &str,
) -> Value {
    json!({
        "disableUnmute": false,
        "participants": {
            "from": from.wire(),
            "to": [{"id": ECHO_TEST_BOT_MRI, "participantId": from.participant_id}],
        },
        "participantInvitationData": {
            "callModalities": ["Audio"],
            "callDirection": "Outgoing",
        },
        "callInvitation": {"callModalities": ["Audio"], "replaces": null, "transferor": null},
        "replacementDetails": null,
        "groupContext": null,
        "groupChat": {"threadId": thread_id, "messageId": null},
        "links": {
            "addParticipantSuccess": callbacks.conversation("addParticipantSuccess"),
            "addParticipantFailure": callbacks.conversation("addParticipantFailure"),
        },
    })
}

/// Returns the controller's documented add operation while preserving its
/// query string. The caller still validates the returned host before sending.
pub fn echo_test_bot_add_url(controller: &str) -> Result<String> {
    let mut target = Url::parse(controller)
        .map_err(|_| MeetingProtocolError::new("invalid conversation controller"))?;
    if target.scheme() != "https" || target.host_str().is_none() {
        return Err(MeetingProtocolError::new("invalid conversation controller"));
    }
    let path = target.path().trim_end_matches('/').to_owned();
    if path.is_empty() || path.len() > 2048 || path.contains("..") {
        return Err(MeetingProtocolError::new("invalid conversation controller"));
    }
    target.set_path(&format!("{path}/add"));
    Ok(target.to_string())
}

/// Creates the internal meeting-shaped URL consumed by the existing join
/// coordinator for a direct bot call. It is parsed locally and never fetched.
pub fn echo_test_bot_join_url(thread_id: &str) -> Result<String> {
    if !valid_thread_id(thread_id) {
        return Err(MeetingProtocolError::new("invalid Echo Test Bot thread"));
    }
    Ok(format!(
        "https://teams.microsoft.com{MEETUP_PATH}{thread_id}/0"
    ))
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

pub fn remove_participant_body(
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

pub fn participant_role_body(
    from: &MeetingParticipant,
    participant_id: &str,
    role: crate::domain::meeting::MeetingParticipantRole,
) -> Result<Value> {
    let role = role
        .wire()
        .filter(|role| matches!(*role, "presenter" | "attendee"))
        .ok_or_else(|| MeetingProtocolError::new("invalid participant role"))?;
    Ok(json!({
        "from": from.wire(),
        "scope": "specified",
        "to": [{"id": participant_id, "meetingRole": role}],
    }))
}

pub fn spotlight_participant_body(
    from: &MeetingParticipant,
    participant_id: &str,
    sequence_number: u32,
) -> Value {
    json!({
        "from": from.wire(),
        "publishedState": {
            "stateType": "spotlight",
            "level": "user",
            "content": {},
            "sequenceNumber": sequence_number,
        },
        "scope": "specified",
        "to": [{"id": participant_id}],
    })
}

pub fn remove_spotlight_body(
    from: &MeetingParticipant,
    sequence_number: u32,
    state_ids: &[String],
) -> Value {
    remove_states_body(from, sequence_number, state_ids)
}

pub fn remove_states_body(
    from: &MeetingParticipant,
    sequence_number: u32,
    state_ids: &[String],
) -> Value {
    json!({
        "from": from.wire(),
        "sequenceNumber": sequence_number,
        "scope": "specified",
        "stateIds": state_ids,
    })
}

pub fn meeting_lock_body(from: &MeetingParticipant, locked: bool, sequence_number: u32) -> Value {
    json!({
        "from": from.wire(),
        "meetingSettings": {"lockMeeting": locked},
        "sequenceNumber": sequence_number,
    })
}

pub fn attendee_state_body(
    from: &MeetingParticipant,
    state_type: &str,
    sequence_number: u32,
    participant_id: &str,
) -> Value {
    json!({
        "from": from.wire(),
        "publishedState": {
            "stateType": state_type,
            "level": "user",
            "content": {},
            "sequenceNumber": sequence_number,
        },
        "scope": "specified",
        "to": [{"id": participant_id}],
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
    let roster = parse_roster_update(body).map(|_| canonicalize_roster(body));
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

fn endpoint_state(sequence: u32) -> Value {
    json!({
        "endpointStateSequenceNumber": sequence,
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
    fn update_media_descriptions_link_reads_nested_mixer_link_forms() {
        let body = json!({
            "callAcceptance": {"links": {
                "updateMediaDescriptions": {"href": "https://teams.example/update-media"}
            }}
        });
        assert_eq!(
            update_media_descriptions_link(&body).as_deref(),
            Some("https://teams.example/update-media")
        );
        assert_eq!(update_media_descriptions_link(&json!({})), None);
    }

    #[test]
    fn acceptance_acknowledgement_body_registers_media_callbacks() {
        let callbacks = CallbackLinks::new("https://trouter.example/session/", "call-12");
        let body = call_acceptance_acknowledgement_body(&callbacks);
        let links = &body["callAcceptanceAcknowledgement"]["links"];
        assert!(
            links["controlVideoStreaming"]
                .as_str()
                .is_some_and(|url| url.contains("/call/controlVideoStreaming/"))
        );
        assert!(
            links["updateMediaDescriptions"]
                .as_str()
                .is_some_and(|url| url.contains("/call/updateMediaDescriptions/"))
        );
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
    fn audio_source_mute_uses_its_own_endpoint_state() {
        let participant = json!({
            "endpoints": [
                {"endpointState": {"state": {"isMuted": true}}},
                {"endpointState": {"state": {"isMuted": false}}}
            ]
        });
        let endpoints = participant["endpoints"].as_array().unwrap();
        let stream = json!({"type": "audio", "serverMuted": false});

        assert_eq!(
            participant_audio_source_muted(&participant, &endpoints[0], &stream),
            Some(true)
        );
        assert_eq!(
            participant_audio_source_muted(&participant, &endpoints[1], &stream),
            Some(false)
        );
    }

    #[test]
    fn audio_source_server_mute_wins_over_open_endpoint() {
        let participant = json!({
            "isMuted": false,
            "endpoints": {"ep": {"isMuted": false}}
        });
        let endpoint = &participant["endpoints"]["ep"];

        assert_eq!(
            participant_audio_source_muted(
                &participant,
                endpoint,
                &json!({"type": "audio", "serverMuted": true})
            ),
            Some(true)
        );
    }

    #[test]
    fn participant_mute_reads_server_muted_root_streams() {
        assert_eq!(
            participant_microphone_muted(&json!({
                "mediaStreams": [{
                    "type": "audio",
                    "direction": "sendonly",
                    "serverMuted": true
                }]
            })),
            Some(true)
        );
    }

    #[test]
    fn participant_media_helpers_accept_endpoint_arrays_and_root_streams() {
        let participant = json!({
            "endpoints": [{"call": {"mediaStreams": [{"type": "audio"}]}}],
            "mediaStreams": [{"type": "video"}]
        });
        let endpoints = participant_media_endpoints(&participant);
        assert_eq!(endpoints.len(), 2);
        assert_eq!(endpoint_media_streams(endpoints[0]).len(), 1);
        assert_eq!(endpoint_media_streams(endpoints[1]).len(), 1);
        assert!(media_stream_is_sending(&json!({"type": "video"})));
        assert!(!media_stream_is_sending(
            &json!({"type": "video", "direction": "recvonly"})
        ));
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
    fn echo_test_bot_join_url_round_trips_the_validated_chat_thread() {
        let thread = "19:thread-guid@thread.v2";
        let url = echo_test_bot_join_url(thread).expect("test bot URL");
        let target = target_from_join_url(&url).expect("parsed thread URL");
        assert_eq!(target.thread_id.as_deref(), Some(thread));
        assert!(echo_test_bot_join_url("19:not-a-thread").is_err());
    }

    #[test]
    fn direct_test_bot_join_and_ring_use_only_the_official_echo_bot() {
        let thread = "19:thread-guid@thread.v2";
        let participant = MeetingParticipant {
            mri: "8:orgid:user-123".into(),
            display_name: "Local user".into(),
            endpoint_id: "endpoint-1".into(),
            participant_id: "participant-1".into(),
            language_id: "en-us".into(),
        };
        let callbacks = CallbackLinks::new("https://trouter.example/session/", "call-test");
        let target = MeetingTarget {
            thread_id: Some(thread.into()),
            message_id: None,
            tenant_id: None,
            organizer_id: None,
            reply_chain_message_id: None,
            meeting_data: None,
            direct_callee: Some(ECHO_TEST_BOT_MRI.into()),
        };
        let modalities = vec!["Audio".to_owned()];
        let join = join_body(
            &participant,
            &callbacks,
            &target,
            "v=0",
            "media-leg-1",
            &modalities,
            2,
            true,
        );
        assert_eq!(join["conversationRequest"]["suppressDialout"], false);
        assert_eq!(
            join["participants"]["to"],
            json!([{"id": ECHO_TEST_BOT_MRI, "participantId": "participant-1"}])
        );
        assert_eq!(join["groupChat"]["messageId"], Value::Null);

        let ring = echo_test_bot_invitation_body(&participant, &callbacks, thread);
        assert_eq!(ring["participants"]["to"][0]["id"], ECHO_TEST_BOT_MRI);
        assert_eq!(
            ring["participantInvitationData"]["callDirection"],
            "Outgoing"
        );
        assert_eq!(
            ring["participantInvitationData"]["callModalities"],
            json!(["Audio"])
        );
        assert_eq!(ring["groupChat"]["threadId"], thread);
        assert_eq!(
            echo_test_bot_add_url("https://region.teams.microsoft.com/controller?from=update")
                .unwrap(),
            "https://region.teams.microsoft.com/controller/add?from=update"
        );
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

    #[test]
    fn reaction_message_uses_conversation_send_link_contract() {
        let participant = MeetingParticipant {
            mri: "8:orgid:local-1".to_owned(),
            display_name: "Local person".to_owned(),
            endpoint_id: "endpoint-1".to_owned(),
            participant_id: "participant-1".to_owned(),
            language_id: "pt-BR".to_owned(),
        };
        let callbacks = CallbackLinks::new("https://trouter.example/session/", "call-77");
        let body = send_reaction_body(
            &participant,
            MeetingReactionKind::Applause,
            Some(4),
            "reaction-1",
            &callbacks,
        );
        let message = &body["messageContent"][0];
        assert_eq!(body["from"]["id"], "8:orgid:local-1");
        assert_eq!(message["type"], "Reaction");
        assert_eq!(message["scope"], "all");
        assert_eq!(message["to"], json!([]));
        assert_eq!(message["payload"]["values"][0]["name"], "applause");
        assert_eq!(message["payload"]["values"][0]["attributes"]["skinTone"], 4);
        assert!(
            message["links"]["sendMessageStatus"]
                .as_str()
                .expect("status callback")
                .ends_with("/conversation/sendMessageStatus/")
        );
    }

    #[test]
    fn receive_message_parser_keeps_only_supported_reactions_with_sender_ids() {
        let body = json!({
            "from": {"id": "8:orgid:remote-1", "participantId": "endpoint-remote"},
            "messageContent": [
                {
                    "type": "Reaction",
                    "payload": {"values": [
                        {"id": "rx-1", "name": "LIKE", "count": 2,
                         "attributes": {"skinTone": "3"}},
                        {"id": "rx-unsupported", "name": "wave"}
                    ]}
                },
                {"type": "Text", "content": "not a reaction"},
                {"type": "Reaction", "payload": {"values": [{"name": "heart"}]}}
            ]
        });
        let parsed = parse_incoming_reactions(&body);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].reaction_id.as_deref(), Some("rx-1"));
        assert_eq!(parsed[0].participant_id, "8:orgid:remote-1");
        assert_eq!(
            parsed[0].endpoint_participant_id.as_deref(),
            Some("endpoint-remote")
        );
        assert_eq!(parsed[0].kind, MeetingReactionKind::Like);
        assert_eq!(parsed[0].skin_tone, Some(3));
        assert_eq!(parsed[0].count, 2);
        assert_eq!(parsed[1].kind, MeetingReactionKind::Heart);

        let missing_sender = json!({"type":"Reaction","payload":{"values":[{"name":"like"}]}});
        assert!(parse_incoming_reactions(&missing_sender).is_empty());
    }

    #[test]
    fn reaction_permission_is_only_explicit_when_server_reports_it() {
        assert_eq!(
            reactions_disabled(&json!({"meetingDetails":{"disableReactions":true}})),
            Some(true)
        );
        assert_eq!(
            reactions_disabled(&json!({"disableReactions":false})),
            Some(false)
        );
        assert_eq!(reactions_disabled(&json!({})), None);
    }
}
