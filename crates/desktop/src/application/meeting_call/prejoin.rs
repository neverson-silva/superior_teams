//! Prejoin roster loading and normalization.
use super::*;

/// Reads a meeting's current roster for the prejoin window without creating a
/// media call or admitting this device. The roster subscription is closed as
/// soon as the snapshot has been read.
pub async fn load_prejoin_roster_with_hub(
    auth: AuthService,
    authz_cache: crate::infrastructure::remote::teams::AuthzRegionCache,
    realtime_hub: Option<crate::infrastructure::remote::teams_realtime::RealtimeHubHandle>,
    cached_identity: Option<GraphIdentity>,
    generation: u64,
    operation: &str,
    join_url: &str,
) -> Result<(Vec<String>, u32), AppError> {
    let target = resolve_target(None, join_url)?;
    let call_id = uuid::Uuid::new_v4().to_string();
    let route_prefix = format!("callAgent/{call_id}/");
    let realtime_fut = trace_meeting_phase(
        generation,
        operation,
        "prejoin_realtime_connect",
        MeetingRealtime::open_multiplexed_or_dedicated(
            auth.clone(),
            authz_cache,
            realtime_hub,
            route_prefix,
        ),
    );
    let identity_fut = async {
        if let Some(identity) = cached_identity {
            crate::startup_trace::meeting_event(
                "meeting_phase",
                generation,
                operation,
                "phase=prejoin_identity_lookup elapsed_us=0 outcome=ok source=cache",
            );
            return Ok(identity);
        }
        let graph_client = reqwest::Client::builder()
            .timeout(Duration::from_secs(25))
            .build()
            .map_err(|error| AppError::new("meeting_http", error.to_string()))?;
        trace_meeting_phase(
            generation,
            operation,
            "prejoin_identity_lookup",
            load_identity(&auth, &graph_client),
        )
        .await
    };
    let (mut realtime, identity) = tokio::try_join!(realtime_fut, identity_fut)?;
    let participant = MeetingParticipant {
        mri: format!("8:orgid:{}", identity.id),
        display_name: identity.display_name,
        endpoint_id: realtime.endpoint_id.clone(),
        participant_id: uuid::Uuid::new_v4().to_string(),
        language_id: "en-gb".into(),
    };
    let callbacks = CallbackLinks::new(&realtime.surl, &call_id);
    let client = TeamsSignalingClient::with_trace(auth.clone(), generation, operation.to_owned());

    let response = if target.thread_id.is_some() {
        trace_meeting_phase(
            generation,
            operation,
            "prejoin_subscribe_conversation",
            client.post_json(
                EP_CONV,
                meeting_protocol::subscribe_body(&participant, &callbacks, &target),
            ),
        )
        .await
    } else if let Some(meeting_data) = target.meeting_data.as_ref() {
        trace_meeting_phase(
            generation,
            operation,
            "prejoin_resolve_meeting",
            client.post_json(
                EP_CONV,
                meeting_protocol::resolve_body(&participant, &callbacks, meeting_data),
            ),
        )
        .await
    } else {
        Err(AppError::new(
            "meeting_target",
            "O link não identifica um convite de reunião Teams válido.",
        ))
    };

    let result = async {
        let response = response?;
        let conversation =
            meeting_protocol::conversation_from(&response).map_err(protocol_error)?;
        let mut roster = conversation
            .roster
            .clone()
            .unwrap_or_else(|| json!({"participants": {}}));
        let mut roster_has_update = conversation.roster.is_some();
        let mut participant_tombstones = HashMap::new();
        let roster_is_full = meeting_protocol::parse_roster_update(&roster)
            .is_some_and(|roster| roster.kind == "full");
        if !roster_is_full {
            // A Delta names only the people changed by that update. Accumulate
            // it over the response/base roster, and prefer an authoritative
            // Full snapshot if Teams sends one during this existing short
            // prejoin window.
            let _ = timeout(Duration::from_secs(1), async {
                loop {
                    let callback = realtime.callbacks.recv().await?;
                    if callback_kind(&callback.path) != Some(("conversation", "rosterUpdate")) {
                        continue;
                    }
                    let is_full = meeting_protocol::parse_roster_update(&callback.body)
                        .is_some_and(|roster| roster.kind == "full");
                    if let Some(summary) = merge_roster_value(
                        &mut roster,
                        &callback.body,
                        &participant.mri,
                        &mut participant_tombstones,
                    ) {
                        roster_has_update |= summary.outcome != "stale_sequence";
                        if is_full && summary.outcome != "stale_sequence" {
                            return Some(());
                        }
                    }
                }
            })
            .await;
        }
        if let Ok(leave_url) = conversation.link("leave") {
            let leave_body = json!({
                "participants": {"from": participant.wire()},
                "conversationTransactionEnd": {
                    "reason": "noError",
                    "code": 0,
                    "phrase": "ConversationEndNoModalityConnected",
                },
                "callTransactionEnd": {
                    "code": 0,
                    "subCode": 0,
                    "phrase": "CallEndReasonLocalUserInitiated",
                    "resultCategories": ["Success"],
                },
            });
            let _ = timeout(END_CALL_TIMEOUT, client.post_json(leave_url, leave_body)).await;
        }
        if !roster_has_update {
            return Err(AppError::new(
                "meeting_roster_unavailable",
                "O Teams não retornou a lista de participantes da reunião.",
            ));
        }
        prejoin_roster_snapshot(&roster, &identity.id, &participant.mri)
    }
    .await;

    realtime.close().await;
    result
}

fn prejoin_roster_snapshot(
    roster: &Value,
    user_id: &str,
    participant_mri: &str,
) -> Result<(Vec<String>, u32), AppError> {
    let parsed = meeting_protocol::parse_roster_update(roster).ok_or_else(|| {
        AppError::new(
            "meeting_roster_unavailable",
            "O Teams não retornou a lista de participantes da reunião.",
        )
    })?;
    let user_id = user_id.trim().to_ascii_lowercase();
    let participant_mri = participant_mri.trim().to_ascii_lowercase();
    let mut count = 0u32;
    let mut names = Vec::new();
    for (participant_id, row) in parsed.participants {
        if meeting_protocol::participant_has_left(row)
            || meeting_protocol::participant_admission_state(row) == Some(true)
        {
            continue;
        }
        let details = row
            .get("details")
            .or_else(|| row.get("user"))
            .unwrap_or(row);
        let identities = [
            Some(participant_id.as_str()),
            row.get("id").and_then(Value::as_str),
            details.get("id").and_then(Value::as_str),
            details.get("userId").and_then(Value::as_str),
        ];
        if identities.into_iter().flatten().any(|candidate| {
            let candidate = candidate.trim().to_ascii_lowercase();
            candidate == user_id || candidate == participant_mri
        }) {
            continue;
        }
        count = count.saturating_add(1);
        if let Some(name) = ["displayName", "name"]
            .into_iter()
            .find_map(|key| details.get(key).and_then(Value::as_str))
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            names.push(name.to_owned());
        }
    }
    names.sort_by_key(|name| name.to_lowercase());
    Ok((names, count))
}
