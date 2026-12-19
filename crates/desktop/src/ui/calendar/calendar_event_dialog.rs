use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, calendar_month, calendar_weekday, tr, tr_args},
    teams::TeamTextField,
    theme::Theme,
};
use chrono::{Datelike, NaiveDate};
use gpui::{
    Animation, AnimationExt, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    MouseButton, ObjectFit, Render, Window, div, img, prelude::*, px, rgb,
};
use std::{collections::HashMap, rc::Rc, time::Duration};

const EVENT_DESCRIPTION_MAX_CHARS: usize = 180;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AttendeeResponse {
    Accepted,
    Declined,
    Tentative,
    NoReply,
}

#[derive(Clone, PartialEq, Eq)]
pub enum CalendarEventResponse {
    Close,
    Join,
    CancelMeeting {
        comment: String,
    },
    OpenChat,
    Edit,
    Delete,
    ReplyAccepted,
    ReplyDeclined,
    ReplyTentative,
    SubmitResponse {
        response: AttendeeResponse,
        comment: String,
        send_email: bool,
        event_id: String,
    },
    Maybe,
    OpenTranscript,
    OpenAttendance,
    ToggleParticipants,
    ToggleExpanded,
}

#[derive(Clone)]
pub struct CalendarEventDetails {
    pub event_id: String,
    pub series_master_id: String,
    pub title: String,
    pub date: String,
    pub time: String,
    pub location: String,
    pub description: String,
    pub organizer: String,
    pub is_organizer: bool,
    pub all_day: bool,
    pub cancelled: bool,
    pub repeat_rule: String,
    pub join_url: String,
    pub is_online_meeting: bool,
    pub chat_target: String,
    pub response: AttendeeResponse,
    pub response_status: String,
    pub accent_color: Option<u32>,
    pub attendees: Vec<(String, AttendeeResponse)>,
    pub attendee_photos: HashMap<String, std::sync::Arc<str>>,
    pub attendees_loading: bool,
    pub attendees_hidden: bool,
    pub attendees_truncated: bool,
    pub attendee_issue: String,
}

impl Default for CalendarEventDetails {
    fn default() -> Self {
        Self {
            event_id: String::new(),
            series_master_id: String::new(),
            title: String::new(),
            date: String::new(),
            time: String::new(),
            location: String::new(),
            description: String::new(),
            organizer: String::new(),
            is_organizer: false,
            all_day: false,
            cancelled: false,
            repeat_rule: "none".into(),
            join_url: String::new(),
            is_online_meeting: false,
            chat_target: String::new(),
            response: AttendeeResponse::NoReply,
            response_status: "none".into(),
            accent_color: None,
            attendees: Vec::new(),
            attendee_photos: HashMap::new(),
            attendees_loading: false,
            attendees_hidden: false,
            attendees_truncated: false,
            attendee_issue: String::new(),
        }
    }
}

pub struct CalendarEventDialog {
    pub theme: Theme,
    pub locale: Locale,
    pub event: CalendarEventDetails,
    pub visible: bool,
    pub participants_open: bool,
    pub expanded: bool,
    pub more_open: bool,
    pub join_menu_open: bool,
    pub cancel_submenu_open: bool,
    pub cancel_message_open: bool,
    join_menu_focus_index: usize,
    actions_focus_index: usize,
    cancel_focus_index: usize,
    more_closing: bool,
    more_close_generation: u64,
    closing: bool,
    close_generation: u64,
    needs_focus: bool,
    pub comment: String,
    pub send_email: bool,
    pub reply_scope_series: bool,
    pub anchor: Option<(gpui::Pixels, gpui::Pixels, bool)>,
    pub prefer_left: bool,
    pub last_action: Option<CalendarEventResponse>,
    action_handler: Option<Rc<dyn Fn(CalendarEventResponse)>>,
    focus_handle: FocusHandle,
    more_trigger_focus: FocusHandle,
    previous_focus: Option<FocusHandle>,
    was_visible: bool,
    comment_input: Option<Entity<TeamTextField>>,
}

impl CalendarEventDialog {
    pub fn new(theme: Theme, locale: Locale, cx: &mut Context<Self>) -> Self {
        Self {
            theme,
            locale,
            event: CalendarEventDetails::default(),
            visible: false,
            participants_open: false,
            expanded: false,
            more_open: false,
            join_menu_open: false,
            cancel_submenu_open: false,
            cancel_message_open: false,
            join_menu_focus_index: 0,
            actions_focus_index: 0,
            cancel_focus_index: 0,
            more_closing: false,
            more_close_generation: 0,
            closing: false,
            close_generation: 0,
            needs_focus: false,
            comment: String::new(),
            send_email: true,
            reply_scope_series: false,
            anchor: None,
            prefer_left: false,
            last_action: None,
            action_handler: None,
            focus_handle: cx.focus_handle(),
            more_trigger_focus: cx.focus_handle(),
            previous_focus: None,
            was_visible: false,
            comment_input: None,
        }
    }

    pub fn with_action_handler(
        theme: Theme,
        locale: Locale,
        cx: &mut Context<Self>,
        handler: impl Fn(CalendarEventResponse) + 'static,
    ) -> Self {
        let mut view = Self::new(theme, locale, cx);
        view.action_handler = Some(Rc::new(handler));
        view
    }

    pub fn set_action_handler(&mut self, handler: impl Fn(CalendarEventResponse) + 'static) {
        self.action_handler = Some(Rc::new(handler));
    }

    pub fn open(&mut self, event: CalendarEventDetails) {
        self.event = event;
        self.visible = true;
        self.needs_focus = true;
        self.participants_open = false;
        self.expanded = false;
        self.more_open = false;
        self.join_menu_open = false;
        self.cancel_submenu_open = false;
        self.cancel_message_open = false;
        self.join_menu_focus_index = 0;
        self.actions_focus_index = 0;
        self.cancel_focus_index = 0;
        self.more_closing = false;
        self.more_close_generation = self.more_close_generation.wrapping_add(1);
        self.closing = false;
        self.close_generation = self.close_generation.wrapping_add(1);
        self.comment.clear();
        self.send_email = true;
        self.reply_scope_series = false;
        self.anchor = None;
        self.prefer_left = false;
        self.last_action = None;
    }

    pub fn set_anchor(&mut self, anchor_x: gpui::Pixels, anchor_y: gpui::Pixels, sidebar: bool) {
        self.anchor = Some((anchor_x, anchor_y, sidebar));
    }

    pub fn set_prefer_left(&mut self, prefer_left: bool) {
        self.prefer_left = prefer_left;
    }

    pub fn dismiss_immediately(&mut self, cx: &mut Context<Self>) {
        if !self.visible {
            return;
        }
        self.close_generation = self.close_generation.wrapping_add(1);
        self.visible = false;
        self.closing = false;
        self.needs_focus = false;
        self.more_close_generation = self.more_close_generation.wrapping_add(1);
        self.more_open = false;
        self.join_menu_open = false;
        self.cancel_submenu_open = false;
        self.cancel_message_open = false;
        self.more_closing = false;
        cx.notify();
    }

    pub fn open_for_calendar_event(&mut self, event: &super::CalendarEvent) {
        let location = if !event.location.is_empty() {
            event.location.clone()
        } else if !event.cancelled && !event.join_url.is_empty() {
            tr(
                self.locale,
                "calendar.eventPopover.teamsMeeting",
                "Reuniões do Microsoft Teams",
            )
            .to_string()
        } else {
            tr(
                self.locale,
                "calendar.eventPopover.noLocation",
                "Local não informado",
            )
            .to_string()
        };
        self.open(CalendarEventDetails {
            event_id: event.event_id.clone(),
            series_master_id: event.series_master_id.clone(),
            title: event.title.clone(),
            date: event.event_date.format("%Y-%m-%d").to_string(),
            time: if event.all_day {
                tr(self.locale, "calendar.eventPopover.allDay", "Dia todo").to_string()
            } else {
                format!("{} – {}", event.start_time, event.end_time)
            },
            location,
            description: event.description.clone(),
            organizer: if event.organizer_name.is_empty() {
                tr(
                    self.locale,
                    "calendar.eventPopover.organizer",
                    "Organizador",
                )
                .to_string()
            } else {
                event.organizer_name.clone()
            },
            is_organizer: event.is_organizer,
            all_day: event.all_day,
            cancelled: event.cancelled,
            repeat_rule: event.repeat_rule.clone(),
            // Qt keeps the raw joinUrl; only Join uses effectiveJoinUrl
            // (empty when cancelled). Transcript/attendance stay gated on the
            // raw URL (CalendarEventDialog.qml:20, 397).
            join_url: event.join_url.clone(),
            is_online_meeting: event.is_online_meeting
                || !event.join_url.trim().is_empty()
                || event.location.to_lowercase().contains("teams")
                || event.location.to_lowercase().contains("online"),
            chat_target: event.chat_target.clone(),
            response: event.response,
            response_status: event.response_status.clone(),
            accent_color: Some(event.color),
            attendees: if event.attendee_responses.is_empty() {
                event
                    .attendees
                    .iter()
                    .cloned()
                    .map(|name| (name, AttendeeResponse::NoReply))
                    .collect()
            } else {
                event.attendee_responses.clone()
            },
            attendees_loading: event.attendees_loading,
            attendees_hidden: event.attendees_hidden,
            attendees_truncated: event.attendees_truncated,
            attendee_issue: event.attendee_issue.clone(),
            ..CalendarEventDetails::default()
        });
    }

    fn action(&mut self, action: CalendarEventResponse, cx: &mut Context<Self>) {
        self.last_action = Some(action.clone());
        match &action {
            CalendarEventResponse::ToggleParticipants => {
                self.participants_open = !self.participants_open;
                cx.notify();
                return;
            }
            CalendarEventResponse::ToggleExpanded => {
                self.expanded = !self.expanded;
                self.participants_open = self.expanded;
                cx.notify();
                return;
            }
            _ => {}
        }
        if matches!(
            action,
            CalendarEventResponse::OpenTranscript | CalendarEventResponse::OpenAttendance
        ) {
            self.begin_close_more(cx);
        }
        if let Some(handler) = &self.action_handler {
            handler(action.clone());
        }
        if matches!(
            action,
            CalendarEventResponse::Close
                | CalendarEventResponse::Join
                | CalendarEventResponse::CancelMeeting { .. }
                | CalendarEventResponse::OpenChat
                | CalendarEventResponse::Edit
                | CalendarEventResponse::Delete
                | CalendarEventResponse::SubmitResponse { .. }
        ) {
            self.begin_close(cx);
        }
        cx.notify();
    }

    fn begin_close(&mut self, cx: &mut Context<Self>) {
        if self.closing || !self.visible {
            return;
        }
        self.closing = true;
        self.close_generation = self.close_generation.wrapping_add(1);
        let generation = self.close_generation;
        cx.spawn(
            async move |dialog: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let _ = dialog.update(cx, |this, cx| {
                    if this.close_generation == generation {
                        this.visible = false;
                        this.closing = false;
                        cx.notify();
                    }
                });
            },
        )
        .detach();
    }

    fn begin_close_more(&mut self, cx: &mut Context<Self>) {
        if !self.more_open || self.more_closing {
            return;
        }
        self.more_closing = true;
        self.more_close_generation = self.more_close_generation.wrapping_add(1);
        let generation = self.more_close_generation;
        cx.spawn(
            async move |dialog: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                cx.background_executor()
                    .timer(Duration::from_millis(90))
                    .await;
                let _ = dialog.update(cx, |this, cx| {
                    if this.more_close_generation == generation {
                        this.more_open = false;
                        this.more_closing = false;
                        cx.notify();
                    }
                });
            },
        )
        .detach();
        cx.notify();
    }

    fn toggle_more(&mut self, cx: &mut Context<Self>) {
        if self.more_open {
            self.begin_close_more(cx);
        } else {
            self.more_close_generation = self.more_close_generation.wrapping_add(1);
            self.more_open = true;
            self.more_closing = false;
            cx.notify();
        }
    }

    fn can_respond(&self) -> bool {
        !self.event.is_organizer
            && !self.event.cancelled
            && matches!(
                self.event.response_status.as_str(),
                "accepted" | "tentativelyAccepted" | "declined" | "notResponded"
            )
    }

    fn more_menu_row(
        &self,
        label: impl IntoElement,
        action: CalendarEventResponse,
        danger: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let t = self.theme;
        keyboard_button(
            div()
                .w_full()
                .h(px(36.))
                .flex()
                .items_center()
                .px(px(8.))
                .rounded(px(4.))
                .text_size(px(12.))
                .text_color(rgb(if danger { t.danger } else { t.text }))
                .hover(|style| style.bg(rgb(t.surface2)))
                .id(format!(
                    "calendar-event-more-{}",
                    more_menu_action_key(&action)
                ))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.begin_close_more(cx);
                    if matches!(
                        &action,
                        CalendarEventResponse::OpenTranscript
                            | CalendarEventResponse::OpenAttendance
                    ) {
                        window.focus(&this.more_trigger_focus, cx);
                    }
                    this.action(action.clone(), cx);
                })),
            t,
        )
        .child(label)
    }

    fn attendees_summary(&self) -> String {
        if self.event.attendees_loading {
            return tr(
                self.locale,
                "calendar.eventPopover.loading",
                "Carregando participantes…",
            )
            .to_string();
        }
        if !self.event.attendee_issue.is_empty() {
            return self.event.attendee_issue.clone();
        }
        if self.event.attendees_hidden {
            return "A lista de participantes foi ocultada pelo organizador.".into();
        }
        if self.event.attendees.is_empty() {
            return String::new();
        }
        let accepted = self
            .event
            .attendees
            .iter()
            .filter(|(_, response)| *response == AttendeeResponse::Accepted)
            .count();
        let declined = self
            .event
            .attendees
            .iter()
            .filter(|(_, response)| *response == AttendeeResponse::Declined)
            .count();
        let no_reply = self
            .event
            .attendees
            .iter()
            .filter(|(_, response)| *response == AttendeeResponse::NoReply)
            .count();
        let mut summary = format!(
            "{} {}",
            accepted,
            tr(self.locale, "calendar.eventPopover.accepted", "aceitaram")
        );
        if declined > 0 {
            summary.push_str(&format!(
                ", {} {}",
                declined,
                tr(self.locale, "calendar.eventPopover.declined", "recusaram")
            ));
        }
        if no_reply > 0 {
            summary.push_str(&format!(
                ", {} {}",
                tr(self.locale, "calendar.eventPopover.noReply", "sem resposta"),
                no_reply
            ));
        }
        if self.event.attendees_truncated {
            summary.push_str(" · ");
            summary.push_str(&tr(
                self.locale,
                "calendar-dialog.truncatedAttendees",
                "Exibindo os primeiros 500 participantes.",
            ));
        }
        summary
    }

    fn reply_target(&self) -> String {
        if self.reply_scope_series && !self.event.series_master_id.is_empty() {
            self.event.series_master_id.clone()
        } else {
            self.event.event_id.clone()
        }
    }
}

fn attendee_initials(name: &str) -> String {
    let words = name.split_whitespace().collect::<Vec<_>>();
    match words.as_slice() {
        [] => "?".into(),
        [word] => word.chars().take(2).collect::<String>().to_uppercase(),
        [first, .., last] => first
            .chars()
            .take(1)
            .chain(last.chars().take(1))
            .collect::<String>()
            .to_uppercase(),
    }
}

fn truncate_with_ellipsis(text: &str, max_chars: usize) -> String {
    let mut characters = text.chars();
    let mut truncated = characters.by_ref().take(max_chars).collect::<String>();
    if characters.next().is_some() {
        truncated.pop();
        truncated = truncated.trim_end().to_owned();
        truncated.push('…');
    }
    truncated
}

fn localized_event_date(value: &str, locale: Locale) -> String {
    let Ok(date) = NaiveDate::parse_from_str(value, "%Y-%m-%d") else {
        return value.to_owned();
    };
    let weekday = calendar_weekday(locale, date.weekday().num_days_from_sunday() as usize, true);
    let month = calendar_month(locale, date.month(), true);
    let day = date.day().to_string();
    let year = format!("{:02}", date.year().rem_euclid(100));
    tr_args(
        locale,
        "calendar.date.withYear",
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

impl Focusable for CalendarEventDialog {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl CalendarEventDialog {
    fn render_compact_popover(
        &mut self,
        event: CalendarEventDetails,
        width: gpui::Pixels,
        left: gpui::Pixels,
        top: gpui::Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let theme = self.theme;
        let locale = self.locale;
        let accent = event
            .accent_color
            .unwrap_or_else(|| theme.color_rgb("calendarPopoverAccent"));
        let date = localized_event_date(&event.date, locale);
        let date_line = if event.time.is_empty() {
            date
        } else {
            format!("{date} {}", event.time)
        };
        let attendee_line = if event.is_organizer {
            match event.attendees.first() {
                Some((name, response)) => {
                    let status = match response {
                        AttendeeResponse::Accepted => {
                            tr(locale, "calendar.eventPopover.responseAccepted", "aceitou")
                        }
                        AttendeeResponse::Declined => {
                            tr(locale, "calendar.eventPopover.responseDeclined", "recusou")
                        }
                        AttendeeResponse::Tentative => {
                            tr(locale, "calendar.eventPopover.responseMaybe", "talvez")
                        }
                        AttendeeResponse::NoReply => tr(
                            locale,
                            "calendar.eventPopover.responseNoReply",
                            "não respondeu",
                        ),
                    };
                    tr_args(
                        locale,
                        "calendar.eventPopover.organizedBy",
                        "Você é o organizador, {name} {status}",
                        [("name", name.as_str()), ("status", status.as_ref())],
                    )
                    .to_string()
                }
                None => tr(
                    locale,
                    "calendar.eventPopover.organized",
                    "Você organizou esta reunião.",
                )
                .to_string(),
            }
        } else if event.organizer.is_empty() {
            tr(locale, "calendar.eventPopover.organizer", "Organizador").to_string()
        } else {
            format!(
                "{} · {}",
                event.organizer,
                tr(locale, "calendar.eventPopover.organizer", "Organizador")
            )
        };
        let avatar_name = event
            .attendees
            .first()
            .map(|(name, _)| name.as_str())
            .filter(|name| !name.trim().is_empty())
            .unwrap_or(&event.organizer);
        let initials = avatar_name
            .split_whitespace()
            .take(2)
            .filter_map(|word| word.chars().next())
            .collect::<String>()
            .to_uppercase();
        let menu_width = px(136.);
        let submenu_width = px(216.);
        let submenu_on_left = left + px(564.) > window.bounds().size.width - px(8.);
        let join_url = event.join_url.clone();
        let menu_join_url = join_url.clone();
        let has_join = !event.cancelled && !join_url.trim().is_empty();
        let has_chat = !event.chat_target.trim().is_empty();

        let join_dropdown = div()
            .absolute()
            .left(px(0.))
            .top(px(36.))
            .w(px(250.))
            .p(px(4.))
            .flex()
            .flex_col()
            .rounded(px(4.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(theme.color("chatMenuBackground"))
            .shadow(crate::ui::shared::floating_surface_shadow())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("calendar-event-join-menu-join")
                    .w_full()
                    .h(px(34.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(3.))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .tab_index(0)
                    .text_size(px(13.))
                    .when(self.join_menu_focus_index == 0, |row| {
                        row.bg(theme.color("surface3"))
                    })
                    .hover(|style| style.bg(theme.color("surface3")))
                    .cursor_pointer()
                    .on_click(
                        cx.listener(|this, _, _, cx| this.action(CalendarEventResponse::Join, cx)),
                    )
                    .child(fluent_icon("VideoRegular", "muted", 16.))
                    .child(tr(
                        locale,
                        "calendar.eventPopover.joinTeams",
                        "Participar da reunião do Teams",
                    )),
            )
            .child(
                div()
                    .id("calendar-event-join-menu-copy")
                    .w_full()
                    .h(px(34.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(3.))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .tab_index(0)
                    .text_size(px(13.))
                    .when(self.join_menu_focus_index == 1, |row| {
                        row.bg(theme.color("surface3"))
                    })
                    .hover(|style| style.bg(theme.color("surface3")))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                            menu_join_url.clone(),
                        ));
                        this.join_menu_open = false;
                        cx.notify();
                    }))
                    .child(fluent_icon("LinkRegular", "muted", 16.))
                    .child(tr(
                        locale,
                        "calendar.eventPopover.copyMeetingLink",
                        "Copiar o link da reunião",
                    )),
            );

        let action_menu = div()
            .absolute()
            .right(px(0.))
            .top(px(36.))
            .w(menu_width)
            .p(px(4.))
            .flex()
            .flex_col()
            .rounded(px(4.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(theme.color("chatMenuBackground"))
            .shadow(crate::ui::shared::floating_surface_shadow())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("calendar-event-actions-edit")
                    .w_full()
                    .h(px(34.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(3.))
                    .border_1()
                    .border_color(rgb(if self.actions_focus_index == 0 {
                        theme.color_rgb("focusOutline")
                    } else {
                        theme.line
                    }))
                    .tab_index(0)
                    .text_size(px(13.))
                    .hover(|style| style.bg(theme.color("surface3")))
                    .cursor_pointer()
                    .on_click(
                        cx.listener(|this, _, _, cx| this.action(CalendarEventResponse::Edit, cx)),
                    )
                    .child(fluent_icon("EditRegular", "muted", 16.))
                    .child(tr(locale, "calendar.eventPopover.edit", "Editar")),
            )
            .child(
                div()
                    .id("calendar-event-actions-cancel")
                    .w_full()
                    .h(px(34.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(3.))
                    .text_size(px(13.))
                    .border_1()
                    .border_color(rgb(if self.actions_focus_index == 1 {
                        theme.color_rgb("focusOutline")
                    } else {
                        theme.line
                    }))
                    .tab_index(0)
                    .when(self.cancel_submenu_open, |row| {
                        row.bg(theme.color("surface3"))
                    })
                    .hover(|style| style.bg(theme.color("surface3")))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.event.is_online_meeting {
                            this.cancel_submenu_open = !this.cancel_submenu_open;
                            cx.notify();
                        } else {
                            this.action(CalendarEventResponse::Delete, cx);
                        }
                    }))
                    .child(if event.is_online_meeting {
                        fluent_icon("CalendarCancelRegular", "muted", 16.)
                    } else {
                        fluent_icon("DeleteRegular", "muted", 16.)
                    })
                    .child(if event.is_online_meeting {
                        tr(locale, "calendar.eventPopover.cancel", "Cancelar")
                    } else {
                        tr(locale, "calendar.eventPopover.delete", "Excluir")
                    })
                    .child(div().flex_grow(1.))
                    .child(if event.is_online_meeting {
                        fluent_icon("ChevronRightRegular", "muted", 14.).into_any_element()
                    } else {
                        div().into_any_element()
                    }),
            )
            .when(
                self.cancel_submenu_open && event.is_online_meeting,
                |menu| {
                    let cancel_row = |id: &'static str, text: &'static str, index: usize| {
                        div()
                            .id(id)
                            .w_full()
                            .h(px(34.))
                            .px(px(8.))
                            .flex()
                            .items_center()
                            .rounded(px(3.))
                            .text_size(px(13.))
                            .border_1()
                            .border_color(rgb(if self.cancel_focus_index == index {
                                theme.color_rgb("focusOutline")
                            } else {
                                theme.line
                            }))
                            .tab_index(0)
                            .hover(|style| style.bg(theme.color("surface3")))
                            .cursor_pointer()
                            .child(tr(locale, text, text))
                    };
                    let submenu = div()
                        .absolute()
                        .top(px(36.))
                        .when(submenu_on_left, |panel| panel.right(px(140.)))
                        .when(!submenu_on_left, |panel| panel.left(px(140.)))
                        .w(submenu_width)
                        .p(px(4.))
                        .flex()
                        .flex_col()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(rgb(theme.line))
                        .bg(theme.color("chatMenuBackground"))
                        .shadow(crate::ui::shared::floating_surface_shadow())
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            cancel_row(
                                "calendar-event-actions-cancel-now",
                                "calendar.eventPopover.cancelNow",
                                0,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.action(
                                    CalendarEventResponse::CancelMeeting {
                                        comment: String::new(),
                                    },
                                    cx,
                                )
                            })),
                        )
                        .child(
                            cancel_row(
                                "calendar-event-actions-cancel-message",
                                "calendar.eventPopover.cancelWithMessage",
                                1,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.comment.clear();
                                this.more_open = false;
                                this.cancel_submenu_open = false;
                                this.cancel_message_open = true;
                                cx.notify();
                            })),
                        );
                    menu.child(submenu)
                },
            );

        let outside = div()
            .absolute()
            .inset_0()
            .track_focus(&self.focus_handle)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.action(CalendarEventResponse::Close, cx)),
            )
            .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
                match event.keystroke.key.as_str().to_ascii_lowercase().as_str() {
                    "escape" if this.cancel_message_open => {
                        this.cancel_message_open = false;
                        cx.notify();
                        cx.stop_propagation();
                    }
                    "escape" if this.cancel_submenu_open => {
                        this.cancel_submenu_open = false;
                        cx.notify();
                        cx.stop_propagation();
                    }
                    "escape" if this.more_open => {
                        this.more_open = false;
                        cx.notify();
                        cx.stop_propagation();
                    }
                    "escape" if this.join_menu_open => {
                        this.join_menu_open = false;
                        cx.notify();
                        cx.stop_propagation();
                    }
                    "escape" => {
                        this.action(CalendarEventResponse::Close, cx);
                        cx.stop_propagation();
                    }
                    "arrowdown" if this.join_menu_open => {
                        this.join_menu_focus_index = (this.join_menu_focus_index + 1) % 2;
                        cx.notify();
                    }
                    "arrowup" if this.join_menu_open => {
                        this.join_menu_focus_index = (this.join_menu_focus_index + 1) % 2;
                        cx.notify();
                    }
                    "enter" if this.join_menu_open && this.join_menu_focus_index == 0 => {
                        this.action(CalendarEventResponse::Join, cx);
                    }
                    "enter" if this.join_menu_open => {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(join_url.clone()));
                        this.join_menu_open = false;
                        cx.notify();
                    }
                    "arrowdown" if this.cancel_submenu_open => {
                        this.cancel_focus_index = (this.cancel_focus_index + 1) % 2;
                        cx.notify();
                    }
                    "arrowup" if this.cancel_submenu_open => {
                        this.cancel_focus_index = (this.cancel_focus_index + 1) % 2;
                        cx.notify();
                    }
                    "enter" if this.cancel_submenu_open && this.cancel_focus_index == 0 => {
                        this.action(
                            CalendarEventResponse::CancelMeeting {
                                comment: String::new(),
                            },
                            cx,
                        );
                    }
                    "enter" if this.cancel_submenu_open => {
                        this.comment.clear();
                        this.more_open = false;
                        this.cancel_submenu_open = false;
                        this.cancel_message_open = true;
                        cx.notify();
                    }
                    "arrowdown" if this.more_open => {
                        this.actions_focus_index = (this.actions_focus_index + 1) % 2;
                        cx.notify();
                    }
                    "arrowup" if this.more_open => {
                        this.actions_focus_index = (this.actions_focus_index + 1) % 2;
                        cx.notify();
                    }
                    "arrowright"
                        if this.more_open
                            && this.actions_focus_index == 1
                            && this.event.is_online_meeting =>
                    {
                        this.cancel_submenu_open = true;
                        this.cancel_focus_index = 0;
                        cx.notify();
                    }
                    "arrowleft" if this.cancel_submenu_open => {
                        this.cancel_submenu_open = false;
                        cx.notify();
                    }
                    "enter" if this.more_open && this.actions_focus_index == 0 => {
                        this.action(CalendarEventResponse::Edit, cx);
                    }
                    "enter"
                        if this.more_open
                            && this.actions_focus_index == 1
                            && !this.event.is_online_meeting =>
                    {
                        this.action(CalendarEventResponse::Delete, cx);
                    }
                    "enter" if this.more_open => {
                        this.cancel_submenu_open = true;
                        this.cancel_focus_index = 0;
                        cx.notify();
                    }
                    _ => {}
                }
            }));
        let more_trigger = div()
            .id("calendar-event-more-trigger")
            .size(px(32.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(theme.color("surface1"))
            .hover(|style| style.bg(theme.color("surface3")))
            .cursor_pointer()
            .tab_index(0)
            .on_click(cx.listener(|this, _, _, cx| {
                this.join_menu_open = false;
                this.more_open = !this.more_open;
                this.cancel_submenu_open = false;
                this.actions_focus_index = 0;
                cx.notify();
            }))
            .child(fluent_icon("MoreHorizontalRegular", "muted", 15.));
        let more_button = div()
            .relative()
            .when(event.is_organizer && !event.cancelled, |button| {
                button
                    .child(more_trigger)
                    .when(self.more_open, |button| button.child(action_menu))
            });
        let panel = div()
            .id("calendar-event-dialog-panel-clip")
            .absolute()
            .left(left)
            .top(top)
            .w(width)
            .flex()
            .flex_col()
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(theme.color("calendarDayPopoverBackground"))
            .shadow(crate::ui::shared::floating_surface_shadow())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .w_full()
                    .h(px(4.))
                    .rounded_tl(px(6.))
                    .rounded_tr(px(6.))
                    .bg(rgb(accent)),
            )
            .child(
                div()
                    .px(px(12.))
                    .pt(px(7.))
                    .pb(px(2.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(fluent_icon("CalendarEditRegular", "brand", 17.))
                    .child(
                        div()
                            .flex_grow(1.)
                            .min_w(px(0.))
                            .text_size(px(18.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.text))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(super::calendar_page::localize_calendar_event_title(
                                &event.title,
                                locale,
                            )),
                    )
                    .child(
                        div()
                            .id("calendar-event-dialog-expand")
                            .size(px(26.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(3.))
                            .hover(|style| style.bg(theme.color("surface3")))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.event.join_url.trim().is_empty()
                                    && this.event.is_organizer
                                    && !this.event.cancelled
                                {
                                    this.action(CalendarEventResponse::Edit, cx);
                                } else {
                                    this.action(CalendarEventResponse::ToggleExpanded, cx);
                                }
                            }))
                            .child(fluent_icon("MaximizeRegular", "muted", 15.)),
                    ),
            )
            .child(
                div()
                    .px(px(12.))
                    .py(px(3.))
                    .text_size(px(13.))
                    .text_color(rgb(theme.muted))
                    .child(date_line),
            )
            .child(
                div()
                    .px(px(12.))
                    .py(px(2.))
                    .text_size(px(13.))
                    .text_color(rgb(theme.muted))
                    .child(event.location.clone()),
            )
            .child(
                div()
                    .px(px(12.))
                    .pt(px(2.))
                    .pb(px(8.))
                    .flex()
                    .items_start()
                    .gap(px(7.))
                    .child(
                        div()
                            .size(px(20.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(theme.color("surface3"))
                            .text_size(px(8.))
                            .child(initials),
                    )
                    .child(
                        div()
                            .flex_grow(1.)
                            .text_size(px(13.))
                            .line_height(px(17.))
                            .text_color(rgb(theme.muted))
                            .child(attendee_line),
                    ),
            )
            .child(
                div()
                    .px(px(12.))
                    .pb(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().relative().flex().when(has_join, |row| {
                        let main = div()
                            .id("calendar-event-join")
                            .h(px(32.))
                            .px(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .rounded_l(px(4.))
                            .border_1()
                            .border_color(rgb(theme.line))
                            .bg(theme.color("surface1"))
                            .hover(|style| style.bg(theme.color("surface3")))
                            .cursor_pointer()
                            .tab_index(0)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.action(CalendarEventResponse::Join, cx)
                            }))
                            .child(fluent_icon("VideoRegular", "muted", 15.))
                            .child(tr(locale, "calendar.eventPopover.join", "Ingressar"));
                        let split = div()
                            .id("calendar-event-join-menu-trigger")
                            .h(px(32.))
                            .px(px(6.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_r(px(4.))
                            .border_1()
                            .border_l_0()
                            .border_color(rgb(theme.line))
                            .bg(theme.color("surface1"))
                            .hover(|style| style.bg(theme.color("surface3")))
                            .cursor_pointer()
                            .tab_index(0)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.more_open = false;
                                this.join_menu_open = !this.join_menu_open;
                                cx.notify();
                            }))
                            .child(fluent_icon("ChevronDownRegular", "muted", 13.));
                        row.child(main)
                            .child(split)
                            .when(self.join_menu_open, |row| row.child(join_dropdown))
                    }))
                    .when(has_chat, |row| {
                        row.child(
                            div()
                                .id("calendar-event-chat")
                                .h(px(32.))
                                .px(px(9.))
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .rounded(px(4.))
                                .border_1()
                                .border_color(rgb(theme.line))
                                .bg(theme.color("surface1"))
                                .hover(|style| style.bg(theme.color("surface3")))
                                .cursor_pointer()
                                .tab_index(0)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.action(CalendarEventResponse::OpenChat, cx)
                                }))
                                .child(fluent_icon("ChatEmptyRegular", "muted", 15.))
                                .child(tr(locale, "calendar.eventPopover.chat", "Chat")),
                        )
                    })
                    .child(more_button),
            );
        let panel = panel.when(self.cancel_message_open, |panel| {
            panel.child(
                div()
                    .px(px(12.))
                    .pb(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(tr(
                                locale,
                                "calendar.eventPopover.cancelWithMessage",
                                "Cancelar com uma mensagem",
                            )),
                    )
                    .child(
                        self.comment_input
                            .clone()
                            .expect("comment input initialized"),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(
                                div()
                                    .id("calendar-event-cancel-message-dismiss")
                                    .h(px(30.))
                                    .px(px(9.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(3.))
                                    .text_size(px(12.))
                                    .hover(|style| style.bg(theme.color("surface3")))
                                    .cursor_pointer()
                                    .tab_index(0)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.cancel_message_open = false;
                                        cx.notify();
                                    }))
                                    .child(tr(locale, "common.cancel", "Cancelar")),
                            )
                            .child(
                                div()
                                    .id("calendar-event-cancel-message-submit")
                                    .h(px(30.))
                                    .px(px(9.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(3.))
                                    .border_1()
                                    .border_color(rgb(theme.line))
                                    .text_size(px(12.))
                                    .hover(|style| style.bg(theme.color("surface3")))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.action(
                                            CalendarEventResponse::CancelMeeting {
                                                comment: this.comment.clone(),
                                            },
                                            cx,
                                        );
                                    }))
                                    .child(tr(
                                        locale,
                                        "calendar.eventPopover.cancel",
                                        "Cancelar reunião",
                                    )),
                            ),
                    ),
            )
        });
        outside.child(panel).into_any_element()
    }
}

fn keyboard_button<E: gpui::InteractiveElement + gpui::Styled>(element: E, theme: Theme) -> E {
    element
        .cursor_pointer()
        .tab_index(0)
        .focus_visible(|style| style.border_2().border_color(rgb(theme.brand_bright)))
}

fn more_menu_action_key(action: &CalendarEventResponse) -> &'static str {
    match action {
        CalendarEventResponse::SubmitResponse { response, .. } => match response {
            AttendeeResponse::Tentative => "maybe",
            AttendeeResponse::Accepted => "accepted",
            AttendeeResponse::Declined => "declined",
            AttendeeResponse::NoReply => "no-reply",
        },
        CalendarEventResponse::OpenTranscript => "transcript",
        CalendarEventResponse::OpenAttendance => "attendance",
        CalendarEventResponse::Edit => "edit",
        CalendarEventResponse::Delete => "delete",
        _ => "other",
    }
}

impl Render for CalendarEventDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope(
            "ui.calendar.calendar_event_dialog.CalendarEventDialog",
        );
        let t = self.theme;
        let locale = self.locale;
        let expanded = self.expanded;
        let closing = self.closing;
        let more_closing = self.more_closing;
        let event = self.event.clone();
        let expand_label_key = if expanded {
            "calendar.eventPopover.shrink"
        } else if event.join_url.trim().is_empty() && event.is_organizer && !event.cancelled {
            "calendar.eventPopover.edit"
        } else {
            "calendar.eventPopover.expandShort"
        };
        let expand_label_fallback = if expanded {
            "Reduzir"
        } else if event.join_url.trim().is_empty() && event.is_organizer && !event.cancelled {
            "Editar"
        } else {
            "Expandir"
        };
        if !self.visible {
            if self.was_visible {
                if let Some(previous) = self.previous_focus.take() {
                    if self.focus_handle.contains_focused(window, cx) {
                        window.focus(&previous, cx);
                    }
                }
                self.was_visible = false;
            }
            return div().size_0().into_any_element();
        }
        if self.needs_focus {
            if !self.focus_handle.contains_focused(window, cx) {
                self.previous_focus = window.focused(cx);
            }
            window.focus(&self.focus_handle, cx);
            self.needs_focus = false;
        }
        self.was_visible = true;
        if self.comment_input.is_none() {
            let weak_dialog = cx.entity().downgrade();
            let initial_comment = self.comment.clone();
            self.comment_input = Some(cx.new(|field_cx| {
                TeamTextField::new(
                    field_cx,
                    t,
                    locale,
                    "calendar.eventPopover.addMessage",
                    "Adicionar mensagem",
                    initial_comment,
                    Some(500),
                    36.,
                    rgb(t.color_rgb("surface1")),
                    t.line,
                    true,
                    move |text, app| {
                        if let Some(dialog) = weak_dialog.upgrade() {
                            dialog.update(app, |this, cx| {
                                this.comment = text;
                                cx.notify();
                            });
                        }
                    },
                )
                .with_id("calendar-event-response-comment")
                .with_font_size(12.)
                .with_line_height(18.)
                .with_horizontal_padding(10.)
            }));
        }
        let comment_input = self
            .comment_input
            .clone()
            .expect("calendar event response field initialized");
        let comment = self.comment.clone();
        let placeholder = if self.cancel_message_open {
            tr(
                locale,
                "calendar.eventPopover.cancelMessagePlaceholder",
                "Mensagem para os participantes",
            )
        } else {
            tr(
                locale,
                "calendar.eventPopover.addMessage",
                "Adicionar mensagem",
            )
        }
        .to_string();
        let comment_limit = if self.cancel_message_open { 2000 } else { 500 };
        comment_input.update(cx, |field, field_cx| {
            field.set_theme_locale(t, locale, field_cx);
            field.set_colors(rgb(t.color_rgb("surface1")), t.line, field_cx);
            field.configure(true, Some(comment_limit), Some(placeholder), field_cx);
            if field.text != comment {
                field.set_text(comment, field_cx);
            }
        });
        let width = if self.expanded {
            (window.bounds().size.width - px(24.)).max(px(1.))
        } else {
            (window.bounds().size.width - px(24.)).min(px(388.))
        };
        let max_height = window.bounds().size.height - px(24.);
        let viewport = window.bounds().size;
        let estimated_height = if self.expanded {
            max_height
        } else {
            max_height.min(px(190.))
        };
        let (left, top) = if let Some((anchor_x, anchor_y, sidebar)) = self.anchor {
            let gap = px(if sidebar { 48. } else { 10. });
            let right_x = anchor_x + gap;
            let left_x = anchor_x - width - gap;
            let near_right_edge = anchor_x > viewport.width * 0.68;
            let preferred_left = if (self.prefer_left || near_right_edge) && left_x >= px(12.) {
                left_x
            } else if right_x + width <= viewport.width - px(12.) {
                right_x
            } else {
                left_x
            };
            let left = preferred_left
                .max(px(12.))
                .min((viewport.width - width - px(12.)).max(px(12.)));
            let top = anchor_y
                .max(px(12.))
                .min((viewport.height - estimated_height - px(12.)).max(px(12.)));
            (left, top)
        } else {
            (
                (viewport.width - width) / 2.,
                (viewport.height - estimated_height) / 2.,
            )
        };

        if !self.expanded {
            return self.render_compact_popover(event, width, left, top, window, cx);
        }

        div()
            .absolute()
            .inset_0()
            .bg(t.color("hitTestTransparent"))
            .track_focus(&self.focus_handle)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.action(CalendarEventResponse::Close, cx)),
            )
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key.as_str() == "escape" {
                    if this.more_open {
                        this.begin_close_more(cx);
                        window.focus(&this.more_trigger_focus, cx);
                        cx.notify();
                    } else {
                        this.action(CalendarEventResponse::Close, cx);
                    }
                    cx.stop_propagation();
                    return;
                }
            }))
            .child(
                div()
                    .id("calendar-event-dialog-panel-clip")
                    .absolute()
                    .left(left)
                    .top(top)
                    .w(width)
                    .when(expanded, |panel| panel.h(max_height))
                    .max_h(max_height)
                    .rounded(px(12.))
                    .overflow_hidden()
                    .shadow(crate::ui::shared::floating_surface_shadow())
                    .child(
                        div()
                            .id("calendar-event-dialog-panel")
                            .w_full()
                            .when(expanded, |panel| panel.h_full())
                            .max_h(max_height)
                            .flex()
                            .flex_col()
                            .overflow_y_scroll()
                            .gap_0()
                            .p(px(0.))
                            .rounded(px(12.))
                            .border_1()
                            .border_color(rgb(t.line))
                            .bg(t.color("calendarDayPopoverBackground"))
                            .text_color(rgb(t.color_rgb("appText")))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    if this.more_open {
                                        this.begin_close_more(cx);
                                    }
                                    cx.stop_propagation();
                                }),
                            )
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    if this.more_open {
                                        this.begin_close_more(cx);
                                        cx.notify();
                                    }
                                    cx.stop_propagation();
                                }),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .h(px(4.))
                                    .rounded_tl(px(12.))
                                    .rounded_tr(px(12.))
                                    .bg(rgb(t.brand_bright)),
                            )
                            .child(div().when(expanded, |bar| {
                                bar.w_full()
                                    .h(px(46.))
                                    .px(px(16.))
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .border_b_1()
                                    .border_color(rgb(t.line))
                                    .when(self.can_respond(), |bar| {
                                        bar.child(
                                            div()
                                                .id("calendar-event-full-accept")
                                                .h(px(32.))
                                                .px(px(10.))
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .rounded(px(3.))
                                                .hover(|style| style.bg(t.color("surface3")))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.action(
                                                        CalendarEventResponse::ReplyAccepted,
                                                        cx,
                                                    )
                                                }))
                                                .child(fluent_icon("CheckmarkRegular", "good", 16.))
                                                .child(tr(
                                                    self.locale,
                                                    "calendar.eventPopover.accept",
                                                    "Aceitar",
                                                )),
                                        )
                                        .child(
                                            div()
                                                .id("calendar-event-full-decline")
                                                .h(px(32.))
                                                .px(px(10.))
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .rounded(px(3.))
                                                .hover(|style| style.bg(t.color("surface3")))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.action(
                                                        CalendarEventResponse::ReplyDeclined,
                                                        cx,
                                                    )
                                                }))
                                                .child(fluent_icon("DismissRegular", "danger", 16.))
                                                .child(tr(
                                                    self.locale,
                                                    "calendar.eventPopover.decline",
                                                    "Recusar",
                                                )),
                                        )
                                    })
                                    .child(div().flex_grow(1.))
                                    .when(
                                        !event.cancelled && !event.join_url.trim().is_empty(),
                                        |bar| {
                                            bar.child(
                                                div()
                                                    .id("calendar-event-full-join")
                                                    .h(px(32.))
                                                    .px(px(10.))
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .rounded(px(3.))
                                                    .border_1()
                                                    .border_color(rgb(t.line))
                                                    .hover(|style| style.bg(t.color("surface3")))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.action(CalendarEventResponse::Join, cx)
                                                    }))
                                                    .child(fluent_icon("VideoRegular", "muted", 15.))
                                                    .child(tr(
                                                        self.locale,
                                                        "calendar.eventPopover.join",
                                                        "Ingressar",
                                                    )),
                                            )
                                        },
                                    )
                                    .when(!event.chat_target.trim().is_empty(), |bar| {
                                        bar.child(
                                            div()
                                                .id("calendar-event-full-chat")
                                                .h(px(32.))
                                                .px(px(10.))
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .rounded(px(3.))
                                                .border_1()
                                                .border_color(rgb(t.line))
                                                .hover(|style| style.bg(t.color("surface3")))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.action(CalendarEventResponse::OpenChat, cx)
                                                }))
                                                .child(fluent_icon("ChatEmptyRegular", "muted", 15.))
                                                .child(tr(
                                                    self.locale,
                                                    "calendar.eventPopover.chat",
                                                    "Chat",
                                                )),
                                        )
                                    })
                            }))
                            .child(
                                div()
                                    .pt(px(16.))
                                    .pb(px(14.))
                                    .pl(px(20.))
                                    .pr(px(16.))
                                    .flex()
                                    .items_start()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .flex_grow(1.)
                                            .line_height(px(24.))
                                            .text_size(if expanded { px(14.) } else { px(19.) })
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .child(
                                                if expanded {
                                                    format!(
                                                        "{} - {} - {}",
                                                        super::calendar_page::localize_calendar_event_title(
                                                            &event.title,
                                                            self.locale,
                                                        ),
                                                        tr(
                                                            self.locale,
                                                            "calendar.eventPopover.instance",
                                                            "Instância do evento",
                                                        ),
                                                        tr(
                                                            self.locale,
                                                            "calendar-screen.calendar",
                                                            "Calendário",
                                                        ),
                                                    )
                                                } else {
                                                    super::calendar_page::localize_calendar_event_title(
                                                        &event.title,
                                                        self.locale,
                                                    )
                                                },
                                            ),
                                    )
                                    .child(
                                        keyboard_button(
                                            div()
                                                .id("calendar-event-dialog-expand")
                                                .size(px(32.))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .rounded_md()
                                                .hover(|style| style.bg(t.color("surface3")))
                                                .tooltip(move |_, cx| {
                                                    let label = tr(
                                                        locale,
                                                        expand_label_key,
                                                        expand_label_fallback,
                                                    );
                                                    cx.new(|_| {
                                                        crate::ui::shared::StyledToolTip::new(
                                                            t, label,
                                                        )
                                                    })
                                                    .into()
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.action(
                                                        CalendarEventResponse::ToggleExpanded,
                                                        cx,
                                                    )
                                                })),
                                            t,
                                        )
                                        .child(fluent_icon("MaximizeRegular", "muted", 17.)),
                                    )
                                    .child(div().when(expanded, |row| {
                                        row.child(
                                            div()
                                                .id("calendar-event-dialog-close-full")
                                                .size(px(28.))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .rounded(px(3.))
                                                .hover(|style| style.bg(t.color("surface3")))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.action(CalendarEventResponse::Close, cx)
                                                }))
                                                .child(fluent_icon("DismissRegular", "muted", 16.)),
                                        )
                                    })),
                            )
                            .child(div().when(
                                !expanded
                                    && ((!event.cancelled && !event.join_url.is_empty())
                                        || !event.chat_target.is_empty()),
                                |row| {
                                    row.mx(px(16.)).mb(px(12.)).flex().gap(px(8.)).children(
                                        [
                                            (!event.cancelled && !event.join_url.is_empty()).then(
                                                || {
                                                    keyboard_button(
                                                        div()
                                                            .h(px(36.))
                                                            .px(px(12.))
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(8.))
                                                            .rounded(px(6.))
                                                            .bg(rgb(t.color_rgb("surface1")))
                                                            .border_1()
                                                            .border_color(rgb(t.line))
                                                            .hover(|style| {
                                                                style.bg(t.color("surface3"))
                                                            })
                                                            .cursor_pointer()
                                                            .id("calendar-event-join")
                                                            .on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    this.action(
                                                                        CalendarEventResponse::Join,
                                                                        cx,
                                                                    )
                                                                },
                                                            )),
                                                        t,
                                                    )
                                                    .child(fluent_icon(
                                                        "VideoRegular",
                                                        "muted",
                                                        15.,
                                                    ))
                                                    .child(tr(
                                                        self.locale,
                                                        "calendar.eventPopover.join",
                                                        "Participar",
                                                    ))
                                                },
                                            ),
                                            (!event.chat_target.is_empty()).then(|| {
                                                keyboard_button(
                                                    div()
                                                        .h(px(36.))
                                                        .px(px(12.))
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(8.))
                                                        .rounded(px(6.))
                                                        .bg(rgb(t.color_rgb("surface1")))
                                                        .border_1()
                                                        .border_color(rgb(t.line))
                                                        .hover(|style| {
                                                            style.bg(t.color("surface3"))
                                                        })
                                                        .cursor_pointer()
                                                        .id("calendar-event-chat")
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.action(
                                                                CalendarEventResponse::OpenChat,
                                                                cx,
                                                            )
                                                        })),
                                                    t,
                                                )
                                                .child(fluent_icon(
                                                    "ChatEmptyRegular",
                                                    "muted",
                                                    15.,
                                                ))
                                                .child(tr(
                                                    self.locale,
                                                    "calendar.eventPopover.chat",
                                                    "Abrir conversa",
                                                ))
                                            }),
                                        ]
                                        .into_iter()
                                        .flatten(),
                                    )
                                },
                            ))
                            .child(self.separator())
                            .child(
                                div()
                                    .mx(px(20.))
                                    .py(px(12.))
                                    .flex()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .w(px(28.))
                                            .h(px(17.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(fluent_icon("ClockRegular", "muted", 17.)),
                                    )
                                    .child(
                                        div()
                                            .flex_grow(1.)
                                            .flex()
                                            .flex_col()
                                            .gap(px(4.))
                                            .text_size(px(13.))
                                            .line_height(px(20.))
                                            .text_color(rgb(t.color_rgb("appText")))
                                            .child(if event.all_day {
                                                format!(
                                                    "{} · {}",
                                                    localized_event_date(&event.date, locale),
                                                    tr(
                                                        self.locale,
                                                        "calendar.eventPopover.allDay",
                                                        "Dia todo"
                                                    )
                                                )
                                            } else {
                                                format!(
                                                    "{} {}",
                                                    localized_event_date(&event.date, locale),
                                                    event.time
                                                )
                                            })
                                            .child(if event.repeat_rule != "none" {
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(5.))
                                                    .text_size(px(12.))
                                                    .line_height(px(16.))
                                                    .text_color(rgb(t.muted))
                                                    .child(fluent_icon(
                                                        "ArrowClockwiseRegular",
                                                        "muted",
                                                        12.,
                                                    ))
                                                    .child(tr(
                                                        self.locale,
                                                        "calendar.eventPopover.series",
                                                        "Série",
                                                    ))
                                            } else {
                                                div()
                                            }),
                                    ),
                            )
                            .child(self.separator())
                            .child(
                                self.detail_row(
                                    "LocationRegular",
                                    &event.location,
                                    tr(
                                        self.locale,
                                        "calendar.eventPopover.noLocation",
                                        "Local não informado",
                                    )
                                    .to_string(),
                                    String::new(),
                                    false,
                                    None,
                                ),
                            )
                            .child(self.separator())
                            .child(self.detail_row(
                                "ChatEmptyRegular",
                                &if event.is_organizer {
                                    tr(
                                        self.locale,
                                        "calendar.eventPopover.organized",
                                        "Você organizou esta reunião.",
                                    )
                                    .to_string()
                                } else {
                                    format!(
                                        "{} {}",
                                        if event.organizer.is_empty() {
                                            tr(
                                                self.locale,
                                                "calendar.eventPopover.organizer",
                                                "Organizador",
                                            )
                                            .to_string()
                                        } else {
                                            event.organizer.clone()
                                        },
                                        tr(
                                            self.locale,
                                            "calendar.eventPopover.invited",
                                            "convidou você.",
                                        )
                                    )
                                },
                                String::new(),
                                self.attendees_summary(),
                                false,
                                None,
                            ))
                            .child(if event.attendees.is_empty() {
                                div().into_any_element()
                            } else {
                                self.separator().into_any_element()
                            })
                            .child(if event.attendees.is_empty() {
                                div()
                            } else {
                                div()
                                    .mx(px(20.))
                                    .pt(px(9.))
                                    .flex()
                                    .flex_col()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .h(px(16.))
                                            .flex()
                                            .items_center()
                                            .text_size(px(12.))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(rgb(t.brand_bright))
                                            .id("calendar-event-participants-toggle")
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.action(
                                                    CalendarEventResponse::ToggleParticipants,
                                                    cx,
                                                )
                                            }))
                                            .child(format!(
                                                "{} ({})",
                                                tr(
                                                    self.locale,
                                                    "calendar.eventPopover.participants",
                                                    "Participantes",
                                                ),
                                                event.attendees.len()
                                            )),
                                    )
                                    .child(if self.participants_open {
                                        div()
                                    .id("calendar-event-participants")
                                    .max_h(if self.expanded {
                                        px(420.)
                                    } else {
                                        px(112.)
                                    })
                                    .overflow_y_scroll()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .children(
                                        event
                                            .attendees
                                            .iter()
                                            .take(if self.expanded { usize::MAX } else { 20 })
                                            .map(|(name, response)| {
                                                let response = match response {
                                                    AttendeeResponse::Accepted => tr(
                                                        self.locale,
                                                        "calendar.eventPopover.responseAccepted",
                                                        "Aceito",
                                                    ),
                                                    AttendeeResponse::Declined => tr(
                                                        self.locale,
                                                        "calendar.eventPopover.responseDeclined",
                                                        "Recusado",
                                                    ),
                                                    AttendeeResponse::Tentative => tr(
                                                        self.locale,
                                                        "calendar.eventPopover.responseNoReply",
                                                        "Sem resposta",
                                                    ),
                                                    AttendeeResponse::NoReply => tr(
                                                        self.locale,
                                                        "calendar.eventPopover.responseNoReply",
                                                        "Sem resposta",
                                                    ),
                                                };
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .h(px(28.))
                                                    .gap(px(8.))
                                                    .text_size(px(12.))
                                                    .text_color(rgb(t.muted))
                                                    .child(self.attendee_avatar(name))
                                                    .child(
                                                        div()
                                                            .flex_grow(1.)
                                                            .min_w(px(0.))
                                                            .truncate()
                                                            .child(name.clone()),
                                                    )
                                                    .child(div().flex_none().child(response))
                                            }),
                                    )
                                    } else {
                                        div().id("calendar-event-participants-hidden")
                                    })
                            })
                            .child(self.separator())
                            .child(self.detail_row(
                                "CalendarClockRegular",
                                &event.description,
                                tr(
                                    self.locale,
                                    "calendar.eventPopover.description",
                                    "Nenhuma descrição foi fornecida para este evento.",
                                ),
                                String::new(),
                                true,
                                Some(EVENT_DESCRIPTION_MAX_CHARS),
                            ))
                            .child(if self.can_respond() {
                                self.separator().into_any_element()
                            } else {
                                div().into_any_element()
                            })
                            .child(if self.can_respond() {
                                div()
                                    .mx(px(20.))
                                    .flex()
                                    .flex_col()
                                    .gap(px(9.))
                                    .pt(px(12.))
                                    .pb(px(16.))
                                    .child(
                                        if event.repeat_rule != "none"
                                            && !event.series_master_id.is_empty()
                                        {
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(8.))
                                                .child(
                                                    div()
                                                        .flex_grow(1.)
                                                        .text_size(px(12.))
                                                        .text_color(rgb(t.muted))
                                                        .child(tr(
                                                            self.locale,
                                                            "calendar.eventPopover.replyTo",
                                                            "Responder para",
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .w(px(128.))
                                                        .h(px(32.))
                                                        .px(px(8.))
                                                        .rounded_sm()
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap(px(6.))
                                                        .text_size(px(12.))
                                                        .bg(rgb(t.color_rgb("surface1")))
                                                        .border_1()
                                                        .border_color(rgb(t.line))
                                                        .hover(|style| {
                                                            style.bg(t.color("surface3"))
                                                        })
                                                        .on_mouse_up(
                                                            MouseButton::Left,
                                                            cx.listener(|this, _, _, cx| {
                                                                this.reply_scope_series =
                                                                    !this.reply_scope_series;
                                                                cx.notify();
                                                            }),
                                                        )
                                                        .child(if self.reply_scope_series {
                                                            tr(
                                                                self.locale,
                                                                "calendar.eventPopover.wholeSeries",
                                                                "Toda a série",
                                                            )
                                                        } else {
                                                            tr(
                                                                self.locale,
                                                                "calendar.eventPopover.occurrence",
                                                                "Esta ocorrência",
                                                            )
                                                        })
                                                        .child(fluent_icon(
                                                            "ChevronDownRegular",
                                                            "muted",
                                                            12.,
                                                        )),
                                                )
                                        } else {
                                            div()
                                        },
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .cursor_pointer()
                                            .on_mouse_up(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    this.send_email = !this.send_email;
                                                    cx.notify();
                                                }),
                                            )
                                            .child(
                                                div()
                                                    .size(px(14.))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .rounded(px(3.))
                                                    .border_1()
                                                    .border_color(rgb(if self.send_email {
                                                        t.brand_bright
                                                    } else {
                                                        t.line
                                                    }))
                                                    .bg(rgb(if self.send_email {
                                                        t.brand
                                                    } else {
                                                        t.color_rgb("surface1")
                                                    }))
                                                    .child(if self.send_email {
                                                        fluent_icon(
                                                            "CheckmarkRegular",
                                                            "light",
                                                            10.,
                                                        )
                                                        .into_any_element()
                                                    } else {
                                                        div().into_any_element()
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .flex_grow(1.)
                                                    .text_size(px(12.))
                                                    .line_height(px(16.))
                                                    .text_color(rgb(t.color_rgb("appText")))
                                                    .child(tr(
                                                        self.locale,
                                                        "calendar.eventPopover.sendEmail",
                                                        "Enviar resposta ao organizador por e-mail",
                                                    )),
                                            ),
                                    )
                                    .child(comment_input.clone().into_any_element())
                                    .child(
                                        div()
                                            .flex()
                                            .gap_2()
                                            .child(self.response_button(
                                                "calendar.eventPopover.accept",
                                                "Aceitar",
                                                "CheckmarkRegular",
                                                "good",
                                                CalendarEventResponse::SubmitResponse {
                                                    response: AttendeeResponse::Accepted,
                                                    comment: self.comment.clone(),
                                                    send_email: self.send_email,
                                                    event_id: self.reply_target(),
                                                },
                                                cx,
                                            ))
                                            .child(self.response_button(
                                                "calendar.eventPopover.decline",
                                                "Recusar",
                                                "DismissRegular",
                                                "danger",
                                                CalendarEventResponse::SubmitResponse {
                                                    response: AttendeeResponse::Declined,
                                                    comment: self.comment.clone(),
                                                    send_email: self.send_email,
                                                    event_id: self.reply_target(),
                                                },
                                                cx,
                                            ))
                                            .child(div().flex_grow(1.))
                                            .child(
                                                div()
                                                    .id("calendar-event-dialog-more")
                                                    .track_focus(&self.more_trigger_focus)
                                                    .focus_visible(|style| {
                                                        style
                                                            .border_2()
                                                            .border_color(rgb(t.brand_bright))
                                                    })
                                                    .size(px(36.))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .rounded(px(6.))
                                                    .border_1()
                                                    .border_color(rgb(t.line))
                                                    .bg(rgb(t.color_rgb("surface1")))
                                                    .hover(|style| {
                                                        style.bg(rgb(t.color_rgb("surface3")))
                                                    })
                                                    .cursor_pointer()
                                                    .tooltip(move |_, cx| {
                                                        cx.new(|_| {
                                                            crate::ui::shared::StyledToolTip::new(
                                                                t,
                                                                tr(
                                                                    locale,
                                                                    "calendar.eventPopover.more",
                                                                    "Mais opções",
                                                                ),
                                                            )
                                                        })
                                                        .into()
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.toggle_more(cx);
                                                        cx.stop_propagation();
                                                    }))
                                                    .child(fluent_icon(
                                                        "MoreHorizontalRegular",
                                                        "muted",
                                                        17.,
                                                    )),
                                            ),
                                    )
                            } else {
                                div()
                            })
                            .child(if self.can_respond() && self.more_open {
                                div()
                                    .absolute()
                                    .right(px(20.))
                                    .bottom(px(54.))
                                    .w(px(192.))
                                    .flex()
                                    .flex_col()
                                    .gap(px(0.))
                                    .p(px(4.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(rgb(t.line))
                                    .bg(t.color("chatMenuBackground"))
                                    .shadow(crate::ui::shared::floating_surface_shadow())
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .child(
                                        self.more_menu_row(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .child(fluent_icon("SendRegular", "muted", 13.))
                                                .child(tr(
                                                    self.locale,
                                                    "calendar.eventPopover.maybe",
                                                    "Talvez",
                                                )),
                                            CalendarEventResponse::SubmitResponse {
                                                response: AttendeeResponse::Tentative,
                                                comment: self.comment.clone(),
                                                send_email: self.send_email,
                                                event_id: self.reply_target(),
                                            },
                                            false,
                                            cx,
                                        ),
                                    )
                                    .child(if !event.join_url.is_empty() {
                                        self.more_menu_row(
                                            tr(
                                                self.locale,
                                                "calendar.eventPopover.transcripts",
                                                "Transcrições",
                                            ),
                                            CalendarEventResponse::OpenTranscript,
                                            false,
                                            cx,
                                        )
                                        .into_any_element()
                                    } else {
                                        div().into_any_element()
                                    })
                                    .child(if !event.join_url.is_empty() {
                                        self.more_menu_row(
                                            tr(
                                                self.locale,
                                                "calendar.eventPopover.attendance",
                                                "Relatório de presença",
                                            ),
                                            CalendarEventResponse::OpenAttendance,
                                            false,
                                            cx,
                                        )
                                        .into_any_element()
                                    } else {
                                        div().into_any_element()
                                    })
                                    .child(if event.is_organizer {
                                        self.more_menu_row(
                                            tr(self.locale, "calendar.eventPopover.edit", "Editar"),
                                            CalendarEventResponse::Edit,
                                            false,
                                            cx,
                                        )
                                        .into_any_element()
                                    } else {
                                        div().into_any_element()
                                    })
                                    .child(if event.is_organizer {
                                        self.more_menu_row(
                                            tr(
                                                self.locale,
                                                "calendar.eventPopover.delete",
                                                "Excluir",
                                            ),
                                            CalendarEventResponse::Delete,
                                            true,
                                            cx,
                                        )
                                        .into_any_element()
                                    } else {
                                        div().into_any_element()
                                    })
                                    .with_animation(
                                        if more_closing {
                                            "calendar-event-dialog-more-exit"
                                        } else {
                                            "calendar-event-dialog-more-enter"
                                        },
                                        Animation::new(Duration::from_millis(if more_closing {
                                            90
                                        } else {
                                            130
                                        }))
                                        .with_easing(
                                            move |delta| {
                                                if more_closing {
                                                    delta.powi(3)
                                                } else {
                                                    1.0 - (1.0 - delta).powi(3)
                                                }
                                            },
                                        ),
                                        move |element, delta| {
                                            element.opacity(if more_closing {
                                                1.0 - delta
                                            } else {
                                                delta
                                            })
                                        },
                                    )
                                    .into_any_element()
                            } else {
                                div().into_any_element()
                            }),
                    )
                    // Qt also scales the complete detail popup. GPUI 0.3.0 exposes
                    // transforms for individual SVG primitives, but not for a subtree
                    // with matching hit testing, so opacity remains the closest safe
                    // transition until the framework exposes a general transform.
                    .with_animation(
                        if closing {
                            "calendar-event-dialog-exit"
                        } else {
                            "calendar-event-dialog-enter"
                        },
                        Animation::new(Duration::from_millis(if closing { 100 } else { 150 }))
                            .with_easing(move |delta| {
                                if closing {
                                    delta.powi(3)
                                } else {
                                    1.0 - (1.0 - delta).powi(3)
                                }
                            }),
                        move |element, delta| {
                            element.opacity(if closing { 1.0 - delta } else { delta })
                        },
                    )
                    .into_any_element(),
            )
            .into_any_element()
    }
}

impl CalendarEventDialog {
    fn detail_row(
        &self,
        icon: &str,
        value: &str,
        fallback: impl Into<String>,
        extra_text: impl Into<String>,
        muted: bool,
        max_chars: Option<usize>,
    ) -> impl IntoElement {
        let t = self.theme;
        let fallback = fallback.into();
        let value = if value.is_empty() {
            fallback
        } else {
            value.to_owned()
        };
        let value = max_chars
            .map(|max_chars| truncate_with_ellipsis(&value, max_chars))
            .unwrap_or(value);
        let extra_text = extra_text.into();
        let value_element = div().w_full().min_w(px(0.)).child(value);
        let value_element = if max_chars.is_some() {
            value_element.line_clamp(2).text_ellipsis()
        } else {
            value_element
        };
        div()
            .mx(px(20.))
            .py(px(12.))
            .flex()
            .gap(px(8.))
            .child(
                div()
                    .w(px(28.))
                    .h(px(17.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(fluent_icon(icon, "muted", 17.)),
            )
            .child(
                div()
                    .flex_grow(1.)
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .text_color(rgb(if muted {
                        t.color_rgb("muted")
                    } else {
                        t.color_rgb("appText")
                    }))
                    .child(value_element)
                    .child(if extra_text.is_empty() {
                        div()
                    } else {
                        div()
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(rgb(t.color_rgb("muted")))
                            .child(extra_text)
                    }),
            )
    }

    fn attendee_avatar(&self, name: &str) -> impl IntoElement {
        let photo = self
            .event
            .attendee_photos
            .get(name)
            .and_then(|source| crate::ui::chat::avatar_image_source(source));
        div()
            .relative()
            .flex_none()
            .size(px(24.))
            .rounded_full()
            .bg(rgb(self.theme.color_rgb("avatarViolet")))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(9.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(rgb(self.theme.color_rgb("textOnAccent")))
            .child(attendee_initials(name))
            .when_some(photo, |avatar, source| {
                avatar.child(
                    img(source)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .rounded_full()
                        .object_fit(ObjectFit::Cover)
                        .with_fallback(|| div().into_any_element()),
                )
            })
    }

    fn separator(&self) -> impl IntoElement {
        div().mx(px(20.)).h(px(1.)).bg(rgb(self.theme.line))
    }

    fn response_button(
        &self,
        key: &'static str,
        fallback: &'static str,
        icon: &'static str,
        tone: &'static str,
        action: CalendarEventResponse,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.theme;
        let action_for_click = action.clone();
        keyboard_button(
            div()
                .h(px(36.))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(6.))
                .border_1()
                .border_color(rgb(t.line))
                .bg(rgb(t.color_rgb("surface1")))
                .text_size(px(12.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rgb(t.color_rgb("appText")))
                .hover(|style| style.bg(rgb(t.color_rgb("surface3"))))
                .cursor_pointer()
                .id(format!("calendar-event-response-{key}"))
                .on_click(
                    cx.listener(move |this, _, _, cx| this.action(action_for_click.clone(), cx)),
                ),
            t,
        )
        .child(fluent_icon(icon, tone, 15.))
        .child(tr(self.locale, key, fallback))
    }
}
