use super::*;

impl SettingsPageView {
    pub fn set_device_camera_preview(
        &mut self,
        status: crate::ui::shared::CameraPreviewStatus,
        issue: impl Into<String>,
        image: Option<std::sync::Arc<RenderImage>>,
        cx: &mut Context<Self>,
    ) {
        self.camera_preview_status = status;
        self.camera_preview_issue = issue.into();
        self.camera_preview_image = image;
        cx.notify();
    }

    pub fn is_device_camera_preview_running(&self) -> bool {
        self.camera_preview_status.is_running()
    }

    fn device_selector_row(
        &mut self,
        selector: DeviceSelector,
        title: SharedString,
        description: SharedString,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let palette = SettingsPalette::from_theme(self.theme);
        let (devices, selected_id) = match selector {
            DeviceSelector::Microphone => (
                self.microphone_devices.clone(),
                self.device_settings.microphone_id.clone(),
            ),
            DeviceSelector::Speaker => (
                self.speaker_devices.clone(),
                self.device_settings.speaker_id.clone(),
            ),
            DeviceSelector::Camera => (
                self.camera_devices.clone(),
                self.device_settings.camera_id.clone(),
            ),
        };
        let default_device_name = devices
            .iter()
            .find(|device| device.is_default)
            .map(|device| device.name.as_str());
        let default_label = self.text("settings.devices.systemDefault", "Padrão do sistema");
        let selected: SharedString = selected_id
            .as_deref()
            .and_then(|id| devices.iter().find(|device| device.id == id))
            .map(|device| device.name.clone().into())
            .unwrap_or_else(|| {
                if let Some(effective) = default_device_name {
                    format!("{default_label} ({effective})").into()
                } else {
                    default_label.clone()
                }
            });
        let open = self.open_device_menu == Some(selector);
        let button_id = match selector {
            DeviceSelector::Microphone => "settings-device-microphone-select",
            DeviceSelector::Speaker => "settings-device-speaker-select",
            DeviceSelector::Camera => "settings-device-camera-select",
        };
        let button = div()
            .id(button_id)
            .w(px(232.))
            .h(px(32.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .rounded(px(5.))
            .border_1()
            .border_color(rgb(palette.border))
            .bg(rgb(palette.input))
            .px(px(12.))
            .text_size(px(13.))
            .font_weight(gpui::FontWeight::NORMAL)
            .text_color(rgb(palette.text))
            .cursor_pointer()
            .role(gpui::Role::ComboBox)
            .aria_expanded(open)
            .aria_label(title.clone())
            .tab_index(0)
            .focusable()
            .focus_visible(|style| style.border_2().border_color(rgb(palette.accent)))
            .hover(|style| style.bg(rgb(palette.hover)))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    this.open_device_menu =
                        (this.open_device_menu != Some(selector)).then_some(selector);
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_device_menu =
                    (this.open_device_menu != Some(selector)).then_some(selector);
                cx.notify();
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(selected),
            )
            .child(div().flex_none().child(tinted_fluent_icon(
                "ChevronDownRegular",
                if self.theme.variant == ThemeVariant::HighContrast {
                    self.theme.color_rgb("appText")
                } else {
                    palette.secondary
                },
                15.,
            )));

        let mut row = self.settings_row(title.clone(), description, button);
        if open {
            let mut options = div()
                .id(format!("settings-device-{selector:?}-options"))
                .max_h(px(220.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(2.));
            let default_option_label: SharedString = if let Some(effective) = default_device_name {
                format!("{default_label} ({effective})").into()
            } else {
                default_label
            };
            let is_default_selected = selected_id.is_none();
            options = options.child(
                SettingsSelect::option(
                    palette,
                    format!("settings-device-{selector:?}-default"),
                    default_option_label,
                    is_default_selected,
                    false,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.choose_device(selector, None, cx);
                })),
            );
            for device in devices {
                let id = device.id.clone();
                let label = if device.is_default {
                    format!(
                        "{} · {}",
                        device.name,
                        self.text("settings.devices.defaultTag", "padrão")
                    )
                } else {
                    device.name.clone()
                };
                let selected = selected_id.as_deref() == Some(device.id.as_str());
                options = options.child(
                    SettingsSelect::option(
                        palette,
                        format!("settings-device-{selector:?}-{}", device.id),
                        label.into(),
                        selected,
                        false,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.choose_device(selector, Some(id.clone()), cx);
                    })),
                );
            }
            row = row.child(SettingsSelect::menu(
                palette,
                match selector {
                    DeviceSelector::Microphone => "settings-device-microphone-menu",
                    DeviceSelector::Speaker => "settings-device-speaker-menu",
                    DeviceSelector::Camera => "settings-device-camera-menu",
                },
                title,
                232.,
                options,
            ));
        }
        row
    }

    fn switch_status_label(&self, enabled: bool) -> &'static str {
        match (self.locale, enabled) {
            (Locale::Es, true) => "Activada",
            (Locale::Es, false) => "Desactivada",
            (Locale::EnUs, true) => "On",
            (Locale::EnUs, false) => "Off",
            (Locale::Fr, true) => "Activé",
            (Locale::Fr, false) => "Désactivé",
            (_, true) => "Ligada",
            (_, false) => "Desligada",
        }
    }

    fn device_switch_row(
        &mut self,
        id: &'static str,
        title: SharedString,
        description: SharedString,
        enabled: bool,
        change: DeviceSettingToggle,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let palette = SettingsPalette::from_theme(self.theme);
        let status_label = self.switch_status_label(enabled);
        let control = div()
            .flex_none()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(10.))
            .text_size(px(12.5))
            .text_color(rgb(palette.secondary))
            .child(status_label)
            .child(SettingsSwitch::track(self.theme, palette, enabled, true));
        let title_for_accessibility = title.clone();
        self.settings_row(title, description, control)
            .id(id)
            .rounded(px(5.))
            .role(gpui::Role::Switch)
            .tab_index(0)
            .focusable()
            .aria_label(title_for_accessibility)
            .aria_toggled(if enabled {
                gpui::Toggled::True
            } else {
                gpui::Toggled::False
            })
            .cursor_pointer()
            .hover(|style| style.bg(rgb(palette.hover)))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    this.toggle_device_setting(change, cx);
                    cx.stop_propagation();
                }
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_device_setting(change, cx);
            }))
    }

    fn device_disabled_switch_row(
        &self,
        title: SharedString,
        description: SharedString,
    ) -> gpui::Div {
        let palette = SettingsPalette::from_theme(self.theme);
        let status_label = self.switch_status_label(false);
        let control = div()
            .flex_none()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(10.))
            .text_size(px(12.5))
            .text_color(rgb(palette.disabled_secondary()))
            .child(status_label)
            .child(SettingsSwitch::track(self.theme, palette, false, false));
        self.settings_row_with_state(title, description, control, SettingsSectionState::Disabled)
    }

    fn secondary_action_button(
        &self,
        id: &'static str,
        icon: &'static str,
        label: SharedString,
        busy: bool,
        palette: SettingsPalette,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .h(px(32.))
            .px(px(12.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .rounded(px(5.))
            .border_1()
            .border_color(rgb(palette.border))
            .bg(rgb(palette.input))
            .text_size(px(12.5))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(rgb(palette.text))
            .cursor_pointer()
            .when(busy, |button| {
                button.opacity(0.55).cursor(gpui::CursorStyle::Arrow)
            })
            .when(!busy, |button| {
                button.hover(|style| style.bg(rgb(palette.hover)))
            })
            .child(tinted_fluent_icon(icon, palette.icon, 15.))
            .child(label)
    }

    pub(super) fn render_devices_header_action(
        &self,
        palette: SettingsPalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let refresh_label = self.text("settings.devices.refresh", "Atualizar lista");
        let theme = self.theme;
        div()
            .id("settings-device-refresh")
            .size(px(30.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(5.))
            .cursor_pointer()
            .aria_label(refresh_label.clone())
            .tab_index(0)
            .focusable()
            .focus_visible(|style| style.border_2().border_color(rgb(palette.accent)))
            .hover(|style| style.bg(rgb(palette.hover)))
            .tooltip(move |_, cx| {
                let text = refresh_label.clone();
                cx.new(|_| crate::ui::shared::StyledToolTip::new(theme, text))
                    .into()
            })
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    this.emit_intent(SettingsIntent::DevicesSelected);
                    cx.notify();
                    cx.stop_propagation();
                }
            }))
            .on_click(cx.listener(|this, _, _, cx| {
                this.emit_intent(SettingsIntent::DevicesSelected);
                cx.notify();
            }))
            .child(tinted_fluent_icon(
                "ArrowClockwiseRegular",
                palette.icon,
                16.,
            ))
    }

    pub(super) fn render_device_settings(
        &mut self,
        available_width: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = self.theme;
        let palette = SettingsPalette::from_theme(theme);

        // Audio card
        let audio_selectors = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(self.device_selector_row(
                DeviceSelector::Speaker,
                self.text("settings.devices.speaker", "Alto-falante"),
                SharedString::default(),
                cx,
            ))
            .child(self.device_selector_row(
                DeviceSelector::Microphone,
                self.text("settings.devices.microphone", "Microfone"),
                SharedString::default(),
                cx,
            ))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(palette.secondary))
                    .child(self.text(
                        "settings.devices.nextCall",
                        "Os dispositivos selecionados serão utilizados na próxima chamada.",
                    )),
            );

        let audio_tests = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgb(palette.text))
                            .child(self.text("settings.devices.testAudioTitle", "Testar áudio")),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(palette.secondary))
                            .child(self.text(
                                "settings.devices.testAudioHelp",
                                "Teste o microfone e o alto-falante.",
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(
                        self.secondary_action_button(
                            "settings-device-test-call",
                            "CallRegular",
                            self.text("settings.devices.testCall", "Fazer chamada de teste"),
                            self.device_test_call_busy,
                            palette,
                        )
                        .when(!self.device_test_call_busy, |button| {
                            button.on_click(cx.listener(|this, _, _, cx| {
                                this.device_test_call_feedback.clear();
                                this.device_test_call_busy = true;
                                this.emit_intent(SettingsIntent::DeviceTestCallRequested);
                                cx.notify();
                            }))
                        }),
                    )
                    .child(
                        self.secondary_action_button(
                            "settings-device-local-test-call",
                            "Speaker2Regular",
                            self.text("settings.devices.localTest", "Teste local"),
                            self.device_local_test_busy,
                            palette,
                        )
                        .when(!self.device_local_test_busy, |button| {
                            button.on_click(cx.listener(|this, _, _, cx| {
                                this.emit_intent(SettingsIntent::DeviceLocalAudioTestRequested);
                                cx.notify();
                            }))
                        }),
                    ),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(palette.secondary))
                    .child(self.text(
                    "settings.devices.testCallHelp",
                    "A chamada de teste grava uma amostra de voz e a reproduz para você conferir.",
                )),
            )
            .when(!self.device_test_call_feedback.is_empty(), |area| {
                area.child(
                    div()
                        .w_full()
                        .rounded(px(6.))
                        .bg(rgb(palette.input))
                        .px(px(12.))
                        .py(px(8.))
                        .text_size(px(12.))
                        .text_color(rgb(palette.text))
                        .child(self.device_test_call_feedback.clone()),
                )
            });

        let audio_card_content = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(audio_selectors)
            .child(self.device_switch_row(
                "settings-device-agc",
                self.text(
                    "settings.devices.automaticGain",
                    "Ajustar automaticamente a sensibilidade do microfone",
                ),
                self.text(
                    "settings.devices.agcHelp",
                    "Ajusta automaticamente o volume do microfone.",
                ),
                self.device_settings.automatic_gain,
                DeviceSettingToggle::AutomaticGain,
                cx,
            ))
            .child(self.device_switch_row(
                "settings-device-noise-suppression",
                self.text("settings.devices.noiseSuppression", "Supressão de ruído"),
                self.text(
                    "settings.devices.noiseHelp",
                    "Reduz o ruído de fundo do microfone.",
                ),
                self.device_settings.noise_suppression,
                DeviceSettingToggle::NoiseSuppression,
                cx,
            ))
            .child(self.device_disabled_switch_row(
                self.text("settings.devices.hid", "Controles do dispositivo"),
                self.text(
                    "settings.devices.hidHelp",
                    "Sincroniza botões e luzes de headsets compatíveis.",
                ),
            ))
            .child(self.device_disabled_switch_row(
                self.text("settings.devices.voiceIsolation", "Isolamento de voz"),
                self.text(
                    "settings.devices.voiceIsolationHelp",
                    "Destaca sua voz e reduz vozes ao redor.",
                ),
            ))
            .child(self.device_disabled_switch_row(
                self.text("settings.devices.spatialAudio", "Áudio espacial"),
                self.text(
                    "settings.devices.spatialAudioHelp",
                    "Posiciona o áudio dos participantes no espaço.",
                ),
            ))
            .child(self.device_disabled_switch_row(
                self.text("settings.devices.secondaryRinger", "Toque secundário"),
                self.text(
                    "settings.devices.secondaryRingerHelp",
                    "Toca chamadas recebidas em um segundo dispositivo.",
                ),
            ))
            .child(elevated_divider(
                theme,
                SurfaceEdge::Bottom,
                SurfaceElevation::Subtle,
                palette.border,
                px(1.),
                px(0.),
            ))
            .child(audio_tests);

        let audio_card = self.settings_card(
            "Speaker2Regular",
            self.text("settings.devices.audio", "Áudio"),
            self.text(
                "settings.devices.audioHelp",
                "Escolha os dispositivos de áudio e ajuste o microfone.",
            ),
            audio_card_content,
        );

        // Video card with 16:9 shared CameraPreview
        let preview_width = (available_width - 88.).clamp(200., 360.);
        let preview_height = (preview_width * 9.0 / 16.0).round();
        let preview_status = self.camera_preview_status;
        let preview_image = self.camera_preview_image.clone();
        let status_text = crate::ui::shared::localized_camera_preview_issue(
            self.locale,
            preview_status,
            &self.camera_preview_issue,
        );
        let empty_action = if preview_status == crate::ui::shared::CameraPreviewStatus::Inactive {
            Some(
                self.secondary_action_button(
                    "settings-device-preview-action",
                    "VideoRegular",
                    self.text("settings.devices.startPreview", "Ativar prévia"),
                    false,
                    palette,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.emit_intent(SettingsIntent::DeviceCameraPreview(true));
                    cx.notify();
                }))
                .into_any_element(),
            )
        } else if preview_status.is_error() {
            Some(
                self.secondary_action_button(
                    "settings-device-preview-action",
                    "ArrowClockwiseRegular",
                    self.text("settings.devices.previewRetry", "Tentar novamente"),
                    false,
                    palette,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.emit_intent(SettingsIntent::DeviceCameraPreview(true));
                    cx.notify();
                }))
                .into_any_element(),
            )
        } else {
            None
        };
        let active_overlay_action =
            (preview_status == crate::ui::shared::CameraPreviewStatus::Active).then(|| {
                self.secondary_action_button(
                    "settings-device-preview-action",
                    "VideoOffRegular",
                    self.text("settings.devices.stopPreview", "Desativar prévia"),
                    false,
                    palette,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.emit_intent(SettingsIntent::DeviceCameraPreview(false));
                    cx.notify();
                }))
                .into_any_element()
            });

        let preview = crate::ui::shared::render_camera_preview_surface(
            crate::ui::shared::CameraPreviewSurfaceProps {
                width: preview_width,
                height: preview_height,
                frame: preview_image,
                object_fit: ObjectFit::Contain,
                background_rgb: palette.input,
                border_rgb: Some(palette.border),
                status: preview_status,
                status_text,
                status_color_rgb: if preview_status.is_error() {
                    theme.danger
                } else {
                    palette.secondary
                },
                icon_color_rgb: palette.secondary,
                spinner_color_rgb: palette.accent,
                empty_action,
                active_overlay_action,
            },
        );

        let video_card_content = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(preview)
            .child(self.device_selector_row(
                DeviceSelector::Camera,
                self.text("settings.devices.camera", "Câmera"),
                self.text(
                    "settings.devices.cameraNextCall",
                    "Usada pela próxima chamada e pela prévia quando iniciada.",
                ),
                cx,
            ))
            .child(self.device_switch_row(
                "settings-device-mirror",
                self.text("settings.devices.mirror", "Espelhar meu vídeo"),
                self.text(
                    "settings.devices.mirrorHelp",
                    "Espelha a imagem da prévia local.",
                ),
                self.device_settings.mirror_local_video,
                DeviceSettingToggle::Mirror,
                cx,
            ))
            .child(self.device_switch_row(
                "settings-device-brightness",
                self.text("settings.devices.brightness", "Ajustar brilho"),
                self.text(
                    "settings.devices.brightnessHelp",
                    "Melhora a imagem em ambientes pouco iluminados.",
                ),
                self.device_settings.adjust_brightness,
                DeviceSettingToggle::Brightness,
                cx,
            ))
            .child(self.device_switch_row(
                "settings-device-soft-focus",
                self.text("settings.devices.softFocus", "Foco suave"),
                self.text(
                    "settings.devices.softFocusHelp",
                    "Suaviza a aparência do vídeo.",
                ),
                self.device_settings.soft_focus,
                DeviceSettingToggle::SoftFocus,
                cx,
            ))
            .child(self.device_disabled_switch_row(
                self.text("settings.devices.greenScreen", "Tela verde"),
                self.text(
                    "settings.devices.greenScreenHelp",
                    "Melhora o recorte de fundo usando tela verde.",
                ),
            ))
            .child(self.device_disabled_switch_row(
                self.text("settings.devices.superResolution", "Super-resolução"),
                self.text(
                    "settings.devices.superResolutionHelp",
                    "Melhora a nitidez do vídeo em conexões lentas.",
                ),
            ));

        let video_card = self.settings_card(
            "VideoRegular",
            self.text("settings.devices.video", "Vídeo"),
            self.text(
                "settings.devices.videoHelp",
                "Escolha a câmera e ajuste os efeitos da imagem.",
            ),
            video_card_content,
        );

        // Call diagnostics card
        let diagnostics_content = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(self.device_switch_row(
                "settings-device-save-call-reports",
                self.text(
                    "settings.devices.saveCallReports",
                    "Salvar relatórios de chamadas",
                ),
                self.text(
                    "settings.devices.saveCallReportsHelp",
                    "Mantém os 30 relatórios locais mais recentes, sem dados pessoais, links ou conteúdo de conversas.",
                ),
                self.device_settings.save_call_reports,
                DeviceSettingToggle::SaveCallReports,
                cx,
            ))
            .when(self.device_call_report_available, |area| {
                area.child(
                    div().flex().items_center().child(
                        div()
                            .id("settings-device-open-call-reports")
                            .h(px(30.))
                            .px(px(10.))
                            .rounded(px(5.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(12.5))
                            .text_color(rgb(palette.accent))
                            .hover(|style| style.bg(rgb(palette.hover)))
                            .cursor_pointer()
                            .child(tinted_fluent_icon("FolderOpenRegular", palette.accent, 14.))
                            .child(self.text(
                                "settings.devices.openCallReports",
                                "Abrir pasta de relatórios",
                            ))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.emit_intent(SettingsIntent::OpenCallReportsFolderRequested);
                                cx.notify();
                            })),
                    ),
                )
            });

        let diagnostics_card = self.settings_card(
            "DocumentTextRegular",
            self.text(
                "settings.devices.diagnosticsTitle",
                "Diagnóstico de chamadas",
            ),
            self.text(
                "settings.devices.diagnosticsHelp",
                "Gerencie relatórios locais usados para diagnóstico de áudio e vídeo.",
            ),
            diagnostics_content,
        );

        // Room devices card (entire section disabled)
        let room_devices_card = self.settings_card_with_state(
            "DesktopToolboxRegular",
            self.text("settings.devices.connectedDevices", "Dispositivos de sala"),
            self.text(
                "settings.devices.connectedDevicesHelp",
                "Recursos para salas de reunião ainda não estão disponíveis.",
            ),
            SettingsSectionState::Disabled,
            self.device_disabled_switch_row(
                self.text(
                    "settings.devices.meetingRoomMode",
                    "Modo de sala de reunião",
                ),
                self.text(
                    "settings.devices.meetingRoomHelp",
                    "Conecta telas e periféricos compartilhados da sala.",
                ),
            ),
        );

        div()
            .id("settings-devices-content")
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .max_w(px(1160.))
            .mx_auto()
            .flex()
            .flex_col()
            .gap(px(14.))
            .px(px(24.))
            .py(px(18.))
            .overflow_y_scroll()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::close_menus_outside))
            .child(audio_card)
            .child(video_card)
            .child(diagnostics_card)
            .child(room_devices_card)
    }
}
