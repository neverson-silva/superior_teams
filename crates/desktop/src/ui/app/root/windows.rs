use super::*;
#[cfg(target_os = "linux")]
use gpui::{WindowBackgroundAppearance, WindowDecorations};

#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) enum WindowOpenKey {
    Role(WindowRole),
    DetachedChat(String),
    Notification(String),
}

impl WindowOpenKey {
    #[cfg(target_os = "linux")]
    fn follows_titlebar_preference(&self) -> bool {
        matches!(self, Self::Role(WindowRole::Main) | Self::DetachedChat(_))
    }
}

#[cfg(target_os = "linux")]
pub(super) fn apply_linux_titlebar_preference(window: &mut Window, enabled: bool) {
    window.request_decorations(linux_titlebar_decorations(enabled));
    window.refresh();
}

#[cfg(target_os = "linux")]
fn linux_titlebar_decorations(enabled: bool) -> WindowDecorations {
    if enabled {
        WindowDecorations::Server
    } else {
        WindowDecorations::Client
    }
}

impl AppRoot {
    pub(super) fn is_opening_window(&self, role: WindowRole) -> bool {
        self.window_open_requests
            .contains_key(&WindowOpenKey::Role(role))
    }

    pub(super) fn cancel_window_open(&mut self, role: WindowRole) {
        self.window_open_requests.remove(&WindowOpenKey::Role(role));
    }

    pub(super) fn open_tracked_window_with_fallback<V: Render>(
        &mut self,
        key: WindowOpenKey,
        options: WindowOptions,
        fallback_options: Option<WindowOptions>,
        build: impl Fn(&mut Window, &mut gpui::App) -> Entity<V> + Clone + 'static,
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
                let primary_build = build.clone();
                let mut opened = match cx
                    .open_window(options, move |window, cx| primary_build(window, cx))
                    .await
                {
                    Ok(window) => Some(window),
                    Err(primary_error) => {
                        if let Some(fallback_options) = fallback_options {
                            match cx
                                .open_window(fallback_options, move |window, cx| build(window, cx))
                                .await
                            {
                                Ok(window) => Some(window),
                                Err(fallback_error) => {
                                    eprintln!(
                                        "Could not open GPUI window with primary or fallback options: {primary_error}; {fallback_error}"
                                    );
                                    None
                                }
                            }
                        } else {
                            eprintln!("Could not open GPUI window: {primary_error}");
                            None
                        }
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
        #[cfg(target_os = "linux")]
        let titlebar_preference = key
            .follows_titlebar_preference()
            .then_some(self.use_native_titlebar);
        #[cfg(target_os = "linux")]
        let options = {
            let mut options = options;
            if let Some(enabled) = titlebar_preference {
                options.window_decorations = Some(linux_titlebar_decorations(enabled));
                // Client-side titlebars need an alpha surface so the rounded
                // corners drawn by the app reveal the desktop compositor.
                options.window_background = WindowBackgroundAppearance::Transparent;
            }
            options
        };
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
                        #[cfg(target_os = "linux")]
                        if let (Some(handle), Some(initial)) = (opened, titlebar_preference)
                            && initial != root.use_native_titlebar
                        {
                            let enabled = root.use_native_titlebar;
                            cx.defer(move |cx| {
                                let _ = handle.update(cx, |_, window, _| {
                                    apply_linux_titlebar_preference(window, enabled);
                                });
                            });
                        }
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

    #[track_caller]
    pub(super) fn open_service_info(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        let caller = std::panic::Location::caller();
        crate::startup_trace::event(
            "ui.service_info_opened",
            crate::startup_trace::generation(),
            "gpui",
            &format!(
                "source={}:{}",
                caller.file().rsplit('/').next().unwrap_or("unknown"),
                caller.line()
            ),
        );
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
            .shadow(crate::ui::shared::floating_surface_shadow())
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(message),
            )
            .child(
                div().flex().justify_end().child(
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
                WindowBounds::Windowed(Bounds::centered(None, size(px(480.), px(560.)), cx))
            });
        let title = format!(
            "SuperiorTeams · {}",
            tr(self.locale, "startup.connectTitle", "Conectar conta")
        );
        let mut policy = WindowChromePolicy::current();
        policy.window_title = "SuperiorTeams · Conectar conta";
        let mut options = WindowOptions {
            window_bounds: Some(bounds),
            window_min_size: Some(size(px(360.), px(510.))),
            ..Default::default()
        };
        #[cfg(target_os = "linux")]
        {
            options.window_background = WindowBackgroundAppearance::Transparent;
        }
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
        let follows_system_theme = self.appearance_settings.theme
            == crate::domain::appearance_settings::ThemePreference::System;
        let close_sender = self.intent_sender.clone();
        self.open_tracked_window(
            WindowOpenKey::Role(WindowRole::Authentication),
            options,
            move |window, cx| {
                WindowRole::Authentication.configure_native(window, None, cx);
                #[cfg(target_os = "linux")]
                window.set_client_corner_radii(gpui::Corners::all(px(
                    crate::ui::theme::APP_WINDOW_CORNER_RADIUS_POINTS,
                )));
                if follows_system_theme {
                    let theme = Theme::from_variant_for_appearance(
                        ThemeVariant::System,
                        window.appearance(),
                    );
                    view.update(cx, |view, _| view.theme = theme);
                }
                window.set_window_title(&title);
                view.update(cx, |view, cx| view.focus(window, cx));
                window.on_window_should_close(cx, move |_, _| {
                    let _ = close_sender
                        .send(AppIntent::Authentication(AuthenticationIntent::Cancelled));
                    // Keep the HWND alive until root dispatch closes dependent
                    // login windows and releases the nested modal targets.
                    false
                });
                view
            },
            |root, handle, _| {
                root.authentication_window = handle;
            },
            cx,
        );
    }

    pub(super) fn close_authentication_window(&mut self, cx: &mut Context<Self>) {
        self.auth.update(cx, |view, _| view.shutdown_browser());
        if self.auth_completion_feedback.take().is_some() || self.authentication_window.is_some() {
            self.auth
                .update(cx, |view, cx| view.set_completed(false, cx));
        }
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

    pub(super) fn close_main_window(&mut self, cx: &mut Context<Self>) {
        self.cancel_window_open(WindowRole::Main);
        self.main_window_presented = false;
        if let Some(window) = self.main_window.take() {
            // `close_main_window` is called from `sync_backend`, while the
            // AppRoot entity is already being updated. The main window also
            // owns that entity, so updating its handle inline would try to
            // lease AppRoot a second time. Defer native teardown until the
            // current GPUI effect cycle has released the root entity.
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, _| {
                    WindowRole::release_native_window(window);
                    window.remove_window();
                });
            });
        }
    }

    pub(super) fn minimize_main_window(&mut self, cx: &mut Context<Self>) {
        if let Some(window) = self.main_window {
            tracing::info!(target: "superior_teams::window", event = "main_window_minimize_requested");
            let _ = window.update(cx, |_, window, _| window.minimize_window());
        }
    }

    pub(super) fn show_meeting_toast(
        &mut self,
        reminder: MeetingToastData,
        cx: &mut Context<Self>,
    ) {
        self.close_meeting_toast(cx);
        #[cfg(target_os = "linux")]
        if crate::ui::windowing::notification_policy::uses_gnome_banner_queue() {
            self.active_meeting_toast = Some(reminder.clone());
            self.show_linux_meeting_notice(reminder, cx);
            return;
        }
        self.active_meeting_toast = Some(reminder);

        let role = WindowRole::MeetingToast;
        let position = crate::ui::windowing::notification_policy::resolve_system_position(
            cx.compositor_name(),
        )
        .position;
        let position = position.custom_surface_fallback();
        let display = cx
            .displays()
            .into_iter()
            .find(|display| Some(display.id()) == self.main_window_display_id)
            .or_else(|| cx.primary_display());
        let display_id = display.as_ref().map(|display| display.id());
        let visible = display
            .as_ref()
            .map(|display| display.visible_bounds())
            .unwrap_or_else(|| Bounds::new(point(px(0.), px(0.)), size(px(1280.), px(720.))));
        let dimensions = size(
            px(meeting_notification_toast::MEETING_TOAST_WIDTH),
            px(meeting_notification_toast::MEETING_TOAST_HEIGHT),
        );
        // Meeting reminders still have their own actionable surface. Keep a
        // conservative corner for this surface when the desktop policy is
        // system-managed; ordinary message notifications use the native OS
        // backend in that case.
        let bounds = position
            .window_bounds(visible, dimensions, px(16.))
            .or_else(|| {
                crate::ui::windowing::notification_policy::NotificationPosition::BottomRight
                    .window_bounds(visible, dimensions, px(16.))
            })
            .expect("BottomRight is a fixed notification position");
        let mut popup_options = WindowOptions {
            display_id,
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            focus: false,
            show: true,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            window_background: gpui::WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        role.configure_options(&mut popup_options);
        #[cfg(target_os = "linux")]
        {
            popup_options.window_decorations = Some(WindowDecorations::Client);
        }

        #[cfg(target_os = "linux")]
        let (options, fallback_options) = {
            use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};

            if crate::ui::windowing::notification_policy::compositor_uses_wayland(
                cx.compositor_name(),
            ) {
                let mut anchor = Anchor::empty();
                let (top, right, bottom, left) = position
                    .layer_shell_edges()
                    .unwrap_or((false, false, false, false));
                if top {
                    anchor |= Anchor::TOP;
                }
                if right {
                    anchor |= Anchor::RIGHT;
                }
                if bottom {
                    anchor |= Anchor::BOTTOM;
                }
                if left {
                    anchor |= Anchor::LEFT;
                }
                let zero = px(0.);
                let edge = px(16.);
                let margins = (
                    if top { edge } else { zero },
                    if right && !position.is_horizontally_centered() {
                        edge
                    } else {
                        zero
                    },
                    if bottom { edge } else { zero },
                    if left && !position.is_horizontally_centered() {
                        edge
                    } else {
                        zero
                    },
                );
                let mut layer_options = WindowOptions {
                    display_id,
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: None,
                    focus: false,
                    show: true,
                    is_movable: false,
                    is_resizable: false,
                    is_minimizable: false,
                    window_decorations: Some(WindowDecorations::Client),
                    window_background: gpui::WindowBackgroundAppearance::Transparent,
                    ..Default::default()
                };
                role.configure_options(&mut layer_options);
                layer_options.kind = gpui::WindowKind::LayerShell(LayerShellOptions {
                    namespace: "superior-teams-meeting-toast".to_owned(),
                    layer: Layer::Overlay,
                    anchor,
                    margin: Some(margins),
                    keyboard_interactivity: KeyboardInteractivity::None,
                    ..Default::default()
                });
                (layer_options, Some(popup_options))
            } else {
                (popup_options, None)
            }
        };
        #[cfg(not(target_os = "linux"))]
        let (options, fallback_options) = (popup_options, None);

        let Some(reminder) = self.active_meeting_toast.clone() else {
            return;
        };
        let title = reminder.title.clone();
        let is_test = reminder.is_test;
        let test_id = reminder.notification_id.clone();
        let theme = self.theme;
        let locale = self.locale;
        let intents = self.intent_sender.clone();
        let build = move |window: &mut Window, cx: &mut gpui::App| {
            role.configure_native(window, None, cx);
            window.set_window_title(&title);
            let reminder = reminder.clone();
            let intents = intents.clone();
            cx.new(move |_| MeetingToastView::new(reminder, locale, theme, position, intents))
        };
        self.open_tracked_window_with_fallback(
            WindowOpenKey::Role(role),
            options,
            fallback_options,
            build,
            move |root, handle, cx| {
                root.meeting_toast_window = handle;
                if is_test {
                    root.meeting_notification_test_opened(test_id, handle.is_some(), cx);
                }
            },
            cx,
        );
    }

    pub(super) fn close_meeting_toast(&mut self, cx: &mut Context<Self>) {
        self.notification_tests.meeting_timeout = None;
        #[cfg(target_os = "linux")]
        if crate::ui::windowing::notification_policy::uses_gnome_banner_queue()
            && let Some(notice) = self.active_meeting_toast.take()
        {
            self.close_linux_notification(&notice.notification_id, cx);
        }
        self.cancel_window_open(WindowRole::MeetingToast);
        self.active_meeting_toast = None;
        if let Some(window) = self.meeting_toast_window.take() {
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, _| {
                    WindowRole::release_native_window(window);
                    window.remove_window();
                });
            });
        }
    }

    pub(super) fn open_meeting_feedback_window(&mut self, cx: &mut Context<Self>) {
        if let Some(window) = self.meeting_feedback_window {
            if window
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
            {
                return;
            }
            self.meeting_feedback_window = None;
        }
        if self.is_opening_window(WindowRole::MeetingFeedback) {
            return;
        }

        self.open_main_window(cx);
        let display = cx
            .displays()
            .into_iter()
            .find(|display| Some(display.id()) == self.main_window_display_id)
            .or_else(|| cx.primary_display());
        let display_id = display.as_ref().map(|display| display.id());
        let visible = display
            .as_ref()
            .map(|display| display.visible_bounds())
            .unwrap_or_else(|| Bounds::new(point(px(0.), px(0.)), size(px(1120.), px(700.))));
        // The initial unselected state includes the issue details so the
        // feedback choices are visible immediately; only a positive rating
        // switches to the compact dimensions.
        let dimensions = meeting_feedback::feedback_problem_window_dimensions(visible.size);
        let problem_dimensions = dimensions;
        let compact_dimensions = meeting_feedback::feedback_window_dimensions(visible.size);
        let minimum_dimensions = meeting_feedback::feedback_window_min_dimensions(visible.size);
        let bounds = Bounds::new(
            point(
                visible.origin.x + (visible.size.width - dimensions.width) / 2.,
                visible.origin.y + (visible.size.height - dimensions.height) / 2.,
            ),
            dimensions,
        );
        let mut options = WindowOptions {
            display_id,
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(minimum_dimensions),
            focus: true,
            show: true,
            is_movable: true,
            is_resizable: false,
            is_minimizable: true,
            window_background: gpui::WindowBackgroundAppearance::Opaque,
            ..Default::default()
        };
        let role = WindowRole::MeetingFeedback;
        role.configure_options(&mut options);
        let mut chrome = WindowChromePolicy::current();
        chrome.window_title = "Superior Teams";
        chrome.configure_window_options(&mut options);
        // Feedback is a compact, non-resizable dialog, while retaining the
        // native close and minimize controls supplied by the platform.
        options.is_resizable = false;
        options.is_movable = true;
        options.is_minimizable = true;
        #[cfg(target_os = "linux")]
        {
            // This view does not draw a client-side titlebar. Let the desktop
            // environment supply its standard close controls and dragging.
            options.window_decorations = Some(WindowDecorations::Server);
        }

        let theme = self.theme;
        let locale = self.locale;
        let intents = self.intent_sender.clone();
        let owner = self.main_window.map(Into::into);
        self.open_tracked_window(
            WindowOpenKey::Role(role),
            options,
            move |window, cx| {
                role.configure_native(window, owner, cx);
                window.set_window_title("Superior Teams");
                let close_sender = intents.clone();
                window.on_window_should_close(cx, move |_, _| {
                    let _ = close_sender
                        .send(AppIntent::MeetingFeedback(MeetingFeedbackAction::Dismiss));
                    false
                });
                cx.new(|view_cx| {
                    MeetingFeedbackView::new(
                        theme,
                        locale,
                        intents,
                        compact_dimensions,
                        problem_dimensions,
                        view_cx,
                    )
                })
            },
            |root, handle, _| root.meeting_feedback_window = handle,
            cx,
        );
    }

    pub(super) fn close_meeting_feedback_window(&mut self, cx: &mut Context<Self>) {
        self.cancel_window_open(WindowRole::MeetingFeedback);
        if let Some(window) = self.meeting_feedback_window.take() {
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, _| {
                    WindowRole::release_native_window(window);
                    window.remove_window();
                });
            });
        }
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
        // An explicit navigation action (including the tray) should reveal an
        // instance that was launched with --background. Backend hydration
        // alone must not open that window.
        self.start_hidden = false;
        if let Some(window) = self.main_window {
            // `WindowHandle<AppRoot>::update` leases AppRoot even when the
            // closure only activates its native window. This method is also
            // called from AppRoot updates (for example after a call ends), so
            // schedule activation after the current lease is released.
            self.main_window_presented = true;
            let root = cx.weak_entity();
            cx.defer(move |cx| {
                if window
                    .update(cx, |_, window, _| window.activate_window())
                    .is_err()
                {
                    let _ = root.update(cx, |root, cx| {
                        if root.main_window == Some(window) {
                            root.main_window = None;
                            root.main_window_presented = false;
                            root.open_main_window(cx);
                        }
                    });
                }
            });
            crate::startup_trace::event(
                "main_window_ready",
                crate::startup_trace::generation(),
                "window-lifecycle",
                "existing_window=true",
            );
            return;
        }
        let auth_state = self.backend.rust().auth_state;
        if matches!(auth_state, AUTH_ANONYMOUS | AUTH_ERROR) {
            self.open_authentication_window(cx);
            return;
        }
        let backend = self.backend.rust();
        if self.is_opening_window(WindowRole::Main)
            || !matches!(backend.auth_state, AUTH_CHECKING | AUTHENTICATED)
        {
            return;
        }
        if backend.auth_state == AUTH_CHECKING {
            crate::startup_trace::event(
                "startup_shell_requested",
                backend.startup_generation.load(Ordering::Acquire),
                "window-lifecycle",
                "session=checking content=skeleton",
            );
        }

        let bounds = self
            .initial_main_window_bounds
            .take()
            .unwrap_or_else(|| main_window_bounds(&load_preferences(), cx));
        let mut policy = WindowChromePolicy::current();
        policy.window_title = "Superior Teams";
        let mut options = WindowOptions {
            window_bounds: Some(bounds),
            window_min_size: Some(size(px(960.), px(640.))),
            ..Default::default()
        };
        WindowRole::Main.configure_options(&mut options);
        policy.configure_main_window_options(&mut options);
        #[cfg(target_os = "linux")]
        {
            // The client frame has transparent space around the app surface;
            // the compositor can draw the external shadow through that space.
            options.window_background = WindowBackgroundAppearance::Transparent;
        }
        // AppTopBar owns the drag region and double-click action where the
        // platform always uses the custom titlebar. Linux keeps GPUI's CSD path.
        options.app_owns_titlebar_drag = policy.app_owns_titlebar_drag();
        let main_root = cx.entity();
        let close_guard = main_root.downgrade();
        self.open_tracked_window(
            WindowOpenKey::Role(WindowRole::Main),
            options,
            move |window, cx| {
                window.on_window_should_close(cx, move |window, cx| {
                    let can_minimize = close_guard
                        .update(cx, |root, _| root.application_modal_role().is_none())
                        .unwrap_or(false);
                    if can_minimize {
                        tracing::info!(target: "superior_teams::window", event = "main_window_minimize_on_close");
                        window.minimize_window();
                    }
                    // Keep the native window and GPUI root alive so the tray
                    // can restore the same session and view state.
                    false
                });
                #[cfg(target_os = "linux")]
                {
                    use crate::ui::windowing::background_blur::BackgroundBlur;

                    main_root.update(cx, |root, _| root.native_chrome_blur = false);
                    if let Some(probe) = BackgroundBlur::for_window(window) {
                        let root = main_root.downgrade();
                        window
                            .spawn(cx, async move |cx| {
                                if cx.background_spawn(async move { probe.prepare() }).await {
                                    let _ = cx.update(|window, cx| {
                                        window.set_background_appearance(
                                            WindowBackgroundAppearance::Blurred,
                                        );
                                        let _ = root.update(cx, |root, cx| {
                                            root.native_chrome_blur = true;
                                            cx.notify();
                                        });
                                    });
                                }
                            })
                            .detach();
                    }
                }
                main_root
            },
            |root, handle, cx| {
                root.main_window = handle;
                root.main_window_presented = handle.is_some();
                if root.main_window_presented {
                    root.close_authentication_window(cx);
                    crate::startup_trace::event(
                        "main_window_ready",
                        crate::startup_trace::generation(),
                        "window-lifecycle",
                        "existing_window=false",
                    );
                    if let Some(main_window) = root.main_window {
                        let title = root.last_window_title.clone();
                        cx.defer(move |cx| {
                            cx.activate(true);
                            let _ = main_window.update(cx, |_, window, _| {
                                window.set_window_title(&title);
                                window.activate_window();
                            });
                        });
                    }
                }
            },
            cx,
        );
    }
}
