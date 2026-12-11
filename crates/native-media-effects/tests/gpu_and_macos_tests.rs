//! Real hardware verification tests on macOS:
//! - Real `wgpu` Metal WGSL compute shader execution (`--features gpu`)
//! - Real Apple Vision `VNGeneratePersonSegmentationRequest` (`--features vision`)

use std::sync::Arc;
use std::time::Instant;

use superiorteams_media_core::clock::TimestampClockDomain;
use superiorteams_media_core::frame::{
    Colorimetry, PixelFormat, VideoFormat, VideoFrame, VideoFrameMetadata, VideoPlaneLayout,
};

fn make_test_frame(w: u32, h: u32) -> VideoFrame {
    let mut data = vec![0u8; (w * h * 4) as usize];
    for y in 0..h as usize {
        for x in 0..w as usize {
            let off = (y * w as usize + x) * 4;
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
            row_stride: (w * 4) as usize,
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
fn real_wgpu_metal_compute_shader_executes_blur_and_solid_replacement_on_gpu() {
    use native_media_effects::adapters::outbound::video::cpu_segmentation::CpuHeuristicSegmenter;
    use native_media_effects::adapters::outbound::video::wgpu_compositor::WgpuVideoCompositor;
    use native_media_effects::application::ports::outbound::{
        PersonSegmentationPort, VideoCompositorPort,
    };
    use native_media_effects::domain::video::{BackgroundMode, BlurIntensity, VideoEffectsConfig};

    let mut compositor = WgpuVideoCompositor::new();
    let mut segmenter = CpuHeuristicSegmenter;
    let frame = make_test_frame(128, 96);
    let mask = segmenter.segment(&frame).unwrap();

    // 1. GPU Blur
    let blur_cfg = VideoEffectsConfig {
        background: BackgroundMode::Blur(BlurIntensity::High),
        ..Default::default()
    };
    let t0 = Instant::now();
    let blurred = compositor
        .compose(frame.clone(), Some(&mask), &blur_cfg)
        .unwrap();
    let blur_us = t0.elapsed().as_micros();
    let b_bytes = blurred.cpu_bytes().unwrap();
    // Checkerboard corner (0/255) must be averaged near ~127 by WGSL blur shader.
    assert!(
        (80..=175).contains(&b_bytes[0]),
        "GPU blur did not soften checkerboard corner: {}",
        b_bytes[0]
    );
    // Center person pixel must be preserved.
    let center = (48 * 128 + 64) * 4;
    assert_eq!(b_bytes[center], 220);

    // 2. GPU Solid Color Replacement
    let solid_cfg = VideoEffectsConfig {
        background: BackgroundMode::SolidColor {
            r: 20,
            g: 140,
            b: 250,
        },
        ..Default::default()
    };
    let solid = compositor.compose(frame, Some(&mask), &solid_cfg).unwrap();
    let s_bytes = solid.cpu_bytes().unwrap();
    assert_eq!(&s_bytes[0..3], &[20, 140, 250]);
    assert_eq!(s_bytes[center], 220);

    let diag = compositor.diagnostics();
    eprintln!(
        "[AUDIT] Real GPU Compositor: adapter='{}', api={}, hw_gpu={}, dispatches={}, cpu_fallbacks={}, blur_us={}us",
        diag.adapter_name,
        diag.backend_api,
        diag.is_hardware_gpu,
        diag.gpu_dispatches,
        diag.cpu_fallbacks,
        blur_us
    );
    assert_eq!(
        diag.gpu_dispatches, 2,
        "expected 2 real GPU shader dispatches"
    );
    assert_eq!(diag.cpu_fallbacks, 0, "expected 0 CPU fallbacks");
    #[cfg(target_os = "macos")]
    {
        assert!(diag.is_hardware_gpu, "macOS must use hardware Metal GPU");
        assert_eq!(diag.backend_api, "Metal");
    }
}

#[test]
fn studio_gpu_blur_has_zero_foreground_halo_bleed_and_replaces_virtual_image_on_gpu() {
    use native_media_effects::adapters::outbound::video::wgpu_compositor::WgpuVideoCompositor;
    use native_media_effects::application::ports::outbound::{
        SegmentationMask, VideoCompositorPort,
    };
    use native_media_effects::domain::video::{BackgroundMode, BlurIntensity, VideoEffectsConfig};

    let w = 128u32;
    let h = 96u32;
    // Harsh halo stress test: left half (person, mask=255) = bright red (255,0,0),
    // right half (background, mask=0) = deep navy (0,0,80).
    let mut data = vec![0u8; (w * h * 4) as usize];
    let mut mask_data = vec![0u8; (w * h) as usize];
    for y in 0..h as usize {
        for x in 0..w as usize {
            let off = (y * w as usize + x) * 4;
            if x < (w as usize) / 2 {
                data[off] = 255;
                data[off + 1] = 0;
                data[off + 2] = 0;
                data[off + 3] = 255;
                mask_data[y * w as usize + x] = 255;
            } else {
                data[off] = 0;
                data[off + 1] = 0;
                data[off + 2] = 80;
                data[off + 3] = 255;
                mask_data[y * w as usize + x] = 0;
            }
        }
    }
    let format = VideoFormat {
        pixel_format: PixelFormat::Rgba8,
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
        sequence: 1,
        timestamp_ns: 1_000_000,
        clock_domain: TimestampClockDomain::SystemMonotonic,
        format,
    };
    let frame = VideoFrame::from_cpu(meta, Arc::from(data)).unwrap();
    let mask = SegmentationMask {
        width: w,
        height: h,
        timestamp_ns: 1_000_000,
        data: mask_data,
    };

    let mut compositor = WgpuVideoCompositor::new();
    let blur_cfg = VideoEffectsConfig {
        background: BackgroundMode::Blur(BlurIntensity::High),
        ..Default::default()
    };
    let blurred = compositor
        .compose(frame.clone(), Some(&mask), &blur_cfg)
        .unwrap();
    let b_bytes = blurred.cpu_bytes().unwrap();

    // 3 pixels into the navy background right next to the bright red person:
    // foreground-aware Gaussian bokeh must prevent red halo bleed!
    let bg_near_edge = (48 * w as usize + (w as usize / 2 + 3)) * 4;
    assert!(
        b_bytes[bg_near_edge] <= 10,
        "halo detected! Bright red person bled into background near edge: R={}",
        b_bytes[bg_near_edge]
    );
    assert!(
        (b_bytes[bg_near_edge + 2] as i16 - 80).abs() <= 5,
        "expected pure navy background B≈80 near edge, got B={}",
        b_bytes[bg_near_edge + 2]
    );

    // GPU virtual background image replacement (aspect-fill cover on GPU, 0 CPU fallbacks).
    let mut bg_img = vec![0u8; 64 * 64 * 4];
    for px in bg_img.as_chunks_mut::<4>().0.iter_mut() {
        px[0] = 30;
        px[1] = 200;
        px[2] = 90;
        px[3] = 255;
    }
    let img_cfg = VideoEffectsConfig {
        background: BackgroundMode::ImageRgba {
            width: 64,
            height: 64,
            rgba: bg_img,
        },
        ..Default::default()
    };
    let replaced = compositor.compose(frame, Some(&mask), &img_cfg).unwrap();
    let r_bytes = replaced.cpu_bytes().unwrap();
    let bg_px = (48 * w as usize + 100) * 4;
    let fg_px = (48 * w as usize + 20) * 4;
    assert_eq!(&r_bytes[bg_px..bg_px + 3], &[30, 200, 90]);
    assert_eq!(&r_bytes[fg_px..fg_px + 3], &[255, 0, 0]);

    let diag = compositor.diagnostics();
    assert_eq!(diag.gpu_dispatches, 2);
    assert_eq!(diag.cpu_fallbacks, 0);
}

#[cfg(target_os = "macos")]
#[test]
fn real_macos_apple_vision_person_segmentation_executes_on_host() {
    use native_media_effects::adapters::outbound::platform::macos::AppleVisionSegmenter;
    use native_media_effects::application::ports::outbound::PersonSegmentationPort;
    use native_media_effects::domain::compute::HardwareBackend;

    let mut seg = AppleVisionSegmenter::new().expect("Apple Vision init");
    assert_eq!(seg.backend(), HardwareBackend::AppleVision);

    let frame = make_test_frame(320, 240);
    let t0 = Instant::now();
    let mask = seg.segment(&frame).expect("Apple Vision inference");
    let cold_ms = t0.elapsed().as_millis();

    let t1 = Instant::now();
    let mask2 = seg.segment(&frame).expect("Apple Vision warm inference");
    let warm_us = t1.elapsed().as_micros();

    eprintln!(
        "[AUDIT] Real macOS Apple Vision: mask={}x{}, inferences={}, cold_ms={}ms, warm_us={}us (Actual accelerator usage: Unknown / Apple Vision managed)",
        mask.width,
        mask.height,
        seg.inferences_completed(),
        cold_ms,
        warm_us
    );
    assert!(mask.width > 0 && mask.height > 0);
    assert_eq!(mask.data.len(), (mask.width * mask.height) as usize);
    assert_eq!(mask2.data.len(), (mask2.width * mask2.height) as usize);
    assert_eq!(seg.inferences_completed(), 2);
}
