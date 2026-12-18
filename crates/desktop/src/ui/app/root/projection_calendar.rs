use super::*;

pub(super) fn attendee_response(value: &str) -> crate::ui::calendar::AttendeeResponse {
    match value {
        "accepted" => crate::ui::calendar::AttendeeResponse::Accepted,
        "declined" => crate::ui::calendar::AttendeeResponse::Declined,
        "tentativelyAccepted" | "tentative" => crate::ui::calendar::AttendeeResponse::Tentative,
        _ => crate::ui::calendar::AttendeeResponse::NoReply,
    }
}

pub(super) fn sanitize_filename(value: &str) -> String {
    let filename = value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | ' ') {
                character
            } else {
                '_'
            }
        })
        .collect::<String>()
        .trim()
        .to_owned();
    if filename.is_empty() {
        "event".into()
    } else {
        filename
    }
}

pub(super) fn escape_ics(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('\r', "")
        .replace('\n', "\\n")
        .replace(',', "\\,")
        .replace(';', "\\;")
}

pub(super) fn calendar_event_ics(event: &CalendarEvent) -> String {
    let stamp = |instant: chrono::DateTime<Utc>| instant.format("%Y%m%dT%H%M%SZ").to_string();
    let local_datetime = |value: &str, fallback_date: NaiveDate, fallback_time: &str| {
        let time = NaiveTime::parse_from_str(fallback_time, "%H:%M")
            .or_else(|_| NaiveTime::parse_from_str(fallback_time, "%H:%M:%S"))
            .unwrap_or(NaiveTime::MIN);
        let local =
            parse_calendar_local_datetime(value).unwrap_or_else(|| fallback_date.and_time(time));
        Local
            .from_local_datetime(&local)
            .single()
            .unwrap_or_else(|| Local.from_utc_datetime(&local))
            .with_timezone(&Utc)
    };
    let raw_instant = |value: &str| {
        chrono::DateTime::parse_from_rfc3339(value)
            .ok()
            .map(|instant| instant.with_timezone(&Utc))
    };
    let now = stamp(Utc::now());
    let start = raw_instant(&event.starts_at).unwrap_or_else(|| {
        local_datetime(
            &event.account_starts_at,
            event.event_date,
            &event.start_time,
        )
    });
    let end = raw_instant(&event.ends_at).unwrap_or_else(|| {
        local_datetime(&event.account_ends_at, event.event_date, &event.end_time)
    });
    let all_day_end = event
        .event_end_date
        .unwrap_or_else(|| event.event_date + Duration::days(1));
    let mut lines = vec![
        "BEGIN:VCALENDAR".to_owned(),
        "VERSION:2.0".to_owned(),
        "PRODID:-//SuperiorTeams//Calendar//".to_owned(),
        "CALSCALE:GREGORIAN".to_owned(),
        "BEGIN:VEVENT".to_owned(),
        format!("UID:{}", escape_ics(&event.event_id)),
        format!("DTSTAMP:{now}"),
        if event.all_day {
            let all_day_start = parse_date(&event.account_starts_at).unwrap_or(event.event_date);
            format!("DTSTART;VALUE=DATE:{}", all_day_start.format("%Y%m%d"))
        } else {
            format!("DTSTART:{}", stamp(start))
        },
        if event.all_day {
            format!("DTEND;VALUE=DATE:{}", all_day_end.format("%Y%m%d"))
        } else {
            format!("DTEND:{}", stamp(end))
        },
        format!("SUMMARY:{}", escape_ics(&event.title)),
    ];
    if !event.description.is_empty() {
        lines.push(format!("DESCRIPTION:{}", escape_ics(&event.description)));
    }
    if !event.location.is_empty() {
        lines.push(format!("LOCATION:{}", escape_ics(&event.location)));
    }
    if !event.join_url.is_empty() {
        lines.push(format!("URL:{}", escape_ics(&event.join_url)));
    }
    if !event.category.is_empty() {
        lines.push(format!(
            "CATEGORIES:{}",
            event
                .category
                .split(", ")
                .map(escape_ics)
                .collect::<Vec<_>>()
                .join(",")
        ));
    }
    lines.push(format!(
        "CLASS:{}",
        if event.sensitivity == "confidential" {
            "CONFIDENTIAL"
        } else if event.is_private {
            "PRIVATE"
        } else {
            "PUBLIC"
        }
    ));
    lines.push("END:VEVENT".into());
    lines.push("END:VCALENDAR".into());
    lines.join("\r\n") + "\r\n"
}

pub(super) fn parse_date(value: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(value.get(..10)?, "%Y-%m-%d").ok()
}

pub(super) fn parse_calendar_local_datetime(value: &str) -> Option<chrono::NaiveDateTime> {
    chrono::NaiveDateTime::parse_from_str(value.get(..19)?, "%Y-%m-%dT%H:%M:%S")
        .ok()
        .or_else(|| {
            chrono::DateTime::parse_from_rfc3339(value)
                .ok()
                .map(|datetime| datetime.with_timezone(&Local).naive_local())
        })
}

pub(super) fn format_calendar_datetime(locale: Locale, value: chrono::NaiveDateTime) -> String {
    match locale.resolved() {
        Locale::EnUs => value.format("%m/%d/%Y, %I:%M:%S %p").to_string(),
        Locale::PtBr | Locale::Es | Locale::Fr | Locale::System => {
            value.format("%d/%m/%Y %H:%M:%S").to_string()
        }
    }
}

pub(super) fn project_calendar_events(json: &str) -> Vec<CalendarEvent> {
    parse_rows(json)
        .iter()
        .filter_map(|row| {
            let starts_at = value_string(row, &["accountStartsAt", "startsAt"]);
            let ends_at = value_string(row, &["accountEndsAt", "endsAt"]);
            let date = parse_date(&starts_at)?;
            let mut event = CalendarEvent::new(
                value_string(row, &["id", "eventId"]),
                string(row, "title"),
                date,
                starts_at.get(11..16).unwrap_or("").to_owned(),
                ends_at.get(11..16).unwrap_or("").to_owned(),
            );
            event.account_starts_at = starts_at.clone();
            event.account_ends_at = ends_at.clone();
            event.starts_at = value_string(row, &["startsAt"]);
            event.ends_at = value_string(row, &["endsAt"]);
            event.series_master_id = string(row, "seriesMasterId");
            event.event_end_date = parse_date(&ends_at);
            event.repeat_rule = if row
                .get("isRecurring")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                "series".into()
            } else {
                "none".into()
            };
            event.all_day = row.get("allDay").and_then(Value::as_bool).unwrap_or(false);
            event.cancelled = row
                .get("cancelled")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            event.location = string(row, "location");
            event.is_online_meeting = row
                .get("isOnlineMeeting")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            event.description = string(row, "description");
            event.organizer_name = string(row, "organizerName");
            event.is_organizer = row
                .get("isOrganizer")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            event.join_url = string(row, "joinUrl");
            event.is_online_meeting |= !event.join_url.trim().is_empty();
            event.chat_target = string(row, "threadId");
            event.response = attendee_response(&string(row, "response"));
            event.response_status = string(row, "response");
            event.show_as = string(row, "showAs");
            if event.show_as.is_empty() {
                event.show_as = "unknown".into();
            }
            event.category = row
                .get("categories")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            event.is_private = matches!(
                string(row, "sensitivity").as_str(),
                "private" | "confidential"
            );
            event.sensitivity = string(row, "sensitivity");
            event.color = if event.show_as == "outOfOffice" {
                Theme::dark().color_rgb("calendarEventOutOfOffice")
            } else {
                Theme::dark().color_rgb("calendarEventBusy")
            };
            event.duration_minutes = match (
                chrono::DateTime::parse_from_rfc3339(&value_string(row, &["startsAt"])),
                chrono::DateTime::parse_from_rfc3339(&value_string(row, &["endsAt"])),
            ) {
                (Ok(start), Ok(end)) => ((end.timestamp_millis() - start.timestamp_millis()) as f64
                    / 60_000.0)
                    .round() as i32,
                _ => 0,
            };
            event.reminder_minutes_before_start = row
                .get("reminderMinutesBeforeStart")
                .and_then(Value::as_i64)
                .map(|minutes| minutes as i32)
                .unwrap_or(-1);
            Some(event)
        })
        .collect()
}

pub(super) fn project_categories(json: &str) -> Vec<String> {
    let rows = parse_rows(json);
    if rows.is_empty() {
        return Vec::new();
    }
    rows.iter()
        .filter_map(|row| row.get("name").and_then(Value::as_str).map(str::to_owned))
        .collect()
}

pub(super) fn project_calendar_working_days(json: &str) -> Vec<u32> {
    let fallback = vec![0, 1, 2, 3, 4];
    let Ok(value) = serde_json::from_str::<Value>(json) else {
        return fallback;
    };
    let Some(days) = value.get("daysOfWeek").and_then(Value::as_array) else {
        return fallback;
    };
    let mut projected = days
        .iter()
        .filter_map(Value::as_str)
        .filter_map(|day| match day.to_ascii_lowercase().as_str() {
            "monday" => Some(0),
            "tuesday" => Some(1),
            "wednesday" => Some(2),
            "thursday" => Some(3),
            "friday" => Some(4),
            "saturday" => Some(5),
            "sunday" => Some(6),
            _ => None,
        })
        .collect::<Vec<_>>();
    projected.sort_unstable();
    projected.dedup();
    if projected.is_empty() {
        fallback
    } else {
        projected
    }
}

pub(super) fn project_calendar_search_results(
    json: &str,
    locale: Locale,
) -> Vec<EventSearchResult> {
    parse_rows(json)
        .iter()
        .map(|row| {
            let starts_at = value_string(row, &["accountStartsAt", "startsAt"]);
            let all_day = row.get("allDay").and_then(Value::as_bool).unwrap_or(false);
            let date = parse_date(&starts_at);
            EventSearchResult {
                title: string(row, "title"),
                people: value_string(row, &["location", "organizerName"]),
                hour: if all_day {
                    tr(locale, "calendar.eventPopover.allDay", "Dia todo").to_string()
                } else {
                    starts_at.get(11..16).unwrap_or_default().to_owned()
                },
                event_id: value_string(row, &["id", "eventId"]),
                starts_at,
                date_label: date
                    .map(|date| date.format("%Y-%m-%d").to_string())
                    .unwrap_or_default(),
            }
        })
        .collect()
}

pub(super) fn add_months(date: NaiveDate, months: i32) -> NaiveDate {
    let month_index = date.year() * 12 + date.month0() as i32 + months;
    let year = month_index.div_euclid(12);
    let month = month_index.rem_euclid(12) as u32 + 1;
    let day = date.day().min(days_in_month(year, month));
    NaiveDate::from_ymd_opt(year, month, day).unwrap_or(date)
}

pub(super) fn days_in_month(year: i32, month: u32) -> u32 {
    (28..=31)
        .rev()
        .find(|day| NaiveDate::from_ymd_opt(year, month, *day).is_some())
        .unwrap_or(28)
}

pub(super) fn calendar_bounds(
    view: CalendarViewKind,
    date: NaiveDate,
    first_day_of_week: u32,
    work_week_days: &[u32],
) -> (String, String) {
    // Month/week ranges follow the locale's first day. Work week spans the
    // first through last configured mailbox working day. Bounds are account
    // wall-clock strings without a UTC suffix for backend time-zone parsing.
    let week_start = |value: NaiveDate| {
        let offset = (value.weekday().num_days_from_sunday() + 7 - first_day_of_week) % 7;
        value - Duration::days(i64::from(offset))
    };
    let (start, end) = match view {
        CalendarViewKind::Month => {
            let first = date.with_day(1).unwrap_or(date);
            let offset = (first.weekday().num_days_from_sunday() + 7 - first_day_of_week) % 7;
            let count = (offset + days_in_month(first.year(), first.month())).div_ceil(7) * 7;
            let start = week_start(first);
            (start, start + Duration::days(i64::from(count)))
        }
        CalendarViewKind::Week | CalendarViewKind::Agenda => {
            let start = week_start(date);
            (start, start + Duration::days(7))
        }
        CalendarViewKind::WorkWeek => {
            let monday = date - Duration::days(i64::from(date.weekday().num_days_from_monday()));
            let mut offsets = work_week_days
                .iter()
                .copied()
                .filter(|offset| *offset < 7)
                .collect::<Vec<_>>();
            offsets.sort_unstable();
            offsets.dedup();
            if offsets.is_empty() {
                offsets.extend(0..5);
            }
            let start = monday + Duration::days(i64::from(offsets[0]));
            let end = monday + Duration::days(i64::from(*offsets.last().unwrap_or(&4)) + 1);
            (start, end)
        }
        CalendarViewKind::Day => (date, date + Duration::days(1)),
        CalendarViewKind::Days(count) => {
            let count = i64::from(count.clamp(1, 7));
            (date, date + Duration::days(count))
        }
    };
    (format!("{start}T00:00:00"), format!("{end}T00:00:00"))
}
