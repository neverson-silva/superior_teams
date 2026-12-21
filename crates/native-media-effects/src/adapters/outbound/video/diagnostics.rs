//! Opt-in development captures for segmentation stages. Frames are written
//! only when `SUPERIOR_SEGMENTATION_DIAGNOSTICS_DIR` is set in a debug build.

use std::{
    collections::HashSet,
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
    sync::{Mutex, OnceLock},
};

use superiorteams_media_core::frame::{PixelFormat, VideoFrame};

use crate::application::ports::outbound::SegmentationMask;

const MAX_CAPTURED_FRAMES: usize = 30;
static CAPTURED: OnceLock<Mutex<HashSet<u64>>> = OnceLock::new();

fn directory() -> Option<&'static PathBuf> {
    static DIRECTORY: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIRECTORY
        .get_or_init(|| {
            std::env::var_os("SUPERIOR_SEGMENTATION_DIAGNOSTICS_DIR")
                .map(PathBuf::from)
                .filter(|path| !path.as_os_str().is_empty())
        })
        .as_ref()
}

pub(crate) fn enabled() -> bool {
    cfg!(debug_assertions) && directory().is_some()
}

pub(crate) fn begin_frame(sequence: u64) -> bool {
    let Some(dir) = directory() else {
        return false;
    };
    let captured = CAPTURED.get_or_init(|| Mutex::new(HashSet::new()));
    let Ok(mut captured) = captured.lock() else {
        return false;
    };
    if !captured.contains(&sequence) && captured.len() >= MAX_CAPTURED_FRAMES {
        return false;
    }
    captured.insert(sequence);
    fs::create_dir_all(dir).is_ok()
}

fn frame_selected(sequence: u64) -> bool {
    CAPTURED
        .get()
        .and_then(|captured| captured.lock().ok())
        .is_some_and(|captured| captured.contains(&sequence))
}

fn stem(sequence: u64, stage: &str) -> Option<PathBuf> {
    let dir = directory()?;
    if !frame_selected(sequence) {
        return None;
    }
    Some(dir.join(format!("{sequence:020}-{stage}")))
}

pub(crate) fn capture_frame(sequence: u64, stage: &str, frame: &VideoFrame) {
    let Some(path) = stem(sequence, stage) else {
        return;
    };
    let Some(bytes) = frame.cpu_bytes() else {
        let _ = fs::write(
            path.with_extension("unavailable"),
            b"frame has no CPU pixels\n",
        );
        return;
    };
    let meta = frame.metadata();
    let w = meta.format.width as usize;
    let h = meta.format.height as usize;
    let Some(plane) = meta.format.planes.first() else {
        return;
    };
    let Some(offset) = plane.offset else {
        return;
    };
    if !matches!(
        meta.format.pixel_format,
        PixelFormat::Rgba8 | PixelFormat::Bgra8
    ) {
        let mut info = format!(
            "pixel_format={:?}\nwidth={}\nheight={}\nrow_stride={}\n",
            meta.format.pixel_format, meta.format.width, meta.format.height, plane.row_stride
        );
        let _ = fs::write(path.with_extension("meta.txt"), info.as_bytes());
        let _ = fs::write(path.with_extension("bin"), bytes);
        info.clear();
        return;
    }
    if plane.row_stride < w * 4
        || bytes.len() < offset.saturating_add((h.saturating_sub(1)) * plane.row_stride + w * 4)
    {
        return;
    }
    let mut image = image::RgbaImage::new(w as u32, h as u32);
    for y in 0..h {
        let row = &bytes[offset + y * plane.row_stride..offset + y * plane.row_stride + w * 4];
        for (x, src) in row.chunks_exact(4).enumerate() {
            let dst = image.get_pixel_mut(x as u32, y as u32);
            if meta.format.pixel_format == PixelFormat::Bgra8 {
                *dst = image::Rgba([src[2], src[1], src[0], src[3]]);
            } else {
                *dst = image::Rgba([src[0], src[1], src[2], src[3]]);
            }
        }
    }
    let _ = image.save(path.with_extension("png"));
}

pub(crate) fn capture_preprocessed(
    sequence: u64,
    stage: &str,
    input_nchw: &[f32],
    w: usize,
    h: usize,
    input_min: f32,
    input_max: f32,
) {
    let Some(path) = stem(sequence, stage) else {
        return;
    };
    if input_nchw.len() != 3 * w * h {
        return;
    }
    let pixels = w * h;
    let mut rgb = image::RgbImage::new(w as u32, h as u32);
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let channel = |c: usize| {
                ((input_nchw[c * pixels + i] - input_min) / (input_max - input_min))
                    .clamp(0.0, 1.0)
                    .mul_add(255.0, 0.5) as u8
            };
            rgb.put_pixel(
                x as u32,
                y as u32,
                image::Rgb([channel(0), channel(1), channel(2)]),
            );
        }
    }
    let _ = rgb.save(path.with_extension("png"));
    let raw = input_nchw
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect::<Vec<_>>();
    let _ = fs::write(path.with_extension("f32le"), raw);
}

pub(crate) fn capture_mask(sequence: u64, stage: &str, mask: &SegmentationMask) {
    if let Some(probabilities) = mask.probabilities.as_deref() {
        capture_probability_mask(sequence, stage, probabilities, mask.width, mask.height);
    } else {
        let probabilities = mask
            .data
            .iter()
            .map(|value| f32::from(*value) / 255.0)
            .collect::<Vec<_>>();
        capture_probability_mask(sequence, stage, &probabilities, mask.width, mask.height);
    }
}

pub(crate) fn capture_probability_mask(
    sequence: u64,
    stage: &str,
    probabilities: &[f32],
    width: u32,
    height: u32,
) {
    let Some(path) = stem(sequence, stage) else {
        return;
    };
    if probabilities.len() != width as usize * height as usize {
        return;
    }
    let visual = probabilities
        .iter()
        .map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8)
        .collect::<Vec<_>>();
    let _ = image::save_buffer(
        path.with_extension("png"),
        &visual,
        width,
        height,
        image::ColorType::L8,
    );
    let raw = probabilities
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect::<Vec<_>>();
    let _ = fs::write(path.with_extension("f32le"), raw);
    capture_error_overlay(sequence, stage, &visual, width, height);
}

pub(crate) fn capture_upscaled_mask(
    sequence: u64,
    stage: &str,
    mask: &SegmentationMask,
    width: u32,
    height: u32,
) {
    let source = mask
        .probabilities
        .as_deref()
        .map(<[f32]>::to_vec)
        .unwrap_or_else(|| {
            mask.data
                .iter()
                .map(|value| f32::from(*value) / 255.0)
                .collect()
        });
    let sw = mask.width as usize;
    let sh = mask.height as usize;
    let dw = width as usize;
    let dh = height as usize;
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 || source.len() != sw * sh {
        return;
    }
    let mut upscaled = vec![0.0; dw * dh];
    for y in 0..dh {
        let fy = ((y as f32 + 0.5) * sh as f32 / dh as f32 - 0.5).clamp(0.0, (sh - 1) as f32);
        let y0 = fy.floor() as usize;
        let y1 = (y0 + 1).min(sh - 1);
        let ty = fy - y0 as f32;
        for x in 0..dw {
            let fx = ((x as f32 + 0.5) * sw as f32 / dw as f32 - 0.5).clamp(0.0, (sw - 1) as f32);
            let x0 = fx.floor() as usize;
            let x1 = (x0 + 1).min(sw - 1);
            let tx = fx - x0 as f32;
            let p00 = source[y0 * sw + x0];
            let p10 = source[y0 * sw + x1];
            let p01 = source[y1 * sw + x0];
            let p11 = source[y1 * sw + x1];
            let top = p00 + (p10 - p00) * tx;
            let bottom = p01 + (p11 - p01) * tx;
            upscaled[y * dw + x] = top + (bottom - top) * ty;
        }
    }
    capture_probability_mask(sequence, stage, &upscaled, width, height);
}

pub(crate) fn record_timing(sequence: u64, stage: &str, elapsed_us: u64) {
    let Some(dir) = directory() else {
        return;
    };
    if !frame_selected(sequence) {
        return;
    }
    let path = dir.join("timings.csv");
    let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) else {
        return;
    };
    let _ = writeln!(file, "{sequence},{stage},{elapsed_us}");
}

pub(crate) fn record_metric(sequence: u64, metric: &str, value: impl std::fmt::Display) {
    let Some(dir) = directory() else {
        return;
    };
    if !frame_selected(sequence) {
        return;
    }
    let path = dir.join("metrics.csv");
    let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) else {
        return;
    };
    let metric = metric.replace(',', ";");
    let value = value.to_string().replace(',', ";");
    let _ = writeln!(file, "{sequence},{metric},{value}");
}

fn capture_error_overlay(sequence: u64, stage: &str, predicted: &[u8], width: u32, height: u32) {
    let Some(dir) = directory() else {
        return;
    };
    let reference_path = dir.join(format!("{sequence:020}-reference.png"));
    let Ok(reference) = image::open(reference_path) else {
        return;
    };
    let reference = reference.to_luma8();
    let reference = if reference.dimensions() != (width, height) {
        image::imageops::resize(
            &reference,
            width,
            height,
            image::imageops::FilterType::Nearest,
        )
    } else {
        reference
    };
    if predicted.len() != reference.len() {
        return;
    }
    let (mut intersection, mut predicted_count, mut reference_count) = (0_u64, 0_u64, 0_u64);
    let mut predicted_binary = vec![false; predicted.len()];
    let mut reference_binary = vec![false; predicted.len()];
    let mut overlay = image::RgbImage::new(width, height);
    for (i, (&p, r)) in predicted.iter().zip(reference.as_raw()).enumerate() {
        let p = p >= 128;
        let r = *r >= 128;
        predicted_binary[i] = p;
        reference_binary[i] = r;
        predicted_count += u64::from(p);
        reference_count += u64::from(r);
        intersection += u64::from(p && r);
        let color = match (p, r) {
            (true, true) => [0, 160, 0],
            (true, false) => [255, 0, 0],
            (false, true) => [0, 80, 255],
            (false, false) => [24, 24, 24],
        };
        overlay.put_pixel((i as u32) % width, (i as u32) / width, image::Rgb(color));
    }
    let union = predicted_count + reference_count - intersection;
    let iou = if union == 0 {
        1.0
    } else {
        intersection as f64 / union as f64
    };
    let dice_denominator = predicted_count + reference_count;
    let dice = if dice_denominator == 0 {
        1.0
    } else {
        2.0 * intersection as f64 / dice_denominator as f64
    };
    let predicted_edges = binary_boundary(&predicted_binary, width as usize, height as usize);
    let reference_edges = binary_boundary(&reference_binary, width as usize, height as usize);
    let predicted_edge_count = predicted_edges.iter().filter(|edge| **edge).count();
    let reference_edge_count = reference_edges.iter().filter(|edge| **edge).count();
    let predicted_edge_matches = predicted_edges
        .iter()
        .enumerate()
        .filter(|(i, edge)| {
            **edge && boundary_near(&reference_edges, *i, width as usize, height as usize)
        })
        .count();
    let reference_edge_matches = reference_edges
        .iter()
        .enumerate()
        .filter(|(i, edge)| {
            **edge && boundary_near(&predicted_edges, *i, width as usize, height as usize)
        })
        .count();
    let edge_precision = if predicted_edge_count == 0 {
        1.0
    } else {
        predicted_edge_matches as f64 / predicted_edge_count as f64
    };
    let edge_recall = if reference_edge_count == 0 {
        1.0
    } else {
        reference_edge_matches as f64 / reference_edge_count as f64
    };
    let boundary_f = if edge_precision + edge_recall == 0.0 {
        0.0
    } else {
        2.0 * edge_precision * edge_recall / (edge_precision + edge_recall)
    };
    let Some(path) = stem(sequence, stage) else {
        return;
    };
    let _ = overlay.save(path.with_file_name(format!("{sequence:020}-errors-{stage}.png")));
    let metrics = dir.join("segmentation-metrics.csv");
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(metrics) {
        let _ = writeln!(
            file,
            "{sequence},{stage},{iou:.6},{dice:.6},{boundary_f:.6}"
        );
    }
}

fn binary_boundary(mask: &[bool], width: usize, height: usize) -> Vec<bool> {
    let mut edges = vec![false; mask.len()];
    for y in 0..height {
        for x in 0..width {
            let index = y * width + x;
            if !mask[index] {
                continue;
            }
            edges[index] = x == 0
                || y == 0
                || x + 1 == width
                || y + 1 == height
                || !mask[index - usize::from(x > 0)]
                || !mask[index - width * usize::from(y > 0)]
                || !mask[index + usize::from(x + 1 < width)]
                || !mask[index + width * usize::from(y + 1 < height)];
        }
    }
    edges
}

fn boundary_near(edges: &[bool], index: usize, width: usize, height: usize) -> bool {
    let x = index % width;
    let y = index / width;
    let x_start = x.saturating_sub(2);
    let x_end = (x + 2).min(width - 1);
    let y_start = y.saturating_sub(2);
    let y_end = (y + 2).min(height - 1);
    for ny in y_start..=y_end {
        for nx in x_start..=x_end {
            if edges[ny * width + nx] {
                return true;
            }
        }
    }
    false
}
