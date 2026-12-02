#[cfg(target_os = "macos")]
fn main() {
    if let Err(error) = run() {
        eprintln!("screen picker integration failed: {error}");
        std::process::exit(1);
    }
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("this integration harness only runs on macOS");
    std::process::exit(2);
}

#[cfg(target_os = "macos")]
fn run() -> Result<(), Box<dyn std::error::Error>> {
    use std::time::{Duration, Instant};

    use superiorteams_media_core::frame::PixelFormat;
    use superiorteams_media_platform::{
        MacScreenCapture, MacScreenCaptureConfig, MacScreenCapturePicker, MacScreenCaptureTarget,
    };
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

    struct PickerApp {
        started: bool,
        picker_presented: bool,
        deadline: Option<Instant>,
        window: Option<Window>,
        picker: Option<MacScreenCapturePicker>,
        capture: Option<MacScreenCapture>,
        error: Option<String>,
    }

    impl ApplicationHandler for PickerApp {
        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            if self.started {
                return;
            }
            self.started = true;
            let window = match event_loop.create_window(
                Window::default_attributes()
                    .with_title("Click this window to open the macOS screen-sharing picker")
                    .with_inner_size(PhysicalSize::new(560, 120))
                    .with_visible(true),
            ) {
                Ok(window) => window,
                Err(error) => {
                    self.error = Some(format!("could not create picker host window: {error}"));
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
            eprintln!("Click the picker test window to open the macOS screen-sharing picker");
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
                        Some("picker selection was cancelled by closing the test window".into());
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
                    eprintln!(
                        "Select one display, app, or window in the macOS screen-sharing picker"
                    );
                    event_loop
                        .set_control_flow(ControlFlow::WaitUntil(Instant::now() + POLL_INTERVAL));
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
                self.error = Some("no picker source selected within 120 seconds".into());
                event_loop.exit();
                return;
            }
            match picker.try_start_capture(MacScreenCaptureConfig::default()) {
                Ok(Some(capture)) => {
                    self.capture = Some(capture);
                    event_loop.exit();
                }
                Ok(None) => {
                    event_loop
                        .set_control_flow(ControlFlow::WaitUntil(Instant::now() + POLL_INTERVAL));
                }
                Err(error) => {
                    self.error = Some(error.to_string());
                    event_loop.exit();
                }
            }
        }
    }

    let mut builder = EventLoop::builder();
    builder.with_activation_policy(ActivationPolicy::Regular);
    let event_loop = builder.build()?;
    event_loop.set_control_flow(ControlFlow::Wait);
    let mut app = PickerApp {
        started: false,
        picker_presented: false,
        deadline: None,
        window: None,
        picker: None,
        capture: None,
        error: None,
    };
    event_loop.run_app(&mut app)?;
    app.window.take();
    if let Some(error) = app.error.take() {
        return Err(error.into());
    }

    let mut capture = app
        .capture
        .take()
        .ok_or("picker closed before ScreenCaptureKit started a stream")?;
    let target = capture.target().clone();
    let deadline = Instant::now() + Duration::from_secs(8);
    let frame = loop {
        if let Some(frame) = capture.try_next_frame() {
            break frame;
        }
        if Instant::now() >= deadline {
            return Err("selected screen stream did not deliver a frame within 8 seconds".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let metrics = capture.metrics();
    capture.stop()?;

    let format = &frame.metadata().format;
    assert!(target.width_pixels() > 0 && target.height_pixels() > 0);
    assert_eq!(format.width as usize, target.width_pixels());
    assert_eq!(format.height as usize, target.height_pixels());
    assert_eq!(format.pixel_format, PixelFormat::Nv12);
    assert_eq!(frame.metadata().sequence, 1);
    assert!(metrics.frames_received > 0);
    assert_eq!(metrics.frames_missing_status, 0);
    assert_eq!(metrics.frames_unknown_status, 0);
    assert_eq!(metrics.frames_rejected, 0);
    assert!(matches!(
        target,
        MacScreenCaptureTarget::Display(_)
            | MacScreenCaptureTarget::Window(_)
            | MacScreenCaptureTarget::Application(_)
    ));

    println!(
        "SCREEN_PICKER_CAPTURE_OK target={target:?} size={}x{} pixel_format={:?} frames_received={}",
        format.width, format.height, format.pixel_format, metrics.frames_received
    );
    Ok(())
}
