use std::collections::HashSet;
use std::rc::Rc;

use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, calendar_month, calendar_weekday, tr, tr_args},
    teams::{TeamTextArea, TeamTextField},
    theme::Theme,
};
use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use gpui::{
    Context, Entity, FocusHandle, Focusable, InteractiveElement, MouseButton, Render, Window, div,
    prelude::*, px, rgb,
};
use serde_json::Value;

#[derive(Clone, PartialEq, Eq)]
pub struct ScheduleMeetingDraft {
    pub title: String,
    pub start_date: String,
    pub start_time: String,
    pub end_date: String,
    pub end_time: String,
    pub guests: String,
    pub location: String,
    pub description: String,
    pub reminder_minutes: i32,
    pub show_as: String,
    pub category: String,
    pub is_private: bool,
    pub repeat_rule: String,
    pub replace_event_id: String,
    pub replace_title: String,
    pub transaction_id: String,
    pub all_day: bool,
    pub is_online_meeting: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub enum ScheduleMeetingAction {
    Schedule(ScheduleMeetingDraft),
    SearchPeople {
        query: String,
        generation: u64,
    },
    RequestAvailability {
        addresses: Vec<String>,
        starts_at: String,
        ends_at: String,
    },
    Cancel,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ScheduleAttendeeSuggestion {
    pub display_name: String,
    pub email: String,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AvailabilityStatus {
    Free,
    WorkingElsewhere,
    Tentative,
    Busy,
    OutOfOffice,
    Unknown,
}

impl AvailabilityStatus {
    fn from_graph_code(code: char) -> Self {
        match code {
            // Graph defines 0 as free (including "working elsewhere" for
            // backward compatibility), 1 as tentative, 2 as busy, and 3 as
            // out of office.
            '0' => Self::Free,
            '1' => Self::Tentative,
            '2' => Self::Busy,
            '3' => Self::OutOfOffice,
            _ => Self::Unknown,
        }
    }

    fn is_available(self) -> bool {
        matches!(self, Self::Free | Self::WorkingElsewhere)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ScheduleAvailabilityRow {
    address: String,
    slots: Vec<AvailabilityStatus>,
    has_error: bool,
    /// Half-hour working-hours flags in the organizer's timeline timezone.
    working_slots: Vec<Option<bool>>,
}

pub struct ScheduleMeetingDialog {
    pub theme: Theme,
    pub locale: Locale,
    pub visible: bool,
    pub title_draft: String,
    pub start_date: String,
    pub start_time: String,
    pub end_date: String,
    pub end_time: String,
    pub guests: String,
    guest_entry: String,
    attendee_search_query: String,
    attendee_search_generation: u64,
    attendee_search_loading: bool,
    attendee_search_issue: String,
    attendee_suggestions: Vec<ScheduleAttendeeSuggestion>,
    pub location: String,
    pub description: String,
    pub reminder_minutes: i32,
    pub reminder_menu_open: bool,
    pub show_as: String,
    pub show_as_menu_open: bool,
    pub category: String,
    pub available_categories: Vec<String>,
    pub category_menu_open: bool,
    pub is_private: bool,
    pub repeat_rule: String,
    pub repeat_menu_open: bool,
    pub all_day: bool,
    pub is_online_meeting: bool,
    pub saving: bool,
    pub save_issue: String,
    pub editing_event_id: String,
    pub editing_title: String,
    pub editing_existing_date: bool,
    pub transaction_id: String,
    pub availability_summary: String,
    availability_rows: Vec<ScheduleAvailabilityRow>,
    availability_loading: bool,
    availability_issue: String,
    scheduling_assistant_open: bool,
    open_time_picker: String,
    pub account_now: Option<NaiveDateTime>,
    pub last_action: Option<ScheduleMeetingAction>,
    pub focused_field: String,
    focus_on_open: bool,
    title_input: Option<Entity<TeamTextField>>,
    start_date_input: Option<Entity<TeamTextField>>,
    start_time_input: Option<Entity<TeamTextField>>,
    end_date_input: Option<Entity<TeamTextField>>,
    end_time_input: Option<Entity<TeamTextField>>,
    guests_input: Option<Entity<TeamTextField>>,
    location_input: Option<Entity<TeamTextField>>,
    description_input: Option<Entity<TeamTextArea>>,
    action_handler: Option<Rc<dyn Fn(ScheduleMeetingAction)>>,
    focus_handle: FocusHandle,
    previous_focus: Option<FocusHandle>,
    was_visible: bool,
}

impl ScheduleMeetingDialog {
    pub fn new(theme: Theme, locale: Locale, cx: &mut Context<Self>) -> Self {
        Self {
            theme,
            locale,
            visible: false,
            title_draft: String::new(),
            start_date: String::new(),
            start_time: String::new(),
            end_date: String::new(),
            end_time: String::new(),
            guests: String::new(),
            guest_entry: String::new(),
            attendee_search_query: String::new(),
            attendee_search_generation: 0,
            attendee_search_loading: false,
            attendee_search_issue: String::new(),
            attendee_suggestions: Vec::new(),
            location: String::new(),
            description: String::new(),
            reminder_minutes: 15,
            reminder_menu_open: false,
            show_as: "busy".into(),
            show_as_menu_open: false,
            category: String::new(),
            available_categories: Vec::new(),
            category_menu_open: false,
            is_private: false,
            repeat_rule: "none".into(),
            repeat_menu_open: false,
            all_day: false,
            is_online_meeting: true,
            saving: false,
            save_issue: String::new(),
            editing_event_id: String::new(),
            editing_title: String::new(),
            editing_existing_date: false,
            transaction_id: String::new(),
            availability_summary: String::new(),
            availability_rows: Vec::new(),
            availability_loading: false,
            availability_issue: String::new(),
            scheduling_assistant_open: false,
            open_time_picker: String::new(),
            account_now: None,
            last_action: None,
            focused_field: String::new(),
            focus_on_open: false,
            title_input: None,
            start_date_input: None,
            start_time_input: None,
            end_date_input: None,
            end_time_input: None,
            guests_input: None,
            location_input: None,
            description_input: None,
            action_handler: None,
            focus_handle: cx.focus_handle(),
            previous_focus: None,
            was_visible: false,
        }
    }

    pub fn with_action_handler(
        theme: Theme,
        locale: Locale,
        cx: &mut Context<Self>,
        handler: impl Fn(ScheduleMeetingAction) + 'static,
    ) -> Self {
        let mut view = Self::new(theme, locale, cx);
        view.action_handler = Some(Rc::new(handler));
        view
    }

    pub fn set_action_handler(&mut self, handler: impl Fn(ScheduleMeetingAction) + 'static) {
        self.action_handler = Some(Rc::new(handler));
    }

    /// Projects the Graph `getSchedule` response used by the Qt calendar UI.
    /// The expected shape is `schedules[].scheduleId` and `scheduleItems[]`.
    pub fn set_availability_json(&mut self, json: &str) {
        let payload: Value = serde_json::from_str(json).unwrap_or(Value::Null);
        let Some(schedules) = payload.get("schedules").and_then(Value::as_array) else {
            self.availability_summary.clear();
            self.availability_rows.clear();
            if payload.as_object().is_some_and(serde_json::Map::is_empty) {
                self.availability_issue.clear();
                return;
            }
            self.availability_loading = false;
            self.availability_issue = tr(
                self.locale,
                "schedule-meeting.availabilityError",
                "Não foi possível consultar a disponibilidade dos convidados.",
            )
            .to_string();
            return;
        };

        self.availability_rows = schedules
            .iter()
            .map(|schedule| {
                let mut slots = schedule
                    .get("availabilityView")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .chars()
                    .map(AvailabilityStatus::from_graph_code)
                    .collect::<Vec<_>>();
                if let Some(day) = parse_schedule_date(&self.start_date) {
                    overlay_working_elsewhere_slots(
                        day,
                        &mut slots,
                        schedule
                            .get("scheduleItems")
                            .and_then(Value::as_array)
                            .map(Vec::as_slice)
                            .unwrap_or_default(),
                    );
                }
                let working_slots = schedule
                    .get("accountWorkingHoursView")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .chars()
                    .map(|code| match code {
                        '1' => Some(true),
                        '0' => Some(false),
                        _ => None,
                    })
                    .collect();
                ScheduleAvailabilityRow {
                    address: schedule
                        .get("scheduleId")
                        .and_then(Value::as_str)
                        .unwrap_or("Participante")
                        .to_owned(),
                    slots,
                    has_error: schedule.get("error").is_some_and(|error| !error.is_null()),
                    working_slots,
                }
            })
            .collect();
        self.availability_loading = false;
        self.availability_issue.clear();

        self.availability_summary = schedules
            .iter()
            .map(|schedule| {
                let address = schedule
                    .get("scheduleId")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let conflicts = schedule
                    .get("scheduleItems")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|item| {
                        let status = item.get("status").and_then(Value::as_str)?;
                        if matches!(status, "free" | "workingElsewhere") {
                            return None;
                        }

                        let start = availability_time(item, "start");
                        let end = availability_time(item, "end");
                        let interval = if start.is_empty() {
                            String::new()
                        } else {
                            format!(" {start}–{end}")
                        };
                        Some(format!("{status}{interval}"))
                    })
                    .collect::<Vec<_>>();

                if conflicts.is_empty() {
                    format!(
                        "{address}: {}",
                        tr(self.locale, "schedule-meeting.noConflicts", "Sem conflitos")
                    )
                } else {
                    format!("{address}: {}", conflicts.join(", "))
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
    }

    pub fn clear_availability(&mut self) {
        self.availability_summary.clear();
        self.availability_rows.clear();
        self.availability_loading = false;
        self.availability_issue.clear();
    }

    pub fn begin_availability_request(&mut self) {
        self.clear_availability();
        self.availability_loading = true;
    }

    pub fn set_availability_issue(&mut self, issue: impl Into<String>) {
        self.availability_loading = false;
        self.availability_issue = issue.into();
    }

    pub fn availability_is_loading(&self) -> bool {
        self.availability_loading
    }

    pub fn set_account_now(&mut self, account_now: Option<NaiveDateTime>) {
        self.account_now = account_now;
    }

    pub fn set_categories(&mut self, categories: Vec<String>) {
        if self.available_categories != categories {
            self.available_categories = categories;
        }
    }

    pub fn clear_save_state(&mut self) {
        self.saving = false;
        self.save_issue.clear();
    }

    pub fn set_save_issue(&mut self, issue: impl Into<String>) {
        self.saving = false;
        self.save_issue = issue.into();
    }

    pub fn finish_save_success(&mut self) {
        self.clear_save_state();
        self.editing_title.clear();
        self.editing_existing_date = false;
        self.visible = false;
    }

    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        if !self.visible {
            return;
        }
        self.visible = false;
        self.focus_on_open = false;
        self.reminder_menu_open = false;
        self.show_as_menu_open = false;
        self.category_menu_open = false;
        self.repeat_menu_open = false;
        self.scheduling_assistant_open = false;
        self.attendee_search_generation = self.attendee_search_generation.wrapping_add(1);
        cx.notify();
    }

    fn dispatch(&mut self, action: ScheduleMeetingAction, cx: &mut Context<Self>) {
        self.last_action = Some(action.clone());
        if let Some(handler) = &self.action_handler {
            handler(action);
        }
        cx.notify();
    }

    fn new_text_field(
        cx: &mut Context<Self>,
        parent: gpui::WeakEntity<Self>,
        submit_parent: gpui::WeakEntity<Self>,
        theme: Theme,
        locale: Locale,
        field_name: &'static str,
        placeholder_key: &'static str,
        placeholder: &'static str,
        initial: String,
        mask: Option<&'static str>,
    ) -> Entity<TeamTextField> {
        cx.new(|field_cx| {
            let input = TeamTextField::new(
                field_cx,
                theme,
                locale,
                placeholder_key,
                placeholder,
                initial,
                None,
                32.,
                rgb(theme.surface2),
                theme.line,
                true,
                move |text, app| {
                    if let Some(view) = parent.upgrade() {
                        let _ = view.update(app, |this, cx| {
                            if field_name == "guest_entry" {
                                if this.guest_entry != text {
                                    this.guest_entry = text;
                                    this.update_attendee_search(cx);
                                }
                                return;
                            }
                            let value = match field_name {
                                "title" => &mut this.title_draft,
                                "start_date" => &mut this.start_date,
                                "start_time" => &mut this.start_time,
                                "end_date" => &mut this.end_date,
                                "end_time" => &mut this.end_time,
                                "location" => &mut this.location,
                                _ => return,
                            };
                            let text = match field_name {
                                "start_date" | "end_date" => parse_schedule_date(&text)
                                    .map(|date| date.format("%Y-%m-%d").to_string())
                                    .unwrap_or(text),
                                _ => text,
                            };
                            if *value != text {
                                *value = text;
                                cx.notify();
                            }
                        });
                    }
                },
            )
            .with_id(format!("schedule-meeting-{field_name}"))
            .with_font_size(if field_name == "title" { 18. } else { 14. })
            .without_chrome()
            .with_horizontal_padding(8.)
            .with_submit_handler(move |app| {
                if let Some(view) = submit_parent.upgrade() {
                    let _ = view.update(app, |this, cx| {
                        if field_name == "guest_entry" {
                            if let Some(address) = this
                                .attendee_suggestions
                                .first()
                                .map(|person| person.email.clone())
                            {
                                this.add_attendee_address(&address);
                            } else {
                                this.commit_attendee_entry();
                            }
                            cx.notify();
                        } else {
                            this.begin_schedule(cx);
                        }
                    });
                }
            });
            if let Some(mask) = mask {
                input.with_digit_mask(mask)
            } else {
                input
            }
        })
    }

    fn begin_schedule(&mut self, cx: &mut Context<Self>) {
        if self.valid_draft() && !self.saving {
            self.saving = true;
            self.save_issue.clear();
            self.dispatch(
                ScheduleMeetingAction::Schedule(ScheduleMeetingDraft {
                    title: self.title_draft.trim().into(),
                    start_date: api_schedule_date(&self.start_date),
                    start_time: self.start_time.clone(),
                    end_date: api_schedule_date(&self.end_date),
                    end_time: self.end_time.clone(),
                    guests: self.guest_addresses().join("; "),
                    location: self.location.trim().into(),
                    description: self.description.trim().into(),
                    reminder_minutes: self.reminder_minutes,
                    show_as: self.show_as.clone(),
                    category: self.category.clone(),
                    is_private: self.is_private,
                    repeat_rule: self.repeat_rule.clone(),
                    replace_event_id: self.editing_event_id.clone(),
                    replace_title: self.editing_title.clone(),
                    transaction_id: self.transaction_id.clone(),
                    all_day: self.all_day,
                    is_online_meeting: self.is_online_meeting,
                }),
                cx,
            );
        }
    }

    pub fn open_for_new(&mut self) {
        let now = self
            .account_now
            .unwrap_or_else(|| Local::now().naive_local());
        let minute = now.minute();
        let rounded = now + chrono::Duration::minutes((30 - minute % 30) as i64);
        let start = rounded.with_second(0).unwrap_or(rounded);
        let end = start + chrono::Duration::minutes(30);
        self.title_draft.clear();
        self.start_date = start.format("%Y-%m-%d").to_string();
        self.start_time = start.format("%H:%M").to_string();
        self.end_date = end.format("%Y-%m-%d").to_string();
        self.end_time = end.format("%H:%M").to_string();
        self.guests.clear();
        self.guest_entry.clear();
        self.attendee_search_query.clear();
        self.attendee_search_generation = self.attendee_search_generation.wrapping_add(1);
        self.attendee_search_loading = false;
        self.attendee_search_issue.clear();
        self.attendee_suggestions.clear();
        self.location.clear();
        self.description.clear();
        self.reminder_minutes = 15;
        self.reminder_menu_open = false;
        self.show_as = "busy".into();
        self.show_as_menu_open = false;
        self.category.clear();
        self.category_menu_open = false;
        self.is_private = false;
        self.repeat_rule = "none".into();
        self.repeat_menu_open = false;
        self.all_day = false;
        self.is_online_meeting = true;
        self.editing_event_id.clear();
        self.editing_title.clear();
        self.editing_existing_date = false;
        self.transaction_id = uuid::Uuid::new_v4().to_string();
        self.visible = true;
        self.focused_field = "title".into();
        self.focus_on_open = true;
        self.saving = false;
        self.save_issue.clear();
        self.availability_summary.clear();
        self.availability_rows.clear();
        self.availability_loading = false;
        self.availability_issue.clear();
        self.scheduling_assistant_open = false;
        self.open_time_picker.clear();
        self.last_action = None;
    }

    pub fn open_for_new_event(&mut self) {
        self.open_for_new();
        self.is_online_meeting = false;
    }

    pub fn open_at(&mut self, date: NaiveDate, start_time: impl Into<String>) {
        let start_time = start_time.into();
        self.open_for_new();
        self.start_date = date.format("%Y-%m-%d").to_string();
        self.start_time = start_time.clone();
        if let Ok(time) = NaiveTime::parse_from_str(&start_time, "%H:%M") {
            let end = date.and_time(time) + chrono::Duration::minutes(30);
            self.end_date = end.format("%Y-%m-%d").to_string();
            self.end_time = end.format("%H:%M").to_string();
        } else {
            self.end_date = self.start_date.clone();
            self.end_time.clear();
        }
    }

    pub fn open_for_event(&mut self, event: &super::CalendarEvent) {
        self.open_for_new();
        self.title_draft = event.title.clone();
        self.start_date = event.event_date.format("%Y-%m-%d").to_string();
        self.start_time = if event.all_day {
            "00:00".into()
        } else {
            event.start_time.clone()
        };
        let start_time =
            NaiveTime::parse_from_str(&self.start_time, "%H:%M").unwrap_or(NaiveTime::MIN);
        let calculated_end = event.event_date.and_time(start_time)
            + chrono::Duration::minutes(event.duration_minutes.max(1) as i64);
        let end_date = event.event_end_date.unwrap_or(calculated_end.date());
        self.end_date = end_date.format("%Y-%m-%d").to_string();
        self.end_time = if event.all_day {
            "00:00".into()
        } else if event.end_time.is_empty() {
            calculated_end.format("%H:%M").to_string()
        } else {
            event.end_time.clone()
        };
        self.all_day = event.all_day;
        self.is_online_meeting = event.is_online_meeting;
        self.location = event.location.clone();
        self.description = event.description.clone();
        self.show_as = event.show_as.clone();
        self.category = event.category.clone();
        self.is_private = event.is_private;
        self.repeat_rule = event.repeat_rule.clone();
        self.editing_event_id = event.event_id.clone();
        self.editing_title = event.title.clone();
        self.editing_existing_date = true;
        self.reminder_minutes = event.reminder_minutes_before_start;
        self.transaction_id.clear();
        self.guests.clear();
        self.guest_entry.clear();
        self.attendee_search_query.clear();
        self.attendee_search_generation = self.attendee_search_generation.wrapping_add(1);
        self.attendee_search_loading = false;
        self.attendee_search_issue.clear();
        self.attendee_suggestions.clear();
        self.reminder_menu_open = false;
    }

    pub fn is_editing(&self) -> bool {
        !self.editing_event_id.is_empty()
    }

    pub fn guest_addresses(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        self.guests
            .split(|c| c == ';' || c == ',' || c == '\n')
            .chain(
                self.guest_entry
                    .split(|c| c == ';' || c == ',' || c == '\n'),
            )
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .filter(|s| seen.insert(s.to_lowercase()))
            .map(ToOwned::to_owned)
            .collect()
    }

    fn committed_guest_addresses(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        self.guests
            .split(|c| c == ';' || c == ',' || c == '\n')
            .map(str::trim)
            .filter(|address| !address.is_empty())
            .filter(|address| seen.insert(address.to_ascii_lowercase()))
            .map(ToOwned::to_owned)
            .collect()
    }

    fn update_attendee_search(&mut self, cx: &mut Context<Self>) {
        let query = self
            .guest_entry
            .rsplit([';', ',', '\n'])
            .next()
            .unwrap_or_default()
            .trim()
            .to_owned();
        self.attendee_search_generation = self.attendee_search_generation.wrapping_add(1);
        self.attendee_search_query = query.clone();
        self.attendee_suggestions.clear();
        self.attendee_search_issue.clear();
        self.attendee_search_loading = query.chars().count() >= 2 && !query.contains('@');
        self.dispatch(
            ScheduleMeetingAction::SearchPeople {
                query,
                generation: self.attendee_search_generation,
            },
            cx,
        );
    }

    pub(crate) fn attendee_search_is_current(&self, query: &str, generation: u64) -> bool {
        self.attendee_search_query == query
            && self.attendee_search_generation == generation
            && self.attendee_search_loading
    }

    pub(crate) fn set_attendee_search_results(
        &mut self,
        query: &str,
        generation: u64,
        suggestions: Vec<ScheduleAttendeeSuggestion>,
        issue: Option<String>,
    ) {
        if !self.attendee_search_is_current(query, generation) {
            return;
        }
        self.attendee_search_loading = false;
        self.attendee_suggestions = suggestions;
        self.attendee_search_issue = issue.unwrap_or_default();
    }

    fn add_attendee_address(&mut self, address: &str) {
        let address = address.trim();
        if address.is_empty() || self.is_duplicate_attendee(address) {
            return;
        }
        let mut addresses = self.committed_guest_addresses();
        addresses.push(address.to_owned());
        self.guests = addresses.join("; ");
        self.guest_entry.clear();
        self.attendee_search_generation = self.attendee_search_generation.wrapping_add(1);
        self.attendee_search_query.clear();
        self.attendee_search_loading = false;
        self.attendee_search_issue.clear();
        self.attendee_suggestions.clear();
    }

    fn is_duplicate_attendee(&self, address: &str) -> bool {
        self.committed_guest_addresses()
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(address))
    }

    fn commit_attendee_entry(&mut self) {
        let candidates = self
            .guest_entry
            .split(|c| c == ';' || c == ',' || c == '\n')
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
            .collect::<Vec<_>>();
        let mut addresses = self.committed_guest_addresses();
        let mut seen = addresses
            .iter()
            .map(|address| address.to_ascii_lowercase())
            .collect::<HashSet<_>>();
        let mut rejected = Vec::new();
        for address in candidates {
            if valid_attendee_address(&address) {
                if seen.insert(address.to_ascii_lowercase()) {
                    addresses.push(address);
                }
            } else {
                rejected.push(address);
            }
        }
        self.guests = addresses.join("; ");
        self.guest_entry = rejected.join("; ");
        self.attendee_search_generation = self.attendee_search_generation.wrapping_add(1);
        self.attendee_search_query.clear();
        self.attendee_search_loading = false;
        self.attendee_search_issue.clear();
        self.attendee_suggestions.clear();
    }

    fn remove_attendee_address(&mut self, address: &str) {
        self.guests = self
            .committed_guest_addresses()
            .into_iter()
            .filter(|existing| !existing.eq_ignore_ascii_case(address))
            .collect::<Vec<_>>()
            .join("; ");
    }

    fn attendee_picker_overlay(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        if self.attendee_search_query.is_empty()
            || (!self.attendee_search_loading
                && self.attendee_search_issue.is_empty()
                && self.attendee_suggestions.is_empty())
        {
            return div().into_any_element();
        }
        let t = self.theme;
        let mut popup = div()
            .absolute()
            .top(px(38.))
            .left(px(0.))
            .right(px(0.))
            .max_h(px(240.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .p(px(4.))
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(t.line))
            .bg(rgb(t.surface))
            .shadow(crate::ui::shared::floating_surface_shadow())
            .id("schedule-attendee-suggestions")
            .overflow_y_scroll()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        if self.attendee_search_loading {
            popup = popup.child(
                div()
                    .h(px(34.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .text_size(px(12.))
                    .text_color(rgb(t.muted))
                    .child(tr(
                        self.locale,
                        "chat-members.searching",
                        "Buscando no diretório…",
                    )),
            );
        }
        if !self.attendee_search_issue.is_empty() {
            popup = popup.child(
                div()
                    .h(px(34.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .text_size(px(12.))
                    .text_color(rgb(t.muted))
                    .child(self.attendee_search_issue.clone()),
            );
        }
        popup = popup.children(self.attendee_suggestions.iter().cloned().map(|person| {
            let email = person.email.clone();
            div()
                .h(px(48.))
                .flex_none()
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(9.))
                .rounded(px(4.))
                .hover(|style| style.bg(t.color("surface2")))
                .cursor_pointer()
                .id(format!("schedule-attendee-{}", email))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.saving {
                        this.add_attendee_address(&email);
                        cx.notify();
                    }
                }))
                .child(fluent_icon("PersonRegular", "muted", 18.))
                .child(
                    div()
                        .flex_grow(1.)
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_ellipsis()
                                .child(person.display_name),
                        )
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(rgb(t.muted))
                                .text_ellipsis()
                                .child(if person.detail.is_empty() {
                                    person.email
                                } else {
                                    format!("{} · {}", person.email, person.detail)
                                }),
                        ),
                )
        }));
        popup.into_any_element()
    }

    pub fn valid_guest_list(&self) -> bool {
        let addresses = self.guest_addresses();
        addresses.len() <= 100 && addresses.iter().all(|value| valid_attendee_address(value))
    }

    pub fn valid_draft(&self) -> bool {
        if self.title_draft.trim().is_empty() {
            return false;
        }
        let start = Self::parse_datetime(&self.start_date, &self.start_time, self.all_day);
        let end = Self::parse_datetime(&self.end_date, &self.end_time, self.all_day);
        let (Some(start), Some(end)) = (start, end) else {
            return false;
        };
        if end <= start {
            return false;
        }
        (self.editing_existing_date
            || start
                > self
                    .account_now
                    .unwrap_or_else(|| Local::now().naive_local()))
            && (self.is_editing() || self.valid_guest_list())
    }

    fn parse_datetime(date: &str, time: &str, all_day: bool) -> Option<NaiveDateTime> {
        let date = parse_schedule_date(date)?;
        let time = if all_day {
            NaiveTime::from_hms_opt(0, 0, 0)?
        } else {
            NaiveTime::parse_from_str(time, "%H:%M").ok()?
        };
        Some(date.and_time(time))
    }

    fn open_scheduling_assistant(&mut self, cx: &mut Context<Self>) {
        self.scheduling_assistant_open = true;
        self.request_availability_for_current_day(cx);
        cx.notify();
    }

    fn request_availability_for_current_day(&mut self, cx: &mut Context<Self>) {
        let Some(day) = parse_schedule_date(&self.start_date) else {
            self.set_availability_issue(tr(
                self.locale,
                "schedule-meeting.invalidAvailabilityDate",
                "A data selecionada é inválida.",
            ));
            return;
        };
        let addresses = self.guest_addresses();
        if addresses.is_empty() {
            self.clear_availability();
            return;
        }
        if addresses.len() > 10 {
            self.set_availability_issue(tr(
                self.locale,
                "schedule-meeting.reduceGuests",
                "Reduza a lista a 10 convidados para consultar a disponibilidade.",
            ));
            return;
        }
        if !self.valid_guest_list() {
            self.set_availability_issue(tr(
                self.locale,
                "schedule-meeting.invalidAvailabilityGuests",
                "Revise os endereços dos participantes antes de consultar.",
            ));
            return;
        }

        let start = day.and_time(NaiveTime::MIN);
        let end = start + chrono::Duration::days(1);
        self.availability_rows.clear();
        self.availability_summary.clear();
        self.availability_issue.clear();
        self.availability_loading = true;
        self.dispatch(
            ScheduleMeetingAction::RequestAvailability {
                addresses,
                starts_at: start.format("%Y-%m-%dT%H:%M:%S").to_string(),
                ends_at: end.format("%Y-%m-%dT%H:%M:%S").to_string(),
            },
            cx,
        );
    }

    fn move_scheduled_day(&mut self, days: i64, cx: &mut Context<Self>) {
        let (Some(start), Some(end)) = (
            Self::parse_datetime(&self.start_date, &self.start_time, self.all_day),
            Self::parse_datetime(&self.end_date, &self.end_time, self.all_day),
        ) else {
            return;
        };
        self.write_event_interval(
            start + chrono::Duration::days(days),
            end + chrono::Duration::days(days),
        );
        self.request_availability_for_current_day(cx);
        cx.notify();
    }

    fn select_suggestion(&mut self, start: NaiveDateTime, cx: &mut Context<Self>) {
        let duration = Self::parse_datetime(&self.start_date, &self.start_time, self.all_day)
            .zip(Self::parse_datetime(
                &self.end_date,
                &self.end_time,
                self.all_day,
            ))
            .map(|(start, end)| (end - start).num_minutes().max(15))
            .unwrap_or(30);
        self.all_day = false;
        self.write_event_interval(start, start + chrono::Duration::minutes(duration));
        cx.notify();
    }

    fn select_timeline_slot(&mut self, slot: usize, cx: &mut Context<Self>) {
        let Some(day) = parse_schedule_date(&self.start_date) else {
            return;
        };
        let duration = Self::parse_datetime(&self.start_date, &self.start_time, self.all_day)
            .zip(Self::parse_datetime(
                &self.end_date,
                &self.end_time,
                self.all_day,
            ))
            .map(|(start, end)| (end - start).num_minutes().max(15))
            .unwrap_or(30);
        let start = day.and_time(NaiveTime::MIN) + chrono::Duration::minutes((slot * 30) as i64);
        self.write_event_interval(start, start + chrono::Duration::minutes(duration));
        self.all_day = false;
        cx.notify();
    }

    fn write_event_interval(&mut self, start: NaiveDateTime, end: NaiveDateTime) {
        self.start_date = start.format("%Y-%m-%d").to_string();
        self.start_time = start.format("%H:%M").to_string();
        self.end_date = end.format("%Y-%m-%d").to_string();
        self.end_time = end.format("%H:%M").to_string();
    }

    fn availability_suggestions(&self) -> Vec<NaiveDateTime> {
        if self.availability_rows.is_empty()
            || self
                .availability_rows
                .iter()
                .any(|row| row.has_error || row.slots.is_empty())
        {
            return Vec::new();
        }
        let Some(day) = parse_schedule_date(&self.start_date) else {
            return Vec::new();
        };
        let duration = Self::parse_datetime(&self.start_date, &self.start_time, self.all_day)
            .zip(Self::parse_datetime(
                &self.end_date,
                &self.end_time,
                self.all_day,
            ))
            .map(|(start, end)| (end - start).num_minutes().max(30) as usize)
            .unwrap_or(30);
        find_free_availability_suggestions(day, &self.availability_rows, duration)
    }

    fn toolbar_selector(
        &self,
        label: String,
        current: String,
        choices: Vec<(String, String)>,
        kind: &'static str,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let t = self.theme;
        let open = match kind {
            "repeat" => self.repeat_menu_open,
            "show_as" => self.show_as_menu_open,
            "category" => self.category_menu_open,
            _ => self.reminder_menu_open,
        };
        div()
            .relative()
            .flex_none()
            .child(
                div()
                    .h(px(40.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(4.))
                    .text_size(px(14.))
                    .text_color(rgb(t.color_rgb("appText")))
                    .hover(|style| style.bg(t.color("surface2")))
                    .cursor_pointer()
                    .id(format!("schedule-selector-{kind}-trigger"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.saving {
                            match kind {
                                "repeat" => this.repeat_menu_open = !this.repeat_menu_open,
                                "show_as" => this.show_as_menu_open = !this.show_as_menu_open,
                                "category" => this.category_menu_open = !this.category_menu_open,
                                _ => this.reminder_menu_open = !this.reminder_menu_open,
                            }
                            cx.notify();
                        }
                    }))
                    .child(label)
                    .child(fluent_icon("ChevronDownRegular", "muted", 12.)),
            )
            .child(if open {
                div()
                    .absolute()
                    .top(px(42.))
                    .left(px(0.))
                    .min_w(px(184.))
                    .flex()
                    .flex_col()
                    .p(px(4.))
                    .id(format!("schedule-selector-{kind}-list"))
                    .max_h(px(320.))
                    .overflow_y_scroll()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(t.line))
                    .bg(rgb(t.surface))
                    .shadow(crate::ui::shared::floating_surface_shadow())
                    .children(choices.into_iter().map(|(value, option_label)| {
                        let selected = current == value;
                        div()
                            .h(px(34.))
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .rounded(px(4.))
                            .text_size(px(13.))
                            .text_color(rgb(t.color_rgb("appText")))
                            .bg(rgb(if selected { t.surface2 } else { t.surface }))
                            .hover(|style| style.bg(t.color("surface2")))
                            .cursor_pointer()
                            .id(format!("schedule-selector-{kind}-option-{value}"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.saving {
                                    match kind {
                                        "repeat" => {
                                            this.repeat_rule = value.clone();
                                            this.repeat_menu_open = false;
                                        }
                                        "show_as" => {
                                            this.show_as = value.clone();
                                            this.show_as_menu_open = false;
                                        }
                                        "category" => {
                                            this.category = value.clone();
                                            this.category_menu_open = false;
                                        }
                                        _ => {
                                            this.reminder_minutes = value.parse().unwrap_or(15);
                                            this.reminder_menu_open = false;
                                        }
                                    }
                                    cx.notify();
                                }
                            }))
                            .child(option_label)
                    }))
                    .into_any_element()
            } else {
                div().into_any_element()
            })
    }
}

impl ScheduleMeetingDialog {
    fn toggle_time_picker(&mut self, target: &'static str, cx: &mut Context<Self>) {
        if self.open_time_picker == target {
            self.open_time_picker.clear();
        } else {
            self.open_time_picker = target.into();
        }
        cx.notify();
    }

    fn select_scheduled_time(
        &mut self,
        target: &'static str,
        minute: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(start) = Self::parse_datetime(&self.start_date, &self.start_time, self.all_day)
        else {
            return;
        };
        let Some(end) = Self::parse_datetime(&self.end_date, &self.end_time, self.all_day) else {
            return;
        };
        let time = NaiveTime::from_hms_opt((minute / 60) as u32, (minute % 60) as u32, 0)
            .unwrap_or(NaiveTime::MIN);
        let next = if target == "start" {
            let duration = (end - start).num_minutes().max(15);
            let next_start = start.date().and_time(time);
            (next_start, next_start + chrono::Duration::minutes(duration))
        } else {
            let mut next_end = start.date().and_time(time);
            if next_end <= start {
                next_end += chrono::Duration::days(1);
            }
            (start, next_end)
        };
        self.all_day = false;
        self.write_event_interval(next.0, next.1);
        self.open_time_picker.clear();
        if next.0.date() != start.date() {
            self.request_availability_for_current_day(cx);
        }
        cx.notify();
    }

    fn time_picker_menu(&self, target: &'static str, cx: &mut Context<Self>) -> gpui::AnyElement {
        if self.open_time_picker != target {
            return div().into_any_element();
        }
        let t = self.theme;
        div()
            .absolute()
            .top(px(39.))
            .left(px(0.))
            .w(px(118.))
            .max_h(px(320.))
            .flex()
            .flex_col()
            .p(px(4.))
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(t.line))
            .bg(rgb(t.surface))
            .shadow(crate::ui::shared::floating_surface_shadow())
            .id(format!("schedule-assistant-time-{target}-menu"))
            .overflow_y_scroll()
            .on_click(|_, _, cx| cx.stop_propagation())
            .children((0..48usize).map(|index| {
                let minute = index * 30;
                let label = format!("{:02}:{:02}", minute / 60, minute % 60);
                let current = if target == "start" {
                    self.start_time == label
                } else {
                    self.end_time == label
                };
                div()
                    .h(px(30.))
                    .flex_none()
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .rounded(px(4.))
                    .bg(rgb(if current { t.surface2 } else { t.surface }))
                    .text_size(px(12.))
                    .hover(|style| style.bg(t.color("surface2")))
                    .cursor_pointer()
                    .id(format!("schedule-assistant-time-{target}-{minute}"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.saving {
                            this.select_scheduled_time(target, minute, cx);
                        }
                    }))
                    .child(label)
            }))
            .into_any_element()
    }

    fn scheduling_assistant_content(&self, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let locale = self.locale;
        let selected_day =
            parse_schedule_date(&self.start_date).unwrap_or_else(|| Local::now().date_naive());
        let event_start = Self::parse_datetime(&self.start_date, &self.start_time, self.all_day);
        let event_end = Self::parse_datetime(&self.end_date, &self.end_time, self.all_day);
        let duration_minutes = event_start
            .zip(event_end)
            .map(|(start, end)| (end - start).num_minutes().max(30) as usize)
            .unwrap_or(30);
        let selected_start = event_start.unwrap_or_else(|| selected_day.and_time(NaiveTime::MIN));
        let selected_end = event_end.unwrap_or(selected_start + chrono::Duration::minutes(30));
        let day_start = selected_day.and_time(NaiveTime::MIN);
        let slot_width = 30.;
        let row_height = 48.;
        let suggestions = self.availability_suggestions();
        let addresses = self.guest_addresses();

        let date_controls = div()
            .h(px(56.))
            .flex_none()
            .px(px(14.))
            .flex()
            .items_center()
            .gap(px(8.))
            .bg(rgb(t.surface2))
            .child(
                div()
                    .relative()
                    .h(px(36.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(5.))
                    .hover(|style| style.bg(t.color("surface3")))
                    .cursor_pointer()
                    .id("schedule-assistant-date-previous")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.availability_loading && !this.saving {
                            this.move_scheduled_day(-1, cx);
                        }
                    }))
                    .child(fluent_icon("ChevronLeftRegular", "appText", 16.))
                    .child(
                        div()
                            .min_w(px(145.))
                            .text_size(px(14.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(compact_schedule_date(locale, &self.start_date)),
                    ),
            )
            .child(
                div()
                    .size(px(34.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .hover(|style| style.bg(t.color("surface3")))
                    .cursor_pointer()
                    .id("schedule-assistant-date-next")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.availability_loading && !this.saving {
                            this.move_scheduled_day(1, cx);
                        }
                    }))
                    .child(fluent_icon("ChevronRightRegular", "appText", 16.)),
            )
            .child(div().w(px(1.)).h(px(28.)).mx(px(4.)).bg(rgb(t.line)))
            .child(
                div()
                    .relative()
                    .h(px(36.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .rounded(px(5.))
                    .hover(|style| style.bg(t.color("surface3")))
                    .cursor_pointer()
                    .id("schedule-assistant-start-time")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.saving {
                            this.toggle_time_picker("start", cx);
                        }
                    }))
                    .child(fluent_icon("ClockRegular", "muted", 16.))
                    .child(self.start_time.clone())
                    .child(fluent_icon("ChevronDownRegular", "muted", 12.))
                    .child(self.time_picker_menu("start", cx)),
            )
            .child(div().text_size(px(13.)).text_color(rgb(t.muted)).child(tr(
                self.locale,
                "calendar-attendance.until",
                "até",
            )))
            .child(
                div()
                    .relative()
                    .h(px(36.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .rounded(px(5.))
                    .hover(|style| style.bg(t.color("surface3")))
                    .cursor_pointer()
                    .id("schedule-assistant-end-time")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.saving {
                            this.toggle_time_picker("end", cx);
                        }
                    }))
                    .child(self.end_time.clone())
                    .child(fluent_icon("ChevronDownRegular", "muted", 12.))
                    .child(self.time_picker_menu("end", cx)),
            )
            .child(div().flex_grow(1.))
            .child(
                div()
                    .h(px(34.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(5.))
                    .text_size(px(13.))
                    .text_color(rgb(t.muted))
                    .child(fluent_icon("GlobeRegular", "brand", 16.))
                    .child(tr(
                        self.locale,
                        "schedule-meeting.calendarTimeZone",
                        "Fuso da agenda",
                    )),
            )
            .child(
                div()
                    .h(px(34.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(5.))
                    .text_size(px(13.))
                    .text_color(rgb(t.color_rgb("appText")))
                    .hover(|style| style.bg(t.color("surface3")))
                    .cursor_pointer()
                    .id("schedule-assistant-all-day")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.saving {
                            this.all_day = !this.all_day;
                            if this.all_day {
                                this.start_time = "00:00".into();
                                this.end_time = "00:00".into();
                                if let Some(start) = parse_schedule_date(&this.start_date) {
                                    this.end_date = (start + chrono::Duration::days(1))
                                        .format("%Y-%m-%d")
                                        .to_string();
                                }
                            } else {
                                this.start_time = "09:00".into();
                                this.end_time = "09:30".into();
                                this.end_date = this.start_date.clone();
                            }
                            cx.notify();
                        }
                    }))
                    .child(tr(self.locale, "schedule-meeting.allDay", "Dia inteiro"))
                    .child(
                        div()
                            .w(px(34.))
                            .h(px(19.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .px(px(2.))
                            .rounded(px(20.))
                            .border_1()
                            .border_color(rgb(if self.all_day {
                                t.brand_bright
                            } else {
                                t.muted
                            }))
                            .bg(rgb(if self.all_day { t.brand } else { t.surface }))
                            .child(
                                div()
                                    .size(px(13.))
                                    .rounded_full()
                                    .bg(rgb(t.color_rgb("textOnAccent")))
                                    .when(self.all_day, |knob| knob.ml(px(15.))),
                            ),
                    ),
            );

        let mut participant_labels = Vec::new();
        for row in &self.availability_rows {
            let status = if row.has_error {
                tr(
                    self.locale,
                    "schedule-meeting.statusUnavailable",
                    "Indisponível para consulta",
                )
            } else if row.slots.is_empty() {
                tr(
                    self.locale,
                    "schedule-meeting.statusNoData",
                    "Sem dados de disponibilidade",
                )
            } else {
                tr(
                    self.locale,
                    "schedule-meeting.statusChecked",
                    "Agenda consultada",
                )
            };
            participant_labels.push(
                div()
                    .h(px(row_height))
                    .flex_none()
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .border_t_1()
                    .border_color(rgb(t.line))
                    .child(fluent_icon("PersonRegular", "muted", 19.))
                    .child(
                        div()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .max_w(px(205.))
                                    .text_size(px(12.))
                                    .text_ellipsis()
                                    .child(row.address.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgb(t.muted))
                                    .child(status),
                            ),
                    ),
            );
        }

        let mut timeline_hours = Vec::with_capacity(24);
        for hour in 0..24u32 {
            timeline_hours.push(
                div()
                    .w(px(slot_width * 2.))
                    .h(px(36.))
                    .flex_none()
                    .pl(px(5.))
                    .flex()
                    .items_center()
                    .border_l_1()
                    .border_color(rgb(t.line))
                    .text_size(px(11.))
                    .text_color(rgb(t.muted))
                    .child(format!("{hour:02}:00")),
            );
        }

        let mut timeline_people = Vec::with_capacity(self.availability_rows.len());
        for row in &self.availability_rows {
            let mut slots = Vec::with_capacity(48);
            for slot_index in 0..48usize {
                let status = if row.has_error {
                    AvailabilityStatus::Unknown
                } else {
                    row.slots
                        .get(slot_index)
                        .copied()
                        .unwrap_or(AvailabilityStatus::Unknown)
                };
                let slot_start = day_start + chrono::Duration::minutes((slot_index * 30) as i64);
                let slot_end = slot_start + chrono::Duration::minutes(30);
                let is_selected = slot_start < selected_end && slot_end > selected_start;
                let background = match status {
                    AvailabilityStatus::Free => t.color_rgb("calendarEventFreeFill"),
                    AvailabilityStatus::WorkingElsewhere => {
                        t.color_rgb("calendarEventWorkingElsewhereFill")
                    }
                    AvailabilityStatus::Tentative => t.color_rgb("calendarEventTentativeFill"),
                    AvailabilityStatus::Busy => t.color_rgb("calendarEventBusyFill"),
                    AvailabilityStatus::OutOfOffice => t.color_rgb("calendarEventOutOfOfficeFill"),
                    AvailabilityStatus::Unknown => t.muted2,
                };
                let border = if is_selected {
                    t.brand_bright
                } else {
                    t.color_rgb("appBg")
                };
                let outside_working_hours = row
                    .working_slots
                    .get(slot_index)
                    .is_some_and(|slot| *slot == Some(false));
                let slot_id = format!("schedule-assistant-slot-{}-{slot_index}", row.address);
                slots.push(
                    div()
                        .w(px(slot_width))
                        .h(px(row_height - 10.))
                        .flex_none()
                        .border_1()
                        .border_color(rgb(border))
                        .rounded(px(2.))
                        .bg(rgb(background))
                        .when(is_selected, |cell| cell.opacity(0.95))
                        .when(status == AvailabilityStatus::Unknown, |cell| {
                            cell.opacity(0.38)
                        })
                        .when(outside_working_hours, |cell| cell.opacity(0.45))
                        .cursor_pointer()
                        .id(slot_id)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.saving {
                                this.select_timeline_slot(slot_index, cx);
                            }
                        })),
                );
            }
            timeline_people.push(
                div()
                    .h(px(row_height))
                    .flex_none()
                    .flex()
                    .items_center()
                    .border_t_1()
                    .border_color(rgb(t.line))
                    .children(slots),
            );
        }

        let mut legend = div()
            .h(px(42.))
            .flex_none()
            .items_center()
            .gap(px(20.))
            .px(px(14.))
            .border_t_1()
            .border_color(rgb(t.line));
        for (label, color) in [
            (
                tr(self.locale, "calendar-menu.free", "Livre"),
                t.color_rgb("calendarEventFreeFill"),
            ),
            (
                tr(
                    self.locale,
                    "calendar-header.workingElsewhere",
                    "Trabalhando em outro local",
                ),
                t.color_rgb("calendarEventWorkingElsewhereFill"),
            ),
            (
                tr(self.locale, "calendar-menu.tentative", "Provisório"),
                t.color_rgb("calendarEventTentativeFill"),
            ),
            (
                tr(self.locale, "calendar-menu.busy", "Ocupado"),
                t.color_rgb("calendarEventBusyFill"),
            ),
            (
                tr(self.locale, "calendar-menu.oof", "Ausente"),
                t.color_rgb("calendarEventOutOfOfficeFill"),
            ),
            (
                tr(
                    self.locale,
                    "schedule-meeting.statusUnknown",
                    "Desconhecido",
                ),
                t.muted2,
            ),
            (
                tr(
                    self.locale,
                    "schedule-meeting.outsideWorkingHours",
                    "Fora do expediente",
                ),
                t.color_rgb("appBg"),
            ),
        ] {
            legend = legend.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(11.))
                    .text_color(rgb(t.muted))
                    .child(div().w(px(9.)).h(px(16.)).bg(rgb(color)))
                    .child(label),
            );
        }

        let mut suggestion_list = div()
            .min_h(px(52.))
            .flex_none()
            .px(px(12.))
            .py(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .border_t_1()
            .border_color(rgb(t.line))
            .child(
                div()
                    .mr(px(4.))
                    .flex_none()
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(tr(
                        self.locale,
                        "schedule-meeting.localSuggestions",
                        "Sugestões locais · disponibilidade consultada",
                    )),
            );
        if self.availability_loading {
            suggestion_list =
                suggestion_list.child(div().text_size(px(12.)).text_color(rgb(t.muted)).child(tr(
                    self.locale,
                    "schedule-meeting.checkingParticipants",
                    "Consultando as agendas dos participantes…",
                )));
        } else if !self.availability_issue.is_empty() {
            suggestion_list = suggestion_list.child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(t.danger))
                    .child(self.availability_issue.clone()),
            );
        } else if self.availability_rows.is_empty() {
            suggestion_list =
                suggestion_list.child(div().text_size(px(12.)).text_color(rgb(t.muted)).child(
                    if addresses.is_empty() {
                        tr(
                            self.locale,
                            "schedule-meeting.addGuestsForAvailability",
                            "Adicione participantes para consultar a disponibilidade.",
                        )
                        .to_string()
                    } else {
                        tr(
                            self.locale,
                            "schedule-meeting.noDataForDay",
                            "Não há dados de disponibilidade para este dia.",
                        )
                        .to_string()
                    },
                ));
        } else if suggestions.is_empty() {
            suggestion_list =
                suggestion_list.child(div().text_size(px(12.)).text_color(rgb(t.muted)).child(tr(
                    self.locale,
                    "schedule-meeting.noFreeSlot",
                    "Não encontramos um intervalo livre para esta duração.",
                )));
        } else {
            for suggestion in suggestions {
                let label = suggestion.format("%H:%M").to_string();
                let duration = duration_minutes.to_string();
                suggestion_list = suggestion_list.child(
                    div()
                        .h(px(30.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .rounded(px(5.))
                        .border_1()
                        .border_color(rgb(t.brand_bright))
                        .bg(rgb(t.color_rgb("surface3")))
                        .text_size(px(12.))
                        .text_color(rgb(t.color_rgb("appText")))
                        .hover(|style| style.bg(t.color("surface2")))
                        .cursor_pointer()
                        .id(format!("schedule-assistant-suggestion-{label}"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.saving {
                                this.select_suggestion(suggestion, cx);
                            }
                        }))
                        .child(tr_args(
                            self.locale,
                            "schedule-meeting.durationMinutes",
                            "{time} · {duration} min",
                            [("time", label.as_str()), ("duration", duration.as_str())],
                        )),
                );
            }
        }

        let timeline = div()
            .flex_grow(1.)
            .min_h(px(0.))
            .flex()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(t.line))
            .bg(rgb(t.surface2))
            .child(
                div()
                    .w(px(252.))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .border_r_1()
                    .border_color(rgb(t.line))
                    .child(
                        div()
                            .h(px(76.))
                            .flex_none()
                            .px(px(12.))
                            .flex()
                            .flex_col()
                            .justify_center()
                            .gap(px(7.))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(tr(
                                        self.locale,
                                        "calendar-dialog.attendees",
                                        "Participantes",
                                    )),
                            )
                            .child(div().text_size(px(11.)).text_color(rgb(t.muted)).child(tr(
                                self.locale,
                                "schedule-meeting.requiredParticipants",
                                "Necessários",
                            ))),
                    )
                    .children(participant_labels),
            )
            .child(
                div()
                    .flex_grow(1.)
                    .min_w(px(0.))
                    .id("schedule-assistant-timeline-scroll")
                    .overflow_x_scroll()
                    .child(
                        div()
                            .w(px(slot_width * 48.))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .h(px(40.))
                                    .flex_none()
                                    .px(px(8.))
                                    .flex()
                                    .items_center()
                                    .border_b_1()
                                    .border_color(rgb(t.line))
                                    .text_size(px(13.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(t.brand_bright))
                                    .child(compact_schedule_date(locale, &self.start_date)),
                            )
                            .child(
                                div()
                                    .h(px(36.))
                                    .flex_none()
                                    .flex()
                                    .border_b_1()
                                    .border_color(rgb(t.line))
                                    .children(timeline_hours),
                            )
                            .children(timeline_people),
                    ),
            );

        div()
            .flex_grow(1.)
            .min_h(px(0.))
            .px(px(16.))
            .pb(px(12.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(date_controls)
            .child(timeline)
            .child(suggestion_list)
            .child(legend)
    }
}

impl Focusable for ScheduleMeetingDialog {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn availability_time(item: &Value, edge: &str) -> String {
    let Some(value) = item
        .get(edge)
        .and_then(|value| value.get("dateTime"))
        .and_then(Value::as_str)
    else {
        return String::new();
    };

    DateTime::parse_from_rfc3339(value)
        .map(|date| date.with_timezone(&Local).format("%H:%M").to_string())
        .unwrap_or_else(|_| value.get(11..16).unwrap_or_default().to_owned())
}

fn parse_schedule_date(value: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .or_else(|_| NaiveDate::parse_from_str(value, "%d/%m/%Y"))
        .ok()
}

fn valid_attendee_address(value: &str) -> bool {
    value.len() <= 254
        && !value.contains('<')
        && !value.contains('>')
        && !value.chars().any(char::is_whitespace)
        && {
            let mut parts = value.split('@');
            matches!((parts.next(), parts.next(), parts.next()), (Some(local), Some(domain), None) if !local.is_empty() && domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.'))
        }
}

fn parse_schedule_local_datetime(value: &Value) -> Option<NaiveDateTime> {
    let value = value.as_str()?;
    NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S%.f")
        .or_else(|_| NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S"))
        .ok()
}

fn overlay_working_elsewhere_slots(
    day: NaiveDate,
    slots: &mut [AvailabilityStatus],
    items: &[Value],
) {
    let day_start = day.and_time(NaiveTime::MIN);
    for item in items {
        if !item
            .get("status")
            .and_then(Value::as_str)
            .is_some_and(|status| status.eq_ignore_ascii_case("workingElsewhere"))
        {
            continue;
        }
        let (Some(start), Some(end)) = (
            item.get("start")
                .and_then(|edge| edge.get("dateTime"))
                .and_then(parse_schedule_local_datetime),
            item.get("end")
                .and_then(|edge| edge.get("dateTime"))
                .and_then(parse_schedule_local_datetime),
        ) else {
            continue;
        };
        for (index, slot) in slots.iter_mut().enumerate().take(48) {
            let slot_start = day_start + chrono::Duration::minutes((index * 30) as i64);
            let slot_end = slot_start + chrono::Duration::minutes(30);
            if *slot == AvailabilityStatus::Free && slot_start < end && slot_end > start {
                *slot = AvailabilityStatus::WorkingElsewhere;
            }
        }
    }
}

fn find_free_availability_suggestions(
    day: NaiveDate,
    rows: &[ScheduleAvailabilityRow],
    duration_minutes: usize,
) -> Vec<NaiveDateTime> {
    if rows.is_empty() || rows.iter().any(|row| row.has_error || row.slots.is_empty()) {
        return Vec::new();
    }
    let slot_count = duration_minutes.max(30).div_ceil(30).min(48);
    let slots_available = rows
        .iter()
        .map(|row| row.slots.len())
        .min()
        .unwrap_or(0)
        .min(48);
    if slot_count == 0 || slot_count > slots_available {
        return Vec::new();
    }

    let mut suggestions = Vec::new();
    for first in 0..=slots_available - slot_count {
        let start_minute = first * 30;
        let within_working_hours = rows.iter().all(|row| {
            // Some Graph calendars omit workingHours. In that case availabilityView
            // remains authoritative; when hours are present, respect every slot.
            if row.working_slots.is_empty() || row.working_slots.iter().all(Option::is_none) {
                return true;
            }
            (first..first + slot_count).all(|index| {
                row.working_slots
                    .get(index)
                    .is_some_and(|slot| *slot == Some(true))
            })
        });
        let all_available = rows.iter().all(|row| {
            !row.has_error
                && (first..first + slot_count)
                    .all(|index| row.slots.get(index).is_some_and(|slot| slot.is_available()))
        });
        if within_working_hours && all_available {
            suggestions.push(
                day.and_time(NaiveTime::MIN) + chrono::Duration::minutes(start_minute as i64),
            );
            if suggestions.len() == 5 {
                break;
            }
        }
    }
    suggestions
}

fn display_schedule_date(value: &str) -> String {
    parse_schedule_date(value)
        .map(|date| date.format("%d/%m/%Y").to_string())
        .unwrap_or_else(|| value.to_owned())
}

fn api_schedule_date(value: &str) -> String {
    parse_schedule_date(value)
        .map(|date| date.format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| value.to_owned())
}

fn compact_schedule_date(locale: Locale, value: &str) -> String {
    let Some(date) = parse_schedule_date(value) else {
        return value.to_owned();
    };
    let weekday = calendar_weekday(locale, date.weekday().num_days_from_sunday() as usize, true);
    let month = calendar_month(locale, date.month(), true);
    let day = date.day().to_string();
    let year = date.year().to_string();
    tr_args(
        locale,
        "calendar.date.compactScheduleFormat",
        "{weekday}, {month} {day}, {year}",
        [
            ("weekday", weekday),
            ("day", day.as_str()),
            ("month", month),
            ("year", year.as_str()),
        ],
    )
    .to_string()
}

fn schedule_show_as_label(locale: Locale, show_as: &str) -> String {
    match show_as {
        "free" => tr(locale, "schedule-meeting.showAsFree", "Livre").to_string(),
        "tentative" => tr(locale, "schedule-meeting.showAsTentative", "Provisório").to_string(),
        "oof" | "outOfOffice" => tr(locale, "schedule-meeting.showAsOof", "Ausente").to_string(),
        "workingElsewhere" => tr(
            locale,
            "schedule-meeting.showAsElsewhere",
            "Trabalhando em outro local",
        )
        .to_string(),
        _ => tr(locale, "schedule-meeting.showAsBusy", "Ocupado").to_string(),
    }
}

fn schedule_repeat_label(locale: Locale, repeat_rule: &str) -> String {
    match repeat_rule {
        "daily" => tr(locale, "schedule-meeting.repeatDaily", "Diariamente").to_string(),
        "weekly" => tr(locale, "schedule-meeting.repeatWeekly", "Semanalmente").to_string(),
        "monthly" => tr(locale, "schedule-meeting.repeatMonthly", "Mensalmente").to_string(),
        _ => tr(locale, "schedule-meeting.repeatNone", "Does not repeat").to_string(),
    }
}

impl Render for ScheduleMeetingDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope(
            "ui.calendar.schedule_meeting_dialog.ScheduleMeetingDialog",
        );
        let t = self.theme;
        let locale = self.locale;
        if !self.visible {
            if self.was_visible {
                if let Some(previous) = self.previous_focus.take()
                    && self.focus_handle.contains_focused(window, cx)
                {
                    window.focus(&previous, cx);
                }
                self.was_visible = false;
            }
            return div().size_0();
        }
        if !self.was_visible {
            self.previous_focus = window.focused(cx);
            self.was_visible = true;
        }

        let weak_self = cx.entity().downgrade();
        let submit_parent = weak_self.clone();
        if self.title_input.is_none() {
            self.title_input = Some(Self::new_text_field(
                cx,
                weak_self.clone(),
                submit_parent.clone(),
                t,
                locale,
                "title",
                "calendar-page.eventTitlePlaceholder",
                "Adicionar título",
                self.title_draft.clone(),
                None,
            ));
        }
        if self.start_date_input.is_none() {
            self.start_date_input = Some(Self::new_text_field(
                cx,
                weak_self.clone(),
                submit_parent.clone(),
                t,
                locale,
                "start_date",
                "calendar-page.scheduleDate",
                "DD/MM/AAAA",
                display_schedule_date(&self.start_date),
                Some("99/99/9999"),
            ));
        }
        if self.start_time_input.is_none() {
            self.start_time_input = Some(Self::new_text_field(
                cx,
                weak_self.clone(),
                submit_parent.clone(),
                t,
                locale,
                "start_time",
                "schedule-meeting.time",
                "HH:MM",
                self.start_time.clone(),
                Some("99:99"),
            ));
        }
        if self.end_date_input.is_none() {
            self.end_date_input = Some(Self::new_text_field(
                cx,
                weak_self.clone(),
                submit_parent.clone(),
                t,
                locale,
                "end_date",
                "calendar-page.scheduleDate",
                "DD/MM/AAAA",
                display_schedule_date(&self.end_date),
                Some("99/99/9999"),
            ));
        }
        if self.end_time_input.is_none() {
            self.end_time_input = Some(Self::new_text_field(
                cx,
                weak_self.clone(),
                submit_parent.clone(),
                t,
                locale,
                "end_time",
                "schedule-meeting.time",
                "HH:MM",
                self.end_time.clone(),
                Some("99:99"),
            ));
        }
        if self.guests_input.is_none() {
            self.guests_input = Some(Self::new_text_field(
                cx,
                weak_self.clone(),
                submit_parent.clone(),
                t,
                locale,
                "guest_entry",
                "schedule-meeting.guestsPlaceholder",
                "Pesquisar pessoas ou digitar um e-mail",
                self.guest_entry.clone(),
                None,
            ));
        }
        if self.location_input.is_none() {
            self.location_input = Some(Self::new_text_field(
                cx,
                weak_self.clone(),
                submit_parent.clone(),
                t,
                locale,
                "location",
                "schedule-meeting.locationPlaceholder",
                "Adicionar uma sala ou local",
                self.location.clone(),
                None,
            ));
        }
        if self.description_input.is_none() {
            let change_weak = weak_self.clone();
            let initial_description = self.description.clone();
            self.description_input = Some(cx.new(|area_cx| {
                TeamTextArea::new(
                    area_cx,
                    t,
                    locale,
                    "schedule-meeting.descriptionPlaceholder",
                    "Adicione uma agenda ou detalhes sobre este evento",
                    initial_description,
                    720.,
                    360.,
                    rgb(t.surface),
                    t.line,
                    move |text, app| {
                        if let Some(view) = change_weak.upgrade() {
                            let _ = view.update(app, |this, cx| {
                                if this.description != text {
                                    this.description = text;
                                    cx.notify();
                                }
                            });
                        }
                    },
                )
                .with_id("schedule-meeting-description")
            }));
        }

        let title_input = self.title_input.as_ref().unwrap().clone();
        let start_date_input = self.start_date_input.as_ref().unwrap().clone();
        let start_time_input = self.start_time_input.as_ref().unwrap().clone();
        let end_date_input = self.end_date_input.as_ref().unwrap().clone();
        let end_time_input = self.end_time_input.as_ref().unwrap().clone();
        let guests_input = self.guests_input.as_ref().unwrap().clone();
        let location_input = self.location_input.as_ref().unwrap().clone();
        let description_input = self.description_input.as_ref().unwrap().clone();
        let saving = self.saving;
        let title = self.title_draft.clone();
        let start_date = display_schedule_date(&self.start_date);
        let end_date = display_schedule_date(&self.end_date);
        let start_time = self.start_time.clone();
        let end_time = self.end_time.clone();
        let guests = self.guest_entry.clone();
        let location = self.location.clone();
        let description = self.description.clone();
        let modal_width = (window.bounds().size.width * 0.88).min(px(1560.));
        let modal_height = window.bounds().size.height - px(32.);
        let textarea_width = (modal_width.as_f32() * 0.62 - 80.).clamp(240., 900.);
        let textarea_height = (modal_height.as_f32() - 390.).max(240.);

        title_input.update(cx, |field, field_cx| {
            field.set_theme_locale(t, locale, field_cx);
            field.set_colors(rgb(t.surface2), t.line, field_cx);
            field.set_text(title, field_cx);
            field.configure(
                !saving,
                None,
                Some(
                    tr(
                        locale,
                        "calendar-page.eventTitlePlaceholder",
                        "Adicionar título",
                    )
                    .to_string(),
                ),
                field_cx,
            );
        });
        start_date_input.update(cx, |field, field_cx| {
            field.set_theme_locale(t, locale, field_cx);
            field.set_colors(rgb(t.surface2), t.line, field_cx);
            field.set_text(start_date, field_cx);
            field.configure(!saving, None, Some("DD/MM/AAAA".into()), field_cx);
        });
        start_time_input.update(cx, |field, field_cx| {
            field.set_theme_locale(t, locale, field_cx);
            field.set_colors(rgb(t.surface2), t.line, field_cx);
            field.set_text(start_time, field_cx);
            field.configure(!saving, None, Some("HH:MM".into()), field_cx);
        });
        end_date_input.update(cx, |field, field_cx| {
            field.set_theme_locale(t, locale, field_cx);
            field.set_colors(rgb(t.surface2), t.line, field_cx);
            field.set_text(end_date, field_cx);
            field.configure(!saving, None, Some("DD/MM/AAAA".into()), field_cx);
        });
        end_time_input.update(cx, |field, field_cx| {
            field.set_theme_locale(t, locale, field_cx);
            field.set_colors(rgb(t.surface2), t.line, field_cx);
            field.set_text(end_time, field_cx);
            field.configure(!saving, None, Some("HH:MM".into()), field_cx);
        });
        guests_input.update(cx, |field, field_cx| {
            field.set_theme_locale(t, locale, field_cx);
            field.set_colors(rgb(t.surface2), t.line, field_cx);
            field.set_text(guests, field_cx);
            field.configure(
                !saving,
                None,
                Some(
                    tr(
                        locale,
                        "schedule-meeting.guestsPlaceholder",
                        "Pesquisar pessoas ou digitar um e-mail",
                    )
                    .to_string(),
                ),
                field_cx,
            );
        });
        location_input.update(cx, |field, field_cx| {
            field.set_theme_locale(t, locale, field_cx);
            field.set_colors(rgb(t.surface2), t.line, field_cx);
            field.set_text(location, field_cx);
            field.configure(
                !saving,
                None,
                Some(
                    tr(
                        locale,
                        "schedule-meeting.locationPlaceholder",
                        "Adicionar uma sala ou local",
                    )
                    .to_string(),
                ),
                field_cx,
            );
        });
        description_input.update(cx, |area, area_cx| {
            area.set_theme_locale(t, locale, area_cx);
            area.set_colors(rgb(t.surface2), t.line, area_cx);
            area.set_text(description, area_cx);
            area.configure_placeholder(
                tr(
                    locale,
                    "schedule-meeting.descriptionPlaceholder",
                    "Adicione uma agenda ou detalhes sobre este evento",
                )
                .to_string(),
                area_cx,
            );
            area.configure_metrics(14., 20., 12., 12., area_cx);
            area.configure_size(textarea_width, textarea_height, area_cx);
            area.configure_enabled(
                !saving && (!self.is_editing() || !self.is_online_meeting),
                area_cx,
            );
        });
        if self.focus_on_open {
            window.focus(&title_input.read(cx).focus_handle(), cx);
            self.focus_on_open = false;
        }

        let valid = self.valid_draft();
        let is_editing = self.is_editing();
        let guests_visible = !is_editing;
        let committed_guests = self.committed_guest_addresses();
        let start_hour = NaiveTime::parse_from_str(&self.start_time, "%H:%M")
            .map(|time| time.hour())
            .unwrap_or(9);
        let timeline_start = start_hour.saturating_sub(8);
        let event_start_minute = NaiveTime::parse_from_str(&self.start_time, "%H:%M")
            .map(|time| time.hour() * 60 + time.minute())
            .unwrap_or(timeline_start * 60);
        let event_end_minute = NaiveTime::parse_from_str(&self.end_time, "%H:%M")
            .map(|time| time.hour() * 60 + time.minute())
            .unwrap_or(event_start_minute + 30);
        let event_top =
            ((event_start_minute.saturating_sub(timeline_start * 60)) as f32 / 60.) * 58.;
        let event_height = if self.all_day {
            58.
        } else {
            (((event_end_minute.saturating_sub(event_start_minute).max(15)) as f32 / 60.) * 58.)
                .max(24.)
        };
        let date_heading = compact_schedule_date(locale, &self.start_date);
        let title_line = if is_editing {
            format!(
                "{} — {}",
                self.editing_title,
                tr(
                    locale,
                    "calendar.eventPopover.instance",
                    "Instância do evento"
                )
            )
        } else {
            format!(
                "{} {}",
                tr(locale, "calendar-create.new", "Novo"),
                tr(locale, "calendar-create.event", "evento"),
            )
        };
        let reminder_label = match self.reminder_minutes {
            -1 => tr(locale, "schedule-meeting.off", "Sem lembrete").to_string(),
            0 => tr(locale, "schedule-meeting.atTime", "No horário").to_string(),
            value => format!(
                "{value} {}",
                tr(locale, "schedule-meeting.before", "min antes")
            ),
        };
        let show_as_label = schedule_show_as_label(locale, &self.show_as);
        let repeat_label = if self.repeat_rule == "none" {
            tr(locale, "schedule-meeting.repeat", "Série").to_string()
        } else {
            schedule_repeat_label(locale, &self.repeat_rule)
        };
        let category_label = if self.category.is_empty() {
            tr(locale, "schedule-meeting.category", "Categoria").to_string()
        } else {
            self.category.clone()
        };
        let toolbar_repeat = self.toolbar_selector(
            repeat_label,
            self.repeat_rule.clone(),
            vec![
                (
                    "none".into(),
                    tr(locale, "schedule-meeting.repeatNone", "Não repetir").into(),
                ),
                (
                    "daily".into(),
                    tr(locale, "schedule-meeting.repeatDaily", "Diariamente").into(),
                ),
                (
                    "weekly".into(),
                    tr(locale, "schedule-meeting.repeatWeekly", "Semanalmente").into(),
                ),
                (
                    "monthly".into(),
                    tr(locale, "schedule-meeting.repeatMonthly", "Mensalmente").into(),
                ),
            ],
            "repeat",
            cx,
        );
        let toolbar_show_as = self.toolbar_selector(
            show_as_label,
            self.show_as.clone(),
            vec![
                (
                    "free".into(),
                    tr(locale, "schedule-meeting.showAsFree", "Livre").into(),
                ),
                (
                    "tentative".into(),
                    tr(locale, "schedule-meeting.showAsTentative", "Provisório").into(),
                ),
                (
                    "busy".into(),
                    tr(locale, "schedule-meeting.showAsBusy", "Ocupado").into(),
                ),
                (
                    "oof".into(),
                    tr(locale, "schedule-meeting.showAsOof", "Ausente").into(),
                ),
                (
                    "workingElsewhere".into(),
                    tr(
                        locale,
                        "schedule-meeting.showAsElsewhere",
                        "Trabalhando em outro local",
                    )
                    .into(),
                ),
            ],
            "show_as",
            cx,
        );
        let toolbar_reminder = self.toolbar_selector(
            reminder_label,
            self.reminder_minutes.to_string(),
            vec![
                (
                    "-1".into(),
                    tr(locale, "schedule-meeting.off", "Sem lembrete").into(),
                ),
                (
                    "0".into(),
                    tr(locale, "schedule-meeting.atTime", "No horário").into(),
                ),
                ("5".into(), "5 min antes".into()),
                ("10".into(), "10 min antes".into()),
                ("15".into(), "15 min antes".into()),
                ("30".into(), "30 min antes".into()),
                ("60".into(), "1 hora antes".into()),
            ],
            "reminder",
            cx,
        );
        let mut category_options = vec![(
            String::new(),
            tr(locale, "schedule-meeting.noCategory", "Sem categoria").to_string(),
        )];
        category_options.extend(
            self.available_categories
                .iter()
                .map(|name| (name.clone(), name.clone())),
        );
        if !self.category.is_empty()
            && !self
                .available_categories
                .iter()
                .any(|category| category == &self.category)
        {
            category_options.push((self.category.clone(), self.category.clone()));
        }
        let toolbar_category = self.toolbar_selector(
            category_label,
            self.category.clone(),
            category_options,
            "category",
            cx,
        );

        let title_icon_tone = if t.is_dark { "white" } else { "muted" };
        let title_focused = self
            .title_input
            .as_ref()
            .is_some_and(|field| field.read(cx).is_focused(window));
        let event_fields = div()
            .flex_none()
            .p(px(16.))
            .rounded(px(12.))
            .bg(t.color("surface2"))
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(58.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .border_b_2()
                    .border_color(rgb(if title_focused {
                        t.brand_bright
                    } else {
                        t.line
                    }))
                    .child(
                        div()
                            .size(px(40.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(rgb(t.line))
                            .child(fluent_icon("CalendarAddRegular", title_icon_tone, 22.)),
                    )
                    .child(div().flex_grow(1.).min_w(px(0.)).child(title_input.clone())),
            )
            .child(
                div()
                    .min_h(px(if committed_guests.is_empty() { 52. } else { 88. }))
                    .py(px(5.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .border_b_1()
                    .border_color(rgb(t.line))
                    .child(
                        div()
                            .w(px(40.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(fluent_icon("PeopleTeamRegular", "muted", 21.)),
                    )
                    .child(
                        div()
                            .flex_grow(1.)
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .justify_center()
                            .gap(px(3.))
                            .when(guests_visible && !committed_guests.is_empty(), |field| {
                                field.child(
                                    div()
                                        .h(px(26.))
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .gap(px(5.))
                                        .id("schedule-attendee-chips")
                                        .overflow_scroll()
                                        .children(committed_guests.iter().cloned().map(|email| {
                                            let remove_email = email.clone();
                                            div()
                                                .h(px(22.))
                                                .max_w(px(250.))
                                                .flex_none()
                                                .px(px(7.))
                                                .flex()
                                                .items_center()
                                                .gap(px(5.))
                                                .rounded(px(11.))
                                                .border_1()
                                                .border_color(rgb(t.line))
                                                .bg(t.color("surface3"))
                                                .text_size(px(11.))
                                                .text_color(rgb(t.color_rgb("appText")))
                                                .child(div().text_ellipsis().child(email))
                                                .child(
                                                    div()
                                                        .size(px(16.))
                                                        .flex_none()
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .rounded(px(8.))
                                                        .hover(|style| style.bg(t.color("surface")))
                                                        .cursor_pointer()
                                                        .id(format!("schedule-remove-attendee-{remove_email}"))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.remove_attendee_address(&remove_email);
                                                            cx.notify();
                                                        }))
                                                        .child("×"),
                                                )
                                        })),
                                )
                            })
                            .when(guests_visible, |field| {
                                field.child(
                                    div()
                                        .relative()
                                        .flex_grow(1.)
                                        .min_w(px(0.))
                                        .child(guests_input.clone())
                                        .child(self.attendee_picker_overlay(cx)),
                                )
                            })
                            .when(!guests_visible, |field| {
                                field.child(
                                    div()
                                        .h(px(34.))
                                        .flex()
                                        .items_center()
                                        .text_size(px(14.))
                                        .text_color(rgb(t.muted))
                                        .child(tr(
                                            locale,
                                            "schedule-meeting.keepAttendees",
                                            "Os convidados existentes serão mantidos.",
                                        )),
                                )
                            }),
                    )
                    .when(guests_visible, |row| {
                        row.child(
                            div()
                                .px(px(9.))
                                .py(px(6.))
                                .rounded(px(4.))
                                .text_size(px(12.))
                                .text_color(rgb(t.color_rgb("appText")))
                                .when(!self.valid_guest_list() || saving, |button| {
                                    button.opacity(0.45)
                                })
                                .hover(|style| style.bg(t.color("surface3")))
                                .cursor_pointer()
                                .id("schedule-availability-button")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if !this.saving && this.valid_guest_list() {
                                        this.open_scheduling_assistant(cx);
                                    }
                                }))
                                .child(tr(locale, "schedule-meeting.availability", "Agendador")),
                        )
                    }),
            )
            .child(
                div()
                    .h(px(52.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .border_b_1()
                    .border_color(rgb(t.line))
                    .child(
                        div()
                            .w(px(40.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(fluent_icon("ClockRegular", "muted", 21.)),
                    )
                    .child(
                        div()
                            .w(px(132.))
                            .flex_none()
                            .child(start_date_input.clone()),
                    )
                    .when(!self.all_day, |row| {
                        row.child(div().w(px(76.)).flex_none().child(start_time_input.clone()))
                    })
                    .child(div().px(px(6.)).text_color(rgb(t.muted)).child("–"))
                    .child(div().w(px(132.)).flex_none().child(end_date_input.clone()))
                    .when(!self.all_day, |row| {
                        row.child(div().w(px(76.)).flex_none().child(end_time_input.clone()))
                    })
                    .child(div().flex_grow(1.))
                    .child(
                        div()
                            .h(px(30.))
                            .px(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .rounded(px(4.))
                            .hover(|style| style.bg(t.color("surface3")))
                            .cursor_pointer()
                            .id("schedule-all-day-toggle")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !this.saving {
                                    if this.all_day {
                                        this.all_day = false;
                                        this.end_date = this.start_date.clone();
                                        this.start_time = "09:00".into();
                                        this.end_time = "09:30".into();
                                    } else {
                                        this.all_day = true;
                                        this.start_time = "00:00".into();
                                        this.end_time = "00:00".into();
                                        if let Some(start) = parse_schedule_date(&this.start_date) {
                                            this.start_date = start.format("%Y-%m-%d").to_string();
                                            this.end_date = (start + chrono::Duration::days(1))
                                                .format("%Y-%m-%d")
                                                .to_string();
                                        }
                                    }
                                    cx.notify();
                                }
                            }))
                            .child(
                                div()
                                    .size(px(14.))
                                    .rounded(px(3.))
                                    .border_1()
                                    .border_color(rgb(if self.all_day {
                                        t.brand_bright
                                    } else {
                                        t.muted
                                    }))
                                    .bg(if self.all_day {
                                        t.color("calendarPopoverAccent")
                                    } else {
                                        t.color("surface")
                                    }),
                            )
                            .child(tr(locale, "schedule-meeting.allDay", "Dia inteiro")),
                    ),
            )
            .child(
                div()
                    .h(px(52.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .border_b_1()
                    .border_color(rgb(t.line))
                    .child(
                        div()
                            .w(px(40.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(fluent_icon("LocationRegular", "muted", 21.)),
                    )
                    .child(
                        div()
                            .flex_grow(1.)
                            .min_w(px(0.))
                            .child(location_input.clone()),
                    ),
            )
            .child(
                div()
                    .h(px(54.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .w(px(40.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(fluent_icon("VideoRegular", "muted", 21.)),
                    )
                    .child(
                        div()
                            .w(px(46.))
                            .h(px(26.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .px(px(3.))
                            .rounded(px(20.))
                            .border_1()
                            .border_color(rgb(if self.is_online_meeting {
                                t.brand_bright
                            } else {
                                t.muted
                            }))
                            .bg(rgb(if self.is_online_meeting {
                                t.brand
                            } else {
                                t.surface
                            }))
                            .id("schedule-online-meeting-toggle")
                            .when(is_editing, |toggle| toggle.opacity(0.58))
                            .when(!is_editing, |toggle| {
                                toggle
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if !this.saving {
                                            this.is_online_meeting = !this.is_online_meeting;
                                            cx.notify();
                                        }
                                    }))
                            })
                            .child(
                                div()
                                    .size(px(20.))
                                    .rounded_full()
                                    .bg(rgb(t.color_rgb("textOnAccent")))
                                    .when(!self.is_online_meeting, |knob| knob.ml(px(18.)))
                                    .when(self.is_online_meeting, |knob| knob.ml(px(0.))),
                            ),
                    )
                    .child(tr(
                        locale,
                        "schedule-meeting.teamsMeeting",
                        "Reunião do Microsoft Teams",
                    )),
            );

        let mut timeline_rows = Vec::new();
        for offset in 0..10u32 {
            let hour = (timeline_start + offset) % 24;
            timeline_rows.push(
                div()
                    .h(px(58.))
                    .flex_none()
                    .flex()
                    .border_t_1()
                    .border_color(rgb(t.line))
                    .child(
                        div()
                            .w(px(48.))
                            .flex_none()
                            .pt(px(5.))
                            .text_size(px(12.))
                            .text_color(rgb(t.muted))
                            .child(format!("{hour:02}")),
                    )
                    .child(
                        div()
                            .relative()
                            .flex_grow(1.)
                            .border_l_1()
                            .border_color(rgb(t.line))
                            .child(if offset == 0 {
                                div()
                            } else {
                                div()
                                    .absolute()
                                    .left_0()
                                    .right_0()
                                    .top(px(28.))
                                    .border_t_1()
                                    .border_color(rgb(t.color_rgb("line")))
                                    .opacity(0.35)
                            }),
                    ),
            );
        }
        let timeline_event = div()
            .absolute()
            .left(px(48.))
            .right(px(0.))
            .top(px(event_top))
            .h(px(event_height))
            .px(px(10.))
            .py(px(5.))
            .rounded(px(4.))
            .bg(rgb(t.danger))
            .text_size(px(13.))
            .text_color(rgb(t.color_rgb("appBg")))
            .overflow_hidden()
            .child(if self.all_day {
                tr(locale, "schedule-meeting.allDay", "Dia inteiro").to_string()
            } else if self.title_draft.trim().is_empty() {
                format!("{} – {}", self.start_time, self.end_time)
            } else {
                format!(
                    "{}  {}–{}",
                    self.title_draft, self.start_time, self.end_time
                )
            });

        let mut root = div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::ui::shared::modal_backdrop_color(self.theme))
            .track_focus(&self.focus_handle)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if !this.saving {
                        this.visible = false;
                        this.dispatch(ScheduleMeetingAction::Cancel, cx);
                    }
                }),
            )
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key.as_str() == "escape" {
                    if this.reminder_menu_open
                        || this.show_as_menu_open
                        || this.category_menu_open
                        || this.repeat_menu_open
                    {
                        this.reminder_menu_open = false;
                        this.show_as_menu_open = false;
                        this.category_menu_open = false;
                        this.repeat_menu_open = false;
                        cx.notify();
                    } else if this.scheduling_assistant_open {
                        this.scheduling_assistant_open = false;
                        cx.notify();
                    } else if !this.saving {
                        this.visible = false;
                        this.dispatch(ScheduleMeetingAction::Cancel, cx);
                    }
                    cx.stop_propagation();
                }
            }));

        root = root.child(
            div()
                .w(modal_width)
                .h(modal_height)
                .max_h(window.bounds().size.height - px(32.))
                .flex()
                .flex_col()
                .rounded(px(crate::ui::shared::MODAL_RADIUS))
                .border_1()
                .border_color(rgb(crate::ui::shared::modal_border_color(t)))
                .bg(crate::ui::shared::modal_surface_color(t))
                .shadow(crate::ui::shared::modal_shadow(t))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .h(px(52.))
                        .flex_none()
                        .px(px(22.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .bg(rgb(t.color_rgb("meetingVideoSurface")))
                        .child(
                            div()
                                .text_size(px(18.))
                                .text_color(rgb(t.color_rgb("appText")))
                                .child(title_line),
                        )
                        .child(
                            div()
                                .size(px(38.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(4.))
                                .text_color(rgb(t.color_rgb("appText")))
                                .hover(|style| style.bg(t.color("surface2")))
                                .cursor_pointer()
                                .id("schedule-event-close")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if !this.saving {
                                        this.visible = false;
                                        this.dispatch(ScheduleMeetingAction::Cancel, cx);
                                    }
                                }))
                                .child(fluent_icon("DismissRegular", "appText", 18.)),
                        ),
                )
                .child(if self.scheduling_assistant_open {
                    div()
                        .h(px(44.))
                        .flex_none()
                        .mx(px(16.))
                        .mt(px(8.))
                        .mb(px(8.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .rounded(px(10.))
                        .bg(rgb(t.surface2))
                        .child(
                            div()
                                .h(px(38.))
                                .px(px(10.))
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .rounded(px(5.))
                                .hover(|style| style.bg(t.color("surface3")))
                                .cursor_pointer()
                                .id("schedule-assistant-back")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.scheduling_assistant_open = false;
                                    cx.notify();
                                }))
                                .child(fluent_icon("ArrowLeftRegular", "appText", 18.))
                                .child(tr(locale, "schedule-meeting.assistantBack", "Voltar")),
                        )
                        .child(div().w(px(1.)).h(px(26.)).bg(rgb(t.line)))
                        .child(
                            div()
                                .flex_grow(1.)
                                .text_size(px(14.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(tr(
                                    locale,
                                    "schedule-meeting.assistantTitle",
                                    "Agendador de disponibilidade",
                                )),
                        )
                        .child(
                            div()
                                .h(px(40.))
                                .px(px(18.))
                                .flex()
                                .items_center()
                                .gap(px(9.))
                                .rounded(px(5.))
                                .bg(rgb(if valid && !saving { t.brand } else { t.muted2 }))
                                .text_color(rgb(t.color_rgb("textOnAccent")))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .cursor_pointer()
                                .when(saving, |button| button.opacity(0.7))
                                .id("schedule-assistant-save")
                                .on_click(cx.listener(|this, _, _, cx| this.begin_schedule(cx)))
                                .child(fluent_icon("SaveRegular", "white", 18.))
                                .child(if saving {
                                    tr(locale, "schedule-meeting.scheduling", "Salvando…")
                                } else if is_editing {
                                    tr(locale, "schedule-meeting.saveChanges", "Salvar alterações")
                                } else {
                                    tr(locale, "schedule-meeting.save", "Salvar")
                                }),
                        )
                } else {
                    div()
                        .h(px(44.))
                        .flex_none()
                        .mx(px(16.))
                        .mt(px(8.))
                        .mb(px(8.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(3.))
                        .rounded(px(10.))
                        .bg(rgb(t.surface2))
                        .child(
                            div()
                                .h(px(40.))
                                .px(px(12.))
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .rounded(px(4.))
                                .border_1()
                                .border_color(rgb(t.line))
                                .text_size(px(14.))
                                .child(fluent_icon("CalendarRegular", "appText", 18.))
                                .child(tr(locale, "calendar-create.event", "Evento")),
                        )
                        .child(div().w(px(1.)).h(px(26.)).mx(px(3.)).bg(rgb(t.line)))
                        .child(toolbar_repeat)
                        .child(div().w(px(1.)).h(px(26.)).mx(px(3.)).bg(rgb(t.line)))
                        .child(toolbar_show_as)
                        .child(div().w(px(1.)).h(px(26.)).mx(px(3.)).bg(rgb(t.line)))
                        .child(toolbar_reminder)
                        .child(toolbar_category)
                        .child(div().w(px(1.)).h(px(26.)).mx(px(3.)).bg(rgb(t.line)))
                        .child(
                            div()
                                .h(px(40.))
                                .px(px(10.))
                                .flex()
                                .items_center()
                                .gap(px(7.))
                                .rounded(px(4.))
                                .text_size(px(14.))
                                .hover(|style| style.bg(t.color("surface3")))
                                .cursor_pointer()
                                .id("schedule-event-privacy-toggle")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if !this.saving {
                                        this.is_private = !this.is_private;
                                        cx.notify();
                                    }
                                }))
                                .child(fluent_icon(
                                    if self.is_private {
                                        "LockClosedRegular"
                                    } else {
                                        "LockOpenRegular"
                                    },
                                    "appText",
                                    17.,
                                ))
                                .child(if self.is_private {
                                    tr(locale, "schedule-meeting.private", "Particular")
                                } else {
                                    tr(locale, "schedule-meeting.public", "Padrão")
                                }),
                        )
                        .child(div().flex_grow(1.))
                        .child(
                            div()
                                .h(px(40.))
                                .px(px(18.))
                                .flex()
                                .items_center()
                                .gap(px(9.))
                                .rounded(px(5.))
                                .bg(rgb(if valid && !saving { t.brand } else { t.muted2 }))
                                .text_color(rgb(t.color_rgb("textOnAccent")))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .cursor_pointer()
                                .when(saving, |button| button.opacity(0.7))
                                .id("schedule-event-save")
                                .on_click(cx.listener(|this, _, _, cx| this.begin_schedule(cx)))
                                .child(fluent_icon("SaveRegular", "white", 18.))
                                .child(if saving {
                                    tr(locale, "schedule-meeting.scheduling", "Salvando…")
                                } else if is_editing {
                                    tr(locale, "schedule-meeting.saveChanges", "Salvar alterações")
                                } else {
                                    tr(locale, "schedule-meeting.save", "Salvar")
                                }),
                        )
                })
                .child(if self.scheduling_assistant_open {
                    self.scheduling_assistant_content(cx)
                } else {
                    div()
                        .flex_grow(1.)
                        .min_h(px(0.))
                        .flex()
                        .gap(px(12.))
                        .px(px(16.))
                        .pb(px(16.))
                        .child(
                            div()
                                .flex_grow(7.)
                                .min_w(px(0.))
                                .min_h(px(0.))
                                .flex()
                                .flex_col()
                                .gap(px(10.))
                                .id("schedule-event-left-scroll")
                                .overflow_y_scroll()
                                .child(event_fields)
                                .child(
                                    div()
                                        .flex_grow(1.)
                                        .min_h(px(240.))
                                        .p(px(16.))
                                        .rounded(px(12.))
                                        .bg(rgb(t.surface2))
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .h(px(42.))
                                                .flex_none()
                                                .flex()
                                                .items_center()
                                                .gap(px(12.))
                                                .child(
                                                    div()
                                                        .w(px(40.))
                                                        .flex_none()
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .child(fluent_icon(
                                                            "TextDescriptionRegular",
                                                            "muted",
                                                            20.,
                                                        )),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex_grow(1.)
                                                .min_h(px(0.))
                                                .w_full()
                                                .rounded(px(6.))
                                                .border_1()
                                                .border_color(rgb(t.line))
                                                .bg(rgb(t.surface))
                                                .child(description_input.clone()),
                                        )
                                        .child(
                                            div()
                                                .h(px(44.))
                                                .flex_none()
                                                .flex()
                                                .items_center()
                                                .gap(px(18.))
                                                .pl(px(50.))
                                                .text_color(rgb(t.muted))
                                                .child(if is_editing && self.is_online_meeting {
                                                    div()
                                                        .text_size(px(11.))
                                                    .child(tr(
                                                        locale,
                                                        "schedule-meeting.onlineDetailsPreserved",
                                                        "Os detalhes gerados da reunião online são preservados ao editar.",
                                                    ))
                                                } else {
                                                    div()
                                                        .text_size(px(11.))
                                                    .child(tr(
                                                        locale,
                                                        "schedule-meeting.plainTextDescription",
                                                        "Descrição em texto simples",
                                                    ))
                                                }),
                                        ),
                                )
                                .child(if !self.title_draft.trim().is_empty() && !valid {
                                    div()
                                        .px(px(4.))
                                        .text_size(px(12.))
                                        .text_color(rgb(t.danger))
                                        .child(tr(
                                            locale,
                                            "schedule-meeting.invalidNew",
                                            "Confira o título, os horários e os convidados.",
                                        ))
                                } else {
                                    div()
                                })
                                .child(
                                    if guests_visible
                                        && !self.guests.trim().is_empty()
                                        && !self.valid_guest_list()
                                    {
                                        div()
                                            .px(px(4.))
                                            .text_size(px(12.))
                                            .text_color(rgb(t.danger))
                                            .child(tr(
                                                locale,
                                                "schedule-meeting.guestsValidation",
                                                "Confira os e-mails dos convidados (até 100).",
                                            ))
                                    } else {
                                        div()
                                    },
                                )
                                .child(if self.save_issue.is_empty() {
                                    div()
                                } else {
                                    div()
                                        .px(px(4.))
                                        .text_size(px(12.))
                                        .text_color(rgb(t.danger))
                                        .child(self.save_issue.clone())
                                }),
                        )
                        .child(
                            div()
                                .flex_grow(3.)
                                .min_w(px(280.))
                                .min_h(px(0.))
                                .flex()
                                .flex_col()
                                .p(px(16.))
                                .rounded(px(12.))
                                .bg(rgb(t.surface2))
                                .child(
                                    div()
                                        .h(px(54.))
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .gap(px(10.))
                                        .border_b_1()
                                        .border_color(rgb(t.line))
                                        .child(
                                            div()
                                                .w(px(26.))
                                                .flex_none()
                                                .h(px(40.))
                                                .flex()
                                                .items_center()
                                                .text_size(px(20.))
                                                .text_color(rgb(t.muted))
                                                .hover(|style| style.bg(t.color("surface3")))
                                                .cursor_pointer()
                                                .on_mouse_up(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _, _, cx| {
                                                        if let (Some(start), Some(end)) = (
                                                            parse_schedule_date(&this.start_date),
                                                            parse_schedule_date(&this.end_date),
                                                        ) {
                                                            this.start_date = (start
                                                                - chrono::Duration::days(1))
                                                            .format("%Y-%m-%d")
                                                            .to_string();
                                                            this.end_date = (end
                                                                - chrono::Duration::days(1))
                                                            .format("%Y-%m-%d")
                                                            .to_string();
                                                            cx.notify();
                                                        }
                                                    }),
                                                )
                                                .child(fluent_icon(
                                                    "ChevronLeftRegular",
                                                    "muted",
                                                    16.,
                                                )),
                                        )
                                        .child(
                                            div()
                                                .w(px(30.))
                                                .h(px(40.))
                                                .flex()
                                                .items_center()
                                                .flex_none()
                                                .hover(|style| style.bg(t.color("surface3")))
                                                .cursor_pointer()
                                                .on_mouse_up(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _, _, cx| {
                                                        if let (Some(start), Some(end)) = (
                                                            parse_schedule_date(&this.start_date),
                                                            parse_schedule_date(&this.end_date),
                                                        ) {
                                                            let span =
                                                                (end - start).num_days().max(0);
                                                            let today = this
                                                                .account_now
                                                                .unwrap_or_else(|| {
                                                                    Local::now().naive_local()
                                                                })
                                                                .date();
                                                            this.start_date = today
                                                                .format("%Y-%m-%d")
                                                                .to_string();
                                                            this.end_date = (today
                                                                + chrono::Duration::days(span))
                                                            .format("%Y-%m-%d")
                                                            .to_string();
                                                            cx.notify();
                                                        }
                                                    }),
                                                )
                                                .child(fluent_icon(
                                                    "CalendarTodayRegular",
                                                    "muted",
                                                    17.,
                                                )),
                                        )
                                        .child(
                                            div()
                                                .w(px(26.))
                                                .flex_none()
                                                .h(px(40.))
                                                .flex()
                                                .items_center()
                                                .text_size(px(20.))
                                                .text_color(rgb(t.muted))
                                                .hover(|style| style.bg(t.color("surface3")))
                                                .cursor_pointer()
                                                .on_mouse_up(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _, _, cx| {
                                                        if let (Some(start), Some(end)) = (
                                                            parse_schedule_date(&this.start_date),
                                                            parse_schedule_date(&this.end_date),
                                                        ) {
                                                            this.start_date = (start
                                                                + chrono::Duration::days(1))
                                                            .format("%Y-%m-%d")
                                                            .to_string();
                                                            this.end_date = (end
                                                                + chrono::Duration::days(1))
                                                            .format("%Y-%m-%d")
                                                            .to_string();
                                                            cx.notify();
                                                        }
                                                    }),
                                                )
                                                .child(fluent_icon(
                                                    "ChevronRightRegular",
                                                    "muted",
                                                    16.,
                                                )),
                                        )
                                        .child(
                                            div()
                                                .flex_grow(1.)
                                                .text_size(px(17.))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .child(date_heading),
                                        )
                                        .child(fluent_icon("ArrowExpandRegular", "muted", 16.)),
                                )
                                .child(
                                    div()
                                        .relative()
                                        .flex_grow(1.)
                                        .min_h(px(0.))
                                        .id("schedule-event-timeline-scroll")
                                        .overflow_y_scroll()
                                        .children(timeline_rows)
                                        .child(timeline_event),
                                ),
                        )
                }),
        );

        root
    }
}

#[cfg(test)]
mod availability_tests {
    use super::*;

    fn row(address: &str, slots: Vec<AvailabilityStatus>) -> ScheduleAvailabilityRow {
        ScheduleAvailabilityRow {
            address: address.into(),
            slots,
            has_error: false,
            working_slots: (0..48).map(|slot| Some((18..34).contains(&slot))).collect(),
        }
    }

    #[test]
    fn maps_graph_availability_codes_without_assuming_unknown_is_free() {
        assert_eq!(
            AvailabilityStatus::from_graph_code('0'),
            AvailabilityStatus::Free
        );
        assert_eq!(
            AvailabilityStatus::from_graph_code('1'),
            AvailabilityStatus::Tentative
        );
        assert_eq!(
            AvailabilityStatus::from_graph_code('2'),
            AvailabilityStatus::Busy
        );
        assert_eq!(
            AvailabilityStatus::from_graph_code('3'),
            AvailabilityStatus::OutOfOffice
        );
        assert_eq!(
            AvailabilityStatus::from_graph_code('4'),
            AvailabilityStatus::Unknown
        );
        assert!(AvailabilityStatus::WorkingElsewhere.is_available());
        assert!(!AvailabilityStatus::Busy.is_available());
    }

    #[test]
    fn schedule_items_restore_working_elsewhere_detail_lost_by_availability_view() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
        let mut slots = vec![AvailabilityStatus::Free; 48];
        let items = [serde_json::json!({
            "status": "workingElsewhere",
            "start": {"dateTime": "2026-12-14T11:15:00"},
            "end": {"dateTime": "2026-12-14T12:15:00"}
        })];

        overlay_working_elsewhere_slots(day, &mut slots, &items);

        assert_eq!(slots[21], AvailabilityStatus::Free);
        assert_eq!(slots[22], AvailabilityStatus::WorkingElsewhere);
        assert_eq!(slots[23], AvailabilityStatus::WorkingElsewhere);
        assert_eq!(slots[24], AvailabilityStatus::WorkingElsewhere);
        assert_eq!(slots[25], AvailabilityStatus::Free);
    }

    #[test]
    fn suggests_only_real_free_slots_inside_returned_working_hours() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
        let mut slots = vec![AvailabilityStatus::Free; 48];
        slots[20] = AvailabilityStatus::Busy;
        slots[21] = AvailabilityStatus::Busy;

        let suggestions =
            find_free_availability_suggestions(day, &[row("person@example.com", slots)], 60);
        let labels = suggestions
            .iter()
            .map(|value| value.format("%H:%M").to_string())
            .collect::<Vec<_>>();
        assert_eq!(labels, ["09:00", "11:00", "11:30", "12:00", "12:30"]);
    }

    #[test]
    fn working_elsewhere_remains_available_for_suggestions() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
        let mut slots = vec![AvailabilityStatus::Free; 48];
        slots[18] = AvailabilityStatus::WorkingElsewhere;

        let suggestions =
            find_free_availability_suggestions(day, &[row("person@example.com", slots)], 30);

        assert_eq!(
            suggestions.first().unwrap().format("%H:%M").to_string(),
            "09:00"
        );
    }

    #[test]
    fn unknown_or_failed_participant_schedule_never_produces_suggestions() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
        let free = row("free@example.com", vec![AvailabilityStatus::Free; 48]);
        let unknown = row("unknown@example.com", vec![AvailabilityStatus::Unknown; 48]);

        assert!(find_free_availability_suggestions(day, &[free.clone(), unknown], 30).is_empty());

        let mut failed = free;
        failed.has_error = true;
        assert!(find_free_availability_suggestions(day, &[failed], 30).is_empty());
    }

    #[test]
    fn attendee_addresses_require_a_valid_email_address() {
        assert!(valid_attendee_address("person@example.com"));
        assert!(valid_attendee_address("first.last+meeting@example.co.uk"));
        assert!(!valid_attendee_address("Person Name <person@example.com>"));
        assert!(!valid_attendee_address("person@localhost"));
        assert!(!valid_attendee_address("person @example.com"));
    }
}
