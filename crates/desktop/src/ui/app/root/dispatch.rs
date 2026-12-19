use super::*;

impl AppRoot {
    fn mark_activity_feed_seen(&mut self, cx: &mut Context<Self>) {
        let _profile =
            crate::dev_profiling::profile_scope("ui.app.root.dispatch.mark_activity_feed_seen");
        let backend = self.backend.rust();
        let activity_snapshot = Arc::clone(&backend.activity_feed_snapshot);
        let database_slot = Arc::clone(&backend.database);
        let startup_generation = Arc::clone(&backend.startup_generation);
        let expected_generation = startup_generation.load(Ordering::Acquire);
        let seen_at_ms = Utc::now().timestamp_millis();

        cx.spawn(async move |root, cx| {
            if startup_generation.load(Ordering::Acquire) != expected_generation {
                return;
            }
            let database = database_slot.lock().await.clone();
            let (snapshot, changed) = {
                let mut current = activity_snapshot.lock().await;
                let changed = current.mark_seen_locally(seen_at_ms);
                let snapshot = current.clone();
                if changed && let Some(database) = database {
                    let _ = database.save_activity_feed_snapshot(snapshot.clone()).await;
                }
                (snapshot, changed)
            };
            let bell_count = snapshot.bell_count();
            let _ = root.update(cx, |root, cx| {
                if startup_generation.load(Ordering::Acquire) != expected_generation {
                    return;
                }
                root.activity_feed
                    .update(cx, |view, cx| view.set_snapshot(snapshot, cx));
                if changed || root.last_rail_unread_counts.1 != bell_count {
                    let chat_count = root.last_rail_unread_counts.0;
                    root.last_rail_unread_counts = (chat_count, bell_count);
                    root.rail.update(cx, |view, cx| {
                        view.set_unread_counts(chat_count, bell_count, cx)
                    });
                    Pin::new(&mut root.backend).set_activity_unread_count(bell_count);
                    root.update_notification_badge(false, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn set_account_profile_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.account_profile_open = open;
        #[cfg(target_os = "linux")]
        self.rail
            .update(cx, |view, cx| view.set_account_menu_open(open, cx));

        if open {
            self.account_action_page = None;
            self.account_menu.update(cx, |view, cx| view.open(cx));
        } else {
            self.account_menu.update(cx, |view, cx| view.close(cx));
        }
    }

    fn toggle_account_profile(&mut self, cx: &mut Context<Self>) {
        self.set_account_profile_open(!self.account_profile_open, cx);
    }

    pub(super) fn handle_intent(&mut self, intent: AppIntent, cx: &mut Context<Self>) {
        let _profile = crate::dev_profiling::profile_scope("ui.app.root.dispatch.handle_intent");
        let was_searching = self.search_results_visible;
        let was_settings = self.page == NavigationTarget::Settings;
        match intent {
            AppIntent::IncomingCall {
                call_id,
                generation,
                action,
            } => self.handle_incoming_call_action(call_id, generation, action, cx),
            AppIntent::Navigation(intent) => match intent {
                NavigationIntent::ProfileRequested => self.toggle_account_profile(cx),
                NavigationIntent::Navigate(NavigationTarget::Calls) => {
                    self.page = NavigationTarget::Calls;
                    self.search_results_visible = false;
                    self.rail
                        .update(cx, |view, cx| view.set_page(NavigationTarget::Calls, cx));
                    self.chat
                        .update(cx, |view, cx| view.set_calls_open(true, cx));
                }
                NavigationIntent::Navigate(target) => {
                    self.page = target;
                    self.search_results_visible = false;
                    self.rail.update(cx, |view, cx| view.set_page(target, cx));
                    if target == NavigationTarget::Activity {
                        self.activity_feed
                            .update(cx, |view, cx| view.select_first(cx));
                        self.mark_activity_feed_seen(cx);
                    }
                    if target == NavigationTarget::Calendar {
                        self.request_calendar_range(0, cx);
                    }
                }
                NavigationIntent::OpenExternal(service) => {
                    let message = match service {
                        NavigationTarget::VivaEngage => "Viva Engage".to_owned(),
                        NavigationTarget::OneDrive => "OneDrive".to_owned(),
                        _ => tr(self.locale, "app.externalService", "Serviço externo").to_string(),
                    };
                    self.open_service_info(message, cx);
                }
            },
            AppIntent::TopBar(intent) => match intent {
                TopBarIntent::CommanderPrefetchRequested => {
                    self.prefetch_commander_suggestions(cx);
                }
                TopBarIntent::CommanderRequested => {
                    let query = self.commander.read_with(cx, |view, _| view.query.clone());
                    let search_query = if self.backend.rust().auth_state == AUTHENTICATED {
                        query.as_str()
                    } else {
                        ""
                    };
                    self.request_calendar_search(search_query);
                    self.commander
                        .update(cx, |view, cx| view.set_open(true, cx));
                    self.request_global_message_search(0, cx);
                }
                TopBarIntent::ProfileRequested => {
                    self.toggle_account_profile(cx);
                }
                TopBarIntent::SettingsRequested => {
                    self.page = NavigationTarget::Settings;
                    self.search_results_visible = false;
                }
                TopBarIntent::AboutRequested => {
                    self.about_dialog.update(cx, |view, cx| view.open(cx));
                }
                TopBarIntent::WindowBoundsChanged {
                    x,
                    y,
                    width,
                    height,
                    maximized,
                } => save_window_preferences_values(x, y, width, height, maximized),
                TopBarIntent::ToggleWindowSize | TopBarIntent::MinimizeWindow => {}
                TopBarIntent::CloseWindow => self.minimize_main_window(cx),
            },
            AppIntent::Tray(action) => match action {
                TrayAction::SetPresence(availability) => {
                    self.open_main_window(cx);
                    if Pin::new(&mut self.backend)
                        .set_account_presence(availability.to_owned(), "oneDay".to_owned())
                    {
                        self.sync_backend(cx);
                    }
                }
                TrayAction::OpenCalendar => {
                    self.open_main_window(cx);
                    self.page = NavigationTarget::Calendar;
                    self.search_results_visible = false;
                    self.rail
                        .update(cx, |view, cx| view.set_page(NavigationTarget::Calendar, cx));
                    self.request_calendar_range(0, cx);
                }
                TrayAction::OpenCalendarEvent(event_id) => {
                    self.open_main_window(cx);
                    self.page = NavigationTarget::Calendar;
                    self.search_results_visible = false;
                    self.rail
                        .update(cx, |view, cx| view.set_page(NavigationTarget::Calendar, cx));
                    if let Some(event) = self.find_calendar_event(&event_id, cx) {
                        self.calendar.update(cx, |view, cx| {
                            view.display_date = event.event_date;
                            view.selected_date = event.event_date;
                            cx.notify();
                        });
                        self.request_calendar_range(0, cx);
                        self.open_calendar_event(
                            &event.event_id,
                            &event.title,
                            Some(event.event_date),
                            None,
                            cx,
                        );
                    } else {
                        self.request_calendar_range(0, cx);
                        self.open_calendar_event(&event_id, "", None, None, cx);
                    }
                }
                TrayAction::NewMessage => {
                    self.open_main_window(cx);
                    self.page = NavigationTarget::Chat;
                    self.search_results_visible = false;
                    self.rail
                        .update(cx, |view, cx| view.set_page(NavigationTarget::Chat, cx));
                    self.chat.update(cx, |view, cx| view.open_new_chat(cx));
                }
                TrayAction::NewMessageInNewWindow => {
                    self.open_main_window(cx);
                    self.page = NavigationTarget::Chat;
                    self.search_results_visible = false;
                    self.rail.update(cx, |view, cx| {
                        view.set_page(NavigationTarget::Chat, cx);
                    });
                    self.chat
                        .update(cx, |view, cx| view.open_new_chat_in_window(cx));
                }
                TrayAction::ScheduleMeeting => {
                    self.open_main_window(cx);
                    self.page = NavigationTarget::Calendar;
                    self.search_results_visible = false;
                    self.rail
                        .update(cx, |view, cx| view.set_page(NavigationTarget::Calendar, cx));
                    self.schedule_dialog.update(cx, |view, cx| {
                        view.open_for_new();
                        cx.notify();
                    });
                }
                TrayAction::OpenSettings => {
                    self.open_main_window(cx);
                    self.page = NavigationTarget::Settings;
                    self.search_results_visible = false;
                    self.rail
                        .update(cx, |view, cx| view.set_page(NavigationTarget::Settings, cx));
                }
                #[cfg(target_os = "macos")]
                TrayAction::RefreshAppearance => {
                    if let Some(tray) = self.native_tray.as_mut() {
                        tray.refresh_appearance();
                    }
                }
            },
            AppIntent::AccountMenu(intent) => match intent {
                AccountMenuIntent::Close => {
                    self.account_action_page = None;
                    self.set_account_profile_open(false, cx);
                }
                AccountMenuIntent::Back => {
                    self.account_action_page = None;
                    self.set_account_profile_open(false, cx);
                }
                AccountMenuIntent::OpenPage(_) => {}
                AccountMenuIntent::SignOut => {
                    self.account_action_page = None;
                    self.set_account_profile_open(false, cx);
                    Pin::new(&mut self.backend).sign_out();
                }
                AccountMenuIntent::ShowAccount => {
                    cx.open_url("https://myaccount.microsoft.com/");
                }
                AccountMenuIntent::ConnectAnotherAccount => {
                    self.set_account_profile_open(false, cx);
                    let profile = format!("account-{}", uuid::Uuid::new_v4().simple());
                    let launched = std::env::current_exe()
                        .map_err(|error| error.to_string())
                        .and_then(|executable| {
                            std::process::Command::new(executable)
                                .arg("--profile")
                                .arg(profile)
                                .spawn()
                                .map(|_| ())
                                .map_err(|error| error.to_string())
                        });
                    if let Err(error) = launched {
                        eprintln!("[accounts] could not start separate account instance: {error}");
                        self.service_notice = Some(
                            tr(
                                self.locale,
                                "app.errors.openAccountInstance",
                                "Não foi possível abrir outra instância do Superior Teams.",
                            )
                            .to_string(),
                        );
                    }
                }
                AccountMenuIntent::SwitchOrganization { tenant_id } => {
                    let profile = crate::infrastructure::local::instance_profile();
                    let launched = std::env::current_exe()
                        .map_err(|error| error.to_string())
                        .and_then(|executable| {
                            let mut command = std::process::Command::new(executable);
                            if profile != "default" {
                                command.arg("--profile").arg(profile);
                            }
                            command.arg("--tenant").arg(tenant_id);
                            command
                                .spawn()
                                .map(|_| ())
                                .map_err(|error| error.to_string())
                        });
                    match launched {
                        Ok(()) => self.minimize_main_window(cx),
                        Err(error) => {
                            eprintln!("[accounts] could not open selected organization: {error}");
                            self.service_notice = Some(
                                tr(
                                    self.locale,
                                    "app.errors.openOrganization",
                                    "Não foi possível abrir esta organização do Teams.",
                                )
                                .to_string(),
                            );
                        }
                    }
                }
                AccountMenuIntent::SetPresence {
                    availability,
                    duration,
                } => {
                    let page = self.account_menu.read(cx).page();
                    if Pin::new(&mut self.backend).set_account_presence(availability, duration) {
                        self.account_action_page = Some(page);
                    }
                    self.sync_backend(cx);
                }
                AccountMenuIntent::SetWorkLocation { location } => {
                    self.account_action_page = Some(AccountMenuPage::WorkLocation);
                    self.account_work_location = if location == "clear" {
                        None
                    } else {
                        Some(location.clone())
                    };
                    let work_location = self.account_work_location.clone();
                    self.account_menu
                        .update(cx, |view, cx| view.set_work_location(work_location, cx));
                    let today = Local::now().date_naive();
                    let tomorrow = today.succ_opt().unwrap_or(today);
                    let midnight = Local
                        .from_local_datetime(&tomorrow.and_hms_opt(0, 0, 0).unwrap_or_default())
                        .single()
                        .unwrap_or_else(Local::now);
                    let ends_at = (midnight - Duration::milliseconds(1)).to_rfc3339();
                    Pin::new(&mut self.backend).set_account_work_location(location, Some(ends_at));
                }
                AccountMenuIntent::SetStatusMessage {
                    message,
                    duration,
                    show_when_messaged,
                } => {
                    self.account_action_page = Some(AccountMenuPage::StatusMessage);
                    Pin::new(&mut self.backend).set_account_status_message(
                        message,
                        duration,
                        show_when_messaged,
                    );
                }
                AccountMenuIntent::ClearStatusMessage => {
                    self.account_action_page = Some(AccountMenuPage::StatusMessage);
                    Pin::new(&mut self.backend).set_account_status_message(
                        String::new(),
                        "oneDay".to_owned(),
                        true,
                    );
                }
                AccountMenuIntent::SetChatListSectionVisibility { section, visible } => {
                    self.change_chat_list_section_visibility(section, visible, cx);
                }
            },
            AppIntent::Chat(action) => self.handle_chat(action, cx),
            AppIntent::ActivityFeed(intent) => match intent {
                ActivityFeedIntent::OpenMessage {
                    chat_id,
                    message_id,
                    chat_title,
                } => self.open_message_result(chat_id, message_id, chat_title, cx),
            },
            AppIntent::UserProfileDialog(intent) => self.handle_user_profile_dialog(intent, cx),
            AppIntent::DetachedChat { chat_id, intent } => {
                self.handle_detached_chat(chat_id, intent, cx)
            }
            AppIntent::Team(action) => self.handle_team(action, cx),
            AppIntent::SharedChatListWidthChanged(width) => self.sync_chat_list_width(width, cx),
            AppIntent::TeamMember(intent) => self.handle_team_member(intent, cx),
            AppIntent::TeamSettings(intent) => self.handle_team_settings(intent, cx),
            AppIntent::TeamTag(intent) => self.handle_team_tag(intent, cx),
            AppIntent::Calendar(intent) => self.handle_calendar(intent, cx),
            AppIntent::MeetingToastAction {
                notification_id,
                action,
            } => self.handle_meeting_toast_action(notification_id, action, cx),
            AppIntent::MeetingFeedback(MeetingFeedbackAction::Dismiss) => {
                self.close_meeting_feedback_window(cx)
            }
            AppIntent::Meeting(action) => self.handle_meeting(action, cx),
            AppIntent::Authentication(intent) => match intent {
                AuthenticationIntent::SignIn => Pin::new(&mut self.backend).sign_in(),
                AuthenticationIntent::RestartSignIn => {
                    Pin::new(&mut self.backend).restart_sign_in()
                }
                AuthenticationIntent::Reauthenticate => {
                    Pin::new(&mut self.backend).reauthenticate()
                }
                AuthenticationIntent::ReconnectTeams => {
                    Pin::new(&mut self.backend).reconnect_teams()
                }
                AuthenticationIntent::RetryStartup => Pin::new(&mut self.backend).retry_startup(),
                AuthenticationIntent::OpenLoginBrowser => {
                    self.open_authentication_window(cx);
                    self.auth.update(cx, |view, _| view.focus_browser());
                }
                AuthenticationIntent::CompleteSignIn(callback) => {
                    self.auth
                        .update(cx, |view, _| view.received_browser_callback());
                    Pin::new(&mut self.backend).submit_sign_in_callback(callback);
                }
                AuthenticationIntent::LoginBrowserFailed => {
                    Pin::new(&mut self.backend).fail_sign_in_browser();
                }
                AuthenticationIntent::CancelSignIn | AuthenticationIntent::Cancelled => {
                    Pin::new(&mut self.backend).cancel_sign_in();
                    self.close_authentication_window(cx);
                }
                AuthenticationIntent::Authenticated => {
                    self.close_authentication_window(cx);
                }
            },
            AppIntent::Search(intent) => match intent {
                SearchIntent::Back => {
                    self.page = NavigationTarget::Chat;
                    self.search_results_visible = false;
                    self.rail.update(cx, |view, cx| {
                        view.set_page(NavigationTarget::Chat, cx);
                    });
                }
                SearchIntent::QueryChanged(query) => {
                    let search_query = if self.backend.rust().auth_state == AUTHENTICATED {
                        query.as_str()
                    } else {
                        ""
                    };
                    self.request_calendar_search(search_query);
                    let show_flyout = !self.search_results_visible && !query.trim().is_empty();
                    self.commander.update(cx, |view, cx| {
                        view.set_query(query.clone(), cx);
                        // Keep the Commander field synchronized while the
                        // full results page decides whether its overlay opens.
                        view.set_open(show_flyout, cx);
                    });
                    self.search.update(cx, |view, cx| {
                        view.query = query.clone();
                        cx.notify();
                    });
                    self.request_global_message_search(0, cx);
                    self.request_global_graph_search(
                        GlobalGraphSearchTarget::CurrentCategory,
                        0,
                        cx,
                    );
                }
                SearchIntent::CategoryChanged(_) => {
                    self.request_global_message_search(0, cx);
                    self.request_global_graph_search(
                        GlobalGraphSearchTarget::CurrentCategory,
                        0,
                        cx,
                    );
                }
                SearchIntent::FiltersChanged { .. } => {
                    self.request_global_message_search(0, cx);
                }
                SearchIntent::MessagePage(offset) => self.request_global_message_search(offset, cx),
                SearchIntent::PeoplePage(offset) => {
                    self.request_global_graph_search(GlobalGraphSearchTarget::People, offset, cx)
                }
                SearchIntent::FilesPage(offset) => {
                    self.request_global_graph_search(GlobalGraphSearchTarget::Files, offset, cx)
                }
                SearchIntent::OpenConversation { title } => {
                    self.open_conversation_title(&title, cx);
                }
                SearchIntent::OpenMessage {
                    chat_id,
                    message_id,
                    chat_title,
                } => {
                    self.open_message_result(chat_id, message_id, Some(chat_title), cx);
                }
                SearchIntent::OpenPerson {
                    display_name,
                    user_id,
                    role,
                } => {
                    let person = PersonSearchResult {
                        initials: initials(&display_name),
                        display_name,
                        role,
                        user_id,
                        tint: Theme::dark().avatar_palette_color(0),
                        ..PersonSearchResult::default()
                    };
                    self.directory_person_dialog
                        .update(cx, |view, cx| view.open(person, cx));
                }
                SearchIntent::OpenFile { url } => {
                    if let Ok(url) = url::Url::parse(&url)
                        && url.scheme() == "https"
                        && url.host_str().is_some()
                    {
                        cx.open_url(url.as_str());
                    }
                }
                SearchIntent::OpenChannel {
                    team_name,
                    channel_name,
                } => {
                    self.page = NavigationTarget::Teams;
                    self.search_results_visible = false;
                    self.teams.update(cx, |view, cx| {
                        view.set_selected_team(Some(&team_name));
                        view.set_selected_channel(Some(&channel_name));
                        cx.notify();
                    });
                    self.rail
                        .update(cx, |view, cx| view.set_page(NavigationTarget::Teams, cx));
                }
                SearchIntent::OpenMeeting {
                    title: _,
                    event_id,
                    starts_at,
                } => {
                    let date = parse_date(&starts_at).unwrap_or_else(|| Local::now().date_naive());
                    self.last_calendar_date = date;
                    self.pending_calendar_search_event_id = event_id;
                    self.page = NavigationTarget::Calendar;
                    self.search_results_visible = false;
                    self.rail
                        .update(cx, |view, cx| view.set_page(NavigationTarget::Calendar, cx));
                    self.calendar.update(cx, |view, cx| {
                        view.display_date = date;
                        view.selected_date = date;
                        cx.notify();
                    });
                    self.request_calendar_range(0, cx);
                }
            },
            AppIntent::Commander(intent) => match intent {
                CommanderIntent::SearchChanged(query) => {
                    let search_query = if self.backend.rust().auth_state == AUTHENTICATED {
                        query.as_str()
                    } else {
                        ""
                    };
                    self.request_calendar_search(search_query);
                    self.search.update(cx, |view, cx| {
                        view.query = query.clone();
                        cx.notify();
                    });
                    self.request_global_message_search(0, cx);
                }
                CommanderIntent::SuggestionsChanged { query, session_id } => {
                    self.request_commander_suggestions(query, session_id, cx);
                }
                CommanderIntent::ShowAll(category) => {
                    self.cancel_commander_suggestions();
                    let query = self.commander.read_with(cx, |view, _| view.query.clone());
                    let search_query = if self.backend.rust().auth_state == AUTHENTICATED {
                        query.as_str()
                    } else {
                        ""
                    };
                    self.request_calendar_search(search_query);
                    self.search.update(cx, |view, cx| {
                        view.query = query;
                        view.category = category;
                        cx.notify();
                    });
                    self.search_results_visible = true;
                    self.request_global_message_search(0, cx);
                    self.request_global_graph_search(
                        GlobalGraphSearchTarget::CurrentCategory,
                        0,
                        cx,
                    );
                }
                CommanderIntent::OpenPersonSuggestion {
                    user_id,
                    display_name,
                    conversation_title,
                } => self.open_commander_person(user_id, display_name, conversation_title, cx),
                CommanderIntent::OpenSuggestion(suggestion) => {
                    self.open_commander_suggestion(suggestion, cx);
                }
                CommanderIntent::SelectPersonSearch(name) => {
                    self.commander.update(cx, |view, cx| {
                        view.set_query(name.clone(), cx);
                    });
                    self.search.update(cx, |view, cx| {
                        view.query = name.clone();
                        view.category = SearchCategory::People;
                        cx.notify();
                    });
                }
                CommanderIntent::OpenMessage {
                    chat_id,
                    message_id,
                    chat_title,
                } => {
                    self.cancel_commander_suggestions();
                    self.open_message_result(chat_id, message_id, Some(chat_title), cx)
                }
                CommanderIntent::CategoryChanged(_) => {
                    self.request_global_message_search(0, cx);
                }
                CommanderIntent::PositiveFeedback | CommanderIntent::NegativeFeedback => {}
                CommanderIntent::Dismissed => {
                    self.cancel_commander_suggestions();
                }
            },
            AppIntent::DirectoryPerson(intent) => match intent {
                DirectoryPersonDialogIntent::Close => {}
                DirectoryPersonDialogIntent::Message {
                    user_id,
                    display_name,
                    conversation_title,
                } => {
                    self.open_commander_person(user_id, display_name, conversation_title, cx);
                }
            },
            AppIntent::Settings(intent) => self.handle_settings(intent, cx),
            AppIntent::EventDialog(action) => self.handle_event_dialog(action, cx),
            AppIntent::CalendarMenu(action) => self.handle_calendar_menu(action, cx),
            AppIntent::ActivityDialog(action) => match action {
                ActivityDialogAction::RequestData {
                    action,
                    join_url,
                    record_id,
                } => {
                    Pin::new(&mut self.backend).load_calendar_activity(action, join_url, record_id);
                }
                ActivityDialogAction::Close => {}
            },
            AppIntent::ScheduleDialog(action) => match action {
                ScheduleMeetingAction::Schedule(draft) => self.schedule_meeting(draft),
                ScheduleMeetingAction::SearchPeople { query, generation } => {
                    self.request_schedule_people_search(query, generation, cx);
                }
                ScheduleMeetingAction::RequestAvailability {
                    addresses,
                    starts_at,
                    ends_at,
                } => {
                    self.schedule_dialog.update(cx, |view, cx| {
                        view.begin_availability_request();
                        cx.notify();
                    });
                    let addresses =
                        serde_json::to_string(&addresses).unwrap_or_else(|_| "[]".into());
                    Pin::new(&mut self.backend)
                        .load_calendar_availability(addresses, starts_at, ends_at);
                }
                ScheduleMeetingAction::Cancel => {}
            },
            AppIntent::QuickMeeting(action) => match action {
                QuickMeetingAction::Start { title } => {
                    self.begin_instant_meeting(title, cx);
                }
                QuickMeetingAction::RequestShareLink { title } => {
                    self.pending_meeting_action = Some(PendingMeetingAction::ShareLink);
                    self.quick_meeting_dialog.update(cx, |view, cx| {
                        view.begin_share_request();
                        cx.notify();
                    });
                    Pin::new(&mut self.backend)
                        .create_instant_meeting(title, uuid::Uuid::new_v4().to_string());
                }
                QuickMeetingAction::CopyLink { url } => {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(url))
                }
                QuickMeetingAction::Close => {}
            },
            AppIntent::CalendarForward(action) => match action {
                CalendarForwardIntent::Send {
                    event_id,
                    title: _,
                    recipients,
                    comment,
                } => {
                    self.calendar_forward_dialog.update(cx, |view, cx| {
                        view.close();
                        cx.notify();
                    });
                    let payload = serde_json::json!({
                        "recipients": recipients,
                        "comment": comment,
                    });
                    Pin::new(&mut self.backend).mutate_calendar(
                        "forward".into(),
                        event_id,
                        payload.to_string(),
                    );
                }
                CalendarForwardIntent::Cancel => {
                    self.calendar_forward_dialog.update(cx, |view, cx| {
                        view.close();
                        cx.notify();
                    });
                }
            },
            AppIntent::MessageAttachmentPreviewDialog(intent) => match intent {
                MessageAttachmentPreviewDialogIntent::Download { .. } => {}
            },
        }
        if was_settings
            && self.page != NavigationTarget::Settings
            && self.live_meeting_window.is_none()
            && self
                .settings
                .read_with(cx, |view, _| view.is_device_camera_preview_running())
        {
            Pin::new(&mut self.backend).stop_meeting_camera_preview();
        }
        if was_searching != self.search_results_visible {
            if self.search_results_visible {
                self.update_search_results(cx);
            } else {
                self.cancel_global_graph_search();
                self.search.update(cx, |view, cx| {
                    view.set_results(SearchResults::default(), cx)
                });
            }
            self.rail.update(cx, |view, cx| {
                view.set_selection_visible(!self.search_results_visible, cx)
            });
        }
        cx.notify();
    }

    pub(super) fn handle_team(&mut self, action: TeamAction, cx: &mut Context<Self>) {
        let _profile = crate::dev_profiling::profile_scope("ui.app.root.dispatch.handle_team");
        let (team_name, channel_name, team_archived, channel_archived, membership_type) =
            self.teams.read_with(cx, |view, _| {
                (
                    view.selected_team_name().unwrap_or_default().to_owned(),
                    view.selected_channel_name().unwrap_or_default().to_owned(),
                    view.selected_team_archived(),
                    view.selected_channel_archived(),
                    view.selected_channel_membership_type()
                        .unwrap_or("standard")
                        .to_owned(),
                )
            });
        match action {
            TeamAction::OpenMembers => {
                self.team_members_dialog.update(cx, |view, cx| {
                    view.team_name = team_name.clone();
                    view.set_scope("team", "", "standard", team_archived);
                    view.open();
                    cx.notify();
                });
            }
            TeamAction::OpenChannelMembers => {
                self.team_members_dialog.update(cx, |view, cx| {
                    view.team_name = team_name.clone();
                    view.set_scope(
                        "channel",
                        channel_name.clone(),
                        membership_type.clone(),
                        team_archived || channel_archived,
                    );
                    view.open();
                    cx.notify();
                });
            }
            TeamAction::OpenSettings => {
                let permissions = self
                    .teams
                    .read_with(cx, |view, _| view.selected_team_permissions())
                    .unwrap_or_default();
                self.team_settings_dialog.update(cx, |view, cx| {
                    view.team_name = team_name.clone();
                    view.archived = team_archived;
                    view.set_settings(permissions);
                    view.open();
                    cx.notify();
                });
            }
            TeamAction::OpenTags => {
                let members = self
                    .team_members_dialog
                    .read_with(cx, |view, _| view.members.clone());
                let team_members = members
                    .into_iter()
                    .filter(|member| {
                        member.team_name == team_name && member.channel_name.is_empty()
                    })
                    .map(|member| TeamTagPersonViewModel {
                        team_name: member.team_name,
                        display_name: member.display_name,
                        role: member.role,
                    })
                    .collect();
                self.team_tags_dialog.update(cx, |view, cx| {
                    view.team_name = team_name;
                    view.archived = team_archived;
                    view.replace_team_members(team_members, cx);
                    view.open();
                    cx.notify();
                });
            }
            TeamAction::OpenChannel {
                team_id,
                channel_id,
                channel_name,
                request_id,
                ..
            } => {
                self.chat.update(cx, |view, cx| {
                    view.set_selected_team_channel_ids(Some(&team_id), Some(&channel_id), cx);
                });
                Pin::new(&mut self.backend).load_channel_post_threads(
                    team_id.clone(),
                    channel_id.clone(),
                    channel_name,
                    request_id,
                );
                Pin::new(&mut self.backend).load_channel_files(
                    team_id.clone(),
                    channel_id.clone(),
                    None,
                    uuid::Uuid::new_v4().to_string(),
                );
                Pin::new(&mut self.backend).load_channel_tabs(
                    team_id,
                    channel_id,
                    uuid::Uuid::new_v4().to_string(),
                );
            }
            TeamAction::LoadChannelFiles {
                team_id,
                channel_id,
                folder_id,
                request_id,
            } => Pin::new(&mut self.backend)
                .load_channel_files(team_id, channel_id, folder_id, request_id),
            TeamAction::LoadChannelTabs {
                team_id,
                channel_id,
                request_id,
            } => Pin::new(&mut self.backend).load_channel_tabs(team_id, channel_id, request_id),
            TeamAction::OpenChannelTab { web_url } => {
                let safe_url = url::Url::parse(&web_url).ok().filter(|url| {
                    url.scheme() == "https"
                        && url.username().is_empty()
                        && url.password().is_none()
                        && url.port().is_none()
                        && matches!(
                            url.host_str(),
                            Some("teams.microsoft.com" | "teams.cloud.microsoft")
                        )
                        && url.path().starts_with("/l/channel/")
                });
                if let Some(url) = safe_url {
                    cx.open_url(url.as_str());
                }
            }
            TeamAction::CreateChannelFileFolder {
                team_id,
                channel_id,
                drive_id,
                parent_folder_id,
                name,
                request_id,
            } => Pin::new(&mut self.backend).mutate_channel_files(
                "createFolder".to_owned(),
                serde_json::json!({
                    "teamId": team_id,
                    "channelId": channel_id,
                    "driveId": drive_id,
                    "parentFolderId": parent_folder_id,
                    "name": name,
                })
                .to_string(),
                request_id,
            ),
            TeamAction::RenameChannelFile {
                team_id,
                channel_id,
                drive_id,
                parent_folder_id,
                item_id,
                name,
                request_id,
            } => Pin::new(&mut self.backend).mutate_channel_files(
                "rename".to_owned(),
                serde_json::json!({
                    "teamId": team_id,
                    "channelId": channel_id,
                    "driveId": drive_id,
                    "parentFolderId": parent_folder_id,
                    "itemId": item_id,
                    "name": name,
                })
                .to_string(),
                request_id,
            ),
            TeamAction::DeleteChannelFile {
                team_id,
                channel_id,
                drive_id,
                parent_folder_id,
                item_id,
                request_id,
            } => Pin::new(&mut self.backend).mutate_channel_files(
                "delete".to_owned(),
                serde_json::json!({
                    "teamId": team_id,
                    "channelId": channel_id,
                    "driveId": drive_id,
                    "parentFolderId": parent_folder_id,
                    "itemId": item_id,
                })
                .to_string(),
                request_id,
            ),
            TeamAction::UploadChannelFile {
                team_id,
                channel_id,
                drive_id,
                parent_folder_id,
                request_id,
            } => {
                let receiver = cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some(
                        tr(
                            self.locale,
                            "channel-files.selectUpload",
                            "Selecionar arquivo para enviar ao canal",
                        )
                        .into(),
                    ),
                });
                let root = cx.weak_entity();
                cx.spawn(
                    async move |_: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                        let path = receiver
                            .await
                            .ok()
                            .and_then(Result::ok)
                            .flatten()
                            .and_then(|mut paths| paths.drain(..).next());
                        let Some(path) = path else {
                            return;
                        };
                        let Some(path) = path.to_str().map(str::to_owned) else {
                            return;
                        };
                        let _ = root.update(&mut *cx, move |root, _| {
                            Pin::new(&mut root.backend).mutate_channel_files(
                                "upload".to_owned(),
                                serde_json::json!({
                                    "teamId": team_id,
                                    "channelId": channel_id,
                                    "driveId": drive_id,
                                    "parentFolderId": parent_folder_id,
                                    "path": path,
                                })
                                .to_string(),
                                request_id,
                            );
                        });
                    },
                )
                .detach();
            }
            TeamAction::SetChannelNotifications {
                team_id,
                channel_id,
                folder_id,
                level,
                include_replies,
                request_id,
            } => Pin::new(&mut self.backend).mutate_channel_files(
                "notifications".to_owned(),
                serde_json::json!({
                    "teamId": team_id,
                    "channelId": channel_id,
                    "parentFolderId": folder_id.unwrap_or_default(),
                    "level": level,
                    "includeReplies": include_replies,
                })
                .to_string(),
                request_id,
            ),
            TeamAction::OpenChannelFile { web_url } => {
                let safe_url = url::Url::parse(&web_url).ok().filter(|url| {
                    let Some(host) = url.host_str() else {
                        return false;
                    };
                    url.scheme() == "https"
                        && url.username().is_empty()
                        && url.password().is_none()
                        && (host == "sharepoint.com"
                            || host.ends_with(".sharepoint.com")
                            || host.ends_with(".sharepoint.us")
                            || host.ends_with(".sharepoint.cn"))
                });
                if let Some(url) = safe_url {
                    cx.open_url(url.as_str());
                }
            }
            TeamAction::PublishPost {
                team_id,
                channel_id,
                channel_name,
                subject,
                body,
                request_id,
            } => Pin::new(&mut self.backend).create_channel_entry(
                team_id,
                channel_id,
                channel_name,
                subject,
                body,
                request_id,
            ),
            TeamAction::ReplyToPost {
                team_id,
                channel_id,
                channel_name,
                post_id,
                body,
                request_id,
            } => Pin::new(&mut self.backend).append_channel_response(
                team_id,
                channel_id,
                channel_name,
                post_id,
                body,
                request_id,
            ),
            TeamAction::OpenTeam(_) => self.load_selected_team_channel(cx),
            TeamAction::React { .. } | TeamAction::OpenThread { .. } => {}
            TeamAction::SharePost { .. } => {
                let message = tr(self.locale, "message-actions.copyLink", "Copiar link");
                self.open_service_info(message.to_string(), cx);
            }
        }
    }

    pub(super) fn handle_team_member(&mut self, _intent: TeamMemberIntent, cx: &mut Context<Self>) {
        let _profile =
            crate::dev_profiling::profile_scope("ui.app.root.dispatch.handle_team_member");
        // The member dialog owns the local projection, as AppWindow.qml does.
        // Keep the tag picker fed from that same team-level collection.
        let members = self
            .team_members_dialog
            .read_with(cx, |view, _| view.members.clone());
        let team_members = members
            .into_iter()
            .filter(|member| member.channel_name.is_empty())
            .map(|member| TeamTagPersonViewModel {
                team_name: member.team_name,
                display_name: member.display_name,
                role: member.role,
            })
            .collect();
        self.team_tags_dialog.update(cx, |view, cx| {
            view.replace_team_members(team_members, cx);
        });
    }

    pub(super) fn handle_team_settings(
        &mut self,
        intent: TeamSettingsIntent,
        cx: &mut Context<Self>,
    ) {
        let TeamSettingsIntent::Saved(permissions) = intent;
        let team_name = self
            .team_settings_dialog
            .read_with(cx, |view, _| view.team_name.clone());
        self.teams.update(cx, |view, cx| {
            view.set_team_permissions(&team_name, permissions, cx);
        });
    }

    pub(super) fn handle_team_tag(&mut self, _intent: TeamTagIntent, _cx: &mut Context<Self>) {
        // Tag edits are applied directly to the mounted local tag projection.
    }
}
