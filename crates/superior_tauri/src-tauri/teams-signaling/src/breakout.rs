use serde_json::Value;

use crate::signaling::MeetingTarget;
use crate::trouter_events::find_key;

const MEETUP_PATH: &str = "/l/meetup-join/";

#[derive(Debug, Clone, PartialEq)]
pub struct BreakoutMove {
    pub room_name: String,
    pub target: MeetingTarget,
    pub returning: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomAssignment {
    pub name: String,
    pub open: bool,
    pub join_url: String,
    pub version: u64,
}

fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let hex = bytes
            .get(index + 1..index + 3)
            .and_then(|pair| std::str::from_utf8(pair).ok())
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match (bytes[index], hex) {
            (b'%', Some(byte)) => {
                decoded.push(byte);
                index += 3;
            }
            (byte, _) => {
                decoded.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn context_of(decoded_url: &str) -> Option<Value> {
    let start = decoded_url.find('{')?;
    let mut depth = 0usize;
    for (offset, letter) in decoded_url[start..].char_indices() {
        match letter {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return serde_json::from_str(&decoded_url[start..=start + offset]).ok();
                }
            }
            _ => {}
        }
    }
    None
}

/// `https://<host>/l/meetup-join/<thread>/<messageId>?context={"Tid":..,"Oid":..}`; the host does not matter.
pub fn target_from_join_url(url: &str) -> Option<MeetingTarget> {
    let decoded = percent_decoded(url);
    let after = &decoded[decoded.find(MEETUP_PATH)? + MEETUP_PATH.len()..];
    let thread_id = after
        .split(['/', '?'])
        .next()
        .filter(|thread| thread.starts_with("19:"))?
        .to_owned();
    let context = context_of(after)?;
    Some(MeetingTarget {
        thread_id,
        tenant_id: context["Tid"].as_str()?.to_owned(),
        organizer_id: context["Oid"].as_str()?.to_owned(),
        meeting_data: None,
    })
}

/// `<tenantId>/<organizerId>/<threadId with the first ":" written as "_">/<messageId>`.
pub fn target_from_coordinates(coordinates: &str) -> Option<MeetingTarget> {
    let mut parts = coordinates.split('/');
    let (tenant_id, organizer_id, thread) = (parts.next()?, parts.next()?, parts.next()?);
    if tenant_id.is_empty() || organizer_id.is_empty() {
        return None;
    }
    let thread_id = thread.replacen('_', ":", 1);
    thread_id.starts_with("19:").then(|| MeetingTarget {
        thread_id,
        tenant_id: tenant_id.to_owned(),
        organizer_id: organizer_id.to_owned(),
        meeting_data: None,
    })
}

pub fn room_assignment(body: &Value) -> Option<RoomAssignment> {
    let properties = find_key(body, "mainMeetingProperties")?;
    let room = properties["assignedBreakoutRooms"].as_array()?.first()?;
    Some(RoomAssignment {
        name: room["name"]
            .as_str()
            .unwrap_or("a breakout room")
            .to_owned(),
        open: room["isOpen"].as_bool().unwrap_or(false),
        join_url: room["meetingJoinUrl"].as_str()?.to_owned(),
        version: properties["breakoutRoomVersion"]
            .as_u64()
            .unwrap_or_default(),
    })
}

pub fn main_meeting_target(conversation_update: &Value) -> Option<MeetingTarget> {
    let properties = find_key(conversation_update, "breakoutRoomProperties")?;
    target_from_join_url(properties["mainMeetingJoinUrl"].as_str()?)
}

/// Mode 1: the server rings the client with a "replaces" call that names the room or the main meeting.
pub fn invite_move(body: &Value) -> Option<BreakoutMove> {
    let data = find_key(body, "breakoutRoomData")?;
    let returning = data["isMainMeetingInvite"].as_bool().unwrap_or(false);
    if !returning && !data["isRoomInvite"].as_bool().unwrap_or(false) {
        return None;
    }
    let target = target_from_coordinates(data["relatedMeetingCoords"].as_str()?)?;
    let room_name = data["meetingName"]
        .as_str()
        .filter(|name| !name.is_empty())
        .map_or_else(
            || {
                if returning {
                    "the main meeting".to_owned()
                } else {
                    "a breakout room".to_owned()
                }
            },
            str::to_owned,
        );
    Some(BreakoutMove {
        room_name,
        target,
        returning,
    })
}

/// Mode 2: no invite, the room simply opens; moves once per room opening.
#[derive(Debug, Default)]
pub struct RoomWatcher {
    version: u64,
    joined: Option<String>,
}

impl RoomWatcher {
    pub fn apply(&mut self, assignment: Option<RoomAssignment>) -> Option<BreakoutMove> {
        let assignment = assignment?;
        if assignment.version < self.version {
            return None;
        }
        self.version = assignment.version;
        if !assignment.open {
            self.joined = None;
            return None;
        }
        if self.joined.as_deref() == Some(assignment.join_url.as_str()) {
            return None;
        }
        let target = target_from_join_url(&assignment.join_url)?;
        self.joined = Some(assignment.join_url);
        Some(BreakoutMove {
            room_name: assignment.name,
            target,
            returning: false,
        })
    }

    pub fn entered(&mut self, join_url: &str) {
        self.joined = Some(join_url.to_owned());
    }
}
