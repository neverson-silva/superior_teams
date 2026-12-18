use std::{
    ffi::c_void,
    fmt,
    ops::Deref,
    sync::atomic::{AtomicU32, AtomicU64, Ordering},
};

use metal::foreign_types::ForeignType;
use metal::{
    Buffer, CommandBuffer, CommandBufferRef, ComputePipelineState, Device, MTLPixelFormat,
    MTLResourceOptions, MTLSize, MTLStorageMode, MTLTextureType, MTLTextureUsage, Texture,
    TextureDescriptor, TextureRef,
};
use objc2::{msg_send, rc::autoreleasepool, runtime::AnyObject};
use objc2_core_foundation::CFRetained;
use objc2_core_video::CVMetalTexture;
use superiorteams_media_core::frame::{
    ColorPrimaries, ColorRange, Colorimetry, MatrixCoefficients, PixelFormat, TransferFunction,
    VideoFrame,
};

use super::render::MacMetalDrawable;
use super::{
    MacCoreVideoOutputPool, MacCoreVideoOutputPoolError,
    metal_import::{
        ImportedMetalFrame, ImportedMetalPixelFormat, ImportedMetalPlane, MacMetalFrameImporter,
    },
};

const MAX_OUTPUT_BYTES: usize = 256 * 1024 * 1024;
const MAX_FRAMES_IN_FLIGHT: usize = 3;
const MAX_COMPOSITION_TILES: usize = 9;
const THREADS_PER_GROUP: u64 = 16;

const YUV420_TO_BGRA_SHADER: &str = r#"
using namespace metal;

struct YuvToRgbParameters {
    float y_offset;
    float y_scale;
    float chroma_offset;
    float chroma_scale;
    float sample_scale;
    float red_v;
    float green_u;
    float green_v;
    float blue_u;
    uint viewport_x;
    uint viewport_y;
    uint viewport_width;
    uint viewport_height;
    uint hdr_transfer;
    uint hdr_primaries;
    float brightness;
    float soft_focus_strength;
};

struct BgraProcessingParameters {
    float brightness;
    float soft_focus_strength;
};

float3 pq_to_relative_100_nits(float3 encoded) {
    const float m1 = 2610.0 / 16384.0;
    const float m2 = 2523.0 / 32.0;
    const float c1 = 3424.0 / 4096.0;
    const float c2 = 2413.0 / 128.0;
    const float c3 = 2392.0 / 128.0;
    const float3 powered = pow(clamp(encoded, 0.0, 1.0), 1.0 / m2);
    const float3 numerator = max(powered - c1, 0.0);
    const float3 denominator = max(c2 - c3 * powered, 0.000001);
    // SMPTE ST 2084 is absolute luminance in 10,000-nit units. Normalize to
    // 100-nit SDR reference white before the shoulder.
    return pow(numerator / denominator, 1.0 / m1) * 100.0;
}

float3 hlg_to_relative_100_nits(float3 encoded) {
    const float a = 0.17883277;
    const float b = 0.28466892;
    const float c = 0.55991073;
    const float3 signal = clamp(encoded, 0.0, 1.0);
    const float3 low = signal * signal / 3.0;
    const float3 high = (exp((signal - c) / a) + b) / 12.0;
    const float3 scene_linear = select(low, high, signal > 0.5);
    // Reference a 1,000-nit HLG display with the BT.2100 system gamma
    // approximation, expressed relative to 100-nit SDR white.
    return pow(scene_linear, 1.2) * 10.0;
}

float3 hdr_to_sdr_srgb(float3 encoded, uint transfer, uint primaries) {
    const float3 linear_source = transfer == 1
        ? pq_to_relative_100_nits(encoded)
        : hlg_to_relative_100_nits(encoded);
    const float3 linear_709 = primaries == 1
        ? max(float3(
            dot(linear_source, float3( 1.660491, -0.587641, -0.072850)),
            dot(linear_source, float3(-0.124550,  1.132900, -0.008349)),
            dot(linear_source, float3(-0.018151, -0.100579,  1.118730))
        ), 0.0)
        : max(float3(
            dot(linear_source, float3( 1.224745, -0.224904,  0.000000)),
            dot(linear_source, float3(-0.042058,  1.042081,  0.000000)),
            dot(linear_source, float3(-0.019642, -0.078655,  1.098537))
        ), 0.0);
    const float luminance = dot(linear_709, float3(0.2126, 0.7152, 0.0722));
    const float mapped_luminance = luminance <= 1.0
        ? luminance * 0.8
        : 0.8 + 0.2 * (1.0 - exp(-(luminance - 1.0) * 0.5));
    const float3 mapped_linear = luminance > 0.000001
        ? linear_709 * (mapped_luminance / luminance)
        : float3(0.0);
    const float3 srgb_linear = clamp(mapped_linear, 0.0, 1.0);
    const float3 srgb_low = srgb_linear * 12.92;
    const float3 srgb_high = 1.055 * pow(srgb_linear, 1.0 / 2.4) - 0.055;
    return select(srgb_low, srgb_high, srgb_linear > 0.0031308);
}

float3 yuv420_rgb(
    texture2d<float, access::read> luma,
    texture2d<float, access::read> chroma,
    uint2 position,
    constant YuvToRgbParameters& parameters
);

kernel void yuv420_to_bgra(
    texture2d<float, access::read> luma [[texture(0)]],
    texture2d<float, access::read> chroma [[texture(1)]],
    texture2d<float, access::write> output [[texture(2)]],
    constant YuvToRgbParameters& parameters [[buffer(0)]],
    uint2 position [[thread_position_in_grid]]
) {
    if (position.x >= output.get_width() || position.y >= output.get_height()) {
        return;
    }

    const uint2 output_position = uint2(parameters.viewport_x, parameters.viewport_y) + position;
    if (output_position.x >= output.get_width() || output_position.y >= output.get_height()
        || position.x >= parameters.viewport_width || position.y >= parameters.viewport_height) {
        return;
    }
    const float2 source_size = float2(luma.get_width(), luma.get_height());
    const float2 output_size = float2(parameters.viewport_width, parameters.viewport_height);
    const float2 output_origin = float2(parameters.viewport_x, parameters.viewport_y);
    const float scale = min(output_size.x / source_size.x, output_size.y / source_size.y);
    const float2 displayed_size = source_size * scale;
    const float2 displayed_origin = output_origin + (output_size - displayed_size) * 0.5;
    const float2 sample_position = float2(output_position) + 0.5;
    if (any(sample_position < displayed_origin)
        || any(sample_position >= displayed_origin + displayed_size)) {
        output.write(float4(0.0, 0.0, 0.0, 1.0), output_position);
        return;
    }
    const uint2 source_position = uint2(
        min((sample_position - displayed_origin) / scale, source_size - 1.0)
    );
    float3 rgb = yuv420_rgb(luma, chroma, source_position, parameters);
    if (parameters.soft_focus_strength > 0.0) {
        float3 blurred = float3(0.0);
        for (int y = -1; y <= 1; ++y) {
            for (int x = -1; x <= 1; ++x) {
                const int2 neighbor = clamp(
                    int2(source_position) + int2(x, y),
                    int2(0),
                    int2(luma.get_width() - 1, luma.get_height() - 1)
                );
                blurred += yuv420_rgb(luma, chroma, uint2(neighbor), parameters);
            }
        }
        rgb = mix(rgb, blurred / 9.0, parameters.soft_focus_strength);
    }
    if (parameters.hdr_transfer != 0) {
        rgb = hdr_to_sdr_srgb(rgb, parameters.hdr_transfer, parameters.hdr_primaries);
    }
    output.write(float4(clamp(rgb * parameters.brightness, 0.0, 1.0), 1.0), output_position);
}

float3 yuv420_rgb(
    texture2d<float, access::read> luma,
    texture2d<float, access::read> chroma,
    uint2 position,
    constant YuvToRgbParameters& parameters
) {
    const float y_sample = luma.read(position).r * parameters.sample_scale;
    const float2 chroma_sample = chroma.read(position / 2).rg * parameters.sample_scale;
    const float y = (y_sample - parameters.y_offset) * parameters.y_scale;
    const float u = (chroma_sample.x - parameters.chroma_offset) * parameters.chroma_scale;
    const float v = (chroma_sample.y - parameters.chroma_offset) * parameters.chroma_scale;
    return clamp(float3(
        y + parameters.red_v * v,
        y - parameters.green_u * u - parameters.green_v * v,
        y + parameters.blue_u * u
    ), 0.0, 1.0);
}

kernel void yuyv422_to_bgra(
    texture2d<float, access::read> packed [[texture(0)]],
    texture2d<float, access::write> output [[texture(1)]],
    constant YuvToRgbParameters& parameters [[buffer(0)]],
    uint2 position [[thread_position_in_grid]]
) {
    if (position.x >= output.get_width() || position.y >= output.get_height()) {
        return;
    }

    const uint2 output_position = uint2(parameters.viewport_x, parameters.viewport_y) + position;
    if (output_position.x >= output.get_width() || output_position.y >= output.get_height()
        || position.x >= parameters.viewport_width || position.y >= parameters.viewport_height) {
        return;
    }
    const float2 source_size = float2(packed.get_width(), packed.get_height());
    const float2 output_size = float2(parameters.viewport_width, parameters.viewport_height);
    const float2 output_origin = float2(parameters.viewport_x, parameters.viewport_y);
    const float scale = min(output_size.x / source_size.x, output_size.y / source_size.y);
    const float2 displayed_size = source_size * scale;
    const float2 displayed_origin = output_origin + (output_size - displayed_size) * 0.5;
    const float2 sample_position = float2(output_position) + 0.5;
    if (any(sample_position < displayed_origin)
        || any(sample_position >= displayed_origin + displayed_size)) {
        output.write(float4(0.0, 0.0, 0.0, 1.0), output_position);
        return;
    }
    const uint2 source_position = uint2(
        min((sample_position - displayed_origin) / scale, source_size - 1.0)
    );
    // GBGR422 exposes packed Y0 Cb Y1 Cr as (Cr, per-pixel Y, Cb, 1).
    const float4 packed_sample = packed.read(source_position);
    const float y = (packed_sample.g * parameters.sample_scale - parameters.y_offset)
        * parameters.y_scale;
    const float u = (packed_sample.b * parameters.sample_scale - parameters.chroma_offset)
        * parameters.chroma_scale;
    const float v = (packed_sample.r * parameters.sample_scale - parameters.chroma_offset)
        * parameters.chroma_scale;

    const float3 rgb = clamp(float3(
        y + parameters.red_v * v,
        y - parameters.green_u * u - parameters.green_v * v,
        y + parameters.blue_u * u
    ), 0.0, 1.0);
    float3 focused = rgb;
    if (parameters.soft_focus_strength > 0.0) {
        float3 blurred = float3(0.0);
        for (int y = -1; y <= 1; ++y) {
            for (int x = -1; x <= 1; ++x) {
                const uint2 neighbor = uint2(clamp(
                    int2(source_position) + int2(x, y),
                    int2(0),
                    int2(packed.get_width() - 1, packed.get_height() - 1)
                ));
                const float4 sample = packed.read(neighbor);
                const float ny = (sample.g * parameters.sample_scale - parameters.y_offset) * parameters.y_scale;
                const float nu = (sample.b * parameters.sample_scale - parameters.chroma_offset) * parameters.chroma_scale;
                const float nv = (sample.r * parameters.sample_scale - parameters.chroma_offset) * parameters.chroma_scale;
                blurred += clamp(float3(
                    ny + parameters.red_v * nv,
                    ny - parameters.green_u * nu - parameters.green_v * nv,
                    ny + parameters.blue_u * nu
                ), 0.0, 1.0);
            }
        }
        focused = mix(rgb, blurred / 9.0, parameters.soft_focus_strength);
    }
    output.write(float4(clamp(focused * parameters.brightness, 0.0, 1.0), 1.0), output_position);
}

kernel void bgra_brightness(
    texture2d<float, access::read> input [[texture(0)]],
    texture2d<float, access::write> output [[texture(1)]],
    constant BgraProcessingParameters& parameters [[buffer(0)]],
    uint2 position [[thread_position_in_grid]]
) {
    if (position.x >= output.get_width() || position.y >= output.get_height()) {
        return;
    }
    float4 pixel = input.read(position);
    if (parameters.soft_focus_strength > 0.0) {
        float3 blurred = float3(0.0);
        for (int y = -1; y <= 1; ++y) {
            for (int x = -1; x <= 1; ++x) {
                const uint2 neighbor = uint2(clamp(
                    int2(position) + int2(x, y),
                    int2(0),
                    int2(output.get_width() - 1, output.get_height() - 1)
                ));
                blurred += input.read(neighbor).rgb;
            }
        }
        pixel.rgb = mix(pixel.rgb, blurred / 9.0, parameters.soft_focus_strength);
    }
    output.write(float4(clamp(pixel.rgb * parameters.brightness, 0.0, 1.0), pixel.a), position);
}

struct BackgroundBlurParameters {
    uint width;
    uint height;
};

kernel void bgra_background_blur(
    texture2d<float, access::sample> input [[texture(0)]],
    texture2d<float, access::sample> matte [[texture(1)]],
    texture2d<float, access::write> output [[texture(2)]],
    constant BackgroundBlurParameters& parameters [[buffer(0)]],
    uint2 position [[thread_position_in_grid]]
) {
    if (position.x >= parameters.width || position.y >= parameters.height) {
        return;
    }
    const float2 dimensions = float2(parameters.width, parameters.height);
    const float2 uv = (float2(position) + 0.5) / dimensions;
    constexpr sampler matte_sampler(coord::normalized, address::clamp_to_edge, filter::linear);
    constexpr sampler color_sampler(coord::normalized, address::clamp_to_edge, filter::linear);
    const float foreground = smoothstep(0.22, 0.78, matte.sample(matte_sampler, uv).r);
    // A sparse 3x3 point-sample kernel produces visibly irregular blur. Use a
    // normalized 5x5 binomial Gaussian kernel with separable weights; linear texture
    // sampling keeps the blur continuous between taps. Scale tap spacing with
    // the captured resolution and cap it for Retina/4K sources.
    const int sample_spacing = clamp(int(min(parameters.width, parameters.height) / 48), 8, 24);
    float4 blurred = float4(0.0);
    for (int y = -2; y <= 2; ++y) {
        const float weight_y = y == 0 ? 0.375 : (abs(y) == 1 ? 0.25 : 0.0625);
        for (int x = -2; x <= 2; ++x) {
            const float weight_x = x == 0 ? 0.375 : (abs(x) == 1 ? 0.25 : 0.0625);
            const float2 sample_uv = uv + float2(x, y) * float(sample_spacing) / dimensions;
            blurred += input.sample(color_sampler, sample_uv) * (weight_x * weight_y);
        }
    }
    const float4 original = input.sample(color_sampler, uv);
    output.write(mix(blurred, original, foreground), position);
}

kernel void bgra_background_replace(
    texture2d<float, access::read> input [[texture(0)]],
    texture2d<float, access::sample> matte [[texture(1)]],
    texture2d<float, access::sample> background [[texture(2)]],
    texture2d<float, access::write> output [[texture(3)]],
    uint2 position [[thread_position_in_grid]]
) {
    if (position.x >= output.get_width() || position.y >= output.get_height()) return;
    const float2 uv = (float2(position) + 0.5) / float2(output.get_width(), output.get_height());
    const float output_aspect = float(output.get_width()) / float(output.get_height());
    const float background_aspect = float(background.get_width()) / float(background.get_height());
    float2 background_uv = uv;
    if (background_aspect > output_aspect) {
        background_uv.x = (uv.x - 0.5) * (output_aspect / background_aspect) + 0.5;
    } else {
        background_uv.y = (uv.y - 0.5) * (background_aspect / output_aspect) + 0.5;
    }
    constexpr sampler image_sampler(coord::normalized, address::clamp_to_edge, filter::linear);
    constexpr sampler matte_sampler(coord::normalized, address::clamp_to_edge, filter::linear);
    const float foreground = smoothstep(0.22, 0.78, matte.sample(matte_sampler, uv).r);
    output.write(mix(background.sample(image_sampler, background_uv), input.read(position), foreground), position);
}

struct AutoFrameParameters {
    float origin_x;
    float origin_y;
    float width;
    float height;
};

kernel void bgra_auto_frame(
    texture2d<float, access::sample> input [[texture(0)]],
    texture2d<float, access::write> output [[texture(1)]],
    constant AutoFrameParameters& parameters [[buffer(0)]],
    uint2 position [[thread_position_in_grid]]
) {
    if (position.x >= output.get_width() || position.y >= output.get_height()) {
        return;
    }
    constexpr sampler crop_sampler(coord::normalized, address::clamp_to_edge, filter::linear);
    const float2 output_uv = (float2(position) + 0.5) / float2(output.get_width(), output.get_height());
    const float2 source_uv = float2(parameters.origin_x, parameters.origin_y)
        + output_uv * float2(parameters.width, parameters.height);
    output.write(input.sample(crop_sampler, source_uv), position);
}

kernel void clear_bgra(
    texture2d<float, access::write> output [[texture(0)]],
    uint2 position [[thread_position_in_grid]]
) {
    if (position.x >= output.get_width() || position.y >= output.get_height()) {
        return;
    }
    output.write(float4(0.0, 0.0, 0.0, 1.0), position);
}
"#;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MacMetalYuvMatrix {
    Bt601,
    Bt709,
    Bt2020,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MacMetalYuvRange {
    Full,
    Limited,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MacMetalYuvConversion {
    pub matrix: MacMetalYuvMatrix,
    pub range: MacMetalYuvRange,
}

impl MacMetalYuvConversion {
    pub const fn bt709_limited() -> Self {
        Self {
            matrix: MacMetalYuvMatrix::Bt709,
            range: MacMetalYuvRange::Limited,
        }
    }

    pub const fn bt709_full() -> Self {
        Self {
            matrix: MacMetalYuvMatrix::Bt709,
            range: MacMetalYuvRange::Full,
        }
    }

    /// Resolve the Core Video frame tags for the Metal YUV conversion. When a
    /// producer omits a matrix or range tag, this returns the explicit
    /// BT.709/limited fallback and records which values were inferred.
    pub fn resolve_colorimetry(colorimetry: Colorimetry) -> MacMetalYuvConversionResolution {
        let (matrix, used_matrix_fallback) = match colorimetry.matrix {
            MatrixCoefficients::Bt601 => (MacMetalYuvMatrix::Bt601, false),
            MatrixCoefficients::Bt709 => (MacMetalYuvMatrix::Bt709, false),
            MatrixCoefficients::Bt2020 => (MacMetalYuvMatrix::Bt2020, false),
            MatrixCoefficients::Identity | MatrixCoefficients::Unknown => {
                (MacMetalYuvMatrix::Bt709, true)
            }
        };
        let (range, used_range_fallback) = match colorimetry.range {
            ColorRange::Full => (MacMetalYuvRange::Full, false),
            ColorRange::Limited => (MacMetalYuvRange::Limited, false),
            ColorRange::Unknown => (MacMetalYuvRange::Limited, true),
        };

        MacMetalYuvConversionResolution {
            conversion: Self { matrix, range },
            used_matrix_fallback,
            used_range_fallback,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MacMetalYuvConversionResolution {
    pub conversion: MacMetalYuvConversion,
    pub used_matrix_fallback: bool,
    pub used_range_fallback: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MacMetalOutputStorage {
    Private,
    SharedForDiagnostics,
    CoreVideoBacked,
}

pub struct MacMetalOutputTexture {
    texture: Texture,
    diagnostic_buffer: Option<Buffer>,
    diagnostic_bytes_per_row: usize,
    _cv_texture: Option<CFRetained<CVMetalTexture>>,
    frame: Option<VideoFrame>,
    width: u32,
    height: u32,
    storage: MacMetalOutputStorage,
}

/// Destination rectangle in physical output-texture pixels. Tiles are
/// processed in vector order, so later tiles cover earlier tiles where they
/// overlap. Layout and DPI conversion remain the caller's responsibility.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MacMetalCompositionRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// One retained NV12, P010, or packed YUYV input and its physical-pixel
/// destination in a GPU composition. The source is aspect-fitted inside the
/// destination rectangle.
pub struct MacMetalCompositionTile {
    pub frame: ImportedMetalFrame,
    pub destination: MacMetalCompositionRect,
    pub conversion: MacMetalYuvConversion,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MacMetalCompositionMetrics {
    pub compositions_submitted: u64,
    pub tiles_submitted: u64,
    pub compute_dispatches_submitted: u64,
    /// The current compositor writes directly into its final GPU texture.
    pub gpu_blits_submitted: u64,
}

impl MacMetalOutputTexture {
    pub fn texture(&self) -> &TextureRef {
        &self.texture
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// Access the CVPixelBuffer that is also exposed as this Metal texture.
    /// It remains retained for the lifetime of this output object.
    pub fn video_frame(&self) -> Option<&VideoFrame> {
        self.frame.as_ref()
    }

    /// Return the output frame after GPU completion, dropping the Metal view.
    pub fn into_video_frame(self) -> Result<VideoFrame, MacMetalVideoProcessError> {
        self.frame
            .ok_or(MacMetalVideoProcessError::OutputHasNoCoreVideoFrame)
    }

    /// Borrow a diagnostic pixel directly from the shared Metal buffer after
    /// the command buffer writing it has completed. This reads the same
    /// storage the GPU wrote and does not copy the texture into a CPU buffer.
    pub fn diagnostic_bgra_pixel(
        &self,
        x: u32,
        y: u32,
    ) -> Result<&[u8; 4], MacMetalVideoProcessError> {
        let Some(buffer) = self
            .diagnostic_buffer
            .as_ref()
            .filter(|_| self.storage == MacMetalOutputStorage::SharedForDiagnostics)
        else {
            return Err(MacMetalVideoProcessError::DiagnosticPixelsRequireSharedTexture);
        };
        if x >= self.width || y >= self.height {
            return Err(MacMetalVideoProcessError::InvalidOutputDimensions);
        }
        let offset = usize::try_from(y)
            .ok()
            .and_then(|row| row.checked_mul(self.diagnostic_bytes_per_row))
            .and_then(|row| {
                usize::try_from(x)
                    .ok()
                    .and_then(|column| column.checked_mul(4))
                    .and_then(|column| row.checked_add(column))
            })
            .ok_or(MacMetalVideoProcessError::InvalidOutputDimensions)?;
        let base = buffer.contents().cast::<u8>();
        if base.is_null() {
            return Err(MacMetalVideoProcessError::DiagnosticPixelsRequireSharedTexture);
        }
        // SAFETY: The shared buffer is retained by self, the offset is within
        // its checked row/column bounds, and callers must wait for GPU
        // completion before borrowing diagnostic output.
        Ok(unsafe { &*base.add(offset).cast::<[u8; 4]>() })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MacMetalVideoMetrics {
    pub compute_dispatches_encoded: u64,
    pub frames_in_flight: usize,
    pub frames_retired: u64,
}

/// GPU execution time reported by Metal after a command buffer completes.
/// `None` means this device/driver did not provide valid timestamps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MacMetalGpuTiming {
    pub execution_seconds: Option<f64>,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct YuvToRgbParameters {
    y_offset: f32,
    y_scale: f32,
    chroma_offset: f32,
    chroma_scale: f32,
    sample_scale: f32,
    red_v: f32,
    green_u: f32,
    green_v: f32,
    blue_u: f32,
    viewport_x: u32,
    viewport_y: u32,
    viewport_width: u32,
    viewport_height: u32,
    hdr_transfer: u32,
    hdr_primaries: u32,
    brightness: f32,
    soft_focus_strength: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct BgraProcessingParameters {
    brightness: f32,
    soft_focus_strength: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct BackgroundBlurParameters {
    width: u32,
    height: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AutoFrameParameters {
    origin_x: f32,
    origin_y: f32,
    width: f32,
    height: f32,
}

#[derive(Clone, Copy)]
enum YuvTextureFormat {
    Nv12,
    P010,
    Yuyv,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum HdrTransfer {
    None,
    Bt2020Pq,
    Bt2020Hlg,
    DisplayP3Pq,
    DisplayP3Hlg,
}

impl HdrTransfer {
    const fn shader_value(self) -> u32 {
        match self {
            Self::None => 0,
            Self::Bt2020Pq | Self::DisplayP3Pq => 1,
            Self::Bt2020Hlg | Self::DisplayP3Hlg => 2,
        }
    }

    const fn primaries_shader_value(self) -> u32 {
        match self {
            Self::None => 0,
            Self::Bt2020Pq | Self::Bt2020Hlg => 1,
            Self::DisplayP3Pq | Self::DisplayP3Hlg => 2,
        }
    }
}

#[derive(Clone, Copy)]
enum ImportedCompositionSource<'a> {
    Planar {
        luma: &'a TextureRef,
        chroma: &'a TextureRef,
        format: YuvTextureFormat,
    },
    Packed422(&'a TextureRef),
}

#[derive(Clone, Copy)]
struct YuvTextureInput {
    viewport: MacMetalCompositionRect,
    format: YuvTextureFormat,
}

impl YuvToRgbParameters {
    fn new(
        conversion: MacMetalYuvConversion,
        viewport: MacMetalCompositionRect,
        format: YuvTextureFormat,
        hdr_transfer: HdrTransfer,
        brightness: f32,
        soft_focus_strength: f32,
    ) -> Self {
        let (y_offset, y_scale, chroma_offset, chroma_scale, sample_scale) = match format {
            YuvTextureFormat::Nv12 | YuvTextureFormat::Yuyv => match conversion.range {
                MacMetalYuvRange::Full => (0.0, 1.0, 0.5, 1.0, 1.0),
                MacMetalYuvRange::Limited => (
                    16.0 / 255.0,
                    255.0 / 219.0,
                    128.0 / 255.0,
                    255.0 / 224.0,
                    1.0,
                ),
            },
            YuvTextureFormat::P010 => {
                // P010 stores each 10-bit code in the high bits of a 16-bit
                // word; R16Unorm divides by 65535, not by 1023 * 64.
                let sample_scale = 65_535.0 / 65_472.0;
                match conversion.range {
                    MacMetalYuvRange::Full => (0.0, 1.0, 512.0 / 1023.0, 1.0, sample_scale),
                    MacMetalYuvRange::Limited => (
                        64.0 / 1023.0,
                        1023.0 / 876.0,
                        512.0 / 1023.0,
                        1023.0 / 896.0,
                        sample_scale,
                    ),
                }
            }
        };
        let (red_v, green_u, green_v, blue_u) = match conversion.matrix {
            MacMetalYuvMatrix::Bt601 => (1.402, 0.344_136, 0.714_136, 1.772),
            MacMetalYuvMatrix::Bt709 => (1.5748, 0.187_324, 0.468_124, 1.8556),
            MacMetalYuvMatrix::Bt2020 => (1.4746, 0.164_553, 0.571_353, 1.8814),
        };
        Self {
            y_offset,
            y_scale,
            chroma_offset,
            chroma_scale,
            sample_scale,
            red_v,
            green_u,
            green_v,
            blue_u,
            viewport_x: viewport.x,
            viewport_y: viewport.y,
            viewport_width: viewport.width,
            viewport_height: viewport.height,
            hdr_transfer: hdr_transfer.shader_value(),
            hdr_primaries: hdr_transfer.primaries_shader_value(),
            brightness: brightness.clamp(0.5, 1.5),
            soft_focus_strength: soft_focus_strength.clamp(0.0, 1.0),
        }
    }
}

pub struct MacMetalVideoProcessor {
    device: Device,
    command_queue: metal::CommandQueue,
    pipeline: ComputePipelineState,
    yuyv_pipeline: ComputePipelineState,
    bgra_brightness_pipeline: ComputePipelineState,
    bgra_background_blur_pipeline: ComputePipelineState,
    bgra_background_replace_pipeline: ComputePipelineState,
    bgra_auto_frame_pipeline: ComputePipelineState,
    clear_pipeline: ComputePipelineState,
    output_importer: MacMetalFrameImporter,
    compute_dispatches: AtomicU64,
    brightness_bits: AtomicU32,
    soft_focus_bits: AtomicU32,
    background_blur_bits: AtomicU32,
    compositions_submitted: AtomicU64,
    composition_tiles_submitted: AtomicU64,
    composition_compute_dispatches_submitted: AtomicU64,
    frames_in_flight: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    frames_retired: std::sync::Arc<AtomicU64>,
}

/// Owns imported input planes and the output while an asynchronous Metal
/// conversion is in flight. Dropping it waits for GPU completion before the
/// input's Core Video lease is released.
pub struct MacMetalVideoSubmission {
    command_buffer: CommandBuffer,
    input: Option<ImportedMetalFrame>,
    matte: Option<ImportedMetalFrame>,
    output: Option<MacMetalOutputTexture>,
    permit: Option<MacMetalInFlightPermit>,
}

/// Owns every imported source until the GPU has completed composition.
/// Dropping an unfinished submission waits before releasing its Core Video leases.
pub struct MacMetalCompositionSubmission {
    command_buffer: CommandBuffer,
    inputs: Option<Vec<ImportedMetalFrame>>,
    output: Option<MacMetalOutputTexture>,
    permit: Option<MacMetalInFlightPermit>,
}

/// A presented CAMetalLayer drawable whose source planes remain retained
/// until the presentation command buffer completes.
pub struct MacMetalPresentationSubmission {
    command_buffer: CommandBuffer,
    input: Option<ImportedMetalFrame>,
    drawable: Option<MacMetalDrawable>,
    permit: Option<MacMetalInFlightPermit>,
}

struct MacMetalInFlightPermit {
    frames_in_flight: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    frames_retired: std::sync::Arc<AtomicU64>,
    submitted: bool,
}

struct MacMetalSharedInputTexture {
    texture: Texture,
    _buffer: Buffer,
}

impl Deref for MacMetalSharedInputTexture {
    type Target = TextureRef;

    fn deref(&self) -> &Self::Target {
        &self.texture
    }
}

impl MacMetalVideoProcessor {
    pub fn new() -> Result<Self, MacMetalVideoProcessError> {
        autoreleasepool(|_| {
            let device =
                Device::system_default().ok_or(MacMetalVideoProcessError::NoMetalDevice)?;
            let library = device
                .new_library_with_source(YUV420_TO_BGRA_SHADER, &metal::CompileOptions::new())
                .map_err(MacMetalVideoProcessError::ShaderCompile)?;
            let function = library
                .get_function("yuv420_to_bgra", None)
                .map_err(MacMetalVideoProcessError::ShaderFunction)?;
            let pipeline = device
                .new_compute_pipeline_state_with_function(&function)
                .map_err(MacMetalVideoProcessError::PipelineCreation)?;
            let yuyv_function = library
                .get_function("yuyv422_to_bgra", None)
                .map_err(MacMetalVideoProcessError::ShaderFunction)?;
            let yuyv_pipeline = device
                .new_compute_pipeline_state_with_function(&yuyv_function)
                .map_err(MacMetalVideoProcessError::PipelineCreation)?;
            let bgra_brightness_function = library
                .get_function("bgra_brightness", None)
                .map_err(MacMetalVideoProcessError::ShaderFunction)?;
            let bgra_brightness_pipeline = device
                .new_compute_pipeline_state_with_function(&bgra_brightness_function)
                .map_err(MacMetalVideoProcessError::PipelineCreation)?;
            let bgra_background_blur_function = library
                .get_function("bgra_background_blur", None)
                .map_err(MacMetalVideoProcessError::ShaderFunction)?;
            let bgra_background_blur_pipeline = device
                .new_compute_pipeline_state_with_function(&bgra_background_blur_function)
                .map_err(MacMetalVideoProcessError::PipelineCreation)?;
            let bgra_background_replace_function = library
                .get_function("bgra_background_replace", None)
                .map_err(MacMetalVideoProcessError::ShaderFunction)?;
            let bgra_background_replace_pipeline = device
                .new_compute_pipeline_state_with_function(&bgra_background_replace_function)
                .map_err(MacMetalVideoProcessError::PipelineCreation)?;
            let bgra_auto_frame_function = library
                .get_function("bgra_auto_frame", None)
                .map_err(MacMetalVideoProcessError::ShaderFunction)?;
            let bgra_auto_frame_pipeline = device
                .new_compute_pipeline_state_with_function(&bgra_auto_frame_function)
                .map_err(MacMetalVideoProcessError::PipelineCreation)?;
            let clear_function = library
                .get_function("clear_bgra", None)
                .map_err(MacMetalVideoProcessError::ShaderFunction)?;
            let clear_pipeline = device
                .new_compute_pipeline_state_with_function(&clear_function)
                .map_err(MacMetalVideoProcessError::PipelineCreation)?;
            let command_queue = device.new_command_queue();
            let output_importer = MacMetalFrameImporter::with_texture_usage(Some(
                MTLTextureUsage::ShaderRead | MTLTextureUsage::ShaderWrite,
            ))
            .map_err(|error| {
                MacMetalVideoProcessError::OutputFrameImportSetup(error.to_string())
            })?;
            Ok(Self {
                device,
                command_queue,
                pipeline,
                yuyv_pipeline,
                bgra_brightness_pipeline,
                bgra_background_blur_pipeline,
                bgra_background_replace_pipeline,
                bgra_auto_frame_pipeline,
                clear_pipeline,
                output_importer,
                compute_dispatches: AtomicU64::new(0),
                brightness_bits: AtomicU32::new(1.0_f32.to_bits()),
                soft_focus_bits: AtomicU32::new(0.0_f32.to_bits()),
                background_blur_bits: AtomicU32::new(0),
                compositions_submitted: AtomicU64::new(0),
                composition_tiles_submitted: AtomicU64::new(0),
                composition_compute_dispatches_submitted: AtomicU64::new(0),
                frames_in_flight: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
                frames_retired: std::sync::Arc::new(AtomicU64::new(0)),
            })
        })
    }

    pub fn device(&self) -> &metal::DeviceRef {
        &self.device
    }

    pub fn upload_rgba_background(
        &self,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Result<Texture, MacMetalVideoProcessError> {
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|pixels| pixels.checked_mul(4));
        if width == 0 || height == 0 || expected != Some(rgba.len()) {
            return Err(MacMetalVideoProcessError::InvalidOutputDimensions);
        }
        autoreleasepool(|_| {
            let descriptor = TextureDescriptor::new();
            descriptor.set_texture_type(MTLTextureType::D2);
            descriptor.set_pixel_format(MTLPixelFormat::RGBA8Unorm);
            descriptor.set_width(width as u64);
            descriptor.set_height(height as u64);
            descriptor.set_storage_mode(MTLStorageMode::Shared);
            descriptor.set_usage(MTLTextureUsage::ShaderRead);
            let texture = self.device.new_texture(&descriptor);
            texture.replace_region(
                metal::MTLRegion::new_2d(0, 0, width as u64, height as u64),
                0,
                rgba.as_ptr().cast::<c_void>(),
                width as u64 * 4,
            );
            Ok(texture)
        })
    }

    pub fn set_processing(&self, brightness: f32, soft_focus_strength: f32, background_blur: bool) {
        self.brightness_bits
            .store(brightness.clamp(0.5, 1.5).to_bits(), Ordering::Relaxed);
        self.soft_focus_bits.store(
            soft_focus_strength.clamp(0.0, 1.0).to_bits(),
            Ordering::Relaxed,
        );
        self.background_blur_bits
            .store(u32::from(background_blur), Ordering::Relaxed);
    }

    fn encode_background_blur(
        &self,
        input: &TextureRef,
        matte: &TextureRef,
        output: &TextureRef,
        command_buffer: &CommandBufferRef,
    ) -> Result<(), MacMetalVideoProcessError> {
        if input.pixel_format() != MTLPixelFormat::BGRA8Unorm
            || matte.pixel_format() != MTLPixelFormat::R8Unorm
            || output.pixel_format() != MTLPixelFormat::BGRA8Unorm
            || input.width() != output.width()
            || input.height() != output.height()
            || matte.width() == 0
            || matte.height() == 0
        {
            return Err(MacMetalVideoProcessError::UnexpectedTextureFormat);
        }
        let device_id = self.device.registry_id();
        if input.device().registry_id() != device_id
            || matte.device().registry_id() != device_id
            || output.device().registry_id() != device_id
        {
            return Err(MacMetalVideoProcessError::DeviceMismatch);
        }
        if !input.usage().contains(MTLTextureUsage::ShaderRead)
            || !matte.usage().contains(MTLTextureUsage::ShaderRead)
            || !output.usage().contains(MTLTextureUsage::ShaderWrite)
        {
            return Err(MacMetalVideoProcessError::TextureUsageMismatch);
        }
        let parameters = BackgroundBlurParameters {
            width: u32::try_from(output.width())
                .map_err(|_| MacMetalVideoProcessError::InvalidOutputDimensions)?,
            height: u32::try_from(output.height())
                .map_err(|_| MacMetalVideoProcessError::InvalidOutputDimensions)?,
        };
        autoreleasepool(|_| {
            let encoder = command_buffer.new_compute_command_encoder();
            encoder.set_compute_pipeline_state(&self.bgra_background_blur_pipeline);
            encoder.set_texture(0, Some(input));
            encoder.set_texture(1, Some(matte));
            encoder.set_texture(2, Some(output));
            encoder.set_bytes(
                0,
                std::mem::size_of::<BackgroundBlurParameters>() as u64,
                (&parameters as *const BackgroundBlurParameters).cast::<c_void>(),
            );
            encoder.dispatch_threads(
                MTLSize::new(output.width() as u64, output.height() as u64, 1),
                MTLSize::new(THREADS_PER_GROUP, THREADS_PER_GROUP, 1),
            );
            encoder.end_encoding();
        });
        self.compute_dispatches.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    fn encode_background_replace(
        &self,
        input: &TextureRef,
        matte: &TextureRef,
        background: &TextureRef,
        output: &TextureRef,
        command_buffer: &CommandBufferRef,
    ) -> Result<(), MacMetalVideoProcessError> {
        if input.pixel_format() != MTLPixelFormat::BGRA8Unorm
            || matte.pixel_format() != MTLPixelFormat::R8Unorm
            || background.pixel_format() != MTLPixelFormat::RGBA8Unorm
            || output.pixel_format() != MTLPixelFormat::BGRA8Unorm
            || input.width() != output.width()
            || input.height() != output.height()
            || matte.width() == 0
            || matte.height() == 0
        {
            return Err(MacMetalVideoProcessError::UnexpectedTextureFormat);
        }
        let device_id = self.device.registry_id();
        if [
            input.device(),
            matte.device(),
            background.device(),
            output.device(),
        ]
        .iter()
        .any(|d| d.registry_id() != device_id)
        {
            return Err(MacMetalVideoProcessError::DeviceMismatch);
        }
        let encoder = command_buffer.new_compute_command_encoder();
        encoder.set_compute_pipeline_state(&self.bgra_background_replace_pipeline);
        encoder.set_texture(0, Some(input));
        encoder.set_texture(1, Some(matte));
        encoder.set_texture(2, Some(background));
        encoder.set_texture(3, Some(output));
        encoder.dispatch_threads(
            MTLSize::new(output.width() as u64, output.height() as u64, 1),
            MTLSize::new(THREADS_PER_GROUP, THREADS_PER_GROUP, 1),
        );
        encoder.end_encoding();
        self.compute_dispatches.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    fn brightness(&self) -> f32 {
        f32::from_bits(self.brightness_bits.load(Ordering::Relaxed))
    }

    fn soft_focus_strength(&self) -> f32 {
        f32::from_bits(self.soft_focus_bits.load(Ordering::Relaxed))
    }

    /// Submit an imported NV12 frame for asynchronous GPU conversion. The
    /// submission owns the imported Core Video textures until Metal reports
    /// completion. At most three output frames may be in flight, bounding
    /// retained input surfaces and GPU output allocations.
    pub fn submit_imported_nv12_to_bgra(
        &self,
        input: ImportedMetalFrame,
        conversion: MacMetalYuvConversion,
    ) -> Result<MacMetalVideoSubmission, MacMetalVideoProcessError> {
        let (width, height) = validate_imported_nv12(&input)?;
        let planes = input.planes();
        let mut permit = self.acquire_in_flight_permit()?;
        let output = self.create_output_texture(width, height, MacMetalOutputStorage::Private)?;
        let command_buffer = self.new_command_buffer();
        self.encode_nv12_to_bgra(
            planes[0].texture(),
            planes[1].texture(),
            &output,
            &command_buffer,
            conversion,
        )?;
        command_buffer.commit();
        permit.submitted = true;

        Ok(MacMetalVideoSubmission {
            command_buffer,
            input: Some(input),
            matte: None,
            output: Some(output),
            permit: Some(permit),
        })
    }

    /// Convert imported NV12, P010, or YUYV directly into a bounded
    /// IOSurface-backed Core Video frame. The resulting VideoFrame can be
    /// submitted to VideoToolbox without a GPU-to-CPU readback or a second
    /// pixel copy.
    pub fn submit_imported_to_core_video(
        &self,
        input: ImportedMetalFrame,
        conversion: MacMetalYuvConversion,
        output_pool: &MacCoreVideoOutputPool,
    ) -> Result<MacMetalVideoSubmission, MacMetalVideoProcessError> {
        let format = input.metadata().format.pixel_format;
        let (width, height) = match format {
            PixelFormat::Nv12 => validate_imported_nv12(&input)?,
            PixelFormat::P010 => validate_imported_p010(&input)?,
            PixelFormat::Yuyv => validate_imported_yuyv(&input)?,
            PixelFormat::Bgra8 => {
                let dimensions = (
                    input.metadata().format.width,
                    input.metadata().format.height,
                );
                if dimensions.0 == 0 || dimensions.1 == 0 || input.planes().len() != 1 {
                    return Err(MacMetalVideoProcessError::InputDimensionsMismatch);
                }
                dimensions
            }
            _ => return Err(MacMetalVideoProcessError::UnexpectedTextureFormat),
        };
        if output_pool.dimensions() != (width, height) {
            return Err(MacMetalVideoProcessError::OutputPoolDimensionsMismatch {
                expected: (width, height),
                actual: output_pool.dimensions(),
            });
        }
        let mut permit = self.acquire_in_flight_permit()?;
        let metadata = input.metadata();
        let source_colorimetry = metadata.format.colorimetry;
        let (hdr_transfer, output_colorimetry) = if format == PixelFormat::Bgra8 {
            (HdrTransfer::None, source_colorimetry)
        } else {
            output_colorimetry_for_processing(format, source_colorimetry)?
        };
        let output_frame = output_pool
            .create_frame_with_colorimetry(
                metadata.sequence,
                metadata.timestamp_ns,
                output_colorimetry,
            )
            .map_err(MacMetalVideoProcessError::OutputPool)?;
        let output_import = self
            .output_importer
            .import_frame(&output_frame)
            .map_err(|error| MacMetalVideoProcessError::OutputFrameImport(error.to_string()))?;
        let output_plane = output_import
            .into_bgra_plane()
            .map_err(|error| MacMetalVideoProcessError::OutputFrameImport(error.to_string()))?;
        let output = MacMetalOutputTexture::from_core_video_plane(output_plane, output_frame);
        let planes = input.planes();
        let command_buffer = self.new_command_buffer();
        match format {
            PixelFormat::Nv12 => self.encode_nv12_to_bgra(
                planes[0].texture(),
                planes[1].texture(),
                &output,
                &command_buffer,
                conversion,
            )?,
            PixelFormat::P010 => self.encode_yuv420_to_texture_with_hdr(
                planes[0].texture(),
                planes[1].texture(),
                output.texture(),
                &command_buffer,
                conversion,
                YuvTextureInput {
                    viewport: MacMetalCompositionRect {
                        x: 0,
                        y: 0,
                        width,
                        height,
                    },
                    format: YuvTextureFormat::P010,
                },
                hdr_transfer,
            )?,
            PixelFormat::Yuyv => {
                self.encode_yuyv_to_bgra(planes[0].texture(), &output, &command_buffer, conversion)?
            }
            PixelFormat::Bgra8 => self.encode_bgra_brightness(
                planes[0].texture(),
                output.texture(),
                &command_buffer,
                self.brightness(),
            )?,
            _ => return Err(MacMetalVideoProcessError::UnexpectedTextureFormat),
        }
        command_buffer.commit();
        permit.submitted = true;

        Ok(MacMetalVideoSubmission {
            command_buffer,
            input: Some(input),
            matte: None,
            output: Some(output),
            permit: Some(permit),
        })
    }

    /// Blur the background of a BGRA frame using a Vision person mask and
    /// write the result directly into a bounded Core Video pool for encoding.
    pub fn submit_background_blur_to_core_video(
        &self,
        input_frame: &VideoFrame,
        matte_frame: &VideoFrame,
        output_pool: &MacCoreVideoOutputPool,
    ) -> Result<MacMetalVideoSubmission, MacMetalVideoProcessError> {
        if self.background_blur_bits.load(Ordering::Relaxed) == 0 {
            return Err(MacMetalVideoProcessError::BackgroundBlurDisabled);
        }
        if input_frame.metadata().format.pixel_format != PixelFormat::Bgra8
            || matte_frame.metadata().format.pixel_format != PixelFormat::Gray8
        {
            return Err(MacMetalVideoProcessError::UnexpectedTextureFormat);
        }
        let (width, height) = (
            input_frame.metadata().format.width,
            input_frame.metadata().format.height,
        );
        if output_pool.dimensions() != (width, height) {
            return Err(MacMetalVideoProcessError::OutputPoolDimensionsMismatch {
                expected: (width, height),
                actual: output_pool.dimensions(),
            });
        }
        let input = self
            .output_importer
            .import_frame(input_frame)
            .map_err(|error| MacMetalVideoProcessError::OutputFrameImport(error.to_string()))?;
        let matte = self
            .output_importer
            .import_frame(matte_frame)
            .map_err(|error| MacMetalVideoProcessError::OutputFrameImport(error.to_string()))?;
        if input.planes().len() != 1
            || input.planes()[0].pixel_format() != ImportedMetalPixelFormat::Bgra8Unorm
            || matte.planes().len() != 1
            || matte.planes()[0].pixel_format() != ImportedMetalPixelFormat::R8Unorm
        {
            return Err(MacMetalVideoProcessError::UnexpectedTextureFormat);
        }
        let mut permit = self.acquire_in_flight_permit()?;
        let output_frame = output_pool
            .create_frame_with_colorimetry(
                input_frame.metadata().sequence,
                input_frame.metadata().timestamp_ns,
                input_frame.metadata().format.colorimetry,
            )
            .map_err(MacMetalVideoProcessError::OutputPool)?;
        let output_import = self
            .output_importer
            .import_frame(&output_frame)
            .map_err(|error| MacMetalVideoProcessError::OutputFrameImport(error.to_string()))?;
        let output_plane = output_import
            .into_bgra_plane()
            .map_err(|error| MacMetalVideoProcessError::OutputFrameImport(error.to_string()))?;
        let output = MacMetalOutputTexture::from_core_video_plane(output_plane, output_frame);
        let command_buffer = self.new_command_buffer();
        self.encode_background_blur(
            input.planes()[0].texture(),
            matte.planes()[0].texture(),
            output.texture(),
            &command_buffer,
        )?;
        command_buffer.commit();
        permit.submitted = true;
        Ok(MacMetalVideoSubmission {
            command_buffer,
            input: Some(input),
            matte: Some(matte),
            output: Some(output),
            permit: Some(permit),
        })
    }

    pub fn submit_background_replace_to_core_video(
        &self,
        input_frame: &VideoFrame,
        matte_frame: &VideoFrame,
        background: &TextureRef,
        output_pool: &MacCoreVideoOutputPool,
    ) -> Result<MacMetalVideoSubmission, MacMetalVideoProcessError> {
        if input_frame.metadata().format.pixel_format != PixelFormat::Bgra8
            || matte_frame.metadata().format.pixel_format != PixelFormat::Gray8
            || background.pixel_format() != MTLPixelFormat::RGBA8Unorm
        {
            return Err(MacMetalVideoProcessError::UnexpectedTextureFormat);
        }
        let (width, height) = (
            input_frame.metadata().format.width,
            input_frame.metadata().format.height,
        );
        if output_pool.dimensions() != (width, height) {
            return Err(MacMetalVideoProcessError::OutputPoolDimensionsMismatch {
                expected: (width, height),
                actual: output_pool.dimensions(),
            });
        }
        let input = self
            .output_importer
            .import_frame(input_frame)
            .map_err(|error| MacMetalVideoProcessError::OutputFrameImport(error.to_string()))?;
        let matte = self
            .output_importer
            .import_frame(matte_frame)
            .map_err(|error| MacMetalVideoProcessError::OutputFrameImport(error.to_string()))?;
        if input.planes().len() != 1
            || input.planes()[0].pixel_format() != ImportedMetalPixelFormat::Bgra8Unorm
            || matte.planes().len() != 1
            || matte.planes()[0].pixel_format() != ImportedMetalPixelFormat::R8Unorm
        {
            return Err(MacMetalVideoProcessError::UnexpectedTextureFormat);
        }
        let mut permit = self.acquire_in_flight_permit()?;
        let output_frame = output_pool
            .create_frame_with_colorimetry(
                input_frame.metadata().sequence,
                input_frame.metadata().timestamp_ns,
                input_frame.metadata().format.colorimetry,
            )
            .map_err(MacMetalVideoProcessError::OutputPool)?;
        let output_import = self
            .output_importer
            .import_frame(&output_frame)
            .map_err(|error| MacMetalVideoProcessError::OutputFrameImport(error.to_string()))?;
        let output_plane = output_import
            .into_bgra_plane()
            .map_err(|error| MacMetalVideoProcessError::OutputFrameImport(error.to_string()))?;
        let output = MacMetalOutputTexture::from_core_video_plane(output_plane, output_frame);
        let command_buffer = self.new_command_buffer();
        self.encode_background_replace(
            input.planes()[0].texture(),
            matte.planes()[0].texture(),
            background,
            output.texture(),
            &command_buffer,
        )?;
        command_buffer.commit();
        permit.submitted = true;
        Ok(MacMetalVideoSubmission {
            command_buffer,
            input: Some(input),
            matte: Some(matte),
            output: Some(output),
            permit: Some(permit),
        })
    }

    /// Crop and scale a BGRA frame around a normalized person rectangle and
    /// write the result into a bounded IOSurface-backed output pool.
    pub fn submit_auto_frame_to_core_video(
        &self,
        input_frame: &VideoFrame,
        crop: [f32; 4],
        output_pool: &MacCoreVideoOutputPool,
    ) -> Result<MacMetalVideoSubmission, MacMetalVideoProcessError> {
        let [origin_x, origin_y, width, height] = crop;
        if !crop.iter().all(|value| value.is_finite())
            || origin_x < 0.0
            || origin_y < 0.0
            || width <= 0.0
            || height <= 0.0
            || origin_x + width > 1.0001
            || origin_y + height > 1.0001
        {
            return Err(MacMetalVideoProcessError::InvalidAutoFrameCrop);
        }
        if input_frame.metadata().format.pixel_format != PixelFormat::Bgra8 {
            return Err(MacMetalVideoProcessError::UnexpectedTextureFormat);
        }
        let (frame_width, frame_height) = (
            input_frame.metadata().format.width,
            input_frame.metadata().format.height,
        );
        if output_pool.dimensions() != (frame_width, frame_height) {
            return Err(MacMetalVideoProcessError::OutputPoolDimensionsMismatch {
                expected: (frame_width, frame_height),
                actual: output_pool.dimensions(),
            });
        }
        let input = self
            .output_importer
            .import_frame(input_frame)
            .map_err(|error| MacMetalVideoProcessError::OutputFrameImport(error.to_string()))?;
        if input.planes().len() != 1
            || input.planes()[0].pixel_format() != ImportedMetalPixelFormat::Bgra8Unorm
        {
            return Err(MacMetalVideoProcessError::UnexpectedTextureFormat);
        }
        let mut permit = self.acquire_in_flight_permit()?;
        let output_frame = output_pool
            .create_frame_with_colorimetry(
                input_frame.metadata().sequence,
                input_frame.metadata().timestamp_ns,
                input_frame.metadata().format.colorimetry,
            )
            .map_err(MacMetalVideoProcessError::OutputPool)?;
        let output_import = self
            .output_importer
            .import_frame(&output_frame)
            .map_err(|error| MacMetalVideoProcessError::OutputFrameImport(error.to_string()))?;
        let output_plane = output_import
            .into_bgra_plane()
            .map_err(|error| MacMetalVideoProcessError::OutputFrameImport(error.to_string()))?;
        let output = MacMetalOutputTexture::from_core_video_plane(output_plane, output_frame);
        let parameters = AutoFrameParameters {
            origin_x,
            origin_y,
            width,
            height,
        };
        let command_buffer = self.new_command_buffer();
        autoreleasepool(|_| {
            let encoder = command_buffer.new_compute_command_encoder();
            encoder.set_compute_pipeline_state(&self.bgra_auto_frame_pipeline);
            encoder.set_texture(0, Some(input.planes()[0].texture()));
            encoder.set_texture(1, Some(output.texture()));
            encoder.set_bytes(
                0,
                std::mem::size_of::<AutoFrameParameters>() as u64,
                (&parameters as *const AutoFrameParameters).cast::<c_void>(),
            );
            encoder.dispatch_threads(
                MTLSize::new(frame_width as u64, frame_height as u64, 1),
                MTLSize::new(THREADS_PER_GROUP, THREADS_PER_GROUP, 1),
            );
            encoder.end_encoding();
        });
        self.compute_dispatches.fetch_add(1, Ordering::Relaxed);
        command_buffer.commit();
        permit.submitted = true;
        Ok(MacMetalVideoSubmission {
            command_buffer,
            input: Some(input),
            matte: None,
            output: Some(output),
            permit: Some(permit),
        })
    }

    /// Convert an imported packed YUYV/YUVS frame to a private BGRA8 texture.
    /// The Core Video surface remains retained until the asynchronous Metal
    /// conversion completes.
    pub fn submit_imported_yuyv_to_bgra(
        &self,
        input: ImportedMetalFrame,
        conversion: MacMetalYuvConversion,
    ) -> Result<MacMetalVideoSubmission, MacMetalVideoProcessError> {
        let (width, height) = validate_imported_yuyv(&input)?;
        let packed = input.planes()[0].texture();
        let mut permit = self.acquire_in_flight_permit()?;
        let output = self.create_output_texture(width, height, MacMetalOutputStorage::Private)?;
        let command_buffer = self.new_command_buffer();
        self.encode_yuyv_to_bgra(packed, &output, &command_buffer, conversion)?;
        command_buffer.commit();
        permit.submitted = true;

        Ok(MacMetalVideoSubmission {
            command_buffer,
            input: Some(input),
            matte: None,
            output: Some(output),
            permit: Some(permit),
        })
    }

    /// Convert an imported P010 frame to a private BGRA8 Metal texture.
    /// This applies YUV matrix/range conversion but no transfer-function
    /// conversion or HDR tone mapping.
    pub fn submit_imported_p010_to_bgra(
        &self,
        input: ImportedMetalFrame,
        conversion: MacMetalYuvConversion,
    ) -> Result<MacMetalVideoSubmission, MacMetalVideoProcessError> {
        self.submit_imported_p010_with_pipeline(
            input,
            conversion,
            MacMetalOutputStorage::Private,
            HdrTransfer::None,
        )
    }

    /// Convert BT.2020 or Display P3 P010 PQ/HLG into sRGB BGRA8 on Metal.
    /// The shader linearizes the HDR transfer, converts source primaries to
    /// BT.709, applies a bounded shoulder with 80% linear SDR reference white,
    /// and encodes sRGB. Shared output is intended only for direct-buffer diagnostics.
    pub fn submit_imported_p010_to_sdr_bgra_with_colorimetry(
        &self,
        input: ImportedMetalFrame,
        colorimetry: Colorimetry,
        output_storage: MacMetalOutputStorage,
    ) -> Result<MacMetalVideoSubmission, MacMetalVideoProcessError> {
        let conversion = MacMetalYuvConversion::resolve_colorimetry(colorimetry);
        let source_primaries = match (colorimetry.primaries, colorimetry.matrix) {
            (ColorPrimaries::Bt2020, MatrixCoefficients::Bt2020) => ColorPrimaries::Bt2020,
            (ColorPrimaries::DisplayP3, MatrixCoefficients::Bt709) => ColorPrimaries::DisplayP3,
            _ => ColorPrimaries::Unknown,
        };
        if source_primaries == ColorPrimaries::Unknown
            || colorimetry.range == ColorRange::Unknown
            || conversion.used_matrix_fallback
            || conversion.used_range_fallback
        {
            return Err(MacMetalVideoProcessError::UnsupportedHdrColorimetry(
                colorimetry,
            ));
        }
        let hdr_transfer = match (source_primaries, colorimetry.transfer) {
            (ColorPrimaries::Bt2020, TransferFunction::Pq) => HdrTransfer::Bt2020Pq,
            (ColorPrimaries::Bt2020, TransferFunction::Hlg) => HdrTransfer::Bt2020Hlg,
            (ColorPrimaries::DisplayP3, TransferFunction::Pq) => HdrTransfer::DisplayP3Pq,
            (ColorPrimaries::DisplayP3, TransferFunction::Hlg) => HdrTransfer::DisplayP3Hlg,
            _ => {
                return Err(MacMetalVideoProcessError::UnsupportedHdrColorimetry(
                    colorimetry,
                ));
            }
        };
        self.submit_imported_p010_with_pipeline(
            input,
            conversion.conversion,
            output_storage,
            hdr_transfer,
        )
    }

    fn submit_imported_p010_with_pipeline(
        &self,
        input: ImportedMetalFrame,
        conversion: MacMetalYuvConversion,
        output_storage: MacMetalOutputStorage,
        hdr_transfer: HdrTransfer,
    ) -> Result<MacMetalVideoSubmission, MacMetalVideoProcessError> {
        let (width, height) = validate_imported_p010(&input)?;
        let planes = input.planes();
        let mut permit = self.acquire_in_flight_permit()?;
        let output = self.create_output_texture(width, height, output_storage)?;
        let command_buffer = self.new_command_buffer();
        self.encode_yuv420_to_texture_with_hdr(
            planes[0].texture(),
            planes[1].texture(),
            output.texture(),
            &command_buffer,
            conversion,
            YuvTextureInput {
                viewport: MacMetalCompositionRect {
                    x: 0,
                    y: 0,
                    width,
                    height,
                },
                format: YuvTextureFormat::P010,
            },
            hdr_transfer,
        )?;
        command_buffer.commit();
        permit.submitted = true;

        Ok(MacMetalVideoSubmission {
            command_buffer,
            input: Some(input),
            matte: None,
            output: Some(output),
            permit: Some(permit),
        })
    }

    /// Compose 1–9 imported NV12/P010/YUYV frames into one private BGRA
    /// texture. Conversion and aspect-fit tiles are written directly into one
    /// Metal output texture; source CVPixelBuffers remain retained until
    /// completion.
    pub fn submit_video_composition(
        &self,
        width: u32,
        height: u32,
        tiles: Vec<MacMetalCompositionTile>,
    ) -> Result<MacMetalCompositionSubmission, MacMetalVideoProcessError> {
        validate_output_dimensions(width, height)?;
        validate_composition_tiles(width, height, &tiles)?;
        let sources = tiles
            .iter()
            .map(|tile| validate_imported_composition_source(&tile.frame))
            .collect::<Result<Vec<_>, _>>()?;
        for source in &sources {
            let device_id = self.device.registry_id();
            let textures = match source {
                ImportedCompositionSource::Planar { luma, chroma, .. } => {
                    [Some(*luma), Some(*chroma)]
                }
                ImportedCompositionSource::Packed422(packed) => [Some(*packed), None],
            };
            for texture in textures.into_iter().flatten() {
                if texture.device().registry_id() != device_id {
                    return Err(MacMetalVideoProcessError::DeviceMismatch);
                }
                if !texture.usage().contains(MTLTextureUsage::ShaderRead) {
                    return Err(MacMetalVideoProcessError::TextureUsageMismatch);
                }
            }
        }

        let mut permit = self.acquire_in_flight_permit()?;
        let output = self.create_output_texture(width, height, MacMetalOutputStorage::Private)?;
        let command_buffer = self.new_command_buffer();
        self.encode_clear_bgra(&output, &command_buffer);
        for (tile, source) in tiles.iter().zip(&sources) {
            match source {
                ImportedCompositionSource::Planar {
                    luma,
                    chroma,
                    format,
                } => {
                    self.encode_yuv420_to_texture(
                        luma,
                        chroma,
                        output.texture(),
                        &command_buffer,
                        tile.conversion,
                        YuvTextureInput {
                            viewport: tile.destination,
                            format: *format,
                        },
                    )?;
                }
                ImportedCompositionSource::Packed422(packed) => {
                    self.encode_yuyv_to_texture(
                        packed,
                        output.texture(),
                        &command_buffer,
                        tile.conversion,
                        tile.destination,
                    )?;
                }
            }
        }
        command_buffer.commit();
        permit.submitted = true;

        self.compositions_submitted.fetch_add(1, Ordering::Relaxed);
        self.composition_tiles_submitted
            .fetch_add(tiles.len() as u64, Ordering::Relaxed);
        self.composition_compute_dispatches_submitted
            .fetch_add((tiles.len() + 1) as u64, Ordering::Relaxed);

        Ok(MacMetalCompositionSubmission {
            command_buffer,
            inputs: Some(tiles.into_iter().map(|tile| tile.frame).collect()),
            output: Some(output),
            permit: Some(permit),
        })
    }

    /// Backwards-compatible name retained for callers that originally used
    /// this API for NV12/P010-only layouts. It now accepts every supported
    /// video format handled by the compositor.
    pub fn submit_yuv420_composition(
        &self,
        width: u32,
        height: u32,
        tiles: Vec<MacMetalCompositionTile>,
    ) -> Result<MacMetalCompositionSubmission, MacMetalVideoProcessError> {
        self.submit_video_composition(width, height, tiles)
    }

    /// Diagnostic composition using synthetic P010 sources. Pixel checks
    /// borrow the shared output buffer; realtime composition keeps the output
    /// on the GPU.
    pub fn synthetic_p010_composition_diagnostic(
        &self,
    ) -> Result<MacMetalCompositionDiagnosticReport, MacMetalVideoProcessError> {
        autoreleasepool(|_| {
            let white_luma =
                self.create_input_texture(MTLPixelFormat::R16Unorm, 2, 2, 4, |bytes, row| {
                    for y in 0..2 {
                        for x in 0..2 {
                            write_shared_u16(bytes, y * row + x * 2, 940 << 6);
                        }
                    }
                })?;
            let gray_luma =
                self.create_input_texture(MTLPixelFormat::R16Unorm, 2, 2, 4, |bytes, row| {
                    for y in 0..2 {
                        for x in 0..2 {
                            write_shared_u16(bytes, y * row + x * 2, 502 << 6);
                        }
                    }
                })?;
            let white_chroma =
                self.create_input_texture(MTLPixelFormat::RG16Unorm, 1, 1, 4, |bytes, _| {
                    write_shared_u16(bytes, 0, 512 << 6);
                    write_shared_u16(bytes, 2, 512 << 6);
                })?;
            let gray_chroma =
                self.create_input_texture(MTLPixelFormat::RG16Unorm, 1, 1, 4, |bytes, _| {
                    write_shared_u16(bytes, 0, 512 << 6);
                    write_shared_u16(bytes, 2, 512 << 6);
                })?;
            let output =
                self.create_output_texture(6, 2, MacMetalOutputStorage::SharedForDiagnostics)?;
            let command_buffer = self.new_command_buffer();
            self.encode_clear_bgra(&output, &command_buffer);
            for (luma, chroma, x) in [
                (&white_luma, &white_chroma, 0),
                (&gray_luma, &gray_chroma, 4),
            ] {
                self.encode_yuv420_to_texture(
                    luma,
                    chroma,
                    output.texture(),
                    &command_buffer,
                    MacMetalYuvConversion::bt709_limited(),
                    YuvTextureInput {
                        viewport: MacMetalCompositionRect {
                            x,
                            y: 0,
                            width: 2,
                            height: 2,
                        },
                        format: YuvTextureFormat::P010,
                    },
                )?;
            }
            command_buffer.commit();
            command_buffer.wait_until_completed();
            if command_buffer.status() != metal::MTLCommandBufferStatus::Completed {
                return Err(MacMetalVideoProcessError::CommandBufferFailed(
                    command_buffer.status(),
                ));
            }
            let left_white_bgra = *output.diagnostic_bgra_pixel(0, 0)?;
            let uncovered_black_bgra = *output.diagnostic_bgra_pixel(2, 0)?;
            let right_gray_bgra = *output.diagnostic_bgra_pixel(4, 0)?;
            if left_white_bgra[..3].iter().any(|channel| *channel < 254)
                || left_white_bgra[3] < 254
                || uncovered_black_bgra[..3].iter().any(|channel| *channel > 1)
                || uncovered_black_bgra[3] < 254
                || right_gray_bgra[..3]
                    .iter()
                    .any(|channel| !(124..=130).contains(channel))
                || right_gray_bgra[3] < 254
            {
                return Err(
                    MacMetalVideoProcessError::CompositionDiagnosticPixelMismatch {
                        left_white_bgra,
                        uncovered_black_bgra,
                        right_gray_bgra,
                    },
                );
            }
            Ok(MacMetalCompositionDiagnosticReport {
                width: 6,
                height: 2,
                tiles: 2,
                gpu_blits: 0,
                adapter_cpu_copy_bytes: 0,
                left_white_bgra,
                uncovered_black_bgra,
                right_gray_bgra,
            })
        })
    }

    /// Diagnostic composition with synthetic NV12 sources. Pixel checks
    /// borrow the shared output buffer; the synthetic path never transfers the
    /// output into a separate CPU allocation.
    pub fn synthetic_nv12_composition_diagnostic(
        &self,
    ) -> Result<MacMetalCompositionDiagnosticReport, MacMetalVideoProcessError> {
        autoreleasepool(|_| {
            let white_luma =
                self.create_input_texture(MTLPixelFormat::R8Unorm, 2, 2, 2, |bytes, row| {
                    bytes[0] = 235;
                    bytes[1] = 235;
                    bytes[row] = 235;
                    bytes[row + 1] = 235;
                })?;
            let white_chroma =
                self.create_input_texture(MTLPixelFormat::RG8Unorm, 1, 1, 2, |bytes, _| {
                    bytes[..2].fill(128)
                })?;
            let gray_luma =
                self.create_input_texture(MTLPixelFormat::R8Unorm, 2, 2, 2, |bytes, row| {
                    bytes[0] = 126;
                    bytes[1] = 126;
                    bytes[row] = 126;
                    bytes[row + 1] = 126;
                })?;
            let gray_chroma =
                self.create_input_texture(MTLPixelFormat::RG8Unorm, 1, 1, 2, |bytes, _| {
                    bytes[..2].fill(128)
                })?;
            let output =
                self.create_output_texture(6, 2, MacMetalOutputStorage::SharedForDiagnostics)?;
            let command_buffer = self.new_command_buffer();
            self.encode_clear_bgra(&output, &command_buffer);
            self.encode_yuv420_to_texture(
                &white_luma,
                &white_chroma,
                output.texture(),
                &command_buffer,
                MacMetalYuvConversion::bt709_limited(),
                YuvTextureInput {
                    viewport: MacMetalCompositionRect {
                        x: 0,
                        y: 0,
                        width: 2,
                        height: 2,
                    },
                    format: YuvTextureFormat::Nv12,
                },
            )?;
            self.encode_yuv420_to_texture(
                &gray_luma,
                &gray_chroma,
                output.texture(),
                &command_buffer,
                MacMetalYuvConversion::bt709_limited(),
                YuvTextureInput {
                    viewport: MacMetalCompositionRect {
                        x: 4,
                        y: 0,
                        width: 2,
                        height: 2,
                    },
                    format: YuvTextureFormat::Nv12,
                },
            )?;
            command_buffer.commit();
            command_buffer.wait_until_completed();
            if command_buffer.status() != metal::MTLCommandBufferStatus::Completed {
                return Err(MacMetalVideoProcessError::CommandBufferFailed(
                    command_buffer.status(),
                ));
            }
            let left_white_bgra = *output.diagnostic_bgra_pixel(0, 0)?;
            let uncovered_black_bgra = *output.diagnostic_bgra_pixel(2, 0)?;
            let right_gray_bgra = *output.diagnostic_bgra_pixel(4, 0)?;
            if left_white_bgra[..3].iter().any(|channel| *channel < 254)
                || left_white_bgra[3] < 254
                || uncovered_black_bgra[..3].iter().any(|channel| *channel > 1)
                || uncovered_black_bgra[3] < 254
                || right_gray_bgra[..3]
                    .iter()
                    .any(|channel| !(124..=130).contains(channel))
                || right_gray_bgra[3] < 254
            {
                return Err(
                    MacMetalVideoProcessError::CompositionDiagnosticPixelMismatch {
                        left_white_bgra,
                        uncovered_black_bgra,
                        right_gray_bgra,
                    },
                );
            }
            Ok(MacMetalCompositionDiagnosticReport {
                width: 6,
                height: 2,
                tiles: 2,
                gpu_blits: 0,
                adapter_cpu_copy_bytes: 0,
                left_white_bgra,
                uncovered_black_bgra,
                right_gray_bgra,
            })
        })
    }

    /// Convert and present an imported NV12 frame directly into a retained
    /// CAMetalLayer drawable. This avoids an intermediate BGRA texture and
    /// keeps the source Core Video planes alive until command completion.
    pub fn submit_imported_nv12_to_drawable(
        &self,
        input: ImportedMetalFrame,
        drawable: MacMetalDrawable,
        conversion: MacMetalYuvConversion,
    ) -> Result<MacMetalPresentationSubmission, MacMetalVideoProcessError> {
        validate_imported_nv12(&input)?;
        let drawable_width = u32::try_from(drawable.texture().width())
            .map_err(|_| MacMetalVideoProcessError::InvalidOutputDimensions)?;
        let drawable_height = u32::try_from(drawable.texture().height())
            .map_err(|_| MacMetalVideoProcessError::InvalidOutputDimensions)?;
        validate_output_dimensions(drawable_width, drawable_height)?;

        let planes = input.planes();
        let mut permit = self.acquire_in_flight_permit()?;
        let command_buffer = self.new_command_buffer();
        self.encode_yuv420_to_texture(
            planes[0].texture(),
            planes[1].texture(),
            drawable.texture(),
            &command_buffer,
            conversion,
            YuvTextureInput {
                viewport: MacMetalCompositionRect {
                    x: 0,
                    y: 0,
                    width: drawable_width,
                    height: drawable_height,
                },
                format: YuvTextureFormat::Nv12,
            },
        )?;
        command_buffer.present_drawable(drawable.as_drawable_ref());
        command_buffer.commit();
        permit.submitted = true;

        Ok(MacMetalPresentationSubmission {
            command_buffer,
            input: Some(input),
            drawable: Some(drawable),
            permit: Some(permit),
        })
    }

    fn acquire_in_flight_permit(
        &self,
    ) -> Result<MacMetalInFlightPermit, MacMetalVideoProcessError> {
        self.frames_in_flight
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                (count < MAX_FRAMES_IN_FLIGHT).then_some(count + 1)
            })
            .map_err(|_| MacMetalVideoProcessError::FrameInFlightLimitReached)?;
        Ok(MacMetalInFlightPermit {
            frames_in_flight: self.frames_in_flight.clone(),
            frames_retired: self.frames_retired.clone(),
            submitted: false,
        })
    }

    pub fn create_output_texture(
        &self,
        width: u32,
        height: u32,
        storage: MacMetalOutputStorage,
    ) -> Result<MacMetalOutputTexture, MacMetalVideoProcessError> {
        validate_output_dimensions(width, height)?;
        let storage_mode = match storage {
            MacMetalOutputStorage::Private => MTLStorageMode::Private,
            MacMetalOutputStorage::SharedForDiagnostics => MTLStorageMode::Shared,
            MacMetalOutputStorage::CoreVideoBacked => {
                return Err(MacMetalVideoProcessError::CoreVideoStorageRequiresPixelBufferPool);
            }
        };
        autoreleasepool(|_| {
            let descriptor = TextureDescriptor::new();
            descriptor.set_texture_type(MTLTextureType::D2);
            descriptor.set_pixel_format(MTLPixelFormat::BGRA8Unorm);
            descriptor.set_width(width as u64);
            descriptor.set_height(height as u64);
            descriptor.set_depth(1);
            descriptor.set_array_length(1);
            descriptor.set_mipmap_level_count(1);
            descriptor.set_sample_count(1);
            descriptor.set_storage_mode(storage_mode);
            descriptor.set_usage(MTLTextureUsage::ShaderRead | MTLTextureUsage::ShaderWrite);
            let (texture, diagnostic_buffer, diagnostic_bytes_per_row) = match storage {
                MacMetalOutputStorage::SharedForDiagnostics => {
                    let packed_row_bytes = (width as usize)
                        .checked_mul(4)
                        .ok_or(MacMetalVideoProcessError::InvalidOutputDimensions)?;
                    let alignment = self
                        .device
                        .minimum_linear_texture_alignment_for_pixel_format(
                            MTLPixelFormat::BGRA8Unorm,
                        )
                        .max(1);
                    let alignment = usize::try_from(alignment)
                        .map_err(|_| MacMetalVideoProcessError::InvalidOutputDimensions)?;
                    let bytes_per_row = packed_row_bytes
                        .checked_add(alignment - 1)
                        .and_then(|value| value.checked_div(alignment))
                        .and_then(|rows| rows.checked_mul(alignment))
                        .ok_or(MacMetalVideoProcessError::InvalidOutputDimensions)?;
                    let buffer_length = bytes_per_row
                        .checked_mul(height as usize)
                        .filter(|length| *length <= MAX_OUTPUT_BYTES)
                        .ok_or(MacMetalVideoProcessError::InvalidOutputDimensions)?;
                    let buffer = self
                        .device
                        .new_buffer(buffer_length as u64, MTLResourceOptions::StorageModeShared);
                    let texture =
                        buffer.new_texture_with_descriptor(&descriptor, 0, bytes_per_row as u64);
                    (texture, Some(buffer), bytes_per_row)
                }
                MacMetalOutputStorage::Private => (
                    self.device.new_texture(&descriptor),
                    None,
                    (width as usize) * 4,
                ),
                MacMetalOutputStorage::CoreVideoBacked => {
                    return Err(MacMetalVideoProcessError::CoreVideoStorageRequiresPixelBufferPool);
                }
            };
            Ok(MacMetalOutputTexture {
                texture,
                diagnostic_buffer,
                diagnostic_bytes_per_row,
                _cv_texture: None,
                frame: None,
                width,
                height,
                storage,
            })
        })
    }

    /// Create a command buffer from the processor's queue. Encoded work stays
    /// asynchronous; the caller decides when to commit and wait for the GPU.
    pub fn new_command_buffer(&self) -> CommandBuffer {
        autoreleasepool(|_| {
            let borrowed = self.command_queue.new_command_buffer();
            // SAFETY: Metal returns an autoreleased command buffer reference.
            // Retain it before this autorelease pool drains, then transfer that
            // +1 reference into metal-rs' owning wrapper.
            let object = borrowed as *const CommandBufferRef as *mut AnyObject;
            let retained_object: *mut AnyObject = unsafe { msg_send![object, retain] };
            let retained = retained_object.cast::<metal::MTLCommandBuffer>();
            unsafe { CommandBuffer::from_ptr(retained) }
        })
    }

    /// Encode NV12-to-BGRA conversion into a caller-owned command buffer.
    /// The caller can encode downstream GPU work before committing the same
    /// command buffer, avoiding a CPU wait or an intermediate readback.
    pub fn encode_nv12_to_bgra(
        &self,
        luma: &TextureRef,
        chroma: &TextureRef,
        output: &MacMetalOutputTexture,
        command_buffer: &CommandBufferRef,
        conversion: MacMetalYuvConversion,
    ) -> Result<(), MacMetalVideoProcessError> {
        self.encode_yuv420_to_texture(
            luma,
            chroma,
            &output.texture,
            command_buffer,
            conversion,
            YuvTextureInput {
                viewport: MacMetalCompositionRect {
                    x: 0,
                    y: 0,
                    width: output.width,
                    height: output.height,
                },
                format: YuvTextureFormat::Nv12,
            },
        )
    }

    /// Encode P010-to-BGRA8 matrix/range conversion into a caller-owned command
    /// buffer. Source values stay in Metal; transfer conversion and HDR tone
    /// mapping are not performed.
    pub fn encode_p010_to_bgra(
        &self,
        luma: &TextureRef,
        chroma: &TextureRef,
        output: &MacMetalOutputTexture,
        command_buffer: &CommandBufferRef,
        conversion: MacMetalYuvConversion,
    ) -> Result<(), MacMetalVideoProcessError> {
        self.encode_yuv420_to_texture(
            luma,
            chroma,
            &output.texture,
            command_buffer,
            conversion,
            YuvTextureInput {
                viewport: MacMetalCompositionRect {
                    x: 0,
                    y: 0,
                    width: output.width,
                    height: output.height,
                },
                format: YuvTextureFormat::P010,
            },
        )
    }

    /// Encode packed YUYV/YUVS-to-BGRA conversion into a caller-owned command
    /// buffer. GBGR422 exposes the source bytes without implicit color
    /// conversion, so the shader applies matrix and range explicitly.
    pub fn encode_yuyv_to_bgra(
        &self,
        packed: &TextureRef,
        output: &MacMetalOutputTexture,
        command_buffer: &CommandBufferRef,
        conversion: MacMetalYuvConversion,
    ) -> Result<(), MacMetalVideoProcessError> {
        self.encode_yuyv_to_texture(
            packed,
            output.texture(),
            command_buffer,
            conversion,
            MacMetalCompositionRect {
                x: 0,
                y: 0,
                width: output.width(),
                height: output.height(),
            },
        )
    }

    fn encode_bgra_brightness(
        &self,
        input: &TextureRef,
        output: &TextureRef,
        command_buffer: &CommandBufferRef,
        brightness: f32,
    ) -> Result<(), MacMetalVideoProcessError> {
        if input.pixel_format() != MTLPixelFormat::BGRA8Unorm
            || output.pixel_format() != MTLPixelFormat::BGRA8Unorm
            || input.width() != output.width()
            || input.height() != output.height()
        {
            return Err(MacMetalVideoProcessError::UnexpectedTextureFormat);
        }
        let device_id = self.device.registry_id();
        if input.device().registry_id() != device_id || output.device().registry_id() != device_id {
            return Err(MacMetalVideoProcessError::DeviceMismatch);
        }
        if !input.usage().contains(MTLTextureUsage::ShaderRead)
            || !output.usage().contains(MTLTextureUsage::ShaderWrite)
        {
            return Err(MacMetalVideoProcessError::TextureUsageMismatch);
        }
        let parameters = BgraProcessingParameters {
            brightness: brightness.clamp(0.5, 1.5),
            soft_focus_strength: self.soft_focus_strength(),
        };
        autoreleasepool(|_| {
            let encoder = command_buffer.new_compute_command_encoder();
            encoder.set_compute_pipeline_state(&self.bgra_brightness_pipeline);
            encoder.set_texture(0, Some(input));
            encoder.set_texture(1, Some(output));
            encoder.set_bytes(
                0,
                std::mem::size_of::<BgraProcessingParameters>() as u64,
                (&parameters as *const BgraProcessingParameters).cast::<c_void>(),
            );
            encoder.dispatch_threads(
                MTLSize::new(output.width() as u64, output.height() as u64, 1),
                MTLSize::new(THREADS_PER_GROUP, THREADS_PER_GROUP, 1),
            );
            encoder.end_encoding();
        });
        self.compute_dispatches.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    fn encode_yuyv_to_texture(
        &self,
        packed: &TextureRef,
        output: &TextureRef,
        command_buffer: &CommandBufferRef,
        conversion: MacMetalYuvConversion,
        viewport: MacMetalCompositionRect,
    ) -> Result<(), MacMetalVideoProcessError> {
        let output_width = u32::try_from(output.width())
            .map_err(|_| MacMetalVideoProcessError::InvalidOutputDimensions)?;
        let output_height = u32::try_from(output.height())
            .map_err(|_| MacMetalVideoProcessError::InvalidOutputDimensions)?;
        validate_output_dimensions(output_width, output_height)?;
        let Some(viewport_right) = viewport.x.checked_add(viewport.width) else {
            return Err(MacMetalVideoProcessError::InvalidCompositionRectangle { index: 0 });
        };
        let Some(viewport_bottom) = viewport.y.checked_add(viewport.height) else {
            return Err(MacMetalVideoProcessError::InvalidCompositionRectangle { index: 0 });
        };
        if viewport.width == 0
            || viewport.height == 0
            || viewport_right > output_width
            || viewport_bottom > output_height
        {
            return Err(MacMetalVideoProcessError::InvalidCompositionRectangle { index: 0 });
        }
        if packed.pixel_format() != MTLPixelFormat::GBGR422
            || output.pixel_format() != MTLPixelFormat::BGRA8Unorm
        {
            return Err(MacMetalVideoProcessError::UnexpectedTextureFormat);
        }
        if packed.width() == 0
            || packed.height() == 0
            || !packed.width().is_multiple_of(2)
            || output_width == 0
            || output_height == 0
        {
            return Err(MacMetalVideoProcessError::InputDimensionsMismatch);
        }
        let device_id = self.device.registry_id();
        if packed.device().registry_id() != device_id || output.device().registry_id() != device_id
        {
            return Err(MacMetalVideoProcessError::DeviceMismatch);
        }
        if !packed.usage().contains(MTLTextureUsage::ShaderRead)
            || !output.usage().contains(MTLTextureUsage::ShaderWrite)
        {
            return Err(MacMetalVideoProcessError::TextureUsageMismatch);
        }

        let parameters = YuvToRgbParameters::new(
            conversion,
            viewport,
            YuvTextureFormat::Yuyv,
            HdrTransfer::None,
            self.brightness(),
            self.soft_focus_strength(),
        );
        autoreleasepool(|_| {
            let encoder = command_buffer.new_compute_command_encoder();
            encoder.set_compute_pipeline_state(&self.yuyv_pipeline);
            encoder.set_texture(0, Some(packed));
            encoder.set_texture(1, Some(output));
            encoder.set_bytes(
                0,
                std::mem::size_of::<YuvToRgbParameters>() as u64,
                (&parameters as *const YuvToRgbParameters).cast::<c_void>(),
            );
            encoder.dispatch_threads(
                MTLSize::new(u64::from(viewport.width), u64::from(viewport.height), 1),
                MTLSize::new(THREADS_PER_GROUP, THREADS_PER_GROUP, 1),
            );
            encoder.end_encoding();
        });
        self.compute_dispatches.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    fn encode_yuv420_to_texture(
        &self,
        luma: &TextureRef,
        chroma: &TextureRef,
        output: &TextureRef,
        command_buffer: &CommandBufferRef,
        conversion: MacMetalYuvConversion,
        input: YuvTextureInput,
    ) -> Result<(), MacMetalVideoProcessError> {
        self.encode_yuv420_to_texture_with_hdr(
            luma,
            chroma,
            output,
            command_buffer,
            conversion,
            input,
            HdrTransfer::None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_yuv420_to_texture_with_hdr(
        &self,
        luma: &TextureRef,
        chroma: &TextureRef,
        output: &TextureRef,
        command_buffer: &CommandBufferRef,
        conversion: MacMetalYuvConversion,
        input: YuvTextureInput,
        hdr_transfer: HdrTransfer,
    ) -> Result<(), MacMetalVideoProcessError> {
        let viewport = input.viewport;
        let format = input.format;
        let output_width = u32::try_from(output.width())
            .map_err(|_| MacMetalVideoProcessError::InvalidOutputDimensions)?;
        let output_height = u32::try_from(output.height())
            .map_err(|_| MacMetalVideoProcessError::InvalidOutputDimensions)?;
        validate_output_dimensions(output_width, output_height)?;
        let Some(viewport_right) = viewport.x.checked_add(viewport.width) else {
            return Err(MacMetalVideoProcessError::InvalidCompositionRectangle { index: 0 });
        };
        let Some(viewport_bottom) = viewport.y.checked_add(viewport.height) else {
            return Err(MacMetalVideoProcessError::InvalidCompositionRectangle { index: 0 });
        };
        if viewport.width == 0
            || viewport.height == 0
            || viewport_right > output_width
            || viewport_bottom > output_height
        {
            return Err(MacMetalVideoProcessError::InvalidCompositionRectangle { index: 0 });
        }
        let dispatch_width = u64::from(viewport.width);
        let dispatch_height = u64::from(viewport.height);
        let input_formats_match = match format {
            YuvTextureFormat::Nv12 => {
                luma.pixel_format() == MTLPixelFormat::R8Unorm
                    && chroma.pixel_format() == MTLPixelFormat::RG8Unorm
            }
            YuvTextureFormat::P010 => {
                luma.pixel_format() == MTLPixelFormat::R16Unorm
                    && chroma.pixel_format() == MTLPixelFormat::RG16Unorm
            }
            YuvTextureFormat::Yuyv => false,
        };
        if !input_formats_match || output.pixel_format() != MTLPixelFormat::BGRA8Unorm {
            return Err(MacMetalVideoProcessError::UnexpectedTextureFormat);
        }
        if luma.width() == 0
            || luma.height() == 0
            || chroma.width() < luma.width().div_ceil(2)
            || chroma.height() < luma.height().div_ceil(2)
        {
            return Err(MacMetalVideoProcessError::InputDimensionsMismatch);
        }
        let device_id = self.device.registry_id();
        if luma.device().registry_id() != device_id
            || chroma.device().registry_id() != device_id
            || output.device().registry_id() != device_id
        {
            return Err(MacMetalVideoProcessError::DeviceMismatch);
        }
        if !luma.usage().contains(MTLTextureUsage::ShaderRead)
            || !chroma.usage().contains(MTLTextureUsage::ShaderRead)
            || !output.usage().contains(MTLTextureUsage::ShaderWrite)
        {
            return Err(MacMetalVideoProcessError::TextureUsageMismatch);
        }

        if !matches!(hdr_transfer, HdrTransfer::None) && !matches!(format, YuvTextureFormat::P010) {
            return Err(MacMetalVideoProcessError::UnexpectedTextureFormat);
        }
        let parameters = YuvToRgbParameters::new(
            conversion,
            viewport,
            format,
            hdr_transfer,
            self.brightness(),
            self.soft_focus_strength(),
        );
        autoreleasepool(|_| {
            let encoder = command_buffer.new_compute_command_encoder();
            encoder.set_compute_pipeline_state(&self.pipeline);
            encoder.set_texture(0, Some(luma));
            encoder.set_texture(1, Some(chroma));
            encoder.set_texture(2, Some(output));
            encoder.set_bytes(
                0,
                std::mem::size_of::<YuvToRgbParameters>() as u64,
                (&parameters as *const YuvToRgbParameters).cast::<c_void>(),
            );
            encoder.dispatch_threads(
                MTLSize::new(dispatch_width, dispatch_height, 1),
                MTLSize::new(THREADS_PER_GROUP, THREADS_PER_GROUP, 1),
            );
            encoder.end_encoding();
        });
        self.compute_dispatches.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    pub fn metrics(&self) -> MacMetalVideoMetrics {
        MacMetalVideoMetrics {
            compute_dispatches_encoded: self.compute_dispatches.load(Ordering::Relaxed),
            frames_in_flight: self.frames_in_flight.load(Ordering::Acquire),
            frames_retired: self.frames_retired.load(Ordering::Acquire),
        }
    }

    pub fn composition_metrics(&self) -> MacMetalCompositionMetrics {
        MacMetalCompositionMetrics {
            compositions_submitted: self.compositions_submitted.load(Ordering::Relaxed),
            tiles_submitted: self.composition_tiles_submitted.load(Ordering::Relaxed),
            compute_dispatches_submitted: self
                .composition_compute_dispatches_submitted
                .load(Ordering::Relaxed),
            // Each tile writes directly to the final texture; there is no
            // intermediate-texture copy stage.
            gpu_blits_submitted: 0,
        }
    }

    fn encode_clear_bgra(&self, output: &MacMetalOutputTexture, command_buffer: &CommandBufferRef) {
        let width = u64::from(output.width);
        let height = u64::from(output.height);
        autoreleasepool(|_| {
            let encoder = command_buffer.new_compute_command_encoder();
            encoder.set_compute_pipeline_state(&self.clear_pipeline);
            encoder.set_texture(0, Some(output.texture()));
            encoder.dispatch_threads(
                MTLSize::new(width, height, 1),
                MTLSize::new(THREADS_PER_GROUP, THREADS_PER_GROUP, 1),
            );
            encoder.end_encoding();
        });
        self.compute_dispatches.fetch_add(1, Ordering::Relaxed);
    }

    /// Run a tiny synthetic NV12 frame through the production shader and
    /// explicitly read the result back for a no-camera GPU diagnostic.
    pub fn synthetic_nv12_diagnostic(
        &self,
    ) -> Result<MacMetalDiagnosticReport, MacMetalVideoProcessError> {
        autoreleasepool(|_| {
            let luma =
                self.create_input_texture(MTLPixelFormat::R8Unorm, 2, 1, 2, |bytes, _| {
                    bytes[0] = 16;
                    bytes[1] = 235;
                })?;
            let chroma =
                self.create_input_texture(MTLPixelFormat::RG8Unorm, 1, 1, 2, |bytes, _| {
                    bytes[..2].fill(128)
                })?;
            let output =
                self.create_output_texture(2, 1, MacMetalOutputStorage::SharedForDiagnostics)?;
            let command_buffer = self.new_command_buffer();
            self.encode_nv12_to_bgra(
                &luma,
                &chroma,
                &output,
                &command_buffer,
                MacMetalYuvConversion::bt709_limited(),
            )?;
            command_buffer.commit();
            command_buffer.wait_until_completed();
            if command_buffer.status() != metal::MTLCommandBufferStatus::Completed {
                return Err(MacMetalVideoProcessError::CommandBufferFailed(
                    command_buffer.status(),
                ));
            }
            let black_pixel_bgra = *output.diagnostic_bgra_pixel(0, 0)?;
            let white_pixel_bgra = *output.diagnostic_bgra_pixel(1, 0)?;
            if black_pixel_bgra[..3].iter().any(|channel| *channel > 1)
                || black_pixel_bgra[3] < 254
                || white_pixel_bgra[..3].iter().any(|channel| *channel < 254)
                || white_pixel_bgra[3] < 254
            {
                return Err(MacMetalVideoProcessError::DiagnosticPixelMismatch {
                    black: black_pixel_bgra,
                    white: white_pixel_bgra,
                });
            }
            Ok(MacMetalDiagnosticReport {
                width: 2,
                height: 1,
                compute_dispatches: 1,
                adapter_cpu_copy_bytes: 0,
                black_pixel_bgra,
                white_pixel_bgra,
            })
        })
    }

    /// Convert synthetic black/white P010 values through the production Metal
    /// shader. Pixel assertions borrow directly from the shared diagnostic
    /// buffer; no CPU readback allocation or transfer conversion runs.
    pub fn synthetic_p010_diagnostic(
        &self,
        conversion: MacMetalYuvConversion,
    ) -> Result<MacMetalDiagnosticReport, MacMetalVideoProcessError> {
        autoreleasepool(|_| {
            let luma_values: [u16; 2] = match conversion.range {
                MacMetalYuvRange::Full => [0, 1023],
                MacMetalYuvRange::Limited => [64, 940],
            };
            let luma =
                self.create_input_texture(MTLPixelFormat::R16Unorm, 2, 1, 4, |bytes, _| {
                    write_shared_u16(bytes, 0, luma_values[0] << 6);
                    write_shared_u16(bytes, 2, luma_values[1] << 6);
                })?;
            let chroma =
                self.create_input_texture(MTLPixelFormat::RG16Unorm, 1, 1, 4, |bytes, _| {
                    write_shared_u16(bytes, 0, 512 << 6);
                    write_shared_u16(bytes, 2, 512 << 6);
                })?;
            let output =
                self.create_output_texture(2, 1, MacMetalOutputStorage::SharedForDiagnostics)?;
            let command_buffer = self.new_command_buffer();
            self.encode_p010_to_bgra(&luma, &chroma, &output, &command_buffer, conversion)?;
            command_buffer.commit();
            command_buffer.wait_until_completed();
            if command_buffer.status() != metal::MTLCommandBufferStatus::Completed {
                return Err(MacMetalVideoProcessError::CommandBufferFailed(
                    command_buffer.status(),
                ));
            }
            let black_pixel_bgra = *output.diagnostic_bgra_pixel(0, 0)?;
            let white_pixel_bgra = *output.diagnostic_bgra_pixel(1, 0)?;
            if black_pixel_bgra[..3].iter().any(|channel| *channel > 1)
                || black_pixel_bgra[3] < 254
                || white_pixel_bgra[..3].iter().any(|channel| *channel < 254)
                || white_pixel_bgra[3] < 254
            {
                return Err(MacMetalVideoProcessError::DiagnosticPixelMismatch {
                    black: black_pixel_bgra,
                    white: white_pixel_bgra,
                });
            }
            Ok(MacMetalDiagnosticReport {
                width: 2,
                height: 1,
                compute_dispatches: 1,
                adapter_cpu_copy_bytes: 0,
                black_pixel_bgra,
                white_pixel_bgra,
            })
        })
    }

    /// Verify aspect-preserving GPU scaling and opaque black letterboxing on
    /// a synthetic 2x1 NV12 frame rendered into a 4x4 texture.
    pub fn synthetic_nv12_resize_diagnostic(
        &self,
    ) -> Result<MacMetalResizeDiagnosticReport, MacMetalVideoProcessError> {
        autoreleasepool(|_| {
            let luma =
                self.create_input_texture(MTLPixelFormat::R8Unorm, 2, 1, 2, |bytes, _| {
                    bytes[0] = 16;
                    bytes[1] = 235;
                })?;
            let chroma =
                self.create_input_texture(MTLPixelFormat::RG8Unorm, 1, 1, 2, |bytes, _| {
                    bytes[..2].fill(128)
                })?;
            let output =
                self.create_output_texture(4, 4, MacMetalOutputStorage::SharedForDiagnostics)?;
            let command_buffer = self.new_command_buffer();
            self.encode_nv12_to_bgra(
                &luma,
                &chroma,
                &output,
                &command_buffer,
                MacMetalYuvConversion::bt709_limited(),
            )?;
            command_buffer.commit();
            command_buffer.wait_until_completed();
            if command_buffer.status() != metal::MTLCommandBufferStatus::Completed {
                return Err(MacMetalVideoProcessError::CommandBufferFailed(
                    command_buffer.status(),
                ));
            }
            let top_bar = *output.diagnostic_bgra_pixel(0, 0)?;
            let fitted_black = *output.diagnostic_bgra_pixel(0, 1)?;
            let fitted_white = *output.diagnostic_bgra_pixel(2, 1)?;
            let bottom_bar = *output.diagnostic_bgra_pixel(0, 3)?;
            if top_bar != [0, 0, 0, 255]
                || bottom_bar != [0, 0, 0, 255]
                || fitted_black[..3].iter().any(|channel| *channel > 1)
                || fitted_black[3] < 254
                || fitted_white[..3].iter().any(|channel| *channel < 254)
                || fitted_white[3] < 254
            {
                return Err(MacMetalVideoProcessError::ResizeDiagnosticPixelMismatch {
                    top_bar,
                    fitted_black,
                    fitted_white,
                    bottom_bar,
                });
            }
            Ok(MacMetalResizeDiagnosticReport {
                input_width: 2,
                input_height: 1,
                output_width: 4,
                output_height: 4,
                adapter_cpu_copy_bytes: 0,
                top_bar,
                fitted_black,
                fitted_white,
                bottom_bar,
            })
        })
    }

    fn create_input_texture(
        &self,
        pixel_format: MTLPixelFormat,
        width: u32,
        height: u32,
        row_bytes: usize,
        initialize: impl FnOnce(&mut [u8], usize),
    ) -> Result<MacMetalSharedInputTexture, MacMetalVideoProcessError> {
        let descriptor = TextureDescriptor::new();
        descriptor.set_texture_type(MTLTextureType::D2);
        descriptor.set_pixel_format(pixel_format);
        descriptor.set_width(width as u64);
        descriptor.set_height(height as u64);
        descriptor.set_depth(1);
        descriptor.set_array_length(1);
        descriptor.set_mipmap_level_count(1);
        descriptor.set_sample_count(1);
        descriptor.set_storage_mode(MTLStorageMode::Shared);
        descriptor.set_usage(MTLTextureUsage::ShaderRead);
        let alignment = self
            .device
            .minimum_linear_texture_alignment_for_pixel_format(pixel_format)
            .max(1);
        let alignment = usize::try_from(alignment)
            .map_err(|_| MacMetalVideoProcessError::InvalidOutputDimensions)?;
        let bytes_per_row = row_bytes
            .checked_add(alignment - 1)
            .and_then(|value| value.checked_div(alignment))
            .and_then(|rows| rows.checked_mul(alignment))
            .ok_or(MacMetalVideoProcessError::InvalidOutputDimensions)?;
        let buffer_length = bytes_per_row
            .checked_mul(height as usize)
            .filter(|length| *length <= MAX_OUTPUT_BYTES)
            .ok_or(MacMetalVideoProcessError::InvalidOutputDimensions)?;
        let buffer = self
            .device
            .new_buffer(buffer_length as u64, MTLResourceOptions::StorageModeShared);
        let contents = buffer.contents().cast::<u8>();
        if contents.is_null() {
            return Err(MacMetalVideoProcessError::InvalidOutputDimensions);
        }
        // SAFETY: The buffer is retained below, Shared storage has CPU-visible
        // contents, and the checked allocation covers every initialized byte.
        let contents = unsafe { std::slice::from_raw_parts_mut(contents, buffer_length) };
        initialize(contents, bytes_per_row);
        let texture = buffer.new_texture_with_descriptor(&descriptor, 0, bytes_per_row as u64);
        Ok(MacMetalSharedInputTexture {
            texture,
            _buffer: buffer,
        })
    }
}

fn write_shared_u16(buffer: &mut [u8], offset: usize, value: u16) {
    assert!(offset.checked_add(2).is_some_and(|end| end <= buffer.len()));
    // SAFETY: The checked range has two writable bytes; write_unaligned avoids
    // requiring a typed alignment guarantee for a byte buffer.
    unsafe {
        buffer
            .as_mut_ptr()
            .add(offset)
            .cast::<u16>()
            .write_unaligned(value.to_le());
    }
}

fn output_colorimetry_for_processing(
    input_format: PixelFormat,
    input: Colorimetry,
) -> Result<(HdrTransfer, Colorimetry), MacMetalVideoProcessError> {
    let hdr_transfer = match (
        input_format,
        input.primaries,
        input.matrix,
        input.range,
        input.transfer,
    ) {
        (
            PixelFormat::P010,
            ColorPrimaries::Bt2020,
            MatrixCoefficients::Bt2020,
            range,
            TransferFunction::Pq,
        ) if range != ColorRange::Unknown => HdrTransfer::Bt2020Pq,
        (
            PixelFormat::P010,
            ColorPrimaries::Bt2020,
            MatrixCoefficients::Bt2020,
            range,
            TransferFunction::Hlg,
        ) if range != ColorRange::Unknown => HdrTransfer::Bt2020Hlg,
        (
            PixelFormat::P010,
            ColorPrimaries::DisplayP3,
            MatrixCoefficients::Bt709,
            range,
            TransferFunction::Pq,
        ) if range != ColorRange::Unknown => HdrTransfer::DisplayP3Pq,
        (
            PixelFormat::P010,
            ColorPrimaries::DisplayP3,
            MatrixCoefficients::Bt709,
            range,
            TransferFunction::Hlg,
        ) if range != ColorRange::Unknown => HdrTransfer::DisplayP3Hlg,
        (_, _, _, _, TransferFunction::Pq | TransferFunction::Hlg) => {
            return Err(MacMetalVideoProcessError::UnsupportedHdrColorimetry(input));
        }
        _ => HdrTransfer::None,
    };

    let output = if hdr_transfer == HdrTransfer::None {
        Colorimetry {
            matrix: MatrixCoefficients::Identity,
            range: ColorRange::Full,
            ..input
        }
    } else {
        Colorimetry {
            primaries: ColorPrimaries::Bt709,
            transfer: TransferFunction::Srgb,
            matrix: MatrixCoefficients::Identity,
            range: ColorRange::Full,
        }
    };
    Ok((hdr_transfer, output))
}

impl MacMetalOutputTexture {
    fn from_core_video_plane(plane: ImportedMetalPlane, frame: VideoFrame) -> Self {
        let width = frame.metadata().format.width;
        let height = frame.metadata().format.height;
        let (cv_texture, texture) = plane.into_parts();
        Self {
            texture,
            diagnostic_buffer: None,
            diagnostic_bytes_per_row: 0,
            _cv_texture: Some(cv_texture),
            frame: Some(frame),
            width,
            height,
            storage: MacMetalOutputStorage::CoreVideoBacked,
        }
    }
}

impl MacMetalVideoSubmission {
    /// Clone the retained Core Video output frame before GPU completion so a
    /// downstream submission on the same command queue can consume it without
    /// a CPU wait. Keep this submission alive until the downstream work has
    /// completed; it owns the input leases and output surface for this stage.
    pub fn output_video_frame(&self) -> Option<VideoFrame> {
        self.output.as_ref()?.video_frame().cloned()
    }

    /// Wait for this conversion and return its GPU-resident output. Realtime
    /// consumers should retire submissions on a worker, not block capture or
    /// audio callbacks.
    pub fn wait(self) -> Result<MacMetalOutputTexture, MacMetalVideoProcessError> {
        self.wait_inner(false).map(|(output, _)| output)
    }

    /// Wait for conversion and return Metal's GPU execution duration when the
    /// completed command buffer exposes valid GPU start/end timestamps.
    pub fn wait_with_timing(
        self,
    ) -> Result<(MacMetalOutputTexture, MacMetalGpuTiming), MacMetalVideoProcessError> {
        self.wait_inner(true).map(|(output, timing)| {
            (
                output,
                timing.unwrap_or(MacMetalGpuTiming {
                    execution_seconds: None,
                }),
            )
        })
    }

    fn wait_inner(
        mut self,
        capture_timing: bool,
    ) -> Result<(MacMetalOutputTexture, Option<MacMetalGpuTiming>), MacMetalVideoProcessError> {
        autoreleasepool(|_| self.command_buffer.wait_until_completed());
        let status = self.command_buffer.status();
        let timing = (capture_timing && status == metal::MTLCommandBufferStatus::Completed)
            .then(|| macos_gpu_timing(&self.command_buffer));
        self.input.take();
        self.matte.take();
        self.permit.take();
        if status != metal::MTLCommandBufferStatus::Completed {
            return Err(MacMetalVideoProcessError::CommandBufferFailed(status));
        }
        let output = self
            .output
            .take()
            .ok_or(MacMetalVideoProcessError::CommandBufferFailed(status))?;
        Ok((output, timing.flatten()))
    }

    pub fn is_complete(&self) -> bool {
        matches!(
            self.command_buffer.status(),
            metal::MTLCommandBufferStatus::Completed | metal::MTLCommandBufferStatus::Error
        )
    }
}

fn macos_gpu_timing(command_buffer: &CommandBuffer) -> Option<MacMetalGpuTiming> {
    let object = command_buffer.as_ptr().cast::<AnyObject>();
    // SAFETY: MTLCommandBuffer exposes these read-only NSTimeInterval
    // properties. Metal documents them as available after completion.
    let start_seconds: f64 = unsafe { msg_send![object, GPUStartTime] };
    // SAFETY: same completed MTLCommandBuffer and property contract as above.
    let end_seconds: f64 = unsafe { msg_send![object, GPUEndTime] };
    let execution_seconds = end_seconds - start_seconds;
    (start_seconds.is_finite() && end_seconds.is_finite() && execution_seconds > 0.0).then_some(
        MacMetalGpuTiming {
            execution_seconds: Some(execution_seconds),
        },
    )
}

impl Drop for MacMetalVideoSubmission {
    fn drop(&mut self) {
        if self.permit.is_some() {
            autoreleasepool(|_| self.command_buffer.wait_until_completed());
            self.input.take();
            self.matte.take();
            self.permit.take();
        }
    }
}

impl MacMetalCompositionSubmission {
    /// Wait for the composition and return its GPU-resident BGRA texture.
    pub fn wait(self) -> Result<MacMetalOutputTexture, MacMetalVideoProcessError> {
        self.wait_inner(false).map(|(output, _)| output)
    }

    /// Wait for composition and return Metal's GPU execution duration when
    /// the completed command buffer exposes valid GPU timestamps.
    pub fn wait_with_timing(
        self,
    ) -> Result<(MacMetalOutputTexture, MacMetalGpuTiming), MacMetalVideoProcessError> {
        self.wait_inner(true).map(|(output, timing)| {
            (
                output,
                timing.unwrap_or(MacMetalGpuTiming {
                    execution_seconds: None,
                }),
            )
        })
    }

    fn wait_inner(
        mut self,
        capture_timing: bool,
    ) -> Result<(MacMetalOutputTexture, Option<MacMetalGpuTiming>), MacMetalVideoProcessError> {
        autoreleasepool(|_| self.command_buffer.wait_until_completed());
        let status = self.command_buffer.status();
        let timing = (capture_timing && status == metal::MTLCommandBufferStatus::Completed)
            .then(|| macos_gpu_timing(&self.command_buffer));
        self.inputs.take();
        self.permit.take();
        if status != metal::MTLCommandBufferStatus::Completed {
            return Err(MacMetalVideoProcessError::CommandBufferFailed(status));
        }
        let output = self
            .output
            .take()
            .ok_or(MacMetalVideoProcessError::CommandBufferFailed(status))?;
        Ok((output, timing.flatten()))
    }

    pub fn is_complete(&self) -> bool {
        matches!(
            self.command_buffer.status(),
            metal::MTLCommandBufferStatus::Completed | metal::MTLCommandBufferStatus::Error
        )
    }
}

impl Drop for MacMetalCompositionSubmission {
    fn drop(&mut self) {
        if self.permit.is_some() {
            autoreleasepool(|_| self.command_buffer.wait_until_completed());
            self.inputs.take();
            self.permit.take();
        }
    }
}

impl MacMetalPresentationSubmission {
    /// Wait for presentation work to finish. Realtime callers should retire
    /// completed submissions on a worker instead of blocking capture.
    pub fn wait(mut self) -> Result<(), MacMetalVideoProcessError> {
        autoreleasepool(|_| self.command_buffer.wait_until_completed());
        let status = self.command_buffer.status();
        self.input.take();
        self.drawable.take();
        self.permit.take();
        if status == metal::MTLCommandBufferStatus::Completed {
            Ok(())
        } else {
            Err(MacMetalVideoProcessError::CommandBufferFailed(status))
        }
    }

    pub fn is_complete(&self) -> bool {
        matches!(
            self.command_buffer.status(),
            metal::MTLCommandBufferStatus::Completed | metal::MTLCommandBufferStatus::Error
        )
    }
}

impl Drop for MacMetalPresentationSubmission {
    fn drop(&mut self) {
        if self.permit.is_some() {
            autoreleasepool(|_| self.command_buffer.wait_until_completed());
            self.input.take();
            self.drawable.take();
            self.permit.take();
        }
    }
}

impl Drop for MacMetalInFlightPermit {
    fn drop(&mut self) {
        if self.submitted {
            self.frames_retired.fetch_add(1, Ordering::Release);
        }
        self.frames_in_flight.fetch_sub(1, Ordering::AcqRel);
    }
}

fn validate_output_dimensions(width: u32, height: u32) -> Result<(), MacMetalVideoProcessError> {
    let bytes = texture_byte_count(width, height)?;
    if width == 0 || height == 0 || bytes > MAX_OUTPUT_BYTES {
        return Err(MacMetalVideoProcessError::InvalidOutputDimensions);
    }
    Ok(())
}

fn texture_byte_count(width: u32, height: u32) -> Result<usize, MacMetalVideoProcessError> {
    usize::try_from(width)
        .ok()
        .and_then(|width| width.checked_mul(height as usize))
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or(MacMetalVideoProcessError::InvalidOutputDimensions)
}

fn validate_composition_tiles(
    output_width: u32,
    output_height: u32,
    tiles: &[MacMetalCompositionTile],
) -> Result<(), MacMetalVideoProcessError> {
    if tiles.is_empty() {
        return Err(MacMetalVideoProcessError::EmptyComposition);
    }
    if tiles.len() > MAX_COMPOSITION_TILES {
        return Err(MacMetalVideoProcessError::TooManyCompositionTiles {
            actual: tiles.len(),
            maximum: MAX_COMPOSITION_TILES,
        });
    }

    for (index, tile) in tiles.iter().enumerate() {
        let rect = tile.destination;
        let Some(right) = rect.x.checked_add(rect.width) else {
            return Err(MacMetalVideoProcessError::InvalidCompositionRectangle { index });
        };
        let Some(bottom) = rect.y.checked_add(rect.height) else {
            return Err(MacMetalVideoProcessError::InvalidCompositionRectangle { index });
        };
        if rect.width == 0 || rect.height == 0 || right > output_width || bottom > output_height {
            return Err(MacMetalVideoProcessError::InvalidCompositionRectangle { index });
        }
    }
    Ok(())
}

fn validate_imported_nv12(
    input: &ImportedMetalFrame,
) -> Result<(u32, u32), MacMetalVideoProcessError> {
    let (luma, chroma) = validate_imported_nv12_planes(input)?;
    let width = u32::try_from(luma.width())
        .map_err(|_| MacMetalVideoProcessError::InvalidOutputDimensions)?;
    let height = u32::try_from(luma.height())
        .map_err(|_| MacMetalVideoProcessError::InvalidOutputDimensions)?;
    if width == 0
        || height == 0
        || chroma.width() < u64::from(width.div_ceil(2))
        || chroma.height() < u64::from(height.div_ceil(2))
    {
        return Err(MacMetalVideoProcessError::InputDimensionsMismatch);
    }
    Ok((width, height))
}

fn validate_imported_yuyv(
    input: &ImportedMetalFrame,
) -> Result<(u32, u32), MacMetalVideoProcessError> {
    let planes = input.planes();
    if planes.len() != 1 || planes[0].pixel_format() != ImportedMetalPixelFormat::Gbgr422 {
        return Err(MacMetalVideoProcessError::UnexpectedTextureFormat);
    }
    let width = u32::try_from(planes[0].width())
        .map_err(|_| MacMetalVideoProcessError::InvalidOutputDimensions)?;
    let height = u32::try_from(planes[0].height())
        .map_err(|_| MacMetalVideoProcessError::InvalidOutputDimensions)?;
    if width == 0 || height == 0 || !width.is_multiple_of(2) {
        return Err(MacMetalVideoProcessError::InputDimensionsMismatch);
    }
    Ok((width, height))
}

fn validate_imported_composition_source(
    input: &ImportedMetalFrame,
) -> Result<ImportedCompositionSource<'_>, MacMetalVideoProcessError> {
    match input.planes() {
        [plane] if plane.pixel_format() == ImportedMetalPixelFormat::Gbgr422 => {
            validate_imported_yuyv(input)?;
            Ok(ImportedCompositionSource::Packed422(plane.texture()))
        }
        [_, _] => {
            let (luma, chroma, format) = validate_imported_yuv420_planes(input)?;
            Ok(ImportedCompositionSource::Planar {
                luma,
                chroma,
                format,
            })
        }
        _ => Err(MacMetalVideoProcessError::UnexpectedTextureFormat),
    }
}

fn validate_imported_nv12_planes(
    input: &ImportedMetalFrame,
) -> Result<(&TextureRef, &TextureRef), MacMetalVideoProcessError> {
    let planes = input.planes();
    if planes.len() != 2
        || planes[0].pixel_format() != ImportedMetalPixelFormat::R8Unorm
        || planes[1].pixel_format() != ImportedMetalPixelFormat::Rg8Unorm
    {
        return Err(MacMetalVideoProcessError::UnexpectedTextureFormat);
    }
    let luma = planes[0].texture();
    let chroma = planes[1].texture();
    if luma.width() == 0
        || luma.height() == 0
        || chroma.width() < luma.width().div_ceil(2)
        || chroma.height() < luma.height().div_ceil(2)
    {
        return Err(MacMetalVideoProcessError::InputDimensionsMismatch);
    }
    Ok((luma, chroma))
}

fn validate_imported_p010(
    input: &ImportedMetalFrame,
) -> Result<(u32, u32), MacMetalVideoProcessError> {
    let (luma, chroma) = validate_imported_p010_planes(input)?;
    let width = u32::try_from(luma.width())
        .map_err(|_| MacMetalVideoProcessError::InvalidOutputDimensions)?;
    let height = u32::try_from(luma.height())
        .map_err(|_| MacMetalVideoProcessError::InvalidOutputDimensions)?;
    if width == 0
        || height == 0
        || chroma.width() < u64::from(width.div_ceil(2))
        || chroma.height() < u64::from(height.div_ceil(2))
    {
        return Err(MacMetalVideoProcessError::InputDimensionsMismatch);
    }
    Ok((width, height))
}

fn validate_imported_p010_planes(
    input: &ImportedMetalFrame,
) -> Result<(&TextureRef, &TextureRef), MacMetalVideoProcessError> {
    let planes = input.planes();
    if planes.len() != 2
        || planes[0].pixel_format() != ImportedMetalPixelFormat::R16Unorm
        || planes[1].pixel_format() != ImportedMetalPixelFormat::Rg16Unorm
    {
        return Err(MacMetalVideoProcessError::UnexpectedTextureFormat);
    }
    let luma = planes[0].texture();
    let chroma = planes[1].texture();
    if luma.width() == 0
        || luma.height() == 0
        || chroma.width() < luma.width().div_ceil(2)
        || chroma.height() < luma.height().div_ceil(2)
    {
        return Err(MacMetalVideoProcessError::InputDimensionsMismatch);
    }
    Ok((luma, chroma))
}

fn validate_imported_yuv420_planes(
    input: &ImportedMetalFrame,
) -> Result<(&TextureRef, &TextureRef, YuvTextureFormat), MacMetalVideoProcessError> {
    let planes = input.planes();
    if planes.len() != 2 {
        return Err(MacMetalVideoProcessError::UnexpectedTextureFormat);
    }
    let format = match (planes[0].pixel_format(), planes[1].pixel_format()) {
        (ImportedMetalPixelFormat::R8Unorm, ImportedMetalPixelFormat::Rg8Unorm) => {
            YuvTextureFormat::Nv12
        }
        (ImportedMetalPixelFormat::R16Unorm, ImportedMetalPixelFormat::Rg16Unorm) => {
            YuvTextureFormat::P010
        }
        _ => return Err(MacMetalVideoProcessError::UnexpectedTextureFormat),
    };
    let luma = planes[0].texture();
    let chroma = planes[1].texture();
    if luma.width() == 0
        || luma.height() == 0
        || chroma.width() < luma.width().div_ceil(2)
        || chroma.height() < luma.height().div_ceil(2)
    {
        return Err(MacMetalVideoProcessError::InputDimensionsMismatch);
    }
    Ok((luma, chroma, format))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MacMetalDiagnosticReport {
    pub width: u32,
    pub height: u32,
    pub compute_dispatches: u64,
    pub adapter_cpu_copy_bytes: usize,
    pub black_pixel_bgra: [u8; 4],
    pub white_pixel_bgra: [u8; 4],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MacMetalResizeDiagnosticReport {
    pub input_width: u32,
    pub input_height: u32,
    pub output_width: u32,
    pub output_height: u32,
    pub adapter_cpu_copy_bytes: usize,
    pub top_bar: [u8; 4],
    pub fitted_black: [u8; 4],
    pub fitted_white: [u8; 4],
    pub bottom_bar: [u8; 4],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MacMetalCompositionDiagnosticReport {
    pub width: u32,
    pub height: u32,
    pub tiles: u32,
    pub gpu_blits: u32,
    pub adapter_cpu_copy_bytes: usize,
    pub left_white_bgra: [u8; 4],
    pub uncovered_black_bgra: [u8; 4],
    pub right_gray_bgra: [u8; 4],
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MacMetalVideoProcessError {
    NoMetalDevice,
    ShaderCompile(String),
    ShaderFunction(String),
    PipelineCreation(String),
    InvalidOutputDimensions,
    UnsupportedHdrColorimetry(Colorimetry),
    UnexpectedTextureFormat,
    InputDimensionsMismatch,
    DeviceMismatch,
    TextureUsageMismatch,
    OutputFrameImportSetup(String),
    OutputFrameImport(String),
    OutputPool(MacCoreVideoOutputPoolError),
    OutputPoolDimensionsMismatch {
        expected: (u32, u32),
        actual: (u32, u32),
    },
    CoreVideoStorageRequiresPixelBufferPool,
    OutputHasNoCoreVideoFrame,
    BackgroundBlurDisabled,
    InvalidAutoFrameCrop,
    EmptyComposition,
    TooManyCompositionTiles {
        actual: usize,
        maximum: usize,
    },
    InvalidCompositionRectangle {
        index: usize,
    },
    FrameInFlightLimitReached,
    DiagnosticPixelsRequireSharedTexture,
    CommandBufferFailed(metal::MTLCommandBufferStatus),
    DiagnosticPixelMismatch {
        black: [u8; 4],
        white: [u8; 4],
    },
    ResizeDiagnosticPixelMismatch {
        top_bar: [u8; 4],
        fitted_black: [u8; 4],
        fitted_white: [u8; 4],
        bottom_bar: [u8; 4],
    },
    CompositionDiagnosticPixelMismatch {
        left_white_bgra: [u8; 4],
        uncovered_black_bgra: [u8; 4],
        right_gray_bgra: [u8; 4],
    },
}

impl fmt::Display for MacMetalVideoProcessError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoMetalDevice => formatter.write_str("Metal has no system default device"),
            Self::ShaderCompile(error) => {
                write!(formatter, "Metal shader compilation failed: {error}")
            }
            Self::ShaderFunction(error) => {
                write!(formatter, "Metal shader function is unavailable: {error}")
            }
            Self::PipelineCreation(error) => {
                write!(formatter, "Metal compute pipeline creation failed: {error}")
            }
            Self::InvalidOutputDimensions => formatter.write_str(
                "Metal output dimensions are empty or exceed the bounded allocation size",
            ),
            Self::UnsupportedHdrColorimetry(colorimetry) => write!(
                formatter,
                "HDR tone mapping requires a supported explicit BT.2020 or Display P3 matrix/primaries with PQ or HLG transfer metadata; got {colorimetry:?}"
            ),
            Self::UnexpectedTextureFormat => formatter.write_str(
                "video conversion requires supported YUV planes or packed YUYV and BGRA8 output textures",
            ),
            Self::InputDimensionsMismatch => {
                formatter.write_str("video input plane or output dimensions do not match")
            }
            Self::DeviceMismatch => formatter.write_str(
                "YUV input and output textures must belong to the processor's Metal device",
            ),
            Self::TextureUsageMismatch => formatter.write_str(
                "Metal input textures need ShaderRead and output texture needs ShaderWrite usage",
            ),
            Self::OutputFrameImportSetup(error) => write!(
                formatter,
                "could not create writable Core Video Metal cache: {error}"
            ),
            Self::OutputFrameImport(error) => {
                write!(formatter, "could not import the Core Video output frame: {error}")
            }
            Self::OutputPool(error) => write!(formatter, "Core Video output pool failed: {error}"),
            Self::OutputPoolDimensionsMismatch { expected, actual } => write!(
                formatter,
                "Core Video output pool is {actual:?}, expected input size {expected:?}"
            ),
            Self::CoreVideoStorageRequiresPixelBufferPool => formatter.write_str(
                "Core Video-backed output textures must be allocated from a pixel buffer pool",
            ),
            Self::OutputHasNoCoreVideoFrame => {
                formatter.write_str("Metal output texture is not backed by a Core Video frame")
            }
            Self::BackgroundBlurDisabled => {
                formatter.write_str("Metal background blur was not enabled for this encoder")
            }
            Self::InvalidAutoFrameCrop => formatter.write_str(
                "auto-framing crop must be a finite rectangle inside the frame",
            ),
            Self::EmptyComposition => {
                formatter.write_str("Metal composition requires at least one visible tile")
            }
            Self::TooManyCompositionTiles { actual, maximum } => write!(
                formatter,
                "Metal composition has {actual} tiles; the bounded maximum is {maximum}"
            ),
            Self::InvalidCompositionRectangle { index } => write!(
                formatter,
                "Metal composition tile {index} has an empty or out-of-bounds destination rectangle"
            ),
            Self::FrameInFlightLimitReached => formatter.write_str(
                "Metal frame processing is backpressured because the in-flight frame limit is full",
            ),
            Self::DiagnosticPixelsRequireSharedTexture => formatter.write_str(
                "diagnostic pixel access requires a shared buffer-backed output texture",
            ),
            Self::CommandBufferFailed(status) => write!(
                formatter,
                "Metal compute command buffer ended with status {status:?}"
            ),
            Self::DiagnosticPixelMismatch { black, white } => write!(
                formatter,
                "YUV diagnostic output mismatch: black={black:?}, white={white:?}"
            ),
            Self::ResizeDiagnosticPixelMismatch {
                top_bar,
                fitted_black,
                fitted_white,
                bottom_bar,
            } => write!(
                formatter,
                "YUV resize diagnostic mismatch: bars={top_bar:?}/{bottom_bar:?}, content={fitted_black:?}/{fitted_white:?}"
            ),
            Self::CompositionDiagnosticPixelMismatch {
                left_white_bgra,
                uncovered_black_bgra,
                right_gray_bgra,
            } => write!(
                formatter,
                "Metal composition diagnostic mismatch: left={left_white_bgra:?}, gap={uncovered_black_bgra:?}, right={right_gray_bgra:?}"
            ),
        }
    }
}

impl std::error::Error for MacMetalVideoProcessError {}
