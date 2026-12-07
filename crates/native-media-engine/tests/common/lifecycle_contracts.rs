use superiorteams_media_core::session::{MediaSession, SessionState};

#[test]
fn session_follows_create_start_run_stop_lifecycle() {
    let mut session = MediaSession::new("local-preview");
    session.transition(SessionState::Starting).unwrap();
    session.transition(SessionState::Running).unwrap();
    session.transition(SessionState::Stopping).unwrap();
    session.transition(SessionState::Stopped).unwrap();
    assert_eq!(session.state, SessionState::Stopped);
}

#[test]
fn pause_and_resume_are_explicit_lifecycle_transitions() {
    let mut session = MediaSession::new("screen-share");
    session.transition(SessionState::Starting).unwrap();
    session.transition(SessionState::Running).unwrap();
    session.transition(SessionState::Paused).unwrap();
    assert_eq!(session.state, SessionState::Paused);
    session.transition(SessionState::Running).unwrap();
    session.transition(SessionState::Paused).unwrap();
    session.transition(SessionState::Stopping).unwrap();
    session.transition(SessionState::Stopped).unwrap();
    assert_eq!(session.state, SessionState::Stopped);
}

#[test]
fn start_is_not_idempotently_allowed_twice() {
    let mut session = MediaSession::new("local-preview");
    session.transition(SessionState::Starting).unwrap();
    assert!(session.transition(SessionState::Starting).is_err());
}

#[test]
fn failures_preserve_recovery_reason_and_can_be_cleaned_up() {
    let mut session = MediaSession::new("camera-preview");
    session.fail("device was removed").unwrap();
    assert_eq!(session.failure.as_deref(), Some("device was removed"));
    session.transition(SessionState::Stopping).unwrap();
    session.transition(SessionState::Stopped).unwrap();
}

#[test]
fn stopped_session_cannot_be_restarted() {
    let mut session = MediaSession::new("local-preview");
    session.transition(SessionState::Starting).unwrap();
    session.transition(SessionState::Stopping).unwrap();
    session.transition(SessionState::Stopped).unwrap();
    assert!(session.transition(SessionState::Starting).is_err());
}

#[test]
fn failed_session_can_be_stopped_without_claiming_it_ran() {
    let mut session = MediaSession::new("capture");
    session.fail("permission denied").unwrap();
    assert_eq!(session.state, SessionState::Failed);
    assert!(session.transition(SessionState::Running).is_err());
    session.transition(SessionState::Stopped).unwrap();
}

#[test]
fn direct_failure_transition_records_a_fallback_reason() {
    let mut session = MediaSession::new("camera-preview");
    session.transition(SessionState::Starting).unwrap();
    session.transition(SessionState::Failed).unwrap();

    assert_eq!(session.state, SessionState::Failed);
    assert_eq!(
        session.failure.as_deref(),
        Some("unspecified media session failure")
    );
}

#[test]
fn repeated_failure_after_cleanup_preserves_the_original_reason() {
    let mut session = MediaSession::new("camera-preview");
    session.transition(SessionState::Starting).unwrap();
    session.fail("camera was disconnected").unwrap();
    session.transition(SessionState::Stopping).unwrap();
    session.transition(SessionState::Failed).unwrap();

    assert_eq!(session.failure.as_deref(), Some("camera was disconnected"));
}
