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
use superiorteams_media_core::frame::{
    ColorRange, MatrixCoefficients, PixelFormat, VideoFormat, VideoFrame,
};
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

    // The graph already ends in sigmoid. Keep its f32 probabilities intact for
    // edge-aware and temporal processing; make the legacy 8-bit view only for
    // consumers that cannot use floating-point masks.
    if alphas
        .iter()
        .any(|x| !x.is_finite() || !(0.0..=1.0).contains(x))
    {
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
        probabilities: Some(alphas.to_vec()),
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
    if width == 0
        || height == 0
        || !width.is_multiple_of(2)
        || plane.row_stride < width * 2
        || src.len() < required
    {
        return Err(EffectsError::UnsupportedFormat(
            "YUYV frame geometry or storage is invalid".into(),
        ));
    }

    let offset = plane.offset.unwrap_or(0);
    fill_yuv_nchw(fmt, model_width, model_height, output, |x, y| {
        let luma = bilinear_sample(x, y, &mut |sample_x, sample_y| {
            let x = sample_x.min(width - 1);
            let y = sample_y.min(height - 1);
            let pair = offset + y * plane.row_stride + (x / 2) * 4;
            (
                f32::from(src[pair + if x.is_multiple_of(2) { 0 } else { 2 }]),
                0.0,
                0.0,
            )
        })
        .0;
        // In packed 4:2:2, each chroma sample is centered between its two
        // luma samples. Keep that phase when resizing to the model grid.
        let chroma_x = ((x - 0.5) / 2.0).clamp(0.0, (width / 2 - 1) as f32);
        let chroma = bilinear_sample(chroma_x, y, &mut |sample_x, sample_y| {
            let cx = sample_x.min(width / 2 - 1);
            let cy = sample_y.min(height - 1);
            let pair = offset + cy * plane.row_stride + cx * 4;
            (0.0, f32::from(src[pair + 1]), f32::from(src[pair + 3]))
        });
        (luma, chroma.1, chroma.2)
    })?;
    Ok(())
}

#[derive(Clone, Copy)]
struct YuvToRgbCoefficients {
    y_offset: f32,
    y_scale: f32,
    u_scale: f32,
    v_scale: f32,
    rv: f32,
    gu: f32,
    gv: f32,
    bu: f32,
}

fn yuv_to_rgb_coefficients(fmt: &VideoFormat) -> YuvToRgbCoefficients {
    let limited = fmt.colorimetry.range != ColorRange::Full;
    let (rv, gu, gv, bu) = match fmt.colorimetry.matrix {
        MatrixCoefficients::Bt709 => (1.5748, -0.1873, -0.4681, 1.8556),
        MatrixCoefficients::Bt2020 => (1.4746, -0.16455, -0.57135, 1.8814),
        MatrixCoefficients::Bt601 | MatrixCoefficients::Identity => {
            (1.402, -0.3441, -0.7141, 1.772)
        }
        MatrixCoefficients::Unknown if fmt.height >= 720 => (1.5748, -0.1873, -0.4681, 1.8556),
        MatrixCoefficients::Unknown => (1.402, -0.3441, -0.7141, 1.772),
    };
    YuvToRgbCoefficients {
        y_offset: if limited { 16.0 } else { 0.0 },
        y_scale: if limited { 255.0 / 219.0 } else { 1.0 },
        u_scale: if limited { 255.0 / 224.0 } else { 1.0 },
        v_scale: if limited { 255.0 / 224.0 } else { 1.0 },
        rv,
        gu,
        gv,
        bu,
    }
}

fn fill_yuv_nchw(
    fmt: &VideoFormat,
    model_width: usize,
    model_height: usize,
    output: &mut [f32],
    mut sample_yuv: impl FnMut(f32, f32) -> (f32, f32, f32),
) -> Result<(), EffectsError> {
    let width = fmt.width as usize;
    let height = fmt.height as usize;
    let pixels = model_width.checked_mul(model_height).ok_or_else(|| {
        EffectsError::InvalidConfiguration("YUV model tensor dimensions overflow".into())
    })?;
    if output.len() != 3 * pixels || width == 0 || height == 0 {
        return Err(EffectsError::UnsupportedFormat(
            "YUV model tensor has invalid dimensions".into(),
        ));
    }
    let coefficients = yuv_to_rgb_coefficients(fmt);
    let (red, rest) = output.split_at_mut(pixels);
    let (green, blue) = rest.split_at_mut(pixels);
    for model_y in 0..model_height {
        let source_y = ((model_y as f32 + 0.5) * height as f32 / model_height as f32 - 0.5)
            .clamp(0.0, (height - 1) as f32);
        for model_x in 0..model_width {
            let source_x = ((model_x as f32 + 0.5) * width as f32 / model_width as f32 - 0.5)
                .clamp(0.0, (width - 1) as f32);
            let (luma, u, v) = bilinear_sample(source_x, source_y, &mut |x, y| {
                sample_yuv(x as f32, y as f32)
            });
            let y = (luma - coefficients.y_offset) * coefficients.y_scale;
            let u = (u - 128.0) * coefficients.u_scale;
            let v = (v - 128.0) * coefficients.v_scale;
            let index = model_y * model_width + model_x;
            red[index] = ((y + coefficients.rv * v) / 255.0).clamp(0.0, 1.0);
            green[index] =
                ((y + coefficients.gu * u + coefficients.gv * v) / 255.0).clamp(0.0, 1.0);
            blue[index] = ((y + coefficients.bu * u) / 255.0).clamp(0.0, 1.0);
        }
    }
    Ok(())
}

fn bilinear_sample(
    x: f32,
    y: f32,
    sample: &mut impl FnMut(usize, usize) -> (f32, f32, f32),
) -> (f32, f32, f32) {
    let x0 = x.floor() as usize;
    let y0 = y.floor() as usize;
    let x1 = x0 + 1;
    let y1 = y0 + 1;
    let tx = x - x0 as f32;
    let ty = y - y0 as f32;
    let top_left = sample(x0, y0);
    let top_right = sample(x1, y0);
    let bottom_left = sample(x0, y1);
    let bottom_right = sample(x1, y1);
    let interpolate = |c: usize| {
        let top = top_left_component(top_left, c)
            + (top_left_component(top_right, c) - top_left_component(top_left, c)) * tx;
        let bottom = top_left_component(bottom_left, c)
            + (top_left_component(bottom_right, c) - top_left_component(bottom_left, c)) * tx;
        top + (bottom - top) * ty
    };
    (interpolate(0), interpolate(1), interpolate(2))
}

fn top_left_component(sample: (f32, f32, f32), channel: usize) -> f32 {
    match channel {
        0 => sample.0,
        1 => sample.1,
        _ => sample.2,
    }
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

    let chroma_width = w.div_ceil(2);
    let chroma_height = h.div_ceil(2);
    fill_yuv_nchw(fmt, mw, mh, input_nchw, |x, y| {
        let luma = bilinear_sample(x, y, &mut |sample_x, sample_y| {
            let x = sample_x.min(w - 1);
            let y = sample_y.min(h - 1);
            (
                f32::from(src_bytes[y_off + y * y_plane.row_stride + x]),
                0.0,
                0.0,
            )
        })
        .0;
        // NV12 chroma cells are centered over 2x2 luma blocks. Preserve that
        // siting while sampling their half-resolution grid.
        let chroma_x = ((x - 0.5) / 2.0).clamp(0.0, (chroma_width - 1) as f32);
        let chroma_y = ((y - 0.5) / 2.0).clamp(0.0, (chroma_height - 1) as f32);
        let chroma = bilinear_sample(chroma_x, chroma_y, &mut |cx, cy| {
            let cx = cx.min(chroma_width - 1);
            let cy = cy.min(chroma_height - 1);
            let index = uv_off + cy * uv_plane.row_stride + cx * 2;
            (
                0.0,
                f32::from(src_bytes[index]),
                f32::from(src_bytes[index + 1]),
            )
        });
        (luma, chroma.1, chroma.2)
    })?;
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
        #[cfg(debug_assertions)]
        let preprocess_started = std::time::Instant::now();
        self.preprocessor
            .prepare_input_nchw(src_bytes, fmt, mw, mh)?;
        #[cfg(debug_assertions)]
        {
            super::diagnostics::capture_preprocessed(
                meta.sequence,
                "02-preprocessed",
                self.preprocessor.input(),
                mw,
                mh,
                0.0,
                1.0,
            );
            super::diagnostics::record_timing(
                meta.sequence,
                "preprocessing",
                preprocess_started.elapsed().as_micros() as u64,
            );
        }

        let plan = self.plan_for(variant)?;
        let tensor =
            Tensor::from_shape(&[1, 3, mh, mw], self.preprocessor.input()).map_err(|e| {
                EffectsError::InferenceFailed(format!("failed to construct input tensor: {e}"))
            })?;
        #[cfg(debug_assertions)]
        let inference_started = std::time::Instant::now();
        let outputs = plan
            .run(tvec!(tensor.into()))
            .map_err(|e| EffectsError::InferenceFailed(format!("neural inference failed: {e}")))?;
        #[cfg(debug_assertions)]
        super::diagnostics::record_timing(
            meta.sequence,
            "inference_tract_cpu",
            inference_started.elapsed().as_micros() as u64,
        );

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

#[cfg(test)]
mod probability_mask_tests {
    use super::calibrated_mask;

    #[test]
    fn calibration_keeps_float_probabilities_in_addition_to_legacy_bytes() {
        let probabilities = [0.1234, 0.5017, 0.9981, 0.0];
        let mask = calibrated_mask(&probabilities, 2, 2, 77).unwrap();
        assert_eq!(
            mask.probabilities.as_deref(),
            Some(probabilities.as_slice())
        );
        assert_eq!(mask.data.len(), probabilities.len());
        assert!(
            mask.probabilities
                .as_ref()
                .unwrap()
                .iter()
                .zip(&mask.data)
                .any(|(probability, quantized)| {
                    (probability - f32::from(*quantized) / 255.0).abs() > 0.0001
                })
        );
    }
}
