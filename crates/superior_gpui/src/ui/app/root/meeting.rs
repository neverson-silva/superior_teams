use super::*;

impl AppRoot {
    pub(super) fn handle_meeting(&mut self, action: MeetingViewAction, cx: &mut Context<Self>) {
        match action {
            MeetingViewAction::Prejoin(MeetingPrejoinAction::Join {
                camera_enabled,
                microphone_enabled,
                audio_mode,
            }) => {
                self.meeting_audio_test_generation
                    .fetch_add(1, Ordering::AcqRel);
                Pin::new(&mut self.backend).stop_meeting_camera_preview();
                let mode = match audio_mode {
                    AudioMode::Computer => "computer",
                    AudioMode::None => "none",
                    AudioMode::Phone => "phone",
                };
                self.meeting.update(cx, |view, cx| {
                    view.set_prejoin_join_status(cx, true, String::new())
                });
                self.meeting.update(cx, |view, cx| view.show_live(cx));
                Pin::new(&mut self.backend).join_meeting(
                    self.meeting_join_url.clone(),
                    self.meeting_data_json.clone(),
                    mode.into(),
                    camera_enabled,
                    microphone_enabled,
                    uuid::Uuid::new_v4().to_string(),
                );
                self.close_meeting_prejoin_window(cx);
                if let Some(main_window) = self.main_window {
                    // Floating windows inherit the currently focused parent on
                    // Linux. Close prejoin before requesting Main's activation
                    // so live cannot become a child of the disposed prejoin.
                    cx.defer(move |cx| {
                        let _ = main_window.update(cx, |root, window, cx| {
                            window.activate_window();
                            root.open_live_meeting_window(cx);
                        });
                    });
                } else {
                    self.open_live_meeting_window(cx);
                }
            }
            MeetingViewAction::Prejoin(MeetingPrejoinAction::Cancel) => {
                self.meeting_audio_test_generation
                    .fetch_add(1, Ordering::AcqRel);
                Pin::new(&mut self.backend).stop_meeting_camera_preview();
                self.meeting.update(cx, |view, cx| view.reset_effects(cx));
                self.close_meeting_prejoin_window(cx);
            }
            MeetingViewAction::Prejoin(MeetingPrejoinAction::ToggleCamera(enabled)) => {
                self.meeting_camera_enabled = enabled;
                save_meeting_media_preferences(
                    self.meeting_camera_enabled,
                    self.meeting_microphone_enabled,
                );
                if enabled {
                    let prejoin = self.meeting.read_with(cx, |view, _| view.prejoin());
                    let camera_id = prejoin.read_with(cx, |view, _| {
                        view.camera_devices
                            .get(view.selected_camera)
                            .map(|device| device.id.clone())
                    });
                    Pin::new(&mut self.backend).start_meeting_camera_preview(camera_id);
                } else {
                    Pin::new(&mut self.backend).stop_meeting_camera_preview();
                }
            }
            MeetingViewAction::Prejoin(MeetingPrejoinAction::ToggleMicrophone(enabled)) => {
                self.meeting_microphone_enabled = enabled;
                save_meeting_media_preferences(
                    self.meeting_camera_enabled,
                    self.meeting_microphone_enabled,
                );
            }
            MeetingViewAction::Prejoin(MeetingPrejoinAction::SelectCamera(camera_id)) => {
                let prejoin = self.meeting.read_with(cx, |view, _| view.prejoin());
                let camera_on = prejoin.read_with(cx, |view, _| view.camera_on);
                if camera_on {
                    Pin::new(&mut self.backend).start_meeting_camera_preview(Some(camera_id));
                }
            }
            MeetingViewAction::Prejoin(MeetingPrejoinAction::TestAudio(active)) => {
                let generation = self.meeting_audio_test_generation.clone();
                if !active {
                    generation.fetch_add(1, Ordering::AcqRel);
                } else {
                    let expected = generation.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
                    let prejoin = self.meeting.read_with(cx, |view, _| view.prejoin());
                    let (microphone_id, speaker_id) = prejoin.read_with(cx, |view, _| {
                        let microphone = view
                            .microphone_devices
                            .get(view.selected_microphone)
                            .map(|device| device.id.clone());
                        let speaker = view
                            .speaker_devices
                            .get(view.selected_speaker)
                            .map(|device| device.id.clone());
                        (microphone, speaker)
                    });
                    cx.spawn(
                        async move |root: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                            let task_generation = generation.clone();
                            let result = cx
                                .background_executor()
                                .spawn(async move {
                                    crate::infrastructure::local::media_devices::check_audio_devices(
                                        microphone_id.as_deref(),
                                        speaker_id.as_deref(),
                                        || task_generation.load(Ordering::Acquire) != expected,
                                    )
                                })
                                .await
                            .map_err(|error| error.to_string())
                            ;
                            if generation.load(Ordering::Acquire) != expected {
                                return;
                            }
                            let _ = root.update(&mut *cx, |root, cx| {
                                let prejoin = root.meeting.read_with(cx, |view, _| view.prejoin());
                                prejoin.update(cx, |view, cx| {
                                    view.audio_test_active = false;
                                    cx.notify();
                                });
                                if let Err(issue) = result {
                                    root.service_notice = Some(issue);
                                }
                            });
                        },
                    )
                    .detach();
                }
            }
            MeetingViewAction::Prejoin(_) => {}
            MeetingViewAction::Live(MeetingLiveAction::Leave) => {
                Pin::new(&mut self.backend).leave_meeting();
                self.meeting.update(cx, |view, cx| {
                    view.reset_effects(cx);
                    view.show_prejoin(cx);
                });
                self.cancel_window_open(WindowRole::LiveMeeting);
                if let Some(window) = self.live_meeting_window.take() {
                    let _ = window.update(cx, |_, window, _| {
                        WindowRole::release_native_window(window);
                        window.remove_window();
                    });
                }
            }
            MeetingViewAction::Live(MeetingLiveAction::ToggleMicrophone(enabled)) => {
                Pin::new(&mut self.backend).set_meeting_microphone_enabled(enabled)
            }
            MeetingViewAction::Live(MeetingLiveAction::ShareScreen) => {
                self.service_notice =
                    Some(tr(self.locale, "meeting.shareScreen", "Compartilhar tela").to_string())
            }
            MeetingViewAction::Live(_) => {}
        }
    }

    pub(super) fn open_meeting_prejoin_window(&mut self, cx: &mut Context<Self>) {
        self.meeting.update(cx, |view, cx| view.show_prejoin(cx));
        let view = self.meeting.read_with(cx, |view, _| view.prejoin());
        let meeting_title = view.read_with(cx, |view, _| view.meeting_title.clone());
        let title = tr(
            self.locale,
            "meeting.prejoinWindowTitle",
            "Ingresso na reunião · {title}",
        )
        .replace("{title}", &meeting_title);
        if let Some(window) = self.meeting_prejoin_window {
            if window
                .update(cx, |_, window, _| {
                    window.set_window_title(&title);
                    window.activate_window();
                })
                .is_ok()
            {
                return;
            }
            self.meeting_prejoin_window = None;
        }

        let bounds = WindowBounds::Windowed(Bounds::centered(None, size(px(1120.), px(728.)), cx));
        let mut policy = WindowChromePolicy::current();
        policy.window_title = "Ingresso na reunião";
        let mut options = WindowOptions {
            window_bounds: Some(bounds),
            window_min_size: Some(size(px(820.), px(620.))),
            ..Default::default()
        };
        WindowRole::MeetingPrejoin.configure_options(&mut options);
        policy.configure_window_options(&mut options);
        if let Some(titlebar) = options.titlebar.as_mut() {
            titlebar.title = Some(SharedString::from(title.clone()));
        }
        let close_sender = self.intent_sender.clone();
        let owner = self.main_window.map(Into::into);
        self.open_tracked_window(
            WindowOpenKey::Role(WindowRole::MeetingPrejoin),
            options,
            move |window, cx| {
                WindowRole::MeetingPrejoin.configure_native(window, owner, cx);
                window.set_window_title(&title);
                window.on_window_should_close(cx, move |_, _| {
                    let _ = close_sender.send(AppIntent::Meeting(MeetingViewAction::Prejoin(
                        MeetingPrejoinAction::Cancel,
                    )));
                    // Root dispatch removes the dialog after its cancel intent,
                    // then restores every native window blocked by modality.
                    false
                });
                view
            },
            |root, handle, _| root.meeting_prejoin_window = handle,
            cx,
        );
    }

    pub(super) fn close_meeting_prejoin_window(&mut self, cx: &mut Context<Self>) {
        self.cancel_window_open(WindowRole::MeetingPrejoin);
        if let Some(window) = self.meeting_prejoin_window.take() {
            let _ = window.update(cx, |_, window, _| {
                WindowRole::release_native_window(window);
                window.remove_window();
            });
        }
    }

    pub(super) fn open_live_meeting_window(&mut self, cx: &mut Context<Self>) {
        let view = self.meeting.read_with(cx, |view, _| view.live());
        let title = view.read_with(cx, |view, _| view.meeting_title.clone());
        if let Some(window) = self.live_meeting_window {
            if window
                .update(cx, |_, window, _| {
                    window.set_window_title(&title);
                    window.activate_window();
                })
                .is_ok()
            {
                return;
            }
            self.live_meeting_window = None;
        }

        let bounds = WindowBounds::Windowed(Bounds::centered(None, size(px(1180.), px(780.)), cx));
        let mut policy = WindowChromePolicy::current();
        policy.window_title = "Superior Teams — Reunião";
        let mut options = WindowOptions {
            window_bounds: Some(bounds),
            window_min_size: Some(size(px(860.), px(620.))),
            ..Default::default()
        };
        WindowRole::LiveMeeting.configure_options(&mut options);
        policy.configure_window_options(&mut options);
        if let Some(titlebar) = options.titlebar.as_mut() {
            titlebar.title = Some(SharedString::from(title.clone()));
        }
        let close_sender = self.intent_sender.clone();
        let owner = self.main_window.map(Into::into);
        self.open_tracked_window(
            WindowOpenKey::Role(WindowRole::LiveMeeting),
            options,
            move |window, cx| {
                WindowRole::LiveMeeting.configure_native(window, owner, cx);
                window.set_window_title(&title);
                window.on_window_should_close(cx, move |window, _| {
                    WindowRole::release_native_window(window);
                    let _ = close_sender.send(AppIntent::Meeting(MeetingViewAction::Live(
                        MeetingLiveAction::Leave,
                    )));
                    true
                });
                view
            },
            |root, handle, _| root.live_meeting_window = handle,
            cx,
        );
    }
}
