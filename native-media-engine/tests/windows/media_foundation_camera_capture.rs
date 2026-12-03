#![cfg(target_os = "windows")]

use std::thread;
use std::time::{Duration, Instant};

use superiorteams_media_core::capability::ResourceKind;
use superiorteams_media_platform::{
    MediaFoundationCameraCapture, MediaFoundationCameraCaptureConfig, MediaFoundationCameraFrame,
    collect_host_report,
};

#[test]
fn media_foundation_frame_resource_satisfies_cross_thread_core_contract() {
    fn assert_send_sync<T: Send + Sync>() {}

    assert_send_sync::<MediaFoundationCameraFrame>();
}

#[test]
#[ignore = "requires explicit camera permission and an available Windows camera device"]
fn media_foundation_camera_delivers_native_sample_and_stops() {
    let report = collect_host_report();
    let camera = report
        .records_for(ResourceKind::Camera)
        .find(|record| {
            record.backend == "media-foundation-camera"
                && record.facts.contains_key("symbolic_link")
        })
        .expect("passive Media Foundation inventory must provide a camera symbolic link");
    let symbolic_link = camera
        .facts
        .get("symbolic_link")
        .expect("camera symbolic link")
        .clone();

    let mut capture =
        MediaFoundationCameraCapture::start(MediaFoundationCameraCaptureConfig::new(symbolic_link))
            .expect("explicit Media Foundation camera start");

    let deadline = Instant::now() + Duration::from_secs(5);
    let frame = loop {
        if let Some(frame) = capture.try_next_frame() {
            break frame;
        }
        assert!(
            capture.metrics().callback_failure_hresult.is_none(),
            "Source Reader callback failed: {:#?}",
            capture.metrics()
        );
        assert!(
            Instant::now() < deadline,
            "camera did not deliver a frame in five seconds"
        );
        thread::sleep(Duration::from_millis(10));
    };

    assert!(
        frame.cpu_bytes().is_none(),
        "capture must retain the native IMFSample"
    );
    let sample_buffer_count = thread::spawn(move || {
        let native = frame.native_resource().expect("native frame resource");
        let media_foundation_frame = native
            .as_any()
            .downcast_ref::<MediaFoundationCameraFrame>()
            .expect("Media Foundation frame wrapper");
        media_foundation_frame
            .with_sample(|sample| unsafe { sample.GetBufferCount() })
            .expect("sample must be retrievable through the Global Interface Table")
            .expect("IMFSample buffer count")
    })
    .join()
    .expect("sample inspection thread must not panic");
    assert!(
        sample_buffer_count > 0,
        "captured IMFSample must retain at least one buffer"
    );

    capture
        .stop()
        .expect("Source Reader flush and camera shutdown");
    let metrics = capture.metrics();
    assert!(metrics.frames_received > 0);
    assert!(metrics.stopped);
    eprintln!("Windows Media Foundation camera capture metrics: {metrics:#?}");
}
