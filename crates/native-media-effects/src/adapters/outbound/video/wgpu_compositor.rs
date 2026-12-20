//! Studio-grade 3-pass `wgpu` GPU compute-shader video compositor.
//!
//! Pipeline executed directly on Metal (macOS), DirectX 12 (Windows), or
//! Vulkan (Linux):
//! 1. **Pass 1 (`refine_mask`)**: Bilinear upsampling + Joint Bilateral
//!    RGB-guided edge refinement so the person mask snaps crisply to hair
//!    strands, glasses, and clothing contours.
//! 2. **Pass 2A & 2B (`blur_h` + `blur_v`)**: Two-pass separable
//!    Gaussian convolution with foreground exclusion and separate support weights.
//! 3. **Pass 3 (`composite`)**: Studio foreground/background compositing with
//!    edge color-spill decontamination, persistent GPU virtual background image
//!    storage (aspect-fill / cover cropped), soft-focus skin smoothing, color
//!    adjustments (brightness/contrast/saturation/gamma), and horizontal mirror.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use bytemuck::{Pod, Zeroable};
use superiorteams_media_core::frame::{
    PixelFormat, VideoFormat, VideoFrame, VideoFrameMetadata, VideoPlaneLayout,
};

use crate::adapters::outbound::video::cpu_compositor::{
    CpuVideoCompositor, compute_auto_frame_crop, resize_rgba_cover,
};
use crate::application::ports::outbound::{SegmentationMask, VideoCompositorPort};
use crate::domain::compute::HardwareBackend;
use crate::domain::errors::EffectsError;
use crate::domain::video::{BackgroundMode, BlurIntensity, VideoEffectsConfig};

/// Independent diagnostics describing the actual GPU adapter and dispatch count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuExecutionDiagnostics {
    pub adapter_name: String,
    pub backend_api: String,
    pub is_hardware_gpu: bool,
    pub gpu_dispatches: u64,
    pub cpu_fallbacks: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct StudioUniforms {
    width: u32,
    height: u32,
    mask_width: u32,
    mask_height: u32,
    /// 0 = none, 1 = blur, 2 = solid color, 3 = alpha remove, 4 = image bg
    mode: u32,
    blur_radius: u32,
    blur_sigma: f32,
    wide_blur_radius: u32,
    wide_blur_sigma: f32,
    wide_blur_stride: u32,
    has_mask: u32,
    solid_r: f32,
    solid_g: f32,
    solid_b: f32,
    soft_focus: f32,
    brightness: f32,
    contrast: f32,
    saturation: f32,
    gamma: f32,
    mirror: u32,
    is_bgra: u32,
    crop_x0: f32,
    crop_y0: f32,
    crop_scale: f32,
    disable_joint_bilateral: u32,
    _debug_padding: [u32; 3],
}

const STUDIO_WGSL: &str = r#"
struct Uniforms {
    width: u32,
    height: u32,
    mask_width: u32,
    mask_height: u32,
    mode: u32,
    blur_radius: u32,
    blur_sigma: f32,
    wide_blur_radius: u32,
    wide_blur_sigma: f32,
    wide_blur_stride: u32,
    has_mask: u32,
    solid_r: f32,
    solid_g: f32,
    solid_b: f32,
    soft_focus: f32,
    brightness: f32,
    contrast: f32,
    saturation: f32,
    gamma: f32,
    mirror: u32,
    is_bgra: u32,
    crop_x0: f32,
    crop_y0: f32,
    crop_scale: f32,
    disable_joint_bilateral: u32,
    _debug_padding0: u32,
    _debug_padding1: u32,
    _debug_padding2: u32,
};

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var<storage, read> src_pixels: array<u32>;
@group(0) @binding(2) var<storage, read> raw_mask_packed: array<u32>;
@group(0) @binding(3) var<storage, read_write> refined_mask: array<f32>;
@group(0) @binding(4) var<storage, read_write> blur_tmp: array<vec4<f32>>;
@group(0) @binding(5) var<storage, read_write> blur_out: array<vec4<f32>>;
@group(0) @binding(6) var<storage, read> bg_image_pixels: array<u32>;
@group(0) @binding(7) var<storage, read_write> dst_pixels: array<u32>;

fn unpack_src(packed: u32) -> vec4<f32> {
    let c0 = f32(packed & 0xFFu) / 255.0;
    let c1 = f32((packed >> 8u) & 0xFFu) / 255.0;
    let c2 = f32((packed >> 16u) & 0xFFu) / 255.0;
    let c3 = f32((packed >> 24u) & 0xFFu) / 255.0;
    if (u.is_bgra != 0u) {
        return vec4<f32>(c2, c1, c0, c3);
    }
    return vec4<f32>(c0, c1, c2, c3);
}

fn unpack_rgba(packed: u32) -> vec4<f32> {
    let r = f32(packed & 0xFFu) / 255.0;
    let g = f32((packed >> 8u) & 0xFFu) / 255.0;
    let b = f32((packed >> 16u) & 0xFFu) / 255.0;
    let a = f32((packed >> 24u) & 0xFFu) / 255.0;
    return vec4<f32>(r, g, b, a);
}

fn pack_dst(rgba: vec4<f32>) -> u32 {
    let c = clamp(rgba, vec4<f32>(0.0), vec4<f32>(1.0)) * 255.0 + vec4<f32>(0.5);
    let r = u32(c.x) & 0xFFu;
    let g = u32(c.y) & 0xFFu;
    let b = u32(c.z) & 0xFFu;
    let a = u32(c.w) & 0xFFu;
    if (u.is_bgra != 0u) {
        return b | (g << 8u) | (r << 16u) | (a << 24u);
    }
    return r | (g << 8u) | (b << 16u) | (a << 24u);
}

fn load_raw_mask_texel(mx: u32, my: u32) -> f32 {
    let cx = min(mx, u.mask_width - 1u);
    let cy = min(my, u.mask_height - 1u);
    let idx = cy * u.mask_width + cx;
    let word = raw_mask_packed[idx >> 2u];
    let shift = (idx & 3u) * 8u;
    return f32((word >> shift) & 0xFFu) / 255.0;
}

fn sample_mask_bilinear(x: u32, y: u32) -> f32 {
    if (u.has_mask == 0u || u.mask_width == 0u || u.mask_height == 0u) {
        return 1.0;
    }
    if (u.mask_width == u.width && u.mask_height == u.height) {
        return load_raw_mask_texel(x, y);
    }
    let fx = (f32(x) + 0.5) * f32(u.mask_width) / f32(u.width) - 0.5;
    let fy = (f32(y) + 0.5) * f32(u.mask_height) / f32(u.height) - 0.5;
    let x0 = u32(max(floor(fx), 0.0));
    let y0 = u32(max(floor(fy), 0.0));
    let x1 = min(x0 + 1u, u.mask_width - 1u);
    let y1 = min(y0 + 1u, u.mask_height - 1u);
    let tx = clamp(fx - f32(x0), 0.0, 1.0);
    let ty = clamp(fy - f32(y0), 0.0, 1.0);

    let m00 = load_raw_mask_texel(x0, y0);
    let m10 = load_raw_mask_texel(x1, y0);
    let m01 = load_raw_mask_texel(x0, y1);
    let m11 = load_raw_mask_texel(x1, y1);
    return mix(mix(m00, m10, tx), mix(m01, m11, tx), ty);
}

// Pass 1: Joint Bilateral RGB-guided mask refinement.
// Snaps mask transitions tightly to true RGB edges (hair, glasses, clothing)
// while keeping interior foreground/background rock-solid.
@compute @workgroup_size(8, 8, 1)
fn refine_mask(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= u.width || gid.y >= u.height) {
        return;
    }
    let idx = gid.y * u.width + gid.x;
    if (u.has_mask == 0u) {
        refined_mask[idx] = 1.0;
        return;
    }

    let center_m = sample_mask_bilinear(gid.x, gid.y);
    if (u.disable_joint_bilateral != 0u) {
        refined_mask[idx] = center_m;
        return;
    }
    // Fast path for deep interior foreground or deep exterior background.
    if (center_m <= 0.05 || center_m >= 0.95) {
        refined_mask[idx] = select(0.0, 1.0, center_m >= 0.5);
        return;
    }

    let center_rgb = unpack_src(src_pixels[idx]).rgb;
    let step = i32(clamp(u.width / max(u.mask_width, 1u), 1u, 2u));
    let inv_2_sigma_c = 1.0 / (2.0 * 0.085 * 0.085);
    let sigma_s = f32(step) * 2.2;
    let inv_2_sigma_s = 1.0 / (2.0 * sigma_s * sigma_s);

    var acc = 0.0;
    var wsum = 0.0;
    for (var dy = -3; dy <= 3; dy = dy + 1) {
        let ny = u32(clamp(i32(gid.y) + dy * step, 0, i32(u.height) - 1));
        for (var dx = -3; dx <= 3; dx = dx + 1) {
            let nx = u32(clamp(i32(gid.x) + dx * step, 0, i32(u.width) - 1));
            let nrgb = unpack_src(src_pixels[ny * u.width + nx]).rgb;
            let nm = sample_mask_bilinear(nx, ny);
            let diff = nrgb - center_rgb;
            let sdx = f32(dx * step);
            let sdy = f32(dy * step);
            let dist2 = sdx * sdx + sdy * sdy;
            let color2 = dot(diff, diff);
            let w = exp(-dist2 * inv_2_sigma_s - color2 * inv_2_sigma_c);
            acc = acc + nm * w;
            wsum = wsum + w;
        }
    }
    let guided = acc / max(wsum, 1e-5);
    // Match CPU confidence bounds after joint bilateral filtering.
    let foreground = smoothstep(0.85, 0.95, center_m);
    let background_ceiling = smoothstep(0.05, 0.25, center_m);
    refined_mask[idx] = clamp(smoothstep(0.26, 0.74, guided), foreground, background_ceiling);
}

// Pass 2A: Horizontal foreground-aware (halo-free) Gaussian bokeh blur.
@compute @workgroup_size(8, 8, 1)
fn blur_h(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= u.width || gid.y >= u.height) {
        return;
    }
    let idx = gid.y * u.width + gid.x;
    let r = i32(min(u.blur_radius, 32u));
    let inv_2_sigma2 = 1.0 / max(2.0 * u.blur_sigma * u.blur_sigma, 0.5);

    var rgb_acc = vec3<f32>(0.0);
    var w_acc = 0.0;

    for (var dx = -r; dx <= r; dx = dx + 1) {
        let nx = u32(clamp(i32(gid.x) + dx, 0, i32(u.width) - 1));
        let nidx = gid.y * u.width + nx;
        let m = refined_mask[nidx];
        // Strict foreground exclusion: exclude pixels above 25% person coverage
        // so skin, dark hair, glasses, and clothing never tint the background.
        let bg_w = 1.0 - smoothstep(0.02, 0.25, m);
        let g_w = exp(-f32(dx * dx) * inv_2_sigma2);
        let w = g_w * bg_w;
        rgb_acc = rgb_acc + unpack_src(src_pixels[nidx]).rgb * w;
        w_acc = w_acc + w;
    }
    blur_tmp[idx] = vec4<f32>(rgb_acc, w_acc);
}

// Pass 2B: Vertical foreground-aware Gaussian bokeh blur + normalization.
@compute @workgroup_size(8, 8, 1)
fn blur_v(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= u.width || gid.y >= u.height) {
        return;
    }
    let idx = gid.y * u.width + gid.x;
    let r = i32(min(u.blur_radius, 32u));
    let inv_2_sigma2 = 1.0 / max(2.0 * u.blur_sigma * u.blur_sigma, 0.5);

    var rgb_acc = vec3<f32>(0.0);
    var w_acc = 0.0;

    for (var dy = -r; dy <= r; dy = dy + 1) {
        let ny = u32(clamp(i32(gid.y) + dy, 0, i32(u.height) - 1));
        let sample = blur_tmp[ny * u.width + gid.x];
        let g_w = exp(-f32(dy * dy) * inv_2_sigma2);
        rgb_acc = rgb_acc + sample.rgb * g_w;
        w_acc = w_acc + sample.w * g_w;
    }
    blur_out[idx] = vec4<f32>(select(unpack_src(src_pixels[idx]).rgb, rgb_acc / max(w_acc, 1e-5), w_acc > 1e-5), 1.0);
}

// Pass 2C: Wide strided horizontal foreground-aware Gaussian bokeh on `blur_out`.
// Also excludes foreground mask pixels so dark hair/skin inside `blur_out`
// never smears outward onto bright background walls or between fingers.
@compute @workgroup_size(8, 8, 1)
fn blur_wide_h(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= u.width || gid.y >= u.height) {
        return;
    }
    let idx = gid.y * u.width + gid.x;
    let r = i32(min(u.wide_blur_radius, 28u));
    let stride = i32(max(u.wide_blur_stride, 1u));
    let inv_2_sigma2 = 1.0 / max(2.0 * u.wide_blur_sigma * u.wide_blur_sigma, 0.5);

    var rgb_acc = vec3<f32>(0.0);
    var w_acc = 0.0;

    for (var k = -r; k <= r; k = k + 1) {
        let nx = u32(clamp(i32(gid.x) + k * stride, 0, i32(u.width) - 1));
        let nidx = gid.y * u.width + nx;
        let m = refined_mask[nidx];
        let bg_w = 1.0 - smoothstep(0.02, 0.25, m);
        let sample = blur_out[nidx];
        let d = f32(k);
        let g_w = exp(-(d * d) * inv_2_sigma2);
        let w = g_w * bg_w;
        rgb_acc = rgb_acc + sample.rgb * w;
        w_acc = w_acc + w;
    }
    blur_tmp[idx] = vec4<f32>(rgb_acc, w_acc);
}

// Pass 2D: Wide strided vertical foreground-aware Gaussian bokeh (`blur_tmp` -> `blur_out`).
@compute @workgroup_size(8, 8, 1)
fn blur_wide_v(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= u.width || gid.y >= u.height) {
        return;
    }
    let idx = gid.y * u.width + gid.x;
    let r = i32(min(u.wide_blur_radius, 28u));
    let stride = i32(max(u.wide_blur_stride, 1u));
    let inv_2_sigma2 = 1.0 / max(2.0 * u.wide_blur_sigma * u.wide_blur_sigma, 0.5);

    var rgb_acc = vec3<f32>(0.0);
    var w_acc = 0.0;

    for (var k = -r; k <= r; k = k + 1) {
        let ny = u32(clamp(i32(gid.y) + k * stride, 0, i32(u.height) - 1));
        let sample = blur_tmp[ny * u.width + gid.x];
        let d = f32(k);
        let g_w = exp(-(d * d) * inv_2_sigma2);
        rgb_acc = rgb_acc + sample.rgb * g_w;
        w_acc = w_acc + sample.w * g_w;
    }
    blur_out[idx] = vec4<f32>(select(unpack_src(src_pixels[idx]).rgb, rgb_acc / max(w_acc, 1e-5), w_acc > 1e-5), 1.0);
}

fn sample_src_bilinear(fx: f32, fy: f32) -> vec4<f32> {
    let max_x = f32(u.width - 1u);
    let max_y = f32(u.height - 1u);
    let cx = clamp(fx, 0.0, max_x);
    let cy = clamp(fy, 0.0, max_y);
    let x0 = u32(floor(cx));
    let y0 = u32(floor(cy));
    let x1 = min(x0 + 1u, u.width - 1u);
    let y1 = min(y0 + 1u, u.height - 1u);
    let tx = cx - f32(x0);
    let ty = cy - f32(y0);
    let c00 = unpack_src(src_pixels[y0 * u.width + x0]);
    let c10 = unpack_src(src_pixels[y0 * u.width + x1]);
    let c01 = unpack_src(src_pixels[y1 * u.width + x0]);
    let c11 = unpack_src(src_pixels[y1 * u.width + x1]);
    return mix(mix(c00, c10, tx), mix(c01, c11, tx), ty);
}

fn sample_refined_mask_bilinear(fx: f32, fy: f32) -> f32 {
    let max_x = f32(u.width - 1u);
    let max_y = f32(u.height - 1u);
    let cx = clamp(fx, 0.0, max_x);
    let cy = clamp(fy, 0.0, max_y);
    let x0 = u32(floor(cx));
    let y0 = u32(floor(cy));
    let x1 = min(x0 + 1u, u.width - 1u);
    let y1 = min(y0 + 1u, u.height - 1u);
    let tx = cx - f32(x0);
    let ty = cy - f32(y0);
    let m00 = refined_mask[y0 * u.width + x0];
    let m10 = refined_mask[y0 * u.width + x1];
    let m01 = refined_mask[y1 * u.width + x0];
    let m11 = refined_mask[y1 * u.width + x1];
    return mix(mix(m00, m10, tx), mix(m01, m11, tx), ty);
}

fn sample_blur_bilinear(fx: f32, fy: f32) -> vec3<f32> {
    let max_x = f32(u.width - 1u);
    let max_y = f32(u.height - 1u);
    let cx = clamp(fx, 0.0, max_x);
    let cy = clamp(fy, 0.0, max_y);
    let x0 = u32(floor(cx));
    let y0 = u32(floor(cy));
    let x1 = min(x0 + 1u, u.width - 1u);
    let y1 = min(y0 + 1u, u.height - 1u);
    let tx = cx - f32(x0);
    let ty = cy - f32(y0);
    let b00 = blur_out[y0 * u.width + x0].rgb;
    let b10 = blur_out[y0 * u.width + x1].rgb;
    let b01 = blur_out[y1 * u.width + x0].rgb;
    let b11 = blur_out[y1 * u.width + x1].rgb;
    return mix(mix(b00, b10, tx), mix(b01, b11, tx), ty);
}

// Pass 3: Studio compositor with auto-framing bilinear crop, edge color-spill
// decontamination, virtual background replacement, soft-focus skin smoothing,
// color grading, and mirror.
@compute @workgroup_size(8, 8, 1)
fn composite(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= u.width || gid.y >= u.height) {
        return;
    }
    let sx = select(gid.x, (u.width - 1u) - gid.x, u.mirror != 0u);
    let dst_idx = gid.y * u.width + gid.x;

    let use_crop = u.crop_scale < 0.999;
    var src_fx = f32(sx);
    var src_fy = f32(gid.y);
    var fg_raw: vec4<f32>;
    var alpha: f32;
    if (use_crop) {
        let u_norm = (f32(sx) + 0.5) / f32(u.width);
        let v_norm = (f32(gid.y) + 0.5) / f32(u.height);
        src_fx = (u.crop_x0 + u_norm * u.crop_scale) * f32(u.width) - 0.5;
        src_fy = (u.crop_y0 + v_norm * u.crop_scale) * f32(u.height) - 0.5;
        fg_raw = sample_src_bilinear(src_fx, src_fy);
        alpha = sample_refined_mask_bilinear(src_fx, src_fy);
    } else {
        let src_idx = gid.y * u.width + sx;
        fg_raw = unpack_src(src_pixels[src_idx]);
        alpha = refined_mask[src_idx];
    }
    var fg_rgb = fg_raw.rgb;

    // Optional soft-focus (resolution-aware edge-preserving bilateral skin smoothing).
    if (u.soft_focus > 0.001 && alpha > 0.05) {
        let cx_i = i32(clamp(round(src_fx), 0.0, f32(u.width - 1u)));
        let cy_i = i32(clamp(round(src_fy), 0.0, f32(u.height - 1u)));
        let sf_stride = i32(max(1u, (u.width + 320u) / 640u));
        let inv_2_sc2 = 1.0 / (2.0 * 0.14 * 0.14);
        let inv_2_ss2 = 1.0 / (2.0 * 2.6 * 2.6);
        var sf_acc = fg_rgb;
        var sf_w = 1.0;
        for (var dy = -4; dy <= 4; dy = dy + 1) {
            let ny = u32(clamp(cy_i + dy * sf_stride, 0, i32(u.height) - 1));
            for (var dx = -4; dx <= 4; dx = dx + 1) {
                if (dx == 0 && dy == 0) {
                    continue;
                }
                let nx = u32(clamp(cx_i + dx * sf_stride, 0, i32(u.width) - 1));
                let nr = unpack_src(src_pixels[ny * u.width + nx]).rgb;
                let d = nr - fg_rgb;
                let spatial = f32(dx * dx + dy * dy);
                let w = exp(-dot(d, d) * inv_2_sc2 - spatial * inv_2_ss2);
                sf_acc = sf_acc + nr * w;
                sf_w = sf_w + w;
            }
        }
        let smoothed = sf_acc / sf_w;
        fg_rgb = mix(fg_rgb, smoothed, clamp(u.soft_focus, 0.0, 1.0) * 0.82 * alpha);
    }

    var out_rgb = fg_rgb;
    var out_a = fg_raw.a;

    if (u.mode == 1u) {
        // Halo-free Gaussian bokeh blur.
        let bg_rgb = select(
            blur_out[gid.y * u.width + sx].rgb,
            sample_blur_bilinear(src_fx, src_fy),
            use_crop,
        );
        out_rgb = mix(bg_rgb, fg_rgb, alpha);
    } else if (u.mode == 2u) {
        // Solid studio color with subtle edge decontamination.
        let solid = vec3<f32>(u.solid_r, u.solid_g, u.solid_b);
        var clean_fg = fg_rgb;
        if (alpha > 0.04 && alpha < 0.92) {
            let local_bg = select(
                blur_out[gid.y * u.width + sx].rgb,
                sample_blur_bilinear(src_fx, src_fy),
                use_crop,
            );
            let spill = (1.0 - alpha) * 0.35;
            clean_fg = clamp((fg_rgb - local_bg * spill) / max(1.0 - spill, 0.5), vec3<f32>(0.0), vec3<f32>(1.0));
        }
        out_rgb = mix(solid, clean_fg, alpha);
    } else if (u.mode == 3u) {
        out_a = alpha;
    } else if (u.mode == 4u) {
        // Virtual background image with edge color-spill decontamination.
        let bg_rgb = unpack_rgba(bg_image_pixels[dst_idx]).rgb;
        var clean_fg = fg_rgb;
        if (alpha > 0.04 && alpha < 0.92) {
            let local_bg = select(
                blur_out[gid.y * u.width + sx].rgb,
                sample_blur_bilinear(src_fx, src_fy),
                use_crop,
            );
            let spill = (1.0 - alpha) * 0.40;
            clean_fg = clamp((fg_rgb - local_bg * spill) / max(1.0 - spill, 0.5), vec3<f32>(0.0), vec3<f32>(1.0));
        }
        out_rgb = mix(bg_rgb, clean_fg, alpha);
    }

    // Color adjustments (brightness / contrast / saturation / gamma).
    if (abs(u.gamma - 1.0) > 0.0001) {
        let inv_g = 1.0 / max(u.gamma, 0.1);
        out_rgb = pow(max(out_rgb, vec3<f32>(0.0)), vec3<f32>(inv_g));
    }
    out_rgb = (out_rgb - vec3<f32>(0.5)) * u.contrast + vec3<f32>(0.5) + vec3<f32>(u.brightness);
    if (abs(u.saturation - 1.0) > 0.0001) {
        let luma = dot(out_rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        out_rgb = vec3<f32>(luma) + (out_rgb - vec3<f32>(luma)) * u.saturation;
    }

    dst_pixels[dst_idx] = pack_dst(vec4<f32>(out_rgb, out_a));
}
"#;

#[derive(Clone, PartialEq, Eq)]
enum UploadedBgKey {
    None,
    Path(PathBuf),
    RgbaHash(u32, u32, u64),
}

struct GpuBuffers {
    width: u32,
    height: u32,
    mask_capacity_bytes: usize,
    uniform_buf: wgpu::Buffer,
    src_buf: wgpu::Buffer,
    raw_mask_buf: wgpu::Buffer,
    _refined_mask_buf: wgpu::Buffer,
    _blur_tmp_buf: wgpu::Buffer,
    _blur_out_buf: wgpu::Buffer,
    bg_image_buf: wgpu::Buffer,
    dst_buf: wgpu::Buffer,
    staging_buf: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    uploaded_bg: UploadedBgKey,
}

struct GpuState {
    device: wgpu::Device,
    queue: wgpu::Queue,
    refine_pipeline: wgpu::ComputePipeline,
    blur_h_pipeline: wgpu::ComputePipeline,
    blur_v_pipeline: wgpu::ComputePipeline,
    blur_wide_h_pipeline: wgpu::ComputePipeline,
    blur_wide_v_pipeline: wgpu::ComputePipeline,
    composite_pipeline: wgpu::ComputePipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    buffers: Option<GpuBuffers>,
    adapter_name: String,
    backend_api: String,
    is_hardware_gpu: bool,
}

pub struct WgpuVideoCompositor {
    gpu: Option<GpuState>,
    cpu_fallback: CpuVideoCompositor,
    allow_device_fallback: bool,
    active_backend: HardwareBackend,
    gpu_dispatches: AtomicU64,
    cpu_fallbacks: AtomicU64,
    smooth_crop: Option<[f32; 3]>,
}

impl WgpuVideoCompositor {
    pub fn new() -> Self {
        Self::with_device_fallback(true)
    }

    pub(crate) fn with_device_fallback(allow_device_fallback: bool) -> Self {
        Self::with_adapter_selector(allow_device_fallback, WgpuAdapterSelector::Auto)
    }

    /// Creates a compositor bound to the requested adapter selector so
    /// per-operation resolvers and benchmarks can target discrete or
    /// integrated GPUs independently.
    pub fn with_adapter_selector(
        allow_device_fallback: bool,
        selector: WgpuAdapterSelector,
    ) -> Self {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        #[cfg(target_os = "linux")]
        {
            descriptor.backends = wgpu::Backends::VULKAN;
        }
        let instance = wgpu::Instance::new(descriptor);
        if let Some(adapter) = request_adapter_with_selector(&instance, selector) {
            let info = adapter.get_info();
            let is_hw = matches!(
                info.device_type,
                wgpu::DeviceType::DiscreteGpu | wgpu::DeviceType::IntegratedGpu
            );
            if is_hw && let Ok((device, queue)) = request_device_blocking(&adapter) {
                let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("native-media-effects-studio"),
                    source: wgpu::ShaderSource::Wgsl(STUDIO_WGSL.into()),
                });
                let bind_group_layout =
                    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                        label: Some("studio-bgl"),
                        entries: &[
                            bgl_entry(0, wgpu::BufferBindingType::Uniform),
                            bgl_entry(1, wgpu::BufferBindingType::Storage { read_only: true }),
                            bgl_entry(2, wgpu::BufferBindingType::Storage { read_only: true }),
                            bgl_entry(3, wgpu::BufferBindingType::Storage { read_only: false }),
                            bgl_entry(4, wgpu::BufferBindingType::Storage { read_only: false }),
                            bgl_entry(5, wgpu::BufferBindingType::Storage { read_only: false }),
                            bgl_entry(6, wgpu::BufferBindingType::Storage { read_only: true }),
                            bgl_entry(7, wgpu::BufferBindingType::Storage { read_only: false }),
                        ],
                    });
                let pipeline_layout =
                    device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                        label: Some("studio-layout"),
                        bind_group_layouts: &[Some(&bind_group_layout)],
                        immediate_size: 0,
                    });

                let make_pipeline = |label, entry| {
                    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                        label: Some(label),
                        layout: Some(&pipeline_layout),
                        module: &shader,
                        entry_point: Some(entry),
                        compilation_options: wgpu::PipelineCompilationOptions::default(),
                        cache: None,
                    })
                };

                let refine_pipeline = make_pipeline("studio-refine-mask", "refine_mask");
                let blur_h_pipeline = make_pipeline("studio-blur-h", "blur_h");
                let blur_v_pipeline = make_pipeline("studio-blur-v", "blur_v");
                let blur_wide_h_pipeline = make_pipeline("studio-blur-wide-h", "blur_wide_h");
                let blur_wide_v_pipeline = make_pipeline("studio-blur-wide-v", "blur_wide_v");
                let composite_pipeline = make_pipeline("studio-composite", "composite");

                let active_backend = match info.backend {
                    wgpu::Backend::Metal => HardwareBackend::Metal,
                    _ => HardwareBackend::Wgpu,
                };
                return Self {
                    gpu: Some(GpuState {
                        device,
                        queue,
                        refine_pipeline,
                        blur_h_pipeline,
                        blur_v_pipeline,
                        blur_wide_h_pipeline,
                        blur_wide_v_pipeline,
                        composite_pipeline,
                        bind_group_layout,
                        buffers: None,
                        adapter_name: info.name,
                        backend_api: format!("{:?}", info.backend),
                        is_hardware_gpu: is_hw,
                    }),
                    cpu_fallback: CpuVideoCompositor::new(),
                    allow_device_fallback,
                    active_backend,
                    gpu_dispatches: AtomicU64::new(0),
                    cpu_fallbacks: AtomicU64::new(0),
                    smooth_crop: None,
                };
            }
        }
        Self {
            gpu: None,
            cpu_fallback: CpuVideoCompositor::new(),
            allow_device_fallback,
            active_backend: HardwareBackend::CpuSimd,
            gpu_dispatches: AtomicU64::new(0),
            cpu_fallbacks: AtomicU64::new(0),
            smooth_crop: None,
        }
    }

    /// Read the last RGBA blur submission, only from an explicit offline replay.
    #[cfg(debug_assertions)]
    pub fn inspect_blur(&self, dir: &std::path::Path, original: &[u8]) -> Result<(), String> {
        let gpu = self.gpu.as_ref().ok_or("no GPU")?;
        let b = gpu.buffers.as_ref().ok_or("no GPU submission")?;
        let read = |src| super::inspection::read_floats(&gpu.device, &gpu.queue, src);
        super::inspection::capture(
            dir,
            original,
            &read(&b._refined_mask_buf)?,
            &read(&b._blur_out_buf)?,
            b.width,
            b.height,
        )
        .map_err(|e| e.to_string())
    }

    pub fn adapter_name(&self) -> Option<&str> {
        self.gpu.as_ref().map(|gpu| gpu.adapter_name.as_str())
    }

    pub fn is_hardware_gpu(&self) -> bool {
        self.gpu.as_ref().is_some_and(|gpu| gpu.is_hardware_gpu)
    }

    pub fn diagnostics(&self) -> GpuExecutionDiagnostics {
        if let Some(gpu) = &self.gpu {
            GpuExecutionDiagnostics {
                adapter_name: gpu.adapter_name.clone(),
                backend_api: gpu.backend_api.clone(),
                is_hardware_gpu: gpu.is_hardware_gpu,
                gpu_dispatches: self.gpu_dispatches.load(Ordering::Relaxed),
                cpu_fallbacks: self.cpu_fallbacks.load(Ordering::Relaxed),
            }
        } else {
            GpuExecutionDiagnostics {
                adapter_name: "None (CPU fallback)".to_owned(),
                backend_api: "Cpu".to_owned(),
                is_hardware_gpu: false,
                gpu_dispatches: 0,
                cpu_fallbacks: self.cpu_fallbacks.load(Ordering::Relaxed),
            }
        }
    }
}

impl Default for WgpuVideoCompositor {
    fn default() -> Self {
        Self::new()
    }
}

impl VideoCompositorPort for WgpuVideoCompositor {
    fn backend(&self) -> HardwareBackend {
        self.active_backend
    }

    fn compose(
        &mut self,
        frame: VideoFrame,
        mask: Option<&SegmentationMask>,
        config: &VideoEffectsConfig,
    ) -> Result<VideoFrame, EffectsError> {
        if !self.allow_device_fallback || self.gpu.is_none() {
            return self.compose_inner(frame, mask, config);
        }
        match self.compose_inner(frame.clone(), mask, config) {
            Err(error @ (EffectsError::DeviceLost(_) | EffectsError::ResourceExhausted(_))) => {
                tracing::warn!(%error,"GPU composition failed, retrying current frame on CPU");
                if matches!(error, EffectsError::DeviceLost(_)) {
                    self.gpu = None;
                }
                self.active_backend = self.cpu_fallback.backend();
                self.cpu_fallbacks.fetch_add(1, Ordering::Relaxed);
                self.cpu_fallback.compose(frame, mask, config)
            }
            result => result,
        }
    }

    fn reset(&mut self) {
        if let Some(gpu) = &mut self.gpu {
            gpu.buffers = None;
        }
        self.smooth_crop = None;
        self.cpu_fallback.reset();
    }
}

impl WgpuVideoCompositor {
    fn compose_inner(
        &mut self,
        frame: VideoFrame,
        mask: Option<&SegmentationMask>,
        config: &VideoEffectsConfig,
    ) -> Result<VideoFrame, EffectsError> {
        let fmt = &frame.metadata().format;
        if let Some(m) = mask {
            m.validate()?;
        }
        if self.gpu.is_some()
            && matches!(
                fmt.pixel_format,
                PixelFormat::Nv12 | PixelFormat::Yuyv | PixelFormat::Gray8
            )
            && let Some(bytes) = frame.cpu_bytes()
        {
            // Keep the negotiated wire format. Only color conversion happens on the CPU.
            let mut meta = frame.metadata().clone();
            let mut rgba = vec![0; fmt.width as usize * fmt.height as usize * 4];
            super::cpu_compositor::unpack_to_rgba(bytes, fmt, &mut rgba)?;
            meta.format.pixel_format = PixelFormat::Rgba8;
            meta.format.planes = vec![VideoPlaneLayout {
                offset: Some(0),
                row_stride: fmt.width as usize * 4,
                rows: fmt.height as usize,
            }];
            let packed = VideoFrame::from_cpu(meta, rgba.into())
                .map_err(|e| EffectsError::UnsupportedFormat(e.to_string()))?;
            let composed = self.compose_inner(packed, mask, config)?;
            let (format, bytes) =
                super::cpu_compositor::pack_from_rgba(composed.cpu_bytes().unwrap(), fmt)?;
            let mut meta = frame.metadata().clone();
            meta.format = format;
            return VideoFrame::from_cpu(meta, bytes.into())
                .map_err(|e| EffectsError::UnsupportedFormat(e.to_string()));
        }
        let can_run_on_gpu = self.gpu.is_some()
            && matches!(fmt.pixel_format, PixelFormat::Rgba8 | PixelFormat::Bgra8)
            && frame.cpu_bytes().is_some();

        if !can_run_on_gpu {
            self.cpu_fallbacks.fetch_add(1, Ordering::Relaxed);
            return self.cpu_fallback.compose(frame, mask, config);
        }

        let gpu = self.gpu.as_mut().expect("gpu present");
        let meta = frame.metadata().clone();
        let w = meta.format.width;
        let h = meta.format.height;
        let pixel_count = (w as usize) * (h as usize);
        let pixel_bytes = pixel_count * 4;
        if pixel_count * 16 > gpu.device.limits().max_storage_buffer_binding_size as usize {
            return Err(EffectsError::ResourceExhausted(
                "blur scratch exceeds storage binding limit".into(),
            ));
        }
        let required_mask_bytes = mask
            .map(|m| ((m.width as usize) * (m.height as usize)).div_ceil(4) * 4)
            .unwrap_or(4)
            .max(4);

        let needs_alloc = gpu.buffers.as_ref().is_none_or(|b| {
            b.width != w || b.height != h || b.mask_capacity_bytes < required_mask_bytes
        });
        if needs_alloc {
            let mask_cap = required_mask_bytes.max(pixel_count.div_ceil(4) * 4).max(4);
            let uniform_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("studio-uniforms"),
                size: std::mem::size_of::<StudioUniforms>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let src_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("studio-src"),
                size: pixel_bytes as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let raw_mask_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("studio-raw-mask"),
                size: mask_cap as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let refined_mask_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("studio-refined-mask"),
                size: (pixel_count * 4) as u64,
                usage: wgpu::BufferUsages::STORAGE
                    | if cfg!(debug_assertions) {
                        wgpu::BufferUsages::COPY_SRC
                    } else {
                        wgpu::BufferUsages::empty()
                    },
                mapped_at_creation: false,
            });
            let blur_tmp_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("studio-blur-tmp"),
                size: (pixel_count * 16) as u64,
                usage: wgpu::BufferUsages::STORAGE
                    | if cfg!(debug_assertions) {
                        wgpu::BufferUsages::COPY_SRC
                    } else {
                        wgpu::BufferUsages::empty()
                    },
                mapped_at_creation: false,
            });
            let blur_out_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("studio-blur-out"),
                size: (pixel_count * 16) as u64,
                usage: wgpu::BufferUsages::STORAGE
                    | if cfg!(debug_assertions) {
                        wgpu::BufferUsages::COPY_SRC
                    } else {
                        wgpu::BufferUsages::empty()
                    },
                mapped_at_creation: false,
            });
            let bg_image_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("studio-bg-image"),
                size: pixel_bytes as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let dst_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("studio-dst"),
                size: pixel_bytes as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            let staging_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("studio-staging"),
                size: pixel_bytes as u64,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("studio-bg"),
                layout: &gpu.bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniform_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: src_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: raw_mask_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: refined_mask_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: blur_tmp_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: blur_out_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: bg_image_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 7,
                        resource: dst_buf.as_entire_binding(),
                    },
                ],
            });
            gpu.buffers = Some(GpuBuffers {
                width: w,
                height: h,
                mask_capacity_bytes: mask_cap,
                uniform_buf,
                src_buf,
                raw_mask_buf,
                _refined_mask_buf: refined_mask_buf,
                _blur_tmp_buf: blur_tmp_buf,
                _blur_out_buf: blur_out_buf,
                bg_image_buf,
                dst_buf,
                staging_buf,
                bind_group,
                uploaded_bg: UploadedBgKey::None,
            });
        }

        let bufs = gpu.buffers.as_mut().expect("buffers allocated");

        // Upload virtual background image ONCE onto GPU (aspect-fill / cover cropped).
        match &config.background {
            BackgroundMode::ImageRgba {
                width: bw,
                height: bh,
                rgba,
            } => {
                let key = UploadedBgKey::RgbaHash(*bw, *bh, quick_bytes_hash(rgba));
                if bufs.uploaded_bg != key {
                    let fitted: std::borrow::Cow<'_, [u8]> = if *bw == w && *bh == h {
                        std::borrow::Cow::Borrowed(rgba.as_ref())
                    } else {
                        std::borrow::Cow::Owned(resize_rgba_cover(rgba, *bw, *bh, w, h))
                    };
                    gpu.queue.write_buffer(&bufs.bg_image_buf, 0, &fitted);
                    bufs.uploaded_bg = key;
                }
            }
            BackgroundMode::Image { path } => {
                let key = UploadedBgKey::Path(path.clone());
                if bufs.uploaded_bg != key {
                    let img = image::open(path).map_err(|e| {
                        EffectsError::InvalidConfiguration(format!(
                            "failed to load background image {}: {e}",
                            path.display()
                        ))
                    })?;
                    let rgba_img = img.to_rgba8();
                    let (bw, bh) = rgba_img.dimensions();
                    let raw = rgba_img.into_raw();
                    let fitted = if bw == w && bh == h {
                        raw
                    } else {
                        resize_rgba_cover(&raw, bw, bh, w, h)
                    };
                    gpu.queue.write_buffer(&bufs.bg_image_buf, 0, &fitted);
                    bufs.uploaded_bg = key;
                }
            }
            _ => {}
        }

        // Upload source frame pixels.
        let src_bytes = frame.cpu_bytes().expect("cpu bytes");
        let plane = &meta.format.planes[0];
        let off = plane.offset.unwrap_or(0);
        let row_bytes = (w as usize) * 4;
        if plane.row_stride == row_bytes && off == 0 && src_bytes.len() == pixel_bytes {
            gpu.queue.write_buffer(&bufs.src_buf, 0, src_bytes);
        } else {
            let mut packed = vec![0u8; pixel_bytes];
            for y in 0..h as usize {
                let s = off + y * plane.row_stride;
                packed[y * row_bytes..(y + 1) * row_bytes]
                    .copy_from_slice(&src_bytes[s..s + row_bytes]);
            }
            gpu.queue.write_buffer(&bufs.src_buf, 0, &packed);
        }

        // Upload raw segmentation mask at native Vision resolution (GPU handles bilinear + joint bilateral!).
        let (has_mask, mask_w, mask_h) = if let Some(m) = mask {
            let padded_len = m.data.len().div_ceil(4) * 4;
            if m.data.len() == padded_len {
                gpu.queue.write_buffer(&bufs.raw_mask_buf, 0, &m.data);
            } else {
                let mut padded = vec![0u8; padded_len];
                padded[..m.data.len()].copy_from_slice(&m.data);
                gpu.queue.write_buffer(&bufs.raw_mask_buf, 0, &padded);
            }
            (1u32, m.width, m.height)
        } else {
            (0u32, 0u32, 0u32)
        };

        // Resolution-aware blur scaling so 720p/1080p webcams get rich,
        // aggressive Teams-grade optical bokeh (~70-95px effective spread).
        let res_scale = (w as f32 / 640.0).clamp(0.5, 2.5);
        let (
            mode,
            blur_radius,
            blur_sigma,
            wide_blur_radius,
            wide_blur_sigma,
            wide_blur_stride,
            solid_r,
            solid_g,
            solid_b,
            run_blur_passes,
            run_wide_blur,
        ) = match &config.background {
            BackgroundMode::Blur(intensity) if *intensity != BlurIntensity::Off => {
                let (r1, s1, r2, s2, stride, run_wide) = match intensity {
                    BlurIntensity::Off => (0, 1.0, 0, 1.0, 1, false),
                    BlurIntensity::Low => (
                        (6.0 * res_scale).round().clamp(3.0, 10.0) as u32,
                        (3.0 * res_scale).clamp(1.5, 5.0),
                        0,
                        1.0,
                        1,
                        false,
                    ),
                    BlurIntensity::Medium => (
                        (8.0 * res_scale).round().clamp(4.0, 12.0) as u32,
                        (4.0 * res_scale).clamp(2.0, 6.5),
                        (8.0 * res_scale).round().clamp(4.0, 11.0) as u32,
                        (4.5 * res_scale).clamp(2.0, 6.5),
                        if w >= 960 { 2 } else { 1 },
                        true,
                    ),
                    BlurIntensity::High => (
                        (11.0 * res_scale).round().clamp(5.0, 16.0) as u32,
                        (5.5 * res_scale).clamp(2.5, 8.5),
                        (12.0 * res_scale).round().clamp(5.0, 15.0) as u32,
                        (6.5 * res_scale).clamp(2.5, 8.5),
                        if w >= 960 { 2 } else { 1 },
                        true,
                    ),
                };
                (1u32, r1, s1, r2, s2, stride, 0.0, 0.0, 0.0, true, run_wide)
            }
            BackgroundMode::SolidColor { r, g, b } => (
                2u32,
                5u32,
                2.5f32,
                0u32,
                1.0f32,
                1u32,
                *r as f32 / 255.0,
                *g as f32 / 255.0,
                *b as f32 / 255.0,
                has_mask != 0,
                false,
            ),
            BackgroundMode::Remove => (
                3u32, 0u32, 1.0, 0u32, 1.0, 1u32, 0.0, 0.0, 0.0, false, false,
            ),
            BackgroundMode::Image { .. } | BackgroundMode::ImageRgba { .. } => (
                4u32,
                5u32,
                2.5f32,
                0u32,
                1.0f32,
                1u32,
                0.0,
                0.0,
                0.0,
                has_mask != 0,
                false,
            ),
            _ => (
                0u32, 0u32, 1.0, 0u32, 1.0, 1u32, 0.0, 0.0, 0.0, false, false,
            ),
        };

        let [crop_x0, crop_y0, crop_scale] = if config.auto_framing {
            if let Some(m) = mask {
                let crop = compute_auto_frame_crop(
                    &m.data,
                    m.width as usize,
                    m.height as usize,
                    self.smooth_crop,
                );
                self.smooth_crop = Some(crop);
                crop
            } else {
                self.smooth_crop.unwrap_or([0.0, 0.0, 1.0])
            }
        } else {
            self.smooth_crop = None;
            [0.0, 0.0, 1.0]
        };

        let uniforms = StudioUniforms {
            width: w,
            height: h,
            mask_width: mask_w,
            mask_height: mask_h,
            mode,
            blur_radius,
            blur_sigma,
            wide_blur_radius,
            wide_blur_sigma,
            wide_blur_stride,
            has_mask,
            solid_r,
            solid_g,
            solid_b,
            soft_focus: config.soft_focus,
            brightness: config.color.brightness,
            contrast: config.color.contrast,
            saturation: config.color.saturation,
            gamma: config.color.gamma,
            mirror: u32::from(config.mirror),
            is_bgra: u32::from(meta.format.pixel_format == PixelFormat::Bgra8),
            crop_x0,
            crop_y0,
            crop_scale,
            disable_joint_bilateral: u32::from(
                mask.is_some_and(|mask| mask.is_alpha_matte) || crate::blur_disable_joint_bilateral(),
            ),
            _debug_padding: [0; 3],
        };
        gpu.queue
            .write_buffer(&bufs.uniform_buf, 0, bytemuck::bytes_of(&uniforms));

        let wg_x = w.div_ceil(8);
        let wg_y = h.div_ceil(8);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let stages: [(&str, &[&wgpu::ComputePipeline]); 3] = [
            ("refine", &[&gpu.refine_pipeline]),
            (
                "blur",
                if run_wide_blur {
                    &[
                        &gpu.blur_h_pipeline,
                        &gpu.blur_v_pipeline,
                        &gpu.blur_wide_h_pipeline,
                        &gpu.blur_wide_v_pipeline,
                    ]
                } else if run_blur_passes {
                    &[&gpu.blur_h_pipeline, &gpu.blur_v_pipeline]
                } else {
                    &[]
                },
            ),
            ("blend", &[&gpu.composite_pipeline]),
        ];
        for (label, pipelines) in stages {
            if pipelines.is_empty() {
                continue;
            }
            #[cfg(debug_assertions)]
            let start = std::time::Instant::now();
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some(label),
                    timestamp_writes: None,
                });
                pass.set_bind_group(0, &bufs.bind_group, &[]);
                for pipeline in pipelines {
                    pass.set_pipeline(pipeline);
                    pass.dispatch_workgroups(wg_x, wg_y, 1);
                }
            }
            // Only diagnostic runs synchronize between passes. Report wall time including submission.
            #[cfg(debug_assertions)]
            if crate::blur_trace() {
                gpu.queue.submit([encoder.finish()]);
                gpu.device
                    .poll(wgpu::PollType::wait_indefinitely())
                    .map_err(|e| EffectsError::DeviceLost(e.to_string()))?;
                eprintln!("blur gpu {label}_us={}", start.elapsed().as_micros());
                encoder = gpu.device.create_command_encoder(&Default::default());
            }
        }
        #[cfg(debug_assertions)]
        if crate::blur_trace() {
            eprintln!(
                "blur compositor_gpu={} api={} upload_bytes={} readback_bytes={pixel_bytes}",
                gpu.adapter_name,
                gpu.backend_api,
                pixel_bytes
                    + if has_mask != 0 {
                        required_mask_bytes
                    } else {
                        0
                    }
                    + std::mem::size_of::<StudioUniforms>()
            );
        }
        encoder.copy_buffer_to_buffer(&bufs.dst_buf, 0, &bufs.staging_buf, 0, pixel_bytes as u64);
        gpu.queue.submit(std::iter::once(encoder.finish()));

        let slice = bufs.staging_buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| EffectsError::DeviceLost(e.to_string()))?;
        rx.recv()
            .map_err(|_| EffectsError::DeviceLost("GPU staging map channel closed".to_owned()))?
            .map_err(|e| EffectsError::DeviceLost(format!("GPU staging map failed: {e}")))?;

        let out_bytes = slice
            .get_mapped_range()
            .map_err(|e| EffectsError::DeviceLost(format!("GPU mapped range error: {e}")))?
            .to_vec();
        bufs.staging_buf.unmap();
        self.active_backend = if gpu.backend_api == "Metal" {
            HardwareBackend::Metal
        } else {
            HardwareBackend::Wgpu
        };
        self.gpu_dispatches.fetch_add(1, Ordering::Relaxed);

        let out_format = VideoFormat {
            pixel_format: meta.format.pixel_format,
            width: w,
            height: h,
            planes: vec![VideoPlaneLayout {
                offset: Some(0),
                row_stride: row_bytes,
                rows: h as usize,
            }],
            colorimetry: meta.format.colorimetry,
            bit_depth: meta.format.bit_depth,
        };
        let out_meta = VideoFrameMetadata {
            sequence: meta.sequence,
            timestamp_ns: meta.timestamp_ns,
            clock_domain: meta.clock_domain,
            format: out_format,
        };
        VideoFrame::from_cpu(out_meta, Arc::<[u8]>::from(out_bytes))
            .map_err(|e| EffectsError::BackendInitializationFailed(e.to_string()))
    }
}

fn bgl_entry(binding: u32, ty: wgpu::BufferBindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn quick_bytes_hash(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let step = (data.len() / 256).max(1);
    let mut i = 0;
    while i < data.len() {
        h ^= u64::from(data[i]);
        h = h.wrapping_mul(0x0100_0000_01b3);
        i += step;
    }
    h ^ (data.len() as u64)
}

/// Explicit GPU adapter selector for per-operation placement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WgpuAdapterSelector {
    Auto,
    DeviceType(wgpu::DeviceType),
    VendorDevice { vendor_id: u32, device_id: u32 },
}

#[cfg_attr(target_os = "linux", allow(dead_code))]
pub(super) fn request_adapter_blocking(instance: &wgpu::Instance) -> Option<wgpu::Adapter> {
    request_adapter_with_selector(instance, WgpuAdapterSelector::Auto)
}

pub(super) fn request_adapter_with_selector(
    instance: &wgpu::Instance,
    selector: WgpuAdapterSelector,
) -> Option<wgpu::Adapter> {
    let adapters = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::all()));
    if !adapters.is_empty() {
        let priority = |device_type: wgpu::DeviceType| match device_type {
            wgpu::DeviceType::DiscreteGpu => 0_u8,
            wgpu::DeviceType::IntegratedGpu => 1_u8,
            wgpu::DeviceType::Other => 2_u8,
            wgpu::DeviceType::VirtualGpu => 3_u8,
            wgpu::DeviceType::Cpu => 4_u8,
        };
        let picked = match selector {
            WgpuAdapterSelector::Auto => adapters
                .into_iter()
                .min_by_key(|adapter| priority(adapter.get_info().device_type)),
            WgpuAdapterSelector::DeviceType(target) => adapters
                .into_iter()
                .find(|adapter| adapter.get_info().device_type == target),
            WgpuAdapterSelector::VendorDevice {
                vendor_id,
                device_id,
            } => adapters.into_iter().find(|adapter| {
                let info = adapter.get_info();
                info.vendor == vendor_id && info.device == device_id
            }),
        };
        if picked.is_some() {
            return picked;
        }
    }
    if selector != WgpuAdapterSelector::Auto {
        return None;
    }
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .ok()
}

pub(super) fn request_device_blocking(
    adapter: &wgpu::Adapter,
) -> Result<(wgpu::Device, wgpu::Queue), wgpu::RequestDeviceError> {
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
}
