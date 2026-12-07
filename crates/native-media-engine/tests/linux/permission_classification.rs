#![cfg(target_os = "linux")]

use superiorteams_media_platform::{
    LinuxCameraPermissionOutcome,
    permission_test_support::{self, CameraPortalErrorCase},
};

#[test]
fn camera_portal_cancel_is_distinct_from_denial_and_failure() {
    let outcome = permission_test_support::classify_camera_portal_error(
        CameraPortalErrorCase::CancelledResponse,
    );
    assert!(matches!(
        outcome,
        LinuxCameraPermissionOutcome::Cancelled(reason)
            if reason.to_ascii_lowercase().contains("cancelled")
    ));
}

#[test]
fn camera_portal_transport_errors_remain_failures() {
    let outcome =
        permission_test_support::classify_camera_portal_error(CameraPortalErrorCase::OtherResponse);
    assert!(matches!(
        outcome,
        LinuxCameraPermissionOutcome::Failed(reason)
            if reason.contains("ended without a grant")
    ));
}

#[test]
fn camera_request_denied_by_policy_is_restricted() {
    let outcome = permission_test_support::classify_camera_portal_error(
        CameraPortalErrorCase::RequestDenied("sandbox policy".into()),
    );
    assert!(matches!(
        outcome,
        LinuxCameraPermissionOutcome::Restricted(reason) if reason.contains("sandbox policy")
    ));
}

#[test]
fn camera_remote_denial_after_grant_is_distinct_from_restriction() {
    let outcome = permission_test_support::classify_camera_portal_error(
        CameraPortalErrorCase::RemoteDenied("permission changed".into()),
    );
    assert!(matches!(
        outcome,
        LinuxCameraPermissionOutcome::Denied(reason)
            if reason.contains("permission changed")
    ));
}

#[test]
fn dropping_camera_permission_request_signals_worker_cancellation() {
    assert!(
        permission_test_support::permission_request_drop_signals_cancellation(),
        "dropping the permission handle must signal its worker"
    );
}

#[test]
fn explicit_camera_permission_cancel_signals_worker() {
    assert!(permission_test_support::explicit_cancel_signals_worker());
}

#[test]
fn caller_cancellation_preempts_a_pending_portal_operation() {
    assert!(permission_test_support::cancellation_preempts_pending_operation());
}

#[test]
fn timeout_cleanup_attempts_to_close_the_portal_request() {
    assert!(permission_test_support::request_close_is_called_on_timeout());
}

#[test]
fn timeout_reports_portal_request_cleanup_failure() {
    let message = permission_test_support::timeout_cleanup_failure(
        "timed out waiting for consent",
        "request Close failed",
    );
    assert!(message.contains("timed out waiting for consent"));
    assert!(message.contains("request Close failed"));
}

#[test]
fn camera_permission_request_options_use_the_portal_dictionary_signature() {
    assert_eq!(
        permission_test_support::camera_access_options_signature(),
        "a{sv}"
    );
}

#[test]
fn camera_request_tokens_are_unique_and_safe_for_portal_object_paths() {
    let first = permission_test_support::camera_request_token().expect("secure random token");
    let second = permission_test_support::camera_request_token().expect("secure random token");
    assert_ne!(first, second);
    for token in [first, second] {
        let opaque = token
            .strip_prefix("superiorteams_camera_")
            .expect("library prefix");
        assert_eq!(opaque.len(), 32);
        assert!(opaque.bytes().all(|byte| byte.is_ascii_hexdigit()));
    }
}
