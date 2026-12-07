use serde_json::Value;

use crate::transfer::Replacement;

const ACTIVE: &str = "active";
const AUDIO: &str = "audio";
const VIDEO: &str = "video";
const SCREEN: &str = "applicationsharing-video";
const SENDING_DIRECTIONS: [&str; 2] = ["sendonly", "sendrecv"];
const RAISE_HANDS: &str = "raiseHands";
const SPOTLIGHT: &str = "spotlight";
const ROLE_KEYS: [&str; 2] = ["meetingRole", "role"];
const MIC_BLOCKED: &str = "attendeeAudioRestricted";
const MIC_RELEASED: &str = "attendeeModalitiesUnrestricted";
const CAMERA_BLOCKED: &str = "attendeeVideoRestricted";
const CAMERA_RELEASED: &str = "attendeeVideoUnrestricted";
const BOT_PREFIX: &str = "28:";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishedState {
    pub state_id: String,
    pub rank: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeetingRole {
    Organizer,
    Presenter,
    Attendee,
}

impl MeetingRole {
    pub fn parse(text: &str) -> Option<MeetingRole> {
        match text.to_ascii_lowercase().as_str() {
            "organizer" | "coorganizer" => Some(MeetingRole::Organizer),
            "presenter" => Some(MeetingRole::Presenter),
            "attendee" => Some(MeetingRole::Attendee),
            _ => None,
        }
    }

    pub fn wire(self) -> &'static str {
        match self {
            MeetingRole::Organizer => "organizer",
            MeetingRole::Presenter => "presenter",
            MeetingRole::Attendee => "attendee",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AttendeeLimits {
    pub mic_blocked: Option<PublishedState>,
    pub mic_released: Option<PublishedState>,
    pub camera_blocked: Option<PublishedState>,
    pub camera_released: Option<PublishedState>,
}

pub type RaisedHand = PublishedState;
pub type Spotlight = PublishedState;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptionBot {
    pub mri: String,
    pub command_url: Option<String>,
    pub active: bool,
    pub recording: bool,
    pub audio_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub mri: String,
    pub display_name: String,
    pub muted: bool,
    pub in_lobby: bool,
    pub audio_sources: Vec<u32>,
    pub video_source: Option<u32>,
    pub screen_source: Option<u32>,
    pub streams: Vec<String>,
    pub hand: Option<RaisedHand>,
    pub spotlight: Option<Spotlight>,
    pub organizer: bool,
    pub role: Option<MeetingRole>,
    pub limits: AttendeeLimits,
    pub captions: Option<CaptionBot>,
    pub replacement: Option<Replacement>,
    version: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RosterEntry {
    pub mri: String,
    pub display_name: String,
    pub muted: bool,
    pub in_lobby: bool,
    pub has_video: bool,
    pub sharing: bool,
    pub hand: Option<RaisedHand>,
    pub spotlight: Option<Spotlight>,
    pub organizer: bool,
    pub role: Option<MeetingRole>,
    pub limits: AttendeeLimits,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Roster {
    members: Vec<Member>,
    pub lobby_count: u32,
}

impl Roster {
    pub fn members(&self) -> &[Member] {
        &self.members
    }

    pub fn entries(&self) -> Vec<RosterEntry> {
        self.members
            .iter()
            .map(|member| RosterEntry {
                mri: member.mri.clone(),
                display_name: member.display_name.clone(),
                muted: member.muted,
                in_lobby: member.in_lobby,
                has_video: member.video_source.is_some(),
                sharing: member.screen_source.is_some(),
                hand: member.hand.clone(),
                spotlight: member.spotlight.clone(),
                organizer: member.organizer,
                role: member.role,
                limits: member.limits.clone(),
            })
            .collect()
    }

    pub fn apply(&mut self, body: &Value) -> bool {
        let before = self.clone();
        if let Some(count) = body["participantCounts"]["lobbyParticipants"].as_u64() {
            self.lobby_count = u32::try_from(count).unwrap_or(u32::MAX);
        }
        let Some(participants) = body["participants"].as_object() else {
            return *self != before;
        };
        for (mri, participant) in participants {
            let version = participant["version"].as_u64().unwrap_or_default();
            let known = self.members.iter().position(|member| &member.mri == mri);
            if known.is_some_and(|index| self.members[index].version > version) {
                continue;
            }
            if participant["state"].as_str() != Some(ACTIVE) {
                if let Some(index) = known {
                    self.members.remove(index);
                }
                continue;
            }
            let member = member_from(
                mri,
                participant,
                version,
                known.map(|index| &self.members[index]),
            );
            match known {
                Some(index) => self.members[index] = member,
                None => self.members.push(member),
            }
        }
        *self != before
    }

    /// A conversation answer lists everyone present; deltas only ever name who changed.
    pub fn apply_snapshot(&mut self, snapshot: &Value) -> bool {
        let before = self.clone();
        self.apply(snapshot);
        if let (Some(sequence), Some(listed)) = (
            snapshot["sequenceNumber"].as_u64(),
            snapshot["participants"].as_object(),
        ) {
            self.members
                .retain(|member| listed.contains_key(&member.mri) || member.version > sequence);
        }
        *self != before
    }

    pub fn transfer_replacement(&self, own_mri: &str) -> Option<Replacement> {
        self.members
            .iter()
            .filter(|member| {
                member.mri != own_mri && !member.mri.starts_with(BOT_PREFIX) && !member.in_lobby
            })
            .find_map(|member| member.replacement.clone())
    }

    pub fn hand_of(&self, mri: &str) -> Option<&RaisedHand> {
        self.members
            .iter()
            .find(|member| member.mri == mri)?
            .hand
            .as_ref()
    }

    pub fn spotlight_of(&self, mri: &str) -> Option<&Spotlight> {
        self.members
            .iter()
            .find(|member| member.mri == mri)?
            .spotlight
            .as_ref()
    }

    pub fn caption_bot(&self) -> Option<&CaptionBot> {
        self.members
            .iter()
            .find_map(|member| member.captions.as_ref())
    }

    pub fn name_of(&self, user_id: &str) -> Option<&str> {
        let suffix = format!(":{user_id}");
        self.members
            .iter()
            .find(|member| member.mri == user_id || member.mri.ends_with(&suffix))
            .map(|member| member.display_name.as_str())
            .filter(|name| !name.is_empty())
    }

    pub fn is_organizer(&self, mri: &str) -> bool {
        self.members
            .iter()
            .any(|member| member.mri == mri && member.organizer)
    }

    /// Teams web admits everyone by listing them: the server's `admitAll` leaves anonymous guests waiting.
    pub fn lobby_mris(&self) -> Vec<String> {
        self.members
            .iter()
            .filter(|member| member.in_lobby)
            .map(|member| member.mri.clone())
            .collect()
    }

    pub fn is_in_lobby(&self, mri: &str) -> Option<bool> {
        self.members
            .iter()
            .find(|member| member.mri == mri)
            .map(|member| member.in_lobby)
    }

    pub fn stream_summaries(&self, mri: &str) -> Vec<String> {
        self.members
            .iter()
            .find(|member| member.mri == mri)
            .map(|member| member.streams.clone())
            .unwrap_or_default()
    }

    pub fn screen_source_of(&self, mri: &str) -> Option<u32> {
        self.members
            .iter()
            .find(|member| member.mri == mri)?
            .screen_source
    }

    pub fn video_candidates(&self, own_mri: &str) -> Vec<(String, u32)> {
        self.members
            .iter()
            .filter(|member| member.mri != own_mri && !member.in_lobby)
            .filter_map(|member| Some((member.mri.clone(), member.video_source?)))
            .collect()
    }

    pub fn screen_share(&self, own_mri: &str) -> Option<(String, u32)> {
        self.members
            .iter()
            .filter(|member| member.mri != own_mri && !member.in_lobby)
            .find_map(|member| Some((member.mri.clone(), member.screen_source?)))
    }

    pub fn mris_for_sources(&self, sources: &[u32]) -> Vec<String> {
        self.members
            .iter()
            .filter(|member| {
                member
                    .audio_sources
                    .iter()
                    .any(|source| sources.contains(source))
            })
            .map(|member| member.mri.clone())
            .collect()
    }
}

/// Teams builds the roster of a direct call from `acceptedBy` because no mixer reports one; later mixer updates replace it.
pub fn direct_roster(members: &[(&str, &str)]) -> Value {
    let participants: serde_json::Map<String, Value> = members
        .iter()
        .map(|(mri, name)| {
            let participant = serde_json::json!({
                "version": 0,
                "state": ACTIVE,
                "details": {"id": mri, "displayName": name},
                "endpoints": {"direct": {"call": {"mediaStreams": []}}},
            });
            ((*mri).to_owned(), participant)
        })
        .collect();
    serde_json::json!({"participants": participants})
}

fn member_from(mri: &str, participant: &Value, version: u64, previous: Option<&Member>) -> Member {
    let display_name = participant["details"]["displayName"]
        .as_str()
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .or_else(|| previous.map(|member| member.display_name.clone()))
        .unwrap_or_default();
    let endpoints: Vec<&Value> = participant["endpoints"]
        .as_object()
        .map(|endpoints| endpoints.values().collect())
        .unwrap_or_default();
    let in_call: Vec<&&Value> = endpoints
        .iter()
        .filter(|endpoint| endpoint.get("call").is_some())
        .collect();
    let in_lobby = in_call.is_empty()
        && endpoints
            .iter()
            .any(|endpoint| endpoint.get("lobby").is_some());
    let muted = !in_call.is_empty() && in_call.iter().all(|endpoint| endpoint_muted(endpoint));
    let audio_sources = in_call
        .iter()
        .flat_map(|endpoint| audio_streams(endpoint))
        .filter_map(|stream| source_id(&stream["sourceId"]))
        .collect();
    let role = ROLE_KEYS
        .iter()
        .filter_map(|key| participant[*key].as_str())
        .find_map(MeetingRole::parse);
    Member {
        mri: mri.to_owned(),
        display_name,
        muted,
        in_lobby,
        audio_sources,
        video_source: sending_source(&in_call, VIDEO),
        screen_source: sending_source(&in_call, SCREEN),
        streams: stream_summaries(&in_call),
        hand: published_state(participant, &endpoints, RAISE_HANDS),
        spotlight: published_state(participant, &endpoints, SPOTLIGHT),
        organizer: role == Some(MeetingRole::Organizer),
        role,
        limits: AttendeeLimits {
            mic_blocked: published_state(participant, &endpoints, MIC_BLOCKED),
            mic_released: published_state(participant, &endpoints, MIC_RELEASED),
            camera_blocked: published_state(participant, &endpoints, CAMERA_BLOCKED),
            camera_released: published_state(participant, &endpoints, CAMERA_RELEASED),
        },
        captions: mri
            .starts_with(BOT_PREFIX)
            .then(|| caption_bot(mri, &endpoints))
            .flatten(),
        replacement: in_call
            .iter()
            .copied()
            .chain(&endpoints)
            .find_map(|endpoint| leg_replacement(endpoint)),
        version,
    }
}

fn leg_replacement(endpoint: &Value) -> Option<Replacement> {
    let link = endpoint["callLinks"]["replacement"]
        .as_str()
        .filter(|link| !link.is_empty())?;
    Some(Replacement {
        link: link.to_owned(),
        participant_id: endpoint["participantId"].as_str().map(str::to_owned),
    })
}

fn caption_bot(mri: &str, endpoints: &[&Value]) -> Option<CaptionBot> {
    let metadata: Vec<&Value> = endpoints
        .iter()
        .map(|endpoint| &endpoint["endpointMetadata"])
        .filter(|metadata| metadata.is_object())
        .collect();
    let command_url = metadata
        .iter()
        .find_map(|metadata| metadata["commandUrl"].as_str())
        .map(str::to_owned);
    let known = command_url.is_some()
        || metadata
            .iter()
            .any(|metadata| metadata["processingModes"].is_object());
    let active = metadata.iter().any(|metadata| {
        metadata["processingModes"]["closedCaptions"]["state"].as_str() == Some("Active")
    });
    let recording = metadata.iter().any(|metadata| {
        metadata["processingModes"]["recording"]["state"].as_str() == Some("Active")
    });
    let audio_only = metadata.iter().any(|metadata| {
        metadata["processingModes"]["recording"]["properties"]["recordVideo"].as_str()
            == Some("False")
    });
    known.then(|| CaptionBot {
        mri: mri.to_owned(),
        command_url,
        active,
        recording,
        audio_only,
    })
}

fn published_state(
    participant: &Value,
    endpoints: &[&Value],
    state_type: &str,
) -> Option<PublishedState> {
    std::iter::once(participant)
        .chain(endpoints.iter().copied())
        .flat_map(|holder| holder["publishedStates"].as_array().into_iter().flatten())
        .filter(|state| state["stateType"].as_str() == Some(state_type))
        .find_map(|state| {
            let state_id = match &state["stateId"] {
                Value::String(text) => text.clone(),
                Value::Null => return None,
                other => other.to_string(),
            };
            Some(PublishedState {
                state_id,
                rank: state["typeRank"].as_u64().unwrap_or(u64::MAX),
            })
        })
}

fn stream_summaries(in_call: &[&&Value]) -> Vec<String> {
    in_call
        .iter()
        .flat_map(|endpoint| {
            endpoint["call"]["mediaStreams"]
                .as_array()
                .into_iter()
                .flatten()
        })
        .map(|stream| {
            format!(
                "{} source {} {} request {}",
                stream["type"].as_str().unwrap_or("?"),
                stream["sourceId"],
                stream["direction"].as_str().unwrap_or("?"),
                stream["mdRequestId"]
            )
        })
        .collect()
}

fn sending_source(in_call: &[&&Value], stream_type: &str) -> Option<u32> {
    in_call
        .iter()
        .flat_map(|endpoint| {
            endpoint["call"]["mediaStreams"]
                .as_array()
                .into_iter()
                .flatten()
        })
        .filter(|stream| stream["type"].as_str() == Some(stream_type))
        .filter(|stream| {
            stream["direction"]
                .as_str()
                .is_some_and(|direction| SENDING_DIRECTIONS.contains(&direction))
        })
        .find_map(|stream| source_id(&stream["sourceId"]))
}

fn audio_streams(endpoint: &Value) -> impl Iterator<Item = &Value> {
    endpoint["call"]["mediaStreams"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|stream| stream["type"].as_str() == Some(AUDIO))
}

fn endpoint_muted(endpoint: &Value) -> bool {
    endpoint["endpointState"]["state"]["isMuted"].as_bool() == Some(true)
        || audio_streams(endpoint).any(|stream| stream["serverMuted"].as_bool() == Some(true))
}

fn source_id(value: &Value) -> Option<u32> {
    value
        .as_u64()
        .or_else(|| value.as_str()?.parse().ok())
        .and_then(|id| u32::try_from(id).ok())
}
