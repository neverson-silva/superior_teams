use std::collections::BTreeMap;
use std::io::Read;

use base64::Engine;
use chatsvc::TrouterCallback;
use flate2::read::GzDecoder;
use serde_json::{Value, json};

use crate::end::{EndKind, classify_end};
use crate::error::{Error, Result};
use crate::reaction::{ReactionEvent, parse_reactions};
use crate::transfer::{TransferEvent, completion};

const CALLBACK_ROOT: &str = "callAgent/";
const GZIP_ENCODING: &str = "gzip";
const MAX_INFLATED_BYTES: u64 = 8 * 1024 * 1024;
const SPEAKER_KEYS: [&str; 7] = [
    "csrcs",
    "csrc",
    "sources",
    "sourceIds",
    "dominantSpeakers",
    "activeSpeakers",
    "speakers",
];
const MAX_SPEAKER_DEPTH: usize = 4;

const MAX_FIND_DEPTH: usize = 6;

/// First value under `key` anywhere in `value`; Teams nests the same field at different depths.
pub(crate) fn find_key<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    find_key_within(value, key, 0)
}

fn find_key_within<'a>(value: &'a Value, key: &str, depth: usize) -> Option<&'a Value> {
    if depth > MAX_FIND_DEPTH {
        return None;
    }
    match value {
        Value::Object(map) => map.get(key).or_else(|| {
            map.values()
                .find_map(|child| find_key_within(child, key, depth + 1))
        }),
        Value::Array(items) => items
            .iter()
            .find_map(|item| find_key_within(item, key, depth + 1)),
        _ => None,
    }
}

pub fn decode_body(callback: &TrouterCallback) -> Result<Value> {
    let text = if callback
        .content_encoding
        .as_deref()
        .is_some_and(|encoding| encoding.eq_ignore_ascii_case(GZIP_ENCODING))
    {
        inflate(&callback.body)?
    } else {
        callback.body.clone()
    };
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&text)
        .map_err(|error| Error::Callback(format!("body is not JSON: {error}")))
}

fn inflate(body: &str) -> Result<String> {
    let compressed = base64::engine::general_purpose::STANDARD
        .decode(body.trim())
        .map_err(|error| Error::Callback(format!("body is not base64: {error}")))?;
    let mut text = String::new();
    GzDecoder::new(compressed.as_slice())
        .take(MAX_INFLATED_BYTES)
        .read_to_string(&mut text)
        .map_err(|error| Error::Callback(format!("body is not gzip: {error}")))?;
    Ok(text)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallEnd {
    pub code: i64,
    pub sub_code: i64,
    pub phrase: String,
    pub accepted_elsewhere_by: Option<String>,
}

impl CallEnd {
    pub fn kind(&self) -> EndKind {
        classify_end(self.code, self.sub_code)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Acceptance {
    pub sdp: String,
    pub from_mixer: bool,
    pub links: BTreeMap<String, String>,
    pub controller_name: Option<String>,
    pub keep_alive_seconds: Option<u64>,
    pub accepted_by: Option<AcceptedBy>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptedBy {
    pub mri: String,
    pub display_name: String,
}

impl Acceptance {
    pub fn in_lobby(&self) -> bool {
        self.controller_name.as_deref() == Some(LOBBY_CONTROLLER)
    }
}

pub const LOBBY_CONTROLLER: &str = "lobby";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProgressStatus {
    Ringing,
    Forwarded,
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaAnswer {
    pub sdp: String,
    pub from_mixer: bool,
    pub no_ring_back: bool,
    pub links: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Renegotiation {
    pub sdp: String,
    pub new_offer: bool,
    pub escalation: bool,
    pub links: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaAcknowledgement {
    pub links: BTreeMap<String, String>,
    pub keys: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CallEvent {
    ConversationUpdate(Value),
    RosterUpdate(Value),
    Acceptance(Acceptance),
    Progress(ProgressStatus),
    MediaAnswer(MediaAnswer),
    MediaAcknowledgement(MediaAcknowledgement),
    MediaRenegotiation(Renegotiation),
    Speakers(Vec<u32>),
    ControlVideoStreaming(Value),
    AddParticipantSuccess(Value),
    AddParticipantFailure(Value),
    ConversationEnd(Value),
    Rejection(Value),
    RetargetCompletion(Value),
    Reactions(Vec<ReactionEvent>),
    LocalParticipantUpdate(Value),
    Replacement(Value),
    ContentShareUpdate(Value),
    ContentShareEnd(Value),
    Transfer(TransferEvent),
    End(CallEnd),
    Other { scope: String, event: String },
}

impl CallEvent {
    pub fn name(&self) -> String {
        match self {
            CallEvent::ConversationUpdate(_) => "conversation/conversationUpdate".into(),
            CallEvent::RosterUpdate(_) => "conversation/rosterUpdate".into(),
            CallEvent::Acceptance(_) => "call/acceptance".into(),
            CallEvent::Progress(_) => "call/progress".into(),
            CallEvent::MediaAnswer(_) => "call/mediaAnswer".into(),
            CallEvent::MediaAcknowledgement(_) => "call/mediaAcknowledgement".into(),
            CallEvent::MediaRenegotiation(_) => "call/mediaRenegotiation".into(),
            CallEvent::Speakers(_) => "call/speakers".into(),
            CallEvent::ControlVideoStreaming(_) => "call/controlVideoStreaming".into(),
            CallEvent::AddParticipantSuccess(_) => "conversation/addParticipantSuccess".into(),
            CallEvent::AddParticipantFailure(_) => "conversation/addParticipantFailure".into(),
            CallEvent::ConversationEnd(_) => "conversation/conversationEnd".into(),
            CallEvent::Rejection(_) => "call/rejection".into(),
            CallEvent::RetargetCompletion(_) => "call/retargetCompletion".into(),
            CallEvent::Reactions(_) => "conversation/receiveMessage".into(),
            CallEvent::LocalParticipantUpdate(_) => "conversation/localParticipantUpdate".into(),
            CallEvent::Replacement(_) => "call/replacement".into(),
            CallEvent::ContentShareUpdate(_) => "conversation/contentSharingUpdate".into(),
            CallEvent::ContentShareEnd(_) => "conversation/contentSharingEnd".into(),
            CallEvent::Transfer(_) => "call/transfer".into(),
            CallEvent::End(_) => "call/end".into(),
            CallEvent::Other { scope, event } => format!("{scope}/{event}"),
        }
    }
}

/// `path` is `callAgent/<callId>/<tag>/<call|conversation>/<event>/`.
pub fn classify(path: &str, body: Value) -> Result<(String, CallEvent)> {
    let (call_id, scope, event) = split_callback_path(path)?;
    let event = match (scope.as_str(), event.as_str()) {
        ("conversation", "conversationUpdate") => CallEvent::ConversationUpdate(body),
        ("conversation", "rosterUpdate") => CallEvent::RosterUpdate(body),
        ("conversation", "addParticipantSuccess") => CallEvent::AddParticipantSuccess(body),
        ("conversation", "receiveMessage") => CallEvent::Reactions(parse_reactions(&body)),
        ("conversation", "addParticipantFailure") => CallEvent::AddParticipantFailure(body),
        ("conversation", "conversationEnd") => CallEvent::ConversationEnd(body),
        ("call", "rejection") => CallEvent::Rejection(body),
        ("call", "retargetCompletion") => CallEvent::RetargetCompletion(body),
        ("conversation", "localParticipantUpdate") => CallEvent::LocalParticipantUpdate(body),
        ("conversation", "contentSharingUpdate") => CallEvent::ContentShareUpdate(body),
        ("conversation", "contentSharingEnd") => CallEvent::ContentShareEnd(body),
        ("call", "replacement") => CallEvent::Replacement(body),
        ("call", "transferAcceptance") => CallEvent::Transfer(TransferEvent::Accepted),
        ("call", "transferCompletion") => CallEvent::Transfer(completion(&body)),
        ("call", "acceptance") => CallEvent::Acceptance(acceptance(&body)?),
        ("call", "progress") => CallEvent::Progress(progress(&body)),
        ("call", "mediaAnswer") => CallEvent::MediaAnswer(media_answer(&body)?),
        ("call", "mediaAcknowledgement") => CallEvent::MediaAcknowledgement(MediaAcknowledgement {
            links: nested_links(&body),
            keys: object_keys(&body),
        }),
        ("call", "mediaRenegotiation") => CallEvent::MediaRenegotiation(renegotiation(&body)?),
        ("call", "csrcInfo" | "dominantSpeakerInfo") => CallEvent::Speakers(speaker_sources(&body)),
        ("call", "controlVideoStreaming") => CallEvent::ControlVideoStreaming(body),
        ("call", "end") => CallEvent::End(call_end(&body)),
        (scope, event) => CallEvent::Other {
            scope: scope.to_owned(),
            event: event.to_owned(),
        },
    };
    Ok((call_id, event))
}

pub fn callback_call_id(path: &str) -> Option<String> {
    split_callback_path(path)
        .ok()
        .map(|(call_id, _, _)| call_id)
}

pub fn is_acceptance_callback(path: &str) -> bool {
    matches!(split_callback_path(path), Ok((_, scope, event)) if scope == "call" && event == "acceptance")
}

fn split_callback_path(path: &str) -> Result<(String, String, String)> {
    let rest = path
        .strip_prefix(CALLBACK_ROOT)
        .ok_or_else(|| Error::Callback(format!("not a call callback: {path}")))?;
    let parts: Vec<&str> = rest.trim_end_matches('/').split('/').collect();
    let [call_id, _tag, scope, event] = parts.as_slice() else {
        return Err(Error::Callback(format!(
            "unexpected callback path shape ({} parts)",
            parts.len()
        )));
    };
    Ok((
        (*call_id).to_owned(),
        (*scope).to_owned(),
        (*event).to_owned(),
    ))
}

pub fn callback_tag(path_or_url: &str) -> Option<String> {
    let start = path_or_url.find(CALLBACK_ROOT)?;
    split_callback_path(&path_or_url[start..]).ok()?;
    path_or_url[start + CALLBACK_ROOT.len()..]
        .split('/')
        .nth(1)
        .map(str::to_owned)
}

pub fn acknowledgement_links(body: &Value) -> BTreeMap<String, String> {
    string_links(&body["callAcceptanceAcknowledgement"]["links"])
}

const LEG_LINK_NAMES: &[&str] = &[
    "mediaAnswer",
    "rejection",
    "mediaAcknowledgement",
    "acknowledgement",
    "updateMediaDescriptions",
    "applyChannelParameters",
    "controlVideoStreaming",
    "callLeg",
    "retargetCompletion",
    "mediaRenegotiation",
    "transfer",
    "replacement",
    "balanceUpdate",
];

fn link_url(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::to_owned)
        .or_else(|| value.get("href").and_then(Value::as_str).map(str::to_owned))
}

fn string_links(value: &Value) -> BTreeMap<String, String> {
    value
        .as_object()
        .map(|links| {
            links
                .iter()
                .filter_map(|(name, url)| Some((name.clone(), link_url(url)?)))
                .collect()
        })
        .unwrap_or_default()
}

/// Every call-leg `links` object in the payload. Escalation offers often put
/// `updateMediaDescriptions` next to the media holder, not inside it; keeping
/// only the holder's `mediaAnswer` left us posting at the ended leg.
pub fn nested_links(value: &Value) -> BTreeMap<String, String> {
    let mut links = BTreeMap::new();
    collect_leg_links(value, 0, &mut links);
    links
}

fn collect_leg_links(value: &Value, depth: usize, out: &mut BTreeMap<String, String>) {
    if depth > 8 {
        return;
    }
    match value {
        Value::Object(map) => {
            if let Some(links) = map.get("links") {
                let parsed = string_links(links);
                if parsed
                    .keys()
                    .any(|name| LEG_LINK_NAMES.contains(&name.as_str()))
                {
                    out.extend(parsed);
                }
            }
            for child in map.values() {
                collect_leg_links(child, depth + 1, out);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_leg_links(item, depth + 1, out);
            }
        }
        _ => {}
    }
}

pub fn object_keys(value: &Value) -> String {
    let Some(map) = value.as_object() else {
        return String::new();
    };
    let mut keys: Vec<&str> = map.keys().map(String::as_str).collect();
    keys.sort_unstable();
    keys.join(",")
}

fn acceptance(body: &Value) -> Result<Acceptance> {
    let accepted = &body["callAcceptance"];
    let media = &accepted["mediaContent"];
    let sdp = media["blob"]
        .as_str()
        .ok_or_else(|| Error::Callback("acceptance without mediaContent.blob".into()))?
        .to_owned();
    Ok(Acceptance {
        sdp,
        from_mixer: media["fromMixer"].as_bool().unwrap_or(false),
        links: string_links(&accepted["links"]),
        controller_name: accepted["controllerName"].as_str().map(str::to_owned),
        keep_alive_seconds: accepted["callKeepAliveInterval"].as_u64(),
        accepted_by: accepted["acceptedBy"]["id"].as_str().map(|mri| AcceptedBy {
            mri: mri.to_owned(),
            display_name: accepted["acceptedBy"]["displayName"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        }),
    })
}

fn progress(body: &Value) -> ProgressStatus {
    match body["callProgress"]["status"]
        .as_str()
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("ringing") => ProgressStatus::Ringing,
        Some("forwarded") => ProgressStatus::Forwarded,
        other => ProgressStatus::Other(other.unwrap_or_default().to_owned()),
    }
}

fn media_answer(body: &Value) -> Result<MediaAnswer> {
    let answer = &body["mediaAnswer"];
    let sdp = answer["mediaContent"]["blob"]
        .as_str()
        .ok_or_else(|| Error::Callback("mediaAnswer without mediaContent.blob".into()))?
        .to_owned();
    Ok(MediaAnswer {
        sdp,
        from_mixer: answer["mediaContent"]["fromMixer"]
            .as_bool()
            .unwrap_or(false),
        no_ring_back: answer["noRingBack"].as_bool().unwrap_or(false),
        links: string_links(&answer["links"]),
    })
}

/// The renegotiation message nests its offer under a key the captures do not show, so any object holding `mediaContent` counts.
fn media_holder(body: &Value) -> Option<&Value> {
    if body.get("mediaContent").is_some() {
        return Some(body);
    }
    body.as_object()?
        .values()
        .find(|value| value.get("mediaContent").is_some())
}

fn renegotiation(body: &Value) -> Result<Renegotiation> {
    let holder = media_holder(body)
        .ok_or_else(|| Error::Callback("mediaRenegotiation without mediaContent".into()))?;
    let media = &holder["mediaContent"];
    let sdp = media["blob"]
        .as_str()
        .ok_or_else(|| Error::Callback("mediaRenegotiation without mediaContent.blob".into()))?
        .to_owned();
    let mut links = nested_links(body);
    links.extend(string_links(&holder["links"]));
    Ok(Renegotiation {
        sdp,
        new_offer: media["newOffer"].as_bool().unwrap_or(false),
        escalation: media["escalationOccurring"].as_bool().unwrap_or(false)
            || media["isTwoPartyToMultiPartyEscalation"]
                .as_bool()
                .unwrap_or(false),
        links,
    })
}

/// Speaker lists come as arrays of source ids under keys the captures do not show.
pub fn speaker_sources(body: &Value) -> Vec<u32> {
    let mut sources = Vec::new();
    collect_sources(body, 0, &mut sources);
    sources.sort_unstable();
    sources.dedup();
    sources
}

fn collect_sources(value: &Value, depth: usize, sources: &mut Vec<u32>) {
    if depth > MAX_SPEAKER_DEPTH {
        return;
    }
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                if SPEAKER_KEYS.contains(&key.as_str()) {
                    push_ids(child, sources);
                } else {
                    collect_sources(child, depth + 1, sources);
                }
            }
        }
        Value::Array(items) => items
            .iter()
            .for_each(|item| collect_sources(item, depth + 1, sources)),
        _ => {}
    }
}

fn push_ids(value: &Value, sources: &mut Vec<u32>) {
    match value {
        Value::Number(number) => {
            sources.extend(number.as_u64().and_then(|id| u32::try_from(id).ok()))
        }
        Value::Array(items) => items.iter().for_each(|item| push_ids(item, sources)),
        Value::Object(map) => {
            if let Some(id) = map.get("sourceId") {
                push_ids(id, sources);
            }
        }
        _ => {}
    }
}

fn call_end(body: &Value) -> CallEnd {
    let end = &body["callEnd"];
    CallEnd {
        code: end["code"].as_i64().unwrap_or_default(),
        sub_code: end["subCode"].as_i64().unwrap_or_default(),
        phrase: end["phrase"].as_str().unwrap_or_default().to_owned(),
        accepted_elsewhere_by: end["acceptedElsewhereBy"]["displayName"]
            .as_str()
            .or_else(|| end["acceptedElsewhereBy"]["id"].as_str())
            .map(str::to_owned),
    }
}

/// Callback URLs the client invents under its Trouter `surl`; Trouter routes them to the socket without registration.
#[derive(Debug, Clone)]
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
        CallbackLinks {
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

pub fn acceptance_acknowledgement(links: &CallbackLinks) -> Value {
    json!({"callAcceptanceAcknowledgement": {"links": acceptance_links(links)}})
}

pub fn acceptance_links(links: &CallbackLinks) -> serde_json::Map<String, Value> {
    let names = [
        "mediaRenegotiation",
        "transfer",
        "replacement",
        "balanceUpdate",
        "retargetCompletion",
        "controlVideoStreaming",
        "updateMediaDescriptions",
    ];
    names
        .into_iter()
        .map(|name| (name.to_owned(), Value::String(links.call(name))))
        .collect()
}
