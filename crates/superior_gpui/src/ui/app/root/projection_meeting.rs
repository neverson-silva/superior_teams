use super::*;

pub(super) fn project_meeting_participants(json: &str) -> Vec<MeetingParticipant> {
    let roster: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    let Some(participants) = roster
        .get("participants")
        .or_else(|| roster.pointer("/roster/participants"))
        .and_then(Value::as_object)
    else {
        return Vec::new();
    };
    participants
        .iter()
        .filter_map(|(id, row)| {
            if row
                .get("state")
                .and_then(Value::as_str)
                .is_some_and(|state| state != "active")
            {
                return None;
            }
            let details = row
                .get("details")
                .or_else(|| row.get("user"))
                .unwrap_or(row);
            let name = value_string(details, &["displayName", "name", "id"]);
            Some(MeetingParticipant {
                id: id.clone(),
                initials: initials(&name),
                name,
                color: 0x6264a7,
                muted: row.get("muted").and_then(Value::as_bool).unwrap_or(false)
                    || row.get("isMuted").and_then(Value::as_bool).unwrap_or(false),
                in_lobby: row.get("inLobby").and_then(Value::as_bool).unwrap_or(false),
            })
        })
        .collect()
}

pub(super) fn project_meeting_network(
    json: &str,
) -> Option<crate::ui::meeting::MeetingNetworkStats> {
    let value: Value = serde_json::from_str(json).ok()?;
    let state = value_string(&value, &["connectionState"]);
    if state.is_empty() {
        return None;
    }
    Some(crate::ui::meeting::MeetingNetworkStats {
        connection_quality: state,
        round_trip_ms: value
            .get("rttMs")
            .and_then(Value::as_u64)
            .map(|value| value as u32),
        packet_loss_percent: value
            .get("packetLoss")
            .and_then(Value::as_f64)
            .map(|value| value as f32),
        jitter_ms: value
            .get("jitterMs")
            .and_then(Value::as_f64)
            .map(|value| value as f32),
        send_bitrate_kbps: value
            .get("sendBitrateKbps")
            .and_then(Value::as_u64)
            .map(|value| value as u32),
        receive_bitrate_kbps: value
            .get("receiveBitrateKbps")
            .and_then(Value::as_u64)
            .map(|value| value as u32),
    })
}
