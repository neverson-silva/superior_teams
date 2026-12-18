use super::*;

pub(super) fn teams_calendar_event(value: &Value) -> Option<CalendarEvent> {
    let id = value
        .get("objectId")
        .or_else(|| value.get("id"))?
        .as_str()?
        .to_owned();
    let time = |key: &str| -> Option<String> {
        let raw = value.get(key)?.as_str()?;
        let parsed = chrono::DateTime::parse_from_rfc3339(raw)
            .map(|time| time.with_timezone(&Utc))
            .or_else(|_| {
                chrono::NaiveDateTime::parse_from_str(raw, "%Y-%m-%dT%H:%M:%S%.f")
                    .map(|time| time.and_utc())
            })
            .ok()?;
        Some(parsed.to_rfc3339())
    };
    let starts_at = time("startTime")?;
    let ends_at = time("endTime")?;
    let text = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
    };
    let response = if value.get("isOrganizer").and_then(Value::as_bool) == Some(true) {
        Some("organizer")
    } else {
        match text("myResponseType") {
            Some("Organizer") => Some("organizer"),
            Some("Accepted") => Some("accepted"),
            Some("TentativelyAccepted" | "Tentative") => Some("tentativelyAccepted"),
            Some("Declined") => Some("declined"),
            Some(_) => Some("notResponded"),
            None => None,
        }
    };
    let join_url = text("skypeTeamsMeetingUrl")
        .or_else(|| text("joinUrl"))
        .or_else(|| {
            value
                .pointer("/onlineMeeting/joinUrl")
                .and_then(Value::as_str)
        })
        .or_else(|| text("onlineMeetingUrl"))
        .map(str::to_owned);
    let thread_id = text("threadId")
        .map(str::to_owned)
        .or_else(|| {
            let data = value.get("skypeTeamsData").and_then(|data| {
                data.as_object().map(|_| data.clone()).or_else(|| {
                    data.as_str()
                        .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
                })
            })?;
            data.get("cid")?.as_str().map(str::to_owned)
        })
        .or_else(|| {
            join_url
                .as_deref()
                .and_then(extract_thread_id_from_join_url)
        });
    let description = text("bodyPreview")
        .map(str::to_owned)
        .or_else(|| text("bodyContent").map(strip_calendar_html));
    let show_as = match text("showAs") {
        Some("Free") => "free",
        Some("Tentative") => "tentative",
        Some("Oof") => "outOfOffice",
        Some("WorkingElsewhere") => "workingElsewhere",
        _ => "busy",
    };
    let recurring = value.get("isRecurring").and_then(Value::as_bool) == Some(true)
        || value.get("isSeriesMaster").and_then(Value::as_bool) == Some(true)
        || matches!(
            text("eventType").or_else(|| text("type")),
            Some("occurrence" | "exception" | "seriesMaster")
        )
        || value
            .get("seriesMasterId")
            .and_then(Value::as_str)
            .is_some()
        || value.get("recurrence").is_some();
    Some(CalendarEvent {
        id,
        title: text("subject").unwrap_or_default().to_owned(),
        starts_at,
        ends_at,
        all_day: value.get("isAllDayEvent").and_then(Value::as_bool) == Some(true)
            || value.get("isAllDay").and_then(Value::as_bool) == Some(true),
        cancelled: value.get("isCancelled").and_then(Value::as_bool) == Some(true),
        is_organizer: response == Some("organizer"),
        organizer_name: text("organizerName").map(str::to_owned),
        is_recurring: recurring,
        show_as: show_as.to_owned(),
        categories: Vec::new(),
        sensitivity: "normal".to_owned(),
        series_master_id: text("seriesMasterId")
            .or_else(|| text("seriesMasterObjectId"))
            .map(str::to_owned),
        description: description.filter(|value| !value.trim().is_empty()),
        thread_id,
        location: text("locationDisplayName")
            .or_else(|| text("location"))
            .map(str::to_owned)
            .or_else(|| {
                value
                    .pointer("/location/displayName")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            }),
        is_online_meeting: value.get("isOnlineMeeting").and_then(Value::as_bool) == Some(true)
            || join_url.is_some(),
        join_url,
        reminder_minutes_before_start: None,
        response: response.map(str::to_owned),
    })
}

pub(super) fn strip_calendar_html(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut inside_tag = false;
    for character in input.chars() {
        match character {
            '<' => {
                inside_tag = true;
                output.push(' ');
            }
            '>' => inside_tag = false,
            _ if !inside_tag => output.push(character),
            _ => {}
        }
    }
    output
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn graph_calendar_event(value: Value) -> Option<CalendarEvent> {
    let id = value.get("id")?.as_str()?.to_owned();
    let date_time = |key: &str| -> Option<String> {
        let raw = value.get(key)?.get("dateTime")?.as_str()?;
        let parsed = chrono::DateTime::parse_from_rfc3339(raw)
            .or_else(|_| chrono::DateTime::parse_from_rfc3339(&format!("{raw}Z")))
            .ok()?;
        Some(parsed.with_timezone(&Utc).to_rfc3339())
    };
    let starts_at = date_time("start")?;
    let ends_at = date_time("end")?;
    let online_url = value
        .pointer("/onlineMeeting/joinUrl")
        .or_else(|| value.get("onlineMeetingUrl"))
        .and_then(Value::as_str)
        .and_then(super::meeting::validated_teams_join_url);
    let thread_id = online_url
        .as_deref()
        .and_then(extract_thread_id_from_join_url);
    let event_type = value
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let series_master_id = value
        .get("seriesMasterId")
        .and_then(Value::as_str)
        .map(str::to_owned);
    Some(CalendarEvent {
        id,
        title: value
            .get("subject")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(crate::domain::calendar::UNTITLED_CALENDAR_EVENT_TITLE_MARKER)
            .to_owned(),
        starts_at,
        ends_at,
        all_day: value
            .get("isAllDay")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        cancelled: value
            .get("isCancelled")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        is_organizer: value
            .get("isOrganizer")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        organizer_name: value
            .pointer("/organizer/emailAddress/name")
            .and_then(Value::as_str)
            .map(str::to_owned),
        is_recurring: value.get("recurrence").is_some()
            || series_master_id.is_some()
            || matches!(event_type, "occurrence" | "exception" | "seriesMaster"),
        show_as: value
            .get("showAs")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_owned(),
        categories: value
            .get("categories")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
        sensitivity: value
            .get("sensitivity")
            .and_then(Value::as_str)
            .unwrap_or("normal")
            .to_owned(),
        series_master_id,
        description: value
            .get("bodyPreview")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned),
        thread_id,
        location: value
            .pointer("/location/displayName")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned),
        is_online_meeting: value.get("isOnlineMeeting").and_then(Value::as_bool) == Some(true)
            || online_url.is_some(),
        join_url: online_url,
        reminder_minutes_before_start: value
            .get("isReminderOn")
            .and_then(Value::as_bool)
            .filter(|on| *on)
            .and_then(|_| {
                value
                    .get("reminderMinutesBeforeStart")
                    .and_then(Value::as_i64)
            })
            .and_then(|n| i32::try_from(n).ok()),
        response: value
            .pointer("/responseStatus/response")
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}

pub(super) fn extract_thread_id_from_join_url(join_url: &str) -> Option<String> {
    let parsed = Url::parse(join_url).ok()?;
    let segments: Vec<&str> = parsed.path_segments()?.collect();
    let idx = segments
        .iter()
        .position(|seg| seg.eq_ignore_ascii_case("meetup-join"))?;
    let raw = segments.get(idx + 1)?;
    let decoded = percent_encoding::percent_decode_str(raw)
        .decode_utf8()
        .ok()?
        .into_owned();
    (decoded.starts_with("19:") && decoded.contains("@thread")).then_some(decoded)
}
