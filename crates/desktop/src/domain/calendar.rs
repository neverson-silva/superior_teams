use serde::{Deserialize, Serialize};

pub const UNTITLED_CALENDAR_EVENT_TITLE_MARKER: &str = "⟪i18n:calls.meetingUntitled⟫";

pub fn calendar_event_title_needs_fallback(title: &str) -> bool {
    let title = title.trim();
    title.is_empty() || title == UNTITLED_CALENDAR_EVENT_TITLE_MARKER
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarEvent {
    pub id: String,
    pub title: String,
    pub starts_at: String,
    pub ends_at: String,
    pub all_day: bool,
    pub cancelled: bool,
    pub is_organizer: bool,
    pub organizer_name: Option<String>,
    pub is_recurring: bool,
    /// Calendar event availability (`showAs`): busy, free, tentative, oof, or workingElsewhere.
    pub show_as: String,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default = "default_sensitivity")]
    pub sensitivity: String,
    pub series_master_id: Option<String>,
    pub description: Option<String>,
    pub thread_id: Option<String>,
    pub location: Option<String>,
    #[serde(default)]
    pub is_online_meeting: bool,
    pub join_url: Option<String>,
    pub reminder_minutes_before_start: Option<i32>,
    pub response: Option<String>,
}

fn default_sensitivity() -> String {
    "normal".into()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarPersonalPatch {
    pub event_id: String,
    pub show_as: Option<String>,
    pub categories: Option<Vec<String>>,
    pub sensitivity: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForwardCalendarEvent {
    pub event_id: String,
    pub recipients: Vec<String>,
    pub comment: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarCategory {
    pub name: String,
    pub color: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CalendarResponse {
    Accept,
    TentativelyAccept,
    Decline,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarRange {
    pub events: Vec<CalendarEvent>,
    pub truncated: bool,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedCalendarRange {
    pub range: CalendarRange,
    pub complete: bool,
    pub fresh: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarSyncSummary {
    pub event_count: Option<usize>,
    pub skipped_fresh_cache: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarTranscript {
    pub id: String,
    pub created_at: Option<String>,
    pub ended_at: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarTranscriptList {
    pub transcripts: Vec<CalendarTranscript>,
    pub truncated: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarAttendanceReport {
    pub id: String,
    pub total_participant_count: Option<u32>,
    pub meeting_start_date_time: Option<String>,
    pub meeting_end_date_time: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarAttendanceReportList {
    pub reports: Vec<CalendarAttendanceReport>,
    pub truncated: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarAttendanceRecord {
    pub display_name: Option<String>,
    pub email_address: Option<String>,
    pub role: Option<String>,
    pub total_attendance_in_seconds: Option<i32>,
    pub intervals: Vec<CalendarAttendanceInterval>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarAttendanceInterval {
    pub joined_at: Option<String>,
    pub left_at: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarAttendanceRecordList {
    pub records: Vec<CalendarAttendanceRecord>,
    pub truncated: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarAttendee {
    pub name: Option<String>,
    pub email: Option<String>,
    pub attendee_type: Option<String>,
    pub response: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarEventAttendees {
    pub attendees: Vec<CalendarAttendee>,
    pub hidden_by_event: bool,
    pub truncated: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarSchedule {
    pub email: String,
    pub conflicts: Vec<CalendarScheduleConflict>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub working_hours: Option<CalendarWorkingHours>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarWorkingHours {
    pub days_of_week: Vec<String>,
    pub start_time: String,
    pub end_time: String,
    pub time_zone: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarScheduleConflict {
    pub status: String,
    pub starts_at: String,
    pub ends_at: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarAvailability {
    pub schedules: Vec<CalendarSchedule>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleMeeting {
    pub title: String,
    pub starts_at: String,
    pub ends_at: String,
    pub attendees: Vec<String>,
    pub transaction_id: String,
    pub reminder_minutes_before_start: Option<i32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditCalendarEvent {
    pub event_id: String,
    pub title: String,
    pub starts_at: String,
    pub ends_at: String,
    pub reminder_minutes_before_start: Option<i32>,
}
