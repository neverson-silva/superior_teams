use super::*;
use crate::domain::teams::{ChannelPostThread, TeamChannelGroup};
use crate::ui::chat::ChatListChannelViewModel;
use crate::ui::i18n::localize_backend_text;
use crate::ui::teams::{ChannelViewModel, TeamViewModel};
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

struct BackendChatCatalogSync {
    catalog_changed: bool,
    next_page_changed: bool,
    sync_updates_changed: bool,
    unread_updates_changed: bool,
    sections_changed: bool,
    catalog_projection_needed: bool,
    catalog_projection: Option<Vec<Arc<ConversationViewModel>>>,
    section_projection: Option<Vec<ChatSectionViewModel>>,
    effective_selected_chat_id: String,
    operation: String,
    profile_updates: Vec<String>,
    message_reaction_updates: Vec<String>,
    message_send_updates: Vec<String>,
    chat_feature_updates: Vec<String>,
    presence_updates: Vec<String>,
    custom_avatar_updates: Vec<String>,
    detached_message_updates: Vec<(String, String)>,
    avatar_rosters: Vec<Value>,
    chat_avatar_members_changed: bool,
    refreshed_read_states: HashSet<String>,
    catalog_us: u64,
    head_us: u64,
}

struct BackendChatProfileInputs {
    catalog_changed: bool,
    next_page_changed: bool,
    sync_updates_changed: bool,
    sections_changed: bool,
    chat_avatar_members_changed: bool,
    profile_updates: Vec<String>,
    presence_updates: Vec<String>,
    custom_avatar_updates: Vec<String>,
    avatar_rosters: Vec<Value>,
}

struct BackendChatProfileSync {
    current_profile: Value,
    current_user_profile_changed: bool,
    chat_profiles_changed: bool,
    chat_presence_updates_changed: bool,
    chat_auth_state_changed: bool,
    current_user_id: String,
    current_user_name: String,
    current_user_photo: Option<Arc<str>>,
    current_user_presence: String,
    avatar_account_ready: bool,
    avatar_account_changed: bool,
    current_user_photo_changed: bool,
    structural_avatar_changed: bool,
    next_avatar_data: Option<HashMap<String, crate::ui::chat::ChatAvatarData>>,
    next_message_avatar_profiles: Option<HashMap<String, crate::ui::chat::ChatAvatarMember>>,
    avatar_row_count: usize,
    avatar_us: u64,
}

struct BackendChatSync {
    catalog_changed: bool,
    next_page_changed: bool,
    sync_updates_changed: bool,
    unread_updates_changed: bool,
    sections_changed: bool,
    catalog_projection_needed: bool,
    messages_changed: bool,
    older_messages_changed: bool,
    newer_messages_changed: bool,
    send_result_changed: bool,
    chat_profiles_changed: bool,
    message_count: usize,
    messages_us: u64,
    avatar_us: u64,
    catalog_us: u64,
    chat_update_us: u64,
    head_us: u64,
    avatar_row_count: usize,
    structural_avatar_changed: bool,
    chat_presence_updates_changed: bool,
    current_user_profile_changed: bool,
    current_user_photo_changed: bool,
    chat_auth_state_changed: bool,
    typing_changed: bool,
    media_changed: bool,
    avatar_account_ready: bool,
    current_user_id: String,
    current_user_name: String,
    current_user_photo: Option<Arc<str>>,
    current_user_presence: String,
    current_profile: Value,
    tail_a_us: u64,
}

struct BackendSessionSync {
    same_session: bool,
    auth_state_changed: bool,
    team_catalog_request_started: bool,
    auth_feedback_visible: bool,
}

impl AppRoot {
    fn open_pending_detached_chat_person(
        &mut self,
        state: &BackendSnapshot,
        cx: &mut Context<Self>,
    ) {
        let Some((person_id, generation)) = self.pending_detached_chat_person.as_ref() else {
            return;
        };
        if *generation != state.startup_generation || state.auth_state != AUTHENTICATED {
            self.pending_detached_chat_person = None;
            return;
        }
        if !state.message_issue.trim().is_empty() {
            self.pending_detached_chat_person = None;
            return;
        }
        let person_id = person_id.clone();
        let conversation = self.chat_catalog.models().iter().find(|conversation| {
            !conversation.group
                && !conversation.meeting
                && !conversation.is_team_channel
                && crate::domain::message::same_user(&conversation.profile_id, &person_id)
        });
        let Some(conversation) = conversation else {
            return;
        };
        let chat_id = conversation.chat_id.clone();
        let title = conversation.title.clone();
        self.pending_detached_chat_person = None;
        self.open_detached_chat(chat_id, title, cx);
    }

    fn sync_calls_sidebar_state(&mut self, state: &BackendSnapshot, cx: &mut Context<Self>) {
        let history_changed = !Arc::ptr_eq(&state.call_history_json, &self.last_call_history_json)
            && state.call_history_json.as_ref() != self.last_call_history_json.as_ref();
        let issue_changed = !Arc::ptr_eq(&state.call_history_issue, &self.last_call_history_issue)
            && state.call_history_issue.as_ref() != self.last_call_history_issue.as_ref();
        let agenda_changed =
            !Arc::ptr_eq(&state.calendar_events_json, &self.last_calls_agenda_json)
                && state.calendar_events_json.as_ref() != self.last_calls_agenda_json.as_ref();
        let busy_changed = state.call_history_busy != self.last_call_history_busy;
        if history_changed || issue_changed || agenda_changed || busy_changed {
            let entries_json = state.call_history_json.to_string();
            let history_issue = state.call_history_issue.to_string();
            let history_busy = state.call_history_busy;
            let agenda_json = state.calendar_events_json.to_string();
            self.chat.update(cx, |view, cx| {
                if history_changed || issue_changed || busy_changed {
                    view.set_call_history_state(entries_json, history_busy, history_issue, cx);
                }
                if agenda_changed {
                    view.set_calls_agenda_json(agenda_json, cx);
                }
            });
        }
        if !Arc::ptr_eq(&self.last_call_history_json, &state.call_history_json) {
            self.last_call_history_json = Arc::clone(&state.call_history_json);
        }
        if !Arc::ptr_eq(&self.last_call_history_issue, &state.call_history_issue) {
            self.last_call_history_issue = Arc::clone(&state.call_history_issue);
        }
        if !Arc::ptr_eq(&self.last_calls_agenda_json, &state.calendar_events_json) {
            self.last_calls_agenda_json = Arc::clone(&state.calendar_events_json);
        }
        self.last_call_history_busy = state.call_history_busy;
    }

    pub(super) fn backend_snapshot(&self) -> BackendSnapshot {
        let _profile =
            crate::dev_profiling::profile_scope("ui.app.root.backend_sync.backend_snapshot");
        let rust = self.backend.rust();
        BackendSnapshot {
            startup_generation: rust.startup_generation.load(Ordering::Acquire),
            auth_state: rust.auth_state,
            auth_error_code: rust.auth_error_code,
            auth_url: Arc::clone(&rust.auth_url),
            auth_user_code: Arc::clone(&rust.auth_user_code),
            auth_verification_uri: Arc::clone(&rust.auth_verification_uri),
            reauth_required: rust.reauth_required,
            reauth_in_progress: rust.reauth_in_progress,
            teams_connectivity_banner_visible: rust.teams_connectivity_banner_visible,
            teams_reconnect_in_progress: rust.teams_reconnect_in_progress,
            busy: rust.busy,
            startup_ready: rust.startup_ready,
            chat_catalog_initial_sync_complete: rust.chat_catalog_initial_sync_complete,
            startup_error: Arc::clone(&rust.startup_error),
            startup_avatar_images: Arc::clone(&rust.startup_avatar_images),
            conversations_json: Arc::clone(&rust.conversations_json),
            team_catalog_json: Arc::clone(&rust.team_catalog_json),
            organizations_json: Arc::clone(&rust.organizations_json),
            team_catalog_busy: rust.team_catalog_busy,
            team_catalog_issue: Arc::clone(&rust.team_catalog_issue),
            channel_post_threads_json: Arc::clone(&rust.channel_post_threads_json),
            channel_busy: rust.channel_busy,
            channel_issue: Arc::clone(&rust.channel_issue),
            channel_action_result_json: Arc::clone(&rust.channel_action_result_json),
            channel_files_json: Arc::clone(&rust.channel_files_json),
            channel_files_request_id: Arc::clone(&rust.channel_files_request_id),
            channel_files_busy: rust.channel_files_busy,
            channel_files_issue: Arc::clone(&rust.channel_files_issue),
            channel_tabs_json: Arc::clone(&rust.channel_tabs_json),
            channel_tabs_request_id: Arc::clone(&rust.channel_tabs_request_id),
            channel_tabs_team_id: Arc::clone(&rust.channel_tabs_team_id),
            channel_tabs_channel_id: Arc::clone(&rust.channel_tabs_channel_id),
            channel_tabs_busy: rust.channel_tabs_busy,
            channel_tabs_issue: Arc::clone(&rust.channel_tabs_issue),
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
            message_page_revisions: rust.message_page_revisions,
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
            call_history_json: Arc::clone(&rust.call_history_json),
            call_history_issue: Arc::clone(&rust.call_history_issue),
            call_history_busy: rust.call_history_busy,
            calendar_attendees_json: Arc::clone(&rust.calendar_attendees_json),
            meeting_prejoin_roster_json: Arc::clone(&rust.meeting_prejoin_roster_json),
            calendar_activity_json: Arc::clone(&rust.calendar_activity_json),
            calendar_availability_json: Arc::clone(&rust.calendar_availability_json),
            calendar_today_key: Arc::clone(&rust.calendar_today_key),
            calendar_now: Arc::clone(&rust.calendar_now),
            calendar_issue: reuse_or_arc(&self.last_calendar_issue, &rust.calendar_issue),
            calendar_busy: rust.calendar_busy,
            calendar_categories_json: Arc::clone(&rust.calendar_categories_json),
            calendar_working_hours_json: Arc::clone(&rust.calendar_working_hours_json),
            calendar_search_json: Arc::clone(&rust.calendar_search_json),
            calendar_revision: rust.calendar_action_revision,
            meeting_call_state: Arc::clone(&rust.meeting_call_state),
            meeting_call_request_id: rust.meeting_call_request_id.clone(),
            meeting_call_issue: Arc::clone(&rust.meeting_call_issue),
            meeting_call_roster_json: Arc::clone(&rust.meeting_call_roster_json),
            meeting_call_reactions_json: Arc::clone(&rust.meeting_call_reactions_json),
            meeting_call_network_json: Arc::clone(&rust.meeting_call_network_json),
            meeting_call_media_status_json: Arc::clone(&rust.meeting_call_media_status_json),
            meeting_call_busy: rust.meeting_call_busy,
            meeting_screen_share_active: rust.meeting_call_screen_share_active,
            meeting_microphone_enabled: rust.meeting_call_microphone_enabled,
            meeting_camera_enabled: rust.meeting_call_camera_enabled,
            meeting_camera_requested: rust.meeting_call_camera_requested,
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
            activity_feed_revision: rust.activity_feed_revision,
        }
    }

    pub(super) fn refresh_activity_feed_view(&mut self, cx: &mut Context<Self>) {
        let _profile = crate::dev_profiling::profile_scope(
            "ui.app.root.backend_sync.refresh_activity_feed_view",
        );
        let backend = self.backend.rust();
        let snapshot_state = Arc::clone(&backend.activity_feed_snapshot);
        let expected_generation = backend.startup_generation.load(Ordering::Acquire);
        let root = cx.weak_entity();
        // Defer the async read until the current AppRoot update releases its
        // entity lease. The snapshot mutex is often immediately available, so
        // spawning directly here can otherwise re-enter root.update inline.
        cx.defer(move |cx| {
            cx.spawn(async move |cx: &mut gpui::AsyncApp| {
                let snapshot = snapshot_state.lock().await.clone();
                let _ = root.update(cx, |root, cx| {
                    let backend = root.backend.rust();
                    if backend.auth_state != AUTHENTICATED
                        || backend.startup_generation.load(Ordering::Acquire) != expected_generation
                    {
                        return;
                    }
                    root.activity_feed
                        .update(cx, |view, cx| view.set_snapshot(snapshot, cx));
                });
            })
            .detach();
        });
    }

    pub(super) fn compute_effective_chat_unread(
        &self,
        backend_chat_unread: usize,
        hidden_chat_ids: &HashSet<String>,
        cx: &gpui::App,
    ) -> usize {
        let _profile = crate::dev_profiling::profile_scope(
            "ui.app.root.backend_sync.compute_effective_chat_unread",
        );
        // The database count is DISTINCT by conversation and excludes hidden,
        // muted, service, and channel rows. Reconcile only optimistic changes
        // that have not reached the backend yet; projected catalog rows can
        // include SyncOnly entries that are not chat-list items.
        let mut count = backend_chat_unread as isize;
        let chat_view = self.chat.read(cx);
        for (chat_id, override_unread) in chat_view.read_overrides() {
            if chat_id == crate::application::activity_badge::ACTIVITY_FEED_CONVERSATION_ID
                || chat_id == "48:notes"
                || chat_id.to_ascii_lowercase().ends_with("@thread.tacv2")
                || hidden_chat_ids.contains(chat_id)
            {
                continue;
            }
            if let Some(chat) = self.chat_catalog.find(chat_id)
                && !chat.muted
                && !chat.provider_hidden
                && !chat.is_team_channel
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
        let _profile =
            crate::dev_profiling::profile_scope("ui.app.root.backend_sync.sync_local_rail_badges");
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
            self.update_notification_badge(false, cx);
        }
    }

    pub(super) fn sync_backend(&mut self, cx: &mut Context<Self>) {
        let _ = self.sync_backend_and_report_root_dirty(cx);
    }

    pub(super) fn sync_backend_and_report_root_dirty(&mut self, cx: &mut Context<Self>) -> bool {
        let _profile = crate::dev_profiling::profile_scope("ui.app.root.backend_sync.sync_backend");
        let sync_started = std::time::Instant::now();
        let trace_enabled = crate::startup_trace::enabled();
        let chrome_changed = self.last_chrome_synced != Some((self.theme, self.locale, self.page));
        let prev_service_notice = self.service_notice.is_some();
        let prev_incoming_call = self.active_incoming_call.is_some();
        let prev_rail_counts = self.last_rail_unread_counts;
        let prev_calendar_rev = self.last_calendar_invalidation_revision;
        let prev_other_device_json = Arc::clone(&self.last_other_device_call_json);
        let prev_live_meetings_json = Arc::clone(&self.last_live_meetings_json);
        let prev_reminder_json = Arc::clone(&self.last_calendar_reminder_json);
        let state = self.backend_snapshot();
        let session = self.sync_backend_session(&state, cx);
        let same_session = session.same_session;
        let auth_state_changed = session.auth_state_changed;
        let team_catalog_request_started = session.team_catalog_request_started;
        let auth_feedback_visible = session.auth_feedback_visible;
        let theme = self.theme;
        let locale = self.locale;
        let chat_sync = self.sync_backend_chat(
            &state,
            cx,
            sync_started,
            trace_enabled,
            chrome_changed,
            same_session,
        );
        self.sync_backend_meeting_state(&state, &chat_sync.current_user_id, cx);
        self.sync_calls_sidebar_state(&state, cx);
        let tail_b_us = self.sync_backend_calendar_state(
            &state,
            cx,
            trace_enabled,
            locale,
            chat_sync.avatar_account_ready,
        );
        let tail_c_started = std::time::Instant::now();
        self.sync_backend_team_and_rail_state(
            &state,
            cx,
            team_catalog_request_started,
            chrome_changed,
            theme,
            locale,
        );
        self.sync_backend_account_views(&state, cx, theme, locale, chrome_changed, &chat_sync);
        self.sync_backend_shell_views(
            &state,
            cx,
            theme,
            locale,
            chrome_changed,
            auth_state_changed,
            auth_feedback_visible,
            &chat_sync,
        );
        let tail_c_us = tail_c_started.elapsed().as_micros() as u64;
        let any_chat_changed = chat_sync.catalog_changed
            || chat_sync.next_page_changed
            || chat_sync.sync_updates_changed
            || chat_sync.unread_updates_changed
            || chat_sync.sections_changed
            || chat_sync.messages_changed
            || chat_sync.older_messages_changed
            || chat_sync.newer_messages_changed
            || chat_sync.send_result_changed
            || chat_sync.chat_profiles_changed
            || chat_sync.chat_presence_updates_changed
            || chat_sync.typing_changed
            || chat_sync.current_user_photo_changed
            || chat_sync.media_changed;
        let root_dirty = chrome_changed
            || auth_state_changed
            || team_catalog_request_started
            || auth_feedback_visible
            || any_chat_changed
            || prev_service_notice != self.service_notice.is_some()
            || prev_incoming_call != self.active_incoming_call.is_some()
            || prev_rail_counts != self.last_rail_unread_counts
            || prev_calendar_rev != self.last_calendar_invalidation_revision
            || !Arc::ptr_eq(&prev_other_device_json, &self.last_other_device_call_json)
            || !Arc::ptr_eq(&prev_live_meetings_json, &self.last_live_meetings_json)
            || !Arc::ptr_eq(&prev_reminder_json, &self.last_calendar_reminder_json);
        if trace_enabled {
            let (profiles, known_presence, photo_bytes) = self.chat_profile_cache.metrics();
            let why: String = [
                (chat_sync.catalog_changed, 'c'),
                (chat_sync.next_page_changed, 'n'),
                (chat_sync.sync_updates_changed, 's'),
                (chat_sync.unread_updates_changed, 'u'),
                (chat_sync.sections_changed, 'S'),
                (chat_sync.messages_changed, 'm'),
                (chat_sync.older_messages_changed, 'o'),
                (chat_sync.newer_messages_changed, 'w'),
                (chat_sync.send_result_changed, 'r'),
                (chat_sync.chat_profiles_changed, 'p'),
                (chat_sync.chat_presence_updates_changed, 'P'),
                (chat_sync.typing_changed, 'T'),
                (chat_sync.current_user_photo_changed, 'h'),
                (chat_sync.media_changed, 'M'),
            ]
            .into_iter()
            .filter_map(|(changed, label)| changed.then_some(label))
            .collect();
            crate::startup_trace::event(
                "sync_backend_completed",
                state.startup_generation,
                &crate::startup_trace::next_operation("sync-backend"),
                &format!(
                    "duration_us={} messages_us={} avatar_us={} catalog_us={} chat_update_us={} head_us={} tail_a_us={} tail_b_us={tail_b_us} tail_c_us={tail_c_us} why={why} conversations={} messages={} cached_profiles={profiles} known_presence={known_presence} photo_bytes={photo_bytes} avatar_rows={} root_dirty={root_dirty}",
                    sync_started.elapsed().as_micros(),
                    chat_sync.messages_us,
                    chat_sync.avatar_us,
                    chat_sync.catalog_us,
                    chat_sync.chat_update_us,
                    chat_sync.head_us,
                    chat_sync.tail_a_us,
                    self.chat_catalog.len(),
                    chat_sync.message_count,
                    chat_sync.avatar_row_count,
                ),
            );
        }
        root_dirty
    }

    fn sync_backend_chat_catalog(
        &mut self,
        state: &BackendSnapshot,
        cx: &mut Context<Self>,
        sync_started: std::time::Instant,
        trace_enabled: bool,
        same_session: bool,
    ) -> BackendChatCatalogSync {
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
        let message_send_updates = std::mem::take(&mut backend.message_send_updates);
        let chat_feature_updates = std::mem::take(&mut backend.chat_feature_updates);
        let presence_updates = std::mem::take(&mut backend.chat_presence_updates);
        let custom_avatar_updates = std::mem::take(&mut backend.chat_custom_avatar_updates);
        let detached_message_updates = std::mem::take(&mut backend.detached_chat_message_updates);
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
        BackendChatCatalogSync {
            catalog_changed,
            next_page_changed,
            sync_updates_changed,
            unread_updates_changed,
            sections_changed,
            catalog_projection_needed,
            catalog_projection,
            section_projection,
            effective_selected_chat_id,
            operation,
            profile_updates,
            message_reaction_updates,
            message_send_updates,
            chat_feature_updates,
            presence_updates,
            custom_avatar_updates,
            detached_message_updates,
            avatar_rosters,
            chat_avatar_members_changed,
            refreshed_read_states,
            catalog_us,
            head_us,
        }
    }

    fn sync_backend_chat(
        &mut self,
        state: &BackendSnapshot,
        cx: &mut Context<Self>,
        sync_started: std::time::Instant,
        trace_enabled: bool,
        chrome_changed: bool,
        same_session: bool,
    ) -> BackendChatSync {
        let locale = self.locale;
        let catalog_sync =
            self.sync_backend_chat_catalog(state, cx, sync_started, trace_enabled, same_session);
        self.open_pending_detached_chat_person(state, cx);
        let BackendChatCatalogSync {
            catalog_changed,
            next_page_changed,
            sync_updates_changed,
            unread_updates_changed,
            sections_changed,
            catalog_projection_needed,
            catalog_projection,
            section_projection,
            effective_selected_chat_id,
            operation,
            profile_updates,
            message_reaction_updates,
            message_send_updates,
            chat_feature_updates,
            presence_updates,
            custom_avatar_updates,
            detached_message_updates,
            avatar_rosters,
            chat_avatar_members_changed,
            refreshed_read_states,
            catalog_us,
            head_us,
            ..
        } = catalog_sync;
        self.handle_notification_reply_results(&message_send_updates, cx);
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
        let BackendChatProfileSync {
            current_profile,
            current_user_profile_changed,
            chat_profiles_changed,
            chat_presence_updates_changed,
            chat_auth_state_changed,
            current_user_id,
            current_user_name,
            current_user_photo,
            current_user_presence,
            avatar_account_ready,
            avatar_account_changed,
            current_user_photo_changed,
            structural_avatar_changed,
            next_avatar_data,
            next_message_avatar_profiles,
            avatar_row_count,
            avatar_us,
        } = self.sync_backend_chat_profiles(
            state,
            cx,
            BackendChatProfileInputs {
                catalog_changed,
                next_page_changed,
                sync_updates_changed,
                sections_changed,
                chat_avatar_members_changed,
                profile_updates,
                presence_updates,
                custom_avatar_updates,
                avatar_rosters,
            },
        );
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
        let message_issue_notice =
            if backend_issue_has_key(&state.message_issue, "errors.connection_lost") {
                None
            } else {
                message_issue.clone()
            };
        if trace_enabled && messages_changed {
            crate::startup_trace::event(
                "message_timeline_hydrated",
                state.startup_generation,
                &crate::startup_trace::next_operation("timeline-state"),
                &format!(
                    "message_count={} has_more_older={} selected_chat_present={} selected_chat_hash={}",
                    message_count,
                    state.has_more_older_messages,
                    !state.selected_chat_id.is_empty(),
                    if state.selected_chat_id.is_empty() {
                        "none".to_owned()
                    } else {
                        crate::startup_trace::short_hash(&state.selected_chat_id)
                    }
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
                        current_user_id: current_user_id.clone(),
                        selection_width: 1.,
                        content_json: message.content_json.clone(),
                        outgoing: message.mine,
                        attachment_names: Vec::new(),
                        quote: None,
                        edited: false,
                        format_bold_markdown: false,
                        card_input_values: Default::default(),
                        card_input_fields: Default::default(),
                        card_busy: Default::default(),
                        card_action_notes: Default::default(),
                        card_local_state: Default::default(),
                        card_choice_results: Default::default(),
                        card_choice_queries: Default::default(),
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
        let has_visible_conversations = self.chat.read(cx).has_visible_conversations();
        let chat_loading = !has_visible_conversations
            && (state.busy
                || (state.auth_state == AUTHENTICATED
                    && !state.chat_catalog_initial_sync_complete));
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
                chat_loading,
                Arc::clone(&state.startup_error),
                state.has_more_chats,
                state.loading_more_chats,
            ),
        );
        let chat_meta_changed = self.last_chat_meta_key.as_ref() != Some(&chat_meta_key);
        // A request can start and finish between snapshots. Empty pages still
        // need to release the view's in-flight request and resume pagination.
        let older_page_finished =
            self.last_message_page_revisions.0 != state.message_page_revisions.0;
        let newer_page_finished =
            self.last_message_page_revisions.1 != state.message_page_revisions.1;
        self.last_message_page_revisions = state.message_page_revisions;
        let chat_dirty = chat_meta_changed
            || older_page_finished
            || newer_page_finished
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
            || !message_send_updates.is_empty()
            || !message_reaction_updates.is_empty()
            || !chat_feature_updates.is_empty()
            || !members.is_empty()
            || next_avatar_data.is_some()
            || next_message_avatar_profiles.is_some()
            || current_user_profile_changed;
        let profile_cache_changed = next_avatar_data.is_some()
            || next_message_avatar_profiles.is_some()
            || catalog_projection_needed;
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
                        older_page_finished,
                        &*state.older_messages_json == "[]" && !state.has_more_older_messages,
                        state.loading_newer_messages,
                        newer_page_finished,
                        state.has_more_newer_messages,
                        message_issue.is_none(),
                        cx,
                    );
                    if message_issue_changed {
                        view.set_message_issue(message_issue_notice.clone(), cx);
                    }
                    for result_json in &message_send_updates {
                        if let Ok(result) = serde_json::from_str::<Value>(result_json) {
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
                    for update in &chat_feature_updates {
                        view.apply_chat_feature_update(update, cx);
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
                    if let Some(profiles) = next_message_avatar_profiles {
                        view.replace_message_avatar_profiles(profiles);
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
                    view.set_loading(chat_loading && !view.has_visible_conversations());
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
        if profile_cache_changed
            && !self.active_chat_profile_id.is_empty()
            && let Some(profile) = self
                .chat
                .read(cx)
                .cached_profile_for_user(&self.active_chat_profile_id)
        {
            self.profile_dialog
                .update(cx, |view, cx| view.apply_cached_profile(&profile, cx));
        }
        let chat_update_us = chat_update_started.elapsed().as_micros() as u64;
        if state.auth_state == AUTHENTICATED
            && state.startup_ready
            && self.first_complete_chat_list_generation != Some(state.startup_generation)
        {
            let (cached_profiles, known_presence, photo_bytes) = self.chat_profile_cache.metrics();
            crate::startup_trace::sample(
                "first_complete_chat_list",
                state.startup_generation,
                "gpui",
                &format!(
                    "conversation_rows={} section_count={} selected_chat={} selected_messages={message_count} has_more_local_or_remote={} prepared_avatar_pixels={} cached_profiles={cached_profiles} known_presence={known_presence} photo_bytes={photo_bytes}",
                    self.chat_catalog.len(),
                    self.projected_sections.len(),
                    !effective_selected_chat_id.is_empty(),
                    state.has_more_chats,
                    state.startup_avatar_images.len(),
                ),
            );
            self.backend
                .rust()
                .startup_ui_readiness
                .mark_applied(state.startup_generation);
            crate::startup_trace::event(
                "startup_ui_snapshot_applied",
                state.startup_generation,
                "gpui",
                "",
            );
            self.first_complete_chat_list_generation = Some(state.startup_generation);
        }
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
        // Chat section errors are rendered inline in the chat/section UI.
        // Do not open a global service popover for background state changes:
        // that can surface an old or unrelated sync error over another page.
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
        for (chat_id, messages_json) in detached_message_updates {
            if let Some(entry) = self.detached_chat_windows.get(&chat_id) {
                let messages = project_messages(&messages_json);
                if !messages.is_empty() {
                    let _ = entry.handle.update(cx, |view, _, cx| {
                        view.append_messages(messages, cx);
                    });
                }
            }
        }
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
        BackendChatSync {
            catalog_changed,
            next_page_changed,
            sync_updates_changed,
            unread_updates_changed,
            sections_changed,
            catalog_projection_needed,
            messages_changed,
            older_messages_changed,
            newer_messages_changed,
            send_result_changed,
            chat_profiles_changed,
            message_count,
            messages_us,
            avatar_us,
            catalog_us,
            chat_update_us,
            head_us,
            avatar_row_count,
            structural_avatar_changed,
            chat_presence_updates_changed,
            current_user_profile_changed,
            current_user_photo_changed,
            chat_auth_state_changed,
            typing_changed,
            media_changed,
            avatar_account_ready,
            current_user_id,
            current_user_name,
            current_user_photo,
            current_user_presence,
            current_profile,
            tail_a_us,
        }
    }

    fn sync_backend_chat_profiles(
        &mut self,
        state: &BackendSnapshot,
        cx: &mut Context<Self>,
        inputs: BackendChatProfileInputs,
    ) -> BackendChatProfileSync {
        let BackendChatProfileInputs {
            catalog_changed,
            next_page_changed,
            sync_updates_changed,
            sections_changed,
            chat_avatar_members_changed,
            profile_updates,
            presence_updates,
            custom_avatar_updates,
            avatar_rosters,
        } = inputs;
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
                &current_user_id,
                state.meeting_microphone_enabled,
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
        let next_message_avatar_profiles =
            if structural_avatar_changed || chat_presence_updates_changed {
                Some(if avatar_account_ready {
                    self.chat_profile_cache.project_avatar_profiles()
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
            self.commander
                .update(cx, |view, cx| view.clear_server_suggestions(cx));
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
        let startup_avatar_images_changed = self
            .last_startup_avatar_images
            .as_ref()
            .is_none_or(|previous| !Arc::ptr_eq(previous, &state.startup_avatar_images));
        if startup_avatar_images_changed {
            if state.auth_state == AUTHENTICATED {
                let (image_count, rgba_bytes) = crate::ui::chat::prime_startup_avatar_images(
                    state.startup_avatar_images.iter().cloned(),
                );
                crate::startup_trace::event(
                    "startup_avatar_cache_installed",
                    state.startup_generation,
                    "gpui",
                    &format!("images={image_count} rgba_bytes={rgba_bytes}"),
                );
            }
            self.last_startup_avatar_images = Some(Arc::clone(&state.startup_avatar_images));
        }
        BackendChatProfileSync {
            current_profile,
            current_user_profile_changed,
            chat_profiles_changed,
            chat_presence_updates_changed,
            chat_auth_state_changed,
            current_user_id,
            current_user_name,
            current_user_photo,
            current_user_presence,
            avatar_account_ready,
            avatar_account_changed,
            current_user_photo_changed,
            structural_avatar_changed,
            next_avatar_data,
            next_message_avatar_profiles,
            avatar_row_count,
            avatar_us,
        }
    }

    fn sync_backend_calendar_state(
        &mut self,
        state: &BackendSnapshot,
        cx: &mut Context<Self>,
        trace_enabled: bool,
        locale: Locale,
        avatar_account_ready: bool,
    ) -> u64 {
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
        if events_changed && let Some(tray) = self.native_tray.as_mut() {
            tray.set_upcoming_events(&events, locale);
        }
        if trace_enabled && events_changed {
            crate::startup_trace::event(
                "calendar_projection_received",
                state.startup_generation,
                &crate::startup_trace::next_operation("calendar-ui"),
                &format!(
                    "event_count={} page_active={}",
                    events.len(),
                    self.page == NavigationTarget::Calendar
                ),
            );
        }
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
        let working_hours_changed = arc_str_changed(
            &state.calendar_working_hours_json,
            &self.last_calendar_working_hours_json,
        );
        let work_week_days = if working_hours_changed {
            project_calendar_working_days(&state.calendar_working_hours_json)
        } else {
            Vec::new()
        };
        let mut work_week_days_changed = false;
        if working_hours_changed {
            self.calendar.update(cx, |view, cx| {
                work_week_days_changed = view.set_work_week_days(work_week_days);
                if work_week_days_changed {
                    cx.notify();
                }
            });
            sync_arc_str(
                &mut self.last_calendar_working_hours_json,
                &state.calendar_working_hours_json,
            );
        }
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
            let schedule_categories = project_categories(&state.calendar_categories_json);
            self.schedule_dialog.update(cx, |view, cx| {
                view.set_categories(schedule_categories);
                cx.notify();
            });
            sync_arc_str(
                &mut self.last_calendar_categories_json,
                &state.calendar_categories_json,
            );
        }
        if work_week_days_changed
            && self.last_calendar_view == CalendarViewKind::WorkWeek
            && self.page == NavigationTarget::Calendar
        {
            self.request_calendar_range(0, cx);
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
        if arc_str_changed(
            &state.meeting_prejoin_roster_json,
            &self.last_meeting_prejoin_roster,
        ) {
            if avatar_account_ready {
                self.apply_meeting_prejoin_roster(&state.meeting_prejoin_roster_json, cx);
                sync_arc_str(
                    &mut self.last_meeting_prejoin_roster,
                    &state.meeting_prejoin_roster_json,
                );
            }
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
            self.schedule_dialog.update(cx, |view, cx| {
                if view.saving && !issue.is_empty() {
                    view.set_save_issue(issue.clone());
                    cx.notify();
                } else if view.availability_is_loading() && !issue.is_empty() {
                    view.set_availability_issue(issue.clone());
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
        tail_b_started.elapsed().as_micros() as u64
    }

    fn sync_backend_team_and_rail_state(
        &mut self,
        state: &BackendSnapshot,
        cx: &mut Context<Self>,
        team_catalog_request_started: bool,
        chrome_changed: bool,
        theme: Theme,
        locale: Locale,
    ) {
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
        let current_team_catalog_session = (state.startup_generation, state.auth_state);
        if state.auth_state == AUTHENTICATED
            && !team_catalog_request_started
            && !state.team_catalog_busy
            && self.team_catalog_session == Some(current_team_catalog_session)
        {
            self.team_catalog_projection_session = Some(current_team_catalog_session);
        }
        let projection_session = (state.auth_state == AUTHENTICATED)
            .then_some(current_team_catalog_session)
            .filter(|session| self.team_catalog_projection_session == Some(*session));
        let team_catalog_json = if projection_session.is_some() {
            Arc::clone(&state.team_catalog_json)
        } else {
            crate::app_backend::shared_empty_array_json()
        };
        let team_catalog_changed =
            arc_str_changed(&team_catalog_json, &self.last_team_catalog_json)
                || projection_session != self.team_catalog_projection_session;
        let team_catalog_status = (
            state.team_catalog_busy,
            Arc::clone(&state.team_catalog_issue),
        );
        let team_catalog_status_changed =
            self.last_team_catalog_status.as_ref() != Some(&team_catalog_status);
        if team_catalog_changed {
            let groups = serde_json::from_str::<Vec<TeamChannelGroup>>(&team_catalog_json)
                .unwrap_or_default();
            let team_view_models = groups
                .iter()
                .map(|group| TeamViewModel {
                    id: group.team.id.clone(),
                    name: group.team.display_name.clone(),
                    description: group.team.description.clone().unwrap_or_default(),
                    archived: group.team.is_archived,
                    permissions: Default::default(),
                    channels: group
                        .channels
                        .iter()
                        .map(|channel| ChannelViewModel {
                            id: channel.id.clone(),
                            name: channel.display_name.clone(),
                            description: channel.description.clone().unwrap_or_default(),
                            archived: channel.is_archived,
                            membership_type: channel.membership_type.clone(),
                            pinned: false,
                        })
                        .collect(),
                })
                .collect::<Vec<_>>();
            let channel_rows = groups
                .iter()
                .flat_map(|group| {
                    group
                        .channels
                        .iter()
                        .map(|channel| ChatListChannelViewModel {
                            team_id: channel.team_id.clone(),
                            team_name: group.team.display_name.clone(),
                            channel_id: channel.id.clone(),
                            channel_name: channel.display_name.clone(),
                            team_hidden: false,
                        })
                })
                .collect::<Vec<_>>();
            self.teams.update(cx, |view, cx| {
                view.set_teams(team_view_models, cx);
                view.set_loading(state.team_catalog_busy);
                view.set_issue(non_empty_str(&state.team_catalog_issue));
                cx.notify();
            });
            self.chat.update(cx, |view, cx| {
                view.set_team_channel_rows(channel_rows, cx);
            });
            let selected_channel = self.teams.read_with(cx, |view, _| {
                Some((
                    view.selected_team_id()?.to_owned(),
                    view.selected_channel_id()?.to_owned(),
                    view.selected_channel_name()?.to_owned(),
                ))
            });
            if let Some((team_id, channel_id, channel_name)) = selected_channel {
                self.chat.update(cx, |view, cx| {
                    view.set_selected_team_channel_ids(Some(&team_id), Some(&channel_id), cx);
                });
                Pin::new(&mut self.backend).load_channel_post_threads(
                    team_id.clone(),
                    channel_id.clone(),
                    channel_name,
                    uuid::Uuid::new_v4().to_string(),
                );
                Pin::new(&mut self.backend).load_channel_tabs(
                    team_id,
                    channel_id,
                    uuid::Uuid::new_v4().to_string(),
                );
            }
            sync_arc_str(&mut self.last_team_catalog_json, &team_catalog_json);
            self.team_catalog_projection_session = projection_session;
        }
        if team_catalog_changed || team_catalog_status_changed {
            self.teams.update(cx, |view, cx| {
                view.set_loading(state.team_catalog_busy);
                view.set_issue(non_empty_str(&state.team_catalog_issue));
                cx.notify();
            });
            self.last_team_catalog_status = Some(team_catalog_status);
        }
        let channel_posts_json = Arc::clone(&state.channel_post_threads_json);
        let channel_posts_changed =
            arc_str_changed(&channel_posts_json, &self.last_channel_post_threads_json);
        let channel_issue_changed = arc_str_changed(&state.channel_issue, &self.last_channel_issue);
        if channel_posts_changed
            || channel_issue_changed
            || state.channel_busy != self.last_channel_busy
        {
            let threads = serde_json::from_str::<Vec<ChannelPostThread>>(&channel_posts_json)
                .unwrap_or_default();
            self.teams.update(cx, |view, cx| {
                if channel_posts_changed {
                    view.set_channel_post_threads(threads);
                }
                view.set_channel_busy(state.channel_busy);
                view.set_channel_issue(non_empty_str(&state.channel_issue));
                cx.notify();
            });
            sync_arc_str(
                &mut self.last_channel_post_threads_json,
                &channel_posts_json,
            );
            sync_arc_str(&mut self.last_channel_issue, &state.channel_issue);
            self.last_channel_busy = state.channel_busy;
        }
        if arc_str_changed(
            &state.channel_action_result_json,
            &self.last_channel_action_result_json,
        ) {
            if let Ok(result) = serde_json::from_str::<Value>(&state.channel_action_result_json) {
                let request_id = result
                    .get("requestId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let success = result
                    .get("success")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let issue = result
                    .get("issue")
                    .and_then(Value::as_str)
                    .and_then(non_empty_str);
                self.teams.update(cx, |view, cx| {
                    view.complete_channel_action(&request_id, success, issue, cx);
                });
            }
            sync_arc_str(
                &mut self.last_channel_action_result_json,
                &state.channel_action_result_json,
            );
        }
        let channel_files_json_changed =
            arc_str_changed(&state.channel_files_json, &self.last_channel_files_json);
        let channel_files_status_changed = state.channel_files_busy != self.last_channel_files_busy
            || state.channel_files_request_id != self.last_channel_files_request_id
            || arc_str_changed(&state.channel_files_issue, &self.last_channel_files_issue);
        if channel_files_json_changed || channel_files_status_changed {
            let page = if channel_files_json_changed {
                serde_json::from_str::<crate::domain::teams::ChannelFilesPage>(
                    &state.channel_files_json,
                )
                .ok()
            } else {
                None
            };
            let files_view = self
                .teams
                .read_with(cx, |view, _| view.channel_files_view());
            if let Some(files_view) = files_view {
                let busy = state.channel_files_busy;
                let issue = non_empty_str(&state.channel_files_issue);
                files_view.update(cx, |files, cx| {
                    if let Some(page) = page {
                        files.set_page(page, cx);
                    }
                    files.set_loading(busy);
                    files.set_issue(issue);
                    cx.notify();
                });
            }
            sync_arc_str(&mut self.last_channel_files_json, &state.channel_files_json);
            sync_arc_str(
                &mut self.last_channel_files_request_id,
                &state.channel_files_request_id,
            );
            sync_arc_str(
                &mut self.last_channel_files_issue,
                &state.channel_files_issue,
            );
            self.last_channel_files_busy = state.channel_files_busy;
        }
        let channel_tabs_json_changed =
            arc_str_changed(&state.channel_tabs_json, &self.last_channel_tabs_json);
        let channel_tabs_status_changed = state.channel_tabs_busy != self.last_channel_tabs_busy
            || state.channel_tabs_request_id != self.last_channel_tabs_request_id
            || arc_str_changed(&state.channel_tabs_issue, &self.last_channel_tabs_issue);
        if channel_tabs_json_changed || channel_tabs_status_changed {
            let selected_context = self.teams.read_with(cx, |view, _| {
                Some((
                    view.selected_team_id()?.to_owned(),
                    view.selected_channel_id()?.to_owned(),
                    view.selected_team_name()?.to_owned(),
                    view.selected_channel_name()?.to_owned(),
                ))
            });
            let selected_context_matches = state.auth_state == AUTHENTICATED
                && selected_context
                    .as_ref()
                    .is_some_and(|(team_id, channel_id, _, _)| {
                        team_id.as_str() == state.channel_tabs_team_id.as_ref()
                            && channel_id.as_str() == state.channel_tabs_channel_id.as_ref()
                    });
            if selected_context_matches {
                let tabs = selected_context
                    .as_ref()
                    .and_then(|(team_id, channel_id, team_name, channel_name)| {
                        serde_json::from_str::<Vec<crate::domain::teams::TeamChannelTab>>(
                            &state.channel_tabs_json,
                        )
                        .ok()
                        .map(|tabs| {
                            tabs.into_iter()
                                .map(|tab| crate::ui::teams::TeamTabViewModel {
                                    team_id: team_id.clone(),
                                    channel_id: channel_id.clone(),
                                    team_name: team_name.clone(),
                                    channel_name: channel_name.clone(),
                                    name: tab.display_name,
                                    app_name: tab.app_name.unwrap_or_default(),
                                    url: tab.web_url.unwrap_or_default(),
                                })
                                .collect()
                        })
                    })
                    .unwrap_or_default();
                let busy = state.channel_tabs_busy;
                let issue = non_empty_str(&state.channel_tabs_issue);
                self.teams.update(cx, |view, cx| {
                    view.set_channel_tabs(tabs, busy, issue, cx);
                });
            }
            sync_arc_str(&mut self.last_channel_tabs_json, &state.channel_tabs_json);
            sync_arc_str(
                &mut self.last_channel_tabs_request_id,
                &state.channel_tabs_request_id,
            );
            sync_arc_str(&mut self.last_channel_tabs_issue, &state.channel_tabs_issue);
            self.last_channel_tabs_busy = state.channel_tabs_busy;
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
            self.update_notification_badge(false, cx);
        }
    }

    fn sync_backend_account_views(
        &mut self,
        state: &BackendSnapshot,
        cx: &mut Context<Self>,
        theme: Theme,
        locale: Locale,
        chrome_changed: bool,
        chat: &BackendChatSync,
    ) {
        let current_user_profile_changed = chat.current_user_profile_changed;
        let current_user_photo_changed = chat.current_user_photo_changed;
        let chat_auth_state_changed = chat.chat_auth_state_changed;
        let avatar_account_ready = chat.avatar_account_ready;
        let current_user_id = chat.current_user_id.clone();
        let current_user_name = chat.current_user_name.clone();
        let current_user_photo = chat.current_user_photo.clone();
        let current_user_presence = chat.current_user_presence.clone();
        let current_profile = chat.current_profile.clone();
        let profile_changed = current_user_profile_changed;
        let photo = current_user_photo.as_deref().unwrap_or("");
        let signed_in = state.auth_state == AUTHENTICATED;
        if let Some(tray) = self.native_tray.as_mut() {
            tray.set_presence_state(
                &current_user_presence,
                signed_in && !current_user_id.trim().is_empty(),
            );
        }
        let next_account_id = if signed_in {
            current_user_id.trim().to_owned()
        } else {
            String::new()
        };
        if self.authenticated_account_id != next_account_id {
            self.settings.update(cx, |view, cx| view.reset_absence(cx));
            let previous_account_id =
                std::mem::replace(&mut self.authenticated_account_id, next_account_id.clone());
            self.composer_media_search_tasks.clear();
            self.chat
                .update(cx, |view, cx| view.reset_account_rich_media(cx));
            if !next_account_id.is_empty() {
                let database = self.backend.rust().database.clone();
                let account_id = next_account_id.clone();
                cx.spawn(async move |root, cx| {
                    let database = database.lock().await.clone();
                    let Some(database) = database else { return };
                    let recent_emojis = database
                        .recent_rich_media_emojis(account_id.clone())
                        .await
                        .ok();
                    let recent_stickers = database
                        .recent_rich_media_stickers(account_id.clone())
                        .await
                        .ok();
                    let _ = root.update(cx, |root, cx| {
                        if root.authenticated_account_id == account_id {
                            root.chat.update(cx, |view, cx| {
                                if let Some(recent) = recent_emojis {
                                    view.set_recent_reactions(recent, cx);
                                }
                                if let Some(recent) = recent_stickers {
                                    view.set_recent_sticker_ids(recent, cx);
                                }
                            });
                        }
                    });
                })
                .detach();
            }
            let current_tone = self.appearance_settings.emoji_skin_tone;
            let next_tone = resolve_account_emoji_skin_tone(
                &next_account_id,
                &previous_account_id,
                current_tone,
                &self.account_emoji_skin_tones,
            );
            if !next_account_id.is_empty()
                && !self.account_emoji_skin_tones.contains_key(&next_account_id)
                && previous_account_id.is_empty()
                && next_tone != crate::domain::appearance_settings::EmojiSkinTone::Default
            {
                self.account_emoji_skin_tones
                    .insert(next_account_id.clone(), next_tone);
                if let Err(error) =
                    save_account_emoji_skin_tone(&next_account_id, next_tone, locale)
                {
                    eprintln!("[settings] could not migrate the emoji tone preference: {error}");
                }
            }
            if current_tone != next_tone {
                self.appearance_settings.emoji_skin_tone = next_tone;
                self.apply_theme_locale(cx);
            }
        }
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
            #[cfg(target_os = "linux")]
            self.rail.update(cx, |view, cx| {
                view.set_account_identity(
                    &current_user_name,
                    photo,
                    &current_user_presence,
                    signed_in && !string(&current_profile, "id").trim().is_empty(),
                    cx,
                );
            });
        }
        let account_state: Value =
            serde_json::from_str(&state.account_presence_json).unwrap_or(Value::Null);
        let account_email = value_string(&current_profile, &["mail", "userPrincipalName"]);
        let account_status_message = string(&account_state, "statusMessage");
        let account_work_location = account_state
            .get("workLocation")
            .and_then(Value::as_str)
            .map(str::to_ascii_lowercase)
            .filter(|location| matches!(location.as_str(), "office" | "remote"));
        let account_show_when_messaged = account_state
            .get("showWhenPeopleMessageMe")
            .and_then(Value::as_bool)
            .unwrap_or(true);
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
        self.sync_desktop_notifications(
            state.startup_generation,
            state.auth_state == AUTHENTICATED,
            &current_user_presence,
            state.meeting_call_state.as_ref(),
            cx,
        );
        self.last_account_action_busy = state.account_action_busy;
        sync_arc_str(
            &mut self.last_account_presence_json,
            &state.account_presence_json,
        );
        let account_presence_changed = current_user_presence != self.last_account_menu_presence;
        let organizations_changed =
            arc_str_changed(&state.organizations_json, &self.last_organizations_json);
        let organizations = if organizations_changed || account_changed {
            serde_json::from_str::<Vec<crate::domain::teams::Organization>>(
                &state.organizations_json,
            )
            .unwrap_or_default()
        } else {
            Vec::new()
        };
        let account_email_for_registry = account_email.clone();
        let current_user_id_for_registry = string(&current_profile, "id");
        if chrome_changed
            || account_changed
            || account_presence_changed
            || completed_page.is_some()
            || organizations_changed
        {
            self.last_account_menu_presence
                .clone_from(&current_user_presence);
            self.account_menu.update(cx, |view, cx| {
                view.set_theme_locale(theme, locale, cx);
                view.set_presence(&current_user_presence, cx);
                view.set_work_location(account_work_location.clone(), cx);
                view.set_status_message_visibility(account_show_when_messaged, cx);
                if organizations_changed {
                    view.set_organizations(
                        organizations.clone(),
                        crate::infrastructure::local::instance_tenant().map(str::to_owned),
                        cx,
                    );
                }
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
        sync_arc_str(&mut self.last_organizations_json, &state.organizations_json);
        if completed_page == Some(AccountMenuPage::WorkLocation) {
            self.set_account_profile_open(false, cx);
        }
        sync_arc_str(&mut self.last_profile_json, &state.profile_json);
        if signed_in && (account_changed || organizations_changed) {
            self.sync_authenticated_account_record(
                current_user_id_for_registry,
                current_user_name.clone(),
                account_email_for_registry,
                &organizations,
                cx,
            );
        } else if !signed_in && chat_auth_state_changed {
            self.mark_active_account_signed_out(cx);
        }
        if chrome_changed || account_changed || organizations_changed {
            self.push_accounts_state_to_views(cx);
        }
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
                    if let Some(photo) =
                        non_empty(value_string(&chat_profile, &["photo", "imageUrl"]))
                    {
                        view.photo = Some(photo);
                    }
                    let presence = value_string(&chat_profile, &["presence"]);
                    if !presence.is_empty() {
                        view.presence = presence;
                    }
                    let presence_text = value_string(&chat_profile, &["dialogPresenceText"]);
                    if !presence_text.is_empty() {
                        view.dialog_presence_text = presence_text;
                    }
                    let email = value_string(&chat_profile, &["mail", "userPrincipalName"]);
                    if !email.is_empty() {
                        view.email = email;
                    }
                    let department = value_string(&chat_profile, &["department"]);
                    if !department.is_empty() {
                        view.department = department;
                    }
                    let job_title = value_string(&chat_profile, &["jobTitle"]);
                    if !job_title.is_empty() {
                        view.job_title = job_title;
                    }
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
            let details = serde_json::from_str::<Value>(&state.profile_hover_details_json)
                .unwrap_or(Value::Null);
            let profile_id = string(&details, "id");
            if !self.active_chat_profile_id.is_empty()
                && normalized_chat_user_id(&profile_id)
                    == normalized_chat_user_id(&self.active_chat_profile_id)
                && let Some(profile) = self
                    .chat
                    .read(cx)
                    .cached_profile_for_user(&self.active_chat_profile_id)
            {
                self.profile_dialog
                    .update(cx, |view, cx| view.apply_cached_profile(&profile, cx));
            }
            if !self.active_chat_profile_id.is_empty()
                && normalized_chat_user_id(&profile_id)
                    == normalized_chat_user_id(&self.active_chat_profile_id)
            {
                let presence = string(&details, "availability").to_ascii_lowercase();
                let (last_seen, working_hours, local_time, local_time_label) =
                    crate::ui::chat::profile_schedule_labels(
                        self.locale,
                        &presence,
                        None,
                        Some(&details),
                    );
                let presence_text = (!presence.is_empty()).then(|| {
                    crate::ui::i18n::tr(
                        self.locale,
                        &format!("presence.status.{presence}"),
                        &presence,
                    )
                    .to_string()
                });
                let org_chart = details.get("orgChart");
                let manager = org_chart.and_then(|value| value.get("manager"));
                let reports = org_chart
                    .and_then(|value| value.get("directReports"))
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|person| {
                        let name = person.get("displayName")?.as_str()?.trim();
                        (!name.is_empty()).then(|| {
                            (
                                name.to_owned(),
                                person
                                    .get("jobTitle")
                                    .and_then(Value::as_str)
                                    .unwrap_or_default()
                                    .to_owned(),
                            )
                        })
                    })
                    .collect::<Vec<_>>();
                self.profile_dialog.update(cx, |view, cx| {
                    if !presence.is_empty() {
                        view.presence = presence;
                    }
                    if let Some(presence_text) = presence_text {
                        view.dialog_presence_text = presence_text;
                    }
                    view.status_message = string(&details, "statusMessage");
                    view.out_of_office = details
                        .get("outOfOffice")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    view.out_of_office_message = string(&details, "outOfOfficeMessage");
                    view.work_location = string(&details, "workLocation");
                    if !last_seen.is_empty() {
                        view.last_seen_text = last_seen;
                    }
                    if !working_hours.is_empty() {
                        view.working_hours_text = working_hours;
                    }
                    if !local_time.is_empty() {
                        view.local_time = local_time;
                    }
                    if !local_time_label.is_empty() {
                        view.local_time_label = local_time_label;
                    }
                    view.manager_name = manager
                        .and_then(|person| person.get("displayName"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    view.manager_title = manager
                        .and_then(|person| person.get("jobTitle"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    view.direct_reports = reports;
                    cx.notify();
                });
            }
        }
        sync_arc_str(
            &mut self.last_profile_hover_details_json,
            &state.profile_hover_details_json,
        );
    }

    fn sync_backend_shell_views(
        &mut self,
        state: &BackendSnapshot,
        cx: &mut Context<Self>,
        theme: Theme,
        locale: Locale,
        chrome_changed: bool,
        auth_state_changed: bool,
        auth_feedback_visible: bool,
        chat: &BackendChatSync,
    ) {
        let catalog_changed = chat.catalog_changed;
        let catalog_projection_needed = chat.catalog_projection_needed;
        let structural_avatar_changed = chat.structural_avatar_changed;
        let chat_presence_updates_changed = chat.chat_presence_updates_changed;
        let current_user_profile_changed = chat.current_user_profile_changed;
        let current_user_name = chat.current_user_name.clone();
        let current_profile = chat.current_profile.clone();
        if chrome_changed {
            crate::ui::assets::drain_evicted_tinted_images(cx);
            self.activity_feed.update(cx, |view, cx| {
                view.set_theme_locale(theme, locale, cx);
            });
            self.auth.update(cx, |view, cx| {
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
        if catalog_changed
            || chrome_changed
            || structural_avatar_changed
            || chat_presence_updates_changed
        {
            self.commander.update(cx, |view, cx| {
                view.set_theme_locale(theme, locale, cx);
                let recent_conversations = self
                    .chat_catalog
                    .models()
                    .iter()
                    .take(3)
                    .enumerate()
                    .map(|(index, conversation)| ConversationSearchResult {
                        index,
                        chat_id: conversation.chat_id.clone(),
                        title: conversation.title.clone(),
                        preview: conversation.preview.clone(),
                        date: conversation.time.clone(),
                        group: conversation.group,
                        meeting: conversation.meeting,
                        initials: conversation.initials.clone(),
                        tint: conversation.tint,
                    })
                    .collect();
                let people = self
                    .chat_catalog
                    .project_person_suggestions(&self.chat_profile_cache, 6);
                let avatars = self
                    .chat_catalog
                    .project_recent_avatar_data(&self.chat_profile_cache, 3);
                view.set_suggestions(people, recent_conversations, avatars, cx);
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
            });
        }
        self.last_chrome_synced = Some((theme, locale, self.page));
        if self.search_results_visible && search_inputs_changed {
            self.update_search_results(cx);
        }
        // Authenticated starts reuse the shell that was opened while checking
        // the cached session. Local data is projected into it as the snapshot
        // arrives.
        if state.auth_state == AUTHENTICATED
            && !auth_feedback_visible
            && !self.main_window_presented
            && !self.start_hidden
        {
            self.open_main_window(cx);
        }
    }

    fn sync_backend_session(
        &mut self,
        state: &BackendSnapshot,
        cx: &mut Context<Self>,
    ) -> BackendSessionSync {
        if state.activity_feed_revision != self.last_activity_feed_revision {
            self.last_activity_feed_revision = state.activity_feed_revision;
            if state.auth_state == AUTHENTICATED {
                self.refresh_activity_feed_view(cx);
            }
        }
        let session = (state.startup_generation, state.auth_state);
        let same_session = self.detached_chat_session == Some(session);
        self.sync_detached_chat_session(session, cx);
        let auth_state_changed = self.last_auth_state != state.auth_state;
        self.last_auth_state = state.auth_state;
        let capabilities = self.backend.rust().auth.capabilities();
        let mut team_catalog_request_started = false;
        if state.auth_state == AUTHENTICATED {
            let team_catalog_session = (state.startup_generation, state.auth_state);
            if self.team_catalog_session != Some(team_catalog_session) {
                self.team_catalog_session = Some(team_catalog_session);
                self.team_catalog_projection_session = None;
                Pin::new(&mut self.backend).set_team_catalog_json("[]".into());
                Pin::new(&mut self.backend).set_team_catalog_issue(String::new());
                if capabilities.teams_and_channels {
                    team_catalog_request_started = true;
                    Pin::new(&mut self.backend).load_team_catalog();
                }
                self.load_chat_list_settings_for_session(state.startup_generation, cx);
            }
        } else {
            if self.team_catalog_session.is_some() {
                let invalidated_request = uuid::Uuid::new_v4().to_string();
                Pin::new(&mut self.backend).set_channel_tabs_request_id(invalidated_request);
                Pin::new(&mut self.backend).set_channel_tabs_team_id(String::new());
                Pin::new(&mut self.backend).set_channel_tabs_channel_id(String::new());
                Pin::new(&mut self.backend).set_channel_tabs_json("[]".into());
                Pin::new(&mut self.backend).set_channel_tabs_issue(String::new());
                Pin::new(&mut self.backend).set_channel_tabs_busy(false);
            }
            self.team_catalog_session = None;
        }
        if auth_state_changed {
            self.reset_message_search(cx);
            if state.auth_state == AUTHENTICATED && capabilities.calendar {
                self.request_calendar_range(0, cx);
            }
            if state.auth_state != AUTHENTICATED {
                self.activity_feed.update(cx, |view, cx| {
                    view.set_snapshot(
                        crate::application::activity_badge::ActivityFeedSnapshot::default(),
                        cx,
                    );
                });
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
        self.screen = match state.auth_state {
            AUTH_ANONYMOUS | AUTH_ERROR => WindowScreen::Authentication,
            AUTHENTICATED => WindowScreen::Main,
            AUTH_CHECKING => WindowScreen::Main,
            _ => WindowScreen::Authentication,
        };

        let login_completed = (auth_state_changed
            || (self.reauth_in_progress && !state.reauth_in_progress && !state.reauth_required))
            && state.auth_state == AUTHENTICATED
            && state.auth_error_code == 0
            && !self.last_auth_url.is_empty()
            && self.authentication_window.is_some();
        if login_completed {
            self.auth
                .update(cx, |view, cx| view.set_completed(true, cx));
            self.auth_completion_feedback = Some(cx.spawn(async move |root, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(650))
                    .await;
                let _ = root.update(cx, |root, cx| {
                    root.auth_completion_feedback = None;
                    root.sync_backend(cx);
                    cx.notify();
                });
            }));
        }
        let auth_feedback_visible = self.auth_completion_feedback.is_some();
        self.reauth_required = state.auth_state == AUTHENTICATED && state.reauth_required;
        self.reauth_in_progress = state.auth_state == AUTHENTICATED && state.reauth_in_progress;
        self.teams_connectivity_banner_visible =
            state.auth_state == AUTHENTICATED && state.teams_connectivity_banner_visible;
        self.teams_reconnect_in_progress =
            state.auth_state == AUTHENTICATED && state.teams_reconnect_in_progress;

        let auth_url_changed = arc_str_changed(&state.auth_url, &self.last_auth_url);
        if state.auth_state == AUTHENTICATED
            && state.reauth_in_progress
            && !state.auth_url.is_empty()
            && self.authentication_window.is_none()
            && !self.start_hidden
        {
            self.open_authentication_window(cx);
        }
        let reauth_error = state.auth_state == AUTHENTICATED
            && state.auth_error_code != 0
            && (self.authentication_window.is_some()
                || self.is_opening_window(WindowRole::Authentication));
        let auth_busy = state.busy || state.reauth_in_progress;
        let auth_ui_key = (
            state.auth_error_code,
            auth_busy,
            Arc::clone(&state.startup_error),
            Arc::clone(&state.auth_url),
            Arc::clone(&state.auth_user_code),
            Arc::clone(&state.auth_verification_uri),
            state.reauth_in_progress || reauth_error,
        );
        if self.last_auth_ui_key.as_ref() != Some(&auth_ui_key) {
            self.last_auth_ui_key = Some(auth_ui_key);
            self.auth.update(cx, |view, cx| {
                view.set_startup_state(
                    auth_busy,
                    state.auth_error_code,
                    non_empty_str(&state.startup_error),
                    cx,
                );
                view.set_login_details(
                    non_empty_str(&state.auth_url),
                    non_empty_str(&state.auth_user_code),
                    non_empty_str(&state.auth_verification_uri),
                    state.reauth_in_progress || reauth_error,
                    cx,
                );
            });
        }
        if auth_url_changed {
            sync_arc_str(&mut self.last_auth_url, &state.auth_url);
        }
        match state.auth_state {
            AUTH_ANONYMOUS | AUTH_ERROR => {
                self.cancel_window_open(WindowRole::Main);
                self.close_main_window(cx);
                if !self.start_hidden
                    && (auth_state_changed || self.authentication_window.is_none())
                {
                    self.open_authentication_window(cx);
                }
            }
            AUTH_CHECKING if !auth_feedback_visible => {
                if !self.start_hidden && !self.main_window_presented {
                    self.open_main_window(cx);
                }
            }
            AUTHENTICATED if !auth_feedback_visible => {
                if self.main_window_presented {
                    if !state.reauth_in_progress && !reauth_error {
                        self.close_authentication_window(cx);
                    }
                } else if !self.start_hidden {
                    self.open_main_window(cx);
                }
            }
            _ => {}
        }

        BackendSessionSync {
            same_session,
            auth_state_changed,
            team_catalog_request_started,
            auth_feedback_visible,
        }
    }

    fn sync_backend_meeting_state(
        &mut self,
        state: &BackendSnapshot,
        current_user_id: &str,
        cx: &mut Context<Self>,
    ) {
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
                    let event_id = string(&value, "eventId");
                    let trigger_at = value
                        .get("triggerAtMs")
                        .and_then(Value::as_i64)
                        .unwrap_or_default();
                    self.show_meeting_toast(
                        MeetingToastData {
                            is_test: false,
                            notification_id: format!("{event_id}:{trigger_at}"),
                            title,
                            starts_at: string(&value, "startsAt"),
                            organizer_name: string(&value, "organizerName"),
                            join_url: string(&value, "joinUrl"),
                            chat_target: string(&value, "chatTarget"),
                        },
                        cx,
                    );
                }
            }
        }
        if state.calendar_invalidation_revision != self.last_calendar_invalidation_revision {
            self.last_calendar_invalidation_revision = state.calendar_invalidation_revision;
        }
        if arc_str_changed(&state.incoming_call_json, &self.last_incoming_call_json) {
            sync_arc_str(&mut self.last_incoming_call_json, &state.incoming_call_json);
            self.active_incoming_call = serde_json::from_str(&state.incoming_call_json).ok();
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
            let next_live_meetings = serde_json::from_str::<
                Vec<crate::application::live_meeting_monitor::LiveMeetingInfo>,
            >(&state.live_meetings_json)
            .unwrap_or_default();
            let live_threads: HashSet<String> = next_live_meetings
                .iter()
                .map(|m| m.thread_id.clone())
                .collect();
            self.seen_live_meeting_notice_threads
                .retain(|thread_id| live_threads.contains(thread_id));
            let newly_started = next_live_meetings
                .iter()
                .find(|meeting| {
                    !self
                        .seen_live_meeting_notice_threads
                        .contains(&meeting.thread_id)
                })
                .cloned();
            self.seen_live_meeting_notice_threads
                .extend(live_threads.iter().cloned());
            self.active_live_meetings = next_live_meetings;
            let live_for_chat = self.active_live_meetings.clone();
            self.calendar.update(cx, |view, cx| {
                view.set_live_meeting_threads(live_threads, cx)
            });
            self.chat
                .update(cx, |view, cx| view.set_live_meetings(live_for_chat, cx));
            if let Some(meeting) = newly_started {
                let participant_detail = match meeting.participant_count {
                    Some(count) if count > 1 => {
                        let count = count.to_string();
                        tr_args(
                            self.locale,
                            "meeting.startedPeople",
                            "Reunião iniciada · {count} pessoas na chamada",
                            [("count", count.as_str())],
                        )
                        .to_string()
                    }
                    Some(1) => tr(
                        self.locale,
                        "meeting.startedOneWaiting",
                        "Reunião iniciada · 1 pessoa aguardando",
                    )
                    .to_string(),
                    _ => {
                        tr(self.locale, "meeting.startedNow", "Reunião iniciada agora").to_string()
                    }
                };
                self.show_meeting_toast(
                    MeetingToastData {
                        is_test: false,
                        notification_id: format!("live:{}", meeting.thread_id),
                        title: meeting.title,
                        starts_at: String::new(),
                        organizer_name: participant_detail,
                        join_url: meeting.join_url.unwrap_or_default(),
                        chat_target: meeting.thread_id,
                    },
                    cx,
                );
            }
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
                            tr(self.locale, "meeting.instantTitle", "Reunião instantânea")
                                .to_string()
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
                        self.resume_prejoin_camera(cx);
                    }
                    Some(PendingMeetingAction::JoinAfterCreate { attempt }) => {
                        self.meeting_join_url = string(&result, "joinUrl");
                        if self.meeting_join_url.trim().is_empty() {
                            crate::startup_trace::meeting_event(
                                "meeting_flow",
                                state.meeting_generation,
                                &operation,
                                "phase=join_url_validation outcome=error error_code=meeting_join_url_missing",
                            );
                            self.fail_meeting_join(
                                attempt,
                                crate::errors::ui_issue_json_retryable("meeting_request"),
                                cx,
                            );
                        } else {
                            self.meeting_data_json = result
                                .get("meetingData")
                                .map(Value::to_string)
                                .unwrap_or_else(|| "{}".into());
                            let title = string(&result, "title");
                            let title = if title.is_empty() {
                                tr(self.locale, "meeting.instantTitle", "Reunião instantânea")
                                    .to_string()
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
                            let meeting_data_json = self.meeting_data_json.clone();
                            self.meeting.update(cx, |view, cx| {
                                view.set_prejoin_data(cx, title, url);
                                view.set_prejoin_create_on_join(cx, false);
                                view.set_invite_on_join(true);
                            });
                            let created = crate::application::meeting_join::CreatedMeeting {
                                join_url: self.meeting_join_url.clone(),
                                meeting_data_json,
                                title: string(&result, "title"),
                            };
                            if let Some(step) = self
                                .meeting_join_controller
                                .meeting_created(attempt, created)
                            {
                                self.dispatch_join_step(attempt, step, cx);
                            }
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
                    Some(PendingMeetingAction::Prejoin) => {
                        self.meeting.update(cx, |view, cx| {
                            crate::startup_trace::meeting_event(
                                "meeting_flow",
                                state.meeting_generation,
                                &operation,
                                &format!("phase=prejoin_error_displayed issue_key={issue_key}"),
                            );
                            view.set_prejoin_join_status(cx, false, issue);
                        });
                        self.resume_prejoin_camera(cx);
                    }
                    Some(PendingMeetingAction::JoinAfterCreate { attempt }) => {
                        crate::startup_trace::meeting_event(
                            "meeting_flow",
                            state.meeting_generation,
                            &operation,
                            &format!("phase=connecting_create_error issue_key={issue_key}"),
                        );
                        self.fail_meeting_join(attempt, issue, cx);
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
        self.sync_backend_live_call_state(state, current_user_id, cx);
    }

    fn observe_call_report_state(&mut self, state: &BackendSnapshot, cx: &mut Context<Self>) {
        let call_state = state.meeting_call_state.as_ref();
        if self.call_report_started_at.is_none() && matches!(call_state, "starting" | "connecting")
        {
            self.call_report_started_at = Some(Utc::now());
            self.call_report_started_clock = Some(std::time::Instant::now());
            self.call_report_timeline.clear();
            self.call_report_network_samples.clear();
            self.call_report_last_state = None;
            self.call_report_last_network = None;
            self.call_report_offer_created = false;
            self.call_report_answer_received = false;
            self.call_report_audio_negotiated = false;
            self.call_report_video_negotiated = false;
            self.call_report_camera_used = false;
            self.call_report_screen_sharing_used = false;
            self.call_report_microphone_capture_observed = false;
            self.call_report_remote_audio_received = false;
            if !self.settings_test_call_active {
                let (microphone, speaker) = self
                    .settings
                    .read_with(cx, |view, _| view.selected_device_route_names());
                self.settings_test_call_microphone = microphone;
                self.settings_test_call_speaker = speaker;
            }
        }
        let Some(started) = self.call_report_started_clock else {
            return;
        };
        let elapsed_ms = started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
        if self.call_report_last_state.as_deref() != Some(call_state) {
            let result = match call_state {
                "starting" => "starting",
                "connecting" => "connecting",
                "connected" => "connected",
                "reconnecting" => "reconnecting",
                "ended" => "ended",
                "failed" => "failed",
                "idle" => "idle",
                _ => "unknown",
            };
            self.call_report_timeline
                .push(crate::application::call_report::CallReportEvent {
                    at_ms: elapsed_ms,
                    phase: "connection".into(),
                    result: result.into(),
                });
            self.call_report_last_state = Some(call_state.to_owned());
        }
        let network_json = state.meeting_call_network_json.as_ref();
        if self.call_report_last_network.as_deref() != Some(network_json) {
            if let Ok(network) = serde_json::from_str::<Value>(network_json) {
                let connection_state = network
                    .get("connectionState")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown");
                let connection_state = match connection_state {
                    "connected" | "connecting" | "reconnecting" | "failed" | "unknown" => {
                        connection_state
                    }
                    _ => "unknown",
                };
                let sample = crate::application::call_report::CallReportNetworkSample {
                    at_ms: elapsed_ms,
                    connection_state: connection_state.to_owned(),
                    round_trip_ms: network
                        .get("rttMs")
                        .and_then(Value::as_f64)
                        .map(|value| value as f32)
                        .filter(|value| value.is_finite()),
                    packet_loss_percent: network
                        .get("packetLoss")
                        .and_then(Value::as_f64)
                        .map(|value| value as f32)
                        .filter(|value| value.is_finite()),
                    jitter_ms: network
                        .get("jitterMs")
                        .and_then(Value::as_f64)
                        .map(|value| value as f32)
                        .filter(|value| value.is_finite()),
                    bitrate_kbps: network
                        .get("sendBitrateKbps")
                        .or_else(|| network.get("bitrateKbps"))
                        .and_then(Value::as_u64)
                        .and_then(|value| u32::try_from(value).ok()),
                };
                if self.call_report_network_samples.len() < 2_000 {
                    self.call_report_network_samples.push(sample);
                }
                self.call_report_microphone_capture_observed |= network
                    .get("microphoneCaptureObserved")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                self.call_report_offer_created |= network
                    .get("offerCreated")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                self.call_report_answer_received |= network
                    .get("answerReceived")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                self.call_report_audio_negotiated |= network
                    .get("audioMediaNegotiated")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                self.call_report_video_negotiated |= network
                    .get("videoMediaNegotiated")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                self.call_report_remote_audio_received |= network
                    .get("remoteAudioReceived")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
            }
            self.call_report_last_network = Some(network_json.to_owned());
        }
        self.call_report_camera_used |= state.meeting_camera_enabled;
        self.call_report_screen_sharing_used |= state.meeting_screen_share_active;
    }

    fn sync_backend_live_call_state(
        &mut self,
        state: &BackendSnapshot,
        current_user_id: &str,
        cx: &mut Context<Self>,
    ) {
        self.observe_call_report_state(state, cx);
        let meeting_live_key = (
            Arc::clone(&state.meeting_call_state),
            Arc::clone(&state.meeting_call_issue),
            Arc::clone(&state.meeting_call_roster_json),
            Arc::clone(&state.meeting_call_network_json),
            Arc::clone(&state.meeting_call_media_status_json),
            state.meeting_microphone_enabled,
            (state.meeting_camera_enabled, state.meeting_camera_requested),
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
            let join_observation = pending_join_matches.then(|| {
                self.meeting_join_controller.observe_call(
                    &state.meeting_call_request_id,
                    crate::application::meeting_join::CallObservation {
                        state: crate::application::meeting_join::CallStateKind::parse(
                            state.meeting_call_state.as_ref(),
                        ),
                        in_lobby: false,
                    },
                )
            });
            let join_observation = join_observation.flatten();
            let (join_attempt, join_outcome) = join_observation
                .map(|(attempt, outcome)| (Some(attempt), Some(outcome)))
                .unwrap_or((None, None));
            let enter_live =
                join_outcome == Some(crate::application::meeting_join::JoinOutcome::EnterMeeting);
            let join_failed =
                join_outcome == Some(crate::application::meeting_join::JoinOutcome::Failed);
            if enter_live {
                self.meeting_call_was_connected = true;
                self.meeting_end_sound_played = false;
                self.meeting_leave_window_closed_optimistically = false;
                self.pending_meeting_join = None;
                if self.notifications.preferences.sound {
                    crate::infrastructure::local::sound_cues::play(
                        crate::infrastructure::local::sound_cues::SoundCue::CallJoining,
                        self.device_settings.speaker_id.clone(),
                    );
                }
                if self.settings_test_call_active {
                    self.settings_test_call_bot_connected = true;
                }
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
                    current_user_id,
                    state.meeting_microphone_enabled,
                )
            };
            let network = project_meeting_network(&state.meeting_call_network_json);
            let meeting_locked = project_meeting_locked(&state.meeting_call_roster_json);
            self.meeting.update(cx, |view, cx| {
                view.set_live_state(
                    cx,
                    state.meeting_call_state.as_ref(),
                    state.meeting_call_issue.as_ref(),
                    participants,
                    state.meeting_microphone_enabled,
                    state.meeting_camera_enabled,
                    state.meeting_camera_requested,
                    state.meeting_screen_share_active,
                );
                view.set_live_network_stats(cx, network);
                if let Some(locked) = meeting_locked {
                    view.set_live_meeting_locked(cx, locked);
                }
                view.set_live_media_status_json(cx, state.meeting_call_media_status_json.as_ref());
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
                if let Some(attempt) = join_attempt {
                    let issue = if state.meeting_call_issue.is_empty() {
                        crate::errors::ui_issue_json("meeting_request")
                    } else {
                        state.meeting_call_issue.to_string()
                    };
                    self.fail_meeting_join(attempt, issue, cx);
                }
            }
        }
        // Evaluate teardown completion on every backend sync, not only when
        // the visible state string changes: a remote end callback can publish
        // `ended` while the call worker is still cleaning up, and the worker
        // slot is cleared later without changing that string again.
        let call_worker_active = self
            .backend
            .rust()
            .meeting_call_commands
            .lock()
            .map(|commands| commands.is_some())
            .unwrap_or(true);
        let terminal_after_teardown = matches!(
            state.meeting_call_state.as_ref(),
            "failed" | "ended" | "idle"
        ) && !call_worker_active;
        if self.meeting_leave_window_closed_optimistically
            && state.meeting_call_state.as_ref() == "failed"
            && call_worker_active
        {
            // Local media was stopped, but remote leave could not be
            // confirmed. Restore the live window so the user can see the
            // issue and retry instead of leaving the call hidden.
            self.meeting_leave_window_closed_optimistically = false;
            self.meeting_end_sound_played = false;
            self.open_live_meeting_window(cx);
        }
        if self.meeting_call_was_connected && terminal_after_teardown {
            if self.notifications.preferences.sound && !self.meeting_end_sound_played {
                self.meeting_end_sound_played = true;
                let cue = if state.meeting_call_state.as_ref() == "failed" {
                    crate::infrastructure::local::sound_cues::SoundCue::CallDropped
                } else {
                    crate::infrastructure::local::sound_cues::SoundCue::CallLeft
                };
                crate::infrastructure::local::sound_cues::play(
                    cue,
                    self.device_settings.speaker_id.clone(),
                );
            }
            self.complete_meeting_with_feedback(cx);
        }
        if arc_str_changed(
            &state.meeting_call_reactions_json,
            &self.last_meeting_reactions_json,
        ) {
            sync_arc_str(
                &mut self.last_meeting_reactions_json,
                &state.meeting_call_reactions_json,
            );
            let reactions =
                serde_json::from_str::<Vec<crate::domain::meeting::LiveMeetingReaction>>(
                    &state.meeting_call_reactions_json,
                )
                .unwrap_or_default();
            self.meeting.update(cx, |view, cx| {
                view.set_live_reactions(cx, reactions);
            });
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
            let preview_status = crate::ui::shared::CameraPreviewStatus::from_backend(
                camera_preview_state,
                state.meeting_camera_preview_issue.as_ref(),
            );
            let preview_issue = state.meeting_camera_preview_issue.clone();
            let preview_image = state.meeting_camera_preview_image.clone();
            self.settings.update(cx, |view, cx| {
                view.set_device_camera_preview(
                    preview_status,
                    preview_issue.to_string(),
                    preview_image,
                    cx,
                );
            });
            if camera_preview_state == CameraPreviewState::Error
                && previous_camera_state != CameraPreviewState::Error
            {
                self.refresh_prejoin_devices(cx);
            }
            self.last_meeting_camera_preview_image_id = camera_preview_image_id;
        }
    }

    pub(super) fn update_search_results(&mut self, cx: &mut Context<Self>) {
        let _profile =
            crate::dev_profiling::profile_scope("ui.app.root.backend_sync.update_search_results");
        let events =
            project_calendar_search_results(&self.backend.rust().calendar_search_json, self.locale);
        let (people, files) = self.search.read_with(cx, |view, _| {
            (view.results.people.clone(), view.results.files.clone())
        });
        let (team_names, channel_names) = self.teams.read_with(cx, |view, _| view.search_index());
        self.search.update(cx, |view, cx| {
            let query = view.query.trim().to_lowercase();
            let results = SearchResults {
                messages: std::mem::take(&mut view.results.messages),
                people,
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
                        chat_id: item.chat_id.clone(),
                        title: item.title.clone(),
                        preview: item.preview.clone(),
                        date: item.time.clone(),
                        group: item.group,
                        meeting: item.meeting,
                        initials: item.initials.clone(),
                        tint: item.tint,
                    })
                    .collect(),
                teams: team_names
                    .into_iter()
                    .map(|name| TeamSearchResult {
                        name,
                        tint: Theme::dark().avatar_palette_color(0),
                    })
                    .collect(),
                channels: channel_names
                    .into_iter()
                    .map(|(team_name, name)| ChannelSearchResult { team_name, name })
                    .collect(),
                files,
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

fn resolve_account_emoji_skin_tone(
    next_account_id: &str,
    previous_account_id: &str,
    current_tone: crate::domain::appearance_settings::EmojiSkinTone,
    account_tones: &HashMap<String, crate::domain::appearance_settings::EmojiSkinTone>,
) -> crate::domain::appearance_settings::EmojiSkinTone {
    use crate::domain::appearance_settings::EmojiSkinTone;

    if next_account_id.is_empty() {
        return EmojiSkinTone::Default;
    }
    if let Some(tone) = account_tones.get(next_account_id) {
        return *tone;
    }
    if previous_account_id.is_empty() {
        current_tone
    } else {
        EmojiSkinTone::Default
    }
}

#[cfg(test)]
mod appearance_account_tests {
    use super::resolve_account_emoji_skin_tone;
    use crate::domain::appearance_settings::EmojiSkinTone;
    use std::collections::HashMap;

    #[test]
    fn emoji_tone_restores_per_account_and_does_not_leak_on_switch() {
        let mut tones = HashMap::new();
        tones.insert("account-a".to_owned(), EmojiSkinTone::MediumDark);
        assert_eq!(
            resolve_account_emoji_skin_tone("account-a", "account-b", EmojiSkinTone::Light, &tones,),
            EmojiSkinTone::MediumDark
        );
        assert_eq!(
            resolve_account_emoji_skin_tone(
                "account-b",
                "account-a",
                EmojiSkinTone::MediumDark,
                &tones,
            ),
            EmojiSkinTone::Default
        );
    }

    #[test]
    fn first_signed_in_account_inherits_an_unscoped_local_choice_once() {
        assert_eq!(
            resolve_account_emoji_skin_tone("account-a", "", EmojiSkinTone::Light, &HashMap::new(),),
            EmojiSkinTone::Light
        );
    }
}
