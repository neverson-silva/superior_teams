#[cfg(target_os = "macos")]
fn main() {
    if let Err(error) = run() {
        eprintln!("screen window lifecycle runner failed: {error}");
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

    use superiorteams_media_platform::{
        MacScreenCapture, MacScreenCaptureConfig, MacScreenCaptureError, discover_screen_windows,
        screen_capture_access_granted,
    };
    use winit::{
        application::ApplicationHandler,
        dpi::PhysicalSize,
        event::WindowEvent,
        event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
        platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS},
        window::{Window, WindowId},
    };

    const TITLE: &str = "SuperiorTeams Native Screen Lifecycle Source";
    const CAPTURE_WINDOW: Duration = Duration::from_secs(6);
    const CLOSE_WINDOW_DEADLINE: Duration = Duration::from_secs(5);
    const TITLE_UPDATE_INTERVAL: Duration = Duration::from_millis(100);
    const MAX_FINAL_WINDOW_FRAMES: u64 = 8;
    const MAX_WINDOW_FRAME_DRAIN: Duration = Duration::from_millis(500);

    struct App {
        window: Option<Window>,
        capture: Option<MacScreenCapture>,
        started_at: Option<Instant>,
        last_title_update: Instant,
        title_sequence: u64,
        last_frame_sequence: Option<u64>,
        last_frame_timestamp: Option<u64>,
        captured_frames: u64,
        target_window_id: Option<u32>,
        closed_at: Option<Instant>,
        frames_complete_at_close: Option<u64>,
        frames_after_close: u64,
        first_frame_after_close_delay_ms: Option<u128>,
        last_frame_after_close_delay_ms: Option<u128>,
        last_inventory_query: Instant,
        stale_target_rejected: bool,
        error: Option<String>,
    }

    impl ApplicationHandler for App {
        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            if self.window.is_some() {
                return;
            }
            match event_loop.create_window(
                Window::default_attributes()
                    .with_title(TITLE)
                    .with_inner_size(PhysicalSize::new(640, 360))
                    .with_visible(true),
            ) {
                Ok(window) => self.window = Some(window),
                Err(error) => {
                    self.error = Some(format!(
                        "could not create controlled source window: {error}"
                    ));
                    event_loop.exit();
                }
            }
            event_loop.set_control_flow(ControlFlow::WaitUntil(
                Instant::now() + Duration::from_millis(20),
            ));
        }

        fn window_event(
            &mut self,
            event_loop: &ActiveEventLoop,
            _window_id: WindowId,
            event: WindowEvent,
        ) {
            if let WindowEvent::CloseRequested = event {
                self.error = Some(
                    "controlled source window was closed before the lifecycle check completed"
                        .into(),
                );
                event_loop.exit();
            }
        }

        fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
            let now = Instant::now();
            if self.error.is_some() {
                event_loop.exit();
                return;
            }

            if self.capture.is_none() {
                if now.duration_since(self.last_inventory_query) >= Duration::from_millis(200) {
                    self.last_inventory_query = now;
                    match discover_screen_windows() {
                        Ok(windows) => {
                            if let Some(window) = windows
                                .iter()
                                .find(|window| window.title.as_deref() == Some(TITLE))
                            {
                                let window_id = window.window_id;
                                match MacScreenCapture::start_window(
                                    window_id,
                                    MacScreenCaptureConfig::default().with_cursor_visible(true),
                                ) {
                                    Ok(capture) => {
                                        self.target_window_id = Some(window_id);
                                        self.started_at = Some(now);
                                        self.capture = Some(capture);
                                        eprintln!(
                                            "SCREEN_WINDOW_CAPTURE_STARTED window_id={window_id}"
                                        );
                                    }
                                    Err(error) => {
                                        self.error = Some(format!(
                                            "could not capture controlled source window: {error}"
                                        ));
                                    }
                                }
                            }
                        }
                        Err(error) => self.error = Some(error.to_string()),
                    }
                }
            }

            if let Some(capture) = self.capture.as_mut() {
                loop {
                    let Some(frame) = capture.try_next_frame() else {
                        break;
                    };
                    let metadata = frame.metadata();
                    if self
                        .last_frame_sequence
                        .is_some_and(|last| metadata.sequence <= last)
                        || self
                            .last_frame_timestamp
                            .is_some_and(|last| metadata.timestamp_ns <= last)
                    {
                        self.error =
                            Some("controlled source delivered non-monotonic frame metadata".into());
                        break;
                    }
                    self.last_frame_sequence = Some(metadata.sequence);
                    self.last_frame_timestamp = Some(metadata.timestamp_ns);
                    self.captured_frames += 1;
                    if let Some(closed_at) = self.closed_at {
                        self.frames_after_close += 1;
                        let delay_ms = Instant::now().duration_since(closed_at).as_millis();
                        self.first_frame_after_close_delay_ms
                            .get_or_insert(delay_ms);
                        self.last_frame_after_close_delay_ms = Some(delay_ms);
                    }
                }
            }

            if self.closed_at.is_none() {
                if self
                    .started_at
                    .is_some_and(|started| now.duration_since(started) >= CAPTURE_WINDOW)
                {
                    self.frames_complete_at_close = self
                        .capture
                        .as_ref()
                        .map(|capture| capture.metrics().frames_complete);
                    self.window.take();
                    self.closed_at = Some(now);
                    eprintln!("SCREEN_WINDOW_SOURCE_CLOSED");
                } else if now.duration_since(self.last_title_update) >= TITLE_UPDATE_INTERVAL {
                    self.title_sequence = self.title_sequence.saturating_add(1);
                    if let Some(window) = self.window.as_ref() {
                        window.set_title(&format!("{TITLE} {}", self.title_sequence));
                    }
                    self.last_title_update = now;
                }
            } else {
                let window_id = self
                    .target_window_id
                    .expect("capture target ID is recorded");
                if now.duration_since(self.last_inventory_query) < Duration::from_millis(200) {
                    event_loop
                        .set_control_flow(ControlFlow::WaitUntil(now + Duration::from_millis(20)));
                    return;
                }
                self.last_inventory_query = now;
                match discover_screen_windows() {
                    Ok(windows) if !windows.iter().any(|window| window.window_id == window_id) => {
                        let stale_target_result = MacScreenCapture::start_window(
                            window_id,
                            MacScreenCaptureConfig::default(),
                        );
                        self.stale_target_rejected = matches!(
                            stale_target_result,
                            Err(MacScreenCaptureError::WindowIdNotFound(id))
                                | Err(MacScreenCaptureError::WindowNotCapturable(id))
                                if id == window_id
                        );
                        if !self.stale_target_rejected {
                            self.error = Some(
                                "closed window target did not fail with WindowIdNotFound".into(),
                            );
                        }
                    }
                    Ok(_)
                        if self.closed_at.is_some_and(|closed| {
                            now.duration_since(closed) > CLOSE_WINDOW_DEADLINE
                        }) =>
                    {
                        self.error = Some("closed source remained in ScreenCaptureKit inventory past the deadline".into());
                    }
                    Ok(_) => {}
                    Err(error) => self.error = Some(error.to_string()),
                }
                if self.stale_target_rejected
                    && self.closed_at.is_some_and(|closed| {
                        now.duration_since(closed) >= Duration::from_millis(1500)
                    })
                {
                    finish(event_loop, self);
                    return;
                }
            }

            if let Some(error) = self.error.as_ref() {
                eprintln!("screen window lifecycle error: {error}");
                event_loop.exit();
                return;
            }
            event_loop.set_control_flow(ControlFlow::WaitUntil(now + Duration::from_millis(20)));
        }
    }

    fn finish(event_loop: &ActiveEventLoop, app: &mut App) {
        let mut capture = app.capture.take().expect("screen capture has started");
        let elapsed = app
            .started_at
            .expect("capture start time is recorded")
            .elapsed();
        let before_stop = capture.metrics();
        let frames_per_second = before_stop.frames_complete as f64 / elapsed.as_secs_f64();
        if !before_stop.shows_cursor {
            app.error = Some("SCStream did not retain the requested visible cursor setting".into());
        } else if before_stop.frames_complete < 20 || frames_per_second < 3.0 {
            app.error = Some(format!(
                "animated test window did not sustain enough complete frames: count={}, fps={frames_per_second:.2}",
                before_stop.frames_complete
            ));
        }
        let complete_frames_after_close = before_stop.frames_complete.saturating_sub(
            app.frames_complete_at_close
                .unwrap_or(before_stop.frames_complete),
        );
        eprintln!(
            "SCREEN_WINDOW_CLOSE_DRAIN complete_after_close={} delivered_after_close={} first_delay_ms={:?} last_delay_ms={:?} stream_failures={} last_stream_error={:?}",
            complete_frames_after_close,
            app.frames_after_close,
            app.first_frame_after_close_delay_ms,
            app.last_frame_after_close_delay_ms,
            before_stop.stream_failures,
            before_stop.last_stream_error
        );
        let final_frame_drain_exceeded = app
            .last_frame_after_close_delay_ms
            .is_some_and(|delay_ms| delay_ms > MAX_WINDOW_FRAME_DRAIN.as_millis());
        if complete_frames_after_close > MAX_FINAL_WINDOW_FRAMES
            || app.frames_after_close > MAX_FINAL_WINDOW_FRAMES
            || final_frame_drain_exceeded
        {
            app.error = Some(format!(
                "closed window did not drain within the bounded callback window: metrics_delta={complete_frames_after_close}, delivered_after_close={}, last_delay_ms={:?}, limit_frames={MAX_FINAL_WINDOW_FRAMES}, limit_drain_ms={}",
                app.frames_after_close,
                app.last_frame_after_close_delay_ms,
                MAX_WINDOW_FRAME_DRAIN.as_millis()
            ));
        }
        if let Err(error) = capture.stop() {
            app.error
                .get_or_insert_with(|| format!("ScreenCaptureKit cleanup failed: {error}"));
        }
        app.window.take();
        if let Some(error) = app.error.as_ref() {
            eprintln!("screen window lifecycle error: {error}");
        } else {
            println!(
                "SCREEN_WINDOW_LIFECYCLE_OK frames_complete={} delivered_frames={} fps={frames_per_second:.2} cursor_visible={} stale_target_rejected={} complete_frames_after_close={} final_frames={} last_final_delay_ms={:?} stream_failures={} stop=clean",
                before_stop.frames_complete,
                app.captured_frames,
                before_stop.shows_cursor,
                app.stale_target_rejected,
                complete_frames_after_close,
                app.frames_after_close,
                app.last_frame_after_close_delay_ms,
                before_stop.stream_failures
            );
        }
        event_loop.exit();
    }

    if !screen_capture_access_granted() {
        return Err("Screen Recording authorization must already be granted".into());
    }
    let mut builder = EventLoop::builder();
    builder.with_activation_policy(ActivationPolicy::Accessory);
    let event_loop = builder.build()?;
    event_loop.set_control_flow(ControlFlow::Wait);
    let mut app = App {
        window: None,
        capture: None,
        started_at: None,
        last_title_update: Instant::now(),
        title_sequence: 0,
        last_frame_sequence: None,
        last_frame_timestamp: None,
        captured_frames: 0,
        target_window_id: None,
        closed_at: None,
        frames_complete_at_close: None,
        frames_after_close: 0,
        first_frame_after_close_delay_ms: None,
        last_frame_after_close_delay_ms: None,
        stale_target_rejected: false,
        last_inventory_query: Instant::now() - Duration::from_millis(250),
        error: None,
    };
    event_loop.run_app(&mut app)?;
    if let Some(error) = app.error {
        return Err(error.into());
    }
    Ok(())
}
