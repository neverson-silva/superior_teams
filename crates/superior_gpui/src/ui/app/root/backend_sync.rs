use super::*;
use crate::ui::i18n::localize_backend_text;
use std::collections::HashSet;

#[inline]
fn arc_str_changed(current: &Arc<str>, previous: &Arc<str>) -> bool {
    !Arc::ptr_eq(current, previous) && current.as_ref() != previous.as_ref()
}

#[inline]
fn sync_arc_str(target: &mut Arc<str>, source: &Arc<str>) {
    if !Arc::ptr_eq(target, source) {
        *target = Arc::clone(source);
    }
}

#[inline]
fn reuse_or_arc(previous: &Arc<str>, current: &str) -> Arc<str> {
    if previous.as_ref() == current {
        Arc::clone(previous)
    } else {
        match current {
            "" => crate::app_backend::shared_empty_str(),
            "[]" => crate::app_backend::shared_empty_array_json(),
            "{}" => crate::app_backend::shared_empty_object_json(),
            _ => Arc::from(current),
        }
    }
}

#[inline]
fn non_empty_str(value: &str) -> Option<String> {
    (!value.trim().is_empty()).then(|| value.to_owned())
}

impl AppRoot {
    pub(super) fn backend_snapshot(&self) -> BackendSnapshot {
        let rust = self.backend.rust();
        BackendSnapshot {
            startup_generation: rust.startup_generation.load(Ordering::Acquire),
            auth_state: rust.auth_state,
            auth_error_code: rust.auth_error_code,
            auth_url: Arc::clone(&rust.auth_url),
            reauth_required: rust.reauth_required,
            reauth_in_progress: rust.reauth_in_progress,
            teams_connectivity_banner_visible: rust.teams_connectivity_banner_visible,
            busy: rust.busy,
            startup_ready: rust.startup_ready,
            startup_stage: rust.startup_stage,
            startup_error: Arc::clone(&rust.startup_error),
            conversations_json: Arc::clone(&rust.conversations_json),
            hidden_chat_ids: Arc::clone(&rust.hidden_chat_ids),
            next_conversations_json: Arc::clone(&rust.next_conversations_json),
            chat_sync_updates_json: Arc::clone(&rust.chat_sync_updates_json),
            chat_unread_states_json: Arc::clone(&rust.chat_unread_states_json),
            sections_json: Arc::clone(&rust.chat_sections_json),
            chat_sections_saving: rust.chat_sections_saving,
            chat_sections_issue: Arc::clone(&rust.chat_sections_issue),
            messages_json: Arc::clone(&rust.messages_json),
            message_media_json: reuse_or_arc(
                &self.last_message_media_json,
                &rust.message_media_json,
            ),
            older_messages_json: Arc::clone(&rust.older_messages_json),
            newer_messages_json: Arc::clone(&rust.newer_messages_json),
            message_issue: reuse_or_arc(&self.last_message_issue, &rust.message_issue),
            message_send_result_json: Arc::clone(&rust.message_send_result_json),
            selected_chat_id: rust.selected_chat_id.clone(),
            has_more_chats: rust.has_more_chats,
            loading_more_chats: rust.loading_more_chats,
            has_more_older_messages: rust.has_more_older_messages,
            loading_older_messages: rust.loading_older_messages,
            has_more_newer_messages: rust.has_more_newer_messages,
            loading_newer_messages: rust.loading_newer_messages,
            message_sending: rust.message_sending,
            profile_json: Arc::clone(&rust.profile_json),
            account_presence_json: reuse_or_arc(
                &self.last_account_presence_json,
                &rust.account_presence_json,
            ),
            account_action_issue: Arc::clone(&rust.account_action_issue),
            account_action_busy: rust.account_action_busy,
            account_action_revision: rust.account_action_revision,
            chat_user_profile_json: Arc::clone(&rust.chat_user_profile_json),
            chat_user_profile_issue: Arc::clone(&rust.chat_user_profile_issue),
            profile_hover_details_json: Arc::clone(&rust.profile_hover_details_json),
            chat_members_json: Arc::clone(&rust.chat_members_json),
            calendar_events_json: Arc::clone(&rust.calendar_events_json),
            calendar_attendees_json: Arc::clone(&rust.calendar_attendees_json),
            calendar_activity_json: Arc::clone(&rust.calendar_activity_json),
            calendar_availability_json: Arc::clone(&rust.calendar_availability_json),
            calendar_today_key: Arc::clone(&rust.calendar_today_key),
            calendar_now: Arc::clone(&rust.calendar_now),
            calendar_issue: reuse_or_arc(&self.last_calendar_issue, &rust.calendar_issue),
            calendar_busy: rust.calendar_busy,
            calendar_categories_json: Arc::clone(&rust.calendar_categories_json),
            calendar_search_json: Arc::clone(&rust.calendar_search_json),
            calendar_revision: rust.calendar_action_revision,
            meeting_call_state: Arc::clone(&rust.meeting_call_state),
            meeting_call_request_id: rust.meeting_call_request_id.clone(),
            meeting_call_issue: Arc::clone(&rust.meeting_call_issue),
            meeting_call_roster_json: Arc::clone(&rust.meeting_call_roster_json),
            meeting_call_network_json: Arc::clone(&rust.meeting_call_network_json),
            meeting_call_busy: rust.meeting_call_busy,
            meeting_screen_share_active: rust.meeting_call_screen_share_active,
            meeting_microphone_enabled: rust.meeting_call_microphone_enabled,
            meeting_camera_enabled: rust.meeting_call_camera_enabled,
            meeting_video_frame: rust.meeting_call_video_frame.clone(),
            meeting_participant_video_frames: rust.meeting_call_participant_video_frames.clone(),
            meeting_camera_preview_state: Arc::clone(&rust.meeting_camera_preview_state),
            meeting_camera_preview_issue: Arc::clone(&rust.meeting_camera_preview_issue),
            meeting_camera_preview_image: rust.meeting_camera_preview_image.clone(),
            meeting_result_json: Arc::clone(&rust.meeting_result_json),
            meeting_issue: Arc::clone(&rust.meeting_issue),
            meeting_request_id: rust.meeting_request_id.clone(),
            meeting_generation: rust
                .meeting_generation
                .load(std::sync::atomic::Ordering::Acquire),
            meeting_busy: rust.meeting_busy,
            incoming_call_json: Arc::clone(&rust.incoming_call_json),
            live_meetings_json: Arc::clone(&rust.live_meetings_json),
            other_device_call_json: Arc::clone(&rust.other_device_call_json),
            calendar_reminder_json: Arc::clone(&rust.calendar_reminder_json),
            calendar_invalidation_revision: rust.calendar_invalidation_revision,
            typing_snapshot: Arc::clone(&rust.typing_snapshot),
            typing_revision: rust.typing_revision,
            chat_unread_count: rust.chat_unread_count,
            activity_unread_count: rust.activity_unread_count,
            rail_badges_revision: rust.rail_badges_revision,
        }
    }

    pub(super) fn compute_effective_chat_unread(
        &self,
        backend_chat_unread: usize,
        hidden_chat_ids: &HashSet<String>,
        cx: &gpui::App,
    ) -> usize {
        let mut count = backend_chat_unread as isize;
        let read_overrides = self.chat.read(cx).read_overrides();
        for (chat_id, override_unread) in read_overrides {
            if chat_id == crate::application::activity_badge::ACTIVITY_FEED_CONVERSATION_ID
                || hidden_chat_ids.contains(chat_id)
            {
                continue;
            }
            if let Some(chat) = self.chat_catalog.find(chat_id)
                && !chat.muted
            {
                let was_unread = !chat.unread.is_empty();
                let now_unread = !override_unread.is_empty();
                if was_unread && !now_unread {
                    count -= 1;
                } else if !was_unread && now_unread {
                    count += 1;
                }
            }
        }
        count.max(0) as usize
    }

    pub(super) fn sync_local_rail_badges(&mut self, cx: &mut Context<Self>) {
        let (auth_state, chat_unread, activity_unread, hidden_ids) = {
            let rust = self.backend.rust();
            (
                rust.auth_state,
                rust.chat_unread_count,
                rust.activity_unread_count,
                Arc::clone(&rust.hidden_chat_ids),
            )
        };
        let next_counts = if auth_state == AUTHENTICATED {
            (
                self.compute_effective_chat_unread(chat_unread, &hidden_ids, cx),
                activity_unread,
            )
        } else {
            (0, 0)
        };
        if next_counts != self.last_rail_unread_counts {
            self.last_rail_unread_counts = next_counts;
            self.rail.update(cx, |view, cx| {
                view.set_unread_counts(next_counts.0, next_counts.1, cx)
            });
        }
    }

    pub(super) fn sync_backend(&mut self, cx: &mut Context<Self>) {
        let sync_started = std::time::Instant::now();
        let trace_enabled = crate::startup_trace::enabled();
        let chrome_changed = self.last_chrome_synced != Some((self.theme, self.locale, self.page));
        let state = self.backend_snapshot();
        let session = (state.startup_generation, state.auth_state);
        let same_session = self.detached_chat_session == Some(session);
        self.sync_detached_chat_session(session, cx);
        let auth_state_changed = self.last_auth_state != state.auth_state;
        self.last_auth_state = state.auth_state;
        if auth_state_changed {
            self.reset_message_search(cx);
            if state.auth_state != AUTHENTICATED {
                self.message_attachment_preview_dialog
                    .update(cx, |view, cx| view.dismiss(cx));
                if self.meeting_prejoin_window.is_some()
                    || self.is_opening_window(WindowRole::MeetingPrejoin)
                {
                    self.handle_meeting(
                        MeetingViewAction::Prejoin(MeetingPrejoinAction::Cancel),
                        cx,
                    );
                }
            }
        }
        if self.splash_closing && (state.auth_state != AUTHENTICATED || !state.startup_ready) {
            self.splash_exit_generation = self.splash_exit_generation.wrapping_add(1);
            self.splash_closing = false;
        }
        self.screen = match state.auth_state {
            AUTH_ANONYMOUS | AUTH_ERROR => WindowScreen::Authentication,
            AUTHENTICATED if state.startup_ready && self.splash_finished => WindowScreen::Main,
            AUTH_CHECKING | AUTHENTICATED => WindowScreen::Splash,
            _ => WindowScreen::Authentication,
        };

        self.reauth_required = state.auth_state == AUTHENTICATED && state.reauth_required;
        self.reauth_in_progress = state.auth_state == AUTHENTICATED && state.reauth_in_progress;
        self.teams_connectivity_banner_visible =
            state.auth_state == AUTHENTICATED && state.teams_connectivity_banner_visible;

        let auth_url_changed = arc_str_changed(&state.auth_url, &self.last_auth_url);
        let theme = self.theme;
        let locale = self.locale;
        if state.auth_state == AUTHENTICATED {
            if auth_url_changed && !state.auth_url.is_empty() {
                self.open_login_browser_window(state.auth_url.to_string(), cx);
            }
        } else {
            let auth_ui_key = (
                state.auth_error_code,
                state.busy,
                Arc::clone(&state.startup_error),
                Arc::clone(&state.auth_url),
            );
            if self.last_auth_ui_key.as_ref() != Some(&auth_ui_key) {
                self.last_auth_ui_key = Some(auth_ui_key);
                self.auth.update(cx, |view, cx| {
                    view.auth_error_code = state.auth_error_code;
                    view.set_startup_state(
                        state.busy,
                        state.auth_error_code,
                        non_empty_str(&state.startup_error),
                        cx,
                    );
                    if auth_url_changed {
                        view.set_auth_url(non_empty_str(&state.auth_url), cx);
                    }
                });
            }
        }
        if auth_url_changed {
            sync_arc_str(&mut self.last_auth_url, &state.auth_url);
        }
        if state.auth_url.is_empty() {
            self.close_login_browser_window(cx);
        }
        let active_splash = state.auth_state == AUTHENTICATED;
        let splash_stage = state.startup_stage.max(0) as usize;
        let splash_closing = self.splash_closing;
        let splash_state = (
            active_splash,
            state.startup_ready,
            splash_stage,
            splash_closing,
        );
        if self.last_splash_state != Some(splash_state) {
            self.splash.update(cx, |view, cx| {
                view.set_state(
                    active_splash,
                    state.startup_ready,
                    splash_stage,
                    splash_closing,
                    cx,
                )
            });
            self.last_splash_state = Some(splash_state);
        }

        match state.auth_state {
            AUTH_ANONYMOUS | AUTH_ERROR => {
                self.cancel_window_open(WindowRole::Main);
                if auth_state_changed || self.authentication_window.is_none() {
                    self.open_authentication_window(cx);
                }
            }
            AUTHENTICATED => {
                if auth_state_changed {
                    self.close_authentication_window(cx);
                }
                if state.startup_ready && self.splash_finished {
                    if !self.main_window_presented {
                        self.open_main_window(cx);
                    }
                    if self.main_window_presented {
                        self.close_startup_splash_window(cx);
                    }
                } else {
                    self.open_startup_splash_window(cx);
                }
            }
            _ => {}
        }

        if arc_str_changed(
            &state.calendar_reminder_json,
            &self.last_calendar_reminder_json,
        ) {
            sync_arc_str(
                &mut self.last_calendar_reminder_json,
                &state.calendar_reminder_json,
            );
            if let Ok(value) = serde_json::from_str::<Value>(&state.calendar_reminder_json) {
                let title = string(&value, "title");
                if !title.is_empty() {
                    self.service_notice = Some(format!("Lembrete de reunião: {title}"));
                }
            }
        }
        if state.calendar_invalidation_revision != self.last_calendar_invalidation_revision {
            self.last_calendar_invalidation_revision = state.calendar_invalidation_revision;
        }
        if arc_str_changed(&state.incoming_call_json, &self.last_incoming_call_json) {
            sync_arc_str(&mut self.last_incoming_call_json, &state.incoming_call_json);
            self.active_incoming_call = if state.incoming_call_json.trim().is_empty() {
                None
            } else {
                serde_json::from_str::<Value>(&state.incoming_call_json)
                    .ok()
                    .map(|value| crate::ui::meeting::IncomingCallToastData {
                        call_id: string(&value, "callId"),
                        caller_name: string(&value, "callerName"),
                        subject: string(&value, "subject"),
                        is_group_or_meeting: value
                            .get("isGroupOrMeeting")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                        has_video_offer: value
                            .get("hasVideoOffer")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                        thread_id: value
                            .get("threadId")
                            .and_then(Value::as_str)
                            .filter(|s| !s.trim().is_empty())
                            .map(str::to_owned),
                    })
            };
        }
        if arc_str_changed(
            &state.other_device_call_json,
            &self.last_other_device_call_json,
        ) {
            sync_arc_str(
                &mut self.last_other_device_call_json,
                &state.other_device_call_json,
            );
            self.active_other_device_call = if state.other_device_call_json.trim().is_empty() {
                None
            } else {
                serde_json::from_str::<crate::application::other_device_call::OtherDeviceCall>(
                    &state.other_device_call_json,
                )
                .ok()
            };
        }
        if arc_str_changed(&state.live_meetings_json, &self.last_live_meetings_json) {
            sync_arc_str(&mut self.last_live_meetings_json, &state.live_meetings_json);
            self.active_live_meetings = serde_json::from_str::<
                Vec<crate::application::live_meeting_monitor::LiveMeetingInfo>,
            >(&state.live_meetings_json)
            .unwrap_or_default();
            let live_threads: HashSet<String> = self
                .active_live_meetings
                .iter()
                .map(|m| m.thread_id.clone())
                .collect();
            let live_for_chat = self.active_live_meetings.clone();
            self.calendar.update(cx, |view, cx| {
                view.set_live_meeting_threads(live_threads, cx)
            });
            self.chat
                .update(cx, |view, cx| view.set_live_meetings(live_for_chat, cx));
        }

        if arc_str_changed(&state.meeting_result_json, &self.last_meeting_result_json)
            || arc_str_changed(&state.meeting_issue, &self.last_meeting_issue)
        {
            let operation = if state.meeting_request_id.is_empty() {
                "meeting-ui-no-request".to_owned()
            } else {
                format!(
                    "meeting-create-{}",
                    crate::startup_trace::short_hash(&state.meeting_request_id)
                )
            };
            let pending_action = match self.pending_meeting_action.as_ref() {
                Some(PendingMeetingAction::Prejoin) => "prejoin",
                Some(PendingMeetingAction::JoinAfterCreate { .. }) => "join_after_create",
                Some(PendingMeetingAction::ShareLink) => "share_link",
                None => "none",
            };
            let outcome = if !state.meeting_result_json.is_empty() {
                "success"
            } else if !state.meeting_issue.is_empty() {
                "error"
            } else if state.meeting_busy {
                "pending"
            } else {
                "empty"
            };
            let issue_key = serde_json::from_str::<Value>(&state.meeting_issue)
                .ok()
                .and_then(|value| value.get("key").and_then(Value::as_str).map(str::to_owned))
                .unwrap_or_else(|| "none".to_owned());
            crate::startup_trace::meeting_event(
                "meeting_flow",
                state.meeting_generation,
                &operation,
                &format!(
                    "phase=ui_snapshot outcome={outcome} pending_action={pending_action} busy={} result_present={} issue_present={} issue_key={issue_key}",
                    state.meeting_busy,
                    !state.meeting_result_json.is_empty(),
                    !state.meeting_issue.is_empty(),
                ),
            );
            if !state.meeting_result_json.is_empty() {
                let result: Value =
                    serde_json::from_str(&state.meeting_result_json).unwrap_or(Value::Null);
                match self.pending_meeting_action.take() {
                    Some(PendingMeetingAction::ShareLink) => {
                        let url = string(&result, "joinUrl");
                        self.quick_meeting_dialog.update(cx, |view, cx| {
                            view.set_share_result(url, String::new());
                            cx.notify();
                        });
                    }
                    Some(PendingMeetingAction::Prejoin) => {
                        self.meeting_join_url = string(&result, "joinUrl");
                        self.meeting_data_json = result
                            .get("meetingData")
                            .map(Value::to_string)
                            .unwrap_or_else(|| "{}".into());
                        let title = string(&result, "title");
                        let title = if title.is_empty() {
                            "Reunião instantânea".to_owned()
                        } else {
                            title
                        };
                        if let Some(handle) = self.meeting_prejoin_window {
                            let window_title = self.meeting_prejoin_title(&title);
                            let _ = handle.update(cx, |_, window, _| {
                                window.set_window_title(&window_title);
                            });
                        }
                        let url = self.meeting_join_url.clone();
                        self.meeting.update(cx, |view, cx| {
                            view.set_prejoin_join_status(cx, false, String::new());
                            view.set_prejoin_data(cx, title, url);
                            view.set_prejoin_create_on_join(cx, false);
                            view.show_prejoin(cx);
                        });
                    }
                    Some(PendingMeetingAction::JoinAfterCreate {
                        camera_enabled,
                        microphone_enabled,
                        audio_mode,
                    }) => {
                        self.meeting_join_url = string(&result, "joinUrl");
                        if self.meeting_join_url.trim().is_empty() {
                            crate::startup_trace::meeting_event(
                                "meeting_flow",
                                state.meeting_generation,
                                &operation,
                                "phase=join_url_validation outcome=error error_code=meeting_join_url_missing",
                            );
                            self.meeting.update(cx, |view, cx| {
                                view.set_prejoin_join_status(
                                    cx,
                                    false,
                                    crate::errors::ui_issue_json_retryable("meeting_request"),
                                );
                            });
                        } else {
                            self.meeting_data_json = result
                                .get("meetingData")
                                .map(Value::to_string)
                                .unwrap_or_else(|| "{}".into());
                            let title = string(&result, "title");
                            let title = if title.is_empty() {
                                "Reunião instantânea".to_owned()
                            } else {
                                title
                            };
                            if let Some(handle) = self.meeting_prejoin_window {
                                let window_title = self.meeting_prejoin_title(&title);
                                let _ = handle.update(cx, |_, window, _| {
                                    window.set_window_title(&window_title);
                                });
                            }
                            let url = self.meeting_join_url.clone();
                            self.meeting.update(cx, |view, cx| {
                                view.set_prejoin_data(cx, title, url);
                                view.set_prejoin_create_on_join(cx, false);
                                view.set_prejoin_join_status(cx, true, String::new());
                                view.set_invite_on_join(true);
                            });
                            self.handle_meeting(
                                MeetingViewAction::Prejoin(MeetingPrejoinAction::Join {
                                    camera_enabled,
                                    microphone_enabled,
                                    audio_mode,
                                }),
                                cx,
                            );
                        }
                    }
                    None => {}
                }
            } else if !state.meeting_issue.is_empty() {
                let issue = state.meeting_issue.as_ref().to_owned();
                match self.pending_meeting_action.take() {
                    Some(PendingMeetingAction::ShareLink) => {
                        self.quick_meeting_dialog.update(cx, |view, cx| {
                            view.set_share_result(String::new(), issue);
                            cx.notify();
                        })
                    }
                    Some(PendingMeetingAction::Prejoin) => self.meeting.update(cx, |view, cx| {
                        crate::startup_trace::meeting_event(
                            "meeting_flow",
                            state.meeting_generation,
                            &operation,
                            &format!("phase=prejoin_error_displayed issue_key={issue_key}"),
                        );
                        view.set_prejoin_join_status(cx, false, issue);
                    }),
                    Some(PendingMeetingAction::JoinAfterCreate { .. }) => {
                        self.meeting.update(cx, |view, cx| {
                            crate::startup_trace::meeting_event(
                                "meeting_flow",
                                state.meeting_generation,
                                &operation,
                                &format!(
                                    "phase=prejoin_create_error_displayed issue_key={issue_key}"
                                ),
                            );
                            view.set_prejoin_join_status(cx, false, issue);
                            view.show_prejoin(cx);
                        });
                    }
                    None => {}
                };
            }
            sync_arc_str(
                &mut self.last_meeting_result_json,
                &state.meeting_result_json,
            );
            sync_arc_str(&mut self.last_meeting_issue, &state.meeting_issue);
        }
        let meeting_live_key = (
            Arc::clone(&state.meeting_call_state),
            Arc::clone(&state.meeting_call_issue),
            Arc::clone(&state.meeting_call_roster_json),
            Arc::clone(&state.meeting_call_network_json),
            state.meeting_microphone_enabled,
            state.meeting_camera_enabled,
            state.meeting_screen_share_active,
            state.meeting_busy,
            Arc::clone(&state.meeting_issue),
            state.meeting_call_request_id.clone(),
            state.meeting_call_busy,
        );
        if self.last_meeting_live_key.as_ref() != Some(&meeting_live_key) {
            self.last_meeting_live_key = Some(meeting_live_key);
            let pending_join_matches = self.pending_meeting_join.as_deref()
                == Some(state.meeting_call_request_id.as_str());
            let enter_live =
                pending_join_matches && state.meeting_call_state.as_ref() == "connected";
            let join_failed = pending_join_matches
                && matches!(
                    state.meeting_call_state.as_ref(),
                    "failed" | "ended" | "idle"
                );
            if enter_live {
                self.pending_meeting_join = None;
                // Initialize the live view first, then apply the confirmed
                // state and roster in this same UI update before opening it.
                self.meeting.update(cx, |view, cx| view.show_live(cx));
            } else if join_failed {
                self.pending_meeting_join = None;
            }
            let participants = if &*state.meeting_call_roster_json == "{\"participants\":{}}" {
                Vec::new()
            } else {
                project_meeting_participants(
                    &state.meeting_call_roster_json,
                    &self.chat_profile_cache,
                )
            };
            let network = project_meeting_network(&state.meeting_call_network_json);
            self.meeting.update(cx, |view, cx| {
                view.set_live_state(
                    cx,
                    state.meeting_call_state.as_ref(),
                    state.meeting_call_issue.as_ref(),
                    participants,
                    state.meeting_microphone_enabled,
                    state.meeting_camera_enabled,
                    state.meeting_screen_share_active,
                );
                view.set_live_network_stats(cx, network);
                if pending_join_matches {
                    let issue = if join_failed && state.meeting_call_issue.is_empty() {
                        crate::errors::ui_issue_json("meeting_request")
                    } else {
                        state.meeting_call_issue.to_string()
                    };
                    view.set_prejoin_join_status(cx, !enter_live && !join_failed, issue);
                }
            });
            if enter_live {
                crate::startup_trace::meeting_event(
                    "prejoin_transition",
                    crate::startup_trace::generation(),
                    &format!(
                        "meeting-join-{}",
                        crate::startup_trace::short_hash(&state.meeting_call_request_id)
                    ),
                    "phase=live_ready call_state=connected",
                );
                self.finish_meeting_prejoin(cx);
            } else if join_failed {
                let is_prejoin = self.meeting.read_with(cx, |view, _| {
                    view.screen == crate::ui::meeting::MeetingScreen::Prejoin
                });
                if is_prejoin {
                    self.resume_prejoin_camera(cx);
                }
            }
        }
        let meeting_video_frame_id = state.meeting_video_frame.as_ref().map(|image| image.id.0);
        if meeting_video_frame_id != self.last_meeting_video_frame_id {
            let frame = state.meeting_video_frame.clone();
            self.meeting.update(cx, |view, cx| {
                let live = view.live();
                live.update(cx, |view, cx| {
                    view.set_remote_screen_image(frame);
                    cx.notify();
                });
            });
            self.last_meeting_video_frame_id = meeting_video_frame_id;
        }
        let participant_video_frame_ids = state
            .meeting_participant_video_frames
            .iter()
            .map(|(participant_id, image)| (participant_id.clone(), image.id.0))
            .collect::<HashMap<_, _>>();
        if participant_video_frame_ids != self.last_meeting_participant_video_frame_ids {
            let frames = state.meeting_participant_video_frames.clone();
            self.meeting.update(cx, |view, cx| {
                view.set_live_participant_video_frames(cx, frames)
            });
            self.last_meeting_participant_video_frame_ids = participant_video_frame_ids;
        }
        let camera_preview_state = match state.meeting_camera_preview_state.as_ref() {
            "requesting" => CameraPreviewState::Requesting,
            "ready" => CameraPreviewState::Ready,
            "error" => CameraPreviewState::Error,
            _ => CameraPreviewState::Off,
        };
        let prejoin_camera_key = (
            Arc::clone(&state.meeting_camera_preview_state),
            Arc::clone(&state.meeting_camera_preview_issue),
        );
        let prejoin_camera_status_changed =
            self.last_prejoin_camera_key.as_ref() != Some(&prejoin_camera_key);
        let camera_preview_image_id = state
            .meeting_camera_preview_image
            .as_ref()
            .map(|image| image.id.0);
        let camera_preview_image_changed =
            camera_preview_image_id != self.last_meeting_camera_preview_image_id;
        if prejoin_camera_status_changed || camera_preview_image_changed {
            self.last_prejoin_camera_key = Some(prejoin_camera_key);
            let previous_camera_state = self
                .meeting
                .read_with(cx, |view, cx| view.prejoin().read(cx).camera_state);
            self.meeting.update(cx, |view, cx| {
                if prejoin_camera_status_changed {
                    view.set_prejoin_camera_status(
                        cx,
                        camera_preview_state,
                        state.meeting_camera_preview_issue.as_ref(),
                    );
                }
                if camera_preview_image_changed {
                    let prejoin = view.prejoin();
                    let image = state.meeting_camera_preview_image.clone();
                    prejoin.update(cx, |view, cx| {
                        view.set_camera_preview_image(image);
                        cx.notify();
                    });
                }
            });
            if camera_preview_state == CameraPreviewState::Error
                && previous_camera_state != CameraPreviewState::Error
            {
                self.refresh_prejoin_devices(cx);
            }
            self.last_meeting_camera_preview_image_id = camera_preview_image_id;
        }

        let catalog_changed =
            arc_str_changed(&state.conversations_json, &self.last_conversations_json);
        let next_page_changed = arc_str_changed(
            &state.next_conversations_json,
            &self.last_next_conversations_json,
        );
        let sync_updates_changed = arc_str_changed(
            &state.chat_sync_updates_json,
            &self.last_chat_sync_updates_json,
        );
        let unread_updates_changed = arc_str_changed(
            &state.chat_unread_states_json,
            &self.last_chat_unread_states_json,
        );
        let sections_changed = arc_str_changed(&state.sections_json, &self.last_sections_json);
        let catalog_rows_changed =
            catalog_changed || next_page_changed || sync_updates_changed || unread_updates_changed;
        let operation = if trace_enabled {
            crate::startup_trace::next_operation("ui-state")
        } else {
            String::new()
        };
        if trace_enabled && catalog_changed {
            crate::startup_trace::row_update(
                "state_updated",
                state.startup_generation,
                &crate::startup_trace::next_operation("catalog-state"),
                "backend_conversation_snapshot",
                &self.last_conversations_json,
                &state.conversations_json,
            );
        }
        if trace_enabled && next_page_changed {
            crate::startup_trace::event(
                "chat_page_received",
                state.startup_generation,
                &crate::startup_trace::next_operation("catalog-page-state"),
                &format!(
                    "page_count={} existing_extra_count={}",
                    crate::startup_trace::row_count(&state.next_conversations_json),
                    self.chat_catalog.extra_len()
                ),
            );
        }
        // Consume every avatar delta in this UI batch. Several visible rows
        // can finish loading together and each has a different set of photos.
        let backend = Pin::new(&mut self.backend).rust_mut();
        let profile_updates = std::mem::take(&mut backend.chat_profile_updates);
        let message_reaction_updates = std::mem::take(&mut backend.message_reaction_updates);
        let presence_updates = std::mem::take(&mut backend.chat_presence_updates);
        let custom_avatar_updates = std::mem::take(&mut backend.chat_custom_avatar_updates);
        let avatar_rosters = std::mem::take(&mut backend.chat_avatar_roster_updates)
            .into_iter()
            .filter_map(|value| serde_json::from_str::<Value>(&value).ok())
            .filter(|roster| roster.get("chatId").is_some())
            .collect::<Vec<_>>();
        let chat_avatar_members_changed =
            !avatar_rosters.is_empty() && state.auth_state == AUTHENTICATED;
        let mut refreshed_read_states = HashSet::new();
        let catalog_started = std::time::Instant::now();
        let head_us = catalog_started.duration_since(sync_started).as_micros() as u64;
        let mut catalog_deltas_cleared = false;
        if state.auth_state != AUTHENTICATED {
            catalog_deltas_cleared = self.chat_catalog.clear_non_base();
            if catalog_changed {
                self.chat_catalog
                    .replace_base(state.conversations_json.as_ref());
            }
        } else {
            if catalog_changed {
                // Keep pages already loaded from the same account catalog.
                // The base snapshot can refresh independently (for example
                // when section hydration completes), so retain rows it does
                // not contain. Drop rows now covered by the new snapshot to
                // avoid holding duplicate summary models after catalog preload.
                self.chat_catalog.replace_base_preserving_selection(
                    state.conversations_json.as_ref(),
                    same_session.then_some(state.selected_chat_id.as_str()),
                );
            }
            if next_page_changed {
                self.chat_catalog
                    .append_page(state.next_conversations_json.as_ref());
            }
            if sync_updates_changed {
                // AppWindow.qml applies catalog sync and explicit unread
                // deltas in their arrival order. An older delta must not
                // cover the unread value in a new realtime row.
                self.chat_catalog.apply_sync_updates(
                    state.chat_sync_updates_json.as_ref(),
                    &mut refreshed_read_states,
                );
            }
            if unread_updates_changed {
                self.chat_catalog.apply_unread_updates(
                    state.chat_unread_states_json.as_ref(),
                    &mut refreshed_read_states,
                );
            }
        }
        let mut avatar_catalog_changed = false;
        if chat_avatar_members_changed {
            for roster in &avatar_rosters {
                avatar_catalog_changed |= self.chat_catalog.apply_avatar_roster(roster);
            }
        }
        let catalog_us = catalog_started.elapsed().as_micros() as u64;
        if trace_enabled && sections_changed {
            let (section_count, favorite_members, conversation_members, custom_members) =
                crate::startup_trace::section_counts(&state.sections_json);
            crate::startup_trace::event(
                "sections_observed",
                state.startup_generation,
                &crate::startup_trace::next_operation("section-state"),
                &format!(
                    "section_count={section_count} favorite_members={favorite_members} conversation_members={conversation_members} custom_members={custom_members}"
                ),
            );
        }
        let catalog_rows_changed =
            catalog_rows_changed || catalog_deltas_cleared || avatar_catalog_changed;
        let hidden_chats_changed = !Arc::ptr_eq(&state.hidden_chat_ids, &self.last_hidden_chat_ids);
        let catalog_projection_needed =
            catalog_rows_changed || sections_changed || hidden_chats_changed;
        if catalog_projection_needed {
            if sections_changed {
                self.projected_sections = project_sections(state.sections_json.as_ref());
            }
            self.last_projected_counts = (self.chat_catalog.len(), self.projected_sections.len());
            if trace_enabled {
                crate::startup_trace::event(
                    "section_grouping_completed",
                    state.startup_generation,
                    &operation,
                    &format!(
                        "catalog_count={} grouped_model_count={} section_count={}",
                        self.chat_catalog.len(),
                        self.chat_catalog.len(),
                        self.projected_sections.len()
                    ),
                );
            }
        }
        let catalog_projection = catalog_rows_changed.then(|| self.chat_catalog.models().to_vec());
        let section_projection = sections_changed.then(|| self.projected_sections.clone());
        // The backend restores the saved chat by ID. A partial catalog can
        // arrive before that row, so only choose a default for an empty selection.
        let selected_is_hidden = state.hidden_chat_ids.contains(&state.selected_chat_id)
            || self
                .chat_catalog
                .find(&state.selected_chat_id)
                .is_some_and(|chat| chat.provider_hidden);
        let auto_selected_chat_id = if state.auth_state == AUTHENTICATED
            && state.startup_ready
            && (state.selected_chat_id.is_empty() || selected_is_hidden)
            && !self.chat.read(cx).selected_chat_id().starts_with("local:")
        {
            first_sectioned_chat_id(
                self.chat_catalog.models(),
                &self.projected_sections,
                &state.hidden_chat_ids,
            )
        } else {
            None
        };
        // Apply the restored selection to this snapshot and preserve its unread state.
        let effective_selected_chat_id = auto_selected_chat_id
            .as_deref()
            .unwrap_or(if selected_is_hidden {
                ""
            } else {
                &state.selected_chat_id
            })
            .to_owned();
        if let Some(chat_id) = auto_selected_chat_id {
            Pin::new(&mut self.backend).restore_chat_selection(chat_id);
        }
        let messages_changed = arc_str_changed(&state.messages_json, &self.last_messages_json)
            || state.selected_chat_id != self.last_messages_selected_chat_id;
        let media_changed =
            arc_str_changed(&state.message_media_json, &self.last_message_media_json);
        let messages_started = std::time::Instant::now();
        let messages = if messages_changed {
            project_messages(&state.messages_json)
        } else {
            Vec::new()
        };
        let message_count = messages.len();
        let messages_us = messages_started.elapsed().as_micros() as u64;
        let show_chat_previews = self.show_chat_previews;
        let current_profile: Value =
            serde_json::from_str(&state.profile_json).unwrap_or(Value::Null);
        let current_user_profile_changed =
            arc_str_changed(&state.profile_json, &self.last_profile_json);
        let chat_profiles_changed = !profile_updates.is_empty();
        let chat_presence_updates_changed = !presence_updates.is_empty();
        let chat_custom_avatars_changed = !custom_avatar_updates.is_empty();
        let chat_auth_state_changed = self.last_chat_auth_state != state.auth_state;
        let current_user_id = value_string(&current_profile, &["id", "userId"]);
        let current_user_name = value_string(
            &current_profile,
            &["displayName", "userPrincipalName", "mail"],
        );
        let account_id = if state.auth_state == AUTHENTICATED {
            normalized_chat_user_id(&current_user_id)
        } else {
            String::new()
        };
        let avatar_account_ready = !account_id.is_empty();
        let avatar_account_changed = self.chat_profile_cache.set_account(account_id);
        let mut current_user_photo_changed = avatar_account_changed;
        let mut profile_entries_evicted = false;
        if avatar_account_ready {
            for update in &profile_updates {
                profile_entries_evicted |= self.chat_profile_cache.merge(update, false);
            }
            for update in &presence_updates {
                profile_entries_evicted |= self.chat_profile_cache.merge(update, true);
            }
            if chat_custom_avatars_changed || chat_avatar_members_changed {
                self.chat_profile_cache
                    .merge_custom_photos(&custom_avatar_updates, &avatar_rosters);
            }
            current_user_photo_changed |= self
                .chat_profile_cache
                .set_current_photo(&self.backend.rust().current_user_photo);
        }
        drop((
            profile_updates,
            presence_updates,
            custom_avatar_updates,
            avatar_rosters,
        ));
        if (chat_profiles_changed || current_user_photo_changed)
            && state.meeting_call_state.as_ref() == "connected"
        {
            let participants = project_meeting_participants(
                &state.meeting_call_roster_json,
                &self.chat_profile_cache,
            );
            self.meeting
                .update(cx, |view, cx| view.set_live_participants(cx, participants));
        }
        let current_user_photo = self.chat_profile_cache.current_photo().cloned();
        self.last_chat_auth_state = state.auth_state;
        let current_user_presence = self
            .chat_profile_cache
            .presence(&current_user_id)
            .to_owned();
        let updates_touch_avatar_fields = sync_updates_changed
            && [
                "\"membersJson\"",
                "\"profileId\"",
                "\"avatarPhotoRef\"",
                "\"hasCustomAvatar\"",
                "\"avatarPhotoMetadataKnown\"",
            ]
            .into_iter()
            .any(|field| state.chat_sync_updates_json.contains(field));
        let structural_avatar_changed = catalog_changed
            || next_page_changed
            || sections_changed
            || chat_profiles_changed
            || chat_custom_avatars_changed
            || chat_avatar_members_changed
            || current_user_photo_changed
            || chat_auth_state_changed
            || profile_entries_evicted
            || updates_touch_avatar_fields;
        let avatar_started = std::time::Instant::now();
        let next_avatar_data = if structural_avatar_changed {
            Some(if avatar_account_ready {
                self.chat_catalog
                    .project_avatar_data(&self.projected_sections, &self.chat_profile_cache)
            } else {
                HashMap::new()
            })
        } else {
            None
        };
        let mut avatar_row_count = next_avatar_data.as_ref().map_or(0, HashMap::len);
        if !structural_avatar_changed && avatar_account_ready && chat_presence_updates_changed {
            let account_id = self.chat_profile_cache.account_id();
            let profiles = &self.chat_profile_cache;
            avatar_row_count = self.chat.update(cx, |view, cx| {
                view.patch_avatar_presence(
                    account_id,
                    |id| profiles.presence(id),
                    |id| profiles.last_seen_at(id),
                    cx,
                )
            });
        }
        let avatar_us = avatar_started.elapsed().as_micros() as u64;
        if avatar_account_changed || chat_auth_state_changed {
            crate::ui::chat::clear_avatar_images();
            crate::ui::chat::drain_evicted_avatar_images(cx);
            self.calendar_event_dialog.update(cx, |view, cx| {
                view.event.attendee_photos.clear();
                cx.notify();
            });
            self.active_chat_profile_id.clear();
            self.profile_dialog.update(cx, |view, cx| {
                view.photo = None;
                view.visible = false;
                cx.notify();
            });
        }
        let members = if self.pending_members_chat_id == state.selected_chat_id
            && &*state.chat_members_json != "[]"
        {
            project_chat_members(&state.chat_members_json)
        } else {
            Vec::new()
        };
        let older_messages_changed =
            arc_str_changed(&state.older_messages_json, &self.last_older_messages_json);
        let newer_messages_changed =
            arc_str_changed(&state.newer_messages_json, &self.last_newer_messages_json);
        let send_result_changed = arc_str_changed(
            &state.message_send_result_json,
            &self.last_message_send_result_json,
        );
        let message_issue = non_empty(format_backend_issue(self.locale, &state.message_issue));
        if trace_enabled && messages_changed {
            crate::startup_trace::event(
                "message_timeline_hydrated",
                state.startup_generation,
                &crate::startup_trace::next_operation("timeline-state"),
                &format!(
                    "message_count={} has_more_older={} selected_chat_present={}",
                    message_count,
                    state.has_more_older_messages,
                    !state.selected_chat_id.is_empty()
                ),
            );
        }
        let message_issue_changed = arc_str_changed(&state.message_issue, &self.last_message_issue)
            || self.last_message_issue_locale != Some(self.locale);
        // A enumeração de imagens protegidas reconstrói um MessageContentView
        // por mensagem: só faz sentido quando a lista de mensagens muda.
        let protected_image_requests = if state.auth_state == AUTHENTICATED && messages_changed {
            messages
                .iter()
                .flat_map(|message| {
                    crate::ui::chat::MessageContentView {
                        theme: self.theme,
                        locale: self.locale,
                        body: message.body.clone(),
                        message_id: message.id.clone(),
                        content_json: message.content_json.clone(),
                        outgoing: message.mine,
                        attachment_names: Vec::new(),
                        quote: None,
                        edited: false,
                        format_bold_markdown: false,
                    }
                    .protected_image_requests(&state.selected_chat_id)
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let logical_item_count = self.last_projected_counts.0;
        let chat_current_user_id = current_user_id.clone();
        let chat_current_user_name = current_user_name.clone();
        let typing_changed = state.typing_revision != self.last_typing_revision
            || (chat_auth_state_changed && state.auth_state != AUTHENTICATED)
            || avatar_account_changed;
        self.last_typing_revision = state.typing_revision;
        let next_typing_snapshot = typing_changed.then(|| {
            if state.auth_state == AUTHENTICATED {
                Arc::clone(&state.typing_snapshot)
            } else {
                Arc::new(HashMap::new())
            }
        });
        let chat_update_started = std::time::Instant::now();
        let chat_meta_key = (
            (
                state.auth_state,
                effective_selected_chat_id.clone(),
                state.loading_older_messages,
                state.has_more_older_messages,
                state.loading_newer_messages,
                state.has_more_newer_messages,
                show_chat_previews,
            ),
            (
                state.chat_sections_saving,
                Arc::clone(&state.chat_sections_issue),
                state.busy && &*state.conversations_json == "[]",
                Arc::clone(&state.startup_error),
                state.has_more_chats,
                state.loading_more_chats,
            ),
        );
        let chat_meta_changed = self.last_chat_meta_key.as_ref() != Some(&chat_meta_key);
        let chat_dirty = chat_meta_changed
            || catalog_projection_needed
            || chat_auth_state_changed
            || unread_updates_changed
            || !refreshed_read_states.is_empty()
            || media_changed
            || messages_changed
            || (older_messages_changed && &*state.older_messages_json != "[]")
            || (newer_messages_changed && &*state.newer_messages_json != "[]")
            || message_issue_changed
            || send_result_changed
            || !message_reaction_updates.is_empty()
            || !members.is_empty()
            || next_avatar_data.is_some()
            || current_user_profile_changed;
        self.last_chat_meta_key = Some(chat_meta_key);
        if chat_dirty || typing_changed {
            self.chat.update(cx, |view, cx| {
                let mut should_notify = chat_dirty;
                if chat_dirty {
                    view.reconcile_chat_read_overrides(
                        state.auth_state != AUTHENTICATED || catalog_changed,
                        &refreshed_read_states,
                    );
                    if catalog_projection_needed {
                        view.set_catalog_projection(
                            catalog_projection,
                            section_projection,
                            Arc::clone(&state.hidden_chat_ids),
                        );
                    }
                    view.set_authenticated(state.auth_state == AUTHENTICATED);
                    if media_changed {
                        view.set_message_media_json(
                            state.message_media_json.as_ref().to_owned(),
                            cx,
                        );
                    }
                    let selected_chat_id = view.selected_chat_id();
                    if selected_chat_id != effective_selected_chat_id
                        && !selected_chat_id.starts_with("local:")
                    {
                        view.set_selected_chat(non_empty(effective_selected_chat_id.clone()));
                    }
                    if messages_changed {
                        view.merge_backend_messages(
                            &state.selected_chat_id,
                            messages,
                            state.has_more_older_messages,
                            state.has_more_newer_messages,
                            cx,
                        );
                    }
                    if older_messages_changed && &*state.older_messages_json != "[]" {
                        view.append_older_messages(
                            &state.selected_chat_id,
                            project_messages(&state.older_messages_json),
                            state.has_more_older_messages,
                            cx,
                        );
                    }
                    if newer_messages_changed && &*state.newer_messages_json != "[]" {
                        view.append_newer_messages(
                            &state.selected_chat_id,
                            project_messages(&state.newer_messages_json),
                            state.has_more_newer_messages,
                            cx,
                        );
                    }
                    view.set_message_pagination_state(
                        state.loading_older_messages,
                        state.has_more_older_messages,
                        state.loading_newer_messages,
                        state.has_more_newer_messages,
                        message_issue.is_none(),
                        cx,
                    );
                    if message_issue_changed {
                        view.set_message_issue(message_issue.clone(), cx);
                    }
                    if send_result_changed {
                        if let Ok(result) =
                            serde_json::from_str::<Value>(&state.message_send_result_json)
                        {
                            let client_message_id = string(&result, "clientMessageId");
                            if !client_message_id.is_empty() {
                                let message = result
                                    .get("message")
                                    .filter(|message| !message.is_null())
                                    .and_then(|message| {
                                        serde_json::to_string(&vec![message.clone()]).ok()
                                    })
                                    .and_then(|json| project_messages(&json).into_iter().next());
                                view.reconcile_message_send_result(&client_message_id, message, cx);
                            }
                        }
                    }
                    for result_json in &message_reaction_updates {
                        let Ok(result) = serde_json::from_str::<Value>(result_json) else {
                            continue;
                        };
                        let chat_id = string(&result, "chatId");
                        let message_id = string(&result, "messageId");
                        let reaction_type = string(&result, "reactionType");
                        let revision = result
                            .get("revision")
                            .and_then(Value::as_u64)
                            .unwrap_or_default();
                        let message = result
                            .get("message")
                            .filter(|message| !message.is_null())
                            .and_then(|message| serde_json::to_string(&vec![message.clone()]).ok())
                            .and_then(|json| project_messages(&json).into_iter().next());
                        let issue = string(&result, "issue");
                        let issue = (!issue.trim().is_empty())
                            .then(|| format_backend_issue(locale, &issue));
                        view.apply_message_reaction_result(
                            &chat_id,
                            &message_id,
                            &reaction_type,
                            revision,
                            message,
                            issue,
                            cx,
                        );
                    }
                    view.set_members(members);
                    view.set_show_previews(show_chat_previews);
                    if let Some(avatar_data) = next_avatar_data {
                        view.replace_chat_avatar_data(
                            avatar_data,
                            avatar_account_changed || chat_auth_state_changed,
                            cx,
                        );
                    }
                    if current_user_profile_changed {
                        view.set_current_user_profile(
                            chat_current_user_id,
                            chat_current_user_name,
                            cx,
                        );
                    }
                    view.set_section_manager_state(
                        state.chat_sections_saving,
                        non_empty_str(&state.chat_sections_issue),
                    );
                    view.set_loading(state.busy && &*state.conversations_json == "[]");
                    view.set_issue(non_empty_str(&state.startup_error));
                    view.set_chat_catalog_state(state.has_more_chats, state.loading_more_chats, cx);
                }
                if let Some(typing_snapshot) = next_typing_snapshot.as_ref() {
                    should_notify |= view.set_typing_state(Arc::clone(typing_snapshot), cx);
                }
                if should_notify {
                    cx.notify();
                }
            });
        }
        let chat_update_us = chat_update_started.elapsed().as_micros() as u64;
        let tail_a_started = std::time::Instant::now();
        if trace_enabled && (catalog_projection_needed || messages_changed) {
            crate::startup_trace::event(
                "render_invalidated",
                state.startup_generation,
                &operation,
                &format!(
                    "logical_item_count={logical_item_count} message_count={message_count} catalog_changed={catalog_changed} sections_changed={sections_changed}",
                ),
            );
        }
        if trace_enabled && (messages_changed || older_messages_changed || newer_messages_changed) {
            let (timeline_rows, timeline_bytes) = self.chat.read(cx).message_window_memory();
            crate::startup_trace::event(
                "message_window_memory",
                state.startup_generation,
                &operation,
                &format!("timeline_rows={timeline_rows} estimated_timeline_bytes={timeline_bytes}"),
            );
        }
        if media_changed {
            self.message_attachment_preview_dialog
                .update(cx, |view, cx| {
                    view.set_message_media_json(&state.message_media_json, cx);
                });
        }
        if state.auth_state == AUTHENTICATED && messages_changed {
            for request in protected_image_requests {
                Pin::new(&mut self.backend).load_message_image(
                    request.chat_id,
                    request.message_id,
                    request.source_kind,
                    request.source_value,
                );
            }
        }
        if arc_str_changed(&state.chat_sections_issue, &self.last_chat_sections_issue)
            && !state.chat_sections_issue.is_empty()
        {
            self.open_service_info(format_backend_issue(locale, &state.chat_sections_issue), cx);
        }
        sync_arc_str(
            &mut self.last_chat_sections_issue,
            &state.chat_sections_issue,
        );
        sync_arc_str(&mut self.last_conversations_json, &state.conversations_json);
        self.last_hidden_chat_ids = Arc::clone(&state.hidden_chat_ids);
        sync_arc_str(&mut self.last_sections_json, &state.sections_json);
        let empty_array = crate::app_backend::shared_empty_array_json();
        {
            let backend = Pin::new(&mut self.backend).rust_mut();
            if sync_updates_changed {
                backend.chat_sync_updates_json = Arc::clone(&empty_array);
            }
            if next_page_changed {
                backend.next_conversations_json = Arc::clone(&empty_array);
            }
            if unread_updates_changed {
                backend.chat_unread_states_json = Arc::clone(&empty_array);
            }
            if older_messages_changed {
                backend.older_messages_json = Arc::clone(&empty_array);
            }
            if newer_messages_changed {
                backend.newer_messages_json = Arc::clone(&empty_array);
            }
        }
        sync_arc_str(&mut self.last_chat_sync_updates_json, &empty_array);
        sync_arc_str(&mut self.last_next_conversations_json, &empty_array);
        sync_arc_str(&mut self.last_chat_unread_states_json, &empty_array);
        sync_arc_str(&mut self.last_messages_json, &state.messages_json);
        sync_arc_str(&mut self.last_message_media_json, &state.message_media_json);
        if self.last_messages_selected_chat_id != state.selected_chat_id {
            self.last_messages_selected_chat_id
                .clone_from(&state.selected_chat_id);
        }
        sync_arc_str(&mut self.last_older_messages_json, &empty_array);
        sync_arc_str(&mut self.last_newer_messages_json, &empty_array);
        sync_arc_str(&mut self.last_message_issue, &state.message_issue);
        self.last_message_issue_locale = Some(self.locale);
        sync_arc_str(
            &mut self.last_message_send_result_json,
            &state.message_send_result_json,
        );
        if chrome_changed || media_changed || typing_changed {
            for (chat_id, entry) in &self.detached_chat_windows {
                let update_media = media_changed && chat_id == &state.selected_chat_id;
                let typing_text = typing_changed.then(|| {
                    let chat_view = self.chat.read(cx);
                    chat_view.typing_preview_for_chat_id(chat_id)
                });
                if chrome_changed || update_media || typing_text.is_some() {
                    let _ = entry.handle.update(cx, |view, _, cx| {
                        if chrome_changed {
                            view.set_theme_locale(self.theme, self.locale, cx);
                            cx.notify();
                        }
                        if update_media {
                            view.set_message_media_json(
                                state.message_media_json.as_ref().to_owned(),
                                cx,
                            );
                        }
                        if let Some(typing_text) = typing_text.clone() {
                            view.set_typing_preview(typing_text, cx);
                        }
                    });
                }
            }
        }

        let tail_a_us = tail_a_started.elapsed().as_micros() as u64;
        let tail_b_started = std::time::Instant::now();
        let events_changed =
            arc_str_changed(&state.calendar_events_json, &self.last_calendar_events);
        let date =
            parse_date(&state.calendar_today_key).unwrap_or_else(|| Local::now().date_naive());
        let events = if events_changed || !self.pending_calendar_search_event_id.is_empty() {
            project_calendar_events(&state.calendar_events_json)
        } else {
            Vec::new()
        };
        let pending_search_event = if self.pending_calendar_search_event_id.is_empty() {
            None
        } else {
            events
                .iter()
                .find(|event| event.event_id == self.pending_calendar_search_event_id)
                .cloned()
        };
        let categories_changed = arc_str_changed(
            &state.calendar_categories_json,
            &self.last_calendar_categories_json,
        );
        let categories = if categories_changed {
            project_categories(&state.calendar_categories_json)
        } else {
            Vec::new()
        };
        let calendar_sync_key = (
            date,
            Arc::clone(&state.calendar_now),
            Arc::clone(&state.calendar_issue),
            state.calendar_busy,
        );
        if events_changed
            || categories_changed
            || self.last_calendar_sync_key.as_ref() != Some(&calendar_sync_key)
        {
            self.last_calendar_sync_key = Some(calendar_sync_key);
            self.calendar.update(cx, |view, cx| {
                if events_changed {
                    view.set_events(events);
                }
                view.set_today(date);
                view.set_current_time(state.calendar_now.as_ref());
                view.set_error(format_backend_issue(locale, &state.calendar_issue));
                view.set_loading(state.calendar_busy);
                if categories_changed {
                    view.set_categories(categories.clone());
                }
                cx.notify();
            });
        }
        if categories_changed {
            self.calendar_context_menu.update(cx, |view, cx| {
                view.set_categories(categories);
                cx.notify();
            });
            sync_arc_str(
                &mut self.last_calendar_categories_json,
                &state.calendar_categories_json,
            );
        }
        if let Some(event) = pending_search_event {
            let event_id = event.event_id.clone();
            let title = event.title.clone();
            Pin::new(&mut self.backend).load_calendar_attendees(event_id.clone());
            self.open_calendar_event(&event_id, &title, Some(event.event_date), None, cx);
            self.pending_calendar_search_event_id.clear();
        }
        if state.calendar_revision != self.last_calendar_revision {
            if self.last_calendar_revision >= 0 {
                self.schedule_dialog.update(cx, |view, cx| {
                    if view.saving {
                        view.finish_save_success();
                        cx.notify();
                    }
                });
            }
            // Qt `AppWindow.qml::onCalendarActionRevisionChanged` calls
            // `refreshCalendar(true)`: reload the current period with force,
            // only on the Calendar page while authenticated.
            if self.last_calendar_revision >= 0
                && self.page == NavigationTarget::Calendar
                && state.auth_state == AUTHENTICATED
            {
                self.request_calendar_range_with_force(0, true, cx);
            }
            self.last_calendar_revision = state.calendar_revision;
        }
        sync_arc_str(&mut self.last_calendar_events, &state.calendar_events_json);
        if arc_str_changed(
            &state.calendar_attendees_json,
            &self.last_calendar_attendees,
        ) {
            if avatar_account_ready {
                self.apply_calendar_attendees(&state.calendar_attendees_json, cx);
            }
            sync_arc_str(
                &mut self.last_calendar_attendees,
                &state.calendar_attendees_json,
            );
        }
        if arc_str_changed(&state.calendar_activity_json, &self.last_calendar_activity) {
            self.apply_calendar_activity(&state.calendar_activity_json, cx);
            sync_arc_str(
                &mut self.last_calendar_activity,
                &state.calendar_activity_json,
            );
        }
        if arc_str_changed(
            &state.calendar_availability_json,
            &self.last_calendar_availability,
        ) {
            self.apply_calendar_availability(&state.calendar_availability_json, cx);
            sync_arc_str(
                &mut self.last_calendar_availability,
                &state.calendar_availability_json,
            );
        }
        if arc_str_changed(&state.calendar_issue, &self.last_calendar_issue) {
            let issue = format_backend_issue(locale, &state.calendar_issue);
            if !issue.is_empty() {
                self.open_service_info(issue.clone(), cx);
            }
            self.schedule_dialog.update(cx, |view, cx| {
                if view.saving && !issue.is_empty() {
                    view.set_save_issue(issue.clone());
                    cx.notify();
                }
            });
            self.calendar_activity_dialog.update(cx, |view, cx| {
                if view.loading && !issue.is_empty() {
                    view.loading = false;
                    view.issue = issue.clone();
                    cx.notify();
                }
            });
            sync_arc_str(&mut self.last_calendar_issue, &state.calendar_issue);
        }
        let tail_b_us = tail_b_started.elapsed().as_micros() as u64;
        let tail_c_started = std::time::Instant::now();
        if chrome_changed {
            self.teams.update(cx, |view, cx| {
                view.set_theme(theme, locale, cx);
                cx.notify();
            });
            self.team_members_dialog.update(cx, |view, cx| {
                view.theme = theme;
                view.locale = locale;
                cx.notify();
            });
            self.team_settings_dialog.update(cx, |view, cx| {
                view.theme = theme;
                view.locale = locale;
                cx.notify();
            });
            self.team_tags_dialog.update(cx, |view, cx| {
                view.theme = theme;
                view.locale = locale;
                cx.notify();
            });
            self.calendar.update(cx, |view, cx| {
                view.theme = theme;
                view.locale = locale;
                cx.notify();
            });
            let page = self.page;
            self.rail.update(cx, |view, cx| {
                view.theme = theme;
                view.locale = locale;
                view.current_page = page;
                cx.notify();
            });
        }
        let next_rail_counts = if state.auth_state == AUTHENTICATED {
            (
                self.compute_effective_chat_unread(
                    state.chat_unread_count,
                    &state.hidden_chat_ids,
                    cx,
                ),
                state.activity_unread_count,
            )
        } else {
            (0, 0)
        };
        if next_rail_counts != self.last_rail_unread_counts {
            self.last_rail_unread_counts = next_rail_counts;
            self.rail.update(cx, |view, cx| {
                view.set_unread_counts(next_rail_counts.0, next_rail_counts.1, cx)
            });
        }
        let profile_changed = current_user_profile_changed;
        let photo = current_user_photo.as_deref().unwrap_or("");
        if chrome_changed || current_user_profile_changed || current_user_photo_changed {
            self.meeting.update(cx, |view, cx| {
                view.set_theme_locale(theme, locale, cx);
                view.set_prejoin_authenticated_user(
                    cx,
                    current_user_id.clone(),
                    current_user_name.clone(),
                    photo.to_owned(),
                );
            });
        }
        let top_bar_key = (
            theme,
            locale,
            current_user_id.clone(),
            current_user_name.clone(),
            current_user_presence.clone(),
            state.auth_state,
            photo.to_owned(),
        );
        if self.last_top_bar_key.as_ref() != Some(&top_bar_key) {
            self.last_top_bar_key = Some(top_bar_key);
            self.top_bar.update(cx, |view, cx| {
                view.theme = theme;
                view.locale = locale;
                if profile_changed {
                    view.set_user(current_user_name.clone(), current_user_presence.clone(), cx);
                }
                view.set_presence_state(current_user_presence.clone(), cx);
                let signed_in = state.auth_state == AUTHENTICATED;
                view.set_presence_visible(
                    signed_in && !string(&current_profile, "id").trim().is_empty(),
                    cx,
                );
                if current_user_photo_changed || chat_auth_state_changed {
                    view.set_user_photo(photo, cx);
                }
                cx.notify();
            });
        }
        let signed_in = state.auth_state == AUTHENTICATED;
        let account_state: Value =
            serde_json::from_str(&state.account_presence_json).unwrap_or(Value::Null);
        let account_email = value_string(&current_profile, &["mail", "userPrincipalName"]);
        let account_status_message = string(&account_state, "statusMessage");
        let action_revision_changed =
            state.account_action_revision != self.last_account_action_revision;
        let account_changed = chat_auth_state_changed
            || current_user_profile_changed
            || current_user_photo_changed
            || arc_str_changed(
                &state.account_presence_json,
                &self.last_account_presence_json,
            )
            || arc_str_changed(&state.account_action_issue, &self.last_account_action_issue)
            || state.account_action_busy != self.last_account_action_busy
            || action_revision_changed;
        let completed_page = action_revision_changed
            .then(|| self.account_action_page.take())
            .flatten();
        self.last_account_action_revision = state.account_action_revision;
        sync_arc_str(
            &mut self.last_account_action_issue,
            &state.account_action_issue,
        );
        self.last_account_action_busy = state.account_action_busy;
        sync_arc_str(
            &mut self.last_account_presence_json,
            &state.account_presence_json,
        );
        let account_presence_changed = current_user_presence != self.last_account_menu_presence;
        if chrome_changed || account_changed || account_presence_changed || completed_page.is_some()
        {
            self.last_account_menu_presence
                .clone_from(&current_user_presence);
            self.account_menu.update(cx, |view, cx| {
                view.set_theme_locale(theme, locale, cx);
                view.set_presence(&current_user_presence, cx);
                view.set_busy(state.account_action_busy, cx);
                view.set_issue(
                    localize_backend_text(locale, &state.account_action_issue).to_string(),
                    cx,
                );
                if account_changed {
                    view.set_account(
                        current_user_name.clone(),
                        account_email,
                        if signed_in { photo } else { "" },
                        account_status_message,
                        signed_in,
                        cx,
                    );
                    cx.notify();
                }
                match completed_page {
                    Some(AccountMenuPage::StatusMessage) => view.mark_saved(cx),
                    Some(_) => view.close(cx),
                    None => {}
                }
            });
        }
        if completed_page == Some(AccountMenuPage::WorkLocation) {
            self.account_profile_open = false;
        }
        sync_arc_str(&mut self.last_profile_json, &state.profile_json);
        if profile_changed || chrome_changed {
            self.profile_dialog.update(cx, |view, cx| {
                view.theme = theme;
                view.locale = locale;
                if profile_changed {
                    view.display_name = value_string(
                        &current_profile,
                        &["displayName", "userPrincipalName", "mail"],
                    );
                    view.initials = initials(&view.display_name);
                    view.email = value_string(&current_profile, &["mail", "userPrincipalName"]);
                    view.department = value_string(&current_profile, &["department", "jobTitle"]);
                    view.issue = None;
                    view.loading = false;
                }
                cx.notify();
            });
        }
        if chrome_changed {
            self.about_dialog.update(cx, |view, cx| {
                view.set_theme_locale(theme, locale);
                cx.notify();
            });
            self.message_attachment_preview_dialog
                .update(cx, |view, cx| {
                    view.set_theme_locale(theme, locale);
                    cx.notify();
                });
        }
        let chat_profile_changed =
            arc_str_changed(&state.chat_user_profile_json, &self.last_chat_profile_json)
                || arc_str_changed(
                    &state.chat_user_profile_issue,
                    &self.last_chat_profile_issue,
                );
        if avatar_account_ready && chat_profile_changed && !self.active_chat_profile_id.is_empty() {
            let chat_profile: Value =
                serde_json::from_str(&state.chat_user_profile_json).unwrap_or(Value::Null);
            let response_id = string(&chat_profile, "id");
            let normalized_response_id = normalized_chat_user_id(&response_id);
            let normalized_active_id = normalized_chat_user_id(&self.active_chat_profile_id);
            if normalized_response_id == normalized_active_id {
                self.profile_dialog.update(cx, |view, cx| {
                    let response_display_name = value_string(&chat_profile, &["displayName"]);
                    if !response_display_name.is_empty() {
                        view.display_name = response_display_name;
                    }
                    view.initials = initials(&view.display_name);
                    let chat_title = value_string(&chat_profile, &["chatTitle"]);
                    view.chat_title = if chat_title.is_empty() {
                        view.display_name.clone()
                    } else {
                        chat_title
                    };
                    view.photo = non_empty(value_string(&chat_profile, &["photo"]));
                    view.presence = value_string(&chat_profile, &["presence"]);
                    view.dialog_presence_text =
                        value_string(&chat_profile, &["dialogPresenceText"]);
                    view.email = value_string(&chat_profile, &["mail", "userPrincipalName"]);
                    view.department = value_string(&chat_profile, &["department"]);
                    view.job_title = value_string(&chat_profile, &["jobTitle"]);
                    view.loading = false;
                    view.issue = non_empty_str(&state.chat_user_profile_issue);
                    cx.notify();
                });
            } else if !state.chat_user_profile_issue.is_empty() {
                self.profile_dialog.update(cx, |view, cx| {
                    view.loading = false;
                    view.issue = non_empty_str(&state.chat_user_profile_issue);
                    cx.notify();
                });
            }
        }
        sync_arc_str(
            &mut self.last_chat_profile_json,
            &state.chat_user_profile_json,
        );
        sync_arc_str(
            &mut self.last_chat_profile_issue,
            &state.chat_user_profile_issue,
        );
        if arc_str_changed(
            &state.profile_hover_details_json,
            &self.last_profile_hover_details_json,
        ) {
            let details =
                serde_json::from_str(&state.profile_hover_details_json).unwrap_or(Value::Null);
            self.chat
                .update(cx, |view, cx| view.set_profile_hover_details(details, cx));
        }
        sync_arc_str(
            &mut self.last_profile_hover_details_json,
            &state.profile_hover_details_json,
        );
        if chrome_changed {
            crate::ui::assets::drain_evicted_tinted_images(cx);
            self.auth.update(cx, |view, cx| {
                view.theme = theme;
                view.locale = locale;
                cx.notify();
            });
            self.splash.update(cx, |view, cx| {
                view.theme = theme;
                view.locale = locale;
                cx.notify();
            });
            self.search.update(cx, |view, cx| {
                view.theme = theme;
                view.locale = locale;
                cx.notify();
            });
        }
        let search_query = self.search.read_with(cx, |view, _| view.query.clone());
        let calendar_search_changed =
            arc_str_changed(&state.calendar_search_json, &self.last_calendar_search_json);
        let search_inputs_changed = catalog_projection_needed
            || calendar_search_changed
            || search_query != self.last_search_query;
        if search_inputs_changed {
            self.last_search_query = search_query;
            sync_arc_str(
                &mut self.last_calendar_search_json,
                &state.calendar_search_json,
            );
        }
        if catalog_changed || chrome_changed {
            self.search_flyout.update(cx, |view, cx| {
                view.theme = theme;
                view.locale = locale;
                let recent_conversations = self
                    .chat_catalog
                    .models()
                    .iter()
                    .take(3)
                    .enumerate()
                    .map(|(index, conversation)| ConversationSearchResult {
                        index,
                        title: conversation.title.clone(),
                        preview: conversation.preview.clone(),
                        date: conversation.time.clone(),
                        group: conversation.group,
                    })
                    .collect();
                view.set_suggestions(fixture_search_people(), recent_conversations, cx);
            });
        }
        if chrome_changed {
            self.directory_person_dialog.update(cx, |view, _| {
                view.set_theme_locale(theme, locale);
            });
            self.calendar_event_dialog.update(cx, |view, cx| {
                view.theme = theme;
                view.locale = locale;
                cx.notify();
            });
            self.calendar_context_menu.update(cx, |view, cx| {
                view.theme = theme;
                view.locale = locale;
                cx.notify();
            });
            self.calendar_activity_dialog.update(cx, |view, cx| {
                view.theme = theme;
                view.locale = locale;
                cx.notify();
            });
            self.calendar_forward_dialog.update(cx, |view, cx| {
                view.theme = theme;
                view.locale = locale;
                cx.notify();
            });
            self.schedule_dialog.update(cx, |view, cx| {
                view.theme = theme;
                view.locale = locale;
                cx.notify();
            });
        }
        if chrome_changed || current_user_profile_changed {
            self.quick_meeting_dialog.update(cx, |view, cx| {
                view.theme = theme;
                view.locale = locale;
                view.set_current_user_name(current_user_name.clone());
                cx.notify();
            });
        }
        let locale_code = self.locale_preference.clone();
        let show_chat_previews = self.show_chat_previews;
        let theme_choice = match theme.variant {
            ThemeVariant::Dark => "dark",
            ThemeVariant::Light => "light",
            ThemeVariant::Classic => "classic",
            ThemeVariant::HighContrast => "highContrast",
            ThemeVariant::System => "system",
        }
        .to_owned();
        if chrome_changed || current_user_profile_changed || auth_state_changed {
            self.settings.update(cx, |view, cx| {
                view.theme = theme;
                view.locale = locale;
                view.set_preferences(locale_code, theme_choice, show_chat_previews, cx);
                view.set_chat_previews_enabled(show_chat_previews, cx);
                view.set_account_state(
                    value_string(&current_profile, &["displayName", "userPrincipalName"]),
                    value_string(&current_profile, &["mail", "userPrincipalName"]),
                    match state.auth_state {
                        AUTHENTICATED => {
                            tr(locale, "settings.connected", "Sessão ativa").to_string()
                        }
                        AUTH_CHECKING => {
                            tr(locale, "settings.checking", "Verificando sessão").to_string()
                        }
                        _ => tr(locale, "settings.disconnected", "Desconectado").to_string(),
                    },
                    String::new(),
                    cx,
                );
            });
        }
        self.last_chrome_synced = Some((theme, locale, self.page));
        if self.search_results_visible && search_inputs_changed {
            self.update_search_results(cx);
        }
        let tail_c_us = tail_c_started.elapsed().as_micros() as u64;
        if trace_enabled {
            let (profiles, known_presence, photo_bytes) = self.chat_profile_cache.metrics();
            let why: String = [
                (catalog_changed, 'c'),
                (next_page_changed, 'n'),
                (sync_updates_changed, 's'),
                (unread_updates_changed, 'u'),
                (sections_changed, 'S'),
                (messages_changed, 'm'),
                (older_messages_changed, 'o'),
                (newer_messages_changed, 'w'),
                (send_result_changed, 'r'),
                (chat_profiles_changed, 'p'),
                (chat_presence_updates_changed, 'P'),
                (typing_changed, 'T'),
                (current_user_photo_changed, 'h'),
                (media_changed, 'M'),
            ]
            .into_iter()
            .filter_map(|(changed, label)| changed.then_some(label))
            .collect();
            crate::startup_trace::event(
                "sync_backend_completed",
                state.startup_generation,
                &crate::startup_trace::next_operation("sync-backend"),
                &format!(
                    "duration_us={} messages_us={messages_us} avatar_us={avatar_us} catalog_us={catalog_us} chat_update_us={chat_update_us} head_us={head_us} tail_a_us={tail_a_us} tail_b_us={tail_b_us} tail_c_us={tail_c_us} why={why} conversations={} messages={} cached_profiles={profiles} known_presence={known_presence} photo_bytes={photo_bytes} avatar_rows={avatar_row_count}",
                    sync_started.elapsed().as_micros(),
                    self.chat_catalog.len(),
                    message_count,
                ),
            );
        }
    }

    pub(super) fn update_search_results(&mut self, cx: &mut Context<Self>) {
        let events =
            project_calendar_search_results(&self.backend.rust().calendar_search_json, self.locale);
        self.search.update(cx, |view, cx| {
            let query = view.query.trim().to_lowercase();
            let results = SearchResults {
                messages: std::mem::take(&mut view.results.messages),
                people: fixture_search_people(),
                conversations: self
                    .chat_catalog
                    .models()
                    .iter()
                    .enumerate()
                    .filter(|item| {
                        query.is_empty()
                            || format!("{} {}", item.1.title, item.1.preview)
                                .to_lowercase()
                                .contains(&query)
                    })
                    .map(|(index, item)| ConversationSearchResult {
                        index,
                        title: item.title.clone(),
                        preview: item.preview.clone(),
                        date: item.time.clone(),
                        group: item.group,
                    })
                    .collect(),
                teams: fixture_search_teams(),
                channels: fixture_search_channels(),
                files: fixture_search_files(),
                events: events
                    .iter()
                    .filter(|item| {
                        query.is_empty()
                            || item.title.to_lowercase().contains(&query)
                            || item.people.to_lowercase().contains(&query)
                    })
                    .cloned()
                    .collect(),
            };
            view.set_results(results, cx);
        });
    }
}
