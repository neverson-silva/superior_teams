//! TimePicker composed from the native Combobox, with range-generated options,
//! strict/freeform parsing and controllable selected-time state.

use chrono::{Duration, Local, NaiveDateTime, Timelike};
use gpui::prelude::*;
use gpui::{App, Context, Entity, KeyDownEvent, Render, SharedString, Window, div};

use crate::ResolvedTheme;
use crate::components::behavior::{ComboBoxModel, ComboOption};
use crate::components::combobox::{ComboBoxAppearance, Combobox};
use crate::components::native::ComponentSize;

type ChangeListener = dyn FnMut(TimePickerChangeData, &mut Window, &mut App) + 'static;
type OpenListener = dyn FnMut(bool, &mut Window, &mut App) + 'static;
type Formatter = dyn Fn(NaiveDateTime, TimeFormatOptions) -> String + 'static;
type Parser = dyn Fn(&str, NaiveDateTime, NaiveDateTime, TimeFormatOptions) -> TimePickerValidationResult
    + 'static;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TimePickerHourCycle {
    H11,
    H12,
    #[default]
    H23,
    H24,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TimeFormatOptions {
    pub hour_cycle: Option<TimePickerHourCycle>,
    pub show_seconds: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimePickerValidationError {
    InvalidInput,
    OutOfBounds,
    RequiredInput,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TimePickerValidationResult {
    /// Out-of-bounds input retains the parsed time, matching React's parser.
    pub time: Option<NaiveDateTime>,
    pub error: Option<TimePickerValidationError>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimePickerChangeData {
    pub selected_time: Option<NaiveDateTime>,
    pub selected_time_text: String,
    pub error_type: Option<TimePickerValidationError>,
}

/// Fluent TimePicker with source-compatible option generation and Combobox
/// behavior. Dates are represented as local civil date/time values; no timezone
/// conversion is performed by the native control.
pub struct TimePicker {
    id: SharedString,
    label: SharedString,
    placeholder: SharedString,
    theme: ResolvedTheme,
    selected_time: Option<NaiveDateTime>,
    controlled_selected_time: bool,
    date_anchor: NaiveDateTime,
    start_hour: u32,
    end_hour: u32,
    increment: u32,
    freeform: bool,
    hour_cycle: Option<TimePickerHourCycle>,
    show_seconds: bool,
    disabled: bool,
    read_only: bool,
    required: bool,
    size: ComponentSize,
    appearance: ComboBoxAppearance,
    open: Option<bool>,
    default_open: bool,
    text: String,
    submitted_text: String,
    combobox: Option<Entity<Combobox>>,
    options: Vec<ComboOption>,
    synced_text: String,
    synced_key: String,
    formatter: Option<Box<Formatter>>,
    parser: Option<Box<Parser>>,
    on_time_change: Option<Box<ChangeListener>>,
    on_open_change: Option<Box<OpenListener>>,
}

impl TimePicker {
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        let anchor = Local::now().naive_local();
        Self {
            id: id.into(),
            label: label.into(),
            placeholder: SharedString::default(),
            theme,
            selected_time: None,
            controlled_selected_time: false,
            date_anchor: anchor,
            start_hour: 0,
            end_hour: 24,
            increment: 30,
            freeform: false,
            hour_cycle: None,
            show_seconds: false,
            disabled: false,
            read_only: false,
            required: false,
            size: ComponentSize::Medium,
            appearance: ComboBoxAppearance::Outline,
            open: None,
            default_open: false,
            text: String::new(),
            submitted_text: String::new(),
            combobox: None,
            options: Vec::new(),
            synced_text: String::new(),
            synced_key: String::new(),
            formatter: None,
            parser: None,
            on_time_change: None,
            on_open_change: None,
        }
    }

    pub fn placeholder(mut self, value: impl Into<SharedString>) -> Self {
        self.placeholder = value.into();
        self
    }

    pub fn selected_time(mut self, value: Option<NaiveDateTime>) -> Self {
        self.controlled_selected_time = true;
        self.selected_time = value;
        self.text = value.map_or_else(String::new, |time| self.formatted_time(time));
        self.submitted_text = self.text.clone();
        self.synced_text = self.text.clone();
        self.synced_key = value.map_or_else(String::new, time_to_key);
        self
    }

    pub fn default_selected_time(mut self, value: Option<NaiveDateTime>) -> Self {
        if !self.controlled_selected_time {
            self.selected_time = value;
            self.text = value.map_or_else(String::new, |time| self.formatted_time(time));
            self.submitted_text = self.text.clone();
            self.synced_text = self.text.clone();
            self.synced_key = value.map_or_else(String::new, time_to_key);
        }
        self
    }

    pub fn date_anchor(mut self, value: NaiveDateTime) -> Self {
        self.date_anchor = value;
        self.rebuild_options();
        self
    }

    pub fn start_hour(mut self, value: u32) -> Self {
        self.start_hour = value.min(24);
        self.rebuild_options();
        self
    }

    pub fn end_hour(mut self, value: u32) -> Self {
        self.end_hour = value.min(24);
        self.rebuild_options();
        self
    }

    pub fn increment(mut self, minutes: u32) -> Self {
        self.increment = minutes;
        self.rebuild_options();
        self
    }

    pub fn freeform(mut self, enabled: bool) -> Self {
        self.freeform = enabled;
        self
    }

    pub fn hour_cycle(mut self, value: Option<TimePickerHourCycle>) -> Self {
        self.hour_cycle = value;
        self.rebuild_options();
        self.refresh_text();
        self
    }

    pub fn show_seconds(mut self, show: bool) -> Self {
        self.show_seconds = show;
        self.rebuild_options();
        self.refresh_text();
        self
    }

    pub fn disabled(mut self, value: bool) -> Self {
        self.disabled = value;
        self
    }

    pub fn read_only(mut self, value: bool) -> Self {
        self.read_only = value;
        self
    }

    pub fn required(mut self, value: bool) -> Self {
        self.required = value;
        self
    }

    pub fn size(mut self, value: ComponentSize) -> Self {
        self.size = value;
        self
    }

    pub fn appearance(mut self, value: ComboBoxAppearance) -> Self {
        self.appearance = value;
        self
    }

    pub fn open(mut self, value: bool) -> Self {
        self.open = Some(value);
        self
    }

    pub fn default_open(mut self, value: bool) -> Self {
        self.default_open = value;
        self
    }

    pub fn format_time(
        mut self,
        formatter: impl Fn(NaiveDateTime, TimeFormatOptions) -> String + 'static,
    ) -> Self {
        self.formatter = Some(Box::new(formatter));
        self.rebuild_options();
        self.refresh_text();
        self
    }

    pub fn parse_time(
        mut self,
        parser: impl Fn(
            &str,
            NaiveDateTime,
            NaiveDateTime,
            TimeFormatOptions,
        ) -> TimePickerValidationResult
        + 'static,
    ) -> Self {
        self.parser = Some(Box::new(parser));
        self
    }

    pub fn on_time_change(
        mut self,
        listener: impl FnMut(TimePickerChangeData, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_time_change = Some(Box::new(listener));
        self
    }

    pub fn on_open_change(
        mut self,
        listener: impl FnMut(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_change = Some(Box::new(listener));
        self
    }

    pub fn selected(&self) -> Option<NaiveDateTime> {
        self.selected_time
    }

    pub fn options(&self) -> &[ComboOption] {
        &self.options
    }

    pub fn set_selected_time(&mut self, value: Option<NaiveDateTime>, cx: &mut Context<Self>) {
        self.controlled_selected_time = true;
        self.selected_time = value;
        self.refresh_text();
        cx.notify();
    }

    pub fn set_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.open = Some(open);
        if let Some(combobox) = &self.combobox {
            let combobox = combobox.clone();
            combobox.update(cx, |combobox, cx| combobox.set_controlled_open(open, cx));
        }
        cx.notify();
    }

    fn format_options(&self) -> TimeFormatOptions {
        TimeFormatOptions {
            hour_cycle: self.hour_cycle,
            show_seconds: self.show_seconds,
        }
    }

    fn formatted_time(&self, value: NaiveDateTime) -> String {
        if let Some(formatter) = &self.formatter {
            return formatter(value, self.format_options());
        }
        format_time(value, self.format_options())
    }

    fn parsed_time(&self, value: &str) -> TimePickerValidationResult {
        let (start, end) = self.date_range();
        if let Some(parser) = &self.parser {
            return parser(value, start, end, self.format_options());
        }
        parse_time(value, start, end, self.format_options())
    }

    fn date_range(&self) -> (NaiveDateTime, NaiveDateTime) {
        let day = self.date_anchor.date().and_hms_opt(0, 0, 0).unwrap();
        let start = day + Duration::hours(i64::from(self.start_hour));
        let mut end = day + Duration::hours(i64::from(self.end_hour));
        if self.start_hour > self.end_hour || self.end_hour == 24 {
            end += Duration::days(1);
        }
        (start, end)
    }

    fn rebuild_options(&mut self) {
        self.options.clear();
        if self.increment == 0 {
            return;
        }
        let (start, end) = self.date_range();
        let mut time = start;
        // The source range cannot span more than one day; this cap also keeps
        // caller-provided one-minute increments bounded to 1,440 rows.
        for _ in 0..1440 {
            if time >= end {
                break;
            }
            self.options.push(ComboOption {
                value: time_to_key(time),
                label: self.formatted_time(time),
                disabled: false,
                group: None,
            });
            time += Duration::minutes(i64::from(self.increment));
        }
    }

    fn refresh_text(&mut self) {
        self.text = self
            .selected_time
            .map_or_else(String::new, |time| self.formatted_time(time));
        self.submitted_text = self.text.clone();
        self.synced_text = self.text.clone();
        self.synced_key = self.selected_time.map_or_else(String::new, time_to_key);
    }

    fn value_changed(&mut self, value: &str, cx: &mut Context<Self>) {
        if self.disabled || self.read_only {
            return;
        }
        self.text = value.to_owned();
        cx.notify();
    }

    fn open_changed(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.is_none() {
            self.default_open = open;
        }
        if let Some(listener) = &mut self.on_open_change {
            listener(open, window, cx);
        }
    }

    fn commit_text(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.freeform || self.disabled || self.read_only || self.submitted_text == value {
            return;
        }
        let parsed = self.parsed_time(value);
        self.emit_change(parsed.time, value.to_owned(), parsed.error, window, cx);
    }

    fn commit_key(
        &mut self,
        event: &KeyDownEvent,
        model: &ComboBoxModel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key.eq_ignore_ascii_case("enter") && model.active_index().is_none() {
            let value = if model.query().is_empty() {
                self.text.clone()
            } else {
                model.query().to_owned()
            };
            self.commit_text(&value, window, cx);
        }
    }

    fn commit_blur(&mut self, model: &ComboBoxModel, window: &mut Window, cx: &mut Context<Self>) {
        if self.freeform {
            let value = if model.query().is_empty() {
                self.text.clone()
            } else {
                model.query().to_owned()
            };
            self.commit_text(&value, window, cx);
        }
    }

    fn option_selected(&mut self, values: &[String], window: &mut Window, cx: &mut Context<Self>) {
        let selected = values.first().and_then(|key| key_to_time(key));
        let text = selected.map_or_else(String::new, |time| self.formatted_time(time));
        self.emit_change(selected, text, None, window, cx);
    }

    fn emit_change(
        &mut self,
        selected_time: Option<NaiveDateTime>,
        selected_time_text: String,
        error_type: Option<TimePickerValidationError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.controlled_selected_time {
            self.selected_time = selected_time;
        }
        self.text = selected_time_text.clone();
        self.submitted_text = selected_time_text.clone();
        if let Some(listener) = &mut self.on_time_change {
            listener(
                TimePickerChangeData {
                    selected_time,
                    selected_time_text,
                    error_type,
                },
                window,
                cx,
            );
        }
        cx.notify();
    }

    fn ensure_combobox(&mut self, cx: &mut Context<Self>) {
        if self.combobox.is_some() {
            return;
        }
        self.rebuild_options();
        let parent = cx.entity().downgrade();
        let parent_for_value = parent.clone();
        let parent_for_select = parent.clone();
        let parent_for_blur = parent.clone();
        let parent_for_key = parent.clone();
        let parent_for_open = parent.clone();
        let id = format!("{}-combobox", self.id);
        let label = self.label.clone();
        let placeholder = self.placeholder.clone();
        let options = self.options.clone();
        let value = self.text.clone();
        let selected_values = self.selected_time.map(time_to_key).into_iter().collect();
        let theme = self.theme;
        let size = self.size;
        let appearance = self.appearance;
        let freeform = self.freeform;
        let disabled = self.disabled;
        let read_only = self.read_only;
        let required = self.required;
        let open = self.open;
        let default_open = self.default_open;
        let combobox = cx.new(|_| {
            let mut combobox = Combobox::new(id, label, options, theme)
                .placeholder(placeholder)
                .size(size)
                .appearance(appearance)
                .selected_values(selected_values)
                .value(value)
                .freeform(freeform)
                .filtering(true)
                .clearable(true)
                .disabled(disabled)
                .read_only(read_only)
                .required(required);
            if let Some(open) = open {
                combobox = combobox.open(open);
            } else {
                combobox = combobox.default_open(default_open);
            }
            combobox
                .on_value_change(move |value, _, app| {
                    let value = value.to_owned();
                    parent_for_value
                        .update(app, |this, cx| this.value_changed(&value, cx))
                        .ok();
                })
                .on_selected_options_change(move |values, window, app| {
                    let values = values.to_vec();
                    parent_for_select
                        .update(app, |this, cx| this.option_selected(&values, window, cx))
                        .ok();
                })
                .on_blur(move |model, window, app| {
                    parent_for_blur
                        .update(app, |this, cx| this.commit_blur(model, window, cx))
                        .ok();
                })
                .on_key_down(move |event, model, window, app| {
                    parent_for_key
                        .update(app, |this, cx| this.commit_key(event, model, window, cx))
                        .ok();
                })
                .on_open_change(move |open, window, app| {
                    parent_for_open
                        .update(app, |this, cx| this.open_changed(open, window, cx))
                        .ok();
                })
        });
        self.combobox = Some(combobox);
        self.synced_text = self.text.clone();
        self.synced_key = self.selected_time.map_or_else(String::new, time_to_key);
    }
}

impl Render for TimePicker {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_combobox(cx);
        let key = self.selected_time.map_or_else(String::new, time_to_key);
        if self.synced_text != self.text || self.synced_key != key {
            if let Some(combobox) = &self.combobox {
                let combobox = combobox.clone();
                let value = self.text.clone();
                let selected = self
                    .selected_time
                    .map(time_to_key)
                    .into_iter()
                    .collect::<Vec<_>>();
                combobox.update(cx, |combobox, cx| {
                    combobox.set_selected_values(selected, cx);
                    combobox.set_value(value.clone(), cx);
                });
            }
            self.synced_text = self.text.clone();
            self.synced_key = key;
        }
        div()
            .id(format!("{}-time-picker", self.id))
            .w_full()
            .when_some(self.combobox.clone(), |root, combobox| {
                root.child(combobox.into_any_element())
            })
    }
}

fn time_to_key(time: NaiveDateTime) -> String {
    time.format("%Y-%m-%dT%H:%M:%S%.f").to_string()
}

fn key_to_time(value: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S%.f")
        .or_else(|_| NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S"))
        .ok()
}

pub fn format_time(value: NaiveDateTime, options: TimeFormatOptions) -> String {
    let hour = value.hour();
    let minute = value.minute();
    let second = value.second();
    let time = match options.hour_cycle {
        Some(TimePickerHourCycle::H11) => format!("{}:{minute:02}", hour % 12),
        Some(TimePickerHourCycle::H12) => {
            let hour = if hour % 12 == 0 { 12 } else { hour % 12 };
            format!("{hour}:{minute:02}")
        }
        Some(TimePickerHourCycle::H24) if hour == 0 => format!("24:{minute:02}"),
        _ => format!("{hour:02}:{minute:02}"),
    };
    let with_seconds = if options.show_seconds {
        format!("{time}:{second:02}")
    } else {
        time
    };
    if matches!(
        options.hour_cycle,
        Some(TimePickerHourCycle::H11 | TimePickerHourCycle::H12)
    ) {
        format!("{with_seconds} {}", if hour < 12 { "AM" } else { "PM" })
    } else {
        with_seconds
    }
}

pub fn parse_time(
    value: &str,
    start: NaiveDateTime,
    end: NaiveDateTime,
    options: TimeFormatOptions,
) -> TimePickerValidationResult {
    let invalid = || TimePickerValidationResult {
        time: None,
        error: Some(TimePickerValidationError::InvalidInput),
    };
    let value = value.trim();
    if value.is_empty() {
        return TimePickerValidationResult {
            time: None,
            error: Some(TimePickerValidationError::RequiredInput),
        };
    }
    let use_12_hour = matches!(
        options.hour_cycle,
        Some(TimePickerHourCycle::H11 | TimePickerHourCycle::H12)
    );
    let (time_text, suffix) = if use_12_hour {
        let Some((time, suffix)) = value.rsplit_once(' ') else {
            return invalid();
        };
        let suffix = suffix.to_ascii_lowercase();
        if suffix != "am" && suffix != "pm" {
            return invalid();
        }
        (time, Some(suffix))
    } else {
        (value, None)
    };
    let parts: Vec<_> = time_text.split(':').collect();
    if parts.len() != if options.show_seconds { 3 } else { 2 } {
        return invalid();
    }
    if parts[0].is_empty() || parts[0].len() > 2 || !parts[0].bytes().all(|b| b.is_ascii_digit()) {
        return invalid();
    }
    if parts[1].len() != 2 || !parts[1].bytes().all(|b| b.is_ascii_digit()) {
        return invalid();
    }
    if options.show_seconds
        && (parts[2].len() != 2 || !parts[2].bytes().all(|b| b.is_ascii_digit()))
    {
        return invalid();
    }
    let Ok(mut hour) = parts[0].parse::<u32>() else {
        return invalid();
    };
    let Ok(minute) = parts[1].parse::<u32>() else {
        return invalid();
    };
    let second = if options.show_seconds {
        parts[2].parse::<u32>().unwrap_or(60)
    } else {
        0
    };
    if minute > 59 || second > 59 {
        return invalid();
    }
    if use_12_hour {
        if hour > 12 {
            return invalid();
        }
        if suffix.as_deref() == Some("am") && hour == 12 {
            hour = 0;
        } else if suffix.as_deref() == Some("pm") && hour != 12 {
            hour += 12;
        }
    } else if hour > 24 {
        return invalid();
    }
    let day = start.date().and_hms_opt(0, 0, 0).unwrap();
    let mut candidate = day
        + Duration::hours(i64::from(hour))
        + Duration::minutes(i64::from(minute))
        + Duration::seconds(i64::from(second));
    if candidate < start {
        candidate += Duration::days(1);
    }
    TimePickerValidationResult {
        time: Some(candidate),
        error: (candidate >= end).then_some(TimePickerValidationError::OutOfBounds),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn anchor() -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2025, 1, 2)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap()
    }

    #[test]
    fn generated_options_use_half_open_ranges_and_wrap_midnight() {
        let picker = TimePicker::new(
            "time",
            "Time",
            crate::ThemeResolver.resolve(crate::ThemeId::FluentDefaultLight),
        )
        .date_anchor(anchor())
        .start_hour(22)
        .end_hour(2)
        .increment(60);
        assert_eq!(picker.options.len(), 4);
        assert_eq!(picker.options[0].label, "22:00");
        assert_eq!(picker.options[3].label, "01:00");
    }

    #[test]
    fn parsing_applies_hour_cycle_and_reports_bounds() {
        let start = anchor() + Duration::hours(6);
        let end = start + Duration::hours(12);
        let options = TimeFormatOptions {
            hour_cycle: Some(TimePickerHourCycle::H12),
            show_seconds: false,
        };
        let parsed = parse_time("7:30 PM", start, end, options);
        assert_eq!(
            parsed.time,
            Some(anchor() + Duration::hours(19) + Duration::minutes(30))
        );
        assert_eq!(parsed.error, Some(TimePickerValidationError::OutOfBounds));
        assert_eq!(
            parse_time("", start, end, options).error,
            Some(TimePickerValidationError::RequiredInput)
        );
        assert_eq!(
            parse_time("25:30", start, end, TimeFormatOptions::default()).error,
            Some(TimePickerValidationError::InvalidInput)
        );
    }
}
