//! Native Calendar and its public date-selection parts.
//!
//! The behavior follows the public Fluent calendar compatibility source:
//! value and navigation are separate, date ranges are derived from the chosen
//! day, and keyboard focus moves through available dates in the visible grid.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
};

use chrono::{Datelike, Duration as ChronoDuration, Local, NaiveDate, Weekday};
use gpui::prelude::*;
use gpui::{
    App, Context, ElementId, FocusHandle, KeyDownEvent, Render, SharedString, Stateful, Window,
    div, px,
};

use crate::{ResolvedTheme, foundations::Spacing};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CalendarRangeType {
    #[default]
    Day,
    Week,
    Month,
    WorkWeek,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FirstWeekOfYear {
    #[default]
    FirstDay,
    FirstFullWeek,
    FirstFourDayWeek,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CalendarPickerView {
    #[default]
    Days,
    Months,
    Years,
}

/// Date type used by the Calendar family. It represents a local civil date,
/// without a time zone or a time-of-day.
pub type CalendarDate = NaiveDate;

#[derive(Clone, Debug)]
pub struct CalendarStrings {
    pub months: [SharedString; 12],
    pub short_months: [SharedString; 12],
    /// Sunday-first names, matching the `Weekday` discriminant order.
    pub weekdays_short: [SharedString; 7],
    pub week_number: SharedString,
    pub previous_month: SharedString,
    pub next_month: SharedString,
    pub previous_year: SharedString,
    pub next_year: SharedString,
    pub previous_year_range: SharedString,
    pub next_year_range: SharedString,
    pub go_to_today: SharedString,
    pub close: SharedString,
    pub month_grid: SharedString,
    pub year_grid: SharedString,
    pub date_grid: SharedString,
    pub unavailable: SharedString,
    pub selected: SharedString,
    pub today: SharedString,
}

impl Default for CalendarStrings {
    fn default() -> Self {
        let months = [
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
        ];
        let short_months = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        let weekdays = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
        Self {
            months: std::array::from_fn(|index| months[index].into()),
            short_months: std::array::from_fn(|index| short_months[index].into()),
            weekdays_short: std::array::from_fn(|index| weekdays[index].into()),
            week_number: "Week".into(),
            previous_month: "Previous month".into(),
            next_month: "Next month".into(),
            previous_year: "Previous year".into(),
            next_year: "Next year".into(),
            previous_year_range: "Previous years".into(),
            next_year_range: "Next years".into(),
            go_to_today: "Go to today".into(),
            close: "Close calendar".into(),
            month_grid: "Choose month".into(),
            year_grid: "Choose year".into(),
            date_grid: "Choose date".into(),
            unavailable: "unavailable".into(),
            selected: "selected".into(),
            today: "today".into(),
        }
    }
}

type SelectDateListener = dyn FnMut(CalendarDate, &[CalendarDate], &mut Window, &mut App) + 'static;
type NavigateDateListener = dyn FnMut(CalendarDate, bool, &mut Window, &mut App) + 'static;
type DismissListener = dyn FnMut(&mut Window, &mut App) + 'static;
type HeaderSelectListener = dyn FnMut(&mut Window, &mut App) + 'static;
type YearListener = dyn FnMut(i32, &mut Window, &mut App) + 'static;
type SharedSelectDateListener = Rc<RefCell<Box<SelectDateListener>>>;
type SharedNavigateDateListener = Rc<RefCell<Box<NavigateDateListener>>>;
type SharedDismissListener = Rc<RefCell<Box<DismissListener>>>;
type SharedHeaderSelectListener = Rc<RefCell<Box<HeaderSelectListener>>>;
type SharedYearListener = Rc<RefCell<Box<YearListener>>>;

pub struct Calendar {
    id: ElementId,
    theme: ResolvedTheme,
    strings: CalendarStrings,
    today: CalendarDate,
    selected: Option<CalendarDate>,
    controlled_value: bool,
    navigated_day: CalendarDate,
    navigated_month: CalendarDate,
    first_day_of_week: Weekday,
    first_week_of_year: FirstWeekOfYear,
    range_type: CalendarRangeType,
    work_week_days: Vec<Weekday>,
    min_date: Option<CalendarDate>,
    max_date: Option<CalendarDate>,
    restricted_dates: Vec<CalendarDate>,
    show_day_picker: bool,
    show_month_picker: bool,
    show_month_picker_as_overlay: bool,
    highlight_current_month: bool,
    highlight_selected_month: bool,
    show_go_to_today: bool,
    show_week_numbers: bool,
    show_six_weeks: bool,
    show_close_button: bool,
    all_focusable: bool,
    picker_view: CalendarPickerView,
    year_range_start: i32,
    focus_handles: HashMap<CalendarDate, FocusHandle>,
    month_focus_handles: HashMap<u32, FocusHandle>,
    year_focus_handles: HashMap<i32, FocusHandle>,
    month_grid_focus: Option<u32>,
    year_grid_focus: Option<i32>,
    focus_after_render: bool,
    on_select_date: Option<Box<SelectDateListener>>,
    on_dismiss: Option<Box<DismissListener>>,
}

impl Calendar {
    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        let today = Local::now().date_naive();
        Self {
            id: id.into(),
            theme,
            strings: CalendarStrings::default(),
            today,
            selected: Some(today),
            controlled_value: false,
            navigated_day: today,
            navigated_month: first_of_month(today),
            first_day_of_week: Weekday::Sun,
            first_week_of_year: FirstWeekOfYear::FirstDay,
            range_type: CalendarRangeType::Day,
            work_week_days: vec![
                Weekday::Mon,
                Weekday::Tue,
                Weekday::Wed,
                Weekday::Thu,
                Weekday::Fri,
            ],
            min_date: None,
            max_date: None,
            restricted_dates: Vec::new(),
            show_day_picker: true,
            show_month_picker: true,
            show_month_picker_as_overlay: false,
            highlight_current_month: false,
            highlight_selected_month: false,
            show_go_to_today: true,
            show_week_numbers: false,
            show_six_weeks: false,
            show_close_button: false,
            all_focusable: false,
            picker_view: CalendarPickerView::Days,
            year_range_start: today.year(),
            focus_handles: HashMap::new(),
            month_focus_handles: HashMap::new(),
            year_focus_handles: HashMap::new(),
            month_grid_focus: None,
            year_grid_focus: None,
            focus_after_render: false,
            on_select_date: None,
            on_dismiss: None,
        }
    }

    pub fn strings(mut self, strings: CalendarStrings) -> Self {
        self.strings = strings;
        self
    }

    /// Set a controlled selected date. `None` is a controlled empty value.
    pub fn value(mut self, value: Option<CalendarDate>) -> Self {
        self.controlled_value = true;
        self.selected = value;
        if let Some(value) = value {
            self.navigate_to(value);
        }
        self
    }

    pub fn default_value(mut self, value: Option<CalendarDate>) -> Self {
        if let Some(value) = value {
            self.selected = Some(value);
            self.navigate_to(value);
        } else {
            self.selected = Some(self.today);
        }
        self
    }

    pub fn today(mut self, today: CalendarDate) -> Self {
        self.today = today;
        if self.selected.is_none() && !self.controlled_value {
            self.selected = Some(today);
        }
        self
    }

    /// Focus the currently navigated date once the Calendar has rendered.
    pub fn focus_on_render(mut self, focus: bool) -> Self {
        self.focus_after_render = focus;
        self
    }

    pub fn first_day_of_week(mut self, day: Weekday) -> Self {
        self.first_day_of_week = day;
        self
    }

    pub fn first_week_of_year(mut self, rule: FirstWeekOfYear) -> Self {
        self.first_week_of_year = rule;
        self
    }

    pub fn date_range_type(mut self, range_type: CalendarRangeType) -> Self {
        self.range_type = range_type;
        self
    }

    pub fn work_week_days(mut self, days: impl IntoIterator<Item = Weekday>) -> Self {
        self.work_week_days = days.into_iter().collect();
        self
    }

    pub fn min_date(mut self, date: Option<CalendarDate>) -> Self {
        self.min_date = date;
        self
    }

    pub fn max_date(mut self, date: Option<CalendarDate>) -> Self {
        self.max_date = date;
        self
    }

    pub fn restricted_dates(mut self, dates: impl IntoIterator<Item = CalendarDate>) -> Self {
        self.restricted_dates = dates.into_iter().collect();
        self
    }

    pub fn show_day_picker(mut self, show: bool) -> Self {
        self.show_day_picker = show;
        self
    }

    pub fn show_month_picker(mut self, show: bool) -> Self {
        self.show_month_picker = show;
        self
    }

    pub fn show_month_picker_as_overlay(mut self, show: bool) -> Self {
        self.show_month_picker_as_overlay = show;
        self.picker_view = if show {
            CalendarPickerView::Days
        } else {
            CalendarPickerView::Months
        };
        self
    }

    pub fn highlight_current_month(mut self, highlight: bool) -> Self {
        self.highlight_current_month = highlight;
        self
    }

    pub fn highlight_selected_month(mut self, highlight: bool) -> Self {
        self.highlight_selected_month = highlight;
        self
    }

    pub fn show_go_to_today(mut self, show: bool) -> Self {
        self.show_go_to_today = show;
        self
    }

    pub fn show_week_numbers(mut self, show: bool) -> Self {
        self.show_week_numbers = show;
        self
    }

    pub fn show_six_weeks_by_default(mut self, show: bool) -> Self {
        self.show_six_weeks = show;
        self
    }

    pub fn show_close_button(mut self, show: bool) -> Self {
        self.show_close_button = show;
        self
    }

    pub fn all_focusable(mut self, all_focusable: bool) -> Self {
        self.all_focusable = all_focusable;
        self
    }

    pub fn on_select_date(
        mut self,
        listener: impl FnMut(CalendarDate, &[CalendarDate], &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select_date = Some(Box::new(listener));
        self
    }

    pub fn on_dismiss(mut self, listener: impl FnMut(&mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Box::new(listener));
        self
    }

    pub fn selected_date(&self) -> Option<CalendarDate> {
        self.selected
    }

    pub fn navigated_date(&self) -> CalendarDate {
        self.navigated_day
    }

    pub fn set_value(&mut self, value: Option<CalendarDate>, cx: &mut Context<Self>) {
        self.controlled_value = true;
        self.selected = value;
        if let Some(value) = value {
            self.navigate_to(value);
        }
        cx.notify();
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(handle) = self.focus_handles.get(&self.navigated_day) {
            window.focus(handle, cx);
        }
    }

    fn navigate_to(&mut self, date: CalendarDate) {
        self.navigated_day = date;
        self.navigated_month = first_of_month(date);
        self.month_grid_focus = Some(date.month());
        self.year_grid_focus = Some(date.year());
        self.picker_view = CalendarPickerView::Days;
        self.focus_after_render = true;
    }

    fn is_disabled_date(&self, date: CalendarDate) -> bool {
        self.min_date.is_some_and(|min| date < min)
            || self.max_date.is_some_and(|max| date > max)
            || self.restricted_dates.contains(&date)
    }

    fn range_for(&self, date: CalendarDate) -> Vec<CalendarDate> {
        let range_type = self.effective_range_type();
        let mut dates = match range_type {
            CalendarRangeType::Day => vec![date],
            CalendarRangeType::Week | CalendarRangeType::WorkWeek => {
                let start = start_of_week(date, self.first_day_of_week);
                (0..7)
                    .filter_map(|offset| {
                        start.checked_add_signed(ChronoDuration::days(i64::from(offset)))
                    })
                    .filter(|day| {
                        range_type != CalendarRangeType::WorkWeek
                            || self.work_week_days.contains(&day.weekday())
                    })
                    .collect()
            }
            CalendarRangeType::Month => {
                let start = first_of_month(date);
                let count = days_in_month(date.year(), date.month());
                (0..count)
                    .filter_map(|offset| {
                        start.checked_add_signed(ChronoDuration::days(i64::from(offset)))
                    })
                    .collect()
            }
        };
        dates.retain(|day| {
            !self.min_date.is_some_and(|min| *day < min)
                && !self.max_date.is_some_and(|max| *day > max)
        });
        dates
    }

    fn effective_range_type(&self) -> CalendarRangeType {
        if self.range_type != CalendarRangeType::WorkWeek {
            return self.range_type;
        }
        let weekdays: Vec<_> = self
            .work_week_days
            .iter()
            .map(|day| day.num_days_from_sunday())
            .collect();
        let mut sorted = weekdays.clone();
        sorted.sort_unstable();
        sorted.dedup();
        let contiguous = sorted.len() > 0 && sorted.windows(2).all(|pair| pair[1] == pair[0] + 1);
        if contiguous {
            CalendarRangeType::WorkWeek
        } else {
            CalendarRangeType::Week
        }
    }

    fn select_date(&mut self, date: CalendarDate, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_disabled_date(date) {
            return;
        }
        self.navigate_to(date);
        let selection = self.range_for(date);
        if !self.controlled_value {
            self.selected = Some(date);
        }
        if let Some(listener) = &mut self.on_select_date {
            listener(date, &selection, window, cx);
        }
        cx.notify();
    }

    fn navigate_month(&mut self, offset: i32, focus_day: bool) {
        let source = self.navigated_day;
        let target = shift_month(source, offset);
        self.navigated_month = first_of_month(target);
        self.navigated_day = target;
        self.month_grid_focus = Some(target.month());
        self.year_grid_focus = Some(target.year());
        if focus_day {
            self.picker_view = CalendarPickerView::Days;
            self.focus_after_render = true;
        }
    }

    fn navigate_year(&mut self, offset: i32) {
        let target_year = self.navigated_day.year().saturating_add(offset);
        let target = date_in_month(
            target_year,
            self.navigated_day.month(),
            self.navigated_day.day(),
        );
        self.navigated_day = target;
        self.navigated_month = first_of_month(target);
        self.month_grid_focus = Some(target.month());
        self.year_grid_focus = Some(target.year());
        self.focus_after_render = true;
    }

    fn month_in_bounds(&self, year: i32, month: u32) -> bool {
        let Some(start) = NaiveDate::from_ymd_opt(year, month, 1) else {
            return false;
        };
        let end = start + ChronoDuration::days(days_in_month(year, month) as i64 - 1);
        !self.min_date.is_some_and(|min| end < min) && !self.max_date.is_some_and(|max| start > max)
    }

    fn move_to_available(&self, initial: CalendarDate, direction: i64) -> CalendarDate {
        if !self.is_disabled_date(initial) {
            return initial;
        }
        let mut date = initial;
        for _ in 0..370 {
            let Some(next) = date.checked_add_signed(ChronoDuration::days(direction)) else {
                break;
            };
            date = next;
            if !self.is_disabled_date(date) {
                return date;
            }
        }
        initial
    }

    fn handle_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.handle_picker_grid_key(event, window, cx) {
            return;
        }
        let key = event.keystroke.key.to_ascii_lowercase();
        let mut target = self.navigated_day;
        let direction;
        match key.as_str() {
            "arrowleft" | "left" => direction = -1,
            "arrowright" | "right" => direction = 1,
            "arrowup" | "up" => direction = -7,
            "arrowdown" | "down" => direction = 7,
            "home" => {
                let offset = (weekday_index(target.weekday()) + 7
                    - weekday_index(self.first_day_of_week))
                    % 7;
                target -= ChronoDuration::days(offset as i64);
                direction = 1;
            }
            "end" => {
                let offset = (weekday_index(target.weekday()) + 7
                    - weekday_index(self.first_day_of_week))
                    % 7;
                target += ChronoDuration::days((6 - offset) as i64);
                direction = -1;
            }
            "pageup" | "pagedown" if self.picker_view == CalendarPickerView::Days => {
                let amount = if key == "pageup" { -1 } else { 1 };
                if event.keystroke.modifiers.control || event.keystroke.modifiers.platform {
                    self.navigate_year(amount);
                } else {
                    self.navigate_month(amount, true);
                }
                cx.notify();
                return;
            }
            "escape" => {
                if let Some(listener) = &mut self.on_dismiss {
                    listener(window, cx);
                }
                return;
            }
            _ => return,
        }
        if direction != 0 {
            if matches!(key.as_str(), "home" | "end") {
                target = self.move_to_available(target, direction);
            } else {
                target = self.move_to_available(
                    target + ChronoDuration::days(direction),
                    direction.signum(),
                );
            }
            self.navigate_to(target);
            cx.notify();
        }
    }

    fn handle_picker_grid_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.to_ascii_lowercase();
        let focused_month = self
            .month_focus_handles
            .iter()
            .find_map(|(month, handle)| handle.is_focused(window).then_some(*month));
        if let Some(month) = focused_month {
            let current = month as i32 - 1;
            let delta = match key.as_str() {
                "arrowleft" | "left" => -1,
                "arrowright" | "right" => 1,
                "arrowup" | "up" => -4,
                "arrowdown" | "down" => 4,
                "home" => -current.rem_euclid(4),
                "end" => 3 - current.rem_euclid(4),
                _ => return false,
            };
            let step = match key.as_str() {
                "arrowup" | "up" => -4,
                "arrowdown" | "down" => 4,
                _ => delta.signum(),
            };
            let mut candidate = current + delta;
            while (0..12).contains(&candidate) {
                if matches!(key.as_str(), "arrowleft" | "left" | "arrowright" | "right")
                    && candidate / 4 != current / 4
                {
                    break;
                }
                let next_month = candidate as u32 + 1;
                if self.all_focusable
                    || self.month_in_bounds(self.navigated_month.year(), next_month)
                {
                    self.month_grid_focus = Some(next_month);
                    if let Some(handle) = self.month_focus_handles.get(&next_month) {
                        window.focus(handle, cx);
                    }
                    cx.stop_propagation();
                    cx.notify();
                    return true;
                }
                candidate += step;
            }
            cx.stop_propagation();
            return true;
        }

        let focused_year = self
            .year_focus_handles
            .iter()
            .find_map(|(year, handle)| handle.is_focused(window).then_some(*year));
        if let Some(year) = focused_year {
            let current = year - self.year_range_start;
            let delta = match key.as_str() {
                "arrowleft" | "left" => -1,
                "arrowright" | "right" => 1,
                "arrowup" | "up" => -4,
                "arrowdown" | "down" => 4,
                "home" => -current.rem_euclid(4),
                "end" => 3 - current.rem_euclid(4),
                _ => return false,
            };
            let step = match key.as_str() {
                "arrowup" | "up" => -4,
                "arrowdown" | "down" => 4,
                _ => delta.signum(),
            };
            let mut candidate = year + delta;
            let range_end = self.year_range_start + 11;
            while (self.year_range_start..=range_end).contains(&candidate) {
                if matches!(key.as_str(), "arrowleft" | "left" | "arrowright" | "right")
                    && (candidate - self.year_range_start) / 4 != current / 4
                {
                    break;
                }
                let in_bounds = !self.min_date.is_some_and(|min| candidate < min.year())
                    && !self.max_date.is_some_and(|max| candidate > max.year());
                if self.all_focusable || in_bounds {
                    self.year_grid_focus = Some(candidate);
                    if let Some(handle) = self.year_focus_handles.get(&candidate) {
                        window.focus(handle, cx);
                    }
                    cx.stop_propagation();
                    cx.notify();
                    return true;
                }
                candidate += step;
            }
            cx.stop_propagation();
            return true;
        }
        false
    }

    fn render_navigation_button(
        &self,
        id: impl Into<ElementId>,
        label: SharedString,
        glyph: &'static str,
        disabled: bool,
        cx: &mut Context<Self>,
        listener: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<gpui::Div> {
        let colors = self.theme.colors;
        let mut button = div()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(label)
            .flex()
            .items_center()
            .justify_center()
            .size(px(32.0))
            .rounded_md()
            .text_color(if disabled {
                colors.foreground_disabled.to_gpui()
            } else {
                colors.foreground1.to_gpui()
            })
            .bg(colors.background1.to_gpui())
            .child(glyph);
        if !disabled || self.all_focusable {
            button = button.focusable().tab_stop(!disabled);
        }
        if !disabled {
            let listener: Rc<dyn Fn(&mut Self, &mut Window, &mut Context<Self>)> =
                Rc::new(listener);
            let click_listener = listener.clone();
            button = button
                .hover(move |style| style.bg(colors.subtle_hover.to_gpui()))
                .on_click(cx.listener(move |this, _, window, cx| click_listener(this, window, cx)))
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key.eq_ignore_ascii_case("enter")
                        || event.keystroke.key.eq_ignore_ascii_case("space")
                    {
                        listener(this, window, cx);
                        cx.stop_propagation();
                    }
                }));
        }
        button
    }

    fn render_day_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        let colors = self.theme.colors;
        let date = self.navigated_month;
        let month_label = format!(
            "{} {}",
            self.strings.months[date.month0() as usize],
            date.year()
        );
        let previous_month = shift_month(date, -1);
        let next_month = shift_month(date, 1);
        let can_previous = self
            .min_date
            .is_none_or(|min| month_end(previous_month) >= min);
        let can_next = self
            .max_date
            .is_none_or(|max| first_of_month(next_month) <= max);
        let mut previous = self.render_navigation_button(
            "calendar-previous-month",
            self.strings.previous_month.clone(),
            "‹",
            !can_previous,
            cx,
            |this, _, cx| {
                this.navigate_month(-1, false);
                cx.notify();
            },
        );
        if self.show_month_picker_as_overlay && self.show_month_picker {
            previous = previous.tab_stop(false);
        }
        let next = self.render_navigation_button(
            "calendar-next-month",
            self.strings.next_month.clone(),
            "›",
            !can_next,
            cx,
            |this, _, cx| {
                this.navigate_month(1, false);
                cx.notify();
            },
        );
        let mut header_text = div()
            .id("calendar-month-header")
            .flex()
            .items_center()
            .justify_center()
            .px(px(Spacing::SMALL))
            .h(px(32.0))
            .text_color(colors.foreground1.to_gpui())
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(month_label.clone());
        if self.show_month_picker_as_overlay && self.show_month_picker {
            header_text = header_text
                .role(gpui::Role::Button)
                .focusable()
                .tab_stop(true)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.picker_view = CalendarPickerView::Months;
                    cx.notify();
                }));
        }
        let mut header = div()
            .flex()
            .items_center()
            .justify_between()
            .w_full()
            .child(previous)
            .child(header_text)
            .child(next);
        if self.show_close_button {
            let close = self.render_navigation_button(
                "calendar-close",
                self.strings.close.clone(),
                "×",
                false,
                cx,
                |this, window, cx| {
                    if let Some(listener) = &mut this.on_dismiss {
                        listener(window, cx);
                    }
                },
            );
            header = header.child(close);
        }

        let first_index = weekday_index(self.first_day_of_week);
        let weekdays = div()
            .flex()
            .items_center()
            .w_full()
            .children((0..7).map(|offset| {
                let day = (first_index + offset) % 7;
                div()
                    .id(format!("calendar-weekday-{day}"))
                    .role(gpui::Role::ColumnHeader)
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_1()
                    .h(px(28.0))
                    .text_color(colors.foreground2.to_gpui())
                    .text_size(px(12.0))
                    .child(self.strings.weekdays_short[day as usize].clone())
            }));

        let dates = visible_dates(date, self.first_day_of_week, self.show_six_weeks);
        let selected_dates = self
            .selected
            .map(|selected| self.range_for(selected))
            .unwrap_or_default();
        let mut grid = div()
            .id("calendar-date-grid")
            .role(gpui::Role::Grid)
            .aria_label(format!("{} {}", self.strings.date_grid, month_label))
            .flex()
            .flex_col()
            .w_full();
        for (week_index, week) in dates.chunks(7).enumerate() {
            let mut row = div()
                .id(format!("calendar-week-{week_index}"))
                .role(gpui::Role::Row)
                .flex()
                .items_center()
                .w_full();
            if self.show_week_numbers {
                let week_number = week
                    .last()
                    .map(|date| week_number(*date, self.first_day_of_week, self.first_week_of_year))
                    .unwrap_or(0);
                row = row.child(
                    div()
                        .id(format!("calendar-week-number-{week_index}"))
                        .role(gpui::Role::RowHeader)
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(28.0))
                        .text_color(colors.foreground2.to_gpui())
                        .text_size(px(11.0))
                        .child(week_number.to_string()),
                );
            }
            for date in week {
                let date = *date;
                let is_selected = selected_dates.contains(&date);
                let is_today = date == self.today;
                let in_month = date.month() == self.navigated_month.month()
                    && date.year() == self.navigated_month.year();
                let disabled = self.is_disabled_date(date);
                let active = date == self.navigated_day;
                let accessible_name = format!(
                    "{}, {}{}{}",
                    date.format("%A, %B %-d, %Y"),
                    if is_selected {
                        self.strings.selected.as_ref()
                    } else {
                        ""
                    },
                    if is_today {
                        self.strings.today.as_ref()
                    } else {
                        ""
                    },
                    if disabled {
                        self.strings.unavailable.as_ref()
                    } else {
                        ""
                    }
                );
                let focus_handle = self
                    .focus_handles
                    .entry(date)
                    .or_insert_with(|| cx.focus_handle())
                    .clone();
                let mut day = div()
                    .id(format!("calendar-day-{date}"))
                    .role(gpui::Role::GridCell)
                    .aria_label(accessible_name)
                    .aria_selected(is_selected)
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_1()
                    .size(px(36.0))
                    .m(px(1.0))
                    .rounded_full()
                    .track_focus(&focus_handle)
                    .text_size(px(13.0))
                    .font_weight(if active || is_selected {
                        gpui::FontWeight::SEMIBOLD
                    } else {
                        gpui::FontWeight::NORMAL
                    })
                    .text_color(if disabled {
                        colors.foreground_disabled.to_gpui()
                    } else if !in_month {
                        colors.foreground2.to_gpui()
                    } else {
                        colors.foreground1.to_gpui()
                    })
                    .bg(if is_selected {
                        colors.brand_background.to_gpui()
                    } else if is_today {
                        colors.background2.to_gpui()
                    } else {
                        colors.background1.to_gpui()
                    })
                    .child(date.day().to_string());
                if !disabled || self.all_focusable {
                    day = day.focusable().tab_stop(active);
                }
                if !disabled {
                    day = day
                        .hover(move |style| {
                            if is_selected {
                                style.bg(colors.brand_background_hover.to_gpui())
                            } else {
                                style.bg(colors.subtle_hover.to_gpui())
                            }
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.select_date(date, window, cx)
                        }));
                }
                row = row.child(day);
            }
            grid = grid.child(row);
        }
        if self.focus_after_render && self.picker_view == CalendarPickerView::Days {
            if let Some(handle) = self.focus_handles.get(&self.navigated_day) {
                window.focus(handle, cx);
                self.focus_after_render = false;
            }
        }
        let mut panel = div()
            .id("calendar-day-panel")
            .flex()
            .flex_col()
            .gap(px(Spacing::XS))
            .min_w(px(292.0))
            .child(header)
            .child(weekdays)
            .child(grid);
        if self.show_go_to_today {
            let today_disabled = self.navigated_month.year() == self.today.year()
                && self.navigated_month.month() == self.today.month()
                && self.navigated_day == self.today;
            let today_button = self.render_navigation_button(
                "calendar-go-to-today",
                self.strings.go_to_today.clone(),
                "Today",
                today_disabled,
                cx,
                |this, _, cx| {
                    this.navigate_to(this.today);
                    cx.notify();
                },
            );
            panel = panel.child(today_button);
        }
        panel
    }

    fn render_month_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        let colors = self.theme.colors;
        if self.picker_view == CalendarPickerView::Years {
            let start_year = self.year_range_start;
            let previous_range_allowed = self
                .min_date
                .is_none_or(|min| start_year.saturating_sub(12) + 11 >= min.year());
            let next_range_allowed = self
                .max_date
                .is_none_or(|max| start_year + 12 <= max.year());
            let previous = self.render_navigation_button(
                "calendar-previous-year-range",
                self.strings.previous_year_range.clone(),
                "‹",
                !previous_range_allowed,
                cx,
                |this, _, cx| {
                    this.year_range_start -= 12;
                    this.year_grid_focus = Some(this.year_range_start);
                    this.focus_after_render = true;
                    cx.notify();
                },
            );
            let next = self.render_navigation_button(
                "calendar-next-year-range",
                self.strings.next_year_range.clone(),
                "›",
                !next_range_allowed,
                cx,
                |this, _, cx| {
                    this.year_range_start += 12;
                    this.year_grid_focus = Some(this.year_range_start);
                    this.focus_after_render = true;
                    cx.notify();
                },
            );
            let mut header = div()
                .flex()
                .items_center()
                .justify_between()
                .w_full()
                .child(previous)
                .child(
                    div()
                        .id("calendar-year-range-button")
                        .role(gpui::Role::Button)
                        .aria_label(self.strings.year_grid.clone())
                        .focusable()
                        .tab_stop(true)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.picker_view = CalendarPickerView::Months;
                            this.month_grid_focus = Some(this.navigated_month.month());
                            this.focus_after_render = true;
                            cx.notify();
                        }))
                        .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                            if event.keystroke.key.eq_ignore_ascii_case("enter")
                                || event.keystroke.key.eq_ignore_ascii_case("space")
                            {
                                this.picker_view = CalendarPickerView::Months;
                                this.month_grid_focus = Some(this.navigated_month.month());
                                this.focus_after_render = true;
                                cx.stop_propagation();
                                cx.notify();
                            }
                        }))
                        .child(format!("{}–{}", start_year, start_year + 11)),
                )
                .child(next);
            if self.show_month_picker_as_overlay {
                header = header.child(" ");
            }
            let mut grid = div()
                .id("calendar-year-grid")
                .role(gpui::Role::Grid)
                .aria_label(format!(
                    "{} {}–{}",
                    self.strings.year_grid,
                    start_year,
                    start_year + 11
                ))
                .flex()
                .flex_col()
                .gap(px(Spacing::XS));
            self.year_focus_handles
                .retain(|year, _| (*year >= start_year) && (*year <= start_year + 11));
            let active_year = self.year_grid_focus.unwrap_or(self.navigated_day.year());
            for row_index in 0..3 {
                let mut row = div()
                    .id(format!("calendar-year-row-{row_index}"))
                    .role(gpui::Role::Row)
                    .flex()
                    .w_full();
                for column in 0..4 {
                    let year = start_year + row_index * 4 + column;
                    let selected = self
                        .selected
                        .is_some_and(|selected| selected.year() == year);
                    let disabled = self.min_date.is_some_and(|min| year < min.year())
                        || self.max_date.is_some_and(|max| year > max.year());
                    let focus_handle = self
                        .year_focus_handles
                        .entry(year)
                        .or_insert_with(|| cx.focus_handle())
                        .clone();
                    let mut button = div()
                        .id(format!("calendar-year-{year}"))
                        .role(gpui::Role::GridCell)
                        .aria_label(year.to_string())
                        .aria_selected(selected)
                        .track_focus(&focus_handle)
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_1()
                        .h(px(40.0))
                        .rounded_md()
                        .text_color(if disabled {
                            colors.foreground_disabled.to_gpui()
                        } else {
                            colors.foreground1.to_gpui()
                        })
                        .bg(if selected {
                            colors.background1_selected.to_gpui()
                        } else {
                            colors.background1.to_gpui()
                        })
                        .child(year.to_string());
                    if !disabled || self.all_focusable {
                        button = button.focusable().tab_stop(active_year == year);
                    }
                    if !disabled {
                        button = button
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.select_year(year);
                                cx.notify();
                            }))
                            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                                if event.keystroke.key.eq_ignore_ascii_case("enter")
                                    || event.keystroke.key.eq_ignore_ascii_case("space")
                                {
                                    this.select_year(year);
                                    cx.stop_propagation();
                                    cx.notify();
                                }
                            }));
                    }
                    row = row.child(button);
                }
                grid = grid.child(row);
            }
            let panel = div()
                .id("calendar-year-panel")
                .flex()
                .flex_col()
                .gap(px(Spacing::SMALL))
                .min_w(px(220.0))
                .child(header)
                .child(grid);
            if self.focus_after_render {
                if let Some(handle) = self.year_focus_handles.get(&active_year) {
                    window.focus(handle, cx);
                    self.focus_after_render = false;
                }
            }
            return panel;
        }

        let year = self.navigated_month.year();
        let previous_year_allowed = self
            .min_date
            .is_none_or(|min| year.saturating_sub(1) >= min.year());
        let next_year_allowed = self
            .max_date
            .is_none_or(|max| year.saturating_add(1) <= max.year());
        let previous = self.render_navigation_button(
            "calendar-previous-year",
            self.strings.previous_year.clone(),
            "‹",
            !previous_year_allowed,
            cx,
            |this, _, cx| {
                this.navigate_year(-1);
                cx.notify();
            },
        );
        let next = self.render_navigation_button(
            "calendar-next-year",
            self.strings.next_year.clone(),
            "›",
            !next_year_allowed,
            cx,
            |this, _, cx| {
                this.navigate_year(1);
                cx.notify();
            },
        );
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .w_full()
            .child(previous)
            .child(
                div()
                    .id("calendar-year-header")
                    .role(gpui::Role::Button)
                    .aria_label(self.strings.year_grid.clone())
                    .focusable()
                    .tab_stop(true)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.year_range_start = this
                            .selected
                            .map_or(this.navigated_day.year(), |d| d.year());
                        this.year_grid_focus = Some(
                            this.selected
                                .map_or(this.navigated_day.year(), |date| date.year()),
                        );
                        this.picker_view = CalendarPickerView::Years;
                        this.focus_after_render = true;
                        cx.notify();
                    }))
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                        if event.keystroke.key.eq_ignore_ascii_case("enter")
                            || event.keystroke.key.eq_ignore_ascii_case("space")
                        {
                            this.year_range_start = this
                                .selected
                                .map_or(this.navigated_day.year(), |d| d.year());
                            this.year_grid_focus = Some(
                                this.selected
                                    .map_or(this.navigated_day.year(), |date| date.year()),
                            );
                            this.picker_view = CalendarPickerView::Years;
                            this.focus_after_render = true;
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }))
                    .child(year.to_string()),
            )
            .child(next);
        let mut grid = div()
            .id("calendar-month-grid")
            .role(gpui::Role::Grid)
            .aria_label(format!("{} {year}", self.strings.month_grid))
            .flex()
            .flex_col()
            .gap(px(Spacing::XS));
        self.month_focus_handles
            .retain(|month, _| (1..=12).contains(month));
        let active_month = self
            .month_grid_focus
            .unwrap_or(self.navigated_month.month());
        for row_index in 0..3 {
            let mut row = div()
                .id(format!("calendar-month-row-{row_index}"))
                .role(gpui::Role::Row)
                .flex()
                .w_full();
            for column in 0..4 {
                let month = row_index * 4 + column + 1;
                let selected = self
                    .selected
                    .is_some_and(|date| date.year() == year && date.month() == month as u32);
                let active = active_month == month as u32;
                let in_bounds = self.month_in_bounds(year, month as u32);
                let month_name = self.strings.short_months[month as usize - 1].clone();
                let focus_handle = self
                    .month_focus_handles
                    .entry(month as u32)
                    .or_insert_with(|| cx.focus_handle())
                    .clone();
                let mut button = div()
                    .id(format!("calendar-month-{month}"))
                    .role(gpui::Role::GridCell)
                    .aria_label(format!(
                        "{} {year}",
                        self.strings.months[month as usize - 1]
                    ))
                    .aria_selected(active)
                    .track_focus(&focus_handle)
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_1()
                    .h(px(40.0))
                    .rounded_md()
                    .text_color(if in_bounds {
                        colors.foreground1.to_gpui()
                    } else {
                        colors.foreground_disabled.to_gpui()
                    })
                    .bg(if selected && self.highlight_selected_month {
                        colors.background1_selected.to_gpui()
                    } else if self.highlight_current_month
                        && self.today.year() == year
                        && self.today.month() == month as u32
                    {
                        colors.background2.to_gpui()
                    } else {
                        colors.background1.to_gpui()
                    })
                    .child(month_name);
                if in_bounds || self.all_focusable {
                    button = button.focusable().tab_stop(active);
                }
                if in_bounds {
                    button = button
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.select_month(month as u32, window, cx);
                        }))
                        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                            if event.keystroke.key.eq_ignore_ascii_case("enter")
                                || event.keystroke.key.eq_ignore_ascii_case("space")
                            {
                                this.select_month(month as u32, window, cx);
                                cx.stop_propagation();
                            }
                        }));
                }
                row = row.child(button);
            }
            grid = grid.child(row);
        }
        let panel = div()
            .id("calendar-month-panel")
            .flex()
            .flex_col()
            .gap(px(Spacing::SMALL))
            .min_w(px(220.0))
            .child(header)
            .child(grid);
        if self.focus_after_render && self.picker_view == CalendarPickerView::Months {
            if let Some(handle) = self.month_focus_handles.get(&active_month) {
                window.focus(handle, cx);
                self.focus_after_render = false;
            }
        }
        panel
    }

    fn select_month(&mut self, month: u32, window: &mut Window, cx: &mut Context<Self>) {
        let day = self.navigated_day.day();
        let target = date_in_month(self.navigated_month.year(), month, day);
        if !self.month_in_bounds(target.year(), target.month()) {
            return;
        }
        self.navigated_day = target;
        self.navigated_month = first_of_month(target);
        self.month_grid_focus = Some(month);
        if self.show_month_picker_as_overlay {
            self.picker_view = CalendarPickerView::Days;
            self.focus_after_render = true;
        } else if !self.show_day_picker {
            self.select_date(target, window, cx);
            return;
        }
        cx.notify();
    }

    fn select_year(&mut self, year: i32) {
        let target = date_in_month(year, self.navigated_day.month(), self.navigated_day.day());
        if self.min_date.is_some_and(|min| target < min) {
            let min = self.min_date.unwrap();
            self.navigated_day = date_in_month(year, min.month(), min.day());
        } else if self.max_date.is_some_and(|max| target > max) {
            let max = self.max_date.unwrap();
            self.navigated_day = date_in_month(year, max.month(), max.day());
        } else {
            self.navigated_day = target;
        }
        self.navigated_month = first_of_month(self.navigated_day);
        self.year_range_start = year;
        self.month_grid_focus = Some(self.navigated_month.month());
        self.picker_view = CalendarPickerView::Months;
        self.focus_after_render = true;
    }
}

impl Render for Calendar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div()
            .id(self.id.clone())
            .relative()
            .flex()
            .items_start()
            .gap(px(Spacing::MEDIUM))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.handle_key(event, window, cx)
            }));

        if self.show_month_picker_as_overlay && self.picker_view != CalendarPickerView::Days {
            root = root.child(self.render_month_panel(window, cx));
        } else {
            if self.show_day_picker {
                root = root.child(self.render_day_panel(window, cx));
            }
            if self.show_month_picker && !self.show_month_picker_as_overlay {
                root = root.child(self.render_month_panel(window, cx));
            }
        }
        root
    }
}

/// A date cell used by the exported CalendarDayGrid and Calendar views.
struct CalendarDayCell {
    pub date: CalendarDate,
    pub selected: bool,
    pub today: bool,
    pub in_month: bool,
    pub disabled: bool,
    pub all_focusable: bool,
    pub navigated: bool,
    focus_handle: Option<FocusHandle>,
    theme: ResolvedTheme,
    strings: CalendarStrings,
}

impl CalendarDayCell {
    pub fn new(date: CalendarDate, theme: ResolvedTheme) -> Self {
        Self {
            date,
            selected: false,
            today: false,
            in_month: true,
            disabled: false,
            all_focusable: false,
            navigated: false,
            focus_handle: None,
            theme,
            strings: CalendarStrings::default(),
        }
    }
    pub fn selected(mut self, value: bool) -> Self {
        self.selected = value;
        self
    }
    pub fn today(mut self, value: bool) -> Self {
        self.today = value;
        self
    }
    pub fn in_month(mut self, value: bool) -> Self {
        self.in_month = value;
        self
    }
    pub fn disabled(mut self, value: bool) -> Self {
        self.disabled = value;
        self
    }
    pub fn all_focusable(mut self, value: bool) -> Self {
        self.all_focusable = value;
        self
    }
    pub fn navigated(mut self, value: bool) -> Self {
        self.navigated = value;
        self
    }
    fn focus_handle(mut self, handle: FocusHandle) -> Self {
        self.focus_handle = Some(handle);
        self
    }
    pub fn strings(mut self, strings: CalendarStrings) -> Self {
        self.strings = strings;
        self
    }
    pub fn render(self) -> Stateful<gpui::Div> {
        let colors = self.theme.colors;
        let label = format!(
            "{}{}{}{}",
            self.date.format("%A, %B %-d, %Y"),
            if self.selected {
                format!(", {}", self.strings.selected)
            } else {
                String::new()
            },
            if self.today {
                format!(", {}", self.strings.today)
            } else {
                String::new()
            },
            if self.disabled {
                format!(", {}", self.strings.unavailable)
            } else {
                String::new()
            }
        );
        let mut day = div()
            .id(format!("calendar-day-{}", self.date))
            .role(gpui::Role::GridCell)
            .aria_label(label)
            .aria_selected(self.selected)
            .flex()
            .items_center()
            .justify_center()
            .size(px(36.0))
            .rounded_full()
            .text_color(if self.disabled {
                colors.foreground_disabled.to_gpui()
            } else if !self.in_month {
                colors.foreground2.to_gpui()
            } else {
                colors.foreground1.to_gpui()
            })
            .bg(if self.selected {
                colors.brand_background.to_gpui()
            } else if self.today {
                colors.background2.to_gpui()
            } else {
                colors.background1.to_gpui()
            })
            .child(self.date.day().to_string());
        if !self.disabled || self.all_focusable {
            day = day.focusable().tab_stop(self.navigated);
            if let Some(handle) = &self.focus_handle {
                day = day.track_focus(handle);
            }
        }
        day
    }
}

/// Reusable date-grid part with Fluent grid and row semantics.
pub struct CalendarDayGrid {
    pub month: CalendarDate,
    pub navigated_date: CalendarDate,
    pub first_day_of_week: Weekday,
    pub first_week_of_year: FirstWeekOfYear,
    pub date_range_type: CalendarRangeType,
    pub days_to_select_in_day_view: i64,
    pub work_week_days: Vec<Weekday>,
    pub show_six_weeks: bool,
    pub show_week_numbers: bool,
    pub all_focusable: bool,
    pub rtl: bool,
    pub selected_dates: Vec<CalendarDate>,
    pub restricted_dates: Vec<CalendarDate>,
    pub min_date: Option<CalendarDate>,
    pub max_date: Option<CalendarDate>,
    pub today: CalendarDate,
    pub strings: CalendarStrings,
    on_select_date: Option<SharedSelectDateListener>,
    on_navigate_date: Option<SharedNavigateDateListener>,
    theme: ResolvedTheme,
    focus_handles: HashMap<CalendarDate, FocusHandle>,
    focused_date: CalendarDate,
    focus_after_render: bool,
}

impl CalendarDayGrid {
    pub fn new(month: CalendarDate, theme: ResolvedTheme) -> Self {
        Self {
            month: first_of_month(month),
            navigated_date: month,
            first_day_of_week: Weekday::Sun,
            first_week_of_year: FirstWeekOfYear::FirstDay,
            date_range_type: CalendarRangeType::Day,
            days_to_select_in_day_view: 1,
            work_week_days: vec![
                Weekday::Mon,
                Weekday::Tue,
                Weekday::Wed,
                Weekday::Thu,
                Weekday::Fri,
            ],
            show_six_weeks: false,
            show_week_numbers: false,
            all_focusable: false,
            rtl: false,
            selected_dates: Vec::new(),
            restricted_dates: Vec::new(),
            min_date: None,
            max_date: None,
            today: Local::now().date_naive(),
            strings: CalendarStrings::default(),
            on_select_date: None,
            on_navigate_date: None,
            theme,
            focus_handles: HashMap::new(),
            focused_date: month,
            focus_after_render: false,
        }
    }
    pub fn navigated_date(mut self, date: CalendarDate) -> Self {
        self.navigated_date = date;
        self.month = first_of_month(date);
        self.focused_date = date;
        self
    }
    /// Use Fluent's RTL-safe left/right day movement.
    pub fn rtl(mut self, rtl: bool) -> Self {
        self.rtl = rtl;
        self
    }
    pub fn first_day_of_week(mut self, weekday: Weekday) -> Self {
        self.first_day_of_week = weekday;
        self
    }
    pub fn first_week_of_year(mut self, rule: FirstWeekOfYear) -> Self {
        self.first_week_of_year = rule;
        self
    }
    pub fn date_range_type(mut self, range_type: CalendarRangeType) -> Self {
        self.date_range_type = range_type;
        self
    }
    pub fn days_to_select_in_day_view(mut self, days: i64) -> Self {
        self.days_to_select_in_day_view = days;
        self
    }
    pub fn work_week_days(mut self, days: impl IntoIterator<Item = Weekday>) -> Self {
        self.work_week_days = days.into_iter().collect();
        self
    }
    pub fn all_focusable(mut self, enabled: bool) -> Self {
        self.all_focusable = enabled;
        self
    }
    pub fn show_six_weeks(mut self, show: bool) -> Self {
        self.show_six_weeks = show;
        self
    }
    pub fn show_week_numbers(mut self, show: bool) -> Self {
        self.show_week_numbers = show;
        self
    }
    pub fn selected_dates(mut self, dates: impl IntoIterator<Item = CalendarDate>) -> Self {
        self.selected_dates = dates.into_iter().collect();
        self
    }
    pub fn restricted_dates(mut self, dates: impl IntoIterator<Item = CalendarDate>) -> Self {
        self.restricted_dates = dates.into_iter().collect();
        self
    }
    pub fn bounds(mut self, min: Option<CalendarDate>, max: Option<CalendarDate>) -> Self {
        self.min_date = min;
        self.max_date = max;
        self
    }
    pub fn today(mut self, today: CalendarDate) -> Self {
        self.today = today;
        self
    }
    pub fn strings(mut self, strings: CalendarStrings) -> Self {
        self.strings = strings;
        self
    }
    pub fn on_select_date(
        mut self,
        listener: impl FnMut(CalendarDate, &[CalendarDate], &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select_date = Some(Rc::new(RefCell::new(Box::new(listener))));
        self
    }
    pub fn on_navigate_date(
        mut self,
        listener: impl FnMut(CalendarDate, bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_navigate_date = Some(Rc::new(RefCell::new(Box::new(listener))));
        self
    }
    /// Turn this builder into a focus-managed GPUI view. The no-argument
    /// `render` method remains available for static layout composition.
    pub fn into_view(self, cx: &mut App) -> gpui::Entity<Self> {
        cx.new(|_| self)
    }

    /// Update the controlled navigation date after handling `on_navigate_date`.
    pub fn set_navigated_date(&mut self, date: CalendarDate, cx: &mut Context<Self>) {
        self.navigated_date = date;
        self.focused_date = date;
        self.month = first_of_month(date);
        self.focus_after_render = true;
        cx.notify();
    }
    pub fn render(self) -> Stateful<gpui::Div> {
        let dates = visible_dates(self.month, self.first_day_of_week, self.show_six_weeks);
        let colors = self.theme.colors;
        let first_index = weekday_index(self.first_day_of_week);
        let month = self.month;
        let first_day_of_week = self.first_day_of_week;
        let date_range_type = self.date_range_type;
        let days_to_select = self.days_to_select_in_day_view;
        let work_week_days = self.work_week_days.clone();
        let min_date = self.min_date;
        let max_date = self.max_date;
        let restricted_dates = self.restricted_dates.clone();
        let on_select_date = self.on_select_date.clone();
        let on_navigate_date = self.on_navigate_date.clone();
        let navigated_date = self.navigated_date;
        let mut weekdays = div().id("calendar-part-weekdays").flex().w_full();
        if self.show_week_numbers {
            weekdays = weekdays.child(
                div()
                    .id("calendar-part-week-number-header")
                    .role(gpui::Role::ColumnHeader)
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(32.0))
                    .h(px(28.0))
                    .text_size(px(11.0))
                    .text_color(colors.foreground2.to_gpui())
                    .child(self.strings.week_number.clone()),
            );
        }
        weekdays = weekdays.children((0..7).map(|offset| {
            let day = (first_index + offset) % 7;
            div()
                .id(format!("calendar-part-weekday-{day}"))
                .role(gpui::Role::ColumnHeader)
                .flex()
                .items_center()
                .justify_center()
                .flex_1()
                .h(px(28.0))
                .text_color(colors.foreground2.to_gpui())
                .child(self.strings.weekdays_short[day as usize].clone())
        }));
        let mut grid = div()
            .id("calendar-part-day-grid")
            .role(gpui::Role::Grid)
            .aria_label(format!(
                "{} {}",
                self.strings.date_grid,
                self.month.format("%B %Y")
            ))
            .flex()
            .flex_col()
            .child(weekdays);
        for (week_index, week) in dates.chunks(7).enumerate() {
            let mut row = div()
                .id(format!("calendar-part-week-{week_index}"))
                .role(gpui::Role::Row)
                .flex()
                .w_full();
            if self.show_week_numbers
                && let Some(first_date) = week.first()
            {
                let number =
                    week_number(*first_date, self.first_day_of_week, self.first_week_of_year);
                row = row.child(
                    div()
                        .id(format!("calendar-part-week-number-{week_index}"))
                        .role(gpui::Role::GridCell)
                        .aria_label(format!("{} {number}", self.strings.week_number))
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(32.0))
                        .h(px(36.0))
                        .text_size(px(11.0))
                        .text_color(colors.foreground2.to_gpui())
                        .child(number.to_string()),
                );
            }
            row = row.children(week.iter().map(|date| {
                let date = *date;
                let disabled = min_date.is_some_and(|min| date < min)
                    || max_date.is_some_and(|max| date > max)
                    || restricted_dates.contains(&date);
                let selected_range = calendar_day_selection_range(
                    date,
                    date_range_type,
                    first_day_of_week,
                    days_to_select,
                    &work_week_days,
                    min_date,
                    max_date,
                    &restricted_dates,
                );
                let mut day = CalendarDayCell::new(date, self.theme)
                    .selected(self.selected_dates.contains(&date))
                    .today(date == self.today)
                    .in_month(date.month() == month.month() && date.year() == month.year())
                    .disabled(disabled)
                    .all_focusable(self.all_focusable)
                    .navigated(date == navigated_date)
                    .strings(self.strings.clone())
                    .render();
                if !disabled {
                    let click_range = selected_range.clone();
                    let click_select = on_select_date.clone();
                    let click_navigate = on_navigate_date.clone();
                    day = day.on_click(move |_, window, cx| {
                        emit_calendar_day_activation(
                            date,
                            &click_range,
                            &click_select,
                            &click_navigate,
                            window,
                            cx,
                        );
                    });
                    let key_range = selected_range;
                    let key_select = on_select_date.clone();
                    let key_navigate = on_navigate_date.clone();
                    day = day.on_key_down(move |event, window, cx| {
                        if event.keystroke.key.eq_ignore_ascii_case("enter")
                            || event.keystroke.key.eq_ignore_ascii_case("space")
                        {
                            emit_calendar_day_activation(
                                date,
                                &key_range,
                                &key_select,
                                &key_navigate,
                                window,
                                cx,
                            );
                            cx.stop_propagation();
                        }
                    });
                }
                day
            }));
            grid = grid.child(row);
        }
        grid
    }

    fn find_available_date(
        &self,
        initial: CalendarDate,
        target: CalendarDate,
        direction: i64,
    ) -> Option<CalendarDate> {
        if !self.is_restricted(target) {
            return Some(target);
        }
        let mut candidate = target;
        loop {
            if candidate == initial
                || self.min_date.is_some_and(|min| candidate < min)
                || self.max_date.is_some_and(|max| candidate > max)
            {
                return None;
            }
            if !self.restricted_dates.contains(&candidate) {
                return Some(candidate);
            }
            candidate = candidate.checked_add_signed(ChronoDuration::days(direction))?;
        }
    }

    fn is_restricted(&self, date: CalendarDate) -> bool {
        self.min_date.is_some_and(|min| date < min)
            || self.max_date.is_some_and(|max| date > max)
            || self.restricted_dates.contains(&date)
    }

    fn move_focus_to_date(
        &mut self,
        date: CalendarDate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focused_date = date;
        if let Some(handle) = self.focus_handles.get(&date) {
            window.focus(handle, cx);
        }
        cx.notify();
    }

    fn handle_day_key(
        &mut self,
        date: CalendarDate,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.to_ascii_lowercase();
        let delta: i64 = match key.as_str() {
            "arrowleft" | "left" if !self.rtl => -1,
            "arrowright" | "right" if !self.rtl => 1,
            "arrowleft" | "left" if self.rtl => 1,
            "arrowright" | "right" if self.rtl => -1,
            "arrowup" | "up" => -7,
            "arrowdown" | "down" => 7,
            _ => return,
        };
        let direction = delta.signum();
        let Some(target) = date.checked_add_signed(ChronoDuration::days(delta)) else {
            return;
        };
        let target = self
            .find_available_date(date, target, direction)
            .or_else(|| self.find_available_date(date, target, -direction));
        let Some(target) = target else {
            return;
        };

        let dates = visible_dates(self.month, self.first_day_of_week, self.show_six_weeks);
        let weeks = dates.chunks(7).collect::<Vec<_>>();
        let target_is_in_focus_zone = weeks.len() > 2
            && weeks[1..weeks.len() - 1]
                .iter()
                .any(|week| week.contains(&target));
        if target_is_in_focus_zone {
            self.move_focus_to_date(target, window, cx);
        } else if let Some(listener) = &self.on_navigate_date {
            (listener.borrow_mut())(target, true, window, cx);
        } else {
            self.month = first_of_month(target);
            self.navigated_date = target;
            self.focused_date = target;
            self.focus_after_render = true;
            cx.notify();
        }
    }
}

impl Render for CalendarDayGrid {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dates = visible_dates(self.month, self.first_day_of_week, self.show_six_weeks);
        let visible_date_set = dates.iter().copied().collect::<HashSet<_>>();
        self.focus_handles
            .retain(|date, _| visible_date_set.contains(date));
        let colors = self.theme.colors;
        let first_index = weekday_index(self.first_day_of_week);
        let month = self.month;
        let mut weekdays = div().id("calendar-view-weekdays").flex().w_full();
        if self.show_week_numbers {
            weekdays = weekdays.child(
                div()
                    .id("calendar-view-week-number-header")
                    .role(gpui::Role::ColumnHeader)
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(32.0))
                    .h(px(28.0))
                    .text_size(px(11.0))
                    .text_color(colors.foreground2.to_gpui())
                    .child(self.strings.week_number.clone()),
            );
        }
        weekdays = weekdays.children((0..7).map(|offset| {
            let day = (first_index + offset) % 7;
            div()
                .id(format!("calendar-view-weekday-{day}"))
                .role(gpui::Role::ColumnHeader)
                .flex()
                .items_center()
                .justify_center()
                .flex_1()
                .h(px(28.0))
                .text_color(colors.foreground2.to_gpui())
                .child(self.strings.weekdays_short[day as usize].clone())
        }));
        let mut grid = div()
            .id("calendar-view-day-grid")
            .role(gpui::Role::Grid)
            .aria_label(format!(
                "{} {}",
                self.strings.date_grid,
                month.format("%B %Y")
            ))
            .flex()
            .flex_col()
            .child(weekdays);
        for (week_index, week) in dates.chunks(7).enumerate() {
            let mut row = div()
                .id(format!("calendar-view-week-{week_index}"))
                .role(gpui::Role::Row)
                .flex()
                .w_full();
            if self.show_week_numbers
                && let Some(first_date) = week.first()
            {
                let number =
                    week_number(*first_date, self.first_day_of_week, self.first_week_of_year);
                row = row.child(
                    div()
                        .id(format!("calendar-view-week-number-{week_index}"))
                        .role(gpui::Role::GridCell)
                        .aria_label(format!("{} {number}", self.strings.week_number))
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(32.0))
                        .h(px(36.0))
                        .text_size(px(11.0))
                        .text_color(colors.foreground2.to_gpui())
                        .child(number.to_string()),
                );
            }
            row = row.children(week.iter().map(|date| {
                let date = *date;
                let disabled = self.is_restricted(date);
                let selected_range = calendar_day_selection_range(
                    date,
                    self.date_range_type,
                    self.first_day_of_week,
                    self.days_to_select_in_day_view,
                    &self.work_week_days,
                    self.min_date,
                    self.max_date,
                    &self.restricted_dates,
                );
                let focus_handle = self
                    .focus_handles
                    .entry(date)
                    .or_insert_with(|| cx.focus_handle())
                    .clone();
                let mut day = CalendarDayCell::new(date, self.theme)
                    .selected(self.selected_dates.contains(&date))
                    .today(date == self.today)
                    .in_month(date.month() == month.month() && date.year() == month.year())
                    .disabled(disabled)
                    .all_focusable(self.all_focusable)
                    .navigated(date == self.focused_date)
                    .focus_handle(focus_handle)
                    .strings(self.strings.clone())
                    .render();
                if !disabled {
                    let click_range = selected_range.clone();
                    let click_select = self.on_select_date.clone();
                    let click_navigate = self.on_navigate_date.clone();
                    day = day.on_click(move |_, window, cx| {
                        emit_calendar_day_activation(
                            date,
                            &click_range,
                            &click_select,
                            &click_navigate,
                            window,
                            cx,
                        );
                    });
                }
                if !disabled || self.all_focusable {
                    let key_range = selected_range;
                    let key_select = self.on_select_date.clone();
                    let key_navigate = self.on_navigate_date.clone();
                    day = day.on_key_down(cx.listener(
                        move |this, event: &KeyDownEvent, window, cx| {
                            if event.keystroke.key.eq_ignore_ascii_case("enter")
                                || event.keystroke.key.eq_ignore_ascii_case("space")
                            {
                                if !disabled {
                                    emit_calendar_day_activation(
                                        date,
                                        &key_range,
                                        &key_select,
                                        &key_navigate,
                                        window,
                                        cx,
                                    );
                                }
                                cx.stop_propagation();
                            } else {
                                this.handle_day_key(date, event, window, cx);
                            }
                        },
                    ));
                }
                day
            }));
            grid = grid.child(row);
        }
        if self.focus_after_render {
            if let Some(handle) = self.focus_handles.get(&self.focused_date) {
                window.focus(handle, cx);
            }
            self.focus_after_render = false;
        }
        grid
    }
}

fn calendar_day_selection_range(
    date: CalendarDate,
    range_type: CalendarRangeType,
    first_day_of_week: Weekday,
    days_to_select_in_day_view: i64,
    work_week_days: &[Weekday],
    min_date: Option<CalendarDate>,
    max_date: Option<CalendarDate>,
    restricted_dates: &[CalendarDate],
) -> Vec<CalendarDate> {
    let (start, count) = match range_type {
        CalendarRangeType::Day => {
            let count = days_to_select_in_day_view.saturating_abs().max(1);
            let offset = if days_to_select_in_day_view < 0 {
                days_to_select_in_day_view.saturating_add(1)
            } else {
                0
            };
            (date + ChronoDuration::days(offset), count)
        }
        CalendarRangeType::Week | CalendarRangeType::WorkWeek => {
            (start_of_week(date, first_day_of_week), 7)
        }
        CalendarRangeType::Month => (
            first_of_month(date),
            i64::from(days_in_month(date.year(), date.month())),
        ),
    };
    (0..count)
        .filter_map(|offset| start.checked_add_signed(ChronoDuration::days(offset)))
        .filter(|candidate| {
            (range_type != CalendarRangeType::WorkWeek
                || work_week_days.contains(&candidate.weekday()))
                && !min_date.is_some_and(|min| *candidate < min)
                && !max_date.is_some_and(|max| *candidate > max)
                && !restricted_dates.contains(candidate)
        })
        .collect()
}

fn emit_calendar_day_activation(
    date: CalendarDate,
    selected_range: &[CalendarDate],
    on_select_date: &Option<SharedSelectDateListener>,
    on_navigate_date: &Option<SharedNavigateDateListener>,
    window: &mut Window,
    cx: &mut App,
) {
    if let Some(listener) = on_select_date {
        (listener.borrow_mut())(date, selected_range, window, cx);
    }
    if let Some(listener) = on_navigate_date {
        (listener.borrow_mut())(date, true, window, cx);
    }
}

/// Public month calendar surface corresponding to Fluent React's CalendarDay.
/// It composes the month header/navigation with CalendarDayGrid.
pub struct CalendarDay {
    navigated_date: CalendarDate,
    selected_date: Option<CalendarDate>,
    today: CalendarDate,
    first_day_of_week: Weekday,
    first_week_of_year: FirstWeekOfYear,
    date_range_type: CalendarRangeType,
    days_to_select_in_day_view: i64,
    work_week_days: Vec<Weekday>,
    min_date: Option<CalendarDate>,
    max_date: Option<CalendarDate>,
    restricted_dates: Vec<CalendarDate>,
    show_six_weeks: bool,
    show_week_numbers: bool,
    show_close_button: bool,
    all_focusable: bool,
    grid_label: Option<SharedString>,
    strings: CalendarStrings,
    on_select_date: Option<SharedSelectDateListener>,
    on_navigate_date: Option<SharedNavigateDateListener>,
    on_dismiss: Option<SharedDismissListener>,
    on_header_select: Option<SharedHeaderSelectListener>,
    theme: ResolvedTheme,
}

impl CalendarDay {
    pub fn new(navigated_date: CalendarDate, theme: ResolvedTheme) -> Self {
        Self {
            navigated_date,
            selected_date: None,
            today: Local::now().date_naive(),
            first_day_of_week: Weekday::Sun,
            first_week_of_year: FirstWeekOfYear::FirstDay,
            date_range_type: CalendarRangeType::Day,
            days_to_select_in_day_view: 1,
            work_week_days: vec![
                Weekday::Mon,
                Weekday::Tue,
                Weekday::Wed,
                Weekday::Thu,
                Weekday::Fri,
            ],
            min_date: None,
            max_date: None,
            restricted_dates: Vec::new(),
            show_six_weeks: false,
            show_week_numbers: false,
            show_close_button: false,
            all_focusable: false,
            grid_label: None,
            strings: CalendarStrings::default(),
            on_select_date: None,
            on_navigate_date: None,
            on_dismiss: None,
            on_header_select: None,
            theme,
        }
    }
    pub fn selected_date(mut self, date: Option<CalendarDate>) -> Self {
        self.selected_date = date;
        self
    }
    pub fn today(mut self, date: CalendarDate) -> Self {
        self.today = date;
        self
    }
    pub fn first_day_of_week(mut self, day: Weekday) -> Self {
        self.first_day_of_week = day;
        self
    }
    pub fn first_week_of_year(mut self, rule: FirstWeekOfYear) -> Self {
        self.first_week_of_year = rule;
        self
    }
    pub fn date_range_type(mut self, range_type: CalendarRangeType) -> Self {
        self.date_range_type = range_type;
        self
    }
    pub fn days_to_select_in_day_view(mut self, days: i64) -> Self {
        self.days_to_select_in_day_view = days;
        self
    }
    pub fn work_week_days(mut self, days: impl IntoIterator<Item = Weekday>) -> Self {
        self.work_week_days = days.into_iter().collect();
        self
    }
    pub fn bounds(mut self, min: Option<CalendarDate>, max: Option<CalendarDate>) -> Self {
        self.min_date = min;
        self.max_date = max;
        self
    }
    pub fn restricted_dates(mut self, dates: impl IntoIterator<Item = CalendarDate>) -> Self {
        self.restricted_dates = dates.into_iter().collect();
        self
    }
    pub fn show_six_weeks(mut self, show: bool) -> Self {
        self.show_six_weeks = show;
        self
    }
    pub fn show_week_numbers(mut self, show: bool) -> Self {
        self.show_week_numbers = show;
        self
    }
    pub fn show_close_button(mut self, show: bool) -> Self {
        self.show_close_button = show;
        self
    }
    pub fn all_focusable(mut self, enabled: bool) -> Self {
        self.all_focusable = enabled;
        self
    }
    pub fn grid_label(mut self, label: impl Into<SharedString>) -> Self {
        self.grid_label = Some(label.into());
        self
    }
    pub fn strings(mut self, strings: CalendarStrings) -> Self {
        self.strings = strings;
        self
    }
    pub fn on_select_date(
        mut self,
        listener: impl FnMut(CalendarDate, &[CalendarDate], &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select_date = Some(Rc::new(RefCell::new(Box::new(listener))));
        self
    }
    pub fn on_navigate_date(
        mut self,
        listener: impl FnMut(CalendarDate, bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_navigate_date = Some(Rc::new(RefCell::new(Box::new(listener))));
        self
    }
    pub fn on_dismiss(mut self, listener: impl FnMut(&mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(RefCell::new(Box::new(listener))));
        self
    }
    pub fn on_header_select(
        mut self,
        listener: impl FnMut(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_header_select = Some(Rc::new(RefCell::new(Box::new(listener))));
        self
    }
    pub fn render(self) -> Stateful<gpui::Div> {
        let colors = self.theme.colors;
        let month = self.navigated_date.month();
        let month_label = format!(
            "{} {}",
            self.strings.months[month as usize - 1],
            self.navigated_date.year()
        );
        let mut month_title = div()
            .id("calendar-day-month-title")
            .flex_1()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(colors.foreground1.to_gpui())
            .child(month_label.clone());
        if let Some(listener) = self.on_header_select {
            month_title = month_title
                .role(gpui::Role::Button)
                .aria_label(month_label.clone())
                .focusable()
                .tab_stop(true)
                .on_click(move |_, window, cx| (listener.borrow_mut())(window, cx));
        }
        let current_month_start = first_of_month(self.navigated_date);
        let previous_allowed = self.min_date.is_none_or(|min| min < current_month_start);
        let next_allowed = self
            .max_date
            .is_none_or(|max| month_end(self.navigated_date) < max);
        let mut header = div()
            .id("calendar-day-header")
            .flex()
            .items_center()
            .gap(px(Spacing::XS))
            .child(month_title);
        header = header.child(calendar_month_navigation_button(
            "calendar-day-previous-month",
            self.strings.previous_month.clone(),
            previous_allowed,
            self.all_focusable,
            shift_month(self.navigated_date, -1),
            self.on_navigate_date.clone(),
            self.theme,
            "‹",
        ));
        header = header.child(calendar_month_navigation_button(
            "calendar-day-next-month",
            self.strings.next_month.clone(),
            next_allowed,
            self.all_focusable,
            shift_month(self.navigated_date, 1),
            self.on_navigate_date.clone(),
            self.theme,
            "›",
        ));
        if self.show_close_button {
            let mut close = div()
                .id("calendar-day-close")
                .role(gpui::Role::Button)
                .aria_label(self.strings.close.clone())
                .focusable()
                .tab_stop(true)
                .px(px(Spacing::XS))
                .child("×");
            if let Some(listener) = self.on_dismiss {
                close = close.on_click(move |_, window, cx| (listener.borrow_mut())(window, cx));
            }
            header = header.child(close);
        }
        let selected_dates = self
            .selected_date
            .map(|date| {
                calendar_day_selection_range(
                    date,
                    self.date_range_type,
                    self.first_day_of_week,
                    self.days_to_select_in_day_view,
                    &self.work_week_days,
                    self.min_date,
                    self.max_date,
                    &self.restricted_dates,
                )
            })
            .unwrap_or_default();
        let mut grid = CalendarDayGrid::new(self.navigated_date, self.theme)
            .navigated_date(self.navigated_date)
            .first_day_of_week(self.first_day_of_week)
            .first_week_of_year(self.first_week_of_year)
            .date_range_type(self.date_range_type)
            .days_to_select_in_day_view(self.days_to_select_in_day_view)
            .work_week_days(self.work_week_days)
            .show_six_weeks(self.show_six_weeks)
            .show_week_numbers(self.show_week_numbers)
            .all_focusable(self.all_focusable)
            .selected_dates(selected_dates)
            .restricted_dates(self.restricted_dates)
            .bounds(self.min_date, self.max_date)
            .today(self.today)
            .strings(self.strings);
        if let Some(label) = self.grid_label {
            grid.strings.date_grid = label;
        }
        grid.on_select_date = self.on_select_date;
        grid.on_navigate_date = self.on_navigate_date;
        div()
            .id("calendar-day-panel")
            .role(gpui::Role::Group)
            .aria_label(month_label)
            .flex()
            .flex_col()
            .gap(px(Spacing::XS))
            .min_w(px(292.0))
            .child(header)
            .child(grid.render())
    }
}

fn calendar_month_navigation_button(
    id: &'static str,
    label: SharedString,
    enabled: bool,
    all_focusable: bool,
    date: CalendarDate,
    listener: Option<SharedNavigateDateListener>,
    theme: ResolvedTheme,
    icon: &'static str,
) -> Stateful<gpui::Div> {
    let mut button = div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label)
        .focusable()
        .tab_stop(enabled || all_focusable)
        .px(px(Spacing::XS))
        .text_color(if enabled {
            theme.colors.foreground1.to_gpui()
        } else {
            theme.colors.foreground_disabled.to_gpui()
        })
        .child(icon);
    if enabled {
        if let Some(listener) = listener {
            button = button
                .on_click(move |_, window, cx| (listener.borrow_mut())(date, false, window, cx));
        }
    }
    button
}

/// Reusable four-column month picker part.
pub struct CalendarMonth {
    pub year: i32,
    pub selected_month: Option<u32>,
    pub current_month: u32,
    pub min_date: Option<CalendarDate>,
    pub max_date: Option<CalendarDate>,
    pub navigated_date: CalendarDate,
    all_focusable: bool,
    highlight_current_month: bool,
    highlight_selected_month: bool,
    strings: CalendarStrings,
    on_navigate_date: Option<SharedNavigateDateListener>,
    on_header_select: Option<SharedHeaderSelectListener>,
    theme: ResolvedTheme,
    focus_handles: HashMap<u32, FocusHandle>,
    focused_month: Option<u32>,
    focus_after_render: bool,
}

impl CalendarMonth {
    pub fn new(year: i32, theme: ResolvedTheme) -> Self {
        Self {
            year,
            selected_month: None,
            current_month: Local::now().month(),
            min_date: None,
            max_date: None,
            navigated_date: NaiveDate::from_ymd_opt(year, 1, 1).unwrap(),
            all_focusable: false,
            highlight_current_month: false,
            highlight_selected_month: false,
            strings: CalendarStrings::default(),
            on_navigate_date: None,
            on_header_select: None,
            theme,
            focus_handles: HashMap::new(),
            focused_month: None,
            focus_after_render: false,
        }
    }
    pub fn selected_month(mut self, month: Option<u32>) -> Self {
        self.selected_month = month;
        self
    }
    pub fn current_month(mut self, month: u32) -> Self {
        self.current_month = month;
        self
    }
    pub fn bounds(mut self, min: Option<CalendarDate>, max: Option<CalendarDate>) -> Self {
        self.min_date = min;
        self.max_date = max;
        self
    }
    pub fn navigated_date(mut self, date: CalendarDate) -> Self {
        self.navigated_date = date;
        self.year = date.year();
        self
    }
    pub fn all_focusable(mut self, enabled: bool) -> Self {
        self.all_focusable = enabled;
        self
    }
    pub fn highlight_current_month(mut self, highlight: bool) -> Self {
        self.highlight_current_month = highlight;
        self
    }
    pub fn highlight_selected_month(mut self, highlight: bool) -> Self {
        self.highlight_selected_month = highlight;
        self
    }
    pub fn strings(mut self, strings: CalendarStrings) -> Self {
        self.strings = strings;
        self
    }
    pub fn on_navigate_date(
        mut self,
        listener: impl FnMut(CalendarDate, bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_navigate_date = Some(Rc::new(RefCell::new(Box::new(listener))));
        self
    }
    pub fn on_header_select(
        mut self,
        listener: impl FnMut(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_header_select = Some(Rc::new(RefCell::new(Box::new(listener))));
        self
    }
    /// Mount this month picker as a focus-managed GPUI view. The consuming
    /// `render` method remains available for static composition.
    pub fn into_view(self, cx: &mut App) -> gpui::Entity<Self> {
        cx.new(|_| self)
    }
    /// Apply an owner-controlled navigation date and focus its month after render.
    pub fn set_navigated_date(&mut self, date: CalendarDate, cx: &mut Context<Self>) {
        self.year = date.year();
        self.navigated_date = date;
        self.focused_month = Some(date.month());
        self.focus_after_render = true;
        cx.notify();
    }

    fn month_in_bounds(&self, year: i32, month: u32) -> bool {
        let Some(start) = NaiveDate::from_ymd_opt(year, month, 1) else {
            return false;
        };
        let end = month_end(start);
        !self.min_date.is_some_and(|min| end < min) && !self.max_date.is_some_and(|max| start > max)
    }

    fn handle_month_grid_key(
        &mut self,
        month: u32,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.to_ascii_lowercase();
        let index = month as i32 - 1;
        let delta = match key.as_str() {
            "arrowleft" | "left" => -1,
            "arrowright" | "right" => 1,
            "arrowup" | "up" => -4,
            "arrowdown" | "down" => 4,
            "home" => -index.rem_euclid(4),
            "end" => 3 - index.rem_euclid(4),
            _ => return,
        };
        let step = match key.as_str() {
            "arrowup" | "up" => -4,
            "arrowdown" | "down" => 4,
            _ => delta.signum(),
        };
        let mut candidate = index + delta;
        while (0..12).contains(&candidate) {
            if matches!(key.as_str(), "arrowleft" | "left" | "arrowright" | "right")
                && candidate / 4 != index / 4
            {
                break;
            }
            let candidate_month = candidate as u32 + 1;
            if self.all_focusable || self.month_in_bounds(self.year, candidate_month) {
                self.focused_month = Some(candidate_month);
                if let Some(handle) = self.focus_handles.get(&candidate_month) {
                    window.focus(handle, cx);
                }
                cx.stop_propagation();
                cx.notify();
                return;
            }
            candidate += step;
        }
        cx.stop_propagation();
    }

    pub fn render(self) -> Stateful<gpui::Div> {
        let colors = self.theme.colors;
        let year_label = self.year.to_string();
        let mut year_title = div()
            .id("calendar-part-month-year-title")
            .flex_1()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(year_label.clone());
        if let Some(listener) = self.on_header_select.clone() {
            year_title = year_title
                .role(gpui::Role::Button)
                .aria_label(year_label)
                .focusable()
                .tab_stop(true)
                .on_click(move |_, window, cx| (listener.borrow_mut())(window, cx));
        }
        let previous_year_allowed = self.min_date.is_none_or(|min| min.year() < self.year);
        let next_year_allowed = self.max_date.is_none_or(|max| max.year() > self.year);
        let header = div()
            .id("calendar-part-month-header")
            .flex()
            .items_center()
            .gap(px(Spacing::XS))
            .child(year_title)
            .child(calendar_month_navigation_button(
                "calendar-part-month-previous-year",
                self.strings.previous_year.clone(),
                previous_year_allowed,
                self.all_focusable,
                shift_month(self.navigated_date, -12),
                self.on_navigate_date.clone(),
                self.theme,
                "‹",
            ))
            .child(calendar_month_navigation_button(
                "calendar-part-month-next-year",
                self.strings.next_year.clone(),
                next_year_allowed,
                self.all_focusable,
                shift_month(self.navigated_date, 12),
                self.on_navigate_date.clone(),
                self.theme,
                "›",
            ));
        let mut grid = div()
            .id("calendar-part-month-grid")
            .role(gpui::Role::Grid)
            .aria_label(format!("{} {}", self.strings.month_grid, self.year))
            .flex()
            .flex_col();
        for row_index in 0..3 {
            let row = div()
                .id(format!("calendar-part-month-row-{row_index}"))
                .role(gpui::Role::Row)
                .flex()
                .children((0..4).map(|column| {
                    let month = (row_index * 4 + column + 1) as u32;
                    let start = NaiveDate::from_ymd_opt(self.year, month, 1).unwrap();
                    let end = month_end(start);
                    let in_bounds = !self.min_date.is_some_and(|min| end < min)
                        && !self.max_date.is_some_and(|max| start > max);
                    let selected = self.selected_month == Some(month);
                    let current = month == self.current_month;
                    let navigated = month == self.navigated_date.month();
                    let mut button = div()
                        .id(format!("calendar-part-month-{month}"))
                        .role(gpui::Role::GridCell)
                        .aria_selected(navigated)
                        .aria_label(format!(
                            "{} {}",
                            self.strings.months[month as usize - 1],
                            self.year
                        ))
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_1()
                        .h(px(40.0))
                        .rounded_md()
                        .text_color(if in_bounds {
                            colors.foreground1.to_gpui()
                        } else {
                            colors.foreground_disabled.to_gpui()
                        })
                        .bg(if selected && self.highlight_selected_month {
                            colors.background1_selected.to_gpui()
                        } else if current && self.highlight_current_month {
                            colors.background2.to_gpui()
                        } else {
                            colors.background1.to_gpui()
                        })
                        .child(self.strings.short_months[month as usize - 1].clone());
                    if in_bounds {
                        button = button.focusable().tab_stop(
                            (selected && self.selected_month.is_some())
                                || (self.selected_month.is_none() && navigated),
                        );
                        if let Some(navigate_listener) = self.on_navigate_date.clone() {
                            let target = date_in_month(self.year, month, self.navigated_date.day());
                            let on_header_select = self.on_header_select.clone();
                            button = button.on_click(move |_, window, cx| {
                                if let Some(header_listener) = &on_header_select {
                                    (header_listener.borrow_mut())(window, cx);
                                }
                                (navigate_listener.borrow_mut())(target, true, window, cx);
                            });
                        }
                    }
                    button
                }));
            grid = grid.child(row);
        }
        div()
            .id("calendar-part-month-root")
            .role(gpui::Role::Group)
            .flex()
            .flex_col()
            .gap(px(Spacing::XS))
            .child(header)
            .child(grid)
    }
}

impl Render for CalendarMonth {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.theme.colors;
        let active_month = self.focused_month.unwrap_or(self.navigated_date.month());
        self.focus_handles
            .retain(|month, _| (1..=12).contains(month));

        let year_label = self.year.to_string();
        let mut title = div()
            .id("calendar-view-month-year-title")
            .flex_1()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(year_label.clone());
        if self.on_header_select.is_some() {
            title = title
                .role(gpui::Role::Button)
                .aria_label(year_label)
                .focusable()
                .tab_stop(true)
                .on_click(cx.listener(|this, _, window, cx| {
                    if let Some(listener) = &this.on_header_select {
                        (listener.borrow_mut())(window, cx);
                    }
                }))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key.eq_ignore_ascii_case("enter")
                        || event.keystroke.key.eq_ignore_ascii_case("space")
                    {
                        if let Some(listener) = &this.on_header_select {
                            (listener.borrow_mut())(window, cx);
                        }
                        cx.stop_propagation();
                    }
                }));
        }

        let previous_allowed = self.min_date.is_none_or(|min| min.year() < self.year);
        let next_allowed = self.max_date.is_none_or(|max| max.year() > self.year);
        let previous = calendar_month_navigation_button(
            "calendar-view-month-previous-year",
            self.strings.previous_year.clone(),
            previous_allowed,
            self.all_focusable,
            shift_month(self.navigated_date, -12),
            self.on_navigate_date.clone(),
            self.theme,
            "‹",
        );
        let next = calendar_month_navigation_button(
            "calendar-view-month-next-year",
            self.strings.next_year.clone(),
            next_allowed,
            self.all_focusable,
            shift_month(self.navigated_date, 12),
            self.on_navigate_date.clone(),
            self.theme,
            "›",
        );
        let header = div()
            .id("calendar-view-month-header")
            .flex()
            .items_center()
            .gap(px(Spacing::XS))
            .child(title)
            .child(previous)
            .child(next);

        let mut grid = div()
            .id("calendar-view-month-grid")
            .role(gpui::Role::Grid)
            .aria_label(format!("{} {}", self.strings.month_grid, self.year))
            .flex()
            .flex_col();
        for row_index in 0..3 {
            let mut row = div()
                .id(format!("calendar-view-month-row-{row_index}"))
                .role(gpui::Role::Row)
                .flex()
                .w_full();
            for column in 0..4 {
                let month = (row_index * 4 + column + 1) as u32;
                let in_bounds = self.month_in_bounds(self.year, month);
                let selected = self.selected_month == Some(month);
                let current = month == self.current_month;
                let navigated = month == self.navigated_date.month();
                let focus_handle = self
                    .focus_handles
                    .entry(month)
                    .or_insert_with(|| cx.focus_handle())
                    .clone();
                let mut button = div()
                    .id(format!("calendar-view-month-{month}"))
                    .role(gpui::Role::GridCell)
                    .aria_label(format!(
                        "{} {}",
                        self.strings.months[month as usize - 1],
                        self.year
                    ))
                    .aria_selected(navigated)
                    .track_focus(&focus_handle)
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_1()
                    .h(px(40.0))
                    .rounded_md()
                    .text_color(if in_bounds {
                        colors.foreground1.to_gpui()
                    } else {
                        colors.foreground_disabled.to_gpui()
                    })
                    .bg(if selected && self.highlight_selected_month {
                        colors.background1_selected.to_gpui()
                    } else if current && self.highlight_current_month {
                        colors.background2.to_gpui()
                    } else {
                        colors.background1.to_gpui()
                    })
                    .child(self.strings.short_months[month as usize - 1].clone());
                if in_bounds || self.all_focusable {
                    button = button.focusable().tab_stop(active_month == month);
                    button = button.on_key_down(cx.listener(
                        move |this, event: &KeyDownEvent, window, cx| {
                            if event.keystroke.key.eq_ignore_ascii_case("enter")
                                || event.keystroke.key.eq_ignore_ascii_case("space")
                            {
                                if in_bounds {
                                    if let Some(listener) = &this.on_header_select {
                                        (listener.borrow_mut())(window, cx);
                                    }
                                    if let Some(listener) = &this.on_navigate_date {
                                        let target = date_in_month(
                                            this.year,
                                            month,
                                            this.navigated_date.day(),
                                        );
                                        (listener.borrow_mut())(target, true, window, cx);
                                    }
                                }
                                cx.stop_propagation();
                            } else {
                                this.handle_month_grid_key(month, event, window, cx);
                            }
                        },
                    ));
                }
                if in_bounds {
                    let target = date_in_month(self.year, month, self.navigated_date.day());
                    button = button.on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(listener) = &this.on_header_select {
                            (listener.borrow_mut())(window, cx);
                        }
                        if let Some(listener) = &this.on_navigate_date {
                            (listener.borrow_mut())(target, true, window, cx);
                        }
                    }));
                }
                row = row.child(button);
            }
            grid = grid.child(row);
        }
        if self.focus_after_render {
            if let Some(handle) = self.focus_handles.get(&active_month) {
                window.focus(handle, cx);
            }
            self.focus_after_render = false;
        }
        div()
            .id("calendar-view-month-root")
            .role(gpui::Role::Group)
            .flex()
            .flex_col()
            .gap(px(Spacing::XS))
            .child(header)
            .child(grid)
    }
}

/// Reusable twelve-year range picker part.
pub struct CalendarYear {
    pub from_year: i32,
    pub selected_year: Option<i32>,
    pub min_year: Option<i32>,
    pub max_year: Option<i32>,
    pub current_year: i32,
    all_focusable: bool,
    highlight_current_year: bool,
    highlight_selected_year: bool,
    strings: CalendarStrings,
    on_select_year: Option<SharedYearListener>,
    on_navigate_date: Option<SharedYearListener>,
    on_header_select: Option<SharedHeaderSelectListener>,
    theme: ResolvedTheme,
    focus_handles: HashMap<i32, FocusHandle>,
    focused_year: Option<i32>,
    focus_after_render: bool,
}

impl CalendarYear {
    pub fn new(from_year: i32, theme: ResolvedTheme) -> Self {
        Self {
            from_year,
            selected_year: None,
            min_year: None,
            max_year: None,
            current_year: Local::now().year(),
            all_focusable: false,
            highlight_current_year: false,
            highlight_selected_year: false,
            strings: CalendarStrings::default(),
            on_select_year: None,
            on_navigate_date: None,
            on_header_select: None,
            theme,
            focus_handles: HashMap::new(),
            focused_year: None,
            focus_after_render: false,
        }
    }
    pub fn selected_year(mut self, year: Option<i32>) -> Self {
        self.selected_year = year;
        self
    }
    pub fn bounds(mut self, min: Option<i32>, max: Option<i32>) -> Self {
        self.min_year = min;
        self.max_year = max;
        self
    }
    pub fn current_year(mut self, year: i32) -> Self {
        self.current_year = year;
        self
    }
    pub fn all_focusable(mut self, enabled: bool) -> Self {
        self.all_focusable = enabled;
        self
    }
    pub fn highlight_current_year(mut self, highlight: bool) -> Self {
        self.highlight_current_year = highlight;
        self
    }
    pub fn highlight_selected_year(mut self, highlight: bool) -> Self {
        self.highlight_selected_year = highlight;
        self
    }
    pub fn strings(mut self, strings: CalendarStrings) -> Self {
        self.strings = strings;
        self
    }
    pub fn on_select_year(
        mut self,
        listener: impl FnMut(i32, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select_year = Some(Rc::new(RefCell::new(Box::new(listener))));
        self
    }
    pub fn on_navigate_date(
        mut self,
        listener: impl FnMut(i32, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_navigate_date = Some(Rc::new(RefCell::new(Box::new(listener))));
        self
    }
    pub fn on_header_select(
        mut self,
        listener: impl FnMut(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_header_select = Some(Rc::new(RefCell::new(Box::new(listener))));
        self
    }
    /// Mount this year picker as a focus-managed GPUI view. The consuming
    /// `render` method remains available for static composition.
    pub fn into_view(self, cx: &mut App) -> gpui::Entity<Self> {
        cx.new(|_| self)
    }
    /// Apply the owner's new twelve-year range and focus its selected/current year.
    pub fn set_from_year(&mut self, from_year: i32, cx: &mut Context<Self>) {
        self.from_year = from_year;
        let to_year = from_year.saturating_add(11);
        let preferred = self
            .selected_year
            .filter(|year| (*year >= from_year) && (*year <= to_year))
            .or_else(|| {
                (self.current_year >= from_year && self.current_year <= to_year)
                    .then_some(self.current_year)
            })
            .unwrap_or(from_year);
        self.focused_year = Some(preferred);
        self.focus_after_render = true;
        cx.notify();
    }

    fn year_is_enabled(&self, year: i32) -> bool {
        !self.min_year.is_some_and(|min| year < min) && !self.max_year.is_some_and(|max| year > max)
    }

    fn handle_year_grid_key(
        &mut self,
        year: i32,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.to_ascii_lowercase();
        let index = year - self.from_year;
        let delta = match key.as_str() {
            "arrowleft" | "left" => -1,
            "arrowright" | "right" => 1,
            "arrowup" | "up" => -4,
            "arrowdown" | "down" => 4,
            "home" => -index.rem_euclid(4),
            "end" => 3 - index.rem_euclid(4),
            _ => return,
        };
        let step = match key.as_str() {
            "arrowup" | "up" => -4,
            "arrowdown" | "down" => 4,
            _ => delta.signum(),
        };
        let mut candidate = year.saturating_add(delta);
        let range_end = self.from_year.saturating_add(11);
        while (self.from_year..=range_end).contains(&candidate) {
            if matches!(key.as_str(), "arrowleft" | "left" | "arrowright" | "right")
                && (candidate - self.from_year).div_euclid(4) != index.div_euclid(4)
            {
                break;
            }
            if self.year_is_enabled(candidate) {
                self.focused_year = Some(candidate);
                if let Some(handle) = self.focus_handles.get(&candidate) {
                    window.focus(handle, cx);
                }
                cx.stop_propagation();
                cx.notify();
                return;
            }
            candidate = candidate.saturating_add(step);
        }
        cx.stop_propagation();
    }

    pub fn render(self) -> Stateful<gpui::Div> {
        let colors = self.theme.colors;
        let to_year = self.from_year.saturating_add(11);
        let mut title = div()
            .id("calendar-part-year-title")
            .flex_1()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(format!("{}–{}", self.from_year, to_year));
        if let Some(listener) = self.on_header_select.clone() {
            title = title
                .role(gpui::Role::Button)
                .aria_label(format!(
                    "{} {}–{}",
                    self.strings.year_grid, self.from_year, to_year
                ))
                .focusable()
                .tab_stop(true)
                .on_click(move |_, window, cx| (listener.borrow_mut())(window, cx));
        }
        let previous_allowed = self.min_year.is_none_or(|min| self.from_year >= min);
        let next_start = self.from_year.saturating_add(12);
        let next_allowed = self.max_year.is_none_or(|max| next_start <= max);
        let header = div()
            .id("calendar-part-year-header")
            .flex()
            .items_center()
            .gap(px(Spacing::XS))
            .child(title)
            .child(calendar_year_navigation_button(
                "calendar-part-year-previous-range",
                self.strings.previous_year_range.clone(),
                previous_allowed,
                self.all_focusable,
                self.from_year.saturating_sub(12),
                self.on_navigate_date.clone(),
                self.theme,
                "‹",
            ))
            .child(calendar_year_navigation_button(
                "calendar-part-year-next-range",
                self.strings.next_year_range.clone(),
                next_allowed,
                self.all_focusable,
                next_start,
                self.on_navigate_date.clone(),
                self.theme,
                "›",
            ));
        let mut grid = div()
            .id("calendar-part-year-grid")
            .role(gpui::Role::Grid)
            .aria_label(format!(
                "{} {}–{}",
                self.strings.year_grid, self.from_year, to_year
            ))
            .flex()
            .flex_col();
        for row_index in 0..3 {
            let row = div()
                .id(format!("calendar-part-year-row-{row_index}"))
                .role(gpui::Role::Row)
                .flex()
                .children((0..4).map(|column| {
                    let year = self.from_year.saturating_add(row_index * 4 + column);
                    let selected = self.selected_year == Some(year);
                    let current = self.current_year == year;
                    let disabled = self.min_year.is_some_and(|min| year < min)
                        || self.max_year.is_some_and(|max| year > max);
                    let mut button = div()
                        .id(format!("calendar-part-year-{year}"))
                        .role(gpui::Role::GridCell)
                        .aria_label(year.to_string())
                        .aria_selected(selected)
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_1()
                        .h(px(40.0))
                        .rounded_md()
                        .text_color(if disabled {
                            colors.foreground_disabled.to_gpui()
                        } else {
                            colors.foreground1.to_gpui()
                        })
                        .bg(if selected && self.highlight_selected_year {
                            colors.background1_selected.to_gpui()
                        } else if current && self.highlight_current_year {
                            colors.background2.to_gpui()
                        } else {
                            colors.background1.to_gpui()
                        })
                        .child(year.to_string());
                    if !disabled {
                        let tab_entry = self.selected_year.is_some_and(|selected| selected == year)
                            || (self.selected_year.is_none() && current);
                        button = button.focusable().tab_stop(tab_entry);
                        if let Some(listener) = self.on_select_year.clone() {
                            let click_listener = listener.clone();
                            button = button.on_click(move |_, window, cx| {
                                (click_listener.borrow_mut())(year, window, cx)
                            });
                            button = button.on_key_down(move |event, window, cx| {
                                if event.keystroke.key.eq_ignore_ascii_case("enter")
                                    || event.keystroke.key.eq_ignore_ascii_case("space")
                                {
                                    (listener.borrow_mut())(year, window, cx);
                                    cx.stop_propagation();
                                }
                            });
                        }
                    }
                    button
                }));
            grid = grid.child(row);
        }
        div()
            .id("calendar-part-year-root")
            .role(gpui::Role::Group)
            .flex()
            .flex_col()
            .gap(px(Spacing::XS))
            .child(header)
            .child(grid)
    }
}

impl Render for CalendarYear {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.theme.colors;
        let to_year = self.from_year.saturating_add(11);
        self.focus_handles
            .retain(|year, _| (*year >= self.from_year) && (*year <= to_year));
        let preferred_year = self
            .focused_year
            .filter(|year| (*year >= self.from_year) && (*year <= to_year))
            .or_else(|| {
                self.selected_year
                    .filter(|year| (*year >= self.from_year) && (*year <= to_year))
            })
            .or_else(|| {
                (self.current_year >= self.from_year && self.current_year <= to_year)
                    .then_some(self.current_year)
            })
            .unwrap_or(self.from_year);
        let active_year = if self.year_is_enabled(preferred_year) {
            preferred_year
        } else {
            (self.from_year..=to_year)
                .find(|year| self.year_is_enabled(*year))
                .unwrap_or(preferred_year)
        };

        let mut title = div()
            .id("calendar-view-year-title")
            .flex_1()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(format!("{}–{}", self.from_year, to_year));
        if self.on_header_select.is_some() {
            title = title
                .role(gpui::Role::Button)
                .aria_label(format!(
                    "{} {}–{}",
                    self.strings.year_grid, self.from_year, to_year
                ))
                .focusable()
                .tab_stop(true)
                .on_click(cx.listener(|this, _, window, cx| {
                    if let Some(listener) = &this.on_header_select {
                        (listener.borrow_mut())(window, cx);
                    }
                }))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key.eq_ignore_ascii_case("enter")
                        || event.keystroke.key.eq_ignore_ascii_case("space")
                    {
                        if let Some(listener) = &this.on_header_select {
                            (listener.borrow_mut())(window, cx);
                        }
                        cx.stop_propagation();
                    }
                }));
        }

        let previous_allowed = self.min_year.is_none_or(|min| self.from_year >= min);
        let next_start = self.from_year.saturating_add(12);
        let next_allowed = self.max_year.is_none_or(|max| next_start <= max);
        let previous = render_year_range_button(
            "calendar-view-year-previous-range",
            self.strings.previous_year_range.clone(),
            previous_allowed,
            self.all_focusable,
            "‹",
            self.theme,
            cx,
            |this, window, cx| {
                let from_year = this.from_year.saturating_sub(12);
                this.from_year = from_year;
                if let Some(listener) = &this.on_navigate_date {
                    (listener.borrow_mut())(from_year, window, cx);
                }
                cx.notify();
            },
        );
        let next = render_year_range_button(
            "calendar-view-year-next-range",
            self.strings.next_year_range.clone(),
            next_allowed,
            self.all_focusable,
            "›",
            self.theme,
            cx,
            |this, window, cx| {
                let from_year = this.from_year.saturating_add(12);
                this.from_year = from_year;
                if let Some(listener) = &this.on_navigate_date {
                    (listener.borrow_mut())(from_year, window, cx);
                }
                cx.notify();
            },
        );
        let header = div()
            .id("calendar-view-year-header")
            .flex()
            .items_center()
            .gap(px(Spacing::XS))
            .child(title)
            .child(previous)
            .child(next);

        let mut grid = div()
            .id("calendar-view-year-grid")
            .role(gpui::Role::Grid)
            .aria_label(format!(
                "{} {}–{}",
                self.strings.year_grid, self.from_year, to_year
            ))
            .flex()
            .flex_col();
        for row_index in 0..3 {
            let mut row = div()
                .id(format!("calendar-view-year-row-{row_index}"))
                .role(gpui::Role::Row)
                .flex()
                .w_full();
            for column in 0..4 {
                let year = self.from_year.saturating_add(row_index * 4 + column);
                let enabled = self.year_is_enabled(year);
                let selected = self.selected_year == Some(year);
                let current = self.current_year == year;
                let focus_handle = self
                    .focus_handles
                    .entry(year)
                    .or_insert_with(|| cx.focus_handle())
                    .clone();
                let mut button = div()
                    .id(format!("calendar-view-year-{year}"))
                    .role(gpui::Role::GridCell)
                    .aria_label(year.to_string())
                    .aria_selected(selected)
                    .track_focus(&focus_handle)
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_1()
                    .h(px(40.0))
                    .rounded_md()
                    .text_color(if enabled {
                        colors.foreground1.to_gpui()
                    } else {
                        colors.foreground_disabled.to_gpui()
                    })
                    .bg(if selected && self.highlight_selected_year {
                        colors.background1_selected.to_gpui()
                    } else if current && self.highlight_current_year {
                        colors.background2.to_gpui()
                    } else {
                        colors.background1.to_gpui()
                    })
                    .child(year.to_string());
                if enabled {
                    button = button
                        .focusable()
                        .tab_stop(active_year == year)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(listener) = &this.on_select_year {
                                (listener.borrow_mut())(year, window, cx);
                            }
                        }))
                        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                            if event.keystroke.key.eq_ignore_ascii_case("enter")
                                || event.keystroke.key.eq_ignore_ascii_case("space")
                            {
                                if let Some(listener) = &this.on_select_year {
                                    (listener.borrow_mut())(year, window, cx);
                                }
                                cx.stop_propagation();
                            } else {
                                this.handle_year_grid_key(year, event, window, cx);
                            }
                        }));
                }
                row = row.child(button);
            }
            grid = grid.child(row);
        }
        if self.focus_after_render {
            if let Some(handle) = self.focus_handles.get(&active_year) {
                window.focus(handle, cx);
            }
            self.focused_year = Some(active_year);
            self.focus_after_render = false;
        }
        div()
            .id("calendar-view-year-root")
            .role(gpui::Role::Group)
            .flex()
            .flex_col()
            .gap(px(Spacing::XS))
            .child(header)
            .child(grid)
    }
}

fn render_year_range_button(
    id: &'static str,
    label: SharedString,
    enabled: bool,
    all_focusable: bool,
    icon: &'static str,
    theme: ResolvedTheme,
    cx: &mut Context<CalendarYear>,
    listener: impl Fn(&mut CalendarYear, &mut Window, &mut Context<CalendarYear>) + 'static,
) -> Stateful<gpui::Div> {
    let mut button = div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label)
        .focusable()
        .tab_stop(enabled || all_focusable)
        .px(px(Spacing::XS))
        .text_color(if enabled {
            theme.colors.foreground1.to_gpui()
        } else {
            theme.colors.foreground_disabled.to_gpui()
        })
        .child(icon);
    if enabled {
        let listener: Rc<
            dyn Fn(&mut CalendarYear, &mut Window, &mut Context<CalendarYear>) + 'static,
        > = Rc::new(listener);
        let click_listener = listener.clone();
        button = button
            .on_click(cx.listener(move |this, _, window, cx| {
                click_listener(this, window, cx);
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key.eq_ignore_ascii_case("enter")
                    || event.keystroke.key.eq_ignore_ascii_case("space")
                {
                    listener(this, window, cx);
                    cx.stop_propagation();
                }
            }));
    }
    button
}

fn calendar_year_navigation_button(
    id: &'static str,
    label: SharedString,
    enabled: bool,
    all_focusable: bool,
    year: i32,
    listener: Option<SharedYearListener>,
    theme: ResolvedTheme,
    icon: &'static str,
) -> Stateful<gpui::Div> {
    let mut button = div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label)
        .focusable()
        .tab_stop(enabled || all_focusable)
        .px(px(Spacing::XS))
        .text_color(if enabled {
            theme.colors.foreground1.to_gpui()
        } else {
            theme.colors.foreground_disabled.to_gpui()
        })
        .child(icon);
    if enabled {
        if let Some(listener) = listener {
            let click_listener = listener.clone();
            button = button
                .on_click(move |_, window, cx| (click_listener.borrow_mut())(year, window, cx));
            button = button.on_key_down(move |event, window, cx| {
                if event.keystroke.key.eq_ignore_ascii_case("enter")
                    || event.keystroke.key.eq_ignore_ascii_case("space")
                {
                    (listener.borrow_mut())(year, window, cx);
                    cx.stop_propagation();
                }
            });
        }
    }
    button
}

fn first_of_month(date: CalendarDate) -> CalendarDate {
    NaiveDate::from_ymd_opt(date.year(), date.month(), 1).unwrap_or(date)
}

fn month_end(date: CalendarDate) -> CalendarDate {
    let first = first_of_month(date);
    let next = shift_month(first, 1);
    next - ChronoDuration::days(1)
}

fn days_in_month(year: i32, month: u32) -> u32 {
    let first =
        NaiveDate::from_ymd_opt(year, month, 1).unwrap_or_else(|| Local::now().date_naive());
    month_end(first).day()
}

fn date_in_month(year: i32, month: u32, day: u32) -> CalendarDate {
    NaiveDate::from_ymd_opt(year, month, day)
        .or_else(|| NaiveDate::from_ymd_opt(year, month, days_in_month(year, month)))
        .unwrap_or_else(|| Local::now().date_naive())
}

fn shift_month(date: CalendarDate, months: i32) -> CalendarDate {
    let month_index = date.year().saturating_mul(12) + date.month0() as i32 + months;
    let year = month_index.div_euclid(12);
    let month = month_index.rem_euclid(12) as u32 + 1;
    date_in_month(year, month, date.day())
}

fn weekday_index(day: Weekday) -> u32 {
    day.num_days_from_sunday()
}

fn start_of_week(date: CalendarDate, first_day: Weekday) -> CalendarDate {
    let offset = (weekday_index(date.weekday()) + 7 - weekday_index(first_day)) % 7;
    date - ChronoDuration::days(offset as i64)
}

fn visible_dates(month: CalendarDate, first_day: Weekday, six_weeks: bool) -> Vec<CalendarDate> {
    let month_start = first_of_month(month);
    let offset = (weekday_index(month_start.weekday()) + 7 - weekday_index(first_day)) % 7;
    let grid_start = month_start - ChronoDuration::days(offset as i64);
    let minimum_weeks = ((offset + days_in_month(month.year(), month.month()) + 6) / 7).max(5);
    let weeks = if six_weeks { 6 } else { minimum_weeks.min(6) };
    (0..weeks * 7)
        .filter_map(|offset| grid_start.checked_add_signed(ChronoDuration::days(offset as i64)))
        .collect()
}

fn first_week_start(year: i32, first_day: Weekday, minimum_days: u32) -> CalendarDate {
    let jan_first = NaiveDate::from_ymd_opt(year, 1, 1).unwrap();
    let start = start_of_week(jan_first, first_day);
    let days_in_year = 7 - (jan_first - start).num_days() as u32;
    if days_in_year < minimum_days {
        start + ChronoDuration::days(7)
    } else {
        start
    }
}

fn week_number(date: CalendarDate, first_day: Weekday, rule: FirstWeekOfYear) -> u32 {
    let min_days = match rule {
        FirstWeekOfYear::FirstDay => 1,
        FirstWeekOfYear::FirstFullWeek => 7,
        FirstWeekOfYear::FirstFourDayWeek => 4,
    };
    let current_start = first_week_start(date.year(), first_day, min_days);
    let (week_year, start) = if date < current_start {
        let year = date.year() - 1;
        (year, first_week_start(year, first_day, min_days))
    } else {
        let next = first_week_start(date.year() + 1, first_day, min_days);
        if date >= next {
            (date.year() + 1, next)
        } else {
            (date.year(), current_start)
        }
    };
    let _ = week_year;
    ((date - start).num_days().div_euclid(7) + 1).max(1) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_day_grid_starts_on_configured_weekday_and_has_five_or_six_rows() {
        let month = NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
        let sunday_grid = visible_dates(month, Weekday::Sun, false);
        assert_eq!(sunday_grid.len(), 35);
        assert_eq!(
            sunday_grid[0],
            NaiveDate::from_ymd_opt(2024, 12, 29).unwrap()
        );
        assert_eq!(visible_dates(month, Weekday::Mon, true).len(), 42);
    }

    #[test]
    fn keyboard_page_navigation_uses_previous_then_next_month() {
        let month = NaiveDate::from_ymd_opt(2025, 5, 31).unwrap();
        assert_eq!(
            shift_month(month, -1),
            NaiveDate::from_ymd_opt(2025, 4, 30).unwrap()
        );
        assert_eq!(
            shift_month(month, 1),
            NaiveDate::from_ymd_opt(2025, 6, 30).unwrap()
        );
    }
}
