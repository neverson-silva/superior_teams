//! Reactions operations for a live meeting.
use super::*;

impl MeetingCall {
    pub(super) fn send_reaction_request(
        &self,
        kind: MeetingReactionKind,
        skin_tone: Option<u8>,
    ) -> Result<(String, String, Value), AppError> {
        if self.reactions_disabled
            || meeting_protocol::reactions_disabled(&self.roster) == Some(true)
            || self
                .target
                .meeting_data
                .as_ref()
                .is_some_and(|data| meeting_protocol::reactions_disabled(data) == Some(true))
        {
            return Err(AppError::new(
                "meeting_reactions_disabled",
                "As reações estão desativadas nesta reunião.",
            ));
        }
        let url = self
            .conversation
            .link("sendMessage")
            .map_err(protocol_error)?
            .to_owned();
        let reaction_id = uuid::Uuid::new_v4().simple().to_string();
        let body = meeting_protocol::send_reaction_body(
            &self.participant,
            kind,
            skin_tone,
            &reaction_id,
            &self.callbacks,
        );
        Ok((reaction_id, url, body))
    }

    pub(super) fn hand_request(
        &mut self,
        raised: bool,
        skin_tone: Option<u8>,
    ) -> Result<Option<(String, Value)>, AppError> {
        self.published_state_sequence = self.published_state_sequence.wrapping_add(1).max(1);
        if raised {
            let url = self
                .conversation
                .link("publishState")
                .map_err(protocol_error)?
                .to_owned();
            let body = meeting_protocol::raise_hand_body(
                &self.participant,
                self.published_state_sequence,
                skin_tone,
            );
            return Ok(Some((url, body)));
        }
        let state_id = self
            .own_hand_state_id
            .clone()
            .or_else(|| self.local_hand_state_id());
        let Some(state_id) = state_id else {
            return Ok(None);
        };
        let url = self
            .conversation
            .link("removeState")
            .map_err(protocol_error)?
            .to_owned();
        let body = meeting_protocol::remove_raised_hand_body(
            &self.participant,
            self.published_state_sequence,
            &state_id,
        );
        Ok(Some((url, body)))
    }

    pub(super) fn local_hand_state_id(&self) -> Option<String> {
        let participants = self
            .roster
            .get("participants")
            .or_else(|| self.roster.pointer("/roster/participants"))?
            .as_object()?;
        let participant = participants
            .iter()
            .find(|(id, _)| id.eq_ignore_ascii_case(&self.participant.mri))?
            .1;
        participant
            .get("publishedStates")
            .or_else(|| participant.get("states"))?
            .as_array()?
            .iter()
            .find(|state| state.get("stateType").and_then(Value::as_str) == Some("raiseHands"))?
            .get("stateId")
            .and_then(Value::as_str)
            .map(str::to_owned)
    }

    pub(super) fn set_local_hand_state(
        &mut self,
        raised: bool,
        state_id: Option<&str>,
        rank: Option<u64>,
        updates: &MeetingCallUpdateSender,
    ) {
        if !self
            .roster
            .get("participants")
            .is_some_and(Value::is_object)
            && let Some(nested) = self.roster.pointer("/roster/participants").cloned()
        {
            self.roster["participants"] = nested;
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
        if !row.get("publishedStates").is_some_and(Value::is_array) {
            row["publishedStates"] = json!([]);
        }
        let states = row["publishedStates"]
            .as_array_mut()
            .expect("array inserted above");
        states.retain(|state| state.get("stateType").and_then(Value::as_str) != Some("raiseHands"));
        if raised && let Some(state_id) = state_id {
            states.push(json!({
                "stateType": "raiseHands",
                "stateId": state_id,
                "typeRank": rank.unwrap_or_default(),
            }));
        }
        row["__superiorTeamsHandRank"] = if raised && state_id.is_some() {
            json!(rank.unwrap_or_default())
        } else {
            Value::Null
        };
        let _ = updates.send(MeetingCallUpdate {
            kind: "hand".into(),
            data: json!({"raised": raised && state_id.is_some()}),
        });
        let _ = updates.send(MeetingCallUpdate {
            kind: "roster".into(),
            data: self.roster.clone(),
        });
    }

    pub(super) fn publish_reactions(&self, updates: &MeetingCallUpdateSender) {
        let _ = updates.send(MeetingCallUpdate {
            kind: "reactions".into(),
            data: serde_json::to_value(self.reaction_feed.snapshot()).unwrap_or_else(|_| json!([])),
        });
    }

    pub(super) fn resolve_reaction_participant(
        &self,
        incoming: &meeting_protocol::IncomingMeetingReaction,
    ) -> Option<String> {
        let participants = self
            .roster
            .get("participants")
            .or_else(|| self.roster.pointer("/roster/participants"))?
            .as_object()?;
        let mut candidates = vec![incoming.participant_id.as_str()];
        if let Some(endpoint_id) = incoming.endpoint_participant_id.as_deref() {
            candidates.push(endpoint_id);
        }
        let is_local_sender = candidates.iter().any(|candidate| {
            candidate.eq_ignore_ascii_case(&self.participant.mri)
                || candidate.eq_ignore_ascii_case(&self.participant.endpoint_id)
                || candidate.eq_ignore_ascii_case(&self.participant.participant_id)
        });
        // Some meeting rosters key the local row by MRI while NGC reaction
        // callbacks identify its endpoint participant. Include that alias
        // only after the callback has independently matched this local user.
        if is_local_sender {
            candidates.push(self.participant.participant_id.as_str());
        }
        participants.iter().find_map(|(roster_id, row)| {
            let details = row
                .get("details")
                .or_else(|| row.get("user"))
                .unwrap_or(row);
            let direct_match = candidates.iter().any(|candidate| {
                !candidate.is_empty()
                    && (roster_id.eq_ignore_ascii_case(candidate)
                        || ["id", "userId", "participantId", "endpointId"]
                            .iter()
                            .filter_map(|key| details.get(*key).and_then(Value::as_str))
                            .chain(
                                ["id", "userId", "participantId", "endpointId"]
                                    .iter()
                                    .filter_map(|key| row.get(*key).and_then(Value::as_str)),
                            )
                            .any(|value| value.eq_ignore_ascii_case(candidate)))
            });
            let endpoint_match = candidates.iter().any(|candidate| {
                if candidate.is_empty() {
                    return false;
                }
                match row.get("endpoints") {
                    Some(Value::Object(endpoints)) => endpoints.iter().any(|(key, endpoint)| {
                        key.eq_ignore_ascii_case(candidate)
                            || ["id", "endpointId", "participantId"]
                                .iter()
                                .filter_map(|field| endpoint.get(*field).and_then(Value::as_str))
                                .any(|value| value.eq_ignore_ascii_case(candidate))
                    }),
                    Some(Value::Array(endpoints)) => endpoints.iter().any(|endpoint| {
                        ["id", "endpointId", "participantId"]
                            .iter()
                            .filter_map(|field| endpoint.get(*field).and_then(Value::as_str))
                            .any(|value| value.eq_ignore_ascii_case(candidate))
                    }),
                    _ => false,
                }
            });
            (direct_match || endpoint_match).then(|| roster_id.clone())
        })
    }
}
