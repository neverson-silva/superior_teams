use serde_json::{Value, json};

use crate::{
    domain::meeting::{
        LiveCaptionEntry, MeetingMediaStatus, MeetingRecordingCommand, RecordingKind,
        RecordingStopScope,
    },
    infrastructure::remote::meeting_protocol::{CallbackLinks, MeetingParticipant},
};

const RECORDING_BOT_MRI: &str = "28:bdd75849-e0a6-4cce-8fc1-d7c0d4da43e5";
const RECORDER_RESOURCE: &str = "4580fd1d-e5a3-4f56-9ad1-aab0e3bf8f76";
const RECORDER_SCOPE: &str = "access_recorder_service";
const BOT_TOKEN_PLACEHOLDER: &str = "@@recorder-token@@";
const CLOSED_CAPTIONS: &str = "closedCaptions";
const RECORDING: &str = "recording";
const TRANSCRIPTION: &str = "realTimeTranscript";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RecorderBot {
    pub command_url: Option<String>,
    pub captions_active: bool,
    pub recording_active: Option<bool>,
    pub transcribing_active: Option<bool>,
    pub audio_only: bool,
}

pub(crate) fn recorder_resource() -> &'static str {
    RECORDER_RESOURCE
}

pub(crate) fn recorder_scope() -> &'static str {
    RECORDER_SCOPE
}

pub(crate) fn add_bot_body(
    from: &MeetingParticipant,
    thread_id: &str,
    call_id: &str,
    callbacks: &CallbackLinks,
) -> Value {
    let group_chat = if thread_id.is_empty() {
        Value::Null
    } else {
        json!({"threadId": thread_id, "messageId": null})
    };
    json!({
        "disableUnmute": false,
        "participants": {
            "from": from.wire(),
            "to": [{"id": RECORDING_BOT_MRI, "participantId": uuid::Uuid::new_v4().to_string()}],
        },
        "participantInvitationData": {"botData": {
            "meetingTitle": "",
            "clientInfo": "Teams-R4",
            "callId": call_id,
            "threadId": thread_id,
            "recorderFeatures": recorder_features(),
            "mode": "RecordingAndTranscription",
            "iCalUid": null,
            "consumerType": "Teams",
            "spokenLanguage": "",
            "initiatorUserToken": BOT_TOKEN_PLACEHOLDER,
            "exchangeId": null,
            "meetingOrganizer": from.display_name,
        }},
        "replacementDetails": null,
        "groupContext": null,
        "groupChat": group_chat,
        "links": {
            "addParticipantSuccess": callbacks.conversation("addParticipantSuccess"),
            "addParticipantFailure": callbacks.conversation("addParticipantFailure"),
        },
    })
}

fn recorder_features() -> Value {
    json!({
        "enablePPTSharing": true,
        "intermediateLiveCaptions": false,
        "actionItemsEnabled": false,
        "enableEmailAndMeetingLanguageModel": true,
        "ceoSummit": false,
        "useUnmixedAudio": true,
        "enableTranscriptMeetingChaptering": false,
    })
}

pub(crate) fn recorder_bot(roster: &Value) -> Option<RecorderBot> {
    let participants = roster
        .get("participants")
        .or_else(|| roster.pointer("/roster/participants"))?
        .as_object()?;
    let (mri, participant) = participants.iter().find(|(id, row)| {
        [
            id.as_str(),
            row.get("mri").and_then(Value::as_str).unwrap_or_default(),
            row.get("id").and_then(Value::as_str).unwrap_or_default(),
            row.pointer("/details/id")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        ]
        .into_iter()
        .any(|candidate| candidate.eq_ignore_ascii_case(RECORDING_BOT_MRI))
    })?;
    let _ = mri;
    let endpoints = participant.get("endpoints");
    let endpoint_values: Vec<&Value> = match endpoints {
        Some(Value::Object(map)) => map.values().collect(),
        Some(Value::Array(items)) => items.iter().collect(),
        _ => Vec::new(),
    };
    let metadata: Vec<&Value> = endpoint_values
        .iter()
        .filter_map(|endpoint| endpoint.get("endpointMetadata"))
        .collect();
    let find_metadata = |key: &str| metadata.iter().find_map(|metadata| metadata.get(key));
    let mode_active = |mode: &str| {
        metadata.iter().find_map(|metadata| {
            metadata
                .pointer(&format!("/processingModes/{mode}/state"))
                .and_then(Value::as_str)
                .map(|state| state == "Active")
        })
    };
    let audio_only = metadata.iter().any(|metadata| {
        metadata
            .pointer("/processingModes/recording/properties/recordVideo")
            .and_then(Value::as_str)
            == Some("False")
    });
    Some(RecorderBot {
        command_url: find_metadata("commandUrl")
            .and_then(Value::as_str)
            .map(str::to_owned),
        captions_active: mode_active(CLOSED_CAPTIONS).unwrap_or(false),
        recording_active: mode_active(RECORDING),
        transcribing_active: mode_active(TRANSCRIPTION),
        audio_only,
    })
}

pub(crate) fn parse_caption_entries(
    payload: &[u8],
    own_elapsed_seconds: u64,
    sequence: &mut u64,
) -> Vec<LiveCaptionEntry> {
    let Ok(message) = serde_json::from_slice::<Value>(payload) else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    for key in ["recognitionResults", "textTracks"] {
        let Some(items) = message.get(key).and_then(Value::as_array) else {
            continue;
        };
        for item in items {
            let Some(text) = item
                .get("text")
                .or_else(|| item.get("rawText"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
            else {
                continue;
            };
            *sequence = sequence.wrapping_add(1).max(1);
            let participant_id = item
                .get("userId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let id = item
                .get("utteranceId")
                .or_else(|| item.get("id"))
                .and_then(Value::as_str)
                .map(str::to_owned)
                .filter(|id| !id.is_empty())
                .unwrap_or_else(|| {
                    if participant_id.is_empty() {
                        format!("caption-{}", *sequence)
                    } else {
                        participant_id.clone()
                    }
                });
            let speaker = item
                .get("displayName")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_owned();
            let entry = LiveCaptionEntry {
                id,
                participant_id,
                speaker,
                text: text.to_owned(),
                is_final: item
                    .get("isFinal")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                elapsed_seconds: own_elapsed_seconds,
            };
            if !entries
                .iter()
                .any(|existing: &LiveCaptionEntry| existing == &entry)
            {
                entries.push(entry);
            }
        }
    }
    entries
}

pub(crate) fn caption_command_body(
    action: &str,
    from: &MeetingParticipant,
    language: Option<&str>,
    timestamp: &str,
) -> Value {
    let mut body = json!({
        "timestamp": timestamp,
        "participantMri": from.mri,
        "participantLegId": from.participant_id,
        "action": action,
        "mode": "transcription",
        "processingModes": [CLOSED_CAPTIONS],
    });
    if action == "setLanguage" {
        if let Some(language) = language {
            body["actionParameters"] = json!({
                "spokenLanguage": language.to_ascii_lowercase(),
                "type": "setLanguage",
            });
        }
    }
    body
}

pub(crate) fn recording_command_body(
    command: MeetingRecordingCommand,
    from: &MeetingParticipant,
    meeting_title: &str,
    timestamp: &str,
) -> Value {
    let mut body = json!({
        "timestamp": timestamp,
        "participantMri": from.mri,
        "participantLegId": from.participant_id,
        "action": "start",
    });
    match command {
        MeetingRecordingCommand::Start(kind) => {
            let now = chrono::Utc::now();
            let file_name = recording_file_name(meeting_title, now);
            let mut parameters = json!({
                "recordingFeatures": recorder_features(),
                "recordingStorageSettings": [{
                    "StorageType": "OnedriveForBusiness",
                    "StorageLocation": "Recordings",
                    "FileName": file_name,
                }],
                "correlationId": uuid::Uuid::new_v4().to_string(),
                "meetingTitle": meeting_title,
                "exchangeId": null,
                "meetingOrganizer": from.display_name,
                "spokenLanguage": "",
                "type": "start",
            });
            body["processingModes"] = match kind {
                RecordingKind::TranscriptOnly => json!([TRANSCRIPTION]),
                RecordingKind::Video | RecordingKind::AudioOnly => {
                    json!([RECORDING, TRANSCRIPTION])
                }
            };
            match kind {
                RecordingKind::Video => parameters["recordingMode"] = json!("Normal"),
                RecordingKind::AudioOnly => parameters["recordingMode"] = json!("AudioOnly"),
                RecordingKind::TranscriptOnly => body["mode"] = json!("transcription"),
            }
            body["actionParameters"] = parameters;
        }
        MeetingRecordingCommand::Stop(scope) => {
            body["action"] = json!("stop");
            match scope {
                RecordingStopScope::Both => {
                    body["processingModes"] = json!([RECORDING, TRANSCRIPTION]);
                }
                RecordingStopScope::RecordingOnly => {
                    body["mode"] = json!(RECORDING);
                    body["processingModes"] = json!([RECORDING]);
                }
                RecordingStopScope::TranscriptionOnly => {
                    body["mode"] = json!("transcription");
                    body["processingModes"] = json!([TRANSCRIPTION]);
                }
            }
        }
    }
    body
}

fn recording_file_name(meeting_title: &str, now: chrono::DateTime<chrono::Utc>) -> String {
    let title = if meeting_title.trim().is_empty() {
        "Meeting"
    } else {
        meeting_title.trim()
    };
    let safe: String = title
        .chars()
        .map(|character| {
            if character.is_alphanumeric() || character == ' ' || character == '-' {
                character
            } else {
                '_'
            }
        })
        .collect();
    format!("{safe}-{}-Meeting Recording", now.format("%Y%m%d_%H%M%S"))
}

pub(crate) fn update_recording_status(status: &mut MeetingMediaStatus, body: &Value) -> bool {
    let before = status.clone();
    if let Some(value) = find_nested(body, "cloudRecording")
        && let Some(active) = value
            .pointer("/value/State")
            .and_then(Value::as_str)
            .map(|state| state == "Active")
    {
        status.recording = active;
    }
    if let Some(value) = find_nested(body, "transcription")
        && let Some(active) = value
            .pointer("/value/State")
            .and_then(Value::as_str)
            .map(|state| state == "Active")
    {
        status.transcribing = active;
    }
    if let Some(required) = find_nested(body, "recordingConsentDetails")
        .and_then(|details| details.get("consentActivelyRequired"))
        .and_then(Value::as_bool)
    {
        status.consent_required = required;
    }
    *status != before
}

fn find_nested<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    if let Some(found) = value.get(key) {
        return Some(found);
    }
    match value {
        Value::Object(object) => object.values().find_map(|value| find_nested(value, key)),
        Value::Array(items) => items.iter().find_map(|value| find_nested(value, key)),
        _ => None,
    }
}

pub(crate) fn consent_body(from: &MeetingParticipant, sequence: u32) -> Value {
    json!({
        "from": from.wire(),
        "publishedState": {
            "stateType": "consentToRecording",
            "level": "user",
            "content": "{}",
            "sequenceNumber": sequence,
        },
    })
}

pub(crate) fn captions_enabled_metadata(enabled: bool) -> Value {
    json!({
        "holographicCapabilities": 3,
        "transcriptionPrefs": {"closedCaptions": enabled},
    })
}

pub(crate) fn captions_data_id() -> usize {
    3
}
