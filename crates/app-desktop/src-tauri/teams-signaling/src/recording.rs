use serde_json::{Value, json};

use crate::captions::recorder_features;
use crate::trouter_events::find_key;

const CLOUD_RECORDING: &str = "cloudRecording";
const TRANSCRIPTION: &str = "transcription";
const CONSENT_DETAILS: &str = "recordingConsentDetails";
const ACTIVE: &str = "Active";
const RECORDING_AND_TRANSCRIPT: [&str; 2] = ["recording", "realTimeTranscript"];
const RECORDING_ONLY: [&str; 1] = ["recording"];
const TRANSCRIPT_ONLY: [&str; 1] = ["realTimeTranscript"];
const TRANSCRIPTION_MODE: &str = "transcription";
const RECORDING_MODE_KEY: &str = "recording";
const STORAGE_TYPE: &str = "OnedriveForBusiness";
const STORAGE_LOCATION: &str = "Recordings";
const VIDEO_MODE: &str = "Normal";
const AUDIO_ONLY_MODE: &str = "AudioOnly";
const FILE_SUFFIX: &str = "Meeting Recording";
const CONSENT_STATE: &str = "consentToRecording";
const DENY_STATE: &str = "denyConsentToRecording";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StateChange {
    pub recording: Option<bool>,
    pub transcription: Option<bool>,
    pub consent_required: Option<bool>,
}

impl StateChange {
    pub fn is_empty(&self) -> bool {
        self.recording.is_none() && self.transcription.is_none() && self.consent_required.is_none()
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct RecordingStatus {
    active: bool,
    transcribing: bool,
    consent_required: bool,
    sequence: u64,
    transcription_sequence: u64,
}

impl RecordingStatus {
    pub fn active(&self) -> bool {
        self.active
    }

    pub fn transcribing(&self) -> bool {
        self.transcribing
    }

    pub fn consent_required(&self) -> bool {
        self.consent_required
    }

    fn newer_state(body: &Value, key: &str, last_sequence: &mut u64) -> Option<bool> {
        let state = find_key(body, key)?;
        let sequence = state["sequenceNumber"].as_u64().unwrap_or_default();
        let current = state["value"]["State"]
            .as_str()
            .map(|name| name == ACTIVE)?;
        (sequence >= *last_sequence).then(|| {
            *last_sequence = sequence;
            current
        })
    }

    pub fn apply(&mut self, body: &Value) -> StateChange {
        let mut change = StateChange::default();
        if let Some(current) = Self::newer_state(body, CLOUD_RECORDING, &mut self.sequence)
            && current != self.active
        {
            self.active = current;
            change.recording = Some(current);
        }
        if let Some(current) =
            Self::newer_state(body, TRANSCRIPTION, &mut self.transcription_sequence)
            && current != self.transcribing
        {
            self.transcribing = current;
            change.transcription = Some(current);
        }
        if let Some(required) = find_key(body, CONSENT_DETAILS)
            .and_then(|details| details["consentActivelyRequired"].as_bool())
            && required != self.consent_required
        {
            self.consent_required = required;
            change.consent_required = Some(required);
        }
        change
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RecordingKind {
    #[default]
    Video,
    AudioOnly,
    TranscriptOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StopScope {
    #[default]
    Both,
    RecordingOnly,
    TranscriptionOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingCommand {
    Start(RecordingKind),
    Stop(StopScope),
}

#[derive(Debug, Clone, Default)]
pub struct RecordingPlan {
    pub title: String,
    pub kind: RecordingKind,
    pub scope: StopScope,
}

impl RecordingPlan {
    pub fn start(&self) -> RecordingCommand {
        RecordingCommand::Start(self.kind)
    }

    pub fn stop(&self) -> RecordingCommand {
        RecordingCommand::Stop(self.scope)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct StartDetails<'a> {
    pub own_mri: &'a str,
    pub participant_leg_id: &'a str,
    pub timestamp: &'a str,
    pub file_name: &'a str,
    pub meeting_title: &'a str,
    pub organizer_name: &'a str,
    pub correlation_id: &'a str,
}

/// The skype token is added inside the page, so the body travels without it.
pub fn start_body(kind: RecordingKind, details: StartDetails<'_>) -> Value {
    let mut parameters = json!({
        "recordingFeatures": recorder_features(),
        "recordingStorageSettings": [{
            "StorageType": STORAGE_TYPE,
            "StorageLocation": STORAGE_LOCATION,
            "FileName": details.file_name,
        }],
        "correlationId": details.correlation_id,
        "meetingTitle": details.meeting_title,
        "exchangeId": null,
        "meetingOrganizer": details.organizer_name,
        "spokenLanguage": "",
        "type": "start",
    });
    let mut body = json!({
        "timestamp": details.timestamp,
        "participantMri": details.own_mri,
        "participantLegId": details.participant_leg_id,
        "action": "start",
    });
    match kind {
        RecordingKind::Video => parameters["recordingMode"] = json!(VIDEO_MODE),
        RecordingKind::AudioOnly => parameters["recordingMode"] = json!(AUDIO_ONLY_MODE),
        RecordingKind::TranscriptOnly => body["mode"] = json!(TRANSCRIPTION_MODE),
    }
    body["processingModes"] = match kind {
        RecordingKind::TranscriptOnly => json!(TRANSCRIPT_ONLY),
        RecordingKind::Video | RecordingKind::AudioOnly => json!(RECORDING_AND_TRANSCRIPT),
    };
    body["actionParameters"] = parameters;
    body
}

pub fn stop_body(
    scope: StopScope,
    own_mri: &str,
    participant_leg_id: &str,
    timestamp: &str,
) -> Value {
    let mut body = json!({
        "timestamp": timestamp,
        "participantMri": own_mri,
        "participantLegId": participant_leg_id,
        "action": "stop",
    });
    match scope {
        StopScope::Both => body["processingModes"] = json!(RECORDING_AND_TRANSCRIPT),
        StopScope::RecordingOnly => {
            body["mode"] = json!(RECORDING_MODE_KEY);
            body["processingModes"] = json!(RECORDING_ONLY);
        }
        StopScope::TranscriptionOnly => {
            body["mode"] = json!(TRANSCRIPTION_MODE);
            body["processingModes"] = json!(TRANSCRIPT_ONLY);
        }
    }
    body
}

pub fn command_body(command: RecordingCommand, details: StartDetails<'_>) -> Value {
    match command {
        RecordingCommand::Start(kind) => start_body(kind, details),
        RecordingCommand::Stop(scope) => stop_body(
            scope,
            details.own_mri,
            details.participant_leg_id,
            details.timestamp,
        ),
    }
}

pub fn file_name(meeting_title: &str, now: chrono::DateTime<chrono::Utc>) -> String {
    let title = if meeting_title.trim().is_empty() {
        "Meeting"
    } else {
        meeting_title.trim()
    };
    let safe: String = title
        .chars()
        .map(|letter| {
            if letter.is_alphanumeric() || letter == ' ' || letter == '-' {
                letter
            } else {
                '_'
            }
        })
        .collect();
    format!("{safe}-{}-{FILE_SUFFIX}", now.format("%Y%m%d_%H%M%S"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Consent {
    Give,
    Deny,
}

pub fn consent_body(from: Value, sequence_number: u32, consent: Consent) -> Value {
    let state_type = match consent {
        Consent::Give => CONSENT_STATE,
        Consent::Deny => DENY_STATE,
    };
    json!({
        "from": from,
        "publishedState": {
            "stateType": state_type,
            "level": "user",
            "content": "{}",
            "sequenceNumber": sequence_number,
        },
    })
}
