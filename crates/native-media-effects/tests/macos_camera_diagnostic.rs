#![cfg(target_os = "macos")]

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use native_media_effects::adapters::outbound::platform::macos::AppleVisionSegmenter;
use native_media_effects::adapters::outbound::video::neural_segmentation::TractNeuralSegmenter;
use native_media_effects::adapters::outbound::video::wgpu_compositor::WgpuVideoCompositor;
use native_media_effects::application::ports::outbound::{
    PersonSegmentationPort, SegmentationMask, VideoCompositorPort,
};
use native_media_effects::{
    BackgroundMode, BlurIntensity, MaskPolicy, NativeMediaEffects, QualityProfile,
    VideoControlPort, VideoEffectsConfig,
};
use superiorteams_media_engine::{
    NativeMediaEngine, VideoCaptureRequest, VideoPreviewFrame, VideoPreviewPixelFormat,
    VideoProcessor, VideoSourceId,
    core::{
        clock::TimestampClockDomain,
        frame::{
            Colorimetry, PixelFormat, VideoFormat, VideoFrame, VideoFrameMetadata, VideoPlaneLayout,
        },
    },
};

/// Local camera capture for visual QA. Nothing is written unless the caller
/// explicitly sets `SUPERIOR_VIDEO_DIAGNOSTIC_DIR`.
#[test]
#[ignore = "requires camera authorization; writes local diagnostic images only when explicitly enabled"]
fn macos_camera_background_blur_capture_and_timing() {
    let output_dir = std::env::var_os("SUPERIOR_VIDEO_DIAGNOSTIC_DIR")
        .map(std::path::PathBuf::from)
        .expect("set SUPERIOR_VIDEO_DIAGNOSTIC_DIR to an explicit local output directory");
    fs::create_dir_all(&output_dir).expect("create diagnostic output directory");

    let engine = NativeMediaEngine::for_host();
    let cameras = engine
        .realtime_video_io()
        .discover_cameras()
        .expect("enumerate AVFoundation cameras");
    let camera = cameras.first().expect("at least one camera is connected");
    let mut capture = engine
        .realtime_video_io()
        .start_capture(VideoCaptureRequest {
            source: VideoSourceId::Camera(camera.id.clone()),
            frames_per_second: 30,
            queue_capacity: 2,
        })
        .expect("start camera capture");

    let effects = NativeMediaEffects::new().expect("initialize media effects");
    effects
        .video()
        .set_virtual_background(BackgroundMode::Blur(BlurIntensity::Medium))
        .expect("enable medium background blur");
    effects
        .video()
        .set_mask_policy(MaskPolicy {
            max_mask_age_ms: 0,
            temporal_smoothing: 0.25,
            fail_closed: false,
        })
        .expect("match the app's per-frame mask policy");
    let mut processor = effects
        .create_video_pipeline()
        .expect("create the shared meeting video effects processor");
    let mut raw_segmenter = AppleVisionSegmenter::new().expect("initialize mask diagnostic");
    let mut diagnostic_compositor = WgpuVideoCompositor::new();
    let diagnostic_config = VideoEffectsConfig {
        background: BackgroundMode::Blur(BlurIntensity::Medium),
        ..VideoEffectsConfig::default()
    };

    let mut timings_us = Vec::with_capacity(30);
    let mut sequence_gaps = 0u64;
    let mut previous_sequence = None;
    let mut captured = 0usize;
    let deadline = Instant::now() + Duration::from_secs(10);

    while captured < 30 && Instant::now() < deadline {
        let Some(native_frame) = capture.try_next_frame().expect("read camera capture queue")
        else {
            std::thread::sleep(Duration::from_millis(2));
            continue;
        };
        let preview = engine
            .realtime_video_io()
            .copy_for_preview(&native_frame)
            .expect("copy camera frame into the app's CPU preview format");
        let frame = make_bgra_frame(&preview, native_frame.metadata());

        if let Some(previous) = previous_sequence
            && native_frame.metadata().sequence > previous + 1
        {
            sequence_gaps += native_frame.metadata().sequence - previous - 1;
        }
        previous_sequence = Some(native_frame.metadata().sequence);

        let started = Instant::now();
        let output = processor
            .process(frame.clone())
            .expect("process captured frame through the meeting video effects path");
        timings_us.push(started.elapsed().as_micros() as u64);

        if captured == 0 || captured == 14 || captured == 29 {
            save_bgra(
                &output_dir,
                &format!("frame_{captured:02}_original.png"),
                &preview,
            )
            .expect("save original camera frame");
            save_bgra_frame(
                &output_dir,
                &format!("frame_{captured:02}_blurred.png"),
                &output,
            )
            .expect("save processed camera frame");
        }

        if captured == 29 {
            for (label, quality) in [
                ("fast", QualityProfile::Low),
                ("balanced", QualityProfile::High),
                ("accurate", QualityProfile::Ultra),
            ] {
                raw_segmenter.set_quality(quality);
                let started = Instant::now();
                let mask = raw_segmenter
                    .segment(&frame)
                    .expect("capture raw Vision mask for this source frame");
                let inference_us = started.elapsed().as_micros();
                save_mask_and_overlay(&output_dir, &mask, &preview, label)
                    .expect("save raw mask and segmentation overlay");
                let compose_started = Instant::now();
                let composed = diagnostic_compositor
                    .compose(frame.clone(), Some(&mask), &diagnostic_config)
                    .expect("compose this mask with the production GPU compositor");
                let compose_us = compose_started.elapsed().as_micros();
                save_bgra_frame(
                    &output_dir,
                    &format!("frame_29_{label}_composed.png"),
                    &composed,
                )
                .expect("save compositor output for this mask");
                eprintln!(
                    "[MASK QUALITY] mode={label} size={}x{} inference_us={inference_us} compose_us={compose_us}",
                    mask.width, mask.height
                );
            }

            let mut tract_segmenter = TractNeuralSegmenter::with_quality(QualityProfile::High)
                .expect("initialize the cross-platform MediaPipe ONNX segmenter");
            let cold_started = Instant::now();
            let _ = tract_segmenter
                .segment(&frame)
                .expect("run cold MediaPipe ONNX inference on the same source frame");
            let cold_us = cold_started.elapsed().as_micros();
            let warm_started = Instant::now();
            let mask = tract_segmenter
                .segment(&frame)
                .expect("run warm MediaPipe ONNX inference on the same source frame");
            let warm_us = warm_started.elapsed().as_micros();
            save_mask_and_overlay(&output_dir, &mask, &preview, "tract")
                .expect("save MediaPipe ONNX mask comparison");
            let compose_started = Instant::now();
            let composed = diagnostic_compositor
                .compose(frame.clone(), Some(&mask), &diagnostic_config)
                .expect("compose MediaPipe mask with the production GPU compositor");
            let compose_us = compose_started.elapsed().as_micros();
            save_bgra_frame(&output_dir, "frame_29_tract_composed.png", &composed)
                .expect("save MediaPipe compositor output");
            eprintln!(
                "[MASK QUALITY] mode=tract-high size={}x{} cold_us={cold_us} warm_us={warm_us} compose_us={compose_us}",
                mask.width, mask.height
            );
        }

        captured += 1;
    }

    capture.stop().expect("stop camera capture");
    assert_eq!(
        captured, 30,
        "camera did not deliver 30 frames within 10 seconds"
    );

    timings_us.sort_unstable();
    let p50 = percentile(&timings_us, 50);
    let p95 = percentile(&timings_us, 95);
    let p99 = percentile(&timings_us, 99);
    eprintln!(
        "[CAMERA DIAGNOSTICS] camera={} frames={} sequence_gaps={} process_us_p50={} p95={} p99={} mask_runs={} output_dir={}",
        camera.name,
        captured,
        sequence_gaps,
        p50,
        p95,
        p99,
        effects.video().metrics().segmentation_runs,
        output_dir.display(),
    );
    assert!(p95 > 0);
}

/// Replays a saved camera frame and mask without requesting camera access.
#[test]
#[ignore = "requires saved local frame_29_original.png and frame_29_balanced_mask_raw.png"]
fn macos_saved_frame_mask_refinement_trial() {
    let dir = std::env::var_os("SUPERIOR_VIDEO_DIAGNOSTIC_DIR")
        .map(std::path::PathBuf::from)
        .expect("set SUPERIOR_VIDEO_DIAGNOSTIC_DIR to a diagnostics directory");
    let image = image::open(dir.join("frame_29_original.png"))
        .expect("open saved source frame")
        .to_rgba8();
    let (width, height) = image.dimensions();
    let mut bgra = image.into_raw();
    for pixel in bgra.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let frame = VideoFrame::from_cpu(
        VideoFrameMetadata {
            sequence: 29,
            timestamp_ns: 1,
            clock_domain: TimestampClockDomain::SystemMonotonic,
            format: VideoFormat {
                pixel_format: PixelFormat::Bgra8,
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
        Arc::<[u8]>::from(bgra),
    )
    .expect("construct saved source frame");
    let gray = image::open(dir.join("frame_29_balanced_mask_raw.png"))
        .expect("open saved raw mask")
        .to_luma8();
    let (mask_width, mask_height) = gray.dimensions();
    let mask = SegmentationMask {
        is_alpha_matte: false,
        width: mask_width,
        height: mask_height,
        timestamp_ns: 1,
        data: gray.into_raw(),
        probabilities: None,
    };
    let mut compositor = WgpuVideoCompositor::new();
    let config = VideoEffectsConfig {
        background: BackgroundMode::Blur(BlurIntensity::Medium),
        ..VideoEffectsConfig::default()
    };
    let output = compositor
        .compose(frame, Some(&mask), &config)
        .expect("replay saved mask through compositor");
    save_bgra_frame(&dir, "frame_29_refinement_trial.png", &output)
        .expect("save refinement trial output");
    eprintln!("[REFINEMENT TRIAL] gpu={:?}", compositor.diagnostics());
}

fn make_bgra_frame(preview: &VideoPreviewFrame, native: &VideoFrameMetadata) -> VideoFrame {
    let bgra = preview_to_bgra(preview);
    let format = VideoFormat {
        pixel_format: PixelFormat::Bgra8,
        width: preview.width,
        height: preview.height,
        planes: vec![VideoPlaneLayout {
            offset: Some(0),
            row_stride: preview.width as usize * 4,
            rows: preview.height as usize,
        }],
        colorimetry: native.format.colorimetry,
        bit_depth: 8,
    };
    let meta = VideoFrameMetadata {
        sequence: native.sequence,
        timestamp_ns: native.timestamp_ns,
        clock_domain: native.clock_domain,
        format,
    };
    VideoFrame::from_cpu(meta, Arc::<[u8]>::from(bgra)).expect("construct CPU camera frame")
}

fn save_bgra(dir: &Path, name: &str, preview: &VideoPreviewFrame) -> image::ImageResult<()> {
    let mut rgba = preview_to_bgra(preview);
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    image::save_buffer(
        dir.join(name),
        &rgba,
        preview.width,
        preview.height,
        image::ColorType::Rgba8,
    )
}

/// Mirrors the app's I420-to-BGRA conversion for camera preview frames.
fn preview_to_bgra(preview: &VideoPreviewFrame) -> Vec<u8> {
    let width = preview.width as usize;
    let height = preview.height as usize;
    let mut bgra = vec![0; width * height * 4];
    match preview.format {
        VideoPreviewPixelFormat::Bgra8 => {
            let byte_len = bgra.len();
            assert!(preview.pixels.len() >= byte_len);
            bgra.copy_from_slice(&preview.pixels[..byte_len]);
        }
        VideoPreviewPixelFormat::I420 => {
            let y_len = width * height;
            let chroma_width = preview.chroma_width as usize;
            let chroma_height = preview.chroma_height as usize;
            let chroma_len = chroma_width * chroma_height;
            assert_eq!(preview.pixels.len(), y_len + 2 * chroma_len);
            let (y_plane, uv) = preview.pixels.split_at(y_len);
            let (u_plane, v_plane) = uv.split_at(chroma_len);
            for y in 0..height {
                for x in 0..width {
                    let i = y * width + x;
                    let uv_i = (y / 2) * chroma_width + x / 2;
                    let u = i32::from(u_plane[uv_i]) - 128;
                    let v = i32::from(v_plane[uv_i]) - 128;
                    let c = 298 * (i32::from(y_plane[i]) - 16).max(0) + 128;
                    let dst = &mut bgra[i * 4..i * 4 + 4];
                    dst[0] = ((c + 516 * u) >> 8).clamp(0, 255) as u8;
                    dst[1] = ((c - 100 * u - 208 * v) >> 8).clamp(0, 255) as u8;
                    dst[2] = ((c + 409 * v) >> 8).clamp(0, 255) as u8;
                    dst[3] = 255;
                }
            }
        }
    }
    bgra
}

fn save_bgra_frame(dir: &Path, name: &str, frame: &VideoFrame) -> image::ImageResult<()> {
    let metadata = frame.metadata();
    let bytes = frame.cpu_bytes().expect("effects output is CPU accessible");
    let plane = metadata.format.planes.first().expect("single BGRA plane");
    let mut rgba = vec![0u8; metadata.format.width as usize * metadata.format.height as usize * 4];
    for y in 0..metadata.format.height as usize {
        let src = plane.offset.unwrap_or(0) + y * plane.row_stride;
        let dst = y * metadata.format.width as usize * 4;
        rgba[dst..dst + metadata.format.width as usize * 4]
            .copy_from_slice(&bytes[src..src + metadata.format.width as usize * 4]);
    }
    if metadata.format.pixel_format == PixelFormat::Bgra8 {
        for pixel in rgba.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
    }
    image::save_buffer(
        dir.join(name),
        &rgba,
        metadata.format.width,
        metadata.format.height,
        image::ColorType::Rgba8,
    )
}

fn save_mask_and_overlay(
    dir: &Path,
    mask: &SegmentationMask,
    preview: &VideoPreviewFrame,
    label: &str,
) -> image::ImageResult<()> {
    let gray = image::GrayImage::from_raw(mask.width, mask.height, mask.data.clone())
        .expect("mask dimensions match mask bytes");
    gray.save(dir.join(format!("frame_29_{label}_mask_raw.png")))?;

    let mut rgba = preview_to_bgra(preview);
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let source = image::RgbaImage::from_raw(preview.width, preview.height, rgba)
        .expect("preview dimensions match BGRA bytes");
    let full_size_mask = image::imageops::resize(
        &gray,
        preview.width,
        preview.height,
        image::imageops::FilterType::Triangle,
    );
    let mut overlay = source;
    for (pixel, alpha) in overlay.pixels_mut().zip(full_size_mask.pixels()) {
        let a = f32::from(alpha.0[0]) / 255.0 * 0.45;
        pixel.0[0] = ((f32::from(pixel.0[0]) * (1.0 - a)) + 255.0 * a).round() as u8;
        pixel.0[1] = (f32::from(pixel.0[1]) * (1.0 - a)).round() as u8;
        pixel.0[2] = (f32::from(pixel.0[2]) * (1.0 - a)).round() as u8;
    }
    overlay.save(dir.join(format!("frame_29_{label}_mask_overlay.png")))
}

fn percentile(sorted: &[u64], percentile: usize) -> u64 {
    let index = ((sorted.len() - 1) * percentile).div_ceil(100);
    sorted[index.min(sorted.len() - 1)]
}
