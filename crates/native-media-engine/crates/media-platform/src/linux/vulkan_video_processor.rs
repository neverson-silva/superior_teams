//! Vulkan compute conversion from packed YUYV to NV12.
//!
//! Capture buffers are currently CPU mapped on this host, so the adapter
//! records the upload and readback copies instead of calling this route
//! zero-copy. The shader performs the packed-to-planar conversion and 4:2:2
//! to 4:2:0 chroma reduction on the selected Vulkan device.

use std::{
    borrow::Cow,
    sync::{Arc, mpsc},
    time::Duration,
};

use superiorteams_media_application::ports::gpu_video::{
    GpuVideoPort, VideoCompositorPort, VideoProcessingPort,
};
use superiorteams_media_core::frame::{
    ColorPrimaries, ColorRange, Colorimetry, MatrixCoefficients, PixelFormat, TransferFunction,
    VideoFormat, VideoFrame, VideoFrameMetadata, VideoPlaneLayout,
};

use super::{
    LinuxPipeWireNativeVideoFrame, LinuxPortalNativeVideoFrame, LinuxV4l2NativeVideoFrame,
    LinuxVulkanDmaBufImporter, LinuxVulkanDmaBufVideoFrame,
};

const YUYV_TO_NV12_SHADER: &str = r#"
struct Parameters {
    width: u32,
    height: u32,
    words_per_row: u32,
    _padding: u32,
};

@group(0) @binding(0) var<storage, read> input_words: array<u32>;
@group(0) @binding(1) var<storage, read_write> output_words: array<u32>;
@group(0) @binding(2) var<uniform> parameters: Parameters;

@compute @workgroup_size(16, 8, 1)
fn main(@builtin(global_invocation_id) invocation: vec3<u32>) {
    let group_x = invocation.x;
    let row = invocation.y;
    let groups_per_row = parameters.width / 4u;
    if group_x >= groups_per_row || row >= parameters.height {
        return;
    }

    let input_index = row * parameters.words_per_row + group_x * 2u;
    let pair0 = input_words[input_index];
    let pair1 = input_words[input_index + 1u];
    let y0 = pair0 & 0xffu;
    let y1 = (pair0 >> 16u) & 0xffu;
    let y2 = pair1 & 0xffu;
    let y3 = (pair1 >> 16u) & 0xffu;
    let luma_index = row * groups_per_row + group_x;
    output_words[luma_index] = y0 | (y1 << 8u) | (y2 << 16u) | (y3 << 24u);

    if (row & 1u) == 0u && row + 1u < parameters.height {
        let next_index = input_index + parameters.words_per_row;
        let next_pair0 = input_words[next_index];
        let next_pair1 = input_words[next_index + 1u];
        let u0 = (((pair0 >> 8u) & 0xffu) + ((next_pair0 >> 8u) & 0xffu) + 1u) / 2u;
        let v0 = (((pair0 >> 24u) & 0xffu) + ((next_pair0 >> 24u) & 0xffu) + 1u) / 2u;
        let u1 = (((pair1 >> 8u) & 0xffu) + ((next_pair1 >> 8u) & 0xffu) + 1u) / 2u;
        let v1 = (((pair1 >> 24u) & 0xffu) + ((next_pair1 >> 24u) & 0xffu) + 1u) / 2u;
        let chroma_base = parameters.width * parameters.height / 4u;
        let chroma_index = chroma_base + (row / 2u) * groups_per_row + group_x;
        output_words[chroma_index] = u0 | (v0 << 8u) | (u1 << 16u) | (v1 << 24u);
    }
}
"#;

const BGRA_TO_NV12_SHADER: &str = r#"
struct Parameters {
    width: u32,
    height: u32,
    words_per_row: u32,
    _padding: u32,
};

@group(0) @binding(0) var<storage, read> input_words: array<u32>;
@group(0) @binding(1) var<storage, read_write> output_words: array<u32>;
@group(0) @binding(2) var<uniform> parameters: Parameters;

fn channel(pixel: u32, shift: u32) -> u32 {
    return (pixel >> shift) & 0xffu;
}

fn luma(pixel: u32) -> u32 {
    let red = i32(channel(pixel, 16u));
    let green = i32(channel(pixel, 8u));
    let blue = i32(channel(pixel, 0u));
    return u32(clamp(16 + ((47 * red + 157 * green + 16 * blue + 128) >> 8), 16, 235));
}

fn chroma(pixel0: u32, pixel1: u32, pixel2: u32, pixel3: u32) -> vec2<u32> {
    let red = i32((channel(pixel0, 16u) + channel(pixel1, 16u) + channel(pixel2, 16u) + channel(pixel3, 16u) + 2u) / 4u);
    let green = i32((channel(pixel0, 8u) + channel(pixel1, 8u) + channel(pixel2, 8u) + channel(pixel3, 8u) + 2u) / 4u);
    let blue = i32((channel(pixel0, 0u) + channel(pixel1, 0u) + channel(pixel2, 0u) + channel(pixel3, 0u) + 2u) / 4u);
    let u = 128 + ((-26 * red - 87 * green + 112 * blue + 128) >> 8);
    let v = 128 + ((112 * red - 102 * green - 10 * blue + 128) >> 8);
    return vec2<u32>(u32(clamp(u, 16, 240)), u32(clamp(v, 16, 240)));
}

@compute @workgroup_size(16, 8, 1)
fn main(@builtin(global_invocation_id) invocation: vec3<u32>) {
    let group_x = invocation.x;
    let row = invocation.y;
    let groups_per_row = parameters.width / 4u;
    if group_x >= groups_per_row || row >= parameters.height {
        return;
    }

    let input_index = row * parameters.words_per_row + group_x * 4u;
    let pixel0 = input_words[input_index];
    let pixel1 = input_words[input_index + 1u];
    let pixel2 = input_words[input_index + 2u];
    let pixel3 = input_words[input_index + 3u];
    let luma_index = row * groups_per_row + group_x;
    output_words[luma_index] = luma(pixel0) | (luma(pixel1) << 8u) | (luma(pixel2) << 16u) | (luma(pixel3) << 24u);

    if (row & 1u) == 0u {
        let next_index = input_index + parameters.words_per_row;
        let next0 = input_words[next_index];
        let next1 = input_words[next_index + 1u];
        let next2 = input_words[next_index + 2u];
        let next3 = input_words[next_index + 3u];
        let uv0 = chroma(pixel0, pixel1, next0, next1);
        let uv1 = chroma(pixel2, pixel3, next2, next3);
        let chroma_base = parameters.width * parameters.height / 4u;
        let chroma_index = chroma_base + (row / 2u) * groups_per_row + group_x;
        output_words[chroma_index] = uv0.x | (uv0.y << 8u) | (uv1.x << 16u) | (uv1.y << 24u);
    }
}
"#;

const P010_HDR_TO_BGRA_SDR_SHADER: &str = r#"
struct Parameters {
    width: u32,
    height: u32,
    matrix: u32,
    full_range: u32,
    transfer: u32,
    primaries: u32,
    _padding0: u32,
    _padding1: u32,
};

@group(0) @binding(0) var<storage, read> input_words: array<u32>;
@group(0) @binding(1) var<storage, read_write> output_words: array<u32>;
@group(0) @binding(2) var<uniform> parameters: Parameters;

fn load_u16(byte_index: u32) -> u32 {
    let packed = input_words[byte_index / 4u];
    return (packed >> ((byte_index & 2u) * 8u)) & 0xffffu;
}

fn pq_to_relative_100_nits(encoded: vec3<f32>) -> vec3<f32> {
    let m1 = 2610.0 / 16384.0;
    let m2 = 2523.0 / 32.0;
    let c1 = 3424.0 / 4096.0;
    let c2 = 2413.0 / 128.0;
    let c3 = 2392.0 / 128.0;
    let powered = pow(clamp(encoded, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 / m2));
    let numerator = max(powered - vec3<f32>(c1), vec3<f32>(0.0));
    let denominator = max(vec3<f32>(c2) - vec3<f32>(c3) * powered, vec3<f32>(0.000001));
    return pow(numerator / denominator, vec3<f32>(1.0 / m1)) * 100.0;
}

fn hlg_to_relative_100_nits(encoded: vec3<f32>) -> vec3<f32> {
    let a = 0.17883277;
    let b = 0.28466892;
    let c = 0.55991073;
    let signal = clamp(encoded, vec3<f32>(0.0), vec3<f32>(1.0));
    let low = signal * signal / 3.0;
    let high = (exp((signal - vec3<f32>(c)) / a) + vec3<f32>(b)) / 12.0;
    let scene_linear = select(low, high, signal > vec3<f32>(0.5));
    return pow(scene_linear, vec3<f32>(1.2)) * 10.0;
}

fn convert_to_bt709_primaries(linear_source: vec3<f32>) -> vec3<f32> {
    if parameters.primaries == 0u {
        return max(vec3<f32>(
            dot(linear_source, vec3<f32>( 1.660491, -0.587641, -0.072850)),
            dot(linear_source, vec3<f32>(-0.124550,  1.132900, -0.008349)),
            dot(linear_source, vec3<f32>(-0.018151, -0.100579,  1.118730))
        ), vec3<f32>(0.0));
    }
    return max(vec3<f32>(
        dot(linear_source, vec3<f32>( 1.224745, -0.224904,  0.000000)),
        dot(linear_source, vec3<f32>(-0.042058,  1.042081,  0.000000)),
        dot(linear_source, vec3<f32>(-0.019642, -0.078655,  1.098537))
    ), vec3<f32>(0.0));
}

fn hdr_to_srgb(encoded: vec3<f32>) -> vec3<f32> {
    var linear_source = vec3<f32>(0.0);
    if parameters.transfer == 1u {
        linear_source = pq_to_relative_100_nits(encoded);
    } else {
        linear_source = hlg_to_relative_100_nits(encoded);
    }
    let linear_709 = convert_to_bt709_primaries(linear_source);
    let luminance = dot(linear_709, vec3<f32>(0.2126, 0.7152, 0.0722));
    let mapped_luminance = select(
        0.8 + 0.2 * (1.0 - exp(-(luminance - 1.0) * 0.5)),
        luminance * 0.8,
        luminance <= 1.0
    );
    var mapped_linear = vec3<f32>(0.0);
    if luminance > 0.000001 {
        mapped_linear = linear_709 * (mapped_luminance / luminance);
    }
    let srgb_linear = clamp(mapped_linear, vec3<f32>(0.0), vec3<f32>(1.0));
    let low = srgb_linear * 12.92;
    let high = 1.055 * pow(srgb_linear, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return clamp(select(low, high, srgb_linear > vec3<f32>(0.0031308)), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn p010_yuv_to_srgb(x: u32, y: u32) -> vec3<f32> {
    let width = parameters.width;
    let y_index = (y * width + x) * 2u;
    let uv_offset = width * parameters.height * 2u;
    let uv_index = uv_offset + ((y / 2u) * width + (x / 2u) * 2u) * 2u;
    let y_code = f32(load_u16(y_index) >> 6u);
    let u_code = f32(load_u16(uv_index) >> 6u);
    let v_code = f32(load_u16(uv_index + 2u) >> 6u);

    var luma = y_code / 1023.0;
    var u = (u_code - 512.0) / 1023.0;
    var v = (v_code - 512.0) / 1023.0;
    if parameters.full_range == 0u {
        luma = max(y_code - 64.0, 0.0) / 876.0;
        u = (u_code - 512.0) / 896.0;
        v = (v_code - 512.0) / 896.0;
    }

    var red = luma;
    var green = luma;
    var blue = luma;
    if parameters.matrix == 0u {
        red = luma + 1.4746 * v;
        green = luma - 0.164553 * u - 0.571353 * v;
        blue = luma + 1.8814 * u;
    } else {
        red = luma + 1.5748 * v;
        green = luma - 0.187324 * u - 0.468124 * v;
        blue = luma + 1.8556 * u;
    }
    return hdr_to_srgb(clamp(vec3<f32>(red, green, blue), vec3<f32>(0.0), vec3<f32>(1.0)));
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) invocation: vec3<u32>) {
    let x = invocation.x;
    let y = invocation.y;
    if x >= parameters.width || y >= parameters.height {
        return;
    }
    let rgb = vec3<u32>(round(p010_yuv_to_srgb(x, y) * 255.0));
    let bgra = 0xff000000u | (rgb.x << 16u) | (rgb.y << 8u) | rgb.z;
    output_words[y * parameters.width + x] = bgra;
}
"#;

pub(super) const NV12_COMPOSITION_SHADER: &str = r#"
struct Tile {
    source_width: u32,
    source_height: u32,
    destination_x: u32,
    destination_y: u32,
    destination_width: u32,
    destination_height: u32,
    y_offset: u32,
    uv_offset: u32,
    y_stride: u32,
    uv_stride: u32,
    matrix: u32,
    full_range: u32,
    transfer: u32,
    primaries: u32,
    _padding1: u32,
    _padding2: u32,
};

struct Parameters {
    output_width: u32,
    output_height: u32,
    tile_count: u32,
    _padding: u32,
    tiles: array<Tile, 9>,
};

@group(0) @binding(0) var<storage, read> input_bytes: array<u32>;
@group(0) @binding(1) var<storage, read_write> output_pixels: array<u32>;
@group(0) @binding(2) var<uniform> parameters: Parameters;

fn load_byte(index: u32) -> u32 {
    let packed = input_bytes[index / 4u];
    return (packed >> ((index & 3u) * 8u)) & 0xffu;
}

fn clamp_byte(value: i32) -> u32 {
    return u32(clamp(value, 0, 255));
}

fn decode_sdr_transfer(value: f32, transfer: u32) -> f32 {
    if transfer == 0u {
        if value <= 0.04045 {
            return value / 12.92;
        }
        return pow((value + 0.055) / 1.055, 2.4);
    }
    if value < 0.081 {
        return value / 4.5;
    }
    return pow((value + 0.099) / 1.099, 1.0 / 0.45);
}

fn encode_srgb_transfer(value: f32) -> f32 {
    let bounded = clamp(value, 0.0, 1.0);
    if bounded <= 0.0031308 {
        return bounded * 12.92;
    }
    return 1.055 * pow(bounded, 1.0 / 2.4) - 0.055;
}

fn convert_to_bt709_primaries(rgb: vec3<f32>, primaries: u32) -> vec3<f32> {
    if primaries == 1u {
        return vec3<f32>(
            dot(vec3<f32>(0.939543, 0.050181, 0.010276), rgb),
            dot(vec3<f32>(0.017771, 0.965793, 0.016435), rgb),
            dot(vec3<f32>(-0.001622, -0.004370, 1.005992), rgb),
        );
    }
    if primaries == 2u {
        return vec3<f32>(
            dot(vec3<f32>(1.044044, -0.044043, 0.0), rgb),
            rgb.y,
            dot(vec3<f32>(0.0, 0.011793, 0.988207), rgb),
        );
    }
    if primaries == 3u {
        return vec3<f32>(
            dot(vec3<f32>(1.660491, -0.587641, -0.072850), rgb),
            dot(vec3<f32>(-0.124551, 1.132900, -0.008349), rgb),
            dot(vec3<f32>(-0.018151, -0.100579, 1.118730), rgb),
        );
    }
    if primaries == 4u {
        return vec3<f32>(
            dot(vec3<f32>(1.224940, -0.224940, 0.0), rgb),
            dot(vec3<f32>(-0.042057, 1.042057, 0.0), rgb),
            dot(vec3<f32>(-0.019638, -0.078636, 1.098274), rgb),
        );
    }
    if primaries == 5u {
        return vec3<f32>(
            dot(vec3<f32>(1.157516, -0.154962, -0.002554), rgb),
            dot(vec3<f32>(-0.041500, 1.045568, -0.004068), rgb),
            dot(vec3<f32>(-0.018050, -0.078578, 1.096629), rgb),
        );
    }
    return rgb;
}

fn normalize_sdr_rgb(rgb: vec3<u32>, transfer: u32, primaries: u32) -> vec3<u32> {
    let encoded = vec3<f32>(rgb) / vec3<f32>(255.0);
    let linear = vec3<f32>(
        decode_sdr_transfer(encoded.x, transfer),
        decode_sdr_transfer(encoded.y, transfer),
        decode_sdr_transfer(encoded.z, transfer),
    );
    let bt709 = convert_to_bt709_primaries(linear, primaries);
    let normalized = vec3<f32>(encode_srgb_transfer(bt709.x), encode_srgb_transfer(bt709.y), encode_srgb_transfer(bt709.z));
    return vec3<u32>(round(clamp(normalized, vec3<f32>(0.0), vec3<f32>(1.0)) * vec3<f32>(255.0)));
}

fn yuv_to_rgb(y_sample: u32, u_sample: u32, v_sample: u32, tile: Tile) -> vec3<u32> {
    let y = i32(y_sample);
    let u = i32(u_sample) - 128;
    let v = i32(v_sample) - 128;
    var r: i32;
    var g: i32;
    var b: i32;

    if tile.full_range == 0u {
        let c = max(y - 16, 0);
        if tile.matrix == 0u {
            r = (298 * c + 409 * v + 128) >> 8;
            g = (298 * c - 100 * u - 208 * v + 128) >> 8;
            b = (298 * c + 516 * u + 128) >> 8;
        } else if tile.matrix == 1u {
            r = (298 * c + 459 * v + 128) >> 8;
            g = (298 * c - 55 * u - 136 * v + 128) >> 8;
            b = (298 * c + 541 * u + 128) >> 8;
        } else {
            r = (298 * c + 430 * v + 128) >> 8;
            g = (298 * c - 48 * u - 167 * v + 128) >> 8;
            b = (298 * c + 548 * u + 128) >> 8;
        }
    } else if tile.matrix == 0u {
        r = y + ((359 * v + 128) >> 8);
        g = y - ((88 * u + 183 * v + 128) >> 8);
        b = y + ((454 * u + 128) >> 8);
    } else if tile.matrix == 1u {
        r = y + ((403 * v + 128) >> 8);
        g = y - ((48 * u + 120 * v + 128) >> 8);
        b = y + ((475 * u + 128) >> 8);
    } else {
        r = y + ((377 * v + 128) >> 8);
        g = y - ((42 * u + 146 * v + 128) >> 8);
        b = y + ((482 * u + 128) >> 8);
    }

    return vec3<u32>(clamp_byte(r), clamp_byte(g), clamp_byte(b));
}

@compute @workgroup_size(16, 8, 1)
fn main(@builtin(global_invocation_id) invocation: vec3<u32>) {
    let output_x = invocation.x;
    let output_y = invocation.y;
    if output_x >= parameters.output_width || output_y >= parameters.output_height {
        return;
    }

    var selected_tile: i32 = -1;
    var selected_x = 0u;
    var selected_y = 0u;
    for (var index = 0u; index < parameters.tile_count; index = index + 1u) {
        let tile = parameters.tiles[index];
        if output_x < tile.destination_x || output_y < tile.destination_y
            || output_x >= tile.destination_x + tile.destination_width
            || output_y >= tile.destination_y + tile.destination_height {
            continue;
        }

        let local_x = f32(output_x - tile.destination_x) + 0.5;
        let local_y = f32(output_y - tile.destination_y) + 0.5;
        let source_aspect = f32(tile.source_width) / f32(tile.source_height);
        let destination_aspect = f32(tile.destination_width) / f32(tile.destination_height);
        var fitted_width = f32(tile.destination_width);
        var fitted_height = f32(tile.destination_height);
        var offset_x = 0.0;
        var offset_y = 0.0;
        if source_aspect > destination_aspect {
            fitted_height = fitted_width / source_aspect;
            offset_y = (f32(tile.destination_height) - fitted_height) * 0.5;
        } else {
            fitted_width = fitted_height * source_aspect;
            offset_x = (f32(tile.destination_width) - fitted_width) * 0.5;
        }
        if local_x < offset_x || local_y < offset_y
            || local_x >= offset_x + fitted_width || local_y >= offset_y + fitted_height {
            continue;
        }
        selected_tile = i32(index);
        selected_x = min(u32((local_x - offset_x) * f32(tile.source_width) / fitted_width), tile.source_width - 1u);
        selected_y = min(u32((local_y - offset_y) * f32(tile.source_height) / fitted_height), tile.source_height - 1u);
    }

    var pixel = 0xff000000u;
    if selected_tile >= 0 {
        let tile = parameters.tiles[u32(selected_tile)];
        let y_index = tile.y_offset + selected_y * tile.y_stride + selected_x;
        let uv_index = tile.uv_offset + (selected_y / 2u) * tile.uv_stride + (selected_x / 2u) * 2u;
        let rgb = yuv_to_rgb(load_byte(y_index), load_byte(uv_index), load_byte(uv_index + 1u), tile);
        let srgb = normalize_sdr_rgb(rgb, tile.transfer, tile.primaries);
        pixel = 0xff000000u | (srgb.x << 16u) | (srgb.y << 8u) | srgb.z;
    }
    output_pixels[output_y * parameters.output_width + output_x] = pixel;
}
"#;

pub(super) const MAX_COMPOSITION_TILES: usize = 9;
const DEFAULT_MAX_COMPOSITION_SKEW_NS: u64 = 50_000_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LinuxVulkanCompositionRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

pub struct LinuxVulkanCompositionTile {
    pub frame: VideoFrame,
    pub destination: LinuxVulkanCompositionRect,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LinuxVulkanCompositionMetrics {
    pub adapter_name: String,
    pub adapter_driver: String,
    pub tiles_composed: usize,
    pub timestamp_skew_ns: u64,
    pub source_bytes_read: u64,
    /// Logical NV12 payload sampled directly from imported GPU DMA-BUFs.
    pub native_source_bytes_read: u64,
    /// Number of source DMA-BUFs imported into the compositor's Vulkan device.
    pub native_source_imports: usize,
    pub row_pack_bytes_copied: u64,
    pub upload_bytes: u64,
    pub readback_bytes: u64,
    /// True when the composed frame remains in an exported GPU DMA-BUF.
    pub native_output: bool,
    /// Why composition fell back to the CPU-backed WGPU output path.
    pub native_composition_fallback_reason: Option<String>,
    pub compute_dispatches: u64,
    /// Source frames stay owned by the submission until the readback fence completes.
    pub source_tiles_retained_through_completion: usize,
}

pub struct LinuxVulkanCompositionSubmission {
    pub frame: VideoFrame,
    pub metrics: LinuxVulkanCompositionMetrics,
}

struct PackedNv12CompositionSources {
    bytes: Vec<u8>,
    tiles: Vec<[u32; 16]>,
    source_bytes_read: usize,
    colorimetry: Colorimetry,
}

#[derive(Clone, Debug)]
pub struct LinuxVulkanVideoProcessRequest {
    pub frame: VideoFrame,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LinuxVulkanVideoProcessorMetrics {
    pub adapter_name: String,
    pub adapter_driver: String,
    pub adapter_backend: String,
    pub frames_processed: u64,
    pub source_bytes_read: u64,
    /// Logical input payload read by a shader from an imported DMA-BUF.
    /// This is distinct from CPU read/pack and transfer counts.
    pub dma_buf_source_bytes_read: u64,
    /// Logical input payload read by a shader from an imported Portal host allocation.
    pub host_pointer_source_bytes_read: u64,
    pub row_pack_bytes_copied: u64,
    pub upload_bytes: u64,
    /// Why a reusable Portal host allocation could not be imported and the
    /// frame therefore used the measured host-upload path.
    pub host_pointer_import_fallback_reason: Option<String>,
    /// True when this Portal slot reused the Vulkan import created by an
    /// earlier frame from the same PipeWire buffer allocation.
    pub host_pointer_import_cache_hit: bool,
    pub readback_bytes: u64,
    /// True when the processed output remains in an exported Vulkan DMA-BUF.
    pub native_output: bool,
    /// Why output export was unavailable when the processor used an explicit
    /// staging readback fallback.
    pub output_export_fallback_reason: Option<String>,
    /// Why packed CPU/mapped input could not use the Ash host-upload path and
    /// the processor used the WGPU upload/readback implementation instead.
    pub input_processing_fallback_reason: Option<String>,
    pub compute_dispatches: u64,
}

pub struct LinuxVulkanVideoProcessSubmission {
    pub frame: VideoFrame,
    pub metrics: LinuxVulkanVideoProcessorMetrics,
}

pub struct LinuxVulkanVideoProcessor {
    _instance: wgpu::Instance,
    _adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::ComputePipeline,
    bgra_pipeline: wgpu::ComputePipeline,
    p010_hdr_pipeline: wgpu::ComputePipeline,
    composition_pipeline: wgpu::ComputePipeline,
    dma_buf_processor: LinuxVulkanDmaBufImporter,
    adapter_name: String,
    adapter_driver: String,
    adapter_backend: String,
}

impl LinuxVulkanVideoProcessor {
    pub fn new() -> Result<Self, String> {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = wgpu::Backends::VULKAN;
        let instance = wgpu::Instance::new(descriptor);
        let mut adapters = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN));
        adapters.sort_by_key(|adapter| match adapter.get_info().device_type {
            wgpu::DeviceType::DiscreteGpu => 0,
            wgpu::DeviceType::IntegratedGpu => 1,
            wgpu::DeviceType::VirtualGpu => 2,
            wgpu::DeviceType::Other => 3,
            wgpu::DeviceType::Cpu => 4,
        });
        let adapter = adapters
            .into_iter()
            .find(|adapter| adapter.get_info().device_type != wgpu::DeviceType::Cpu)
            .ok_or_else(|| {
                "no hardware Vulkan adapter is available for video processing".to_owned()
            })?;
        let info = adapter.get_info();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("SuperiorTeams Linux Vulkan video processor"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            default_queue: wgpu::QueueDescriptor {
                label: Some("SuperiorTeams Linux Vulkan video queue"),
            },
            experimental_features: Default::default(),
            memory_hints: wgpu::MemoryHints::Performance,
            trace: wgpu::Trace::Off,
        }))
        .map_err(|error| format!("could not open Vulkan video device: {error}"))?;

        let validation_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("YUYV to NV12 compute shader"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(YUYV_TO_NV12_SHADER)),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("YUYV to NV12 conversion pipeline"),
            layout: None,
            module: &shader,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let bgra_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("BGRA to BT.709 limited NV12 compute shader"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(BGRA_TO_NV12_SHADER)),
        });
        let bgra_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("BGRA to BT.709 limited NV12 conversion pipeline"),
            layout: None,
            module: &bgra_shader,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let composition_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("NV12 Vulkan composition shader"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(NV12_COMPOSITION_SHADER)),
        });
        let composition_pipeline =
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("NV12 Vulkan composition pipeline"),
                layout: None,
                module: &composition_shader,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                cache: None,
            });
        let p010_hdr_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("P010 PQ/HLG to SDR BGRA tone-map shader"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(P010_HDR_TO_BGRA_SDR_SHADER)),
        });
        let p010_hdr_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("P010 PQ/HLG to SDR BGRA tone-map pipeline"),
            layout: None,
            module: &p010_hdr_shader,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        if let Some(error) = pollster::block_on(validation_scope.pop()) {
            return Err(format!(
                "Vulkan compute pipeline validation failed: {error}"
            ));
        }

        Ok(Self {
            _instance: instance,
            _adapter: adapter,
            device,
            queue,
            pipeline,
            bgra_pipeline,
            p010_hdr_pipeline,
            composition_pipeline,
            dma_buf_processor: LinuxVulkanDmaBufImporter::default(),
            adapter_name: info.name,
            adapter_driver: info.driver_info,
            adapter_backend: format!("{:?}", info.backend),
        })
    }

    pub fn adapter_name(&self) -> &str {
        &self.adapter_name
    }

    pub fn adapter_driver(&self) -> &str {
        &self.adapter_driver
    }

    pub fn adapter_backend(&self) -> &str {
        &self.adapter_backend
    }

    fn process_yuyv_to_nv12(
        &self,
        frame: &VideoFrame,
    ) -> Result<LinuxVulkanVideoProcessSubmission, String> {
        let metadata = frame.metadata();
        let source_format = &metadata.format;
        if source_format.pixel_format != PixelFormat::Yuyv {
            return Err(format!(
                "Vulkan YUYV-to-NV12 processor received {:?}",
                source_format.pixel_format
            ));
        }
        if source_format.width == 0
            || source_format.height == 0
            || !source_format.width.is_multiple_of(4)
            || !source_format.height.is_multiple_of(2)
        {
            return Err(format!(
                "Vulkan YUYV-to-NV12 requires width divisible by 4 and even height, got {}x{}",
                source_format.width, source_format.height
            ));
        }

        let (packed_source, source_bytes_read) = pack_yuyv_rows(frame)?;
        let width = source_format.width;
        let height = source_format.height;
        let luma_bytes = width
            .checked_mul(height)
            .ok_or_else(|| "NV12 dimensions overflow addressable storage".to_owned())?;
        let output_bytes = luma_bytes
            .checked_add(luma_bytes / 2)
            .ok_or_else(|| "NV12 output size overflow".to_owned())?;
        if output_bytes % 4 != 0 {
            return Err("NV12 output size is not aligned to a 32-bit storage word".into());
        }

        let input_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("YUYV Vulkan upload buffer"),
            size: packed_source.len() as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&input_buffer, 0, &packed_source);
        let output_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("NV12 Vulkan compute output"),
            size: output_bytes as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let parameters = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("YUYV Vulkan conversion parameters"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut parameter_bytes = [0_u8; 16];
        parameter_bytes[0..4].copy_from_slice(&width.to_ne_bytes());
        parameter_bytes[4..8].copy_from_slice(&height.to_ne_bytes());
        parameter_bytes[8..12].copy_from_slice(&(width / 2).to_ne_bytes());
        self.queue.write_buffer(&parameters, 0, &parameter_bytes);

        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("YUYV to NV12 bind group"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: input_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: output_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: parameters.as_entire_binding(),
                },
            ],
        });
        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("NV12 Vulkan readback buffer"),
            size: output_bytes as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("YUYV to NV12 Vulkan command encoder"),
            });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("YUYV to NV12 compute pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.dispatch_workgroups((width / 4).div_ceil(16), height.div_ceil(8), 1);
        }
        encoder.copy_buffer_to_buffer(&output_buffer, 0, &readback, 0, output_bytes as u64);
        self.queue.submit([encoder.finish()]);

        let slice = readback.slice(..);
        let (sender, receiver) = mpsc::sync_channel(1);
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|error| format!("Vulkan readback wait failed: {error}"))?;
        receiver
            .recv_timeout(Duration::from_secs(5))
            .map_err(|error| format!("Vulkan readback callback timed out: {error}"))?
            .map_err(|error| format!("Vulkan readback mapping failed: {error}"))?;
        let mapped = slice
            .get_mapped_range()
            .map_err(|error| format!("Vulkan readback buffer could not be mapped: {error}"))?;
        let output = Arc::<[u8]>::from(mapped.to_vec());
        drop(mapped);
        readback.unmap();

        let format = VideoFormat {
            pixel_format: PixelFormat::Nv12,
            width,
            height,
            planes: vec![
                VideoPlaneLayout {
                    offset: Some(0),
                    row_stride: width as usize,
                    rows: height as usize,
                },
                VideoPlaneLayout {
                    offset: Some(luma_bytes as usize),
                    row_stride: width as usize,
                    rows: (height / 2) as usize,
                },
            ],
            colorimetry: source_format.colorimetry,
            bit_depth: 8,
        };
        let output_frame = VideoFrame::from_cpu(
            VideoFrameMetadata {
                sequence: metadata.sequence,
                timestamp_ns: metadata.timestamp_ns,
                clock_domain: metadata.clock_domain,
                format,
            },
            output,
        )
        .map_err(|error| format!("Vulkan produced an invalid NV12 frame: {error}"))?;

        Ok(LinuxVulkanVideoProcessSubmission {
            frame: output_frame,
            metrics: LinuxVulkanVideoProcessorMetrics {
                adapter_name: self.adapter_name.clone(),
                adapter_driver: self.adapter_driver.clone(),
                adapter_backend: self.adapter_backend.clone(),
                frames_processed: 1,
                source_bytes_read: source_bytes_read as u64,
                dma_buf_source_bytes_read: 0,
                host_pointer_source_bytes_read: 0,
                row_pack_bytes_copied: packed_source.len() as u64,
                upload_bytes: packed_source.len() as u64,
                host_pointer_import_fallback_reason: None,
                host_pointer_import_cache_hit: false,
                readback_bytes: output_bytes as u64,
                native_output: false,
                output_export_fallback_reason: None,
                input_processing_fallback_reason: None,
                compute_dispatches: 1,
            },
        })
    }

    fn process_bgra_to_nv12(
        &self,
        frame: &VideoFrame,
    ) -> Result<LinuxVulkanVideoProcessSubmission, String> {
        let metadata = frame.metadata();
        let source_format = &metadata.format;
        if source_format.pixel_format != PixelFormat::Bgra8 {
            return Err(format!(
                "Vulkan BGRA-to-NV12 processor received {:?}",
                source_format.pixel_format
            ));
        }
        let width = source_format.width;
        let height = source_format.height;
        if width == 0 || height == 0 || !width.is_multiple_of(4) || !height.is_multiple_of(2) {
            return Err(format!(
                "Vulkan BGRA-to-NV12 requires width divisible by 4 and even height, got {width}x{height}"
            ));
        }

        let visible_row_bytes = (width as usize)
            .checked_mul(4)
            .ok_or_else(|| "BGRA row size overflow".to_owned())?;
        let layout = source_format
            .planes
            .first()
            .ok_or_else(|| "BGRA frame has no plane layout".to_owned())?;
        let row_stride = layout.row_stride;
        if row_stride < visible_row_bytes || !row_stride.is_multiple_of(4) {
            return Err(format!(
                "BGRA stride {row_stride} must be four-byte aligned and at least {visible_row_bytes}"
            ));
        }
        let (plane, plane_offset) = source_plane(frame, 0, layout.offset.unwrap_or(0))?;
        let visible_source_len = row_stride
            .checked_mul(height as usize - 1)
            .and_then(|prefix| prefix.checked_add(visible_row_bytes))
            .ok_or_else(|| "BGRA plane range overflow".to_owned())?;
        let source_end = plane_offset
            .checked_add(visible_source_len)
            .ok_or_else(|| "BGRA plane range overflow".to_owned())?;
        let visible_source = plane
            .get(plane_offset..source_end)
            .ok_or_else(|| "BGRA plane does not contain all visible rows".to_owned())?;
        let upload_len = row_stride
            .checked_mul(height as usize)
            .ok_or_else(|| "BGRA upload size overflow".to_owned())?;
        let upload_end = plane_offset
            .checked_add(upload_len)
            .ok_or_else(|| "BGRA upload range overflow".to_owned())?;
        let (upload_source, row_pack_bytes_copied) = if let Some(source) =
            plane.get(plane_offset..upload_end)
        {
            (Cow::Borrowed(source), 0_usize)
        } else {
            let mut packed = vec![0_u8; upload_len];
            for row in 0..height as usize {
                let source_start = row * row_stride;
                let destination_start = source_start;
                packed[destination_start..destination_start + visible_row_bytes].copy_from_slice(
                    &visible_source[source_start..source_start + visible_row_bytes],
                );
            }
            let copied = visible_row_bytes
                .checked_mul(height as usize)
                .ok_or_else(|| "BGRA row-pack byte count overflow".to_owned())?;
            (Cow::Owned(packed), copied)
        };

        self.process_bgra_upload(
            frame,
            upload_source.as_ref(),
            visible_row_bytes * height as usize,
            row_pack_bytes_copied,
            row_stride,
        )
    }

    fn process_bgra_upload(
        &self,
        frame: &VideoFrame,
        upload_source: &[u8],
        source_bytes_read: usize,
        row_pack_bytes_copied: usize,
        row_stride: usize,
    ) -> Result<LinuxVulkanVideoProcessSubmission, String> {
        let metadata = frame.metadata();
        let source_format = &metadata.format;
        let width = source_format.width;
        let height = source_format.height;
        let luma_bytes = (width as usize)
            .checked_mul(height as usize)
            .ok_or_else(|| "NV12 dimensions overflow addressable storage".to_owned())?;
        let output_bytes = luma_bytes
            .checked_add(luma_bytes / 2)
            .ok_or_else(|| "NV12 output size overflow".to_owned())?;
        if !output_bytes.is_multiple_of(4) {
            return Err("NV12 output size is not aligned to a 32-bit storage word".into());
        }

        let input_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("BGRA Vulkan upload buffer"),
            size: upload_source.len() as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&input_buffer, 0, upload_source);
        let output_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("NV12 Vulkan compute output"),
            size: output_bytes as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let parameters = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("BGRA Vulkan conversion parameters"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut parameter_bytes = [0_u8; 16];
        parameter_bytes[0..4].copy_from_slice(&width.to_ne_bytes());
        parameter_bytes[4..8].copy_from_slice(&height.to_ne_bytes());
        parameter_bytes[8..12].copy_from_slice(
            &u32::try_from(row_stride / 4)
                .map_err(|_| "BGRA row stride exceeds Vulkan shader limits".to_owned())?
                .to_ne_bytes(),
        );
        self.queue.write_buffer(&parameters, 0, &parameter_bytes);

        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("BGRA to NV12 bind group"),
            layout: &self.bgra_pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: input_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: output_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: parameters.as_entire_binding(),
                },
            ],
        });
        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("NV12 Vulkan readback buffer"),
            size: output_bytes as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("BGRA to NV12 Vulkan command encoder"),
            });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("BGRA to NV12 compute pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.bgra_pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.dispatch_workgroups((width / 4).div_ceil(16), height.div_ceil(8), 1);
        }
        encoder.copy_buffer_to_buffer(&output_buffer, 0, &readback, 0, output_bytes as u64);
        self.queue.submit([encoder.finish()]);

        let slice = readback.slice(..);
        let (sender, receiver) = mpsc::sync_channel(1);
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|error| format!("Vulkan readback wait failed: {error}"))?;
        receiver
            .recv_timeout(Duration::from_secs(5))
            .map_err(|error| format!("Vulkan readback callback timed out: {error}"))?
            .map_err(|error| format!("Vulkan readback mapping failed: {error}"))?;
        let mapped = slice
            .get_mapped_range()
            .map_err(|error| format!("Vulkan readback buffer could not be mapped: {error}"))?;
        let output = Arc::<[u8]>::from(mapped.to_vec());
        drop(mapped);
        readback.unmap();

        let output_format = VideoFormat {
            pixel_format: PixelFormat::Nv12,
            width,
            height,
            planes: vec![
                VideoPlaneLayout {
                    offset: Some(0),
                    row_stride: width as usize,
                    rows: height as usize,
                },
                VideoPlaneLayout {
                    offset: Some(luma_bytes),
                    row_stride: width as usize,
                    rows: (height / 2) as usize,
                },
            ],
            colorimetry: Colorimetry {
                primaries: ColorPrimaries::Bt709,
                transfer: TransferFunction::Srgb,
                matrix: MatrixCoefficients::Bt709,
                range: ColorRange::Limited,
            },
            bit_depth: 8,
        };
        let output_frame = VideoFrame::from_cpu(
            VideoFrameMetadata {
                sequence: metadata.sequence,
                timestamp_ns: metadata.timestamp_ns,
                clock_domain: metadata.clock_domain,
                format: output_format,
            },
            output,
        )
        .map_err(|error| format!("Vulkan produced an invalid NV12 frame: {error}"))?;

        Ok(LinuxVulkanVideoProcessSubmission {
            frame: output_frame,
            metrics: LinuxVulkanVideoProcessorMetrics {
                adapter_name: self.adapter_name.clone(),
                adapter_driver: self.adapter_driver.clone(),
                adapter_backend: self.adapter_backend.clone(),
                frames_processed: 1,
                source_bytes_read: source_bytes_read as u64,
                dma_buf_source_bytes_read: 0,
                host_pointer_source_bytes_read: 0,
                row_pack_bytes_copied: row_pack_bytes_copied as u64,
                upload_bytes: upload_source.len() as u64,
                host_pointer_import_fallback_reason: None,
                host_pointer_import_cache_hit: false,
                readback_bytes: output_bytes as u64,
                native_output: false,
                output_export_fallback_reason: None,
                input_processing_fallback_reason: None,
                compute_dispatches: 1,
            },
        })
    }

    fn process_p010_to_sdr_bgra(
        &self,
        frame: &VideoFrame,
    ) -> Result<LinuxVulkanVideoProcessSubmission, String> {
        let metadata = frame.metadata();
        let format = &metadata.format;
        if format.pixel_format != PixelFormat::P010 {
            return Err(format!(
                "Vulkan P010 HDR processor received {:?}",
                format.pixel_format
            ));
        }
        if format.bit_depth != 10
            || format.width == 0
            || format.height == 0
            || !format.width.is_multiple_of(2)
            || !format.height.is_multiple_of(2)
        {
            return Err(format!(
                "Vulkan P010 HDR processing requires non-zero even dimensions and 10-bit input, got {}x{} at {} bits",
                format.width, format.height, format.bit_depth
            ));
        }
        let (matrix, full_range, transfer, primaries) =
            p010_hdr_parameter_codes(format.colorimetry)?;
        let (packed_source, source_bytes_read) = pack_p010_hdr_rows(frame)?;
        let mut packed_source = packed_source;
        while !packed_source.len().is_multiple_of(4) {
            packed_source.push(0);
        }

        let pixel_count = format
            .width
            .checked_mul(format.height)
            .ok_or_else(|| "P010 HDR output dimensions overflow".to_owned())?;
        let output_bytes = pixel_count
            .checked_mul(4)
            .ok_or_else(|| "P010 HDR BGRA output size overflow".to_owned())?;
        let storage_limit = self.device.limits().max_storage_buffer_binding_size;
        if packed_source.len() as u64 > storage_limit || output_bytes as u64 > storage_limit {
            return Err(format!(
                "P010 HDR processing buffers exceed the {storage_limit}-byte storage binding limit"
            ));
        }

        let input_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("P010 HDR Vulkan input buffer"),
            size: packed_source.len() as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&input_buffer, 0, &packed_source);
        let output_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("SDR BGRA Vulkan output buffer"),
            size: output_bytes as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let parameters = [
            format.width,
            format.height,
            matrix,
            full_range,
            transfer,
            primaries,
            0,
            0,
        ];
        let parameter_bytes = parameters
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>();
        let parameters_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("P010 HDR Vulkan parameters"),
            size: parameter_bytes.len() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue
            .write_buffer(&parameters_buffer, 0, &parameter_bytes);
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("P010 HDR tone-map bind group"),
            layout: &self.p010_hdr_pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: input_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: output_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: parameters_buffer.as_entire_binding(),
                },
            ],
        });
        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("SDR BGRA Vulkan readback buffer"),
            size: output_bytes as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("P010 HDR tone-map command encoder"),
            });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("P010 HDR tone-map compute pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.p010_hdr_pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.dispatch_workgroups(format.width.div_ceil(8), format.height.div_ceil(8), 1);
        }
        encoder.copy_buffer_to_buffer(&output_buffer, 0, &readback, 0, output_bytes as u64);
        self.queue.submit([encoder.finish()]);

        let slice = readback.slice(..);
        let (sender, receiver) = mpsc::sync_channel(1);
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|error| format!("P010 HDR Vulkan readback wait failed: {error}"))?;
        receiver
            .recv_timeout(Duration::from_secs(5))
            .map_err(|error| format!("P010 HDR Vulkan readback callback timed out: {error}"))?
            .map_err(|error| format!("P010 HDR Vulkan readback mapping failed: {error}"))?;
        let mapped = slice
            .get_mapped_range()
            .map_err(|error| format!("P010 HDR Vulkan readback could not be mapped: {error}"))?;
        let output = Arc::<[u8]>::from(mapped.to_vec());
        drop(mapped);
        readback.unmap();

        let output_format = VideoFormat {
            pixel_format: PixelFormat::Bgra8,
            width: format.width,
            height: format.height,
            planes: vec![VideoPlaneLayout {
                offset: Some(0),
                row_stride: format.width as usize * 4,
                rows: format.height as usize,
            }],
            colorimetry: Colorimetry {
                primaries: ColorPrimaries::Bt709,
                transfer: TransferFunction::Srgb,
                matrix: MatrixCoefficients::Identity,
                range: ColorRange::Full,
            },
            bit_depth: 8,
        };
        let output_frame = VideoFrame::from_cpu(
            VideoFrameMetadata {
                sequence: metadata.sequence,
                timestamp_ns: metadata.timestamp_ns,
                clock_domain: metadata.clock_domain,
                format: output_format,
            },
            output,
        )
        .map_err(|error| format!("Vulkan produced an invalid SDR BGRA frame: {error}"))?;

        Ok(LinuxVulkanVideoProcessSubmission {
            frame: output_frame,
            metrics: LinuxVulkanVideoProcessorMetrics {
                adapter_name: self.adapter_name.clone(),
                adapter_driver: self.adapter_driver.clone(),
                adapter_backend: self.adapter_backend.clone(),
                frames_processed: 1,
                source_bytes_read: source_bytes_read as u64,
                dma_buf_source_bytes_read: 0,
                host_pointer_source_bytes_read: 0,
                row_pack_bytes_copied: packed_source.len() as u64,
                upload_bytes: packed_source.len() as u64,
                host_pointer_import_fallback_reason: None,
                host_pointer_import_cache_hit: false,
                readback_bytes: output_bytes as u64,
                native_output: false,
                output_export_fallback_reason: None,
                input_processing_fallback_reason: None,
                compute_dispatches: 1,
            },
        })
    }

    /// Compose up to nine timestamp-aligned NV12 frames through Vulkan into a
    /// BGRA8 frame. Source frames are retained until the GPU readback completes.
    pub fn compose_video_with_max_timestamp_skew(
        &self,
        width: u32,
        height: u32,
        tiles: Vec<LinuxVulkanCompositionTile>,
        max_timestamp_skew_ns: u64,
    ) -> Result<LinuxVulkanCompositionSubmission, String> {
        validate_composition_rectangles(width, height, &tiles)?;
        let clock_domain = validate_composition_clock_domains(&tiles)?;
        let timestamp_min = tiles
            .iter()
            .map(|tile| tile.frame.metadata().timestamp_ns)
            .min()
            .ok_or_else(|| "video composition requires at least one source tile".to_owned())?;
        let timestamp_max = tiles
            .iter()
            .map(|tile| tile.frame.metadata().timestamp_ns)
            .max()
            .unwrap_or(timestamp_min);
        let timestamp_skew_ns = timestamp_max.saturating_sub(timestamp_min);
        if timestamp_skew_ns > max_timestamp_skew_ns {
            return Err(format!(
                "video source timestamps differ by {timestamp_skew_ns} ns, above the {max_timestamp_skew_ns} ns composition limit"
            ));
        }

        let all_native_nv12 = tiles.iter().all(|tile| {
            tile.frame
                .native_resource()
                .is_some_and(|resource| resource.as_any().is::<LinuxVulkanDmaBufVideoFrame>())
        });
        let native_composition_fallback_reason = if all_native_nv12 {
            match self.dma_buf_processor.compose_native_nv12(
                width,
                height,
                &tiles,
                timestamp_skew_ns,
            ) {
                Ok(submission) => return Ok(submission),
                Err(error) => Some(error),
            }
        } else {
            None
        };

        let PackedNv12CompositionSources {
            bytes: mut packed_source,
            tiles: packed_tiles,
            source_bytes_read,
            colorimetry: output_colorimetry,
        } = pack_nv12_composition_sources(&tiles)?;
        while !packed_source.len().is_multiple_of(4) {
            packed_source.push(0);
        }
        let pixel_count = width
            .checked_mul(height)
            .ok_or_else(|| "composition output dimensions overflow".to_owned())?;
        let output_bytes = pixel_count
            .checked_mul(4)
            .ok_or_else(|| "composition output size overflow".to_owned())?;
        let storage_limit = self.device.limits().max_storage_buffer_binding_size;
        if packed_source.len() as u64 > storage_limit || output_bytes as u64 > storage_limit {
            return Err(format!(
                "Vulkan composition buffers exceed the {storage_limit}-byte storage binding limit"
            ));
        }

        let input_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("NV12 Vulkan composition source buffer"),
            size: packed_source.len() as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&input_buffer, 0, &packed_source);
        let output_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("BGRA Vulkan composition output buffer"),
            size: output_bytes as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let mut parameters = Vec::with_capacity(16 + MAX_COMPOSITION_TILES * 64);
        for value in [width, height, tiles.len() as u32, 0] {
            parameters.extend_from_slice(&value.to_le_bytes());
        }
        for index in 0..MAX_COMPOSITION_TILES {
            if let Some(tile) = packed_tiles.get(index) {
                for value in tile {
                    parameters.extend_from_slice(&value.to_le_bytes());
                }
            } else {
                parameters.extend_from_slice(&[0; 64]);
            }
        }
        let parameters_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("NV12 Vulkan composition parameters"),
            size: parameters.len() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&parameters_buffer, 0, &parameters);
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("NV12 Vulkan composition bind group"),
            layout: &self.composition_pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: input_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: output_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: parameters_buffer.as_entire_binding(),
                },
            ],
        });
        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("BGRA Vulkan composition readback buffer"),
            size: output_bytes as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("NV12 composition Vulkan command encoder"),
            });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("NV12 composition Vulkan compute pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.composition_pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.dispatch_workgroups(width.div_ceil(16), height.div_ceil(8), 1);
        }
        encoder.copy_buffer_to_buffer(&output_buffer, 0, &readback, 0, output_bytes as u64);
        self.queue.submit([encoder.finish()]);

        let slice = readback.slice(..);
        let (sender, receiver) = mpsc::sync_channel(1);
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|error| format!("Vulkan composition wait failed: {error}"))?;
        receiver
            .recv_timeout(Duration::from_secs(5))
            .map_err(|error| format!("Vulkan composition readback timed out: {error}"))?
            .map_err(|error| format!("Vulkan composition readback mapping failed: {error}"))?;
        let mapped = slice
            .get_mapped_range()
            .map_err(|error| format!("Vulkan composition readback could not be mapped: {error}"))?;
        let output = Arc::<[u8]>::from(mapped.to_vec());
        drop(mapped);
        readback.unmap();

        let sequence = tiles
            .iter()
            .map(|tile| tile.frame.metadata().sequence)
            .max()
            .unwrap_or_default();
        let format = VideoFormat {
            pixel_format: PixelFormat::Bgra8,
            width,
            height,
            planes: vec![VideoPlaneLayout {
                offset: Some(0),
                row_stride: width as usize * 4,
                rows: height as usize,
            }],
            colorimetry: output_colorimetry,
            bit_depth: 8,
        };
        let frame = VideoFrame::from_cpu(
            VideoFrameMetadata {
                sequence,
                timestamp_ns: timestamp_max,
                clock_domain,
                format,
            },
            output,
        )
        .map_err(|error| format!("Vulkan produced an invalid BGRA composition: {error}"))?;

        Ok(LinuxVulkanCompositionSubmission {
            frame,
            metrics: LinuxVulkanCompositionMetrics {
                adapter_name: self.adapter_name.clone(),
                adapter_driver: self.adapter_driver.clone(),
                tiles_composed: tiles.len(),
                timestamp_skew_ns,
                source_bytes_read: source_bytes_read as u64,
                native_source_bytes_read: 0,
                native_source_imports: 0,
                row_pack_bytes_copied: source_bytes_read as u64,
                upload_bytes: packed_source.len() as u64,
                readback_bytes: output_bytes as u64,
                native_output: false,
                native_composition_fallback_reason,
                compute_dispatches: 1,
                source_tiles_retained_through_completion: tiles.len(),
            },
        })
    }
}

fn validate_composition_clock_domains(
    tiles: &[LinuxVulkanCompositionTile],
) -> Result<superiorteams_media_core::clock::TimestampClockDomain, String> {
    let clock_domain = tiles
        .first()
        .map(|tile| tile.frame.metadata().clock_domain)
        .ok_or_else(|| "video composition requires at least one source tile".to_owned())?;
    if clock_domain == superiorteams_media_core::clock::TimestampClockDomain::Unknown {
        return Err(
            "video composition requires source timestamps with a known common clock domain".into(),
        );
    }
    if tiles
        .iter()
        .any(|tile| tile.frame.metadata().clock_domain != clock_domain)
    {
        return Err("video composition source timestamps use incompatible clock domains".into());
    }
    Ok(clock_domain)
}

impl VideoCompositorPort for LinuxVulkanVideoProcessor {
    type Tile = LinuxVulkanCompositionTile;
    type Submission = LinuxVulkanCompositionSubmission;
    type Error = String;

    fn compose_video(
        &self,
        width: u32,
        height: u32,
        tiles: Vec<Self::Tile>,
    ) -> Result<Self::Submission, Self::Error> {
        self.compose_video_with_max_timestamp_skew(
            width,
            height,
            tiles,
            DEFAULT_MAX_COMPOSITION_SKEW_NS,
        )
    }
}

fn validate_composition_rectangles(
    output_width: u32,
    output_height: u32,
    tiles: &[LinuxVulkanCompositionTile],
) -> Result<(), String> {
    if output_width == 0 || output_height == 0 {
        return Err("video composition output dimensions must be non-zero".into());
    }
    if tiles.is_empty() {
        return Err("video composition requires at least one source tile".into());
    }
    if tiles.len() > MAX_COMPOSITION_TILES {
        return Err(format!(
            "video composition has {} tiles; the maximum is {MAX_COMPOSITION_TILES}",
            tiles.len()
        ));
    }
    for (index, tile) in tiles.iter().enumerate() {
        let rectangle = tile.destination;
        let right = rectangle
            .x
            .checked_add(rectangle.width)
            .ok_or_else(|| format!("composition tile {index} rectangle overflows"))?;
        let bottom = rectangle
            .y
            .checked_add(rectangle.height)
            .ok_or_else(|| format!("composition tile {index} rectangle overflows"))?;
        if rectangle.width == 0
            || rectangle.height == 0
            || right > output_width
            || bottom > output_height
        {
            return Err(format!(
                "composition tile {index} rectangle is empty or outside the output bounds"
            ));
        }
        let format = &tile.frame.metadata().format;
        if format.pixel_format != PixelFormat::Nv12 {
            return Err(format!(
                "composition tile {index} uses {:?}; Linux Vulkan composition currently accepts NV12",
                format.pixel_format
            ));
        }
    }
    Ok(())
}

fn pack_nv12_composition_sources(
    tiles: &[LinuxVulkanCompositionTile],
) -> Result<PackedNv12CompositionSources, String> {
    let mut output = Vec::new();
    let mut parameters = Vec::with_capacity(tiles.len());
    let mut source_bytes_read = 0_usize;
    for (index, tile) in tiles.iter().enumerate() {
        let format = &tile.frame.metadata().format;
        let (matrix, primaries, transfer) = effective_nv12_colorimetry(format.colorimetry)?;
        let primaries = composition_primaries_code(primaries).map_err(|error| {
            format!("composition tile {index} color primaries are unsupported: {error}")
        })?;

        let width = usize::try_from(format.width)
            .map_err(|_| format!("composition tile {index} width is not addressable"))?;
        let height = usize::try_from(format.height)
            .map_err(|_| format!("composition tile {index} height is not addressable"))?;
        if width % 2 != 0 {
            return Err(format!(
                "composition tile {index} has odd NV12 width {width}"
            ));
        }
        let chroma_rows = height.div_ceil(2);
        align_bytes_to_word(&mut output);
        let y_offset = u32::try_from(output.len())
            .map_err(|_| "composition source buffer exceeds shader address space".to_owned())?;
        source_bytes_read = source_bytes_read
            .checked_add(copy_nv12_plane_rows(
                &mut output,
                &tile.frame,
                0,
                width,
                height,
            )?)
            .ok_or_else(|| "composition source byte count overflow".to_owned())?;
        align_bytes_to_word(&mut output);
        let uv_offset = u32::try_from(output.len())
            .map_err(|_| "composition source buffer exceeds shader address space".to_owned())?;
        source_bytes_read = source_bytes_read
            .checked_add(copy_nv12_plane_rows(
                &mut output,
                &tile.frame,
                1,
                width,
                chroma_rows,
            )?)
            .ok_or_else(|| "composition source byte count overflow".to_owned())?;

        let destination = tile.destination;
        parameters.push([
            format.width,
            format.height,
            destination.x,
            destination.y,
            destination.width,
            destination.height,
            y_offset,
            uv_offset,
            format.width,
            format.width,
            matrix,
            u32::from(format.colorimetry.range == ColorRange::Full),
            transfer,
            primaries,
            0,
            0,
        ]);
    }
    align_bytes_to_word(&mut output);
    if tiles.is_empty() {
        return Err("video composition requires at least one source tile".into());
    }
    Ok(PackedNv12CompositionSources {
        bytes: output,
        tiles: parameters,
        source_bytes_read,
        colorimetry: Colorimetry {
            primaries: ColorPrimaries::Bt709,
            transfer: TransferFunction::Srgb,
            matrix: MatrixCoefficients::Identity,
            range: ColorRange::Full,
        },
    })
}

fn copy_nv12_plane_rows(
    destination: &mut Vec<u8>,
    frame: &VideoFrame,
    plane_index: usize,
    visible_row_bytes: usize,
    rows: usize,
) -> Result<usize, String> {
    let layout = frame
        .metadata()
        .format
        .planes
        .get(plane_index)
        .ok_or_else(|| format!("NV12 source has no plane {plane_index}"))?;
    if layout.row_stride < visible_row_bytes || layout.rows < rows {
        return Err(format!(
            "NV12 plane {plane_index} layout is smaller than the visible image"
        ));
    }
    let (source, offset) = source_plane(frame, plane_index, layout.offset.unwrap_or(0))?;
    let required = layout
        .row_stride
        .checked_mul(rows.saturating_sub(1))
        .and_then(|prefix| prefix.checked_add(visible_row_bytes))
        .ok_or_else(|| format!("NV12 plane {plane_index} range overflow"))?;
    let end = offset
        .checked_add(required)
        .ok_or_else(|| format!("NV12 plane {plane_index} range overflow"))?;
    let source = source
        .get(offset..end)
        .ok_or_else(|| format!("NV12 source plane {plane_index} is truncated"))?;
    for row in 0..rows {
        let start = row * layout.row_stride;
        destination.extend_from_slice(&source[start..start + visible_row_bytes]);
    }
    visible_row_bytes
        .checked_mul(rows)
        .ok_or_else(|| format!("NV12 plane {plane_index} byte count overflow"))
}

fn pack_p010_hdr_rows(frame: &VideoFrame) -> Result<(Vec<u8>, usize), String> {
    let format = &frame.metadata().format;
    let width = usize::try_from(format.width)
        .map_err(|_| "P010 HDR width is not addressable".to_owned())?;
    let height = usize::try_from(format.height)
        .map_err(|_| "P010 HDR height is not addressable".to_owned())?;
    let visible_row_bytes = width
        .checked_mul(2)
        .ok_or_else(|| "P010 HDR row byte count overflow".to_owned())?;
    let mut output = Vec::new();
    let mut source_bytes_read = 0_usize;
    for (plane_index, rows) in [height, height / 2].into_iter().enumerate() {
        let layout = format
            .planes
            .get(plane_index)
            .ok_or_else(|| format!("P010 HDR source has no plane {plane_index}"))?;
        if layout.row_stride < visible_row_bytes || layout.rows < rows {
            return Err(format!(
                "P010 HDR plane {plane_index} layout is smaller than the visible image"
            ));
        }
        let (source, offset) = source_plane(frame, plane_index, layout.offset.unwrap_or(0))?;
        let required = layout
            .row_stride
            .checked_mul(rows.saturating_sub(1))
            .and_then(|prefix| prefix.checked_add(visible_row_bytes))
            .ok_or_else(|| format!("P010 HDR plane {plane_index} range overflow"))?;
        let end = offset
            .checked_add(required)
            .ok_or_else(|| format!("P010 HDR plane {plane_index} range overflow"))?;
        let source = source
            .get(offset..end)
            .ok_or_else(|| format!("P010 HDR source plane {plane_index} is truncated"))?;
        for row in 0..rows {
            let start = row * layout.row_stride;
            output.extend_from_slice(&source[start..start + visible_row_bytes]);
        }
        source_bytes_read = source_bytes_read
            .checked_add(visible_row_bytes.checked_mul(rows).ok_or_else(|| {
                format!("P010 HDR plane {plane_index} visible byte count overflow")
            })?)
            .ok_or_else(|| "P010 HDR source byte count overflow".to_owned())?;
    }
    Ok((output, source_bytes_read))
}

fn p010_hdr_parameter_codes(colorimetry: Colorimetry) -> Result<(u32, u32, u32, u32), String> {
    let (matrix, primaries) = match (colorimetry.primaries, colorimetry.matrix) {
        (ColorPrimaries::Bt2020, MatrixCoefficients::Bt2020) => (0, 0),
        (ColorPrimaries::DisplayP3, MatrixCoefficients::Bt709) => (1, 1),
        _ => {
            return Err(format!(
                "P010 HDR tone mapping requires explicit BT.2020+BT.2020-matrix or Display P3+BT.709-matrix colorimetry; got {colorimetry:?}"
            ));
        }
    };
    let full_range = match colorimetry.range {
        ColorRange::Full => 1,
        ColorRange::Limited => 0,
        ColorRange::Unknown => {
            return Err(format!(
                "P010 HDR tone mapping requires an explicit full or limited range; got {colorimetry:?}"
            ));
        }
    };
    let transfer = match colorimetry.transfer {
        TransferFunction::Pq => 1,
        TransferFunction::Hlg => 2,
        _ => {
            return Err(format!(
                "P010 HDR tone mapping requires an explicit PQ or HLG transfer; got {colorimetry:?}"
            ));
        }
    };
    Ok((matrix, full_range, transfer, primaries))
}

fn align_bytes_to_word(bytes: &mut Vec<u8>) {
    while !bytes.len().is_multiple_of(4) {
        bytes.push(0);
    }
}

pub(super) fn effective_nv12_colorimetry(
    colorimetry: Colorimetry,
) -> Result<(u32, ColorPrimaries, u32), String> {
    let matrix = match colorimetry.matrix {
        MatrixCoefficients::Bt601 => 0,
        MatrixCoefficients::Bt709 => 1,
        MatrixCoefficients::Bt2020 => 2,
        MatrixCoefficients::Unknown => 1,
        MatrixCoefficients::Identity => {
            return Err("NV12 composition does not accept an identity YUV matrix".into());
        }
    };
    let primaries = match colorimetry.primaries {
        ColorPrimaries::Unknown => match matrix {
            0 => ColorPrimaries::Bt601,
            1 => ColorPrimaries::Bt709,
            _ => ColorPrimaries::Bt2020,
        },
        value => value,
    };
    let transfer = match colorimetry.transfer {
        TransferFunction::Srgb => 0,
        TransferFunction::Bt709 | TransferFunction::Unknown => 1,
        TransferFunction::Pq | TransferFunction::Hlg => {
            return Err(
                "HDR PQ/HLG NV12 composition requires tone mapping and is not supported yet".into(),
            );
        }
        transfer => {
            return Err(format!(
                "NV12 composition does not yet support the {transfer:?} SDR transfer function"
            ));
        }
    };
    Ok((matrix, primaries, transfer))
}

pub(super) fn composition_primaries_code(primaries: ColorPrimaries) -> Result<u32, String> {
    match primaries {
        ColorPrimaries::Bt709 => Ok(0),
        ColorPrimaries::Bt601 | ColorPrimaries::SmpteC => Ok(1),
        ColorPrimaries::Ebu3213 => Ok(2),
        ColorPrimaries::Bt2020 => Ok(3),
        ColorPrimaries::DisplayP3 => Ok(4),
        ColorPrimaries::DciP3 => Ok(5),
        ColorPrimaries::Unknown => Err("source primaries are unknown".into()),
    }
}

impl GpuVideoPort for super::super::NativePlatformAdapters {
    type Importer = LinuxVulkanDmaBufImporter;
    type Processor = LinuxVulkanVideoProcessor;
    type ImportError = String;
    type ProcessorError = String;

    fn open_frame_importer(&self) -> Result<Self::Importer, Self::ImportError> {
        Ok(LinuxVulkanDmaBufImporter::default())
    }

    fn open_video_processor(&self) -> Result<Self::Processor, Self::ProcessorError> {
        LinuxVulkanVideoProcessor::new()
    }
}

impl VideoProcessingPort<LinuxVulkanVideoProcessRequest> for LinuxVulkanVideoProcessor {
    type Submission = LinuxVulkanVideoProcessSubmission;
    type Error = String;

    fn submit_video_processing(
        &self,
        request: LinuxVulkanVideoProcessRequest,
    ) -> Result<Self::Submission, Self::Error> {
        let frame = &request.frame;
        match frame.metadata().format.pixel_format {
            PixelFormat::Yuyv | PixelFormat::Bgra8 => {
                match self
                    .dma_buf_processor
                    .submit_cpu_packed_frame_processing(frame)
                {
                    Ok(submission) => Ok(submission),
                    Err(upload_error) => {
                        let fallback = match frame.metadata().format.pixel_format {
                            PixelFormat::Yuyv => self.process_yuyv_to_nv12(frame),
                            PixelFormat::Bgra8 => self.process_bgra_to_nv12(frame),
                            _ => unreachable!("packed source was checked above"),
                        };
                        fallback
                            .map(|mut submission| {
                                submission.metrics.input_processing_fallback_reason =
                                    Some(upload_error.clone());
                                submission
                            })
                            .map_err(|fallback_error| {
                                format!(
                                    "Vulkan Ash host-upload path failed ({upload_error}); WGPU fallback failed ({fallback_error})"
                                )
                            })
                    }
                }
            }
            PixelFormat::P010 => self.process_p010_to_sdr_bgra(frame),
            pixel_format => Err(format!(
                "Vulkan video processor does not support {pixel_format:?} input"
            )),
        }
    }
}

fn pack_yuyv_rows(frame: &VideoFrame) -> Result<(Vec<u8>, usize), String> {
    let metadata = frame.metadata();
    let format = &metadata.format;
    let width = usize::try_from(format.width).map_err(|_| "frame width overflow".to_owned())?;
    let height = usize::try_from(format.height).map_err(|_| "frame height overflow".to_owned())?;
    let visible_row_bytes = width
        .checked_mul(2)
        .ok_or_else(|| "YUYV row size overflow".to_owned())?;
    let layout = format
        .planes
        .first()
        .ok_or_else(|| "YUYV frame has no plane layout".to_owned())?;
    let row_stride = layout.row_stride;
    if row_stride < visible_row_bytes {
        return Err(format!(
            "YUYV stride {row_stride} is smaller than visible row {visible_row_bytes}"
        ));
    }
    let (plane, plane_offset) = source_plane(frame, 0, layout.offset.unwrap_or(0))?;
    let required = row_stride
        .checked_mul(height.saturating_sub(1))
        .and_then(|prefix| prefix.checked_add(visible_row_bytes))
        .ok_or_else(|| "YUYV plane range overflow".to_owned())?;
    let end = plane_offset
        .checked_add(required)
        .ok_or_else(|| "YUYV plane range overflow".to_owned())?;
    let source = plane
        .get(plane_offset..end)
        .ok_or_else(|| "YUYV plane does not contain all visible rows".to_owned())?;
    let packed_len = visible_row_bytes
        .checked_mul(height)
        .ok_or_else(|| "packed YUYV allocation overflow".to_owned())?;
    let mut packed = Vec::with_capacity(packed_len);
    for row in 0..height {
        let start = row * row_stride;
        packed.extend_from_slice(&source[start..start + visible_row_bytes]);
    }
    Ok((packed, packed_len))
}

pub(super) fn source_plane(
    frame: &VideoFrame,
    plane_index: usize,
    cpu_offset: usize,
) -> Result<(&[u8], usize), String> {
    if let Some(bytes) = frame.cpu_bytes() {
        return Ok((bytes, cpu_offset));
    }
    let resource = frame
        .native_resource()
        .ok_or_else(|| "video frame has no readable storage".to_owned())?;
    let native = resource.as_any();
    let bytes = if let Some(resource) = native.downcast_ref::<LinuxV4l2NativeVideoFrame>() {
        resource.plane_bytes(plane_index)
    } else if let Some(resource) = native.downcast_ref::<LinuxPipeWireNativeVideoFrame>() {
        resource.plane_bytes(plane_index)
    } else if let Some(resource) = native.downcast_ref::<LinuxPortalNativeVideoFrame>() {
        resource.plane_bytes(plane_index)
    } else {
        return Err("Vulkan processor does not support this native Linux frame resource".into());
    };
    bytes
        .map(|bytes| (bytes, 0))
        .ok_or_else(|| "Vulkan YUYV processing requires a CPU-mapped source plane".into())
}

#[cfg(feature = "test-fault-injection")]
pub mod test_support {
    use super::*;
    use superiorteams_media_core::clock::TimestampClockDomain;

    pub fn validate_composition_clock_domains(
        clock_domains: &[TimestampClockDomain],
    ) -> Result<TimestampClockDomain, String> {
        let tiles = clock_domains
            .iter()
            .copied()
            .map(tile_with_clock_domain)
            .collect::<Result<Vec<_>, _>>()?;
        super::validate_composition_clock_domains(&tiles)
    }

    fn tile_with_clock_domain(
        clock_domain: TimestampClockDomain,
    ) -> Result<LinuxVulkanCompositionTile, String> {
        let frame = VideoFrame::from_cpu(
            VideoFrameMetadata {
                sequence: 1,
                timestamp_ns: 1_000,
                clock_domain,
                format: VideoFormat {
                    pixel_format: PixelFormat::Nv12,
                    width: 2,
                    height: 2,
                    planes: vec![
                        VideoPlaneLayout {
                            offset: Some(0),
                            row_stride: 2,
                            rows: 2,
                        },
                        VideoPlaneLayout {
                            offset: Some(4),
                            row_stride: 2,
                            rows: 1,
                        },
                    ],
                    colorimetry: Colorimetry::default(),
                    bit_depth: 8,
                },
            },
            Arc::<[u8]>::from([16, 16, 16, 16, 128, 128]),
        )
        .map_err(|error| error.to_string())?;
        Ok(LinuxVulkanCompositionTile {
            frame,
            destination: LinuxVulkanCompositionRect {
                x: 0,
                y: 0,
                width: 2,
                height: 2,
            },
        })
    }
}
