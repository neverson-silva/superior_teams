use std::rc::Rc;

use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, calendar_month, calendar_weekday, calendar_weekday_header, tr, tr_args},
    theme::Theme,
};
use chrono::{Datelike, Duration, Local, NaiveDate, NaiveDateTime};
use gpui::{
    Animation, AnimationExt, Context, FocusHandle, InteractiveElement, MouseButton, PathBuilder,
    Pixels, Render, ScrollHandle, Window, canvas, div, point, prelude::*, px, rgb,
};
use std::time::Duration as StdDuration;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CalendarViewKind {
    Month,
    Week,
    WorkWeek,
    Day,
    Days(u8),
    Agenda,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CalendarFilterSubmenu {
    Categories,
    ShowAs,
    Recurrence,
}

#[derive(Clone, PartialEq, Eq)]
struct CalendarFilterState {
    appointments: bool,
    meetings: bool,
    private_only: bool,
    recurrence: Option<bool>,
    show_as: Option<String>,
    categories_enabled: bool,
    categories: std::collections::HashSet<String>,
}

impl Default for CalendarFilterState {
    fn default() -> Self {
        Self {
            appointments: true,
            meetings: true,
            private_only: false,
            recurrence: None,
            show_as: None,
            categories_enabled: false,
            categories: std::collections::HashSet::new(),
        }
    }
}

fn calendar_skeleton_block(theme: Theme, width: f32, height: f32, radius: f32) -> gpui::Div {
    div()
        .w(px(width))
        .h(px(height))
        .rounded(px(radius))
        .bg(rgb(theme.color_rgb("surface3")))
}

fn month_loading_skeleton(theme: Theme) -> gpui::AnyElement {
    let weekdays = div()
        .w_full()
        .h(px(36.))
        .flex_none()
        .flex()
        .children((0..7).map(|_| {
            div()
                .flex_grow(1.)
                .flex()
                .items_center()
                .justify_center()
                .child(calendar_skeleton_block(theme, 25., 7., 4.))
        }));
    let weeks = (0..6).map(|week| {
        div()
            .flex_grow(1.)
            .min_h(px(0.))
            .flex()
            .children((0..7).map(move |day| {
                let show_event = (week * 7 + day) % 3 != 1;
                div()
                    .relative()
                    .flex_grow(1.)
                    .min_w(px(0.))
                    .h_full()
                    .p(px(6.))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(8.))
                    .child(calendar_skeleton_block(theme, 9., 9., 5.))
                    .when(show_event, |cell| {
                        cell.child(calendar_skeleton_block(theme, 42., 6., 3.))
                            .child(calendar_skeleton_block(theme, 31., 6., 3.))
                    })
            }))
    });

    div()
        .flex_grow(1.)
        .min_w(px(0.))
        .h_full()
        .p(px(14.))
        .flex()
        .flex_col()
        .child(weekdays)
        .children(weeks)
        .into_any_element()
}

fn timeline_loading_skeleton(
    theme: Theme,
    view: CalendarViewKind,
    work_week_day_count: usize,
) -> gpui::AnyElement {
    let day_count = match view {
        CalendarViewKind::Day => 1,
        CalendarViewKind::Days(count) => usize::from(count.clamp(1, 7)),
        CalendarViewKind::WorkWeek => work_week_day_count,
        _ => 7,
    };
    let header = div()
        .w_full()
        .h(px(58.))
        .flex_none()
        .flex()
        .child(
            div()
                .w(px(56.))
                .flex_none()
                .h_full()
                .border_b_1()
                .border_color(rgb(theme.line)),
        )
        .children((0..day_count).map(|index| {
            div()
                .flex_grow(1.)
                .min_w(px(0.))
                .h_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(5.))
                .border_b_1()
                .border_color(rgb(theme.line))
                .child(calendar_skeleton_block(theme, 34., 7., 4.))
                .child(calendar_skeleton_block(
                    theme,
                    if index % 2 == 0 { 18. } else { 22. },
                    9.,
                    5.,
                ))
        }));
    let all_day = div()
        .w_full()
        .h(px(25.))
        .flex_none()
        .flex()
        .child(div().w(px(56.)).flex_none().h_full())
        .children((0..day_count).map(|_| {
            div()
                .flex_grow(1.)
                .min_w(px(0.))
                .h_full()
                .p(px(4.))
                .border_b_1()
                .border_color(rgb(theme.line))
                .child(calendar_skeleton_block(theme, 46., 8., 3.))
        }));
    let columns = div()
        .flex_grow(1.)
        .min_h(px(0.))
        .flex()
        .child(
            div()
                .w(px(56.))
                .flex_none()
                .h_full()
                .flex()
                .flex_col()
                .justify_between()
                .py(px(12.))
                .children((0..6).map(|_| calendar_skeleton_block(theme, 24., 6., 3.))),
        )
        .children((0..day_count).map(|day| {
            div()
                .relative()
                .flex_grow(1.)
                .min_w(px(0.))
                .h_full()
                .border_l_1()
                .border_color(rgb(theme.line))
                .children((1..6).map(|line| {
                    div()
                        .absolute()
                        .top(px(line as f32 * 72.))
                        .left_0()
                        .right_0()
                        .h(px(1.))
                        .bg(rgb(theme.line))
                }))
                .child(
                    div()
                        .absolute()
                        .top(px(42. + (day % 3) as f32 * 38.))
                        .left(px(5.))
                        .w(px(if day % 2 == 0 { 72. } else { 58. }))
                        .h(px(31.))
                        .rounded(px(4.))
                        .bg(rgb(theme.color_rgb("surface3"))),
                )
                .when(day % 2 == 0, |column| {
                    column.child(
                        div()
                            .absolute()
                            .top(px(245. + (day % 3) as f32 * 24.))
                            .left(px(5.))
                            .w(px(62.))
                            .h(px(38.))
                            .rounded(px(4.))
                            .bg(rgb(theme.color_rgb("surface2"))),
                    )
                })
        }));

    div()
        .flex_grow(1.)
        .min_w(px(0.))
        .h_full()
        .border_1()
        .border_color(rgb(theme.line))
        .flex()
        .flex_col()
        .child(header)
        .child(all_day)
        .child(columns)
        .into_any_element()
}

fn calendar_sidebar_loading_skeleton(theme: Theme, round_bottom_right: bool) -> gpui::AnyElement {
    let mini_month = (0..6).map(|_| {
        div()
            .w_full()
            .flex()
            .justify_between()
            .children((0..7).map(|_| calendar_skeleton_block(theme, 13., 13., 7.)))
    });
    let upcoming = (0..4).map(|index| {
        div()
            .w_full()
            .h(px(48.))
            .flex_none()
            .p(px(8.))
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(theme.line))
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(6.))
            .child(calendar_skeleton_block(theme, 96., 7., 4.))
            .child(calendar_skeleton_block(
                theme,
                if index % 2 == 0 { 126. } else { 84. },
                6.,
                3.,
            ))
    });

    div()
        .w(px(260.))
        .flex_none()
        .h_full()
        .p(px(13.))
        .border_l_1()
        .border_color(rgb(theme.line))
        .bg(theme.color("calendarChromeBackground"))
        .when(round_bottom_right, |sidebar| {
            sidebar.rounded_br(px(crate::ui::windowing::CLIENT_WINDOW_CORNER_RADIUS_POINTS))
        })
        .flex()
        .flex_col()
        .gap(px(11.))
        .child(calendar_skeleton_block(theme, 112., 11., 4.))
        .children(mini_month)
        .child(div().h(px(1.)).w_full().flex_none().bg(rgb(theme.line)))
        .child(calendar_skeleton_block(theme, 82., 9., 4.))
        .children(upcoming)
        .into_any_element()
}

fn calendar_loading_skeleton(
    theme: Theme,
    view: CalendarViewKind,
    round_bottom_right: bool,
    work_week_day_count: usize,
) -> gpui::AnyElement {
    let calendar = if view == CalendarViewKind::Month {
        month_loading_skeleton(theme)
    } else {
        timeline_loading_skeleton(theme, view, work_week_day_count)
    };
    div()
        .absolute()
        .inset_0()
        .flex()
        .bg(theme.color("calendarCanvasBackground"))
        .when(round_bottom_right, |root| {
            root.rounded_br(px(crate::ui::windowing::CLIENT_WINDOW_CORNER_RADIUS_POINTS))
        })
        .child(calendar)
        .child(calendar_sidebar_loading_skeleton(theme, round_bottom_right))
        .into_any_element()
}

#[derive(Clone)]
pub struct CalendarEvent {
    pub event_id: String,
    pub series_master_id: String,
    pub title: String,
    pub event_date: NaiveDate,
    /// Account-local wall-clock timestamps projected by AppBackend for parity with Qt.
    pub account_starts_at: String,
    pub account_ends_at: String,
    pub starts_at: String,
    pub ends_at: String,
    /// Exclusive civil end date for all-day events; inclusive for timed events unless end time is 00:00.
    pub event_end_date: Option<NaiveDate>,
    /// Backend excluded occurrence dates, corresponding to Qt's pipe-delimited excludedDates field.
    pub excluded_dates: Vec<NaiveDate>,
    pub start_time: String,
    pub end_time: String,
    pub duration_minutes: i32,
    pub reminder_minutes_before_start: i32,
    pub all_day: bool,
    pub cancelled: bool,
    pub repeat_rule: String,
    pub location: String,
    pub is_online_meeting: bool,
    pub description: String,
    pub organizer_name: String,
    pub is_organizer: bool,
    pub join_url: String,
    pub chat_target: String,
    pub attendees: Vec<String>,
    pub attendee_responses: Vec<(String, super::AttendeeResponse)>,
    pub attendees_loading: bool,
    pub attendees_hidden: bool,
    pub attendees_truncated: bool,
    pub attendee_issue: String,
    pub response: super::AttendeeResponse,
    /// Original backend response text, retained for QML-equivalent response eligibility.
    pub response_status: String,
    pub show_as: String,
    pub category: String,
    pub sensitivity: String,
    pub is_private: bool,
    pub color: u32,
}

impl CalendarEvent {
    pub fn new(
        id: impl Into<String>,
        title: impl Into<String>,
        date: NaiveDate,
        start: impl Into<String>,
        end: impl Into<String>,
    ) -> Self {
        Self {
            event_id: id.into(),
            series_master_id: String::new(),
            title: title.into(),
            event_date: date,
            account_starts_at: String::new(),
            account_ends_at: String::new(),
            starts_at: String::new(),
            ends_at: String::new(),
            event_end_date: None,
            excluded_dates: Vec::new(),
            start_time: start.into(),
            end_time: end.into(),
            duration_minutes: 30,
            reminder_minutes_before_start: -1,
            all_day: false,
            cancelled: false,
            repeat_rule: "none".into(),
            location: String::new(),
            is_online_meeting: false,
            description: String::new(),
            organizer_name: String::new(),
            is_organizer: false,
            join_url: String::new(),
            chat_target: String::new(),
            attendees: Vec::new(),
            attendee_responses: Vec::new(),
            attendees_loading: false,
            attendees_hidden: false,
            attendees_truncated: false,
            attendee_issue: String::new(),
            response: super::AttendeeResponse::NoReply,
            response_status: "none".into(),
            show_as: "busy".into(),
            category: String::new(),
            sensitivity: "normal".into(),
            is_private: false,
            color: crate::ui::theme::Theme::dark().color_rgb("calendarEventBusy"),
        }
    }
}

#[derive(Clone)]
pub enum CalendarIntent {
    NavigatePeriod(i32),
    Today,
    Refresh,
    ChangeView(CalendarViewKind),
    SelectDay(NaiveDate),
    OpenSchedule,
    OpenScheduleAt {
        date: NaiveDate,
        start_time: String,
    },
    OpenQuickMeeting,
    OpenEvent {
        event_id: String,
        title: String,
        date: NaiveDate,
        anchor_x: Pixels,
        anchor_y: Pixels,
        sidebar_anchor: bool,
        prefer_left: bool,
    },
    OpenContextMenu {
        event_id: String,
        title: String,
        date: NaiveDate,
        anchor_x: Pixels,
        anchor_y: Pixels,
        sidebar_anchor: bool,
    },
    JoinEvent {
        event_id: String,
        join_url: String,
    },
    OpenConversation(String),
    CreateMeeting {
        title: String,
    },
    RequestQuickMeetingLink {
        title: String,
    },
    PrintCalendar {
        html: String,
    },
    ScheduleMeeting(super::ScheduleMeetingDraft),
    UpdatePersonal {
        event_id: String,
        field: String,
        value: String,
    },
    DeleteEvent {
        event_id: String,
        series: bool,
    },
    SaveIcs(String),
    PrintEvent(String),
}

pub struct CalendarPage {
    pub theme: Theme,
    pub locale: Locale,
    pub events: Vec<CalendarEvent>,
    pub view: CalendarViewKind,
    pub display_date: NaiveDate,
    pub selected_date: NaiveDate,
    selected_day_explicit: bool,
    pub today_date: NaiveDate,
    /// Month offset is independent from the selected week/day, matching Qt's monthOffset.
    pub month_offset: i32,
    pub current_time: String,
    clock_datetime: Option<NaiveDateTime>,
    clock_timer_started: bool,
    pub loading: bool,
    pub issue: String,
    selected_event: Option<(String, String, NaiveDate)>,
    overflow_day: Option<NaiveDate>,
    overflow_anchor_x: Pixels,
    overflow_anchor_y: Pixels,
    overflow_popup_right: Pixels,
    overflow_focus: Option<FocusHandle>,
    overflow_previous_focus: Option<FocusHandle>,
    overflow_was_visible: bool,
    overflow_needs_focus: bool,
    overflow_closing: bool,
    overflow_close_generation: u64,
    new_menu_open: bool,
    new_menu_focus: Option<FocusHandle>,
    new_menu_previous_focus: Option<FocusHandle>,
    new_menu_needs_focus: bool,
    new_menu_was_visible: bool,
    sidebar_visible: bool,
    pub(crate) work_week_days: Vec<u32>,
    month_picker_open: bool,
    month_picker_year: i32,
    view_menu_open: bool,
    day_count_menu_open: bool,
    filter_menu_open: bool,
    filter_submenu: Option<CalendarFilterSubmenu>,
    more_menu_open: bool,
    filters: CalendarFilterState,
    timeline_scroll_handle: ScrollHandle,
    timeline_initialized: bool,
    mini_month_offset: i32,
    pub categories: Vec<String>,
    pub live_meeting_threads: std::collections::HashSet<String>,
    pub last_intent: Option<CalendarIntent>,
    action_handler: Option<Rc<dyn Fn(CalendarIntent)>>,
}

impl CalendarPage {
    pub fn new(theme: Theme, locale: Locale) -> Self {
        let today = Local::now().date_naive();
        Self {
            theme,
            locale,
            events: Vec::new(),
            view: CalendarViewKind::Week,
            display_date: today,
            selected_date: today,
            selected_day_explicit: false,
            today_date: today,
            month_offset: 0,
            current_time: Local::now().format("%H:%M").to_string(),
            clock_datetime: None,
            clock_timer_started: false,
            loading: false,
            issue: String::new(),
            selected_event: None,
            overflow_day: None,
            overflow_anchor_x: px(0.),
            overflow_anchor_y: px(0.),
            overflow_popup_right: px(0.),
            overflow_focus: None,
            overflow_previous_focus: None,
            overflow_was_visible: false,
            overflow_needs_focus: false,
            overflow_closing: false,
            overflow_close_generation: 0,
            new_menu_open: false,
            new_menu_focus: None,
            new_menu_previous_focus: None,
            new_menu_needs_focus: false,
            new_menu_was_visible: false,
            sidebar_visible: true,
            work_week_days: vec![0, 1, 2, 3, 4],
            month_picker_open: false,
            month_picker_year: today.year(),
            view_menu_open: false,
            day_count_menu_open: false,
            filter_menu_open: false,
            filter_submenu: None,
            more_menu_open: false,
            filters: CalendarFilterState::default(),
            timeline_scroll_handle: ScrollHandle::new(),
            timeline_initialized: false,
            mini_month_offset: 0,
            categories: vec![
                "Vermelho".into(),
                "Laranja".into(),
                "Amarelo".into(),
                "Verde".into(),
                "Azul".into(),
                "Roxo".into(),
            ],
            live_meeting_threads: std::collections::HashSet::new(),
            last_intent: None,
            action_handler: None,
        }
    }

    pub fn with_action_handler(
        theme: Theme,
        locale: Locale,
        handler: impl Fn(CalendarIntent) + 'static,
    ) -> Self {
        let mut view = Self::new(theme, locale);
        view.action_handler = Some(Rc::new(handler));
        view
    }

    pub fn set_action_handler(&mut self, handler: impl Fn(CalendarIntent) + 'static) {
        self.action_handler = Some(Rc::new(handler));
    }
    pub fn clear_action_handler(&mut self) {
        self.action_handler = None;
    }
    pub fn set_events(&mut self, events: Vec<CalendarEvent>) {
        self.events = events;
    }
    pub fn set_range(
        &mut self,
        view: CalendarViewKind,
        display_date: NaiveDate,
        selected_date: NaiveDate,
    ) {
        self.view = view;
        self.display_date = display_date;
        self.selected_date = selected_date;
        self.selected_day_explicit = true;
    }
    pub fn set_today(&mut self, today: NaiveDate) {
        if !self.selected_day_explicit
            && (self.display_date != self.today_date || self.selected_date != self.today_date)
        {
            // Preserve a date supplied by navigation or an external selection.
            self.selected_day_explicit = true;
        }
        self.today_date = today;
        if !self.selected_day_explicit {
            self.display_date = today;
            self.selected_date = today;
        }
    }
    pub fn set_current_time(&mut self, current_time: impl Into<String>) {
        let current_time = current_time.into();
        if let Some(value) = current_time.get(..19)
            && let Ok(datetime) = NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S")
        {
            self.set_today(datetime.date());
            self.current_time = datetime.format("%H:%M").to_string();
            self.clock_datetime = Some(datetime);
        } else if parse_minute(&current_time).is_some() {
            self.current_time = current_time;
            self.clock_datetime = None;
        }
    }

    fn ensure_clock_timer(&mut self, cx: &mut Context<Self>) {
        if self.clock_timer_started {
            return;
        }
        self.clock_timer_started = true;
        cx.spawn(
            async move |view: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(60))
                    .await;
                let should_continue = view
                    .update(cx, |view, cx| {
                        if view.clock_timer_started {
                            view.tick_clock();
                            cx.notify();
                            true
                        } else {
                            false
                        }
                    })
                    .unwrap_or(false);
                if !should_continue {
                    break;
                }
            },
        )
        .detach();
    }

    fn tick_clock(&mut self) {
        if let Some(datetime) = &mut self.clock_datetime {
            *datetime += Duration::minutes(1);
            let today = datetime.date();
            self.current_time = datetime.format("%H:%M").to_string();
            self.set_today(today);
        } else {
            let now = Local::now();
            let today = now.date_naive();
            self.current_time = now.format("%H:%M").to_string();
            self.set_today(today);
        }
    }
    pub fn set_loading(&mut self, loading: bool) {
        self.loading = loading;
    }
    pub fn set_error(&mut self, issue: impl Into<String>) {
        self.issue = issue.into();
        self.loading = false;
    }
    pub fn set_categories(&mut self, categories: Vec<String>) {
        self.categories = categories;
    }

    pub fn set_work_week_days(&mut self, mut days: Vec<u32>) -> bool {
        days.retain(|day| *day < 7);
        days.sort_unstable();
        days.dedup();
        if days.is_empty() {
            days = vec![0, 1, 2, 3, 4];
        }
        if self.work_week_days == days {
            return false;
        }
        self.work_week_days = days;
        true
    }

    pub(crate) fn work_week_days(&self) -> Vec<u32> {
        self.work_week_days.clone()
    }

    fn close_toolbar_popovers(&mut self) {
        self.month_picker_open = false;
        self.view_menu_open = false;
        self.day_count_menu_open = false;
        self.filter_menu_open = false;
        self.filter_submenu = None;
        self.more_menu_open = false;
        self.new_menu_open = false;
    }

    fn calendar_event_matches_filters(&self, event: &CalendarEvent) -> bool {
        let is_meeting = event.is_online_meeting || !event.attendees.is_empty();
        if (is_meeting && !self.filters.meetings)
            || (!is_meeting && !self.filters.appointments)
            || (self.filters.private_only && !event.is_private)
        {
            return false;
        }
        if self
            .filters
            .recurrence
            .is_some_and(|show_recurring| show_recurring != (event.repeat_rule != "none"))
        {
            return false;
        }
        if self
            .filters
            .show_as
            .as_deref()
            .is_some_and(|show_as| show_as != event.show_as)
        {
            return false;
        }
        if self.filters.categories_enabled && !self.filters.categories.contains(&event.category) {
            return false;
        }
        true
    }

    fn printable_calendar_html(&self) -> String {
        let days = match self.view {
            CalendarViewKind::Month => {
                let month = self.displayed_month();
                let end = add_months(month, 1);
                (0..(end - month).num_days())
                    .map(|offset| month + Duration::days(offset))
                    .collect::<Vec<_>>()
            }
            CalendarViewKind::Day => vec![self.selected_date],
            CalendarViewKind::Days(count) => (0..i64::from(count.clamp(1, 7)))
                .map(|offset| self.display_date + Duration::days(offset))
                .collect(),
            CalendarViewKind::WorkWeek => self.work_week_dates(self.display_date),
            CalendarViewKind::Week | CalendarViewKind::Agenda => {
                let start = self.week_start(self.display_date);
                (0..7)
                    .map(|offset| start + Duration::days(offset))
                    .collect()
            }
        };
        let mut rows = String::new();
        let mut seen = std::collections::HashSet::new();
        for date in days {
            for event in self.events_for_day(date) {
                if !seen.insert((event.event_id.clone(), date)) {
                    continue;
                }
                let time = if event.all_day {
                    tr(self.locale, "calendar-screen.allDay", "Dia todo").to_string()
                } else {
                    format!("{}–{}", event.start_time, event.end_time)
                };
                rows.push_str(&format!(
                    "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                    escape_calendar_html(&date.format("%d/%m/%Y").to_string()),
                    escape_calendar_html(&time),
                    escape_calendar_html(&event.title),
                    escape_calendar_html(&event.location),
                ));
            }
        }
        if rows.is_empty() {
            let empty = tr(
                self.locale,
                "calendar.print.noEvents",
                "Sem eventos para imprimir.",
            )
            .to_string();
            rows.push_str(&format!(
                "<tr><td colspan='4'>{}</td></tr>",
                escape_calendar_html(&empty)
            ));
        }
        let title = self.page_title();
        let date_header =
            escape_calendar_html(&tr(self.locale, "calendar.print.date", "Data").to_string());
        let time_header =
            escape_calendar_html(&tr(self.locale, "calendar.print.time", "Horário").to_string());
        let event_header =
            escape_calendar_html(&tr(self.locale, "calendar.print.event", "Evento").to_string());
        let location_header =
            escape_calendar_html(&tr(self.locale, "calendar.print.location", "Local").to_string());
        let print_background = format!("#{:06x}", self.theme.color_rgb("calendarPrintBackground"));
        let print_text = format!("#{:06x}", self.theme.color_rgb("calendarPrintText"));
        let print_divider = format!("#{:06x}", self.theme.color_rgb("calendarPrintDivider"));
        let print_header = format!(
            "#{:06x}",
            self.theme.color_rgb("calendarPrintHeaderBackground")
        );
        format!(
            "<!doctype html><html><meta charset='utf-8'><title>{}</title><style>body{{font:14px system-ui,sans-serif;color:{};background:{};margin:32px}}h1{{font-size:20px}}table{{border-collapse:collapse;width:100%}}th,td{{text-align:left;border-bottom:1px solid {};padding:8px}}th{{background:{}}}@media print{{body{{margin:12mm}}}}</style><h1>{}</h1><table><thead><tr><th>{}</th><th>{}</th><th>{}</th><th>{}</th></tr></thead><tbody>{}</tbody></table><script>window.onload=()=>window.print()</script></html>",
            escape_calendar_html(&title),
            print_text,
            print_background,
            print_divider,
            print_header,
            escape_calendar_html(&title),
            date_header,
            time_header,
            event_header,
            location_header,
            rows
        )
    }

    fn select_month(&mut self, month: u32, cx: &mut Context<Self>) {
        let day = self.selected_date.day();
        let target = (1..=day)
            .rev()
            .find_map(|safe_day| NaiveDate::from_ymd_opt(self.month_picker_year, month, safe_day))
            .unwrap_or(self.selected_date);
        self.month_picker_open = false;
        self.select_day(target, cx);
    }

    fn toolbar_menu_item<F>(
        &self,
        id: String,
        label: impl IntoElement,
        icon: Option<&'static str>,
        checked: bool,
        submenu: bool,
        enabled: bool,
        cx: &mut Context<Self>,
        on_click: F,
    ) -> gpui::Stateful<gpui::Div>
    where
        F: Fn(&mut Self, &gpui::ClickEvent, &mut Window, &mut Context<Self>) + 'static,
    {
        let theme = self.theme;
        let leading = if checked {
            fluent_icon("CheckmarkRegular", "brand", 14.).into_any_element()
        } else if let Some(icon) = icon {
            fluent_icon(icon, "muted", 16.).into_any_element()
        } else {
            div().size(px(16.)).into_any_element()
        };
        let mut row = div()
            .id(id)
            .w_full()
            .h(px(34.))
            .flex_none()
            .px(px(9.))
            .flex()
            .items_center()
            .gap(px(9.))
            .rounded(px(4.))
            .text_size(px(13.))
            .text_color(rgb(if enabled { theme.text } else { theme.muted2 }))
            .when(enabled, |row| {
                row.cursor_pointer()
                    .hover(|style| style.bg(theme.color("surface3")))
                    .focus_visible(|style| style.border_1().border_color(rgb(theme.brand_bright)))
            })
            .child(
                div()
                    .w(px(18.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(leading),
            )
            .child(div().flex_grow(1.).min_w(px(0.)).child(label));
        if enabled {
            row = row.on_click(cx.listener(on_click));
        }
        if submenu {
            row = row.child(fluent_icon("ChevronRightRegular", "muted", 14.));
        }
        if enabled {
            keyboard_button(row, theme)
        } else {
            row
        }
    }

    fn calendar_header_button<F>(
        &self,
        id: &'static str,
        icon: &'static str,
        label: impl Into<gpui::SharedString>,
        tooltip: impl Into<gpui::SharedString>,
        selected: bool,
        compact: bool,
        cx: &mut Context<Self>,
        on_click: F,
    ) -> gpui::Stateful<gpui::Div>
    where
        F: Fn(&mut Self, &gpui::ClickEvent, &mut Window, &mut Context<Self>) + 'static,
    {
        let theme = self.theme;
        let label = label.into();
        let tooltip = tooltip.into();
        let icon_tone = if selected { "brand" } else { "muted" };
        let mut button = div()
            .id(id)
            .when(id == "calendar-open-quick-meeting", |button| {
                button.role(gpui::Role::Button).aria_label(label.clone())
            })
            .h(px(32.))
            .flex_none()
            .px(px(if compact { 8. } else { 9. }))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(7.))
            .rounded(px(4.))
            .text_size(px(13.))
            .text_color(rgb(if selected { theme.text } else { theme.muted }))
            .when(selected, |button| button.bg(theme.color("surface2")))
            .hover(|style| style.bg(theme.color("surface3")))
            .focus_visible(|style| style.border_1().border_color(rgb(theme.brand_bright)))
            .cursor_pointer()
            .tab_index(0)
            .tooltip(move |_, cx| {
                cx.new(|_| crate::ui::shared::StyledToolTip::new(theme, tooltip.clone()))
                    .into()
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(on_click))
            .child(fluent_icon(icon, icon_tone, 16.));
        if !compact || label.is_empty() {
            let label_view = div().min_w(px(0.)).whitespace_nowrap().child(label);
            button = if id == "calendar-open-date-picker" {
                button.child(label_view.max_w(px(250.)).text_ellipsis())
            } else {
                button.child(label_view)
            };
        }
        keyboard_button(button, theme)
    }

    fn calendar_toolbar(&mut self, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let theme = self.theme;
        let locale = self.locale;
        let compact = f32::from(window.bounds().size.width) < 900.;
        let title = self.month_year_title();
        let current_view_label = match self.view {
            CalendarViewKind::Month => tr(locale, "calendar-screen.month", "Mês"),
            CalendarViewKind::Week => tr(locale, "calendar-screen.week", "Semana"),
            CalendarViewKind::WorkWeek => {
                tr(locale, "calendar-header.workWeek", "Semana de trabalho")
            }
            CalendarViewKind::Day => tr(locale, "calendar-screen.day", "Dia"),
            CalendarViewKind::Days(count) => {
                tr(locale, "calendar-header.daysCount", "{count} dias")
                    .replace("{count}", &count.clamp(1, 7).to_string())
                    .into()
            }
            CalendarViewKind::Agenda => tr(locale, "calendar-header.agenda", "Agenda"),
        };
        let view_icon = match self.view {
            CalendarViewKind::Month => "CalendarMonthRegular",
            CalendarViewKind::Day | CalendarViewKind::Days(1) => "CalendarMonthRegular",
            CalendarViewKind::WorkWeek => "CalendarMonthRegular",
            _ => "CalendarMonthRegular",
        };
        let filter_active = self.filters != CalendarFilterState::default();
        let active = self.month_picker_open;
        let date_button = self
            .calendar_header_button(
                "calendar-open-date-picker",
                "CalendarMonthRegular",
                title,
                tr(locale, "calendar-header.pickDate", "Escolher data"),
                active,
                false,
                cx,
                |this, _, _, cx| {
                    let was_open = this.month_picker_open;
                    this.close_toolbar_popovers();
                    if !was_open {
                        this.month_picker_open = true;
                        this.month_picker_year = this.display_date.year();
                    }
                    cx.notify();
                },
            )
            .child(fluent_icon("ChevronDownRegular", "muted", 13.));
        let view_button = self
            .calendar_header_button(
                "calendar-open-view-menu",
                view_icon,
                current_view_label,
                tr(locale, "calendar-screen.view", "Visualização do calendário"),
                self.view_menu_open,
                compact,
                cx,
                |this, _, _, cx| {
                    let was_open = this.view_menu_open;
                    this.close_toolbar_popovers();
                    this.view_menu_open = !was_open;
                    cx.notify();
                },
            )
            .child(fluent_icon("ChevronDownRegular", "muted", 13.));
        let filter_button = self.calendar_header_button(
            "calendar-open-filter-menu",
            "FilterRegular",
            tr(locale, "calendar-header.filters", "Filtros"),
            tr(locale, "calendar-header.filters", "Filtros"),
            filter_active || self.filter_menu_open,
            compact,
            cx,
            |this, _, _, cx| {
                let was_open = this.filter_menu_open;
                this.close_toolbar_popovers();
                this.filter_menu_open = !was_open;
                cx.notify();
            },
        );
        let more_button = self.calendar_header_button(
            "calendar-open-more-menu",
            "MoreHorizontalRegular",
            tr(locale, "calendar-header.more", "Mais opções"),
            tr(locale, "calendar-header.more", "Mais opções"),
            self.more_menu_open,
            true,
            cx,
            |this, _, _, cx| {
                let was_open = this.more_menu_open;
                this.close_toolbar_popovers();
                this.more_menu_open = !was_open;
                cx.notify();
            },
        );
        let today_button = self.calendar_header_button(
            "calendar-today",
            "CalendarTodayRegular",
            tr(locale, "calendar-screen.today", "Hoje"),
            tr(locale, "calendar-screen.today", "Hoje"),
            false,
            compact,
            cx,
            |this, _, _, cx| {
                this.close_toolbar_popovers();
                this.begin_overflow_close(cx);
                this.display_date = this.today_date;
                this.selected_date = this.today_date;
                this.selected_day_explicit = false;
                this.month_offset = 0;
                this.emit(CalendarIntent::Today, cx);
            },
        );
        let previous_button = self.calendar_header_button(
            "calendar-previous-period",
            "ChevronLeftRegular",
            String::new(),
            tr(locale, "calendar-screen.previousPeriod", "Período anterior"),
            false,
            true,
            cx,
            |this, _, _, cx| this.navigate_period(-1, cx),
        );
        let next_button = self.calendar_header_button(
            "calendar-next-period",
            "ChevronRightRegular",
            String::new(),
            tr(locale, "calendar-screen.nextPeriod", "Próximo período"),
            false,
            true,
            cx,
            |this, _, _, cx| this.navigate_period(1, cx),
        );
        let sidebar_tooltip = if self.sidebar_visible {
            tr(
                locale,
                "calendar-header.hideSidebar",
                "Ocultar painel lateral",
            )
        } else {
            tr(
                locale,
                "calendar-header.showSidebar",
                "Mostrar painel lateral",
            )
        };
        let sidebar_button = self.calendar_header_button(
            "calendar-toggle-sidebar",
            if self.sidebar_visible {
                "PanelRightContractRegular"
            } else {
                "PanelRightExpandRegular"
            },
            String::new(),
            sidebar_tooltip,
            !self.sidebar_visible,
            true,
            cx,
            |this, _, _, cx| {
                this.sidebar_visible = !this.sidebar_visible;
                this.close_toolbar_popovers();
                cx.notify();
            },
        );
        let sync_indicator = if self.loading {
            div()
                .id("calendar-sync-indicator")
                .size(px(18.))
                .flex()
                .items_center()
                .justify_center()
                .tooltip(move |_, cx| {
                    cx.new(|_| {
                        crate::ui::shared::StyledToolTip::new(
                            theme,
                            tr(locale, "calendar-header.syncing", "Sincronizando agenda"),
                        )
                    })
                    .into()
                })
                .child(fluent_icon("ArrowClockwiseRegular", "brand", 15.))
                .into_any_element()
        } else {
            div().size(px(18.)).into_any_element()
        };
        let new_button_tone =
            if theme.variant == crate::ui::theme::ThemeVariant::HighContrast && theme.is_dark {
                "black"
            } else {
                "white"
            };
        let new_button_label = tr(locale, "calendar-create.new", "Novo");
        let new_button = div()
            .id("calendar-new-split-button")
            .h(px(32.))
            .flex_none()
            .flex()
            .items_center()
            .rounded(px(4.))
            .overflow_hidden()
            .bg(theme.color("calendarNewButtonBackground"))
            .child(
                div()
                    .id("calendar-open-schedule")
                    .h_full()
                    .px(px(if compact { 8. } else { 10. }))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .text_color(theme.color("textOnAccent"))
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .hover(|style| style.bg(theme.color("calendarNewButtonHoverBackground")))
                    .focus_visible(|style| {
                        style
                            .border_1()
                            .border_color(theme.color("calendarNewButtonFocusBorder"))
                    })
                    .cursor_pointer()
                    .tab_index(0)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_toolbar_popovers();
                        this.emit(CalendarIntent::OpenSchedule, cx);
                    }))
                    .child(fluent_icon("CalendarAddRegular", new_button_tone, 15.))
                    .when(!compact, |button| button.child(new_button_label)),
            )
            .child(
                div()
                    .w(px(1.))
                    .h_full()
                    .bg(theme.color("calendarNewButtonDivider")),
            )
            .child(
                div()
                    .id("calendar-open-new-menu")
                    .w(px(27.))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(self.new_menu_open, |button| {
                        button.bg(theme.color("calendarNewButtonOpenBackground"))
                    })
                    .hover(|style| style.bg(theme.color("calendarNewButtonHoverBackground")))
                    .focus_visible(|style| {
                        style
                            .border_1()
                            .border_color(theme.color("calendarNewButtonFocusBorder"))
                    })
                    .cursor_pointer()
                    .tab_index(0)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| {
                        let was_open = this.new_menu_open;
                        this.close_toolbar_popovers();
                        this.new_menu_open = !was_open;
                        this.new_menu_needs_focus = this.new_menu_open;
                        cx.notify();
                    }))
                    .child(fluent_icon(
                        if self.new_menu_open {
                            "ChevronUpRegular"
                        } else {
                            "ChevronDownRegular"
                        },
                        new_button_tone,
                        13.,
                    )),
            );

        div()
            .w_full()
            .h(px(60.))
            .flex_none()
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .bg(theme.color("calendarChromeBackground"))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(sidebar_button)
                    .child(div().w(px(1.)).h(px(20.)).mx(px(4.)).bg(rgb(theme.line)))
                    .child(today_button)
                    .child(previous_button)
                    .child(next_button)
                    .child(date_button)
                    .child(sync_indicator),
            )
            .child(div().flex_grow(1.).min_w(px(6.)))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(view_button)
                    .child(filter_button)
                    .child(more_button)
                    .child(div().w(px(1.)).h(px(20.)).mx(px(4.)).bg(rgb(theme.line)))
                    .child(self.calendar_header_button(
                        "calendar-open-quick-meeting",
                        "VideoRegular",
                        tr(locale, "calendar-screen.startNow", "Reunir agora"),
                        tr(
                            locale,
                            "calendar-screen.startNowTooltip",
                            "Iniciar uma reunião instantânea do Teams.",
                        ),
                        false,
                        compact,
                        cx,
                        |this, _, _, cx| {
                            this.close_toolbar_popovers();
                            this.emit(CalendarIntent::OpenQuickMeeting, cx);
                        },
                    ))
                    .child(new_button),
            )
    }

    fn month_picker_overlay(&self, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = self.theme;
        let locale = self.locale;
        let viewport_width = window.bounds().size.width;
        let width = px(370.).min((viewport_width - px(24.)).max(px(1.)));
        let left = px(154.).min((viewport_width - width - px(8.)).max(px(8.)));
        let mut months = Vec::with_capacity(3);
        for row in 0..3 {
            let mut cells = Vec::with_capacity(4);
            for column in 1..=4 {
                let month = row * 4 + column;
                let selected = self.month_picker_year == self.selected_date.year()
                    && month == self.selected_date.month();
                let today = self.month_picker_year == self.today_date.year()
                    && month == self.today_date.month();
                let label = short_month(locale, month);
                cells.push(keyboard_button(
                    div()
                        .id(format!("calendar-picker-month-{month}"))
                        .flex_grow(1.)
                        .min_w(px(0.))
                        .h(px(40.))
                        .m(px(2.))
                        .rounded(px(5.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(13.))
                        .font_weight(if selected {
                            gpui::FontWeight::SEMIBOLD
                        } else {
                            gpui::FontWeight::NORMAL
                        })
                        .text_color(rgb(if selected { theme.text } else { theme.muted }))
                        .when(selected, |cell| cell.bg(theme.color("surface3")))
                        .when(!selected && today, |cell| {
                            cell.border_1().border_color(rgb(theme.brand_bright))
                        })
                        .hover(|style| style.bg(theme.color("surface3")))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| this.select_month(month, cx)))
                        .child(label),
                    theme,
                ));
            }
            months.push(div().w_full().flex().children(cells));
        }
        div()
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.month_picker_open = false;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .absolute()
                    .left(left)
                    .top(px(50.))
                    .w(width)
                    .p(px(8.))
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .bg(theme.color("calendarNewMenuBackground"))
                    .shadow(crate::ui::shared::floating_surface_shadow())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .w_full()
                            .h(px(34.))
                            .px(px(3.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(16.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(self.month_picker_year.to_string()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(2.))
                                    .child(keyboard_button(
                                        div()
                                            .id("calendar-picker-previous-year")
                                            .size(px(30.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .rounded(px(4.))
                                            .hover(|style| style.bg(theme.color("surface3")))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.month_picker_year -= 1;
                                                cx.notify();
                                            }))
                                            .child(fluent_icon("ChevronLeftRegular", "muted", 15.)),
                                        theme,
                                    ))
                                    .child(keyboard_button(
                                        div()
                                            .id("calendar-picker-next-year")
                                            .size(px(30.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .rounded(px(4.))
                                            .hover(|style| style.bg(theme.color("surface3")))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.month_picker_year += 1;
                                                cx.notify();
                                            }))
                                            .child(fluent_icon(
                                                "ChevronRightRegular",
                                                "muted",
                                                15.,
                                            )),
                                        theme,
                                    )),
                            ),
                    )
                    .children(months),
            )
            .into_any_element()
    }

    fn view_menu_overlay(&self, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = self.theme;
        let locale = self.locale;
        let viewport_width = window.bounds().size.width;
        let width = px(270.).min((viewport_width - px(24.)).max(px(1.)));
        let base_right = if viewport_width < px(900.) {
            210.
        } else {
            330.
        };
        let right = px(base_right).min((viewport_width - width - px(8.)).max(px(8.)));
        let day_count = match self.view {
            CalendarViewKind::Day => Some(1),
            CalendarViewKind::Days(count) => Some(count.clamp(1, 7)),
            _ => None,
        };
        let days_submenu = self.day_count_menu_open.then(|| {
            div()
                .w_full()
                .pl(px(34.))
                .flex()
                .flex_col()
                .children((1..=7).map(|count| {
                    let selected = day_count == Some(count);
                    let label = tr(locale, "calendar-header.daysCount", "{count} dias")
                        .replace("{count}", &count.to_string());
                    self.toolbar_menu_item(
                        format!("calendar-view-days-{count}"),
                        label,
                        None,
                        selected,
                        false,
                        true,
                        cx,
                        move |this, _, _, cx| {
                            this.view_menu_open = false;
                            this.day_count_menu_open = false;
                            this.change_view(
                                if count == 1 {
                                    CalendarViewKind::Day
                                } else {
                                    CalendarViewKind::Days(count)
                                },
                                cx,
                            );
                        },
                    )
                }))
        });
        let month_label = tr(locale, "calendar-screen.month", "Mês");
        let week_label = tr(locale, "calendar-screen.week", "Semana");
        let work_week_label = tr(locale, "calendar-header.workWeek", "Semana de trabalho");
        let day_label = tr(locale, "calendar-screen.day", "Dia");
        let agenda_label = tr(locale, "calendar-header.agenda", "Agenda");
        div()
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.view_menu_open = false;
                    this.day_count_menu_open = false;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .absolute()
                    .right(right)
                    .top(px(50.))
                    .w(width)
                    .id("calendar-view-menu-scroll")
                    .max_h((window.bounds().size.height - px(70.)).max(px(1.)))
                    .overflow_y_scroll()
                    .p(px(6.))
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .bg(theme.color("calendarNewMenuBackground"))
                    .shadow(crate::ui::shared::floating_surface_shadow())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(self.toolbar_menu_item(
                        "calendar-view-day".into(),
                        day_label,
                        Some("CalendarMonthRegular"),
                        day_count == Some(1),
                        true,
                        true,
                        cx,
                        |this, _, _, cx| {
                            this.day_count_menu_open = !this.day_count_menu_open;
                            cx.notify();
                        },
                    ))
                    .when_some(days_submenu, |menu, submenu| menu.child(submenu))
                    .child(self.toolbar_menu_item(
                        "calendar-view-work-week".into(),
                        work_week_label,
                        Some("CalendarMonthRegular"),
                        self.view == CalendarViewKind::WorkWeek,
                        false,
                        true,
                        cx,
                        |this, _, _, cx| {
                            this.view_menu_open = false;
                            this.day_count_menu_open = false;
                            this.change_view(CalendarViewKind::WorkWeek, cx);
                        },
                    ))
                    .child(self.toolbar_menu_item(
                        "calendar-view-week".into(),
                        week_label,
                        Some("CalendarMonthRegular"),
                        self.view == CalendarViewKind::Week,
                        false,
                        true,
                        cx,
                        |this, _, _, cx| {
                            this.view_menu_open = false;
                            this.day_count_menu_open = false;
                            this.change_view(CalendarViewKind::Week, cx);
                        },
                    ))
                    .child(self.toolbar_menu_item(
                        "calendar-view-month".into(),
                        month_label,
                        Some("CalendarMonthRegular"),
                        self.view == CalendarViewKind::Month,
                        false,
                        true,
                        cx,
                        |this, _, _, cx| {
                            this.view_menu_open = false;
                            this.day_count_menu_open = false;
                            this.change_view(CalendarViewKind::Month, cx);
                        },
                    ))
                    .child(self.toolbar_menu_item(
                        "calendar-view-agenda".into(),
                        agenda_label,
                        Some("CalendarMonthRegular"),
                        self.view == CalendarViewKind::Agenda,
                        false,
                        true,
                        cx,
                        |this, _, _, cx| {
                            this.view_menu_open = false;
                            this.day_count_menu_open = false;
                            this.change_view(CalendarViewKind::Agenda, cx);
                        },
                    ))
                    .child(div().w_full().h(px(1.)).my(px(5.)).bg(rgb(theme.line)))
                    .child(self.toolbar_menu_item(
                        "calendar-view-split".into(),
                        tr(locale, "calendar-header.splitView", "Modo divisão"),
                        Some("GridRegular"),
                        false,
                        false,
                        false,
                        cx,
                        |_, _, _, _| {},
                    ))
                    .child(self.toolbar_menu_item(
                        "calendar-view-timescale".into(),
                        tr(locale, "calendar-header.timeScale", "Escala de tempo"),
                        Some("ClockRegular"),
                        false,
                        true,
                        false,
                        cx,
                        |_, _, _, _| {},
                    ))
                    .child(self.toolbar_menu_item(
                        "calendar-view-saved".into(),
                        tr(locale, "calendar-header.savedViews", "Visualizações salvas"),
                        Some("SaveRegular"),
                        false,
                        true,
                        false,
                        cx,
                        |_, _, _, _| {},
                    )),
            )
            .into_any_element()
    }

    fn filter_menu_overlay(&self, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = self.theme;
        let locale = self.locale;
        let viewport_width = window.bounds().size.width;
        let width = px(300.).min((viewport_width - px(24.)).max(px(1.)));
        let base_right = if viewport_width < px(900.) {
            145.
        } else {
            240.
        };
        let right = px(base_right).min((viewport_width - width - px(8.)).max(px(8.)));
        let categories = self.categories.clone();
        let category_rows =
            (self.filter_submenu == Some(CalendarFilterSubmenu::Categories)).then(|| {
                let mut rows = div().w_full().pl(px(26.)).flex().flex_col();
                if categories.is_empty() {
                    rows = rows.child(self.toolbar_menu_item(
                        "calendar-filter-no-categories".into(),
                        tr(
                            locale,
                            "calendar-menu.noCategories",
                            "Nenhuma categoria disponível",
                        ),
                        None,
                        false,
                        false,
                        false,
                        cx,
                        |_, _, _, _| {},
                    ));
                }
                rows.children(categories.into_iter().map(|category| {
                    let selected = self.filters.categories.contains(&category);
                    let item_category = category.clone();
                    self.toolbar_menu_item(
                        format!("calendar-filter-category-{}", category),
                        category,
                        None,
                        selected,
                        false,
                        true,
                        cx,
                        move |this, _, _, cx| {
                            if !this.filters.categories_enabled {
                                this.filters.categories_enabled = true;
                                this.filters.categories.clear();
                            }
                            if !this.filters.categories.insert(item_category.clone()) {
                                this.filters.categories.remove(&item_category);
                            }
                            if this.filters.categories.is_empty() {
                                this.filters.categories_enabled = false;
                            }
                            cx.notify();
                        },
                    )
                }))
            });
        let show_as_rows =
            (self.filter_submenu == Some(CalendarFilterSubmenu::ShowAs)).then(|| {
                let values = [
                    ("free", "calendar-header.free", "Livre"),
                    ("tentative", "calendar-header.tentative", "Provisório"),
                    ("busy", "calendar-header.busy", "Ocupado"),
                    ("outOfOffice", "calendar-header.oof", "Ausente"),
                    (
                        "workingElsewhere",
                        "calendar-header.workingElsewhere",
                        "Trabalhando em outro local",
                    ),
                ];
                div()
                    .w_full()
                    .pl(px(26.))
                    .flex()
                    .flex_col()
                    .children(values.into_iter().map(|(value, key, fallback)| {
                        let selected = self.filters.show_as.as_deref() == Some(value);
                        let value_owned = value.to_owned();
                        self.toolbar_menu_item(
                            format!("calendar-filter-show-as-{value}"),
                            tr(locale, key, fallback),
                            None,
                            selected,
                            false,
                            true,
                            cx,
                            move |this, _, _, cx| {
                                this.filters.show_as = if selected {
                                    None
                                } else {
                                    Some(value_owned.clone())
                                };
                                cx.notify();
                            },
                        )
                    }))
            });
        let recurrence_rows = (self.filter_submenu == Some(CalendarFilterSubmenu::Recurrence))
            .then(|| {
                let values = [
                    (None, "calendar-header.all", "Todos"),
                    (Some(false), "calendar-header.oneTime", "Não recorrentes"),
                    (Some(true), "calendar-screen.recurring", "Recorrentes"),
                ];
                div()
                    .w_full()
                    .pl(px(26.))
                    .flex()
                    .flex_col()
                    .children(values.into_iter().map(|(value, key, fallback)| {
                        let selected = self.filters.recurrence == value;
                        self.toolbar_menu_item(
                            format!("calendar-filter-recurrence-{}", key),
                            tr(locale, key, fallback),
                            None,
                            selected,
                            false,
                            true,
                            cx,
                            move |this, _, _, cx| {
                                this.filters.recurrence = value;
                                cx.notify();
                            },
                        )
                    }))
            });
        let has_filters = self.filters != CalendarFilterState::default();
        div()
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.filter_menu_open = false;
                    this.filter_submenu = None;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .absolute()
                    .right(right)
                    .top(px(50.))
                    .w(width)
                    .id("calendar-filter-menu-scroll")
                    .max_h((window.bounds().size.height - px(70.)).max(px(1.)))
                    .overflow_y_scroll()
                    .p(px(6.))
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .bg(theme.color("calendarNewMenuBackground"))
                    .shadow(crate::ui::shared::floating_surface_shadow())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .when(has_filters, |menu| {
                        menu.child(self.toolbar_menu_item(
                            "calendar-filter-clear".into(),
                            tr(locale, "calendar-header.clearFilters", "Limpar filtros"),
                            Some("DismissRegular"),
                            false,
                            false,
                            true,
                            cx,
                            |this, _, _, cx| {
                                this.filters = CalendarFilterState::default();
                                this.filter_submenu = None;
                                cx.notify();
                            },
                        ))
                        .child(div().w_full().h(px(1.)).my(px(5.)).bg(rgb(theme.line)))
                    })
                    .child(self.toolbar_menu_item(
                        "calendar-filter-appointments".into(),
                        tr(locale, "calendar-header.appointments", "Compromissos"),
                        None,
                        self.filters.appointments,
                        false,
                        true,
                        cx,
                        |this, _, _, cx| {
                            this.filters.appointments = !this.filters.appointments;
                            cx.notify();
                        },
                    ))
                    .child(self.toolbar_menu_item(
                        "calendar-filter-meetings".into(),
                        tr(locale, "calendar-screen.meeting", "Reuniões"),
                        None,
                        self.filters.meetings,
                        false,
                        true,
                        cx,
                        |this, _, _, cx| {
                            this.filters.meetings = !this.filters.meetings;
                            cx.notify();
                        },
                    ))
                    .child(self.toolbar_menu_item(
                        "calendar-filter-voting-blocks".into(),
                        tr(
                            locale,
                            "calendar-header.votingBlocks",
                            "Bloqueios de votação",
                        ),
                        None,
                        false,
                        true,
                        false,
                        cx,
                        |_, _, _, _| {},
                    ))
                    .child(self.toolbar_menu_item(
                        "calendar-filter-reservations".into(),
                        tr(locale, "calendar-header.reservations", "Reservas"),
                        None,
                        false,
                        true,
                        false,
                        cx,
                        |_, _, _, _| {},
                    ))
                    .child(div().w_full().h(px(1.)).my(px(5.)).bg(rgb(theme.line)))
                    .child(self.toolbar_menu_item(
                        "calendar-filter-categories".into(),
                        tr(locale, "calendar-header.categories", "Categorias"),
                        None,
                        self.filters.categories_enabled,
                        true,
                        true,
                        cx,
                        |this, _, _, cx| {
                            this.filter_submenu =
                                if this.filter_submenu == Some(CalendarFilterSubmenu::Categories) {
                                    None
                                } else {
                                    Some(CalendarFilterSubmenu::Categories)
                                };
                            cx.notify();
                        },
                    ))
                    .when_some(category_rows, |menu, rows| menu.child(rows))
                    .child(self.toolbar_menu_item(
                        "calendar-filter-show-as".into(),
                        tr(locale, "calendar-header.showAs", "Mostrar como"),
                        None,
                        self.filters.show_as.is_some(),
                        true,
                        true,
                        cx,
                        |this, _, _, cx| {
                            this.filter_submenu =
                                if this.filter_submenu == Some(CalendarFilterSubmenu::ShowAs) {
                                    None
                                } else {
                                    Some(CalendarFilterSubmenu::ShowAs)
                                };
                            cx.notify();
                        },
                    ))
                    .when_some(show_as_rows, |menu, rows| menu.child(rows))
                    .child(self.toolbar_menu_item(
                        "calendar-filter-recurrence".into(),
                        tr(locale, "calendar-screen.recurring", "Recorrência"),
                        None,
                        self.filters.recurrence.is_some(),
                        true,
                        true,
                        cx,
                        |this, _, _, cx| {
                            this.filter_submenu =
                                if this.filter_submenu == Some(CalendarFilterSubmenu::Recurrence) {
                                    None
                                } else {
                                    Some(CalendarFilterSubmenu::Recurrence)
                                };
                            cx.notify();
                        },
                    ))
                    .when_some(recurrence_rows, |menu, rows| menu.child(rows))
                    .child(self.toolbar_menu_item(
                        "calendar-filter-personal".into(),
                        tr(locale, "calendar-header.personal", "Pessoalmente"),
                        None,
                        self.filters.private_only,
                        false,
                        true,
                        cx,
                        |this, _, _, cx| {
                            this.filters.private_only = !this.filters.private_only;
                            cx.notify();
                        },
                    )),
            )
            .into_any_element()
    }

    fn more_menu_overlay(&self, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = self.theme;
        let locale = self.locale;
        let viewport_width = window.bounds().size.width;
        let width = px(250.).min((viewport_width - px(24.)).max(px(1.)));
        let base_right = if viewport_width < px(900.) {
            110.
        } else {
            205.
        };
        let right = px(base_right).min((viewport_width - width - px(8.)).max(px(8.)));
        div()
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.more_menu_open = false;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .absolute()
                    .right(right)
                    .top(px(50.))
                    .w(width)
                    .p(px(6.))
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .bg(theme.color("calendarNewMenuBackground"))
                    .shadow(crate::ui::shared::floating_surface_shadow())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(self.toolbar_menu_item(
                        "calendar-more-print".into(),
                        tr(
                            locale,
                            "calendar-header.printCalendar",
                            "Imprimir calendário",
                        ),
                        Some("PrintRegular"),
                        false,
                        false,
                        true,
                        cx,
                        |this, _, _, cx| {
                            this.more_menu_open = false;
                            let html = this.printable_calendar_html();
                            this.emit(CalendarIntent::PrintCalendar { html }, cx);
                        },
                    ))
                    .child(self.toolbar_menu_item(
                        "calendar-more-refresh".into(),
                        tr(locale, "calendar-screen.refresh", "Atualizar agenda"),
                        Some("ArrowClockwiseRegular"),
                        false,
                        false,
                        true,
                        cx,
                        |this, _, _, cx| {
                            this.more_menu_open = false;
                            this.emit(CalendarIntent::Refresh, cx);
                        },
                    ))
                    .child(div().w_full().h(px(1.)).my(px(5.)).bg(rgb(theme.line)))
                    .child(self.toolbar_menu_item(
                        "calendar-more-share".into(),
                        tr(
                            locale,
                            "calendar-header.shareCalendar",
                            "Compartilhar calendário",
                        ),
                        Some("ShareAndroidRegular"),
                        false,
                        false,
                        false,
                        cx,
                        |_, _, _, _| {},
                    ))
                    .child(self.toolbar_menu_item(
                        "calendar-more-settings".into(),
                        tr(
                            locale,
                            "calendar-header.calendarSettings",
                            "Configurações do calendário",
                        ),
                        Some("Settings24Regular"),
                        false,
                        false,
                        false,
                        cx,
                        |_, _, _, _| {},
                    )),
            )
            .into_any_element()
    }
    pub fn take_last_intent(&mut self) -> Option<CalendarIntent> {
        self.last_intent.take()
    }

    fn emit(&mut self, intent: CalendarIntent, cx: &mut Context<Self>) {
        self.last_intent = Some(intent.clone());
        if let Some(handler) = &self.action_handler {
            handler(intent);
        }
        cx.notify();
    }

    fn navigate_period(&mut self, direction: i32, cx: &mut Context<Self>) {
        self.close_toolbar_popovers();
        self.begin_overflow_close(cx);
        self.display_date = match self.view {
            CalendarViewKind::Month => add_months(self.selected_date, direction),
            CalendarViewKind::Agenda => self.display_date + Duration::days(7 * direction as i64),
            CalendarViewKind::Week => self.display_date + Duration::days(7 * direction as i64),
            CalendarViewKind::WorkWeek => self.display_date + Duration::days(7 * direction as i64),
            CalendarViewKind::Day => self.display_date + Duration::days(direction as i64),
            CalendarViewKind::Days(count) => {
                self.display_date
                    + Duration::days(i64::from(count.clamp(1, 7)) * i64::from(direction))
            }
        };
        self.selected_date = self.display_date;
        self.selected_day_explicit = true;
        if self.view == CalendarViewKind::Month {
            self.month_offset = month_offset_between(self.today_date, self.display_date);
        }
        self.emit(CalendarIntent::NavigatePeriod(direction), cx);
    }

    fn select_day(&mut self, day: NaiveDate, cx: &mut Context<Self>) {
        self.begin_overflow_close(cx);
        self.selected_date = day;
        self.display_date = day;
        self.selected_day_explicit = true;
        if self.view == CalendarViewKind::Month {
            self.month_offset = month_offset_between(self.today_date, day);
        }
        self.emit(CalendarIntent::SelectDay(day), cx);
    }

    fn change_view(&mut self, view: CalendarViewKind, cx: &mut Context<Self>) {
        self.begin_overflow_close(cx);
        self.view = view;
        self.emit(CalendarIntent::ChangeView(view), cx);
    }

    fn first_day_of_week(&self) -> u32 {
        match self.locale.resolved() {
            Locale::Es | Locale::Fr => 1,
            _ => 0,
        }
    }

    fn weekday_index(&self, day: NaiveDate) -> usize {
        ((day.weekday().num_days_from_sunday() + 7 - self.first_day_of_week()) % 7) as usize
    }

    fn week_start(&self, date: NaiveDate) -> NaiveDate {
        date - Duration::days(self.weekday_index(date) as i64)
    }

    fn work_week_start(&self, date: NaiveDate) -> NaiveDate {
        date - Duration::days(i64::from(date.weekday().num_days_from_monday()))
    }

    fn work_week_dates(&self, date: NaiveDate) -> Vec<NaiveDate> {
        let monday = self.work_week_start(date);
        self.work_week_days
            .iter()
            .map(|offset| monday + Duration::days(i64::from(*offset)))
            .collect()
    }

    fn weekday_names(&self) -> [&'static str; 7] {
        let first_day = self.first_day_of_week() as usize;
        std::array::from_fn(|index| calendar_weekday_header(self.locale, (index + first_day) % 7))
    }

    fn month_name(&self, month: u32) -> &'static str {
        calendar_month(self.locale, month, false)
    }

    /// Qt calendarDayLongTitle(): "dddd, d MMMM yyyy".
    fn day_long_title(&self, date: NaiveDate) -> String {
        format!(
            "{}, {} {} {}",
            long_weekday(self.locale, date),
            date.day(),
            self.month_name(date.month()),
            date.year()
        )
    }

    fn page_title(&self) -> String {
        match self.view {
            // Qt calendarMonthTitle(): "MMMM yyyy" (locale month name, not capitalized).
            CalendarViewKind::Month => {
                let month = self.displayed_month();
                format!("{} {}", self.month_name(month.month()), month.year())
            }
            // Qt calendarRangeTitle(): "d MMM – d MMM yyyy" over seven days.
            CalendarViewKind::Week | CalendarViewKind::WorkWeek => {
                let (start, end) = if self.view == CalendarViewKind::WorkWeek {
                    let days = self.work_week_dates(self.display_date);
                    (
                        days.first().copied().unwrap_or(self.display_date),
                        days.last().copied().unwrap_or(self.display_date),
                    )
                } else {
                    let start = self.week_start(self.display_date);
                    (start, start + Duration::days(6))
                };
                format!(
                    "{} {} – {} {} {}",
                    start.day(),
                    short_month(self.locale, start.month()),
                    end.day(),
                    short_month(self.locale, end.month()),
                    end.year()
                )
            }
            CalendarViewKind::Days(count) => {
                let count = count.clamp(1, 7);
                let start = self.display_date;
                let end = start + Duration::days(i64::from(count) - 1);
                if count == 1 {
                    self.day_long_title(start)
                } else {
                    format!(
                        "{} {} – {} {} {}",
                        start.day(),
                        short_month(self.locale, start.month()),
                        end.day(),
                        short_month(self.locale, end.month()),
                        end.year()
                    )
                }
            }
            CalendarViewKind::Day => self.day_long_title(self.selected_date),
            CalendarViewKind::Agenda => {
                let start = self.week_start(self.display_date);
                let end = start + Duration::days(6);
                format!(
                    "{} {} – {} {} {}",
                    start.day(),
                    short_month(self.locale, start.month()),
                    end.day(),
                    short_month(self.locale, end.month()),
                    end.year()
                )
            }
        }
    }

    fn month_year_title(&self) -> String {
        let date = if self.view == CalendarViewKind::Month {
            self.displayed_month()
        } else {
            self.display_date
        };
        format!(
            "{} {}",
            capitalize_first(self.month_name(date.month())),
            date.year()
        )
    }

    fn displayed_month(&self) -> NaiveDate {
        add_months(self.today_date, self.month_offset)
            .with_day(1)
            .unwrap_or(self.today_date)
    }

    fn events_for_day(&self, day: NaiveDate) -> Vec<&CalendarEvent> {
        let mut events: Vec<&CalendarEvent> = self
            .events
            .iter()
            .filter(|event| {
                Self::event_occurs_on(event, day) && self.calendar_event_matches_filters(event)
            })
            .collect();
        events.sort_by_key(|event| {
            (
                event.start_time.clone(),
                event.title.clone(),
                event.event_id.clone(),
            )
        });
        events
    }

    fn has_visible_period_events(&self) -> bool {
        let days = match self.view {
            CalendarViewKind::Month => {
                let start = self.displayed_month();
                let next = add_months(start, 1);
                (0..(next - start).num_days())
                    .map(|offset| start + Duration::days(offset))
                    .collect::<Vec<_>>()
            }
            CalendarViewKind::Day => vec![self.selected_date],
            CalendarViewKind::Days(count) => (0..i64::from(count.clamp(1, 7)))
                .map(|offset| self.display_date + Duration::days(offset))
                .collect(),
            CalendarViewKind::WorkWeek => self.work_week_dates(self.display_date),
            CalendarViewKind::Week | CalendarViewKind::Agenda => {
                let start = self.week_start(self.display_date);
                (0..7)
                    .map(|offset| start + Duration::days(offset))
                    .collect()
            }
        };
        days.iter()
            .any(|date| !self.events_for_day(*date).is_empty())
    }

    fn event_occurs_on(event: &CalendarEvent, day: NaiveDate) -> bool {
        if event.excluded_dates.contains(&day) || day < event.event_date {
            return false;
        }
        match event.event_end_date {
            Some(end_date) if event.all_day => day < end_date,
            Some(end_date) if event.end_time != "00:00" => day <= end_date,
            Some(end_date) => day < end_date,
            None => day == event.event_date,
        }
    }

    fn event_start_minute_on(event: &CalendarEvent, day: NaiveDate) -> u32 {
        if day > event.event_date || event.all_day {
            return 0;
        }
        parse_minute(&event.start_time).unwrap_or(0)
    }

    fn event_end_minute_on(event: &CalendarEvent, day: NaiveDate) -> u32 {
        if event.event_end_date.is_some_and(|end_date| day < end_date) {
            return 24 * 60;
        }
        if event.all_day {
            return 24 * 60;
        }
        parse_minute(&event.end_time).unwrap_or_else(|| {
            Self::event_start_minute_on(event, day)
                .saturating_add(event.duration_minutes.max(1) as u32)
                .min(24 * 60)
        })
    }

    fn open_overflow(
        &mut self,
        day: NaiveDate,
        anchor_x: Pixels,
        anchor_y: Pixels,
        cx: &mut Context<Self>,
    ) {
        self.selected_date = day;
        self.selected_day_explicit = true;
        self.overflow_day = Some(day);
        self.overflow_anchor_x = anchor_x;
        self.overflow_anchor_y = anchor_y;
        self.overflow_needs_focus = true;
        self.overflow_closing = false;
        self.overflow_close_generation = self.overflow_close_generation.wrapping_add(1);
        self.emit(CalendarIntent::SelectDay(day), cx);
        cx.stop_propagation();
    }

    fn begin_overflow_close(&mut self, cx: &mut Context<Self>) {
        if self.overflow_day.is_none() || self.overflow_closing {
            return;
        }
        self.overflow_closing = true;
        self.overflow_close_generation = self.overflow_close_generation.wrapping_add(1);
        let generation = self.overflow_close_generation;
        cx.spawn(
            async move |page: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                cx.background_executor()
                    .timer(StdDuration::from_millis(100))
                    .await;
                let _ = page.update(cx, |this, cx| {
                    if this.overflow_close_generation == generation {
                        this.overflow_day = None;
                        this.overflow_closing = false;
                        cx.notify();
                    }
                });
            },
        )
        .detach();
        cx.notify();
    }

    fn overflow_fill(&self, event: &CalendarEvent) -> u32 {
        match event.show_as.as_str() {
            "tentative" => self.theme.color_rgb("calendarEventTentativeFill"),
            "outOfOffice" => self.theme.color_rgb("calendarEventOutOfOfficeFill"),
            "free" => self.theme.color_rgb("calendarEventFreeFill"),
            "workingElsewhere" => self.theme.color_rgb("calendarEventWorkingElsewhereFill"),
            _ => self.theme.color_rgb("calendarEventBusyFill"),
        }
    }

    fn overflow_tint(&self, event: &CalendarEvent) -> u32 {
        match event.show_as.as_str() {
            "tentative" => self.theme.color_rgb("calendarEventTentative"),
            "outOfOffice" => self.theme.color_rgb("calendarEventOutOfOffice"),
            "free" => self.theme.brand_bright,
            "workingElsewhere" => self.theme.color_rgb("calendarEventBusy"),
            _ => event.color,
        }
    }

    fn overflow_duration_label(&self, event: &CalendarEvent) -> String {
        if event.all_day {
            return tr(self.locale, "calendar-screen.allDay", "Dia todo").to_string();
        }
        let minutes = event.duration_minutes.max(0);
        let hours = minutes / 60;
        let remainder = minutes % 60;
        let (key, fallback) = if hours > 0 && remainder > 0 {
            (
                "calendar.dayOverflow.durationHoursAndMinutes",
                "{hours} h {minutes} min",
            )
        } else if hours > 0 {
            ("calendar.dayOverflow.durationHours", "{hours} h")
        } else {
            ("calendar.dayOverflow.durationMinutes", "{minutes} min")
        };
        tr(self.locale, key, fallback)
            .to_string()
            .replace("{hours}", &hours.to_string())
            .replace(
                "{minutes}",
                &if remainder > 0 { remainder } else { minutes }.to_string(),
            )
    }

    fn overflow_event_row(
        &self,
        event: &CalendarEvent,
        day: NaiveDate,
        index: usize,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = self.theme;
        let event_id = event.event_id.clone();
        let title = event.title.clone();
        let intent_title = title.clone();
        let display_title = localize_calendar_event_title(&title, self.locale);
        let tint = self.overflow_tint(event);
        let patterned = calendar_event_patterned(event);
        let duration = self.overflow_duration_label(event);
        let time = if event.all_day {
            tr(self.locale, "calendar-screen.allDay", "Dia todo").to_string()
        } else {
            event.start_time.clone()
        };
        let repeated = event.repeat_rule != "none";
        keyboard_button(
            div()
                .w_full()
                .h(px(58.))
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(12.))
                .rounded(px(2.))
                .hover(|style| style.bg(theme.color("surface3")))
                .opacity(if event.cancelled { 0.6 } else { 1. })
                .cursor_pointer()
                .id(format!(
                    "calendar-overflow-event-{}-{index}-{event_id}",
                    day.format("%Y%m%d")
                ))
                .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                    let (_, anchor_y) = click_anchor(event);
                    this.selected_date = day;
                    this.selected_event = Some((event_id.clone(), intent_title.clone(), day));
                    this.emit(
                        CalendarIntent::OpenEvent {
                            event_id: event_id.clone(),
                            title: intent_title.clone(),
                            date: day,
                            anchor_x: this.overflow_popup_right,
                            anchor_y: anchor_y - px(42.),
                            sidebar_anchor: false,
                            prefer_left: true,
                        },
                        cx,
                    );
                })),
            theme,
        )
        .child(calendar_event_stripe(theme, tint, 40., patterned))
        .child(
            div()
                .w(px(58.))
                .flex()
                .flex_col()
                .gap(px(1.))
                .text_size(px(12.))
                .text_color(rgb(theme.muted))
                .child(time)
                .child(duration),
        )
        .child(
            div().flex_grow(1.).overflow_hidden().child(
                calendar_event_title_view(display_title, theme, 14., event.cancelled)
                    .font_weight(gpui::FontWeight::MEDIUM),
            ),
        )
        .when(repeated, |this| {
            this.child(fluent_icon("ArrowRepeatAllRegular", "muted", 14.).into_any_element())
        })
    }

    fn overflow_popup(
        &self,
        day: NaiveDate,
        width: Pixels,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let theme = self.theme;
        let day_title = format!(
            "{}, {} {}",
            short_weekday(self.locale, day),
            day.day(),
            short_month(self.locale, day.month())
        );
        let mut events = self.events_for_day(day);
        events.sort_by_key(|event| (event.start_time.clone(), event.title.clone()));
        let now_minute = parse_minute(&self.current_time).unwrap_or(0);
        let next_index = events.iter().position(|event| {
            !event.cancelled
                && !event.all_day
                && (day > self.today_date
                    || (day == self.today_date
                        && Self::event_start_minute_on(event, day) >= now_minute))
        });
        let next = next_index.and_then(|index| events.get(index).map(|event| (*event).clone()));
        let rows = events
            .into_iter()
            .enumerate()
            .filter_map(|(index, event)| {
                (Some(index) != next_index).then(|| self.overflow_event_row(event, day, index, cx))
            })
            .collect::<Vec<_>>();
        let next_section = next.map(|event| {
            let minutes = if day == self.today_date {
                Self::event_start_minute_on(&event, day).saturating_sub(now_minute)
            } else {
                0
            };
            self.overflow_next_event(event, day, minutes, cx)
        });
        let body = div()
            .id("calendar-overflow-events")
            .w_full()
            .flex_grow(1.)
            .flex()
            .flex_col()
            .gap(px(2.))
            .overflow_y_scroll()
            .children(next_section)
            .children(rows);
        div()
            .relative()
            .w(width)
            .h(height)
            .flex()
            .flex_col()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(theme.color("calendarDayPopoverBackground"))
            .shadow(crate::ui::shared::floating_surface_shadow())
            .child(
                div()
                    .w_full()
                    .h(px(48.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(16.))
                    .border_b_1()
                    .border_color(rgb(theme.line))
                    .text_size(px(16.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .overflow_hidden()
                    .child(day_title),
            )
            .child(body)
    }

    fn overflow_next_event(
        &self,
        event: CalendarEvent,
        day: NaiveDate,
        remaining_minutes: u32,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let theme = self.theme;
        let title = localize_calendar_event_title(&event.title, self.locale);
        let event_id = event.event_id.clone();
        let chat_target = event.chat_target.clone();
        let location = if !event.location.is_empty() {
            event.location.clone()
        } else if !event.join_url.is_empty() {
            tr(
                self.locale,
                "calendar.eventPopover.teamsMeeting",
                "Reuniões do Microsoft Teams",
            )
            .to_string()
        } else {
            String::new()
        };
        let organizer = if event.organizer_name.is_empty() {
            tr(
                self.locale,
                "calendar.eventPopover.organizer",
                "Organizador",
            )
            .to_string()
        } else {
            event.organizer_name.clone()
        };
        let initials = organizer
            .split_whitespace()
            .take(2)
            .filter_map(|part| part.chars().next())
            .collect::<String>()
            .to_uppercase();
        let countdown = if day > self.today_date {
            tr(
                self.locale,
                "calendar.dayPopover.upcoming",
                "Próxima reunião",
            )
            .to_string()
        } else if remaining_minutes > 0 {
            format!("em {remaining_minutes} m")
        } else {
            tr(self.locale, "calendar.dayPopover.now", "Agora").to_string()
        };
        let time = if event.all_day {
            tr(self.locale, "calendar-screen.allDay", "Dia todo").to_string()
        } else {
            event.start_time.clone()
        };
        let duration = if event.all_day {
            String::new()
        } else if event.duration_minutes >= 60 {
            format!("{:.1} h", event.duration_minutes as f32 / 60.0)
        } else {
            format!("{} m", event.duration_minutes.max(1))
        };
        div()
            .w_full()
            .px(px(12.))
            .pt(px(10.))
            .pb(px(12.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .bg(theme.color("calendarDayHighlight"))
            .child(
                div()
                    .flex_none()
                    .h(px(24.))
                    .px(px(9.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .rounded(px(12.))
                    .bg(theme.color("calendarPopoverAccent"))
                    .text_size(px(12.))
                    .text_color(theme.color("calendarPopoverAccentText"))
                    .child(fluent_icon("ClockRegular", "muted", 12.))
                    .child(countdown),
            )
            .child(
                div()
                    .w_full()
                    .p(px(10.))
                    .flex()
                    .items_start()
                    .gap(px(10.))
                    .rounded(px(2.))
                    .bg(theme.color("calendarOverflowBackground"))
                    .child(
                        calendar_event_stripe(
                            theme,
                            self.overflow_tint(&event),
                            112.,
                            calendar_event_patterned(&event),
                        )
                        .w(px(6.)),
                    )
                    .child(
                        div()
                            .w(px(48.))
                            .flex_none()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .text_size(px(12.))
                            .text_color(rgb(theme.muted))
                            .child(time)
                            .child(duration),
                    )
                    .child(
                        div()
                            .flex_grow(1.)
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme.color("calendarPopoverAccent"))
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(rgb(theme.muted))
                                    .child(location),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .size(px(22.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .rounded_full()
                                            .bg(theme.color("surface2"))
                                            .text_size(px(9.))
                                            .child(initials),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(rgb(theme.muted))
                                            .child(organizer),
                                    ),
                            )
                            .when(!chat_target.is_empty(), |card| {
                                let target = chat_target.clone();
                                card.child(
                                    div()
                                        .id(format!("calendar-overflow-chat-{event_id}"))
                                        .w_full()
                                        .h(px(38.))
                                        .mt(px(4.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(6.))
                                        .rounded(px(2.))
                                        .border_1()
                                        .border_color(theme.color("calendarPopoverAccent"))
                                        .text_size(px(12.))
                                        .text_color(theme.color("calendarPopoverAccent"))
                                        .hover(|style| style.bg(theme.color("surface3")))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.emit(
                                                CalendarIntent::OpenConversation(target.clone()),
                                                cx,
                                            );
                                            cx.stop_propagation();
                                        }))
                                        .child(fluent_icon("ChatRegular", "brand", 13.))
                                        .child(tr(
                                            self.locale,
                                            "calendar.dayPopover.chatParticipants",
                                            "Chat com os participantes",
                                        )),
                                )
                            }),
                    ),
            )
    }

    fn new_menu_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let locale = self.locale;
        let focus = self
            .new_menu_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let viewport_width = window.bounds().size.width;
        let menu_width = px(260.).min((viewport_width - px(24.)).max(px(1.)));

        div()
            .absolute()
            .inset_0()
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key.as_str() == "escape" {
                    this.new_menu_open = false;
                    cx.notify();
                }
            }))
            .child(
                div()
                    .track_focus(&focus)
                    .absolute()
                    .right(px(16.))
                    .top(px(50.))
                    .w(menu_width)
                    .p(px(6.))
                    .flex()
                    .flex_col()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(t.line))
                    .bg(t.color("calendarNewMenuBackground"))
                    .shadow(crate::ui::shared::floating_surface_shadow())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(self.toolbar_menu_item(
                        "calendar-new-event".into(),
                        tr(locale, "calendar-create.event", "Evento"),
                        Some("CalendarMonthRegular"),
                        false,
                        false,
                        true,
                        cx,
                        |this, _, _, cx| {
                            this.new_menu_open = false;
                            this.emit(CalendarIntent::OpenSchedule, cx);
                        },
                    ))
                    .child(self.toolbar_menu_item(
                        "calendar-new-channel-meeting".into(),
                        tr(locale, "calendar-create.channelMeeting", "Reunião do canal"),
                        Some("TextBulletListRegular"),
                        false,
                        false,
                        false,
                        cx,
                        |_, _, _, _| {},
                    ))
                    .child(div().w_full().h(px(1.)).my(px(6.)).bg(rgb(t.line)))
                    .child(
                        div()
                            .w_full()
                            .px(px(12.))
                            .py(px(8.))
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(t.muted))
                            .child(tr(
                                locale,
                                "calendar-create.organizationTemplates",
                                "Modelos da organização",
                            )),
                    )
                    .child(self.toolbar_menu_item(
                        "calendar-new-webinar".into(),
                        tr(locale, "calendar-create.webinar", "Webinar"),
                        Some("DesktopToolboxRegular"),
                        false,
                        false,
                        false,
                        cx,
                        |_, _, _, _| {},
                    ))
                    .child(self.toolbar_menu_item(
                        "calendar-new-general-meeting".into(),
                        tr(locale, "calendar-create.generalMeeting", "Reunião geral"),
                        Some("Speaker2Regular"),
                        false,
                        false,
                        false,
                        cx,
                        |_, _, _, _| {},
                    ))
                    .child(self.toolbar_menu_item(
                        "calendar-new-virtual-appointment".into(),
                        tr(
                            locale,
                            "calendar-create.virtualAppointment",
                            "Compromisso virtual",
                        ),
                        Some("CalendarClockRegular"),
                        false,
                        false,
                        false,
                        cx,
                        |_, _, _, _| {},
                    ))
                    .child(self.toolbar_menu_item(
                        "calendar-new-live-event".into(),
                        tr(locale, "calendar-create.liveEvent", "Evento ao Vivo"),
                        Some("ShareScreenStartRegular"),
                        false,
                        false,
                        false,
                        cx,
                        |_, _, _, _| {},
                    ))
                    .with_animation(
                        "calendar-new-menu-enter",
                        Animation::new(StdDuration::from_millis(180))
                            .with_easing(|progress| 1. - (1. - progress).powi(3)),
                        |element, progress| {
                            element
                                .opacity(progress)
                                .top(px(50. + 6. * (1. - progress)))
                        },
                    ),
            )
    }

    fn overflow_overlay(
        &mut self,
        day: NaiveDate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let focus = self
            .overflow_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        if self.overflow_needs_focus {
            if !focus.contains_focused(window, cx) {
                self.overflow_previous_focus = window.focused(cx);
            }
            window.focus(&focus, cx);
            self.overflow_needs_focus = false;
        }
        self.overflow_was_visible = true;
        let rail_width = if window.bounds().size.width < px(900.) {
            px(56.)
        } else {
            px(66.)
        };
        let viewport_width = window.bounds().size.width - rail_width;
        let viewport_height = window.bounds().size.height - px(45.);
        let events = self.events_for_day(day);
        let popup_width = px(380.).min((viewport_width - px(16.)).max(px(1.)));
        let desired_height =
            px(48. + events.len() as f32 * 62. + if events.is_empty() { 0. } else { 196. });
        let popup_height = px(560.)
            .min((viewport_height - px(16.)).max(px(1.)))
            .min(desired_height.max(px(1.)));
        let margin = px(8.);
        let gap = px(8.);
        let mut left = self.overflow_anchor_x + gap;
        if left + popup_width > viewport_width - margin {
            left = self.overflow_anchor_x - popup_width - gap;
        }
        if left < margin {
            left = margin;
        }
        if left + popup_width > viewport_width - margin {
            left = viewport_width - popup_width - margin;
            if left < margin {
                left = margin;
            }
        }
        self.overflow_popup_right = left + popup_width + rail_width;
        let mut top = self.overflow_anchor_y;
        if top + popup_height > viewport_height - margin {
            top = viewport_height - popup_height - margin;
        }
        if top < margin {
            top = margin;
        }
        div()
            .absolute()
            .inset_0()
            .track_focus(&focus)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key.as_str() == "escape" {
                    this.begin_overflow_close(cx);
                }
            }))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(self.theme.color("hitTestTransparent"))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.begin_overflow_close(cx);
                        }),
                    ),
            )
            .child({
                let popup = self
                    .overflow_popup(day, popup_width, popup_height, cx)
                    .absolute()
                    .left(left)
                    .top(top);
                // Qt also scales this popup (.96→1 on entry, 1→.98 on exit).
                // GPUI 0.3.0 transforms only individual painted primitives
                // (SVG); it has no hit-test-aware subtree transform. Keep the
                // opacity animation here as the swappable GPUI transition seam.
                if self.overflow_closing {
                    popup.with_animation(
                        "calendar-overflow-popup-exit",
                        Animation::new(StdDuration::from_millis(100))
                            .with_easing(|delta| delta.powi(3)),
                        |element, delta| element.opacity(1. - delta),
                    )
                } else {
                    popup.with_animation(
                        "calendar-overflow-popup-enter",
                        Animation::new(StdDuration::from_millis(150))
                            .with_easing(|delta| 1. - (1. - delta).powi(3)),
                        |element, delta| element.opacity(delta),
                    )
                }
            })
    }

    pub fn set_live_meeting_threads(
        &mut self,
        threads: std::collections::HashSet<String>,
        cx: &mut Context<Self>,
    ) {
        if self.live_meeting_threads != threads {
            self.live_meeting_threads = threads;
            cx.notify();
        }
    }

    fn is_event_live(&self, event: &CalendarEvent) -> bool {
        !event.chat_target.is_empty() && self.live_meeting_threads.contains(&event.chat_target)
    }

    fn event_chip(
        &self,
        event: &CalendarEvent,
        displayed_day: NaiveDate,
        sidebar_anchor: bool,
        content_height: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let t = self.theme;
        let id = event.event_id.clone();
        let title = event.title.clone();
        let display_title = localize_calendar_event_title(&title, self.locale);
        let date = displayed_day;
        let context_id = id.clone();
        let context_title = title.clone();
        let event_sidebar_anchor = sidebar_anchor;
        let fill = self.overflow_fill(event);
        let tint = self.overflow_tint(event);
        let patterned = calendar_event_patterned(event);
        let card_fill = fill;
        let repeated = event.repeat_rule != "none";
        let selected = self.selected_event.as_ref().is_some_and(
            |(selected_id, selected_title, selected_date)| {
                if selected_id.is_empty() {
                    selected_title == &title && *selected_date == date
                } else {
                    selected_id == &id
                }
            },
        );
        let month_view = self.view == CalendarViewKind::Month;
        let event_time = if event.all_day {
            tr(self.locale, "calendar-screen.allDay", "Dia todo").to_string()
        } else {
            let start = Self::event_start_minute_on(event, displayed_day);
            let end = Self::event_end_minute_on(event, displayed_day).min(24 * 60);
            format!(
                "{} – {}",
                calendar_minute_label(start),
                calendar_minute_label(end)
            )
        };
        let month_hour = if event.all_day {
            tr(self.locale, "calendar-screen.allDay", "Dia todo").to_string()
        } else {
            event.start_time.clone()
        };
        let title_line = display_title.clone();
        let is_live = self.is_event_live(event);
        let live_join_id = event.event_id.clone();
        let live_join_url = event.join_url.clone();
        let detail_line = if repeated {
            format!(
                "{event_time} · {}",
                tr(self.locale, "calendar-screen.series", "Série")
            )
        } else {
            event_time
        };
        div()
            .relative()
            .w_full()
            .flex()
            .items_center()
            .when(month_view, |element| element.px(px(8.)))
            .when(!month_view && !event.all_day, |element| {
                element.pl(px(14.)).pr(px(6.)).pt(px(4.))
            })
            .when(!month_view && event.all_day, |element| {
                element.pl(px(16.)).pr(px(5.))
            })
            .rounded_sm()
            .bg(rgb(card_fill))
            .border_1()
            .border_color(rgb(if selected { t.brand_bright } else { t.line }))
            .when(selected, |element| element.border_2())
            .hover(|style| style.bg(rgb(lighten_rgb(card_fill, 1.1))))
            .cursor_pointer()
            .opacity(if event.cancelled { 0.6 } else { 1. })
            .text_size(px(10.))
            .text_color(rgb(t.text))
            .id(format!(
                "calendar-event-chip-{}-{id}",
                date.format("%Y%m%d")
            ))
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                let (anchor_x, anchor_y) = click_anchor(event);
                this.selected_event = Some((id.clone(), title.clone(), date));
                this.emit(
                    CalendarIntent::OpenEvent {
                        event_id: id.clone(),
                        title: title.clone(),
                        date,
                        anchor_x,
                        anchor_y,
                        sidebar_anchor: event_sidebar_anchor,
                        prefer_left: false,
                    },
                    cx,
                );
                cx.stop_propagation();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    this.selected_event = Some((context_id.clone(), context_title.clone(), date));
                    this.emit(
                        CalendarIntent::OpenContextMenu {
                            event_id: context_id.clone(),
                            title: context_title.clone(),
                            date,
                            anchor_x: event.position.x,
                            anchor_y: event.position.y,
                            sidebar_anchor: event_sidebar_anchor,
                        },
                        cx,
                    );
                    cx.stop_propagation();
                }),
            )
            .child(if month_view {
                calendar_event_stripe(t, tint, content_height, patterned)
                    .absolute()
                    .left(px(1.))
                    .top(px(0.))
            } else if event.all_day {
                calendar_event_stripe(t, tint, (content_height - 6.).max(0.), patterned)
                    .absolute()
                    .left(px(11.))
                    .top(px(3.))
            } else {
                calendar_event_stripe(t, tint, (content_height - 10.).max(0.), patterned)
                    .absolute()
                    .left(px(5.))
                    .top(px(5.))
            })
            .child(if month_view {
                div()
                    .flex_grow(1.)
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgb(t.muted))
                            .child(month_hour),
                    )
                    .when(repeated, |row| {
                        row.child(
                            div()
                                .flex_none()
                                .text_size(px(12.))
                                .text_color(rgb(t.muted))
                                .child("↻"),
                        )
                    })
                    .child(
                        div().flex_grow(1.).overflow_hidden().child(
                            calendar_event_title_view(title_line, t, 12., event.cancelled)
                                .whitespace_nowrap()
                                .text_ellipsis(),
                        ),
                    )
            } else if event.all_day {
                div()
                    .flex_grow(1.)
                    .overflow_hidden()
                    .text_size(px(11.))
                    .text_color(rgb(t.text))
                    .child(calendar_event_title_view(
                        title_line,
                        t,
                        11.,
                        event.cancelled,
                    ))
            } else {
                div()
                    .flex_grow(1.)
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .child(
                                div().flex_1().min_w(px(0.)).overflow_hidden().child(
                                    calendar_event_title_view(title_line, t, 12., event.cancelled)
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .whitespace_nowrap()
                                        .text_ellipsis(),
                                ),
                            )
                            .when(is_live, |row| {
                                row.child(
                                    div()
                                        .flex_none()
                                        .px(px(5.))
                                        .py(px(1.))
                                        .rounded(px(4.))
                                        .bg(rgb(t.color_rgb("meetingStatusSuccess")))
                                        .text_size(px(9.))
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(rgb(t.color_rgb("textOnAccent")))
                                        .child(tr(self.locale, "calendar-screen.live", "AO VIVO")),
                                )
                            }),
                    )
                    .child(if content_height >= 36. {
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(4.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(10.))
                                    .text_color(rgb(t.muted))
                                    .child(detail_line),
                            )
                            .when(is_live && !live_join_url.is_empty(), |row| {
                                let join_id = live_join_id.clone();
                                let join_url = live_join_url.clone();
                                row.child(
                                    div()
                                        .id(format!("calendar-live-join-{join_id}"))
                                        .flex_none()
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded(px(4.))
                                        .bg(rgb(t.brand))
                                        .text_size(px(9.))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(t.color_rgb("textOnAccent")))
                                        .cursor_pointer()
                                        .on_mouse_up(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                this.emit(
                                                    CalendarIntent::JoinEvent {
                                                        event_id: join_id.clone(),
                                                        join_url: join_url.clone(),
                                                    },
                                                    cx,
                                                );
                                                cx.stop_propagation();
                                            }),
                                        )
                                        .child(tr(
                                            self.locale,
                                            "calendar.eventPopover.join",
                                            "Ingressar",
                                        )),
                                )
                            })
                    } else {
                        div()
                    })
            })
    }

    fn all_day_row_height(&self) -> Pixels {
        let days = match self.view {
            CalendarViewKind::Day => vec![self.selected_date],
            CalendarViewKind::Days(count) => (0..usize::from(count.clamp(1, 7)))
                .map(|offset| self.display_date + Duration::days(offset as i64))
                .collect(),
            CalendarViewKind::WorkWeek => self.work_week_dates(self.display_date),
            _ => {
                let start = self.week_start(self.display_date);
                (0..7)
                    .map(|offset| start + Duration::days(offset))
                    .collect()
            }
        };
        let max_count = days
            .iter()
            .map(|date| {
                self.events_for_day(*date)
                    .iter()
                    .filter(|event| event.all_day)
                    .count()
                    .min(3)
            })
            .max()
            .unwrap_or(0);
        px(if max_count == 0 {
            0.
        } else {
            8. + max_count as f32 * 28.
        })
    }

    fn day_header(&self, day: NaiveDate, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let t = self.theme;
        let header_selected = day == self.selected_date;
        keyboard_button(
            div()
                .flex_grow(1.)
                .flex_basis(px(0.))
                .min_w(px(
                    if matches!(self.view, CalendarViewKind::Day | CalendarViewKind::Days(1)) {
                        280.
                    } else {
                        132.
                    },
                ))
                .h(px(58.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(1.))
                .border_b_1()
                .border_l(px(0.5))
                .border_color(rgb(t.line))
                .bg(if header_selected {
                    t.color("surface2")
                } else {
                    t.color("surface1")
                })
                .hover(|style| style.bg(t.color("surface2")))
                .cursor_pointer()
                .id(format!("calendar-day-header-{}", day.format("%Y%m%d")))
                .on_click(cx.listener(move |this, _, _, cx| this.select_day(day, cx))),
            t,
        )
        .child(
            div()
                .text_size(px(18.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rgb(if header_selected {
                    t.brand_bright
                } else {
                    t.text
                }))
                .child(day.day().to_string()),
        )
        .child(
            div()
                .text_size(px(10.))
                .text_color(rgb(t.muted))
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .child(
                    if matches!(self.view, CalendarViewKind::Day | CalendarViewKind::Days(1)) {
                        self.day_long_title(day)
                    } else {
                        format!(
                            "{} {}",
                            short_weekday(self.locale, day).to_uppercase(),
                            day.day()
                        )
                    },
                ),
        )
    }

    fn all_day_column(&self, day: NaiveDate, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let events = self
            .events_for_day(day)
            .into_iter()
            .filter(|event| event.all_day)
            .collect::<Vec<_>>();
        let visible_count = if events.len() > 3 { 2 } else { 3 };
        let mut selected_tint = t.color("brandBright");
        selected_tint.a = 0.035;
        div()
            .flex_grow(1.)
            .flex_basis(px(0.))
            .min_w(px(
                if matches!(self.view, CalendarViewKind::Day | CalendarViewKind::Days(1)) {
                    280.
                } else {
                    132.
                },
            ))
            .h_full()
            .flex()
            .flex_col()
            .gap(px(2.))
            .p(px(4.))
            .border_t_1()
            .border_l_1()
            .border_color(rgb(t.line))
            .bg(if day == self.selected_date {
                selected_tint
            } else {
                t.color("transparent")
            })
            .children(
                events
                    .iter()
                    .take(visible_count)
                    .map(|event| self.event_chip(event, day, false, 24., cx).h(px(24.))),
            )
            .child(if events.len() > 3 {
                let overflow_day = day;
                keyboard_button(
                    div()
                        .h(px(20.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .bg(t.color("calendarOverflowBackground"))
                        .hover(|style| style.bg(t.color("calendarOverflowHoverBackground")))
                        .text_size(px(9.))
                        .text_color(rgb(t.brand_bright))
                        .cursor_pointer()
                        .id(format!(
                            "calendar-all-day-overflow-{}",
                            day.format("%Y%m%d")
                        ))
                        .on_click(cx.listener(
                            move |this, event: &gpui::ClickEvent, window, cx| {
                                let (x, y) = click_anchor(event);
                                let rail_width = if window.bounds().size.width < px(900.) {
                                    px(56.)
                                } else {
                                    px(66.)
                                };
                                this.open_overflow(overflow_day, x - rail_width, y - px(45.), cx);
                            },
                        )),
                    t,
                )
                .child(format!("+{}", events.len() - 3))
                .into_any_element()
            } else {
                div().into_any_element()
            })
    }

    fn day_column(&self, day: NaiveDate, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let events = self.events_for_day(day);
        let mut timeline = div().relative().w_full().h(px(24. * 96.)).flex().flex_col();
        // Qt half-hour slots only track hover (hoveredHour); clicking an empty
        // slot does not open the schedule dialog. Selected-day columns get a
        // faint brand tint (CalendarPage.qml:933).
        let column_selected = day == self.selected_date;
        for half_hour in 0..48 {
            timeline = timeline.child(
                div()
                    .relative()
                    .w_full()
                    .h(px(48.))
                    .border_t_1()
                    .border_color(if half_hour % 2 == 0 {
                        t.color("line")
                    } else {
                        let mut line = t.color("line");
                        line.a *= 0.55;
                        line
                    })
                    .when(column_selected, |slot| {
                        let mut tint = t.color("brandBright");
                        tint.a = 0.035;
                        slot.bg(tint)
                    })
                    .cursor_pointer(),
            );
        }

        let mut timed_events = events
            .iter()
            .copied()
            .filter(|event| !event.all_day && event.duration_minutes > 0)
            .map(|event| {
                let start = Self::event_start_minute_on(event, day);
                let end = Self::event_end_minute_on(event, day).max(start.saturating_add(1));
                (event, start, end, 0usize, 1usize)
            })
            .collect::<Vec<_>>();
        timed_events
            .sort_by_key(|(event, start, end, _, _)| (*start, *end, event.event_id.clone()));
        let mut cluster_start = 0;
        while cluster_start < timed_events.len() {
            let mut cluster_end = cluster_start + 1;
            let mut furthest_end = timed_events[cluster_start].2;
            while cluster_end < timed_events.len() && timed_events[cluster_end].1 < furthest_end {
                furthest_end = furthest_end.max(timed_events[cluster_end].2);
                cluster_end += 1;
            }
            let mut lane_ends = Vec::<u32>::new();
            for row in &mut timed_events[cluster_start..cluster_end] {
                let lane = lane_ends
                    .iter()
                    .position(|end| *end <= row.1)
                    .unwrap_or(lane_ends.len());
                if lane == lane_ends.len() {
                    lane_ends.push(row.2);
                } else {
                    lane_ends[lane] = row.2;
                }
                row.3 = lane;
            }
            let lane_count = lane_ends.len().max(1);
            for row in &mut timed_events[cluster_start..cluster_end] {
                row.4 = lane_count;
            }
            cluster_start = cluster_end;
        }
        let timed_event_area = div()
            .absolute()
            .left(px(3.))
            .right(px(3.))
            .top(px(0.))
            .bottom(px(0.));
        let mut timed_event_slots = div().relative().w_full().h_full();
        for (event, start, end, lane, lane_count) in timed_events {
            let start = start.min(24 * 60);
            let end = end.min(24 * 60);
            let event_height = ((end.saturating_sub(start)) as f32 * 1.6 - 4.).max(20.);
            timed_event_slots = timed_event_slots.child(
                self.event_chip(event, day, false, event_height, cx)
                    .absolute()
                    .left(gpui::relative(lane as f32 / lane_count as f32))
                    .right(gpui::relative(
                        (lane_count.saturating_sub(lane + 1)) as f32 / lane_count as f32,
                    ))
                    .w(gpui::auto())
                    .top(px(start as f32 * 1.6 + 2.))
                    .mr(px(3.))
                    .h(px(event_height))
                    .overflow_hidden(),
            );
        }
        timeline = timeline.child(timed_event_area.child(timed_event_slots));
        let current_minute = self
            .current_time
            .get(..5)
            .and_then(parse_minute)
            .unwrap_or(0)
            .min(24 * 60);
        if day == self.today_date && current_minute < 24 * 60 {
            timeline = timeline.child(
                div()
                    .absolute()
                    .top(px(current_minute as f32 * 1.6))
                    .left(px(0.))
                    .right(px(0.))
                    .h(px(2.))
                    .bg(rgb(t.brand_bright))
                    .child(
                        div()
                            .absolute()
                            .left(px(-4.))
                            .top(px(-3.))
                            .size(px(8.))
                            .rounded_full()
                            .bg(rgb(t.brand_bright)),
                    ),
            );
        }

        div()
            .flex_grow(1.)
            .flex_basis(px(0.))
            .min_w(px(
                if matches!(self.view, CalendarViewKind::Day | CalendarViewKind::Days(1)) {
                    280.
                } else {
                    132.
                },
            ))
            .h_full()
            .flex()
            .flex_col()
            .border_l(px(0.5))
            .border_color(rgb(t.line))
            .child(timeline)
    }

    fn time_rail(&self) -> gpui::Div {
        let t = self.theme;
        div()
            .w(px(56.))
            .flex_none()
            .relative()
            .h(px(24. * 96.))
            .children((0..24).map(|hour| {
                div()
                    .absolute()
                    .left(px(0.))
                    .top(px(hour as f32 * 96. - 7.))
                    .w(px(48.))
                    .h(px(16.))
                    .text_right()
                    .text_size(px(12.))
                    .text_color(rgb(t.muted))
                    .child(format!("{hour:02}:00"))
            }))
    }

    fn month_grid(&self, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let month_start = self.displayed_month();
        let grid_start = self.week_start(month_start);
        let weekdays = self.weekday_names();
        let row_count = (self.weekday_index(month_start) as u32
            + days_in_month(month_start.year(), month_start.month()))
        .div_ceil(7);
        // The window bounds include the application chrome, this page's 58 px
        // toolbar and the 28 px weekday header. The previous 180 px estimate
        // also included the now-removed 14 px outer padding on both axes.
        let cell_height =
            (window.bounds().size.height - px(152.)).to_f64() as f32 / row_count.max(1) as f32;
        let cell_height = cell_height.max(0.);
        let month_visible_capacity = |event_count: usize| {
            let threshold = ((cell_height - 30.).max(0.) / 34.).floor() as usize;
            if event_count <= threshold {
                event_count
            } else {
                ((cell_height - 50.).max(0.) / 34.).floor() as usize
            }
        };
        let mut grid = div()
            .w_full()
            .flex_grow(1.)
            .flex_basis(px(0.))
            .min_h(px(0.))
            .flex()
            .flex_col();
        grid = grid.child(
            div()
                .w_full()
                .h(px(28.))
                .flex_none()
                .flex()
                .bg(t.color("calendarChromeBackground"))
                .border_b(px(0.5))
                .border_color(rgb(t.line))
                .children(weekdays.iter().map(|day| {
                    div()
                        .flex_grow(1.)
                        .flex_basis(px(0.))
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .border_l(px(0.5))
                        .border_color(rgb(t.line))
                        .text_center()
                        .text_size(px(10.))
                        .text_color(rgb(t.muted))
                        .child(*day)
                })),
        );
        for row in 0..row_count {
            let dates: Vec<NaiveDate> = (0..7)
                .map(|col| grid_start + Duration::days((row * 7 + col) as i64))
                .collect();
            grid = grid.child(
                div()
                    .w_full()
                    .flex()
                    .flex_grow(1.)
                    .flex_basis(px(0.))
                    .min_h(px(0.))
                    .children(dates.into_iter().map(|day| {
                        let same_month =
                            day.month() == month_start.month() && day.year() == month_start.year();
                        let is_selected = day == self.selected_date;
                        let events = self.events_for_day(day);
                        let visible_count = month_visible_capacity(events.len());
                        div()
                            .flex_grow(1.)
                            .flex_basis(px(0.))
                            .min_h(px(0.))
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .px(px(4.))
                            .pb(px(4.))
                            .border_t(px(0.5))
                            .border_l(px(0.5))
                            .border_color(rgb(t.line))
                            .when(
                                day == grid_start + Duration::days((row * 7 + 6) as i64),
                                |cell| cell.border_r(px(0.5)),
                            )
                            .when(row + 1 == row_count, |cell| cell.border_b(px(0.5)))
                            .overflow_hidden()
                            .bg(if is_selected {
                                t.color("surface2")
                            } else {
                                t.color("surface1")
                            })
                            .cursor_pointer()
                            .id(format!("calendar-month-cell-{}", day.format("%Y%m%d")))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.select_day(day, cx);
                                cx.stop_propagation();
                            }))
                            .child(
                                keyboard_button(
                                    div()
                                        .w_full()
                                        .h(px(23.))
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .px(px(3.))
                                        // Qt month day button: plain 11 px DemiBold number
                                        // (no today badge), muted outside the month.
                                        .rounded(px(4.))
                                        .hover(|style| style.bg(t.color("surface2")))
                                        .cursor_pointer()
                                        .id(format!("calendar-month-day-{}", day.format("%Y%m%d")))
                                        .on_mouse_up(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.select_day(day, cx);
                                            cx.stop_propagation();
                                        })),
                                    t,
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(if same_month { t.text } else { t.muted }))
                                        .child(day.day().to_string()),
                                )
                                .child(
                                    div().text_size(px(9.)).text_color(rgb(t.muted)).child(
                                        short_weekday(self.locale, day).trim_end_matches('.'),
                                    ),
                                ),
                            )
                            .children(events.iter().take(visible_count).map(|event| {
                                self.event_chip(event, day, false, 32., cx).h(px(32.))
                            }))
                            .child(if events.len() > visible_count {
                                let overflow_day = day;
                                keyboard_button(
                                    div()
                                        .w_full()
                                        .h(px(20.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(4.))
                                        .bg(t.color("calendarOverflowBackground"))
                                        .hover(|style| {
                                            style.bg(t.color("calendarOverflowHoverBackground"))
                                        })
                                        .text_size(px(9.))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(t.brand_bright))
                                        .cursor_pointer()
                                        .id(format!(
                                            "calendar-month-overflow-{}",
                                            day.format("%Y%m%d")
                                        ))
                                        .on_click(cx.listener(
                                            move |this, event: &gpui::ClickEvent, window, cx| {
                                                let (x, y) = click_anchor(event);
                                                let rail_width =
                                                    if window.bounds().size.width < px(900.) {
                                                        px(56.)
                                                    } else {
                                                        px(66.)
                                                    };
                                                this.open_overflow(
                                                    overflow_day,
                                                    x - rail_width,
                                                    y - px(45.),
                                                    cx,
                                                )
                                            },
                                        )),
                                    t,
                                )
                                .child(format!("+{}", events.len() - visible_count))
                                .into_any_element()
                            } else {
                                div().into_any_element()
                            })
                    })),
            );
        }
        grid
    }

    fn mini_calendar(&self, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let mini_date = add_months(self.today_date, self.month_offset + self.mini_month_offset)
            .with_day(1)
            .unwrap_or(self.today_date);
        let first = mini_date.with_day(1).unwrap_or(mini_date);
        let start = self.week_start(first);
        let weekdays = self.weekday_names();
        let row_count = (self.weekday_index(first) as u32
            + days_in_month(first.year(), first.month()))
        .div_ceil(7);
        let mut rows =
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .flex()
                        .gap(px(2.))
                        .children(weekdays.iter().map(|day| {
                            div()
                                .flex_grow(1.)
                                .text_center()
                                .text_size(px(9.))
                                .text_color(rgb(t.muted))
                                .child(*day)
                        })),
                );
        for row in 0..row_count {
            let days: Vec<NaiveDate> = (0..7)
                .map(|col| start + Duration::days((row * 7 + col) as i64))
                .collect();
            rows = rows.child(
                div()
                    .flex()
                    .gap(px(2.))
                    .children(days.into_iter().map(|day| {
                        let selected = day == self.selected_date;
                        keyboard_button(
                            div()
                                .flex_grow(1.)
                                .h(px(25.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .id(format!("calendar-mini-day-{}", day.format("%Y%m%d")))
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.select_day(day, cx)),
                                ),
                            t,
                        )
                        .child(
                            div()
                                .size(px(25.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .text_center()
                                .text_size(px(10.))
                                .text_color(rgb(if selected {
                                    t.brand_bright
                                } else if day.month() == mini_date.month()
                                    && day.year() == mini_date.year()
                                {
                                    t.text
                                } else {
                                    t.muted2
                                }))
                                .bg(if selected {
                                    t.color("surface3")
                                } else {
                                    t.color("transparent")
                                })
                                .child(day.day().to_string()),
                        )
                    })),
            );
        }
        rows
    }

    fn upcoming_events(&self) -> Vec<&CalendarEvent> {
        let now_minute = parse_minute(&self.current_time).unwrap_or(0);
        let mut events: Vec<&CalendarEvent> = self
            .events
            .iter()
            .filter(|event| {
                if event.cancelled
                    || event.excluded_dates.contains(&event.event_date)
                    || !self.calendar_event_matches_filters(event)
                {
                    return false;
                }
                let is_future = event.all_day
                    || event.event_date > self.today_date
                    || (event.event_date == self.today_date
                        && (event.all_day
                            || Self::event_start_minute_on(event, self.today_date) > now_minute));
                let is_unfinished = match event.event_end_date {
                    Some(end_date) if event.all_day => end_date > self.today_date,
                    Some(end_date) if end_date > self.today_date => true,
                    Some(end_date) if end_date < self.today_date => false,
                    Some(_) => Self::event_end_minute_on(event, self.today_date) > now_minute,
                    None if event.event_date > self.today_date => true,
                    None if event.event_date < self.today_date => false,
                    None if event.all_day => true,
                    None => Self::event_end_minute_on(event, self.today_date) > now_minute,
                };
                is_future && is_unfinished
            })
            .collect();
        events.sort_by_key(|event| (event.event_date, event.start_time.clone()));
        events.truncate(4);
        events
    }
}

impl Render for CalendarPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope("ui.calendar");
        if self.overflow_day.is_none() && self.overflow_was_visible {
            if let (Some(focus), Some(previous)) =
                (&self.overflow_focus, self.overflow_previous_focus.take())
            {
                if focus.contains_focused(window, cx) {
                    window.focus(&previous, cx);
                }
            }
            self.overflow_was_visible = false;
        }
        if self.new_menu_open {
            let focus = self
                .new_menu_focus
                .get_or_insert_with(|| cx.focus_handle())
                .clone();
            if self.new_menu_needs_focus {
                self.new_menu_previous_focus = window.focused(cx);
                window.focus(&focus, cx);
                self.new_menu_needs_focus = false;
            }
            self.new_menu_was_visible = true;
        } else if self.new_menu_was_visible {
            if let (Some(focus), Some(previous)) =
                (&self.new_menu_focus, self.new_menu_previous_focus.take())
            {
                if focus.contains_focused(window, cx) {
                    window.focus(&previous, cx);
                }
            }
            self.new_menu_was_visible = false;
        }
        self.ensure_clock_timer(cx);
        let t = self.theme;
        let bottom_right_corner =
            crate::ui::windowing::client_window_corner_mask(window).bottom_right;
        let corner_radius = px(crate::ui::windowing::CLIENT_WINDOW_CORNER_RADIUS_POINTS);
        let current = self.display_date;
        let mini_month = add_months(self.today_date, self.month_offset + self.mini_month_offset)
            .with_day(1)
            .unwrap_or(self.today_date);
        let selected = self.selected_date;
        let view = self.view;
        let show_calendar_skeleton = self.loading && !self.has_visible_period_events();
        if !self.timeline_initialized
            && matches!(
                view,
                CalendarViewKind::Week
                    | CalendarViewKind::WorkWeek
                    | CalendarViewKind::Day
                    | CalendarViewKind::Days(_)
            )
        {
            let current_minute = parse_minute(&self.current_time).unwrap_or(0).min(24 * 60);
            #[cfg(target_os = "linux")]
            let initial_minute =
                if matches!(view, CalendarViewKind::Week | CalendarViewKind::WorkWeek) {
                    // A week view shares one scroll position across every day. Anchoring it to
                    // the current hour hides morning events on the remaining days of the week.
                    8 * 60
                } else {
                    current_minute
                };
            #[cfg(not(target_os = "linux"))]
            let initial_minute = current_minute;
            let initial_scroll = (initial_minute as f32 * 1.6 - 96.).max(0.);
            self.timeline_scroll_handle
                .set_offset(point(px(0.), px(-initial_scroll)));
            self.timeline_initialized = true;
        }
        div()
            .relative()
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .bg(t.color("calendarCanvasBackground"))
            .when(bottom_right_corner, |root| root.rounded_br(corner_radius))
            .text_color(rgb(t.text))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key.as_str() == "escape"
                    && (this.month_picker_open
                        || this.view_menu_open
                        || this.filter_menu_open
                        || this.more_menu_open
                        || this.new_menu_open)
                {
                    this.close_toolbar_popovers();
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.month_picker_open
                        || this.view_menu_open
                        || this.filter_menu_open
                        || this.more_menu_open
                        || this.new_menu_open
                    {
                        this.close_toolbar_popovers();
                        cx.notify();
                    }
                }),
            )
            .child(self.calendar_toolbar(window, cx))
            .child(
                div()
                    .w_full()
                    .flex_grow(1.)
                    .flex_basis(px(0.))
                    .min_h(px(0.))
                    .flex()
                    .relative()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex_grow(1.)
                            .h_full()
                            .relative()
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .child(match view {
                                CalendarViewKind::Month => {
                                    self.month_grid(window, cx).into_any_element()
                                }
                                CalendarViewKind::Week
                                | CalendarViewKind::WorkWeek
                                | CalendarViewKind::Days(_)
                                | CalendarViewKind::Agenda => {
                                    let count = match view {
                                        CalendarViewKind::WorkWeek => self.work_week_days.len(),
                                        CalendarViewKind::Days(count) => {
                                            usize::from(count.clamp(1, 7))
                                        }
                                        _ => 7,
                                    };
                                    let days = match view {
                                        CalendarViewKind::WorkWeek => {
                                            self.work_week_dates(current)
                                        }
                                        CalendarViewKind::Days(_) => (0..count)
                                            .map(|offset| {
                                                current + Duration::days(offset as i64)
                                            })
                                            .collect(),
                                        _ => {
                                            let start = self.week_start(current);
                                            (0..count)
                                                .map(|offset| {
                                                    start + Duration::days(offset as i64)
                                                })
                                                .collect()
                                        }
                                    };
                                    let header_days = days.clone();
                                    let all_day_days = days.clone();
                                    let minimum_width = 56.
                                        + count as f32
                                            * if matches!(view, CalendarViewKind::Day | CalendarViewKind::Days(1)) { 280. } else { 132. };
                                    let all_day_height = self.all_day_row_height();
                                    div()
                                        .w_full()
                                        .h_full()
                                        .id("calendar-timeline")
                                        .overflow_x_scroll()
                                        .overflow_y_hidden()
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w(px(minimum_width))
                                                .h_full()
                                                .flex()
                                                .flex_col()
                                                .border_1()
                                                .border_color(rgb(t.line))
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .h(px(58.))
                                                        .flex_none()
                                                        .flex()
                                                        .child(
                                                            div()
                                                                .w(px(56.))
                                                                .flex_none()
                                                                .h_full()
                                                                .border_b_1()
                                                                .border_color(rgb(t.line)),
                                                        )
                                                        .children(header_days.into_iter().map(
                                                            |day| self.day_header(day, cx),
                                                        )),
                                                )
                                                .when(all_day_height > px(0.), |content| {
                                                    content.child(
                                                        div()
                                                            .w_full()
                                                            .h(all_day_height)
                                                            .flex_none()
                                                            .flex()
                                                            .child(
                                                                div()
                                                                    .w(px(56.))
                                                                    .flex_none()
                                                                    .h_full()
                                                                    .px(px(4.))
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_center()
                                                                    .text_center()
                                                                    .text_size(px(10.))
                                                                    .text_color(rgb(t.muted))
                                                                    .child(tr(
                                                                        self.locale,
                                                                        "calendar-screen.allDayRow",
                                                                        "Dia todo",
                                                                    )),
                                                            )
                                                            .children(all_day_days.into_iter().map(
                                                                |day| self.all_day_column(day, cx),
                                                            )),
                                                    )
                                                })
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .flex_grow(1.)
                                                        .min_h(px(0.))
                                                        .id("calendar-week-scroll")
                                        .overflow_y_scroll()
                                        .track_scroll(&self.timeline_scroll_handle)
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .h(px(24. * 96.))
                                                                .flex()
                                                                .border_t_1()
                                        .border_color(rgb(t.line))
                                        .child(self.time_rail())
                                                                .children(days.into_iter().map(
                                                                    |day| self.day_column(day, cx),
                                                                )),
                                                        ),
                                                ),
                                        )
                                        .into_any_element()
                                }
                                CalendarViewKind::Day => {
                                    let minimum_width = 56. + 280.;
                                    let all_day_height = self.all_day_row_height();
                                    div()
                                    .w_full()
                                    .h_full()
                                    .id("calendar-day-timeline")
                                    .overflow_x_scroll()
                                        .overflow_y_hidden()
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w(px(minimum_width))
                                                .h_full()
                                                .flex()
                                                .flex_col()
                                                .border_1()
                                                .border_color(rgb(t.line))
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .h(px(58.))
                                                        .flex_none()
                                                        .flex()
                                                        .child(
                                                            div()
                                                                .w(px(56.))
                                                                .flex_none()
                                                                .h_full()
                                                                .border_b_1()
                                                                .border_color(rgb(t.line)),
                                                        )
                                                        .child(self.day_header(selected, cx)),
                                                )
                                                .when(all_day_height > px(0.), |content| {
                                                    content.child(
                                                        div()
                                                            .w_full()
                                                            .h(all_day_height)
                                                            .flex_none()
                                                            .flex()
                                                            .child(
                                                                div()
                                                                    .w(px(56.))
                                                                    .flex_none()
                                                                    .h_full()
                                                                    .px(px(4.))
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_center()
                                                                    .text_center()
                                                                    .text_size(px(10.))
                                                                    .text_color(rgb(t.muted))
                                                                    .child(tr(
                                                                        self.locale,
                                                                        "calendar-screen.allDayRow",
                                                                        "Dia todo",
                                                                    )),
                                                            )
                                                            .child(self.all_day_column(selected, cx)),
                                                    )
                                                })
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .flex_grow(1.)
                                                        .min_h(px(0.))
                                                        .id("calendar-day-scroll")
                                    .overflow_y_scroll()
                                    .track_scroll(&self.timeline_scroll_handle)
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .h(px(24. * 96.))
                                                                .flex()
                                                                .border_t_1()
                                    .border_color(rgb(t.line))
                                    .child(self.time_rail())
                                                                .child(self.day_column(selected, cx)),
                                                        ),
                                                ),
                                        )
                                        .into_any_element()
                                }
                            }),
                    )
                    .when(self.sidebar_visible, |layout| layout.child(
                        div()
                            .w(px(260.))
                            .h_full()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .p(px(13.))
                            .border_l_1()
                            .border_color(rgb(t.line))
                            .bg(t.color("calendarChromeBackground"))
                            .when(bottom_right_corner, |sidebar| {
                                sidebar.rounded_br(corner_radius)
                            })
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex_grow(1.)
                                            .text_size(px(13.))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .child(format!(
                                                "{} de {}",
                                                self.month_name(mini_month.month()),
                                                mini_month.year()
                                            )),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(0.))
                                            .child(
                                                keyboard_button(
                                                    div()
                                                        .size(px(28.))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .hover(|style| {
                                                            style.bg(t.color("surface3"))
                                                        })
                                                        .cursor_pointer()
                                                        .id("calendar-mini-previous-month")
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.mini_month_offset -= 1;
                                                            cx.notify();
                                                        }))
                                                        .child(fluent_icon(
                                                            "ChevronLeftRegular",
                                                            if t.variant == crate::ui::theme::ThemeVariant::HighContrast { "brand" } else if t.is_dark { "muted" } else { "light" },
                                                            16.,
                                                        )),
                                                    t,
                                                ),
                                            )
                                            .child(
                                                keyboard_button(
                                                    div()
                                                        .size(px(28.))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .hover(|style| {
                                                            style.bg(t.color("surface3"))
                                                        })
                                                        .cursor_pointer()
                                                        .id("calendar-mini-next-month")
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.mini_month_offset += 1;
                                                            cx.notify();
                                                        }))
                                                        .child(fluent_icon(
                                                            "ChevronRightRegular",
                                                            if t.variant == crate::ui::theme::ThemeVariant::HighContrast { "brand" } else if t.is_dark { "muted" } else { "light" },
                                                            16.,
                                                        )),
                                                    t,
                                                ),
                                            ),
                                    ),
                            )
                            .child(self.mini_calendar(cx))
                            .child(div().h(px(1.)).w_full().bg(rgb(t.line)))
                            .child(div().w_full().h(px(12.)).child(
                                crate::ui::chat::sidebar_label::label_with_weight(
                                        tr(self.locale, "calendar-screen.dayAgenda", "AGENDA DO DIA")
                                        .to_uppercase()
                                        .into(),
                                    t.muted,
                                    10.,
                                    1.,
                                    gpui::FontWeight::BOLD,
                                    ),
                            ))
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(localized_calendar_long_date(selected, self.locale)),
                            )
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgb(t.brand_bright))
                                    .child(format!(
                                        "{} {}",
                                        self.events_for_day(selected).len(),
                                        tr(self.locale, "calendar-screen.events", "eventos")
                                    )),
                            )
                            .child(if self.events_for_day(selected).is_empty() {
                                div()
                                    .h(px(96.))
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(rgb(t.line))
                                    .bg(rgb(t.surface2))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .items_center()
                                            .gap_1()
                                            .text_center()
                                            .child(
                                                div()
                                                    .text_size(px(20.))
                                                    .text_color(rgb(t.muted))
                                                    .child("▦"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .child(tr(
                                                        self.locale,
                                                        "calendar-screen.emptyDay",
                                                        "Nenhum evento neste dia",
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .max_w(px(210.))
                                                    .text_size(px(9.))
                                                    .text_color(rgb(t.muted))
                                                    .child(tr(
                                                        self.locale,
                                                        "calendar-screen.emptyDayHelp",
                                                        "Os eventos do seu calendário aparecerão aqui.",
                                                    )),
                                            ),
                                    )
                                    .into_any_element()
                            } else {
                                div()
                                    .max_h(px(360.))
                                    .id("calendar-sidebar-day-events")
                                    .overflow_y_scroll()
                                    .flex()
                                    .flex_col()
                                    .gap(px(8.))
                                    .children(
                                        self.events_for_day(selected)
                                            .iter()
                                            .enumerate()
                                            .map(|(index, event)| {
                                                self.sidebar_agenda_card(event, selected, index, cx)
                                            }),
                                    )
                                    .into_any_element()
                            })
                            .child(div().h(px(1.)).w_full().flex_none().bg(rgb(t.line)))
                            .child(div().w_full().h(px(12.)).child(
                                crate::ui::chat::sidebar_label::label_with_weight(
                                        tr(self.locale, "calendar-screen.upcoming", "PRÓXIMOS EVENTOS")
                                        .to_uppercase()
                                        .into(),
                                    t.muted,
                                    10.,
                                    1.,
                                    gpui::FontWeight::BOLD,
                                    ),
                            ))
                            .child(
                                div()
                                    .flex_grow(1.)
                                    .id("calendar-sidebar-upcoming")
                                    .overflow_y_scroll()
                                    .flex()
                                    .flex_col()
                                    .gap(px(5.))
                                    .children(
                                        self.upcoming_events()
                                            .iter()
                                            .enumerate()
                                            .map(|(index, event)| {
                                                self.sidebar_upcoming_row(event, index, cx)
                                            }),
                                    ),
                            ),
                    ))
                    .when(show_calendar_skeleton, |content| {
                        content.child(calendar_loading_skeleton(
                            t,
                            view,
                            bottom_right_corner,
                            self.work_week_days.len(),
                        ))
                    }),
            )
            // Qt parents the overflow Popup to the page root, so it can cover
            // the toolbar and sidebar instead of being clipped to the grid.
            .when_some(self.overflow_day, |this, day| {
                this.child(self.overflow_overlay(day, window, cx))
            })
            .when(self.new_menu_open, |this| {
                this.child(self.new_menu_overlay(window, cx))
            })
            .when(self.month_picker_open, |this| {
                this.child(self.month_picker_overlay(window, cx))
            })
            .when(self.view_menu_open, |this| {
                this.child(self.view_menu_overlay(window, cx))
            })
            .when(self.filter_menu_open, |this| {
                this.child(self.filter_menu_overlay(window, cx))
            })
            .when(self.more_menu_open, |this| {
                this.child(self.more_menu_overlay(window, cx))
            })
    }
}

impl CalendarPage {
    fn sidebar_selected(&self, event_id: &str, title: &str, date: NaiveDate) -> bool {
        self.selected_event
            .as_ref()
            .is_some_and(|(selected_id, selected_title, selected_date)| {
                if selected_id.is_empty() {
                    selected_title == title && *selected_date == date
                } else {
                    selected_id == event_id
                }
            })
    }

    /// Qt "AGENDA DO DIA" delegate (CalendarPage.qml:1181-1224): 82 px card with
    /// localized bold title, "hour – end · Série" and the location line.
    fn sidebar_agenda_card(
        &self,
        event: &CalendarEvent,
        date: NaiveDate,
        index: usize,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let t = self.theme;
        let fill = self.overflow_fill(event);
        let tint = self.overflow_tint(event);
        let patterned = calendar_event_patterned(event);
        let id = event.event_id.clone();
        let title = event.title.clone();
        let context_id = id.clone();
        let context_title = title.clone();
        let selected = self.sidebar_selected(&id, &title, date);
        let is_live = self.is_event_live(event);
        let live_join_id = id.clone();
        let live_join_url = event.join_url.clone();
        let series_suffix = if event.repeat_rule != "none" {
            format!(" · {}", tr(self.locale, "calendar-screen.series", "Série"))
        } else {
            String::new()
        };
        let time = format!(
            "{} – {}{series_suffix}",
            event.start_time,
            event_end_time(&event.start_time, event.duration_minutes),
        );
        div()
            .w_full()
            .h(px(82.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(9.))
            .p(px(10.))
            .rounded(px(8.))
            .bg(rgb(fill))
            .hover(|style| style.bg(rgb(lighten_rgb(fill, 1.1))))
            .border_1()
            .border_color(rgb(if selected { t.brand_bright } else { t.line }))
            .when(selected, |card| card.border_2())
            .cursor_pointer()
            .tab_index(0)
            .focus_visible(|style| style.border_2().border_color(rgb(t.brand_bright)))
            .id(format!(
                "calendar-sidebar-agenda-{}-{index}-{id}",
                date.format("%Y%m%d")
            ))
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                let (anchor_x, anchor_y) = click_anchor(event);
                this.selected_event = Some((id.clone(), title.clone(), date));
                this.emit(
                    CalendarIntent::OpenEvent {
                        event_id: id.clone(),
                        title: title.clone(),
                        date,
                        anchor_x,
                        anchor_y,
                        sidebar_anchor: true,
                        prefer_left: false,
                    },
                    cx,
                );
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    this.selected_event = Some((context_id.clone(), context_title.clone(), date));
                    this.emit(
                        CalendarIntent::OpenContextMenu {
                            event_id: context_id.clone(),
                            title: context_title.clone(),
                            date,
                            anchor_x: event.position.x,
                            anchor_y: event.position.y,
                            sidebar_anchor: true,
                        },
                        cx,
                    );
                    cx.stop_propagation();
                }),
            )
            .child(calendar_event_stripe(t, tint, 60., patterned))
            .child(
                div()
                    .flex_grow(1.)
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_size(px(12.))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(t.text))
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(localize_calendar_event_title(
                                        &event.title,
                                        self.locale,
                                    )),
                            )
                            .when(is_live, |row| {
                                row.child(
                                    div()
                                        .flex_none()
                                        .px(px(5.))
                                        .py(px(1.))
                                        .rounded(px(4.))
                                        .bg(rgb(t.color_rgb("meetingStatusSuccess")))
                                        .text_size(px(9.))
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(rgb(t.color_rgb("textOnAccent")))
                                        .child(tr(self.locale, "calendar-screen.live", "AO VIVO")),
                                )
                            })
                            .when(is_live && !live_join_url.is_empty(), |row| {
                                let join_id = live_join_id.clone();
                                let join_url = live_join_url.clone();
                                row.child(
                                    div()
                                        .id(format!("calendar-sidebar-live-join-{join_id}"))
                                        .flex_none()
                                        .px(px(7.))
                                        .py(px(2.))
                                        .rounded(px(4.))
                                        .bg(rgb(t.brand))
                                        .text_size(px(10.))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(t.color_rgb("textOnAccent")))
                                        .cursor_pointer()
                                        .on_mouse_up(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                this.emit(
                                                    CalendarIntent::JoinEvent {
                                                        event_id: join_id.clone(),
                                                        join_url: join_url.clone(),
                                                    },
                                                    cx,
                                                );
                                                cx.stop_propagation();
                                            }),
                                        )
                                        .child(tr(
                                            self.locale,
                                            "calendar.eventPopover.join",
                                            "Ingressar",
                                        )),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(rgb(t.muted))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(time),
                    )
                    .when(!event.location.is_empty(), |column| {
                        column.child(
                            div()
                                .text_size(px(10.))
                                .text_color(rgb(t.muted))
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(event.location.clone()),
                        )
                    }),
            )
    }

    /// Qt "PRÓXIMOS EVENTOS" delegate (CalendarPage.qml:1230-1272): clicking selects
    /// the event day (dayRequested) and opens the event popover.
    fn sidebar_upcoming_row(
        &self,
        event: &CalendarEvent,
        index: usize,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let t = self.theme;
        let fill = self.overflow_fill(event);
        let tint = self.overflow_tint(event);
        let patterned = calendar_event_patterned(event);
        let id = event.event_id.clone();
        let title = event.title.clone();
        let date = event.event_date;
        let context_id = id.clone();
        let context_title = title.clone();
        let selected = self.sidebar_selected(&id, &title, date);
        let hour = if event.all_day {
            tr(self.locale, "calendar-screen.allDay", "Dia todo").to_string()
        } else {
            event.start_time.clone()
        };
        let background = if event.cancelled {
            let mut color = gpui::rgb(fill);
            color.a = 0.6;
            color
        } else {
            gpui::rgb(fill)
        };
        let hover_background = {
            let mut color = gpui::rgb(lighten_rgb(fill, 1.1));
            if event.cancelled {
                color.a = 0.6;
            }
            color
        };
        div()
            .w_full()
            .h(px(32.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .rounded(px(6.))
            .bg(background)
            .hover(move |style| style.bg(hover_background))
            .border_1()
            .border_color(rgb(if selected { t.brand_bright } else { t.line }))
            .when(selected, |row| row.border_2())
            .cursor_pointer()
            .tab_index(0)
            .focus_visible(|style| style.border_2().border_color(rgb(t.brand_bright)))
            .id(format!("calendar-sidebar-upcoming-{index}-{id}"))
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                let (anchor_x, anchor_y) = click_anchor(event);
                this.begin_overflow_close(cx);
                this.selected_date = date;
                this.display_date = date;
                this.selected_day_explicit = true;
                this.selected_event = Some((id.clone(), title.clone(), date));
                this.emit(CalendarIntent::SelectDay(date), cx);
                this.emit(
                    CalendarIntent::OpenEvent {
                        event_id: id.clone(),
                        title: title.clone(),
                        date,
                        anchor_x,
                        anchor_y,
                        sidebar_anchor: true,
                        prefer_left: false,
                    },
                    cx,
                );
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    this.selected_event = Some((context_id.clone(), context_title.clone(), date));
                    this.emit(
                        CalendarIntent::OpenContextMenu {
                            event_id: context_id.clone(),
                            title: context_title.clone(),
                            date,
                            anchor_x: event.position.x,
                            anchor_y: event.position.y,
                            sidebar_anchor: true,
                        },
                        cx,
                    );
                    cx.stop_propagation();
                }),
            )
            .child(calendar_event_stripe(t, tint, 16., patterned))
            .child(
                div().flex_grow(1.).overflow_hidden().child(
                    calendar_event_title_view(
                        localize_calendar_event_title(&event.title, self.locale),
                        t,
                        12.,
                        event.cancelled,
                    )
                    .whitespace_nowrap()
                    .text_ellipsis(),
                ),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(10.))
                    .text_color(rgb(t.muted))
                    .child(hour),
            )
    }
}

fn capitalize_first(value: &str) -> String {
    let mut characters = value.chars();
    characters
        .next()
        .map(|first| {
            format!(
                "{}{}",
                first.to_uppercase().collect::<String>(),
                characters.as_str()
            )
        })
        .unwrap_or_default()
}

fn localized_calendar_long_date(date: NaiveDate, locale: Locale) -> String {
    let weekday = calendar_weekday(
        locale,
        date.weekday().num_days_from_sunday() as usize,
        false,
    );
    let day = date.day().to_string();
    let month = calendar_month(locale, date.month(), false);
    tr_args(
        locale,
        "calendar.date.longFormat",
        "{weekday}, {month} {day}",
        [
            ("weekday", weekday),
            ("day", day.as_str()),
            ("month", month),
        ],
    )
    .to_string()
}

/// Qt `Qt.locale(...).toString(date, "ddd")` (CLDR abbreviated day names).
fn short_weekday(locale: Locale, date: NaiveDate) -> &'static str {
    calendar_weekday(locale, date.weekday().num_days_from_sunday() as usize, true)
}

/// Qt `Qt.locale(...).toString(date, "dddd")`.
fn long_weekday(locale: Locale, date: NaiveDate) -> &'static str {
    calendar_weekday(
        locale,
        date.weekday().num_days_from_sunday() as usize,
        false,
    )
}

/// Qt `Qt.locale(...).toString(date, "MMM")` (CLDR abbreviated month names).
fn short_month(locale: Locale, month: u32) -> &'static str {
    calendar_month(locale, month, true)
}

fn escape_calendar_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

pub(super) fn localize_calendar_event_title(title: &str, locale: Locale) -> String {
    let fallback = tr(locale, "calls.meetingUntitled", "Reunião sem título").to_string();
    if crate::domain::calendar::calendar_event_title_needs_fallback(title) {
        fallback
    } else {
        title.to_owned()
    }
}

fn calendar_event_patterned(event: &CalendarEvent) -> bool {
    matches!(event.show_as.as_str(), "tentative" | "outOfOffice")
}

fn calendar_event_stripe(theme: Theme, tint: u32, height: f32, patterned: bool) -> gpui::Div {
    let height = height.max(0.);
    div()
        .relative()
        .w(px(4.))
        .h(px(height))
        .rounded_sm()
        .when(patterned, |element| {
            element.overflow_hidden().child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| {
                        let mut stripes = PathBuilder::stroke(px(2.));
                        let mut top = 0.;
                        while top < height {
                            stripes.move_to(point(
                                bounds.origin.x,
                                bounds.origin.y + px((top + 7.).min(height)),
                            ));
                            stripes.line_to(point(
                                bounds.origin.x + px(4.),
                                bounds.origin.y + px(top),
                            ));
                            top += 8.;
                        }
                        if let Ok(path) = stripes.build() {
                            window.paint_path(path, rgb(tint));
                        }
                    },
                )
                .size_full(),
            )
        })
        .when(!patterned, |element| element.bg(rgb(tint)))
        .when(
            theme.variant == crate::ui::theme::ThemeVariant::HighContrast,
            |element| element.border_1().border_color(rgb(tint)),
        )
}

fn calendar_event_title_view(
    title: String,
    theme: Theme,
    font_size: f32,
    cancelled: bool,
) -> gpui::Div {
    div()
        .w_full()
        .overflow_hidden()
        .text_size(px(font_size))
        .text_color(rgb(theme.text))
        .child(title)
        .when(cancelled, |element| element.line_through())
}

fn add_months(date: NaiveDate, count: i32) -> NaiveDate {
    let absolute = date.year() * 12 + date.month0() as i32 + count;
    let year = absolute.div_euclid(12);
    let month = absolute.rem_euclid(12) as u32 + 1;
    NaiveDate::from_ymd_opt(year, month, date.day().min(days_in_month(year, month))).unwrap_or(date)
}

fn month_offset_between(base: NaiveDate, target: NaiveDate) -> i32 {
    (target.year() * 12 + target.month0() as i32) - (base.year() * 12 + base.month0() as i32)
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => 31,
    }
}

fn parse_minute(value: &str) -> Option<u32> {
    let (hour, minute) = value.get(..5)?.split_once(':')?;
    let hour = hour.parse::<u32>().ok()?;
    let minute = minute.parse::<u32>().ok()?;
    (hour < 24 && minute < 60).then_some(hour * 60 + minute)
}

/// Qt eventEndTime(): start "HH:mm" plus durationMinutes, wrapped to a 24 h clock.
fn event_end_time(start: &str, duration_minutes: i32) -> String {
    let start = parse_minute(start).unwrap_or(0) as i64;
    let end = (start + i64::from(duration_minutes)).rem_euclid(24 * 60);
    format!("{:02}:{:02}", end / 60, end % 60)
}

fn calendar_minute_label(minutes: u32) -> String {
    let value = minutes.min(24 * 60);
    format!("{:02}:{:02}", value / 60, value % 60)
}

fn lighten_rgb(color: u32, factor: f32) -> u32 {
    let lighten = |shift: u32| {
        (((color >> shift) & 0xff) as f32 * factor)
            .round()
            .min(255.) as u32
    };
    (lighten(16) << 16) | (lighten(8) << 8) | lighten(0)
}

fn keyboard_button<E: gpui::InteractiveElement + gpui::Styled>(element: E, theme: Theme) -> E {
    element
        .cursor_pointer()
        .tab_index(0)
        .focus_visible(|style| style.border_2().border_color(rgb(theme.brand_bright)))
}

fn click_anchor(event: &gpui::ClickEvent) -> (gpui::Pixels, gpui::Pixels) {
    match event {
        gpui::ClickEvent::Mouse(click) => (click.up.position.x, click.up.position.y),
        gpui::ClickEvent::Keyboard(click) => (click.bounds.origin.x, click.bounds.origin.y),
        gpui::ClickEvent::Touch(click) => (click.position.x, click.position.y),
    }
}
