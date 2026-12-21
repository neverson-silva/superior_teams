//! Real hardware capability resolver + comparative Linux pipeline benchmark.
//!
//! Run with:
//!   cargo run --manifest-path crates/native-media-effects/Cargo.toml \
//!     --example hw_resolver_bench --release

use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use native_media_effects::adapters::outbound::video::cpu_compositor::CpuVideoCompositor;
use native_media_effects::adapters::outbound::video::neural_segmentation::TractNeuralSegmenter;
use native_media_effects::adapters::outbound::video::wgpu_compositor::{
    WgpuAdapterSelector, WgpuVideoCompositor,
};
use native_media_effects::adapters::outbound::video::wgpu_segmentation::WgpuOnnxSegmenter;
use native_media_effects::application::ports::outbound::{
    PersonSegmentationPort, VideoCompositorPort,
};
use native_media_effects::domain::capabilities::HardwareOperation;
use native_media_effects::domain::compute::QualityProfile;
use native_media_effects::domain::video::{BackgroundMode, BlurIntensity, VideoEffectsConfig};
use superiorteams_media_core::frame::{
    ColorRange, Colorimetry, MatrixCoefficients, PixelFormat, VideoFormat, VideoFrame,
    VideoFrameMetadata, VideoPlaneLayout,
};

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;
const WARMUP_FRAMES: usize = 3;
const BENCH_FRAMES: usize = 20;
const BUDGET_MS: f64 = 1000.0 / 30.0;

fn main() {
    println!("=== Hardware Capability Resolver (Linux, Runtime-Validated) ===");
    let plan = native_media_effects::bootstrap::resolve_hardware_capabilities();
    println!(
        "Hybrid pipeline: {} | Distinct video devices: {:?} | Zero-copy: {} | Est. copies/frame: {}",
        plan.hybrid_pipeline,
        plan.distinct_active_devices,
        plan.zero_copy_video_pipeline,
        plan.estimated_copies_per_frame
    );
    println!("\n--- Enumerated Devices ---");
    for dev in &plan.devices {
        println!(
            "• [{}] {} ({}) driver='{}' dma_buf={}",
            dev.kind.label(),
            dev.name,
            dev.id,
            dev.driver,
            dev.supports_dma_buf
        );
        for op in HardwareOperation::ALL {
            if let Some(state) = dev.capabilities.get(&op) {
                println!("    - {:22}: {:?}", op.label(), state);
            }
        }
    }
    println!("\n--- Resolved Plan Per Operation ---");
    for op in HardwareOperation::ALL {
        if let Some(a) = plan.assignments.get(&op) {
            println!(
                "  {:22} -> {} [{}] ({}) | validated={} | {}",
                op.label(),
                a.device_name,
                a.device_kind.label(),
                a.backend,
                a.validated,
                a.reason
            );
        } else {
            println!("  {:22} -> NONE", op.label());
        }
    }

    println!(
        "\n=== Comparative Pipeline Benchmarks ({WIDTH}x{HEIGHT}, warmup={WARMUP_FRAMES}, frames={BENCH_FRAMES}) ==="
    );
    let frames: Vec<VideoFrame> = (0..(WARMUP_FRAMES + BENCH_FRAMES))
        .map(|i| make_test_frame(WIDTH, HEIGHT, i as u64 + 1))
        .collect();
    let mut blur_cfg = VideoEffectsConfig::default();
    blur_cfg.background = BackgroundMode::Blur(BlurIntensity::Medium);

    // Measure encode cost once per backend using FFmpeg (30 frames @ 1280x720).
    let intel_vaapi_enc_ms = measure_ffmpeg_encode_ms(
        "intel_vaapi",
        &[
            "-vaapi_device",
            "/dev/dri/renderD128",
            "-vf",
            "format=nv12,hwupload",
            "-c:v",
            "h264_vaapi",
        ],
    );
    let cpu_sw_enc_ms = measure_ffmpeg_encode_ms(
        "cpu_libx264_ultrafast",
        &["-c:v", "libx264", "-preset", "ultrafast"],
    );
    println!(
        "Codec encode baseline (per frame @ {WIDTH}x{HEIGHT}): Intel VA-API={:.2}ms | CPU libx264(ultrafast)={:.2}ms",
        intel_vaapi_enc_ms.unwrap_or(-1.0),
        cpu_sw_enc_ms.unwrap_or(-1.0),
    );

    // 1. Hybrid: NVIDIA MX450 (effects + segmentation) + Intel Iris Xe (VA-API encode)
    println!("\n[1] Hybrid: NVIDIA MX450 (seg+blur) + Intel Iris Xe (VA-API encode)");
    bench_effects_pipeline(
        "hybrid-nvidia-intel",
        || {
            WgpuOnnxSegmenter::try_new_with_selector(WgpuAdapterSelector::DeviceType(
                wgpu::DeviceType::DiscreteGpu,
            ))
            .map(|s| Box::new(s) as Box<dyn PersonSegmentationPort>)
        },
        || {
            Box::new(WgpuVideoCompositor::with_adapter_selector(
                false,
                WgpuAdapterSelector::DeviceType(wgpu::DeviceType::DiscreteGpu),
            )) as Box<dyn VideoCompositorPort>
        },
        &frames,
        &blur_cfg,
        intel_vaapi_enc_ms.unwrap_or(0.0),
        5, // capture->NV upload, NV readback, CPU->NV12, pipe write, Intel hwupload
    );

    // 2. Integrated only: Intel Iris Xe (effects + segmentation + VA-API encode)
    println!("\n[2] Full Intel Iris Xe (seg+blur+VA-API encode)");
    bench_effects_pipeline(
        "full-intel-iris-xe",
        || {
            WgpuOnnxSegmenter::try_new_with_selector(WgpuAdapterSelector::DeviceType(
                wgpu::DeviceType::IntegratedGpu,
            ))
            .map(|s| Box::new(s) as Box<dyn PersonSegmentationPort>)
        },
        || {
            Box::new(WgpuVideoCompositor::with_adapter_selector(
                false,
                WgpuAdapterSelector::DeviceType(wgpu::DeviceType::IntegratedGpu),
            )) as Box<dyn VideoCompositorPort>
        },
        &frames,
        &blur_cfg,
        intel_vaapi_enc_ms.unwrap_or(0.0),
        4, // capture->Intel upload, Intel readback, CPU->NV12, pipe write/hwupload
    );

    // 3. NPU
    println!("\n[3] NPU Accelerated");
    if std::path::Path::new("/dev/accel/accel0").exists() {
        println!("  NPU device present; OpenVINO validation shown above.");
    } else {
        println!(
            "  Unavailable on this host (no /dev/accel/accel0; 11th gen TigerLake has no NPU)."
        );
    }

    // 4. Software CPU
    println!("\n[4] Software CPU (Tract ONNX + CPU compositor + SW encode)");
    bench_effects_pipeline(
        "cpu-software",
        || {
            TractNeuralSegmenter::with_quality(QualityProfile::Auto)
                .map(|s| Box::new(s) as Box<dyn PersonSegmentationPort>)
        },
        || Box::new(CpuVideoCompositor::new()) as Box<dyn VideoCompositorPort>,
        &frames,
        &blur_cfg,
        cpu_sw_enc_ms.unwrap_or(0.0),
        2, // capture + format conversion
    );
}

fn bench_effects_pipeline(
    label: &str,
    make_seg: impl FnOnce()
        -> Result<Box<dyn PersonSegmentationPort>, native_media_effects::EffectsError>,
    make_comp: impl FnOnce() -> Box<dyn VideoCompositorPort>,
    frames: &[VideoFrame],
    cfg: &VideoEffectsConfig,
    encode_ms_per_frame: f64,
    copies_per_frame: u32,
) {
    let init_started = Instant::now();
    let mut seg = match make_seg() {
        Ok(s) => s,
        Err(e) => {
            println!("  [{label}] unavailable: {e}");
            return;
        }
    };
    let mut comp = make_comp();
    let init_ms = init_started.elapsed().as_secs_f64() * 1000.0;
    let vram_before = read_nvidia_vram_mb();

    let mut seg_times = Vec::with_capacity(BENCH_FRAMES);
    let mut comp_times = Vec::with_capacity(BENCH_FRAMES);
    let mut total_times = Vec::with_capacity(BENCH_FRAMES);
    let mut drops = 0_usize;

    let cpu_before = read_process_cpu_ms();
    let wall_started = Instant::now();

    for (idx, frame) in frames.iter().enumerate() {
        let t0 = Instant::now();
        let mask = seg.segment(frame).expect("segment frame");
        let t1 = Instant::now();
        let _out = comp
            .compose(frame.clone(), Some(&mask), cfg)
            .expect("compose frame");
        let t2 = Instant::now();

        if idx >= WARMUP_FRAMES {
            let s_ms = (t1 - t0).as_secs_f64() * 1000.0;
            let c_ms = (t2 - t1).as_secs_f64() * 1000.0;
            let tot_ms = s_ms + c_ms + encode_ms_per_frame;
            seg_times.push(s_ms);
            comp_times.push(c_ms);
            total_times.push(tot_ms);
            if tot_ms > BUDGET_MS {
                drops += 1;
            }
        }
    }

    let wall_ms = wall_started.elapsed().as_secs_f64() * 1000.0;
    let cpu_after = read_process_cpu_ms();
    let cpu_pct = if wall_ms > 0.0 {
        (cpu_after - cpu_before) / wall_ms * 100.0
    } else {
        0.0
    };
    let rss_mb = read_process_rss_mb();
    let vram_after = read_nvidia_vram_mb();

    let seg_avg = avg(&seg_times);
    let comp_avg = avg(&comp_times);
    let tot_avg = avg(&total_times);
    let tot_p50 = percentile(&mut total_times.clone(), 0.50);
    let tot_p95 = percentile(&mut total_times.clone(), 0.95);
    let fps = if tot_avg > 0.0 { 1000.0 / tot_avg } else { 0.0 };

    println!(
        "  [{label}] init={init_ms:.1}ms | seg_avg={seg_avg:.2}ms | blur_comp_avg={comp_avg:.2}ms | enc={encode_ms_per_frame:.2}ms"
    );
    println!(
        "    e2e: avg={tot_avg:.2}ms p50={tot_p50:.2}ms p95={tot_p95:.2}ms | FPS={fps:.1} | drops(>{BUDGET_MS:.1}ms)={drops}/{BENCH_FRAMES}"
    );
    println!(
        "    resources: cpu={cpu_pct:.1}% | rss={rss_mb:.1}MB | nvidia_vram={:?}->{:?}MB | copies/frame={copies_per_frame}",
        vram_before, vram_after
    );
}

fn measure_ffmpeg_encode_ms(label: &str, codec_args: &[&str]) -> Option<f64> {
    let mut args = vec![
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        "testsrc=size=1280x720:rate=30",
    ];
    args.extend_from_slice(codec_args);
    args.extend_from_slice(&["-frames:v", "60", "-f", "null", "-"]);
    let started = Instant::now();
    let ok = Command::new("ffmpeg")
        .args(&args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        eprintln!("ffmpeg encode probe failed for {label}");
        return None;
    }
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    Some(elapsed_ms / 60.0)
}

fn make_test_frame(width: u32, height: u32, sequence: u64) -> VideoFrame {
    let stride = (width as usize) * 4;
    let mut pixels = vec![0_u8; stride * (height as usize)];
    for y in 0..height as usize {
        for x in 0..width as usize {
            let i = y * stride + x * 4;
            pixels[i] = ((x + sequence as usize * 3) & 0xff) as u8;
            pixels[i + 1] = ((y + sequence as usize) & 0xff) as u8;
            pixels[i + 2] = (((x ^ y) + 64) & 0xff) as u8;
            pixels[i + 3] = 255;
        }
    }
    let metadata = VideoFrameMetadata {
        sequence,
        timestamp_ns: sequence * 33_333_333,
        clock_domain: superiorteams_media_core::clock::TimestampClockDomain::Unknown,
        format: VideoFormat {
            width,
            height,
            pixel_format: PixelFormat::Rgba8,
            bit_depth: 8,
            colorimetry: Colorimetry {
                range: ColorRange::Full,
                matrix: MatrixCoefficients::Bt709,
                ..Default::default()
            },
            planes: vec![VideoPlaneLayout {
                row_stride: stride,
                rows: height as usize,
                offset: Some(0),
            }],
        },
    };
    VideoFrame::from_cpu(metadata, Arc::from(pixels)).expect("valid benchmark frame")
}

fn avg(values: &[f64]) -> f64 {
    if values.is_empty() {
        0.0
    } else {
        values.iter().sum::<f64>() / values.len() as f64
    }
}

fn percentile(values: &mut [f64], p: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(f64::total_cmp);
    let idx = ((values.len() - 1) as f64 * p).round() as usize;
    values[idx]
}

fn read_process_rss_mb() -> f64 {
    let Ok(status) = std::fs::read_to_string("/proc/self/status") else {
        return 0.0;
    };
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kb: f64 = rest
                .split_whitespace()
                .next()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0.0);
            return kb / 1024.0;
        }
    }
    0.0
}

fn read_process_cpu_ms() -> f64 {
    let Ok(stat) = std::fs::read_to_string("/proc/self/stat") else {
        return 0.0;
    };
    let Some(after_comm) = stat.rsplit_once(')') else {
        return 0.0;
    };
    let fields: Vec<&str> = after_comm.1.split_whitespace().collect();
    if fields.len() < 13 {
        return 0.0;
    }
    let utime: f64 = fields[11].parse().unwrap_or(0.0);
    let stime: f64 = fields[12].parse().unwrap_or(0.0);
    (utime + stime) * 10.0 // USER_HZ=100 on Linux => 10ms/tick
}

fn read_nvidia_vram_mb() -> Option<u64> {
    let out = Command::new("nvidia-smi")
        .args(["--query-gpu=memory.used", "--format=csv,noheader,nounits"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .lines()
        .next()?
        .trim()
        .parse()
        .ok()
}

#[allow(dead_code)]
fn _keep_duration_used(_d: Duration) {}
