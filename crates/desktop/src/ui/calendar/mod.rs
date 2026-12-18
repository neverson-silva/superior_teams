mod calendar_activity_dialog;
mod calendar_event_context_menu;
mod calendar_event_dialog;
mod calendar_forward_dialog;
mod calendar_page;
mod quick_meeting_dialog;
mod schedule_meeting_dialog;

pub use calendar_activity_dialog::{
    ActivityDialogAction, ActivityMode, CalendarActivityDialog, MeetingAttendance, MeetingRecord,
    MeetingTranscript,
};
pub use calendar_event_context_menu::{
    CalendarEventContextMenu, CalendarMenuAction, CalendarSubmenu,
};
pub use calendar_event_dialog::{
    AttendeeResponse, CalendarEventDetails, CalendarEventDialog, CalendarEventResponse,
};
pub use calendar_forward_dialog::{CalendarForwardDialog, CalendarForwardIntent};
pub use calendar_page::{CalendarEvent, CalendarIntent, CalendarPage, CalendarViewKind};
pub type CalendarView = CalendarPage;
pub use quick_meeting_dialog::{QuickMeetingAction, QuickMeetingDialog};
pub(crate) use schedule_meeting_dialog::ScheduleAttendeeSuggestion;
pub use schedule_meeting_dialog::{
    ScheduleMeetingAction, ScheduleMeetingDialog, ScheduleMeetingDraft,
};
