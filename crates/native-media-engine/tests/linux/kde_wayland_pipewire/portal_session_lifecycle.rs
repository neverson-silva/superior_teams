#![cfg(target_os = "linux")]

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use superiorteams_media_platform::{linux_model::PipeWireStreamState, screencast_test_support};

#[test]
fn intentional_pause_and_resume_do_not_mark_the_stream_interrupted() {
    let snapshots = screencast_test_support::observe_screen_stream_states(&[
        (PipeWireStreamState::Streaming, false),
        (PipeWireStreamState::Paused, true),
        (PipeWireStreamState::Streaming, false),
    ]);

    assert!(snapshots[0].streaming);
    assert!(!snapshots[0].interrupted);
    assert!(snapshots[1].paused);
    assert!(!snapshots[1].streaming);
    assert!(!snapshots[1].interrupted);
    assert!(snapshots[2].streaming);
    assert!(!snapshots[2].paused);
    assert!(!snapshots[2].interrupted);
}

#[test]
fn unrequested_pipewire_pause_remains_a_stream_interruption() {
    let snapshots = screencast_test_support::observe_screen_stream_states(&[
        (PipeWireStreamState::Streaming, false),
        (PipeWireStreamState::Paused, false),
    ]);

    assert!(snapshots[1].paused);
    assert!(snapshots[1].interrupted);
}

#[test]
fn portal_close_signal_marks_the_consent_session_terminal() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("watcher runtime should start");
    let closed = Arc::new(AtomicBool::new(false));
    let stop = Arc::new(AtomicBool::new(false));

    runtime.block_on(screencast_test_support::watch_closed_signal(
        futures_util::stream::iter([()]),
        Arc::clone(&closed),
        Arc::clone(&stop),
    ));

    assert!(closed.load(Ordering::Acquire));
}

#[test]
fn stopping_portal_close_watch_leaves_the_session_granted() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("watcher runtime should start");
    let closed = Arc::new(AtomicBool::new(false));
    let stop = Arc::new(AtomicBool::new(false));
    let worker = runtime.spawn(screencast_test_support::watch_closed_signal(
        futures_util::stream::pending::<()>(),
        Arc::clone(&closed),
        Arc::clone(&stop),
    ));

    runtime.block_on(async {
        tokio::time::sleep(Duration::from_millis(10)).await;
        stop.store(true, Ordering::Release);
        worker.await.expect("watcher task should stop cleanly");
    });

    assert!(!closed.load(Ordering::Acquire));
}

#[test]
fn portal_setup_failure_closes_the_created_session_and_preserves_the_picker_error() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("Portal runtime should start");
    let close_called = Arc::new(AtomicBool::new(false));
    let close_called_by_cleanup = Arc::clone(&close_called);

    let error = runtime.block_on(screencast_test_support::preserve_setup_error_after_close(
        "timed out waiting for the system ScreenCast picker".into(),
        move || async move {
            close_called_by_cleanup.store(true, Ordering::Release);
            Ok(())
        },
    ));

    assert!(close_called.load(Ordering::Acquire));
    assert_eq!(error, "timed out waiting for the system ScreenCast picker");
}

#[test]
fn portal_setup_failure_keeps_session_close_failure_in_the_diagnostic() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("Portal runtime should start");

    let error = runtime.block_on(screencast_test_support::preserve_setup_error_after_close(
        "timed out waiting for the system ScreenCast picker".into(),
        || async { Err("session object is no longer available".into()) },
    ));

    assert_eq!(
        error,
        "timed out waiting for the system ScreenCast picker; failed to close Portal session after setup failure: session object is no longer available"
    );
}

#[test]
#[ignore = "creates and closes a short-lived XDG ScreenCast session without starting content capture"]
fn live_portal_session_closed_signal_subscription_is_installed() {
    let subscription_installed =
        screencast_test_support::live_session_close_subscription_is_installed()
            .expect("Closed signal subscription should be installed");

    assert!(subscription_installed);
}
