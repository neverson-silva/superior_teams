use serde_json::{Value, json};

use crate::error::{Error, Result};
use crate::signaling::{
    MeetingTarget, Participant, chat_thread_id, endpoint_state, subscribe_request,
};
use crate::trouter_events::CallbackLinks;

const RESURRECT: &str = "resurrect";

/// Conversation links are required: without them epconv answers 400 with an empty body.
pub fn resolve_body(from: &Participant, callbacks: &CallbackLinks, meeting_data: &Value) -> Value {
    json!({
        "conversationRequest": subscribe_request(callbacks),
        "participants": {"from": from.wire()},
        "groupChat": null,
        "meetingInfo": null,
        "meetingData": meeting_data,
        "meetingPreferences": {"shouldResurrect": RESURRECT},
        "endpointState": endpoint_state(),
    })
}

fn answer_text(body: &Value, pointer: &str) -> Option<String> {
    body.pointer(pointer)?
        .as_str()
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

pub fn target_from_answer(body: &Value, meeting_data: &Value) -> Result<MeetingTarget> {
    let not_found = || Error::Signaling("meeting not found".into());
    Ok(MeetingTarget {
        thread_id: chat_thread_id(body).ok_or_else(not_found)?,
        tenant_id: answer_text(body, "/meetingInfo/tenantId")
            .or_else(|| answer_text(body, "/tenantId"))
            .ok_or_else(not_found)?,
        organizer_id: answer_text(body, "/meetingInfo/organizerId").ok_or_else(not_found)?,
        meeting_data: Some(meeting_data.clone()),
    })
}
