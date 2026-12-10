use serde_json::{Value, json};

use crate::signaling::Participant;
use crate::trouter_events::CallbackLinks;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replacement {
    pub link: String,
    pub participant_id: Option<String>,
}

impl Replacement {
    pub fn of_call(link: impl Into<String>) -> Self {
        Replacement {
            link: link.into(),
            participant_id: None,
        }
    }

    fn details(&self) -> Value {
        match &self.participant_id {
            Some(participant_id) => {
                json!({"replaces": self.link, "replacementTargetParticipantId": participant_id})
            }
            None => json!({"replaces": self.link}),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct TransferTarget<'a> {
    pub mri: &'a str,
    pub replaces: Option<&'a Replacement>,
}

fn transferor(from: &Participant) -> Value {
    json!({
        "details": {
            "id": from.mri,
            "endpointId": from.endpoint_id,
            "participantId": from.participant_id,
            "languageId": from.language_id,
        },
        "authorizationToken": null,
    })
}

pub fn transfer_body(
    from: &Participant,
    target: TransferTarget<'_>,
    callbacks: &CallbackLinks,
) -> Value {
    let replacement = target.replaces.map(Replacement::details);
    json!({
        "callTransfer": {
            "target": {"id": target.mri},
            "transferor": transferor(from),
            "links": {
                "transferAcceptance": callbacks.call("transferAcceptance"),
                "transferCompletion": callbacks.call("transferCompletion"),
            },
            "replacementDetails": replacement,
            "disableForwardingAndUnanswered": false,
            "transferContext": null,
        },
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferEvent {
    Accepted,
    Completed { code: i64, sub_code: i64 },
}

impl TransferEvent {
    pub fn succeeded(&self) -> bool {
        matches!(self, TransferEvent::Completed { code, .. } if *code == 0 || (200..300).contains(code))
    }
}

pub fn completion(body: &Value) -> TransferEvent {
    let completed = &body["transferCompletion"];
    TransferEvent::Completed {
        code: completed["code"].as_i64().unwrap_or_default(),
        sub_code: completed["subCode"].as_i64().unwrap_or_default(),
    }
}
