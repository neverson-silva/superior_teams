use serde_json::{Value, json};

use crate::roster::{AttendeeLimits, MeetingRole};
use crate::signaling::{Callee, MEETING_MESSAGE_ID, MeetingTarget};
use crate::trouter_events::{CallbackLinks, find_key};

const SPOTLIGHT: &str = "spotlight";
const AUDIO: &str = "audio";
const SPECIFIED: &str = "specified";
const PRESENTER: &str = "presenter";
const DISABLE_AUDIO: &str = "DisableAudio";
const DISABLE_VIDEO: &str = "DisableVideo";
const DISABLE_AUDIO_AND_VIDEO: &str = "DisableAv";
const UNRESTRICTED: &str = "UnRestricted";
const RECORDER_NONE: &str = "None";
const RECORDER_ORGANIZERS: &str = "OrganizerAndCoOrganizersOnly";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RecorderOption {
    #[default]
    OrganizersAndPresenters,
    OrganizersOnly,
    Nobody,
}

impl RecorderOption {
    fn parse(text: &str) -> Self {
        match text {
            RECORDER_NONE => RecorderOption::Nobody,
            RECORDER_ORGANIZERS => RecorderOption::OrganizersOnly,
            _ => RecorderOption::OrganizersAndPresenters,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MeetingCapability {
    pub locked: bool,
    pub attendee_mic_off: bool,
    pub attendee_camera_off: bool,
    pub recorder_option: RecorderOption,
    pub allow_cloud_recording: Option<bool>,
    pub allow_transcription: Option<bool>,
}

impl MeetingCapability {
    pub fn apply(&mut self, body: &Value) -> bool {
        let Some(capability) = find_key(body, "meetingCapability") else {
            return false;
        };
        let before = *self;
        if let Some(locked) = capability["lockMeeting"].as_bool() {
            self.locked = locked;
        }
        if let Some(restrictions) = capability["attendeeRestrictions"].as_str() {
            let both = restrictions.contains(DISABLE_AUDIO_AND_VIDEO);
            self.attendee_mic_off = both || restrictions.contains(DISABLE_AUDIO);
            self.attendee_camera_off = both || restrictions.contains(DISABLE_VIDEO);
        }
        if let Some(option) = capability["recorderOption"].as_str() {
            self.recorder_option = RecorderOption::parse(option);
        }
        if let Some(allowed) = capability["allowCloudRecording"].as_bool() {
            self.allow_cloud_recording = Some(allowed);
        }
        if let Some(allowed) = capability["allowTranscription"].as_bool() {
            self.allow_transcription = Some(allowed);
        }
        *self != before
    }
}

pub fn restrictions_value(mic_off: bool, camera_off: bool) -> String {
    let flags: Vec<&str> = [(mic_off, DISABLE_AUDIO), (camera_off, DISABLE_VIDEO)]
        .into_iter()
        .filter_map(|(on, flag)| on.then_some(flag))
        .collect();
    if flags.is_empty() {
        UNRESTRICTED.to_owned()
    } else {
        flags.join(",")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modality {
    Mic,
    Camera,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateStep {
    Publish(&'static str),
    Remove(String),
}

impl Modality {
    fn blocked_type(self) -> &'static str {
        match self {
            Modality::Mic => "attendeeAudioRestricted",
            Modality::Camera => "attendeeVideoRestricted",
        }
    }

    fn released_type(self) -> &'static str {
        match self {
            Modality::Mic => "attendeeModalitiesUnrestricted",
            Modality::Camera => "attendeeVideoUnrestricted",
        }
    }

    fn attendees_off(self, capability: MeetingCapability) -> bool {
        match self {
            Modality::Mic => capability.attendee_mic_off,
            Modality::Camera => capability.attendee_camera_off,
        }
    }

    fn states(self, limits: &AttendeeLimits) -> (Option<&str>, Option<&str>) {
        let (blocked, released) = match self {
            Modality::Mic => (&limits.mic_blocked, &limits.mic_released),
            Modality::Camera => (&limits.camera_blocked, &limits.camera_released),
        };
        (
            blocked.as_ref().map(|state| state.state_id.as_str()),
            released.as_ref().map(|state| state.state_id.as_str()),
        )
    }
}

pub fn modality_allowed(
    modality: Modality,
    capability: MeetingCapability,
    limits: &AttendeeLimits,
) -> bool {
    let (blocked, released) = modality.states(limits);
    if blocked.is_some() {
        return false;
    }
    !modality.attendees_off(capability) || released.is_some()
}

pub fn modality_steps(
    modality: Modality,
    allowed: bool,
    capability: MeetingCapability,
    limits: &AttendeeLimits,
) -> Vec<StateStep> {
    let (blocked, released) = modality.states(limits);
    let attendees_off = modality.attendees_off(capability);
    let mut steps = Vec::new();
    if allowed {
        if let Some(state_id) = blocked {
            steps.push(StateStep::Remove(state_id.to_owned()));
        }
        if attendees_off && released.is_none() {
            steps.push(StateStep::Publish(modality.released_type()));
        }
    } else {
        if let Some(state_id) = released {
            steps.push(StateStep::Remove(state_id.to_owned()));
        }
        if !attendees_off && blocked.is_none() {
            steps.push(StateStep::Publish(modality.blocked_type()));
        }
    }
    steps
}

#[derive(Debug, Clone, Copy)]
pub struct Target<'a> {
    pub mri: &'a str,
    pub display_name: &'a str,
}

impl Target<'_> {
    fn wire(&self) -> Value {
        json!({"id": self.mri, "displayName": self.display_name})
    }
}

pub fn admit_body(
    from: Value,
    target: Target<'_>,
    callbacks: &CallbackLinks,
    cause_id: &str,
) -> Value {
    json!({
        "participants": {"from": from, "to": [target.wire()]},
        "links": {
            "admitFailure": callbacks.conversation("admitParticipantFailure"),
            "admitSuccess": callbacks.conversation("admitParticipantSuccess"),
        },
        "debugContent": {"causeId": cause_id},
    })
}

pub fn remove_participant_body(
    from: Value,
    target: Target<'_>,
    callbacks: &CallbackLinks,
) -> Value {
    json!({
        "participants": {"from": from, "to": [target.wire()]},
        "links": {
            "removeParticipantSuccess": callbacks.conversation("removeParticipantSuccess"),
            "removeParticipantFailure": callbacks.conversation("removeParticipantFailure"),
        },
    })
}

pub fn mute_participants_body(from: Value, mris: &[String]) -> Value {
    mute_body(from, SPECIFIED, mris)
}

/// Scope `all` answers 202 but mutes nobody live; `specified` with everyone listed works.
pub fn mute_everyone_body(from: Value, others: &[String]) -> Value {
    mute_body(from, SPECIFIED, others)
}

fn mute_body(from: Value, scope: &str, mris: &[String]) -> Value {
    json!({
        "from": from,
        "scope": scope,
        "muteParticipants": mris.iter().map(|mri| json!({"id": mri})).collect::<Vec<_>>(),
        "mediaTypes": [AUDIO],
    })
}

pub fn spotlight_body(from: Value, sequence_number: u32, mri: &str, own_mri: &str) -> Value {
    let mut body = json!({
        "from": from,
        "publishedState": {
            "stateType": SPOTLIGHT,
            "level": "user",
            "content": {},
            "sequenceNumber": sequence_number,
        },
    });
    if mri != own_mri {
        body["scope"] = json!(SPECIFIED);
        body["to"] = json!([{"id": mri}]);
    }
    body
}

pub fn lock_body(from: Value, locked: bool, sequence_number: u32) -> Value {
    json!({"from": from, "meetingSettings": {"lockMeeting": locked}, "sequenceNumber": sequence_number})
}

pub fn role_body(from: Value, mri: &str, role: MeetingRole) -> Value {
    json!({
        "from": from,
        "scope": SPECIFIED,
        "to": [{"id": mri, "meetingRole": role.wire()}],
    })
}

pub fn attendee_state_body(
    from: Value,
    state_type: &str,
    sequence_number: u32,
    mri: &str,
) -> Value {
    json!({
        "from": from,
        "publishedState": {
            "stateType": state_type,
            "level": "user",
            "content": {},
            "sequenceNumber": sequence_number,
        },
        "scope": SPECIFIED,
        "to": [{"id": mri}],
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invitee {
    pub callee: Callee,
    pub participant_id: String,
}

pub fn group_chat_for(thread_id: &str, meeting: bool) -> Value {
    json!({"threadId": thread_id, "messageId": if meeting { json!(MEETING_MESSAGE_ID) } else { Value::Null }})
}

pub fn add_link_name(has_thread: bool) -> &'static str {
    if has_thread {
        "addParticipantAndModality"
    } else {
        "addParticipant"
    }
}

pub fn add_participants_body(
    from: Value,
    invitees: &[Invitee],
    group_chat: Value,
    meeting: Option<&MeetingTarget>,
    callbacks: &CallbackLinks,
) -> Value {
    let to: Vec<Value> = invitees
        .iter()
        .map(|invitee| {
            let mut person = json!({
                "id": invitee.callee.mri,
                "displayName": invitee.callee.display_name,
                "participantId": invitee.participant_id,
            });
            if meeting.is_some() {
                person["invitationPreferences"] = json!({"requestedMeetingRoles": [PRESENTER]});
            }
            person
        })
        .collect();
    let invitation_data = match meeting {
        Some(meeting) => {
            json!({"invitationData": {"meetingInfo": {"organizerId": meeting.organizer_id, "tenantId": meeting.tenant_id}}})
        }
        None => json!({}),
    };
    json!({
        "disableUnmute": false,
        "participants": {"from": from, "to": to},
        "participantInvitationData": invitation_data,
        "replacementDetails": null,
        "groupContext": null,
        "groupChat": group_chat,
        "links": {
            "addParticipantSuccess": callbacks.conversation("addParticipantSuccess"),
            "addParticipantFailure": callbacks.conversation("addParticipantFailure"),
        },
    })
}
