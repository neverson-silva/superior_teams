use super::*;

impl Render for AppRoot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope("ui.app_root");
        let application_modal_active = self
            .application_modal_role()
            .is_some_and(|role| role.relationship().modality == WindowModality::ApplicationModal);
        let active_modal_stack = self.visible_modal_stack(cx);
        self.modal_manager
            .synchronize(&active_modal_stack, window, cx);
        let top_modal = self.modal_manager.top();
        if self.appearance_subscription.is_none() {
            let appearance = window.appearance();
            self.system_appearance = appearance;
            #[cfg(target_os = "macos")]
            cx.set_window_appearance(super::settings::native_application_appearance(
                self.appearance_settings.theme,
            ));
            if self.appearance_settings.theme
                == crate::domain::appearance_settings::ThemePreference::System
            {
                let theme = Theme::from_variant_for_appearance(ThemeVariant::System, appearance);
                if theme != self.theme {
                    // Resolve the persisted preference before building the first
                    // frame. The observer below animates only later OS changes.
                    self.theme = theme;
                    self.apply_theme_locale(cx);
                }
            }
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
        #[cfg(target_os = "windows")]
        self.notifications.set_window(window);
        if self.chat_activation_subscription.is_none() {
            self.main_window_active = window.is_window_active();
            tracing::info!(
                target: "superior_teams::window",
                event = "main_window_state",
                active = self.main_window_active,
                visibility = ?window.visibility(),
                "main window state observed"
            );
            // Keep Trouter user.activity active while the desktop session is open;
            // marking "inactive" on brief window-focus changes causes Trouter to
            // throttle/coalesce realtime pushes while the user works in other apps.
            Pin::new(&mut self.backend).set_user_activity(true);
            self.chat_activation_subscription =
                Some(cx.observe_window_activation(window, |this, window, cx| {
                    let active = window.is_window_active();
                    if active != this.main_window_active {
                        this.main_window_active = active;
                        tracing::info!(
                            target: "superior_teams::window",
                            event = "main_window_activation_changed",
                            hovered = window.is_window_hovered(),
                            page = ?this.page,
                            active,
                            visibility = ?window.visibility(),
                            "main window activation changed"
                        );
                        if active {
                            Pin::new(&mut this.backend).set_user_activity(true);
                            Pin::new(&mut this.backend).check_realtime_liveness();
                            if this.page == NavigationTarget::Chat {
                                let chat = this.chat.read(cx).selected_chat_id().to_owned();
                                this.clear_chat_notifications(&chat, cx);
                            }
                        }
                        // The Linux frame changes its shadow and border opacity
                        // with activation, even when the page itself is idle.
                        cx.notify();
                    }
                }));
        }
        if self.window_visibility_subscription.is_none() {
            self.window_visibility_subscription = Some(cx.observe_window_visibility(
                window,
                |_, visibility, window, _| {
                    tracing::info!(
                        target: "superior_teams::window",
                        event = "main_window_visibility_changed",
                        visibility = ?visibility,
                        active = window.is_window_active(),
                        "main window visibility changed"
                    );
                },
            ));
        }
        let screen = match self.screen {
            WindowScreen::Authentication => div().size_full().into_any_element(),
            WindowScreen::Main => {
                crate::startup_trace::event(
                    "main_root_render",
                    crate::startup_trace::generation(),
                    "gpui",
                    "",
                );
                #[cfg(target_os = "linux")]
                let blurred_chrome =
                    self.native_chrome_blur && self.theme.variant != ThemeVariant::HighContrast;
                #[cfg(not(target_os = "linux"))]
                let blurred_chrome = false;
                let window_corners = crate::ui::windowing::client_window_corner_mask(window);
                let round_window_edges = window_corners.any();
                let use_rounded_shell =
                    crate::ui::windowing::uses_rounded_application_shell(window);
                let window_corner_radius = px(12.);
                let chrome_background = self.theme.app_chrome_background(blurred_chrome);
                let page_background = rgb(self.theme.background);
                let page = if self.search_results_visible {
                    self.search.clone().into_any_element()
                } else {
                    match self.page {
                        NavigationTarget::Teams => self.teams.clone().into_any_element(),
                        NavigationTarget::Calendar => self.calendar.clone().into_any_element(),
                        NavigationTarget::Activity => self.activity_feed.clone().into_any_element(),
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
                let rail_width = crate::ui::windowing::app_rail_width(window);
                let titlebar_height = crate::ui::windowing::app_titlebar_height(window);
                let viewport_width = window.viewport_size().width;
                let viewport_height = window.viewport_size().height;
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
                #[cfg(target_os = "linux")]
                let profile_popup_bounds = self.account_menu.read(cx).popup_bounds(window);
                #[cfg(not(target_os = "linux"))]
                let profile_popup_bounds = vec![Bounds::new(
                    point(viewport_width - px(650.), px(44.)),
                    size(px(640.), px(720.)),
                )];
                let profile_button_bounds = if cfg!(target_os = "linux") {
                    Bounds::new(
                        point(px(0.), viewport_height - px(54.)),
                        size(rail_width, px(44.)),
                    )
                } else {
                    let profile_button_offset =
                        if crate::ui::windowing::uses_client_titlebar(window) {
                            166.
                        } else {
                            38.
                        };
                    Bounds::new(
                        point(viewport_width - px(profile_button_offset), px(8.)),
                        size(px(28.), px(28.)),
                    )
                };
                let mut root = div()
                    .relative()
                    .flex()
                    .flex_col()
                    .size_full()
                    .font(crate::ui::theme::application_ui_font())
                    .when(!blurred_chrome && !round_window_edges, |root| {
                        root.bg(page_background)
                    })
                    .text_color(rgb(self.theme.text));
                if (self.account_profile_open && !application_modal_active)
                    || conversation_search_open
                {
                    root = root.capture_any_mouse_down(cx.listener(
                        move |this, event: &gpui::MouseDownEvent, _, cx| {
                            if conversation_search_open
                                && !conversation_search_bounds.contains(&event.position)
                            {
                                this.chat
                                    .update(cx, |view, cx| view.close_conversation_search(cx));
                            }
                            if this.account_profile_open
                                && !application_modal_active
                                && !profile_popup_bounds
                                    .iter()
                                    .any(|bounds| bounds.contains(&event.position))
                                && !profile_button_bounds.contains(&event.position)
                            {
                                this.account_action_page = None;
                                this.set_account_profile_open(false, cx);
                                cx.notify();
                            }
                        },
                    ));
                }
                let title_bar = div()
                    .h(titlebar_height)
                    .w_full()
                    .bg(chrome_background)
                    .when(window_corners.top_left, |titlebar| {
                        titlebar.rounded_tl(window_corner_radius)
                    })
                    .when(window_corners.top_right, |titlebar| {
                        titlebar.rounded_tr(window_corner_radius)
                    })
                    .child(self.top_bar.clone());
                let section_divider = div()
                    .h(px(1.))
                    .w_full()
                    .when(use_rounded_shell, |divider| {
                        divider
                            .flex()
                            .bg(chrome_background)
                            .child(div().w(rail_width).h_full())
                            .child(div().flex_1().h_full().bg(rgb(self.theme.line)))
                    })
                    .when(!use_rounded_shell, |divider| {
                        divider.bg(rgb(self.theme.line))
                    });
                root.child(title_bar)
                    .child(section_divider)
                    .when(self.teams_connectivity_banner_visible, |element| {
                        element.child(self.render_teams_connectivity_banner(cx))
                    })
                    .when(self.reauth_required, |element| {
                        element.child(self.render_reauth_banner(window, cx))
                    })
                    .when(self.active_other_device_call.is_some(), |element| {
                        element.child(self.render_other_device_call_banner(cx))
                    })
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_h(px(0.))
                            .child(
                                div()
                                    .w(rail_width)
                                    .h_full()
                                    .bg(chrome_background)
                                    .when(window_corners.bottom_left, |rail| {
                                        rail.rounded_bl(window_corner_radius)
                                    })
                                    .child(self.rail.clone()),
                            )
                            .child({
                                let pane = div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .bg(page_background)
                                    .when(use_rounded_shell, |pane| {
                                        pane.relative().rounded_tl(px(8.))
                                    })
                                    .when(window_corners.bottom_right, |pane| {
                                        pane.rounded_br(window_corner_radius)
                                    })
                                    .child(page);
                                if use_rounded_shell {
                                    pane.child(rounded_shell_corner_cutout(chrome_background))
                                } else {
                                    pane
                                }
                            }),
                    )
                    .when(crate::startup_trace::enabled(), |root| {
                        let generation = crate::startup_trace::generation();
                        root.child(
                            gpui::canvas(
                                |_, _, _| (),
                                move |_, (), _, _| {
                                    crate::startup_trace::main_root_painted(generation);
                                },
                            )
                            .absolute()
                            .size(px(0.)),
                        )
                    })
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
                    .when(!cfg!(target_os = "linux"), |element| {
                        element.child(self.resize_handles.clone())
                    })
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
                    .child(self.commander.clone())
                    .when(application_modal_active, |element| {
                        element.child(application_modal_input_shield())
                    })
                    .into_any_element()
            }
        };
        let content = div()
            .size_full()
            .when(
                cfg!(target_os = "linux") && self.screen == WindowScreen::Main,
                |content| content.child(main_window_pointer_observer()),
            )
            .when(!application_modal_active, |element| {
                element
                    .on_action(cx.listener(|this, _: &StartNewChat, _, cx| {
                        this.page = NavigationTarget::Chat;
                        this.search_results_visible = false;
                        this.rail
                            .update(cx, |view, cx| view.set_page(NavigationTarget::Chat, cx));
                        this.chat.update(cx, |view, cx| view.open_new_chat(cx));
                        cx.notify();
                    }))
                    .on_action(cx.listener(|this, _: &FocusGlobalSearch, window, cx| {
                        this.commander
                            .update(cx, |view, cx| view.open_and_focus(window, cx));
                        cx.notify();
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
                self.account_profile_open && !application_modal_active && top_modal.is_none(),
                |element| {
                    element.on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                        if event.keystroke.key == "escape" {
                            this.account_action_page = None;
                            this.set_account_profile_open(false, cx);
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }))
                },
            )
            .when(
                top_modal.is_some() && !application_modal_active,
                |element| {
                    element.on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                        if event.keystroke.key == "escape"
                            && let Some(top) = this.modal_manager.top()
                        {
                            this.dismiss_top_modal_if_open(top, cx);
                            cx.stop_propagation();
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
            .child(screen);
        #[cfg(target_os = "linux")]
        if self.screen == WindowScreen::Main {
            return self
                .linux_window_frame
                .wrap(window, content.into_any_element(), self.theme);
        }
        let content = crate::ui::windowing::clip_client_window_corners(window, content);
        content
    }
}

// Register before the controls paint. A parent div's capture listener is
// filtered by its hitbox and misses presses over occluding descendants.
fn main_window_pointer_observer() -> impl IntoElement {
    gpui::canvas(
        |_, _, _| (),
        |_, (), window, _| {
            window.on_mouse_event(|event: &gpui::MouseDownEvent, phase, window, _| {
                if !phase.capture() || event.button != gpui::MouseButton::Left {
                    return;
                }
                let active = window.is_window_active();
                tracing::info!(
                    target: "superior_teams::window",
                    event = "main_window_pointer_press",
                    active_before = active,
                    activation_requested = !active,
                    visibility = ?window.visibility(),
                    click_count = event.click_count,
                    position = ?event.position,
                );
                if !active {
                    window.activate_window();
                }
            });
            window.on_mouse_event(|event: &gpui::MouseUpEvent, phase, window, _| {
                if phase.capture() && event.button == gpui::MouseButton::Left {
                    tracing::info!(
                        target: "superior_teams::window",
                        event = "main_window_pointer_release",
                        active = window.is_window_active(),
                        visibility = ?window.visibility(),
                        position = ?event.position,
                    );
                }
            });
        },
    )
    .absolute()
    .size(px(0.))
}

const ROUNDED_SHELL_CORNER_RADIUS: f32 = 8.;
const ROUNDED_SHELL_CORNER_CUTOUT: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8" viewBox="0 0 8 8"><path d="M0 0H8A8 8 0 0 0 0 8Z"/></svg>"#;

fn rounded_shell_corner_cutout(background: gpui::Rgba) -> impl IntoElement {
    gpui::svg()
        .data(ROUNDED_SHELL_CORNER_CUTOUT)
        .absolute()
        .top_0()
        .left_0()
        .size(px(ROUNDED_SHELL_CORNER_RADIUS))
        .text_color(background)
}

impl AppRoot {
    pub(super) fn apply_system_appearance(
        &mut self,
        appearance: WindowAppearance,
        cx: &mut Context<Self>,
    ) {
        #[cfg(target_os = "macos")]
        if self.appearance_settings.theme
            != crate::domain::appearance_settings::ThemePreference::System
        {
            // AppKit reports GPUI's app-wide override here while a manual
            // theme is selected; it is not a fresh OS appearance observation.
            return;
        }
        self.system_appearance = appearance;
        if self.appearance_settings.theme
            == crate::domain::appearance_settings::ThemePreference::System
        {
            let theme = Theme::from_variant_for_appearance(ThemeVariant::System, appearance);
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

    fn render_teams_connectivity_banner(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let background = self.theme.color_rgb("connectivityBannerBackground");
        let border = self.theme.color_rgb("connectivityBannerBorder");
        let icon = self.theme.color_rgb("connectivityBannerIcon");
        let text = self.theme.color_rgb("connectivityBannerText");
        let link = self.theme.color_rgb("connectivityBannerLink");
        let link_hover = self.theme.color_rgb("connectivityBannerLinkHover");
        let prefix = tr(
            self.locale,
            "auth.connectivityProblem",
            "Something went wrong connecting to Teams. Reconnect to continue the conversation. For more options, visit our ",
        );
        let link_label = tr(self.locale, "auth.connectivityPage", "connectivity page");
        let reconnect_label = if self.teams_reconnect_in_progress {
            tr(self.locale, "auth.reconnecting", "Reconnecting…")
        } else {
            tr(self.locale, "auth.reconnect", "Reconectar")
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
            .child(
                div()
                    .id("teams-reconnect-session")
                    .h(px(24.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(border))
                    .text_size(px(12.))
                    .text_color(rgb(text))
                    .when(self.teams_reconnect_in_progress, |button| {
                        button.opacity(0.65)
                    })
                    .when(!self.teams_reconnect_in_progress, |button| {
                        button
                            .cursor_pointer()
                            .hover(|style| style.bg(rgb(self.theme.surface2)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let _ = this.intent_sender.send(AppIntent::Authentication(
                                    AuthenticationIntent::ReconnectTeams,
                                ));
                                cx.notify();
                            }))
                    })
                    .child(reconnect_label),
            )
            .into_any_element()
    }

    fn render_reauth_banner(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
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
        ) = (
            self.theme.color_rgb("reauthBannerBackground"),
            self.theme.color_rgb("reauthBannerBorder"),
            self.theme.color_rgb("reauthBannerIcon"),
            self.theme.color_rgb("reauthBannerText"),
            self.theme.color_rgb("reauthBannerLink"),
            self.theme.color_rgb("reauthBannerLinkHover"),
            self.theme.color_rgb("reauthBannerButtonBackground"),
            self.theme.color_rgb("reauthBannerButtonHover"),
            self.theme.color_rgb("reauthBannerButtonBorder"),
            self.theme.color_rgb("reauthBannerButtonText"),
        );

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
        let theme = self.theme;
        let spinner = in_progress.then(|| {
            window.use_keyed_state("reauth-banner-spinner", cx, |_, _| {
                let id = match theme.variant {
                    ThemeVariant::Dark => fluent_ui::ThemeId::Dark,
                    ThemeVariant::Light => fluent_ui::ThemeId::Light,
                    ThemeVariant::Classic => fluent_ui::ThemeId::Classic,
                    ThemeVariant::HighContrast => fluent_ui::ThemeId::HighContrast,
                    ThemeVariant::System if theme.is_dark => fluent_ui::ThemeId::Dark,
                    ThemeVariant::System => fluent_ui::ThemeId::Light,
                };
                fluent_ui::components::Spinner::new(fluent_ui::ThemeResolver.resolve(id))
                    .size(fluent_ui::components::SpinnerSize::ExtraTiny)
            })
        });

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
                    .gap(px(6.))
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(btn_text))
                    .when(in_progress, |el| el.opacity(0.75))
                    .when(!in_progress, |el| {
                        el.cursor_pointer()
                            .hover(|style| style.bg(rgb(btn_hover)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reauth_in_progress = true;
                                let _ = this.intent_sender.send(AppIntent::Authentication(
                                    AuthenticationIntent::Reauthenticate,
                                ));
                                cx.notify();
                            }))
                    })
                    .when_some(spinner, |el, spinner| el.child(spinner))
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
