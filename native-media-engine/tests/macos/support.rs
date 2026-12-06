use std::{
    fmt::Display,
    path::Path,
    process::{Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

pub const DEVICE_RETRY_TIMEOUT: Duration = Duration::from_secs(5);
pub const DEVICE_RETRY_INTERVAL: Duration = Duration::from_secs(2);
#[allow(dead_code)]
pub const HARDWARE_TEST_CHILD_TIMEOUT: Duration = Duration::from_secs(12);
#[allow(dead_code)]
pub const HARDWARE_TEST_MAX_ATTEMPTS: usize = 3;

#[allow(dead_code)]
pub fn is_supervised_test_child(child_marker: &str) -> bool {
    std::env::var_os(child_marker).is_some()
}

/// Run a physical-device test in a child process so a synchronous native API
/// that never returns cannot leave the test harness blocked indefinitely.
/// Retry children that report a temporarily unavailable device or exceed the
/// per-attempt deadline; the child test itself still performs its normal
/// device and first-signal retries.
#[allow(dead_code)]
pub fn run_ignored_hardware_test(test_name: &str, child_marker: &str) {
    run_ignored_hardware_test_with_timeout(test_name, child_marker, HARDWARE_TEST_CHILD_TIMEOUT);
}

#[allow(dead_code)]
pub fn run_ignored_hardware_test_with_timeout(
    test_name: &str,
    child_marker: &str,
    child_timeout: Duration,
) {
    let test_binary = std::env::current_exe().expect("test executable path should be available");
    let show_successful_output =
        std::env::var_os("SUPERIORTEAMS_SHOW_HARDWARE_TEST_OUTPUT").is_some();
    let mut last_failure = String::new();

    for attempt in 1..=HARDWARE_TEST_MAX_ATTEMPTS {
        match run_hardware_test_child(&test_binary, test_name, child_marker, child_timeout) {
            Ok(output) if output.status.success() => {
                if show_successful_output {
                    eprint!("{}", child_output(&output));
                }
                return;
            }
            Ok(output) => {
                let details = child_output(&output);
                if !details.contains("remained unavailable for") {
                    panic!(
                        "physical-device test {test_name} failed without a retryable device error on attempt {attempt}/{HARDWARE_TEST_MAX_ATTEMPTS}:\n{details}"
                    );
                }
                last_failure = format!("attempt {attempt}/{HARDWARE_TEST_MAX_ATTEMPTS}: {details}");
            }
            Err(ChildAttemptFailure::TimedOut(output)) => {
                last_failure = format!(
                    "attempt {attempt}/{HARDWARE_TEST_MAX_ATTEMPTS} exceeded the {child_timeout:?} native-call deadline; subprocess was terminated. Partial output:\n{}",
                    child_output(&output)
                );
            }
            Err(ChildAttemptFailure::Io(error)) => {
                panic!("could not supervise physical-device test {test_name}: {error}");
            }
        }

        if attempt < HARDWARE_TEST_MAX_ATTEMPTS {
            thread::sleep(DEVICE_RETRY_INTERVAL);
        }
    }

    panic!(
        "physical-device test {test_name} did not complete successfully after {HARDWARE_TEST_MAX_ATTEMPTS} bounded attempts; {last_failure}"
    );
}

/// Run a manual hardware scenario whose progress prompts must reach the
/// operator while native streams are active (for example, unplugging a
/// display). Output is inherited instead of buffered until child exit.
#[allow(dead_code)]
pub fn run_interactive_hardware_test_with_timeout(
    test_name: &str,
    child_marker: &str,
    child_timeout: Duration,
) {
    let test_binary = std::env::current_exe().expect("test executable path should be available");
    let mut child = Command::new(test_binary)
        .args(["--exact", test_name, "--ignored", "--nocapture"])
        .env(child_marker, "1")
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("interactive hardware test child should start");

    let deadline = Instant::now() + child_timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                assert!(
                    status.success(),
                    "interactive physical-device test {test_name} exited with {status}"
                );
                return;
            }
            Ok(None) if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(50));
            }
            Ok(None) => {
                let _ = child.kill();
                let status = child
                    .wait()
                    .expect("timed-out child status should be available");
                panic!(
                    "interactive physical-device test {test_name} exceeded {child_timeout:?}; subprocess terminated with {status}"
                );
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("could not supervise interactive test {test_name}: {error}");
            }
        }
    }
}

#[allow(dead_code)]
fn run_hardware_test_child(
    test_binary: &Path,
    test_name: &str,
    child_marker: &str,
    child_timeout: Duration,
) -> Result<Output, ChildAttemptFailure> {
    let mut child = Command::new(test_binary)
        .args(["--exact", test_name, "--ignored", "--nocapture"])
        .env(child_marker, "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(ChildAttemptFailure::Io)?;

    let deadline = Instant::now() + child_timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return child.wait_with_output().map_err(ChildAttemptFailure::Io),
            Ok(None) if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(50));
            }
            Ok(None) => {
                let _ = child.kill();
                let output = child.wait_with_output().map_err(ChildAttemptFailure::Io)?;
                return Err(ChildAttemptFailure::TimedOut(output));
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(ChildAttemptFailure::Io(error));
            }
        }
    }
}

#[allow(dead_code)]
enum ChildAttemptFailure {
    TimedOut(Output),
    Io(std::io::Error),
}

#[allow(dead_code)]
fn child_output(output: &Output) -> String {
    format!(
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[derive(Clone, Copy)]
pub struct SignalRetryPolicy {
    pub timeout: Duration,
    pub retry_interval: Duration,
    pub signal_timeout: Duration,
}

impl SignalRetryPolicy {
    pub const fn for_device(signal_timeout: Duration) -> Self {
        Self {
            timeout: DEVICE_RETRY_TIMEOUT,
            retry_interval: DEVICE_RETRY_INTERVAL,
            signal_timeout,
        }
    }

    #[allow(dead_code)]
    pub const fn new(
        timeout: Duration,
        retry_interval: Duration,
        signal_timeout: Duration,
    ) -> Self {
        Self {
            timeout,
            retry_interval,
            signal_timeout,
        }
    }
}

#[allow(dead_code)]
pub fn retry_device<T, E: Display>(
    label: &str,
    mut attempt: impl FnMut() -> Result<T, E>,
    retryable: impl FnMut(&E) -> bool,
) -> Result<T, String> {
    retry_resource_with_policy(
        label,
        DEVICE_RETRY_TIMEOUT,
        DEVICE_RETRY_INTERVAL,
        &mut attempt,
        retryable,
    )
}

pub fn retry_device_until_signal<T, S, E: Display>(
    label: &str,
    policy: SignalRetryPolicy,
    mut start: impl FnMut() -> Result<T, E>,
    mut wait_for_signal: impl FnMut(&mut T, Duration) -> Option<S>,
    mut stop: impl FnMut(&mut T) -> Result<(), E>,
    mut retryable: impl FnMut(&E) -> bool,
) -> Result<(T, S), String> {
    let deadline = Instant::now() + policy.timeout;
    let mut attempts = 0;

    loop {
        attempts += 1;
        let last_unavailable = match start() {
            Ok(mut resource) => {
                let signal_window = policy
                    .signal_timeout
                    .min(deadline.saturating_duration_since(Instant::now()));
                if let Some(signal) = wait_for_signal(&mut resource, signal_window) {
                    return Ok((resource, signal));
                }

                stop(&mut resource).map_err(|error| {
                    format!("{label} produced no signal and cleanup failed: {error}")
                })?;
                format!("no signal arrived within {signal_window:?}")
            }
            Err(error) if !retryable(&error) => {
                return Err(format!("{label} is unavailable; will not retry: {error}"));
            }
            Err(error) => error.to_string(),
        };

        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(format!(
                "{label} remained unavailable for {:?} after {attempts} attempts; last result: {last_unavailable}",
                policy.timeout
            ));
        }

        let interval = policy.retry_interval.max(Duration::from_millis(1));
        thread::sleep(interval.min(remaining));
    }
}

#[allow(dead_code)]
pub fn retry_resource_with_policy<T, E: Display>(
    label: &str,
    timeout: Duration,
    retry_interval: Duration,
    mut attempt: impl FnMut() -> Result<T, E>,
    mut retryable: impl FnMut(&E) -> bool,
) -> Result<T, String> {
    let deadline = Instant::now() + timeout;

    loop {
        match attempt() {
            Ok(resource) => return Ok(resource),
            Err(error) if !retryable(&error) => {
                return Err(format!("{label} is unavailable; will not retry: {error}"));
            }
            Err(error) => {
                let last_error = error.to_string();
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Err(format!(
                        "{label} remained unavailable for {timeout:?}; last error: {last_error}"
                    ));
                }
                let interval = retry_interval.max(Duration::from_millis(1));
                thread::sleep(interval.min(remaining));
            }
        }
    }
}
