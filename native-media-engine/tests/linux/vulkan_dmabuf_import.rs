#![cfg(target_os = "linux")]

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use superiorteams_media_application::services::video::VideoService;
use superiorteams_media_core::frame::{
    Colorimetry, PixelFormat, VideoFormat, VideoFrame, VideoFrameMetadata, VideoPlaneLayout,
};
use superiorteams_media_platform::LinuxVulkanDmaBufImporter;

#[test]
fn video_service_routes_native_import_to_the_linux_port_adapter() {
    let format = VideoFormat {
        pixel_format: PixelFormat::Bgra8,
        width: 1,
        height: 1,
        planes: vec![VideoPlaneLayout {
            offset: Some(0),
            row_stride: 4,
            rows: 1,
        }],
        colorimetry: Colorimetry::default(),
        bit_depth: 8,
    };
    let frame = VideoFrame::from_cpu(
        VideoFrameMetadata {
            sequence: 0,
            timestamp_ns: 0,
            clock_domain: superiorteams_media_core::clock::TimestampClockDomain::Unknown,
            format,
        },
        Arc::from([0_u8; 4]),
    )
    .unwrap();
    let service = VideoService::new((), (), (), ());

    let error = service
        .import_native_frame(&LinuxVulkanDmaBufImporter::default(), &frame)
        .err()
        .expect("CPU-backed frames must be rejected before Vulkan initialization");

    assert_eq!(error, "CPU-backed VideoFrame has no DMA-BUF to import");
}

#[test]
fn native_processing_rejects_cpu_frames_before_opening_vulkan() {
    let frame = cpu_bgra_frame();
    let service = VideoService::new((), (), (), ());

    let error = service
        .submit_native_processing(&LinuxVulkanDmaBufImporter::default(), &frame)
        .err()
        .expect("CPU-backed frames must take the measured upload path");

    assert_eq!(
        error,
        "Vulkan DMA-BUF compute currently requires YUYV, got Bgra8"
    );
}

#[test]
fn submitted_resources_are_released_only_after_queue_idle_is_confirmed() {
    struct DropMarker(Arc<AtomicUsize>);

    impl Drop for DropMarker {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    let drops = Arc::new(AtomicUsize::new(0));
    let wait_calls = Arc::new(AtomicUsize::new(0));
    let result = superiorteams_media_platform::vulkan_dmabuf_test_support::release_after_queue_idle(
        || {
            wait_calls.fetch_add(1, Ordering::SeqCst);
            Ok::<(), &'static str>(())
        },
        DropMarker(Arc::clone(&drops)),
    );

    assert!(result.is_ok());
    assert_eq!(wait_calls.load(Ordering::SeqCst), 1);
    assert_eq!(drops.load(Ordering::SeqCst), 1);
}

#[test]
fn in_flight_resources_are_retained_until_a_later_queue_idle_confirmation() {
    struct DropMarker(Arc<AtomicUsize>);

    impl Drop for DropMarker {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    let drops = Arc::new(AtomicUsize::new(0));
    let result = superiorteams_media_platform::vulkan_dmabuf_test_support::release_after_queue_idle(
        || Err::<(), _>("queue busy"),
        DropMarker(Arc::clone(&drops)),
    );
    let (error, in_flight) = result.expect_err("resources must return to the quarantine owner");
    assert_eq!(error, "queue busy");
    assert_eq!(drops.load(Ordering::SeqCst), 0);

    let result = superiorteams_media_platform::vulkan_dmabuf_test_support::release_after_queue_idle(
        || Ok::<(), &'static str>(()),
        in_flight,
    );

    assert!(result.is_ok());
    assert_eq!(drops.load(Ordering::SeqCst), 1);
}

fn cpu_bgra_frame() -> superiorteams_media_core::frame::VideoFrame {
    let format = VideoFormat {
        pixel_format: PixelFormat::Bgra8,
        width: 1,
        height: 1,
        planes: vec![VideoPlaneLayout {
            offset: Some(0),
            row_stride: 4,
            rows: 1,
        }],
        colorimetry: Colorimetry::default(),
        bit_depth: 8,
    };
    VideoFrame::from_cpu(
        VideoFrameMetadata {
            sequence: 0,
            timestamp_ns: 0,
            clock_domain: superiorteams_media_core::clock::TimestampClockDomain::Unknown,
            format,
        },
        Arc::from([0_u8; 4]),
    )
    .unwrap()
}
