use std::time::{Duration, Instant};

use superiorteams_media_engine::host::{MacScreenCapture, MacScreenCapturePicker};
use superiorteams_media_engine::{MacScreenCaptureConfig, ManagedScreenCapture, MediaEngine};
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::{ElementState, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS},
    window::{Window, WindowId},
};

const PICKER_TIMEOUT: Duration = Duration::from_secs(120);
const POLL_INTERVAL: Duration = Duration::from_millis(20);

pub fn select_content_and_start_capture(
    config: MacScreenCaptureConfig,
) -> Result<ManagedScreenCapture<MacScreenCapture>, String> {
    let mut builder = EventLoop::builder();
    builder.with_activation_policy(ActivationPolicy::Regular);
    let event_loop = builder
        .build()
        .map_err(|error| format!("could not create the screen picker event loop: {error}"))?;
    event_loop.set_control_flow(ControlFlow::Wait);

    let mut app = ScreenPickerApp {
        engine: MediaEngine::for_host(),
        config,
        started: false,
        picker_presented: false,
        deadline: None,
        window: None,
        picker: None,
        capture: None,
        error: None,
    };
    event_loop
        .run_app(&mut app)
        .map_err(|error| format!("screen picker event loop failed: {error}"))?;
    app.window.take();
    if let Some(error) = app.error.take() {
        return Err(error);
    }
    app.capture
        .take()
        .ok_or_else(|| "screen picker closed before a capture stream started".into())
}

struct ScreenPickerApp {
    engine: MediaEngine,
    config: MacScreenCaptureConfig,
    started: bool,
    picker_presented: bool,
    deadline: Option<Instant>,
    window: Option<Window>,
    picker: Option<MacScreenCapturePicker>,
    capture: Option<ManagedScreenCapture<MacScreenCapture>>,
    error: Option<String>,
}

impl ApplicationHandler for ScreenPickerApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.started {
            return;
        }
        self.started = true;

        let window = match event_loop.create_window(
            Window::default_attributes()
                .with_title("Choose a display, app, or window in the macOS sharing picker")
                .with_inner_size(PhysicalSize::new(560, 120))
                .with_visible(true),
        ) {
            Ok(window) => window,
            Err(error) => {
                self.error = Some(format!("could not create the picker host window: {error}"));
                event_loop.exit();
                return;
            }
        };
        window.focus_window();
        self.window = Some(window);

        let picker = match MacScreenCapturePicker::new() {
            Ok(picker) => picker,
            Err(error) => {
                self.error = Some(error.to_string());
                event_loop.exit();
                return;
            }
        };
        self.picker = Some(picker);
        eprintln!("Click the lab window to open the macOS screen-sharing picker");
        event_loop.set_control_flow(ControlFlow::Wait);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => {
                self.error =
                    Some("screen content selection was cancelled by closing the lab window".into());
                event_loop.exit();
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } if !self.picker_presented => {
                let Some(picker) = self.picker.as_mut() else {
                    self.error = Some("screen sharing picker was not initialized".into());
                    event_loop.exit();
                    return;
                };
                if let Err(error) = picker.present() {
                    self.error = Some(error.to_string());
                    event_loop.exit();
                    return;
                }
                self.picker_presented = true;
                self.deadline = Some(Instant::now() + PICKER_TIMEOUT);
                eprintln!("Select one display, app, or window in the macOS screen-sharing picker");
                event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + POLL_INTERVAL));
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        if !self.picker_presented {
            event_loop.set_control_flow(ControlFlow::Wait);
            return;
        }
        if self
            .deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            self.error = Some(format!(
                "no screen source was selected within {} seconds",
                PICKER_TIMEOUT.as_secs()
            ));
            event_loop.exit();
            return;
        }
        match self.engine.screen_sharing().poll_screen_capture(
            picker,
            "lab-screen-picker",
            self.config,
        ) {
            Ok(Some(capture)) => {
                self.capture = Some(capture);
                event_loop.exit();
            }
            Ok(None) => {
                event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + POLL_INTERVAL));
            }
            Err(error) => {
                self.error = Some(error.to_string());
                event_loop.exit();
            }
        }
    }
}
