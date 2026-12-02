#![cfg(target_os = "macos")]

use std::time::{Duration, Instant};

use superiorteams_media_platform::{
    MacAudioCapture, MacAudioCaptureConfig, MacAudioCaptureError, MacCameraCapture,
    MacCameraCaptureError, discover_cameras,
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
        support::run_ignored_hardware_test(
            "camera_and_microphone_timestamps_share_the_host_clock",
            CHILD_MARKER,
        );
    }
}

fn run_clock_assertions() {
    let device = support::retry_device(
        "AVFoundation camera inventory",
        || {
            discover_cameras()
                .map_err(|error| error.to_string())?
                .into_iter()
                .next()
                .ok_or_else(|| "no camera is currently available".to_owned())
        },
        |_| true,
    )
    .expect("connect or enable a camera; inventory retries for five seconds");

    let signal_policy = support::SignalRetryPolicy::for_device(Duration::from_secs(1));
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
    drop(first_video_frame);
    drop(first_audio_block);

    // Let both live streams advance together, then compare their newest
    // samples rather than their sequential startup samples.
    let deadline = Instant::now() + Duration::from_millis(300);
    while Instant::now() < deadline {
        if let Some(frame) = camera.try_next_frame() {
            video_timestamp_ns = frame.metadata().timestamp_ns;
        }
        if let Some(block) = microphone.try_next_block() {
            audio_timestamp_ns = block.metadata().timestamp_ns;
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    let camera_metrics = camera.metrics();
    let audio_metrics = microphone.metrics();
    camera
        .stop()
        .expect("AVFoundation camera session should stop cleanly");
    microphone
        .stop()
        .expect("CoreAudio microphone should stop cleanly");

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
        "MACOS_MEDIA_CLOCK_SYNC_OK camera_ns={video_timestamp_ns} audio_ns={audio_timestamp_ns} skew_ms={}",
        skew_ns / 1_000_000
    );
}
