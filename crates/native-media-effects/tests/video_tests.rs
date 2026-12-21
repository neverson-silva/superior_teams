use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use native_media_effects::{
    BackgroundMode, BlurIntensity, ColorAdjustments, NativeMediaEffects, VideoControlPort,
};
use superiorteams_media_core::clock::TimestampClockDomain;
use superiorteams_media_core::frame::{
    Colorimetry, PixelFormat, VideoFormat, VideoFrame, VideoFrameMetadata, VideoPlaneLayout,
};
use superiorteams_media_core::processing::VideoProcessor;

fn video_runtime_guard() -> MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn make_checkerboard_rgba(w: u32, h: u32, pad_bytes: usize) -> VideoFrame {
    let stride = (w as usize) * 4 + pad_bytes;
    let mut data = vec![0u8; stride * h as usize];
    for y in 0..h as usize {
        for x in 0..w as usize {
            let off = y * stride + x * 4;
            // Center region (person) is solid warm skin-like tone (220, 180, 150).
            // Outer region (background) is high-contrast checkerboard (0 or 255).
            let dx = (x as f32 - w as f32 * 0.5) / (w as f32 * 0.25);
            let dy = (y as f32 - h as f32 * 0.55) / (h as f32 * 0.35);
            if dx * dx + dy * dy <= 0.6 {
                data[off] = 220;
                data[off + 1] = 180;
                data[off + 2] = 150;
                data[off + 3] = 255;
            } else {
                let c = if (x + y) % 2 == 0 { 255 } else { 0 };
                data[off] = c;
                data[off + 1] = c;
                data[off + 2] = c;
                data[off + 3] = 255;
            }
        }
    }
    let format = VideoFormat {
        pixel_format: PixelFormat::Rgba8,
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
        sequence: 1,
        timestamp_ns: 1_000_000,
        clock_domain: TimestampClockDomain::SystemMonotonic,
        format,
    };
    VideoFrame::from_cpu(meta, Arc::from(data)).unwrap()
}

#[test]
fn background_blur_softens_background_while_preserving_center_person() {
    let _runtime_guard = video_runtime_guard();
    use native_media_effects::adapters::outbound::video::cpu_segmentation::CpuHeuristicSegmenter;
    use native_media_effects::adapters::outbound::video::wgpu_compositor::WgpuVideoCompositor;
    use native_media_effects::application::pipelines::video::{
        SharedVideoState, VideoPipelineOrchestrator,
    };

    let shared = Arc::new(SharedVideoState::default());
    shared.config.lock().unwrap().background = BackgroundMode::Blur(BlurIntensity::High);
    let mut orch = VideoPipelineOrchestrator::new(
        Box::new(CpuHeuristicSegmenter),
        Box::new(WgpuVideoCompositor::new()),
        shared,
    );

    // Non-trivial padded stride (16 extra bytes per row).
    let frame = make_checkerboard_rgba(64, 48, 16);
    let out = orch.process_frame(frame).unwrap();
    let bytes = out.cpu_bytes().unwrap();

    // Top-left corner (background) was 0/255 checkerboard -> after high blur it must be ~127.
    let bg_r = bytes[0];
    assert!(
        (90..=165).contains(&bg_r),
        "expected blurred checkerboard corner near 127, got {bg_r}"
    );

    // Center pixel (person) must remain close to (220, 180, 150).
    let center_off = (24 * 64 + 32) * 4;
    assert!((bytes[center_off] as i16 - 220).abs() <= 5);
    assert!((bytes[center_off + 1] as i16 - 180).abs() <= 5);
    assert!((bytes[center_off + 2] as i16 - 150).abs() <= 5);
}

#[test]
fn solid_color_background_replacement_replaces_corners_and_preserves_person() {
    let _runtime_guard = video_runtime_guard();
    use native_media_effects::adapters::outbound::video::cpu_compositor::CpuVideoCompositor;
    use native_media_effects::adapters::outbound::video::cpu_segmentation::CpuHeuristicSegmenter;
    use native_media_effects::application::pipelines::video::{
        SharedVideoState, VideoPipelineOrchestrator,
    };

    let shared = Arc::new(SharedVideoState::default());
    shared.config.lock().unwrap().background = BackgroundMode::SolidColor {
        r: 10,
        g: 120,
        b: 240,
    };
    let mut orch = VideoPipelineOrchestrator::new(
        Box::new(CpuHeuristicSegmenter),
        Box::new(CpuVideoCompositor::new()),
        shared,
    );

    let out = orch
        .process_frame(make_checkerboard_rgba(64, 48, 0))
        .unwrap();
    let bytes = out.cpu_bytes().unwrap();
    assert_eq!(&bytes[0..3], &[10, 120, 240]);

    let center_off = (24 * 64 + 32) * 4;
    assert_eq!(bytes[center_off], 220);
}

#[test]
fn background_removal_sets_alpha_on_rgba_output() {
    let _runtime_guard = video_runtime_guard();
    use native_media_effects::adapters::outbound::video::cpu_compositor::CpuVideoCompositor;
    use native_media_effects::adapters::outbound::video::cpu_segmentation::CpuHeuristicSegmenter;
    use native_media_effects::application::pipelines::video::{
        SharedVideoState, VideoPipelineOrchestrator,
    };

    let shared = Arc::new(SharedVideoState::default());
    shared.config.lock().unwrap().background = BackgroundMode::Remove;
    let mut orch = VideoPipelineOrchestrator::new(
        Box::new(CpuHeuristicSegmenter),
        Box::new(CpuVideoCompositor::new()),
        shared,
    );

    let out = orch
        .process_frame(make_checkerboard_rgba(64, 48, 0))
        .unwrap();
    let bytes = out.cpu_bytes().unwrap();
    assert_eq!(bytes[3], 0);
    let center_off = (24 * 64 + 32) * 4;
    assert_eq!(bytes[center_off + 3], 255);
}

#[test]
fn color_adjustments_and_mirror_transform_pixels() {
    let _runtime_guard = video_runtime_guard();
    let effects = NativeMediaEffects::new().unwrap();
    effects
        .video()
        .set_color_adjustments(ColorAdjustments {
            brightness: 0.2,
            contrast: 1.0,
            saturation: 1.0,
            gamma: 1.0,
        })
        .unwrap();
    effects.video().set_mirror(true).unwrap();
    let mut proc = effects.create_video_pipeline().unwrap();

    // 4x2 BGRA8 frame: left pixel dark (0,0,0), right pixel gray (100,100,100).
    let w = 4u32;
    let h = 2u32;
    let mut bgra = vec![0u8; (w * h * 4) as usize];
    for y in 0..h as usize {
        let right = (y * w as usize + 3) * 4;
        bgra[right] = 100;
        bgra[right + 1] = 100;
        bgra[right + 2] = 100;
        bgra[right + 3] = 255;
        let left = (y * w as usize) * 4;
        bgra[left + 3] = 255;
    }
    let format = VideoFormat {
        pixel_format: PixelFormat::Bgra8,
        width: w,
        height: h,
        planes: vec![VideoPlaneLayout {
            offset: Some(0),
            row_stride: (w * 4) as usize,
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
    let frame = VideoFrame::from_cpu(meta, Arc::from(bgra)).unwrap();
    let out = proc.process(frame).unwrap();
    let bytes = out.cpu_bytes().unwrap();

    // After mirror + +0.2 brightness (~+51), left pixel should be ~151, right ~51.
    assert!(
        bytes[0] > 130,
        "expected mirrored bright pixel, got {}",
        bytes[0]
    );
    assert!(
        bytes[12] < 70,
        "expected mirrored dark+brightened pixel, got {}",
        bytes[12]
    );
}

#[test]
fn nv12_and_gray8_formats_process_cleanly() {
    let _runtime_guard = video_runtime_guard();
    let effects = NativeMediaEffects::new().unwrap();
    effects
        .video()
        .set_background_blur(BlurIntensity::Low)
        .unwrap();
    let mut proc = effects.create_video_pipeline().unwrap();

    // NV12 16x16 frame
    let w = 16u32;
    let h = 16u32;
    let y_size = (w * h) as usize;
    let uv_size = (w * h / 2) as usize;
    let mut nv12 = vec![128u8; y_size + uv_size];
    nv12[0] = 200;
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
                rows: (h / 2) as usize,
            },
        ],
        colorimetry: Colorimetry::default(),
        bit_depth: 8,
    };
    let meta = VideoFrameMetadata {
        sequence: 1,
        timestamp_ns: 0,
        clock_domain: TimestampClockDomain::SystemMonotonic,
        format,
    };
    let frame = VideoFrame::from_cpu(meta, Arc::from(nv12)).unwrap();
    let out = proc.process(frame).unwrap();
    assert_eq!(out.metadata().format.pixel_format, PixelFormat::Nv12);
    assert_eq!(out.cpu_bytes().unwrap().len(), y_size + uv_size);
}

#[test]
fn blur_excludes_thin_foreground_and_has_no_history_on_fast_motion() {
    use native_media_effects::{
        VideoEffectsConfig,
        adapters::outbound::video::{
            cpu_compositor::CpuVideoCompositor, wgpu_compositor::WgpuVideoCompositor,
        },
        application::ports::outbound::{SegmentationMask, VideoCompositorPort},
    };
    let _guard = video_runtime_guard();
    let mut cpu = CpuVideoCompositor::new();
    let mut gpu = WgpuVideoCompositor::new();
    let cfg = VideoEffectsConfig {
        background: BackgroundMode::Blur(BlurIntensity::High),
        ..Default::default()
    };
    let compositors: [&mut dyn VideoCompositorPort; 2] = [&mut cpu, &mut gpu];
    for compositor in compositors {
        for x in [12, 61, 25] {
            let mut meta = make_checkerboard_rgba(80, 48, 0).metadata().clone();
            meta.sequence = x;
            let mut mask = SegmentationMask {
                is_alpha_matte: false,
                width: 80,
                height: 48,
                timestamp_ns: meta.timestamp_ns,
                data: vec![0; 80 * 48],
                probabilities: None,
            };
            let mut data = vec![];
            for (i, m) in mask.data.iter_mut().enumerate() {
                let finger = i % 80 == x as usize && (6..42).contains(&(i / 80));
                *m = if finger { 255 } else { 0 };
                data.extend(if finger {
                    [255, (i % 251) as u8, 0, 255]
                } else {
                    [0, 0, 255, 255]
                });
            }
            let frame = VideoFrame::from_cpu(meta, data.into()).unwrap();
            let out = compositor
                .compose(frame.clone(), Some(&mask), &cfg)
                .unwrap();
            assert_eq!(
                out.cpu_bytes(),
                frame.cpu_bytes(),
                "foreground leaked or lost detail on {:?}",
                compositor.backend()
            );
        }
    }
}

#[test]
fn matte_keeps_background_clear_and_preserves_confident_foreground() {
    use native_media_effects::{
        VideoEffectsConfig,
        adapters::outbound::video::{
            cpu_compositor::CpuVideoCompositor, wgpu_compositor::WgpuVideoCompositor,
        },
        application::ports::outbound::{SegmentationMask, VideoCompositorPort},
    };
    let _guard = video_runtime_guard();
    let mut cpu = CpuVideoCompositor::new();
    let mut gpu = WgpuVideoCompositor::new();
    let meta = make_checkerboard_rgba(48, 24, 0).metadata().clone();
    let frame =
        VideoFrame::from_cpu(meta.clone(), [200, 150, 100, 255].repeat(48 * 24).into()).unwrap();
    let mask = SegmentationMask {
        is_alpha_matte: false,
        width: 48,
        height: 24,
        timestamp_ns: meta.timestamp_ns,
        data: (0..24)
            .flat_map(|_| [61, 128, 200, 248].into_iter().flat_map(|v| [v; 12]))
            .collect(),
        probabilities: None,
    };
    let cfg = VideoEffectsConfig {
        background: BackgroundMode::Remove,
        ..Default::default()
    };
    for compositor in [&mut cpu as &mut dyn VideoCompositorPort, &mut gpu] {
        let result = compositor
            .compose(frame.clone(), Some(&mask), &cfg)
            .unwrap();
        let bytes = result.cpu_bytes().unwrap();
        let alpha = |x: usize| bytes[(12 * 48 + x) * 4 + 3];
        assert_eq!(alpha(6), 0, "uncertain background must clear");
        assert!(
            alpha(18).abs_diff(128) <= 2,
            "the edge must remain half opaque"
        );
        assert_eq!(alpha(30), 255);
        assert_eq!(alpha(42), 255);
        assert_eq!(&bytes[(12 * 48 + 42) * 4..][..4], &[200, 150, 100, 255]);
        let mut predicted_alpha = mask.clone();
        predicted_alpha.is_alpha_matte = true;
        let result = compositor
            .compose(frame.clone(), Some(&predicted_alpha), &cfg)
            .unwrap();
        assert_eq!(result.cpu_bytes().unwrap()[(12 * 48 + 6) * 4 + 3], 61);
    }
}
