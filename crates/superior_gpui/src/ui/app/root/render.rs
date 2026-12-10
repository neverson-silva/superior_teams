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
        if self.chat_activation_subscription.is_none() {
            self.main_window_active = window.is_window_active();
            self.chat_activation_subscription =
                Some(cx.observe_window_activation(window, |this, window, cx| {
                    let active = window.is_window_active();
                    let became_active = active && !this.main_window_active;
                    this.main_window_active = active;
                    if became_active {
                        this.sync_visible_chat_now();
                        if this.screen == WindowScreen::Main
                            && this.page == NavigationTarget::Calendar
                            && this.backend.rust().auth_state == AUTHENTICATED
                        {
                            this.request_calendar_range(0, cx);
                            this.calendar_refresh_started_at = Some(std::time::Instant::now());
                        }
                    }
                }));
            if self.main_window_active {
                self.sync_visible_chat_now();
            }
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
                let profile_popup_bounds = Bounds::new(
                    point(viewport_width - px(320.), px(45.)),
                    size(px(290.), px(340.)),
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
                    .bg(rgb(self.theme.background))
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
                                && !profile_popup_bounds.contains(&event.position)
                                && !profile_button_bounds.contains(&event.position)
                            {
                                this.account_profile_open = false;
                                cx.notify();
                            }
                        },
                    ));
                }
                root.child(div().h(px(44.)).w_full().child(self.top_bar.clone()))
                    .child(div().h(px(1.)).w_full().bg(rgb(self.theme.line)))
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
                        element.child(self.account_profile_popover(cx))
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

    pub(super) fn account_profile_popover(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = self.theme;
        div()
            .id("account-profile-popover")
            .absolute()
            .top(px(45.))
            .right(px(30.))
            .w(px(290.))
            .h(px(340.))
            .p(px(20.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.surface))
            .shadow_lg()
            .child(
                div()
                    .id("account-profile-avatar")
                    .size(px(66.))
                    .rounded_full()
                    .bg(rgb(0x52a788))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(19.))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(rgb(0xffffff))
                    .child("NB"),
            )
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(gpui::FontWeight::BOLD)
                    .child("Neverson Bento"),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(theme.success))
                    .child(tr(self.locale, "presence.status.online", "Disponível")),
            )
            .child(div().w_full().h(px(1.)).bg(rgb(theme.line)))
            .child(
                div()
                    .w_full()
                    .text_size(px(10.))
                    .text_color(rgb(theme.muted))
                    .child("neverson@example.test"),
            )
            .child(div().flex_1())
            .child(
                div()
                    .id("account-profile-close")
                    .w_full()
                    .py(px(8.))
                    .rounded(px(6.))
                    .bg(rgb(theme.surface2))
                    .text_center()
                    .text_size(px(11.))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.account_profile_open = false;
                        cx.notify();
                    }))
                    .child(tr(self.locale, "chat-sections.close", "Fechar")),
            )
            .child(
                div()
                    .id("account-profile-sign-out")
                    .w_full()
                    .py(px(8.))
                    .rounded(px(6.))
                    .bg(rgb(theme.surface2))
                    .text_center()
                    .text_size(px(11.))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.account_profile_open = false;
                        this.open_authentication_window(cx);
                        cx.notify();
                    }))
                    .child("Sair da conta"),
            )
            .into_any_element()
    }
}
