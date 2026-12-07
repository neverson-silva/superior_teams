#![cfg(target_os = "linux")]

use std::sync::Arc;

use superiorteams_media_engine::{
    LinuxVulkanCompositionRect, LinuxVulkanCompositionTile, MediaEngine,
    core::frame::{
        ColorPrimaries, ColorRange, Colorimetry, MatrixCoefficients, PixelFormat, TransferFunction,
        VideoFormat, VideoFrame, VideoFrameMetadata, VideoPlaneLayout,
    },
};

fn nv12_solid_frame(sequence: u64, timestamp_ns: u64, y_value: u8) -> VideoFrame {
    VideoFrame::from_cpu(
        VideoFrameMetadata {
            sequence,
            timestamp_ns,
            clock_domain: superiorteams_media_core::clock::TimestampClockDomain::SystemMonotonic,
            format: VideoFormat {
                pixel_format: PixelFormat::Nv12,
                width: 2,
                height: 2,
                planes: vec![
                    VideoPlaneLayout {
                        offset: Some(0),
                        row_stride: 2,
                        rows: 2,
                    },
                    VideoPlaneLayout {
                        offset: Some(4),
                        row_stride: 2,
                        rows: 1,
                    },
                ],
                colorimetry: Colorimetry {
                    primaries: ColorPrimaries::Bt709,
                    transfer: TransferFunction::Bt709,
                    matrix: MatrixCoefficients::Bt709,
                    range: ColorRange::Limited,
                },
                bit_depth: 8,
            },
        },
        Arc::<[u8]>::from([y_value, y_value, y_value, y_value, 128, 128]),
    )
    .expect("synthetic NV12 frame should be valid")
}

#[test]
#[ignore = "requires an interactive Linux host with a hardware Vulkan adapter"]
fn vulkan_composes_timestamp_aligned_nv12_sources_and_counts_copies() {
    let engine = MediaEngine::for_host();
    let processor = engine
        .video()
        .open_processor()
        .expect("hardware Vulkan video processor should initialize");
    let tiles = vec![
        LinuxVulkanCompositionTile {
            frame: nv12_solid_frame(10, 1_000, 16),
            destination: LinuxVulkanCompositionRect {
                x: 0,
                y: 0,
                width: 2,
                height: 2,
            },
        },
        LinuxVulkanCompositionTile {
            frame: nv12_solid_frame(11, 2_000, 235),
            destination: LinuxVulkanCompositionRect {
                x: 2,
                y: 0,
                width: 2,
                height: 2,
            },
        },
    ];
    let submission = engine
        .video()
        .compose(&processor, 4, 2, tiles)
        .expect("Vulkan composition should return one BGRA frame");

    assert_eq!(submission.frame.metadata().sequence, 11);
    assert_eq!(submission.frame.metadata().timestamp_ns, 2_000);
    assert_eq!(
        submission.frame.metadata().format.pixel_format,
        PixelFormat::Bgra8
    );
    assert_eq!(submission.frame.metadata().format.width, 4);
    assert_eq!(submission.frame.metadata().format.height, 2);
    let pixels = submission
        .frame
        .cpu_bytes()
        .expect("composition output should expose the explicit readback");
    for row in 0..2 {
        let row = &pixels[row * 16..(row + 1) * 16];
        assert_eq!(&row[..8], &[0, 0, 0, 255, 0, 0, 0, 255]);
        assert_eq!(&row[8..], &[255, 255, 255, 255, 255, 255, 255, 255]);
    }

    assert_eq!(submission.metrics.tiles_composed, 2);
    assert_eq!(submission.metrics.timestamp_skew_ns, 1_000);
    assert_eq!(submission.metrics.source_bytes_read, 12);
    assert_eq!(submission.metrics.row_pack_bytes_copied, 12);
    assert_eq!(submission.metrics.upload_bytes, 16);
    assert_eq!(submission.metrics.readback_bytes, 32);
    assert_eq!(submission.metrics.compute_dispatches, 1);
    assert_eq!(
        submission.metrics.source_tiles_retained_through_completion,
        2
    );
    assert!(!submission.metrics.adapter_name.is_empty());

    let stale_tiles = vec![
        LinuxVulkanCompositionTile {
            frame: nv12_solid_frame(12, 0, 16),
            destination: LinuxVulkanCompositionRect {
                x: 0,
                y: 0,
                width: 2,
                height: 2,
            },
        },
        LinuxVulkanCompositionTile {
            frame: nv12_solid_frame(13, 100_000_000, 235),
            destination: LinuxVulkanCompositionRect {
                x: 2,
                y: 0,
                width: 2,
                height: 2,
            },
        },
    ];
    let error = match processor.compose_video_with_max_timestamp_skew(4, 2, stale_tiles, 10_000_000)
    {
        Ok(_) => panic!("out-of-sync source frames should not be silently combined"),
        Err(error) => error,
    };
    assert!(error.contains("timestamp"));
}
