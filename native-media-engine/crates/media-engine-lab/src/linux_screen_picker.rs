use std::time::Duration;

use superiorteams_media_engine::MediaEngine;
use superiorteams_media_engine::host::LinuxScreenCaptureResult;
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Window, WindowId},
};

pub fn select_source_and_capture(duration: Duration) -> Result<LinuxScreenCaptureResult, String> {
    let event_loop = EventLoop::new()
        .map_err(|error| format!("could not create the Wayland Portal host window: {error}"))?;
    event_loop.set_control_flow(ControlFlow::Wait);
    let mut app = PortalPickerApp {
        duration,
        window: None,
        started: false,
        capture: None,
        error: None,
    };
    event_loop
        .run_app(&mut app)
        .map_err(|error| format!("Wayland Portal picker event loop failed: {error}"))?;
    if let Some(error) = app.error.take() {
        return Err(error);
    }
    app.capture
        .take()
        .ok_or_else(|| "Wayland Portal picker closed before capture started".into())
}

struct PortalPickerApp {
    duration: Duration,
    window: Option<Window>,
    started: bool,
    capture: Option<LinuxScreenCaptureResult>,
    error: Option<String>,
}

impl ApplicationHandler for PortalPickerApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        match event_loop.create_window(
            Window::default_attributes()
                .with_title("Linux Wayland ScreenCast Portal diagnostic")
                .with_inner_size(PhysicalSize::new(520, 120))
                .with_visible(true),
        ) {
            Ok(window) => {
                eprintln!("Opening the native KDE ScreenCast picker over this Wayland window");
                self.window = Some(window);
            }
            Err(error) => {
                self.error = Some(format!("could not create the Wayland host window: {error}"));
                event_loop.exit();
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::Resized(size) if size.width > 0 && size.height > 0 && !self.started => {
                self.started = true;
                let Some(window) = self.window.as_ref() else {
                    self.error = Some("Wayland host window disappeared before capture".into());
                    event_loop.exit();
                    return;
                };
                match MediaEngine::for_host()
                    .screen_sharing()
                    .capture_snapshot((self.duration, window))
                {
                    Ok(capture) => self.capture = Some(capture),
                    Err(error) => self.error = Some(error),
                }
                event_loop.exit();
            }
            WindowEvent::CloseRequested if !self.started => {
                self.error =
                    Some("Wayland Portal picker was cancelled by closing its host window".into());
                event_loop.exit();
            }
            _ => {}
        }
    }
}
