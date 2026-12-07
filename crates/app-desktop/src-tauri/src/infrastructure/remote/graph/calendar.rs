use std::collections::HashSet;

use base64::Engine;
use chrono::{DateTime, Duration, NaiveDateTime, NaiveTime, SecondsFormat, Utc};
use serde::Deserialize;
use serde_json::json;
use session::{Method, Request};
use url::Url;

use super::{GraphClient, ODataPage, graph_url, validate_graph_collection_cursor};
use crate::{
    domain::calendar::{
        CalendarAttendanceInterval, CalendarAttendanceRecord, CalendarAttendanceRecordList,
        CalendarAttendanceReport, CalendarAttendanceReportList, CalendarAttendee,
        CalendarAvailability, CalendarCategory, CalendarEvent, CalendarEventAttendees,
        CalendarPersonalPatch, CalendarRange, CalendarResponse, CalendarSchedule,
        CalendarScheduleConflict, CalendarTranscript, CalendarTranscriptList, CalendarWorkingHours,
        EditCalendarEvent, ForwardCalendarEvent, ScheduleMeeting,
    },
    errors::AppError,
};

// Rusty's Session may need time to reacquire a scoped Microsoft token.
// Short per-provider deadlines cancelled that refresh before it could finish.
const TEAMS_CALENDAR_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(65);
const GRAPH_CALENDAR_FALLBACK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(65);

const PAGE_LIMIT: usize = 10;
const MAX_EVENTS: usize = 1000;
const MAX_TRANSCRIPTS: usize = 20;
const MAX_TRANSCRIPT_BYTES: u64 = 1024 * 1024;
const MAX_ATTENDANCE_REPORTS: usize = 50;
const ATTENDANCE_RECORD_PAGE_SIZE: usize = 100;
const MAX_ATTENDANCE_RECORD_PAGES: usize = 5;
const MAX_EVENT_ATTENDEES: usize = 500;
const MAX_AVAILABILITY_ADDRESSES: usize = 10;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphScheduleCollection {
    value: Vec<GraphScheduleInformation>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphScheduleInformation {
    schedule_id: String,
    schedule_items: Option<Vec<GraphScheduleItem>>,
    working_hours: Option<GraphScheduleWorkingHours>,
    error: Option<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphScheduleItem {
    status: String,
    start: GraphScheduleDateTime,
    end: GraphScheduleDateTime,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphScheduleDateTime {
    date_time: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphScheduleWorkingHours {
    days_of_week: Option<Vec<String>>,
    start_time: Option<String>,
    end_time: Option<String>,
    time_zone: Option<GraphWorkingTimeZone>,
}

#[derive(Deserialize)]
struct GraphWorkingTimeZone {
    #[serde(rename = "@odata.type")]
    odata_type: Option<String>,
    name: Option<String>,
}

impl GraphScheduleWorkingHours {
    fn into_domain(self) -> Option<CalendarWorkingHours> {
        let start = NaiveTime::parse_from_str(self.start_time.as_deref()?, "%H:%M:%S%.f").ok()?;
        let end = NaiveTime::parse_from_str(self.end_time.as_deref()?, "%H:%M:%S%.f").ok()?;
        let time_zone = self.time_zone.and_then(|zone| {
            // Exchange custom zones carry their own DST rules, distinct from named zones.
            if zone.odata_type.as_deref().is_some_and(|kind| {
                kind.trim_start_matches('#')
                    .eq_ignore_ascii_case("microsoft.graph.customTimeZone")
            }) {
                return None;
            }
            zone.name.filter(|name| !name.trim().is_empty())
        });
        Some(CalendarWorkingHours {
            days_of_week: self.days_of_week.unwrap_or_default(),
            start_time: start.format("%H:%M:%S").to_string(),
            end_time: end.format("%H:%M:%S").to_string(),
            time_zone,
        })
    }
}

fn graph_schedule_time(value: &str) -> Result<String, AppError> {
    let parsed = NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S%.f").map_err(|_| {
        AppError::new(
            "graph_response",
            "O Graph retornou um horário de disponibilidade inválido.",
        )
    })?;
    Ok(parsed.and_utc().to_rfc3339_opts(SecondsFormat::Secs, true))
}

impl GraphClient {
    pub async fn mailbox_time_zone(&self, user_id: &str) -> Result<Option<String>, AppError> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum TimeZoneResponse {
            Value { value: Option<String> },
            Text(String),
        }

        let response = self
            .request_json(
                Request::get(graph_url(&[
                    "users",
                    user_id,
                    "mailboxSettings",
                    "timeZone",
                ])?),
                "MailboxSettings.Read",
            )
            .await?;
        Ok(match response {
            TimeZoneResponse::Value { value } => value,
            TimeZoneResponse::Text(value) => Some(value),
        }
        .filter(|value| !value.trim().is_empty()))
    }

    pub async fn list_calendar_categories(&self) -> Result<Vec<CalendarCategory>, AppError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Page {
            value: Vec<Item>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Item {
            display_name: String,
            color: Option<String>,
        }
        let page: Page = self
            .request_json(
                Request::get(graph_url(&["me", "outlook", "masterCategories"])?),
                "MailboxSettings.Read",
            )
            .await?;
        Ok(page
            .value
            .into_iter()
            .filter(|item| !item.display_name.trim().is_empty())
            .take(100)
            .map(|item| CalendarCategory {
                name: item.display_name,
                color: item.color.unwrap_or_else(|| "none".into()),
            })
            .collect())
    }

    pub async fn update_calendar_personal_fields(
        &self,
        patch: CalendarPersonalPatch,
    ) -> Result<CalendarEvent, AppError> {
        validate_calendar_event_id(&patch.event_id)?;
        if let Some(value) = patch.show_as.as_deref() {
            if !matches!(
                value,
                "free" | "workingElsewhere" | "tentative" | "busy" | "oof"
            ) {
                return Err(AppError::new(
                    "calendar_show_as",
                    "A disponibilidade escolhida é inválida.",
                ));
            }
        }
        if let Some(value) = patch.sensitivity.as_deref() {
            if !matches!(value, "normal" | "personal" | "private" | "confidential") {
                return Err(AppError::new(
                    "calendar_sensitivity",
                    "A privacidade escolhida é inválida.",
                ));
            }
        }
        if patch.categories.as_ref().is_some_and(|items| {
            items.len() > 25
                || items.iter().any(|name| {
                    name.trim().is_empty() || name.len() > 255 || name.chars().any(char::is_control)
                })
        }) {
            return Err(AppError::new(
                "calendar_categories",
                "A lista de categorias é inválida.",
            ));
        }
        let mut body = serde_json::Map::new();
        if let Some(value) = patch.show_as {
            body.insert("showAs".into(), json!(value));
        }
        if let Some(value) = patch.categories {
            body.insert("categories".into(), json!(value));
        }
        if let Some(value) = patch.sensitivity {
            body.insert("sensitivity".into(), json!(value));
        }
        if body.is_empty() {
            return Err(AppError::new(
                "calendar_patch_empty",
                "Nenhuma alteração foi escolhida.",
            ));
        }
        let mut request = Request::get(graph_url(&["me", "events", &patch.event_id])?);
        request.method = Method::Patch;
        request.body = Some(serde_json::Value::Object(body));
        let event: GraphEvent = self.request_json(request, "Calendars.ReadWrite").await?;
        event.into_domain().ok_or_else(|| {
            AppError::new(
                "graph_response",
                "O Graph atualizou o evento, mas a resposta veio incompleta.",
            )
        })
    }

    pub async fn forward_calendar_event(
        &self,
        input: ForwardCalendarEvent,
    ) -> Result<(), AppError> {
        validate_calendar_event_id(&input.event_id)?;
        let recipients = validate_calendar_recipients(input.recipients)?;
        let comment = input.comment.unwrap_or_default();
        if comment.chars().count() > 2000 || comment.chars().any(char::is_control) {
            return Err(AppError::new(
                "calendar_forward_comment",
                "O comentário de encaminhamento é inválido.",
            ));
        }
        let mut request = Request::with_body(
            Method::Post,
            graph_url(&["me", "events", &input.event_id, "forward"])?,
            json!({
                "comment": comment,
                "toRecipients": recipients.into_iter().map(|address| json!({"emailAddress":{"address":address}})).collect::<Vec<_>>(),
            }),
        );
        request
            .headers
            .push(("Content-Type".into(), "application/json".into()));
        let response = self.request(request, "Calendars.Read").await?;
        if !matches!(response.status, 202 | 200 | 204) {
            return Err(AppError::new(
                "graph_response",
                "O Graph não confirmou o encaminhamento do convite.",
            ));
        }
        Ok(())
    }

    pub async fn duplicate_calendar_event(
        &self,
        event_id: &str,
    ) -> Result<CalendarEvent, AppError> {
        validate_calendar_event_id(event_id)?;
        let mut source: serde_json::Value = self
            .request_json(
                utc_request(graph_url(&["me", "events", event_id])?),
                "Calendars.ReadWrite",
            )
            .await?;
        let Some(source) = source.as_object_mut() else {
            return Err(AppError::new(
                "graph_response",
                "O Graph retornou um evento inválido.",
            ));
        };
        let mut body = serde_json::Map::new();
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
                body.insert(key.to_owned(), value.clone());
            }
        }
        if body.get("isAllDay").and_then(serde_json::Value::as_bool) != Some(true) {
            move_past_duplicate_to_tomorrow(&mut body);
        }
        if let Some(content) = body
            .get("body")
            .and_then(serde_json::Value::as_object)
            .and_then(|item| item.get("content"))
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
        {
            let lower = content.to_ascii_lowercase();
            let cut = [
                "microsoft teams meeting",
                "microsoft teams need help",
                "________________",
            ]
            .iter()
            .filter_map(|marker| lower.find(marker))
            .min();
            if let Some(index) = cut {
                if let Some(content) = body
                    .get_mut("body")
                    .and_then(serde_json::Value::as_object_mut)
                    .and_then(|item| item.get_mut("content"))
                {
                    *content = json!(
                        content
                            .as_str()
                            .unwrap_or_default()
                            .get(..index)
                            .unwrap_or_default()
                    );
                }
            }
        }
        let title = body
            .get("subject")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("Evento");
        body.insert("subject".into(), json!(format!("{title} (cópia)")));
        let mut request = Request::get(graph_url(&["me", "events"])?);
        request.method = Method::Post;
        request.body = Some(serde_json::Value::Object(body));
        let event: GraphEvent = self.request_json(request, "Calendars.ReadWrite").await?;
        event.into_domain().ok_or_else(|| {
            AppError::new(
                "graph_response",
                "O Graph criou a cópia, mas não retornou os dados do evento.",
            )
        })
    }

    pub async fn get_calendar_availability(
        &self,
        addresses: Vec<String>,
        starts_at: &str,
        ends_at: &str,
    ) -> Result<CalendarAvailability, AppError> {
        let (start, end) = calendar_interval(starts_at, ends_at)?;
        if end <= start || end - start > Duration::hours(24) {
            return Err(AppError::new(
                "calendar_range",
                "A consulta de disponibilidade precisa cobrir até 24 horas.",
            ));
        }
        let mut unique = std::collections::HashSet::new();
        let addresses = addresses
            .into_iter()
            .map(|value| value.trim().to_string())
            .filter(|value| unique.insert(value.to_lowercase()))
            .collect::<Vec<_>>();
        if addresses.is_empty() || addresses.len() > MAX_AVAILABILITY_ADDRESSES {
            return Err(AppError::new(
                "calendar_attendees",
                "Consulte a disponibilidade de 1 a 10 convidados por vez.",
            ));
        }
        if addresses.iter().any(|address| {
            address.len() > 254
                || !address.split_once('@').is_some_and(|(name, host)| {
                    !name.is_empty() && !host.is_empty() && !host.contains('@')
                })
                || address
                    .chars()
                    .any(|ch| ch.is_whitespace() || ch.is_control() || matches!(ch, '<' | '>'))
        }) {
            return Err(AppError::new(
                "calendar_attendees",
                "Confira os e-mails dos convidados.",
            ));
        }

        let requested_count = addresses.len();
        let mut request = Request::with_body(
            Method::Post,
            graph_url(&["me", "calendar", "getSchedule"])?,
            json!({
                "schedules": addresses,
                "startTime": {"dateTime": start.format("%Y-%m-%dT%H:%M:%S").to_string(), "timeZone": "UTC"},
                "endTime": {"dateTime": end.format("%Y-%m-%dT%H:%M:%S").to_string(), "timeZone": "UTC"},
                "availabilityViewInterval": 30,
            }),
        );
        request
            .headers
            .push(("Content-Type".to_string(), "application/json".to_string()));
        request
            .headers
            .push(("Prefer".to_string(), "outlook.timezone=\"UTC\"".to_string()));
        let response: GraphScheduleCollection =
            self.request_json(request, "Calendars.ReadBasic").await?;
        if response.value.len() != requested_count {
            return Err(AppError::new(
                "graph_response",
                "O Graph retornou um resultado incompleto de disponibilidade.",
            ));
        }
        let schedules = response
            .value
            .into_iter()
            .map(|schedule| {
                let conflicts = schedule
                    .schedule_items
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|item| !matches!(item.status.as_str(), "free" | "workingElsewhere"))
                    .map(|item| {
                        Ok(CalendarScheduleConflict {
                            status: item.status,
                            starts_at: graph_schedule_time(&item.start.date_time)?,
                            ends_at: graph_schedule_time(&item.end.date_time)?,
                        })
                    })
                    .collect::<Result<Vec<_>, AppError>>()?;
                let working_hours = if schedule.error.is_none() {
                    schedule
                        .working_hours
                        .and_then(GraphScheduleWorkingHours::into_domain)
                } else {
                    None
                };
                Ok(CalendarSchedule {
                    email: schedule.schedule_id,
                    conflicts,
                    working_hours,
                })
            })
            .collect::<Result<Vec<_>, AppError>>()?;
        Ok(CalendarAvailability { schedules })
    }

    pub async fn get_calendar_event_attendees(
        &self,
        event_id: &str,
    ) -> Result<CalendarEventAttendees, AppError> {
        if event_id.trim().is_empty()
            || event_id.len() > 2048
            || event_id.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "calendar_event_id",
                "O identificador do evento é inválido.",
            ));
        }
        let url = Url::parse(&graph_url(&["me", "events", event_id])?)
            .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
        let mut url = url;
        url.query_pairs_mut()
            .append_pair("$select", "id,attendees,hideAttendees");
        let event: GraphEventAttendeeList = self
            .request_json(Request::get(url.to_string()), "Calendars.ReadBasic")
            .await?;
        if event.id != event_id {
            return Err(AppError::new(
                "graph_response",
                "O Graph retornou participantes de outro evento.",
            ));
        }
        let truncated = !event.hide_attendees && event.attendees.len() > MAX_EVENT_ATTENDEES;
        let attendees = if event.hide_attendees {
            Vec::new()
        } else {
            event
                .attendees
                .into_iter()
                .take(MAX_EVENT_ATTENDEES)
                .map(|attendee| CalendarAttendee {
                    name: attendee
                        .email_address
                        .as_ref()
                        .and_then(|address| address.name.clone())
                        .filter(|value| !value.trim().is_empty()),
                    email: attendee
                        .email_address
                        .and_then(|address| address.address)
                        .filter(|value| !value.trim().is_empty()),
                    attendee_type: attendee.attendee_type,
                    response: attendee.status.and_then(|status| status.response),
                })
                .collect()
        };
        Ok(CalendarEventAttendees {
            attendees,
            hidden_by_event: event.hide_attendees,
            truncated,
        })
    }

    pub async fn list_calendar_attendance_reports(
        &self,
        join_url: &str,
    ) -> Result<CalendarAttendanceReportList, AppError> {
        let meeting = self.resolve_calendar_online_meeting(join_url).await?;
        let resource = [
            "me",
            "onlineMeetings",
            meeting.id.as_str(),
            "attendanceReports",
        ];
        let mut url = Url::parse(&graph_url(&resource)?)
            .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
        url.query_pairs_mut()
            .append_pair(
                "$select",
                "id,totalParticipantCount,meetingStartDateTime,meetingEndDateTime",
            )
            .append_pair("$top", "50");
        let page: ODataPage<GraphAttendanceReport> = self
            .request_json(
                Request::get(url.to_string()),
                "OnlineMeetingArtifact.Read.All",
            )
            .await?;
        let truncated = page.value.len() > MAX_ATTENDANCE_REPORTS || page.next_link.is_some();
        let reports = page
            .value
            .into_iter()
            .take(MAX_ATTENDANCE_REPORTS)
            .map(|report| CalendarAttendanceReport {
                id: report.id,
                total_participant_count: report.total_participant_count,
                meeting_start_date_time: report.meeting_start_date_time,
                meeting_end_date_time: report.meeting_end_date_time,
            })
            .collect();
        Ok(CalendarAttendanceReportList { reports, truncated })
    }

    pub async fn list_calendar_attendance_records(
        &self,
        join_url: &str,
        report_id: &str,
    ) -> Result<CalendarAttendanceRecordList, AppError> {
        if report_id.trim().is_empty()
            || report_id.len() > 2048
            || report_id.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "attendance_report_id",
                "O identificador do relatório de presença é inválido.",
            ));
        }
        let meeting = self.resolve_calendar_online_meeting(join_url).await?;
        let reports_resource = [
            "me",
            "onlineMeetings",
            meeting.id.as_str(),
            "attendanceReports",
        ];
        let mut reports_url = Url::parse(&graph_url(&reports_resource)?)
            .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
        reports_url
            .query_pairs_mut()
            .append_pair("$select", "id")
            .append_pair("$top", "50");
        let reports: ODataPage<GraphAttendanceReportId> = self
            .request_json(
                Request::get(reports_url.to_string()),
                "OnlineMeetingArtifact.Read.All",
            )
            .await?;
        if !reports.value.iter().any(|report| report.id == report_id) {
            return Err(AppError::new(
                "attendance_report_id",
                "O relatório de presença não pertence à reunião selecionada.",
            ));
        }

        let records_resource = [
            "me",
            "onlineMeetings",
            meeting.id.as_str(),
            "attendanceReports",
            report_id,
            "attendanceRecords",
        ];
        let mut records_url = Url::parse(&graph_url(&records_resource)?)
            .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
        records_url
            .query_pairs_mut()
            .append_pair(
                "$select",
                "emailAddress,totalAttendanceInSeconds,role,identity,attendanceIntervals",
            )
            .append_pair("$top", &ATTENDANCE_RECORD_PAGE_SIZE.to_string());
        let mut next_url = Some(records_url.to_string());
        let mut visited = HashSet::new();
        let mut records = Vec::new();
        let mut truncated = false;
        while let Some(page_url) = next_url {
            if !visited.insert(page_url.clone()) || visited.len() > MAX_ATTENDANCE_RECORD_PAGES {
                truncated = true;
                break;
            }
            if visited.len() > 1 {
                validate_graph_collection_cursor(&page_url, &records_resource)?;
            }
            let page: ODataPage<GraphAttendanceRecord> = self
                .request_json(Request::get(page_url), "OnlineMeetingArtifact.Read.All")
                .await?;
            let remaining =
                ATTENDANCE_RECORD_PAGE_SIZE * MAX_ATTENDANCE_RECORD_PAGES - records.len();
            if page.value.len() > remaining {
                truncated = true;
            }
            records.extend(page.value.into_iter().take(remaining).map(|record| {
                CalendarAttendanceRecord {
                    display_name: record
                        .identity
                        .and_then(|identity| identity.display_name)
                        .filter(|name| !name.trim().is_empty()),
                    email_address: record
                        .email_address
                        .filter(|email| !email.trim().is_empty()),
                    role: record.role,
                    total_attendance_in_seconds: record.total_attendance_in_seconds,
                    intervals: record
                        .attendance_intervals
                        .into_iter()
                        .take(20)
                        .map(|interval| CalendarAttendanceInterval {
                            joined_at: interval.join_date_time,
                            left_at: interval.leave_date_time,
                        })
                        .collect(),
                }
            }));
            next_url = page.next_link;
            if records.len() >= ATTENDANCE_RECORD_PAGE_SIZE * MAX_ATTENDANCE_RECORD_PAGES
                && next_url.is_some()
            {
                truncated = true;
                break;
            }
        }
        Ok(CalendarAttendanceRecordList { records, truncated })
    }

    pub async fn list_calendar_transcripts(
        &self,
        join_url: &str,
    ) -> Result<CalendarTranscriptList, AppError> {
        let meeting = self.resolve_calendar_online_meeting(join_url).await?;
        let mut transcripts_url = Url::parse(&graph_url(&[
            "me",
            "onlineMeetings",
            &meeting.id,
            "transcripts",
        ])?)
        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
        transcripts_url
            .query_pairs_mut()
            .append_pair("$select", "id,createdDateTime,endDateTime")
            .append_pair("$top", "20");
        let page: ODataPage<GraphTranscript> = self
            .request_json(
                Request::get(transcripts_url.to_string()),
                "OnlineMeetingTranscript.Read.All",
            )
            .await?;
        let truncated = page.value.len() > MAX_TRANSCRIPTS || page.next_link.is_some();
        let transcripts = page
            .value
            .into_iter()
            .take(MAX_TRANSCRIPTS)
            .map(|item| CalendarTranscript {
                id: item.id,
                created_at: item.created_date_time,
                ended_at: item.end_date_time,
            })
            .collect();
        Ok(CalendarTranscriptList {
            transcripts,
            truncated,
        })
    }

    pub async fn get_calendar_transcript(
        &self,
        join_url: &str,
        transcript_id: &str,
    ) -> Result<String, AppError> {
        if transcript_id.is_empty()
            || transcript_id.len() > 2048
            || transcript_id.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "transcript_id",
                "O identificador da transcrição é inválido.",
            ));
        }
        let meeting = self.resolve_calendar_online_meeting(join_url).await?;
        let mut list_url = Url::parse(&graph_url(&[
            "me",
            "onlineMeetings",
            &meeting.id,
            "transcripts",
        ])?)
        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
        list_url
            .query_pairs_mut()
            .append_pair("$select", "id")
            .append_pair("$top", "20");
        let listing: ODataPage<GraphTranscriptId> = self
            .request_json(
                Request::get(list_url.to_string()),
                "OnlineMeetingTranscript.Read.All",
            )
            .await?;
        if !listing.value.iter().any(|item| item.id == transcript_id) {
            return Err(AppError::new(
                "transcript_id",
                "A transcrição não pertence à reunião selecionada.",
            ));
        }
        let url = Url::parse(&graph_url(&[
            "me",
            "onlineMeetings",
            &meeting.id,
            "transcripts",
            transcript_id,
            "content",
        ])?)
        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
        let mut request = Request::binary_get(url.to_string()).with_max_bytes(MAX_TRANSCRIPT_BYTES);
        request.headers.push((
            "Accept".into(),
            "application/vnd.microsoft.graph.transcript+text".into(),
        ));
        let response = self
            .request(request, "OnlineMeetingTranscript.Read.All")
            .await?;
        let encoded = response
            .body
            .get("base64")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| {
                AppError::new(
                    "graph_response",
                    "O Graph retornou a transcrição em formato inválido.",
                )
            })?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|_| {
                AppError::new(
                    "graph_response",
                    "O Graph retornou a transcrição em formato inválido.",
                )
            })?;
        if bytes.len() as u64 > MAX_TRANSCRIPT_BYTES {
            return Err(AppError::new(
                "transcript_too_large",
                "A transcrição excede o limite de 1 MB desta visualização.",
            ));
        }
        String::from_utf8(bytes).map_err(|_| {
            AppError::new(
                "graph_response",
                "A transcrição não está em texto UTF-8 válido.",
            )
        })
    }

    async fn resolve_calendar_online_meeting(
        &self,
        join_url: &str,
    ) -> Result<GraphOnlineMeetingRef, AppError> {
        let join_url = teams_meeting_url(join_url).ok_or_else(|| {
            AppError::new("meeting_url", "O link da reunião do Teams é inválido.")
        })?;
        let mut url = Url::parse(&graph_url(&["me", "onlineMeetings"])?)
            .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
        let filter = format!("JoinWebUrl eq '{}'", join_url.as_str().replace('\'', "''"));
        url.query_pairs_mut()
            .append_pair("$filter", &filter)
            .append_pair("$select", "id,joinWebUrl")
            .append_pair("$top", "2");
        let page: ODataPage<GraphOnlineMeetingRef> = self
            .request_json(Request::get(url.to_string()), "OnlineMeetings.Read")
            .await?;
        let mut matches = page.value.into_iter().filter(|meeting| {
            meeting
                .join_web_url
                .as_deref()
                .and_then(teams_meeting_url)
                .is_some_and(|candidate| candidate == join_url)
        });
        let meeting = matches.next().ok_or_else(|| {
            AppError::new("meeting_not_found", "O Graph não encontrou esta reunião.")
        })?;
        if matches.next().is_some() {
            return Err(AppError::new(
                "meeting_ambiguous",
                "O Graph encontrou mais de uma reunião para este link.",
            ));
        }
        Ok(meeting)
    }

    pub async fn list_calendar_range(
        &self,
        starts_at: &str,
        ends_at: &str,
    ) -> Result<CalendarRange, AppError> {
        let (start, end) = calendar_interval(starts_at, ends_at)?;
        if end - start > Duration::days(43) {
            return Err(AppError::new(
                "calendar_range",
                "O intervalo do calendário não pode ultrapassar 43 dias.",
            ));
        }

        // Rusty's checked-in Calendar adapter uses the same managed Teams
        // session as SuperiorTeams and does not require a separate Graph
        // Calendars.ReadBasic grant. Prefer it for the Teams calendar view;
        // Graph remains the documented fallback if that source contract is
        // unavailable in this tenant or service version.
        match tokio::time::timeout(
            TEAMS_CALENDAR_TIMEOUT,
            self.list_teams_calendar_range(start, end),
        )
        .await
        {
            Ok(Ok(week)) => return Ok(week),
            Ok(Err(error))
                if matches!(
                    error.code.as_str(),
                    "teams_scope_unavailable"
                        | "graph_error"
                        | "graph_forbidden"
                        | "graph_scope_unavailable"
                ) => {}
            Ok(Err(error)) => return Err(error),
            // A stalled Teams calendar request must not prevent the documented
            // Graph calendarView fallback from being tried. The timeout drops
            // the first future before the second request starts.
            Err(_) => {}
        }

        match tokio::time::timeout(
            GRAPH_CALENDAR_FALLBACK_TIMEOUT,
            self.list_graph_calendar_range(starts_at, ends_at),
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

    async fn list_teams_calendar_range(
        &self,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Result<CalendarRange, AppError> {
        let session = self.auth.session().await?;
        let events = chatsvc::calendar::Calendar::new(&session)
            .calendar_view(start, end)
            .await
            .map_err(|error| match error {
                chatsvc::Error::Session(error) => {
                    crate::infrastructure::security::auth_service::map_teams_session_error(error)
                }
                _ => AppError::new(
                    "teams_calendar_response",
                    "O serviço de calendário do Teams retornou uma resposta inválida.",
                ),
            })?;
        let events = events
            .into_iter()
            .map(|event| {
                let response = match event.response {
                    chatsvc::calendar::ResponseType::Organizer => Some("organizer"),
                    chatsvc::calendar::ResponseType::Accepted => Some("accepted"),
                    chatsvc::calendar::ResponseType::Tentative => Some("tentativelyAccepted"),
                    chatsvc::calendar::ResponseType::Declined => Some("declined"),
                    chatsvc::calendar::ResponseType::NotResponded => Some("notResponded"),
                };
                CalendarEvent {
                    id: event.object_id,
                    title: event.subject,
                    starts_at: event.start.to_rfc3339(),
                    ends_at: event.end.to_rfc3339(),
                    all_day: event.all_day,
                    cancelled: event.cancelled,
                    is_organizer: matches!(
                        event.response,
                        chatsvc::calendar::ResponseType::Organizer
                    ),
                    organizer_name: event.organizer_name,
                    is_recurring: event.series,
                    show_as: match event.show_as {
                        chatsvc::calendar::ShowAs::Free => "free",
                        chatsvc::calendar::ShowAs::Tentative => "tentative",
                        chatsvc::calendar::ShowAs::Busy => "busy",
                        chatsvc::calendar::ShowAs::OutOfOffice => "outOfOffice",
                        chatsvc::calendar::ShowAs::WorkingElsewhere => "workingElsewhere",
                    }
                    .to_owned(),
                    categories: Vec::new(),
                    sensitivity: "normal".to_owned(),
                    series_master_id: event.series_master_id,
                    description: event.body_preview.or_else(|| {
                        event
                            .body_html
                            .as_deref()
                            .map(chatsvc::calendar::strip_html)
                    }),
                    thread_id: event.thread_id,
                    location: event.location,
                    join_url: event.join_url,
                    reminder_minutes_before_start: event
                        .reminders
                        .first()
                        .and_then(|minutes| i32::try_from(*minutes).ok()),
                    response: response.map(str::to_owned),
                }
            })
            .collect();
        Ok(CalendarRange {
            events,
            truncated: false,
        })
    }

    async fn list_graph_calendar_range(
        &self,
        starts_at: &str,
        ends_at: &str,
    ) -> Result<CalendarRange, AppError> {
        let (start, end) = calendar_interval(starts_at, ends_at)?;
        if end - start > Duration::days(43) {
            return Err(AppError::new(
                "calendar_range",
                "O intervalo do calendário não pode ultrapassar 43 dias.",
            ));
        }
        let mut url = Url::parse(&graph_url(&["me", "calendarView"])?)
            .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
        url.query_pairs_mut()
            .append_pair("startDateTime", starts_at)
            .append_pair("endDateTime", ends_at)
            .append_pair("$top", "100")
            .append_pair(
                "$select",
                "id,seriesMasterId,type,subject,start,end,isAllDay,isCancelled,isOrganizer,showAs,sensitivity,categories,location,onlineMeeting,isReminderOn,reminderMinutesBeforeStart,responseStatus,organizer,recurrence,bodyPreview",
            );
        let mut next = Some(url.to_string());
        let mut events = Vec::new();
        let mut truncated = false;
        for _ in 0..PAGE_LIMIT {
            let Some(url) = next.take() else { break };
            let page: ODataPage<GraphEvent> = self
                .request_json(utc_request(url), "Calendars.ReadBasic")
                .await?;
            let remaining = MAX_EVENTS - events.len();
            truncated |= page.value.len() > remaining;
            events.extend(
                page.value
                    .into_iter()
                    .take(remaining)
                    .filter_map(GraphEvent::into_domain),
            );
            next = page.next_link;
            if events.len() >= MAX_EVENTS {
                break;
            }
        }
        events.sort_unstable_by(|a, b| a.starts_at.cmp(&b.starts_at).then(a.id.cmp(&b.id)));
        Ok(CalendarRange {
            events,
            truncated: truncated || next.is_some(),
        })
    }

    pub async fn schedule_calendar_meeting(
        &self,
        input: ScheduleMeeting,
    ) -> Result<CalendarEvent, AppError> {
        let title = input.title.trim();
        if title.is_empty() || title.chars().count() > 250 {
            return Err(AppError::new(
                "meeting_title",
                "Informe um título de até 250 caracteres.",
            ));
        }
        let (start, end) = calendar_interval(&input.starts_at, &input.ends_at)?;
        if end <= Utc::now() {
            return Err(AppError::new(
                "calendar_range",
                "O fim da reunião precisa estar no futuro.",
            ));
        }
        let transaction = uuid::Uuid::parse_str(&input.transaction_id).map_err(|_| {
            AppError::new("meeting_request", "O identificador da reunião é inválido.")
        })?;
        validate_reminder(input.reminder_minutes_before_start)?;
        if input.attendees.len() > 100 {
            return Err(AppError::new(
                "meeting_attendees",
                "Use até 100 endereços por reunião.",
            ));
        }
        let mut addresses = std::collections::HashSet::new();
        let mut attendees = Vec::with_capacity(input.attendees.len());
        for address in input.attendees.iter().map(|value| value.trim()) {
            if address.len() > 254
                || !address.split_once('@').is_some_and(|(name, host)| {
                    !name.is_empty() && !host.is_empty() && !host.contains('@')
                })
                || address
                    .chars()
                    .any(|ch| ch.is_whitespace() || ch.is_control() || matches!(ch, '<' | '>'))
            {
                return Err(AppError::new(
                    "meeting_attendees",
                    "Confira os e-mails dos convidados.",
                ));
            }
            if addresses.insert(address.to_lowercase()) {
                attendees.push(json!({"emailAddress": {"address": address}, "type": "required"}));
            }
        }

        let mut request = utc_request(graph_url(&["me", "events"])?);
        request.method = Method::Post;
        request.body = Some(json!({
            "subject": title,
            "start": {"dateTime": start.format("%Y-%m-%dT%H:%M:%S").to_string(), "timeZone": "UTC"},
            "end": {"dateTime": end.format("%Y-%m-%dT%H:%M:%S").to_string(), "timeZone": "UTC"},
            "attendees": attendees,
            "isOnlineMeeting": true,
            "onlineMeetingProvider": "teamsForBusiness",
            "transactionId": transaction.to_string(),
            "isReminderOn": input.reminder_minutes_before_start.is_some(),
            "reminderMinutesBeforeStart": input.reminder_minutes_before_start.unwrap_or(0),
        }));
        let event: GraphEvent = self.request_json(request, "Calendars.ReadWrite").await?;
        event.into_domain().ok_or_else(|| AppError::new(
            "graph_response",
            "O calendário recebeu a reunião, mas a resposta veio incompleta. Atualize a agenda.",
        ))
    }

    pub async fn delete_calendar_event(&self, event_id: &str) -> Result<(), AppError> {
        if event_id.trim().is_empty()
            || event_id.len() > 2048
            || event_id.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "calendar_event_id",
                "O identificador do evento é inválido.",
            ));
        }

        let mut request = Request::get(graph_url(&["me", "events", event_id])?);
        request.method = Method::Delete;
        let response = self.request(request, "Calendars.ReadWrite").await?;
        if response.status != 204 {
            return Err(AppError::new(
                "graph_response",
                "O Microsoft Graph não confirmou a remoção do evento.",
            ));
        }
        Ok(())
    }

    pub async fn respond_to_calendar_event(
        &self,
        event_id: &str,
        response: CalendarResponse,
        comment: Option<&str>,
        send_response: bool,
    ) -> Result<(), AppError> {
        if event_id.trim().is_empty()
            || event_id.len() > 2048
            || event_id.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "calendar_event_id",
                "O identificador do evento é inválido.",
            ));
        }
        let action = match response {
            CalendarResponse::Accept => "accept",
            CalendarResponse::TentativelyAccept => "tentativelyAccept",
            CalendarResponse::Decline => "decline",
        };
        let mut request = Request::get(graph_url(&["me", "events", event_id, action])?);
        request.method = Method::Post;
        let comment = comment.map(str::trim).filter(|comment| !comment.is_empty());
        request.body = Some(match comment {
            Some(comment) => json!({ "sendResponse": send_response, "comment": comment }),
            None => json!({ "sendResponse": send_response }),
        });
        let result = self.request(request, "Calendars.ReadWrite").await?;
        if result.status != 202 {
            return Err(AppError::new(
                "graph_response",
                "O Microsoft Graph não confirmou sua resposta ao convite.",
            ));
        }
        Ok(())
    }

    pub async fn update_calendar_event(
        &self,
        input: EditCalendarEvent,
    ) -> Result<CalendarEvent, AppError> {
        if input.event_id.trim().is_empty()
            || input.event_id.len() > 2048
            || input.event_id.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "calendar_event_id",
                "O identificador do evento é inválido.",
            ));
        }
        let title = input.title.trim();
        if title.is_empty() || title.chars().count() > 250 {
            return Err(AppError::new(
                "meeting_title",
                "Informe um título de até 250 caracteres.",
            ));
        }
        let (start, end) = calendar_interval(&input.starts_at, &input.ends_at)?;
        validate_reminder(input.reminder_minutes_before_start)?;
        let mut request = Request::get(graph_url(&["me", "events", &input.event_id])?);
        request.method = Method::Patch;
        request
            .headers
            .push(("Prefer".into(), "outlook.timezone=\"UTC\"".into()));
        request.body = Some(json!({
            "subject": title,
            "start": {"dateTime": start.format("%Y-%m-%dT%H:%M:%S").to_string(), "timeZone": "UTC"},
            "end": {"dateTime": end.format("%Y-%m-%dT%H:%M:%S").to_string(), "timeZone": "UTC"},
            "isReminderOn": input.reminder_minutes_before_start.is_some(),
            "reminderMinutesBeforeStart": input.reminder_minutes_before_start.unwrap_or(0),
        }));
        let event: GraphEvent = self.request_json(request, "Calendars.ReadWrite").await?;
        event.into_domain().ok_or_else(|| {
            AppError::new(
                "graph_response",
                "O Graph atualizou o evento, mas a resposta veio incompleta. Atualize a agenda.",
            )
        })
    }
}

fn move_past_duplicate_to_tomorrow(body: &mut serde_json::Map<String, serde_json::Value>) {
    let Some(start) = body
        .get("start")
        .and_then(serde_json::Value::as_object)
        .and_then(|date| date.get("dateTime"))
        .and_then(serde_json::Value::as_str)
    else {
        return;
    };
    let Some(end) = body
        .get("end")
        .and_then(serde_json::Value::as_object)
        .and_then(|date| date.get("dateTime"))
        .and_then(serde_json::Value::as_str)
    else {
        return;
    };
    let (Some(start_time), Some(end_time)) =
        (parse_graph_datetime(start), parse_graph_datetime(end))
    else {
        return;
    };
    if start_time >= Utc::now() {
        return;
    }
    let shift = Duration::days(1);
    let new_start = shift_graph_datetime(start, shift, start_time);
    let new_end = shift_graph_datetime(end, shift, end_time);
    if let Some(value) = body
        .get_mut("start")
        .and_then(serde_json::Value::as_object_mut)
        .and_then(|date| date.get_mut("dateTime"))
    {
        *value = json!(new_start);
    }
    if let Some(value) = body
        .get_mut("end")
        .and_then(serde_json::Value::as_object_mut)
        .and_then(|date| date.get_mut("dateTime"))
    {
        *value = json!(new_end);
    }
}

fn shift_graph_datetime(value: &str, shift: Duration, parsed: DateTime<Utc>) -> String {
    if value.ends_with('Z')
        || value.contains('+')
        || value.get(11..).is_some_and(|time| time.contains('-'))
    {
        (parsed + shift).to_rfc3339_opts(SecondsFormat::Millis, true)
    } else {
        (parsed.naive_utc() + shift)
            .format("%Y-%m-%dT%H:%M:%S%.f")
            .to_string()
    }
}

fn parse_graph_datetime(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|time| time.with_timezone(&Utc))
        .or_else(|| {
            NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S%.f")
                .ok()
                .map(|time| time.and_utc())
        })
}

fn validate_reminder(minutes: Option<i32>) -> Result<(), AppError> {
    if minutes.is_some_and(|value| value < 0) {
        return Err(AppError::new(
            "calendar_reminder",
            "O lembrete precisa ser zero ou um número positivo de minutos.",
        ));
    }
    Ok(())
}

fn calendar_interval(start: &str, end: &str) -> Result<(DateTime<Utc>, DateTime<Utc>), AppError> {
    let parse = |value| DateTime::parse_from_rfc3339(value).map(|date| date.with_timezone(&Utc));
    match (parse(start), parse(end)) {
        (Ok(start), Ok(end)) if start < end => Ok((start, end)),
        _ => Err(AppError::new(
            "calendar_range",
            "Informe um horário de fim posterior ao início.",
        )),
    }
}

fn utc_request(url: String) -> Request {
    let mut request = Request::get(url);
    request
        .headers
        .push(("Prefer".into(), "outlook.timezone=\"UTC\"".into()));
    request
}

pub fn teams_meeting_url(value: &str) -> Option<Url> {
    let url = Url::parse(value).ok()?;
    let teams_host = matches!(
        url.host_str(),
        Some("teams.microsoft.com" | "teams.cloud.microsoft")
    );
    let join_path = url.path().starts_with("/l/meetup-join/") || url.path().starts_with("/meet/");
    (url.scheme() == "https"
        && teams_host
        && join_path
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none())
    .then_some(url)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphEvent {
    id: String,
    series_master_id: Option<String>,
    event_type: Option<String>,
    subject: Option<String>,
    start: GraphDate,
    end: GraphDate,
    #[serde(default)]
    is_all_day: bool,
    #[serde(default)]
    is_cancelled: bool,
    #[serde(default)]
    is_organizer: bool,
    show_as: Option<String>,
    #[serde(default)]
    categories: Option<Vec<String>>,
    sensitivity: Option<String>,
    location: Option<GraphLocation>,
    online_meeting: Option<GraphOnlineMeeting>,
    #[serde(default)]
    is_reminder_on: bool,
    #[serde(default)]
    reminder_minutes_before_start: i32,
    response_status: Option<GraphResponseStatus>,
    organizer: Option<GraphOrganizer>,
    recurrence: Option<serde_json::Value>,
    body_preview: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphOrganizer {
    email_address: Option<GraphEmailAddress>,
}

impl GraphEvent {
    fn into_domain(self) -> Option<CalendarEvent> {
        Some(CalendarEvent {
            id: self.id,
            title: self
                .subject
                .filter(|title| !title.trim().is_empty())
                .unwrap_or_else(|| "Sem título".into()),
            starts_at: self.start.utc_iso()?,
            ends_at: self.end.utc_iso()?,
            all_day: self.is_all_day,
            cancelled: self.is_cancelled,
            is_organizer: self.is_organizer,
            organizer_name: self
                .organizer
                .and_then(|organizer| organizer.email_address)
                .and_then(|address| address.name)
                .filter(|name| !name.trim().is_empty()),
            // calendarView returns individual occurrences; recurrence is commonly
            // present only on the series master, while seriesMasterId identifies
            // each expanded occurrence.
            is_recurring: self.recurrence.is_some()
                || self.series_master_id.as_ref().is_some()
                || matches!(
                    self.event_type.as_deref(),
                    Some("occurrence" | "exception" | "seriesMaster")
                ),
            show_as: graph_show_as(self.show_as.as_deref()).to_owned(),
            categories: self.categories.unwrap_or_default(),
            sensitivity: self.sensitivity.unwrap_or_else(|| "normal".into()),
            series_master_id: self.series_master_id,
            description: self.body_preview.filter(|body| !body.trim().is_empty()),
            thread_id: None,
            location: self
                .location
                .and_then(|location| location.display_name)
                .filter(|name| !name.trim().is_empty()),
            join_url: self
                .online_meeting
                .and_then(|meeting| meeting.join_url)
                .and_then(|url| teams_meeting_url(&url))
                .map(|url| url.to_string()),
            reminder_minutes_before_start: self
                .is_reminder_on
                .then_some(self.reminder_minutes_before_start),
            response: self.response_status.and_then(|status| status.response),
        })
    }
}

fn validate_calendar_event_id(event_id: &str) -> Result<(), AppError> {
    if event_id.trim().is_empty() || event_id.len() > 2048 || event_id.chars().any(char::is_control)
    {
        Err(AppError::new(
            "calendar_event_id",
            "O identificador do evento é inválido.",
        ))
    } else {
        Ok(())
    }
}

fn validate_calendar_recipients(recipients: Vec<String>) -> Result<Vec<String>, AppError> {
    let mut result = Vec::new();
    for address in recipients
        .into_iter()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
    {
        let Some((local, host)) = address.split_once('@') else {
            return Err(AppError::new(
                "calendar_forward_recipients",
                "Confira os endereços de email dos destinatários.",
            ));
        };
        if address.len() > 254
            || local.is_empty()
            || !host.contains('.')
            || host.contains('@')
            || address
                .chars()
                .any(|ch| ch.is_whitespace() || ch.is_control() || matches!(ch, '<' | '>'))
        {
            return Err(AppError::new(
                "calendar_forward_recipients",
                "Confira os endereços de email dos destinatários.",
            ));
        }
        if !result
            .iter()
            .any(|current: &String| current.eq_ignore_ascii_case(&address))
        {
            result.push(address);
        }
    }
    if result.is_empty() || result.len() > 100 {
        return Err(AppError::new(
            "calendar_forward_recipients",
            "Informe de 1 a 100 destinatários.",
        ));
    }
    Ok(result)
}

fn graph_show_as(value: Option<&str>) -> &'static str {
    match value {
        Some(value) if value.eq_ignore_ascii_case("free") => "free",
        Some(value) if value.eq_ignore_ascii_case("tentative") => "tentative",
        Some(value) if value.eq_ignore_ascii_case("busy") => "busy",
        Some(value)
            if value.eq_ignore_ascii_case("oof") || value.eq_ignore_ascii_case("outOfOffice") =>
        {
            "outOfOffice"
        }
        Some(value) if value.eq_ignore_ascii_case("workingElsewhere") => "workingElsewhere",
        _ => "unknown",
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphResponseStatus {
    response: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphDate {
    date_time: String,
    time_zone: String,
}

impl GraphDate {
    fn utc_iso(self) -> Option<String> {
        let utc = match DateTime::parse_from_rfc3339(&self.date_time) {
            Ok(time) => time.with_timezone(&Utc),
            Err(_) if self.time_zone.eq_ignore_ascii_case("UTC") => {
                NaiveDateTime::parse_from_str(&self.date_time, "%Y-%m-%dT%H:%M:%S%.f")
                    .ok()?
                    .and_utc()
            }
            Err(_) => return None,
        };
        Some(utc.to_rfc3339_opts(SecondsFormat::Millis, true))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphLocation {
    display_name: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphOnlineMeeting {
    join_url: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphEventAttendeeList {
    id: String,
    #[serde(default)]
    attendees: Vec<GraphAttendee>,
    #[serde(default)]
    hide_attendees: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphAttendee {
    email_address: Option<GraphEmailAddress>,
    #[serde(rename = "type")]
    attendee_type: Option<String>,
    status: Option<GraphAttendeeStatus>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphEmailAddress {
    name: Option<String>,
    address: Option<String>,
}

#[derive(Deserialize)]
struct GraphAttendeeStatus {
    response: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphOnlineMeetingRef {
    id: String,
    join_web_url: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphTranscript {
    id: String,
    created_date_time: Option<String>,
    end_date_time: Option<String>,
}

#[derive(Deserialize)]
struct GraphTranscriptId {
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphAttendanceReport {
    id: String,
    total_participant_count: Option<u32>,
    meeting_start_date_time: Option<String>,
    meeting_end_date_time: Option<String>,
}

#[derive(Deserialize)]
struct GraphAttendanceReportId {
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphAttendanceRecord {
    email_address: Option<String>,
    role: Option<String>,
    total_attendance_in_seconds: Option<i32>,
    identity: Option<GraphAttendanceIdentity>,
    #[serde(default)]
    attendance_intervals: Vec<GraphAttendanceInterval>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphAttendanceIdentity {
    display_name: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphAttendanceInterval {
    join_date_time: Option<String>,
    leave_date_time: Option<String>,
}
