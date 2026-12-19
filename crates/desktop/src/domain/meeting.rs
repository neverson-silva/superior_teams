use serde::Serialize;
use serde_json::Value;

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum MeetingParticipantRole {
    Organizer,
    Presenter,
    Attendee,
    #[default]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeetingParticipantMedia {
    Audio,
    Video,
}

impl MeetingParticipantMedia {
    pub const fn restriction_state_type(self) -> &'static str {
        match self {
            Self::Audio => "attendeeAudioRestricted",
            Self::Video => "attendeeVideoRestricted",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MeetingOptions {
    pub bypass_lobby: String,
    pub presenters: String,
    pub attendee_mic: bool,
    pub attendee_camera: bool,
    pub meeting_chat: String,
    pub reactions: bool,
    pub record_automatically: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordingKind {
    #[default]
    Video,
    AudioOnly,
    TranscriptOnly,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordingStopScope {
    #[default]
    Both,
    RecordingOnly,
    TranscriptionOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case", tag = "action", content = "value")]
pub enum MeetingRecordingCommand {
    Start(RecordingKind),
    Stop(RecordingStopScope),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveCaptionEntry {
    pub id: String,
    pub participant_id: String,
    pub speaker: String,
    pub text: String,
    pub is_final: bool,
    pub elapsed_seconds: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MeetingMediaStatus {
    pub recording: bool,
    pub transcribing: bool,
    pub recording_audio_only: bool,
    pub recording_pending: bool,
    pub transcription_pending: bool,
    pub recording_error: Option<String>,
    pub consent_required: bool,
    pub captions_enabled: bool,
    pub captions_starting: bool,
    pub captions_error: Option<String>,
    pub captions: Vec<LiveCaptionEntry>,
}

impl MeetingParticipantRole {
    pub fn from_wire(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "organizer" | "coorganizer" => Self::Organizer,
            "presenter" => Self::Presenter,
            "attendee" => Self::Attendee,
            _ => Self::Unknown,
        }
    }

    pub const fn wire(self) -> Option<&'static str> {
        match self {
            Self::Organizer => Some("organizer"),
            Self::Presenter => Some("presenter"),
            Self::Attendee => Some("attendee"),
            Self::Unknown => None,
        }
    }
}

/// Reaction types accepted by Teams NGC conversation messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeetingReactionKind {
    Like,
    Heart,
    Applause,
    Laugh,
    Surprised,
}

impl MeetingReactionKind {
    pub const ALL: [Self; 5] = [
        Self::Like,
        Self::Heart,
        Self::Applause,
        Self::Laugh,
        Self::Surprised,
    ];

    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::Like => "like",
            Self::Heart => "heart",
            Self::Applause => "applause",
            Self::Laugh => "laugh",
            Self::Surprised => "surprised",
        }
    }

    pub fn from_wire(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "like" => Some(Self::Like),
            "heart" => Some(Self::Heart),
            "applause" => Some(Self::Applause),
            "laugh" => Some(Self::Laugh),
            "surprised" => Some(Self::Surprised),
            _ => None,
        }
    }

    pub fn from_emoji(value: &str) -> Option<Self> {
        match value {
            "👍" | "👍🏻" | "👍🏼" | "👍🏽" | "👍🏾" | "👍🏿" => {
                Some(Self::Like)
            }
            "❤️" | "❤" => Some(Self::Heart),
            "👏" | "👏🏻" | "👏🏼" | "👏🏽" | "👏🏾" | "👏🏿" => {
                Some(Self::Applause)
            }
            "😂" => Some(Self::Laugh),
            "😮" => Some(Self::Surprised),
            _ => None,
        }
    }

    pub fn emoji(self, skin_tone: Option<u8>) -> String {
        let base = match self {
            Self::Like => "👍",
            Self::Heart => "❤️",
            Self::Applause => "👏",
            Self::Laugh => "😂",
            Self::Surprised => "😮",
        };
        let tone = match (self, skin_tone.filter(|tone| (1..=5).contains(tone))) {
            (Self::Like | Self::Applause, Some(1)) => "🏻",
            (Self::Like | Self::Applause, Some(2)) => "🏼",
            (Self::Like | Self::Applause, Some(3)) => "🏽",
            (Self::Like | Self::Applause, Some(4)) => "🏾",
            (Self::Like | Self::Applause, Some(5)) => "🏿",
            _ => "",
        };
        format!("{base}{tone}")
    }
}

/// Short-lived reaction event rendered over the participant's video tile.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveMeetingReaction {
    pub sequence: u64,
    pub reaction_id: Option<String>,
    pub participant_id: String,
    pub kind: MeetingReactionKind,
    pub skin_tone: Option<u8>,
    pub count: u32,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstantMeeting {
    pub id: String,
    pub title: String,
    pub starts_at: String,
    pub ends_at: String,
    pub join_url: String,
    pub meeting_data: Value,
    pub attendee_count: usize,
    pub attendee_list_loaded: bool,
}

#[cfg(test)]
mod reaction_tests {
    use super::MeetingReactionKind;

    #[test]
    fn wire_reaction_types_round_trip_to_supported_emoji() {
        for kind in MeetingReactionKind::ALL {
            assert_eq!(MeetingReactionKind::from_wire(kind.wire_name()), Some(kind));
            assert!(!kind.emoji(None).is_empty());
        }
        assert_eq!(MeetingReactionKind::from_wire("unknown"), None);
        assert_eq!(
            MeetingReactionKind::from_emoji("👏"),
            Some(MeetingReactionKind::Applause)
        );
    }

    #[test]
    fn only_skin_tone_reactions_receive_a_modifier() {
        assert_eq!(MeetingReactionKind::Like.emoji(Some(3)), "👍🏽");
        assert_eq!(MeetingReactionKind::Applause.emoji(Some(5)), "👏🏿");
        assert_eq!(MeetingReactionKind::Heart.emoji(Some(3)), "❤️");
        assert_eq!(MeetingReactionKind::Like.emoji(Some(6)), "👍");
    }
}
