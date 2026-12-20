//! Cross-platform pure-Rust neural person segmenter powered by `tract-onnx`
//! and embedded MediaPipe Selfie Segmenter ONNX models (Apache-2.0).
//!
//! Executes the exact same neural network graph, weights, preprocessing, and
//! mask calibration identically on macOS, Windows, and Linux with zero external
//! C++ runtime binaries or downloads.

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::{Arc, OnceLock};

use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use superiorteams_media_core::frame::{PixelFormat, VideoFormat, VideoFrame};
use tract_onnx::prelude::*;
use tract_onnx::tract_hir::infer::InferenceModelExt;

use crate::application::ports::outbound::{PersonSegmentationPort, SegmentationMask};
use crate::domain::compute::{HardwareBackend, QualityProfile};
use crate::domain::errors::EffectsError;

static SQUARE_MODEL_BYTES: &[u8] =
    include_bytes!("../../../../models/selfie_segmenter_square.onnx");
static LANDSCAPE_MODEL_BYTES: &[u8] =
    include_bytes!("../../../../models/selfie_segmenter_landscape.onnx");

type TractPlan = TypedRunnableModel;

static SQUARE_PLAN: OnceLock<Result<Arc<TractPlan>, String>> = OnceLock::new();
static LANDSCAPE_PLAN: OnceLock<Result<Arc<TractPlan>, String>> = OnceLock::new();

/// Embedded MediaPipe Selfie Segmenter ONNX input variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SelfieModelVariant {
    /// `256 x 256` input — higher vertical detail for hair, glasses, and portrait frames.
    Square,
    /// `256 x 144` input — ~2x faster inference for 16:9 landscape webcam feeds.
    Landscape,
}

impl SelfieModelVariant {
    /// Input `(width, height)` expected by the ONNX model.
    pub fn dims(self) -> (usize, usize) {
        match self {
            Self::Square => (256, 256),
            Self::Landscape => (256, 144),
        }
    }

    pub(crate) fn model_bytes(self) -> &'static [u8] {
        match self {
            Self::Square => SQUARE_MODEL_BYTES,
            Self::Landscape => LANDSCAPE_MODEL_BYTES,
        }
    }
}

pub(crate) fn calibrated_mask(
    alphas: &[f32],
    width: usize,
    height: usize,
    timestamp_ns: u64,
) -> Result<SegmentationMask, EffectsError> {
    let expected = width.checked_mul(height).ok_or_else(|| {
        EffectsError::InferenceFailed("segmentation output dimensions overflow".to_owned())
    })?;
    if alphas.len() != expected {
        return Err(EffectsError::InferenceFailed(format!(
            "unexpected mask element count {}, expected {expected}",
            alphas.len()
        )));
    }

    // The graph already ends in sigmoid. Reject corrupt results so the next
    // backend retries this exact frame instead of blurring the entire scene.
    if alphas.iter().any(|x| !(0.0..=1.0).contains(x)) {
        return Err(EffectsError::InferenceFailed(
            "invalid sigmoid output".into(),
        ));
    }
    let data = alphas.iter().map(|&v| (v * 255.).round() as u8).collect();

    Ok(SegmentationMask {
        is_alpha_matte: false,
        width: width as u32,
        height: height as u32,
        timestamp_ns,
        data,
    })
}

fn compile_plan(variant: SelfieModelVariant) -> Result<Arc<TractPlan>, String> {
    let (mw, mh) = variant.dims();
    let mut reader = Cursor::new(variant.model_bytes());
    let mut model = tract_onnx::onnx()
        .model_for_read(&mut reader)
        .map_err(|e| format!("failed to parse selfie segmenter ONNX graph: {e}"))?
        .with_input_fact(0, f32::fact([1, 3, mh, mw]).into())
        .map_err(|e| format!("failed to bind segmenter input shape: {e}"))?;

    let batch_sym = model.symbols.sym("batch_size");
    let mut subs = HashMap::new();
    subs.insert(batch_sym, TDim::Val(1));
    model
        .set_symbols(&subs)
        .map_err(|e| format!("failed to concretize segmenter batch symbol: {e}"))?;

    model
        .into_optimized()
        .map_err(|e| format!("failed to optimize selfie segmenter graph: {e}"))?
        .into_runnable()
        .map_err(|e| format!("failed to compile selfie segmenter plan: {e}"))
}

fn cached_plan(variant: SelfieModelVariant) -> Result<Arc<TractPlan>, EffectsError> {
    let cell = match variant {
        SelfieModelVariant::Square => &SQUARE_PLAN,
        SelfieModelVariant::Landscape => &LANDSCAPE_PLAN,
    };
    cell.get_or_init(|| compile_plan(variant))
        .clone()
        .map_err(EffectsError::ModelIncompatible)
}

/// Real cross-platform neural person segmenter executing MediaPipe Selfie
/// Segmenter in pure Rust via `tract-onnx`.
pub struct TractNeuralSegmenter {
    square_plan: Arc<TractPlan>,
    landscape_plan: Option<Arc<TractPlan>>,
    pinned_variant: Option<SelfieModelVariant>,
    quality: QualityProfile,
    preprocessor: FrameInputPreprocessor,
    inferences_completed: u64,
}

/// Reusable frame-to-model input conversion shared by CPU and Linux accelerator
/// segmenters. Keeping this at the adapter boundary makes every backend consume
/// the same pixel layout, range, and resize calibration.
pub(crate) struct FrameInputPreprocessor {
    resizer: Resizer,
    packed_scratch: Vec<u8>,
    resized_scratch: Vec<u8>,
    input_nchw: Vec<f32>,
}

impl FrameInputPreprocessor {
    pub(crate) fn new() -> Self {
        Self {
            resizer: Resizer::new(),
            packed_scratch: Vec::new(),
            resized_scratch: Vec::new(),
            input_nchw: Vec::new(),
        }
    }

    pub(crate) fn input(&self) -> &[f32] {
        &self.input_nchw
    }

    pub(crate) fn prepare_input_nchw(
        &mut self,
        bytes: &[u8],
        fmt: &VideoFormat,
        mw: usize,
        mh: usize,
    ) -> Result<(), EffectsError> {
        if fmt.width == 0 || fmt.height == 0 {
            return Err(EffectsError::InvalidConfiguration("empty frame".into()));
        }
        #[cfg(debug_assertions)]
        if crate::blur_trace() {
            eprintln!(
                "blur model={}x{} source={}x{} resize=stretch",
                mw, mh, fmt.width, fmt.height
            );
        }
        // This matches MediaPipe's ImageToTensorCalculator configuration for
        // both bundled models: keep_aspect_ratio=false. Stretch the full camera
        // frame to the model tensor, and later scale the full output mask back
        // to the full frame. Letterboxing here changes the model's learned
        // geometry and causes large foreground regions to disappear.
        self.resize_input(bytes, fmt, mw, mh)
    }

    fn resize_input(
        &mut self,
        src_bytes: &[u8],
        fmt: &VideoFormat,
        mw: usize,
        mh: usize,
    ) -> Result<(), EffectsError> {
        let n = mw * mh;
        self.input_nchw.resize(3 * n, 0.0);

        match fmt.pixel_format {
            PixelFormat::Rgba8 | PixelFormat::Bgra8 => {
                pack_and_resize_plane(
                    src_bytes,
                    fmt,
                    4,
                    PixelType::U8x4,
                    mw,
                    mh,
                    &mut self.packed_scratch,
                    &mut self.resized_scratch,
                    &mut self.resizer,
                )?;
                const INV_255: f32 = 1.0 / 255.0;
                let (r_plane, rest) = self.input_nchw.split_at_mut(n);
                let (g_plane, b_plane) = rest.split_at_mut(n);
                let is_bgra = fmt.pixel_format == PixelFormat::Bgra8;

                for (i, px) in self.resized_scratch.as_chunks::<4>().0.iter().enumerate() {
                    if is_bgra {
                        r_plane[i] = f32::from(px[2]) * INV_255;
                        g_plane[i] = f32::from(px[1]) * INV_255;
                        b_plane[i] = f32::from(px[0]) * INV_255;
                    } else {
                        r_plane[i] = f32::from(px[0]) * INV_255;
                        g_plane[i] = f32::from(px[1]) * INV_255;
                        b_plane[i] = f32::from(px[2]) * INV_255;
                    }
                }
                Ok(())
            }
            PixelFormat::Gray8 => {
                pack_and_resize_plane(
                    src_bytes,
                    fmt,
                    1,
                    PixelType::U8,
                    mw,
                    mh,
                    &mut self.packed_scratch,
                    &mut self.resized_scratch,
                    &mut self.resizer,
                )?;
                const INV_255: f32 = 1.0 / 255.0;
                let (r_plane, rest) = self.input_nchw.split_at_mut(n);
                let (g_plane, b_plane) = rest.split_at_mut(n);
                for (i, &luma) in self.resized_scratch.iter().enumerate() {
                    let v = f32::from(luma) * INV_255;
                    r_plane[i] = v;
                    g_plane[i] = v;
                    b_plane[i] = v;
                }
                Ok(())
            }
            PixelFormat::Nv12 => prepare_nv12_nchw(src_bytes, fmt, mw, mh, &mut self.input_nchw),
            PixelFormat::Yuyv => prepare_yuyv_nchw(src_bytes, fmt, mw, mh, &mut self.input_nchw),
            other => Err(EffectsError::UnsupportedFormat(format!(
                "neural segmenter does not support pixel format {other:?}"
            ))),
        }
    }
}

impl TractNeuralSegmenter {
    /// Builds a neural person segmenter with adaptive quality (`Square` 256x256
    /// for `Auto`/`High`/`Ultra`, `Landscape` 256x144 for `Low`/`Medium`).
    pub fn new() -> Result<Self, EffectsError> {
        Self::with_quality(QualityProfile::Auto)
    }

    /// Builds a neural person segmenter configured with an initial [`QualityProfile`].
    pub fn with_quality(quality: QualityProfile) -> Result<Self, EffectsError> {
        Self::build_with_options(None, quality)
    }

    /// Builds a neural person segmenter pinned to a specific [`SelfieModelVariant`].
    pub fn with_variant(variant: SelfieModelVariant) -> Result<Self, EffectsError> {
        Self::build_with_options(Some(variant), QualityProfile::Auto)
    }

    fn build_with_options(
        pinned_variant: Option<SelfieModelVariant>,
        quality: QualityProfile,
    ) -> Result<Self, EffectsError> {
        let square_plan = cached_plan(SelfieModelVariant::Square)?;
        let need_landscape = pinned_variant == Some(SelfieModelVariant::Landscape)
            || matches!(quality, QualityProfile::Low | QualityProfile::Medium);
        let landscape_plan = if need_landscape {
            Some(cached_plan(SelfieModelVariant::Landscape)?)
        } else {
            None
        };
        Ok(Self {
            square_plan,
            landscape_plan,
            pinned_variant,
            quality,
            preprocessor: FrameInputPreprocessor::new(),
            inferences_completed: 0,
        })
    }

    /// Number of completed neural inference calls since construction.
    pub fn inferences_completed(&self) -> u64 {
        self.inferences_completed
    }

    /// Returns the model variant that would run for a frame of size `(w, h)`.
    pub fn select_variant(&self, w: u32, h: u32) -> SelfieModelVariant {
        if let Some(pinned) = self.pinned_variant {
            return pinned;
        }
        if w >= h && matches!(self.quality, QualityProfile::Low | QualityProfile::Medium) {
            SelfieModelVariant::Landscape
        } else {
            SelfieModelVariant::Square
        }
    }

    fn plan_for(&mut self, variant: SelfieModelVariant) -> Result<Arc<TractPlan>, EffectsError> {
        match variant {
            SelfieModelVariant::Square => Ok(Arc::clone(&self.square_plan)),
            SelfieModelVariant::Landscape => {
                if let Some(plan) = &self.landscape_plan {
                    Ok(Arc::clone(plan))
                } else {
                    let plan = cached_plan(SelfieModelVariant::Landscape)?;
                    self.landscape_plan = Some(Arc::clone(&plan));
                    Ok(plan)
                }
            }
        }
    }
}

fn prepare_yuyv_nchw(
    src: &[u8],
    fmt: &VideoFormat,
    model_width: usize,
    model_height: usize,
    output: &mut [f32],
) -> Result<(), EffectsError> {
    let width = fmt.width as usize;
    let height = fmt.height as usize;
    let Some(plane) = fmt.planes.first() else {
        return Err(EffectsError::UnsupportedFormat(
            "YUYV frame has no luma/chroma plane".into(),
        ));
    };
    let required =
        plane
            .offset
            .unwrap_or(0)
            .checked_add(plane.row_stride.checked_mul(height).ok_or_else(|| {
                EffectsError::UnsupportedFormat("YUYV plane size overflow".into())
            })?)
            .ok_or_else(|| EffectsError::UnsupportedFormat("YUYV frame size overflow".into()))?;
    if width == 0 || height == 0 || !width.is_multiple_of(2) || src.len() < required {
        return Err(EffectsError::UnsupportedFormat(
            "YUYV frame geometry or storage is invalid".into(),
        ));
    }

    let pixels = model_width * model_height;
    if output.len() != 3 * pixels {
        return Err(EffectsError::UnsupportedFormat(
            "YUYV model tensor has an invalid size".into(),
        ));
    }
    let (red, rest) = output.split_at_mut(pixels);
    let (green, blue) = rest.split_at_mut(pixels);
    const INV_255: f32 = 1.0 / 255.0;
    for model_y in 0..model_height {
        let y = ((2 * model_y + 1) * height / (2 * model_height)).min(height - 1);
        let row_offset = plane.offset.unwrap_or(0) + y * plane.row_stride;
        for model_x in 0..model_width {
            let x = ((2 * model_x + 1) * width / (2 * model_width)).min(width - 1);
            let pair_offset = row_offset + (x / 2) * 4;
            let y_byte = src[pair_offset + if x.is_multiple_of(2) { 0 } else { 2 }];
            let u = f32::from(src[pair_offset + 1]) - 128.0;
            let v = f32::from(src[pair_offset + 3]) - 128.0;
            let luma = (f32::from(y_byte) - 16.0) * 1.164;
            let index = model_y * model_width + model_x;
            red[index] = (luma + 1.596 * v).clamp(0.0, 255.0) * INV_255;
            green[index] = (luma - 0.392 * u - 0.813 * v).clamp(0.0, 255.0) * INV_255;
            blue[index] = (luma + 2.017 * u).clamp(0.0, 255.0) * INV_255;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn pack_and_resize_plane(
    src_bytes: &[u8],
    fmt: &VideoFormat,
    bpp: usize,
    pixel_type: PixelType,
    mw: usize,
    mh: usize,
    packed: &mut Vec<u8>,
    resized: &mut Vec<u8>,
    resizer: &mut Resizer,
) -> Result<(), EffectsError> {
    let w = fmt.width as usize;
    let h = fmt.height as usize;
    let plane = fmt.planes.first().ok_or_else(|| {
        EffectsError::InvalidConfiguration("missing single-plane layout".to_owned())
    })?;
    let off = plane.offset.unwrap_or(0);
    let row_bytes = w * bpp;
    if plane.row_stride < row_bytes
        || src_bytes.len() < off + (h - 1) * plane.row_stride + row_bytes
    {
        return Err(EffectsError::InvalidConfiguration(
            "frame buffer truncated relative to plane layout".to_owned(),
        ));
    }

    let tight_slice: &[u8] = if plane.row_stride == row_bytes && off == 0 {
        &src_bytes[..h * row_bytes]
    } else {
        packed.resize(h * row_bytes, 0);
        for y in 0..h {
            let s = off + y * plane.row_stride;
            packed[y * row_bytes..(y + 1) * row_bytes]
                .copy_from_slice(&src_bytes[s..s + row_bytes]);
        }
        packed
    };

    resized.resize(mw * mh * bpp, 0);
    if w == mw && h == mh {
        resized.copy_from_slice(tight_slice);
        return Ok(());
    }

    let src_img = ImageRef::new(fmt.width, fmt.height, tight_slice, pixel_type).map_err(|e| {
        EffectsError::InvalidConfiguration(format!("invalid source image for resize: {e}"))
    })?;
    let mut dst_img =
        Image::from_slice_u8(mw as u32, mh as u32, resized, pixel_type).map_err(|e| {
            EffectsError::InvalidConfiguration(format!("invalid destination image for resize: {e}"))
        })?;
    let opts = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Bilinear));
    resizer
        .resize(&src_img, &mut dst_img, Some(&opts))
        .map_err(|e| EffectsError::InferenceFailed(format!("SIMD frame resize failed: {e}")))
}

fn prepare_nv12_nchw(
    src_bytes: &[u8],
    fmt: &VideoFormat,
    mw: usize,
    mh: usize,
    input_nchw: &mut [f32],
) -> Result<(), EffectsError> {
    if fmt.planes.len() < 2 {
        return Err(EffectsError::InvalidConfiguration(
            "NV12 frame requires at least 2 planes".to_owned(),
        ));
    }
    let w = fmt.width as usize;
    let h = fmt.height as usize;
    let y_plane = &fmt.planes[0];
    let uv_plane = &fmt.planes[1];
    let y_off = y_plane.offset.unwrap_or(0);
    let uv_off = uv_plane.offset.unwrap_or(0);
    let uv_rows = h.div_ceil(2);

    if y_plane.row_stride < w
        || uv_plane.row_stride < w.next_multiple_of(2)
        || src_bytes.len() < y_off + (h - 1) * y_plane.row_stride + w
        || src_bytes.len() < uv_off + (uv_rows - 1) * uv_plane.row_stride + w.next_multiple_of(2)
    {
        return Err(EffectsError::InvalidConfiguration(
            "NV12 frame buffer truncated".to_owned(),
        ));
    }

    let n = mw * mh;
    let (r_plane, rest) = input_nchw.split_at_mut(n);
    let (g_plane, b_plane) = rest.split_at_mut(n);

    for my in 0..mh {
        let fy = ((my as f32 + 0.5) * h as f32 / mh as f32 - 0.5).clamp(0.0, (h - 1) as f32);
        let sy = fy.round() as usize;
        let y_row = &src_bytes[y_off + sy * y_plane.row_stride..];
        let uv_row = &src_bytes[uv_off + (sy / 2) * uv_plane.row_stride..];
        let row_dst = my * mw;

        for mx in 0..mw {
            let fx = ((mx as f32 + 0.5) * w as f32 / mw as f32 - 0.5).clamp(0.0, (w - 1) as f32);
            let sx = fx.round() as usize;
            let y_val = f32::from(y_row[sx]) - 16.0;
            let uv_idx = (sx / 2) * 2;
            let u_val = f32::from(uv_row[uv_idx]) - 128.0;
            let v_val = f32::from(uv_row[uv_idx + 1]) - 128.0;

            let idx = row_dst + mx;
            r_plane[idx] = ((1.164 * y_val + 1.596 * v_val) / 255.0).clamp(0.0, 1.0);
            g_plane[idx] =
                ((1.164 * y_val - 0.392 * u_val - 0.813 * v_val) / 255.0).clamp(0.0, 1.0);
            b_plane[idx] = ((1.164 * y_val + 2.017 * u_val) / 255.0).clamp(0.0, 1.0);
        }
    }
    Ok(())
}

impl PersonSegmentationPort for TractNeuralSegmenter {
    fn backend(&self) -> HardwareBackend {
        if cfg!(any(target_arch = "aarch64", target_arch = "x86_64")) {
            HardwareBackend::CpuSimd
        } else {
            HardwareBackend::CpuScalar
        }
    }

    fn set_quality(&mut self, quality: QualityProfile) {
        self.quality = quality;
    }

    fn segment(&mut self, frame: &VideoFrame) -> Result<SegmentationMask, EffectsError> {
        let meta = frame.metadata();
        let fmt = &meta.format;
        if fmt.width == 0 || fmt.height == 0 {
            return Err(EffectsError::InvalidConfiguration(
                "cannot segment zero-sized frame".to_owned(),
            ));
        }
        let Some(src_bytes) = frame.cpu_bytes() else {
            return Err(EffectsError::UnsupportedFormat(
                "TractNeuralSegmenter requires CPU-accessible frame bytes".to_owned(),
            ));
        };

        let variant = self.select_variant(fmt.width, fmt.height);
        let (mw, mh) = variant.dims();
        self.preprocessor
            .prepare_input_nchw(src_bytes, fmt, mw, mh)?;

        let plan = self.plan_for(variant)?;
        let tensor =
            Tensor::from_shape(&[1, 3, mh, mw], self.preprocessor.input()).map_err(|e| {
                EffectsError::InferenceFailed(format!("failed to construct input tensor: {e}"))
            })?;
        let outputs = plan
            .run(tvec!(tensor.into()))
            .map_err(|e| EffectsError::InferenceFailed(format!("neural inference failed: {e}")))?;

        let alphas = outputs
            .first()
            .ok_or_else(|| {
                EffectsError::InferenceFailed("segmenter returned zero output tensors".to_owned())
            })?
            .to_plain_array_view::<f32>()
            .map_err(|e| {
                EffectsError::InferenceFailed(format!("unexpected output tensor dtype: {e}"))
            })?;

        let alpha_slice = alphas.as_slice().ok_or_else(|| {
            EffectsError::InferenceFailed("segmenter output tensor is non-contiguous".to_owned())
        })?;

        self.inferences_completed += 1;
        calibrated_mask(alpha_slice, mw, mh, meta.timestamp_ns)
    }

    fn reset(&mut self) {}
}

/// Reproduce the exact preprocessed tensor for offline inspection.
#[cfg(debug_assertions)]
pub fn inspect_input(
    frame: &VideoFrame,
    variant: SelfieModelVariant,
) -> Result<image::RgbImage, EffectsError> {
    let mut processor = FrameInputPreprocessor::new();
    let (w, h) = variant.dims();
    processor.prepare_input_nchw(
        frame
            .cpu_bytes()
            .ok_or_else(|| EffectsError::UnsupportedFormat("expected CPU pixels".into()))?,
        &frame.metadata().format,
        w,
        h,
    )?;
    Ok(image::RgbImage::from_fn(w as u32, h as u32, |x, y| {
        image::Rgb(std::array::from_fn(|c| {
            (processor.input()[(c * h + y as usize) * w + x as usize] * 255.).round() as u8
        }))
    }))
}
