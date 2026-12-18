#![cfg(target_os = "linux")]

use std::sync::Arc;

use native_media_effects::adapters::inbound::linux_video_frame::{
    copy_mapped_planes_to_cpu, materialize_mapped_frame_with_fallback,
};
use native_media_effects::adapters::outbound::video::cpu_compositor::CpuVideoCompositor;
use native_media_effects::adapters::outbound::video::neural_segmentation::TractNeuralSegmenter;
use native_media_effects::application::ports::outbound::{
    PersonSegmentationPort, VideoCompositorPort,
};
use native_media_effects::domain::compute::QualityProfile;
use native_media_effects::domain::video::{ColorAdjustments, VideoEffectsConfig};
use superiorteams_media_core::clock::TimestampClockDomain;
use superiorteams_media_core::frame::{
    Colorimetry, NativeFrameResource, NativeResourceKind, PixelFormat, VideoFormat, VideoFrame,
    VideoFrameMetadata, VideoPlaneLayout,
};

#[test]
fn mapped_pipewire_nv12_planes_become_owned_cpu_storage_with_stride_and_metadata() {
    let metadata = VideoFrameMetadata {
        sequence: 42,
        timestamp_ns: 123_456,
        clock_domain: TimestampClockDomain::SystemMonotonic,
        format: VideoFormat {
            pixel_format: PixelFormat::Nv12,
            width: 4,
            height: 2,
            planes: vec![
                VideoPlaneLayout {
                    offset: None,
                    row_stride: 6,
                    rows: 2,
                },
                VideoPlaneLayout {
                    offset: None,
                    row_stride: 6,
                    rows: 1,
                },
            ],
            colorimetry: Colorimetry::default(),
            bit_depth: 8,
        },
    };
    let luma = [16, 32, 48, 64, 0xEE, 0xEE, 80, 96, 112, 128, 0xEE, 0xEE];
    let chroma = [128, 128, 128, 128, 0xEE, 0xEE];
    let output = copy_mapped_planes_to_cpu(metadata.clone(), &[(&luma, 6), (&chroma, 6)])
        .expect("mapped PipeWire planes should copy");

    assert_eq!(output.metadata().sequence, metadata.sequence);
    assert_eq!(output.metadata().timestamp_ns, metadata.timestamp_ns);
    assert_eq!(output.metadata().clock_domain, metadata.clock_domain);
    assert_eq!(output.metadata().format.pixel_format, PixelFormat::Nv12);
    assert_eq!(output.metadata().format.planes[0].offset, Some(0));
    assert_eq!(output.metadata().format.planes[1].offset, Some(12));
    assert_eq!(output.metadata().format.planes[1].row_stride, 6);
    assert_eq!(
        output.cpu_bytes().unwrap(),
        &[
            16, 32, 48, 64, 0xEE, 0xEE, 80, 96, 112, 128, 0xEE, 0xEE, 128, 128, 128, 128, 0xEE,
            0xEE
        ]
    );
}

#[test]
fn mapped_plane_copy_rejects_truncated_pipewire_payload() {
    let metadata = VideoFrameMetadata {
        sequence: 1,
        timestamp_ns: 0,
        clock_domain: TimestampClockDomain::SystemMonotonic,
        format: VideoFormat {
            pixel_format: PixelFormat::Bgra8,
            width: 2,
            height: 2,
            planes: vec![VideoPlaneLayout {
                offset: None,
                row_stride: 8,
                rows: 2,
            }],
            colorimetry: Colorimetry::default(),
            bit_depth: 8,
        },
    };
    let error = copy_mapped_planes_to_cpu(metadata, &[(&[0; 15], 8)])
        .expect_err("short native payload must fail closed");
    assert!(error.to_string().contains("needs 16"));
}

#[test]
fn unmapped_native_capture_frame_uses_the_vulkan_fallback_boundary() {
    let input = VideoFrame::from_native(bgra_metadata(21), Arc::new(UnmappedCaptureFrame)).unwrap();
    let mut fallback_called = false;
    let output = materialize_mapped_frame_with_fallback(input, |frame| {
        fallback_called = true;
        assert!(frame.cpu_bytes().is_none());
        let mut metadata = frame.metadata().clone();
        metadata.format.planes[0].offset = Some(0);
        VideoFrame::from_cpu(metadata, Arc::from([1u8; 16])).map_err(|error| {
            superiorteams_media_core::processing::ProcessorError::InvalidFormat(error.to_string())
        })
    })
    .expect("an unmapped native frame should reach its Vulkan fallback");

    assert!(fallback_called);
    assert_eq!(output.metadata().sequence, 21);
    assert_eq!(output.cpu_bytes().unwrap(), &[1u8; 16]);
}

#[test]
fn unmapped_native_capture_frame_propagates_vulkan_import_failure() {
    let input = VideoFrame::from_native(bgra_metadata(22), Arc::new(UnmappedCaptureFrame)).unwrap();
    let error = materialize_mapped_frame_with_fallback(input, |_| {
        Err(
            superiorteams_media_core::processing::ProcessorError::UnsupportedFormat(
                "unsupported DMA-BUF modifier".into(),
            ),
        )
    })
    .expect_err("failed Vulkan imports must stay visible to the caller");

    assert!(error.to_string().contains("unsupported DMA-BUF modifier"));
}

#[test]
fn cpu_effects_accept_pipewire_yuyv_camera_frames() {
    let frame = make_yuyv_frame();
    let mut compositor = CpuVideoCompositor::new();
    let output = compositor
        .compose(
            frame,
            None,
            &VideoEffectsConfig {
                color: ColorAdjustments {
                    brightness: 0.1,
                    ..Default::default()
                },
                ..Default::default()
            },
        )
        .expect("YUYV should pass through the Linux effect compositor");

    assert_eq!(output.metadata().format.pixel_format, PixelFormat::Yuyv);
    assert_eq!(output.metadata().sequence, 8);
    assert_eq!(output.metadata().timestamp_ns, 800_000);
    assert!(output.cpu_bytes().unwrap().iter().any(|byte| *byte != 100));
}

#[test]
fn neural_segmentation_accepts_pipewire_yuyv_camera_frames() {
    let mut segmenter = TractNeuralSegmenter::with_quality(QualityProfile::Low)
        .expect("cross-platform selfie segmentation model should load");
    let mask = segmenter
        .segment(&make_yuyv_frame())
        .expect("YUYV input should be converted to model RGB");
    assert_eq!((mask.width, mask.height), (256, 144));
    assert_eq!(mask.data.len(), 256 * 144);
    assert_eq!(segmenter.inferences_completed(), 1);
}

fn make_yuyv_frame() -> VideoFrame {
    let width = 4;
    let height = 2;
    let data = [100u8, 128, 100, 128].repeat((width * height / 2) as usize);
    VideoFrame::from_cpu(
        VideoFrameMetadata {
            sequence: 8,
            timestamp_ns: 800_000,
            clock_domain: TimestampClockDomain::SystemMonotonic,
            format: VideoFormat {
                pixel_format: PixelFormat::Yuyv,
                width,
                height,
                planes: vec![VideoPlaneLayout {
                    offset: Some(0),
                    row_stride: (width * 2) as usize,
                    rows: height as usize,
                }],
                colorimetry: Colorimetry::default(),
                bit_depth: 8,
            },
        },
        Arc::from(data),
    )
    .unwrap()
}

fn bgra_metadata(sequence: u64) -> VideoFrameMetadata {
    VideoFrameMetadata {
        sequence,
        timestamp_ns: 0,
        clock_domain: TimestampClockDomain::SystemMonotonic,
        format: VideoFormat {
            pixel_format: PixelFormat::Bgra8,
            width: 2,
            height: 2,
            planes: vec![VideoPlaneLayout {
                offset: None,
                row_stride: 8,
                rows: 2,
            }],
            colorimetry: Colorimetry::default(),
            bit_depth: 8,
        },
    }
}

struct UnmappedCaptureFrame;

impl NativeFrameResource for UnmappedCaptureFrame {
    fn resource_kind(&self) -> NativeResourceKind {
        NativeResourceKind::Opaque
    }

    fn device_identity(&self) -> Option<&str> {
        None
    }

    fn debug_label(&self) -> &str {
        "unmapped test capture frame"
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}
