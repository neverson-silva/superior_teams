#![cfg(target_os = "linux")]

use superiorteams_media_platform::linux_model::{
    MAX_PIPEWIRE_PORTAL_RECOVERIES, PipeWireFailureKind, PipeWireRecoveryAction,
    PipeWireStreamLifecycle, PipeWireStreamState, choose_pipewire_recovery,
};

#[test]
fn normal_startup_states_do_not_count_as_an_interruption() {
    let mut lifecycle = PipeWireStreamLifecycle::default();
    for state in [
        PipeWireStreamState::Unconnected,
        PipeWireStreamState::Connecting,
        PipeWireStreamState::Paused,
        PipeWireStreamState::Streaming,
    ] {
        lifecycle.observe(state);
    }

    assert!(!lifecycle.was_interrupted());
    assert!(!lifecycle.failed_before_first_frame());
}

#[test]
fn pause_disconnect_or_error_after_streaming_is_an_interruption() {
    for state in [
        PipeWireStreamState::Paused,
        PipeWireStreamState::Unconnected,
        PipeWireStreamState::Connecting,
        PipeWireStreamState::Failed,
    ] {
        let mut lifecycle = PipeWireStreamLifecycle::default();
        lifecycle.observe(PipeWireStreamState::Streaming);
        lifecycle.observe(state);
        assert!(lifecycle.was_interrupted(), "state {state:?}");
        assert!(!lifecycle.failed_before_first_frame());
    }
}

#[test]
fn initial_negotiation_failure_is_not_misreported_as_stream_recovery() {
    let mut lifecycle = PipeWireStreamLifecycle::default();
    lifecycle.observe(PipeWireStreamState::Connecting);
    lifecycle.observe(PipeWireStreamState::Failed);

    assert!(!lifecycle.was_interrupted());
    assert!(lifecycle.failed_before_first_frame());
}

#[test]
fn portal_recovery_is_limited_to_one_interruption_retry() {
    assert_eq!(MAX_PIPEWIRE_PORTAL_RECOVERIES, 1);
    assert_eq!(
        choose_pipewire_recovery(PipeWireFailureKind::StreamInterrupted, 0),
        PipeWireRecoveryAction::RecreatePortalSession
    );
    assert_eq!(
        choose_pipewire_recovery(PipeWireFailureKind::StreamInterrupted, 1),
        PipeWireRecoveryAction::Stop
    );
    for failure in [
        PipeWireFailureKind::FailedBeforeFirstFrame,
        PipeWireFailureKind::NoFrames,
        PipeWireFailureKind::UserCancelled,
        PipeWireFailureKind::PermissionDenied,
        PipeWireFailureKind::SetupFailed,
    ] {
        assert_eq!(
            choose_pipewire_recovery(failure, 0),
            PipeWireRecoveryAction::Stop,
            "failure {failure:?}"
        );
    }
}
