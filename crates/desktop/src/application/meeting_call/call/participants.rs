//! Participants operations for a live meeting.
use super::*;

impl MeetingCall {
    pub fn initial_roster(&self) -> Option<Value> {
        Some(self.roster.clone())
    }

    pub(super) fn invite_participant_request(
        &self,
        people: Vec<crate::domain::user::DirectoryPerson>,
    ) -> Result<(String, Value), AppError> {
        if people.is_empty() || people.len() > 20 {
            return Err(AppError::new(
                "meeting_invite_people",
                "Selecione de 1 a 20 pessoas para convidar.",
            ));
        }

        let mut invitees = Vec::with_capacity(people.len());
        for person in people {
            let id = uuid::Uuid::parse_str(person.id.trim()).map_err(|_| {
                AppError::new(
                    "meeting_invite_person",
                    "A pessoa selecionada não tem um ID válido.",
                )
            })?;
            let display_name = person.display_name.as_deref().unwrap_or_default().trim();
            if display_name.is_empty() || display_name.chars().count() > 200 {
                return Err(AppError::new(
                    "meeting_invite_person",
                    "A pessoa selecionada não tem um nome válido.",
                ));
            }
            let mut invitee = json!({
                "id": format!("8:orgid:{id}"),
                "displayName": display_name,
                "participantId": uuid::Uuid::new_v4().to_string(),
            });
            invitee["invitationPreferences"] = json!({
                "requestedMeetingRoles": ["presenter"]
            });
            invitees.push(invitee);
        }

        let url = self
            .conversation
            .link("addParticipant")
            .map_err(protocol_error)?
            .to_owned();
        // Meeting invitations use addParticipant with no groupChat payload.
        // A meeting's conversation thread is not a chat
        // group invitation target.
        let group_chat = Value::Null;
        let meeting_info = match (&self.target.organizer_id, &self.target.tenant_id) {
            (Some(organizer), Some(tenant)) => {
                json!({"invitationData": {"meetingInfo": {
                    "organizerId": organizer,
                    "tenantId": tenant
                }}})
            }
            _ => json!({}),
        };
        let body = json!({
            "disableUnmute": false,
            "participants": {"from": self.participant.wire(), "to": invitees},
            "participantInvitationData": meeting_info,
            "replacementDetails": null,
            "groupContext": null,
            "groupChat": group_chat,
            "links": {
                "addParticipantSuccess": self.callbacks.conversation("addParticipantSuccess"),
                "addParticipantFailure": self.callbacks.conversation("addParticipantFailure"),
            },
        });
        Ok((url, body))
    }

    pub(super) fn admit_participant_request(
        &self,
        participant_id: &str,
    ) -> Result<(String, Value), AppError> {
        if !self.current_user_is_meeting_organizer() {
            return Err(AppError::new(
                "meeting_organizer_required",
                "Somente o organizador pode admitir participantes.",
            ));
        }
        let participant_id = participant_id.trim();
        if participant_id.is_empty()
            || participant_id.len() > 512
            || participant_id.chars().any(char::is_control)
            || participant_id.eq_ignore_ascii_case(&self.participant.mri)
        {
            return Err(AppError::new(
                "meeting_admission_target",
                "O participante selecionado não pode ser admitido.",
            ));
        }
        let roster_participant = self
            .roster
            .get("participants")
            .or_else(|| self.roster.pointer("/roster/participants"))
            .and_then(Value::as_object)
            .and_then(|participants| participants.get(participant_id))
            .ok_or_else(|| {
                AppError::new(
                    "meeting_admission_target",
                    "O participante não está mais aguardando no lobby.",
                )
            })?;
        if meeting_protocol::participant_admission_state(roster_participant) != Some(true) {
            return Err(AppError::new(
                "meeting_admission_target",
                "O participante não está mais aguardando no lobby.",
            ));
        }

        let url = if let Some(link) = self.conversation.links.get("admit") {
            link.clone()
        } else {
            let mut controller = url::Url::parse(&self.conversation.controller).map_err(|_| {
                AppError::new(
                    "meeting_signaling_url",
                    "O controlador da reunião não forneceu um endpoint de admissão válido.",
                )
            })?;
            let path = controller.path().trim_end_matches('/');
            if path.is_empty() {
                return Err(AppError::new(
                    "meeting_signaling_url",
                    "O controlador da reunião não forneceu um endpoint de admissão válido.",
                ));
            }
            controller.set_path(&format!("{path}/admit"));
            controller.to_string()
        };
        let body = json!({
            "participants": {
                "from": self.participant.wire(),
                "to": [{"id": participant_id}],
            },
            "links": {
                "admitFailure": self.callbacks.conversation("admitParticipantFailure"),
                "admitSuccess": self.callbacks.conversation("admitParticipantSuccess"),
            },
            "debugContent": {"causeId": uuid::Uuid::new_v4().to_string()},
        });
        Ok((url, body))
    }

    pub(super) fn admit_all_requests(&self) -> Result<Vec<(String, Value)>, AppError> {
        if !self.current_user_is_meeting_organizer() {
            return Err(AppError::new(
                "meeting_organizer_required",
                "Somente o organizador pode admitir participantes.",
            ));
        }
        let participants = self
            .roster
            .get("participants")
            .or_else(|| self.roster.pointer("/roster/participants"))
            .and_then(Value::as_object)
            .ok_or_else(|| {
                AppError::new(
                    "meeting_roster_unavailable",
                    "A lista atual de participantes não está disponível.",
                )
            })?;
        let waiting_ids = participants
            .iter()
            .filter(|(id, row)| {
                !self.is_current_roster_participant(id, row)
                    && meeting_protocol::participant_admission_state(row) == Some(true)
            })
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        if waiting_ids.len() > 256 {
            return Err(AppError::new(
                "meeting_admission_targets_unavailable",
                "A lista de participantes aguardando é grande demais para esta operação.",
            ));
        }
        waiting_ids
            .iter()
            .map(|id| self.admit_participant_request(id))
            .collect()
    }

    pub(super) fn deny_lobby_participant_request(
        &self,
        participant_id: &str,
    ) -> Result<(String, Value), AppError> {
        if !self.current_user_is_meeting_organizer() {
            return Err(AppError::new(
                "meeting_organizer_required",
                "Somente o organizador pode remover pessoas do lobby.",
            ));
        }
        let participant_id = participant_id.trim();
        if participant_id.is_empty()
            || participant_id.len() > 512
            || participant_id.chars().any(char::is_control)
            || participant_id.eq_ignore_ascii_case(&self.participant.mri)
        {
            return Err(AppError::new(
                "meeting_denial_target",
                "O participante selecionado não pode ser removido do lobby.",
            ));
        }
        let roster_participant = self
            .roster
            .get("participants")
            .or_else(|| self.roster.pointer("/roster/participants"))
            .and_then(Value::as_object)
            .and_then(|participants| participants.get(participant_id))
            .ok_or_else(|| {
                AppError::new(
                    "meeting_denial_target",
                    "O participante não está mais aguardando no lobby.",
                )
            })?;
        if meeting_protocol::participant_admission_state(roster_participant) != Some(true) {
            return Err(AppError::new(
                "meeting_denial_target",
                "O participante não está mais aguardando no lobby.",
            ));
        }

        let details = roster_participant
            .get("details")
            .or_else(|| roster_participant.get("user"))
            .unwrap_or(roster_participant);
        let display_name = details
            .get("displayName")
            .or_else(|| details.get("name"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        let url = self
            .conversation
            .link("removeParticipant")
            .map_err(protocol_error)?
            .to_owned();
        let body = meeting_protocol::deny_lobby_participant_body(
            &self.participant,
            participant_id,
            display_name,
            &self.callbacks,
        );
        Ok((url, body))
    }

    pub(super) fn current_user_is_meeting_organizer(&self) -> bool {
        let Some(roster_participants) = self
            .roster
            .get("participants")
            .or_else(|| self.roster.pointer("/roster/participants"))
            .and_then(Value::as_object)
        else {
            return false;
        };

        let own_identity = normalized_call_identity(&self.participant.mri);
        let organizer_id_matches = self
            .target
            .organizer_id
            .as_deref()
            .is_some_and(|organizer_id| normalized_call_identity(organizer_id) == own_identity);
        let own_row = roster_participants
            .iter()
            .find_map(|(id, row)| self.is_current_roster_participant(id, row).then_some(row));
        let organizer_flag = own_row.is_some_and(|row| {
            let details = row
                .get("details")
                .or_else(|| row.get("user"))
                .unwrap_or(row);
            row.get("isOrganizer")
                .or_else(|| details.get("isOrganizer"))
                .and_then(Value::as_bool)
                == Some(true)
                || ["role", "participantRole"]
                    .into_iter()
                    .filter_map(|key| details.get(key).or_else(|| row.get(key)))
                    .filter_map(Value::as_str)
                    .any(|role| role.eq_ignore_ascii_case("organizer"))
        });
        organizer_id_matches || organizer_flag
    }

    pub(super) fn is_current_roster_participant(&self, id: &str, row: &Value) -> bool {
        let own_identity = normalized_call_identity(&self.participant.mri);
        let details = row
            .get("details")
            .or_else(|| row.get("user"))
            .unwrap_or(row);
        [
            Some(id),
            row.get("id").and_then(Value::as_str),
            details.get("id").and_then(Value::as_str),
            details.get("userId").and_then(Value::as_str),
        ]
        .into_iter()
        .flatten()
        .any(|candidate| normalized_call_identity(candidate) == own_identity)
            || row
                .get("participantId")
                .and_then(Value::as_str)
                .is_some_and(|value| value == self.participant.participant_id)
    }

    pub(super) fn mute_participants_request(
        &self,
        requested_ids: Option<&[String]>,
    ) -> Result<(String, Value), AppError> {
        let roster_participants = self
            .roster
            .get("participants")
            .or_else(|| self.roster.pointer("/roster/participants"))
            .and_then(Value::as_object)
            .ok_or_else(|| {
                AppError::new(
                    "meeting_roster_unavailable",
                    "A lista atual de participantes não está disponível.",
                )
            })?;
        if !self.current_user_is_meeting_organizer() {
            return Err(AppError::new(
                "meeting_organizer_required",
                "Somente o organizador pode silenciar participantes.",
            ));
        }
        let target_ids = if let Some(requested_ids) = requested_ids {
            requested_ids.to_vec()
        } else {
            roster_participants
                .iter()
                .filter(|(id, row)| !self.is_current_roster_participant(id, row))
                .filter(|(id, _)| !id.starts_with("28:"))
                .filter(|(_, row)| meeting_protocol::participant_admission_state(row) != Some(true))
                .map(|(id, _)| id.clone())
                .collect()
        };
        let mut participant_ids = Vec::with_capacity(target_ids.len());
        for id in target_ids {
            let id = id.trim();
            if id.is_empty() || id.len() > 512 || id.chars().any(char::is_control) {
                return Err(AppError::new(
                    "meeting_mute_target",
                    "O participante selecionado não pode ser silenciado.",
                ));
            }
            let row = roster_participants.get(id).ok_or_else(|| {
                AppError::new(
                    "meeting_mute_target",
                    "O participante não está mais nesta reunião.",
                )
            })?;
            if self.is_current_roster_participant(id, row) {
                return Err(AppError::new(
                    "meeting_mute_target",
                    "O participante selecionado não pode ser silenciado.",
                ));
            }
            if meeting_protocol::participant_admission_state(row) == Some(true)
                || id.starts_with("28:")
            {
                continue;
            }
            if !participant_ids.iter().any(|candidate| candidate == id) {
                participant_ids.push(id.to_owned());
            }
        }
        if participant_ids.is_empty() || participant_ids.len() > 256 {
            return Err(AppError::new(
                "meeting_mute_targets_unavailable",
                "Não há participantes ativos disponíveis para silenciar.",
            ));
        }

        let url = self
            .conversation
            .link("mute")
            .map_err(protocol_error)?
            .to_owned();
        let body = meeting_protocol::mute_participants_body(&self.participant, &participant_ids);
        Ok((url, body))
    }

    pub(super) fn lower_all_hands_request(&mut self) -> Result<(String, Value), AppError> {
        if !self.current_user_is_meeting_organizer() {
            return Err(AppError::new(
                "meeting_organizer_required",
                "Somente o organizador pode abaixar todas as mãos.",
            ));
        }
        self.published_state_sequence = self.published_state_sequence.wrapping_add(1).max(1);
        let url = self
            .conversation
            .link("removeState")
            .map_err(protocol_error)?
            .to_owned();
        let body = meeting_protocol::remove_all_raised_hands_body(
            &self.participant,
            self.published_state_sequence,
        );
        Ok((url, body))
    }

    pub(super) fn lower_participant_hand_request(
        &mut self,
        participant_id: &str,
    ) -> Result<Option<(String, Value)>, AppError> {
        if !self.current_user_is_meeting_organizer() {
            return Err(AppError::new(
                "meeting_organizer_required",
                "Somente o organizador pode abaixar a mão de outra pessoa.",
            ));
        }
        let row = self.active_roster_participant(participant_id)?;
        let state_ids = row
            .get("publishedStates")
            .or_else(|| row.get("states"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|state| state.get("stateType").and_then(Value::as_str) == Some("raiseHands"))
            .filter_map(|state| state.get("stateId").and_then(Value::as_str))
            .map(str::to_owned)
            .take(32)
            .collect::<Vec<_>>();
        if state_ids.is_empty() {
            return Ok(None);
        }
        self.published_state_sequence = self.published_state_sequence.wrapping_add(1).max(1);
        let url = self
            .conversation
            .link("removeState")
            .map_err(protocol_error)?
            .to_owned();
        let body = meeting_protocol::remove_states_body(
            &self.participant,
            self.published_state_sequence,
            &state_ids,
        );
        Ok(Some((url, body)))
    }

    pub(super) fn set_participant_restriction_request(
        &mut self,
        participant_id: &str,
        media: crate::domain::meeting::MeetingParticipantMedia,
        restricted: bool,
    ) -> Result<Option<(String, Value)>, AppError> {
        if !self.current_user_is_meeting_organizer() {
            return Err(AppError::new(
                "meeting_organizer_required",
                "Somente o organizador pode alterar as permissões dos participantes.",
            ));
        }
        let row = self.active_roster_participant(participant_id)?;
        let state_type = media.restriction_state_type();
        let state_ids = row
            .get("publishedStates")
            .or_else(|| row.get("states"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|state| state.get("stateType").and_then(Value::as_str) == Some(state_type))
            .filter_map(|state| state.get("stateId").and_then(Value::as_str))
            .map(str::to_owned)
            .take(32)
            .collect::<Vec<_>>();
        if restricted && !state_ids.is_empty() || !restricted && state_ids.is_empty() {
            return Ok(None);
        }
        self.published_state_sequence = self.published_state_sequence.wrapping_add(1).max(1);
        let (link, body) = if restricted {
            (
                "publishState",
                meeting_protocol::attendee_state_body(
                    &self.participant,
                    state_type,
                    self.published_state_sequence,
                    participant_id.trim(),
                ),
            )
        } else {
            (
                "removeState",
                meeting_protocol::remove_states_body(
                    &self.participant,
                    self.published_state_sequence,
                    &state_ids,
                ),
            )
        };
        let url = self
            .conversation
            .link(link)
            .map_err(protocol_error)?
            .to_owned();
        Ok(Some((url, body)))
    }

    pub(super) fn active_roster_participant<'a>(
        &'a self,
        participant_id: &str,
    ) -> Result<&'a Value, AppError> {
        let participant_id = participant_id.trim();
        if participant_id.is_empty()
            || participant_id.len() > 512
            || participant_id.chars().any(char::is_control)
            || participant_id.starts_with("28:")
        {
            return Err(AppError::new(
                "meeting_participant_target",
                "O participante selecionado não pode receber esse controle.",
            ));
        }
        let participants = self
            .roster
            .get("participants")
            .or_else(|| self.roster.pointer("/roster/participants"))
            .and_then(Value::as_object)
            .ok_or_else(|| {
                AppError::new(
                    "meeting_roster_unavailable",
                    "A lista atual de participantes não está disponível.",
                )
            })?;
        let row = participants.get(participant_id).ok_or_else(|| {
            AppError::new(
                "meeting_participant_target",
                "O participante não está mais nesta reunião.",
            )
        })?;
        if self.is_current_roster_participant(participant_id, row)
            || meeting_protocol::participant_admission_state(row) == Some(true)
        {
            return Err(AppError::new(
                "meeting_participant_target",
                "Esse controle exige um participante ativo diferente de você.",
            ));
        }
        Ok(row)
    }

    pub(super) fn remove_participant_request(
        &self,
        participant_id: &str,
    ) -> Result<(String, Value), AppError> {
        if !self.current_user_is_meeting_organizer() {
            return Err(AppError::new(
                "meeting_organizer_required",
                "Somente o organizador pode remover participantes.",
            ));
        }
        let row = self.active_roster_participant(participant_id)?;
        let details = row
            .get("details")
            .or_else(|| row.get("user"))
            .unwrap_or(row);
        let display_name = details
            .get("displayName")
            .or_else(|| details.get("name"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        let url = self
            .conversation
            .link("removeParticipant")
            .map_err(protocol_error)?
            .to_owned();
        let body = meeting_protocol::remove_participant_body(
            &self.participant,
            participant_id,
            display_name,
            &self.callbacks,
        );
        Ok((url, body))
    }

    pub(super) fn spotlight_participant_request(
        &mut self,
        participant_id: &str,
        enabled: bool,
    ) -> Result<Option<(String, Value)>, AppError> {
        if !self.current_user_is_meeting_organizer() {
            return Err(AppError::new(
                "meeting_organizer_required",
                "Somente o organizador pode destacar participantes.",
            ));
        }
        let participant_id = participant_id.trim();
        let row = self.active_roster_participant(participant_id)?;
        let state_ids = row
            .get("publishedStates")
            .or_else(|| row.get("states"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|state| state.get("stateType").and_then(Value::as_str) == Some("spotlight"))
            .filter_map(|state| state.get("stateId").and_then(Value::as_str))
            .map(str::to_owned)
            .take(32)
            .collect::<Vec<_>>();
        if !enabled && state_ids.is_empty() {
            return Ok(None);
        }
        self.published_state_sequence = self.published_state_sequence.wrapping_add(1).max(1);
        let (link, body) = if enabled {
            (
                "publishState",
                meeting_protocol::spotlight_participant_body(
                    &self.participant,
                    participant_id,
                    self.published_state_sequence,
                ),
            )
        } else {
            (
                "removeState",
                meeting_protocol::remove_spotlight_body(
                    &self.participant,
                    self.published_state_sequence,
                    &state_ids,
                ),
            )
        };
        let url = self
            .conversation
            .link(link)
            .map_err(protocol_error)?
            .to_owned();
        Ok(Some((url, body)))
    }

    pub(super) fn set_participant_role_request(
        &self,
        participant_id: &str,
        role: crate::domain::meeting::MeetingParticipantRole,
    ) -> Result<(String, Value), AppError> {
        if !self.current_user_is_meeting_organizer() {
            return Err(AppError::new(
                "meeting_organizer_required",
                "Somente o organizador pode alterar os papéis da reunião.",
            ));
        }
        let participant_id = participant_id.trim();
        self.active_roster_participant(participant_id)?;
        let body = meeting_protocol::participant_role_body(&self.participant, participant_id, role)
            .map_err(protocol_error)?;
        let url = self
            .conversation
            .link("updateParticipantRole")
            .map_err(protocol_error)?
            .to_owned();
        Ok((url, body))
    }

    pub(super) fn set_meeting_lock_request(
        &mut self,
        locked: bool,
    ) -> Result<(String, Value), AppError> {
        if !self.current_user_is_meeting_organizer() {
            return Err(AppError::new(
                "meeting_organizer_required",
                "Somente o organizador pode bloquear ou desbloquear a reunião.",
            ));
        }
        self.published_state_sequence = self.published_state_sequence.wrapping_add(1).max(1);
        let url = self
            .conversation
            .link("updateMeetingSettings")
            .map_err(protocol_error)?
            .to_owned();
        let body = meeting_protocol::meeting_lock_body(
            &self.participant,
            locked,
            self.published_state_sequence,
        );
        Ok((url, body))
    }
}
