#[cfg(target_os = "linux")]
use super::windows::apply_linux_titlebar_preference;
use super::*;

pub(super) fn apply_device_media_effects(
    backend: &AppBackend,
    settings: &crate::domain::device_settings::DeviceSettings,
) -> Result<(), String> {
    use native_media_effects::{
        AudioControlPort, ColorAdjustments, NoiseSuppressionLevel, VideoControlPort,
    };

    let effects = backend.rust().media_effects.clone();
    effects
        .audio()
        .set_automatic_gain(settings.automatic_gain)
        .map_err(|error| error.to_string())?;
    effects
        .audio()
        .set_noise_suppression(if settings.noise_suppression {
            NoiseSuppressionLevel::Moderate
        } else {
            NoiseSuppressionLevel::Off
        })
        .map_err(|error| error.to_string())?;
    effects
        .video()
        .set_mirror(settings.mirror_local_video)
        .map_err(|error| error.to_string())?;
    effects
        .video()
        .set_color_adjustments(if settings.adjust_brightness {
            ColorAdjustments {
                brightness: 0.08,
                contrast: 1.06,
                saturation: 1.06,
                gamma: 1.32,
            }
        } else {
            ColorAdjustments::default()
        })
        .map_err(|error| error.to_string())?;
    effects
        .video()
        .set_soft_focus(if settings.soft_focus { 0.50 } else { 0.0 })
        .map_err(|error| error.to_string())?;
    Ok(())
}

fn system_appearance_from_window(
    appearance: WindowAppearance,
) -> crate::domain::appearance_settings::SystemAppearance {
    match appearance {
        WindowAppearance::Light | WindowAppearance::VibrantLight => {
            crate::domain::appearance_settings::SystemAppearance::Light
        }
        WindowAppearance::Dark | WindowAppearance::VibrantDark => {
            crate::domain::appearance_settings::SystemAppearance::Dark
        }
    }
}

fn theme_from_resolved(theme: crate::domain::appearance_settings::ResolvedTheme) -> Theme {
    let variant = match theme {
        crate::domain::appearance_settings::ResolvedTheme::Light => ThemeVariant::Light,
        crate::domain::appearance_settings::ResolvedTheme::Dark => ThemeVariant::Dark,
        crate::domain::appearance_settings::ResolvedTheme::Classic => ThemeVariant::Classic,
        crate::domain::appearance_settings::ResolvedTheme::HighContrast => {
            ThemeVariant::HighContrast
        }
    };
    Theme::from_variant(variant)
}

pub(super) fn resolve_window_theme(
    preference: crate::domain::appearance_settings::ThemePreference,
    system_appearance: WindowAppearance,
    always_dark_meetings: bool,
    window_override: crate::domain::appearance_settings::WindowThemeOverride,
) -> Theme {
    use crate::domain::appearance_settings::{ThemePreference, WindowThemeOverride};

    let system = system_appearance_from_window(system_appearance);
    let resolved = preference.resolve(system, always_dark_meetings, window_override);
    if preference == ThemePreference::System {
        if always_dark_meetings && window_override == WindowThemeOverride::Meeting {
            return Theme::from_variant(ThemeVariant::Dark);
        }
        return Theme::from_variant_for_appearance(ThemeVariant::System, system_appearance);
    }
    theme_from_resolved(resolved)
}

#[cfg(target_os = "macos")]
pub(super) fn native_application_appearance(
    preference: crate::domain::appearance_settings::ThemePreference,
) -> Option<WindowAppearance> {
    use crate::domain::appearance_settings::ThemePreference;

    match preference {
        ThemePreference::System => None,
        ThemePreference::Light | ThemePreference::Classic => Some(WindowAppearance::Light),
        ThemePreference::Dark | ThemePreference::HighContrast => Some(WindowAppearance::Dark),
    }
}

impl AppRoot {
    pub(super) fn handle_settings(&mut self, intent: SettingsIntent, cx: &mut Context<Self>) {
        match intent {
            SettingsIntent::LoadAbsence | SettingsIntent::SaveAbsence(_) => {
                let update = match intent {
                    SettingsIntent::SaveAbsence(value) => Some(value),
                    _ => None,
                };
                let saving = update.is_some();
                let auth = self.backend.rust().auth.clone();
                let generation = self
                    .backend
                    .rust()
                    .startup_generation
                    .load(Ordering::Acquire);
                let account_id = self.authenticated_account_id.clone();
                let runtime = crate::app_backend::runtime_handle().clone();
                cx.spawn(async move |root, cx| {
                    let result = runtime
                        .spawn(async move {
                            crate::application::settings_service::mailbox_absence(&auth, update)
                                .await
                        })
                        .await
                        .unwrap_or_else(|_| Err("settings.absence.network".into()));
                    let _ = root.update(cx, |root, cx| {
                        if root
                            .backend
                            .rust()
                            .startup_generation
                            .load(Ordering::Acquire)
                            != generation
                            || root.authenticated_account_id != account_id
                        {
                            return;
                        }
                        root.settings
                            .update(cx, |view, cx| view.receive_absence(result, saving, cx));
                    });
                })
                .detach();
            }
            SettingsIntent::LocaleSelected(code) => {
                self.locale_preference = code.clone();
                self.locale = locale_from_code(&code);
                self.general_settings.application_language =
                    crate::domain::general_settings::ApplicationLanguage::from_code(&code);
                if let Some(tray) = self.native_tray.as_mut() {
                    tray.set_locale(self.locale);
                }
                save_preferences(
                    &self.locale_preference,
                    self.appearance_settings.theme.code(),
                    self.show_chat_previews,
                );
                self.apply_theme_locale(cx);
            }
            SettingsIntent::AppearanceSettingsChanged(change) => {
                let previous = self.appearance_settings.clone();
                let updated = crate::application::settings_service::SettingsApplicationService
                    .apply_appearance(&previous, change);
                if let Err(error) =
                    save_appearance_settings(&updated, self.locale, &self.authenticated_account_id)
                {
                    eprintln!("[settings] could not persist appearance settings: {error}");
                    let feedback = crate::ui::i18n::tr(
                        self.locale,
                        "settings.errors.savePreferences",
                        "Não foi possível salvar as preferências.",
                    )
                    .to_string();
                    self.settings.update(cx, |view, cx| {
                        view.set_appearance_settings(previous, cx);
                        view.set_feedback(feedback, cx);
                    });
                    return;
                }
                let theme_changed = previous.theme != updated.theme;
                #[cfg(target_os = "macos")]
                if theme_changed {
                    cx.set_window_appearance(native_application_appearance(updated.theme));
                    if updated.theme == crate::domain::appearance_settings::ThemePreference::System
                    {
                        self.system_appearance = cx.window_appearance();
                    }
                }
                self.appearance_settings = updated.clone();
                if !self.authenticated_account_id.is_empty() {
                    self.account_emoji_skin_tones.insert(
                        self.authenticated_account_id.clone(),
                        updated.emoji_skin_tone,
                    );
                }
                self.settings.update(cx, |view, cx| {
                    view.set_appearance_settings(updated, cx);
                    view.set_feedback(String::new(), cx);
                });
                if theme_changed {
                    self.transition_theme(
                        resolve_window_theme(
                            self.appearance_settings.theme,
                            self.system_appearance,
                            false,
                            crate::domain::appearance_settings::WindowThemeOverride::None,
                        ),
                        cx,
                    );
                } else {
                    self.apply_theme_locale(cx);
                }
            }
            SettingsIntent::NotificationsChanged(preferences) => {
                self.notifications.preferences = preferences;
                self.hide_desktop_messages(cx);
                self.close_stale_desktop_notices(cx);
                let mut persisted = load_preferences();
                persisted.notifications = preferences;
                write_preferences(persisted);
                self.sync_backend(cx);
            }
            SettingsIntent::TestNotificationRequested => self.send_test_notification(cx),
            SettingsIntent::TestIncomingCallNotificationRequested => {
                self.test_incoming_call_notification(cx)
            }
            SettingsIntent::TestMeetingStartedNotificationRequested => {
                self.test_meeting_started_notification(cx)
            }
            SettingsIntent::OpenNotificationSettingsRequested => {
                Self::open_system_settings(
                    crate::domain::general_settings::SystemSettingsTarget::Notifications,
                    cx,
                );
            }
            SettingsIntent::DevicesSelected => {
                self.refresh_settings_devices(cx);
                self.refresh_call_report_availability(cx);
            }
            SettingsIntent::DeviceSettingsChanged(settings) => {
                self.apply_device_settings(settings, cx);
            }
            SettingsIntent::DeviceCameraPreview(start) => {
                if start {
                    Pin::new(&mut self.backend)
                        .start_meeting_camera_preview(self.device_settings.camera_id.clone());
                } else {
                    Pin::new(&mut self.backend).stop_meeting_camera_preview();
                }
            }
            SettingsIntent::DeviceTestCallRequested => self.request_device_test_call(cx),
            SettingsIntent::DeviceLocalAudioTestRequested => self.run_local_device_audio_test(cx),
            SettingsIntent::OpenCallReportsFolderRequested => {
                let Some(directory) = crate::infrastructure::local::app_dirs()
                    .map(|dirs| dirs.data_dir().join("call-reports"))
                else {
                    return;
                };
                if let Ok(url) = url::Url::from_directory_path(&directory) {
                    cx.open_url(url.as_str());
                }
            }
            SettingsIntent::AccountsSelected => {
                self.accounts_settings_feedback.clear();
                self.accounts_settings_feedback_is_error = false;
                self.refresh_account_profiles(cx);
            }
            SettingsIntent::AddAccountRequested(kind) => {
                self.connect_another_account(kind, cx);
            }
            SettingsIntent::OpenAccountRequested(profile_id) => {
                self.open_or_focus_account(profile_id, cx);
            }
            SettingsIntent::RemoveAccountRequested(profile_id) => {
                self.remove_saved_account(profile_id, cx);
            }
            SettingsIntent::SwitchOrganizationRequested(tenant_id) => {
                self.open_or_focus_organization(tenant_id, cx);
            }
            SettingsIntent::SignOutAccountRequested => {
                self.mark_active_account_signed_out(cx);
                Pin::new(&mut self.backend).sign_out();
            }
            SettingsIntent::GeneralSettingsChanged(change) => {
                let previous = self.general_settings.clone();
                let before = self.general_settings.show_menu_bar_extension;
                let updated = crate::application::settings_service::SettingsApplicationService
                    .apply(&self.general_settings, change);
                if let Err(error) = save_general_settings(&updated, self.locale) {
                    eprintln!("[settings] could not persist general settings: {error}");
                    let feedback = crate::ui::i18n::tr(
                        self.locale,
                        "settings.errors.savePreferences",
                        "Não foi possível salvar as preferências.",
                    )
                    .to_string();
                    self.settings.update(cx, |view, cx| {
                        view.set_general_settings(previous, cx);
                        view.set_feedback(feedback, cx);
                    });
                    return;
                }
                let startup_policy_changed = previous.start_on_login != updated.start_on_login
                    || previous.start_in_background != updated.start_in_background;
                if startup_policy_changed
                    && let Err(error) = crate::infrastructure::platform::startup::set_auto_start(
                        updated.start_on_login,
                        updated.start_in_background,
                    )
                {
                    eprintln!("[settings] could not update startup policy: {error}");
                    let _ = save_general_settings(&previous, self.locale);
                    let feedback = crate::ui::i18n::tr(
                        self.locale,
                        "settings.errors.startupPolicy",
                        "Não foi possível aplicar as preferências de inicialização.",
                    )
                    .to_string();
                    self.settings.update(cx, |view, cx| {
                        view.set_general_settings(previous, cx);
                        view.set_feedback(feedback, cx);
                    });
                    return;
                }
                if before != updated.show_menu_bar_extension {
                    if updated.show_menu_bar_extension {
                        let presence_visible = !self.authenticated_account_id.trim().is_empty();
                        let sender = self.intent_sender.clone();
                        self.native_tray = NativeTray::install(self.locale, move |action| {
                            let _ = sender.send(AppIntent::Tray(action));
                        })
                        .map_err(|error| {
                            eprintln!("[tray] {error}");
                            error
                        })
                        .ok();
                        if self.native_tray.is_none() {
                            if startup_policy_changed {
                                let _ = crate::infrastructure::platform::startup::set_auto_start(
                                    previous.start_on_login,
                                    previous.start_in_background,
                                );
                            }
                            let _ = save_general_settings(&previous, self.locale);
                            let locale = self.locale;
                            self.settings.update(cx, |view, cx| {
                                view.set_general_settings(previous, cx);
                                view.set_feedback(
                                    crate::ui::i18n::tr(
                                        locale,
                                        "settings.menuBar.enableFailed",
                                        "Não foi possível habilitar a extensão da bandeja neste ambiente.",
                                    )
                                    .to_string(),
                                    cx,
                                );
                            });
                            return;
                        }
                        if let Some(tray) = self.native_tray.as_mut() {
                            tray.set_presence_state(
                                &self.last_account_menu_presence,
                                presence_visible,
                            );
                        }
                    } else {
                        self.native_tray = None;
                    }
                }
                self.general_settings = updated;
                let settings_snapshot = self.general_settings.clone();
                self.settings.update(cx, |view, cx| {
                    view.set_general_settings(settings_snapshot, cx);
                    view.set_feedback(String::new(), cx);
                });
            }
            SettingsIntent::OpenSystemSettings(target) => {
                Self::open_system_settings(target, cx);
            }
            SettingsIntent::ChatPreviewsSelected(enabled) => {
                self.show_chat_previews = enabled;
                save_preferences(
                    &self.locale_preference,
                    self.appearance_settings.theme.code(),
                    self.show_chat_previews,
                );
                self.chat.update(cx, |view, cx| {
                    view.set_show_previews(enabled);
                    cx.notify();
                });
            }
            #[cfg(target_os = "linux")]
            SettingsIntent::NativeTitlebarSelected(enabled) => {
                self.use_native_titlebar = enabled;
                save_native_titlebar_preference(enabled);
                let windows = self
                    .main_window
                    .map(gpui::AnyWindowHandle::from)
                    .into_iter()
                    .chain(
                        self.detached_chat_windows
                            .values()
                            .map(|chat| chat.handle.into()),
                    )
                    .collect::<Vec<_>>();
                cx.defer(move |cx| {
                    for handle in windows {
                        let _ = handle.update(cx, |_, window, _| {
                            apply_linux_titlebar_preference(window, enabled);
                        });
                    }
                });
            }
        }
    }

    fn apply_device_settings(
        &mut self,
        settings: crate::domain::device_settings::DeviceSettings,
        cx: &mut Context<Self>,
    ) {
        let previous = self.device_settings.clone();
        if let Err(error) = apply_device_media_effects(&self.backend, &settings) {
            eprintln!("[settings] could not apply media effects: {error}");
            let feedback = tr(
                self.locale,
                "settings.devices.effectApplyFailed",
                "Não foi possível aplicar o efeito de mídia. A preferência anterior foi restaurada.",
            )
            .to_string();
            self.settings.update(cx, |view, cx| {
                view.set_device_settings(previous, cx);
                view.set_feedback(feedback, cx);
            });
            return;
        }
        if let Err(error) = save_device_settings(&settings, self.locale) {
            eprintln!("[settings] could not persist device settings: {error}");
            let _ = apply_device_media_effects(&self.backend, &previous);
            let feedback = tr(
                self.locale,
                "settings.errors.savePreferences",
                "Não foi possível salvar as preferências.",
            )
            .to_string();
            self.settings.update(cx, |view, cx| {
                view.set_device_settings(previous, cx);
                view.set_feedback(feedback, cx);
            });
            return;
        }
        self.device_settings = settings.clone();
        let preferred = settings.clone();
        self.meeting.update(cx, |view, cx| {
            view.set_prejoin_device_preferences(
                cx,
                preferred.camera_id,
                preferred.microphone_id,
                preferred.speaker_id,
            );
        });
        self.settings.update(cx, |view, cx| {
            view.set_device_settings(settings, cx);
            view.set_feedback(String::new(), cx);
        });
        if self.backend.rust().meeting_camera_preview_state.as_ref() != "off" {
            Pin::new(&mut self.backend)
                .start_meeting_camera_preview(self.device_settings.camera_id.clone());
        }
    }

    fn refresh_call_report_availability(&mut self, cx: &mut Context<Self>) {
        let Some(directory) = crate::infrastructure::local::app_dirs()
            .map(|dirs| dirs.data_dir().join("call-reports"))
        else {
            self.settings.update(cx, |view, cx| {
                view.set_device_call_report_available(false, cx)
            });
            return;
        };
        let root = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let available = cx
                .background_executor()
                .spawn(async move {
                    std::fs::read_dir(directory)
                        .ok()
                        .into_iter()
                        .flatten()
                        .filter_map(Result::ok)
                        .any(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
                })
                .await;
            let _ = root.update(cx, |root, cx| {
                root.settings.update(cx, |view, cx| {
                    view.set_device_call_report_available(available, cx)
                });
            });
        })
        .detach();
    }

    fn refresh_settings_devices(&mut self, cx: &mut Context<Self>) {
        self.settings_devices_generation = self.settings_devices_generation.wrapping_add(1);
        let expected = self.settings_devices_generation;
        cx.spawn(
            async move |root: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        let cameras =
                            crate::infrastructure::local::media_devices::discover_cameras();
                        let audio =
                            crate::infrastructure::local::media_devices::discover_audio_devices();
                        (cameras, audio)
                    })
                    .await;
                let _ = root.update(&mut *cx, |root, cx| {
                    if root.settings_devices_generation != expected {
                        return;
                    }
                    let cameras = result
                        .0
                        .unwrap_or_default()
                        .into_iter()
                        .map(|device| crate::ui::settings::DeviceOption {
                            id: device.id,
                            name: device.name,
                            is_default: device.is_default,
                        })
                        .collect::<Vec<_>>();
                    let (microphones, speakers) = result.1.unwrap_or_default();
                    let microphones = microphones
                        .into_iter()
                        .map(|device| crate::ui::settings::DeviceOption {
                            id: device.id,
                            name: device.name,
                            is_default: device.is_default,
                        })
                        .collect::<Vec<_>>();
                    let speakers = speakers
                        .into_iter()
                        .map(|device| crate::ui::settings::DeviceOption {
                            id: device.id,
                            name: device.name,
                            is_default: device.is_default,
                        })
                        .collect::<Vec<_>>();
                    root.settings.update(cx, |view, cx| {
                        view.set_device_inventory(cameras, microphones, speakers, cx);
                    });
                });
            },
        )
        .detach();
    }

    fn request_device_test_call(&mut self, cx: &mut Context<Self>) {
        let busy = self.pending_meeting_join.is_some()
            || self.pending_meeting_action.is_some()
            || self.meeting_join_controller.active().is_some()
            || self.backend.rust().meeting_call_busy;
        if busy || self.authenticated_account_id.trim().is_empty() {
            let (key, fallback) = if busy {
                (
                    "settings.devices.callAlreadyActive",
                    "A chamada de teste só pode começar quando não houver outra chamada ativa.",
                )
            } else {
                (
                    "settings.devices.signInRequired",
                    "Entre em uma conta do Teams para usar o Test Call Bot.",
                )
            };
            let feedback = tr(self.locale, key, fallback).to_string();
            self.settings.update(cx, |view, cx| {
                view.set_device_test_call_feedback(false, feedback, cx);
            });
            return;
        }
        self.settings.update(cx, |view, cx| {
            let feedback = tr(
                view.locale,
                "settings.devices.callPreparing",
                "Conectando ao serviço de chamada do Teams…",
            )
            .to_string();
            view.set_device_test_call_feedback(true, feedback, cx);
        });
        let generation = self
            .backend
            .rust()
            .startup_generation
            .load(Ordering::Acquire);
        let account_id = self.authenticated_account_id.clone();
        let runtime = crate::app_backend::runtime_handle().clone();
        let request = self.backend.create_echo_test_bot_thread();
        cx.spawn(async move |root, cx| {
            let result = runtime.spawn(request).await.unwrap_or_else(|error| {
                Err(crate::errors::AppError::new(
                    "teams_echo_test_bot",
                    error.to_string(),
                ))
            });
            let _ = root.update(cx, |root, cx| {
                if root.backend.rust().startup_generation.load(Ordering::Acquire) != generation
                    || root.authenticated_account_id != account_id
                {
                    return;
                }
                match result {
                    Ok(thread_id) => root.start_echo_test_bot_call(thread_id, cx),
                    Err(error) => {
                        eprintln!("[settings] Echo Test Bot setup failed: {}", error.code);
                        let feedback = tr(
                            root.locale,
                            "settings.devices.botUnavailable",
                            "O Test Call Bot não ficou acessível. A chamada Teams não foi iniciada; o teste local pode verificar captura e reprodução sem confirmar uma chamada.",
                        )
                        .to_string();
                        root.settings.update(cx, |view, cx| {
                            view.set_device_test_call_feedback(false, feedback, cx);
                        });
                    }
                }
            });
        })
        .detach();
    }

    fn start_echo_test_bot_call(&mut self, thread_id: String, cx: &mut Context<Self>) {
        let join_url = match crate::infrastructure::remote::meeting_protocol::echo_test_bot_join_url(
            &thread_id,
        ) {
            Ok(url) => url,
            Err(error) => {
                eprintln!("[settings] invalid Echo Test Bot thread: {error}");
                let feedback = tr(
                    self.locale,
                    "settings.devices.botUnavailable",
                    "O Test Call Bot não ficou acessível. A chamada Teams não foi iniciada; o teste local pode verificar captura e reprodução sem confirmar uma chamada.",
                )
                .to_string();
                self.settings.update(cx, |view, cx| {
                    view.set_device_test_call_feedback(false, feedback, cx);
                });
                return;
            }
        };
        let (microphone_name, speaker_name) = self
            .settings
            .read_with(cx, |view, _| view.selected_device_route_names());
        let account_display_name = self.meeting.read_with(cx, |view, cx| {
            view.prejoin()
                .read_with(cx, |prejoin, _| prejoin.authenticated_user_name.clone())
        });
        let meeting_data_json = serde_json::json!({
            "_directCallee": crate::infrastructure::remote::meeting_protocol::ECHO_TEST_BOT_MRI,
        })
        .to_string();
        let config = crate::application::meeting_join::JoinConfiguration {
            target: crate::application::meeting_join::JoinTarget::Existing,
            meeting_title: tr(self.locale, "settings.devices.testCall", "Chamada de teste")
                .to_string(),
            join_url,
            meeting_data_json,
            camera_enabled: false,
            camera_device_id: None,
            microphone_enabled: true,
            microphone_device_id: self.device_settings.microphone_id.clone(),
            speaker_device_id: self.device_settings.speaker_id.clone(),
            audio_mode: crate::application::meeting_join::JoinAudioMode::Computer,
            transfer_other_devices: false,
            background_choice: "none".into(),
            invite_on_join: false,
            account_display_name,
        };
        self.settings_test_call_active = true;
        self.settings_test_call_bot_connected = false;
        self.settings_test_call_microphone = microphone_name;
        self.settings_test_call_speaker = speaker_name;
        let feedback = tr(
            self.locale,
            "settings.devices.callInProgress",
            "Chamada iniciada. Fale após o sinal e ouça a reprodução do Test Call Bot.",
        )
        .to_string();
        self.settings.update(cx, |view, cx| {
            view.set_device_test_call_feedback(true, feedback, cx);
        });
        self.meeting.update(cx, |view, cx| {
            view.set_prejoin_preferences(
                cx,
                false,
                true,
                crate::ui::meeting::AudioMode::Computer,
                "none",
            );
        });
        self.open_meeting_prejoin_window(cx);
        if !self.begin_meeting_join_with_config(config, false, cx) {
            self.settings_test_call_active = false;
            self.settings.update(cx, |view, cx| {
                view.set_device_test_call_feedback(
                    false,
                    tr(
                        view.locale,
                        "settings.devices.callAlreadyActive",
                        "A chamada de teste só pode começar quando não houver outra chamada ativa.",
                    )
                    .to_string(),
                    cx,
                );
            });
        }
    }

    fn run_local_device_audio_test(&mut self, cx: &mut Context<Self>) {
        let microphone_id = self.device_settings.microphone_id.clone();
        let speaker_id = self.device_settings.speaker_id.clone();
        let (microphone_name, speaker_name) = self
            .settings
            .read_with(cx, |view, _| view.selected_device_route_names());
        let generation = self.meeting_audio_test_generation.clone();
        let expected = generation.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        self.settings
            .update(cx, |view, cx| view.set_device_local_test_busy(true, cx));
        let locale = self.locale;
        cx.spawn(async move |root, cx| {
            let worker_generation = generation.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    crate::infrastructure::local::media_devices::check_audio_devices(
                        microphone_id.as_deref(),
                        speaker_id.as_deref(),
                        || worker_generation.load(Ordering::Acquire) != expected,
                    )
                })
                .await;
            if generation.load(Ordering::Acquire) != expected {
                return;
            }
            let _ = root.update(cx, |root, cx| {
                let feedback = match result {
                    Ok(()) => tr_args(
                        locale,
                        "settings.devices.localTestSuccess",
                        "Teste local concluído: microfone {microphone}; alto-falante {speaker}. Captura e reprodução locais responderam. Esta execução não entrou em uma chamada Teams.",
                        [
                            ("microphone", microphone_name.as_str()),
                            ("speaker", speaker_name.as_str()),
                        ],
                    )
                    .to_string(),
                    Err(_) => tr_args(
                        locale,
                        "settings.devices.localTestFailure",
                        "O teste local não foi concluído. Microfone: {microphone}; alto-falante: {speaker}. Esta execução não entrou em uma chamada Teams.",
                        [
                            ("microphone", microphone_name.as_str()),
                            ("speaker", speaker_name.as_str()),
                        ],
                    )
                    .to_string(),
                };
                root.settings.update(cx, |view, cx| {
                    view.set_device_local_test_busy(false, cx);
                    view.set_device_test_call_feedback(false, feedback, cx);
                });
            });
        })
        .detach();
    }

    fn open_system_settings(
        target: crate::domain::general_settings::SystemSettingsTarget,
        cx: &mut Context<Self>,
    ) {
        #[cfg(target_os = "macos")]
        {
            let url = match target {
                crate::domain::general_settings::SystemSettingsTarget::LanguageAndRegion => {
                    "x-apple.systempreferences:com.apple.Localization-Settings.extension"
                }
                crate::domain::general_settings::SystemSettingsTarget::DateAndTime => {
                    "x-apple.systempreferences:com.apple.Date-Time-Settings.extension"
                }
                crate::domain::general_settings::SystemSettingsTarget::LoginItems => {
                    "x-apple.systempreferences:com.apple.LoginItems-Settings.extension"
                }
                crate::domain::general_settings::SystemSettingsTarget::Notifications => {
                    "x-apple.systempreferences:com.apple.Notifications-Settings.extension"
                }
            };
            cx.open_url(url);
        }
        #[cfg(target_os = "windows")]
        {
            let url = match target {
                crate::domain::general_settings::SystemSettingsTarget::LanguageAndRegion => {
                    "ms-settings:regionformatting"
                }
                crate::domain::general_settings::SystemSettingsTarget::DateAndTime => {
                    "ms-settings:dateandtime"
                }
                crate::domain::general_settings::SystemSettingsTarget::LoginItems => {
                    "ms-settings:startupapps"
                }
                crate::domain::general_settings::SystemSettingsTarget::Notifications => {
                    "ms-settings:notifications"
                }
            };
            cx.open_url(url);
        }
        #[cfg(target_os = "linux")]
        {
            let desktop = std::env::var("XDG_CURRENT_DESKTOP")
                .unwrap_or_default()
                .to_ascii_lowercase();
            let section = match target {
                crate::domain::general_settings::SystemSettingsTarget::LanguageAndRegion => {
                    "region"
                }
                crate::domain::general_settings::SystemSettingsTarget::DateAndTime => "datetime",
                crate::domain::general_settings::SystemSettingsTarget::LoginItems => "startup",
                crate::domain::general_settings::SystemSettingsTarget::Notifications => {
                    "notifications"
                }
            };
            let launched = if desktop.contains("gnome") {
                std::process::Command::new("gnome-control-center")
                    .arg(match section {
                        "datetime" => "date-time",
                        "startup" => "applications",
                        value => value,
                    })
                    .spawn()
                    .is_ok()
            } else if desktop.contains("kde") || desktop.contains("plasma") {
                std::process::Command::new("systemsettings").spawn().is_ok()
            } else if desktop.contains("xfce") {
                std::process::Command::new("xfce4-settings-manager")
                    .spawn()
                    .is_ok()
            } else if desktop.contains("mate") {
                std::process::Command::new("mate-control-center")
                    .spawn()
                    .is_ok()
            } else {
                false
            };
            if !launched {
                let _ = cx; // Other Linux desktops use their own settings manager.
            }
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
        {
            let _ = (target, cx);
        }
    }

    pub(super) fn transition_theme(&mut self, target: Theme, cx: &mut Context<Self>) {
        const DURATION: std::time::Duration = std::time::Duration::from_millis(170);
        const FRAME_INTERVAL: std::time::Duration = std::time::Duration::from_millis(16);

        self.theme_transition_generation = self.theme_transition_generation.wrapping_add(1);
        let generation = self.theme_transition_generation;
        let from = self.theme;
        if from == target {
            self.theme = target;
            self.apply_theme_locale(cx);
            cx.notify();
            return;
        }

        let started_at = std::time::Instant::now();
        self.theme = Theme::interpolate_app_window_colors(from, target, 0.0);
        self.apply_theme_locale(cx);
        cx.notify();

        let root = cx.weak_entity();
        cx.spawn(
            async move |_: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| loop {
                let remaining = DURATION.saturating_sub(started_at.elapsed());
                cx.background_executor()
                    .timer(remaining.min(FRAME_INTERVAL))
                    .await;
                let elapsed = started_at.elapsed();
                let progress = (elapsed.as_secs_f32() / DURATION.as_secs_f32()).clamp(0.0, 1.0);
                let finished = elapsed >= DURATION;
                let keep_animating = root
                    .update(cx, |root, cx| {
                        if root.theme_transition_generation != generation {
                            return false;
                        }
                        root.theme = if finished {
                            target
                        } else {
                            Theme::interpolate_app_window_colors(from, target, progress)
                        };
                        root.apply_theme_locale(cx);
                        cx.notify();
                        !finished
                    })
                    .unwrap_or(false);
                if !keep_animating {
                    break;
                }
            },
        )
        .detach();
    }

    pub(super) fn apply_theme_locale(&mut self, cx: &mut Context<Self>) {
        let theme = self.theme;
        let locale = self.locale;
        let show_previews = self.show_chat_previews;
        let appearance_settings = self.appearance_settings.clone();
        let general_settings = self.general_settings.clone();
        self.chat.update(cx, |view, cx| {
            view.set_theme_locale(theme, locale, cx);
            view.set_show_previews(show_previews);
            view.set_emoji_skin_tone(appearance_settings.emoji_skin_tone);
            cx.notify();
        });
        self.teams.update(cx, |view, cx| {
            view.set_theme(theme, locale, cx);
            cx.notify();
        });
        self.calendar.update(cx, |view, cx| {
            view.theme = theme;
            view.locale = locale;
            cx.notify();
        });
        self.rail.update(cx, |view, cx| {
            view.theme = theme;
            view.locale = locale;
            view.set_appearance_preferences(
                appearance_settings.app_rail_show_labels,
                appearance_settings.app_rail_auto_collapse,
                cx,
            );
            cx.notify();
        });
        let meeting_theme = resolve_window_theme(
            appearance_settings.theme,
            self.system_appearance,
            appearance_settings.always_dark_meetings,
            crate::domain::appearance_settings::WindowThemeOverride::Meeting,
        );
        self.meeting.update(cx, |view, cx| {
            view.set_theme_locale(meeting_theme, locale, cx);
            view.set_emoji_skin_tone(appearance_settings.emoji_skin_tone, cx);
        });
        self.top_bar.update(cx, |view, cx| {
            view.theme = theme;
            view.locale = locale;
            cx.notify();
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
        self.commander
            .update(cx, |view, cx| view.set_theme_locale(theme, locale, cx));
        self.settings.update(cx, |view, cx| {
            view.sync_theme_locale(theme, locale, cx);
            view.set_chat_previews_enabled(show_previews, cx);
            view.set_appearance_settings(appearance_settings.clone(), cx);
            view.notifications = self.notifications.preferences;
            view.set_general_settings(general_settings, cx);
            cx.notify();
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
        self.schedule_dialog.update(cx, |view, cx| {
            view.theme = theme;
            view.locale = locale;
            cx.notify();
        });
        for detached in self.detached_chat_windows.values() {
            let theme = theme;
            let locale = locale;
            let tone = appearance_settings.emoji_skin_tone;
            let _ = detached.handle.update(cx, |view, _, cx| {
                view.set_theme_locale(theme, locale, cx);
                view.set_emoji_skin_tone(tone, cx);
            });
        }
        self.quick_meeting_dialog.update(cx, |view, cx| {
            view.theme = theme;
            view.locale = locale;
            cx.notify();
        });
    }
}
