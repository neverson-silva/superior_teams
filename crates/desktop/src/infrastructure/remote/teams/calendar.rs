use super::*;
use crate::domain::calendar::{CalendarSchedule, CalendarScheduleConflict, CalendarWorkingHours};
use crate::startup_trace::TraceHttpRequest as _;
use futures_util::StreamExt;
use serde_json::json;

pub(super) fn has_missing_recurring_titles(events: &[CalendarEvent]) -> bool {
    events.iter().any(|event| {
        crate::domain::calendar::calendar_event_title_needs_fallback(&event.title)
            && (event.is_recurring || event.series_master_id.is_some())
            && !matches!(
                event.sensitivity.to_ascii_lowercase().as_str(),
                "private" | "confidential"
            )
    })
}

pub(super) fn merge_missing_calendar_titles(
    targets: &mut [CalendarEvent],
    sources: &[CalendarEvent],
) -> usize {
    let visible_title = |event: &&CalendarEvent| {
        !crate::domain::calendar::calendar_event_title_needs_fallback(&event.title)
            && !matches!(
                event.sensitivity.to_ascii_lowercase().as_str(),
                "private" | "confidential"
            )
    };
    let by_id = sources
        .iter()
        .filter(visible_title)
        .map(|event| (event.id.as_str(), event.title.as_str()))
        .collect::<HashMap<_, _>>();
    let by_series_instance = sources
        .iter()
        .filter(visible_title)
        .filter_map(|event| {
            Some((
                (
                    event.series_master_id.as_deref()?,
                    event.starts_at.as_str(),
                    event.ends_at.as_str(),
                ),
                event.title.as_str(),
            ))
        })
        .collect::<HashMap<_, _>>();

    let mut repaired = 0;
    for event in targets.iter_mut().filter(|event| {
        crate::domain::calendar::calendar_event_title_needs_fallback(&event.title)
            && !matches!(
                event.sensitivity.to_ascii_lowercase().as_str(),
                "private" | "confidential"
            )
    }) {
        let title = by_id.get(event.id.as_str()).copied().or_else(|| {
            let key = (
                event.series_master_id.as_deref()?,
                event.starts_at.as_str(),
                event.ends_at.as_str(),
            );
            by_series_instance.get(&key).copied()
        });
        if let Some(title) = title {
            event.title = title.to_owned();
            repaired += 1;
        }
    }
    repaired
}

impl StartupData {
    /// Loads the bounded calendar range from the Teams calendar service first,
    /// then uses the same Microsoft Graph calendarView fallback as Tauri.
    pub async fn calendar_range(
        &self,
        starts_at: &str,
        ends_at: &str,
    ) -> Result<CalendarRange, AppError> {
        let start = chrono::DateTime::parse_from_rfc3339(starts_at)
            .map_err(|_| AppError::new("calendar_range", "O início do período é inválido."))?;
        let end = chrono::DateTime::parse_from_rfc3339(ends_at)
            .map_err(|_| AppError::new("calendar_range", "O fim do período é inválido."))?;
        if start >= end || end - start > chrono::Duration::days(43) {
            return Err(AppError::new(
                "calendar_range",
                "O intervalo do calendário é inválido ou ultrapassa 43 dias.",
            ));
        }
        match tokio::time::timeout(
            std::time::Duration::from_secs(65),
            self.teams_calendar_range(start.with_timezone(&Utc), end.with_timezone(&Utc)),
        )
        .await
        {
            Ok(Ok(mut range)) => {
                if has_missing_recurring_titles(&range.events)
                    && let Ok(Ok(graph_range)) = tokio::time::timeout(
                        std::time::Duration::from_secs(65),
                        self.graph_calendar_range(starts_at, ends_at),
                    )
                    .await
                {
                    merge_missing_calendar_titles(&mut range.events, &graph_range.events);
                }
                return Ok(range);
            }
            Ok(Err(error))
                if matches!(
                    error.code.as_str(),
                    "teams_scope_unavailable"
                        | "graph_error"
                        | "graph_forbidden"
                        | "graph_scope_unavailable"
                ) => {}
            Ok(Err(error)) => return Err(error),
            Err(_) => {}
        }

        match tokio::time::timeout(
            std::time::Duration::from_secs(65),
            self.graph_calendar_range(starts_at, ends_at),
        )
        .await
        {
            Ok(result) => result,
            Err(_) => Err(AppError::new(
                "calendar_timeout",
                "Nem o calendário do Teams nem o Microsoft Graph responderam a tempo. Verifique a rede e tente novamente.",
            )),
        }
    }

    pub(super) async fn teams_calendar_range(
        &self,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Result<CalendarRange, AppError> {
        let token = self
            .auth
            .access_token(TEAMS_SPACES_RESOURCE, TEAMS_SPACES_SCOPE)
            .await
            .map_err(|error| {
                // Tauri's session adapter reports a missing calendar grant as
                // graph_scope_unavailable, which is one of the explicit
                // reasons to try Graph. The Qt refresh flow exposes the AAD
                // consent code instead, so translate only that known case.
                if error.code == "auth_token_refresh_rejected"
                    && error.message.contains("AADSTS65001")
                {
                    AppError::new(
                        "graph_scope_unavailable",
                        "A conta ainda não autorizou o serviço de calendário do Teams; tentando o Microsoft Graph.",
                    )
                } else {
                    auth_app_error(error)
                }
            })?;
        let mut url =
            Url::parse(&format!("{TEAMS_MT_ROOT}/me/calendars/calendarView")).map_err(|_| {
                AppError::new(
                    "teams_calendar_url",
                    "O endereço do calendário do Teams é inválido.",
                )
            })?;
        url.query_pairs_mut()
            .append_pair("startDate", &start.format("%Y-%m-%dT%H:%M:%SZ").to_string())
            .append_pair("endDate", &end.format("%Y-%m-%dT%H:%M:%SZ").to_string());
        let response = self
            .http
            .get(url)
            .timeout(std::time::Duration::from_secs(65))
            .bearer_auth(token)
            .header("Accept", "application/json")
            .send_traced()
            .await
            .map_err(|_| {
                AppError::new(
                    "microsoft_unavailable",
                    "Não foi possível conectar aos serviços Microsoft.",
                )
            })?;
        let status = response.status();
        if status.as_u16() == 401 {
            self.auth.note_unrecovered_auth_status(status);
            return Err(AppError::new(
                "auth_required",
                "A sessão Microsoft expirou. Entre novamente para continuar.",
            ));
        }
        if status.as_u16() == 429 {
            return Err(AppError::new(
                "microsoft_throttled",
                "A Microsoft limitou as solicitações. Tente novamente em instantes.",
            ));
        }
        if status.as_u16() == 403 {
            return Err(AppError::new(
                "graph_forbidden",
                "O serviço de calendário do Teams não permitiu esta consulta; tentando a fonte Graph.",
            ));
        }
        if !status.is_success() {
            return Err(AppError::new(
                "graph_error",
                format!(
                    "O serviço de calendário do Teams respondeu HTTP {}.",
                    status.as_u16()
                ),
            ));
        }
        let body = response.json::<Value>().await.map_err(|_| {
            AppError::new(
                "teams_calendar_response",
                "A resposta do calendário do Teams não pôde ser lida.",
            )
        })?;
        let entries = body.get("value").unwrap_or(&body);
        let mut events = entries
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(teams_calendar_event)
            .collect::<Vec<_>>();
        events.sort_by(|a, b| a.starts_at.cmp(&b.starts_at).then(a.id.cmp(&b.id)));
        Ok(CalendarRange {
            events,
            truncated: false,
        })
    }

    pub(super) async fn graph_calendar_range(
        &self,
        starts_at: &str,
        ends_at: &str,
    ) -> Result<CalendarRange, AppError> {
        let mut url = Url::parse(&format!("{GRAPH_ROOT}/me/calendarView"))
            .map_err(|_| AppError::new("graph_url", "O endereço do calendário é inválido."))?;
        url.query_pairs_mut()
            .append_pair("startDateTime", starts_at)
            .append_pair("endDateTime", ends_at)
            .append_pair("$top", "100")
            .append_pair("$select", "id,seriesMasterId,type,subject,start,end,isAllDay,isCancelled,isOrganizer,isOnlineMeeting,showAs,sensitivity,categories,location,onlineMeeting,onlineMeetingUrl,isReminderOn,reminderMinutesBeforeStart,responseStatus,organizer,recurrence,bodyPreview");
        let mut next = Some(url.to_string());
        let mut events = Vec::new();
        let mut truncated = false;
        for _ in 0..10 {
            let Some(path) = next.take() else { break };
            validate_graph_cursor(&path, "/me/calendarView")?;
            let page: ODataPage<Value> = self
                .get_json_with_timeout(
                    &path,
                    "Calendars.ReadBasic",
                    std::time::Duration::from_secs(65),
                )
                .await?;
            let remaining = 2000usize.saturating_sub(events.len());
            truncated |= page.value.len() > remaining;
            events.extend(
                page.value
                    .into_iter()
                    .take(remaining)
                    .filter_map(graph_calendar_event),
            );
            next = page.next_link;
            if events.len() >= 2000 {
                break;
            }
        }
        events.sort_by(|a, b| a.starts_at.cmp(&b.starts_at).then(a.id.cmp(&b.id)));
        self.recover_missing_recurring_titles(&mut events).await;
        Ok(CalendarRange {
            events,
            truncated: truncated || next.is_some(),
        })
    }

    async fn recover_missing_recurring_titles(&self, events: &mut [CalendarEvent]) {
        if !has_missing_recurring_titles(events) {
            return;
        }
        let series_ids = events
            .iter()
            .filter(|event| {
                crate::domain::calendar::calendar_event_title_needs_fallback(&event.title)
                    && !matches!(
                        event.sensitivity.to_ascii_lowercase().as_str(),
                        "private" | "confidential"
                    )
            })
            .filter_map(|event| event.series_master_id.clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .take(16)
            .collect::<Vec<_>>();
        let resolved = futures_util::stream::iter(series_ids)
            .map(|series_id| {
                let startup_data = self.clone();
                async move {
                    let path = format!(
                        "/me/events/{}?$select=subject,sensitivity",
                        super::catalog_mapping::urlencoding_segment(&series_id)
                    );
                    let master: Value = startup_data
                        .get_json_with_timeout(
                            &path,
                            "Calendars.ReadBasic",
                            std::time::Duration::from_secs(8),
                        )
                        .await
                        .ok()?;
                    if matches!(
                        master
                            .get("sensitivity")
                            .and_then(Value::as_str)
                            .unwrap_or("normal")
                            .to_ascii_lowercase()
                            .as_str(),
                        "private" | "confidential"
                    ) {
                        return None;
                    }
                    let title = master
                        .get("subject")
                        .and_then(Value::as_str)
                        .filter(|title| {
                            !crate::domain::calendar::calendar_event_title_needs_fallback(title)
                        })?;
                    Some((series_id, title.to_owned()))
                }
            })
            .buffer_unordered(4)
            .collect::<Vec<_>>()
            .await;
        let titles = resolved.into_iter().flatten().collect::<HashMap<_, _>>();
        for event in events.iter_mut().filter(|event| {
            crate::domain::calendar::calendar_event_title_needs_fallback(&event.title)
                && !matches!(
                    event.sensitivity.to_ascii_lowercase().as_str(),
                    "private" | "confidential"
                )
        }) {
            if let Some(title) = event
                .series_master_id
                .as_ref()
                .and_then(|series_id| titles.get(series_id))
            {
                event.title = title.clone();
            }
        }
    }

    /// Applies a real Outlook calendar mutation. The action allowlist keeps
    /// this method scoped to calendar operations rather than exposing Graph.

    /// Applies a real Outlook calendar mutation. The action allowlist keeps
    /// this method scoped to calendar operations rather than exposing Graph.
    pub async fn mutate_calendar(
        &self,
        action: &str,
        event_id: &str,
        mut payload: Value,
    ) -> Result<(), AppError> {
        let id = event_id.trim();
        if action != "create"
            && (id.is_empty() || id.len() > 2048 || id.chars().any(char::is_control))
        {
            return Err(AppError::new(
                "calendar_event_id",
                "O identificador do evento é inválido.",
            ));
        }
        if matches!(action, "create" | "edit")
            && payload.get("isAllDay").and_then(Value::as_bool) != Some(true)
        {
            let zone = self
                .calendar_time_zone()
                .await
                .ok()
                .and_then(|name| crate::calendar_timezone::normalize_windows_time_zone(&name))
                .unwrap_or_else(crate::calendar_timezone::device_time_zone);
            for key in ["start", "end"] {
                if let Some(item) = payload.get_mut(key).and_then(Value::as_object_mut) {
                    if let Some(raw) = item
                        .get("dateTime")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                    {
                        let instant = crate::calendar_timezone::parse_account_time(&raw, zone)
                            .ok_or_else(|| {
                                AppError::new("calendar_range", "O horário do evento é inválido.")
                            })?;
                        item.insert(
                            "dateTime".into(),
                            json!(instant.format("%Y-%m-%dT%H:%M:%S").to_string()),
                        );
                        item.insert("timeZone".into(), json!("UTC"));
                    }
                }
            }
        }
        if matches!(action, "create" | "edit") {
            let subject = payload
                .get("subject")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty() && value.chars().count() <= 250)
                .ok_or_else(|| {
                    AppError::new("meeting_title", "Informe um título de até 250 caracteres.")
                })?;
            payload["subject"] = json!(subject);
            if let Some(reminder) = payload
                .get("reminderMinutesBeforeStart")
                .and_then(Value::as_i64)
            {
                if reminder < 0 || reminder > i32::MAX as i64 {
                    return Err(AppError::new(
                        "calendar_reminder",
                        "O lembrete precisa ser zero ou um número positivo de minutos.",
                    ));
                }
            }
            if action == "create" {
                let transaction_id = payload
                    .get("transactionId")
                    .and_then(Value::as_str)
                    .and_then(|value| uuid::Uuid::parse_str(value).ok())
                    .ok_or_else(|| {
                        AppError::new(
                            "meeting_request",
                            "O identificador da reunião é inválido. Abra o formulário novamente.",
                        )
                    })?;
                payload["transactionId"] = json!(transaction_id.to_string());
                let attendees = payload
                    .get("attendees")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                if attendees.len() > 100
                    || attendees.iter().any(|attendee| {
                        let address = attendee
                            .pointer("/emailAddress/address")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .unwrap_or("");
                        address.len() > 254
                            || address.chars().any(|ch| {
                                ch.is_whitespace() || ch.is_control() || matches!(ch, '<' | '>')
                            })
                            || !address.split_once('@').is_some_and(|(name, host)| {
                                !name.is_empty() && !host.is_empty() && !host.contains('@')
                            })
                    })
                {
                    return Err(AppError::new(
                        "meeting_attendees",
                        "Confira os e-mails dos convidados (até 100).",
                    ));
                }
            }
        }
        let (method, path, body) = match action {
            "create" => (
                reqwest::Method::POST,
                "/me/events".to_owned(),
                Some(payload),
            ),
            "edit" | "personal" => (
                reqwest::Method::PATCH,
                format!("/me/events/{}", urlencoding_segment(id)),
                Some(payload),
            ),
            "delete" => (
                reqwest::Method::DELETE,
                format!("/me/events/{}", urlencoding_segment(id)),
                None,
            ),
            "cancel" => {
                let comment = payload.get("comment").and_then(Value::as_str).unwrap_or("");
                if comment.chars().count() > 2000 || comment.chars().any(char::is_control) {
                    return Err(AppError::new(
                        "calendar_cancel_comment",
                        "A mensagem de cancelamento deve ter até 2.000 caracteres.",
                    ));
                }
                (
                    reqwest::Method::POST,
                    format!("/me/events/{}/cancel", urlencoding_segment(id)),
                    Some(json!({"comment": comment})),
                )
            }
            "forward" => {
                let recipients = payload
                    .get("recipients")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let recipients = recipients
                    .into_iter()
                    .filter_map(|value| value.as_str().map(str::trim).map(str::to_owned))
                    .filter(|value| !value.is_empty())
                    .collect::<Vec<_>>();
                let comment = payload.get("comment").and_then(Value::as_str).unwrap_or("");
                if recipients.is_empty()
                    || recipients.len() > 100
                    || recipients.iter().any(|address| {
                        address.len() > 254
                            || !address.split_once('@').is_some_and(|(name, host)| {
                                !name.is_empty() && !host.is_empty() && !host.contains('@')
                            })
                    })
                    || comment.chars().count() > 2000
                    || comment.chars().any(char::is_control)
                {
                    return Err(AppError::new(
                        "calendar_forward",
                        "Confira os destinatários e a mensagem do encaminhamento.",
                    ));
                }
                let body = json!({"comment": comment, "toRecipients": recipients.into_iter().map(|address| json!({"emailAddress":{"address":address}})).collect::<Vec<_>>()});
                (
                    reqwest::Method::POST,
                    format!("/me/events/{}/forward", urlencoding_segment(id)),
                    Some(body),
                )
            }
            "duplicate" => {
                let source: Value = self.get_json(&format!("/me/events/{}?$select=subject,start,end,isAllDay,location,body,attendees,categories,showAs,sensitivity,isReminderOn,reminderMinutesBeforeStart,responseRequested,allowNewTimeProposals,isOnlineMeeting,onlineMeetingProvider", urlencoding_segment(id)), "Calendars.ReadWrite").await?;
                let mut clone = serde_json::Map::new();
                for key in [
                    "subject",
                    "start",
                    "end",
                    "isAllDay",
                    "location",
                    "body",
                    "attendees",
                    "categories",
                    "showAs",
                    "sensitivity",
                    "isReminderOn",
                    "reminderMinutesBeforeStart",
                    "responseRequested",
                    "allowNewTimeProposals",
                    "isOnlineMeeting",
                    "onlineMeetingProvider",
                ] {
                    if let Some(value) = source.get(key) {
                        clone.insert(key.to_owned(), value.clone());
                    }
                }
                if clone.get("isAllDay").and_then(Value::as_bool) != Some(true) {
                    if let (Some(start), Some(end)) = (
                        clone
                            .get("start")
                            .and_then(Value::as_object)
                            .and_then(|v| v.get("dateTime"))
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        clone
                            .get("end")
                            .and_then(Value::as_object)
                            .and_then(|v| v.get("dateTime"))
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                    ) {
                        if let (Ok(start_dt), Ok(end_dt)) = (
                            DateTime::parse_from_rfc3339(&start),
                            DateTime::parse_from_rfc3339(&end),
                        ) {
                            if start_dt.with_timezone(&Utc) < Utc::now() {
                                let shift = chrono::Duration::days(1);
                                if let Some(value) = clone
                                    .get_mut("start")
                                    .and_then(Value::as_object_mut)
                                    .and_then(|v| v.get_mut("dateTime"))
                                {
                                    *value = json!((start_dt + shift).to_rfc3339());
                                }
                                if let Some(value) = clone
                                    .get_mut("end")
                                    .and_then(Value::as_object_mut)
                                    .and_then(|v| v.get_mut("dateTime"))
                                {
                                    *value = json!((end_dt + shift).to_rfc3339());
                                }
                            }
                        }
                    }
                }
                if let Some(content) = clone
                    .get_mut("body")
                    .and_then(Value::as_object_mut)
                    .and_then(|v| v.get_mut("content"))
                {
                    if let Some(text) = content.as_str() {
                        let lower = text.to_ascii_lowercase();
                        if let Some(index) = [
                            "microsoft teams meeting",
                            "microsoft teams need help",
                            "________________",
                        ]
                        .iter()
                        .filter_map(|marker| lower.find(marker))
                        .min()
                        {
                            *content = json!(text.get(..index).unwrap_or_default());
                        }
                    }
                }
                let subject = clone
                    .get("subject")
                    .and_then(Value::as_str)
                    .or_else(|| payload.get("fallbackTitle").and_then(Value::as_str))
                    .unwrap_or("Event");
                let copy_suffix = payload
                    .get("copySuffix")
                    .and_then(Value::as_str)
                    .unwrap_or(" (copy)");
                clone.insert("subject".into(), json!(format!("{subject}{copy_suffix}")));
                (
                    reqwest::Method::POST,
                    "/me/events".to_owned(),
                    Some(Value::Object(clone)),
                )
            }
            "accept" | "tentativelyAccept" | "decline" => {
                let body = json!({
                    "sendResponse": payload.get("sendResponse").and_then(Value::as_bool).unwrap_or(true),
                    "comment": payload.get("comment").and_then(Value::as_str).filter(|text| !text.trim().is_empty())
                });
                (
                    reqwest::Method::POST,
                    format!("/me/events/{}/{action}", urlencoding_segment(id)),
                    Some(body),
                )
            }
            _ => {
                return Err(AppError::new(
                    "calendar_action",
                    "Ação do calendário inválida.",
                ));
            }
        };
        let token = self
            .auth
            .access_token("https://graph.microsoft.com", "Calendars.ReadWrite")
            .await
            .map_err(auth_app_error)?;
        let mut request = self
            .http
            .request(method, format!("{GRAPH_ROOT}{path}"))
            .bearer_auth(token)
            .header("Accept", "application/json")
            .header("Prefer", "outlook.timezone=\"UTC\"");
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send_traced().await.map_err(|_| {
            AppError::new(
                "graph_connection",
                "Não foi possível conectar ao Microsoft Graph.",
            )
        })?;
        if response.status().is_success() {
            return Ok(());
        }
        let status = response.status();
        self.auth.note_unrecovered_auth_status(status);
        let details = response.json::<Value>().await.ok();
        let message = details
            .as_ref()
            .and_then(|value| value.pointer("/error/message"))
            .and_then(Value::as_str)
            .unwrap_or("O Graph não confirmou a alteração.");
        Err(AppError::new(
            if status.as_u16() == 401 {
                "auth_required"
            } else if status.as_u16() == 403 {
                "graph_forbidden"
            } else {
                "graph_request_failed"
            },
            format!(
                "Microsoft Graph respondeu HTTP {}: {message}",
                status.as_u16()
            ),
        ))
    }

    pub async fn calendar_attendees(&self, event_id: &str) -> Result<Value, AppError> {
        let id = event_id.trim();
        if id.is_empty() || id.len() > 2048 || id.chars().any(char::is_control) {
            return Err(AppError::new(
                "calendar_event_id",
                "O identificador do evento é inválido.",
            ));
        }
        let path = format!(
            "/me/events/{}?$select=id,attendees,hideAttendees,onlineMeeting,onlineMeetingUrl",
            urlencoding_segment(id)
        );
        let value: Value = self.get_json(&path, "Calendars.ReadBasic").await?;
        let hidden = value
            .get("hideAttendees")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let all_rows = value
            .get("attendees")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let truncated = !hidden && all_rows.len() > 500;
        let rows = if hidden {
            Vec::new()
        } else {
            all_rows.into_iter().take(500).collect()
        };
        let join_url = value
            .pointer("/onlineMeeting/joinUrl")
            .or_else(|| value.get("onlineMeetingUrl"))
            .and_then(Value::as_str)
            .and_then(super::meeting::validated_teams_join_url);
        let thread_id = join_url
            .as_deref()
            .and_then(extract_thread_id_from_join_url);
        Ok(json!({
            "attendees": rows,
            "hiddenByEvent": hidden,
            "truncated": truncated,
            "joinUrl": join_url,
            "threadId": thread_id,
        }))
    }

    pub async fn calendar_availability(
        &self,
        addresses: Vec<String>,
        starts_at: &str,
        ends_at: &str,
    ) -> Result<Value, AppError> {
        let zone = self
            .calendar_time_zone()
            .await
            .ok()
            .and_then(|name| crate::calendar_timezone::normalize_windows_time_zone(&name))
            .unwrap_or_else(crate::calendar_timezone::device_time_zone);
        let start = crate::calendar_timezone::parse_account_time(starts_at, zone)
            .ok_or_else(|| AppError::new("calendar_range", "O horário inicial é inválido."))?;
        let end = crate::calendar_timezone::parse_account_time(ends_at, zone)
            .ok_or_else(|| AppError::new("calendar_range", "O horário final é inválido."))?;
        if end <= start || end - start > chrono::Duration::hours(24) {
            return Err(AppError::new(
                "calendar_range",
                "A consulta de disponibilidade precisa cobrir até 24 horas.",
            ));
        }
        let mut unique = HashSet::new();
        let addresses: Vec<String> = addresses
            .into_iter()
            .map(|s| s.trim().to_owned())
            .filter(|s| unique.insert(s.to_lowercase()))
            .collect();
        if addresses.is_empty()
            || addresses.len() > 10
            || addresses.iter().any(|s| {
                s.len() > 254
                    || !s
                        .split_once('@')
                        .is_some_and(|(u, h)| !u.is_empty() && !h.is_empty() && !h.contains('@'))
                    || s.chars()
                        .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>'))
            })
        {
            return Err(AppError::new(
                "calendar_attendees",
                "Informe de 1 a 10 e-mails válidos.",
            ));
        }
        let payload = json!({"schedules": addresses, "startTime":{"dateTime":start.format("%Y-%m-%dT%H:%M:%S").to_string(),"timeZone":"UTC"},"endTime":{"dateTime":end.format("%Y-%m-%dT%H:%M:%S").to_string(),"timeZone":"UTC"},"availabilityViewInterval":30});
        let result: Value = self
            .post_json("/me/calendar/getSchedule", payload, "Calendars.ReadBasic")
            .await?;
        let mut schedules = result
            .get("value")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for schedule in &mut schedules {
            let duration_seconds = (end - start).num_seconds().max(0) as usize;
            let working_hours_view = account_working_hours_view(
                schedule.get("workingHours"),
                start,
                (duration_seconds.saturating_add(30 * 60 - 1) / (30 * 60)).min(48),
            );
            if let Some(schedule) = schedule.as_object_mut() {
                schedule.insert(
                    "accountWorkingHoursView".into(),
                    Value::String(working_hours_view),
                );
            }
            let Some(items) = schedule
                .get_mut("scheduleItems")
                .and_then(Value::as_array_mut)
            else {
                continue;
            };
            for item in items {
                for edge in ["start", "end"] {
                    let Some(date_time) = item.pointer_mut(&format!("/{edge}/dateTime")) else {
                        continue;
                    };
                    if let Some(raw) = date_time.as_str().map(str::to_owned) {
                        let utc = DateTime::parse_from_rfc3339(&raw)
                            .ok()
                            .map(|value| value.with_timezone(&Utc))
                            .or_else(|| {
                                chrono::NaiveDateTime::parse_from_str(&raw, "%Y-%m-%dT%H:%M:%S%.f")
                                    .ok()
                                    .map(|value| value.and_utc())
                            });
                        if let Some(utc) = utc {
                            if let Some(wall) =
                                crate::calendar_timezone::account_wall_time(&utc.to_rfc3339(), zone)
                            {
                                *date_time = Value::String(wall);
                            }
                        }
                    }
                }
            }
        }
        Ok(json!({"schedules": schedules}))
    }

    /// Reads one person's calendar summary for the profile hover card. Keep
    /// the Graph response bounded to the next 24 hours and normalize event
    /// instants to UTC before they reach the UI.
    pub async fn profile_calendar_schedule(
        &self,
        address: &str,
    ) -> Result<CalendarSchedule, AppError> {
        let address = address.trim();
        if address.len() > 254
            || !address.split_once('@').is_some_and(|(user, host)| {
                !user.is_empty() && !host.is_empty() && !host.contains('@')
            })
            || address.chars().any(|character| {
                character.is_whitespace()
                    || character.is_control()
                    || matches!(character, '<' | '>')
            })
        {
            return Err(AppError::new(
                "calendar_attendees",
                "O perfil não possui um endereço de calendário válido.",
            ));
        }

        let starts_at = Utc::now() - chrono::Duration::minutes(1);
        let ends_at = starts_at + chrono::Duration::hours(24);
        let payload = json!({
            "schedules": [address],
            "startTime": {"dateTime": starts_at.format("%Y-%m-%dT%H:%M:%S").to_string(), "timeZone": "UTC"},
            "endTime": {"dateTime": ends_at.format("%Y-%m-%dT%H:%M:%S").to_string(), "timeZone": "UTC"},
            "availabilityViewInterval": 30
        });
        let result: Value = self
            .post_json("/me/calendar/getSchedule", payload, "Calendars.ReadBasic")
            .await?;
        let schedule = result
            .get("value")
            .and_then(Value::as_array)
            .and_then(|rows| rows.first())
            .ok_or_else(|| {
                AppError::new(
                    "calendar_schedule_unavailable",
                    "A agenda desse perfil não foi retornada.",
                )
            })?;

        let conflicts = schedule
            .get("scheduleItems")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|item| {
                let starts_at = graph_schedule_instant(item.pointer("/start/dateTime")?)?;
                let ends_at = graph_schedule_instant(item.pointer("/end/dateTime")?)?;
                let status = item.get("status")?.as_str()?.to_owned();
                Some(CalendarScheduleConflict {
                    status,
                    starts_at,
                    ends_at,
                })
            })
            .collect();
        let working_hours = schedule.get("workingHours").and_then(|hours| {
            Some(CalendarWorkingHours {
                days_of_week: hours
                    .get("daysOfWeek")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect(),
                start_time: hours.get("startTime")?.as_str()?.to_owned(),
                end_time: hours.get("endTime")?.as_str()?.to_owned(),
                time_zone: hours
                    .pointer("/timeZone/name")
                    .and_then(Value::as_str)
                    .or_else(|| hours.get("timeZone").and_then(Value::as_str))
                    .map(str::to_owned),
            })
        });

        Ok(CalendarSchedule {
            email: address.to_owned(),
            conflicts,
            working_hours,
        })
    }

    pub async fn calendar_categories(&self) -> Result<Vec<Value>, AppError> {
        let value: Value = self
            .get_json(
                "/me/outlook/masterCategories?$top=100",
                "MailboxSettings.Read",
            )
            .await?;
        Ok(value.get("value").and_then(Value::as_array).cloned().unwrap_or_default().into_iter().filter_map(|item| {
            let name = item.get("displayName")?.as_str()?.trim();
            if name.is_empty() { return None; }
            Some(json!({ "name": name, "color": item.get("color").and_then(Value::as_str).unwrap_or("none") }))
        }).collect())
    }

    pub async fn calendar_time_zone(&self) -> Result<String, AppError> {
        let value: Value = self
            .get_json("/me/mailboxSettings/timeZone", "MailboxSettings.Read")
            .await?;
        value
            .as_str()
            .or_else(|| value.get("value").and_then(Value::as_str))
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| {
                AppError::new(
                    "calendar_time_zone",
                    "O fuso horário da conta não foi retornado.",
                )
            })
    }

    pub async fn calendar_working_hours(&self) -> Result<CalendarWorkingHours, AppError> {
        let value: Value = self
            .get_json("/me/mailboxSettings/workingHours", "MailboxSettings.Read")
            .await?;
        let days_of_week = value
            .get("daysOfWeek")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let start_time = value
            .get("startTime")
            .and_then(Value::as_str)
            .unwrap_or("09:00:00")
            .to_owned();
        let end_time = value
            .get("endTime")
            .and_then(Value::as_str)
            .unwrap_or("17:00:00")
            .to_owned();
        let time_zone = value
            .pointer("/timeZone/name")
            .and_then(Value::as_str)
            .or_else(|| value.get("timeZone").and_then(Value::as_str))
            .map(str::to_owned);
        Ok(CalendarWorkingHours {
            days_of_week,
            start_time,
            end_time,
            time_zone,
        })
    }

    pub async fn calendar_activity(
        &self,
        action: &str,
        join_url: &str,
        record_id: &str,
    ) -> Result<Value, AppError> {
        let meeting_id = self.resolve_online_meeting(join_url).await?;
        let root = format!("/me/onlineMeetings/{}/", urlencoding_segment(&meeting_id));
        match action {
            "transcripts" => {
                let page: ODataPage<Value> = self
                    .get_json(
                        &format!(
                            "{root}transcripts?$select=id,createdDateTime,endDateTime&$top=20"
                        ),
                        "OnlineMeetingTranscript.Read.All",
                    )
                    .await?;
                Ok(json!({ "items": page.value, "truncated": page.next_link.is_some() }))
            }
            "attendanceReports" => {
                let page: ODataPage<Value> = self.get_json(&format!("{root}attendanceReports?$select=id,totalParticipantCount,meetingStartDateTime,meetingEndDateTime&$top=50"), "OnlineMeetingArtifact.Read.All").await?;
                Ok(json!({ "items": page.value, "truncated": page.next_link.is_some() }))
            }
            "attendanceRecords" => {
                if record_id.trim().is_empty()
                    || record_id.len() > 2048
                    || record_id.chars().any(char::is_control)
                {
                    return Err(AppError::new(
                        "attendance_report_id",
                        "O identificador do relatório de presença é inválido.",
                    ));
                }
                let reports: ODataPage<Value> = self
                    .get_json(
                        &format!("{root}attendanceReports?$select=id&$top=50"),
                        "OnlineMeetingArtifact.Read.All",
                    )
                    .await?;
                if !reports
                    .value
                    .iter()
                    .any(|item| item.get("id").and_then(Value::as_str) == Some(record_id))
                {
                    return Err(AppError::new(
                        "attendance_report_id",
                        "O relatório não pertence a esta reunião.",
                    ));
                }
                let mut next = Some(format!(
                    "{root}attendanceReports/{}/attendanceRecords?$select=emailAddress,totalAttendanceInSeconds,role,identity,attendanceIntervals&$top=100",
                    urlencoding_segment(record_id)
                ));
                let mut items = Vec::new();
                let mut truncated = false;
                for _ in 0..20 {
                    let Some(path) = next.take() else { break };
                    let page: ODataPage<Value> = self
                        .get_json(&path, "OnlineMeetingArtifact.Read.All")
                        .await?;
                    let room = 2000usize.saturating_sub(items.len());
                    truncated |= page.value.len() > room;
                    items.extend(page.value.into_iter().take(room));
                    next = page.next_link;
                    if items.len() >= 2000 {
                        break;
                    }
                }
                Ok(json!({ "items": items, "truncated": truncated || next.is_some() }))
            }
            "transcriptContent" => {
                if record_id.trim().is_empty()
                    || record_id.len() > 2048
                    || record_id.chars().any(char::is_control)
                {
                    return Err(AppError::new(
                        "transcript_id",
                        "O identificador da transcrição é inválido.",
                    ));
                }
                let page: ODataPage<Value> = self
                    .get_json(
                        &format!("{root}transcripts?$select=id&$top=20"),
                        "OnlineMeetingTranscript.Read.All",
                    )
                    .await?;
                if !page
                    .value
                    .iter()
                    .any(|item| item.get("id").and_then(Value::as_str) == Some(record_id))
                {
                    return Err(AppError::new(
                        "transcript_id",
                        "A transcrição não pertence a esta reunião.",
                    ));
                }
                let token = self
                    .auth
                    .access_token(
                        "https://graph.microsoft.com",
                        "OnlineMeetingTranscript.Read.All",
                    )
                    .await
                    .map_err(auth_app_error)?;
                let response = self
                    .http
                    .get(format!(
                        "{GRAPH_ROOT}{root}transcripts/{}/content",
                        urlencoding_segment(record_id)
                    ))
                    .bearer_auth(token)
                    .header("Accept", "application/vnd.microsoft.graph.transcript+text")
                    .send_traced()
                    .await
                    .map_err(|_| {
                        AppError::new(
                            "graph_connection",
                            "Não foi possível carregar a transcrição.",
                        )
                    })?;
                if !response.status().is_success() {
                    return Err(AppError::new(
                        "graph_request_failed",
                        "O Graph não disponibilizou o conteúdo da transcrição.",
                    ));
                }
                let content = response.text().await.map_err(|_| {
                    AppError::new(
                        "graph_response_invalid",
                        "A transcrição retornou em formato inválido.",
                    )
                })?;
                if content.len() > 1_000_000 {
                    return Err(AppError::new(
                        "transcript_too_large",
                        "A transcrição excede o limite de 1 MB.",
                    ));
                }
                Ok(json!({ "content": content }))
            }
            _ => Err(AppError::new(
                "calendar_activity",
                "Consulta da agenda inválida.",
            )),
        }
    }
}

fn graph_schedule_instant(value: &Value) -> Option<String> {
    let raw = value.as_str()?.trim();
    if let Ok(parsed) = DateTime::parse_from_rfc3339(raw) {
        return Some(parsed.with_timezone(&Utc).to_rfc3339());
    }
    chrono::NaiveDateTime::parse_from_str(raw, "%Y-%m-%dT%H:%M:%S%.f")
        .ok()
        .map(|parsed| parsed.and_utc().to_rfc3339())
}

fn account_working_hours_view(
    working_hours: Option<&Value>,
    start: DateTime<Utc>,
    slot_count: usize,
) -> String {
    let unknown = || "?".repeat(slot_count.min(48));
    let Some(hours) = working_hours else {
        return unknown();
    };
    let Some(zone_name) = hours
        .pointer("/timeZone/name")
        .and_then(Value::as_str)
        .or_else(|| hours.get("timeZone").and_then(Value::as_str))
    else {
        return unknown();
    };
    let Some(zone) = crate::calendar_timezone::normalize_windows_time_zone(zone_name) else {
        return unknown();
    };
    let parse_clock = |key: &str| {
        let raw = hours.get(key)?.as_str()?;
        chrono::NaiveTime::parse_from_str(raw, "%H:%M:%S%.f")
            .or_else(|_| chrono::NaiveTime::parse_from_str(raw, "%H:%M:%S"))
            .or_else(|_| chrono::NaiveTime::parse_from_str(raw, "%H:%M"))
            .ok()
    };
    let (Some(work_start), Some(work_end)) = (parse_clock("startTime"), parse_clock("endTime"))
    else {
        return unknown();
    };
    let Some(days) = hours.get("daysOfWeek").and_then(Value::as_array) else {
        return unknown();
    };
    let working_days: HashSet<String> = days
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_ascii_lowercase)
        .collect();
    if working_days.is_empty() || work_end <= work_start {
        return unknown();
    }

    (0..slot_count.min(48))
        .map(|index| {
            let slot_start = start + chrono::Duration::minutes((index * 30) as i64);
            let slot_end = slot_start + chrono::Duration::minutes(30);
            let local_start = slot_start.with_timezone(&zone);
            let local_end = slot_end.with_timezone(&zone);
            let day = local_start.format("%A").to_string().to_ascii_lowercase();
            if local_start.date_naive() == local_end.date_naive()
                && working_days.contains(&day)
                && local_start.time() >= work_start
                && local_end.time() <= work_end
            {
                '1'
            } else {
                '0'
            }
        })
        .collect()
}

#[cfg(test)]
mod schedule_working_hours_tests {
    use super::*;

    #[test]
    fn maps_participant_working_hours_to_the_organizer_timeline() {
        let working_hours = json!({
            "daysOfWeek": ["monday"],
            "startTime": "09:00:00.0000000",
            "endTime": "17:00:00.0000000",
            "timeZone": {"name": "Pacific Standard Time"}
        });
        let start = chrono::DateTime::parse_from_rfc3339("2026-12-14T14:00:00Z")
            .unwrap()
            .with_timezone(&Utc);

        let view = account_working_hours_view(Some(&working_hours), start, 48);
        assert_eq!(view.len(), 48);
        assert!(view[..6].chars().all(|slot| slot == '0'));
        assert!(view[6..22].chars().all(|slot| slot == '1'));
        assert!(view[22..].chars().all(|slot| slot == '0'));
    }

    #[test]
    fn marks_unknown_working_hours_without_guessing_a_timezone() {
        assert_eq!(
            account_working_hours_view(None, Utc::now(), 48),
            "?".repeat(48)
        );
    }
}
