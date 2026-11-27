use std::{collections::HashSet, sync::Arc};

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::Value;
use session::{Request, Scope};

use crate::{
    application::call_history_remote::{CallHistoryFuture, CallHistoryRemote},
    domain::call_history::{CallDirection, CallHistoryEntry, CallOutcome},
    errors::AppError,
    infrastructure::{
        remote::{CHAT_SERVICE_RESOURCE, CHAT_SERVICE_SCOPE},
        security::auth_service::{AuthService, map_teams_session_error},
    },
};

const CALL_LOG_URL: &str = concat!(
    "https://teams.cloud.microsoft/api/chatsvc/emea/v1/users/ME/conversations/",
    "48%3Acalllogs/messages?view=msnp24Equivalent&pageSize=200"
);

#[derive(Clone)]
pub struct ChatServiceCallLogClient {
    auth: Arc<AuthService>,
}

impl ChatServiceCallLogClient {
    pub fn new(auth: Arc<AuthService>) -> Self {
        Self { auth }
    }

    async fn fetch(&self) -> Result<Vec<CallHistoryEntry>, AppError> {
        // This request shape is source-inferred from Rusty's calllog implementation.
        // Keep it isolated here; the Teams app binary's strings are not its evidence.
        let response = self
            .auth
            .session()
            .await?
            .send(
                Request::get(CALL_LOG_URL.to_string()),
                &Scope::new(CHAT_SERVICE_RESOURCE, CHAT_SERVICE_SCOPE),
            )
            .await
            .map_err(map_teams_session_error)?;

        match response.status {
            200..=299 => parse_call_logs(&response.body),
            401 => Err(AppError::new(
                "auth_required",
                "A sessão do Teams precisa ser renovada para carregar o histórico de chamadas.",
            )),
            403 => Err(AppError::new(
                "teams_scope_unavailable",
                format!(
                    "O Teams recusou o acesso ao histórico de chamadas com {CHAT_SERVICE_SCOPE}."
                ),
            )),
            429 => Err(AppError::new(
                "teams_rate_limited",
                "O Teams limitou a leitura do histórico de chamadas. Tente novamente em instantes.",
            )),
            status => Err(AppError::new(
                "teams_call_log_http",
                format!("O Teams respondeu com HTTP {status} ao carregar chamadas."),
            )),
        }
    }
}

impl CallHistoryRemote for ChatServiceCallLogClient {
    fn list_call_history(&self) -> CallHistoryFuture<'_> {
        Box::pin(self.fetch())
    }
}

fn parse_call_logs(body: &Value) -> Result<Vec<CallHistoryEntry>, AppError> {
    let messages = body["messages"].as_array().ok_or_else(|| {
        AppError::new(
            "teams_call_log_response",
            "O serviço de chamadas do Teams retornou uma resposta inválida.",
        )
    })?;
    let mut seen = HashSet::new();
    let mut entries = messages
        .iter()
        .filter_map(call_log_entry)
        .filter(|entry| seen.insert(entry.id.clone()))
        .collect::<Vec<_>>();
    entries.sort_by(|left, right| right.started_at.cmp(&left.started_at));
    Ok(entries)
}

fn call_log_entry(message: &Value) -> Option<CallHistoryEntry> {
    let log = call_log_value(message)?;
    let direction = match log.get("callDirection")?.as_str()? {
        "incoming" => CallDirection::Incoming,
        "outgoing" => CallDirection::Outgoing,
        _ => return None,
    };
    let started_at = timestamp(log.get("startTime")?)?;
    let connected_at = log.get("connectTime").and_then(timestamp);
    let ended_at = log.get("endTime").and_then(timestamp);
    let duration_seconds = connected_at
        .as_ref()
        .zip(ended_at.as_ref())
        .map(|(connected, ended)| (*ended - *connected).num_seconds().max(0));
    let outcome = match log.get("callState").and_then(Value::as_str) {
        Some("accepted") => CallOutcome::Accepted,
        Some("declined") => CallOutcome::Declined,
        Some("missed") => CallOutcome::Missed,
        _ if connected_at.is_some() => CallOutcome::Accepted,
        _ => CallOutcome::Missed,
    };
    let (peer_id, peer_name) = call_peer(&log, direction);
    let id = text(&log, "callId").or_else(|| text(message, "id"))?;
    Some(CallHistoryEntry {
        id,
        started_at: started_at.to_rfc3339_opts(SecondsFormat::Millis, true),
        duration_seconds,
        direction,
        outcome,
        is_meeting: log.get("callType").and_then(Value::as_str) == Some("multiParty"),
        peer_id,
        peer_name,
        thread_id: text(&log, "threadId"),
    })
}

fn call_log_value(message: &Value) -> Option<Value> {
    match message.pointer("/properties/call-log")? {
        Value::String(json) => serde_json::from_str(json).ok(),
        Value::Object(object) => Some(Value::Object(object.clone())),
        _ => None,
    }
}

fn call_peer(log: &Value, direction: CallDirection) -> (Option<String>, Option<String>) {
    let (participant_key, id_key) = match direction {
        CallDirection::Incoming => ("originatorParticipant", "originator"),
        CallDirection::Outgoing => ("targetParticipant", "target"),
    };
    let participant = log.get(participant_key).unwrap_or(&Value::Null);
    if participant.get("type").and_then(Value::as_str) == Some("voicemail") {
        return (None, None);
    }
    (
        text(participant, "id").or_else(|| text(log, id_key)),
        text(participant, "displayName"),
    )
}

fn text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)?
        .as_str()
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

fn timestamp(value: &Value) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value.as_str()?)
        .ok()
        .map(|time| time.with_timezone(&Utc))
}
