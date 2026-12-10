use super::*;

impl AppRoot {
    pub(super) fn handle_settings(&mut self, intent: SettingsIntent, cx: &mut Context<Self>) {
        match intent {
            SettingsIntent::LocaleSelected(code) => {
                self.locale_preference = code.clone();
                self.locale = locale_from_code(&code);
                save_preferences(
                    &self.locale_preference,
                    theme_choice(self.theme_variant),
                    self.show_chat_previews,
                );
                self.apply_theme_locale(cx);
            }
            SettingsIntent::ThemeSelected(choice) => {
                self.theme_variant = theme_from_choice(&choice);
                let theme =
                    Theme::from_variant_for_appearance(self.theme_variant, self.system_appearance);
                self.transition_theme(theme, cx);
                save_preferences(&self.locale_preference, &choice, self.show_chat_previews);
            }
            SettingsIntent::ChatPreviewsSelected(enabled) => {
                self.show_chat_previews = enabled;
                save_preferences(
                    &self.locale_preference,
                    theme_choice(self.theme_variant),
                    self.show_chat_previews,
                );
                self.chat.update(cx, |view, cx| {
                    view.set_show_previews(enabled);
                    cx.notify();
                });
            }
            SettingsIntent::VerifySession => self.settings.update(cx, |view, cx| {
                view.set_feedback(
                    tr(
                        self.locale,
                        "settings.mockedActionNotice",
                        "Esta ação é uma simulação local. Nenhuma janela externa, serviço ou integração foi acessada.",
                    )
                    .to_string(),
                    cx,
                );
            }),
            SettingsIntent::ConnectAccount => self.open_authentication_window(cx),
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
        let mock_action_description = tr(
            locale,
            "settings.mockedActionNotice",
            "Esta ação é uma simulação local. Nenhuma janela externa, serviço ou integração foi acessada.",
        )
        .to_string();
        self.chat.update(cx, |view, cx| {
            view.set_theme_locale(theme, locale);
            view.set_show_previews(show_previews);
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
            cx.notify();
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
        self.splash.update(cx, |view, cx| {
            view.theme = theme;
            view.locale = locale;
            cx.notify();
        });
        self.search.update(cx, |view, cx| {
            view.theme = theme;
            view.locale = locale;
            cx.notify();
        });
        self.search_flyout.update(cx, |view, cx| {
            view.theme = theme;
            view.locale = locale;
            cx.notify();
        });
        self.settings.update(cx, |view, cx| {
            view.theme = theme;
            view.locale = locale;
            view.set_chat_previews_enabled(show_previews, cx);
            view.set_mock_action_description(mock_action_description, cx);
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
        self.quick_meeting_dialog.update(cx, |view, cx| {
            view.theme = theme;
            view.locale = locale;
            cx.notify();
        });
    }
}
