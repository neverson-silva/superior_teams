use superiorteams_media_engine::LinuxVulkanVideoProcessRequest;
use superiorteams_media_engine::MediaEngine;
use superiorteams_media_engine::core::frame::{
    Colorimetry, PixelFormat, VideoFormat, VideoFrame, VideoFrameMetadata, VideoPlaneLayout,
};

#[test]
#[ignore = "requires an interactive Linux host with a hardware Vulkan adapter"]
fn vulkan_compute_converts_yuyv_to_nv12_and_counts_transfer_bytes() {
    let engine = MediaEngine::for_host();
    let processor = engine
        .video()
        .open_processor()
        .expect("hardware Vulkan video processor should initialize");
    let source = VideoFrame::from_cpu(
        VideoFrameMetadata {
            sequence: 7,
            timestamp_ns: 123_456,
            clock_domain: superiorteams_media_core::clock::TimestampClockDomain::Unknown,
            format: VideoFormat {
                pixel_format: PixelFormat::Yuyv,
                width: 4,
                height: 2,
                planes: vec![VideoPlaneLayout {
                    offset: Some(0),
                    row_stride: 8,
                    rows: 2,
                }],
                colorimetry: Colorimetry::default(),
                bit_depth: 8,
            },
        },
        vec![
            16_u8, 100, 32, 150, 48, 110, 64, 140, 80, 120, 96, 130, 112, 140, 128, 150,
        ]
        .into(),
    )
    .expect("synthetic YUYV source frame should be valid");

    let submission = engine
        .video()
        .submit_processing(&processor, LinuxVulkanVideoProcessRequest { frame: source })
        .expect("Vulkan compute should produce NV12");
    let output = submission.frame;
    assert_eq!(output.metadata().sequence, 7);
    assert_eq!(output.metadata().timestamp_ns, 123_456);
    assert_eq!(output.metadata().format.pixel_format, PixelFormat::Nv12);
    assert_eq!(
        (
            output.metadata().format.width,
            output.metadata().format.height
        ),
        (4, 2)
    );
    assert_eq!(
        output.cpu_bytes(),
        Some(&[16, 32, 48, 64, 80, 96, 112, 128, 110, 140, 125, 145][..])
    );
    assert_eq!(submission.metrics.frames_processed, 1);
    assert_eq!(submission.metrics.source_bytes_read, 16);
    assert_eq!(submission.metrics.row_pack_bytes_copied, 16);
    assert_eq!(submission.metrics.upload_bytes, 16);
    assert_eq!(submission.metrics.readback_bytes, 12);
    assert_eq!(submission.metrics.compute_dispatches, 1);
    assert_eq!(submission.metrics.adapter_backend, "Vulkan");
    assert!(!submission.metrics.adapter_name.is_empty());
}
