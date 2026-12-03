use std::time::{Duration, Instant};

use objc2_app_kit::{NSApplication, NSView, NSWindowOcclusionState};
use objc2_foundation::MainThreadMarker;
use superiorteams_media_engine::host::{
    MacCameraCapture, MacCameraCaptureMetrics, MacMetalFrameImporter, MacMetalLayerPresenter,
    MacMetalPresentationSubmission, MacMetalVideoProcessError, MacMetalVideoProcessor,
    MacMetalYuvConversion, MacMetalYuvConversionResolution,
};
use superiorteams_media_engine::{
    CameraAccess, MacCameraCaptureRequest, ManagedCameraCapture, MediaEngine, MicrophoneAccess,
};
use winit::{
    application::ApplicationHandler,
    dpi::{PhysicalPosition, PhysicalSize},
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::{Fullscreen, Window, WindowId},
};

const MAX_PENDING_PRESENTATIONS: usize = 3;
const EVENT_POLL_INTERVAL: Duration = Duration::from_millis(8);

pub fn run_camera_preview(
    device_index: usize,
    device_id: Option<&str>,
    seconds: u64,
    window_validation: bool,
) -> Result<(), String> {
    let permission = MediaEngine::for_host()
        .permissions()
        .request_permission(CameraAccess)
        .map_err(|error| format!("could not request camera access: {error}"))?;
    let authorized = permission
        .recv_timeout(Duration::from_secs(120))
        .map_err(|error| format!("waiting for macOS camera authorization failed: {error}"))?;
    if !authorized {
        return Err("macOS camera access was denied; allow access in System Settings".into());
    }

    let event_loop =
        EventLoop::new().map_err(|error| format!("could not create window event loop: {error}"))?;
    event_loop.set_control_flow(ControlFlow::Wait);

    let mut app = CameraPreviewApp::new(device_index, device_id, seconds, window_validation);
    let event_loop_result = event_loop
        .run_app(&mut app)
        .map_err(|error| format!("camera preview event loop failed: {error}"));
    let shutdown_result = app.shutdown();

    if let Some(error) = app.error.take() {
        return Err(error);
    }
    event_loop_result?;
    shutdown_result?;

    let metrics = app
        .capture_metrics
        .ok_or_else(|| "camera preview exited before capture was initialized".to_owned())?;
    println!(
        "AVFoundation camera frames received: {}",
        metrics.frames_received
    );
    println!(
        "Frames rejected by AVFoundation: {}",
        metrics.frames_rejected
    );
    println!(
        "Camera queue replaced oldest: {}",
        metrics.queue.dropped_oldest
    );
    println!(
        "Metal presentations submitted: {}",
        app.presentations_submitted
    );
    println!(
        "Metal presentations completed: {}",
        app.presentations_completed
    );
    println!(
        "Frames skipped at the Metal in-flight limit: {}",
        app.backpressured
    );
    println!(
        "YUV conversion metadata fallback decisions: matrix={}, range={}",
        app.matrix_fallback_frames, app.range_fallback_frames
    );
    if let Some(resolution) = app.last_color_conversion {
        println!(
            "Last YUV conversion: {:?}/{:?}; inferred matrix={}, inferred range={}",
            resolution.conversion.matrix,
            resolution.conversion.range,
            resolution.used_matrix_fallback,
            resolution.used_range_fallback
        );
    }
    if let Some((width, height)) = app.last_frame_size {
        println!("Last camera frame: {width}x{height}");
    }
    println!("Preview window resize events: {}", app.resize_events);
    println!(
        "Preview backing-scale changes: {}",
        app.backing_scale_changes
    );
    println!("Preview display changes: {}", app.display_changes);
    println!(
        "Preview occlusion transitions: {}; frames captured while occluded: {}",
        app.occlusion_transitions, app.frames_captured_while_occluded
    );
    if let Some((width, height, scale)) = app.last_drawable_geometry {
        println!(
            "Last CAMetalLayer drawable geometry: {width}x{height} physical pixels at {scale:.2}x backing scale"
        );
    }
    Ok(())
}

pub fn initialize_appkit_host() -> Result<(), String> {
    use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};

    struct AppKitInitialization;

    impl ApplicationHandler for AppKitInitialization {
        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            event_loop.exit();
        }

        fn window_event(
            &mut self,
            _event_loop: &ActiveEventLoop,
            _window_id: WindowId,
            _event: WindowEvent,
        ) {
        }
    }

    let mut builder = EventLoop::builder();
    builder.with_activation_policy(ActivationPolicy::Accessory);
    let event_loop = builder
        .build()
        .map_err(|error| format!("could not initialize the macOS AppKit host: {error}"))?;
    event_loop
        .run_app(&mut AppKitInitialization)
        .map_err(|error| format!("could not launch the macOS AppKit host: {error}"))?;
    Ok(())
}

enum MicrophonePermissionEvent {
    Resolved(Result<bool, String>),
}

struct MicrophonePermissionApp {
    requested: bool,
    result: Option<Result<bool, String>>,
    proxy: EventLoopProxy<MicrophonePermissionEvent>,
    window: Option<Window>,
}

impl ApplicationHandler<MicrophonePermissionEvent> for MicrophonePermissionApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.requested {
            return;
        }
        self.requested = true;

        let window = match event_loop.create_window(
            Window::default_attributes()
                .with_title("SuperiorTeams Native Media Engine — Microphone Access")
                .with_inner_size(PhysicalSize::new(480, 160))
                .with_visible(true),
        ) {
            Ok(window) => window,
            Err(error) => {
                self.result = Some(Err(format!(
                    "could not create microphone permission window: {error}"
                )));
                event_loop.exit();
                return;
            }
        };
        window.focus_window();
        self.window = Some(window);

        eprintln!("Microphone permission window focused; requesting native access");
        let receiver = match MediaEngine::for_host()
            .permissions()
            .request_permission(MicrophoneAccess)
        {
            Ok(receiver) => receiver,
            Err(error) => {
                self.result = Some(Err(error.to_string()));
                event_loop.exit();
                return;
            }
        };
        eprintln!("Native microphone permission request returned");
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let result = receiver
                .recv_timeout(Duration::from_secs(120))
                .map_err(|error| {
                    format!("waiting for macOS microphone authorization failed: {error}")
                });
            let _ = proxy.send_event(MicrophonePermissionEvent::Resolved(result));
        });
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: MicrophonePermissionEvent) {
        let MicrophonePermissionEvent::Resolved(result) = event;
        self.result = Some(result);
        event_loop.exit();
    }

    fn window_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        _event: WindowEvent,
    ) {
    }
}

/// Request microphone access while keeping the native AppKit event loop alive
/// so macOS can present and deliver its privacy decision dialog.
pub fn request_microphone_access_with_appkit() -> Result<bool, String> {
    use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};

    let mut builder = EventLoop::<MicrophonePermissionEvent>::with_user_event();
    builder.with_activation_policy(ActivationPolicy::Regular);
    let event_loop = builder
        .build()
        .map_err(|error| format!("could not initialize microphone permission UI: {error}"))?;
    event_loop.set_control_flow(ControlFlow::Wait);
    let proxy = event_loop.create_proxy();

    let mut app = MicrophonePermissionApp {
        requested: false,
        result: None,
        proxy,
        window: None,
    };
    event_loop
        .run_app(&mut app)
        .map_err(|error| format!("microphone permission event loop failed: {error}"))?;
    app.result
        .ok_or_else(|| "microphone permission event loop exited without a result".to_owned())?
}

struct CameraPreviewApp {
    engine: MediaEngine,
    device_index: usize,
    device_id: Option<String>,
    deadline: Option<Instant>,
    window: Option<Window>,
    presenter: Option<MacMetalLayerPresenter>,
    importer: Option<MacMetalFrameImporter>,
    processor: Option<MacMetalVideoProcessor>,
    capture: Option<ManagedCameraCapture<MacCameraCapture>>,
    capture_metrics: Option<MacCameraCaptureMetrics>,
    pending: Vec<MacMetalPresentationSubmission>,
    presentations_submitted: u64,
    presentations_completed: u64,
    backpressured: u64,
    matrix_fallback_frames: u64,
    range_fallback_frames: u64,
    last_color_conversion: Option<MacMetalYuvConversionResolution>,
    last_frame_size: Option<(u32, u32)>,
    resize_events: u64,
    backing_scale_changes: u64,
    display_changes: u64,
    current_monitor_origin: Option<PhysicalPosition<i32>>,
    window_validation_target_origin: Option<PhysicalPosition<i32>>,
    occlusion_transitions: u64,
    frames_captured_while_occluded: u64,
    frames_at_occlusion_start: Option<u64>,
    last_drawable_geometry: Option<(u32, u32, f64)>,
    window_validation: bool,
    window_validation_started_at: Option<Instant>,
    window_validation_stage: u8,
    appkit_app_active: bool,
    appkit_window_visible: bool,
    appkit_window_key: bool,
    occluded: bool,
    error: Option<String>,
}

impl CameraPreviewApp {
    fn new(
        device_index: usize,
        device_id: Option<&str>,
        seconds: u64,
        window_validation: bool,
    ) -> Self {
        Self {
            engine: MediaEngine::for_host(),
            device_index,
            device_id: device_id.map(str::to_owned),
            deadline: (seconds > 0).then(|| Instant::now() + Duration::from_secs(seconds)),
            window: None,
            presenter: None,
            importer: None,
            processor: None,
            capture: None,
            capture_metrics: None,
            pending: Vec::with_capacity(MAX_PENDING_PRESENTATIONS),
            presentations_submitted: 0,
            presentations_completed: 0,
            backpressured: 0,
            matrix_fallback_frames: 0,
            range_fallback_frames: 0,
            last_color_conversion: None,
            last_frame_size: None,
            resize_events: 0,
            backing_scale_changes: 0,
            display_changes: 0,
            current_monitor_origin: None,
            window_validation_target_origin: None,
            occlusion_transitions: 0,
            frames_captured_while_occluded: 0,
            frames_at_occlusion_start: None,
            last_drawable_geometry: None,
            window_validation,
            window_validation_started_at: None,
            window_validation_stage: 0,
            appkit_app_active: false,
            appkit_window_visible: false,
            appkit_window_key: false,
            occluded: false,
            error: None,
        }
    }

    fn initialize(&mut self, event_loop: &ActiveEventLoop) -> Result<(), String> {
        let window = event_loop
            .create_window(
                Window::default_attributes()
                    .with_title("SuperiorTeams Native Media Engine — Camera Preview")
                    .with_inner_size(PhysicalSize::new(1280, 720))
                    .with_visible(false),
            )
            .map_err(|error| format!("could not create preview window: {error}"))?;
        let handle = window
            .window_handle()
            .map_err(|error| format!("could not get AppKit view handle: {error}"))?;
        let ns_view = match handle.as_raw() {
            RawWindowHandle::AppKit(handle) => handle.ns_view.as_ptr(),
            other => {
                return Err(format!(
                    "winit returned a non-AppKit window handle: {other:?}"
                ));
            }
        };

        let processor = self
            .engine
            .video()
            .open_processor()
            .map_err(|error| format!("could not initialize Metal presentation: {error}"))?;
        let importer =
            self.engine.video().open_frame_importer().map_err(|error| {
                format!("could not initialize Core Video to Metal import: {error}")
            })?;
        let size = window.inner_size();
        self.last_drawable_geometry = Some((size.width, size.height, window.scale_factor()));
        // SAFETY: winit supplies a live AppKit NSView on this event-loop main
        // thread. The window is retained by this app until after the presenter
        // is dropped in `shutdown`.
        let presenter = unsafe {
            MacMetalLayerPresenter::attach_to_ns_view(
                ns_view,
                processor.device(),
                size.width,
                size.height,
                window.scale_factor(),
            )
        }
        .map_err(|error| format!("could not attach CAMetalLayer: {error}"))?;
        let request = match self.device_id.as_deref() {
            Some(unique_id) => MacCameraCaptureRequest::by_unique_id(unique_id, 4),
            None => MacCameraCaptureRequest::by_index(self.device_index, 4),
        };
        let capture = self
            .engine
            .camera()
            .start_capture("lab-camera-preview", request)
            .map_err(|error| format!("could not start AVFoundation camera capture: {error}"))?;

        window.set_visible(true);
        if self.window_validation {
            let mtm = MainThreadMarker::new()
                .ok_or_else(|| "window validation must run on the AppKit main thread".to_owned())?;
            #[allow(deprecated)]
            NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
            window.focus_window();
            eprintln!("window-validation: requested preview focus");
        }
        self.current_monitor_origin = window.current_monitor().map(|monitor| monitor.position());
        self.window = Some(window);
        self.presenter = Some(presenter);
        self.importer = Some(importer);
        self.processor = Some(processor);
        self.capture = Some(capture);
        self.window_validation_started_at = Some(Instant::now());
        Ok(())
    }

    fn advance_window_validation(&mut self) {
        if !self.window_validation {
            return;
        }
        let Some(started_at) = self.window_validation_started_at else {
            return;
        };
        let Some(window) = self.window.as_ref() else {
            return;
        };
        let elapsed = started_at.elapsed();

        match (self.window_validation_stage, elapsed.as_secs()) {
            (0, 2..) => {
                let _ = window.request_inner_size(PhysicalSize::new(960, 540));
                self.window_validation_stage = 1;
                eprintln!("window-validation: requested 960x540 physical-pixel resize");
            }
            (1, 5..) => {
                window.set_fullscreen(Some(Fullscreen::Borderless(None)));
                self.window_validation_stage = 2;
                eprintln!("window-validation: entered borderless fullscreen");
            }
            (2, 10..) => {
                window.set_fullscreen(None);
                let _ = window.request_inner_size(PhysicalSize::new(1100, 650));
                self.window_validation_stage = 3;
                eprintln!("window-validation: restored windowed mode at 1100x650");
            }
            (3, 15..) => {
                window.set_visible(false);
                self.window_validation_stage = 4;
                eprintln!("window-validation: hid preview to trigger AppKit occlusion");
            }
            (4, 20..) => {
                window.set_visible(true);
                self.window_validation_stage = 5;
                eprintln!("window-validation: restored preview after occlusion");
            }
            (5, 25..) => {
                let current_origin = window.current_monitor().map(|monitor| monitor.position());
                let current_scale = window.scale_factor();
                let monitors = window.available_monitors().collect::<Vec<_>>();
                let target = monitors
                    .iter()
                    .find(|monitor| {
                        Some(monitor.position()) != current_origin
                            && (monitor.scale_factor() - current_scale).abs() > 0.1
                    })
                    .or_else(|| {
                        monitors
                            .iter()
                            .find(|monitor| Some(monitor.position()) != current_origin)
                    });
                if let Some(target) = target {
                    let origin = target.position();
                    let target_scale = target.scale_factor();
                    self.current_monitor_origin = current_origin;
                    self.window_validation_target_origin = Some(origin);
                    window.set_fullscreen(Some(Fullscreen::Borderless(Some(target.clone()))));
                    self.window_validation_stage = 6;
                    eprintln!(
                        "window-validation: moved preview fullscreen to another display at {:?}; scale {:.2}x -> {:.2}x",
                        origin, current_scale, target_scale
                    );
                } else {
                    self.error =
                        Some("window validation requires at least two active displays".to_owned());
                    self.window_validation_stage = 6;
                }
            }
            (6, 28..) => {
                window.set_fullscreen(None);
                if let Some(origin) = self.window_validation_target_origin {
                    window.set_outer_position(PhysicalPosition::new(origin.x + 96, origin.y + 96));
                    let _ = window.request_inner_size(PhysicalSize::new(1100, 650));
                    eprintln!(
                        "window-validation: restored preview windowed on the other display at {:?}",
                        origin
                    );
                }
                self.window_validation_stage = 7;
            }
            _ => {}
        }

        if let Some(origin) = window.current_monitor().map(|monitor| monitor.position()) {
            if self
                .current_monitor_origin
                .is_some_and(|previous| previous != origin)
            {
                self.display_changes += 1;
            }
            self.current_monitor_origin = Some(origin);
        }
    }

    fn update_native_occlusion(&mut self) -> Result<(), String> {
        if !self.window_validation {
            return Ok(());
        }
        let Some(window) = self.window.as_ref() else {
            return Ok(());
        };
        let handle = window.window_handle().map_err(|error| {
            format!("could not get AppKit window handle for occlusion probe: {error}")
        })?;
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return Err("camera preview occlusion probe requires an AppKit window".into());
        };
        // SAFETY: winit owns this live AppKit NSView and this callback runs on
        // the event-loop thread. The view's window is retained by `window`.
        let view = unsafe { &*handle.ns_view.as_ptr().cast::<NSView>() };
        let native_window = view
            .window()
            .ok_or_else(|| "AppKit preview view is not attached to a window".to_owned())?;
        let mtm = MainThreadMarker::new()
            .ok_or_else(|| "window validation must run on the AppKit main thread".to_owned())?;
        self.appkit_app_active = NSApplication::sharedApplication(mtm).isActive();
        self.appkit_window_visible = native_window.isVisible();
        self.appkit_window_key = native_window.isKeyWindow();
        let occluded = !native_window
            .occlusionState()
            .contains(NSWindowOcclusionState::Visible);
        self.record_occlusion_state(occluded);
        Ok(())
    }

    fn record_occlusion_state(&mut self, occluded: bool) {
        if self.occluded == occluded {
            return;
        }
        self.occlusion_transitions += 1;
        if occluded {
            self.frames_at_occlusion_start = self
                .capture
                .as_ref()
                .map(|capture| capture.metrics().frames_received);
        } else if let (Some(start), Some(capture)) =
            (self.frames_at_occlusion_start.take(), self.capture.as_ref())
        {
            self.frames_captured_while_occluded +=
                capture.metrics().frames_received.saturating_sub(start);
        }
        self.occluded = occluded;
    }

    fn present_latest_frame(&mut self) -> Result<(), String> {
        self.retire_completed()?;
        if self.occluded || self.pending.len() >= MAX_PENDING_PRESENTATIONS {
            return Ok(());
        }
        let Some(capture) = self.capture.as_ref() else {
            return Ok(());
        };

        // Consume every queued frame and keep only the newest one. This keeps
        // preview latency bounded if the window or GPU briefly falls behind.
        let mut latest = None;
        while let Some(frame) = capture.try_next_frame() {
            latest = Some(frame);
        }
        let Some(frame) = latest else {
            return Ok(());
        };
        let format = frame.metadata().format.clone();
        self.last_frame_size = Some((format.width, format.height));

        let presenter = self
            .presenter
            .as_ref()
            .ok_or_else(|| "CAMetalLayer presenter is not initialized".to_owned())?;
        let Some(drawable) = presenter.next_drawable() else {
            return Ok(());
        };
        let importer = self
            .importer
            .as_ref()
            .ok_or_else(|| "Metal frame importer is not initialized".to_owned())?;
        let imported = self
            .engine
            .video()
            .import_native_frame(importer, &frame)
            .map_err(|error| format!("Core Video to Metal import failed: {error}"))?;
        let processor = self
            .processor
            .as_ref()
            .ok_or_else(|| "Metal video processor is not initialized".to_owned())?;
        let color_conversion = MacMetalYuvConversion::resolve_colorimetry(format.colorimetry);
        self.matrix_fallback_frames += u64::from(color_conversion.used_matrix_fallback);
        self.range_fallback_frames += u64::from(color_conversion.used_range_fallback);
        self.last_color_conversion = Some(color_conversion);

        match self.engine.video().present(
            processor,
            imported,
            drawable,
            color_conversion.conversion,
        ) {
            Ok(submission) => {
                self.pending.push(submission);
                self.presentations_submitted += 1;
            }
            Err(MacMetalVideoProcessError::FrameInFlightLimitReached) => {
                self.backpressured += 1;
            }
            Err(error) => return Err(format!("Metal camera presentation failed: {error}")),
        }
        Ok(())
    }

    fn retire_completed(&mut self) -> Result<(), String> {
        let mut index = 0;
        while index < self.pending.len() {
            if self.pending[index].is_complete() {
                self.pending
                    .swap_remove(index)
                    .wait()
                    .map_err(|error| format!("Metal presentation failed: {error}"))?;
                self.presentations_completed += 1;
            } else {
                index += 1;
            }
        }
        Ok(())
    }

    fn shutdown(&mut self) -> Result<(), String> {
        if let Some(mut capture) = self.capture.take() {
            capture
                .stop()
                .map_err(|error| format!("could not stop AVFoundation camera capture: {error}"))?;
            self.capture_metrics = Some(capture.metrics());
        }
        while let Some(submission) = self.pending.pop() {
            submission
                .wait()
                .map_err(|error| format!("Metal presentation did not finish cleanly: {error}"))?;
            self.presentations_completed += 1;
        }
        self.presenter.take();
        self.window.take();
        Ok(())
    }
}

impl ApplicationHandler for CameraPreviewApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() || self.error.is_some() {
            return;
        }
        if let Err(error) = self.initialize(event_loop) {
            self.error = Some(error);
            event_loop.exit();
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        if self.window.as_ref().map(Window::id) != Some(window_id) {
            return;
        }
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                self.resize_events += 1;
                if let (Some(presenter), Some(window)) = (&self.presenter, &self.window) {
                    let scale = window.scale_factor();
                    presenter.resize(size.width, size.height, scale);
                    self.last_drawable_geometry = Some((size.width, size.height, scale));
                }
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                self.backing_scale_changes += 1;
                if let (Some(presenter), Some(window)) = (&self.presenter, &self.window) {
                    let size = window.inner_size();
                    let scale = window.scale_factor();
                    presenter.resize(size.width, size.height, scale);
                    self.last_drawable_geometry = Some((size.width, size.height, scale));
                }
            }
            WindowEvent::Moved(_) => {
                if let Some(window) = &self.window {
                    let new_origin = window.current_monitor().map(|monitor| monitor.position());
                    if new_origin.is_some() && new_origin != self.current_monitor_origin {
                        self.display_changes += 1;
                        self.current_monitor_origin = new_origin;
                    }
                }
            }
            WindowEvent::Occluded(occluded) => self.record_occlusion_state(occluded),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.error.is_some() {
            event_loop.exit();
            return;
        }
        if self
            .deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            event_loop.exit();
            return;
        }
        if let Err(error) = self.update_native_occlusion() {
            self.error = Some(error);
            event_loop.exit();
            return;
        }
        if self.window_validation && self.window_validation_stage == 0 && self.occluded {
            if self
                .window_validation_started_at
                .is_some_and(|started_at| started_at.elapsed() >= Duration::from_secs(8))
            {
                self.error = Some(format!(
                    "preview remained AppKit-occluded after focus request; cannot validate window lifecycle (app_active={}, window_visible={}, window_key={})",
                    self.appkit_app_active, self.appkit_window_visible, self.appkit_window_key
                ));
                event_loop.exit();
                return;
            }
            event_loop
                .set_control_flow(ControlFlow::WaitUntil(Instant::now() + EVENT_POLL_INTERVAL));
            return;
        }
        self.advance_window_validation();
        if let Err(error) = self.update_native_occlusion() {
            self.error = Some(error);
            event_loop.exit();
            return;
        }
        if let Err(error) = self.present_latest_frame() {
            self.error = Some(error);
            event_loop.exit();
            return;
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + EVENT_POLL_INTERVAL));
    }
}

impl Drop for CameraPreviewApp {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}
