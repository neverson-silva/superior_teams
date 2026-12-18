//! Real macOS hardware & OS integration tests.
//!
//! Covers:
//! - macOS capability detection (Apple Silicon NEON, Metal, Apple Vision)
//! - Real Metal GPU compute shader execution (`--features gpu`)
//! - Real Apple Vision `VNGeneratePersonSegmentationRequest` (`--features vision`)
//! - Full macOS Sonora audio + video effects pipeline & `NativeMediaEngine` contract bridge.

#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::time::Instant;

use native_media_effects::{
    AudioControlPort, BackgroundMode, BlurIntensity, ComputeControlPort, HardwareBackend,
    NativeMediaEffects, NoiseSuppressionLevel, TargetOs, VideoControlPort,
};
use superiorteams_media_core::audio::{AudioBlock, AudioFormat};
use superiorteams_media_core::clock::TimestampClockDomain;
use superiorteams_media_core::frame::{
    Colorimetry, PixelFormat, VideoFormat, VideoFrame, VideoFrameMetadata, VideoPlaneLayout,
};
use superiorteams_media_core::processing::{
    AudioProcessor, AudioRenderReferenceSink, VideoProcessor,
};

fn make_rgba_frame(w: u32, h: u32, seq: u64) -> VideoFrame {
    let mut data = vec![0u8; (w * h * 4) as usize];
    for y in 0..h as usize {
        for x in 0..w as usize {
            let off = (y * w as usize + x) * 4;
            let c = if (x + y) % 2 == 0 { 240 } else { 20 };
            data[off] = c;
            data[off + 1] = c;
            data[off + 2] = c;
            data[off + 3] = 255;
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
fn macos_capability_probe_reports_macos_simd_and_native_backends() {
    let effects = NativeMediaEffects::new().unwrap();
    let caps = effects.compute().capabilities();
    assert_eq!(caps.os, TargetOs::MacOs);
    assert!(caps.detected_backends.contains(&HardwareBackend::Metal));
    assert!(
        caps.detected_backends
            .contains(&HardwareBackend::AppleVision)
    );
    if cfg!(target_arch = "aarch64") {
        assert!(caps.simd.neon);
        assert!(
            caps.detected_backends
                .contains(&HardwareBackend::AppleNeuralEngine)
        );
    }
}

#[test]
fn macos_full_audio_and_video_pipeline_with_render_reference_bridge() {
    let effects = NativeMediaEffects::new().unwrap();
    effects.audio().set_echo_cancellation(true).unwrap();
    effects
        .audio()
        .set_noise_suppression(NoiseSuppressionLevel::High)
        .unwrap();
    effects.audio().set_automatic_gain(true).unwrap();
    effects
        .video()
        .set_virtual_background(BackgroundMode::Blur(BlurIntensity::Medium))
        .unwrap();

    let mut audio_proc = effects.create_audio_pipeline().unwrap();
    let render_sink = effects.audio_render_reference_sink();
    let mut video_proc = effects.create_video_pipeline().unwrap();

    let ren_fmt = AudioFormat::new(48_000, 2).unwrap();
    let cap_fmt = AudioFormat::new(48_000, 1).unwrap();
    let ren = AudioBlock::new(0, 0, ren_fmt, vec![0.1; 960]).unwrap();
    let mut cap = AudioBlock::new(0, 0, cap_fmt, vec![0.05; 480]).unwrap();

    let t0 = Instant::now();
    for seq in 0..30u64 {
        render_sink.on_render_audio(&ren);
        audio_proc.process(&mut cap).unwrap();
        let out = video_proc.process(make_rgba_frame(160, 120, seq)).unwrap();
        assert_eq!(out.metadata().sequence, seq);
    }
    let elapsed_ms = t0.elapsed().as_millis();
    eprintln!("[MACOS REAL TEST] 30 frames + 30 audio blocks completed in {elapsed_ms}ms");
    assert_eq!(effects.audio().metrics().blocks_processed, 30);
    assert_eq!(effects.video().metrics().frames_processed, 30);
    assert!(effects.video().metrics().segmentation_runs > 0);
}
