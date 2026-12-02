use crate::{
    AppState,
    domain::calendar::{
        CachedCalendarRange, CalendarAvailability, CalendarCategory, CalendarEvent,
        CalendarPersonalPatch, CalendarRange, CalendarResponse, EditCalendarEvent,
        ForwardCalendarEvent, ScheduleMeeting,
    },
    domain::message::same_user,
    errors::AppError,
};
use std::time::Duration;
use tauri::State;

async fn ensure_calendar_account_identity(state: &AppState) -> Result<(), AppError> {
    let current_id = state.database.current_user_id().await?;
    if !current_id
        .as_deref()
        .is_some_and(|id| !id.trim().is_empty())
    {
        state.engine.ensure_current_user_id().await?;
    }
    Ok(())
}

#[tauri::command]
pub async fn get_account_time_zone(
    account_id: String,
    state: State<'_, AppState>,
) -> Result<Option<String>, AppError> {
    let Some(local_id) = state.database.current_user_id().await? else {
        return Ok(None);
    };
    if !same_user(&local_id, &account_id) {
        return Ok(None);
    }
    let object_id = local_id.trim().to_ascii_lowercase();
    let object_id = object_id.strip_prefix("8:orgid:").unwrap_or(&object_id);
    let Ok(object_id) = uuid::Uuid::parse_str(object_id) else {
        return Ok(None);
    };
    let time_zone = tokio::time::timeout(
        Duration::from_secs(35),
        state.graph.mailbox_time_zone(&object_id.to_string()),
    )
    .await
    .map_err(|_| {
        AppError::new(
            "calendar_time_zone_timeout",
            "O fuso horário da conta não foi recebido a tempo.",
        )
    })??;

    Ok(state
        .database
        .current_user_id()
        .await?
        .filter(|current_id| same_user(current_id, &local_id))
        .and(time_zone))
}

#[tauri::command]
pub async fn list_calendar_range(
    starts_at: String,
    ends_at: String,
    state: State<'_, AppState>,
) -> Result<CalendarRange, AppError> {
    // Calendar snapshots are scoped by account. Resolve the identity before
    // fetching or persisting so an early startup race cannot silently skip it.
    ensure_calendar_account_identity(&state).await?;
    let range = match tokio::time::timeout(
        // A Microsoft token refresh can take several seconds. Give
        // each calendar provider one bounded attempt without cancelling token
        // renewal before the Graph fallback runs.
        Duration::from_secs(135),
        state.graph.list_calendar_range(&starts_at, &ends_at),
    )
    .await
    {
        Ok(result) => result?,
        Err(_) => Err(AppError::new(
            "calendar_timeout",
            "A agenda demorou para responder. Verifique sua conexão e tente novamente.",
        ))?,
    };
    // The durable cache is a read-through snapshot. A cache write failure must
    // not turn a successful Graph response into a failed calendar refresh.
    if let Err(error) = state
        .database
        .save_calendar_range(starts_at, ends_at, range.clone())
        .await
    {
        eprintln!("[calendar-cache] persist-failed code={}", error.code);
    }
    Ok(range)
}

#[tauri::command]
pub async fn get_cached_calendar_range(
    starts_at: String,
    ends_at: String,
    state: State<'_, AppState>,
) -> Result<Option<CachedCalendarRange>, AppError> {
    ensure_calendar_account_identity(&state).await?;
    state
        .database
        .cached_calendar_range(starts_at, ends_at)
        .await
}

#[tauri::command]
pub async fn sync_calendar_range_cache(
    starts_at: String,
    ends_at: String,
    force_refresh: Option<bool>,
    state: State<'_, AppState>,
) -> Result<crate::domain::calendar::CalendarSyncSummary, AppError> {
    ensure_calendar_account_identity(&state).await?;
    if !force_refresh.unwrap_or(false) {
        if state
            .database
            .calendar_range_cache_is_fresh(starts_at.clone(), ends_at.clone())
            .await?
        {
            return Ok(crate::domain::calendar::CalendarSyncSummary {
                event_count: None,
                skipped_fresh_cache: true,
            });
        }
    }
    let range = match tokio::time::timeout(
        Duration::from_secs(135),
        state.graph.list_calendar_range(&starts_at, &ends_at),
    )
    .await
    {
        Ok(result) => result?,
        Err(_) => {
            return Err(AppError::new(
                "calendar_timeout",
                "A agenda demorou para responder.",
            ));
        }
    };
    let event_count = range.events.len();
    state
        .database
        .save_calendar_range(starts_at, ends_at, range)
        .await?;
    Ok(crate::domain::calendar::CalendarSyncSummary {
        event_count: Some(event_count),
        skipped_fresh_cache: false,
    })
}

#[tauri::command]
pub async fn list_calendar_transcripts(
    join_url: String,
    state: State<'_, AppState>,
) -> Result<crate::domain::calendar::CalendarTranscriptList, AppError> {
    state.graph.list_calendar_transcripts(&join_url).await
}

#[tauri::command]
pub async fn list_calendar_attendance_reports(
    join_url: String,
    state: State<'_, AppState>,
) -> Result<crate::domain::calendar::CalendarAttendanceReportList, AppError> {
    state
        .graph
        .list_calendar_attendance_reports(&join_url)
        .await
}

#[tauri::command]
pub async fn list_calendar_attendance_records(
    join_url: String,
    report_id: String,
    state: State<'_, AppState>,
) -> Result<crate::domain::calendar::CalendarAttendanceRecordList, AppError> {
    state
        .graph
        .list_calendar_attendance_records(&join_url, &report_id)
        .await
}

#[tauri::command]
pub async fn get_calendar_event_attendees(
    event_id: String,
    state: State<'_, AppState>,
) -> Result<crate::domain::calendar::CalendarEventAttendees, AppError> {
    state.graph.get_calendar_event_attendees(&event_id).await
}

#[tauri::command]
pub async fn get_calendar_availability(
    addresses: Vec<String>,
    starts_at: String,
    ends_at: String,
    state: State<'_, AppState>,
) -> Result<CalendarAvailability, AppError> {
    state
        .graph
        .get_calendar_availability(addresses, &starts_at, &ends_at)
        .await
}

#[tauri::command]
pub async fn get_calendar_transcript_content(
    join_url: String,
    transcript_id: String,
    state: State<'_, AppState>,
) -> Result<String, AppError> {
    state
        .graph
        .get_calendar_transcript(&join_url, &transcript_id)
        .await
}

#[tauri::command]
pub async fn schedule_calendar_meeting(
    input: ScheduleMeeting,
    state: State<'_, AppState>,
) -> Result<CalendarEvent, AppError> {
    state.graph.schedule_calendar_meeting(input).await
}

#[tauri::command]
pub async fn delete_calendar_event(
    event_id: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.graph.delete_calendar_event(&event_id).await
}

#[tauri::command]
pub async fn respond_to_calendar_event(
    event_id: String,
    response: CalendarResponse,
    comment: Option<String>,
    send_response: Option<bool>,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state
        .graph
        .respond_to_calendar_event(
            &event_id,
            response,
            comment.as_deref(),
            send_response.unwrap_or(true),
        )
        .await
}

#[tauri::command]
pub async fn update_calendar_event(
    input: EditCalendarEvent,
    state: State<'_, AppState>,
) -> Result<CalendarEvent, AppError> {
    state.graph.update_calendar_event(input).await
}

#[tauri::command]
pub async fn list_calendar_categories(
    state: State<'_, AppState>,
) -> Result<Vec<CalendarCategory>, AppError> {
    state.graph.list_calendar_categories().await
}

#[tauri::command]
pub async fn update_calendar_personal_fields(
    input: CalendarPersonalPatch,
    state: State<'_, AppState>,
) -> Result<CalendarEvent, AppError> {
    state.graph.update_calendar_personal_fields(input).await
}

#[tauri::command]
pub async fn forward_calendar_event(
    input: ForwardCalendarEvent,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.graph.forward_calendar_event(input).await
}

#[tauri::command]
pub async fn duplicate_calendar_event(
    event_id: String,
    state: State<'_, AppState>,
) -> Result<CalendarEvent, AppError> {
    state.graph.duplicate_calendar_event(&event_id).await
}
