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
            startup_generation: rust.startup_generation.load(Ordering::Acquire),
            auth_state: rust.auth_state,
            auth_error_code: rust.auth_error_code,
            auth_url: Arc::clone(&rust.auth_url),
            busy: rust.busy,
            startup_ready: rust.startup_ready,
            startup_stage: rust.startup_stage,
            startup_error: Arc::clone(&rust.startup_error),
            conversations_json: Arc::clone(&rust.conversations_json),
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
            meeting_call_issue: Arc::clone(&rust.meeting_call_issue),
            meeting_call_roster_json: Arc::clone(&rust.meeting_call_roster_json),
            meeting_call_network_json: Arc::clone(&rust.meeting_call_network_json),
            meeting_call_busy: rust.meeting_call_busy,
            meeting_screen_share_active: rust.meeting_call_screen_share_active,
            meeting_microphone_enabled: rust.meeting_call_microphone_enabled,
            meeting_camera_enabled: rust.meeting_call_camera_enabled,
            meeting_video_frame: rust.meeting_call_video_frame.clone(),
            meeting_camera_preview_state: Arc::clone(&rust.meeting_camera_preview_state),
            meeting_camera_preview_issue: Arc::clone(&rust.meeting_camera_preview_issue),
            meeting_camera_preview_image: rust.meeting_camera_preview_image.clone(),
            meeting_result_json: Arc::clone(&rust.meeting_result_json),
            meeting_issue: Arc::clone(&rust.meeting_issue),
            meeting_busy: rust.meeting_busy,
        }
    }

    pub(super) fn sync_backend(&mut self, cx: &mut Context<Self>) {
        let sync_started = std::time::Instant::now();
        let trace_enabled = crate::startup_trace::enabled();
        let chrome_changed = self.last_chrome_synced != Some((self.theme, self.locale, self.page));
        let state = self.backend_snapshot();
        self.sync_detached_chat_session((state.startup_generation, state.auth_state), cx);
        let auth_state_changed = self.last_auth_state != state.auth_state;
        self.last_auth_state = state.auth_state;
        if auth_state_changed {
            self.reset_message_search(cx);
            if state.auth_state != AUTHENTICATED {
                self.message_attachment_preview_dialog
                    .update(cx, |view, cx| view.dismiss(cx));
            }
        }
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

        let auth_url_changed = arc_str_changed(&state.auth_url, &self.last_auth_url);
        let theme = self.theme;
        let locale = self.locale;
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

        if arc_str_changed(&state.meeting_result_json, &self.last_meeting_result_json)
            || arc_str_changed(&state.meeting_issue, &self.last_meeting_issue)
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
                let issue = state.meeting_issue.as_ref().to_owned();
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
            sync_arc_str(
                &mut self.last_meeting_result_json,
                &state.meeting_result_json,
            );
            sync_arc_str(&mut self.last_meeting_issue, &state.meeting_issue);
        }
        let participants = if &*state.meeting_call_roster_json == "{\"participants\":{}}" {
            Vec::new()
        } else {
            project_meeting_participants(&state.meeting_call_roster_json)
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
            view.set_prejoin_join_status(cx, state.meeting_busy, state.meeting_issue.as_ref());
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
        let camera_preview_state = match state.meeting_camera_preview_state.as_ref() {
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
        let previous_camera_state = self
            .meeting
            .read_with(cx, |view, cx| view.prejoin().read(cx).camera_state);
        self.meeting.update(cx, |view, cx| {
            view.set_prejoin_camera_status(
                cx,
                camera_preview_state,
                state.meeting_camera_preview_issue.as_ref(),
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
        if camera_preview_state == CameraPreviewState::Error
            && previous_camera_state != CameraPreviewState::Error
        {
            self.refresh_prejoin_devices(cx);
        }
        self.last_meeting_camera_preview_image_id = camera_preview_image_id;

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
        // The backend publishes these as replaceable updates. Taking them once
        // avoids keeping a second serialized cache or copying it on other syncs.
        let backend = Pin::new(&mut self.backend).rust_mut();
        let profile_updates = std::mem::take(&mut backend.chat_profiles_json);
        let presence_updates = std::mem::take(&mut backend.chat_presence_updates_json);
        let custom_avatar_updates = std::mem::take(&mut backend.chat_custom_avatars_json);
        let roster_update = std::mem::take(&mut backend.chat_avatar_members_json);
        let avatar_roster: Value = if roster_update.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&roster_update).unwrap_or(Value::Null)
        };
        drop(roster_update);
        let chat_avatar_members_changed =
            avatar_roster.get("chatId").is_some() && state.auth_state == AUTHENTICATED;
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
                self.chat_catalog
                    .replace_base(state.conversations_json.as_ref());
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
        if chat_avatar_members_changed {
            self.chat_catalog.apply_avatar_roster(&avatar_roster);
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
        let catalog_rows_changed = catalog_rows_changed || catalog_deltas_cleared;
        let catalog_projection_needed = catalog_rows_changed || sections_changed;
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
        // Qt `AppWindow.qml::applyBackendConversations`: when the backend
        // selection is not in the catalog, keep the row matching the current
        // title, otherwise take the first sectioned row, and apply it through
        // the existing `select_chat`. Apply that id to the view below now;
        // keep this snapshot's messages keyed to its original selection so
        // the old timeline cannot replace the newly selected conversation.
        let auto_selected_chat_id = if state.auth_state == AUTHENTICATED
            && (catalog_changed || state.selected_chat_id.is_empty())
            && !self.chat_catalog.contains(&state.selected_chat_id)
        {
            let view = self.chat.read(cx);
            let view_selected_chat_id = view.selected_chat_id();
            if view_selected_chat_id.starts_with("local:") {
                None
            } else {
                let current_title = view.selected_chat_title();
                self.chat_catalog
                    .find_by_title(current_title)
                    .map(|chat| chat.chat_id.clone())
                    .or_else(|| {
                        first_sectioned_chat_id(
                            self.chat_catalog.models(),
                            &self.projected_sections,
                        )
                    })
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
        let messages_changed = arc_str_changed(&state.messages_json, &self.last_messages_json)
            || state.selected_chat_id != self.last_messages_selected_chat_id;
        let media_changed =
            arc_str_changed(&state.message_media_json, &self.last_message_media_json);
        let messages_started = std::time::Instant::now();
        let messages = if messages_changed || media_changed {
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
            if chat_profiles_changed {
                self.chat_profile_cache.merge(&profile_updates, false);
            }
            if chat_presence_updates_changed {
                profile_entries_evicted = self.chat_profile_cache.merge(&presence_updates, true);
            }
            if chat_custom_avatars_changed || chat_avatar_members_changed {
                self.chat_profile_cache
                    .merge_custom_photos(&custom_avatar_updates, &avatar_roster);
            }
            current_user_photo_changed |= self
                .chat_profile_cache
                .set_current_photo(&self.backend.rust().current_user_photo);
        }
        drop((
            profile_updates,
            presence_updates,
            custom_avatar_updates,
            avatar_roster,
        ));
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
                view.patch_avatar_presence(account_id, |id| profiles.presence(id), cx)
            });
        }
        let avatar_us = avatar_started.elapsed().as_micros() as u64;
        if avatar_account_changed || chat_auth_state_changed {
            crate::ui::chat::clear_avatar_images();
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
        // por mensagem: só faz sentido quando mensagens ou mídia mudaram.
        let protected_image_requests =
            if state.auth_state == AUTHENTICATED && (messages_changed || media_changed) {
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
        let logical_item_count = self.last_projected_counts.0;
        let chat_current_user_id = current_user_id.clone();
        let chat_current_user_name = current_user_name.clone();
        let chat_update_started = std::time::Instant::now();
        self.chat.update(cx, |view, cx| {
            view.reconcile_chat_read_overrides(
                state.auth_state != AUTHENTICATED || catalog_changed,
                &refreshed_read_states,
            );
            if catalog_projection_needed {
                view.set_catalog_projection(catalog_projection, section_projection);
            }
            view.set_authenticated(state.auth_state == AUTHENTICATED);
            if media_changed {
                view.set_message_media_json(state.message_media_json.as_ref().to_owned(), cx);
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
            if let Some(avatar_data) = next_avatar_data {
                view.replace_chat_avatar_data(
                    avatar_data,
                    avatar_account_changed || chat_auth_state_changed,
                    cx,
                );
            }
            if current_user_profile_changed {
                view.set_current_user_profile(chat_current_user_id, chat_current_user_name, cx);
            }
            view.set_section_manager_state(
                state.chat_sections_saving,
                non_empty_str(&state.chat_sections_issue),
            );
            view.set_loading(state.busy && &*state.conversations_json == "[]");
            view.set_issue(non_empty_str(&state.startup_error));
            view.set_chat_catalog_state(state.has_more_chats, state.loading_more_chats, cx);
            cx.notify();
        });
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
        if state.auth_state == AUTHENTICATED && (messages_changed || media_changed) {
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
        sync_arc_str(&mut self.last_sections_json, &state.sections_json);
        sync_arc_str(
            &mut self.last_chat_sync_updates_json,
            &state.chat_sync_updates_json,
        );
        sync_arc_str(
            &mut self.last_next_conversations_json,
            &state.next_conversations_json,
        );
        sync_arc_str(
            &mut self.last_chat_unread_states_json,
            &state.chat_unread_states_json,
        );
        sync_arc_str(&mut self.last_messages_json, &state.messages_json);
        sync_arc_str(&mut self.last_message_media_json, &state.message_media_json);
        if self.last_messages_selected_chat_id != state.selected_chat_id {
            self.last_messages_selected_chat_id
                .clone_from(&state.selected_chat_id);
        }
        sync_arc_str(
            &mut self.last_older_messages_json,
            &state.older_messages_json,
        );
        sync_arc_str(
            &mut self.last_newer_messages_json,
            &state.newer_messages_json,
        );
        sync_arc_str(&mut self.last_message_issue, &state.message_issue);
        self.last_message_issue_locale = Some(self.locale);
        sync_arc_str(
            &mut self.last_message_send_result_json,
            &state.message_send_result_json,
        );
        if chrome_changed || media_changed {
            for (chat_id, entry) in &self.detached_chat_windows {
                let update_media = media_changed && chat_id == &state.selected_chat_id;
                if chrome_changed || update_media {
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
        let profile_changed = current_user_profile_changed;
        let photo = current_user_photo.as_deref().unwrap_or("");
        if chrome_changed || current_user_profile_changed || current_user_photo_changed {
            self.meeting.update(cx, |view, cx| {
                view.set_theme_locale(theme, locale, cx);
                view.set_prejoin_authenticated_user(
                    cx,
                    current_user_name.clone(),
                    photo.to_owned(),
                );
            });
        }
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
        let signed_in = state.auth_state == AUTHENTICATED;
        let account_state: Value =
            serde_json::from_str(&state.account_presence_json).unwrap_or(Value::Null);
        let account_presence =
            if signed_in && !string(&account_state, "availability").trim().is_empty() {
                normalize_presence(
                    &string(&account_state, "availability"),
                    &string(&account_state, "activity"),
                    account_state
                        .get("outOfOffice")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                )
            } else if signed_in {
                current_user_presence.clone()
            } else {
                "unknown".to_owned()
            };
        let account_presence_label = localized_presence_label(locale, &account_presence);
        let account_email = value_string(&current_profile, &["mail", "userPrincipalName"]);
        let account_status_message = string(&account_state, "statusMessage");
        let action_revision_changed =
            state.account_action_revision != self.last_account_action_revision;
        let account_changed = current_user_profile_changed
            || current_user_photo_changed
            || arc_str_changed(
                &state.account_presence_json,
                &self.last_account_presence_json,
            )
            || arc_str_changed(&state.account_action_issue, &self.last_account_action_issue)
            || state.account_action_busy != self.last_account_action_busy
            || action_revision_changed;
        let close_after_action = action_revision_changed
            && !matches!(
                self.account_action_page,
                Some(AccountMenuPage::StatusMessage)
            );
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
        self.account_menu.update(cx, |view, cx| {
            view.set_theme_locale(theme, locale, cx);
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
                    account_presence,
                    account_presence_label,
                    account_status_message,
                    signed_in,
                    cx,
                );
                if action_revision_changed {
                    if close_after_action {
                        view.close(cx);
                    } else {
                        view.mark_saved(cx);
                    }
                }
                cx.notify();
            }
        });
        if close_after_action {
            self.account_profile_open = false;
            self.account_action_page = None;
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
        if chrome_changed {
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
