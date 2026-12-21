use std::sync::Arc;

use native_media_effects::{
    BackgroundMode, VideoEffectsConfig,
    adapters::outbound::video::cpu_compositor::CpuVideoCompositor,
    application::ports::outbound::{SegmentationMask, VideoCompositorPort},
};
use superiorteams_media_core::clock::TimestampClockDomain;
use superiorteams_media_core::frame::{
    Colorimetry, PixelFormat, VideoFormat, VideoFrame, VideoFrameMetadata, VideoPlaneLayout,
};

#[test]
fn joint_bilateral_recovers_low_confidence_shirt_pixels_without_global_expansion() {
    let (width, height) = (64_u32, 48_u32);
    let mut pixels = vec![0_u8; width as usize * height as usize * 4];
    let mut probabilities = vec![0.0_f32; width as usize * height as usize];
    for y in 8..40 {
        for x in 16..48 {
            let index = (y * width as usize + x) * 4;
            pixels[index..index + 4].copy_from_slice(&[240, 238, 232, 255]);
            probabilities[y * width as usize + x] = 0.96;
        }
    }
    // Simulate a model false negative in a small region of the same white shirt.
    for y in 23..25 {
        for x in 30..32 {
            probabilities[y * width as usize + x] = 0.0;
        }
    }
    let data = probabilities
        .iter()
        .map(|value| (value * 255.0).round() as u8)
        .collect();
    let frame = VideoFrame::from_cpu(
        VideoFrameMetadata {
            sequence: 1,
            timestamp_ns: 33_333_333,
            clock_domain: TimestampClockDomain::SystemMonotonic,
            format: VideoFormat {
                pixel_format: PixelFormat::Rgba8,
                width,
                height,
                planes: vec![VideoPlaneLayout {
                    offset: Some(0),
                    row_stride: width as usize * 4,
                    rows: height as usize,
                }],
                colorimetry: Colorimetry::default(),
                bit_depth: 8,
            },
        },
        Arc::from(pixels),
    )
    .unwrap();
    let mask = SegmentationMask {
        width,
        height,
        timestamp_ns: frame.metadata().timestamp_ns,
        data,
        probabilities: Some(probabilities),
        is_alpha_matte: false,
    };
    let config = VideoEffectsConfig {
        background: BackgroundMode::SolidColor {
            r: 0,
            g: 100,
            b: 230,
        },
        ..Default::default()
    };
    let output = CpuVideoCompositor::new()
        .compose(frame, Some(&mask), &config)
        .unwrap();
    let bytes = output.cpu_bytes().unwrap();
    let shirt_hole = (23 * width as usize + 30) * 4;
    assert!(
        bytes[shirt_hole] > 220,
        "shirt false negative was not recovered"
    );
    assert!(
        (bytes[shirt_hole + 1] as i16 - 238).abs() < 12,
        "recovered shirt color was altered"
    );
    let outside = (24 * width as usize + 13) * 4;
    assert!(bytes[outside] < 8, "foreground leaked across a color edge");
    assert!(
        (bytes[outside + 1] as i16 - 100).abs() < 8,
        "virtual background was lost outside the person"
    );
}
