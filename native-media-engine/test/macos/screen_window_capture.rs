#![cfg(target_os = "macos")]

use std::process::Command;
use superiorteams_media_platform::discover_screen_windows;

#[test]
#[ignore = "requires Screen Recording authorization already granted and launches a main-thread AppKit capture harness"]
fn authorized_window_capture_delivers_native_frames_and_stops() {
    let window = discover_screen_windows()
        .expect("Screen Recording authorization must already be granted")
        .into_iter()
        .next()
        .expect("at least one on-screen application window must be available");
    let output = Command::new(env!("CARGO_BIN_EXE_macos-screen-window-capture"))
        .arg(window.window_id.to_string())
        .output()
        .expect("main-thread ScreenCaptureKit harness should start");
    assert!(
        output.status.success(),
        "window capture harness failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("WINDOW_CAPTURE_OK"),
        "unexpected output: {stdout}"
    );
    assert!(stdout.contains(&format!("window_id={}", window.window_id)));
    assert!(stdout.contains("pixel_format=Nv12"));
    assert!(stdout.contains("frames_received="));
}
