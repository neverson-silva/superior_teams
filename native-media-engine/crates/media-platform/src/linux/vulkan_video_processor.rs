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
    LinuxVulkanDmaBufImporter,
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

const NV12_COMPOSITION_SHADER: &str = r#"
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
        pixel = 0xff000000u | (rgb.x << 16u) | (rgb.y << 8u) | rgb.z;
    }
    output_pixels[output_y * parameters.output_width + output_x] = pixel;
}
"#;

const MAX_COMPOSITION_TILES: usize = 9;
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
    pub row_pack_bytes_copied: u64,
    pub upload_bytes: u64,
    pub readback_bytes: u64,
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
    tiles: Vec<[u32; 12]>,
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
    pub row_pack_bytes_copied: u64,
    pub upload_bytes: u64,
    pub readback_bytes: u64,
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
    composition_pipeline: wgpu::ComputePipeline,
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
            composition_pipeline,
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
                row_pack_bytes_copied: packed_source.len() as u64,
                upload_bytes: packed_source.len() as u64,
                readback_bytes: output_bytes as u64,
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
        let mut parameters = Vec::with_capacity(16 + MAX_COMPOSITION_TILES * 48);
        for value in [width, height, tiles.len() as u32, 0] {
            parameters.extend_from_slice(&value.to_le_bytes());
        }
        for index in 0..MAX_COMPOSITION_TILES {
            if let Some(tile) = packed_tiles.get(index) {
                for value in tile {
                    parameters.extend_from_slice(&value.to_le_bytes());
                }
            } else {
                parameters.extend_from_slice(&[0; 48]);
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
                row_pack_bytes_copied: source_bytes_read as u64,
                upload_bytes: packed_source.len() as u64,
                readback_bytes: output_bytes as u64,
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
    let mut common_colorimetry = None;

    for (index, tile) in tiles.iter().enumerate() {
        let format = &tile.frame.metadata().format;
        let (matrix, primaries, transfer) = effective_nv12_colorimetry(format.colorimetry)?;
        if let Some((expected_primaries, expected_transfer)) = common_colorimetry {
            if primaries != expected_primaries || transfer != expected_transfer {
                return Err(format!(
                    "composition tile {index} has color primaries/transfer that differ from other tiles"
                ));
            }
        } else {
            common_colorimetry = Some((primaries, transfer));
        }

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
        ]);
    }
    align_bytes_to_word(&mut output);
    let (primaries, transfer) = common_colorimetry
        .ok_or_else(|| "video composition requires at least one source tile".to_owned())?;
    Ok(PackedNv12CompositionSources {
        bytes: output,
        tiles: parameters,
        source_bytes_read,
        colorimetry: Colorimetry {
            primaries,
            transfer,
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

fn align_bytes_to_word(bytes: &mut Vec<u8>) {
    while !bytes.len().is_multiple_of(4) {
        bytes.push(0);
    }
}

fn effective_nv12_colorimetry(
    colorimetry: Colorimetry,
) -> Result<(u32, ColorPrimaries, TransferFunction), String> {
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
        TransferFunction::Unknown => TransferFunction::Bt709,
        TransferFunction::Pq | TransferFunction::Hlg => {
            return Err(
                "HDR PQ/HLG NV12 composition requires tone mapping and is not supported yet".into(),
            );
        }
        value => value,
    };
    Ok((matrix, primaries, transfer))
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
        self.process_yuyv_to_nv12(&request.frame)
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

#[cfg(test)]
mod tests {
    use super::*;
    use superiorteams_media_core::clock::TimestampClockDomain;

    fn tile(clock_domain: TimestampClockDomain) -> LinuxVulkanCompositionTile {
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
        .unwrap();
        LinuxVulkanCompositionTile {
            frame,
            destination: LinuxVulkanCompositionRect {
                x: 0,
                y: 0,
                width: 2,
                height: 2,
            },
        }
    }

    #[test]
    fn timestamp_aligned_composition_requires_known_matching_domains() {
        assert!(
            validate_composition_clock_domains(&[
                tile(TimestampClockDomain::SystemMonotonic),
                tile(TimestampClockDomain::SystemMonotonic),
            ])
            .is_ok()
        );

        let unknown =
            validate_composition_clock_domains(&[tile(TimestampClockDomain::Unknown)]).unwrap_err();
        assert!(unknown.contains("known common clock domain"));

        let mismatch = validate_composition_clock_domains(&[
            tile(TimestampClockDomain::SystemMonotonic),
            tile(TimestampClockDomain::StreamPresentation(57)),
        ])
        .unwrap_err();
        assert!(mismatch.contains("incompatible clock domains"));
    }
}
