#[cfg(target_os = "macos")]
fn main() {
    if let Err(error) = run() {
        eprintln!("window capture integration failed: {error}");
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
    use superiorteams_media_platform::{MacScreenCapture, MacScreenCaptureConfig};
    use winit::{
        application::ApplicationHandler,
        event::WindowEvent,
        event_loop::{ActiveEventLoop, EventLoop},
        platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS},
        window::WindowId,
    };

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

    let requested_window_id = std::env::args()
        .nth(1)
        .ok_or("pass a ScreenCaptureKit window_id from `media-engine-lab capabilities`")?
        .parse::<u32>()?;

    // Window filters call into the WindowServer and require an initialized
    // AppKit application. Run Winit's launch lifecycle on the process main
    // thread before invoking the standalone platform adapter.
    let mut builder = EventLoop::builder();
    builder.with_activation_policy(ActivationPolicy::Accessory);
    let event_loop = builder.build()?;
    let mut app = AppKitInitialization;
    event_loop.run_app(&mut app)?;

    let mut capture =
        MacScreenCapture::start_window(requested_window_id, MacScreenCaptureConfig::default())?;
    let target = capture
        .window()
        .expect("window capture must retain a window target")
        .clone();
    let deadline = Instant::now() + Duration::from_secs(8);
    let frame = loop {
        if let Some(frame) = capture.try_next_frame() {
            break frame;
        }
        if Instant::now() >= deadline {
            return Err("ScreenCaptureKit did not produce a window frame within 8 seconds".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let metrics = capture.metrics();
    capture.stop()?;

    let format = &frame.metadata().format;
    assert_eq!(target.window_id, requested_window_id);
    assert_eq!(format.width as usize, target.width_pixels);
    assert_eq!(format.height as usize, target.height_pixels);
    assert_eq!(format.pixel_format, PixelFormat::Nv12);
    assert_eq!(frame.metadata().sequence, 1);
    assert!(metrics.frames_received > 0);
    assert_eq!(metrics.frames_missing_status, 0);
    assert_eq!(metrics.frames_unknown_status, 0);
    assert_eq!(metrics.frames_rejected, 0);

    println!(
        "WINDOW_CAPTURE_OK window_id={} size={}x{} pixel_format={:?} frames_received={}",
        target.window_id, format.width, format.height, format.pixel_format, metrics.frames_received
    );
    Ok(())
}
