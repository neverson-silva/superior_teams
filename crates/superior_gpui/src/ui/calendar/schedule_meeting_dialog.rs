use std::collections::HashSet;
use std::rc::Rc;

use crate::ui::{
    i18n::{Locale, tr},
    teams::{TeamTextArea, TeamTextField},
    theme::Theme,
};
use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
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
    pub reminder_minutes: i32,
    pub replace_event_id: String,
    pub replace_title: String,
    pub transaction_id: String,
    pub all_day: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub enum ScheduleMeetingAction {
    Schedule(ScheduleMeetingDraft),
    RequestAvailability {
        addresses: Vec<String>,
        starts_at: String,
        ends_at: String,
    },
    Cancel,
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
    pub reminder_minutes: i32,
    pub reminder_menu_open: bool,
    pub all_day: bool,
    pub saving: bool,
    pub save_issue: String,
    pub editing_event_id: String,
    pub editing_title: String,
    pub editing_existing_date: bool,
    pub transaction_id: String,
    pub availability_summary: String,
    pub account_now: Option<NaiveDateTime>,
    pub last_action: Option<ScheduleMeetingAction>,
    pub focused_field: String,
    focus_on_open: bool,
    title_input: Option<Entity<TeamTextField>>,
    start_date_input: Option<Entity<TeamTextField>>,
    start_time_input: Option<Entity<TeamTextField>>,
    end_date_input: Option<Entity<TeamTextField>>,
    end_time_input: Option<Entity<TeamTextField>>,
    guests_input: Option<Entity<TeamTextArea>>,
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
            reminder_minutes: 15,
            reminder_menu_open: false,
            all_day: false,
            saving: false,
            save_issue: String::new(),
            editing_event_id: String::new(),
            editing_title: String::new(),
            editing_existing_date: false,
            transaction_id: String::new(),
            availability_summary: String::new(),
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
            return;
        };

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
    }

    pub fn set_account_now(&mut self, account_now: Option<NaiveDateTime>) {
        self.account_now = account_now;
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
                            let value = match field_name {
                                "title" => &mut this.title_draft,
                                "start_date" => &mut this.start_date,
                                "start_time" => &mut this.start_time,
                                "end_date" => &mut this.end_date,
                                "end_time" => &mut this.end_time,
                                _ => return,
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
            .with_font_size(14.)
            .without_chrome()
            .with_horizontal_padding(8.)
            .with_submit_handler(move |app| {
                if let Some(view) = submit_parent.upgrade() {
                    let _ = view.update(app, |this, cx| this.begin_schedule(cx));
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
                    start_date: self.start_date.clone(),
                    start_time: self.start_time.clone(),
                    end_date: self.end_date.clone(),
                    end_time: self.end_time.clone(),
                    guests: self.guests.trim().into(),
                    reminder_minutes: self.reminder_minutes,
                    replace_event_id: self.editing_event_id.clone(),
                    replace_title: self.editing_title.clone(),
                    transaction_id: self.transaction_id.clone(),
                    all_day: self.all_day,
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
        self.reminder_minutes = 15;
        self.reminder_menu_open = false;
        self.all_day = false;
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
        self.last_action = None;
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
        self.editing_event_id = event.event_id.clone();
        self.editing_title = event.title.clone();
        self.editing_existing_date = true;
        self.reminder_minutes = event.reminder_minutes_before_start;
        self.transaction_id.clear();
        self.guests.clear();
        self.reminder_menu_open = false;
    }

    pub fn is_editing(&self) -> bool {
        !self.editing_event_id.is_empty()
    }

    pub fn guest_addresses(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        self.guests
            .split(|c| c == ';' || c == ',' || c == '\n')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .filter(|s| seen.insert(s.to_lowercase()))
            .map(ToOwned::to_owned)
            .collect()
    }

    pub fn valid_guest_list(&self) -> bool {
        let addresses = self.guest_addresses();
        addresses.len() <= 100 && addresses.iter().all(|value| value.len() <= 254 && {
            let mut parts = value.split('@');
            matches!((parts.next(), parts.next(), parts.next()), (Some(local), Some(domain), None) if !local.is_empty() && domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.') && !value.chars().any(char::is_whitespace))
        } && !value.contains('<') && !value.contains('>'))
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
        if end <= start || end.date() <= start.date() {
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
        let date = NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()?;
        let time = if all_day {
            NaiveTime::from_hms_opt(0, 0, 0)?
        } else {
            NaiveTime::parse_from_str(time, "%H:%M").ok()?
        };
        Some(date.and_time(time))
    }

    fn field(
        &self,
        label: impl Into<String>,
        name: &'static str,
        input: Entity<TeamTextField>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let t = self.theme;
        let label = label.into();
        let focused = input.read(cx).is_focused(window);
        let focus_input = input.clone();
        let label_size = if name == "title" { 12. } else { 10. };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .when(!label.is_empty(), |this| {
                this.child(
                    div()
                        .text_size(px(label_size))
                        .text_color(rgb(if name == "title" {
                            t.color_rgb("appText")
                        } else {
                            t.color_rgb("muted")
                        }))
                        .when(name == "title", |label| {
                            label.font_weight(gpui::FontWeight::SEMIBOLD)
                        })
                        .child(label),
                )
            })
            .child(
                div()
                    .w_full()
                    .min_h(px(34.))
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(if focused { t.brand_bright } else { t.line }))
                    .bg(rgb(t.surface2))
                    .when(self.saving, |this| this.opacity(0.55))
                    .when(name == "guests", |this| this.min_h(px(62.)))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            if !this.saving {
                                this.focused_field = name.into();
                                window.focus(&focus_input.read(cx).focus_handle(), cx);
                                cx.notify();
                            }
                        }),
                    )
                    .child(input),
            )
    }

    fn reminder_picker(&self, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let mut options = vec![-1, 0, 5, 10, 15, 30, 60];
        if self.reminder_minutes >= 0 && !options.contains(&self.reminder_minutes) {
            options.push(self.reminder_minutes);
            options.sort_unstable();
        }
        let label_for = |minutes: i32| match minutes {
            -1 => tr(self.locale, "schedule-meeting.off", "Desativado").to_string(),
            0 => tr(self.locale, "schedule-meeting.atTime", "No horário").to_string(),
            value => format!(
                "{value} {}",
                tr(self.locale, "schedule-meeting.before", "min antes")
            ),
        };
        let selected_label = label_for(self.reminder_minutes);
        div()
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .w(px(56.))
                    .text_size(px(10.))
                    .text_color(rgb(t.muted))
                    .child(tr(self.locale, "schedule-meeting.reminder", "Lembrete")),
            )
            .child(
                div()
                    .relative()
                    .flex_grow(1.)
                    .child(
                        div()
                            .w_full()
                            .h(px(34.))
                            .px(px(9.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .rounded_sm()
                            .cursor_pointer()
                            .border_1()
                            .border_color(rgb(t.line))
                            .bg(rgb(t.surface2))
                            .when(self.saving, |this| this.opacity(0.55))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    if !this.saving {
                                        this.reminder_menu_open = !this.reminder_menu_open;
                                        cx.notify();
                                    }
                                }),
                            )
                            .child(selected_label)
                            .child("⌄"),
                    )
                    .child(if self.reminder_menu_open {
                        div()
                            .absolute()
                            .top(px(36.))
                            .left(px(0.))
                            .right(px(0.))
                            .flex()
                            .flex_col()
                            .p(px(4.))
                            .rounded_sm()
                            .border_1()
                            .border_color(rgb(t.line))
                            .bg(rgb(t.surface))
                            .children(options.into_iter().map(|minutes| {
                                let label = label_for(minutes);
                                let selected = self.reminder_minutes == minutes;
                                div()
                                    .w_full()
                                    .px(px(8.))
                                    .py(px(6.))
                                    .rounded_sm()
                                    .bg(rgb(if selected { t.surface2 } else { t.surface }))
                                    .cursor_pointer()
                                    .on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            if !this.saving {
                                                this.reminder_minutes = minutes;
                                                this.reminder_menu_open = false;
                                                cx.notify();
                                            }
                                        }),
                                    )
                                    .child(label)
                            }))
                    } else {
                        div()
                    }),
            )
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

impl Render for ScheduleMeetingDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
                "Adicionar um título",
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
                "Data",
                self.start_date.clone(),
                Some("9999-99-99"),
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
                "Data",
                self.end_date.clone(),
                Some("9999-99-99"),
            ));
        }
        if self.end_time_input.is_none() {
            self.end_time_input = Some(Self::new_text_field(
                cx,
                weak_self.clone(),
                submit_parent,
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
            let change_weak = weak_self.clone();
            let initial_guests = self.guests.clone();
            self.guests_input = Some(cx.new(|area_cx| {
                TeamTextArea::new(
                    area_cx,
                    t,
                    locale,
                    "schedule-meeting.guestsPlaceholder",
                    "E-mails separados por vírgula",
                    initial_guests,
                    420.,
                    62.,
                    rgb(t.surface2),
                    t.line,
                    move |text, app| {
                        if let Some(view) = change_weak.upgrade() {
                            let _ = view.update(app, |this, cx| {
                                if this.guests != text {
                                    this.guests = text;
                                    cx.notify();
                                }
                            });
                        }
                    },
                )
                .with_id("schedule-meeting-guests")
            }));
        }
        let title_input = self.title_input.as_ref().unwrap().clone();
        let start_date_input = self.start_date_input.as_ref().unwrap().clone();
        let start_time_input = self.start_time_input.as_ref().unwrap().clone();
        let end_date_input = self.end_date_input.as_ref().unwrap().clone();
        let end_time_input = self.end_time_input.as_ref().unwrap().clone();
        let guests_input = self.guests_input.as_ref().unwrap().clone();
        let guests_focus = guests_input.clone();
        let saving = self.saving;
        let title = self.title_draft.clone();
        let start_date = self.start_date.clone();
        let start_time = self.start_time.clone();
        let end_date = self.end_date.clone();
        let end_time = self.end_time.clone();
        let guests = self.guests.clone();
        let title_placeholder = tr(
            locale,
            "calendar-page.eventTitlePlaceholder",
            "Adicionar um título",
        )
        .to_string();
        let date_placeholder = tr(locale, "calendar-page.scheduleDate", "Data").to_string();
        let time_placeholder = "HH:MM".to_owned();
        title_input.update(cx, |field, field_cx| {
            field.set_theme_locale(t, locale, field_cx);
            field.set_colors(rgb(t.surface2), t.line, field_cx);
            field.set_text(title, field_cx);
            field.configure(!saving, None, Some(title_placeholder), field_cx);
        });
        start_date_input.update(cx, |field, field_cx| {
            field.set_theme_locale(t, locale, field_cx);
            field.set_colors(rgb(t.surface2), t.line, field_cx);
            field.set_text(start_date, field_cx);
            field.configure(!saving, None, Some(date_placeholder.clone()), field_cx);
        });
        start_time_input.update(cx, |field, field_cx| {
            field.set_theme_locale(t, locale, field_cx);
            field.set_colors(rgb(t.surface2), t.line, field_cx);
            field.set_text(start_time, field_cx);
            field.configure(!saving, None, Some(time_placeholder.clone()), field_cx);
        });
        end_date_input.update(cx, |field, field_cx| {
            field.set_theme_locale(t, locale, field_cx);
            field.set_colors(rgb(t.surface2), t.line, field_cx);
            field.set_text(end_date, field_cx);
            field.configure(!saving, None, Some(date_placeholder), field_cx);
        });
        end_time_input.update(cx, |field, field_cx| {
            field.set_theme_locale(t, locale, field_cx);
            field.set_colors(rgb(t.surface2), t.line, field_cx);
            field.set_text(end_time, field_cx);
            field.configure(!saving, None, Some(time_placeholder), field_cx);
        });
        guests_input.update(cx, |area, area_cx| {
            area.set_theme_locale(t, locale, area_cx);
            area.set_colors(rgb(t.surface2), t.line, area_cx);
            area.set_text(guests, area_cx);
            area.configure_placeholder(
                tr(
                    locale,
                    "schedule-meeting.guestsPlaceholder",
                    "E-mails separados por vírgula",
                )
                .to_string(),
                area_cx,
            );
            area.configure_metrics(14., 18., 8., 8., area_cx);
            area.configure_enabled(!saving, area_cx);
        });
        if self.focus_on_open {
            window.focus(&title_input.read(cx).focus_handle(), cx);
            self.focus_on_open = false;
        }
        let valid = self.valid_draft();
        let guests_visible = !self.is_editing();
        let width = (window.bounds().size.width - px(32.)).min(px(470.));
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::rgba(0x99000000))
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
                    if this.reminder_menu_open {
                        this.reminder_menu_open = false;
                        cx.notify();
                    } else if !this.saving {
                        this.visible = false;
                        this.dispatch(ScheduleMeetingAction::Cancel, cx);
                    }
                }
            }))
            .child(
                div()
                    .w(width)
                    .max_h(window.bounds().size.height - px(32.))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p(px(20.))
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(t.line))
                    .bg(rgb(t.surface))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|_, _, _, cx| cx.stop_propagation()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(18.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(tr(
                                        self.locale,
                                        "schedule-meeting.create",
                                        "Nova reunião",
                                    )),
                            )
                            .child(
                                div()
                                    .px(px(8.))
                                    .py(px(5.))
                                    .rounded_sm()
                                    .bg(rgb(t.surface2))
                                    .on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            if !this.saving {
                                                this.visible = false;
                                                this.dispatch(ScheduleMeetingAction::Cancel, cx);
                                            }
                                            cx.notify();
                                        }),
                                    )
                                    .child("×"),
                            ),
                    )
                    .child(self.field(
                        tr(self.locale, "schedule-meeting.title", "Título"),
                        "title",
                        title_input.clone(),
                        window,
                        cx,
                    ))
                    .child(
                        div()
                            .items_center()
                            .flex()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(56.))
                                    .text_size(px(10.))
                                    .text_color(rgb(t.muted))
                                    .child(tr(self.locale, "schedule-meeting.start", "Início")),
                            )
                            .child(
                                self.field("", "start_date", start_date_input.clone(), window, cx)
                                    .flex_grow(1.),
                            )
                            .child(if self.all_day {
                                div().flex_grow(1.)
                            } else {
                                self.field("", "start_time", start_time_input.clone(), window, cx)
                                    .w(px(82.))
                            }),
                    )
                    .child(
                        div()
                            .items_center()
                            .flex()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(56.))
                                    .text_size(px(10.))
                                    .text_color(rgb(t.muted))
                                    .child(tr(self.locale, "schedule-meeting.end", "Fim")),
                            )
                            .child(
                                self.field("", "end_date", end_date_input.clone(), window, cx)
                                    .flex_grow(1.),
                            )
                            .child(if self.all_day {
                                div().flex_grow(1.)
                            } else {
                                self.field("", "end_time", end_time_input.clone(), window, cx)
                                    .w(px(82.))
                            }),
                    )
                    .child(self.reminder_picker(cx))
                    .child(if self.is_editing() {
                        div()
                            .text_size(px(10.))
                            .text_color(rgb(t.color_rgb("muted")))
                            .child(tr(
                                self.locale,
                                "schedule-meeting.keepAttendees",
                                "Os convidados existentes serão mantidos.",
                            ))
                    } else {
                        div()
                    })
                    .child(if guests_visible {
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgb(t.color_rgb("muted")))
                                    .child(tr(
                                        self.locale,
                                        "schedule-meeting.guests",
                                        "Convidados (opcional)",
                                    )),
                            )
                            .when(self.saving, |this| this.opacity(0.55))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    if !this.saving {
                                        this.focused_field = "guests".into();
                                        window.focus(&guests_focus.read(cx).focus_handle(cx), cx);
                                        cx.notify();
                                    }
                                }),
                            )
                            .child(guests_input.clone())
                    } else {
                        div()
                    })
                    .child(if guests_visible {
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgb(t.color_rgb("muted")))
                                    .child(if self.availability_summary.is_empty() {
                                        "".to_owned()
                                    } else {
                                        self.availability_summary.clone()
                                    }),
                            )
                            .child(
                                div()
                                    .px(px(9.))
                                    .py(px(6.))
                                    .rounded_sm()
                                    .bg(rgb(t.surface2))
                                    .on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            let addresses = this.guest_addresses();
                                            if Self::parse_datetime(
                                                &this.start_date,
                                                &this.start_time,
                                                this.all_day,
                                            )
                                            .zip(Self::parse_datetime(
                                                &this.end_date,
                                                &this.end_time,
                                                this.all_day,
                                            ))
                                            .is_some_and(|(start, end)| end > start)
                                                && !addresses.is_empty()
                                                && addresses.len() <= 10
                                                && this.valid_guest_list()
                                                && !this.saving
                                            {
                                                this.dispatch(
                                                    ScheduleMeetingAction::RequestAvailability {
                                                        addresses,
                                                        starts_at: format!(
                                                            "{}T{}:00",
                                                            this.start_date,
                                                            if this.all_day {
                                                                "00:00"
                                                            } else {
                                                                &this.start_time
                                                            }
                                                        ),
                                                        ends_at: format!(
                                                            "{}T{}:00",
                                                            this.end_date,
                                                            if this.all_day {
                                                                "00:00"
                                                            } else {
                                                                &this.end_time
                                                            }
                                                        ),
                                                    },
                                                    cx,
                                                );
                                            }
                                            cx.notify();
                                        }),
                                    )
                                    .child(tr(
                                        self.locale,
                                        "schedule-meeting.availability",
                                        "Verificar disponibilidade",
                                    )),
                            )
                    } else {
                        div()
                    })
                    .child(
                        if guests_visible
                            && !self.guests.trim().is_empty()
                            && !self.valid_guest_list()
                        {
                            div().text_size(px(10.)).text_color(rgb(t.danger)).child(tr(
                                self.locale,
                                "schedule-meeting.guestsValidation",
                                "Confira os e-mails dos convidados (até 100).",
                            ))
                        } else {
                            div()
                        },
                    )
                    .child(if !self.title_draft.trim().is_empty() && !valid {
                        div().text_size(px(10.)).text_color(rgb(t.danger)).child(tr(
                            self.locale,
                            "schedule-meeting.invalidNew",
                            "Confira a data e os horários da reunião.",
                        ))
                    } else {
                        div()
                    })
                    .child(if self.save_issue.is_empty() {
                        div()
                    } else {
                        div()
                            .text_size(px(10.))
                            .text_color(rgb(t.danger))
                            .child(self.save_issue.clone())
                    })
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .pt(px(8.))
                            .child(
                                div()
                                    .px(px(12.))
                                    .py(px(8.))
                                    .rounded_sm()
                                    .bg(rgb(t.surface2))
                                    .on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            if !this.saving {
                                                this.visible = false;
                                                this.dispatch(ScheduleMeetingAction::Cancel, cx);
                                            }
                                            cx.notify();
                                        }),
                                    )
                                    .child(tr(self.locale, "schedule-meeting.cancel", "Cancelar")),
                            )
                            .child(
                                div()
                                    .px(px(12.))
                                    .py(px(8.))
                                    .rounded_sm()
                                    .bg(rgb(if valid && !self.saving {
                                        t.brand
                                    } else {
                                        t.muted2
                                    }))
                                    .text_color(rgb(0xffffff))
                                    .on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.begin_schedule(cx);
                                        }),
                                    )
                                    .child(if self.saving {
                                        tr(self.locale, "schedule-meeting.scheduling", "Agendando…")
                                    } else {
                                        tr(
                                            self.locale,
                                            "schedule-meeting.schedule",
                                            "Agendar reunião",
                                        )
                                    }),
                            ),
                    ),
            )
    }
}
