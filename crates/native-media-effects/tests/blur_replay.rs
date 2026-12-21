//! Opt-in local replay. Never writes frames unless given an explicit private directory.
#![cfg(all(
    debug_assertions,
    target_os = "linux",
    feature = "linux-wgpu-inference",
    feature = "linux-openvino"
))]
use native_media_effects::{
    BackgroundMode, BlurIntensity, HardwareBackend, VideoEffectsConfig,
    adapters::outbound::video::{
        cpu_compositor::CpuVideoCompositor,
        neural_segmentation::{SelfieModelVariant, TractNeuralSegmenter, inspect_input},
        openvino_segmentation::OpenVinoNpuSegmenter,
        wgpu_compositor::WgpuVideoCompositor,
        wgpu_segmentation::WgpuOnnxSegmenter,
    },
    application::pipelines::video::{SharedVideoState, VideoPipelineOrchestrator},
    application::ports::outbound::{PersonSegmentationPort, VideoCompositorPort},
};
use std::{path::PathBuf, sync::Arc, time::Instant};
use superiorteams_media_core::{clock::TimestampClockDomain, frame::*};

#[test]
#[ignore = "requires SUPERIOR_BLUR_REPLAY directory with numbered PNGs starting at 0.png"]
fn replay() {
    let dir = PathBuf::from(std::env::var_os("SUPERIOR_BLUR_REPLAY").unwrap());
    let mut gpu = WgpuVideoCompositor::new();
    let mut cpu = CpuVideoCompositor::new();
    eprintln!("{:?}", gpu.diagnostics());
    let mut models: Vec<(&str, Box<dyn PersonSegmentationPort>)> = vec![];
    match OpenVinoNpuSegmenter::try_new() {
        Ok(s) => models.push(("npu", Box::new(s))),
        Err(e) => eprintln!("NPU unavailable {e}"),
    }
    match WgpuOnnxSegmenter::try_new() {
        Ok(s) => {
            eprintln!("GPU {}", s.adapter_name());
            models.push(("gpu", Box::new(s)))
        }
        Err(e) => eprintln!("GPU unavailable {e}"),
    }
    for (name, v) in [
        ("landscape", SelfieModelVariant::Landscape),
        ("square", SelfieModelVariant::Square),
    ] {
        models.push((
            name,
            Box::new(TractNeuralSegmenter::with_variant(v).unwrap()),
        ));
    }
    let replacement_state = Arc::new(SharedVideoState::default());
    let mut replacement_pipeline = VideoPipelineOrchestrator::new(
        Box::new(TractNeuralSegmenter::with_variant(SelfieModelVariant::Square).unwrap()),
        Box::new(CpuVideoCompositor::new()),
        replacement_state.clone(),
    );
    let cfg = VideoEffectsConfig {
        background: BackgroundMode::Blur(BlurIntensity::High),
        ..Default::default()
    };
    for i in 0.. {
        let path = dir.join(format!("{i}.png"));
        if !path.exists() {
            assert!(i > 0);
            break;
        }
        let img = image::open(path).unwrap().into_rgba8();
        let (width, height) = img.dimensions();
        let meta = VideoFrameMetadata {
            sequence: i,
            timestamp_ns: i * 33_333_333,
            clock_domain: TimestampClockDomain::SystemMonotonic,
            format: VideoFormat {
                width,
                height,
                pixel_format: PixelFormat::Rgba8,
                planes: vec![VideoPlaneLayout {
                    offset: Some(0),
                    row_stride: width as usize * 4,
                    rows: height as usize,
                }],
                colorimetry: Colorimetry::default(),
                bit_depth: 8,
            },
        };
        let frame = VideoFrame::from_cpu(meta, img.into_raw().into()).unwrap();
        let (background_width, background_height) = (320_u32, 180_u32);
        let mut virtual_background =
            vec![0_u8; background_width as usize * background_height as usize * 4];
        for y in 0..background_height as usize {
            for x in 0..background_width as usize {
                let color = if (x / 32 + y / 32) % 2 == 0 {
                    [24, 132, 216]
                } else {
                    [194, 44, 144]
                };
                let offset = (y * background_width as usize + x) * 4;
                virtual_background[offset..offset + 4]
                    .copy_from_slice(&[color[0], color[1], color[2], 255]);
            }
        }
        let replacement_cfg = VideoEffectsConfig {
            background: BackgroundMode::ImageRgba {
                width: background_width,
                height: background_height,
                rgba: Arc::from(virtual_background),
            },
            ..Default::default()
        };
        *replacement_state.config.lock().unwrap() = replacement_cfg.clone();
        let pipeline_output = replacement_pipeline.process_frame(frame.clone()).unwrap();
        let (raw_mask, stabilized_mask) = replacement_pipeline.debug_last_masks().unwrap();
        assert_eq!(raw_mask.timestamp_ns, frame.metadata().timestamp_ns);
        assert_eq!(stabilized_mask.timestamp_ns, frame.metadata().timestamp_ns);
        for (stage, mask) in [("raw", raw_mask), ("stabilized", stabilized_mask)] {
            image::save_buffer(
                dir.join(format!("{i}-pipeline-{stage}-mask.png")),
                &mask.data,
                mask.width,
                mask.height,
                image::ColorType::L8,
            )
            .unwrap();
        }
        image::save_buffer(
            dir.join(format!("{i}-pipeline-output.png")),
            pipeline_output.cpu_bytes().unwrap(),
            width,
            height,
            image::ColorType::Rgba8,
        )
        .unwrap();
        let mut accelerated = None;
        for (name, model) in &mut models {
            let variant = if *name == "landscape" {
                SelfieModelVariant::Landscape
            } else {
                SelfieModelVariant::Square
            };
            inspect_input(&frame, variant)
                .unwrap()
                .save(dir.join(format!("{i}-{name}-input.png")))
                .unwrap();
            let t = Instant::now();
            let m = model.segment(&frame).unwrap();
            eprintln!(
                "frame={i} inference={name} {:?} {}x{}",
                t.elapsed(),
                m.width,
                m.height
            );
            assert_eq!(m.timestamp_ns, frame.metadata().timestamp_ns);
            image::save_buffer(
                dir.join(format!("{i}-{name}-mask.png")),
                &m.data,
                m.width,
                m.height,
                image::ColorType::L8,
            )
            .unwrap();
            if let Some(probabilities) = m.probabilities.as_deref() {
                let raw = probabilities
                    .iter()
                    .flat_map(|value| value.to_le_bytes())
                    .collect::<Vec<_>>();
                std::fs::write(dir.join(format!("{i}-{name}-mask.f32le")), raw).unwrap();
            }
            let reference_path = dir.join(format!("{i}-reference.png"));
            if reference_path.is_file() {
                let reference = image::open(&reference_path).unwrap().to_luma8();
                let reference = image::imageops::resize(
                    &reference,
                    m.width,
                    m.height,
                    image::imageops::FilterType::Nearest,
                );
                let predicted = m
                    .probabilities
                    .as_deref()
                    .map(|values| {
                        values
                            .iter()
                            .map(|value| u8::from(*value >= 0.5))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_else(|| {
                        m.data.iter().map(|value| u8::from(*value >= 128)).collect()
                    });
                let (mut intersection, mut predicted_count, mut reference_count) =
                    (0_u64, 0_u64, 0_u64);
                for (p, r) in predicted.iter().zip(reference.as_raw()) {
                    let p = *p != 0;
                    let r = *r >= 128;
                    predicted_count += u64::from(p);
                    reference_count += u64::from(r);
                    intersection += u64::from(p && r);
                }
                let union = predicted_count + reference_count - intersection;
                let iou = if union == 0 {
                    1.0
                } else {
                    intersection as f64 / union as f64
                };
                let denominator = predicted_count + reference_count;
                let dice = if denominator == 0 {
                    1.0
                } else {
                    2.0 * intersection as f64 / denominator as f64
                };
                eprintln!("frame={i} model={name} iou={iou:.6} dice={dice:.6}");
                use std::io::Write as _;
                let mut metrics = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(dir.join("replay-metrics.csv"))
                    .unwrap();
                writeln!(metrics, "{i},{name},{iou:.6},{dice:.6}").unwrap();
            }
            if *name == "gpu" {
                accelerated = Some(m.data.clone())
            }
            if *name == "square"
                && let Some(ref a) = accelerated
            {
                assert_eq!(a.len(), m.data.len());
                let delta = a
                    .iter()
                    .zip(&m.data)
                    .map(|(a, b)| a.abs_diff(*b))
                    .max()
                    .unwrap();
                eprintln!("max mask delta={delta}");
                assert!(delta <= 2);
            }
            let mut compositors: Vec<(&str, &mut dyn VideoCompositorPort)> =
                vec![("cpu", &mut cpu)];
            if gpu.backend() == HardwareBackend::Wgpu {
                compositors.push(("gpu", &mut gpu))
            }
            for (backend, c) in compositors {
                let t = Instant::now();
                let out = c.compose(frame.clone(), Some(&m), &cfg).unwrap();
                eprintln!("compose={backend} {:?}", t.elapsed());
                image::save_buffer(
                    dir.join(format!("{i}-{name}-{backend}.png")),
                    out.cpu_bytes().unwrap(),
                    width,
                    height,
                    image::ColorType::Rgba8,
                )
                .unwrap();
            }
            for backend in ["cpu", "gpu"] {
                let path = dir.join(format!("{i}-{name}-{backend}"));
                std::fs::create_dir_all(&path).unwrap();
                if backend == "cpu" {
                    cpu.inspect_blur(&path, frame.cpu_bytes().unwrap(), width, height)
                        .unwrap()
                } else if gpu.backend() == HardwareBackend::Wgpu {
                    gpu.inspect_blur(&path, frame.cpu_bytes().unwrap()).unwrap()
                }
            }
            let mut compositors: Vec<(&str, &mut dyn VideoCompositorPort)> =
                vec![("cpu", &mut cpu)];
            if gpu.backend() == HardwareBackend::Wgpu {
                compositors.push(("gpu", &mut gpu));
            }
            for (backend, compositor) in compositors {
                let output = compositor
                    .compose(frame.clone(), Some(&m), &replacement_cfg)
                    .unwrap();
                image::save_buffer(
                    dir.join(format!("{i}-{name}-{backend}-replacement.png")),
                    output.cpu_bytes().unwrap(),
                    width,
                    height,
                    image::ColorType::Rgba8,
                )
                .unwrap();
            }
        }
    }
}

/// Exercise exactly the external processor route used in Linux meetings, without RTP.
#[test]
#[ignore = "requires SUPERIOR_BLUR_REPLAY with an even-sized reference in 3.png"]
fn local_h264_roundtrip() {
    use native_media_effects::{NativeMediaEffects, VideoControlPort};
    use superiorteams_media_engine::{
        NativeMediaEngine,
        core::codec::{
            HardwareAccelerationPolicy, VideoCodec, VideoCodecProfile, VideoEncoderConfig,
        },
    };
    let dir = PathBuf::from(std::env::var_os("SUPERIOR_BLUR_REPLAY").unwrap());
    let mut img = image::open(dir.join("3.png")).unwrap().into_rgba8();
    let (width, height) = img.dimensions();
    for px in img.pixels_mut() {
        px.0.swap(0, 2)
    }
    let data: std::sync::Arc<[u8]> = img.into_raw().into();
    let frame = |i: u64| {
        VideoFrame::from_cpu(
            VideoFrameMetadata {
                sequence: i,
                timestamp_ns: i * 33_333_333,
                clock_domain: TimestampClockDomain::SystemMonotonic,
                format: VideoFormat {
                    width,
                    height,
                    pixel_format: PixelFormat::Bgra8,
                    planes: vec![VideoPlaneLayout {
                        offset: Some(0),
                        row_stride: width as usize * 4,
                        rows: height as usize,
                    }],
                    colorimetry: Colorimetry::default(),
                    bit_depth: 8,
                },
            },
            data.clone(),
        )
        .unwrap()
    };
    let video = NativeMediaEngine::for_host().realtime_video_io();
    let policy = HardwareAccelerationPolicy::PreferHardware;
    let (background_width, background_height) = (320_u32, 180_u32);
    let mut background = vec![0_u8; background_width as usize * background_height as usize * 4];
    for y in 0..background_height as usize {
        for x in 0..background_width as usize {
            let color = if (x / 32 + y / 32) % 2 == 0 {
                [24, 132, 216]
            } else {
                [194, 44, 144]
            };
            let offset = (y * background_width as usize + x) * 4;
            background[offset..offset + 4].copy_from_slice(&[color[0], color[1], color[2], 255]);
        }
    }
    let effects = [
        ("blur", BackgroundMode::Blur(BlurIntensity::High)),
        (
            "replacement",
            BackgroundMode::ImageRgba {
                width: background_width,
                height: background_height,
                rgba: Arc::from(background),
            },
        ),
    ];
    for (run, (effect, mode)) in effects.into_iter().enumerate() {
        let config = VideoEncoderConfig::new(
            VideoCodec::H264,
            VideoCodecProfile::H264Baseline,
            width,
            height,
            30,
            1,
            2_000_000,
            60,
            policy,
        )
        .unwrap();
        let first_sequence = run as u64 * 30;
        let mut encoder = video
            .open_encoder(config, &frame(first_sequence), 3, 4 * 1024 * 1024)
            .unwrap();
        let fx = NativeMediaEffects::new().unwrap();
        fx.video().set_virtual_background(mode).unwrap();
        encoder
            .set_video_processor(Some(Box::new(fx.create_video_pipeline().unwrap())))
            .unwrap();
        let mut decoder = None;
        let mut received = 0;
        for i in 0..30 {
            let sequence = first_sequence + i;
            let start = Instant::now();
            encoder.encode(&frame(sequence)).unwrap();
            let processed = encoder.latest_processed_frame().unwrap();
            assert_eq!(processed.metadata().sequence, sequence);
            let preview = video.copy_for_preview(&processed).unwrap();
            assert_eq!(processed.cpu_bytes().unwrap(), preview.pixels);
            assert_ne!(preview.pixels, &*data);
            while let Some(packet) = encoder.try_next_packet() {
                let decoder = decoder.get_or_insert_with(|| {
                    video
                        .open_decoder(encoder.stream_config().unwrap(), policy, 3)
                        .unwrap()
                });
                decoder.decode(&packet).unwrap();
                while let Some(decoded) = decoder.try_next_frame() {
                    let remote = video.copy_for_preview(&decoded).unwrap();
                    let elapsed = start.elapsed();
                    assert_eq!(remote.pixels.len(), preview.pixels.len());
                    let mae = preview
                        .pixels
                        .iter()
                        .zip(&remote.pixels)
                        .map(|(a, b)| a.abs_diff(*b) as u64)
                        .sum::<u64>() as f64
                        / (width * height * 3) as f64;
                    eprintln!(
                        "effect={effect} received={received} iteration_us={} rgb_mae={mae:.3}",
                        elapsed.as_micros()
                    );
                    assert!(mae < 15.);
                    if received == 0 {
                        for (name, mut bytes) in [
                            ("decoded", remote.pixels),
                            ("preview", preview.pixels.clone()),
                        ] {
                            for px in bytes.chunks_exact_mut(4) {
                                px.swap(0, 2)
                            }
                            image::save_buffer(
                                dir.join(format!("{effect}-{name}.png")),
                                &bytes,
                                width,
                                height,
                                image::ColorType::Rgba8,
                            )
                            .unwrap();
                        }
                    }
                    received += 1;
                }
            }
        }
        encoder.finish().unwrap();
        assert_eq!(received, 30, "not all {effect} frames traversed H.264");
    }
}

#[cfg(all(target_arch = "x86_64", feature = "linux-cuda-matting"))]
#[test]
#[ignore = "requires the configured CUDA runtime/model and SUPERIOR_BLUR_REPLAY camera fixtures"]
fn cuda_pp_matting_replacement_and_blur() {
    use native_media_effects::{
        ComputePreference, QualityProfile,
        adapters::outbound::platform::detection::HostHardwareProbe,
        application::ports::outbound::HardwareProbePort,
        bootstrap::{build_compositor_with_policy, build_segmenter_with_policy},
    };
    let dir = PathBuf::from(std::env::var_os("SUPERIOR_BLUR_REPLAY").unwrap());
    let images: Vec<_> = (0..12)
        .map(|i| {
            image::open(dir.join(format!("{i}.png")))
                .unwrap()
                .into_rgba8()
        })
        .collect();
    let caps = HostHardwareProbe.probe();
    let segmenter = build_segmenter_with_policy(
        &caps,
        ComputePreference::Adaptive,
        QualityProfile::Auto,
        true,
    )
    .unwrap();
    assert_eq!(segmenter.backend(), HardwareBackend::Cuda);
    let compositor = build_compositor_with_policy(
        &caps,
        ComputePreference::Require(HardwareBackend::Wgpu),
        false,
    )
    .unwrap();
    assert_eq!(compositor.backend(), HardwareBackend::Wgpu);
    let state = Arc::new(SharedVideoState::default());
    let mut pipeline = VideoPipelineOrchestrator::new(segmenter, compositor, state.clone());
    for (label, background) in [
        (
            "replacement",
            BackgroundMode::ImageRgba {
                width: 640,
                height: 360,
                rgba: (0..640 * 360)
                    .flat_map(|i| {
                        if (i % 640 / 64 + i / 640 / 64) % 2 == 0 {
                            [24, 132, 216, 255]
                        } else {
                            [194, 44, 144, 255]
                        }
                    })
                    .collect::<Vec<_>>()
                    .into(),
            },
        ),
        ("blur", BackgroundMode::Blur(BlurIntensity::Medium)),
    ] {
        state.config.lock().unwrap().background = background;
        let mut times = Vec::new();
        for (i, img) in images.iter().cycle().take(48).enumerate() {
            let (width, height) = img.dimensions();
            let timestamp_ns = i as u64 * 33_333_333;
            let format = VideoFormat {
                width,
                height,
                pixel_format: PixelFormat::Rgba8,
                planes: vec![VideoPlaneLayout {
                    offset: Some(0),
                    row_stride: width as usize * 4,
                    rows: height as usize,
                }],
                colorimetry: Colorimetry::default(),
                bit_depth: 8,
            };
            let frame = VideoFrame::from_cpu(
                VideoFrameMetadata {
                    sequence: i as u64,
                    timestamp_ns,
                    clock_domain: TimestampClockDomain::SystemMonotonic,
                    format,
                },
                img.as_raw().as_slice().into(),
            )
            .unwrap();
            let start = Instant::now();
            let output = pipeline.process_frame(frame).unwrap();
            let elapsed = start.elapsed();
            let (mask, _) = pipeline.debug_last_masks().unwrap();
            assert!(mask.is_alpha_matte);
            assert_eq!(mask.timestamp_ns, timestamp_ns);
            assert_ne!(output.cpu_bytes().unwrap(), img.as_raw().as_slice());
            if i == 4 {
                image::save_buffer(
                    dir.join(format!("cuda-{label}.png")),
                    output.cpu_bytes().unwrap(),
                    width,
                    height,
                    image::ColorType::Rgba8,
                )
                .unwrap();
            }
            if i >= 8 {
                times.push(elapsed.as_secs_f64() * 1000.0);
            }
        }
        times.sort_by(f64::total_cmp);
        eprintln!(
            "{label}: CUDA inference + Vulkan composition p50={:.2}ms p95={:.2}ms",
            times[20], times[37]
        );
    }
}
