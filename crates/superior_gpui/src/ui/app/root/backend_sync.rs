use super::*;
use std::collections::HashSet;

impl AppRoot {
    pub(super) fn start_visible_chat_sync_timer(&mut self, cx: &mut Context<Self>) {
        if self.chat_sync_timer_started {
            return;
        }
        self.chat_sync_timer_started = true;
        cx.spawn(
            async move |root: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(10))
                    .await;
                if root
                    .update(cx, |root, cx| {
                        root.sync_visible_chat_now();
                        root.refresh_calendar_if_due(cx);
                    })
                    .is_err()
                {
                    break;
                }
            },
        )
        .detach();
    }

    pub(super) fn sync_visible_chat_now(&mut self) {
        if !self.main_window_active
            || self.screen != WindowScreen::Main
            || self.page != NavigationTarget::Chat
        {
            return;
        }
        let (auth_state, selected_chat_id) = {
            let backend = self.backend.rust();
            (backend.auth_state, backend.selected_chat_id.clone())
        };
        if auth_state != AUTHENTICATED || selected_chat_id.is_empty() {
            return;
        }
        Pin::new(&mut self.backend).sync_visible_chat(selected_chat_id);
    }

    pub(super) fn refresh_calendar_if_due(&mut self, cx: &mut Context<Self>) {
        let auth_state = self.backend.rust().auth_state;
        let calendar_visible = self.screen == WindowScreen::Main
            && self.page == NavigationTarget::Calendar
            && auth_state == AUTHENTICATED;
        if !calendar_visible {
            self.calendar_refresh_started_at = None;
            return;
        }
        let now = std::time::Instant::now();
        let Some(started_at) = self.calendar_refresh_started_at else {
            self.calendar_refresh_started_at = Some(now);
            return;
        };
        if now.duration_since(started_at) >= std::time::Duration::from_secs(300) {
            self.request_calendar_range(0, cx);
            self.calendar_refresh_started_at = Some(now);
        }
    }

    pub(super) fn backend_snapshot(&self) -> BackendSnapshot {
        let rust = self.backend.rust();
        BackendSnapshot {
            auth_state: rust.auth_state,
            auth_error_code: rust.auth_error_code,
            auth_url: rust.auth_url.clone(),
            busy: rust.busy,
            startup_ready: rust.startup_ready,
            startup_stage: rust.startup_stage,
            startup_error: rust.startup_error.clone(),
            conversations_json: rust.conversations_json.clone(),
            next_conversations_json: rust.next_conversations_json.clone(),
            chat_sync_updates_json: rust.chat_sync_updates_json.clone(),
            chat_presence_updates_json: rust.chat_presence_updates_json.clone(),
            chat_unread_states_json: rust.chat_unread_states_json.clone(),
            sections_json: rust.chat_sections_json.clone(),
            chat_sections_saving: rust.chat_sections_saving,
            chat_sections_issue: rust.chat_sections_issue.clone(),
            messages_json: rust.messages_json.clone(),
            message_media_json: rust.message_media_json.clone(),
            older_messages_json: rust.older_messages_json.clone(),
            newer_messages_json: rust.newer_messages_json.clone(),
            message_issue: rust.message_issue.clone(),
            message_send_result_json: rust.message_send_result_json.clone(),
            selected_chat_id: rust.selected_chat_id.clone(),
            has_more_chats: rust.has_more_chats,
            loading_more_chats: rust.loading_more_chats,
            has_more_older_messages: rust.has_more_older_messages,
            loading_older_messages: rust.loading_older_messages,
            has_more_newer_messages: rust.has_more_newer_messages,
            loading_newer_messages: rust.loading_newer_messages,
            message_sending: rust.message_sending,
            profile_json: rust.profile_json.clone(),
            chat_profiles_json: rust.chat_profiles_json.clone(),
            chat_custom_avatars_json: rust.chat_custom_avatars_json.clone(),
            chat_avatar_members_json: rust.chat_avatar_members_json.clone(),
            chat_user_profile_json: rust.chat_user_profile_json.clone(),
            chat_user_profile_issue: rust.chat_user_profile_issue.clone(),
            chat_members_json: rust.chat_members_json.clone(),
            calendar_events_json: rust.calendar_events_json.clone(),
            calendar_attendees_json: rust.calendar_attendees_json.clone(),
            calendar_activity_json: rust.calendar_activity_json.clone(),
            calendar_availability_json: rust.calendar_availability_json.clone(),
            calendar_today_key: rust.calendar_today_key.clone(),
            calendar_now: rust.calendar_now.clone(),
            calendar_issue: rust.calendar_issue.clone(),
            calendar_busy: rust.calendar_busy,
            calendar_categories_json: rust.calendar_categories_json.clone(),
            calendar_search_json: rust.calendar_search_json.clone(),
            calendar_revision: rust.calendar_action_revision,
            meeting_call_state: rust.meeting_call_state.clone(),
            meeting_call_issue: rust.meeting_call_issue.clone(),
            meeting_call_roster_json: rust.meeting_call_roster_json.clone(),
            meeting_call_network_json: rust.meeting_call_network_json.clone(),
            meeting_call_busy: rust.meeting_call_busy,
            meeting_screen_share_active: rust.meeting_call_screen_share_active,
            meeting_microphone_enabled: rust.meeting_call_microphone_enabled,
            meeting_video_frame: rust.meeting_call_video_frame.clone(),
            meeting_camera_preview_state: rust.meeting_camera_preview_state.clone(),
            meeting_camera_preview_issue: rust.meeting_camera_preview_issue.clone(),
            meeting_camera_preview_image: rust.meeting_camera_preview_image.clone(),
            current_user_photo: rust.current_user_photo.clone(),
            meeting_result_json: rust.meeting_result_json.clone(),
            meeting_issue: rust.meeting_issue.clone(),
            meeting_busy: rust.meeting_busy,
        }
    }

    pub(super) fn sync_backend(&mut self, cx: &mut Context<Self>) {
        let state = self.backend_snapshot();
        let auth_state_changed = self.last_auth_state != state.auth_state;
        self.last_auth_state = state.auth_state;
        if self.splash_closing && (state.auth_state != AUTHENTICATED || !state.startup_ready) {
            self.splash_exit_generation = self.splash_exit_generation.wrapping_add(1);
            self.splash_closing = false;
        }
        self.screen = match state.auth_state {
            AUTH_ANONYMOUS | AUTH_ERROR => WindowScreen::Authentication,
            AUTHENTICATED if state.startup_ready && !self.splash_finished => WindowScreen::Splash,
            AUTHENTICATED if state.startup_ready => WindowScreen::Main,
            AUTH_CHECKING => WindowScreen::Splash,
            _ => WindowScreen::Authentication,
        };

        let auth_url_changed = state.auth_url != self.last_auth_url;
        let theme = self.theme;
        let locale = self.locale;
        self.auth.update(cx, |view, cx| {
            view.auth_error_code = state.auth_error_code;
            view.set_startup_state(
                state.busy,
                state.auth_error_code,
                non_empty(state.startup_error.clone()),
                cx,
            );
            if auth_url_changed {
                view.set_auth_url(non_empty(state.auth_url.clone()), cx);
            }
        });
        if state.auth_url != self.last_auth_url {
            self.last_auth_url = state.auth_url.clone();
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
                if self.splash_finished {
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

        if state.meeting_result_json != self.last_meeting_result_json
            || state.meeting_issue != self.last_meeting_issue
        {
            if !state.meeting_result_json.is_empty() {
                let result: Value =
                    serde_json::from_str(&state.meeting_result_json).unwrap_or(Value::Null);
                self.meeting_join_url = string(&result, "joinUrl");
                self.meeting_data_json = result
                    .get("meetingData")
                    .map(Value::to_string)
                    .unwrap_or_else(|| "{}".into());
                let title = string(&result, "title");
                match self.pending_meeting_action.take() {
                    Some(PendingMeetingAction::ShareLink) => {
                        let url = self.meeting_join_url.clone();
                        self.quick_meeting_dialog.update(cx, |view, cx| {
                            view.set_share_result(url, String::new());
                            cx.notify();
                        });
                    }
                    Some(PendingMeetingAction::Prejoin) | None => {
                        let title = if title.is_empty() {
                            "Reunião instantânea".to_owned()
                        } else {
                            title
                        };
                        let url = self.meeting_join_url.clone();
                        self.meeting.update(cx, |view, cx| {
                            view.set_prejoin_data(cx, title, url);
                            view.show_prejoin(cx);
                        });
                        if self.meeting_prejoin_window.is_some() && self.meeting_camera_enabled {
                            let prejoin = self.meeting.read_with(cx, |view, _| view.prejoin());
                            let camera_id = prejoin.read_with(cx, |view, _| {
                                view.camera_devices
                                    .get(view.selected_camera)
                                    .map(|device| device.id.clone())
                            });
                            Pin::new(&mut self.backend).start_meeting_camera_preview(camera_id);
                        }
                        if self.meeting_prejoin_window.is_some() {
                            self.open_meeting_prejoin_window(cx);
                        }
                    }
                }
            } else if !state.meeting_issue.is_empty() {
                let issue = state.meeting_issue.clone();
                match self.pending_meeting_action.take() {
                    Some(PendingMeetingAction::ShareLink) => {
                        self.quick_meeting_dialog.update(cx, |view, cx| {
                            view.set_share_result(String::new(), issue);
                            cx.notify();
                        })
                    }
                    _ => self.meeting.update(cx, |view, cx| {
                        view.set_prejoin_join_status(cx, false, issue);
                    }),
                };
            }
            self.last_meeting_result_json = state.meeting_result_json.clone();
            self.last_meeting_issue = state.meeting_issue.clone();
        }
        let participants = project_meeting_participants(&state.meeting_call_roster_json);
        let network = project_meeting_network(&state.meeting_call_network_json);
        self.meeting.update(cx, |view, cx| {
            view.set_live_state(
                cx,
                state.meeting_call_state.clone(),
                state.meeting_call_issue.clone(),
                participants,
                state.meeting_microphone_enabled,
                false,
                state.meeting_screen_share_active,
            );
            view.set_live_network_stats(cx, network);
            view.set_prejoin_join_status(cx, state.meeting_busy, state.meeting_issue.clone());
        });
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
        let camera_preview_state = match state.meeting_camera_preview_state.as_str() {
            "requesting" => CameraPreviewState::Requesting,
            "ready" => CameraPreviewState::Ready,
            "error" => CameraPreviewState::Error,
            _ => CameraPreviewState::Off,
        };
        let camera_preview_image_id = state
            .meeting_camera_preview_image
            .as_ref()
            .map(|image| image.id.0);
        let camera_preview_image_changed =
            camera_preview_image_id != self.last_meeting_camera_preview_image_id;
        self.meeting.update(cx, |view, cx| {
            view.set_prejoin_camera_status(
                cx,
                camera_preview_state,
                state.meeting_camera_preview_issue.clone(),
            );
            if camera_preview_image_changed {
                let prejoin = view.prejoin();
                let image = state.meeting_camera_preview_image.clone();
                prejoin.update(cx, |view, cx| {
                    view.set_camera_preview_image(image);
                    cx.notify();
                });
            }
        });
        self.last_meeting_camera_preview_image_id = camera_preview_image_id;

        let catalog_changed = state.conversations_json != self.last_conversations_json;
        let mut refreshed_read_states = HashSet::new();
        if state.auth_state != AUTHENTICATED {
            self.chat_catalog_extra.clear();
            self.chat_sync_row_updates.clear();
            self.chat_unread_updates.clear();
        } else {
            if catalog_changed {
                self.chat_catalog_extra.clear();
                self.chat_sync_row_updates.clear();
                self.chat_unread_updates.clear();
            }
            if state.next_conversations_json != self.last_next_conversations_json {
                append_chat_rows(
                    &mut self.chat_catalog_extra,
                    &state.conversations_json,
                    &state.next_conversations_json,
                );
            }
            if state.chat_sync_updates_json != self.last_chat_sync_updates_json {
                // AppWindow.qml applies catalog sync and explicit unread
                // deltas in their arrival order. An older delta must not
                // cover the unread value in a new realtime row.
                for row in parse_rows(&state.chat_sync_updates_json) {
                    if row.get("unread").is_some() {
                        let chat_id = string(&row, "chatId");
                        self.chat_unread_updates.remove(&chat_id);
                        refreshed_read_states.insert(chat_id);
                    }
                }
                accumulate_chat_row_updates(
                    &mut self.chat_sync_row_updates,
                    &state.chat_sync_updates_json,
                );
            }
            if state.chat_unread_states_json != self.last_chat_unread_states_json {
                for row in parse_rows(&state.chat_unread_states_json) {
                    let chat_id = string(&row, "chatId");
                    if chat_id.is_empty() {
                        continue;
                    }
                    refreshed_read_states.insert(chat_id.clone());
                    self.chat_unread_updates.insert(chat_id, row);
                }
            }
        }
        let merged_conversations_json = merge_chat_catalog_json(
            &state.conversations_json,
            &self.chat_catalog_extra,
            &self.chat_sync_row_updates,
            &self.chat_unread_updates,
        );
        let conversations = project_conversations(&merged_conversations_json);
        let sections = project_sections(&state.sections_json);
        if state.auth_state == AUTHENTICATED {
            remember_chat_avatar_roster(
                &mut self.chat_sync_row_updates,
                &conversations,
                &state.chat_avatar_members_json,
            );
        }
        // Qt `AppWindow.qml::applyBackendConversations`: when the backend
        // selection is not in the catalog, keep the row matching the current
        // title, otherwise take the first sectioned row, and apply it through
        // the existing `select_chat`. Apply that id to the view below now;
        // keep this snapshot's messages keyed to its original selection so
        // the old timeline cannot replace the newly selected conversation.
        let auto_selected_chat_id = if state.auth_state == AUTHENTICATED
            && (catalog_changed || state.selected_chat_id.is_empty())
            && !conversations
                .iter()
                .any(|chat| chat.chat_id == state.selected_chat_id)
        {
            let view = self.chat.read(cx);
            let view_selected_chat_id = view.selected_chat_id();
            if view_selected_chat_id.starts_with("local:") {
                None
            } else {
                let current_title = view.selected_chat_title();
                conversations
                    .iter()
                    .find(|chat| !current_title.is_empty() && chat.title == current_title)
                    .map(|chat| chat.chat_id.clone())
                    .or_else(|| first_sectioned_chat_id(&conversations, &sections))
            }
        } else {
            None
        };
        // Qt selects the fallback row as part of applying the conversation
        // catalog. `select_chat` updates the backend synchronously, but this
        // snapshot still contains the previous selected id, so carry the
        // effective id into the view during this same sync as well.
        let effective_selected_chat_id = auto_selected_chat_id
            .as_deref()
            .unwrap_or(&state.selected_chat_id)
            .to_owned();
        if let Some(chat_id) = auto_selected_chat_id {
            Pin::new(&mut self.backend).select_chat(chat_id);
        }
        let mut messages = project_messages(&state.messages_json);
        if let Some(detached) = self.detached_chat_messages.get(&state.selected_chat_id) {
            messages = detached.clone();
        }
        let show_chat_previews = self.show_chat_previews;
        let current_profile: Value =
            serde_json::from_str(&state.profile_json).unwrap_or(Value::Null);
        let current_user_profile_changed = state.profile_json != self.last_profile_json;
        let current_user_id = value_string(&current_profile, &["id", "userId"]);
        let current_user_name = value_string(
            &current_profile,
            &["displayName", "userPrincipalName", "mail"],
        );
        if state.auth_state != AUTHENTICATED {
            self.chat_profile_cache.clear();
        } else if state.chat_profiles_json != self.last_chat_profiles_json
            || state.chat_presence_updates_json != self.last_chat_presence_updates_json
            || self.last_chat_auth_state != state.auth_state
        {
            merge_chat_profile_cache(&mut self.chat_profile_cache, &state.chat_profiles_json);
            merge_chat_profile_cache(
                &mut self.chat_profile_cache,
                &state.chat_presence_updates_json,
            );
        }
        self.last_chat_profiles_json = state.chat_profiles_json.clone();
        self.last_chat_presence_updates_json = state.chat_presence_updates_json.clone();
        self.last_chat_auth_state = state.auth_state;
        let merged_chat_profiles_json =
            serde_json::to_string(&self.chat_profile_cache).unwrap_or_else(|_| "{}".into());
        let merged_chat_profiles: Value =
            serde_json::from_str(&merged_chat_profiles_json).unwrap_or(Value::Null);
        let current_user_presence = optional_value_string(
            profile_for_user(&merged_chat_profiles, &current_user_id),
            &["presence"],
        );
        let avatar_data = project_chat_avatar_data(
            &merged_conversations_json,
            &state.sections_json,
            &merged_chat_profiles_json,
            &state.chat_custom_avatars_json,
            &state.chat_avatar_members_json,
            &current_user_id,
            &state.current_user_photo,
        );
        let members = if self.pending_members_chat_id == state.selected_chat_id {
            project_chat_members(&state.chat_members_json)
        } else {
            Vec::new()
        };
        let messages_changed = state.messages_json != self.last_messages_json
            || state.selected_chat_id != self.last_messages_selected_chat_id;
        let older_messages_changed = state.older_messages_json != self.last_older_messages_json;
        let newer_messages_changed = state.newer_messages_json != self.last_newer_messages_json;
        let send_result_changed =
            state.message_send_result_json != self.last_message_send_result_json;
        let message_issue = non_empty(format_backend_issue(self.locale, &state.message_issue));
        let message_issue_changed = state.message_issue != self.last_message_issue
            || self.last_message_issue_locale != Some(self.locale);
        let protected_image_requests = if state.auth_state == AUTHENTICATED {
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
                    }
                    .protected_image_requests(&state.selected_chat_id)
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let chat_current_user_id = current_user_id.clone();
        let chat_current_user_name = current_user_name.clone();
        self.chat.update(cx, |view, cx| {
            view.reconcile_chat_read_overrides(
                state.auth_state != AUTHENTICATED || catalog_changed,
                &refreshed_read_states,
            );
            view.set_conversations(conversations);
            view.set_sections(sections);
            view.set_authenticated(state.auth_state == AUTHENTICATED);
            view.set_message_media_json(state.message_media_json.clone(), cx);
            let selected_chat_id = view.selected_chat_id();
            if selected_chat_id != effective_selected_chat_id
                && !selected_chat_id.starts_with("local:")
            {
                view.set_selected_chat(non_empty(effective_selected_chat_id.clone()));
            }
            if messages_changed {
                view.merge_backend_messages(
                    &state.selected_chat_id,
                    messages.clone(),
                    state.has_more_older_messages,
                    state.has_more_newer_messages,
                    cx,
                );
            }
            if older_messages_changed {
                view.append_older_messages(
                    &state.selected_chat_id,
                    project_messages(&state.older_messages_json),
                    state.has_more_older_messages,
                    cx,
                );
            }
            if newer_messages_changed {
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
                cx,
            );
            if message_issue_changed {
                view.set_message_issue(message_issue.clone(), cx);
            }
            if send_result_changed {
                if let Ok(result) = serde_json::from_str::<Value>(&state.message_send_result_json) {
                    let client_message_id = string(&result, "clientMessageId");
                    if !client_message_id.is_empty() {
                        let message = result
                            .get("message")
                            .filter(|message| !message.is_null())
                            .and_then(|message| serde_json::to_string(&vec![message.clone()]).ok())
                            .and_then(|json| project_messages(&json).into_iter().next());
                        view.reconcile_message_send_result(&client_message_id, message, cx);
                    }
                }
            }
            view.set_members(members);
            view.set_show_previews(show_chat_previews);
            for (chat_id, data) in avatar_data {
                view.set_chat_avatar_data(chat_id, data, cx);
            }
            if current_user_profile_changed {
                view.set_current_user_profile(chat_current_user_id, chat_current_user_name, cx);
            }
            view.set_section_manager_state(
                state.chat_sections_saving,
                non_empty(state.chat_sections_issue.clone()),
            );
            view.set_loading(state.busy && state.conversations_json == "[]");
            view.set_issue(non_empty(state.startup_error.clone()));
            view.set_chat_catalog_state(state.has_more_chats, state.loading_more_chats, cx);
            cx.notify();
        });
        self.message_attachment_preview_dialog
            .update(cx, |view, cx| {
                view.set_message_media_json(&state.message_media_json, cx);
            });
        if state.auth_state == AUTHENTICATED
            && (messages_changed || state.message_media_json != self.last_message_media_json)
        {
            for request in protected_image_requests {
                Pin::new(&mut self.backend).load_message_image(
                    request.chat_id,
                    request.message_id,
                    request.source_kind,
                    request.source_value,
                );
            }
        }
        if state.chat_sections_issue != self.last_chat_sections_issue
            && !state.chat_sections_issue.is_empty()
        {
            self.open_service_info(format_backend_issue(locale, &state.chat_sections_issue), cx);
        }
        self.last_chat_sections_issue = state.chat_sections_issue.clone();
        self.last_conversations_json = state.conversations_json.clone();
        self.last_chat_sync_updates_json = state.chat_sync_updates_json.clone();
        self.last_next_conversations_json = state.next_conversations_json.clone();
        self.last_chat_unread_states_json = state.chat_unread_states_json.clone();
        self.last_messages_json = state.messages_json.clone();
        self.last_message_media_json = state.message_media_json.clone();
        self.last_messages_selected_chat_id = state.selected_chat_id.clone();
        self.last_older_messages_json = state.older_messages_json.clone();
        self.last_newer_messages_json = state.newer_messages_json.clone();
        self.last_message_issue = state.message_issue.clone();
        self.last_message_issue_locale = Some(self.locale);
        self.last_message_send_result_json = state.message_send_result_json.clone();
        if let Some(window) = self
            .detached_chat_windows
            .get(&state.selected_chat_id)
            .copied()
        {
            let detached_messages = messages.clone();
            let message_media_json = state.message_media_json.clone();
            let theme = self.theme;
            let locale = self.locale;
            let id = state.selected_chat_id.clone();
            let _ = window.update(cx, move |view, _, cx| {
                view.set_theme_locale(theme, locale, cx);
                if view.chat_id == id {
                    view.set_messages(detached_messages);
                    view.set_message_media_json(message_media_json, cx);
                    cx.notify();
                }
            });
        }

        let events_changed = state.calendar_events_json != self.last_calendar_events;
        let date =
            parse_date(&state.calendar_today_key).unwrap_or_else(|| Local::now().date_naive());
        let events = project_calendar_events(&state.calendar_events_json);
        let pending_search_event = events
            .iter()
            .find(|event| event.event_id == self.pending_calendar_search_event_id)
            .cloned();
        let categories = project_categories(&state.calendar_categories_json);
        self.calendar.update(cx, |view, cx| {
            if events_changed {
                view.set_events(events);
            }
            view.set_today(date);
            view.set_current_time(state.calendar_now.clone());
            view.set_error(format_backend_issue(locale, &state.calendar_issue));
            view.set_loading(state.calendar_busy);
            view.set_categories(categories.clone());
            cx.notify();
        });
        self.calendar_context_menu.update(cx, |view, cx| {
            view.set_categories(categories);
            cx.notify();
        });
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
        self.last_calendar_events = state.calendar_events_json.clone();
        if state.calendar_attendees_json != self.last_calendar_attendees {
            self.apply_calendar_attendees(&state.calendar_attendees_json, cx);
            self.last_calendar_attendees = state.calendar_attendees_json.clone();
        }
        if state.calendar_activity_json != self.last_calendar_activity {
            self.apply_calendar_activity(&state.calendar_activity_json, cx);
            self.last_calendar_activity = state.calendar_activity_json.clone();
        }
        if state.calendar_availability_json != self.last_calendar_availability {
            self.apply_calendar_availability(&state.calendar_availability_json, cx);
            self.last_calendar_availability = state.calendar_availability_json.clone();
        }
        if state.calendar_issue != self.last_calendar_issue {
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
            self.last_calendar_issue = state.calendar_issue.clone();
        }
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
        let profile_changed = state.profile_json != self.last_profile_json;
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
            view.set_user_photo(
                if signed_in {
                    &state.current_user_photo
                } else {
                    ""
                },
                cx,
            );
            cx.notify();
        });
        self.last_profile_json = state.profile_json.clone();
        let profile: Value = serde_json::from_str(&state.profile_json).unwrap_or(Value::Null);
        self.profile_dialog.update(cx, |view, cx| {
            view.theme = theme;
            view.locale = locale;
            if profile_changed {
                view.display_name =
                    value_string(&profile, &["displayName", "userPrincipalName", "mail"]);
                view.initials = initials(&view.display_name);
                view.email = value_string(&profile, &["mail", "userPrincipalName"]);
                view.department = value_string(&profile, &["department", "jobTitle"]);
                view.issue = None;
                view.loading = false;
            }
            cx.notify();
        });
        self.about_dialog.update(cx, |view, cx| {
            view.set_theme_locale(theme, locale);
            cx.notify();
        });
        self.message_attachment_preview_dialog
            .update(cx, |view, cx| {
                view.set_theme_locale(theme, locale);
                cx.notify();
            });
        let chat_profile_changed = state.chat_user_profile_json != self.last_chat_profile_json
            || state.chat_user_profile_issue != self.last_chat_profile_issue;
        if chat_profile_changed && !self.active_chat_profile_id.is_empty() {
            let chat_profile: Value =
                serde_json::from_str(&state.chat_user_profile_json).unwrap_or(Value::Null);
            let response_id = string(&chat_profile, "id");
            let normalized_response_id = response_id
                .strip_prefix("8:orgid:")
                .unwrap_or(&response_id)
                .to_lowercase();
            let normalized_active_id = self
                .active_chat_profile_id
                .strip_prefix("8:orgid:")
                .unwrap_or(&self.active_chat_profile_id)
                .to_lowercase();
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
                    view.issue = non_empty(state.chat_user_profile_issue.clone());
                    cx.notify();
                });
            } else if !state.chat_user_profile_issue.is_empty() {
                self.profile_dialog.update(cx, |view, cx| {
                    view.loading = false;
                    view.issue = non_empty(state.chat_user_profile_issue.clone());
                    cx.notify();
                });
            }
        }
        self.last_chat_profile_json = state.chat_user_profile_json.clone();
        self.last_chat_profile_issue = state.chat_user_profile_issue.clone();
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
        let indexed_conversations = project_conversations(&merged_conversations_json);
        let flyout_message_results = self.chat.read_with(cx, |view, _| {
            project_search_messages(view, &indexed_conversations)
        });
        self.search_flyout.update(cx, |view, cx| {
            view.theme = theme;
            view.locale = locale;
            let recent_conversations = indexed_conversations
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
            view.set_suggestions(
                fixture_search_people(),
                recent_conversations,
                flyout_message_results,
                cx,
            );
        });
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
        self.quick_meeting_dialog.update(cx, |view, cx| {
            view.theme = theme;
            view.locale = locale;
            cx.notify();
        });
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
        self.settings.update(cx, |view, cx| {
            view.theme = theme;
            view.locale = locale;
            view.set_preferences(locale_code, theme_choice, show_chat_previews, cx);
            view.set_chat_previews_enabled(show_chat_previews, cx);
            view.set_account_state(
                value_string(
                    &serde_json::from_str(&state.profile_json).unwrap_or(Value::Null),
                    &["displayName", "userPrincipalName"],
                ),
                value_string(
                    &serde_json::from_str(&state.profile_json).unwrap_or(Value::Null),
                    &["mail", "userPrincipalName"],
                ),
                match state.auth_state {
                    AUTHENTICATED => tr(locale, "settings.connected", "Sessão ativa").to_string(),
                    AUTH_CHECKING => {
                        tr(locale, "settings.checking", "Verificando sessão").to_string()
                    }
                    _ => tr(locale, "settings.disconnected", "Desconectado").to_string(),
                },
                String::new(),
                cx,
            );
        });
        self.update_search_results(&state, cx);
    }

    pub(super) fn update_search_results(
        &mut self,
        state: &BackendSnapshot,
        cx: &mut Context<Self>,
    ) {
        let merged_conversations_json = merge_chat_catalog_json(
            &state.conversations_json,
            &self.chat_catalog_extra,
            &self.chat_sync_row_updates,
            &self.chat_unread_updates,
        );
        let conversations = project_conversations(&merged_conversations_json);
        let messages = self
            .chat
            .read_with(cx, |view, _| project_search_messages(view, &conversations));
        let events = project_calendar_search_results(&state.calendar_search_json, self.locale);
        self.search.update(cx, |view, cx| {
            let query = view.query.trim().to_lowercase();
            let results = SearchResults {
                messages: messages
                    .iter()
                    .filter(|message| {
                        query.is_empty()
                            || format!("{} {} {}", message.chat_title, message.author, message.body)
                                .to_lowercase()
                                .contains(&query)
                    })
                    .cloned()
                    .collect(),
                people: fixture_search_people(),
                conversations: conversations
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

fn project_search_messages(
    view: &ChatView,
    conversations: &[ConversationViewModel],
) -> Vec<MessageSearchResult> {
    let mut indexed_conversations = conversations
        .iter()
        .map(|conversation| (conversation.chat_id.clone(), conversation.title.clone()))
        .collect::<Vec<_>>();
    let selected_chat_id = view.selected_chat_id().to_owned();
    if !selected_chat_id.is_empty()
        && !indexed_conversations
            .iter()
            .any(|(chat_id, _)| chat_id == &selected_chat_id)
    {
        indexed_conversations.push((selected_chat_id, view.selected_chat_title().to_owned()));
    }

    indexed_conversations
        .into_iter()
        .flat_map(|(chat_id, chat_title)| {
            view.conversation_search_history(&chat_id)
                .iter()
                .cloned()
                .enumerate()
                .map(move |(message_index, message)| MessageSearchResult {
                    message_index,
                    chat_title: chat_title.clone(),
                    author: message.author,
                    body: message.body,
                    time: message.time,
                    date: if message.date.is_empty() {
                        "2026-11-09".into()
                    } else {
                        message.date
                    },
                    has_attachment: message.has_attachment,
                })
        })
        .collect()
}
