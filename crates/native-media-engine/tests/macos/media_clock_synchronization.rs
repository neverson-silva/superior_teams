#![cfg(target_os = "macos")]

use std::time::{Duration, Instant};

use superiorteams_media_platform::{
    MacAudioCapture, MacAudioCaptureConfig, MacAudioCaptureError, MacCameraCapture,
    MacCameraCaptureError, MacCameraDeviceInfo, discover_cameras,
};

#[path = "support.rs"]
mod support;

#[test]
#[ignore = "requires an already-authorized camera and microphone; retries temporary device unavailability and does not request permission"]
fn camera_and_microphone_timestamps_share_the_host_clock() {
    const CHILD_MARKER: &str = "SUPERIORTEAMS_MEDIA_CLOCK_TEST_CHILD";
    if support::is_supervised_test_child(CHILD_MARKER) {
        run_clock_assertions();
    } else {
        support::run_ignored_hardware_test_with_timeout(
            "camera_and_microphone_timestamps_share_the_host_clock",
            CHILD_MARKER,
            Duration::from_secs(60),
        );
    }
}

fn run_clock_assertions() {
    let cameras = support::retry_device(
        "AVFoundation camera inventory",
        || {
            let cameras = discover_cameras()
                .map_err(|error| error.to_string())?
                .into_iter()
                .filter(|camera| camera.connected && !camera.suspended)
                .collect::<Vec<_>>();
            (!cameras.is_empty())
                .then_some(cameras)
                .ok_or_else(|| "no camera is currently available".to_owned())
        },
        |_| true,
    )
    .expect("connect or enable a camera; inventory retries for five seconds");

    let signal_policy = support::SignalRetryPolicy::for_device(Duration::from_secs(1));
    let mut camera_probes = Vec::new();
    let mut camera_probe_failures = Vec::new();
    for camera in cameras {
        match probe_camera_delivery_rate(&camera, signal_policy) {
            Ok(measured_frames) => {
                println!(
                    "MACOS_MEDIA_CLOCK_CAMERA_PROBE name={:?} unique_id={:?} frames_in_probe={measured_frames}",
                    camera.name, camera.unique_id
                );
                camera_probes.push((camera, measured_frames));
            }
            Err(error) => camera_probe_failures.push(format!("{}: {error}", camera.name)),
        }
    }
    camera_probes.sort_by_key(|(_, measured_frames)| *measured_frames);
    let (device, probe_frames) = camera_probes
        .pop()
        .unwrap_or_else(|| panic!("all camera rate probes failed: {camera_probe_failures:?}"));
    println!(
        "MACOS_MEDIA_CLOCK_CAMERA_SELECTED name={:?} unique_id={:?} probe_frames={probe_frames}",
        device.name, device.unique_id
    );

    let (mut camera, first_video_frame) = support::retry_device_until_signal(
        "AVFoundation camera frame",
        signal_policy,
        || MacCameraCapture::start_with_unique_id(device.unique_id.clone(), 3),
        |capture, timeout| {
            let deadline = Instant::now() + timeout;
            loop {
                if let Some(frame) = capture.try_next_frame() {
                    return Some(frame);
                }
                if Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        },
        MacCameraCapture::stop,
        |error| {
            matches!(
                error,
                MacCameraCaptureError::CameraDiscovery(_)
                    | MacCameraCaptureError::NoCamera
                    | MacCameraCaptureError::DeviceIdNotFound(_)
                    | MacCameraCaptureError::DeviceInput(_)
                    | MacCameraCaptureError::SessionDidNotStart
                    | MacCameraCaptureError::WorkerDisconnected
            )
        },
    )
    .expect("camera startup and first frame retry for up to five seconds");

    let (mut microphone, first_audio_block) = support::retry_device_until_signal(
        "CoreAudio default microphone input",
        signal_policy,
        || MacAudioCapture::start_default(MacAudioCaptureConfig::default()),
        |capture, timeout| {
            let deadline = Instant::now() + timeout;
            loop {
                if let Some(block) = capture.try_next_block() {
                    return Some(block);
                }
                if Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        },
        MacAudioCapture::stop,
        |error| {
            matches!(
                error,
                MacAudioCaptureError::NoDefaultInputDevice
                    | MacAudioCaptureError::AudioUnit(_)
                    | MacAudioCaptureError::CoreAudio { .. }
            )
        },
    )
    .expect("microphone startup and first block retry for up to five seconds");

    let mut video_timestamp_ns = first_video_frame.metadata().timestamp_ns;
    let mut audio_timestamp_ns = first_audio_block.metadata().timestamp_ns;
    let mut last_video_sequence = first_video_frame.metadata().sequence;
    let mut last_audio_sequence = first_audio_block.metadata().sequence;
    let mut video_samples = 0u64;
    let mut audio_samples = 0u64;
    drop(first_video_frame);
    drop(first_audio_block);

    // Keep both sources active long enough to establish a repeatable skew
    // distribution instead of comparing only one pair of startup samples.
    const SAMPLE_WINDOW: Duration = Duration::from_secs(10);
    const SKEW_SAMPLE_INTERVAL: Duration = Duration::from_millis(50);
    let started_at = Instant::now();
    let deadline = started_at + SAMPLE_WINDOW;
    let mut next_skew_sample = started_at;
    let mut signed_skew_samples_ns = Vec::with_capacity(220);
    while Instant::now() < deadline {
        if let Some(frame) = camera.try_next_frame() {
            let metadata = frame.metadata();
            assert!(
                metadata.timestamp_ns > video_timestamp_ns,
                "AVFoundation timestamps must advance: previous={video_timestamp_ns}, current={}",
                metadata.timestamp_ns
            );
            assert!(
                metadata.sequence > last_video_sequence,
                "AVFoundation frame sequence must advance: previous={last_video_sequence}, current={}",
                metadata.sequence
            );
            video_timestamp_ns = metadata.timestamp_ns;
            last_video_sequence = metadata.sequence;
            video_samples += 1;
        }
        if let Some(block) = microphone.try_next_block() {
            let metadata = block.metadata();
            assert!(
                metadata.timestamp_ns > audio_timestamp_ns,
                "CoreAudio timestamps must advance: previous={audio_timestamp_ns}, current={}",
                metadata.timestamp_ns
            );
            assert!(
                metadata.sequence > last_audio_sequence,
                "CoreAudio block sequence must advance: previous={last_audio_sequence}, current={}",
                metadata.sequence
            );
            audio_timestamp_ns = metadata.timestamp_ns;
            last_audio_sequence = metadata.sequence;
            audio_samples += 1;
        }

        let now = Instant::now();
        if now >= next_skew_sample {
            signed_skew_samples_ns
                .push(i128::from(audio_timestamp_ns) - i128::from(video_timestamp_ns));
            while next_skew_sample <= now {
                next_skew_sample += SKEW_SAMPLE_INTERVAL;
            }
        }
        std::thread::sleep(Duration::from_millis(2));
    }

    let camera_metrics = camera.metrics();
    let audio_metrics = microphone.metrics();
    camera
        .stop()
        .expect("AVFoundation camera session should stop cleanly");
    microphone
        .stop()
        .expect("CoreAudio microphone should stop cleanly");

    assert!(
        video_samples >= 100,
        "only {video_samples} new camera frames arrived during {SAMPLE_WINDOW:?}"
    );
    assert!(
        audio_samples >= 100,
        "only {audio_samples} new microphone blocks arrived during {SAMPLE_WINDOW:?}"
    );
    assert!(
        signed_skew_samples_ns.len() >= 100,
        "only {} synchronized skew samples were recorded",
        signed_skew_samples_ns.len()
    );

    let mut sorted_skew_samples_ns = signed_skew_samples_ns.clone();
    sorted_skew_samples_ns.sort_unstable();
    let percentile = |percent: usize| {
        let index = (sorted_skew_samples_ns.len() - 1) * percent / 100;
        sorted_skew_samples_ns[index]
    };
    let p05_skew_ns = percentile(5);
    let median_skew_ns = percentile(50);
    let p95_skew_ns = percentile(95);
    let max_abs_skew_ns = sorted_skew_samples_ns
        .iter()
        .map(|skew| skew.unsigned_abs())
        .max()
        .expect("skew sample set is non-empty");
    let drift_ns = signed_skew_samples_ns.last().unwrap() - signed_skew_samples_ns[0];
    let skew_ns = video_timestamp_ns.abs_diff(audio_timestamp_ns);
    assert!(
        camera_metrics.synchronization_clock_available,
        "AVCaptureSession did not expose its synchronization clock; fallbacks={}",
        camera_metrics.timestamp_fallbacks
    );
    assert_eq!(
        camera_metrics.timestamp_fallbacks, 0,
        "camera PTS conversion should not need arrival-time fallback"
    );
    assert_eq!(
        audio_metrics.timestamp_fallbacks, 0,
        "CoreAudio should provide valid host timestamps"
    );
    assert!(
        skew_ns < 5_000_000_000,
        "normalized camera and microphone timestamps should share the host-clock domain; skew was {} ms (camera={video_timestamp_ns}, audio={audio_timestamp_ns})",
        skew_ns / 1_000_000
    );
    println!(
        "MACOS_MEDIA_CLOCK_SYNC_OK window_s={} camera_samples={} audio_samples={} skew_samples={} skew_p05_ms={} skew_median_ms={} skew_p95_ms={} skew_range_ms={} skew_max_abs_ms={} skew_drift_ms={} camera_dropped_oldest={} audio_queue_overflows={} audio_buffer_starvations={} camera_timestamp_fallbacks={} audio_timestamp_fallbacks={} final_camera_ns={video_timestamp_ns} final_audio_ns={audio_timestamp_ns} final_skew_ms={}",
        SAMPLE_WINDOW.as_secs(),
        video_samples,
        audio_samples,
        signed_skew_samples_ns.len(),
        p05_skew_ns / 1_000_000,
        median_skew_ns / 1_000_000,
        p95_skew_ns / 1_000_000,
        (p95_skew_ns - p05_skew_ns) / 1_000_000,
        max_abs_skew_ns / 1_000_000,
        drift_ns / 1_000_000,
        camera_metrics.queue.dropped_oldest,
        audio_metrics.queue_overflows,
        audio_metrics.buffer_starvations,
        camera_metrics.timestamp_fallbacks,
        audio_metrics.timestamp_fallbacks,
        skew_ns / 1_000_000
    );
}

fn probe_camera_delivery_rate(
    device: &MacCameraDeviceInfo,
    signal_policy: support::SignalRetryPolicy,
) -> Result<u64, String> {
    let (mut camera, first_frame) = support::retry_device_until_signal(
        "AVFoundation camera rate probe",
        signal_policy,
        || MacCameraCapture::start_with_unique_id(device.unique_id.clone(), 3),
        |capture, timeout| {
            let deadline = Instant::now() + timeout;
            loop {
                if let Some(frame) = capture.try_next_frame() {
                    return Some(frame);
                }
                if Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        },
        MacCameraCapture::stop,
        |error| {
            matches!(
                error,
                MacCameraCaptureError::CameraDiscovery(_)
                    | MacCameraCaptureError::NoCamera
                    | MacCameraCaptureError::DeviceIdNotFound(_)
                    | MacCameraCaptureError::DeviceInput(_)
                    | MacCameraCaptureError::SessionDidNotStart
                    | MacCameraCaptureError::WorkerDisconnected
            )
        },
    )?;

    let mut frame_count = 1;
    drop(first_frame);
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if camera.try_next_frame().is_some() {
            frame_count += 1;
        } else {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    camera
        .stop()
        .map_err(|error| format!("camera rate-probe cleanup failed: {error}"))?;
    Ok(frame_count)
}
