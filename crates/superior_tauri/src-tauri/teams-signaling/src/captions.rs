use serde_json::{Value, json};

use crate::roster::CaptionBot;
use crate::trouter_events::CallbackLinks;

pub const CAPTIONS_DATA_ID: u8 = 3;
pub const RECORDING_BOT_MRI: &str = "28:bdd75849-e0a6-4cce-8fc1-d7c0d4da43e5";
pub const RECORDER_RESOURCE: &str = "4580fd1d-e5a3-4f56-9ad1-aab0e3bf8f76";
pub const RECORDER_SCOPE: &str = "access_recorder_service";
pub const INITIATOR_TOKEN_PLACEHOLDER: &str = "@@recorder-token@@";
pub const COMMAND_SCRIPT: &str = include_str!("../assets/caption_command.js");
const BOT_MODE: &str = "RecordingAndTranscription";
const COMMAND_MODE: &str = "transcription";
const CLOSED_CAPTIONS: &str = "closedCaptions";
const RECOGNITION_RESULTS: &str = "recognitionResults";
const TEXT_TRACKS: &str = "textTracks";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptionEntry {
    pub id: String,
    pub user_id: String,
    pub display_name: String,
    pub text: String,
    pub is_final: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptionState {
    Off,
    Starting,
    On,
    Failed(String),
}

pub fn parse_caption_message(payload: &[u8]) -> Vec<CaptionEntry> {
    let Ok(message) = serde_json::from_slice::<Value>(payload) else {
        return Vec::new();
    };
    [RECOGNITION_RESULTS, TEXT_TRACKS]
        .into_iter()
        .filter_map(|key| message[key].as_array())
        .flatten()
        .filter_map(entry_from)
        .collect()
}

fn entry_from(item: &Value) -> Option<CaptionEntry> {
    let text = item["text"]
        .as_str()
        .or_else(|| item["rawText"].as_str())?
        .trim();
    if text.is_empty() {
        return None;
    }
    let user_id = item["userId"].as_str().unwrap_or_default().to_owned();
    let id = item["utteranceId"]
        .as_str()
        .or_else(|| item["id"].as_str())
        .map_or_else(|| user_id.clone(), str::to_owned);
    Some(CaptionEntry {
        id,
        user_id,
        display_name: item["displayName"].as_str().unwrap_or_default().to_owned(),
        text: text.to_owned(),
        is_final: item["isFinal"].as_bool().unwrap_or(false),
    })
}

pub fn recorder_features() -> Value {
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

pub fn add_bot_body(
    from: Value,
    thread_id: &str,
    call_id: &str,
    organizer_name: &str,
    callbacks: &CallbackLinks,
    threadless: bool,
) -> Value {
    let group_chat = if threadless {
        Value::Null
    } else {
        json!({"threadId": thread_id, "messageId": null})
    };
    json!({
        "disableUnmute": false,
        "participants": {
            "from": from,
            "to": [{"id": RECORDING_BOT_MRI, "participantId": uuid::Uuid::new_v4().to_string()}],
        },
        "participantInvitationData": {"botData": {
            "meetingTitle": "",
            "clientInfo": "Teams-R4",
            "callId": call_id,
            "threadId": thread_id,
            "recorderFeatures": recorder_features(),
            "mode": BOT_MODE,
            "iCalUid": null,
            "consumerType": "Teams",
            "spokenLanguage": "",
            "initiatorUserToken": INITIATOR_TOKEN_PLACEHOLDER,
            "exchangeId": null,
            "meetingOrganizer": organizer_name,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BotAction {
    Start,
    Stop,
}

impl BotAction {
    fn name(self) -> &'static str {
        match self {
            BotAction::Start => "start",
            BotAction::Stop => "stop",
        }
    }
}

/// The skype token is added inside the page, so the body travels without it.
pub fn command_body(
    action: BotAction,
    own_mri: &str,
    participant_leg_id: &str,
    timestamp: &str,
) -> Value {
    json!({
        "timestamp": timestamp,
        "participantMri": own_mri,
        "participantLegId": participant_leg_id,
        "action": action.name(),
        "mode": COMMAND_MODE,
        "processingModes": [CLOSED_CAPTIONS],
    })
}

pub const SPOKEN_LANGUAGES: [(&str, &str); 12] = [
    ("en-US", "English (US)"),
    ("en-GB", "English (UK)"),
    ("de-DE", "German"),
    ("fr-FR", "French"),
    ("es-ES", "Spanish"),
    ("it-IT", "Italian"),
    ("nl-NL", "Dutch"),
    ("pt-BR", "Portuguese (Brazil)"),
    ("ja-JP", "Japanese"),
    ("zh-CN", "Chinese (Simplified)"),
    ("sv-SE", "Swedish"),
    ("pl-PL", "Polish"),
];

pub fn language_body(
    own_mri: &str,
    participant_leg_id: &str,
    timestamp: &str,
    language_tag: &str,
) -> Value {
    json!({
        "timestamp": timestamp,
        "participantMri": own_mri,
        "participantLegId": participant_leg_id,
        "action": "setLanguage",
        "mode": COMMAND_MODE,
        "processingModes": [CLOSED_CAPTIONS],
        "actionParameters": {"spokenLanguage": language_tag.to_ascii_lowercase(), "type": "setLanguage"},
    })
}

pub fn endpoint_metadata(captions: bool) -> Value {
    json!({"holographicCapabilities": 3, "transcriptionPrefs": {"closedCaptions": captions}})
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptionStep {
    AddBot,
    Start,
    Stop,
    ReportOn,
    Wait,
}

#[derive(Default)]
pub struct CaptionFlow {
    wanted: bool,
    bot_requested: bool,
    started: bool,
    reported: bool,
}

impl CaptionFlow {
    pub fn want(&mut self, wanted: bool) {
        self.wanted = wanted;
        if !wanted {
            self.reported = false;
        }
    }

    pub fn stop(&mut self) {
        self.wanted = false;
        self.started = true;
        self.reported = false;
    }

    pub fn wanted(&self) -> bool {
        self.wanted
    }

    pub fn on(&self) -> bool {
        self.reported
    }

    pub fn text_arrived(&mut self) -> bool {
        self.wanted && self.started && !std::mem::replace(&mut self.reported, true)
    }

    pub fn failed(&mut self) {
        *self = CaptionFlow::default();
    }

    pub fn next(&mut self, bot: Option<&CaptionBot>) -> CaptionStep {
        self.next_for(bot, |bot| bot.active)
    }

    pub fn next_for(
        &mut self,
        bot: Option<&CaptionBot>,
        is_active: fn(&CaptionBot) -> bool,
    ) -> CaptionStep {
        if !self.wanted {
            return if std::mem::take(&mut self.started) {
                CaptionStep::Stop
            } else {
                CaptionStep::Wait
            };
        }
        let Some(bot) = bot else {
            return if std::mem::replace(&mut self.bot_requested, true) {
                CaptionStep::Wait
            } else {
                CaptionStep::AddBot
            };
        };
        if bot.command_url.is_some() && !std::mem::replace(&mut self.started, true) {
            return CaptionStep::Start;
        }
        if self.started && is_active(bot) && !std::mem::replace(&mut self.reported, true) {
            return CaptionStep::ReportOn;
        }
        CaptionStep::Wait
    }
}
