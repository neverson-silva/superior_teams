#![cfg(target_os = "macos")]

use std::time::{Duration, Instant};

use superiorteams_media_core::frame::{FrameRotation, FrameTransform};
use superiorteams_media_platform::{MacCameraCapture, MacCameraDeviceInfo, discover_cameras};
#[path = "support.rs"]
#[allow(dead_code)]
mod support;

const TEST_CHILD_MARKER: &str = "SUPERIORTEAMS_CAMERA_FRAME_TRANSFORM_TEST_CHILD";
const MIN_FRAMES_PER_CAMERA: usize = 3;
const EXPECTED_NATIVE_TRANSFORM: FrameTransform = FrameTransform {
    rotation: FrameRotation::Degrees0,
    mirrored: false,
};

#[test]
#[ignore = "requires an authorized external camera; captures metadata only"]
fn camera_frames_report_applied_orientation_mirroring_and_metadata() {
    if support::is_supervised_test_child(TEST_CHILD_MARKER) {
        run_camera_frame_transform_assertions();
    } else {
        support::run_ignored_hardware_test_with_timeout(
            "camera_frames_report_applied_orientation_mirroring_and_metadata",
            TEST_CHILD_MARKER,
            Duration::from_secs(45),
        );
    }
}

fn run_camera_frame_transform_assertions() {
    let cameras = support::retry_device(
        "AVFoundation external camera inventory",
        || {
            let cameras = discover_cameras().map_err(|error| error.to_string())?;
            if cameras
                .iter()
                .any(|camera| camera.connected && camera.external)
            {
                Ok(cameras)
            } else {
                Err("no connected external camera is available".to_owned())
            }
        },
        |_| true,
    )
    .expect("connect the external camera; inventory retries for five seconds");

    eprintln!(
        "camera inventory connected={} external={} suspended={} busy={} format_profiles={}",
        cameras.iter().filter(|camera| camera.connected).count(),
        cameras
            .iter()
            .filter(|camera| camera.connected && camera.external)
            .count(),
        cameras
            .iter()
            .filter(|camera| camera.connected && camera.suspended)
            .count(),
        cameras
            .iter()
            .filter(|camera| camera.connected && camera.in_use_by_another_application)
            .count(),
        cameras
            .iter()
            .filter(|camera| camera.connected && !camera.formats.is_empty())
            .count(),
    );

    let external = cameras
        .iter()
        .filter(|camera| camera.connected && camera.external)
        .cloned()
        .collect::<Vec<_>>();

    let verified_external = capture_and_verify_category("external", &external);
    assert!(
        verified_external > 0,
        "at least one connected external camera must deliver metadata-bearing frames"
    );
}

fn capture_and_verify_category(category: &str, candidates: &[MacCameraDeviceInfo]) -> usize {
    let mut failures = Vec::new();
    let mut verified = 0;
    for (index, camera) in candidates.iter().enumerate() {
        match capture_and_verify_one(category, index, camera) {
            Ok(()) => verified += 1,
            Err(error) => {
                eprintln!("camera metadata unavailable: {error}");
                failures.push(error);
            }
        }
    }
    if verified == 0 {
        panic!(
            "no {category} camera delivered frames with orientation metadata: {}",
            failures.join("; ")
        );
    }
    verified
}

fn capture_and_verify_one(
    category: &str,
    index: usize,
    camera: &MacCameraDeviceInfo,
) -> Result<(), String> {
    let mut capture = MacCameraCapture::start_with_unique_id(camera.unique_id.clone(), 4)
        .map_err(|error| format!("{category} camera {index} start failed: {error}"))?;
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut frames = Vec::with_capacity(MIN_FRAMES_PER_CAMERA);
    while frames.len() < MIN_FRAMES_PER_CAMERA && Instant::now() < deadline {
        if let Some(frame) = capture.try_next_frame() {
            frames.push(frame);
        } else {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    if frames.len() < MIN_FRAMES_PER_CAMERA {
        let _ = capture.stop();
        return Err(format!(
            "{category} camera {index} delivered only {} frames",
            frames.len()
        ));
    }

    let metrics = capture.metrics();
    let mut previous_sequence = None;
    let mut previous_timestamp = None;
    for frame in &frames {
        let metadata = frame.metadata();
        if frame.frame_transform() != Some(EXPECTED_NATIVE_TRANSFORM) {
            let _ = capture.stop();
            return Err(format!(
                "{category} camera {index} frame {} reported transform {:?}",
                metadata.sequence,
                frame.frame_transform()
            ));
        }
        if metadata.format.width == 0
            || metadata.format.height == 0
            || metadata.format.planes.is_empty()
            || metadata.format.bit_depth == 0
            || metadata.timestamp_ns == 0
        {
            let _ = capture.stop();
            return Err(format!(
                "{category} camera {index} frame {} had incomplete format/timestamp metadata",
                metadata.sequence
            ));
        }
        if previous_sequence.is_some_and(|previous| metadata.sequence <= previous)
            || previous_timestamp.is_some_and(|previous| metadata.timestamp_ns <= previous)
        {
            let _ = capture.stop();
            return Err(format!(
                "{category} camera {index} frame sequence/timestamps were not monotonic"
            ));
        }
        previous_sequence = Some(metadata.sequence);
        previous_timestamp = Some(metadata.timestamp_ns);
    }

    if metrics.frame_transform != Some(EXPECTED_NATIVE_TRANSFORM)
        || metrics.frames_received < frames.len() as u64
    {
        let _ = capture.stop();
        return Err(format!(
            "{category} camera {index} session metrics did not match frame metadata"
        ));
    }

    let first = frames[0].metadata();
    let colorimetry = first.format.colorimetry;
    capture
        .stop()
        .map_err(|error| format!("{category} camera {index} stop failed: {error}"))?;
    eprintln!(
        "camera metadata category={category} index={index} frames={} format={}x{} {:?}/{}bit color={colorimetry:?} transform={:?} timestamp_ns={}..{}",
        frames.len(),
        first.format.width,
        first.format.height,
        first.format.pixel_format,
        first.format.bit_depth,
        frames[0].frame_transform(),
        frames.first().unwrap().metadata().timestamp_ns,
        frames.last().unwrap().metadata().timestamp_ns,
    );
    Ok(())
}
