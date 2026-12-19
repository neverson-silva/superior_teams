//! Roster operations for a live meeting.
use super::*;

impl MeetingCall {
    pub(super) fn set_local_participant_muted(
        &mut self,
        muted: bool,
        updates: &MeetingCallUpdateSender,
    ) {
        if !self
            .roster
            .get("participants")
            .is_some_and(Value::is_object)
        {
            if let Some(nested) = self.roster.pointer("/roster/participants").cloned() {
                self.roster["participants"] = nested;
            }
        }
        if !self
            .roster
            .get("participants")
            .is_some_and(Value::is_object)
        {
            self.roster["participants"] = json!({});
        }
        let Some(participants) = self.roster["participants"].as_object_mut() else {
            return;
        };
        let key = participants
            .keys()
            .find(|id| id.eq_ignore_ascii_case(&self.participant.mri))
            .cloned()
            .unwrap_or_else(|| self.participant.mri.clone());
        let row = participants.entry(key).or_insert_with(|| {
            json!({
                "details": {
                    "id": self.participant.mri,
                    "displayName": self.participant.display_name,
                }
            })
        });
        if row.get("isMuted").and_then(Value::as_bool) == Some(muted) {
            return;
        }
        row["isMuted"] = json!(muted);
        if muted {
            row["audioActivity"]["speaking"] = json!(false);
        }
        let _ = updates.send(MeetingCallUpdate {
            kind: "roster".into(),
            data: self.roster.clone(),
        });
    }

    pub(super) fn set_local_muted_speaking(
        &mut self,
        speaking: bool,
        updates: &MeetingCallUpdateSender,
    ) {
        if !self
            .roster
            .get("participants")
            .is_some_and(Value::is_object)
        {
            if let Some(nested) = self.roster.pointer("/roster/participants").cloned() {
                self.roster["participants"] = nested;
            }
        }
        if !self
            .roster
            .get("participants")
            .is_some_and(Value::is_object)
        {
            self.roster["participants"] = json!({});
        }
        let Some(participants) = self.roster["participants"].as_object_mut() else {
            return;
        };
        let key = participants
            .keys()
            .find(|id| id.eq_ignore_ascii_case(&self.participant.mri))
            .cloned()
            .unwrap_or_else(|| self.participant.mri.clone());
        let row = participants.entry(key).or_insert_with(|| {
            json!({
                "details": {
                    "id": self.participant.mri,
                    "displayName": self.participant.display_name,
                }
            })
        });
        if row
            .pointer("/audioActivity/speakingWhileMuted")
            .and_then(Value::as_bool)
            == Some(speaking)
        {
            return;
        }
        row["audioActivity"]["speakingWhileMuted"] = json!(speaking);
        let _ = updates.send(MeetingCallUpdate {
            kind: "roster".into(),
            data: self.roster.clone(),
        });
    }

    pub(super) fn set_local_camera_enabled(
        &mut self,
        enabled: bool,
        updates: &MeetingCallUpdateSender,
    ) {
        if !self
            .roster
            .get("participants")
            .is_some_and(Value::is_object)
        {
            if let Some(nested) = self.roster.pointer("/roster/participants").cloned() {
                self.roster["participants"] = nested;
            }
        }
        if !self
            .roster
            .get("participants")
            .is_some_and(Value::is_object)
        {
            self.roster["participants"] = json!({});
        }
        let Some(participants) = self.roster["participants"].as_object_mut() else {
            return;
        };
        let key = participants
            .keys()
            .find(|id| id.eq_ignore_ascii_case(&self.participant.mri))
            .cloned()
            .unwrap_or_else(|| self.participant.mri.clone());
        let row = participants.entry(key).or_insert_with(|| {
            json!({
                "details": {
                    "id": self.participant.mri,
                    "displayName": self.participant.display_name,
                }
            })
        });
        if row.get("cameraEnabled").and_then(Value::as_bool) == Some(enabled) {
            return;
        }
        row["cameraEnabled"] = json!(enabled);
        let _ = updates.send(MeetingCallUpdate {
            kind: "roster".into(),
            data: self.roster.clone(),
        });
    }

    pub(super) fn set_participant_connection_quality(
        &mut self,
        participant_id: &str,
        level: Option<u8>,
        updates: &MeetingCallUpdateSender,
    ) {
        let Some(participants) = self
            .roster
            .get_mut("participants")
            .and_then(Value::as_object_mut)
        else {
            return;
        };
        let Some(row) = participants
            .iter_mut()
            .find(|(id, _)| id.eq_ignore_ascii_case(participant_id))
            .map(|(_, row)| row)
        else {
            return;
        };
        let next = level.map_or(Value::Null, |level| json!(level.clamp(1, 4)));
        if row.get("connectionQuality") == Some(&next) {
            return;
        }
        row["connectionQuality"] = next;
        let _ = updates.send(MeetingCallUpdate {
            kind: "roster".into(),
            data: self.roster.clone(),
        });
    }

    pub(super) fn ensure_roster_organizer(&mut self) {
        if let Some(organizer_id) = self.target.organizer_id.as_deref()
            && !organizer_id.trim().is_empty()
            && self
                .roster
                .get("organizerId")
                .and_then(Value::as_str)
                .is_none_or(|s| s.trim().is_empty())
        {
            self.roster["organizerId"] = json!(organizer_id);
        }
    }

    pub(super) fn merge_roster(&mut self, update: &Value, callback: &str) {
        let before = meeting_protocol::parse_roster_update(&self.roster)
            .map_or(0, |roster| roster.participants.len());
        let Some(summary) = merge_roster_value(
            &mut self.roster,
            update,
            &self.participant.mri,
            &mut self.participant_tombstones,
        ) else {
            self.ensure_roster_organizer();
            trace_roster_merge(
                callback,
                "unsupported",
                "unknown",
                None,
                0,
                before,
                before,
                "ignored",
            );
            return;
        };
        self.ensure_roster_organizer();
        trace_roster_merge(
            callback,
            summary.shape,
            summary.kind,
            summary.sequence,
            summary.incoming_count,
            before,
            summary.after,
            summary.outcome,
        );
    }

    pub(super) fn set_participant_speaking(
        &mut self,
        participant_id: &str,
        speaking: bool,
        updates: &MeetingCallUpdateSender,
    ) {
        if !self
            .roster
            .get("participants")
            .is_some_and(Value::is_object)
        {
            if let Some(nested) = self.roster.pointer("/roster/participants").cloned() {
                self.roster["participants"] = nested;
            }
        }
        if !self
            .roster
            .get("participants")
            .is_some_and(Value::is_object)
        {
            self.roster["participants"] = json!({});
        }
        let is_local = participant_id.eq_ignore_ascii_case(&self.participant.mri);
        let microphone_may_be_open = if is_local {
            self.microphone_enabled
        } else {
            roster_participant_muted(&self.roster, participant_id) != Some(true)
        };
        let Some(participants) = self.roster["participants"].as_object_mut() else {
            return;
        };
        let Some(key) = participants
            .keys()
            .find(|id| id.eq_ignore_ascii_case(participant_id))
            .cloned()
            .or_else(|| is_local.then(|| participant_id.to_owned()))
        else {
            return;
        };
        let row = participants.entry(key).or_insert_with(|| {
            json!({
                "details": {
                    "id": self.participant.mri,
                    "displayName": self.participant.display_name,
                },
                "isMuted": !self.microphone_enabled,
            })
        });
        if speaking && !microphone_may_be_open {
            return;
        }
        if row
            .pointer("/audioActivity/speaking")
            .and_then(Value::as_bool)
            == Some(speaking)
        {
            return;
        }
        row["audioActivity"]["speaking"] = json!(speaking);
        let _ = updates.send(MeetingCallUpdate {
            kind: "roster".into(),
            data: self.roster.clone(),
        });
    }
}
