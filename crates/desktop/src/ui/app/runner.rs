use gpui::{
    Bounds, Context, Render, SharedString, Window, WindowBounds, WindowOptions, div, prelude::*,
    px, rgb, size,
};

use crate::ui::i18n::{Locale, tr};

use std::time::Duration;

/// Owns process-level initialization for the GPUI application.
pub struct SuperiorTeamsApp;

impl SuperiorTeamsApp {
    pub fn run() {
        #[cfg(target_os = "linux")]
        let (linux_backend, unsupported_linux_environment) = linux_environment();

        #[cfg(target_os = "linux")]
        let runtime = if unsupported_linux_environment.is_none() {
            Some(start_runtime())
        } else {
            None
        };

        #[cfg(not(target_os = "linux"))]
        let runtime = Some(start_runtime());

        let rail_preview = std::env::var("SUPERIOR_RAIL_BADGE_PREVIEW").ok();
        #[cfg(target_os = "linux")]
        let application = gpui_platform::linux(match linux_backend {
            Some(LinuxDisplayBackend::Wayland) => gpui::WindowingModes::WAYLAND,
            Some(LinuxDisplayBackend::X11) => gpui::WindowingModes::X11,
            None => gpui::WindowingModes::HEADLESS,
        });
        #[cfg(not(target_os = "linux"))]
        let application = gpui_platform::application();
        let application = application
            .with_http_client(crate::infrastructure::platform::gpui_reaction_asset_http_client());
        application.run(move |cx| {
            #[cfg(target_os = "linux")]
            if let Some(issue) = unsupported_linux_environment {
                open_unsupported_linux_window(cx, issue);
                return;
            }

            if let Some(mode) = rail_preview.as_deref() {
                crate::ui::navigation::open_rail_badge_preview_window(
                    cx,
                    mode.eq_ignore_ascii_case("narrow"),
                );
            } else if std::env::args_os().any(|argument| argument == "--background") {
                // Background launches keep the existing tray-first behavior and
                // do not briefly show a window that the user asked to hide.
                super::open_app_window(cx);
            } else {
                open_startup_splash(cx);
            }
        });

        drop(runtime);
    }
}

fn open_startup_splash(cx: &mut gpui::App) {
    let locale = Locale::from_system();
    let status = tr(
        locale,
        "startup.status.preferencesLoading",
        "Carregando as preferências do aplicativo…",
    );
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(440.), px(280.)),
            cx,
        ))),
        window_min_size: Some(size(px(400.), px(240.))),
        focus: true,
        show: true,
        ..Default::default()
    };

    cx.activate(true);
    cx.spawn(async move |cx| {
        // Read the small local snapshot before presenting any application
        // surface, so the splash and first app frame use the same preference.
        let preferences = cx
            .background_executor()
            .spawn(async { super::root::load_startup_preferences() })
            .await;
        #[cfg(target_os = "macos")]
        let _ = cx.update(|cx| {
            cx.set_window_appearance(super::root::native_appearance_for_startup_preferences(
                &preferences,
            ));
        });
        let splash_preferences = preferences.clone();
        let splash_window = match cx
            .open_window(options, move |window, cx| {
                window.set_window_title("Superior Teams");
                let theme = super::root::theme_for_startup_preferences(
                    &splash_preferences,
                    window.appearance(),
                );
                cx.new(|_| StartupSplashView { status, theme })
            })
            .await
        {
            Ok(window) => Some(window),
            Err(error) => {
                eprintln!("[startup] could not open splash window: {error}");
                None
            }
        };

        let _ = cx.update(|cx| {
            super::root::open_app_window_with_preferences(cx, preferences);
        });

        if let Some(window) = splash_window {
            // Give the main window its normal asynchronous GPUI open turn before
            // removing the temporary bootstrap surface.
            cx.background_executor()
                .timer(Duration::from_millis(160))
                .await;
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
    })
    .detach();
}

struct StartupSplashView {
    status: SharedString,
    theme: crate::ui::theme::Theme,
}

impl Render for StartupSplashView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .bg(theme.color("runnerBackground"))
            .child(
                div()
                    .size(px(58.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(16.))
                    .bg(theme.color("brand"))
                    .text_size(px(28.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.color_rgb("startupOnBrand")))
                    .child("S"),
            )
            .child(
                div()
                    .text_size(px(20.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.color_rgb("appText")))
                    .child("Superior Teams"),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(rgb(theme.color_rgb("muted")))
                    .child(self.status.clone()),
            )
            .child(
                div()
                    .mt(px(8.))
                    .w(px(96.))
                    .h(px(3.))
                    .rounded(px(2.))
                    .bg(theme.color("surface2"))
                    .child(
                        div()
                            .w(px(34.))
                            .h_full()
                            .rounded(px(2.))
                            .bg(theme.color("brand")),
                    ),
            )
    }
}

fn start_runtime() -> tokio::runtime::Runtime {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("failed to start the application runtime");
    crate::app_backend::set_tokio_handle(runtime.handle().clone())
        .expect("Tokio runtime is initialized once per process");
    runtime
}

#[cfg(target_os = "linux")]
#[derive(Clone, Copy)]
enum LinuxEnvironmentIssue {
    DisplayUnavailable,
    PipeWireUnavailable,
}

#[cfg(target_os = "linux")]
#[derive(Clone, Copy)]
enum LinuxDisplayBackend {
    Wayland,
    X11,
}

#[cfg(target_os = "linux")]
fn linux_environment() -> (Option<LinuxDisplayBackend>, Option<LinuxEnvironmentIssue>) {
    let wayland_display_is_set =
        std::env::var_os("WAYLAND_DISPLAY").is_some_and(|display| !display.is_empty());
    let x11_display_is_set = std::env::var_os("DISPLAY").is_some_and(|display| !display.is_empty());

    // GPUI chooses Wayland before X11 when both modes are enabled. Validate the
    // connection first, then enable only that mode so a stale WAYLAND_DISPLAY
    // does not prevent a valid X11 session from starting.
    let backend = if wayland_display_is_set {
        match wayland_client::Connection::connect_to_env() {
            Ok(_) => Some(LinuxDisplayBackend::Wayland),
            Err(error) => {
                eprintln!("[startup] wayland_connection_failed={error}");
                None
            }
        }
    } else {
        None
    }
    .or_else(|| {
        if !x11_display_is_set {
            return None;
        }
        match x11rb::connect(None) {
            Ok(_) => Some(LinuxDisplayBackend::X11),
            Err(error) => {
                eprintln!("[startup] x11_connection_failed={error}");
                None
            }
        }
    });

    let Some(backend) = backend else {
        eprintln!("[startup] unsupported_linux_display=wayland_or_x11_unavailable");
        return (None, Some(LinuxEnvironmentIssue::DisplayUnavailable));
    };

    if let Err(error) = crate::infrastructure::local::media_devices::check_pipewire_audio_backend()
    {
        eprintln!("[startup] pipewire_connection_failed={error}");
        return (
            Some(backend),
            Some(LinuxEnvironmentIssue::PipeWireUnavailable),
        );
    }

    (Some(backend), None)
}

#[cfg(target_os = "linux")]
fn open_unsupported_linux_window(cx: &mut gpui::App, issue: LinuxEnvironmentIssue) {
    let locale = Locale::from_system();
    let title = tr(
        locale,
        "platform.unsupportedTitle",
        "Ambiente não suportado",
    );
    let message = tr(
        locale,
        match issue {
            LinuxEnvironmentIssue::DisplayUnavailable => "platform.unsupportedLinuxDisplay",
            LinuxEnvironmentIssue::PipeWireUnavailable => "platform.unsupportedLinuxAudio",
        },
        "No momento, no Linux, o app precisa de uma sessão gráfica GNOME/KDE via Wayland ou X11, e do backend PipeWire para áudio.",
    );
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(560.), px(300.)),
            cx,
        ))),
        window_min_size: Some(size(px(480.), px(260.))),
        ..Default::default()
    };

    cx.spawn(async move |cx| {
        if let Err(error) = cx
            .open_window(options, move |_, cx| {
                cx.new(|_| UnsupportedLinuxEnvironmentWindow { title, message })
            })
            .await
        {
            eprintln!("[startup] unsupported_environment_window_failed={error}");
        }
    })
    .detach();
}

#[cfg(target_os = "linux")]
struct UnsupportedLinuxEnvironmentWindow {
    title: SharedString,
    message: SharedString,
}

#[cfg(target_os = "linux")]
impl Render for UnsupportedLinuxEnvironmentWindow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let _profile =
            crate::dev_profiling::profile_scope("ui.app.runner.UnsupportedLinuxEnvironmentWindow");
        let theme = crate::ui::theme::Theme::dark();
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme.color("runnerBackground"))
            .child(
                div()
                    .w(px(440.))
                    .max_w_full()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .p(px(28.))
                    .rounded(px(12.))
                    .bg(theme.color("runnerPanel"))
                    .child(
                        div()
                            .text_size(px(20.))
                            .text_color(rgb(theme.color_rgb("runnerHeading")))
                            .child(self.title.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(14.))
                            .text_color(rgb(theme.color_rgb("runnerDescription")))
                            .child(self.message.clone()),
                    ),
            )
    }
}
