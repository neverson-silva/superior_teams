#![cfg(target_os = "macos")]

use std::{
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use superiorteams_media_core::capability::ResourceKind;
use superiorteams_media_platform::{
    MacAudioCapture, MacAudioCaptureConfig, MacAudioCaptureError, MacCameraCapture,
    MacCameraCaptureError, MacScreenCapture, MacScreenCaptureConfig, MacScreenCaptureError,
    collect_host_report, request_camera_access, request_microphone_access,
};

const CHILD_MARKER: &str = "SUPERIORTEAMS_TEST_MACOS_PERMISSION_DENIAL_CHILD";
const CHILD_TIMEOUT: Duration = Duration::from_secs(20);

#[test]
fn denied_tcc_permissions_are_reported_and_block_native_start_without_prompt() {
    if std::env::var_os(CHILD_MARKER).is_some() {
        assert_denied_permission_behavior();
    } else {
        run_denial_scenario_in_child();
    }
}

fn assert_denied_permission_behavior() {
    let report = collect_host_report();

    let camera = summary(&report, ResourceKind::Camera);
    assert_eq!(
        camera.facts.get("authorization").map(String::as_str),
        Some("denied")
    );
    let microphone = summary(&report, ResourceKind::Microphone);
    assert_eq!(
        microphone.facts.get("authorization").map(String::as_str),
        Some("denied")
    );
    let screen = summary(&report, ResourceKind::ScreenCapture);
    assert_eq!(
        screen.facts.get("authorization").map(String::as_str),
        Some("not_authorized")
    );

    for resource in [
        ResourceKind::Camera,
        ResourceKind::Microphone,
        ResourceKind::ScreenCapture,
    ] {
        for record in report.records_for(resource) {
            assert_eq!(
                record.facts.get("permission_requested").map(String::as_str),
                Some("false"),
                "passive inventory must not request {resource:?} permission"
            );
            if let Some(capture_started) = record.facts.get("capture_started") {
                assert_eq!(capture_started, "false");
            }
            if let Some(stream_started) = record.facts.get("stream_started") {
                assert_eq!(stream_started, "false");
            }
        }
    }

    assert!(
        !request_camera_access()
            .expect("a denied camera request resolves immediately")
            .recv_timeout(Duration::from_millis(100))
            .expect("denied camera decision must not wait for a prompt")
    );
    assert!(
        !request_microphone_access()
            .expect("a denied microphone request resolves immediately")
            .recv_timeout(Duration::from_millis(100))
            .expect("denied microphone decision must not wait for a prompt")
    );

    assert!(matches!(
        MacCameraCapture::start(0, 3),
        Err(MacCameraCaptureError::CameraPermission(status)) if status == "denied"
    ));
    assert!(matches!(
        MacAudioCapture::start_with_device_id(0, MacAudioCaptureConfig::default()),
        Err(MacAudioCaptureError::MicrophonePermission(status)) if status == "denied"
    ));
    assert!(matches!(
        MacScreenCapture::start_display(0, MacScreenCaptureConfig::default()),
        Err(MacScreenCaptureError::PermissionNotGranted)
    ));
}

fn summary<'a>(
    report: &'a superiorteams_media_core::capability::CapabilityReport,
    resource: ResourceKind,
) -> &'a superiorteams_media_core::capability::CapabilityRecord {
    report
        .records_for(resource)
        .find(|record| {
            record.facts.contains_key("device_count") || record.facts.contains_key("display_count")
        })
        .expect("permission inventory summary must be present")
}

fn run_denial_scenario_in_child() {
    let executable = std::env::current_exe().expect("test executable should be available");
    let mut child = Command::new(executable)
        .args([
            "--exact",
            "denied_tcc_permissions_are_reported_and_block_native_start_without_prompt",
            "--nocapture",
        ])
        .env(CHILD_MARKER, "1")
        .env("SUPERIORTEAMS_TEST_MACOS_CAMERA_AUTHORIZATION", "denied")
        .env(
            "SUPERIORTEAMS_TEST_MACOS_MICROPHONE_AUTHORIZATION",
            "denied",
        )
        .env("SUPERIORTEAMS_TEST_MACOS_SCREEN_AUTHORIZATION", "denied")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("permission denial child should start");

    let deadline = Instant::now() + CHILD_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let output = child
                    .wait_with_output()
                    .expect("completed child output should be available");
                assert!(
                    status.success(),
                    "denial test child failed:\nstdout:\n{}\nstderr:\n{}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                );
                return;
            }
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(25)),
            Ok(None) => {
                let _ = child.kill();
                let output = child
                    .wait_with_output()
                    .expect("timed-out child output should be available");
                panic!(
                    "denial test child exceeded {CHILD_TIMEOUT:?}:\nstdout:\n{}\nstderr:\n{}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                );
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("could not supervise denial test child: {error}");
            }
        }
    }
}
