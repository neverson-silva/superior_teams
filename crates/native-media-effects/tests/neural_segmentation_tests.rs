//! Cross-platform pure-Rust neural person segmentation tests (`tract-onnx`).
//!
//! Runs identically on macOS, Windows, and Linux and verifies that the exact
//! neural segmentation implementation used on Windows/Linux is physically
//! exercised and validated on macOS.

use std::sync::Arc;
use std::time::Instant;

#[cfg(debug_assertions)]
use native_media_effects::adapters::outbound::video::neural_segmentation::inspect_input;
use native_media_effects::adapters::outbound::video::neural_segmentation::{
    SelfieModelVariant, TractNeuralSegmenter,
};
use native_media_effects::adapters::outbound::video::wgpu_compositor::WgpuVideoCompositor;
use native_media_effects::application::pipelines::video::{
    SharedVideoState, VideoPipelineOrchestrator,
};
use native_media_effects::application::ports::outbound::PersonSegmentationPort;
use native_media_effects::{
    BackgroundMode, BlurIntensity, ComputeControlPort, ComputePreference, EffectsError,
    HardwareBackend, NativeMediaEffects, QualityProfile, VideoControlPort,
};
use superiorteams_media_core::clock::TimestampClockDomain;
use superiorteams_media_core::frame::{
    Colorimetry, PixelFormat, VideoFormat, VideoFrame, VideoFrameMetadata, VideoPlaneLayout,
};
use superiorteams_media_core::processing::VideoProcessor;

fn make_rgba_or_bgra(
    pixel_format: PixelFormat,
    w: u32,
    h: u32,
    pad_bytes: usize,
    seq: u64,
) -> VideoFrame {
    let stride = (w as usize) * 4 + pad_bytes;
    let mut data = vec![0u8; stride * h as usize];
    for y in 0..h as usize {
        for x in 0..w as usize {
            let off = y * stride + x * 4;
            let dx = (x as f32 - w as f32 * 0.5) / (w as f32 * 0.25);
            let dy = (y as f32 - h as f32 * 0.55) / (h as f32 * 0.35);
            let (r, g, b) = if dx * dx + dy * dy <= 0.6 {
                (215u8, 175u8, 145u8)
            } else {
                let c = if (x / 8 + y / 8) % 2 == 0 { 220 } else { 40 };
                (c, c, c)
            };
            if pixel_format == PixelFormat::Bgra8 {
                data[off] = b;
                data[off + 1] = g;
                data[off + 2] = r;
            } else {
                data[off] = r;
                data[off + 1] = g;
                data[off + 2] = b;
            }
            data[off + 3] = 255;
        }
    }
    let format = VideoFormat {
        pixel_format,
        width: w,
        height: h,
        planes: vec![VideoPlaneLayout {
            offset: Some(0),
            row_stride: stride,
            rows: h as usize,
        }],
        colorimetry: Colorimetry::default(),
        bit_depth: 8,
    };
    let meta = VideoFrameMetadata {
        sequence: seq,
        timestamp_ns: seq * 33_333_333,
        clock_domain: TimestampClockDomain::SystemMonotonic,
        format,
    };
    VideoFrame::from_cpu(meta, Arc::from(data)).unwrap()
}

fn make_nv12(w: u32, h: u32) -> VideoFrame {
    let y_size = (w * h) as usize;
    let uv_size = (w * h.div_ceil(2)) as usize;
    let mut bytes = vec![128u8; y_size + uv_size];
    for row in 0..h as usize {
        for col in 0..w as usize {
            bytes[row * w as usize + col] = if (col / 16 + row / 16) % 2 == 0 {
                190
            } else {
                60
            };
        }
    }
    let format = VideoFormat {
        pixel_format: PixelFormat::Nv12,
        width: w,
        height: h,
        planes: vec![
            VideoPlaneLayout {
                offset: Some(0),
                row_stride: w as usize,
                rows: h as usize,
            },
            VideoPlaneLayout {
                offset: Some(y_size),
                row_stride: w as usize,
                rows: h.div_ceil(2) as usize,
            },
        ],
        colorimetry: Colorimetry::default(),
        bit_depth: 8,
    };
    let meta = VideoFrameMetadata {
        sequence: 1,
        timestamp_ns: 1_000_000,
        clock_domain: TimestampClockDomain::SystemMonotonic,
        format,
    };
    VideoFrame::from_cpu(meta, Arc::from(bytes)).unwrap()
}

#[cfg(debug_assertions)]
fn make_solid_rgba(w: u32, h: u32, color: [u8; 4]) -> VideoFrame {
    let mut bytes = Vec::with_capacity(w as usize * h as usize * 4);
    for _ in 0..(w as usize * h as usize) {
        bytes.extend_from_slice(&color);
    }
    VideoFrame::from_cpu(
        VideoFrameMetadata {
            sequence: 3,
            timestamp_ns: 3_000_000,
            clock_domain: TimestampClockDomain::SystemMonotonic,
            format: VideoFormat {
                pixel_format: PixelFormat::Rgba8,
                width: w,
                height: h,
                planes: vec![VideoPlaneLayout {
                    offset: Some(0),
                    row_stride: w as usize * 4,
                    rows: h as usize,
                }],
                colorimetry: Colorimetry::default(),
                bit_depth: 8,
            },
        },
        Arc::from(bytes),
    )
    .unwrap()
}

#[test]
#[cfg(debug_assertions)]
fn model_preprocessing_stretches_the_complete_frame_without_padding() {
    let frame = make_solid_rgba(4, 2, [192, 64, 32, 255]);

    for variant in [SelfieModelVariant::Square, SelfieModelVariant::Landscape] {
        let input = inspect_input(&frame, variant).expect("debug model input");
        let (width, height) = variant.dims();
        assert_eq!(input.dimensions(), (width as u32, height as u32));
        for (x, y) in [(0, 0), (input.width() / 2, 0), (0, input.height() - 1)] {
            let pixel = input.get_pixel(x, y).0;
            assert_eq!(pixel, [192, 64, 32], "padding found in {variant:?} input");
        }
    }
}

fn make_gray8(w: u32, h: u32, pad_bytes: usize) -> VideoFrame {
    let stride = w as usize + pad_bytes;
    let mut bytes = vec![120u8; stride * h as usize];
    for y in 0..h as usize {
        for x in 0..w as usize {
            bytes[y * stride + x] = ((x + y) % 256) as u8;
        }
    }
    let format = VideoFormat {
        pixel_format: PixelFormat::Gray8,
        width: w,
        height: h,
        planes: vec![VideoPlaneLayout {
            offset: Some(0),
            row_stride: stride,
            rows: h as usize,
        }],
        colorimetry: Colorimetry::default(),
        bit_depth: 8,
    };
    let meta = VideoFrameMetadata {
        sequence: 2,
        timestamp_ns: 2_000_000,
        clock_domain: TimestampClockDomain::SystemMonotonic,
        format,
    };
    VideoFrame::from_cpu(meta, Arc::from(bytes)).unwrap()
}

#[test]
fn tract_neural_segmenter_runs_both_models_and_supports_all_formats() {
    let mut sq = TractNeuralSegmenter::with_variant(SelfieModelVariant::Square)
        .expect("square ONNX model must load");
    let mut ls = TractNeuralSegmenter::with_variant(SelfieModelVariant::Landscape)
        .expect("landscape ONNX model must load");

    assert!(matches!(
        sq.backend(),
        HardwareBackend::CpuSimd | HardwareBackend::CpuScalar
    ));

    let rgba = make_rgba_or_bgra(PixelFormat::Rgba8, 320, 180, 16, 1);
    let bgra = make_rgba_or_bgra(PixelFormat::Bgra8, 320, 180, 0, 1);

    let t0 = Instant::now();
    let mask_rgba = sq.segment(&rgba).expect("RGBA square inference");
    let cold_ms = t0.elapsed().as_millis();

    let t1 = Instant::now();
    let mask_bgra = sq.segment(&bgra).expect("BGRA square inference");
    let warm_us = t1.elapsed().as_micros();

    assert_eq!((mask_rgba.width, mask_rgba.height), (256, 256));
    assert_eq!(mask_rgba.data.len(), 256 * 256);
    // BGRA->RGB channel swap must produce the exact same segmentation mask as RGBA.
    assert_eq!(
        mask_rgba.data, mask_bgra.data,
        "BGRA and RGBA frames of identical content must yield identical neural masks"
    );
    assert_eq!(sq.inferences_completed(), 2);

    let t2 = Instant::now();
    let mask_ls = ls.segment(&bgra).expect("BGRA landscape inference");
    let ls_us = t2.elapsed().as_micros();
    assert_eq!((mask_ls.width, mask_ls.height), (256, 144));
    assert_eq!(mask_ls.data.len(), 256 * 144);

    let nv12_mask = sq.segment(&make_nv12(160, 120)).expect("NV12 inference");
    assert_eq!((nv12_mask.width, nv12_mask.height), (256, 256));

    let gray_mask = sq
        .segment(&make_gray8(120, 90, 8))
        .expect("Gray8 inference");
    assert_eq!((gray_mask.width, gray_mask.height), (256, 256));

    eprintln!(
        "[NEURAL SEG] Square(256x256) cold={cold_ms}ms warm={warm_us}us | Landscape(256x144)={ls_us}us"
    );
}

#[test]
fn adaptive_quality_and_aspect_select_appropriate_onnx_variant() {
    let mut seg = TractNeuralSegmenter::new().expect("default neural segmenter");
    assert_eq!(seg.select_variant(1280, 720), SelfieModelVariant::Square);
    seg.set_quality(QualityProfile::Low);
    assert_eq!(seg.select_variant(1280, 720), SelfieModelVariant::Landscape);
    // Portrait frames preserve vertical 256px resolution even on Low quality.
    assert_eq!(seg.select_variant(720, 1280), SelfieModelVariant::Square);
    seg.set_quality(QualityProfile::High);
    assert_eq!(seg.select_variant(1280, 720), SelfieModelVariant::Square);
}

#[test]
fn unified_sdk_uses_cross_platform_neural_segmenter_and_honors_preferences() {
    let effects = NativeMediaEffects::new().unwrap();
    let caps = effects.compute().capabilities();
    assert!(caps.compiled_features.contains(&"tract-onnx"));
    assert!(caps.compiled_features.contains(&"neural-segmentation"));

    effects
        .video()
        .set_background_blur(BlurIntensity::High)
        .unwrap();
    let mut proc = effects.create_video_pipeline().unwrap();
    let frame = make_rgba_or_bgra(PixelFormat::Bgra8, 320, 180, 0, 1);
    proc.warmup(&frame);
    let out = proc.process(frame).unwrap();
    assert_eq!(out.metadata().format.width, 320);

    // Unavailable explicit backend fails cleanly when fallback is disabled.
    let strict_err = NativeMediaEffects::builder()
        .compute_preference(ComputePreference::Require(HardwareBackend::Cuda))
        .fallback_enabled(false)
        .build()
        .unwrap()
        .create_video_pipeline();
    assert!(matches!(
        strict_err,
        Err(EffectsError::BackendUnavailable(_))
    ));
}

#[test]
fn neural_segmenter_and_wgpu_compositor_execute_end_to_end() {
    let shared = Arc::new(SharedVideoState::default());
    shared.config.lock().unwrap().background = BackgroundMode::Blur(BlurIntensity::Medium);
    let seg = TractNeuralSegmenter::new().unwrap();
    let comp = WgpuVideoCompositor::new();
    let mut orch = VideoPipelineOrchestrator::new(Box::new(seg), Box::new(comp), shared);

    let out = orch
        .process_frame(make_rgba_or_bgra(PixelFormat::Rgba8, 160, 120, 0, 1))
        .unwrap();
    assert_eq!(out.metadata().format.width, 160);
    assert_eq!(out.metadata().format.height, 120);
}
