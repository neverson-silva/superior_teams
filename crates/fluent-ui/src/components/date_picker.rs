//! Fluent DatePicker composed from the native Input and Calendar controls.
//!
//! Parsing/formatting and its open/value state follow the public React
//! compatibility package. The popup uses GPUI's viewport-aware anchored
//! positioning; mounting into a separate native window portal remains a host concern.

use chrono::{Datelike, Local, NaiveDate, Weekday};
use gpui::prelude::*;
use gpui::{
    Anchor, App, Bounds, Context, Entity, Pixels, Render, SharedString, Window, anchored, canvas,
    deferred, div, point, px,
};

use crate::ResolvedTheme;
use crate::components::text_input::{Input, TextInputAppearance, TextInputSize};
use crate::components::{Calendar, CalendarDate, CalendarStrings, FirstWeekOfYear};
use crate::foundations::{Elevation, Spacing};

type DateListener = dyn FnMut(Option<CalendarDate>, &mut Window, &mut App) + 'static;
type OpenListener = dyn FnMut(bool, &mut App) + 'static;
type ValidationListener = dyn FnMut(DatePickerValidationResult, &mut App) + 'static;
type Formatter = dyn Fn(CalendarDate) -> String + 'static;
type Parser = dyn Fn(&str) -> Option<CalendarDate> + 'static;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DatePickerValidationError {
    InvalidInput,
    OutOfBounds,
    RequiredInput,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DatePickerValidationResult {
    pub error: Option<DatePickerValidationError>,
}

/// Date input with a Fluent Calendar popup, controllable selection/open state,
/// free text parsing and source-compatible validation callbacks.
pub struct DatePicker {
    id: SharedString,
    label: SharedString,
    placeholder: SharedString,
    theme: ResolvedTheme,
    selected: Option<CalendarDate>,
    controlled_value: bool,
    formatted: String,
    open_state: bool,
    controlled_open: bool,
    open_value: bool,
    disabled: bool,
    required: bool,
    allow_text_input: bool,
    disable_auto_focus: bool,
    open_on_click: bool,
    underlined: bool,
    borderless: bool,
    all_focusable: bool,
    show_go_to_today: bool,
    show_close_button: bool,
    show_week_numbers: bool,
    show_month_picker: bool,
    show_month_picker_as_overlay: bool,
    highlight_current_month: bool,
    highlight_selected_month: bool,
    first_day_of_week: Weekday,
    first_week_of_year: FirstWeekOfYear,
    today: CalendarDate,
    initial_picker_date: CalendarDate,
    strings: CalendarStrings,
    min_date: Option<CalendarDate>,
    max_date: Option<CalendarDate>,
    size: TextInputSize,
    validation_error: Option<DatePickerValidationError>,
    input: Option<Entity<Input>>,
    input_bounds: Option<Bounds<Pixels>>,
    calendar: Option<Entity<Calendar>>,
    synced_formatted: String,
    synced_invalid: bool,
    format_date: Box<Formatter>,
    parse_date: Box<Parser>,
    on_select_date: Option<Box<DateListener>>,
    on_open_change: Option<Box<OpenListener>>,
    on_validation_result: Option<Box<ValidationListener>>,
}

impl DatePicker {
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        let today = Local::now().date_naive();
        Self {
            id: id.into(),
            label: label.into(),
            placeholder: SharedString::default(),
            theme,
            selected: None,
            controlled_value: false,
            formatted: String::new(),
            open_state: false,
            controlled_open: false,
            open_value: false,
            disabled: false,
            required: false,
            allow_text_input: false,
            disable_auto_focus: true,
            open_on_click: true,
            underlined: false,
            borderless: false,
            all_focusable: false,
            show_go_to_today: true,
            show_close_button: false,
            show_week_numbers: false,
            show_month_picker: true,
            show_month_picker_as_overlay: false,
            highlight_current_month: false,
            highlight_selected_month: false,
            first_day_of_week: Weekday::Sun,
            first_week_of_year: FirstWeekOfYear::FirstDay,
            today,
            initial_picker_date: today,
            strings: CalendarStrings::default(),
            min_date: None,
            max_date: None,
            size: TextInputSize::Medium,
            validation_error: None,
            input: None,
            input_bounds: None,
            calendar: None,
            synced_formatted: String::new(),
            synced_invalid: false,
            format_date: Box::new(|date| date.format("%a %b %-d %Y").to_string()),
            parse_date: Box::new(parse_default_date),
            on_select_date: None,
            on_open_change: None,
            on_validation_result: None,
        }
    }

    pub fn placeholder(mut self, value: impl Into<SharedString>) -> Self {
        self.placeholder = value.into();
        self
    }

    pub fn value(mut self, value: Option<CalendarDate>) -> Self {
        self.controlled_value = true;
        self.selected = value;
        self.formatted = value.map_or_else(String::new, |date| (self.format_date)(date));
        self.synced_formatted = self.formatted.clone();
        self
    }

    pub fn default_value(mut self, value: Option<CalendarDate>) -> Self {
        if !self.controlled_value {
            self.selected = value;
            self.formatted = value.map_or_else(String::new, |date| (self.format_date)(date));
            self.synced_formatted = self.formatted.clone();
        }
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.controlled_open = true;
        self.open_value = open;
        self
    }

    pub fn default_open(mut self, open: bool) -> Self {
        if !self.controlled_open {
            self.open_state = open;
        }
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn required(mut self, required: bool) -> Self {
        self.required = required;
        self
    }

    pub fn allow_text_input(mut self, allow: bool) -> Self {
        self.allow_text_input = allow;
        self
    }

    pub fn disable_auto_focus(mut self, disable: bool) -> Self {
        self.disable_auto_focus = disable;
        self
    }

    pub fn open_on_click(mut self, open: bool) -> Self {
        self.open_on_click = open;
        self
    }

    pub fn underlined(mut self, underlined: bool) -> Self {
        self.underlined = underlined;
        self
    }

    pub fn borderless(mut self, borderless: bool) -> Self {
        self.borderless = borderless;
        self
    }

    pub fn all_focusable(mut self, value: bool) -> Self {
        self.all_focusable = value;
        self
    }

    pub fn show_go_to_today(mut self, value: bool) -> Self {
        self.show_go_to_today = value;
        self
    }

    pub fn show_close_button(mut self, value: bool) -> Self {
        self.show_close_button = value;
        self
    }

    pub fn show_week_numbers(mut self, value: bool) -> Self {
        self.show_week_numbers = value;
        self
    }

    pub fn show_month_picker(mut self, value: bool) -> Self {
        self.show_month_picker = value;
        self
    }

    pub fn show_month_picker_as_overlay(mut self, value: bool) -> Self {
        self.show_month_picker_as_overlay = value;
        self
    }

    pub fn highlight_current_month(mut self, value: bool) -> Self {
        self.highlight_current_month = value;
        self
    }

    pub fn highlight_selected_month(mut self, value: bool) -> Self {
        self.highlight_selected_month = value;
        self
    }

    pub fn first_day_of_week(mut self, value: Weekday) -> Self {
        self.first_day_of_week = value;
        self
    }

    pub fn first_week_of_year(mut self, value: FirstWeekOfYear) -> Self {
        self.first_week_of_year = value;
        self
    }

    pub fn today(mut self, value: CalendarDate) -> Self {
        self.today = value;
        self
    }

    pub fn initial_picker_date(mut self, value: CalendarDate) -> Self {
        self.initial_picker_date = value;
        self
    }

    pub fn strings(mut self, value: CalendarStrings) -> Self {
        self.strings = value;
        self
    }

    pub fn bounds(mut self, min: Option<CalendarDate>, max: Option<CalendarDate>) -> Self {
        self.min_date = min;
        self.max_date = max;
        self
    }

    pub fn size(mut self, value: TextInputSize) -> Self {
        self.size = value;
        self
    }

    pub fn format_date(mut self, formatter: impl Fn(CalendarDate) -> String + 'static) -> Self {
        self.format_date = Box::new(formatter);
        self.formatted = self
            .selected
            .map_or_else(String::new, |date| (self.format_date)(date));
        self.synced_formatted = self.formatted.clone();
        self
    }

    pub fn parse_date(mut self, parser: impl Fn(&str) -> Option<CalendarDate> + 'static) -> Self {
        self.parse_date = Box::new(parser);
        self
    }

    pub fn on_select_date(
        mut self,
        listener: impl FnMut(Option<CalendarDate>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select_date = Some(Box::new(listener));
        self
    }

    pub fn on_open_change(mut self, listener: impl FnMut(bool, &mut App) + 'static) -> Self {
        self.on_open_change = Some(Box::new(listener));
        self
    }

    pub fn on_validation_result(
        mut self,
        listener: impl FnMut(DatePickerValidationResult, &mut App) + 'static,
    ) -> Self {
        self.on_validation_result = Some(Box::new(listener));
        self
    }

    pub fn selected_date(&self) -> Option<CalendarDate> {
        self.selected
    }

    pub fn formatted_value(&self) -> &str {
        &self.formatted
    }

    pub fn is_open(&self) -> bool {
        !self.disabled
            && if self.controlled_open {
                self.open_value
            } else {
                self.open_state
            }
    }

    pub fn validation_error(&self) -> Option<DatePickerValidationError> {
        self.validation_error
    }

    pub fn set_value(&mut self, value: Option<CalendarDate>, cx: &mut Context<Self>) {
        self.controlled_value = true;
        self.selected = value;
        self.formatted = value.map_or_else(String::new, |date| (self.format_date)(date));
        self.validation_error = None;
        cx.notify();
    }

    pub fn set_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.controlled_open {
            self.open_value = open;
        } else {
            self.open_state = open;
        }
        if !self.is_open() {
            self.calendar = None;
        }
        cx.notify();
    }

    fn request_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if (open && self.disabled) || open == self.is_open() {
            return;
        }
        if !self.controlled_open {
            self.open_state = open;
        }
        if let Some(listener) = &mut self.on_open_change {
            listener(open, cx);
        }
        if !self.is_open() {
            self.calendar = None;
        }
        cx.notify();
    }

    fn set_selected(&mut self, date: Option<CalendarDate>) {
        if !self.controlled_value {
            self.selected = date;
        }
        self.formatted = date.map_or_else(String::new, |date| (self.format_date)(date));
        self.validation_error = None;
    }

    fn report_validation(
        &mut self,
        error: Option<DatePickerValidationError>,
        cx: &mut Context<Self>,
    ) {
        self.validation_error = error;
        if let Some(listener) = &mut self.on_validation_result {
            listener(DatePickerValidationResult { error }, cx);
        }
        cx.notify();
    }

    fn validate_text(
        &mut self,
        explicit_date: Option<CalendarDate>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut error = None;
        if self.allow_text_input {
            if !self.formatted.is_empty() || explicit_date.is_some() {
                if self.selected.is_some_and(|selected| {
                    (self.format_date)(explicit_date.unwrap_or(selected)) == self.formatted
                }) {
                    return;
                }
                let parsed = explicit_date.or_else(|| (self.parse_date)(&self.formatted));
                match parsed {
                    None => {
                        self.formatted = self
                            .selected
                            .map_or_else(String::new, |date| (self.format_date)(date));
                        error = Some(DatePickerValidationError::InvalidInput);
                    }
                    Some(date) if self.is_out_of_bounds(date) => {
                        error = Some(DatePickerValidationError::OutOfBounds);
                    }
                    Some(date) => {
                        self.set_selected(Some(date));
                        self.emit_selected(Some(date), window, cx);
                    }
                }
            } else {
                if self.required {
                    error = Some(DatePickerValidationError::RequiredInput);
                }
                self.emit_selected(None, window, cx);
            }
        } else if self.required && self.formatted.is_empty() {
            error = Some(DatePickerValidationError::RequiredInput);
        }
        self.report_validation(error, cx);
    }

    fn is_out_of_bounds(&self, date: CalendarDate) -> bool {
        self.min_date.is_some_and(|min| date < min) || self.max_date.is_some_and(|max| date > max)
    }

    fn emit_selected(
        &mut self,
        date: Option<CalendarDate>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(listener) = &mut self.on_select_date {
            listener(date, window, cx);
        }
    }

    fn input_changed(&mut self, value: &str, cx: &mut Context<Self>) {
        if !self.allow_text_input || self.disabled {
            return;
        }
        if self.is_open() {
            self.request_open(false, cx);
        }
        self.formatted = value.to_owned();
        self.validation_error = None;
        cx.notify();
    }

    fn input_focused(&mut self, cx: &mut Context<Self>) {
        if !self.disable_auto_focus && !self.allow_text_input {
            self.request_open(true, cx);
        }
    }

    fn input_blurred(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.validate_text(None, window, cx);
    }

    fn input_clicked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled {
            return;
        }
        if !self.is_open() && self.open_on_click {
            self.request_open(true, cx);
        } else if self.allow_text_input && self.is_open() {
            self.dismiss(None, window, cx);
        }
    }

    fn input_key_down(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.to_ascii_lowercase();
        match key.as_str() {
            "enter" if !self.is_open() => {
                self.validate_text(None, window, cx);
                self.request_open(true, cx);
                true
            }
            "enter" if self.allow_text_input => {
                self.dismiss(None, window, cx);
                true
            }
            "escape" if self.is_open() => {
                self.dismiss(None, window, cx);
                if let Some(input) = &self.input {
                    let input = input.clone();
                    input.update(cx, |input, input_cx| input.focus(window, input_cx));
                }
                true
            }
            "arrowdown" | "down" if !self.is_open() => {
                self.request_open(true, cx);
                true
            }
            _ => false,
        }
    }

    fn dismiss(
        &mut self,
        newly_selected: Option<CalendarDate>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_open() {
            return;
        }
        self.request_open(false, cx);
        self.validate_text(newly_selected, window, cx);
        if !self.allow_text_input
            && let Some(date) = newly_selected
        {
            self.set_selected(Some(date));
            self.emit_selected(Some(date), window, cx);
        }
    }

    fn select_from_calendar(
        &mut self,
        date: CalendarDate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.request_open(false, cx);
        if self.allow_text_input {
            self.validate_text(Some(date), window, cx);
        } else {
            if !self.is_out_of_bounds(date) {
                self.set_selected(Some(date));
                self.report_validation(None, cx);
            }
            if let Some(listener) = &mut self.on_select_date {
                listener(Some(date), window, cx);
            }
        }
        if let Some(input) = &self.input {
            let input = input.clone();
            input.update(cx, |input, input_cx| input.focus(window, input_cx));
        }
    }

    fn ensure_input(&mut self, cx: &mut Context<Self>) {
        if self.input.is_some() {
            return;
        }
        let parent = cx.entity().downgrade();
        let parent_for_focus = parent.clone();
        let parent_for_blur = parent.clone();
        let parent_for_key = parent.clone();
        let parent_for_click = parent.clone();
        let id = format!("{}-input", self.id);
        let label = self.label.clone();
        let placeholder = self.placeholder.clone();
        let value = self.formatted.clone();
        let theme = self.theme;
        let disabled = self.disabled;
        let required = self.required;
        let read_only = !self.allow_text_input;
        let appearance = if self.underlined {
            TextInputAppearance::Underline
        } else {
            TextInputAppearance::Outline
        };
        let borderless = self.borderless;
        let size = self.size;
        let invalid = self.validation_error.is_some();
        let input = cx.new(|_| {
            Input::new(id, label, theme)
                .value(value)
                .placeholder(placeholder)
                .disabled(disabled)
                .read_only(read_only)
                .required(required)
                .invalid(invalid)
                .appearance(appearance)
                .borderless(borderless)
                .size(size)
                .on_change(move |value, app| {
                    let value = value.to_owned();
                    parent
                        .update(app, |this, cx| this.input_changed(&value, cx))
                        .ok();
                })
                .on_focus(move |_, app| {
                    parent_for_focus
                        .update(app, |this, cx| this.input_focused(cx))
                        .ok();
                })
                .on_blur(move |window, app| {
                    parent_for_blur
                        .update(app, |this, cx| this.input_blurred(window, cx))
                        .ok();
                })
                .on_key_down(move |event, window, app| {
                    parent_for_key
                        .update(app, |this, cx| this.input_key_down(event, window, cx))
                        .unwrap_or(false)
                })
                .on_click(move |_, window, app| {
                    parent_for_click
                        .update(app, |this, cx| this.input_clicked(window, cx))
                        .ok();
                })
        });
        self.input = Some(input);
        self.synced_formatted = self.formatted.clone();
    }

    fn ensure_calendar(&mut self, cx: &mut Context<Self>) {
        if !self.is_open() || self.calendar.is_some() {
            return;
        }
        let parent = cx.entity().downgrade();
        let parent_for_select = parent.clone();
        let selected = Some(self.selected.unwrap_or(self.initial_picker_date));
        let id = format!("{}-calendar", self.id);
        let theme = self.theme;
        let today = self.today;
        let strings = self.strings.clone();
        let min_date = self.min_date;
        let max_date = self.max_date;
        let first_day = self.first_day_of_week;
        let first_week = self.first_week_of_year;
        let all_focusable = self.all_focusable;
        let show_go_to_today = self.show_go_to_today;
        let show_close_button = self.show_close_button;
        let show_week_numbers = self.show_week_numbers;
        let show_month_picker = self.show_month_picker;
        let show_month_picker_as_overlay = self.show_month_picker_as_overlay;
        let highlight_current_month = self.highlight_current_month;
        let highlight_selected_month = self.highlight_selected_month;
        let calendar = cx.new(|_| {
            Calendar::new(id, theme)
                .value(selected)
                .today(today)
                .strings(strings)
                .first_day_of_week(first_day)
                .first_week_of_year(first_week)
                .min_date(min_date)
                .max_date(max_date)
                .all_focusable(all_focusable)
                .show_go_to_today(show_go_to_today)
                .show_close_button(show_close_button)
                .show_week_numbers(show_week_numbers)
                .show_month_picker(show_month_picker)
                .show_month_picker_as_overlay(show_month_picker_as_overlay)
                .highlight_current_month(highlight_current_month)
                .highlight_selected_month(highlight_selected_month)
                .focus_on_render(true)
                .on_select_date(move |date, _range, window, app| {
                    parent_for_select
                        .update(app, |this, cx| this.select_from_calendar(date, window, cx))
                        .ok();
                })
                .on_dismiss(move |window, app| {
                    parent
                        .update(app, |this, cx| {
                            this.dismiss(None, window, cx);
                            if let Some(input) = &this.input {
                                let input = input.clone();
                                input.update(cx, |input, input_cx| input.focus(window, input_cx));
                            }
                        })
                        .ok();
                })
        });
        self.calendar = Some(calendar);
    }
}

impl Render for DatePicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_input(cx);
        self.ensure_calendar(cx);

        let invalid = self.validation_error.is_some();
        if self.synced_formatted != self.formatted || self.synced_invalid != invalid {
            if let Some(input) = &self.input {
                let input = input.clone();
                let value = self.formatted.clone();
                input.update(cx, |input, input_cx| {
                    input.set_value(value.clone());
                    input.set_invalid(invalid);
                    input_cx.notify();
                });
            }
            self.synced_formatted = self.formatted.clone();
            self.synced_invalid = invalid;
        }

        let colors = self.theme.colors;
        let open = self.is_open();
        let mut root = div()
            .id(format!("{}-root", self.id))
            .role(gpui::Role::ComboBox)
            .aria_label(self.label.clone())
            .aria_expanded(open)
            .flex()
            .flex_col()
            .gap(px(Spacing::XS))
            .w_full()
            .relative();
        if let Some(input) = &self.input {
            let bounds_entity = cx.entity().clone();
            let input = div()
                .relative()
                .w_full()
                .child(input.clone().into_any_element())
                .child(
                    canvas(
                        move |bounds, _, cx| {
                            bounds_entity.update(cx, |this, cx| {
                                if this.input_bounds != Some(bounds) {
                                    this.input_bounds = Some(bounds);
                                    if this.is_open() {
                                        cx.notify();
                                    }
                                }
                            });
                        },
                        |_, _, _, _| (),
                    )
                    .absolute()
                    .inset_0(),
                );
            root = root.child(input);
        }
        if open && let Some(input_bounds) = self.input_bounds {
            if let Some(calendar) = &self.calendar {
                let popup = div()
                    .id(format!("{}-popup", self.id))
                    .p(px(Spacing::MEDIUM))
                    .rounded_md()
                    .border_1()
                    .border_color(colors.stroke2.to_gpui())
                    .bg(colors.background1.to_gpui())
                    .shadow(Elevation::Level16.gpui_shadows(&self.theme))
                    .role(gpui::Role::Dialog)
                    .aria_label("Calendar")
                    .child(calendar.clone().into_any_element());
                root = root
                    .child(
                        deferred(
                            anchored()
                                .attach(input_bounds, Anchor::BottomLeft)
                                .anchor(Anchor::TopLeft)
                                .offset(point(px(0.0), px(Spacing::XS)))
                                .child(popup),
                        )
                        .with_priority(2),
                    )
                    .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                        this.dismiss(None, window, cx);
                    }));
            }
        } else {
            self.calendar = None;
        }
        let _ = window;
        root
    }
}

fn parse_default_date(value: &str) -> Option<NaiveDate> {
    [
        "%Y-%m-%d",
        "%m/%d/%Y",
        "%m/%d/%y",
        "%B %-d, %Y",
        "%B %-d %Y",
        "%b %-d, %Y",
        "%a %b %-d %Y",
    ]
    .iter()
    .find_map(|format| NaiveDate::parse_from_str(value.trim(), format).ok())
    .or_else(|| {
        let date = NaiveDate::parse_from_str(value.trim(), "%d/%m/%Y").ok()?;
        (date.year() >= 1000).then_some(date)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_parser_accepts_iso_and_common_us_dates_and_rejects_invalid_values() {
        assert_eq!(
            parse_default_date("2025-12-18"),
            NaiveDate::from_ymd_opt(2025, 12, 18)
        );
        assert_eq!(
            parse_default_date("12/18/2025"),
            NaiveDate::from_ymd_opt(2025, 12, 18)
        );
        assert_eq!(parse_default_date("February 30, 2025"), None);
        assert_eq!(parse_default_date("not a date"), None);
    }

    #[test]
    fn date_bounds_are_inclusive_at_both_ends() {
        let min = NaiveDate::from_ymd_opt(2025, 12, 1).unwrap();
        let max = NaiveDate::from_ymd_opt(2025, 12, 31).unwrap();
        let picker = DatePicker::new(
            "date",
            "Date",
            crate::ThemeResolver.resolve(crate::ThemeId::FluentDefaultLight),
        )
        .bounds(Some(min), Some(max));
        assert!(!picker.is_out_of_bounds(min));
        assert!(!picker.is_out_of_bounds(max));
        assert!(picker.is_out_of_bounds(min.pred_opt().unwrap()));
        assert!(picker.is_out_of_bounds(max.succ_opt().unwrap()));
    }
}
