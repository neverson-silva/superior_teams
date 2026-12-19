//! Sources for remote video.
use super::*;

pub(in crate::application::meeting_call) fn video_source_request_body(
    mid: &str,
    stream_id: u32,
    source_id: Option<u32>,
    sequence: u32,
    detail: RemoteVideoDetail,
) -> Value {
    let mut fmt_params = json!({
        "max-fs": detail.max_fs(),
        "max-mbps": detail.max_mbps(),
        "max-fps": 3000,
        "profile-level-id": detail.profile_level_id(),
    });
    if let Some(max_br) = detail.max_br() {
        fmt_params["max-br"] = json!(max_br);
    }
    let control = json!({
        "controlVideoStreaming": {
            "sequenceNumber": sequence,
            "controlInfo": {
                "sourceId": source_id.map_or(-1, i64::from),
                "streamMsid": stream_id,
                "fmtParams": [fmt_params],
            },
        },
    });
    json!({
        "applyChannelParameters": {
            "multiChannelParameter": {
                "mids": [mid],
                "mediaParameter": control.to_string(),
            },
        },
    })
}

pub(in crate::application::meeting_call) fn video_send_capabilities_request(
    mid: &str,
    sequence: u32,
) -> Value {
    let capabilities = json!({
        "maxVideoSendCapabilities": {
            "caps": {
                "max-width": 1280,
                "max-height": 720,
                "max-fps": 30,
                "max-streams": 1,
                "max-layers": 1,
                "sequence-number": sequence,
            }
        }
    });
    json!({
        "applyChannelParameters": {
            "multiChannelParameter": {
                "mids": [mid],
                "mediaParameter": capabilities.to_string(),
            }
        }
    })
}

pub(in crate::application::meeting_call) fn screen_sources_from_roster(
    roster: &Value,
) -> HashSet<u32> {
    let participants = roster
        .get("participants")
        .or_else(|| roster.pointer("/roster/participants"))
        .and_then(Value::as_object);
    let mut sources = HashSet::new();
    let Some(participants) = participants else {
        return sources;
    };
    for participant in participants.values() {
        for endpoint in meeting_protocol::participant_media_endpoints(participant) {
            for stream in meeting_protocol::endpoint_media_streams(endpoint) {
                if stream
                    .get("type")
                    .and_then(Value::as_str)
                    .is_none_or(|kind| !kind.eq_ignore_ascii_case("applicationsharing-video"))
                    || !meeting_protocol::media_stream_is_sending(stream)
                {
                    continue;
                }
                if let Some(source) = media_source_id(stream.get("sourceId")) {
                    sources.insert(source);
                }
            }
        }
    }
    sources
}

/// Maps each signaled audio source ID to its roster participant and that
/// endpoint's mute state. Inbound packet attribution happens before playback
/// mixing and requires the packet SSRC to identify this same audio source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::application::meeting_call) struct AudioRosterSource {
    pub(in crate::application::meeting_call) participant_id: String,
    pub(in crate::application::meeting_call) microphone_muted: Option<bool>,
}

pub(in crate::application::meeting_call) fn audio_sources_from_roster(
    roster: &Value,
) -> HashMap<u32, AudioRosterSource> {
    let participants = roster
        .get("participants")
        .or_else(|| roster.pointer("/roster/participants"))
        .and_then(Value::as_object);
    let mut sources = HashMap::new();
    let Some(participants) = participants else {
        return sources;
    };
    for (participant_id, participant) in participants {
        for endpoint in meeting_protocol::participant_media_endpoints(participant) {
            for stream in meeting_protocol::endpoint_media_streams(endpoint) {
                let audio_kind = stream
                    .get("type")
                    .and_then(Value::as_str)
                    .is_some_and(|kind| {
                        kind.eq_ignore_ascii_case("audio")
                            || kind.eq_ignore_ascii_case("audio-teleconferencing")
                    });
                if !audio_kind || !meeting_protocol::media_stream_is_sending(stream) {
                    continue;
                }
                if let Some(source_id) = media_source_id(stream.get("sourceId")) {
                    sources.insert(
                        source_id,
                        AudioRosterSource {
                            participant_id: participant_id.clone(),
                            microphone_muted: meeting_protocol::participant_audio_source_muted(
                                participant,
                                endpoint,
                                stream,
                            ),
                        },
                    );
                }
            }
        }
    }
    sources
}

pub(in crate::application::meeting_call) fn video_sources_from_roster(
    roster: &Value,
) -> HashMap<u32, String> {
    let participants = roster
        .get("participants")
        .or_else(|| roster.pointer("/roster/participants"))
        .and_then(Value::as_object);
    let mut sources = HashMap::new();
    let Some(participants) = participants else {
        return sources;
    };
    for (participant_id, participant) in participants {
        for endpoint in meeting_protocol::participant_media_endpoints(participant) {
            for stream in meeting_protocol::endpoint_media_streams(endpoint) {
                if stream
                    .get("type")
                    .and_then(Value::as_str)
                    .is_none_or(|kind| !kind.eq_ignore_ascii_case("video"))
                    || !meeting_protocol::media_stream_is_sending(stream)
                {
                    continue;
                }
                if let Some(source_id) = media_source_id(stream.get("sourceId")) {
                    sources.insert(source_id, participant_id.clone());
                }
            }
        }
    }
    sources
}

pub(in crate::application::meeting_call) fn remote_video_gallery_sources(
    sources: &HashMap<u32, String>,
    local_participant_id: &str,
    preferred_sources: &HashSet<u32>,
) -> Vec<(u32, String)> {
    let mut sources = sources
        .iter()
        .filter(|(_, participant_id)| !participant_id.eq_ignore_ascii_case(local_participant_id))
        .map(|(source_id, participant_id)| (*source_id, participant_id.clone()))
        .collect::<Vec<_>>();
    sources.sort_by(
        |(left_id, left_participant), (right_id, right_participant)| {
            left_participant.cmp(right_participant).then_with(|| {
                preferred_sources
                    .contains(right_id)
                    .cmp(&preferred_sources.contains(left_id))
                    .then_with(|| left_id.cmp(right_id))
            })
        },
    );
    let mut seen_participants = HashSet::new();
    sources.retain(|(_, participant_id)| seen_participants.insert(participant_id.clone()));
    sources
}

pub(in crate::application::meeting_call) fn media_source_id(value: Option<&Value>) -> Option<u32> {
    value?
        .as_u64()
        .or_else(|| value?.as_str()?.parse().ok())
        .and_then(|source| u32::try_from(source).ok())
}

pub(in crate::application::meeting_call) fn roster_participant_muted(
    roster: &Value,
    participant_id: &str,
) -> Option<bool> {
    let participants = roster
        .get("participants")
        .or_else(|| roster.pointer("/roster/participants"))
        .and_then(Value::as_object)?;
    let row = participants
        .iter()
        .find(|(id, _)| id.eq_ignore_ascii_case(participant_id))
        .map(|(_, row)| row)?;
    meeting_protocol::participant_microphone_muted(row)
}
