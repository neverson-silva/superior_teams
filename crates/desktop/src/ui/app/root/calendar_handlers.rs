use super::*;

impl AppRoot {
    pub(super) fn handle_meeting_toast_action(
        &mut self,
        notification_id: String,
        action: MeetingToastAction,
        cx: &mut Context<Self>,
    ) {
        let Some(reminder) = self
            .active_meeting_toast
            .as_ref()
            .filter(|reminder| reminder.notification_id == notification_id)
            .cloned()
        else {
            return;
        };
        self.close_meeting_toast(cx);
        if reminder.is_test {
            return;
        }
        match action {
            MeetingToastAction::Join if !reminder.join_url.trim().is_empty() => {
                self.open_prejoin_for_realtime_meeting(
                    reminder.title,
                    reminder.join_url,
                    self.meeting_camera_enabled,
                    cx,
                );
            }
            MeetingToastAction::Message if !reminder.chat_target.trim().is_empty() => {
                self.open_conversation_id(&reminder.chat_target, cx);
                if let Some(window) = self.main_window {
                    let _ = window.update(cx, |_, window, _| window.activate_window());
                } else {
                    self.open_main_window(cx);
                }
            }
            MeetingToastAction::Dismiss
            | MeetingToastAction::Join
            | MeetingToastAction::Message => {}
        }
    }

    pub(super) fn handle_calendar(&mut self, intent: CalendarIntent, cx: &mut Context<Self>) {
        let _profile =
            crate::dev_profiling::profile_scope("ui.app.root.calendar_handlers.handle_calendar");
        match intent {
            // CalendarPage already advanced display_date/selected_date before
            // emitting this intent (Qt navigatePeriod sets selectedDayKey and
            // emits dayRequested). Re-applying the direction here loaded the
            // range two periods away.
            CalendarIntent::NavigatePeriod(_) => self.request_calendar_range(0, cx),
            CalendarIntent::Today => self.request_calendar_range(0, cx),
            // Qt onRefreshRequested: window.refreshCalendar(true).
            CalendarIntent::Refresh => self.request_calendar_range_with_force(0, true, cx),
            CalendarIntent::ChangeView(view) => {
                self.last_calendar_view = view;
                save_calendar_view(view);
                self.request_calendar_range(0, cx);
            }
            CalendarIntent::SelectDay(day) => {
                self.last_calendar_date = day;
                self.request_calendar_range(0, cx);
            }
            CalendarIntent::OpenSchedule => {
                self.schedule_dialog.update(cx, |view, cx| {
                    view.open_for_new_event();
                    cx.notify();
                });
            }
            CalendarIntent::OpenScheduleAt { date, start_time } => {
                self.schedule_dialog.update(cx, |view, cx| {
                    view.open_at(date, start_time);
                    cx.notify();
                });
            }
            CalendarIntent::OpenQuickMeeting => {
                if !self.restore_meeting_prejoin(cx) {
                    Pin::new(&mut self.backend).prepare_instant_meeting_authorization();
                    self.quick_meeting_dialog.update(cx, |view, cx| {
                        view.open();
                        cx.notify();
                    });
                }
            }
            CalendarIntent::OpenEvent {
                event_id,
                title,
                date,
                anchor_x,
                anchor_y,
                sidebar_anchor,
                prefer_left,
            } => {
                self.open_calendar_event(
                    &event_id,
                    &title,
                    Some(date),
                    Some((anchor_x, anchor_y, sidebar_anchor)),
                    cx,
                );
                self.calendar_event_dialog.update(cx, |view, cx| {
                    view.set_prefer_left(prefer_left);
                    cx.notify();
                });
            }
            CalendarIntent::OpenContextMenu {
                event_id,
                title,
                date,
                anchor_x,
                anchor_y,
                sidebar_anchor,
            } => {
                self.calendar_event_dialog.update(cx, |view, cx| {
                    view.dismiss_immediately(cx);
                });
                self.pending_calendar_context_date = Some(date);
                if let Some(event) = self.find_calendar_event(&event_id, cx) {
                    self.calendar_context_menu.update(cx, |view, cx| {
                        view.open_for_event(&event);
                        view.anchor_x = anchor_x;
                        view.anchor_y = anchor_y;
                        view.sidebar_anchor = sidebar_anchor;
                        cx.notify();
                    });
                } else {
                    self.calendar_context_menu.update(cx, |view, cx| {
                        view.open_at(title, event_id, anchor_x, anchor_y);
                        view.sidebar_anchor = sidebar_anchor;
                        cx.notify();
                    });
                }
            }
            CalendarIntent::JoinEvent { event_id, join_url } => {
                let is_teams_meeting = join_url.starts_with("https://")
                    && (join_url.contains("teams.microsoft.com/")
                        || join_url.contains("teams.cloud.microsoft/"));
                if is_teams_meeting {
                    let event = self.find_calendar_event(&event_id, cx);
                    let title = event
                        .as_ref()
                        .map(|event| event.title.clone())
                        .filter(|t| !t.trim().is_empty())
                        .unwrap_or_else(|| {
                            crate::ui::i18n::tr(self.locale, "meeting.titleFallback", "Reunião")
                                .to_string()
                        });
                    self.open_prejoin_for_realtime_meeting(
                        title,
                        join_url.clone(),
                        self.meeting_camera_enabled,
                        cx,
                    );
                    self.meeting.update(cx, |view, cx| {
                        let prejoin = view.prejoin();
                        prejoin.update(cx, |prejoin, cx| {
                            prejoin.set_calendar_context(event_id.clone(), cx);
                        });
                    });
                    Pin::new(&mut self.backend).load_meeting_prejoin_roster(event_id, join_url);
                } else {
                    cx.open_url(&join_url);
                }
            }
            CalendarIntent::OpenConversation(chat_id) => {
                self.page = NavigationTarget::Chat;
                Pin::new(&mut self.backend).select_chat(chat_id);
            }
            CalendarIntent::CreateMeeting { title } => {
                self.begin_instant_meeting(title, cx);
            }
            CalendarIntent::RequestQuickMeetingLink { title } => {
                self.pending_meeting_action = Some(PendingMeetingAction::ShareLink);
                self.quick_meeting_dialog.update(cx, |view, cx| {
                    view.begin_share_request();
                    cx.notify();
                });
                Pin::new(&mut self.backend)
                    .create_instant_meeting(title, uuid::Uuid::new_v4().to_string());
            }
            CalendarIntent::ScheduleMeeting(draft) => self.schedule_meeting(draft),
            CalendarIntent::UpdatePersonal {
                event_id,
                field,
                value,
            } => {
                let payload = serde_json::json!({field:value}).to_string();
                Pin::new(&mut self.backend).mutate_calendar("personal".into(), event_id, payload);
            }
            CalendarIntent::DeleteEvent { event_id, series } => {
                let target = if series {
                    self.find_calendar_event(&event_id, cx)
                        .map(|event| {
                            if event.series_master_id.is_empty() {
                                event.event_id
                            } else {
                                event.series_master_id
                            }
                        })
                        .unwrap_or(event_id)
                } else {
                    event_id
                };
                Pin::new(&mut self.backend).mutate_calendar("delete".into(), target, "{}".into());
            }
            CalendarIntent::SaveIcs(event_id) => {
                self.save_calendar_event_ics(&event_id, cx);
            }
            CalendarIntent::PrintEvent(event_id) => self.print_calendar_event(&event_id, cx),
            CalendarIntent::PrintCalendar { html } => {
                let encoded = percent_encoding::utf8_percent_encode(
                    &html,
                    percent_encoding::NON_ALPHANUMERIC,
                );
                cx.open_url(&format!("data:text/html;charset=utf-8,{encoded}"));
            }
        }
    }

    pub(super) fn find_calendar_event(
        &self,
        event_id: &str,
        cx: &mut Context<Self>,
    ) -> Option<CalendarEvent> {
        self.calendar.read_with(cx, |view, _| {
            view.events
                .iter()
                .find(|event| event.event_id == event_id)
                .cloned()
        })
    }

    pub(super) fn apply_calendar_attendees(&mut self, json: &str, cx: &mut Context<Self>) {
        let _profile = crate::dev_profiling::profile_scope(
            "ui.app.root.calendar_handlers.apply_calendar_attendees",
        );
        let result: Value = serde_json::from_str(json).unwrap_or(Value::Null);
        let event_id = string(&result, "eventId");
        let attendees = result
            .get("attendees")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|row| {
                let email_address = row.get("emailAddress").unwrap_or(&Value::Null);
                let display_name = value_string(email_address, &["name", "address"]);
                let email = value_string(email_address, &["address"]);
                let fallback_name = value_string(row, &["name", "email"]);
                let status = row
                    .pointer("/status/response")
                    .or_else(|| row.get("response"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let response = attendee_response(status);
                (
                    if display_name.is_empty() {
                        fallback_name
                    } else {
                        display_name
                    },
                    response,
                    email,
                )
            })
            .collect::<Vec<_>>();
        let attendee_photos = attendees
            .iter()
            .filter_map(|(name, _, email)| {
                self.chat_profile_cache
                    .photo_for_email(email)
                    .map(|photo| (name.clone(), photo.clone()))
            })
            .collect::<std::collections::HashMap<_, _>>();
        let hidden = result
            .get("hiddenByEvent")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let truncated = result
            .get("truncated")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let join_url = string(&result, "joinUrl");
        let chat_target = string(&result, "threadId");
        let teams_meeting_location = crate::ui::i18n::tr(
            self.locale,
            "calendar.eventPopover.teamsMeeting",
            "Reuniões do Microsoft Teams",
        )
        .to_string();
        let no_location = crate::ui::i18n::tr(
            self.locale,
            "calendar.eventPopover.noLocation",
            "Local não informado",
        )
        .to_string();
        let issue = format_backend_issue(self.locale, &string(&result, "issue"));

        self.calendar.update(cx, |view, cx| {
            if !event_id.is_empty() {
                if let Some(event) = view
                    .events
                    .iter_mut()
                    .find(|event| event.event_id == event_id)
                {
                    event.attendees = attendees.iter().map(|(name, _, _)| name.clone()).collect();
                    if event.join_url.trim().is_empty() {
                        event.join_url = join_url.clone();
                    }
                    event.is_online_meeting |= !join_url.trim().is_empty();
                    if event.chat_target.trim().is_empty() {
                        event.chat_target = chat_target.clone();
                    }
                    if !join_url.is_empty() && event.location.trim().is_empty() {
                        event.location = teams_meeting_location.clone();
                    }
                    event.attendee_responses = attendees
                        .iter()
                        .map(|(name, response, _)| (name.clone(), *response))
                        .collect();
                    event.attendees_loading = false;
                    event.attendees_hidden = hidden;
                    event.attendees_truncated = truncated;
                    event.attendee_issue = issue.clone();
                }
            }
            cx.notify();
        });
        self.calendar_event_dialog.update(cx, |view, cx| {
            if view.visible && (event_id.is_empty() || view.event.event_id == event_id) {
                view.event.attendees = attendees
                    .iter()
                    .map(|(name, response, _)| (name.clone(), *response))
                    .collect();
                if view.event.join_url.trim().is_empty() {
                    view.event.join_url = join_url.clone();
                }
                view.event.is_online_meeting |= !join_url.trim().is_empty();
                if view.event.chat_target.trim().is_empty() {
                    view.event.chat_target = chat_target.clone();
                }
                if !join_url.is_empty()
                    && (view.event.location.trim().is_empty() || view.event.location == no_location)
                {
                    view.event.location = teams_meeting_location.clone();
                }
                view.event.attendee_photos = attendee_photos;
                view.event.attendees_loading = false;
                view.event.attendees_hidden = hidden;
                view.event.attendees_truncated = truncated;
                view.event.attendee_issue = issue.clone();
                cx.notify();
            }
        });
    }

    pub(super) fn apply_meeting_prejoin_roster(&mut self, json: &str, cx: &mut Context<Self>) {
        let result: Value = serde_json::from_str(json).unwrap_or(Value::Null);
        let event_id = string(&result, "eventId");
        let join_url = string(&result, "joinUrl");
        let participants = result
            .get("participants")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect();
        let count = result
            .get("count")
            .and_then(Value::as_u64)
            .and_then(|count| u32::try_from(count).ok());
        let issue = format_backend_issue(self.locale, &string(&result, "issue"));
        let prejoin = self.meeting.read_with(cx, |view, _| view.prejoin());
        let is_current_prejoin_event = prejoin.read_with(cx, |view, _| {
            view.visible
                && view.calendar_event_id == event_id
                && view.join_url.trim_end_matches('/') == join_url.trim_end_matches('/')
        });
        if is_current_prejoin_event {
            prejoin.update(cx, |view, cx| {
                view.set_meeting_participants(participants, count, issue, cx);
            });
        }
    }

    pub(super) fn apply_calendar_activity(&mut self, json: &str, cx: &mut Context<Self>) {
        let _profile = crate::dev_profiling::profile_scope(
            "ui.app.root.calendar_handlers.apply_calendar_activity",
        );
        let response: Value = serde_json::from_str(json).unwrap_or(Value::Null);
        let action = string(&response, "action");
        let join_url = string(&response, "joinUrl");
        let record_id = string(&response, "recordId");
        let result = response.get("result").cloned().unwrap_or(Value::Null);
        self.calendar_activity_dialog.update(cx, |view, cx| {
            if !view.visible {
                return;
            }
            let matches_pending = matches!(
                view.last_action.as_ref(),
                Some(ActivityDialogAction::RequestData {
                    action: pending_action,
                    join_url: pending_url,
                    record_id: pending_record,
                }) if pending_action == &action && pending_url == &join_url && pending_record == &record_id
            );
            if !matches_pending {
                return;
            }
            let items = result
                .get("items")
                .and_then(Value::as_array)
                .into_iter()
                .flatten();
            let truncated = result
                .get("truncated")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            match action.as_str() {
                "transcripts" => view.apply_transcripts(
                    items
                        .map(|item| MeetingTranscript {
                            id: string(item, "id"),
                            created_at: string(item, "createdDateTime"),
                        })
                        .collect(),
                    truncated,
                ),
                "attendanceReports" => view.apply_records(
                    items
                        .map(|item| MeetingRecord {
                            id: string(item, "id"),
                            start_at: string(item, "meetingStartDateTime"),
                            participants: item
                                .get("totalParticipantCount")
                                .and_then(Value::as_u64)
                                .unwrap_or_default() as usize,
                        })
                        .collect(),
                    truncated,
                ),
                "attendanceRecords" => view.apply_attendance(
                    items
                        .map(|item| MeetingAttendance {
                            display_name: value_string(
                                item.get("identity").unwrap_or(&Value::Null),
                                &["displayName", "email"],
                            ),
                            email: value_string(item, &["emailAddress"]),
                            seconds: item
                                .get("totalAttendanceInSeconds")
                                .and_then(Value::as_u64)
                                .unwrap_or_default(),
                        })
                        .collect(),
                    truncated,
                ),
                "transcriptContent" => {
                    view.apply_transcript_text(string(&result, "content"));
                }
                _ => return,
            }
            cx.notify();
        });
    }

    pub(super) fn apply_calendar_availability(&mut self, json: &str, cx: &mut Context<Self>) {
        let _profile = crate::dev_profiling::profile_scope(
            "ui.app.root.calendar_handlers.apply_calendar_availability",
        );
        self.schedule_dialog.update(cx, |view, cx| {
            view.set_availability_json(json);
            cx.notify();
        });
    }

    pub(super) fn request_calendar_delete(&mut self, event_id: &str, cx: &mut Context<Self>) {
        if let Some(event) = self.find_calendar_event(event_id, cx) {
            self.request_calendar_delete_target(event.event_id, event.title, cx);
        }
    }

    pub(super) fn request_calendar_delete_target(
        &mut self,
        event_id: String,
        title: String,
        cx: &mut Context<Self>,
    ) {
        self.pending_calendar_delete = Some(PendingCalendarDelete {
            event_id,
            title,
            cancel_comment: None,
        });
        cx.notify();
    }

    pub(super) fn request_calendar_cancel(
        &mut self,
        event_id: &str,
        comment: String,
        cx: &mut Context<Self>,
    ) {
        let Some(event) = self.find_calendar_event(event_id, cx) else {
            return;
        };
        if !event.is_organizer || event.cancelled {
            return;
        }
        self.pending_calendar_delete = Some(PendingCalendarDelete {
            event_id: event.event_id,
            title: event.title,
            cancel_comment: Some(comment),
        });
        cx.notify();
    }

    pub(super) fn confirm_calendar_delete(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.pending_calendar_delete.take() else {
            return;
        };
        let (action, payload) = match pending.cancel_comment {
            Some(comment) => (
                "cancel",
                serde_json::json!({"comment": comment}).to_string(),
            ),
            None => ("delete", "{}".to_owned()),
        };
        Pin::new(&mut self.backend).mutate_calendar(action.into(), pending.event_id, payload);
        cx.notify();
    }

    pub(super) fn calendar_delete_dialog(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(pending) = self.pending_calendar_delete.as_ref() else {
            return div().into_any_element();
        };
        let theme = self.theme;
        div()
            .id("calendar-delete-confirm-overlay")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::ui::shared::modal_backdrop_color(self.theme))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key.as_str() == "escape" {
                    this.pending_calendar_delete = None;
                    cx.notify();
                }
            }))
            .child(
                div()
                    .w(px(390.))
                    .p(px(20.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .rounded(px(crate::ui::shared::MODAL_RADIUS))
                    .border_1()
                    .border_color(rgb(crate::ui::shared::modal_border_color(theme)))
                    .bg(crate::ui::shared::modal_surface_color(theme))
                    .shadow(crate::ui::shared::modal_shadow(theme))
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(if pending.cancel_comment.is_some() {
                                tr(
                                    self.locale,
                                    "calendar.eventPopover.cancelMeetingTitle",
                                    "Cancelar reunião?",
                                )
                            } else {
                                tr(
                                    self.locale,
                                    "calendar-menu.deleteOccurrence",
                                    "Excluir esta ocorrência",
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(theme.muted))
                            .child(format!(
                                "{} — “{}”",
                                if pending.cancel_comment.is_some() {
                                    tr(self.locale, "calendar.eventPopover.cancel", "Cancelar")
                                } else {
                                    tr(
                                        self.locale,
                                        "calendar-menu.deleteOccurrence",
                                        "Excluir esta ocorrência",
                                    )
                                },
                                pending.title
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(
                                div()
                                    .id("calendar-delete-cancel")
                                    .px(px(12.))
                                    .py(px(8.))
                                    .rounded(px(5.))
                                    .text_size(px(10.))
                                    .cursor_pointer()
                                    .hover(|style| style.bg(rgb(theme.surface2)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.pending_calendar_delete = None;
                                        cx.notify();
                                    }))
                                    .child(tr(self.locale, "common.cancel", "Cancelar")),
                            )
                            .child(
                                div()
                                    .id("calendar-delete-confirm")
                                    .px(px(12.))
                                    .py(px(8.))
                                    .rounded(px(5.))
                                    .bg(rgb(theme.danger))
                                    .text_color(rgb(theme.color_rgb("textOnAccent")))
                                    .text_size(px(10.))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.confirm_calendar_delete(cx)
                                    }))
                                    .child(tr(self.locale, "common.yes", "Sim")),
                            ),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn open_calendar_event(
        &mut self,
        event_id: &str,
        fallback_title: &str,
        occurrence_date: Option<NaiveDate>,
        anchor: Option<(gpui::Pixels, gpui::Pixels, bool)>,
        cx: &mut Context<Self>,
    ) {
        // Left-click and context-menu details share this data-loading path.
        Pin::new(&mut self.backend).load_calendar_attendees(event_id.to_owned());
        self.calendar_context_menu.update(cx, |view, cx| {
            view.dismiss_immediately(cx);
        });
        let event = self.find_calendar_event(event_id, cx);
        self.calendar_event_dialog.update(cx, |view, cx| {
            if let Some(event) = event {
                view.open_for_calendar_event(&event);
                view.event.attendees_loading = true;
                if let Some(date) = occurrence_date {
                    view.event.date = date.format("%Y-%m-%d").to_string();
                }
            } else {
                view.open(CalendarEventDetails {
                    event_id: event_id.into(),
                    title: fallback_title.into(),
                    date: occurrence_date
                        .map(|date| date.format("%Y-%m-%d").to_string())
                        .unwrap_or_default(),
                    attendees_loading: true,
                    ..Default::default()
                });
            }
            if let Some((anchor_x, anchor_y, sidebar)) = anchor {
                view.set_anchor(anchor_x, anchor_y, sidebar);
            }
            cx.notify();
        });
    }

    pub(super) fn handle_event_dialog(
        &mut self,
        action: CalendarEventResponse,
        cx: &mut Context<Self>,
    ) {
        let _profile = crate::dev_profiling::profile_scope(
            "ui.app.root.calendar_handlers.handle_event_dialog",
        );
        let details = self
            .calendar_event_dialog
            .read_with(cx, |view, _| view.event.clone());
        match action {
            // Qt onJoinRequested opens only effectiveJoinUrl (empty when cancelled).
            CalendarEventResponse::Join => {
                if !details.cancelled && !details.join_url.is_empty() {
                    self.handle_calendar(
                        CalendarIntent::JoinEvent {
                            event_id: details.event_id,
                            join_url: details.join_url,
                        },
                        cx,
                    );
                }
            }
            CalendarEventResponse::OpenChat => {
                if !details.chat_target.is_empty() {
                    self.page = NavigationTarget::Chat;
                    Pin::new(&mut self.backend).select_chat(details.chat_target);
                }
            }
            CalendarEventResponse::Edit => {
                if let Some(event) = self.find_calendar_event(&details.event_id, cx) {
                    self.schedule_dialog.update(cx, |view, cx| {
                        view.open_for_event(&event);
                        cx.notify();
                    });
                }
            }
            CalendarEventResponse::Delete => self.request_calendar_delete(&details.event_id, cx),
            CalendarEventResponse::CancelMeeting { comment } => {
                if details.is_organizer && !details.cancelled {
                    self.request_calendar_cancel(&details.event_id, comment, cx);
                }
            }
            CalendarEventResponse::ReplyAccepted
            | CalendarEventResponse::ReplyDeclined
            | CalendarEventResponse::ReplyTentative => {
                let response = match action {
                    CalendarEventResponse::ReplyAccepted => "accept",
                    CalendarEventResponse::ReplyDeclined => "decline",
                    _ => "tentativelyAccept",
                };
                Pin::new(&mut self.backend).mutate_calendar(
                    response.into(),
                    details.event_id,
                    "{}".into(),
                );
            }
            CalendarEventResponse::SubmitResponse {
                response,
                comment,
                send_email,
                event_id,
            } => {
                let action = match response {
                    crate::ui::calendar::AttendeeResponse::Accepted => "accept",
                    crate::ui::calendar::AttendeeResponse::Declined => "decline",
                    crate::ui::calendar::AttendeeResponse::Tentative => "tentativelyAccept",
                    crate::ui::calendar::AttendeeResponse::NoReply => return,
                };
                let payload =
                    serde_json::json!({"comment":comment,"sendResponse":send_email}).to_string();
                Pin::new(&mut self.backend).mutate_calendar(action.into(), event_id, payload);
            }
            CalendarEventResponse::OpenTranscript => {
                let mode = ActivityMode::Transcript;
                let join_url = details.join_url.clone();
                self.calendar_activity_dialog.update(cx, |view, cx| {
                    view.open_for(mode, details.title.clone(), join_url);
                    cx.notify();
                });
            }
            CalendarEventResponse::OpenAttendance => {
                let mode = ActivityMode::Attendance;
                let join_url = details.join_url.clone();
                self.calendar_activity_dialog.update(cx, |view, cx| {
                    view.open_for(mode, details.title.clone(), join_url);
                    cx.notify();
                });
            }
            CalendarEventResponse::Close
            | CalendarEventResponse::ToggleParticipants
            | CalendarEventResponse::ToggleExpanded
            | CalendarEventResponse::Maybe => {}
        }
    }

    pub(super) fn save_calendar_event_ics(&mut self, event_id: &str, cx: &mut Context<Self>) {
        let Some(event) = self.find_calendar_event(event_id, cx) else {
            return;
        };
        let contents = calendar_event_ics(&event);
        let suggested_name = format!("{}.ics", sanitize_filename(&event.title));
        let receiver = cx.prompt_for_new_path(Path::new("."), Some(&suggested_name));
        let weak_root = cx.weak_entity();
        cx.spawn(
            async move |_: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| match receiver.await {
                Ok(Ok(Some(mut path))) => {
                    if path.extension().is_none() {
                        path.set_extension("ics");
                    }
                    let Some(file_url) = url::Url::from_file_path(&path).ok() else {
                        return;
                    };
                    let _ = weak_root.update(&mut *cx, move |root, cx| {
                        Pin::new(&mut root.backend)
                            .save_calendar_file(file_url.to_string(), contents);
                        let issue = root.backend.rust().calendar_issue.clone();
                        root.service_notice = if issue.is_empty() {
                            Some(
                                crate::ui::i18n::tr(
                                    root.locale,
                                    "calendar.icsSaved",
                                    "Arquivo ICS salvo.",
                                )
                                .to_string(),
                            )
                        } else {
                            Some(issue)
                        };
                        cx.notify();
                    });
                }
                Ok(Ok(None)) => {}
                Ok(Err(_)) | Err(_) => {
                    let _ = weak_root.update(&mut *cx, |root, cx| {
                        root.service_notice = Some(
                            crate::ui::i18n::tr(
                                root.locale,
                                "calendar.icsSaveFailed",
                                "Não foi possível salvar o arquivo ICS.",
                            )
                            .to_string(),
                        );
                        cx.notify();
                    });
                }
            },
        )
        .detach();
    }

    pub(super) fn print_calendar_event(&mut self, event_id: &str, cx: &mut Context<Self>) {
        let Some(event) = self.find_calendar_event(event_id, cx) else {
            return;
        };
        let escape_html = |value: &str| {
            value
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('"', "&quot;")
                .replace('\'', "&#39;")
        };
        let start = parse_calendar_local_datetime(&event.account_starts_at)
            .or_else(|| {
                NaiveTime::parse_from_str(&event.start_time, "%H:%M")
                    .ok()
                    .map(|time| event.event_date.and_time(time))
            })
            .unwrap_or_else(|| event.event_date.and_time(NaiveTime::MIN));
        let end = parse_calendar_local_datetime(&event.account_ends_at)
            .unwrap_or_else(|| start + Duration::minutes(i64::from(event.duration_minutes.max(0))));
        let time = if event.all_day {
            crate::ui::i18n::tr(self.locale, "calendar-screen.allDay", "Dia todo").to_string()
        } else {
            format!(
                "{} – {}",
                format_calendar_datetime(self.locale, start),
                end.format("%H:%M")
            )
        };
        let location = if event.location.is_empty() {
            String::new()
        } else {
            format!(
                "<p>{}: {}</p>",
                escape_html(&crate::ui::i18n::tr(
                    self.locale,
                    "calendar-screen.location",
                    "Local",
                )),
                escape_html(&event.location)
            )
        };
        let description = if event.description.is_empty() {
            String::new()
        } else {
            format!(
                "<p>{}</p>",
                escape_html(&event.description).replace('\n', "<br>")
            )
        };
        let print_background = format!("#{:06x}", self.theme.color_rgb("calendarPrintBackground"));
        let print_text = format!("#{:06x}", self.theme.color_rgb("calendarPrintText"));
        let html = format!(
            "<!doctype html><html><meta charset='utf-8'><title>{}</title><style>body{{font:16px system-ui,sans-serif;max-width:720px;margin:48px auto;color:{};background:{}}}h1{{font-size:24px}}.meta{{opacity:.7}}p{{line-height:1.5}}</style><h1>{}</h1><p class='meta'>{}</p>{}{}<script>window.onload=()=>window.print()</script></html>",
            escape_html(&event.title),
            print_text,
            print_background,
            escape_html(&event.title),
            escape_html(&time),
            location,
            description
        );
        let encoded =
            percent_encoding::utf8_percent_encode(&html, percent_encoding::NON_ALPHANUMERIC);
        cx.open_url(&format!("data:text/html;charset=utf-8,{encoded}"));
    }

    pub(super) fn handle_calendar_menu(
        &mut self,
        action: CalendarMenuAction,
        cx: &mut Context<Self>,
    ) {
        let event_id = self
            .calendar_context_menu
            .read_with(cx, |view, _| view.event_id.clone());
        match action {
            CalendarMenuAction::OpenDetails => {
                let (anchor_x, anchor_y, sidebar_anchor, title) =
                    self.calendar_context_menu.read_with(cx, |view, _| {
                        (
                            view.anchor_x,
                            view.anchor_y,
                            view.sidebar_anchor,
                            view.event_title.clone(),
                        )
                    });
                self.open_calendar_event(
                    &event_id,
                    &title,
                    self.pending_calendar_context_date,
                    Some((anchor_x, anchor_y, sidebar_anchor)),
                    cx,
                )
            }
            CalendarMenuAction::Join => {
                if let Some(event) = self.find_calendar_event(&event_id, cx) {
                    self.handle_calendar(
                        CalendarIntent::JoinEvent {
                            event_id: event.event_id,
                            join_url: event.join_url,
                        },
                        cx,
                    );
                }
            }
            CalendarMenuAction::ShowAs(value) => Pin::new(&mut self.backend).mutate_calendar(
                "personal".into(),
                event_id,
                serde_json::json!({"showAs":value}).to_string(),
            ),
            CalendarMenuAction::Categorize(value) => {
                let events = parse_rows(&self.backend.rust().calendar_events_json);
                let mut categories = events
                    .iter()
                    .find(|event| value_string(event, &["id", "eventId"]) == event_id)
                    .map(|event| {
                        event
                            .get("categories")
                            .and_then(Value::as_array)
                            .map(|categories| {
                                categories
                                    .iter()
                                    .filter_map(Value::as_str)
                                    .map(str::to_owned)
                                    .collect::<Vec<_>>()
                            })
                            .unwrap_or_else(|| {
                                string(event, "category")
                                    .split(", ")
                                    .filter(|category| !category.is_empty())
                                    .map(str::to_owned)
                                    .collect()
                            })
                    })
                    .unwrap_or_default();
                if let Some(index) = categories.iter().position(|category| category == &value) {
                    categories.remove(index);
                } else {
                    categories.push(value);
                }
                Pin::new(&mut self.backend).mutate_calendar(
                    "personal".into(),
                    event_id,
                    serde_json::json!({"categories":categories}).to_string(),
                );
            }
            CalendarMenuAction::TogglePrivate(value) => Pin::new(&mut self.backend)
                .mutate_calendar(
                    "personal".into(),
                    event_id,
                    serde_json::json!({"sensitivity":if value {"private"} else {"normal"}})
                        .to_string(),
                ),
            CalendarMenuAction::DeleteOccurrence => self.request_calendar_delete(&event_id, cx),
            CalendarMenuAction::DeleteSeries => {
                if let Some(event) = self.find_calendar_event(&event_id, cx) {
                    let target = if event.series_master_id.is_empty() {
                        event.event_id
                    } else {
                        event.series_master_id
                    };
                    self.request_calendar_delete_target(target, event.title, cx);
                }
            }
            CalendarMenuAction::Duplicate => {
                let fallback_title =
                    crate::ui::i18n::tr(self.locale, "calls.meetingUntitled", "Untitled meeting");
                let copy_suffix =
                    crate::ui::i18n::tr(self.locale, "calendar-menu.copySuffix", " (copy)");
                Pin::new(&mut self.backend).mutate_calendar(
                    "duplicate".into(),
                    event_id,
                    serde_json::json!({
                        "fallbackTitle": fallback_title.to_string(),
                        "copySuffix": copy_suffix.to_string(),
                    })
                    .to_string(),
                );
            }
            CalendarMenuAction::ForwardEmail => {
                if let Some(event) = self.find_calendar_event(&event_id, cx) {
                    self.calendar_forward_dialog.update(cx, |view, cx| {
                        view.open(event.title, event.event_id);
                        cx.notify();
                    });
                }
            }
            CalendarMenuAction::SaveIcs => self.save_calendar_event_ics(&event_id, cx),
            CalendarMenuAction::Print => self.print_calendar_event(&event_id, cx),
            CalendarMenuAction::Dismiss => {}
        }
    }

    pub(super) fn schedule_meeting(&mut self, draft: ScheduleMeetingDraft) {
        let _profile =
            crate::dev_profiling::profile_scope("ui.app.root.calendar_handlers.schedule_meeting");
        let start = format!(
            "{}T{}:00",
            draft.start_date,
            if draft.all_day {
                "00:00"
            } else {
                draft.start_time.as_str()
            }
        );
        let end = format!(
            "{}T{}:00",
            draft.end_date,
            if draft.all_day {
                "00:00"
            } else {
                draft.end_time.as_str()
            }
        );
        let attendees = draft
            .guests
            .split(|ch| ch == ',' || ch == ';' || ch == '\n')
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(
                |address| serde_json::json!({"emailAddress":{"address":address},"type":"required"}),
            )
            .collect::<Vec<_>>();
        let mut payload = serde_json::json!({
            "subject": draft.title,
            "start": {"dateTime": start, "timeZone": "UTC"},
            "end": {"dateTime": end, "timeZone": "UTC"},
            "isAllDay": draft.all_day,
            "attendees": attendees,
            "transactionId": draft.transaction_id,
            "isReminderOn": draft.reminder_minutes >= 0,
            "reminderMinutesBeforeStart": draft.reminder_minutes.max(0),
            "showAs": draft.show_as,
            "sensitivity": if draft.is_private { "private" } else { "normal" },
            "location": {"displayName": draft.location},
            "body": {"contentType": "text", "content": draft.description},
        });
        payload["categories"] = if draft.category.is_empty() {
            serde_json::json!([])
        } else {
            serde_json::json!([draft.category])
        };
        if !draft.repeat_rule.is_empty() && draft.repeat_rule != "none" {
            let pattern = match draft.repeat_rule.as_str() {
                "daily" => serde_json::json!({"type": "daily", "interval": 1}),
                "weekly" => serde_json::json!({"type": "weekly", "interval": 1}),
                "monthly" => {
                    let day_of_month = draft
                        .start_date
                        .get(8..10)
                        .and_then(|day| day.parse::<u8>().ok())
                        .unwrap_or(1);
                    serde_json::json!({
                        "type": "absoluteMonthly",
                        "interval": 1,
                        "dayOfMonth": day_of_month,
                    })
                }
                _ => serde_json::json!({"type": "daily", "interval": 1}),
            };
            payload["recurrence"] = serde_json::json!({
                "pattern": pattern,
                "range": {"type": "noEnd", "startDate": draft.start_date},
            });
        }
        if draft.is_online_meeting {
            payload["isOnlineMeeting"] = serde_json::Value::Bool(true);
            payload["onlineMeetingProvider"] = serde_json::Value::String("teamsForBusiness".into());
        }
        let action = if draft.replace_event_id.is_empty() {
            "create"
        } else {
            if let Some(object) = payload.as_object_mut() {
                object.remove("attendees");
                object.remove("isOnlineMeeting");
                object.remove("onlineMeetingProvider");
                object.remove("transactionId");
            }
            "edit"
        };
        // CalendarEvent.description comes from Graph's bodyPreview, not the
        // full body. Replacing that partial preview would erase the generated
        // Teams join details from an existing online meeting.
        if action == "edit" && draft.is_online_meeting {
            if let Some(object) = payload.as_object_mut() {
                object.remove("body");
            }
        }
        Pin::new(&mut self.backend).mutate_calendar(
            action.into(),
            draft.replace_event_id,
            payload.to_string(),
        );
    }

    pub(super) fn begin_instant_meeting(&mut self, title: String, cx: &mut Context<Self>) {
        let _profile = crate::dev_profiling::profile_scope(
            "ui.app.root.calendar_handlers.begin_instant_meeting",
        );
        let request_id = uuid::Uuid::new_v4().to_string();
        let operation = format!(
            "prejoin-open-{}",
            crate::startup_trace::short_hash(&request_id)
        );
        let generation = crate::startup_trace::generation();
        if self.restore_meeting_prejoin(cx) {
            crate::startup_trace::meeting_event(
                "prejoin_flow",
                generation,
                &operation,
                "phase=request outcome=reused_existing_window",
            );
            return;
        }
        crate::startup_trace::meeting_event(
            "prejoin_flow",
            generation,
            &operation,
            "phase=prejoin_open outcome=ready create_deferred_until_join=true origin=calendar_meet_now",
        );
        let title = if title.trim().is_empty() {
            crate::ui::i18n::tr(self.locale, "calls.meetingUntitled", "Untitled meeting")
                .to_string()
        } else {
            title
        };
        self.meeting.update(cx, |view, cx| {
            let prejoin = view.prejoin();
            prejoin.update(cx, |prejoin, cx| {
                prejoin.reset_for_new_window();
                cx.notify();
            });
        });
        self.pending_meeting_action = None;
        self.meeting_join_url.clear();
        self.meeting_data_json = "{}".into();
        self.meeting.update(cx, |view, cx| {
            view.set_prejoin_data(cx, title.clone(), "");
            view.set_prejoin_create_on_join(cx, true);
            view.set_prejoin_join_status(cx, false, String::new());
            view.show_prejoin(cx);
        });
        self.open_meeting_prejoin_window(cx);
        crate::startup_trace::meeting_event(
            "prejoin_flow",
            generation,
            &operation,
            "phase=window_open_requested outcome=ok",
        );
        // Keep Meet Now local until the user has finished configuring devices
        // and confirms by pressing Join in the prejoin window.
    }

    pub(super) fn retry_prejoin_meeting(&mut self, origin: &str, cx: &mut Context<Self>) {
        if self.pending_meeting_action.is_some() {
            crate::startup_trace::meeting_event(
                "prejoin_flow",
                crate::startup_trace::generation(),
                "meeting-create-retry",
                "phase=retry outcome=ignored reason=meeting_request_in_flight",
            );
            let issue = crate::errors::ui_issue_json("meeting_request");
            self.meeting.update(cx, |view, cx| {
                view.set_prejoin_join_status(cx, false, issue);
            });
            return;
        }

        let title = self.meeting.read_with(cx, |view, cx| {
            let prejoin = view.prejoin();
            prejoin.read_with(cx, |prejoin, _| prejoin.meeting_title.clone())
        });
        let request_id = uuid::Uuid::new_v4().to_string();
        let operation = format!(
            "meeting-create-{}",
            crate::startup_trace::short_hash(&request_id)
        );
        crate::startup_trace::meeting_event(
            "prejoin_flow",
            crate::startup_trace::generation(),
            &operation,
            &format!("phase=request outcome=retry origin={origin}"),
        );
        self.pending_meeting_action = Some(PendingMeetingAction::Prejoin);
        self.meeting_join_url.clear();
        self.meeting_data_json = "{}".into();
        self.meeting.update(cx, |view, cx| {
            view.set_prejoin_join_status(cx, true, String::new());
            view.set_prejoin_data(cx, title.clone(), String::new());
            view.show_prejoin(cx);
        });
        self.meeting_audio_test_generation
            .fetch_add(1, Ordering::AcqRel);
        Pin::new(&mut self.backend).stop_meeting_camera_preview();
        Pin::new(&mut self.backend).create_instant_meeting(title, request_id);
    }

    pub(super) fn request_calendar_range(&mut self, direction: i32, cx: &mut Context<Self>) {
        let _profile = crate::dev_profiling::profile_scope(
            "ui.app.root.calendar_handlers.request_calendar_range",
        );
        self.request_calendar_range_with_force(direction, false, cx);
    }

    pub(super) fn request_calendar_range_with_force(
        &mut self,
        direction: i32,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        let page = self.calendar.read_with(cx, |view, _| {
            (
                view.view,
                view.display_date,
                view.today_date,
                view.month_offset,
                view.work_week_days(),
            )
        });
        let (view_kind, current_date, today_date, month_offset, work_week_days) = page;
        let date = if direction != 0 {
            match view_kind {
                CalendarViewKind::Month => add_months(current_date, direction),
                CalendarViewKind::Agenda => current_date + Duration::days(i64::from(direction) * 7),
                CalendarViewKind::Week | CalendarViewKind::WorkWeek => {
                    current_date + Duration::days(i64::from(direction) * 7)
                }
                CalendarViewKind::Day => current_date + Duration::days(i64::from(direction)),
                CalendarViewKind::Days(count) => {
                    current_date
                        + Duration::days(i64::from(count.clamp(1, 7)) * i64::from(direction))
                }
            }
        } else if view_kind == CalendarViewKind::Month {
            add_months(today_date, month_offset)
        } else {
            current_date
        };
        self.last_calendar_view = view_kind;
        self.last_calendar_date = date;
        self.calendar.update(cx, |view, cx| {
            view.set_loading(true);
            view.issue.clear();
            cx.notify();
        });
        // Qt calendarFirstDay(): es/fr start on Monday, every other locale on Sunday.
        let first_day_of_week = match self.locale.resolved() {
            Locale::Es | Locale::Fr => 1,
            _ => 0,
        };
        let (start, end) = calendar_bounds(view_kind, date, first_day_of_week, &work_week_days);
        Pin::new(&mut self.backend).load_calendar_range(start, end, force);
        Pin::new(&mut self.backend).load_calendar_categories();
        if force || !self.calendar_working_hours_loaded {
            self.calendar_working_hours_loaded = true;
            Pin::new(&mut self.backend).load_calendar_working_hours();
        }
    }

    pub(super) fn request_calendar_search(&mut self, query: &str) {
        let query = if query.trim().chars().count() >= 2 {
            query.to_owned()
        } else {
            String::new()
        };
        Pin::new(&mut self.backend).search_calendar_cache(query);
    }
}
