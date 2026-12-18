#![cfg(target_os = "macos")]

use std::{
    path::PathBuf,
    process::{Child, Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

use superiorteams_media_platform::{
    MacCameraCapture, MacCameraCaptureError, discover_cameras, discover_screen_displays,
};

#[path = "support.rs"]
#[allow(dead_code)]
mod support;

const PREVIEW_DURATION_SECONDS: u64 = 45;
const CHILD_TIMEOUT: Duration = Duration::from_secs(75);

#[test]
#[ignore = "opens the opt-in AppKit diagnostic preview; requires an authorized camera, two displays and media-engine-lab"]
fn camera_preview_survives_resize_hidpi_fullscreen_occlusion_and_restore() {
    let camera = support::retry_device(
        "authorized AVFoundation camera for window lifecycle validation",
        || {
            let mut cameras = discover_cameras().map_err(|error| error.to_string())?;
            cameras.retain(|camera| camera.connected && !camera.suspended);
            cameras.sort_by_key(|camera| {
                let name = camera.name.to_ascii_lowercase();
                (name.contains("iriun"), !camera.external)
            });
            cameras
                .into_iter()
                .next()
                .ok_or_else(|| "no connected AVFoundation camera is currently available".to_owned())
        },
        |_| true,
    )
    .expect("connect an authorized camera; inventory retries for five seconds");
    support::retry_device(
        "two active displays for preview migration validation",
        || {
            let displays = discover_screen_displays().map_err(|error| error.to_string())?;
            if displays.len() < 2 {
                Err(format!("expected two displays, found {}", displays.len()))
            } else {
                Ok(displays)
            }
        },
        |_| true,
    )
    .expect("connect a second display; display inventory retries for five seconds");
    let (mut capture, _) = support::retry_device_until_signal(
        "AVFoundation camera first frame before window lifecycle validation",
        support::SignalRetryPolicy::for_device(Duration::from_secs(1)),
        || MacCameraCapture::start_with_unique_id(camera.unique_id.clone(), 3),
        |capture, timeout| {
            let deadline = Instant::now() + timeout;
            loop {
                if let Some(frame) = capture.try_next_frame() {
                    return Some(frame);
                }
                if Instant::now() >= deadline {
                    return None;
                }
                thread::sleep(Duration::from_millis(20));
            }
        },
        MacCameraCapture::stop,
        |error| {
            !matches!(
                error,
                MacCameraCaptureError::CameraPermission(_)
                    | MacCameraCaptureError::DeviceIdNotFound(_)
            )
        },
    )
    .expect("camera startup and first-frame acquisition retry for five seconds");
    capture
        .stop()
        .expect("preflight camera stream must release before preview starts");

    let output = run_preview(&camera.unique_id);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    eprintln!("diagnostic preview output:\n{stdout}{stderr}");
    assert!(
        output.status.success(),
        "diagnostic camera preview failed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(stderr.contains("window-validation: requested 960x540 physical-pixel resize"));
    assert!(stderr.contains("window-validation: requested preview focus"));
    assert!(stderr.contains("window-validation: entered borderless fullscreen"));
    assert!(stderr.contains("window-validation: restored windowed mode at 1100x650"));
    assert!(stderr.contains("window-validation: hid preview to trigger AppKit occlusion"));
    assert!(stderr.contains("window-validation: restored preview after occlusion"));
    assert!(stderr.contains("window-validation: moved preview fullscreen to another display"));
    assert!(stderr.contains("window-validation: restored preview windowed on the other display"));

    assert!(
        metric(&stdout, "AVFoundation camera frames received:") >= 600,
        "{stdout}"
    );
    let camera_frames = metric(&stdout, "AVFoundation camera frames received:");
    let completed_presentations = metric(&stdout, "Metal presentations completed:");
    assert!(
        completed_presentations >= camera_frames / 3,
        "preview should present at least one third of captured frames across both display scales; {stdout}"
    );
    assert!(
        metric(&stdout, "Preview window resize events:") >= 2,
        "{stdout}"
    );
    assert!(
        metric(&stdout, "Preview backing-scale changes:") >= 1,
        "{stdout}"
    );
    assert!(metric(&stdout, "Preview display changes:") >= 1, "{stdout}");
    assert!(
        metric(&stdout, "Preview occlusion transitions:") >= 2,
        "{stdout}"
    );
    assert!(
        metric(&stdout, "frames captured while occluded:") > 0,
        "{stdout}"
    );
    assert!(
        stdout.contains("Last CAMetalLayer drawable geometry:") && stdout.contains("backing scale")
    );
}

fn run_preview(unique_id: &str) -> Output {
    let seconds = PREVIEW_DURATION_SECONDS.to_string();
    let child = Command::new(media_engine_lab_binary())
        .args([
            "camera-preview",
            "--device-id",
            unique_id,
            "--seconds",
            seconds.as_str(),
            "--window-validation",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("media-engine-lab diagnostic preview should start");

    match wait_for_child(child, CHILD_TIMEOUT) {
        Ok(output) => output,
        Err(output) => panic!(
            "media-engine-lab preview exceeded {CHILD_TIMEOUT:?}; child was terminated:\n{}",
            String::from_utf8_lossy(&output.stderr)
        ),
    }
}

fn wait_for_child(mut child: Child, timeout: Duration) -> Result<Output, Output> {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => {
                return Ok(child
                    .wait_with_output()
                    .expect("child output should be readable"));
            }
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
            Ok(None) => {
                let _ = child.kill();
                return Err(child
                    .wait_with_output()
                    .expect("timed-out child output should be readable"));
            }
            Err(error) => panic!("failed while supervising preview process: {error}"),
        }
    }
}

fn media_engine_lab_binary() -> PathBuf {
    let test_binary = std::env::current_exe().expect("integration test binary path should exist");
    let target_debug_dir = test_binary
        .parent()
        .and_then(|deps| deps.parent())
        .expect("integration test binary should be inside target/debug/deps");
    let executable =
        target_debug_dir.join(format!("media-engine-lab{}", std::env::consts::EXE_SUFFIX));
    assert!(
        executable.is_file(),
        "{} is missing; build it with `cargo build -p superiorteams-media-engine-lab --bin media-engine-lab`",
        executable.display()
    );
    executable
}

fn metric(output: &str, prefix: &str) -> u64 {
    output
        .find(prefix)
        .map(|index| &output[index + prefix.len()..])
        .and_then(|value| value.split_whitespace().next())
        .map(|value| value.trim_end_matches(';'))
        .and_then(|value| value.parse().ok())
        .unwrap_or_else(|| panic!("missing numeric metric {prefix:?} in output:\n{output}"))
}
