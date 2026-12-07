#![cfg(target_os = "macos")]

use std::{
    process::Command,
    thread,
    time::{Duration, Instant},
};

#[test]
#[ignore = "requires macOS 14+, visible system picker interaction, and selecting a source"]
fn system_picker_selection_starts_native_capture_and_stops_cleanly() {
    run_picker_runner(None);
}

#[test]
#[ignore = "requires macOS 14+, the application-style system picker, and selecting an app"]
fn system_picker_application_selection_starts_native_capture_and_stops_cleanly() {
    run_picker_runner(Some("--application"));
}

fn run_picker_runner(argument: Option<&str>) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_macos-screen-picker-capture"));
    if let Some(argument) = argument {
        command.arg(argument);
    }
    let mut child = command
        .spawn()
        .expect("macOS screen-picker integration runner should start");
    let deadline = Instant::now() + Duration::from_secs(150);

    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                assert!(
                    status.success(),
                    "picker integration runner exited with {status}"
                );
                break;
            }
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(100)),
            Ok(None) => {
                let _ = child.kill();
                let status = child
                    .wait()
                    .expect("timed-out picker runner should be reaped");
                panic!("picker integration runner timed out; final status: {status}");
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("could not observe picker integration runner: {error}");
            }
        }
    }
}
