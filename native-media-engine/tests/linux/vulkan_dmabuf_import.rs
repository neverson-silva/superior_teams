#![cfg(target_os = "linux")]

use std::sync::Arc;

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
