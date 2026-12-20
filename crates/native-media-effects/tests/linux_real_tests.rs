//! Real Linux OS & hardware verification tests (executed on Linux hosts/CI).
//!
//! Covers:
//! - Linux runtime capability probe (`/dev/dri`, `/dev/nvidia0`, `/dev/accel`,
//!   Wayland / X11 / headless detection)
//! - Real Vulkan `wgpu` compute shader execution (`--features gpu`) with clean
//!   CPU fallback in headless environments without a Vulkan ICD
//! - Real Sonora AEC3 + NS + AGC2 + HPF audio pipeline (PipeWire 48 kHz blocks)
//! - Full video pipeline (blur, solid replacement, alpha removal, NV12, soak)
//! - `NativeMediaEngine` `AudioProcessor` / `VideoProcessor` / `AudioRenderReferenceSink` bridge.

#![cfg(target_os = "linux")]

use std::sync::Arc;
use std::time::Instant;

use native_media_effects::adapters::outbound::platform::linux::probe_linux_runtimes;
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

fn make_checkerboard_rgba(w: u32, h: u32, seq: u64) -> VideoFrame {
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
        sequence: seq,
        timestamp_ns: seq * 33_333_333,
        clock_domain: TimestampClockDomain::SystemMonotonic,
        format,
    };
    VideoFrame::from_cpu(meta, Arc::from(data)).unwrap()
}

fn white_noise(len: usize, seed: u64, amp: f32) -> Vec<f32> {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let unit = ((state >> 40) as f32 / (1u64 << 24) as f32) * 2.0 - 1.0;
            unit * amp
        })
        .collect()
}

fn rms(samples: &[f32]) -> f32 {
    let sq: f32 = samples.iter().map(|s| s * s).sum();
    (sq / samples.len() as f32).sqrt()
}

#[test]
fn linux_capability_probe_reports_os_simd_and_runtime_devices() {
    let effects = NativeMediaEffects::new().unwrap();
    let caps = effects.compute().capabilities();
    let probe = probe_linux_runtimes();

    assert_eq!(caps.os, TargetOs::Linux);
    assert_eq!(caps.headless, probe.headless);
    assert!(
        caps.eligible_backends.contains(&HardwareBackend::CpuSimd)
            || caps.eligible_backends.contains(&HardwareBackend::CpuScalar)
    );
    if probe.has_hardware_vulkan_adapter {
        assert!(caps.detected_backends.contains(&HardwareBackend::Wgpu));
        // Hardware alone does not establish eligibility for a specific graph.
        use native_media_effects::domain::policies::{WorkloadKind, select_backend_candidates};
        let order = select_backend_candidates(
            WorkloadKind::VideoCompositing,
            native_media_effects::ComputePreference::Adaptive,
            &caps,
        );
        assert_eq!(order.first(), Some(&HardwareBackend::Wgpu));
        assert!(!caps.eligible_backends.contains(&HardwareBackend::Wgpu));
    } else {
        assert!(!caps.eligible_backends.contains(&HardwareBackend::Wgpu));
    }
    if probe.has_nvidia_device {
        assert!(caps.detected_backends.contains(&HardwareBackend::Cuda));
    }
    if probe.has_intel_npu_accel {
        assert!(
            caps.detected_backends
                .contains(&HardwareBackend::OpenVinoNpu)
        );
    }
    eprintln!(
        "[LINUX REAL TEST] arch={}, headless={}, dri_render_node={}, hardware_vulkan={}, nvidia={}, intel_npu={}, eligible={:?}",
        caps.arch,
        probe.headless,
        probe.has_dri_render_node,
        probe.has_hardware_vulkan_adapter,
        probe.has_nvidia_device,
        probe.has_intel_npu_accel,
        caps.eligible_backends
    );
}

#[test]
fn linux_vulkan_wgpu_compute_shader_or_clean_headless_fallback() {
    use native_media_effects::adapters::outbound::video::cpu_segmentation::CpuHeuristicSegmenter;
    use native_media_effects::adapters::outbound::video::wgpu_compositor::WgpuVideoCompositor;
    use native_media_effects::application::ports::outbound::{
        PersonSegmentationPort, VideoCompositorPort,
    };
    use native_media_effects::domain::video::VideoEffectsConfig;

    let mut compositor = WgpuVideoCompositor::new();
    let mut segmenter = CpuHeuristicSegmenter;
    let frame = make_checkerboard_rgba(128, 96, 1);
    let mask = segmenter.segment(&frame).unwrap();

    let cfg = VideoEffectsConfig {
        background: BackgroundMode::Blur(BlurIntensity::High),
        ..Default::default()
    };
    let blurred = compositor.compose(frame, Some(&mask), &cfg).unwrap();
    let bytes = blurred.cpu_bytes().unwrap();
    assert!(
        (80..=175).contains(&bytes[0]),
        "expected blurred corner near 127, got {}",
        bytes[0]
    );
    let center = (48 * 128 + 64) * 4;
    assert!((bytes[center] as i16 - 220).abs() <= 5);

    let diag = compositor.diagnostics();
    eprintln!(
        "[LINUX REAL TEST] GPU Compositor: adapter='{}', api={}, hw_gpu={}, dispatches={}, cpu_fallbacks={}",
        diag.adapter_name,
        diag.backend_api,
        diag.is_hardware_gpu,
        diag.gpu_dispatches,
        diag.cpu_fallbacks
    );
    assert!(diag.gpu_dispatches + diag.cpu_fallbacks == 1);
}

#[test]
fn linux_sonora_aec3_and_ns_and_video_soak() {
    let effects = NativeMediaEffects::new().unwrap();
    effects.audio().set_echo_cancellation(true).unwrap();
    effects.audio().set_echo_cancellation_delay_ms(50).unwrap();
    effects
        .audio()
        .set_noise_suppression(NoiseSuppressionLevel::VeryHigh)
        .unwrap();
    effects.audio().set_automatic_gain(true).unwrap();
    effects
        .video()
        .set_background_blur(BlurIntensity::Medium)
        .unwrap();

    let mut audio_proc = effects.create_audio_pipeline().unwrap();
    let render_sink = effects.audio_render_reference_sink();
    let mut video_proc = effects.create_video_pipeline().unwrap();

    let cap_fmt = AudioFormat::new(48_000, 1).unwrap();
    let ren_fmt = AudioFormat::new(48_000, 2).unwrap();
    let far = white_noise(200 * 480, 7, 0.35);
    let delay = 5 * 480;

    let mut in_rms = 0.0f32;
    let mut out_rms = 0.0f32;
    let t0 = Instant::now();
    for idx in 0..200usize {
        let start = idx * 480;
        let end = start + 480;
        let mut stereo = Vec::with_capacity(960);
        for &s in &far[start..end] {
            stereo.push(s);
            stereo.push(s);
        }
        let ren = AudioBlock::new(idx as u64, idx as u64 * 10_000_000, ren_fmt, stereo).unwrap();
        render_sink.on_render_audio(&ren);

        let echo: Vec<f32> = (start..end)
            .map(|n| {
                if n >= delay {
                    0.3 * far[n - delay]
                } else {
                    0.0
                }
            })
            .collect();
        if idx >= 150 {
            in_rms += rms(&echo);
        }
        let mut cap = AudioBlock::new(idx as u64, idx as u64 * 10_000_000, cap_fmt, echo).unwrap();
        audio_proc.process(&mut cap).unwrap();
        if idx >= 150 {
            out_rms += rms(cap.samples());
        }

        if idx < 100 {
            let out = video_proc
                .process(make_checkerboard_rgba(128, 96, idx as u64))
                .unwrap();
            assert_eq!(out.metadata().sequence, idx as u64);
        }
    }
    let elapsed_ms = t0.elapsed().as_millis();
    eprintln!(
        "[LINUX REAL TEST] 200 audio + 100 video in {elapsed_ms}ms: echo_in={in_rms:.4}, echo_out={out_rms:.4}"
    );
    assert!(out_rms < in_rms * 0.5);
    assert_eq!(effects.audio().metrics().blocks_processed, 200);
    assert_eq!(effects.video().metrics().frames_processed, 100);
    assert!(effects.video().metrics().segmentation_runs > 0);
}

#[test]
#[ignore = "requires an active PipeWire source selected by SUPERIOR_MEDIA_EFFECTS_PIPEWIRE_SOURCE"]
fn linux_pipewire_capture_blocks_run_through_audio_effects() {
    use native_media_effects::AudioControlPort;
    use std::time::Duration;
    use superiorteams_media_platform::{LinuxPipeWireAudioCapture, LinuxPipeWireAudioMetrics};

    let target = std::env::var("SUPERIOR_MEDIA_EFFECTS_PIPEWIRE_SOURCE")
        .expect("set SUPERIOR_MEDIA_EFFECTS_PIPEWIRE_SOURCE to a PipeWire source node id/name");
    let mut capture = LinuxPipeWireAudioCapture::start(&target)
        .expect("the selected PipeWire source should start");
    let effects = NativeMediaEffects::new().unwrap();
    effects
        .audio()
        .set_noise_suppression(NoiseSuppressionLevel::Moderate)
        .unwrap();
    effects.audio().set_automatic_gain(true).unwrap();
    effects.audio().set_high_pass_filter(true).unwrap();
    let mut processor = effects.create_audio_pipeline().unwrap();

    let deadline = Instant::now() + Duration::from_secs(3);
    let mut processed_blocks = 0u64;
    while Instant::now() < deadline && processed_blocks < 20 {
        let Some(block) = capture
            .next_block(Duration::from_millis(100))
            .expect("PipeWire capture worker should remain healthy")
        else {
            continue;
        };
        let before = block.metadata();
        let output = processor
            .process_pipewire_capture(&block)
            .expect("captured PipeWire audio should process");
        assert_eq!(output.metadata().sequence, before.sequence);
        assert_eq!(output.metadata().timestamp_ns, before.timestamp_ns);
        assert_eq!(output.metadata().format, before.format);
        assert_eq!(output.samples().len(), block.samples().len());
        processed_blocks += 1;
    }
    assert!(
        processed_blocks > 0,
        "PipeWire source produced no audio blocks"
    );
    capture.stop().expect("PipeWire source should stop cleanly");
    assert_eq!(effects.audio().metrics().blocks_processed, processed_blocks);
    let _metrics: LinuxPipeWireAudioMetrics = capture.metrics();
}
