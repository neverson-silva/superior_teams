use serde::Serialize;
use serde_json::Value;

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
