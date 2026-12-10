use crate::ui::{
    i18n::{Locale, tr},
    teams::TeamTextArea,
    theme::Theme,
};
use chrono::{DateTime, Datelike, Local, NaiveDateTime, Timelike};
use gpui::{
    Context, Entity, FocusHandle, InteractiveElement, Render, Window, div, prelude::*, px, rgb,
};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ActivityMode {
    Transcript,
    Attendance,
}

#[derive(Clone, PartialEq, Eq)]
pub struct MeetingTranscript {
    pub id: String,
    pub created_at: String,
}

#[derive(Clone, PartialEq, Eq)]
pub struct MeetingRecord {
    pub id: String,
    pub start_at: String,
    pub participants: usize,
}

#[derive(Clone, PartialEq, Eq)]
pub struct MeetingAttendance {
    pub display_name: String,
    pub email: String,
    pub seconds: u64,
}

#[derive(Clone, PartialEq, Eq)]
pub enum ActivityDialogAction {
    RequestData {
        action: String,
        join_url: String,
        record_id: String,
    },
    Close,
}

pub struct CalendarActivityDialog {
    pub theme: Theme,
    pub locale: Locale,
    pub visible: bool,
    pub mode: ActivityMode,
    pub event_title: String,
    pub join_url: String,
    pub transcripts: Vec<MeetingTranscript>,
    pub records: Vec<MeetingRecord>,
    pub attendance: Vec<MeetingAttendance>,
    pub selected_record: Option<usize>,
    pub transcript_text: String,
    pub truncated: bool,
    pub loading: bool,
    pub issue: String,
    pub last_action: Option<ActivityDialogAction>,
    transcript_area: Option<Entity<TeamTextArea>>,
    action_handler: Option<Rc<dyn Fn(ActivityDialogAction)>>,
    focus_handle: Option<FocusHandle>,
    previous_focus: Option<FocusHandle>,
    was_visible: bool,
    needs_focus: bool,
}

impl Default for CalendarActivityDialog {
    fn default() -> Self {
        Self {
            theme: Theme::dark(),
            locale: Locale::PtBr,
            visible: false,
            mode: ActivityMode::Transcript,
            event_title: String::new(),
            join_url: String::new(),
            transcripts: Vec::new(),
            records: Vec::new(),
            attendance: Vec::new(),
            selected_record: None,
            transcript_text: String::new(),
            truncated: false,
            loading: false,
            issue: String::new(),
            last_action: None,
            transcript_area: None,
            action_handler: None,
            focus_handle: None,
            previous_focus: None,
            was_visible: false,
            needs_focus: false,
        }
    }
}

impl CalendarActivityDialog {
    pub fn new(theme: Theme, locale: Locale) -> Self {
        Self {
            theme,
            locale,
            ..Self::default()
        }
    }

    pub fn with_action_handler(
        theme: Theme,
        locale: Locale,
        handler: impl Fn(ActivityDialogAction) + 'static,
    ) -> Self {
        let mut view = Self::new(theme, locale);
        view.action_handler = Some(Rc::new(handler));
        view
    }
    pub fn set_action_handler(&mut self, handler: impl Fn(ActivityDialogAction) + 'static) {
        self.action_handler = Some(Rc::new(handler));
    }

    pub fn open_for(
        &mut self,
        mode: ActivityMode,
        title: impl Into<String>,
        join_url: impl Into<String>,
    ) {
        self.mode = mode;
        self.event_title = title.into();
        self.join_url = join_url.into();
        self.visible = true;
        self.needs_focus = true;
        self.selected_record = None;
        self.transcripts.clear();
        self.records.clear();
        self.attendance.clear();
        self.transcript_text.clear();
        self.truncated = false;
        self.issue.clear();
        self.loading = true;
        self.request(
            match mode {
                ActivityMode::Transcript => "transcripts",
                ActivityMode::Attendance => "attendanceReports",
            },
            String::new(),
        );
    }

    pub fn apply_transcripts(&mut self, rows: Vec<MeetingTranscript>, truncated: bool) {
        self.transcripts = rows;
        self.truncated = truncated;
        self.loading = false;
    }
    pub fn apply_records(&mut self, rows: Vec<MeetingRecord>, truncated: bool) {
        self.records = rows;
        self.truncated = truncated;
        self.loading = false;
    }
    pub fn apply_attendance(&mut self, rows: Vec<MeetingAttendance>, truncated: bool) {
        self.attendance = rows;
        self.truncated = truncated;
        self.loading = false;
    }
    pub fn apply_transcript_text(&mut self, text: impl Into<String>) {
        self.transcript_text = text.into();
        self.loading = false;
    }

    fn request(&mut self, action: &str, record_id: String) {
        self.loading = true;
        self.dispatch(ActivityDialogAction::RequestData {
            action: action.into(),
            join_url: self.join_url.clone(),
            record_id,
        });
    }

    fn dispatch(&mut self, action: ActivityDialogAction) {
        self.last_action = Some(action.clone());
        if let Some(handler) = &self.action_handler {
            handler(action);
        }
    }

    fn select_transcript(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(row) = self.transcripts.get(index) {
            self.selected_record = Some(index);
            self.request("transcriptContent", row.id.clone());
        }
        cx.notify();
    }

    fn open_records(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(row) = self.records.get(index) {
            self.selected_record = Some(index);
            self.attendance.clear();
            self.request("attendanceRecords", row.id.clone());
        }
        cx.notify();
    }
}

impl Render for CalendarActivityDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let show_back = match self.mode {
            ActivityMode::Transcript => !self.transcript_text.is_empty(),
            ActivityMode::Attendance => self.selected_record.is_some(),
        };
        if !self.visible {
            if self.was_visible {
                if let (Some(focus), Some(previous)) =
                    (&self.focus_handle, self.previous_focus.take())
                    && focus.contains_focused(window, cx)
                {
                    window.focus(&previous, cx);
                }
                self.was_visible = false;
            }
            return div().size_0();
        }
        let focus = self
            .focus_handle
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        if self.needs_focus {
            if !focus.contains_focused(window, cx) {
                self.previous_focus = window.focused(cx);
            }
            window.focus(&focus, cx);
            self.needs_focus = false;
        }
        self.was_visible = true;
        let transcript_area = if self.transcript_text.is_empty() {
            None
        } else {
            let text = self.transcript_text.clone();
            let locale = self.locale;
            if self.transcript_area.is_none() {
                let background = t.color("surface0");
                self.transcript_area = Some(cx.new(|area_cx| {
                    TeamTextArea::new(
                        area_cx,
                        t,
                        locale,
                        "calendar-dialog.transcript",
                        "",
                        text.clone(),
                        498.,
                        280.,
                        background,
                        t.line,
                        |_, _| {},
                    )
                    .with_id("calendar-activity-transcript")
                    .with_read_only()
                    .with_text_metrics(13., 18.)
                }));
            }
            let area = self.transcript_area.as_ref().unwrap().clone();
            let background = t.color("surface0");
            area.update(cx, |area, area_cx| {
                area.set_theme_locale(t, locale, area_cx);
                area.set_colors(background, t.line, area_cx);
                area.configure_metrics(13., 18., 9., 8., area_cx);
                area.configure_size(498., 280., area_cx);
                if area.text != text {
                    area.set_text(text, area_cx);
                }
            });
            Some(area)
        };
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::rgba(0x99000000))
            .track_focus(&focus)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.visible = false;
                    this.dispatch(ActivityDialogAction::Close);
                    cx.notify();
                }
            }))
            .child(
                div()
                    .w(px(540.))
                    .max_h(px(680.))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p(px(20.))
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(t.line))
                    .bg(rgb(t.surface))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .flex_grow(1.)
                                    .text_size(px(18.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(match (self.mode, self.selected_record.is_some()) {
                                        (ActivityMode::Attendance, true) => tr(
                                            self.locale,
                                            "calendar-attendance.title",
                                            "Presença na reunião",
                                        ),
                                        (ActivityMode::Attendance, false) => tr(
                                            self.locale,
                                            "calendar-attendance.reports",
                                            "Relatórios de presença",
                                        ),
                                        (ActivityMode::Transcript, true) => tr(
                                            self.locale,
                                            "calendar-dialog.transcript",
                                            "Transcrição da reunião",
                                        ),
                                        (ActivityMode::Transcript, false) => tr(
                                            self.locale,
                                            "calendar-dialog.transcripts",
                                            "Transcrições da reunião",
                                        ),
                                    }),
                            )
                            .child(
                                keyboard_button(
                                    div()
                                        .px(px(8.))
                                        .py(px(5.))
                                        .rounded_sm()
                                        .bg(rgb(t.surface2))
                                        .cursor_pointer()
                                        .id("calendar-activity-close-x")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.visible = false;
                                            this.dispatch(ActivityDialogAction::Close);
                                            cx.notify();
                                        })),
                                    t,
                                )
                                .child("×"),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(t.muted))
                            .child(self.event_title.clone()),
                    )
                    .child(if show_back {
                        keyboard_button(
                            div()
                                .px(px(8.))
                                .py(px(5.))
                                .text_color(rgb(t.brand_bright))
                                .id("calendar-activity-back")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.selected_record = None;
                                    this.transcript_text.clear();
                                    this.attendance.clear();
                                    let action = match this.mode {
                                        ActivityMode::Transcript => "transcripts",
                                        ActivityMode::Attendance => "attendanceReports",
                                    };
                                    this.request(action, String::new());
                                    cx.notify();
                                })),
                            t,
                        )
                        .child(tr(
                            self.locale,
                            "calendar-dialog.allTranscripts",
                            "← Voltar",
                        ))
                        .into_any_element()
                    } else {
                        div().into_any_element()
                    })
                    .child(
                        if self.transcripts.is_empty()
                            && self.records.is_empty()
                            && self.transcript_text.is_empty()
                            && self.attendance.is_empty()
                        {
                            div()
                                .p(px(12.))
                                .text_size(px(13.))
                                .text_color(rgb(t.muted))
                                .child(match self.mode {
                                    ActivityMode::Attendance => tr(
                                        self.locale,
                                        "calendar-attendance.empty",
                                        "Nenhum relatório de presença disponível.",
                                    ),
                                    ActivityMode::Transcript => tr(
                                        self.locale,
                                        "calendar-dialog.empty",
                                        "Nenhuma transcrição disponível.",
                                    ),
                                })
                        } else {
                            div()
                        },
                    )
                    .child(match self.mode {
                        ActivityMode::Transcript if self.transcript_text.is_empty() => div()
                            .min_h(px(80.))
                            .max_h(px(300.))
                            .id("calendar-activity-list")
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .children(self.transcripts.iter().enumerate().map(|(index, row)| {
                                keyboard_button(
                                    div()
                                        .w_full()
                                        .p(px(10.))
                                        .rounded_sm()
                                        .bg(rgb(t.surface2))
                                        .cursor_pointer()
                                        .id(format!(
                                            "calendar-activity-transcript-{index}-{}",
                                            row.id
                                        ))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.select_transcript(index, cx)
                                        })),
                                    t,
                                )
                                .child(format!(
                                    "{} · {}",
                                    tr(
                                        self.locale,
                                        "calendar-dialog.transcriptShort",
                                        "Transcrição"
                                    ),
                                    format_activity_date(&row.created_at, self.locale)
                                ))
                            }))
                            .into_any_element(),
                        ActivityMode::Transcript => transcript_area
                            .map(|area| area.into_any_element())
                            .unwrap_or_else(|| div().size_0().into_any_element()),
                        ActivityMode::Attendance if self.selected_record.is_none() => div()
                            .min_h(px(80.))
                            .max_h(px(300.))
                            .id("calendar-activity-list")
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .children(self.records.iter().enumerate().map(|(index, row)| {
                                keyboard_button(
                                    div()
                                        .w_full()
                                        .p(px(10.))
                                        .rounded_sm()
                                        .bg(rgb(t.surface2))
                                        .id(format!(
                                            "calendar-activity-attendance-record-{index}-{}",
                                            row.id
                                        ))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.open_records(index, cx)
                                        })),
                                    t,
                                )
                                .child(format!(
                                    "{} · {} {}",
                                    format_activity_date(&row.start_at, self.locale),
                                    row.participants,
                                    tr(
                                        self.locale,
                                        "calendar-attendance.participants",
                                        "participantes"
                                    )
                                ))
                            }))
                            .into_any_element(),
                        ActivityMode::Attendance => div()
                            .min_h(px(80.))
                            .max_h(px(300.))
                            .id("calendar-activity-list")
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .children(self.attendance.iter().map(|row| {
                                div()
                                    .w_full()
                                    .flex()
                                    .justify_between()
                                    .p(px(9.))
                                    .rounded_sm()
                                    .bg(rgb(t.surface2))
                                    .child(if row.display_name.is_empty() && row.email.is_empty() {
                                        tr(self.locale, "chat-members.participant", "Participante")
                                            .to_string()
                                    } else if row.display_name.is_empty() {
                                        row.email.clone()
                                    } else {
                                        row.display_name.clone()
                                    })
                                    .child(format!("{} min", row.seconds.saturating_add(30) / 60))
                            }))
                            .into_any_element(),
                    })
                    .child(if self.truncated {
                        div().text_size(px(11.)).text_color(rgb(t.muted)).child(tr(
                            self.locale,
                            "calendar-dialog.truncated",
                            "A lista foi limitada aos primeiros resultados.",
                        ))
                    } else {
                        div()
                    })
                    .child(
                        div().w_full().flex().justify_end().pt(px(4.)).child(
                            keyboard_button(
                                div()
                                    .px(px(12.))
                                    .py(px(7.))
                                    .rounded_sm()
                                    .bg(rgb(t.surface2))
                                    .cursor_pointer()
                                    .id("calendar-activity-close")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.visible = false;
                                        this.dispatch(ActivityDialogAction::Close);
                                        cx.notify();
                                    })),
                                t,
                            )
                            .child(tr(
                                self.locale,
                                "common.close",
                                "Fechar",
                            )),
                        ),
                    ),
            )
    }
}

fn format_activity_date(value: &str, locale: Locale) -> String {
    let local = DateTime::parse_from_rfc3339(value)
        .map(|date| date.with_timezone(&Local).naive_local())
        .ok()
        .or_else(|| NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S").ok());
    let Some(date) = local else {
        return value.to_owned();
    };
    let weekday_index = date.weekday().num_days_from_monday() as usize;
    let (weekdays, months): ([&str; 7], [&str; 12]) = match locale {
        Locale::Es => (
            ["lun", "mar", "mié", "jue", "vie", "sáb", "dom"],
            [
                "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic",
            ],
        ),
        Locale::Fr => (
            ["lun.", "mar.", "mer.", "jeu.", "ven.", "sam.", "dim."],
            [
                "janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.",
                "nov.", "déc.",
            ],
        ),
        Locale::EnUs => (
            ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"],
            [
                "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
            ],
        ),
        _ => (
            ["seg.", "ter.", "qua.", "qui.", "sex.", "sáb.", "dom."],
            [
                "jan.", "fev.", "mar.", "abr.", "mai.", "jun.", "jul.", "ago.", "set.", "out.",
                "nov.", "dez.",
            ],
        ),
    };
    format!(
        "{}, {} {} · {:02}:{:02}",
        weekdays[weekday_index],
        date.day(),
        months[(date.month() - 1) as usize],
        date.hour(),
        date.minute()
    )
}

fn keyboard_button<E: gpui::InteractiveElement>(element: E, theme: Theme) -> E {
    element
        .tab_index(0)
        .focus_visible(|style| style.border_2().border_color(rgb(theme.brand_bright)))
}
