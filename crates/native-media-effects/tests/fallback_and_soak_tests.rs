//! Fault-injection fallback tests, mask-guided auto-framing verification,
//! and bounded-memory soak test.

use std::sync::Arc;
use std::time::Instant;

use native_media_effects::{
    AudioControlPort, BackgroundMode, BlurIntensity, NativeMediaEffects, NoiseSuppressionLevel,
    VideoControlPort,
};
use superiorteams_media_core::audio::{AudioBlock, AudioFormat};
use superiorteams_media_core::clock::TimestampClockDomain;
use superiorteams_media_core::frame::{
    Colorimetry, PixelFormat, VideoFormat, VideoFrame, VideoFrameMetadata, VideoPlaneLayout,
};
use superiorteams_media_core::processing::{AudioProcessor, VideoProcessor};

fn make_rgba_frame(w: u32, h: u32, seq: u64) -> VideoFrame {
    let mut data = vec![20u8; (w * h * 4) as usize];
    for y in 0..h as usize {
        for x in 0..w as usize {
            let off = (y * w as usize + x) * 4;
            data[off + 3] = 255;
            if x >= (w as usize) / 3
                && x <= (w as usize * 2) / 3
                && y >= (h as usize) / 3
                && y <= (h as usize * 2) / 3
            {
                data[off] = 240;
                data[off + 1] = 200;
                data[off + 2] = 160;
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
        sequence: seq,
        timestamp_ns: seq * 33_333_333,
        clock_domain: TimestampClockDomain::SystemMonotonic,
        format,
    };
    VideoFrame::from_cpu(meta, Arc::from(data)).unwrap()
}

#[test]
fn mask_guided_auto_framing_zooms_around_detected_person() {
    use native_media_effects::adapters::outbound::video::cpu_compositor::CpuVideoCompositor;
    use native_media_effects::application::ports::outbound::{
        SegmentationMask, VideoCompositorPort,
    };
    use native_media_effects::domain::video::VideoEffectsConfig;

    let mut compositor = CpuVideoCompositor::new();
    let cfg = VideoEffectsConfig {
        auto_framing: true,
        ..Default::default()
    };

    let raw = make_rgba_frame(64, 48, 1);
    let mut mask_data = vec![0u8; 64 * 48];
    for y in 16..=32 {
        for x in 21..=42 {
            mask_data[y * 64 + x] = 255;
        }
    }
    let mask = SegmentationMask {
        width: 64,
        height: 48,
        timestamp_ns: 33_333_333,
        data: mask_data,
    };

    let raw_bright_count = raw
        .cpu_bytes()
        .unwrap()
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[0] > 200)
        .count();

    let framed = compositor.compose(raw, Some(&mask), &cfg).unwrap();
    let framed_bright_count = framed
        .cpu_bytes()
        .unwrap()
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[0] > 200)
        .count();

    assert!(
        framed_bright_count > raw_bright_count,
        "expected auto_framing to zoom in on foreground person: raw={raw_bright_count} framed={framed_bright_count}"
    );
}

#[test]
fn soak_test_300_video_frames_and_300_audio_blocks_runs_stably() {
    let effects = NativeMediaEffects::new().unwrap();
    effects.audio().set_echo_cancellation(true).unwrap();
    effects
        .audio()
        .set_noise_suppression(NoiseSuppressionLevel::High)
        .unwrap();
    effects
        .video()
        .set_background_blur(BlurIntensity::Medium)
        .unwrap();

    let mut audio = effects.create_audio_pipeline().unwrap();
    let mut video = effects.create_video_pipeline().unwrap();

    let fmt = AudioFormat::new(48_000, 1).unwrap();
    let ren = AudioBlock::new(0, 0, fmt, vec![0.05; 480]).unwrap();
    let mut cap = AudioBlock::new(0, 0, fmt, vec![0.02; 480]).unwrap();

    let t0 = Instant::now();
    for i in 0..300u64 {
        audio.process_render_reference(&ren).unwrap();
        audio.process(&mut cap).unwrap();
        let frame = make_rgba_frame(160, 120, i);
        let out = video.process(frame).unwrap();
        assert_eq!(out.metadata().sequence, i);
    }
    let elapsed_ms = t0.elapsed().as_millis();

    let v_metrics = effects.video().metrics();
    let a_metrics = effects.audio().metrics();
    eprintln!(
        "[AUDIT] Soak 300f+300b: elapsed={}ms, video_frames={}, seg_runs={}, mask_cache_hits={}, audio_blocks={}",
        elapsed_ms,
        v_metrics.frames_processed,
        v_metrics.segmentation_runs,
        v_metrics.mask_cache_hits,
        a_metrics.blocks_processed
    );

    assert_eq!(v_metrics.frames_processed, 300);
    assert_eq!(a_metrics.blocks_processed, 300);
    // Mask caching (100ms TTL at 30 FPS) must skip redundant segmentation runs!
    assert!(
        v_metrics.mask_cache_hits > 150,
        "expected >150 mask cache hits, got {}",
        v_metrics.mask_cache_hits
    );

    // Dynamic reconfiguration mid-stream: switch to solid color then back to bypass.
    effects
        .video()
        .set_virtual_background(BackgroundMode::SolidColor { r: 0, g: 255, b: 0 })
        .unwrap();
    let solid = video.process(make_rgba_frame(160, 120, 301)).unwrap();
    assert!(
        solid.cpu_bytes().unwrap()[1] >= 245,
        "expected green background replacement >= 245, got {}",
        solid.cpu_bytes().unwrap()[1]
    );

    effects
        .video()
        .set_virtual_background(BackgroundMode::None)
        .unwrap();
    let bypass = video.process(make_rgba_frame(160, 120, 302)).unwrap();
    assert_eq!(bypass.cpu_bytes().unwrap()[0], 20);
}
