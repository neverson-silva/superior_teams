use super::*;

impl AppRoot {
    pub(super) fn handle_intent(&mut self, intent: AppIntent, cx: &mut Context<Self>) {
        let was_searching = self.search_results_visible;
        match intent {
            AppIntent::Navigation(intent) => match intent {
                NavigationIntent::Navigate(NavigationTarget::Activity) => {}
                NavigationIntent::Navigate(NavigationTarget::Calls) => {}
                NavigationIntent::Navigate(target) => {
                    self.page = target;
                    self.search_results_visible = false;
                    self.rail.update(cx, |view, cx| view.set_page(target, cx));
                    if target == NavigationTarget::Calendar {
                        self.request_calendar_range(0, cx);
                    }
                }
                NavigationIntent::OpenExternal(service) => self.open_service_info(
                    match service {
                        NavigationTarget::VivaEngage => "Viva Engage",
                        NavigationTarget::OneDrive => "OneDrive",
                        _ => "Serviço externo",
                    },
                    cx,
                ),
            },
            AppIntent::TopBar(intent) => match intent {
                TopBarIntent::SearchFocused => {
                    let query = self
                        .top_bar
                        .read_with(cx, |view, _| view.search_text.clone());
                    let query = if self.backend.rust().auth_state == AUTHENTICATED {
                        query
                    } else {
                        String::new()
                    };
                    self.request_calendar_search(&query);
                    self.search_flyout
                        .update(cx, |view, cx| view.set_open(true, cx));
                    self.request_global_message_search(0, cx);
                }
                TopBarIntent::SearchChanged {
                    query,
                    field_focused,
                } => {
                    let show_flyout = field_focused && !query.trim().is_empty();
                    if show_flyout {
                        let search_query = if self.backend.rust().auth_state == AUTHENTICATED {
                            query.as_str()
                        } else {
                            ""
                        };
                        self.request_calendar_search(search_query);
                    }
                    self.search_flyout.update(cx, |view, cx| {
                        view.query = query.clone();
                        // Qt opens on text changes only while the query is
                        // non-empty. Clearing an already open query leaves its
                        // suggestions visible, while clearing after Enter does
                        // not reopen a flyout that was already closed.
                        if show_flyout {
                            view.set_open(true, cx);
                        }
                        cx.notify();
                    });
                    self.search.update(cx, |view, cx| {
                        view.query = query;
                        cx.notify();
                    });
                    self.request_global_message_search(0, cx);
                }
                TopBarIntent::SearchAccepted(query) => {
                    self.search_results_visible = true;
                    let category = self.search_flyout.read_with(cx, |view, _| view.category);
                    self.search_flyout
                        .update(cx, |view, cx| view.set_open(false, cx));
                    self.search.update(cx, |view, cx| {
                        view.category = category;
                        view.set_query(query, cx);
                    });
                }
                TopBarIntent::SearchDismissed => {
                    // Qt Escape closes the flyout and blurs the field, but leaves
                    // the full results page selected when it is already open.
                    self.search_flyout
                        .update(cx, |view, cx| view.set_open(false, cx));
                }
                TopBarIntent::ProfileRequested => {
                    self.account_profile_open = !self.account_profile_open;
                    if self.account_profile_open {
                        self.account_action_page = None;
                        self.account_menu.update(cx, |view, cx| view.open(cx));
                    } else {
                        self.account_menu.update(cx, |view, cx| view.close(cx));
                    }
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
                TopBarIntent::CloseWindow => cx.quit(),
            },
            AppIntent::AccountMenu(intent) => match intent {
                AccountMenuIntent::Close => {
                    self.account_profile_open = false;
                    self.account_action_page = None;
                    self.account_menu.update(cx, |view, cx| view.close(cx));
                }
                AccountMenuIntent::Back => {
                    self.account_action_page = None;
                    self.account_menu.update(cx, |view, cx| view.close(cx));
                }
                AccountMenuIntent::OpenPage(_) => {}
                AccountMenuIntent::SignOut => {
                    self.account_profile_open = false;
                    self.account_action_page = None;
                    self.account_menu.update(cx, |view, cx| view.close(cx));
                    Pin::new(&mut self.backend).sign_out();
                }
                AccountMenuIntent::ShowAccount => {
                    cx.open_url("https://myaccount.microsoft.com/");
                }
                AccountMenuIntent::ConnectAnotherAccount => {
                    self.account_profile_open = false;
                    self.open_authentication_window(cx);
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
                AccountMenuIntent::SetStatusMessage { message, duration } => {
                    self.account_action_page = Some(AccountMenuPage::StatusMessage);
                    Pin::new(&mut self.backend).set_account_status_message(message, duration);
                }
            },
            AppIntent::Chat(action) => self.handle_chat(action, cx),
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
            AppIntent::Meeting(action) => self.handle_meeting(action, cx),
            AppIntent::Authentication(intent) => match intent {
                AuthenticationIntent::SignIn => Pin::new(&mut self.backend).sign_in(),
                AuthenticationIntent::Reauthenticate => {
                    Pin::new(&mut self.backend).reauthenticate()
                }
                AuthenticationIntent::RetryStartup => Pin::new(&mut self.backend).retry_startup(),
                AuthenticationIntent::OpenLoginBrowser(url) => {
                    self.open_login_browser_window(url, cx)
                }
                AuthenticationIntent::CancelSignIn | AuthenticationIntent::Cancelled => {
                    Pin::new(&mut self.backend).cancel_sign_in();
                    self.close_login_browser_window(cx);
                    self.close_authentication_window(cx);
                }
                AuthenticationIntent::CompleteSignIn(callback) => {
                    Pin::new(&mut self.backend).complete_sign_in(callback);
                    self.close_login_browser_window(cx);
                }
                AuthenticationIntent::Authenticated => {
                    self.close_login_browser_window(cx);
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
                    self.search_flyout.update(cx, |view, cx| {
                        view.query = query.clone();
                        // `set_query` also emits this intent when Enter is
                        // accepted; Qt has already closed the flyout then.
                        view.set_open(show_flyout, cx);
                        cx.notify();
                    });
                    self.search.update(cx, |view, cx| {
                        view.query = query.clone();
                        cx.notify();
                    });
                    self.top_bar.update(cx, |view, cx| {
                        view.search_text = query;
                        cx.notify();
                    });
                    self.request_global_message_search(0, cx);
                }
                SearchIntent::CategoryChanged(_) | SearchIntent::FiltersChanged { .. } => {
                    self.request_global_message_search(0, cx);
                }
                SearchIntent::MessagePage(offset) => self.request_global_message_search(offset, cx),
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
                SearchIntent::OpenPerson { display_name } => {
                    let person = fixture_search_people()
                        .into_iter()
                        .find(|person| person.display_name == display_name);
                    let person = person.unwrap_or_else(|| PersonSearchResult {
                        initials: initials(&display_name),
                        display_name,
                        role: String::new(),
                        tint: 0x7772b4,
                    });
                    self.directory_person_dialog
                        .update(cx, |view, cx| view.open(person, cx));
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
            AppIntent::SearchFlyout(intent) => match intent {
                SearchFlyoutIntent::SearchChanged(query) => {
                    self.request_calendar_search(&query);
                    self.search.update(cx, |view, cx| {
                        view.query = query.clone();
                        cx.notify();
                    });
                    self.top_bar.update(cx, |view, cx| {
                        view.search_text = query;
                        cx.notify();
                    });
                    self.request_global_message_search(0, cx);
                }
                SearchFlyoutIntent::ShowAll(category) => {
                    let query = self
                        .top_bar
                        .read_with(cx, |view, _| view.search_text.clone());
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
                }
                SearchFlyoutIntent::OpenConversation(title) => {
                    self.open_conversation_title(&title, cx);
                }
                SearchFlyoutIntent::SelectPersonSearch(name) => {
                    self.search.update(cx, |view, cx| {
                        view.query = name.clone();
                        view.category = SearchCategory::People;
                        cx.notify();
                    });
                    self.top_bar.update(cx, |view, cx| {
                        view.search_text = name;
                        cx.notify();
                    });
                }
                SearchFlyoutIntent::OpenMessage {
                    chat_id,
                    message_id,
                    chat_title,
                } => self.open_message_result(chat_id, message_id, Some(chat_title), cx),
                SearchFlyoutIntent::CategoryChanged(_) => {
                    self.request_global_message_search(0, cx);
                }
                SearchFlyoutIntent::PositiveFeedback
                | SearchFlyoutIntent::NegativeFeedback
                | SearchFlyoutIntent::Dismissed => {}
            },
            AppIntent::DirectoryPerson(intent) => match intent {
                DirectoryPersonDialogIntent::Close => {}
                DirectoryPersonDialogIntent::Message(name) => {
                    self.open_conversation_title(&name, cx);
                }
            },
            AppIntent::Settings(intent) => self.handle_settings(intent, cx),
            AppIntent::Startup(StartupIntent::Finished) => {
                if !self.splash_finished && !self.splash_closing {
                    let backend = self.backend.rust();
                    if backend.auth_state == AUTHENTICATED && backend.startup_ready {
                        self.splash_closing = true;
                        self.splash_exit_generation = self.splash_exit_generation.wrapping_add(1);
                        let generation = self.splash_exit_generation;
                        self.sync_backend(cx);
                        cx.spawn(
                            async move |root: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                                cx.background_executor()
                                    .timer(std::time::Duration::from_millis(205))
                                    .await;
                                let _ = root.update(cx, |root, cx| {
                                    if root.splash_exit_generation != generation
                                        || !root.splash_closing
                                    {
                                        return;
                                    }
                                    let backend = root.backend.rust();
                                    root.splash_closing = false;
                                    if backend.auth_state == AUTHENTICATED && backend.startup_ready
                                    {
                                        root.splash_finished = true;
                                    }
                                    root.sync_backend(cx);
                                });
                            },
                        )
                        .detach();
                    }
                }
            }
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
                ScheduleMeetingAction::RequestAvailability {
                    addresses,
                    starts_at,
                    ends_at,
                } => {
                    self.schedule_dialog.update(cx, |view, cx| {
                        view.clear_availability();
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
        if was_searching != self.search_results_visible {
            if self.search_results_visible {
                self.update_search_results(cx);
            } else {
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
            TeamAction::OpenTeam(_)
            | TeamAction::OpenChannel { .. }
            | TeamAction::CreateTeam { .. }
            | TeamAction::CreateChannel { .. }
            | TeamAction::UpdateTeam { .. }
            | TeamAction::ArchiveTeam { .. }
            | TeamAction::RenameChannel { .. }
            | TeamAction::ArchiveChannel { .. }
            | TeamAction::DeleteChannel { .. }
            | TeamAction::PublishPost { .. }
            | TeamAction::React { .. }
            | TeamAction::OpenThread { .. } => {}
            TeamAction::SharePost { .. } => {
                let message = tr(self.locale, "message-actions.copyLink", "Copiar link");
                self.open_service_info(message.to_string(), cx);
            }
        }
    }

    pub(super) fn handle_team_member(&mut self, _intent: TeamMemberIntent, cx: &mut Context<Self>) {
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
