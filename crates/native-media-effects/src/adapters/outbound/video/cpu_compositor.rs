//! CPU SIMD video compositor supporting `Rgba8`, `Bgra8`, `Nv12`, and `Gray8`
//! with non-trivial strides, separable blur, background replacement, alpha
//! removal, color adjustments, mirror, and auto-framing.

use std::path::PathBuf;
use std::sync::Arc;

use superiorteams_media_core::frame::{
    PixelFormat, VideoFormat, VideoFrame, VideoFrameMetadata, VideoPlaneLayout,
};

use crate::application::pipelines::video::validate_cpu_video_frame;
use crate::application::ports::outbound::{SegmentationMask, VideoCompositorPort};
use crate::domain::compute::HardwareBackend;
use crate::domain::errors::EffectsError;
use crate::domain::video::{BackgroundMode, BlurIntensity, ColorAdjustments, VideoEffectsConfig};

struct CachedImage {
    path: PathBuf,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

/// CPU video compositor reusing pre-allocated scratch buffers across frames.
pub struct CpuVideoCompositor {
    rgba_work: Vec<u8>,
    rgba_bg: Vec<u8>,
    blur_tmp: Vec<u8>,
    weighted: Vec<[i32; 4]>,
    refined_mask: Vec<u8>,
    cached_bg_image: Option<CachedImage>,
    scaled_bg_cache: Option<(u32, u32, Vec<u8>)>,
    smooth_crop: Option<[f32; 3]>,
}

impl CpuVideoCompositor {
    pub fn new() -> Self {
        Self {
            rgba_work: Vec::new(),
            rgba_bg: Vec::new(),
            blur_tmp: Vec::new(),
            weighted: Vec::new(),
            refined_mask: Vec::new(),
            cached_bg_image: None,
            scaled_bg_cache: None,
            smooth_crop: None,
        }
    }

    #[cfg(debug_assertions)]
    pub fn inspect_blur(
        &self,
        dir: &std::path::Path,
        original: &[u8],
        w: u32,
        h: u32,
    ) -> image::ImageResult<()> {
        super::inspection::capture(dir, original, &self.refined_mask, &self.rgba_bg, w, h)
    }

    fn load_background_rgba<'a>(
        &'a mut self,
        mode: &'a BackgroundMode,
        target_w: u32,
        target_h: u32,
    ) -> Result<Option<&'a [u8]>, EffectsError> {
        match mode {
            BackgroundMode::ImageRgba {
                width,
                height,
                rgba,
            } => {
                if *width == target_w && *height == target_h {
                    return Ok(Some(rgba.as_ref()));
                }
                let needs_rescale = self
                    .scaled_bg_cache
                    .as_ref()
                    .is_none_or(|(w, h, _)| *w != target_w || *h != target_h);
                if needs_rescale {
                    let resized = resize_rgba_cover(rgba, *width, *height, target_w, target_h);
                    self.scaled_bg_cache = Some((target_w, target_h, resized));
                }
                Ok(self.scaled_bg_cache.as_ref().map(|(_, _, b)| b.as_slice()))
            }
            BackgroundMode::Image { path } => {
                let needs_load = self
                    .cached_bg_image
                    .as_ref()
                    .is_none_or(|c| &c.path != path);
                if needs_load {
                    let img = image::open(path).map_err(|e| {
                        EffectsError::InvalidConfiguration(format!(
                            "failed to load background image {}: {e}",
                            path.display()
                        ))
                    })?;
                    let rgba_img = img.to_rgba8();
                    let (w, h) = rgba_img.dimensions();
                    self.cached_bg_image = Some(CachedImage {
                        path: path.clone(),
                        width: w,
                        height: h,
                        rgba: rgba_img.into_raw(),
                    });
                    self.scaled_bg_cache = None;
                }
                let cached = self.cached_bg_image.as_ref().expect("cached image");
                if cached.width == target_w && cached.height == target_h {
                    return Ok(Some(cached.rgba.as_slice()));
                }
                let needs_rescale = self
                    .scaled_bg_cache
                    .as_ref()
                    .is_none_or(|(w, h, _)| *w != target_w || *h != target_h);
                if needs_rescale {
                    let resized = resize_rgba_cover(
                        &cached.rgba,
                        cached.width,
                        cached.height,
                        target_w,
                        target_h,
                    );
                    self.scaled_bg_cache = Some((target_w, target_h, resized));
                }
                Ok(self.scaled_bg_cache.as_ref().map(|(_, _, b)| b.as_slice()))
            }
            _ => Ok(None),
        }
    }
}

impl Default for CpuVideoCompositor {
    fn default() -> Self {
        Self::new()
    }
}

impl VideoCompositorPort for CpuVideoCompositor {
    fn backend(&self) -> HardwareBackend {
        if cfg!(any(target_arch = "aarch64", target_arch = "x86_64")) {
            HardwareBackend::CpuSimd
        } else {
            HardwareBackend::CpuScalar
        }
    }

    fn compose(
        &mut self,
        frame: VideoFrame,
        mask: Option<&SegmentationMask>,
        config: &VideoEffectsConfig,
    ) -> Result<VideoFrame, EffectsError> {
        validate_cpu_video_frame(&frame)?;
        let meta = frame.metadata().clone();
        let fmt = &meta.format;
        let w = fmt.width as usize;
        let h = fmt.height as usize;

        let Some(src_bytes) = frame.cpu_bytes() else {
            return Err(EffectsError::UnsupportedFormat(
                "expected CPU frame storage".to_owned(),
            ));
        };

        let rgba_len = w * h * 4;
        self.rgba_work.resize(rgba_len, 0);
        unpack_to_rgba(src_bytes, fmt, &mut self.rgba_work)?;

        if let Some(m) = mask {
            m.validate()?;
            #[cfg(debug_assertions)]
            let start = std::time::Instant::now();
            let mask_slice_buf;
            let raw_mask: &[u8] = if m.width == fmt.width && m.height == fmt.height {
                &m.data
            } else {
                mask_slice_buf = resize_gray(&m.data, m.width, m.height, fmt.width, fmt.height);
                &mask_slice_buf
            };
            self.refined_mask.resize(w * h, 0);
            if m.is_alpha_matte || crate::blur_disable_joint_bilateral() {
                self.refined_mask.copy_from_slice(raw_mask);
            } else {
                refine_mask(
                    raw_mask,
                    &self.rgba_work,
                    &mut self.refined_mask,
                    w,
                    h,
                    (w / m.width as usize).clamp(1, 2),
                );
            }

            match &config.background {
                BackgroundMode::None | BackgroundMode::Blur(BlurIntensity::Off) => {}
                BackgroundMode::Blur(intensity) => {
                    #[cfg(debug_assertions)]
                    let refined = std::time::Instant::now();
                    self.rgba_bg.resize(rgba_len, 0);
                    self.rgba_bg.copy_from_slice(&self.rgba_work);
                    self.weighted.resize(w * h, [0; 4]);
                    foreground_aware_separable_blur_rgba(
                        &mut self.rgba_bg,
                        &mut self.weighted,
                        &self.refined_mask,
                        w,
                        h,
                        intensity.radius_px() as usize,
                    );
                    #[cfg(debug_assertions)]
                    let blurred = std::time::Instant::now();
                    composite_rgba_over_bg(&mut self.rgba_work, &self.rgba_bg, &self.refined_mask);
                    #[cfg(debug_assertions)]
                    if crate::blur_trace() {
                        eprintln!(
                            "blur cpu refine_us={} blur_us={} blend_us={}",
                            refined.duration_since(start).as_micros(),
                            blurred.duration_since(refined).as_micros(),
                            blurred.elapsed().as_micros()
                        );
                    }
                }
                BackgroundMode::SolidColor { r, g, b } => {
                    composite_rgba_over_solid(
                        &mut self.rgba_work,
                        &self.refined_mask,
                        [*r, *g, *b, 255],
                    );
                }
                BackgroundMode::Image { .. } | BackgroundMode::ImageRgba { .. } => {
                    let mut bg_copy = Vec::new();
                    if let Some(bg) =
                        self.load_background_rgba(&config.background, fmt.width, fmt.height)?
                    {
                        bg_copy.extend_from_slice(bg);
                    }
                    if !bg_copy.is_empty() {
                        composite_rgba_over_bg(&mut self.rgba_work, &bg_copy, &self.refined_mask);
                    }
                }
                BackgroundMode::Remove => {
                    for (px, &alpha) in self
                        .rgba_work
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(self.refined_mask.iter())
                    {
                        px[3] = alpha;
                    }
                }
            }
        }

        if config.soft_focus > 1e-4 {
            self.blur_tmp.resize(rgba_len, 0);
            self.rgba_bg.resize(rgba_len, 0);
            self.rgba_bg.copy_from_slice(&self.rgba_work);
            separable_box_blur_rgba(&mut self.rgba_bg, &mut self.blur_tmp, w, h, 3);
            let k = config.soft_focus.clamp(0.0, 1.0) * 0.65;
            for (dst, src) in self.rgba_work.iter_mut().zip(self.rgba_bg.iter()) {
                *dst = ((*dst as f32) * (1.0 - k) + (*src as f32) * k)
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
        }

        if !config.color.is_neutral() {
            apply_color_adjustments(&mut self.rgba_work, &config.color);
        }

        if config.auto_framing && !self.refined_mask.is_empty() {
            let crop = compute_auto_frame_crop(&self.refined_mask, w, h, self.smooth_crop);
            self.smooth_crop = Some(crop);
            apply_normalized_crop_rgba(&mut self.rgba_work, w, h, crop);
        } else {
            self.smooth_crop = None;
        }

        if config.mirror {
            mirror_rgba_horizontal(&mut self.rgba_work, w, h);
        }

        let (out_format, out_bytes) = pack_from_rgba(&self.rgba_work, fmt)?;
        let out_meta = VideoFrameMetadata {
            sequence: meta.sequence,
            timestamp_ns: meta.timestamp_ns,
            clock_domain: meta.clock_domain,
            format: out_format,
        };
        VideoFrame::from_cpu(out_meta, Arc::<[u8]>::from(out_bytes))
            .map_err(|e| EffectsError::BackendInitializationFailed(e.to_string()))
    }

    fn reset(&mut self) {
        self.refined_mask.clear();
        self.scaled_bg_cache = None;
        self.smooth_crop = None;
    }
}

pub(super) fn unpack_to_rgba(
    src: &[u8],
    fmt: &VideoFormat,
    dst: &mut [u8],
) -> Result<(), EffectsError> {
    let w = fmt.width as usize;
    let h = fmt.height as usize;
    match fmt.pixel_format {
        PixelFormat::Rgba8 => {
            let p = &fmt.planes[0];
            let off = p.offset.unwrap_or(0);
            for y in 0..h {
                let src_row = &src[off + y * p.row_stride..off + y * p.row_stride + w * 4];
                dst[y * w * 4..(y + 1) * w * 4].copy_from_slice(src_row);
            }
        }
        PixelFormat::Bgra8 => {
            let p = &fmt.planes[0];
            let off = p.offset.unwrap_or(0);
            for y in 0..h {
                let src_row = &src[off + y * p.row_stride..off + y * p.row_stride + w * 4];
                let dst_row = &mut dst[y * w * 4..(y + 1) * w * 4];
                for (s, d) in src_row
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(dst_row.as_chunks_mut::<4>().0.iter_mut())
                {
                    d[0] = s[2];
                    d[1] = s[1];
                    d[2] = s[0];
                    d[3] = s[3];
                }
            }
        }
        PixelFormat::Gray8 => {
            let p = &fmt.planes[0];
            let off = p.offset.unwrap_or(0);
            for y in 0..h {
                let src_row = &src[off + y * p.row_stride..off + y * p.row_stride + w];
                let dst_row = &mut dst[y * w * 4..(y + 1) * w * 4];
                for (&g, d) in src_row
                    .iter()
                    .zip(dst_row.as_chunks_mut::<4>().0.iter_mut())
                {
                    d[0] = g;
                    d[1] = g;
                    d[2] = g;
                    d[3] = 255;
                }
            }
        }
        PixelFormat::Nv12 => {
            let y_plane = &fmt.planes[0];
            let uv_plane = &fmt.planes[1];
            let y_off = y_plane.offset.unwrap_or(0);
            let uv_off = uv_plane.offset.unwrap_or(0);
            for row in 0..h {
                let y_row = &src[y_off + row * y_plane.row_stride..];
                let uv_row = &src[uv_off + (row / 2) * uv_plane.row_stride..];
                let dst_row = &mut dst[row * w * 4..(row + 1) * w * 4];
                for col in 0..w {
                    let y_val = y_row[col] as f32 - 16.0;
                    let uv_idx = (col / 2) * 2;
                    let u_val = uv_row[uv_idx] as f32 - 128.0;
                    let v_val = uv_row[uv_idx + 1] as f32 - 128.0;
                    let r = (1.164 * y_val + 1.596 * v_val).round().clamp(0.0, 255.0) as u8;
                    let g = (1.164 * y_val - 0.392 * u_val - 0.813 * v_val)
                        .round()
                        .clamp(0.0, 255.0) as u8;
                    let b = (1.164 * y_val + 2.017 * u_val).round().clamp(0.0, 255.0) as u8;
                    let px = &mut dst_row[col * 4..col * 4 + 4];
                    px[0] = r;
                    px[1] = g;
                    px[2] = b;
                    px[3] = 255;
                }
            }
        }
        PixelFormat::Yuyv => {
            let plane = &fmt.planes[0];
            let offset = plane.offset.unwrap_or(0);
            for row in 0..h {
                let src_row =
                    &src[offset + row * plane.row_stride..offset + row * plane.row_stride + w * 2];
                let dst_row = &mut dst[row * w * 4..(row + 1) * w * 4];
                for (pair_index, pair) in src_row.as_chunks::<4>().0.iter().enumerate() {
                    let u = f32::from(pair[1]) - 128.0;
                    let v = f32::from(pair[3]) - 128.0;
                    for (pixel_index, y_byte) in [pair[0], pair[2]].into_iter().enumerate() {
                        let y = (f32::from(y_byte) - 16.0) * 1.164;
                        let pixel = &mut dst_row[(pair_index * 2 + pixel_index) * 4..][..4];
                        pixel[0] = (y + 1.596 * v).round().clamp(0.0, 255.0) as u8;
                        pixel[1] = (y - 0.392 * u - 0.813 * v).round().clamp(0.0, 255.0) as u8;
                        pixel[2] = (y + 2.017 * u).round().clamp(0.0, 255.0) as u8;
                        pixel[3] = 255;
                    }
                }
            }
        }
        other => {
            return Err(EffectsError::UnsupportedFormat(format!(
                "unsupported format {other:?}"
            )));
        }
    }
    Ok(())
}

pub(super) fn pack_from_rgba(
    rgba: &[u8],
    orig: &VideoFormat,
) -> Result<(VideoFormat, Vec<u8>), EffectsError> {
    let w = orig.width as usize;
    let h = orig.height as usize;
    match orig.pixel_format {
        PixelFormat::Rgba8 => {
            let stride = w * 4;
            let layout = vec![VideoPlaneLayout {
                offset: Some(0),
                row_stride: stride,
                rows: h,
            }];
            let fmt = VideoFormat {
                pixel_format: PixelFormat::Rgba8,
                width: orig.width,
                height: orig.height,
                planes: layout,
                colorimetry: orig.colorimetry,
                bit_depth: orig.bit_depth,
            };
            Ok((fmt, rgba.to_vec()))
        }
        PixelFormat::Bgra8 => {
            let mut out = vec![0u8; w * h * 4];
            for (s, d) in rgba
                .as_chunks::<4>()
                .0
                .iter()
                .zip(out.as_chunks_mut::<4>().0.iter_mut())
            {
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
                d[3] = s[3];
            }
            let layout = vec![VideoPlaneLayout {
                offset: Some(0),
                row_stride: w * 4,
                rows: h,
            }];
            let fmt = VideoFormat {
                pixel_format: PixelFormat::Bgra8,
                width: orig.width,
                height: orig.height,
                planes: layout,
                colorimetry: orig.colorimetry,
                bit_depth: orig.bit_depth,
            };
            Ok((fmt, out))
        }
        PixelFormat::Gray8 => {
            let mut out = vec![0u8; w * h];
            for (s, d) in rgba.as_chunks::<4>().0.iter().zip(out.iter_mut()) {
                *d = ((0.299 * s[0] as f32 + 0.587 * s[1] as f32 + 0.114 * s[2] as f32)
                    .round()
                    .clamp(0.0, 255.0)) as u8;
            }
            let layout = vec![VideoPlaneLayout {
                offset: Some(0),
                row_stride: w,
                rows: h,
            }];
            let fmt = VideoFormat {
                pixel_format: PixelFormat::Gray8,
                width: orig.width,
                height: orig.height,
                planes: layout,
                colorimetry: orig.colorimetry,
                bit_depth: orig.bit_depth,
            };
            Ok((fmt, out))
        }
        PixelFormat::Nv12 => {
            let y_size = w * h;
            let uv_rows = h.div_ceil(2);
            let uv_stride = w.div_ceil(2) * 2;
            let mut out = vec![0u8; y_size + uv_rows * uv_stride];
            let (y_plane, uv_plane) = out.split_at_mut(y_size);
            for row in 0..h {
                for col in 0..w {
                    let px = &rgba[(row * w + col) * 4..];
                    let r = px[0] as f32;
                    let g = px[1] as f32;
                    let b = px[2] as f32;
                    let y_v = (0.257 * r + 0.504 * g + 0.098 * b + 16.0)
                        .round()
                        .clamp(0.0, 255.0) as u8;
                    y_plane[row * w + col] = y_v;
                    if row % 2 == 0 && col % 2 == 0 {
                        let u_v = (-0.148 * r - 0.291 * g + 0.439 * b + 128.0)
                            .round()
                            .clamp(0.0, 255.0) as u8;
                        let v_v = (0.439 * r - 0.368 * g - 0.071 * b + 128.0)
                            .round()
                            .clamp(0.0, 255.0) as u8;
                        let uv_idx = (row / 2) * uv_stride + (col / 2) * 2;
                        uv_plane[uv_idx] = u_v;
                        uv_plane[uv_idx + 1] = v_v;
                    }
                }
            }
            let layout = vec![
                VideoPlaneLayout {
                    offset: Some(0),
                    row_stride: w,
                    rows: h,
                },
                VideoPlaneLayout {
                    offset: Some(y_size),
                    row_stride: uv_stride,
                    rows: uv_rows,
                },
            ];
            let fmt = VideoFormat {
                pixel_format: PixelFormat::Nv12,
                width: orig.width,
                height: orig.height,
                planes: layout,
                colorimetry: orig.colorimetry,
                bit_depth: orig.bit_depth,
            };
            Ok((fmt, out))
        }
        PixelFormat::Yuyv => {
            let stride = w * 2;
            let mut out = vec![0u8; stride * h];
            for row in 0..h {
                for pair_x in (0..w).step_by(2) {
                    let p0 = &rgba[(row * w + pair_x) * 4..];
                    let p1 = &rgba[(row * w + pair_x + 1) * 4..];
                    let y0 = 0.257 * f32::from(p0[0])
                        + 0.504 * f32::from(p0[1])
                        + 0.098 * f32::from(p0[2])
                        + 16.0;
                    let y1 = 0.257 * f32::from(p1[0])
                        + 0.504 * f32::from(p1[1])
                        + 0.098 * f32::from(p1[2])
                        + 16.0;
                    let u0 = -0.148 * f32::from(p0[0]) - 0.291 * f32::from(p0[1])
                        + 0.439 * f32::from(p0[2]);
                    let u1 = -0.148 * f32::from(p1[0]) - 0.291 * f32::from(p1[1])
                        + 0.439 * f32::from(p1[2]);
                    let v0 = 0.439 * f32::from(p0[0])
                        - 0.368 * f32::from(p0[1])
                        - 0.071 * f32::from(p0[2]);
                    let v1 = 0.439 * f32::from(p1[0])
                        - 0.368 * f32::from(p1[1])
                        - 0.071 * f32::from(p1[2]);
                    let base = row * stride + pair_x * 2;
                    out[base] = y0.round().clamp(16.0, 235.0) as u8;
                    out[base + 1] = ((u0 + u1) * 0.5 + 128.0).round().clamp(16.0, 240.0) as u8;
                    out[base + 2] = y1.round().clamp(16.0, 235.0) as u8;
                    out[base + 3] = ((v0 + v1) * 0.5 + 128.0).round().clamp(16.0, 240.0) as u8;
                }
            }
            let fmt = VideoFormat {
                pixel_format: PixelFormat::Yuyv,
                width: orig.width,
                height: orig.height,
                planes: vec![VideoPlaneLayout {
                    offset: Some(0),
                    row_stride: stride,
                    rows: h,
                }],
                colorimetry: orig.colorimetry,
                bit_depth: orig.bit_depth,
            };
            Ok((fmt, out))
        }
        other => Err(EffectsError::UnsupportedFormat(format!(
            "unsupported format {other:?}"
        ))),
    }
}

// Joint bilateral refinement only on uncertain pixels. Preserve opaque thin features.
fn refine_mask(src: &[u8], rgba: &[u8], dst: &mut [u8], w: usize, h: usize, step: usize) {
    let rgb = rgba.as_chunks::<4>().0;
    for (i, &m) in src.iter().enumerate() {
        if m <= 12 || m >= 243 {
            dst[i] = if m <= 12 { 0 } else { 255 };
            continue;
        }
        let mut sum = 0.;
        let mut weight = 0.;
        for dy in -3isize..=3 {
            let y = (i / w).saturating_add_signed(dy * step as isize).min(h - 1);
            for dx in -3isize..=3 {
                let x = (i % w).saturating_add_signed(dx * step as isize).min(w - 1);
                let j = y * w + x;
                let mut d = 0.;
                for c in 0..3 {
                    let delta = rgb[i][c] as f32 - rgb[j][c] as f32;
                    d += delta * delta;
                }
                let k = (-(dx * dx + dy * dy) as f32 / (2. * 2.2 * 2.2)
                    - d / (2. * (0.085 * 255.) * (0.085 * 255.)))
                    .exp();
                sum += src[j] as f32 * k;
                weight += k;
            }
        }
        let prior = f32::from(m) / 255.;
        let foreground = mask_ramp(0.85, 0.95, prior);
        let background_ceiling = mask_ramp(0.05, 0.25, prior);
        let alpha =
            mask_ramp(0.26, 0.74, sum / (255. * weight)).clamp(foreground, background_ceiling);
        dst[i] = (255. * alpha).round() as u8;
    }
}

fn mask_ramp(low: f32, high: f32, value: f32) -> f32 {
    let t = ((value - low) / (high - low)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

// Sliding box sums carry both numerator and support through both axes.
// At the largest radius (19), 39² * 255² fits in i32.
fn foreground_aware_separable_blur_rgba(
    buf: &mut [u8],
    tmp: &mut [[i32; 4]],
    mask: &[u8],
    w: usize,
    h: usize,
    r: usize,
) {
    let pixels = buf.as_chunks_mut::<4>().0;
    let sample = |i: usize| {
        let t = ((mask[i] as f32 / 255. - 0.02) / 0.23).clamp(0., 1.);
        let weight = (255. * (1. - t * t * (3. - 2. * t))).round() as i32;
        let [r, g, b, _] = pixels[i];
        [
            r as i32 * weight,
            g as i32 * weight,
            b as i32 * weight,
            weight,
        ]
    };
    fn add(acc: &mut [i32; 4], p: [i32; 4], sign: i32) {
        for c in 0..4 {
            acc[c] += p[c] * sign;
        }
    }
    for row in (0..w * h).step_by(w) {
        let mut sum = [0; 4];
        for x in 0..r.min(w) {
            add(&mut sum, sample(row + x), 1);
        }
        for x in 0..w {
            if x + r < w {
                add(&mut sum, sample(row + x + r), 1);
            }
            if x > r {
                add(&mut sum, sample(row + x - r - 1), -1);
            }
            tmp[row + x] = sum;
        }
    }
    for x in 0..w {
        let mut sum = [0; 4];
        for y in 0..r.min(h) {
            add(&mut sum, tmp[y * w + x], 1);
        }
        for y in 0..h {
            if y + r < h {
                add(&mut sum, tmp[(y + r) * w + x], 1);
            }
            if y > r {
                add(&mut sum, tmp[(y - r - 1) * w + x], -1);
            }
            if sum[3] > 0 {
                for c in 0..3 {
                    pixels[y * w + x][c] = ((sum[c] + sum[3] / 2) / sum[3]) as u8;
                }
            }
        }
    }
}

fn separable_box_blur_rgba(buf: &mut [u8], tmp: &mut [u8], w: usize, h: usize, radius: usize) {
    if radius == 0 || w == 0 || h == 0 {
        return;
    }
    let r = radius.min(w.max(h));
    // Horizontal pass: buf -> tmp
    for y in 0..h {
        let row_off = y * w * 4;
        for x in 0..w {
            let x_start = x.saturating_sub(r);
            let x_end = (x + r).min(w - 1);
            let count = (x_end - x_start + 1) as u32;
            let mut acc = [0u32; 4];
            for xx in x_start..=x_end {
                let p = &buf[row_off + xx * 4..];
                acc[0] += p[0] as u32;
                acc[1] += p[1] as u32;
                acc[2] += p[2] as u32;
                acc[3] += p[3] as u32;
            }
            let d = &mut tmp[row_off + x * 4..row_off + x * 4 + 4];
            d[0] = (acc[0] / count) as u8;
            d[1] = (acc[1] / count) as u8;
            d[2] = (acc[2] / count) as u8;
            d[3] = (acc[3] / count) as u8;
        }
    }
    // Vertical pass: tmp -> buf
    for x in 0..w {
        for y in 0..h {
            let y_start = y.saturating_sub(r);
            let y_end = (y + r).min(h - 1);
            let count = (y_end - y_start + 1) as u32;
            let mut acc = [0u32; 4];
            for yy in y_start..=y_end {
                let p = &tmp[(yy * w + x) * 4..];
                acc[0] += p[0] as u32;
                acc[1] += p[1] as u32;
                acc[2] += p[2] as u32;
                acc[3] += p[3] as u32;
            }
            let d = &mut buf[(y * w + x) * 4..(y * w + x) * 4 + 4];
            d[0] = (acc[0] / count) as u8;
            d[1] = (acc[1] / count) as u8;
            d[2] = (acc[2] / count) as u8;
            d[3] = (acc[3] / count) as u8;
        }
    }
}

fn composite_rgba_over_bg(fg: &mut [u8], bg: &[u8], mask: &[u8]) {
    for ((f, b), &m) in fg
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(bg.as_chunks::<4>().0.iter())
        .zip(mask.iter())
    {
        let a = m as u16;
        let inv = 255 - a;
        f[0] = ((f[0] as u16 * a + b[0] as u16 * inv) / 255) as u8;
        f[1] = ((f[1] as u16 * a + b[1] as u16 * inv) / 255) as u8;
        f[2] = ((f[2] as u16 * a + b[2] as u16 * inv) / 255) as u8;
    }
}

fn composite_rgba_over_solid(fg: &mut [u8], mask: &[u8], solid: [u8; 4]) {
    for (f, &m) in fg.as_chunks_mut::<4>().0.iter_mut().zip(mask.iter()) {
        let a = m as u16;
        let inv = 255 - a;
        f[0] = ((f[0] as u16 * a + solid[0] as u16 * inv) / 255) as u8;
        f[1] = ((f[1] as u16 * a + solid[1] as u16 * inv) / 255) as u8;
        f[2] = ((f[2] as u16 * a + solid[2] as u16 * inv) / 255) as u8;
    }
}

fn apply_color_adjustments(rgba: &mut [u8], adj: &ColorAdjustments) {
    let inv_gamma = 1.0 / adj.gamma.max(0.1);
    for px in rgba.as_chunks_mut::<4>().0.iter_mut() {
        let mut r = px[0] as f32 / 255.0;
        let mut g = px[1] as f32 / 255.0;
        let mut b = px[2] as f32 / 255.0;

        if (adj.gamma - 1.0).abs() > 1e-4 {
            r = r.powf(inv_gamma);
            g = g.powf(inv_gamma);
            b = b.powf(inv_gamma);
        }

        r = ((r - 0.5) * adj.contrast + 0.5) + adj.brightness;
        g = ((g - 0.5) * adj.contrast + 0.5) + adj.brightness;
        b = ((b - 0.5) * adj.contrast + 0.5) + adj.brightness;

        if (adj.saturation - 1.0).abs() > 1e-4 {
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            r = luma + (r - luma) * adj.saturation;
            g = luma + (g - luma) * adj.saturation;
            b = luma + (b - luma) * adj.saturation;
        }

        px[0] = (r.clamp(0.0, 1.0) * 255.0).round() as u8;
        px[1] = (g.clamp(0.0, 1.0) * 255.0).round() as u8;
        px[2] = (b.clamp(0.0, 1.0) * 255.0).round() as u8;
    }
}

/// Computes a temporally smoothed, aspect-ratio-preserving normalized crop
/// `[crop_x0, crop_y0, crop_scale]` in `0.0..=1.0` centered on the detected
/// person's head and upper torso.
pub(crate) fn compute_auto_frame_crop(
    mask: &[u8],
    mw: usize,
    mh: usize,
    prev_crop: Option<[f32; 3]>,
) -> [f32; 3] {
    if mw < 8 || mh < 8 || mask.len() < mw * mh {
        return prev_crop.unwrap_or([0.0, 0.0, 1.0]);
    }
    let step = if mw > 256 { 2 } else { 1 };
    let mut min_x = mw;
    let mut min_y = mh;
    let mut max_x = 0usize;
    let mut max_y = 0usize;
    let mut sum_x = 0u64;
    let mut count = 0u64;

    let mut y = 0;
    while y < mh {
        let row = &mask[y * mw..(y + 1) * mw];
        let mut x = 0;
        while x < mw {
            if row[x] >= 128 {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
                sum_x += x as u64;
                count += 1;
            }
            x += step;
        }
        y += step;
    }

    if count < 8 {
        return prev_crop.unwrap_or([0.0, 0.0, 1.0]);
    }

    let span_x = (max_x - min_x + 1) as f32 / mw as f32;
    let span_y = (max_y - min_y + 1) as f32 / mh as f32;
    let head_y = min_y as f32 / mh as f32;
    let bottom_y = max_y as f32 / mh as f32;
    let cx = (sum_x as f64 / count as f64) as f32 / mw as f32;
    let cy = ((min_y + max_y) as f32 * 0.5) / mh as f32;

    // Aspect-preserving normalized zoom (1.28x - 1.82x) so Auto Framing
    // smoothly centers and punches in without distorting facial proportions.
    let target_scale = (span_x * 1.40).max(span_y * 1.05).clamp(0.55, 0.78);
    let target_x0 = (cx - 0.5 * target_scale).clamp(0.0, 1.0 - target_scale);
    let target_y0 = if bottom_y > 0.85 {
        // Webcam framing where torso meets bottom edge: keep ~14% headroom above head.
        (head_y - 0.14 * target_scale).clamp(0.0, 1.0 - target_scale)
    } else {
        (cy - 0.52 * target_scale).clamp(0.0, 1.0 - target_scale)
    };

    if let Some([px0, py0, ps]) = prev_crop {
        let alpha = 0.18f32;
        let s = (ps + (target_scale - ps) * alpha).clamp(0.55, 1.0);
        let x0 = (px0 + (target_x0 - px0) * alpha).clamp(0.0, 1.0 - s);
        let y0 = (py0 + (target_y0 - py0) * alpha).clamp(0.0, 1.0 - s);
        [x0, y0, s]
    } else {
        [target_x0, target_y0, target_scale]
    }
}

fn apply_normalized_crop_rgba(rgba: &mut [u8], w: usize, h: usize, crop: [f32; 3]) {
    let [cx0, cy0, scale] = crop;
    if scale >= 0.999 || w < 8 || h < 8 {
        return;
    }
    let target_w = ((w as f32 * scale).round() as usize).clamp(4, w);
    let target_h = ((h as f32 * scale).round() as usize).clamp(4, h);
    let x0 = ((cx0 * w as f32).round() as usize).min(w - target_w);
    let y0 = ((cy0 * h as f32).round() as usize).min(h - target_h);

    let mut cropped = vec![0u8; target_w * target_h * 4];
    for row in 0..target_h {
        let src_start = ((y0 + row) * w + x0) * 4;
        let dst_start = row * target_w * 4;
        cropped[dst_start..dst_start + target_w * 4]
            .copy_from_slice(&rgba[src_start..src_start + target_w * 4]);
    }
    let scaled = resize_rgba(
        &cropped,
        target_w as u32,
        target_h as u32,
        w as u32,
        h as u32,
    );
    rgba.copy_from_slice(&scaled);
}

fn mirror_rgba_horizontal(rgba: &mut [u8], w: usize, h: usize) {
    for y in 0..h {
        let row = &mut rgba[y * w * 4..(y + 1) * w * 4];
        for x in 0..w / 2 {
            let opp = w - 1 - x;
            for c in 0..4 {
                row.swap(x * 4 + c, opp * 4 + c);
            }
        }
    }
}

/// Center-crops and SIMD-resizes `src` to fill `dw x dh` without distortion
/// (equivalent to CSS `object-fit: cover`).
pub(crate) fn resize_rgba_cover(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32) -> Vec<u8> {
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 {
        return vec![0u8; (dw as usize) * (dh as usize) * 4];
    }
    if sw == dw && sh == dh {
        return src.to_vec();
    }
    let src_aspect = sw as f64 / sh as f64;
    let dst_aspect = dw as f64 / dh as f64;
    let (crop_x, crop_y, crop_w, crop_h) = if (src_aspect - dst_aspect).abs() < 1e-3 {
        (0u32, 0u32, sw, sh)
    } else if src_aspect > dst_aspect {
        let cw = ((sh as f64 * dst_aspect).round() as u32).clamp(1, sw);
        ((sw - cw) / 2, 0, cw, sh)
    } else {
        let ch = ((sw as f64 / dst_aspect).round() as u32).clamp(1, sh);
        (0, (sh - ch) / 2, sw, ch)
    };

    if crop_x == 0 && crop_y == 0 && crop_w == sw && crop_h == sh {
        return resize_rgba(src, sw, sh, dw, dh);
    }

    let mut cropped = vec![0u8; (crop_w as usize) * (crop_h as usize) * 4];
    let row_bytes = (crop_w as usize) * 4;
    for y in 0..crop_h as usize {
        let src_off = ((crop_y as usize + y) * sw as usize + crop_x as usize) * 4;
        let dst_off = y * row_bytes;
        cropped[dst_off..dst_off + row_bytes].copy_from_slice(&src[src_off..src_off + row_bytes]);
    }
    resize_rgba(&cropped, crop_w, crop_h, dw, dh)
}

fn resize_rgba(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32) -> Vec<u8> {
    use fast_image_resize::{PixelType, Resizer, images::Image};
    let mut src_owned = src.to_vec();
    if let Ok(src_img) = Image::from_slice_u8(sw, sh, &mut src_owned, PixelType::U8x4) {
        let mut dst_img = Image::new(dw, dh, PixelType::U8x4);
        let mut resizer = Resizer::new();
        if resizer.resize(&src_img, &mut dst_img, None).is_ok() {
            return dst_img.into_vec();
        }
    }
    let mut out = vec![0u8; (dw as usize) * (dh as usize) * 4];
    for y in 0..dh as usize {
        let sy = (y * sh as usize / dh as usize).min(sh as usize - 1);
        for x in 0..dw as usize {
            let sx = (x * sw as usize / dw as usize).min(sw as usize - 1);
            let s = (sy * sw as usize + sx) * 4;
            let d = (y * dw as usize + x) * 4;
            out[d..d + 4].copy_from_slice(&src[s..s + 4]);
        }
    }
    out
}

fn resize_gray(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32) -> Vec<u8> {
    let src = image::GrayImage::from_raw(sw, sh, src.to_vec()).expect("validated mask");
    image::imageops::resize(&src, dw, dh, image::imageops::FilterType::Triangle).into_raw()
}
