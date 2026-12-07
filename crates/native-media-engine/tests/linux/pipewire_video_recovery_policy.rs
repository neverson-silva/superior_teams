#![cfg(target_os = "linux")]

use superiorteams_media_platform::{linux_model::PipeWireFailureKind, video_capture_test_support};

#[test]
fn recovery_requires_a_stable_named_target_and_unrestricted_connection() {
    assert!(video_capture_test_support::recovery_permitted(
        "v4l2_input.pci-0000_00_14.0-usb-0_6_1.0",
        false
    ));
    assert!(!video_capture_test_support::recovery_permitted("84", false));
    assert!(!video_capture_test_support::recovery_permitted(
        "v4l2_input.pci-0000_00_14.0-usb-0_6_1.0",
        true
    ));
}

#[test]
fn interrupted_explicit_video_source_is_recreated_once() {
    let mut attempts = Vec::new();
    let (result, recovery_count) =
        video_capture_test_support::run_session_with_recovery(true, |attempt| {
            attempts.push(attempt);
            if attempt == 0 {
                Err((
                    PipeWireFailureKind::StreamInterrupted,
                    "simulated source disconnect".into(),
                ))
            } else {
                Ok("frames resumed")
            }
        })
        .expect("the second stream attempt should recover");

    assert_eq!(result, "frames resumed");
    assert_eq!(recovery_count, 1);
    assert_eq!(attempts, [0, 1]);
}

#[test]
fn retry_is_disabled_when_permission_or_source_identity_cannot_be_reused() {
    let mut attempts = 0;
    let result = video_capture_test_support::run_session_with_recovery(false, |_| {
        attempts += 1;
        Err::<(), _>((
            PipeWireFailureKind::StreamInterrupted,
            "remote or source identity cannot be reused".into(),
        ))
    });

    assert!(matches!(
        result,
        Err((PipeWireFailureKind::StreamInterrupted, _))
    ));
    assert_eq!(attempts, 1);
}

#[test]
fn startup_failure_and_second_interruption_stop_without_unbounded_retry() {
    let mut startup_attempts = 0;
    let startup = video_capture_test_support::run_session_with_recovery(false, |_| {
        startup_attempts += 1;
        Err::<(), _>((
            PipeWireFailureKind::FailedBeforeFirstFrame,
            "source did not start".into(),
        ))
    });
    assert!(startup.is_err());
    assert_eq!(startup_attempts, 1);

    let mut interruption_attempts = 0;
    let interrupted = video_capture_test_support::run_session_with_recovery(true, |_| {
        interruption_attempts += 1;
        Err::<(), _>((
            PipeWireFailureKind::StreamInterrupted,
            "source still unavailable".into(),
        ))
    });
    assert!(interrupted.is_err());
    assert_eq!(interruption_attempts, 2);
}
