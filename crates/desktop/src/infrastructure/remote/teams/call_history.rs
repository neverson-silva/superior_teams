use std::collections::HashSet;

use chrono::{DateTime, Utc};
use serde_json::Value;
use url::Url;

use crate::{
    domain::call_history::{CallDirection, CallHistoryEntry, CallOutcome},
    errors::AppError,
};

use super::{StartupData, chat_service_messages_route};

const CALL_LOG_CONVERSATION: &str = "48:calllogs";
const CALL_LOG_PAGE_SIZE: usize = 200;

impl StartupData {
    pub(crate) async fn call_history(&self) -> Result<Vec<CallHistoryEntry>, AppError> {
        let route = chat_service_messages_route(CALL_LOG_CONVERSATION)?;
        let mut url = Url::parse(&route).map_err(|_| {
            AppError::new(
                "teams_call_history_url",
                "O endereço do histórico é inválido.",
            )
        })?;
        url.query_pairs_mut()
            .append_pair("view", "msnp24Equivalent")
            .append_pair("pageSize", &CALL_LOG_PAGE_SIZE.to_string());
        let body = self
            .get_chat_service_json(url.as_str(), "carregar histórico de chamadas")
            .await?;
        parse_call_history(&body)
    }
}

fn parse_call_history(body: &Value) -> Result<Vec<CallHistoryEntry>, AppError> {
    let messages = body
        .get("messages")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            AppError::new(
                "teams_call_history_shape",
                "O serviço de chamadas retornou uma resposta inválida.",
            )
        })?;
    let mut seen = HashSet::new();
    let mut entries = messages
        .iter()
        .filter_map(parse_call_history_entry)
        .filter(|entry| seen.insert(entry.id.clone()))
        .collect::<Vec<_>>();
    entries.sort_by(|left, right| right.started_at.cmp(&left.started_at));
    Ok(entries)
}

fn parse_call_history_entry(message: &Value) -> Option<CallHistoryEntry> {
    let value = match message.pointer("/properties/call-log")? {
        Value::String(raw) => serde_json::from_str::<Value>(raw).ok()?,
        object @ Value::Object(_) => object.clone(),
        _ => return None,
    };
    let direction = match value.get("callDirection")?.as_str()? {
        "incoming" => CallDirection::Incoming,
        "outgoing" => CallDirection::Outgoing,
        _ => return None,
    };
    let started_at = parse_time(value.get("startTime")?)?;
    let connected_at = value.get("connectTime").and_then(parse_time);
    let ended_at = value.get("endTime").and_then(parse_time);
    let duration_seconds = connected_at
        .zip(ended_at)
        .map(|(connected, ended)| (ended - connected).num_seconds().max(0));
    let connected = connected_at.is_some();
    let outcome = match value.get("callState").and_then(Value::as_str) {
        Some("accepted") => CallOutcome::Accepted,
        Some("declined") => CallOutcome::Declined,
        Some("missed") => CallOutcome::Missed,
        _ if connected => CallOutcome::Accepted,
        _ => CallOutcome::Missed,
    };
    let participant_key = match direction {
        CallDirection::Incoming => "originatorParticipant",
        CallDirection::Outgoing => "targetParticipant",
    };
    let id_key = match direction {
        CallDirection::Incoming => "originator",
        CallDirection::Outgoing => "target",
    };
    let participant = value.get(participant_key).unwrap_or(&Value::Null);
    let voicemail = participant.get("type").and_then(Value::as_str) == Some("voicemail");
    let peer_id = (!voicemail)
        .then(|| {
            nonempty_string(participant.get("id")).or_else(|| nonempty_string(value.get(id_key)))
        })
        .flatten();
    let peer_name = (!voicemail)
        .then(|| nonempty_string(participant.get("displayName")))
        .flatten();
    let id = nonempty_string(value.get("callId")).or_else(|| nonempty_string(message.get("id")))?;

    Some(CallHistoryEntry {
        id,
        started_at: started_at.to_rfc3339(),
        duration_seconds,
        direction,
        outcome,
        is_meeting: value.get("callType").and_then(Value::as_str) == Some("multiParty"),
        peer_id,
        peer_name,
        thread_id: nonempty_string(value.get("threadId")),
    })
}

fn parse_time(value: &Value) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value.as_str()?)
        .ok()
        .map(|time| time.with_timezone(&Utc))
}

fn nonempty_string(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}
