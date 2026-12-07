#![cfg(target_os = "macos")]

use std::process::Command;

use superiorteams_media_platform::screen_capture_access_granted;

#[test]
#[ignore = "requires Screen Recording authorization; creates and closes a small controlled test window"]
fn screen_capture_tracks_cursor_rate_and_rejects_a_closed_window_target() {
    if !screen_capture_access_granted() {
        eprintln!("Screen Recording is not authorized; skipping physical window lifecycle runner");
        return;
    }
    let output = Command::new(env!("CARGO_BIN_EXE_macos-screen-window-lifecycle"))
        .output()
        .expect("window lifecycle test runner should start");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() && stdout.contains("SCREEN_WINDOW_LIFECYCLE_OK"),
        "controlled ScreenCaptureKit lifecycle runner failed (status {}):\nstdout:\n{stdout}\nstderr:\n{stderr}",
        output.status
    );
    eprintln!("{stdout}{stderr}");
}
