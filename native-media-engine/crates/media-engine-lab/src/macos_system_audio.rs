use std::time::{Duration, Instant};

use superiorteams_media_engine::{MacAudioCaptureConfig, MediaEngine};
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS},
    window::{Window, WindowId},
};

const SYSTEM_AUDIO_PERMISSION_TIMEOUT: Duration = Duration::from_secs(120);

enum SystemAudioCaptureEvent {
    Completed(Result<(), String>),
}

struct SystemAudioCaptureApp {
    seconds: u64,
    started: bool,
    result: Option<Result<(), String>>,
    proxy: EventLoopProxy<SystemAudioCaptureEvent>,
    permission_deadline: Option<Instant>,
    window: Option<Window>,
}

pub fn run_system_audio_capture(seconds: u64) -> Result<(), String> {
    let mut builder = EventLoop::<SystemAudioCaptureEvent>::with_user_event();
    builder.with_activation_policy(ActivationPolicy::Regular);
    let event_loop = builder
        .build()
        .map_err(|error| format!("could not initialize system-audio permission UI: {error}"))?;
    event_loop.set_control_flow(ControlFlow::Wait);
    let proxy = event_loop.create_proxy();
    let mut app = SystemAudioCaptureApp {
        seconds,
        started: false,
        result: None,
        proxy,
        permission_deadline: None,
        window: None,
    };
    event_loop
        .run_app(&mut app)
        .map_err(|error| format!("system-audio event loop failed: {error}"))?;
    app.result
        .ok_or_else(|| "system-audio event loop exited without a result".to_owned())?
}

impl ApplicationHandler<SystemAudioCaptureEvent> for SystemAudioCaptureApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.started {
            return;
        }
        self.started = true;

        let window = match event_loop.create_window(
            Window::default_attributes()
                .with_title("SuperiorTeams Native Media Engine — System Audio Capture")
                .with_inner_size(PhysicalSize::new(520, 160))
                .with_visible(true),
        ) {
            Ok(window) => window,
            Err(error) => {
                self.result = Some(Err(format!(
                    "could not create system-audio permission window: {error}"
                )));
                event_loop.exit();
                return;
            }
        };
        window.focus_window();
        self.window = Some(window);

        let seconds = self.seconds;
        let proxy = self.proxy.clone();
        self.permission_deadline = Instant::now().checked_add(SYSTEM_AUDIO_PERMISSION_TIMEOUT);
        eprintln!(
            "System-audio capture is starting with the AppKit event loop active; macOS may ask for system-audio recording permission"
        );
        std::thread::spawn(move || {
            let result = run_system_audio_capture_worker(seconds);
            let _ = proxy.send_event(SystemAudioCaptureEvent::Completed(result));
        });
        event_loop.set_control_flow(ControlFlow::WaitUntil(
            self.permission_deadline
                .expect("120-second system-audio timeout fits Instant"),
        ));
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: SystemAudioCaptureEvent) {
        let SystemAudioCaptureEvent::Completed(result) = event;
        self.result = Some(result);
        event_loop.exit();
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        if matches!(event, WindowEvent::CloseRequested) {
            self.result = Some(Err(
                "system-audio capture window was closed before capture completed".into(),
            ));
            event_loop.exit();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(deadline) = self.permission_deadline else {
            return;
        };
        if Instant::now() >= deadline {
            self.result = Some(Err(format!(
                "timed out after {SYSTEM_AUDIO_PERMISSION_TIMEOUT:?} while macOS initialized the system-audio capture permission and HAL Audio Unit"
            )));
            event_loop.exit();
        } else {
            event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
        }
    }
}

fn run_system_audio_capture_worker(seconds: u64) -> Result<(), String> {
    let mut capture = MediaEngine::for_host()
        .audio()
        .start_system_audio_capture("lab-system-audio", MacAudioCaptureConfig::default())
        .map_err(|error| error.to_string())?;
    let deadline = Instant::now()
        .checked_add(Duration::from_secs(seconds))
        .ok_or_else(|| "requested capture duration is too large".to_owned())?;
    let mut blocks = 0_u64;
    let mut frames = 0_u64;
    let mut peak = 0.0_f32;

    while Instant::now() < deadline {
        while let Some(block) = capture.try_next_block() {
            blocks += 1;
            frames += block.metadata().frames_per_channel as u64;
            for sample in block.samples() {
                peak = peak.max(sample.abs());
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    capture.stop().map_err(|error| error.to_string())?;
    let metrics = capture.metrics();
    let format = capture
        .format()
        .ok_or_else(|| "CoreAudio did not report an audio format".to_owned())?;
    println!(
        "CoreAudio system output: {} Hz, {} channel(s)",
        format.sample_rate_hz(),
        format.channels()
    );
    println!("System-audio blocks consumed: {blocks}");
    println!("Frames per channel: {frames}");
    println!("Peak absolute sample: {peak:.6}");
    println!("CoreAudio callbacks: {}", metrics.callbacks);
    println!("Queue overflows: {}", metrics.queue_overflows);
    println!("Render failures: {}", metrics.render_failures);
    if blocks == 0 {
        return Err("the tap ran but delivered no audio blocks before the deadline".into());
    }
    Ok(())
}
