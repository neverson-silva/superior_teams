//! Participant roster reduction, tombstones, and merge diagnostics.
use super::*;

pub(super) struct RosterMergeSummary {
    pub(super) shape: &'static str,
    pub(super) kind: &'static str,
    pub(super) sequence: Option<u64>,
    pub(super) incoming_count: usize,
    pub(super) after: usize,
    pub(super) outcome: &'static str,
}

/// Apply a Teams roster snapshot or delta to an existing snapshot. Join
/// responses and subscription callbacks share this reducer so a Delta never
/// discards participants supplied by an earlier Full roster.
pub(super) fn merge_roster_value(
    roster: &mut Value,
    update: &Value,
    local_participant_id: &str,
    tombstones: &mut HashMap<String, Option<u64>>,
) -> Option<RosterMergeSummary> {
    let parsed = meeting_protocol::parse_roster_update(update)?;
    let shape = parsed.shape;
    let kind = parsed.kind;
    let sequence = parsed.sequence_number.and_then(roster_sequence_number);
    let participant_counts = parsed.participant_counts.cloned();
    let incoming_count = parsed.participants.len();
    let participants = parsed.participants;

    let current_snapshot = meeting_protocol::parse_roster_update(roster);
    let current_sequence = current_snapshot
        .as_ref()
        .and_then(|roster| roster.sequence_number)
        .and_then(roster_sequence_number);
    let current_count = current_snapshot
        .as_ref()
        .map_or(0, |roster| roster.participants.len());
    if sequence
        .zip(current_sequence)
        .is_some_and(|(incoming, current)| incoming < current)
    {
        return Some(RosterMergeSummary {
            shape,
            kind,
            sequence,
            incoming_count,
            after: current_count,
            outcome: "stale_sequence",
        });
    }

    *roster = meeting_protocol::canonicalize_roster(roster);
    if !roster.get("participants").is_some_and(Value::is_object) {
        roster["participants"] = json!({});
    }

    let mut full_snapshot_ids = HashSet::new();
    if let Some(current) = roster["participants"].as_object_mut() {
        for (participant_id, participant) in participants {
            // Keep the original map key when Teams changes only the case of
            // an MRI, so deltas cannot create duplicate identities.
            let current_key = current
                .keys()
                .find(|id| id.eq_ignore_ascii_case(&participant_id))
                .cloned();
            let key = current_key
                .clone()
                .unwrap_or_else(|| participant_id.clone());
            let previous = current.get(&key).cloned();
            let incoming_version = participant["version"].as_u64();
            let current_version = previous
                .as_ref()
                .and_then(|value| value["version"].as_u64());
            let tombstone_key = participant_id.to_ascii_lowercase();
            // Ignore a stale terminal delta when a newer active row is already
            // present. Otherwise remove the participant and keep the newest
            // known row version so older deltas cannot restore it.
            if meeting_protocol::participant_has_left(participant) {
                if kind != "full"
                    && incoming_version
                        .zip(current_version)
                        .is_some_and(|(incoming, current)| incoming < current)
                {
                    continue;
                }
                current.remove(&key);
                let removed_version = match (incoming_version, current_version) {
                    (Some(incoming), Some(current)) => Some(incoming.max(current)),
                    (Some(incoming), None) => Some(incoming),
                    (None, Some(current)) => Some(current),
                    (None, None) => None,
                };
                record_roster_tombstone(tombstones, &tombstone_key, removed_version);
                continue;
            }
            if kind == "full" {
                // A full snapshot is authoritative for current membership and
                // may legitimately reintroduce a participant after reconnect.
                tombstones.remove(&tombstone_key);
            } else if let Some(tombstone_version) = tombstones.get(&tombstone_key) {
                let is_stale = match (*tombstone_version, incoming_version) {
                    (Some(removed_version), Some(incoming_version)) => {
                        incoming_version <= removed_version
                    }
                    // Without comparable row versions, wait for a full
                    // snapshot instead of reviving a participant from a delta.
                    (None, _) | (Some(_), None) => true,
                };
                if is_stale {
                    continue;
                }
                tombstones.remove(&tombstone_key);
            }
            let version_is_stale = current_key.is_some()
                && incoming_version
                    .zip(current_version)
                    .is_some_and(|(incoming, current)| incoming < current);
            if version_is_stale {
                if kind == "full" {
                    full_snapshot_ids.insert(key.to_ascii_lowercase());
                }
                continue;
            }

            if kind == "full" {
                full_snapshot_ids.insert(key.to_ascii_lowercase());
            }
            let previous = previous.unwrap_or_else(|| json!({}));
            let preserve_muted_speech = key.eq_ignore_ascii_case(local_participant_id)
                && previous
                    .pointer("/audioActivity/speakingWhileMuted")
                    .and_then(Value::as_bool)
                    == Some(true);
            let mut merged = merge_participant_roster_row(previous, participant.clone());
            if preserve_muted_speech {
                merged["audioActivity"]["speakingWhileMuted"] = json!(true);
            }
            current.insert(key, merged);
        }

        if kind == "full" {
            let departed = current
                .iter()
                .filter(|(id, _)| !full_snapshot_ids.contains(&id.to_ascii_lowercase()))
                .map(|(id, participant)| {
                    (
                        id.to_ascii_lowercase(),
                        participant.get("version").and_then(Value::as_u64),
                    )
                })
                .collect::<Vec<_>>();
            for (id, version) in departed {
                record_roster_tombstone(tombstones, &id, version);
            }
            current.retain(|id, _| full_snapshot_ids.contains(&id.to_ascii_lowercase()));
        }
    }
    if let Some(counts) = participant_counts {
        roster["participantCounts"] = counts;
    }
    if let Some(sequence) = sequence {
        roster["sequenceNumber"] = json!(sequence);
    }

    Some(RosterMergeSummary {
        shape,
        kind,
        sequence,
        incoming_count,
        after: roster["participants"]
            .as_object()
            .map_or(0, |participants| participants.len()),
        outcome: "applied",
    })
}

pub(super) fn record_roster_tombstone(
    tombstones: &mut HashMap<String, Option<u64>>,
    participant_id: &str,
    version: Option<u64>,
) {
    tombstones
        .entry(participant_id.to_ascii_lowercase())
        .and_modify(|existing| {
            *existing = match (*existing, version) {
                (Some(previous), Some(incoming)) => Some(previous.max(incoming)),
                (Some(previous), None) | (None, Some(previous)) => Some(previous),
                (None, None) => None,
            };
        })
        .or_insert(version);
}

pub(super) fn roster_sequence_number(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_str().and_then(|value| value.parse().ok()))
}

pub(super) fn trace_roster_merge(
    callback: &str,
    shape: &str,
    kind: &str,
    sequence: Option<u64>,
    incoming_count: usize,
    before: usize,
    after: usize,
    outcome: &str,
) {
    let sequence = sequence.map_or_else(|| String::from("none"), |value| value.to_string());
    crate::startup_trace::meeting_event(
        "meeting_roster_update",
        crate::startup_trace::generation(),
        "meeting-call",
        &format!(
            "callback={callback} outcome={outcome} kind={kind} shape={shape} sequence={sequence} entries={incoming_count} participants_before={before} participants_after={after}"
        ),
    );
}

pub(super) fn merge_participant_roster_row(mut current: Value, incoming: Value) -> Value {
    let hand_rank_update = meeting_protocol::participant_raised_hand_rank_update(&incoming);
    let Some(incoming_object) = incoming.as_object() else {
        return incoming;
    };
    if !current.is_object() {
        current = json!({});
    }
    let incoming_admission = meeting_protocol::participant_admission_state(&incoming);
    let current_object = current.as_object_mut().expect("object normalized above");
    for (key, value) in incoming_object {
        if key == "endpoints" {
            let Some(next) = value.as_object() else {
                current_object.insert(key.clone(), value.clone());
                continue;
            };
            if !current_object.get(key).is_some_and(Value::is_object) {
                current_object.insert(key.clone(), json!({}));
            }
            let existing = current_object
                .get_mut(key)
                .and_then(Value::as_object_mut)
                .expect("endpoint map initialized above");
            for (endpoint_id, endpoint) in next {
                let mut merged_endpoint = existing
                    .get(endpoint_id)
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                merge_json_objects(&mut merged_endpoint, endpoint.clone());
                if let Some(endpoint_object) = merged_endpoint.as_object_mut() {
                    if endpoint.get("call").is_some_and(Value::is_object) {
                        endpoint_object.remove("lobby");
                    } else if endpoint.get("lobby").is_some_and(Value::is_object) {
                        endpoint_object.remove("call");
                    }
                }
                existing.insert(endpoint_id.clone(), merged_endpoint);
            }
        } else if key == "details" && value.is_object() {
            let existing = current_object
                .entry(key.clone())
                .or_insert_with(|| json!({}));
            merge_json_objects(existing, value.clone());
        } else {
            current_object.insert(key.clone(), value.clone());
        }
    }
    if let Some(in_lobby) = incoming_admission {
        if !in_lobby
            && let Some(endpoints) = current_object
                .get_mut("endpoints")
                .and_then(Value::as_object_mut)
        {
            for endpoint in endpoints.values_mut() {
                if let Some(endpoint) = endpoint.as_object_mut() {
                    endpoint.remove("lobby");
                }
            }
        }
        current["inLobby"] = json!(in_lobby);
    }
    if let Some(hand_rank) = hand_rank_update {
        // Keep the newest hand state independently of whether Teams sent it
        // on the participant row or one of its endpoints. This is an
        // in-memory projection marker; the original protocol fields remain
        // intact for the other published-state consumers.
        current["__superiorTeamsHandRank"] = hand_rank.map_or(Value::Null, |rank| json!(rank));
    }
    current
}

pub(super) fn merge_json_objects(current: &mut Value, incoming: Value) {
    if !current.is_object() || !incoming.is_object() {
        *current = incoming;
        return;
    }
    let current = current.as_object_mut().expect("object checked above");
    let incoming = incoming.as_object().expect("object checked above");
    for (key, value) in incoming {
        // Published state collections are snapshots. Merging object-shaped
        // collections recursively would retain removed hand states forever.
        if key == "publishedStates" || key == "states" {
            current.insert(key.clone(), value.clone());
            continue;
        }
        if let Some(existing) = current.get_mut(key) {
            if existing.is_object() && value.is_object() {
                merge_json_objects(existing, value.clone());
            } else {
                *existing = value.clone();
            }
        } else {
            current.insert(key.clone(), value.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::merge_participant_roster_row;

    #[test]
    fn endpoint_state_collections_replace_old_hand_states() {
        let current = merge_participant_roster_row(
            serde_json::json!({}),
            serde_json::json!({
                "publishedStates": [
                    {"stateType":"raiseHands", "typeRank":1}
                ],
                "endpoints": {
                    "device": {
                        "publishedStates": {
                            "hand-state": {"stateType":"raiseHands", "typeRank":1}
                        }
                    }
                }
            }),
        );
        let merged = merge_participant_roster_row(
            current,
            serde_json::json!({
                "endpoints": {
                    "device": {"publishedStates": {}}
                }
            }),
        );

        assert_eq!(
            merged.pointer("/endpoints/device/publishedStates"),
            Some(&serde_json::json!({}))
        );
        assert_eq!(
            merged.get("__superiorTeamsHandRank"),
            Some(&serde_json::Value::Null)
        );
    }
}
