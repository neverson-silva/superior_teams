use super::*;

impl Render for AppRoot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let application_modal_active = self
            .application_modal_role()
            .is_some_and(|role| role.relationship().modality == WindowModality::ApplicationModal);
        if self.appearance_subscription.is_none() {
            self.apply_system_appearance(window.appearance(), cx);
            self.appearance_subscription =
                Some(cx.observe_window_appearance(window, |this, window, cx| {
                    this.apply_system_appearance(window.appearance(), cx)
                }));
        }
        if self.window_bounds_subscription.is_none() {
            self.window_bounds_subscription =
                Some(cx.observe_window_bounds(window, |_, window, _| {
                    save_window_preferences(window.bounds(), window.is_maximized())
                }));
        }
        if self.window_display_subscription.is_none() {
            self.main_window_display_id = window.display(cx).map(|display| display.id());
            self.window_display_subscription =
                Some(cx.observe_window_display(window, |this, window, cx| {
                    this.main_window_display_id = window.display(cx).map(|display| display.id());
                }));
        }
        if self.chat_activation_subscription.is_none() {
            self.main_window_active = window.is_window_active();
            Pin::new(&mut self.backend).set_user_activity(self.main_window_active);
            self.chat_activation_subscription =
                Some(cx.observe_window_activation(window, |this, window, _cx| {
                    let active = window.is_window_active();
                    if active != this.main_window_active {
                        this.main_window_active = active;
                        Pin::new(&mut this.backend).set_user_activity(active);
                    }
                }));
        }
        let screen = match self.screen {
            WindowScreen::Splash | WindowScreen::Authentication => {
                div().size_full().into_any_element()
            }
            WindowScreen::Main => {
                let page = if self.search_results_visible {
                    self.search.clone().into_any_element()
                } else {
                    match self.page {
                        NavigationTarget::Teams => self.teams.clone().into_any_element(),
                        NavigationTarget::Calendar => self.calendar.clone().into_any_element(),
                        NavigationTarget::Settings => self.settings_view(cx),
                        _ => self.chat.clone().into_any_element(),
                    }
                };
                let page_animation_key = if self.search_results_visible {
                    "search-results"
                } else {
                    match self.page {
                        NavigationTarget::Teams => "teams",
                        NavigationTarget::Calendar => "calendar",
                        NavigationTarget::Settings => "settings",
                        NavigationTarget::Calls => "calls",
                        NavigationTarget::Activity => "activity",
                        NavigationTarget::VivaEngage => "viva-engage",
                        NavigationTarget::OneDrive => "one-drive",
                        NavigationTarget::Chat => "chat",
                    }
                };
                let page = div().size_full().child(page).with_animation(
                    page_animation_key,
                    Animation::new(std::time::Duration::from_millis(180))
                        .with_easing(|delta| 1.0 - (1.0 - delta).powi(3)),
                    |page, progress| page.opacity(0.72 + 0.28 * progress),
                );
                let conversation_search_overlay = self
                    .chat
                    .update(cx, |view, cx| view.render_conversation_search_overlay(cx));
                if conversation_search_overlay.is_some() {
                    if self.conversation_search_subscription.is_none() {
                        // The panel is composed outside ChatView, so forward its invalidations.
                        self.conversation_search_subscription =
                            Some(cx.observe(&self.chat, |_, _, cx| cx.notify()));
                    }
                } else {
                    self.conversation_search_subscription = None;
                }
                let rail_width = if window.bounds().size.width < px(900.) {
                    56.
                } else {
                    66.
                };
                let viewport_width = window.viewport_size().width;
                let viewport_height = window.viewport_size().height;
                let search_flyout_open = self.search_flyout.read(cx).open;
                let flyout_width = (viewport_width / px(1.) - 24.0).min(620.0);
                let flyout_height = (viewport_height / px(1.) - 72.0).min(410.0);
                let search_flyout_bounds = Bounds::new(
                    point(
                        px(((viewport_width / px(1.) - flyout_width) / 2.0).max(8.0)),
                        px(38.),
                    ),
                    size(px(flyout_width), px(flyout_height)),
                );
                let conversation_search_open =
                    conversation_search_overlay.is_some() && !application_modal_active;
                let conversation_search_bounds = Bounds::new(
                    point(viewport_width - px(380.), px(45.)),
                    size(
                        px(370.),
                        if viewport_height > px(45.) {
                            viewport_height - px(45.)
                        } else {
                            px(0.)
                        },
                    ),
                );
                // Menu principal (316 px, 10 px da borda direita) e submenu
                // (316 px, 334 px da borda direita) compartilham a mesma área
                // de captura para fechar ao clicar fora.
                let profile_popup_bounds = Bounds::new(
                    point(viewport_width - px(650.), px(44.)),
                    size(px(640.), px(720.)),
                );
                let profile_button_offset = if self.top_bar.read(cx).uses_client_side_fallback {
                    166.
                } else {
                    38.
                };
                let profile_button_bounds = Bounds::new(
                    point(viewport_width - px(profile_button_offset), px(8.)),
                    size(px(28.), px(28.)),
                );
                let mut root = div()
                    .relative()
                    .flex()
                    .flex_col()
                    .size_full()
                    .font(crate::ui::theme::application_ui_font())
                    .bg(rgb(self.theme.background))
                    .text_color(rgb(self.theme.text));
                if (self.account_profile_open && !application_modal_active)
                    || conversation_search_open
                    || search_flyout_open
                {
                    root = root.capture_any_mouse_down(cx.listener(
                        move |this, event: &gpui::MouseDownEvent, _, cx| {
                            if search_flyout_open && !search_flyout_bounds.contains(&event.position)
                            {
                                this.search_flyout
                                    .update(cx, |view, cx| view.set_open(false, cx));
                            }
                            if conversation_search_open
                                && !conversation_search_bounds.contains(&event.position)
                            {
                                this.chat
                                    .update(cx, |view, cx| view.close_conversation_search(cx));
                            }
                            if this.account_profile_open
                                && !application_modal_active
                                && !profile_popup_bounds.contains(&event.position)
                                && !profile_button_bounds.contains(&event.position)
                            {
                                this.account_profile_open = false;
                                this.account_action_page = None;
                                this.account_menu.update(cx, |view, cx| view.close(cx));
                                cx.notify();
                            }
                        },
                    ));
                }
                root.child(div().h(px(44.)).w_full().child(self.top_bar.clone()))
                    .child(div().h(px(1.)).w_full().bg(rgb(self.theme.line)))
                    .when(self.teams_connectivity_banner_visible, |element| {
                        element.child(self.render_teams_connectivity_banner())
                    })
                    .when(self.reauth_required, |element| {
                        element.child(self.render_reauth_banner(cx))
                    })
                    .when(self.active_other_device_call.is_some(), |element| {
                        element.child(self.render_other_device_call_banner(cx))
                    })
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_h(px(0.))
                            .child(div().w(px(rail_width)).h_full().child(self.rail.clone()))
                            .child(div().flex_1().min_w(px(0.)).child(page)),
                    )
                    .child(self.search_flyout.clone())
                    .when(self.account_profile_open, |element| {
                        element.child(self.account_menu.clone())
                    })
                    .when(self.service_info_message.is_some(), |element| {
                        element.child(self.service_info_popover(cx))
                    })
                    .child(self.profile_dialog.clone())
                    .child(self.directory_person_dialog.clone())
                    .child(self.about_dialog.clone())
                    .child(self.message_attachment_preview_dialog.clone())
                    .child(self.team_members_dialog.clone())
                    .child(self.team_settings_dialog.clone())
                    .child(self.team_tags_dialog.clone())
                    .child(self.calendar_event_dialog.clone())
                    .child(self.calendar_context_menu.clone())
                    .child(self.calendar_activity_dialog.clone())
                    .child(self.calendar_forward_dialog.clone())
                    .child(self.schedule_dialog.clone())
                    .child(self.quick_meeting_dialog.clone())
                    .when(self.pending_calendar_delete.is_some(), |element| {
                        element.child(self.calendar_delete_dialog(cx))
                    })
                    .child(self.resize_handles.clone())
                    .when_some(conversation_search_overlay, |element, overlay| {
                        element.child(overlay)
                    })
                    .when(self.service_notice.is_some(), |element| {
                        let notice = self.service_notice.clone().unwrap_or_default();
                        element.child(
                            div()
                                .absolute()
                                .bottom(px(16.))
                                .left(px(82.))
                                .max_w(px(460.))
                                .px(px(14.))
                                .py(px(10.))
                                .rounded(px(7.))
                                .bg(rgb(self.theme.surface2))
                                .border_1()
                                .border_color(rgb(self.theme.line))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(12.))
                                        .child(div().flex_1().text_size(px(11.)).child(notice))
                                        .child(
                                            div()
                                                .id("service-notice-dismiss")
                                                .cursor_pointer()
                                                .text_color(rgb(self.theme.brand_bright))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.service_notice = None;
                                                    cx.notify();
                                                }))
                                                .child("×"),
                                        ),
                                ),
                        )
                    })
                    .when(
                        self.active_incoming_call.is_some()
                            || !self.active_live_meetings.is_empty(),
                        |element| {
                            let incoming = self.active_incoming_call.clone();
                            let live_meetings = self.active_live_meetings.clone();
                            let theme = self.theme;
                            element.child(
                                div()
                                    .absolute()
                                    .bottom(px(16.))
                                    .right(px(16.))
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.))
                                    .when_some(incoming, |stack, data| {
                                        let accept_audio_data = data.clone();
                                        let accept_video_data = data.clone();
                                        stack.child(crate::ui::meeting::render_incoming_call_toast(
                                            theme,
                                            &data,
                                            move |this: &mut Self, cx| {
                                                this.accept_incoming_call_overlay(
                                                    &accept_audio_data,
                                                    false,
                                                    cx,
                                                );
                                            },
                                            move |this: &mut Self, cx| {
                                                this.accept_incoming_call_overlay(
                                                    &accept_video_data,
                                                    true,
                                                    cx,
                                                );
                                            },
                                            |this: &mut Self, cx| {
                                                this.active_incoming_call = None;
                                                Pin::new(&mut this.backend).decline_incoming_call();
                                                cx.notify();
                                            },
                                            cx,
                                        ))
                                    })
                                    .children(live_meetings.into_iter().take(2).map(|meeting| {
                                        let join_meeting = meeting.clone();
                                        let chat_thread = meeting.thread_id.clone();
                                        let dismiss_thread = meeting.thread_id.clone();
                                        crate::ui::meeting::render_meeting_started_banner(
                                            theme,
                                            &meeting,
                                            move |this: &mut Self, cx| {
                                                let url = join_meeting
                                                    .join_url
                                                    .clone()
                                                    .unwrap_or_default();
                                                this.open_prejoin_for_realtime_meeting(
                                                    join_meeting.title.clone(),
                                                    url,
                                                    this.meeting_camera_enabled,
                                                    cx,
                                                );
                                                Pin::new(&mut this.backend)
                                                    .dismiss_live_meeting_banner(
                                                        join_meeting.thread_id.clone(),
                                                    );
                                            },
                                            move |this: &mut Self, cx| {
                                                this.page = NavigationTarget::Chat;
                                                this.search_results_visible = false;
                                                Pin::new(&mut this.backend)
                                                    .select_chat(chat_thread.clone());
                                                cx.notify();
                                            },
                                            move |this: &mut Self, cx| {
                                                this.active_live_meetings
                                                    .retain(|m| m.thread_id != dismiss_thread);
                                                Pin::new(&mut this.backend)
                                                    .dismiss_live_meeting_banner(
                                                        dismiss_thread.clone(),
                                                    );
                                                cx.notify();
                                            },
                                            cx,
                                        )
                                    })),
                            )
                        },
                    )
                    .when(application_modal_active, |element| {
                        element.child(application_modal_input_shield())
                    })
                    .into_any_element()
            }
        };
        div()
            .size_full()
            .when(!application_modal_active, |element| {
                element
                    .on_action(cx.listener(|this, _: &FocusGlobalSearch, window, cx| {
                        this.top_bar
                            .update(cx, |view, cx| view.focus_search(window, cx));
                    }))
                    .on_action(
                        cx.listener(|this, _: &FocusConversationSearch, window, cx| {
                            this.chat
                                .update(cx, |view, cx| view.open_conversation_search(window, cx));
                            cx.notify();
                        }),
                    )
            })
            .when(
                self.account_profile_open && !application_modal_active,
                |element| {
                    element.on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                        if event.keystroke.key == "escape" {
                            this.account_profile_open = false;
                            this.account_action_page = None;
                            this.account_menu.update(cx, |view, cx| view.close(cx));
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }))
                },
            )
            .when(application_modal_active, |element| {
                element
                    .capture_key_down(|_, _, cx| cx.stop_propagation())
                    .capture_key_up(|_, _, cx| cx.stop_propagation())
            })
            .track_focus(&self.focus_handle)
            .child(screen)
    }
}

impl AppRoot {
    pub(super) fn apply_system_appearance(
        &mut self,
        appearance: WindowAppearance,
        cx: &mut Context<Self>,
    ) {
        self.system_appearance = appearance;
        if self.theme_variant == ThemeVariant::System {
            let theme = Theme::from_variant_for_appearance(self.theme_variant, appearance);
            if theme.variant != self.theme.variant || theme.is_dark != self.theme.is_dark {
                self.transition_theme(theme, cx);
            }
        }
    }

    pub(super) fn settings_view(&self, _cx: &mut Context<Self>) -> gpui::AnyElement {
        self.settings.clone().into_any_element()
    }

    pub(super) fn open_prejoin_for_realtime_meeting(
        &mut self,
        title: String,
        join_url: String,
        camera_enabled: bool,
        cx: &mut Context<Self>,
    ) {
        self.meeting_join_url = join_url.clone();
        self.meeting_data_json = "{}".into();
        self.meeting_camera_enabled = camera_enabled;
        self.meeting.update(cx, |view, cx| {
            let prejoin = view.prejoin();
            prejoin.update(cx, |prejoin, cx| {
                prejoin.reset_for_new_window();
                prejoin.camera_on = camera_enabled;
                cx.notify();
            });
            view.set_prejoin_data(cx, title, join_url);
            view.show_prejoin(cx);
        });
        self.open_meeting_prejoin_window(cx);
    }

    pub(super) fn accept_incoming_call_overlay(
        &mut self,
        data: &crate::ui::meeting::IncomingCallToastData,
        with_video: bool,
        cx: &mut Context<Self>,
    ) {
        self.active_incoming_call = None;
        Pin::new(&mut self.backend).accept_incoming_call(with_video);
        let title = if !data.subject.trim().is_empty() {
            data.subject.clone()
        } else {
            data.caller_name.clone()
        };
        if let Some(thread) = data.thread_id.as_deref().filter(|id| !id.trim().is_empty()) {
            let join_url = format!(
                "https://teams.microsoft.com/l/meetup-join/{}/0",
                percent_encoding::utf8_percent_encode(thread, percent_encoding::NON_ALPHANUMERIC)
            );
            self.open_prejoin_for_realtime_meeting(title, join_url, with_video, cx);
        } else {
            // 1:1 direct call accepted directly via POST {links.acceptance}
            // without requiring a meeting thread_id.
            self.meeting.update(cx, |view, cx| {
                view.set_prejoin_data(cx, title, "");
                view.show_live(cx);
            });
            self.open_live_meeting_window(cx);
        }
        cx.notify();
    }

    fn render_teams_connectivity_banner(&self) -> gpui::AnyElement {
        let high_contrast = matches!(self.theme.variant, ThemeVariant::HighContrast);
        let (background, border, icon, text, link, link_hover) = if high_contrast {
            (
                self.theme.background,
                self.theme.text,
                self.theme.text,
                self.theme.text,
                self.theme.brand_bright,
                self.theme.brand_bright,
            )
        } else if self.theme.is_dark {
            (0x4b1f00, 0xf7630c, 0xffb900, 0xf5f5f5, 0xb4b6ff, 0xd0d1ff)
        } else {
            (0xfff4ce, 0xf7630c, 0x8a5200, 0x242424, 0x4f52b2, 0x3d4094)
        };
        let (prefix, link_label) = match self.locale.resolved() {
            Locale::PtBr => (
                "Algo deu errado ao se conectar ao Teams. Reconecte-se para continuar a conversa. Para obter mais opções, visite nossa ",
                "página de conectividade",
            ),
            Locale::EnUs => (
                "Something went wrong connecting to Teams. Reconnect to continue the conversation. For more options, visit our ",
                "connectivity page",
            ),
            Locale::Es => (
                "Se produjo un error al conectarse a Teams. Vuelve a conectarte para continuar la conversación. Para obtener más opciones, visita nuestra ",
                "página de conectividad",
            ),
            Locale::Fr => (
                "Une erreur s’est produite lors de la connexion à Teams. Reconnectez-vous pour poursuivre la conversation. Pour plus d’options, consultez notre ",
                "page de connectivité",
            ),
            Locale::System => unreachable!("resolved locale cannot be System"),
        };

        div()
            .id("teams-connectivity-banner")
            .w_full()
            .min_h(px(32.))
            .px(px(12.))
            .py(px(5.))
            .bg(rgb(background))
            .border_t_1()
            .border_b_1()
            .border_color(rgb(border))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(crate::ui::assets::tinted_fluent_icon(
                "Alert24Regular",
                icon,
                18.,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(3.))
                    .text_size(px(13.))
                    .line_height(px(18.))
                    .text_color(rgb(text))
                    .child(prefix)
                    .child(
                        div()
                            .id("teams-connectivity-page-link")
                            .cursor_pointer()
                            .text_color(rgb(link))
                            .underline()
                            .hover(|style| style.text_color(rgb(link_hover)))
                            .on_click(|_, _, cx| {
                                cx.open_url("https://connectivity.office.com/res/");
                            })
                            .child(link_label),
                    ),
            )
            .into_any_element()
    }

    fn render_reauth_banner(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let high_contrast = matches!(self.theme.variant, ThemeVariant::HighContrast);
        let (
            bg,
            border,
            icon_color,
            text_color,
            link_color,
            link_hover,
            btn_bg,
            btn_hover,
            btn_border,
            btn_text,
        ) = if high_contrast {
            (
                self.theme.background,
                self.theme.text,
                self.theme.text,
                self.theme.text,
                self.theme.brand_bright,
                self.theme.brand_bright,
                self.theme.background,
                self.theme.surface2,
                self.theme.text,
                self.theme.text,
            )
        } else if self.theme.is_dark {
            (
                0x3b0509, 0xc50f1f, 0xdc626d, 0xffffff, 0x7f85f5, 0x9299f7, 0x292929, 0x383838,
                0x666666, 0xffffff,
            )
        } else {
            (
                0xfdf3f4, 0xeeacb2, 0xb10e1c, 0x242424, 0x4f52b2, 0x3d4094, 0xffffff, 0xf5f5f5,
                0xd1d1d1, 0x242424,
            )
        };

        let message = tr(
            self.locale,
            "auth.signInRequiredBanner",
            "Precisamos que você entre novamente. Isso pode ser uma solicitação do seu departamento de TI ou do Teams, ou o resultado de uma atualização de senha.",
        );
        let learn_more = tr(
            self.locale,
            "auth.signInLearnMore",
            "Saiba mais sobre solicitações de entrada",
        );
        let cta = tr(self.locale, "auth.signInRequiredCta", "Entrar");
        let in_progress = self.reauth_in_progress;

        div()
            .id("auth-sign-in-required-banner")
            .w_full()
            .min_h(px(36.))
            .px(px(12.))
            .py(px(6.))
            .bg(rgb(bg))
            .border_t_1()
            .border_b_1()
            .border_color(rgb(border))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(crate::ui::assets::diamond_dismiss_filled_icon(
                icon_color, 18.,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(4.))
                    .text_size(px(13.))
                    .line_height(px(18.))
                    .text_color(rgb(text_color))
                    .child(message)
                    .child(
                        div()
                            .id("auth-sign-in-required-learn-more")
                            .cursor_pointer()
                            .text_color(rgb(link_color))
                            .underline()
                            .hover(|style| style.text_color(rgb(link_hover)))
                            .on_click(|_, _, cx| {
                                cx.open_url("https://aka.ms/authlearnmore");
                            })
                            .child(learn_more),
                    ),
            )
            .child(
                div()
                    .id("auth-sign-in-required-cta")
                    .flex_none()
                    .h(px(24.))
                    .min_w(px(58.))
                    .px(px(12.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(btn_border))
                    .bg(rgb(btn_bg))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(btn_text))
                    .when(in_progress, |el| el.opacity(0.65))
                    .when(!in_progress, |el| {
                        el.cursor_pointer()
                            .hover(|style| style.bg(rgb(btn_hover)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let _ = this.intent_sender.send(AppIntent::Authentication(
                                    AuthenticationIntent::Reauthenticate,
                                ));
                                cx.notify();
                            }))
                    })
                    .child(cta),
            )
            .into_any_element()
    }

    fn render_other_device_call_banner(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(call) = self.active_other_device_call.as_ref() else {
            return div().size_0().into_any_element();
        };
        let bg = self.theme.color_rgb("otherDeviceCallBannerBackground");
        let border = self.theme.color_rgb("otherDeviceCallBannerBorder");
        let foreground = self.theme.color_rgb("otherDeviceCallBannerForeground");
        let button_background = self.theme.color_rgb("otherDeviceCallButtonBackground");
        let button_hover = self.theme.color_rgb("otherDeviceCallButtonHoverBackground");
        let button_border = self.theme.color_rgb("otherDeviceCallButtonBorder");
        let button_foreground = self.theme.color_rgb("otherDeviceCallButtonForeground");
        let dismiss_foreground = self.theme.color_rgb("otherDeviceCallDismissForeground");
        let dismiss_hover = self
            .theme
            .color_rgb("otherDeviceCallDismissHoverBackground");
        let banner_font = crate::ui::theme::other_device_call_banner_font();

        let trimmed_title = call.title.trim();
        let message = if trimmed_title.is_empty() {
            tr(
                self.locale,
                "meeting.otherDeviceBannerNoTitle",
                "Você está em uma chamada em outro dispositivo. Quer entrar neste?",
            )
            .to_string()
        } else {
            tr(
                self.locale,
                "meeting.otherDeviceBannerWithTitle",
                "Você está no {title} em outro dispositivo. Quer entrar neste?",
            )
            .replace("{title}", trimmed_title)
        };
        let join_label = tr(
            self.locale,
            "meeting.otherDeviceJoinAction",
            "Ingressar na chamada",
        );

        div()
            .id("other-device-call-banner")
            .w_full()
            .min_h(px(36.))
            .px(px(12.))
            .bg(rgb(bg))
            .border_t_1()
            .border_b_1()
            .border_color(rgb(border))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(crate::ui::assets::phone_desktop_add_icon(foreground, 20.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .font(banner_font.clone())
                    .text_size(px(13.8))
                    .line_height(px(18.))
                    .font_weight(gpui::FontWeight::NORMAL)
                    .text_color(rgb(foreground))
                    .child(message),
            )
            .child(
                div()
                    .id("other-device-call-join-btn")
                    .flex_none()
                    .h(px(24.))
                    .px(px(9.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(button_border))
                    .bg(rgb(button_background))
                    .flex()
                    .items_center()
                    .justify_center()
                    .font(banner_font.clone())
                    .text_size(px(11.8))
                    .font_weight(gpui::FontWeight::NORMAL)
                    .text_color(rgb(button_foreground))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(button_hover)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(call) = this.active_other_device_call.clone() {
                            this.open_companion_selection_window(&call, cx);
                        }
                    }))
                    .child(join_label),
            )
            .child(
                div()
                    .id("other-device-call-dismiss-btn")
                    .flex_none()
                    .size(px(30.))
                    .rounded(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(dismiss_hover)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(call) = this.active_other_device_call.take() {
                            Pin::new(&mut this.backend).dismiss_other_device_call(call.call_id);
                            cx.notify();
                        }
                    }))
                    .child(crate::ui::assets::dismiss_regular_icon(
                        dismiss_foreground,
                        16.,
                    )),
            )
            .into_any_element()
    }
}
