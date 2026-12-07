#![cfg(target_os = "macos")]

use std::time::{Duration, Instant};

use superiorteams_media_platform::{
    MacCameraCapture, MacCameraCaptureError, MacMetalCompositionRect, MacMetalCompositionTile,
    MacMetalFrameImporter, MacMetalVideoProcessor, MacMetalYuvConversion,
};
#[path = "support.rs"]
mod support;

#[test]
fn metal_compositor_places_synthetic_nv12_tiles_and_clears_uncovered_pixels() {
    let processor =
        MacMetalVideoProcessor::new().expect("the Mac test host must expose a system Metal device");
    let report = processor
        .synthetic_nv12_composition_diagnostic()
        .expect("Metal should convert, clear and compose two synthetic NV12 tiles");

    assert_eq!((report.width, report.height), (6, 2));
    assert_eq!((report.tiles, report.gpu_blits), (2, 0));
    assert_eq!(report.adapter_cpu_copy_bytes, 0);
    assert!(
        report.left_white_bgra[..3]
            .iter()
            .all(|channel| *channel >= 254)
    );
    assert!(report.left_white_bgra[3] >= 254);
    assert!(
        report.uncovered_black_bgra[..3]
            .iter()
            .all(|channel| *channel <= 1)
    );
    assert!(report.uncovered_black_bgra[3] >= 254);
    assert!(
        report.right_gray_bgra[..3]
            .iter()
            .all(|channel| (124..=130).contains(channel))
    );
    assert!(report.right_gray_bgra[3] >= 254);
}

#[test]
fn metal_compositor_rejects_an_empty_layout() {
    let processor =
        MacMetalVideoProcessor::new().expect("the Mac test host must expose a system Metal device");
    let error = match processor.submit_yuv420_composition(640, 360, Vec::new()) {
        Err(error) => error,
        Ok(_) => panic!("an empty layout must fail before any command buffer is submitted"),
    };

    assert!(matches!(
        error,
        superiorteams_media_platform::MacMetalVideoProcessError::EmptyComposition
    ));
    assert_eq!(processor.composition_metrics().compositions_submitted, 0);
}

#[test]
#[ignore = "requires an authorized camera producing NV12 CVPixelBuffers and a Metal device"]
fn authorized_camera_frames_compose_into_one_private_gpu_texture() {
    const CHILD_MARKER: &str = "SUPERIORTEAMS_CAMERA_METAL_COMPOSITOR_TEST_CHILD";
    if support::is_supervised_test_child(CHILD_MARKER) {
        run_camera_compositor_assertions();
    } else {
        support::run_ignored_hardware_test(
            "authorized_camera_frames_compose_into_one_private_gpu_texture",
            CHILD_MARKER,
        );
    }
}

fn run_camera_compositor_assertions() {
    let (mut capture, first_frame) = support::retry_device_until_signal(
        "AVFoundation camera frame",
        support::SignalRetryPolicy::for_device(Duration::from_secs(1)),
        || MacCameraCapture::start(0, 4),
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
            !matches!(
                error,
                MacCameraCaptureError::Queue(_)
                    | MacCameraCaptureError::CameraPermission(_)
                    | MacCameraCaptureError::EmptyDeviceId
            )
        },
    )
    .expect(
        "grant camera access and keep an NV12 camera connected; startup retries transient failures",
    );
    assert_eq!(
        first_frame.metadata().format.pixel_format,
        superiorteams_media_core::frame::PixelFormat::Nv12
    );
    let second_frame = next_frame(&capture, Duration::from_secs(8));
    let importer = MacMetalFrameImporter::new().expect("Metal import should initialize");
    let processor = MacMetalVideoProcessor::new().expect("Metal compositor should initialize");
    let first_conversion =
        MacMetalYuvConversion::resolve_colorimetry(first_frame.metadata().format.colorimetry)
            .conversion;
    let second_conversion =
        MacMetalYuvConversion::resolve_colorimetry(second_frame.metadata().format.colorimetry)
            .conversion;
    let first_import = importer
        .import_frame(&first_frame)
        .expect("first camera frame should import into Metal");
    let second_import = importer
        .import_frame(&second_frame)
        .expect("second camera frame should import into Metal");

    let submission = processor
        .submit_yuv420_composition(
            640,
            360,
            vec![
                MacMetalCompositionTile {
                    frame: first_import,
                    destination: MacMetalCompositionRect {
                        x: 0,
                        y: 0,
                        width: 320,
                        height: 360,
                    },
                    conversion: first_conversion,
                },
                MacMetalCompositionTile {
                    frame: second_import,
                    destination: MacMetalCompositionRect {
                        x: 320,
                        y: 0,
                        width: 320,
                        height: 360,
                    },
                    conversion: second_conversion,
                },
            ],
        )
        .expect("two imported camera frames should compose on the GPU");
    capture.stop().expect("camera capture should stop cleanly");
    let (output, timing) = submission
        .wait_with_timing()
        .expect("Metal should finish composition before releasing both source frames");

    assert_eq!((output.width(), output.height()), (640, 360));
    let gpu_execution_seconds = timing
        .execution_seconds
        .filter(|seconds| *seconds > 0.0)
        .expect("completed camera composition should expose Metal GPU timestamps");
    println!(
        "Metal composition GPU execution: {:.3} ms",
        gpu_execution_seconds * 1_000.0
    );
    assert_eq!(
        processor.composition_metrics(),
        superiorteams_media_platform::MacMetalCompositionMetrics {
            compositions_submitted: 1,
            tiles_submitted: 2,
            compute_dispatches_submitted: 3,
            gpu_blits_submitted: 0,
        }
    );
    assert_eq!(processor.metrics().frames_in_flight, 0);
}

fn next_frame(
    capture: &MacCameraCapture,
    timeout: Duration,
) -> superiorteams_media_core::frame::VideoFrame {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(frame) = capture.try_next_frame() {
            return frame;
        }
        assert!(
            Instant::now() < deadline,
            "AVFoundation produced no second NV12 frame"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}
