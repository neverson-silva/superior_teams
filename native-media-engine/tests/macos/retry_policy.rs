#![cfg(target_os = "macos")]

use std::{cell::Cell, time::Duration};

#[allow(dead_code)]
#[path = "support.rs"]
mod support;

#[test]
fn physical_device_retries_wait_a_few_seconds_between_attempts() {
    assert!(support::DEVICE_RETRY_INTERVAL >= Duration::from_secs(2));
    assert!(support::DEVICE_RETRY_INTERVAL <= Duration::from_secs(3));
}

#[test]
fn retries_transient_resource_errors_until_the_resource_is_available() {
    let attempts = Cell::new(0);
    let resource = support::retry_resource_with_policy(
        "test device",
        Duration::from_millis(50),
        Duration::from_millis(1),
        || {
            let attempt = attempts.get() + 1;
            attempts.set(attempt);
            if attempt < 3 {
                Err("temporarily unavailable")
            } else {
                Ok("ready")
            }
        },
        |_| true,
    )
    .expect("a transiently unavailable device should be retried");

    assert_eq!(resource, "ready");
    assert_eq!(attempts.get(), 3);
}

#[test]
fn does_not_retry_errors_marked_as_permanent() {
    let attempts = Cell::new(0);
    let error = support::retry_resource_with_policy(
        "test device",
        Duration::from_secs(5),
        Duration::from_millis(1),
        || -> Result<(), &str> {
            attempts.set(attempts.get() + 1);
            Err("permission denied")
        },
        |error| *error != "permission denied",
    )
    .expect_err("a permanent permission error should fail immediately");

    assert!(error.contains("will not retry"));
    assert_eq!(attempts.get(), 1);
}

#[test]
fn restarts_a_device_when_startup_succeeds_without_producing_a_signal() {
    let starts = Cell::new(0);
    let stops = Cell::new(0);
    let result = support::retry_device_until_signal(
        "test camera",
        support::SignalRetryPolicy::new(
            Duration::from_millis(50),
            Duration::from_millis(1),
            Duration::from_millis(1),
        ),
        || {
            starts.set(starts.get() + 1);
            Ok::<_, &str>(starts.get())
        },
        |attempt, _| (*attempt >= 2).then_some("frame"),
        |_| {
            stops.set(stops.get() + 1);
            Ok(())
        },
        |_| true,
    )
    .expect("a device that starts without a signal should be restarted");

    assert_eq!(result, (2, "frame"));
    assert_eq!(starts.get(), 2);
    assert_eq!(stops.get(), 1);
}

#[test]
fn stops_retrying_when_startup_error_is_permanent() {
    let starts = Cell::new(0);
    let stops = Cell::new(0);
    let error = support::retry_device_until_signal(
        "test microphone",
        support::SignalRetryPolicy::new(
            Duration::from_secs(5),
            Duration::from_millis(1),
            Duration::from_millis(1),
        ),
        || {
            starts.set(starts.get() + 1);
            Err::<(), _>("permission denied")
        },
        |_, _| Some(()),
        |_| {
            stops.set(stops.get() + 1);
            Ok(())
        },
        |error| *error != "permission denied",
    )
    .expect_err("permanent permission errors must be reported immediately");

    assert!(error.contains("will not retry"));
    assert_eq!(starts.get(), 1);
    assert_eq!(stops.get(), 0);
}

#[test]
fn cleans_up_each_attempt_and_stops_at_the_deadline_without_a_signal() {
    let starts = Cell::new(0);
    let stops = Cell::new(0);
    let error = support::retry_device_until_signal(
        "test speaker",
        support::SignalRetryPolicy::new(
            Duration::from_millis(100),
            Duration::from_millis(1),
            Duration::from_millis(2),
        ),
        || {
            starts.set(starts.get() + 1);
            Ok::<_, &str>(())
        },
        |_, _| None::<()>,
        |_| {
            stops.set(stops.get() + 1);
            Ok(())
        },
        |_| true,
    )
    .expect_err("a resource with no signal must fail after the retry deadline");

    assert!(error.contains("remained unavailable"));
    assert!(starts.get() > 1);
    assert_eq!(stops.get(), starts.get());
}
