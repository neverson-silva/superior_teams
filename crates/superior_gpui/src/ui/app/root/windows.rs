use super::*;

#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) enum WindowOpenKey {
    Role(WindowRole),
    DetachedChat(String),
}

impl AppRoot {
    pub(super) fn is_opening_window(&self, role: WindowRole) -> bool {
        self.window_open_requests
            .contains_key(&WindowOpenKey::Role(role))
    }

    pub(super) fn cancel_window_open(&mut self, role: WindowRole) {
        self.window_open_requests.remove(&WindowOpenKey::Role(role));
    }

    pub(super) fn open_tracked_window<V: Render>(
        &mut self,
        key: WindowOpenKey,
        options: WindowOptions,
        build: impl FnOnce(&mut Window, &mut gpui::App) -> Entity<V> + 'static,
        finish: impl FnOnce(&mut Self, Option<WindowHandle<V>>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.window_open_requests.contains_key(&key) {
            return;
        }
        let request = Rc::new(());
        self.window_open_requests
            .insert(key.clone(), request.clone());
        cx.notify();
        cx.spawn(
            async move |root: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                let is_current = |root: &Self| {
                    root.window_open_requests
                        .get(&key)
                        .is_some_and(|current| Rc::ptr_eq(current, &request))
                };
                if !root
                    .read_with(cx, |root, _| is_current(root))
                    .unwrap_or(false)
                {
                    return;
                }
                // GPUI 0.3 opens windows after the current entity update. Check the
                // request again after awaiting so a close or retry can supersede it.
                let mut opened = match cx.open_window(options, build).await {
                    Ok(window) => Some(window),
                    Err(error) => {
                        eprintln!("Could not open GPUI window: {error}");
                        None
                    }
                };
                let _ = root.update(cx, |root, cx| {
                    if is_current(root) {
                        root.window_open_requests.remove(&key);
                        finish(root, opened.take(), cx);
                        cx.notify();
                    }
                });
                if let Some(window) = opened {
                    let _ = window.update(cx, |_, window, _| {
                        WindowRole::release_native_window(window);
                        window.remove_window();
                    });
                }
            },
        )
        .detach();
    }

    pub(super) fn open_service_info(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.service_info_message = Some(message.into());
        cx.notify();
    }

    pub(super) fn service_info_popover(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(message) = self.service_info_message.clone() else {
            return div().into_any_element();
        };
        let theme = self.theme;
        div()
            .id("service-info-popover")
            .absolute()
            .top(px(134.))
            .left(px(76.))
            .w(px(280.))
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.surface))
            .shadow_lg()
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(message),
            )
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(rgb(theme.muted))
                    .whitespace_normal()
                    .child(tr(
                        self.locale,
                        "settings.mockedActionNotice",
                        "Esta ação é simulada localmente. Nenhuma janela externa, serviço ou integração foi usado.",
                    )),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .child(
                        div()
                            .id("service-info-close")
                            .px(px(10.))
                            .py(px(5.))
                            .rounded(px(5.))
                            .text_size(px(10.))
                            .cursor_pointer()
                            .hover(|style| style.bg(rgb(theme.surface2)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.service_info_message = None;
                                cx.notify();
                            }))
                            .child(tr(self.locale, "message-dialog.close", "Fechar")),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn open_authentication_window(&mut self, cx: &mut Context<Self>) {
        if let Some(window) = self.authentication_window {
            if window
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
            {
                return;
            }
            self.authentication_window = None;
        }
        if self.is_opening_window(WindowRole::Authentication) {
            return;
        }
        let bounds = self
            .authentication_window_bounds
            .take()
            .map(WindowBounds::Windowed)
            .unwrap_or_else(|| {
                WindowBounds::Windowed(Bounds::centered(None, size(px(520.), px(590.)), cx))
            });
        let title = format!(
            "SuperiorTeams · {}",
            tr(self.locale, "startup.connectTitle", "Conectar conta")
        );
        let mut policy = WindowChromePolicy::current();
        policy.window_title = "SuperiorTeams · Conectar conta";
        let mut options = WindowOptions {
            window_bounds: Some(bounds),
            window_min_size: Some(size(px(480.), px(540.))),
            ..Default::default()
        };
        WindowRole::Authentication.configure_options(&mut options);
        policy.configure_window_options(&mut options);
        // This view has no custom titlebar. Keep native controls and window
        // movement on Linux, where the shared app policy uses client chrome.
        #[cfg(target_os = "linux")]
        {
            options.window_decorations = Some(gpui::WindowDecorations::Server);
        }
        if let Some(titlebar) = options.titlebar.as_mut() {
            titlebar.title = Some(SharedString::from(title.clone()));
        }
        let view = self.auth.clone();
        let theme_variant = self.theme_variant;
        let owner = self.startup_window.map(Into::into);
        let close_sender = self.intent_sender.clone();
        self.open_tracked_window(
            WindowOpenKey::Role(WindowRole::Authentication),
            options,
            move |window, cx| {
                WindowRole::Authentication.configure_native(window, owner, cx);
                if theme_variant == ThemeVariant::System {
                    let theme =
                        Theme::from_variant_for_appearance(theme_variant, window.appearance());
                    view.update(cx, |view, _| view.theme = theme);
                }
                window.set_window_title(&title);
                window.on_window_should_close(cx, move |_, _| {
                    let _ = close_sender
                        .send(AppIntent::Authentication(AuthenticationIntent::Cancelled));
                    // Keep the HWND alive until root dispatch closes dependent
                    // login windows and releases the nested modal targets.
                    false
                });
                view
            },
            |root, handle, cx| {
                root.authentication_window = handle;
                if handle.is_some() {
                    // Some platforms quit when the last window closes. Keep
                    // the splash alive until the asynchronous open completes.
                    root.hide_startup_splash_window(cx);
                }
            },
            cx,
        );
    }

    pub(super) fn open_startup_splash_window(&mut self, cx: &mut Context<Self>) {
        if let Some(window) = self.startup_window {
            if window
                .update(cx, |_, window, _| {
                    let _ = WindowRole::set_native_visible(window, true);
                    window.activate_window();
                })
                .is_ok()
            {
                self.startup_window_hidden = false;
                return;
            }
            self.startup_window = None;
        }

        if self.is_opening_window(WindowRole::Splash) {
            return;
        }
        let preferences = load_preferences();
        let bounds = if let Some(bounds) = self.startup_window_bounds.take() {
            WindowBounds::Windowed(bounds)
        } else if preferences.window_geometry_saved.unwrap_or(false) {
            let width = preferences.window_width.unwrap_or(1440) as f32;
            let height = preferences.window_height.unwrap_or(900) as f32;
            let x = preferences.window_x.unwrap_or(0) as f32 + ((width - 520.) / 2.).round();
            let y = preferences.window_y.unwrap_or(0) as f32 + ((height - 390.) / 2.).round();
            WindowBounds::Windowed(Bounds::new(point(px(x), px(y)), size(px(520.), px(390.))))
        } else {
            WindowBounds::Windowed(Bounds::centered(None, size(px(520.), px(390.)), cx))
        };
        let mut options = WindowOptions {
            window_bounds: Some(bounds),
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        WindowRole::Splash.configure_options(&mut options);
        options.is_resizable = false;
        options.is_minimizable = false;
        options.window_decorations = Some(WindowDecorations::Client);
        options.titlebar = Some(TitlebarOptions {
            title: Some(SharedString::from("Superior Teams — Inicialização")),
            appears_transparent: true,
            traffic_light_position: None,
        });
        let view = self.splash.clone();
        let theme_variant = self.theme_variant;
        self.open_tracked_window(
            WindowOpenKey::Role(WindowRole::Splash),
            options,
            move |window, cx| {
                WindowRole::Splash.configure_native(window, None, cx);
                if theme_variant == ThemeVariant::System {
                    let theme =
                        Theme::from_variant_for_appearance(theme_variant, window.appearance());
                    view.update(cx, |view, _| view.theme = theme);
                }
                window.set_window_title("Superior Teams — Inicialização");
                view
            },
            |root, handle, _| root.startup_window = handle,
            cx,
        );
        self.startup_window_hidden = false;
    }

    pub(super) fn close_startup_splash_window(&mut self, cx: &mut Context<Self>) {
        self.cancel_window_open(WindowRole::Splash);
        let Some(splash) = self.startup_window.take() else {
            return;
        };
        self.startup_window_hidden = false;
        self.startup_window_bounds = splash.update(cx, |_, window, _| window.bounds()).ok();

        // Queue splash removal until GPUI returns to the app. Then explicitly
        // activate the app and its main window: the splash is topmost and the
        // macOS app may otherwise remain inactive after its removal.
        let main_window = self.main_window;
        cx.defer(move |cx| {
            let _ = splash.update(cx, |_, window, _| {
                WindowRole::release_native_window(window);
                window.remove_window();
            });
            crate::startup_trace::event(
                "splash_dismissed",
                crate::startup_trace::generation(),
                "window-lifecycle",
                "",
            );

            if let Some(main_window) = main_window {
                cx.activate(true);
                let _ = main_window.update(cx, |_, window, _| window.activate_window());
            }
        });
    }

    pub(super) fn hide_startup_splash_window(&mut self, cx: &mut Context<Self>) {
        if self.startup_window_hidden {
            return;
        }
        let Some(window) = self.startup_window else {
            self.cancel_window_open(WindowRole::Splash);
            return;
        };
        let hidden = window
            .update(cx, |_, window, _| {
                match WindowRole::set_native_visible(window, false) {
                    Ok(hidden) => hidden,
                    Err(error) => {
                        eprintln!("Could not hide startup window natively: {error}");
                        false
                    }
                }
            })
            .unwrap_or(false);
        if !hidden {
            // Wayland does not expose a public GPUI hide operation in 0.3.0;
            // destroy/reopen remains the fallback for that backend.
            self.close_startup_splash_window(cx);
        } else {
            self.startup_window_hidden = true;
        }
    }

    pub(super) fn close_authentication_window(&mut self, cx: &mut Context<Self>) {
        self.close_login_browser_window(cx);
        self.cancel_window_open(WindowRole::Authentication);
        if let Some(window) = self.authentication_window.take() {
            self.authentication_window_bounds = window
                .update(cx, |_, window, _| {
                    let bounds = window.bounds();
                    WindowRole::release_native_window(window);
                    window.remove_window();
                    bounds
                })
                .ok();
        }

        // Native configuration is deferred until GPUI has created the
        // AppKit window. If teardown wins that race, release_native_window
        // cannot remove a monitor that has not been installed yet. Recheck
        // after deferred window setup has had time to run, and preserve any
        // other still-active application-modal window.
        let weak_root = cx.weak_entity();
        cx.spawn(async move |_, cx: &mut gpui::AsyncApp| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(150))
                .await;
            let _ = weak_root.update(cx, |root, _| {
                if root.application_modal_role().is_none() {
                    WindowRole::clear_native_modal_state();
                }
            });
        })
        .detach();
    }

    pub(super) fn open_main_window(&mut self, cx: &mut Context<Self>) {
        if let Some(window) = self.main_window {
            if window
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
            {
                self.main_window_presented = true;
                crate::startup_trace::event(
                    "main_window_ready",
                    crate::startup_trace::generation(),
                    "window-lifecycle",
                    "existing_window=true",
                );
                return;
            }
            self.main_window = None;
        }
        let backend = self.backend.rust();
        if self.is_opening_window(WindowRole::Main)
            || !self.splash_finished
            || backend.auth_state != AUTHENTICATED
            || !backend.startup_ready
        {
            return;
        }

        let preferences = load_preferences();
        let bounds = main_window_bounds(&preferences, cx);
        let mut policy = WindowChromePolicy::current();
        policy.window_title = "Superior Teams";
        let mut options = WindowOptions {
            window_bounds: Some(bounds),
            window_min_size: Some(size(px(960.), px(640.))),
            ..Default::default()
        };
        WindowRole::Main.configure_options(&mut options);
        policy.configure_window_options(&mut options);
        // AppTopBar implements its own drag threshold and double-click action.
        options.app_owns_titlebar_drag = cfg!(target_os = "macos");
        let main_root = cx.entity();
        let close_guard = main_root.downgrade();
        self.open_tracked_window(
            WindowOpenKey::Role(WindowRole::Main),
            options,
            move |window, cx| {
                window.on_window_should_close(cx, move |_, cx| {
                    close_guard
                        .update(cx, |root, _| root.application_modal_role().is_none())
                        .unwrap_or(true)
                });
                main_root
            },
            |root, handle, cx| {
                root.main_window = handle;
                root.main_window_presented = handle.is_some();
                if root.main_window_presented {
                    crate::startup_trace::event(
                        "main_window_ready",
                        crate::startup_trace::generation(),
                        "window-lifecycle",
                        "existing_window=false",
                    );
                    let had_startup_splash = root.startup_window.is_some();
                    root.close_startup_splash_window(cx);
                    if !had_startup_splash && let Some(main_window) = root.main_window {
                        cx.defer(move |cx| {
                            cx.activate(true);
                            let _ = main_window.update(cx, |_, window, _| window.activate_window());
                        });
                    }
                }
            },
            cx,
        );
    }

    pub(super) fn open_login_browser_window(&mut self, url: String, cx: &mut Context<Self>) {
        if let Some(window) = self.login_browser_window {
            if window
                .update(cx, |view, window, cx| {
                    view.set_auth_url(url.clone(), cx);
                    window.activate_window();
                })
                .is_ok()
            {
                return;
            }
            self.login_browser_window = None;
        }

        let theme = self.theme;
        let locale = self.locale;
        let intent_sender = self.intent_sender.clone();
        let view = cx.new(|_| {
            LoginBrowserWindow::new(theme, locale, url).with_intent_handler(move |intent| {
                let _ = intent_sender.send(AppIntent::Authentication(intent));
            })
        });
        let close_view = view.downgrade();
        let bounds = WindowBounds::Windowed(Bounds::centered(None, size(px(460.), px(590.)), cx));
        let mut policy = WindowChromePolicy::current();
        policy.window_title = "Entrar com a Microsoft";
        let mut options = WindowOptions {
            window_bounds: Some(bounds),
            window_min_size: Some(size(px(460.), px(590.))),
            ..Default::default()
        };
        policy.configure_window_options(&mut options);
        // The embedded sign-in page does not draw window controls itself.
        #[cfg(target_os = "linux")]
        {
            options.window_decorations = Some(gpui::WindowDecorations::Server);
        }
        WindowRole::LoginBrowser.configure_options(&mut options);
        options.is_resizable = false;
        let owner: Option<gpui::AnyWindowHandle> = self
            .authentication_window
            .map(Into::into)
            .or_else(|| self.main_window.map(Into::into));

        self.cancel_window_open(WindowRole::LoginBrowser);
        self.open_tracked_window(
            WindowOpenKey::Role(WindowRole::LoginBrowser),
            options,
            move |window, cx| {
                WindowRole::LoginBrowser.configure_native(window, owner, cx);
                window.on_window_should_close(cx, move |window, cx| {
                    WindowRole::release_native_window(window);
                    let _ = close_view.update(cx, |view, _| view.window_was_closed());
                    true
                });
                view
            },
            |root, handle, _| {
                root.login_browser_window = handle;
                if handle.is_none() {
                    Pin::new(&mut root.backend).cancel_sign_in();
                }
            },
            cx,
        );
    }

    pub(super) fn close_login_browser_window(&mut self, cx: &mut Context<Self>) {
        self.cancel_window_open(WindowRole::LoginBrowser);
        if let Some(window) = self.login_browser_window.take() {
            let _ = window.update(cx, |view, window, _| {
                view.close_for_app();
                WindowRole::release_native_window(window);
                window.remove_window();
            });
        }
    }
}
