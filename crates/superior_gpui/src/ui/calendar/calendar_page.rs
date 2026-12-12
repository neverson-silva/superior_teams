use std::rc::Rc;

use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, tr},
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
    Agenda,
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
            color: 0x7772b4,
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
        self.begin_overflow_close(cx);
        self.display_date = match self.view {
            CalendarViewKind::Month => add_months(self.selected_date, direction),
            CalendarViewKind::Agenda => self.display_date + Duration::days(7 * direction as i64),
            CalendarViewKind::Week => self.display_date + Duration::days(7 * direction as i64),
            CalendarViewKind::WorkWeek => self.display_date + Duration::days(7 * direction as i64),
            CalendarViewKind::Day => self.display_date + Duration::days(direction as i64),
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
        match self.locale {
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

    fn weekday_names(&self) -> [&'static str; 7] {
        match self.locale {
            Locale::Es => ["LUN", "MAR", "MIÉ", "JUE", "VIE", "SÁB", "DOM"],
            Locale::EnUs => ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"],
            Locale::Fr => ["LUN.", "MAR.", "MER.", "JEU.", "VEN.", "SAM.", "DIM."],
            _ => ["DOM.", "SEG.", "TER.", "QUA.", "QUI.", "SEX.", "SÁB."],
        }
    }

    fn month_name(&self, month: u32) -> &'static str {
        let values = match self.locale {
            Locale::Es => [
                "enero",
                "febrero",
                "marzo",
                "abril",
                "mayo",
                "junio",
                "julio",
                "agosto",
                "septiembre",
                "octubre",
                "noviembre",
                "diciembre",
            ],
            Locale::EnUs => [
                "January",
                "February",
                "March",
                "April",
                "May",
                "June",
                "July",
                "August",
                "September",
                "October",
                "November",
                "December",
            ],
            Locale::Fr => [
                "janvier",
                "février",
                "mars",
                "avril",
                "mai",
                "juin",
                "juillet",
                "août",
                "septembre",
                "octobre",
                "novembre",
                "décembre",
            ],
            _ => [
                "janeiro",
                "fevereiro",
                "março",
                "abril",
                "maio",
                "junho",
                "julho",
                "agosto",
                "setembro",
                "outubro",
                "novembro",
                "dezembro",
            ],
        };
        values[(month.saturating_sub(1) as usize).min(11)]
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

    fn displayed_month(&self) -> NaiveDate {
        add_months(self.today_date, self.month_offset)
            .with_day(1)
            .unwrap_or(self.today_date)
    }

    fn events_for_day(&self, day: NaiveDate) -> Vec<&CalendarEvent> {
        let mut events: Vec<&CalendarEvent> = self
            .events
            .iter()
            .filter(|event| Self::event_occurs_on(event, day))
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
        let page = cx.entity().downgrade();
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
        let fill = self.overflow_fill(event);
        let tint = self.overflow_tint(event);
        let patterned = calendar_event_patterned(event);
        let card_fill = fill;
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
                .h(px(56.))
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(12.))
                .rounded(px(6.))
                .bg(rgb(card_fill))
                .border_1()
                .border_color(gpui::rgba(0x00000000))
                .hover(|style| {
                    style
                        .bg(rgb(lighten_rgb(card_fill, 1.08)))
                        .border_color(rgb(theme.line))
                })
                .opacity(if event.cancelled { 0.6 } else { 1. })
                .cursor_pointer()
                .id(format!(
                    "calendar-overflow-event-{}-{index}-{event_id}",
                    day.format("%Y%m%d")
                ))
                .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                    let (anchor_x, anchor_y) = click_anchor(event);
                    this.begin_overflow_close(cx);
                    this.selected_date = day;
                    this.selected_event = Some((event_id.clone(), intent_title.clone(), day));
                    this.emit(
                        CalendarIntent::OpenEvent {
                            event_id: event_id.clone(),
                            title: intent_title.clone(),
                            date: day,
                            anchor_x,
                            anchor_y,
                            sidebar_anchor: false,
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
        div()
            .relative()
            .w(width)
            .h(height)
            .flex()
            .flex_col()
            .rounded(px(12.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.color_rgb("calendarPopoverBackground")))
            .shadow(vec![gpui::BoxShadow {
                inset: false,
                color: gpui::rgba(0x00000059).into(),
                offset: point(px(0.), px(12.)),
                blur_radius: px(32.),
                spread_radius: px(-8.),
            }])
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
            .child(
                div()
                    .id("calendar-overflow-events")
                    .w_full()
                    .flex_grow(1.)
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .p(px(4.))
                    .overflow_y_scroll()
                    .children(
                        events
                            .into_iter()
                            .enumerate()
                            .map(|(index, event)| self.overflow_event_row(event, day, index, cx)),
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
        let item = |id: &'static str, icon: &'static str, label: &'static str| {
            div()
                .id(id)
                .w_full()
                .h(px(40.))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(12.))
                .rounded(px(5.))
                .text_size(px(14.))
                .text_color(rgb(t.text))
                .hover(|style| style.bg(t.color("surface3")))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.new_menu_open = false;
                    this.emit(CalendarIntent::OpenSchedule, cx);
                }))
                .child(fluent_icon(icon, "muted", 20.))
                .child(tr(locale, label, label))
        };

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
                    .shadow(vec![gpui::BoxShadow {
                        inset: false,
                        color: gpui::rgba(0x00000059).into(),
                        offset: point(px(0.), px(10.)),
                        blur_radius: px(28.),
                        spread_radius: px(-6.),
                    }])
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(item(
                        "calendar-new-event",
                        "CalendarMonthRegular",
                        "calendar-create.event",
                    ))
                    .child(item(
                        "calendar-new-channel-meeting",
                        "TextBulletListRegular",
                        "calendar-create.channelMeeting",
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
                    .child(item(
                        "calendar-new-webinar",
                        "DesktopToolboxRegular",
                        "calendar-create.webinar",
                    ))
                    .child(item(
                        "calendar-new-general-meeting",
                        "Speaker2Regular",
                        "calendar-create.generalMeeting",
                    ))
                    .child(item(
                        "calendar-new-virtual-appointment",
                        "CalendarClockRegular",
                        "calendar-create.virtualAppointment",
                    ))
                    .child(item(
                        "calendar-new-live-event",
                        "ShareScreenStartRegular",
                        "calendar-create.liveEvent",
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
        let popup_width = px(480.).min((viewport_width - px(16.)).max(px(1.)));
        let desired_height =
            px(56. + events.len() as f32 * 56. + events.len().saturating_sub(1) as f32 * 2.);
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
                    .bg(gpui::rgba(0x00000001))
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
            format!("{event_time} · Série")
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
                                        .bg(rgb(0x13a10e))
                                        .text_size(px(9.))
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(rgb(0xffffff))
                                        .child("AO VIVO"),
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
                                        .text_color(rgb(0xffffff))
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
                                        .child("Ingressar"),
                                )
                            })
                    } else {
                        div()
                    })
            })
    }

    fn all_day_row_height(&self) -> Pixels {
        let date_count = match self.view {
            CalendarViewKind::Day => 1,
            CalendarViewKind::WorkWeek => 5,
            _ => 7,
        };
        let start = if self.view == CalendarViewKind::Day {
            self.selected_date
        } else {
            self.week_start(self.display_date)
        };
        let max_count = (0..date_count)
            .map(|offset| {
                let date = start + Duration::days(offset as i64);
                self.events_for_day(date)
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
                .min_w(px(if self.view == CalendarViewKind::Day {
                    280.
                } else {
                    132.
                }))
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
                .child(if self.view == CalendarViewKind::Day {
                    self.day_long_title(day)
                } else {
                    format!(
                        "{} {}",
                        short_weekday(self.locale, day).to_uppercase(),
                        day.day()
                    )
                }),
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
            .min_w(px(if self.view == CalendarViewKind::Day {
                280.
            } else {
                132.
            }))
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
                gpui::rgba(0x00000000)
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
        let mut timed_event_area = div()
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
            .min_w(px(if self.view == CalendarViewKind::Day {
                280.
            } else {
                132.
            }))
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
                                    gpui::rgba(0x00000000)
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
                if event.cancelled || event.excluded_dates.contains(&event.event_date) {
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
        let locale = self.locale;
        let chrome_tone = if t.variant == crate::ui::theme::ThemeVariant::HighContrast {
            "brand"
        } else if t.is_dark {
            "muted"
        } else {
            "light"
        };
        let quick_meeting_hover_tone = if t.variant == crate::ui::theme::ThemeVariant::HighContrast
        {
            "brand"
        } else if t.is_dark {
            "light"
        } else {
            "dark"
        };
        let new_button_icon_tone =
            if t.variant == crate::ui::theme::ThemeVariant::HighContrast && t.is_dark {
                "black"
            } else {
                "white"
            };
        let new_button_divider_width = 1. / window.scale_factor().max(1.);
        let new_button_width = 95. + 24. + new_button_divider_width;
        let title = self.page_title();
        let current = self.display_date;
        let mini_month = add_months(self.today_date, self.month_offset + self.mini_month_offset)
            .with_day(1)
            .unwrap_or(self.today_date);
        let selected = self.selected_date;
        let view = self.view;
        if !self.timeline_initialized
            && matches!(
                view,
                CalendarViewKind::Week | CalendarViewKind::WorkWeek | CalendarViewKind::Day
            )
        {
            let current_minute = parse_minute(&self.current_time).unwrap_or(0).min(24 * 60);
            let initial_scroll = (current_minute as f32 * 1.6 - 96.).max(0.);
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
            .text_color(rgb(t.text))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.new_menu_open {
                        this.new_menu_open = false;
                        cx.notify();
                    }
                }),
            )
            .child(
                div()
                    .w_full()
                    .h(px(58.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px(px(16.))
                    .border_b_1()
                    .border_color(rgb(t.line))
                    .bg(t.color("calendarChromeBackground"))
                    .child(fluent_icon("CalendarMonthRegular", "brand", 21.))
                    .child(
                        div()
                            .text_size(px(17.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(tr(self.locale, "calendar-screen.calendar", "Calendário")),
                    )
                    // Qt: a 133x34 bordered group holding Hoje | ‹ ›.
                    .child(
                        div()
                            .w(px(133.))
                            .h(px(34.))
                            .flex_none()
                            .p(px(2.))
                            .flex()
                            .items_center()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgb(t.line))
                            .bg(t.color("surface1"))
                            .child(
                                keyboard_button(
                                    div()
                                        .id("calendar-today")
                                        .flex_grow(1.)
                                        .h_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(6.))
                                        .text_size(px(11.))
                                        .hover(|style| style.bg(t.color("surface3")))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.begin_overflow_close(cx);
                                            this.display_date = this.today_date;
                                            this.selected_date = this.today_date;
                                            this.selected_day_explicit = false;
                                            this.month_offset = 0;
                                            this.emit(CalendarIntent::Today, cx);
                                        }))
                                        .child(tr(self.locale, "calendar-screen.today", "Hoje")),
                                    t,
                                ),
                            )
                            .child(div().w(px(1.)).h(px(18.)).bg(rgb(t.line)))
                            .child(
                                keyboard_button(
                                    div()
                                        .id("calendar-previous-period")
                                        .w(px(31.))
                                        .h_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(6.))
                                        .hover(|style| style.bg(t.color("surface3")))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.navigate_period(-1, cx)
                                        }))
                                        .child(fluent_icon("ChevronLeftRegular", chrome_tone, 16.)),
                                    t,
                                ),
                            )
                            .child(
                                keyboard_button(
                                    div()
                                        .id("calendar-next-period")
                                        .w(px(31.))
                                        .h_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(6.))
                                        .hover(|style| style.bg(t.color("surface3")))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.navigate_period(1, cx)
                                        }))
                                        .child(fluent_icon("ChevronRightRegular", chrome_tone, 16.)),
                                    t,
                                ),
                            ),
                    )
                    .child(
                        div()
                            .max_w(px(260.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(14.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(div().flex_grow(1.))
                    // Qt view switcher: bordered segmented row ["Semana", "Mês", "Dia"].
                    .child(
                        div()
                            .h(px(32.))
                            .flex_none()
                            .px(px(2.))
                            .flex()
                            .items_center()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgb(t.line))
                            .bg(t.color("surface1"))
                            .child(self.view_selector(
                                CalendarViewKind::Week,
                                "calendar-screen.week",
                                "Semana",
                                cx,
                            ))
                            .child(self.view_selector(
                                CalendarViewKind::Month,
                                "calendar-screen.month",
                                "Mês",
                                cx,
                            ))
                            .child(self.view_selector(
                                CalendarViewKind::Day,
                                "calendar-screen.day",
                                "Dia",
                                cx,
                            )),
                    )
                    // Qt refresh is an icon-only button that only emits
                    // refreshRequested; it has no local loading glyph.
                    .child(
                        keyboard_button(
                            div()
                                .id("calendar-refresh")
                                .size(px(32.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(6.))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.emit(CalendarIntent::Refresh, cx);
                                }))
                                .child(fluent_icon("ArrowClockwiseRegular", chrome_tone, 16.)),
                            t,
                        ),
                    )
                    .child(
                        keyboard_button(
                                div()
                                    .h(px(32.))
                                    .px(px(9.))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(8.))
                                    .bg(gpui::rgba(0x00000000))
                                    .hover(|style| {
                                        style
                                            .bg(t.color("calendarQuickMeetingHoverBackground"))
                                            .text_color(rgb(t.text))
                                    })
                                    .text_size(px(12.))
                                    .text_color(rgb(t.muted))
                                    .group("calendar-quick-meeting")
                                    .cursor_pointer()
                                    .id("calendar-open-quick-meeting")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.emit(CalendarIntent::OpenQuickMeeting, cx)
                                    }))
                                    .tooltip(move |_, cx| {
                                        cx.new(|_| {
                                            crate::ui::shared::StyledToolTip::new(
                                                t,
                                                tr(
                                                    locale,
                                                    "calendar-screen.startNowTooltip",
                                                    "Iniciar uma reunião instantânea do Teams.",
                                                ),
                                            )
                                        })
                                        .into()
                                    })
                                    .child(
                                        div()
                                            .h_full()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .child(
                                                div()
                                                    .relative()
                                                    .size(px(18.))
                                                    .child(fluent_icon(
                                                        "VideoRegular",
                                                        "muted",
                                                        18.,
                                                    ))
                                                    .child(
                                                        div()
                                                            .absolute()
                                                            .inset_0()
                                                            .opacity(0.)
                                                            .group_hover(
                                                                "calendar-quick-meeting",
                                                                |style| style.opacity(1.),
                                                            )
                                                            .child(fluent_icon(
                                                                "VideoRegular",
                                                                quick_meeting_hover_tone,
                                                                18.,
                                                            )),
                                                    ),
                                            )
                                            .child(tr(
                                                self.locale,
                                                "calendar-screen.startNow",
                                                "Reunir agora",
                                            ))
                                            .child(
                                                div()
                                                    .relative()
                                                    .size(px(14.))
                                                    .child(fluent_icon(
                                                        "ChevronDownRegular",
                                                        "muted",
                                                        14.,
                                                    ))
                                                    .child(
                                                        div()
                                                            .absolute()
                                                            .inset_0()
                                                            .opacity(0.)
                                                            .group_hover(
                                                                "calendar-quick-meeting",
                                                                |style| style.opacity(1.),
                                                            )
                                                            .child(fluent_icon(
                                                                "ChevronDownRegular",
                                                                quick_meeting_hover_tone,
                                                                14.,
                                                            )),
                                                    ),
                                            ),
                                    ),
                                t,
                            ),
                    )
                    .child(
                        div()
                        .id("calendar-new-split-button")
                        .relative()
                        .w(px(new_button_width))
                        .h(px(32.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .rounded(px(3.5))
                        .overflow_hidden()
                        .bg(t.color("calendarNewButtonBackground"))
                        .child(
                            div()
                                .id("calendar-open-schedule")
                                .w(px(95.))
                                .h_full()
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap(px(8.))
                                .text_color(t.color("textOnAccent"))
                                .text_size(px(12.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .hover(|style| {
                                    style.bg(t.color("calendarNewButtonHoverBackground"))
                                })
                                .active(|style| {
                                    style.bg(t.color("calendarNewButtonPressedBackground"))
                                })
                                .tab_index(0)
                                .focus_visible(|style| {
                                    style
                                        .border_1()
                                        .border_color(t.color("calendarNewButtonFocusBorder"))
                                })
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation()
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.new_menu_open = false;
                                    this.emit(CalendarIntent::OpenSchedule, cx)
                                }))
                                .tooltip(move |_, cx| {
                                    cx.new(|_| {
                                        crate::ui::shared::StyledToolTip::new(
                                            t,
                                            tr(
                                                locale,
                                                "calendar-screen.newMeeting",
                                                "Nova reunião",
                                            ),
                                        )
                                    })
                                    .into()
                                })
                                .child(fluent_icon("CalendarAddRegular", new_button_icon_tone, 14.))
                                .child(tr(self.locale, "calendar-create.new", "Novo")),
                        )
                        .child(
                            div()
                                .w(px(new_button_divider_width))
                                .h_full()
                                .flex_none()
                                .bg(t.color("calendarNewButtonDivider")),
                        )
                        .child(
                            div()
                                .id("calendar-open-new-menu")
                                .w(px(24.))
                                .h_full()
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(self.new_menu_open, |style| {
                                    style.bg(t.color("calendarNewButtonOpenBackground"))
                                })
                                .hover(|style| {
                                    style.bg(t.color("calendarNewButtonHoverBackground"))
                                })
                                .active(|style| {
                                    style.bg(t.color("calendarNewButtonPressedBackground"))
                                })
                                .tab_index(0)
                                .focus_visible(|style| {
                                    style
                                        .border_1()
                                        .border_color(t.color("calendarNewButtonFocusBorder"))
                                })
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation()
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.new_menu_open = !this.new_menu_open;
                                    this.new_menu_needs_focus = this.new_menu_open;
                                    cx.notify();
                                }))
                                .tooltip(move |_, cx| {
                                    cx.new(|_| {
                                        crate::ui::shared::StyledToolTip::new(
                                            t,
                                            tr(
                                                locale,
                                                "calendar-screen.newMeeting",
                                                "Nova reunião",
                                            ),
                                        )
                                    })
                                    .into()
                                })
                                .child(fluent_icon(
                                    if self.new_menu_open {
                                        "ChevronUpRegular"
                                    } else {
                                        "ChevronDownRegular"
                                    },
                                    new_button_icon_tone,
                                    12.,
                                )),
                        ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex_grow(1.)
                    .flex_basis(px(0.))
                    .min_h(px(0.))
                    .flex()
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
                                | CalendarViewKind::Agenda => {
                                    let start = self.week_start(current);
                                    let count = if view == CalendarViewKind::WorkWeek {
                                        5
                                    } else {
                                        7
                                    };
                                    let days = (0..count)
                                        .map(|offset| start + Duration::days(offset as i64))
                                        .collect::<Vec<_>>();
                                    let header_days = days.clone();
                                    let all_day_days = days.clone();
                                    let minimum_width = 56.
                                        + count as f32
                                            * if view == CalendarViewKind::Day { 280. } else { 132. };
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
                    .child(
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
                    ),
            )
            // Qt parents the overflow Popup to the page root, so it can cover
            // the toolbar and sidebar instead of being clipped to the grid.
            .when_some(self.overflow_day, |this, day| {
                this.child(self.overflow_overlay(day, window, cx))
            })
            .when(self.new_menu_open, |this| {
                this.child(self.new_menu_overlay(window, cx))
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
        let time = format!(
            "{} – {}{}",
            event.start_time,
            event_end_time(&event.start_time, event.duration_minutes),
            if event.repeat_rule != "none" {
                " · Série"
            } else {
                ""
            }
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
                                        .bg(rgb(0x13a10e))
                                        .text_size(px(9.))
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(rgb(0xffffff))
                                        .child("AO VIVO"),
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
                                        .text_color(rgb(0xffffff))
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
                                        .child("Ingressar"),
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

    fn view_selector(
        &self,
        view: CalendarViewKind,
        key: &'static str,
        fallback: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.theme;
        let selected = self.view == view;
        keyboard_button(
            div()
                .px(px(9.))
                .py(px(5.))
                .rounded(px(6.))
                .bg(if selected {
                    t.color("surface3")
                } else {
                    gpui::rgba(0x00000000)
                })
                .hover(|style| {
                    style.bg(if selected {
                        t.color("surface3")
                    } else {
                        t.color("surface2")
                    })
                })
                .text_color(rgb(if selected { t.text } else { t.muted }))
                .text_size(px(11.))
                .cursor_pointer()
                .id(format!("calendar-view-{key}"))
                .on_click(cx.listener(move |this, _, _, cx| this.change_view(view, cx)))
                .child(tr(self.locale, key, fallback)),
            t,
        )
    }

    fn agenda_row(&self, event: &CalendarEvent, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let fill = self.overflow_fill(event);
        let tint = self.overflow_tint(event);
        let patterned = calendar_event_patterned(event);
        let card_fill = fill;
        let id = event.event_id.clone();
        let title = event.title.clone();
        let display_title = localize_calendar_event_title(&title, self.locale);
        let date = event.event_date;
        let context_id = id.clone();
        let context_title = title.clone();
        let selected = self.selected_event.as_ref().is_some_and(
            |(selected_id, selected_title, selected_date)| {
                if selected_id.is_empty() {
                    selected_title == &title && *selected_date == date
                } else {
                    selected_id == &id
                }
            },
        );
        div()
            .w_full()
            .flex()
            .items_center()
            .gap_3()
            .p(px(13.))
            .rounded_md()
            .border_1()
            .border_color(rgb(if selected { t.brand_bright } else { t.line }))
            .when(selected, |element| element.border_2())
            .bg(rgb(card_fill))
            .hover(|style| style.bg(rgb(lighten_rgb(card_fill, 1.1))))
            .opacity(if event.cancelled { 0.6 } else { 1. })
            .cursor_pointer()
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseUpEvent, _, cx| {
                    this.selected_event = Some((id.clone(), title.clone(), date));
                    this.emit(
                        CalendarIntent::OpenEvent {
                            event_id: id.clone(),
                            title: title.clone(),
                            date,
                            anchor_x: event.position.x,
                            anchor_y: event.position.y,
                            sidebar_anchor: true,
                        },
                        cx,
                    );
                }),
            )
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
            .child(
                div()
                    .w(px(52.))
                    .flex()
                    .flex_col()
                    .text_center()
                    .text_color(rgb(t.brand_bright))
                    .child(date.day().to_string())
                    .child(self.month_name(date.month())),
            )
            .child(calendar_event_stripe(t, tint, 48., patterned))
            .child(
                div()
                    .flex_grow(1.)
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        calendar_event_title_view(display_title, t, 13., event.cancelled)
                            .font_weight(gpui::FontWeight::SEMIBOLD),
                    )
                    .child(div().text_size(px(11.)).text_color(rgb(t.muted)).child(
                        if event.all_day {
                            tr(self.locale, "calendar-screen.allDay", "Dia todo").to_string()
                        } else {
                            format!(
                                "{} – {}{}",
                                event.start_time,
                                event.end_time,
                                if event.repeat_rule != "none" {
                                    " · Série"
                                } else {
                                    ""
                                }
                            )
                        },
                    ))
                    .child(if event.attendees.is_empty() {
                        div()
                    } else {
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(t.muted))
                            .child(event.attendees.join(", "))
                    }),
            )
    }
}

fn localized_calendar_long_date(date: NaiveDate, locale: Locale) -> String {
    let (weekdays, months) = match locale {
        Locale::Es => (
            [
                "domingo",
                "lunes",
                "martes",
                "miércoles",
                "jueves",
                "viernes",
                "sábado",
            ],
            [
                "enero",
                "febrero",
                "marzo",
                "abril",
                "mayo",
                "junio",
                "julio",
                "agosto",
                "septiembre",
                "octubre",
                "noviembre",
                "diciembre",
            ],
        ),
        Locale::EnUs => (
            [
                "Sunday",
                "Monday",
                "Tuesday",
                "Wednesday",
                "Thursday",
                "Friday",
                "Saturday",
            ],
            [
                "January",
                "February",
                "March",
                "April",
                "May",
                "June",
                "July",
                "August",
                "September",
                "October",
                "November",
                "December",
            ],
        ),
        Locale::Fr => (
            [
                "dimanche", "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi",
            ],
            [
                "janvier",
                "février",
                "mars",
                "avril",
                "mai",
                "juin",
                "juillet",
                "août",
                "septembre",
                "octobre",
                "novembre",
                "décembre",
            ],
        ),
        _ => (
            [
                "domingo",
                "segunda-feira",
                "terça-feira",
                "quarta-feira",
                "quinta-feira",
                "sexta-feira",
                "sábado",
            ],
            [
                "janeiro",
                "fevereiro",
                "março",
                "abril",
                "maio",
                "junho",
                "julho",
                "agosto",
                "setembro",
                "outubro",
                "novembro",
                "dezembro",
            ],
        ),
    };
    format!(
        "{}, {} de {}",
        weekdays[date.weekday().num_days_from_sunday() as usize],
        date.day(),
        months[(date.month() - 1) as usize]
    )
}

/// Qt `Qt.locale(...).toString(date, "ddd")` (CLDR abbreviated day names).
fn short_weekday(locale: Locale, date: NaiveDate) -> &'static str {
    let names = match locale {
        Locale::Es => ["dom", "lun", "mar", "mié", "jue", "vie", "sáb"],
        Locale::EnUs => ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"],
        Locale::Fr => ["dim.", "lun.", "mar.", "mer.", "jeu.", "ven.", "sam."],
        _ => ["dom.", "seg.", "ter.", "qua.", "qui.", "sex.", "sáb."],
    };
    names[date.weekday().num_days_from_sunday() as usize]
}

/// Qt `Qt.locale(...).toString(date, "dddd")`.
fn long_weekday(locale: Locale, date: NaiveDate) -> &'static str {
    let names = match locale {
        Locale::Es => [
            "domingo",
            "lunes",
            "martes",
            "miércoles",
            "jueves",
            "viernes",
            "sábado",
        ],
        Locale::EnUs => [
            "Sunday",
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
        ],
        Locale::Fr => [
            "dimanche", "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi",
        ],
        _ => [
            "domingo",
            "segunda-feira",
            "terça-feira",
            "quarta-feira",
            "quinta-feira",
            "sexta-feira",
            "sábado",
        ],
    };
    names[date.weekday().num_days_from_sunday() as usize]
}

/// Qt `Qt.locale(...).toString(date, "MMM")` (CLDR abbreviated month names).
fn short_month(locale: Locale, month: u32) -> &'static str {
    let names = match locale {
        Locale::Es => [
            "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sept", "oct", "nov", "dic",
        ],
        Locale::EnUs => [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ],
        Locale::Fr => [
            "janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.",
            "nov.", "déc.",
        ],
        _ => [
            "jan.", "fev.", "mar.", "abr.", "mai.", "jun.", "jul.", "ago.", "set.", "out.", "nov.",
            "dez.",
        ],
    };
    names[(month.saturating_sub(1) as usize).min(11)]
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

fn keyboard_button<E: gpui::InteractiveElement>(element: E, theme: Theme) -> E {
    element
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
