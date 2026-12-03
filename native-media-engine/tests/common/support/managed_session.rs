use superiorteams_media_application::{ManagedMediaSession, ManagedMediaSessionPort};
use superiorteams_media_core::session::SessionState;

pub fn assert_stops_idempotently<S: ManagedMediaSessionPort>(session: &mut ManagedMediaSession<S>) {
    assert_eq!(session.state(), SessionState::Running);
    session
        .stop()
        .expect("native session should release its resources");
    assert_eq!(session.state(), SessionState::Stopped);
    session
        .stop()
        .expect("a stopped session should stay stopped");
    assert_eq!(session.state(), SessionState::Stopped);
}
