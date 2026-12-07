use std::{
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use superiorteams_media_engine::MediaEngine;
use superiorteams_media_engine::host::LinuxScreenCaptureResult;
use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::WindowId,
};

pub fn select_source_and_capture(
    duration: Duration,
    window_only: bool,
) -> Result<LinuxScreenCaptureResult, String> {
    let event_loop = EventLoop::new()
        .map_err(|error| format!("could not create the Wayland Portal host window: {error}"))?;
    event_loop.set_control_flow(ControlFlow::WaitUntil(
        Instant::now() + Duration::from_millis(50),
    ));
    let mut app = PortalPickerApp {
        duration,
        started: false,
        window_only,
        capture_receiver: None,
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
    started: bool,
    window_only: bool,
    capture_receiver: Option<mpsc::Receiver<Result<LinuxScreenCaptureResult, String>>>,
    capture: Option<LinuxScreenCaptureResult>,
    error: Option<String>,
}

impl ApplicationHandler for PortalPickerApp {
    fn resumed(&mut self, _event_loop: &ActiveEventLoop) {
        if self.started {
            return;
        }
        self.started = true;
        eprintln!("Opening the KDE ScreenCast picker without a diagnostic host window");
        let duration = self.duration;
        let window_only = self.window_only;
        let (sender, receiver) = mpsc::sync_channel(1);
        self.capture_receiver = Some(receiver);
        thread::spawn(move || {
            let engine = MediaEngine::for_host();
            let result = if window_only {
                superiorteams_media_engine::capture_portal_window_screencast(duration)
            } else {
                engine.screen_sharing().capture_snapshot(duration)
            };
            let _ = sender.send(result);
        });
    }

    fn window_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        _event: WindowEvent,
    ) {
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        event_loop.set_control_flow(ControlFlow::WaitUntil(
            Instant::now() + Duration::from_millis(50),
        ));
        let Some(receiver) = self.capture_receiver.as_ref() else {
            return;
        };
        match receiver.try_recv() {
            Ok(Ok(capture)) => {
                self.capture = Some(capture);
                event_loop.exit();
            }
            Ok(Err(error)) => {
                self.error = Some(error);
                event_loop.exit();
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.error = Some("Portal capture worker stopped unexpectedly".into());
                event_loop.exit();
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }
}
